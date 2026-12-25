//! 仮想ページを、外部プロセスや将来の D&D / clipboard が受け取れる実ファイルへ変換する。
//!
//! ファイル I/O、SQLite read、decode、合成、encode はすべて呼び出し側の worker thread で
//! 実行する。UI thread が持つのは軽量な [`MaterializeRequest`] snapshot だけである。

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use sha2::Digest as _;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MaterializeSource {
    File {
        path: PathBuf,
        image_page: bool,
    },
    ZipEntry {
        /// 実際に entry bytes を読む ZIP。変換アーカイブでは cache ZIP を指す。
        zip_path: PathBuf,
        entry_name: String,
    },
    PdfPage {
        pdf_path: PathBuf,
        page_num: u32,
        password: Option<String>,
    },
    /// 動画の 1 フレーム。**ワーカーで decode する** — `video::screenshot::capture_frame`
    /// がクリップボードコピー / <kbd>Ctrl+S</kbd> と同じ経路で原寸 RGBA を返す。
    ///
    /// 時刻をミリ秒の整数で持つのは cache key に入れるため (`f64` は `Hash` ではない)。
    /// UI 側は `VideoPlayer::screenshot_target_secs()` — 最後に提示したフレームの PTS —
    /// を渡す。クロックの現在値ではないので、一時停止中でも見えている絵と一致する。
    VideoFrame {
        path: PathBuf,
        target_millis: u64,
        /// Request-time value; part of cache identity, independent of later edits.
        user_rotation: crate::rotation_db::Rotation,
    },
    /// 左右を worker で個別に decode・合成してから 1 枚へ連結する見開き。
    /// 単一の source stamp では表せないため、当面 cache は常に miss とする。
    MergedSpread {
        label: String,
        left: Box<MaterializeSource>,
        right: Box<MaterializeSource>,
    },
}

impl MaterializeSource {
    fn has_raw_page(&self) -> bool {
        match self {
            Self::File { path, image_page } => *image_page && crate::raw_format::is_raw_path(path),
            Self::ZipEntry { entry_name, .. } => {
                crate::raw_format::is_raw_path(Path::new(entry_name))
            }
            Self::MergedSpread { left, right, .. } => left.has_raw_page() || right.has_raw_page(),
            Self::PdfPage { .. } | Self::VideoFrame { .. } => false,
        }
    }

    /// 失敗を利用者へ見せるときの名前。ZIP / PDF は「どのページか」まで出す。
    /// パスだけだと、複数ページを渡したときにどれが失敗したのか分からない。
    pub fn display_label(&self) -> String {
        match self {
            Self::File { path, .. } => path.display().to_string(),
            Self::ZipEntry {
                zip_path,
                entry_name,
            } => format!("{} / {entry_name}", zip_path.display()),
            Self::PdfPage {
                pdf_path, page_num, ..
            } => format!("{} / {} ページ", pdf_path.display(), page_num + 1),
            Self::VideoFrame {
                path,
                target_millis,
                ..
            } => format!(
                "{} / {:.3} 秒",
                path.display(),
                *target_millis as f64 / 1000.0
            ),
            Self::MergedSpread { label, .. } => label.clone(),
        }
    }

    /// decode / source validation に使う物理ファイル。変換アーカイブでは、利用者から
    /// 見えている書庫ではなく cache ZIP を指す。
    ///
    /// 見開きは物理ファイルが 2 本あるので None。空パスで代用しない。
    fn source_path(&self) -> Option<&Path> {
        match self {
            Self::File { path, .. } => Some(path),
            Self::ZipEntry { zip_path, .. } => Some(zip_path),
            Self::PdfPage { pdf_path, .. } => Some(pdf_path),
            // 動画ファイルは実在するので stamp が採れる。同じ位置での再起動は cache に当たる。
            Self::VideoFrame { path, .. } => Some(path),
            Self::MergedSpread { .. } => None,
        }
    }

    fn source_kind(&self) -> MaterializeSourceKind {
        match self {
            Self::File {
                image_page: true, ..
            } => MaterializeSourceKind::ImageFile,
            Self::File {
                image_page: false, ..
            } => MaterializeSourceKind::OtherFile,
            Self::ZipEntry { .. } => MaterializeSourceKind::ZipEntry,
            Self::PdfPage { .. } => MaterializeSourceKind::PdfPage,
            Self::VideoFrame { .. } => MaterializeSourceKind::VideoFrame,
            Self::MergedSpread { .. } => MaterializeSourceKind::MergedSpread,
        }
    }

    fn original_name(&self) -> String {
        match self {
            Self::File { path, .. } => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "page".to_string()),
            Self::ZipEntry { entry_name, .. } => entry_name
                .replace('\\', "/")
                .rsplit('/')
                .find(|part| !part.is_empty())
                .unwrap_or("page")
                .to_string(),
            Self::PdfPage {
                pdf_path, page_num, ..
            } => {
                let stem = pdf_path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .filter(|stem| !stem.is_empty())
                    .unwrap_or_else(|| "document".to_string());
                format!("{stem}-page-{}.png", page_num + 1)
            }
            Self::VideoFrame {
                path,
                target_millis,
                ..
            } => {
                let stem = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .filter(|stem| !stem.is_empty())
                    .unwrap_or_else(|| "video".to_string());
                format!("{stem}-{:.3}s.png", *target_millis as f64 / 1000.0)
            }
            Self::MergedSpread { label, .. } => format!("{label}.png"),
        }
    }
}

#[derive(Clone)]
pub struct PageEditContext {
    pub page_key: String,
    pub params: crate::adjustment::AdjustParams,
    /// どこまで焼くか。外部ツールの設定から UI スレッドで確定させて渡す。
    pub stage: crate::bake_stage::BakeStage,
    /// 読み込み済み Creative LUT の一覧。**解決済みの 1 本ではなく一覧を渡す。**
    ///
    /// どの LUT を使うかは params が決めるが、スタック内ページのように一覧 index を
    /// 持たない対象では worker が params を DB から読み直す。UI で仮置き params から
    /// 解決してしまうと、ページ個別の LUT が無視され、親か共通の色で書き出される
    /// (v3.5.0 レビュー F10)。params と LUT は同じ所有者が同じ 1 つの答えから解決する。
    pub creative_luts: crate::creative_lut::CreativeLutSnapshot,
    pub conceal_preset: crate::conceal::ConcealPreset,
    pub erase_mono_tolerance: u8,
    pub comic_source_dims: Option<[usize; 2]>,
    pub ai_runtime_init: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
    pub ai_model_manager: Arc<crate::ai::model_manager::ModelManager>,
    /// AI 段を焼くための材料。`None` は「この経路では AI 段を焼かない」。
    pub ai_materials: Option<crate::books::BookAiMaterials>,
    /// Stack member は App の idx cache に載らないため、worker でページ個別値を解決する。
    pub load_page_params_from_db: bool,
}

#[derive(Clone)]
pub enum MaterializePageEdits {
    Single(PageEditContext),
    Spread {
        left: PageEditContext,
        right: PageEditContext,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MaterializePolicy {
    /// 一時ファイルへ、ページに加えた編集を反映して書き出す。**常に再エンコードする。**
    TempEdited,
    /// 一時ファイルへ、編集前のデータをそのまま書き出す。**常に無劣化。**
    TempOriginal,
    /// ディスク上の実ファイルをそのまま渡す。仮想ページには渡せない。
    OriginalFile,
}

#[derive(Clone)]
pub struct MaterializeRequest {
    pub source: MaterializeSource,
    pub policy: MaterializePolicy,
    pub page_edits: Option<MaterializePageEdits>,
    pub pdf_render_long_edge: u32,
    /// Snapshot from the submitting UI; never read the materializer's startup choice.
    pub raw_brightness: crate::raw::RawBrightness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterializeSourceKind {
    ImageFile,
    OtherFile,
    ZipEntry,
    /// 動画の 1 フレーム。ワーカーで decode する。
    VideoFrame,
    /// worker で左右を合成する見開き。
    MergedSpread,
    PdfPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterializeDecision {
    /// 実ファイルをそのまま渡す。`OriginalFile` だけがここへ来る。
    DirectOriginal,
    /// 実ファイルの中身を一時ファイルへコピーする (再エンコードしない)。
    CopyOriginalFile,
    /// ZIP エントリの元バイト列を一時ファイルへ書き出す (再エンコードしない)。
    ExtractOriginal,
    RenderPng,
    /// 仮想ページに `OriginalFile` を要求された。元ファイルが無いので起動しない。
    RefuseVirtualPage,
}

/// 出力の形。**編集の有無では変えない。**
///
/// 以前は「編集が無ければ焼かずに元バイト列を出す」最適化を入れていたが、やめた
/// (利用者判断 2026-09-02)。受け取る側から見ると、**同じ設定・同じツールなのに、その
/// ページに編集が付いているかどうかで拡張子も EXIF の有無も変わる**。編集の有無は
/// ツール側から見えないので区別しようがない。値ごとに 1 つの振る舞いへ固定する:
/// `TempEdited` は常に PNG、`TempOriginal` は常に元バイト列。
pub fn decide_materialization(
    source: MaterializeSourceKind,
    policy: MaterializePolicy,
) -> MaterializeDecision {
    match policy {
        MaterializePolicy::OriginalFile => match source {
            MaterializeSourceKind::ImageFile | MaterializeSourceKind::OtherFile => {
                MaterializeDecision::DirectOriginal
            }
            // 合成した見開きにも動画のフレームにも、対応する元ファイルは存在しない。
            MaterializeSourceKind::ZipEntry
            | MaterializeSourceKind::PdfPage
            | MaterializeSourceKind::VideoFrame
            | MaterializeSourceKind::MergedSpread => MaterializeDecision::RefuseVirtualPage,
        },
        // 動画・音声 (`OtherFile`) はどちらの一時ポリシーでも実ファイルを渡す。
        // 数 GB を一時フォルダーへ複製する代償が、上書き保存に対する安全側の利益に
        // 見合わない (§4.3 の 2026-09-02 決定)。UI もこれを「動画ファイル」と表示する。
        MaterializePolicy::TempOriginal => match source {
            MaterializeSourceKind::OtherFile => MaterializeDecision::DirectOriginal,
            MaterializeSourceKind::ImageFile => MaterializeDecision::CopyOriginalFile,
            MaterializeSourceKind::ZipEntry => MaterializeDecision::ExtractOriginal,
            // 合成・動画フレーム・PDF ページには「編集前のバイト列」が存在しない。
            MaterializeSourceKind::PdfPage
            | MaterializeSourceKind::VideoFrame
            | MaterializeSourceKind::MergedSpread => MaterializeDecision::RenderPng,
        },
        MaterializePolicy::TempEdited => match source {
            MaterializeSourceKind::OtherFile => MaterializeDecision::DirectOriginal,
            MaterializeSourceKind::ImageFile
            | MaterializeSourceKind::ZipEntry
            | MaterializeSourceKind::PdfPage
            | MaterializeSourceKind::VideoFrame
            | MaterializeSourceKind::MergedSpread => MaterializeDecision::RenderPng,
        },
    }
}

fn normalized_pdf_render_long_edge(edge: u32) -> u32 {
    if edge == 0 { 4096 } else { edge }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FileStamp {
    modified_ns: Option<u128>,
    size: u64,
}

fn generation_file_stamp(read: &crate::pdf_loader::ReadTarget) -> Result<FileStamp, String> {
    let (id, size) = read
        .stamp
        .generation_catalog_pair()
        .ok_or_else(|| "EPUB の世代を確認できません".to_string())?;
    Ok(FileStamp {
        modified_ns: Some(u128::try_from(id).map_err(|_| "EPUB の世代 ID が不正です")?),
        size: size as u64,
    })
}

fn file_stamp(path: &Path) -> Result<FileStamp, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("対象を確認できません: {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("対象はファイルではありません: {}", path.display()));
    }
    let modified_ns = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos());
    Ok(FileStamp {
        modified_ns,
        size: metadata.len(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    source: MaterializeSource,
    policy: MaterializePolicy,
    pdf_render_long_edge: u32,
    edit_fingerprint: [u8; 32],
    raw_brightness: Option<crate::raw::RawBrightness>,
}

#[derive(Clone)]
struct CacheRecord {
    path: PathBuf,
    source_stamp: FileStamp,
    output_stamp: FileStamp,
    ai_results: Vec<crate::ai::upscale_selection::AiResultInfo>,
}

#[derive(Default)]
struct TempState {
    initialized: bool,
    next_file_list_sequence: u64,
    cache: HashMap<CacheKey, CacheRecord>,
    reserved: HashSet<PathBuf>,
    keep_paths: HashSet<PathBuf>,
}

struct MaterializerInner {
    temp_root: PathBuf,
    process_dir: PathBuf,
    generation: AtomicU64,
    state: Mutex<TempState>,
    startup_cleanup_ready: (Mutex<bool>, Condvar),
    /// Test builds own a uniquely named root and delete it with the last owner.
    /// A pid-derived name collided with roots left by earlier test processes
    /// once nextest reused the pid, and the production "never reuse an existing
    /// temp folder" rule then failed the test.
    #[cfg(test)]
    test_root: Option<tempfile::TempDir>,
}

pub struct Materializer {
    inner: Arc<MaterializerInner>,
    startup_cleanup: Option<JoinHandle<()>>,
    raw: Option<crate::raw::RawDecodeContext>,
}

impl Materializer {
    pub fn new_with_raw(raw: crate::raw::RawDecodeContext) -> Self {
        let mut materializer = Self::new();
        materializer.raw = Some(raw);
        materializer
    }

    pub fn new() -> Self {
        #[cfg(test)]
        {
            let test_root = tempfile::Builder::new()
                .prefix("mimageviewer-materializer-test-")
                .tempdir()
                .expect("create materializer test root");
            let mut materializer =
                Self::new_at(test_root.path().to_path_buf(), std::process::id(), false);
            Arc::get_mut(&mut materializer.inner)
                .expect("a fresh materializer has no other owners")
                .test_root = Some(test_root);
            return materializer;
        }

        #[cfg(not(test))]
        let temp_root = if cfg!(feature = "portable") {
            crate::data_dir::get().join("temp")
        } else {
            std::env::temp_dir().join("mimageviewer")
        };
        #[cfg(not(test))]
        {
            Self::new_at(temp_root, std::process::id(), true)
        }
    }

    #[cfg(test)]
    pub(crate) fn new_at_for_test(temp_root: PathBuf, pid: u32) -> Self {
        Self::new_at(temp_root, pid, false)
    }

    fn new_at(temp_root: PathBuf, pid: u32, start_cleanup: bool) -> Self {
        let process_dir = temp_root.join(format!("ext-{pid}"));
        let inner = Arc::new(MaterializerInner {
            temp_root: temp_root.clone(),
            process_dir,
            generation: AtomicU64::new(0),
            state: Mutex::new(TempState::default()),
            startup_cleanup_ready: (Mutex::new(!start_cleanup), Condvar::new()),
            #[cfg(test)]
            test_root: None,
        });
        let startup_cleanup = start_cleanup.then(|| {
            let cleanup_inner = Arc::clone(&inner);
            std::thread::Builder::new()
                .name("materializer-orphan-cleanup".to_string())
                .spawn(move || {
                    cleanup_startup_directories(&temp_root, pid, pid_is_alive);
                    let (ready, ready_changed) = &cleanup_inner.startup_cleanup_ready;
                    *ready.lock().unwrap_or_else(|error| error.into_inner()) = true;
                    ready_changed.notify_all();
                })
                .unwrap_or_else(|error| {
                    crate::logger::log(format!(
                        "materializer: orphan cleanup worker start failed: {error}"
                    ));
                    let (ready, ready_changed) = &inner.startup_cleanup_ready;
                    *ready.lock().unwrap_or_else(|error| error.into_inner()) = true;
                    ready_changed.notify_all();
                    std::thread::spawn(|| {})
                })
        });
        Self {
            inner,
            startup_cleanup,
            raw: None,
        }
    }

    pub fn begin_generation(&self) -> u64 {
        self.inner
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    }

    pub fn cancel_all(&self) {
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
    }

    pub fn generation_is_current(&self, generation: u64) -> bool {
        self.inner.generation.load(Ordering::Acquire) == generation
    }

    pub fn session(&self) -> MaterializeSession {
        MaterializeSession {
            inner: Arc::clone(&self.inner),
            renderer: EditRenderer::new(self.raw.clone()),
            ai_colorize_leases: crate::books::AiColorizeExportLeases::default(),
        }
    }

    /// materialize worker が停止した後に呼ぶ。終了掃除自体も worker で実行し join する。
    pub fn shutdown(&mut self) {
        self.cancel_all();
        if let Some(handle) = self.startup_cleanup.take() {
            let _ = handle.join();
        }
        let inner = Arc::clone(&self.inner);
        match std::thread::Builder::new()
            .name("materializer-exit-cleanup".to_string())
            .spawn(move || cleanup_own_process_directory(&inner))
        {
            Ok(handle) => {
                let _ = handle.join();
            }
            Err(error) => crate::logger::log(format!(
                "materializer: exit cleanup worker start failed: {error}"
            )),
        }
    }
}

impl Default for Materializer {
    fn default() -> Self {
        Self::new()
    }
}

struct EditDatabases {
    adjustment: crate::adjustment_db::AdjustmentDb,
    rotation: crate::rotation_db::RotationDb,
    mask: crate::mask_db::MaskDb,
    local_adjust: crate::local_adjust_db::LocalAdjustDb,
    conceal: crate::conceal_db::ConcealDb,
    comic: crate::comic_db::ComicDb,
    crop: crate::export_crop::CropDb,
}

impl EditDatabases {
    fn open() -> Result<Self, String> {
        Ok(Self {
            adjustment: crate::adjustment_db::AdjustmentDb::open_readonly()
                .map_err(|error| format!("補正データベースを開けません: {error}"))?,
            rotation: crate::rotation_db::RotationDb::open_readonly()
                .map_err(|error| format!("回転データベースを開けません: {error}"))?,
            mask: crate::mask_db::MaskDb::open_readonly()
                .map_err(|error| format!("消しゴムデータベースを開けません: {error}"))?,
            local_adjust: crate::local_adjust_db::LocalAdjustDb::open_readonly(
                &crate::local_adjust_db::LocalAdjustDb::db_path(),
            )
            .map_err(|error| format!("補正レイヤーデータベースを開けません: {error}"))?,
            conceal: crate::conceal_db::ConcealDb::open_readonly(
                &crate::conceal_db::ConcealDb::db_path(),
            )
            .map_err(|error| format!("隠蔽加工データベースを開けません: {error}"))?,
            comic: crate::comic_db::ComicDb::open_readonly()
                .map_err(|error| format!("注釈データベースを開けません: {error}"))?,
            crop: crate::export_crop::CropDb::open_readonly(&crate::export_crop::CropDb::db_path())
                .map_err(|error| format!("切り取りデータベースを開けません: {error}"))?,
        })
    }
}

pub struct MaterializeSession {
    inner: Arc<MaterializerInner>,
    renderer: EditRenderer,
    // The external-tool operation owns this session across all of its pages.
    ai_colorize_leases: crate::books::AiColorizeExportLeases,
}

/// Worker-only edit loading and pixel rendering, independent of temporary files,
/// materializer generations, caches, and external-process launch ownership.
pub(crate) struct EditRenderer {
    databases: Option<EditDatabases>,
    raw: Option<crate::raw::RawDecodeContext>,
}

struct LoadedPageEdits {
    snapshot: crate::books::BakedEditSnapshot,
    requires_composite: bool,
    fingerprint: [u8; 32],
}

enum LoadedMaterializePageEdits {
    Single(LoadedPageEdits),
    Spread {
        left: LoadedPageEdits,
        right: LoadedPageEdits,
    },
}

impl LoadedMaterializePageEdits {
    fn retain_ai_colorize_leases(
        &mut self,
        leases: &mut crate::books::AiColorizeExportLeases,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut retain = |edits: &mut LoadedPageEdits| {
            if crate::books::page_requests_ai_colorize(edits.snapshot.stage, &edits.snapshot.params)
                && let Some(snapshot) = &edits.snapshot.ai_colorize
            {
                edits.snapshot.ai_colorize = Some(leases.retain_snapshot(snapshot, cancel)?);
            }
            Ok(())
        };
        match self {
            Self::Single(edits) => retain(edits),
            Self::Spread { left, right } => {
                retain(left)?;
                retain(right)
            }
        }
    }

    fn fingerprint(&self) -> [u8; 32] {
        match self {
            Self::Single(edits) => edits.fingerprint,
            Self::Spread { left, right } => {
                let mut hasher = sha2::Sha256::new();
                hasher.update(b"merged-spread-edits-v1");
                hasher.update(left.fingerprint);
                hasher.update(right.fingerprint);
                hasher.finalize().into()
            }
        }
    }
}

impl MaterializeSession {
    pub fn ensure_current(&self, cancel: &AtomicBool, generation: u64) -> Result<(), String> {
        check_current(&self.inner, cancel, generation)
    }

    /// 外部ツールの 1 起動へ渡す実パスを UTF-8 BOM なし・CRLF 固定で書く。
    /// 相対パス解決を含む I/O は materialize / launch worker からだけ呼ぶ。
    pub fn create_file_list(
        &mut self,
        paths: &[PathBuf],
        cancel: &Arc<AtomicBool>,
        generation: u64,
    ) -> Result<PreparedFileList, String> {
        check_current(&self.inner, cancel, generation)?;
        // 元動画など DirectOriginal だけでも、この API 自身が初期化を完了する。
        ensure_process_directory(&self.inner)?;
        check_current(&self.inner, cancel, generation)?;
        let mut lease = reserve_file_list_path(&self.inner)?;
        write_file_list(paths, lease.file_mut()?, || {
            check_current(&self.inner, cancel, generation)
        })?;
        lease.flush()?;
        lease.finish_file_list(cancel, generation)
    }

    pub fn materialize(
        &mut self,
        request: &MaterializeRequest,
        cancel: &Arc<AtomicBool>,
        generation: u64,
    ) -> Result<PreparedMaterializedFile, String> {
        check_current(&self.inner, cancel, generation)?;

        let mut loaded_edits = if request.policy == MaterializePolicy::TempEdited {
            self.renderer.load_edits(
                &request.source,
                request.page_edits.as_ref(),
                cancel,
                &|| check_current(&self.inner, cancel, generation),
            )?
        } else {
            None
        };
        let decision = decide_materialization(request.source.source_kind(), request.policy);
        if decision == MaterializeDecision::RefuseVirtualPage {
            return Err(virtual_page_refusal_message(&request.source));
        }
        if decision == MaterializeDecision::DirectOriginal {
            let direct_path = request
                .source
                .source_path()
                .ok_or_else(|| "渡せる実ファイルがありません".to_string())?;
            std::fs::metadata(direct_path).map_err(|error| {
                format!("対象を確認できません: {}: {error}", direct_path.display())
            })?;
            return Ok(PreparedMaterializedFile::direct(direct_path.to_path_buf()));
        }
        // `MergedSpread` には単一の元ファイルが無いので stamp を採れない。**空 stamp は cache を
        // 常に miss させる** (`lookup_reusable` が `modified_ns.is_some()` を要求する)。
        // 左右 2 source の stamp を単一 source 用 cache key へ不完全に畳まず、見開きは
        // 当面つねに worker で decode・合成し直す。
        let epub_read = resolve_epub_read_target(&request.source)?;
        let source_stamp = if let Some(read) = epub_read.as_ref() {
            generation_file_stamp(read)?
        } else {
            match request.source.source_path() {
                Some(path) => file_stamp(path)?,
                None => FileStamp::default(),
            }
        };

        let edit_fingerprint = loaded_edits
            .as_ref()
            .map(LoadedMaterializePageEdits::fingerprint)
            .unwrap_or([0; 32]);
        let pdf_render_long_edge = normalized_pdf_render_long_edge(request.pdf_render_long_edge);
        let key = CacheKey {
            source: request.source.clone(),
            policy: request.policy,
            pdf_render_long_edge,
            edit_fingerprint,
            raw_brightness: request
                .source
                .has_raw_page()
                .then_some(request.raw_brightness),
        };
        ensure_process_directory(&self.inner)?;
        if let Some(record) = lookup_reusable(&self.inner, &key, source_stamp) {
            return Ok(PreparedMaterializedFile::reused(
                record.path,
                Arc::clone(&self.inner),
                record.ai_results,
            ));
        }

        // Cache hits submit no work. Only a newly rendered page pins its selected
        // model for this external-tool operation, including both spread sides.
        if let Some(edits) = &mut loaded_edits {
            edits.retain_ai_colorize_leases(&mut self.ai_colorize_leases, cancel)?;
        }
        check_current(&self.inner, cancel, generation)?;
        let desired_name = materialized_name(&request.source, decision);
        let mut lease = reserve_collision_path(&self.inner, &desired_name)?;
        let output_path = lease.path().to_path_buf();
        let mut ai_results = Vec::new();
        let mut cache_reusable = true;
        let write_result = (|| -> Result<(), String> {
            match decision {
                MaterializeDecision::CopyOriginalFile => copy_original_file(
                    &request.source,
                    lease.file_mut()?,
                    &output_path,
                    &self.inner,
                    cancel,
                    generation,
                ),
                MaterializeDecision::ExtractOriginal => write_zip_entry(
                    &request.source,
                    lease.file_mut()?,
                    &output_path,
                    &self.inner,
                    cancel,
                    generation,
                ),
                MaterializeDecision::RenderPng => {
                    let image = if let MaterializeSource::VideoFrame {
                        path,
                        target_millis,
                        user_rotation,
                    } = &request.source
                    {
                        MaterializedPixels {
                            image: decode_video_frame(path, *target_millis, *user_rotation)?,
                            ai_results: Vec::new(),
                            cache_reusable: true,
                        }
                    } else {
                        self.renderer.render_loaded(
                            &request.source,
                            loaded_edits.as_ref(),
                            pdf_render_long_edge,
                            request.raw_brightness,
                            cancel,
                            epub_read.as_ref(),
                        )?
                    };
                    check_current(&self.inner, cancel, generation)?;
                    ai_results = image.ai_results;
                    cache_reusable = image.cache_reusable;
                    let image = image.image;
                    let rgba = crate::capture::color_image_to_rgba(&image);
                    crate::capture::write_rgba_with_matte(
                        lease.file_mut()?,
                        crate::capture::CaptureFormat::Png,
                        crate::capture::JpegMatte::Black,
                        image.resolution()[0] as u32,
                        image.resolution()[1] as u32,
                        &rgba,
                    )
                }
                MaterializeDecision::DirectOriginal | MaterializeDecision::RefuseVirtualPage => {
                    unreachable!("handled above")
                }
            }
        })();
        write_result?;
        lease.flush()?;
        check_current(&self.inner, cancel, generation)?;
        let mut prepared = lease.finish(key, source_stamp)?;
        prepared.ai_results = ai_results;
        prepared.cache_reusable = cache_reusable;
        Ok(prepared)
    }

    #[cfg(test)]
    fn load_page_edits(
        &mut self,
        context: &PageEditContext,
        cancel: &Arc<AtomicBool>,
        generation: u64,
    ) -> Result<LoadedPageEdits, String> {
        self.renderer.load_page_edits(
            context,
            &MaterializeSource::File {
                path: PathBuf::from(&context.page_key),
                image_page: true,
            },
            cancel,
            &|| check_current(&self.inner, cancel, generation),
        )
    }
}

impl EditRenderer {
    pub(crate) fn new(raw: Option<crate::raw::RawDecodeContext>) -> Self {
        Self {
            databases: None,
            raw,
        }
    }

    /// Load saved edits and render pixels on the calling worker. The caller owns
    /// cancellation/supersession policy; its error is propagated without changes.
    /// Video frames are rejected by the image decode path. No clipboard matte
    /// or temporary-file encoding is applied here.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        source: &MaterializeSource,
        page_edits: Option<&MaterializePageEdits>,
        pdf_render_long_edge: u32,
        raw_brightness: crate::raw::RawBrightness,
        cancel: &Arc<AtomicBool>,
        ensure_current: &dyn Fn() -> Result<(), String>,
    ) -> Result<MaterializedPixels, String> {
        // Both sides come from the same App runtime. Scope this to one render,
        // since the reference-board renderer survives between placements.
        let _ai_hold = page_edits.map(|edits| {
            let context = match edits {
                MaterializePageEdits::Single(context) => context,
                MaterializePageEdits::Spread { left, .. } => left,
            };
            context
                .ai_runtime_init
                .trt_worker_lifecycle()
                .ai_use_tracker()
                .hold()
        });
        ensure_current()?;
        let mut edits = self.load_edits(source, page_edits, cancel, ensure_current)?;
        // A reference-board worker reuses this renderer across requests. Keep
        // leases for this render (both spread sides), never for the worker's life.
        let mut ai_colorize_leases = crate::books::AiColorizeExportLeases::default();
        if let Some(edits) = &mut edits {
            edits.retain_ai_colorize_leases(&mut ai_colorize_leases, cancel)?;
        }
        let epub_read = resolve_epub_read_target(source)?;
        let pixels = self.render_loaded(
            source,
            edits.as_ref(),
            normalized_pdf_render_long_edge(pdf_render_long_edge),
            raw_brightness,
            cancel,
            epub_read.as_ref(),
        )?;
        ensure_current()?;
        Ok(pixels)
    }

    fn load_edits(
        &mut self,
        source: &MaterializeSource,
        page_edits: Option<&MaterializePageEdits>,
        cancel: &Arc<AtomicBool>,
        ensure_current: &dyn Fn() -> Result<(), String>,
    ) -> Result<Option<LoadedMaterializePageEdits>, String> {
        Ok(match page_edits {
            Some(MaterializePageEdits::Single(context)) => {
                Some(LoadedMaterializePageEdits::Single(self.load_page_edits(
                    context,
                    source,
                    cancel,
                    ensure_current,
                )?))
            }
            Some(MaterializePageEdits::Spread { left, right }) => {
                Some(LoadedMaterializePageEdits::Spread {
                    left: self.load_page_edits(
                        left,
                        match source {
                            MaterializeSource::MergedSpread { left, .. } => left,
                            _ => return Err("見開きの元ページがありません".to_owned()),
                        },
                        cancel,
                        ensure_current,
                    )?,
                    right: self.load_page_edits(
                        right,
                        match source {
                            MaterializeSource::MergedSpread { right, .. } => right,
                            _ => return Err("見開きの元ページがありません".to_owned()),
                        },
                        cancel,
                        ensure_current,
                    )?,
                })
            }
            None => None,
        })
    }

    // External materialization needs edits for its cache key before rendering.
    // Reuse those edits and the stamp's EPUB read lease, without reloading either.
    // It also keeps its original entry/post-render checks, so it must not call
    // render() and add that wrapper's entry/post-render callback checks again.
    #[allow(clippy::too_many_arguments)]
    fn render_loaded(
        &self,
        source: &MaterializeSource,
        edits: Option<&LoadedMaterializePageEdits>,
        pdf_render_long_edge: u32,
        raw_brightness: crate::raw::RawBrightness,
        cancel: &Arc<AtomicBool>,
        epub_read: Option<&crate::pdf_loader::ReadTarget>,
    ) -> Result<MaterializedPixels, String> {
        let raw = self.raw.as_ref().map(|raw| {
            crate::raw::RawDecodeContext::new(Arc::clone(&raw.executor), raw_brightness)
        });
        render_materialize_source(
            source,
            edits,
            pdf_render_long_edge,
            cancel,
            raw.as_ref(),
            epub_read,
        )
    }

    fn load_page_edits(
        &mut self,
        context: &PageEditContext,
        source: &MaterializeSource,
        cancel: &Arc<AtomicBool>,
        ensure_current: &dyn Fn() -> Result<(), String>,
    ) -> Result<LoadedPageEdits, String> {
        ensure_current()?;
        if self.databases.is_none() {
            self.databases = Some(EditDatabases::open()?);
        }
        ensure_current()?;
        let databases = self.databases.as_ref().expect("opened above");
        let key = &context.page_key;
        let stored_params = if context.load_page_params_from_db {
            databases
                .adjustment
                .get_page_params_checked(key)
                .map_err(|error| format!("補正データを読み取れません: {error}"))?
        } else {
            None
        };
        let (params, creative_lut) = baked_params_and_lut(context, stored_params);
        ensure_current()?;
        let rotation = databases
            .rotation
            .get_key_checked(key)
            .map_err(|error| format!("回転データを読み取れません: {error}"))?
            .unwrap_or(crate::rotation_db::Rotation::None);
        ensure_current()?;
        let erase_raw = databases
            .mask
            .get_full_checked(key)
            .map_err(|error| format!("消しゴムデータを読み取れません: {error}"))?;
        ensure_current()?;
        let local_adjust = databases
            .local_adjust
            .get_layers_checked(key)
            .map_err(|error| format!("補正レイヤーを読み取れません: {error}"))?
            .filter(|layers| !layers.is_empty())
            // v3.4.0 の master で BakedEditSnapshot::local_adjust が Arc 化された
            // (合成側で clone を避けるため)。ここも合わせる。
            .map(std::sync::Arc::new);
        ensure_current()?;
        let conceal_raw = databases
            .conceal
            .get_full_checked(key)
            .map_err(|error| format!("隠蔽加工データを読み取れません: {error}"))?;
        ensure_current()?;
        let comic_objects = databases
            .comic
            .get_checked(key)
            .map_err(|error| format!("注釈データを読み取れません: {error}"))?
            .filter(|objects| !objects.is_empty());
        ensure_current()?;
        let export_crop = databases
            .crop
            .get_checked(key)
            .map_err(|error| format!("切り取りデータを読み取れません: {error}"))?;
        ensure_current()?;

        let requires_composite = crate::books::page_requires_full_composite(
            &params,
            rotation,
            conceal_raw.is_some(),
            erase_raw.is_some(),
            local_adjust.is_some(),
            comic_objects.is_some(),
            export_crop.is_some(),
            context.stage,
        );
        // AI を通す気があるかは 1 か所で決め、**出力の同一性と実行の両方**がその答えを使う。
        // 別々に綴ると、設定を変えたのに前の出力が再利用される (v3.5.0 レビュー R05)。
        let mut ai_materials = context.ai_materials.clone().filter(|materials| {
            crate::books::stage_requests_ai(context.stage, &params, materials.policy.feature_mode)
        });
        let dimension_ai_policy = ai_materials
            .as_ref()
            .filter(|materials| {
                crate::books::stage_requests_dimension_ai(
                    context.stage,
                    &params,
                    materials.policy.feature_mode,
                )
            })
            .map(|materials| materials.policy);
        let selection_digest = if let Some(materials) = &mut ai_materials
            && dimension_ai_policy.is_some()
        {
            let request = params.upscale_request();
            if matches!(
                request,
                crate::ai::upscale_selection::UpscaleRequest::SelectSlot(_)
            ) {
                materials.canonical_dims = match source {
                    MaterializeSource::PdfPage {
                        pdf_path,
                        page_num,
                        password,
                    } => Some(crate::pdf_loader::page_upscale_selection_dims(
                        pdf_path,
                        *page_num,
                        password.as_deref(),
                        cancel,
                    )?),
                    _ => None,
                };
            }
            let admitted = materials
                .selection
                .admit(request, materials.canonical_dims, cancel)
                .ok_or_else(|| "実体化をキャンセルしました".to_owned())?;
            let digest = admitted.selection_digest();
            if let Some(snapshot) = admitted.snapshot {
                materials.selection =
                    crate::ai::upscale_slots::UpscaleSelectionAdmission::Ready(snapshot);
            }
            digest
        } else {
            None
        };
        let manga_snapshot = if let Some(materials) = &mut ai_materials
            && dimension_ai_policy.is_some()
        {
            let snapshot = materials
                .manga
                .admit(&params, materials.policy.feature_mode, cancel)
                .ok_or_else(|| "実体化をキャンセルしました".to_owned())?;
            materials.manga = crate::mangajanai_addon::AdmissionSnapshot::Ready(snapshot.clone());
            Some(snapshot.models)
        } else {
            None
        };
        // The service owns admission: resolve Checking once, then use this same
        // immutable availability for both the cache key and the composition.
        let ai_colorize =
            crate::books::book_ai_colorize_snapshot(context.stage, &params, ai_materials.as_ref())
                .map(|snapshot| snapshot.resolve(cancel))
                .transpose()?;
        let fingerprint = edit_fingerprint(
            &params,
            rotation,
            erase_raw.as_ref(),
            local_adjust.as_deref(),
            conceal_raw.as_ref(),
            &context.conceal_preset,
            comic_objects.as_ref(),
            export_crop.as_ref(),
            context.erase_mono_tolerance,
            context.comic_source_dims,
            context.stage,
            dimension_ai_policy,
            manga_snapshot.as_deref(),
            ai_colorize
                .as_ref()
                .and_then(|snapshot| snapshot.availability())
                .map(|availability| &availability.kind),
            selection_digest,
        )?;

        let conceal = conceal_raw.map(|(bitmap, shapes, size)| crate::books::BookConcealSnapshot {
            mask: crate::books::BookMaskSnapshot {
                bitmap,
                shapes,
                size,
            },
            preset: context.conceal_preset.clone(),
        });
        // AI 段。runtime を用意できなくても**ここでは失敗にしない** — 寸法が対象外で AI を
        // 通さないページまで書き出せなくなる (レビュー N03)。実際に通すと決まった時点で
        // runner が失敗にする (レビュー R14)。
        let ai = match ai_materials {
            Some(materials) if dimension_ai_policy.is_some() => {
                Some(crate::books::book_ai_snapshot(
                    materials,
                    Arc::clone(&context.ai_runtime_init),
                    params.clone(),
                ))
            }
            _ => None,
        };
        let erase = erase_raw.map(|(bitmap, shapes, size)| {
            let runtime_init = Arc::clone(&context.ai_runtime_init);
            let manager = Arc::clone(&context.ai_model_manager);
            let mono_tolerance = context.erase_mono_tolerance;
            let run: crate::books::BookEraseRunner =
                Box::new(move |base, bitmap, shapes, cancel| {
                    let runtime = match runtime_init
                        .wait_terminal_while(|| !cancel.load(Ordering::Acquire))
                    {
                        crate::ai::runtime::AiRuntimeInitWait::Ready(runtime) => Some(runtime),
                        crate::ai::runtime::AiRuntimeInitWait::Failed(error) => {
                            crate::logger::log(format!(
                                "materializer: erase AI runtime unavailable; using diffusion fallback: {error}"
                            ));
                            None
                        }
                        crate::ai::runtime::AiRuntimeInitWait::Cancelled => {
                            return Err("消しゴム処理をキャンセルしました".to_owned());
                        }
                    };
                    let result = crate::ui_erase::erase_from_saved_mask(
                        runtime.as_ref(),
                        &manager,
                        base,
                        bitmap,
                        shapes,
                        mono_tolerance,
                        cancel,
                        "materializer-composite",
                    )?;
                    Ok(crate::books::BookEraseResult {
                        image: result.image,
                        used_diffusion_fallback: result.used_diffusion_fallback,
                    })
                });
            crate::books::BookEraseSnapshot {
                mask: crate::books::BookMaskSnapshot {
                    bitmap,
                    shapes,
                    size,
                },
                run,
            }
        });
        ensure_current()?;
        let comic = if let Some(objects) = comic_objects {
            ensure_current()?;
            let fonts = crate::comic_overlay::load_comic_fonts_for(&objects)
                .ok_or_else(|| "テキスト注釈用フォントを読み取れません".to_string())?;
            ensure_current()?;
            Some(crate::books::BookComicSnapshot {
                objects,
                fonts: Arc::new(fonts),
                stamp_cache: HashMap::new(),
            })
        } else {
            None
        };
        Ok(LoadedPageEdits {
            snapshot: crate::books::BakedEditSnapshot {
                params,
                rotation,
                conceal,
                erase,
                local_adjust,
                comic,
                comic_source_dims: context.comic_source_dims,
                export_crop,
                crop_legacy_writeback: None,
                format: crate::capture::CaptureFormat::Png,
                jpeg_matte: crate::capture::JpegMatte::Black,
                stage: context.stage,
                creative_lut,
                ai,
                ai_colorize,
            },
            requires_composite,
            fingerprint,
        })
    }
}

fn resolve_epub_read_target(
    source: &MaterializeSource,
) -> Result<Option<crate::pdf_loader::ReadTarget>, String> {
    if let MaterializeSource::PdfPage { pdf_path, .. } = source {
        if pdf_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
        {
            return crate::pdf_loader::resolve_read_target(pdf_path)
                .map(Some)
                .map_err(|error| format!("EPUB を読み取れません: {error:?}"));
        }
    }
    Ok(None)
}

fn virtual_page_refusal_message(source: &MaterializeSource) -> String {
    match source {
        MaterializeSource::ZipEntry { .. } => "圧縮ファイル内のページには元のファイルがありません。書き出してから編集してください (フルスクリーンで Ctrl+E)".to_string(),
        MaterializeSource::PdfPage { .. } => "PDF 内のページには元のファイルがありません。書き出してから編集してください (フルスクリーンで Ctrl+E)".to_string(),
        MaterializeSource::File { .. } => "元のファイルを渡せません".to_string(),
        MaterializeSource::VideoFrame { .. } | MaterializeSource::MergedSpread { .. } => {
            "見開きの合成と動画のフレームには元のファイルがありません。「一時ファイル」を渡す設定にしてください".to_string()
        }
    }
}

/// 動画の 1 フレームを原寸で decode する。
///
/// クリップボードコピーと <kbd>Ctrl+S</kbd> が使うのと**同じ helper**
/// ([`crate::video::screenshot::capture_frame`])。再生用デコーダとは別の FFmpeg input を
/// 開き、向き情報も適用済みの RGBA を返す。ここは実体化ワーカーなので UI を止めない。
fn decode_video_frame(
    path: &Path,
    target_millis: u64,
    user_rotation: crate::rotation_db::Rotation,
) -> Result<egui::ColorImage, String> {
    let frame = crate::video::screenshot::capture_frame(
        path,
        target_millis as f64 / 1000.0,
        user_rotation,
    )?;
    let width = frame.width as usize;
    let height = frame.height as usize;
    if width == 0 || height == 0 || frame.rgba.len() != width * height * 4 {
        return Err("動画フレームのサイズが不正です".to_string());
    }
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [width, height],
        &frame.rgba,
    ))
}

/// 元ファイルの中身を一時ファイルへ流す。**全部読んでから書かない**。
/// 数百 MB の RAW / TIFF でもメモリを積まず、途中でキャンセルも効く。
fn copy_original_file(
    source: &MaterializeSource,
    file: &mut std::fs::File,
    path: &Path,
    inner: &MaterializerInner,
    cancel: &Arc<AtomicBool>,
    generation: u64,
) -> Result<(), String> {
    let MaterializeSource::File {
        path: source_path, ..
    } = source
    else {
        return Err("実ファイルではありません".to_string());
    };
    let mut reader = std::fs::File::open(source_path).map_err(|error| {
        format!(
            "元ファイルを読み取れません: {}: {error}",
            source_path.display()
        )
    })?;
    use std::io::{Read as _, Write as _};
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        check_current(inner, cancel, generation)?;
        let read = reader.read(&mut buffer).map_err(|error| {
            format!(
                "元ファイルを読み取れません: {}: {error}",
                source_path.display()
            )
        })?;
        if read == 0 {
            return Ok(());
        }
        file.write_all(&buffer[..read]).map_err(|error| {
            format!("一時ファイルを書き込めません: {}: {error}", path.display())
        })?;
    }
}

#[derive(Debug)]
pub(crate) struct MaterializedPixels {
    pub(crate) image: egui::ColorImage,
    pub(crate) ai_results: Vec<crate::ai::upscale_selection::AiResultInfo>,
    cache_reusable: bool,
}
impl std::ops::Deref for MaterializedPixels {
    type Target = egui::ColorImage;
    fn deref(&self) -> &Self::Target {
        &self.image
    }
}

fn render_materialize_source(
    source: &MaterializeSource,
    edits: Option<&LoadedMaterializePageEdits>,
    pdf_render_long_edge: u32,
    cancel: &Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
) -> Result<MaterializedPixels, String> {
    match source {
        MaterializeSource::MergedSpread { left, right, .. } => {
            let (left_edits, right_edits) = match edits {
                Some(LoadedMaterializePageEdits::Spread { left, right }) => {
                    (Some(left), Some(right))
                }
                Some(LoadedMaterializePageEdits::Single(_)) => {
                    return Err("見開きに単ページの編集情報が渡されました".to_string());
                }
                None => (None, None),
            };
            let left =
                render_materialize_page(left, left_edits, pdf_render_long_edge, cancel, raw, None)?;
            let right = render_materialize_page(
                right,
                right_edits,
                pdf_render_long_edge,
                cancel,
                raw,
                None,
            )?;
            let image = crate::capture::combine_spread_color_images(&left, &right)?;
            let cache_reusable = left.cache_reusable && right.cache_reusable;
            let mut ai_results = left.ai_results;
            ai_results.extend(right.ai_results);
            Ok(MaterializedPixels {
                image,
                ai_results,
                cache_reusable,
            })
        }
        _ => {
            let edits = match edits {
                Some(LoadedMaterializePageEdits::Single(edits)) => Some(edits),
                Some(LoadedMaterializePageEdits::Spread { .. }) => {
                    return Err("単ページに見開きの編集情報が渡されました".to_string());
                }
                None => None,
            };
            render_materialize_page(source, edits, pdf_render_long_edge, cancel, raw, epub_read)
        }
    }
}

fn render_materialize_page(
    source: &MaterializeSource,
    edits: Option<&LoadedPageEdits>,
    pdf_render_long_edge: u32,
    cancel: &Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
) -> Result<MaterializedPixels, String> {
    let source = composite_source(source)?;
    let image = crate::books::decode_composite_source_for_materialization_with_target(
        &source,
        pdf_render_long_edge,
        Arc::clone(cancel),
        raw,
        epub_read,
    )?;
    match edits {
        Some(edits) if edits.requires_composite => {
            crate::books::compose_book_page_for_materialization(
                image,
                &edits.snapshot,
                Arc::clone(cancel),
            )
            .map(|result| MaterializedPixels {
                image: result.image,
                cache_reusable: ai_colorize_output_reusable(&edits.snapshot, result.info),
                ai_results: vec![result.info],
            })
        }
        _ => Ok(MaterializedPixels {
            image,
            ai_results: Vec::new(),
            cache_reusable: true,
        }),
    }
}

fn ai_colorize_output_reusable(
    edits: &crate::books::BakedEditSnapshot,
    info: crate::ai::upscale_selection::AiResultInfo,
) -> bool {
    // A Ready key cannot name an output that lost colorization after admission.
    // The current handoff and its notes still succeed; only future reuse is denied.
    !(info.ai_colorize_skipped
        && edits
            .ai_colorize
            .as_ref()
            .and_then(|snapshot| snapshot.availability())
            .is_some_and(|availability| {
                availability.kind == crate::final_composite::AiColorizeAvailabilityKind::Ready
            }))
}

fn composite_source(source: &MaterializeSource) -> Result<crate::books::CompositeSource, String> {
    Ok(match source {
        MaterializeSource::File {
            path,
            image_page: true,
        } => crate::books::CompositeSource::File { path: path.clone() },
        MaterializeSource::ZipEntry {
            zip_path,
            entry_name,
            ..
        } => crate::books::CompositeSource::ZipEntry {
            zip_path: zip_path.clone(),
            entry_name: entry_name.clone(),
        },
        MaterializeSource::PdfPage {
            pdf_path,
            page_num,
            password,
        } => crate::books::CompositeSource::PdfPage {
            pdf_path: pdf_path.clone(),
            page_num: *page_num,
            password: password.clone(),
        },
        MaterializeSource::File {
            image_page: false, ..
        } => return Err("この実ファイルは画像として実体化できません".to_string()),
        MaterializeSource::VideoFrame { .. } | MaterializeSource::MergedSpread { .. } => {
            return Err("この対象は画像 decode 経路へ渡せません".to_string());
        }
    })
}

fn write_zip_entry(
    source: &MaterializeSource,
    file: &mut std::fs::File,
    path: &Path,
    inner: &MaterializerInner,
    cancel: &Arc<AtomicBool>,
    generation: u64,
) -> Result<(), String> {
    let MaterializeSource::ZipEntry {
        zip_path,
        entry_name,
        ..
    } = source
    else {
        return Err("ZIP エントリではありません".to_string());
    };
    let bytes = crate::zip_loader::read_entry_bytes(zip_path, entry_name)
        .map_err(|error| format!("ZIP 内画像を読み取れません: {entry_name}: {error}"))?;
    check_current(inner, cancel, generation)?;
    use std::io::Write as _;
    for chunk in bytes.chunks(1024 * 1024) {
        check_current(inner, cancel, generation)?;
        file.write_all(chunk).map_err(|error| {
            format!("一時ファイルを書き込めません: {}: {error}", path.display())
        })?;
    }
    Ok(())
}

fn materialized_name(source: &MaterializeSource, decision: MaterializeDecision) -> String {
    let original = source.original_name();
    // 再エンコードしない出力は元の名前と拡張子のまま渡す。ツールのタイトルバーにも
    // 「名前を付けて保存」にも、利用者が知っている名前が出る。
    if matches!(
        decision,
        MaterializeDecision::CopyOriginalFile | MaterializeDecision::ExtractOriginal
    ) {
        return crate::books::sanitize_materialized_basename(&original, "page");
    }
    let stem = Path::new(&original)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".to_string());
    format!(
        "{}.png",
        crate::books::sanitize_materialized_basename(&stem, "page")
    )
}

fn ensure_process_directory(inner: &MaterializerInner) -> Result<(), String> {
    let (startup_ready, startup_changed) = &inner.startup_cleanup_ready;
    let mut ready = startup_ready
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    while !*ready {
        ready = startup_changed
            .wait(ready)
            .unwrap_or_else(|error| error.into_inner());
    }
    drop(ready);
    let mut state = inner
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if state.initialized {
        return validate_real_directory(&inner.process_dir, "一時フォルダー");
    }
    std::fs::create_dir_all(&inner.temp_root).map_err(|error| {
        format!(
            "一時ファイルの親フォルダーを作成できません: {}: {error}",
            inner.temp_root.display()
        )
    })?;
    validate_real_directory(&inner.temp_root, "一時ファイルの親フォルダー")?;
    std::fs::create_dir(&inner.process_dir).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            format!(
                "既存の一時フォルダーは安全のため再利用しません: {}",
                inner.process_dir.display()
            )
        } else {
            format!(
                "一時フォルダーを作成できません: {}: {error}",
                inner.process_dir.display()
            )
        }
    })?;
    validate_real_directory(&inner.process_dir, "一時フォルダー")?;
    state.initialized = true;
    Ok(())
}

fn reserve_collision_path(
    inner: &Arc<MaterializerInner>,
    desired_name: &str,
) -> Result<PendingTempLease, String> {
    validate_real_directory(&inner.process_dir, "一時フォルダー")?;
    let desired = Path::new(desired_name);
    let stem = desired
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "page".to_string());
    let extension = desired
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned());
    let mut state = inner
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    for sequence in 0..10_000u32 {
        let name = if sequence == 0 {
            desired_name.to_string()
        } else if let Some(extension) = &extension {
            format!("{stem}-{sequence}.{extension}")
        } else {
            format!("{stem}-{sequence}")
        };
        let path = inner.process_dir.join(name);
        if let Some(lease) = try_reserve_temp_path(inner, &mut state, path)? {
            return Ok(lease);
        }
    }
    Err("一時ファイル名の連番が上限に達しました".to_string())
}

fn reserve_file_list_path(inner: &Arc<MaterializerInner>) -> Result<PendingTempLease, String> {
    validate_real_directory(&inner.process_dir, "一時フォルダー")?;
    let mut state = inner
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    for _ in 0..10_000 {
        let sequence = state.next_file_list_sequence;
        state.next_file_list_sequence = sequence
            .checked_add(1)
            .ok_or_else(|| "一時リストファイル名の連番が上限に達しました".to_string())?;
        let path = inner.process_dir.join(format!("file-list-{sequence}.txt"));
        if let Some(lease) = try_reserve_temp_path(inner, &mut state, path)? {
            return Ok(lease);
        }
    }
    Err("一時リストファイル名の連番が上限に達しました".to_string())
}

fn try_reserve_temp_path(
    inner: &Arc<MaterializerInner>,
    state: &mut TempState,
    path: PathBuf,
) -> Result<Option<PendingTempLease>, String> {
    if state.reserved.contains(&path) {
        return Ok(None);
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => {
            state.reserved.insert(path.clone());
            Ok(Some(PendingTempLease {
                path,
                inner: Arc::clone(inner),
                file: Some(file),
                active: true,
            }))
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(error) => Err(format!(
            "一時ファイルを予約できません: {}: {error}",
            path.display()
        )),
    }
}

fn write_file_list(
    paths: &[PathBuf],
    writer: &mut impl std::io::Write,
    mut ensure_current: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    for path in paths {
        ensure_current()?;
        // 元の OsStr を先に厳密検査する。absolute も canonicalize / lossy 変換しない。
        validate_file_list_path(path)?;
        let absolute = if path.is_absolute() {
            path.clone()
        } else {
            std::path::absolute(path)
                .map_err(|error| format!("リストのパスを絶対パスにできません: {error}"))?
        };
        let text = validate_file_list_path(&absolute)?;
        writer
            .write_all(text.as_bytes())
            .and_then(|()| writer.write_all(b"\r\n"))
            .map_err(|error| format!("一時リストファイルを書き込めません: {error}"))?;
        ensure_current()?;
    }
    ensure_current()
}

fn validate_file_list_path(path: &Path) -> Result<&str, String> {
    let text = path
        .to_str()
        .ok_or_else(|| "リストへ渡すパスは Unicode で表現できません".to_string())?;
    if text.contains(['\r', '\n', '\0']) {
        return Err("リストへ渡すパスに CR / LF / NUL が含まれています".to_string());
    }
    Ok(text)
}

fn delete_request_owned_file(inner: &MaterializerInner, path: &Path) {
    // reserved を持ったまま削除する。先に予約を返すと、別 request が同名を
    // create_new した直後に旧 request の Drop がその新ファイルを消し得る。
    let mut state = inner
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let _ = std::fs::remove_file(path);
    state.reserved.remove(path);
}

/// `create_new` で確保した request-owned path。`finish` より前のどの `?` でも、
/// この要求が作った placeholder/output だけを削除して予約を返す。
struct PendingTempLease {
    path: PathBuf,
    inner: Arc<MaterializerInner>,
    file: Option<std::fs::File>,
    active: bool,
}

impl PendingTempLease {
    fn path(&self) -> &Path {
        &self.path
    }

    fn file_mut(&mut self) -> Result<&mut std::fs::File, String> {
        self.file
            .as_mut()
            .ok_or_else(|| "一時ファイルの所有権は既に移動済みです".to_string())
    }

    fn flush(&mut self) -> Result<(), String> {
        use std::io::Write as _;
        let path = self.path.clone();
        self.file_mut()?
            .flush()
            .map_err(|error| format!("一時ファイルを書き込めません: {}: {error}", path.display()))
    }

    fn finish(
        mut self,
        key: CacheKey,
        source_stamp: FileStamp,
    ) -> Result<PreparedMaterializedFile, String> {
        drop(self.file.take());
        // Windows では最終書込時刻が handle close で確定し得る。cache record は
        // close 後に取得した stamp だけを保持する。
        let output_stamp = file_stamp(&self.path)?;
        self.active = false;
        Ok(PreparedMaterializedFile::created(
            self.path.clone(),
            Arc::clone(&self.inner),
            key,
            source_stamp,
            output_stamp,
        ))
    }

    fn finish_file_list(
        mut self,
        cancel: &AtomicBool,
        generation: u64,
    ) -> Result<PreparedFileList, String> {
        drop(self.file.take());
        check_current(&self.inner, cancel, generation)?;
        self.active = false;
        Ok(PreparedFileList {
            file: PreparedMaterializedFile {
                ai_results: Vec::new(),
                cache_reusable: false,
                path: self.path.clone(),
                original: false,
                ownership: PreparedOwnership::RequestOwnedArtifact {
                    inner: Arc::clone(&self.inner),
                },
            },
        })
    }
}

impl Drop for PendingTempLease {
    fn drop(&mut self) {
        drop(self.file.take());
        if self.active {
            delete_request_owned_file(&self.inner, &self.path);
        }
    }
}

fn lookup_reusable(
    inner: &MaterializerInner,
    key: &CacheKey,
    source_stamp: FileStamp,
) -> Option<CacheRecord> {
    let mut state = inner
        .state
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let record = state.cache.get(key)?.clone();
    let valid = source_stamp.modified_ns.is_some()
        && record.source_stamp.modified_ns.is_some()
        && record.output_stamp.modified_ns.is_some()
        && record.source_stamp == source_stamp
        && file_stamp(&record.path)
            .ok()
            .is_some_and(|stamp| stamp.modified_ns.is_some() && stamp == record.output_stamp);
    if valid {
        Some(record)
    } else {
        state.cache.remove(key);
        None
    }
}

pub struct PreparedMaterializedFile {
    pub ai_results: Vec<crate::ai::upscale_selection::AiResultInfo>,
    cache_reusable: bool,
    path: PathBuf,
    original: bool,
    ownership: PreparedOwnership,
}

/// 再利用 cache を持たない要求所有のリスト。spawn 成功時だけ process 所有へ移す。
pub struct PreparedFileList {
    file: PreparedMaterializedFile,
}

impl PreparedFileList {
    pub fn path(&self) -> &Path {
        self.file.path()
    }

    pub fn transfer_to_process_directory(&mut self, keep_temp: bool) {
        self.file.transfer_to_process_directory(keep_temp);
    }
}

enum PreparedOwnership {
    Direct,
    /// Cache hit は既に process directory ownership へ移ったファイルを借りる。
    ProcessOwnedReuse {
        inner: Arc<MaterializerInner>,
    },
    RequestOwned {
        inner: Arc<MaterializerInner>,
        cache_key: CacheKey,
        source_stamp: FileStamp,
        output_stamp: FileStamp,
    },
    /// リストなど 1 起動専用の成果物。画像 cache key / stamp を持たず、再利用しない。
    RequestOwnedArtifact {
        inner: Arc<MaterializerInner>,
    },
    Transferred,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TempOwnershipStage {
    Direct,
    ProcessOwned,
    RequestOwned,
    Transferred,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TempOwnershipEvent {
    LaunchSucceeded,
    RequestDropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TempOwnershipTransition {
    Retain,
    TransferToProcess,
    DeleteRequestFile,
}

fn temp_ownership_transition(
    stage: TempOwnershipStage,
    event: TempOwnershipEvent,
) -> TempOwnershipTransition {
    match (stage, event) {
        (TempOwnershipStage::RequestOwned, TempOwnershipEvent::LaunchSucceeded) => {
            TempOwnershipTransition::TransferToProcess
        }
        (TempOwnershipStage::RequestOwned, TempOwnershipEvent::RequestDropped) => {
            TempOwnershipTransition::DeleteRequestFile
        }
        _ => TempOwnershipTransition::Retain,
    }
}

impl PreparedOwnership {
    fn stage(&self) -> TempOwnershipStage {
        match self {
            Self::Direct => TempOwnershipStage::Direct,
            Self::ProcessOwnedReuse { .. } => TempOwnershipStage::ProcessOwned,
            Self::RequestOwned { .. } | Self::RequestOwnedArtifact { .. } => {
                TempOwnershipStage::RequestOwned
            }
            Self::Transferred => TempOwnershipStage::Transferred,
        }
    }
}

impl PreparedMaterializedFile {
    fn direct(path: PathBuf) -> Self {
        Self {
            path,
            original: true,
            ownership: PreparedOwnership::Direct,
            ai_results: Vec::new(),
            cache_reusable: false,
        }
    }

    fn reused(
        path: PathBuf,
        inner: Arc<MaterializerInner>,
        ai_results: Vec<crate::ai::upscale_selection::AiResultInfo>,
    ) -> Self {
        Self {
            path,
            original: false,
            ownership: PreparedOwnership::ProcessOwnedReuse { inner },
            ai_results,
            cache_reusable: true,
        }
    }

    fn created(
        path: PathBuf,
        inner: Arc<MaterializerInner>,
        key: CacheKey,
        source_stamp: FileStamp,
        output_stamp: FileStamp,
    ) -> Self {
        Self {
            path,
            original: false,
            ai_results: Vec::new(),
            cache_reusable: true,
            ownership: PreparedOwnership::RequestOwned {
                inner,
                cache_key: key,
                source_stamp,
                output_stamp,
            },
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_original(&self) -> bool {
        self.original
    }

    /// 外部アプリへの spawn / Invoke が成功した直後に呼ぶ。
    pub fn transfer_to_process_directory(&mut self, keep_temp: bool) {
        debug_assert_ne!(
            temp_ownership_transition(self.ownership.stage(), TempOwnershipEvent::LaunchSucceeded,),
            TempOwnershipTransition::DeleteRequestFile
        );
        let ownership = std::mem::replace(&mut self.ownership, PreparedOwnership::Transferred);
        match ownership {
            PreparedOwnership::Direct | PreparedOwnership::Transferred => return,
            PreparedOwnership::ProcessOwnedReuse { inner } => {
                if keep_temp {
                    inner
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .keep_paths
                        .insert(self.path.clone());
                }
            }
            PreparedOwnership::RequestOwned {
                inner,
                cache_key,
                source_stamp,
                output_stamp,
            } => {
                let mut state = inner
                    .state
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if self.cache_reusable
                    && source_stamp.modified_ns.is_some()
                    && output_stamp.modified_ns.is_some()
                {
                    state.cache.insert(
                        cache_key,
                        CacheRecord {
                            path: self.path.clone(),
                            ai_results: self.ai_results.clone(),
                            source_stamp,
                            output_stamp,
                        },
                    );
                }
                state.reserved.remove(&self.path);
                if keep_temp {
                    state.keep_paths.insert(self.path.clone());
                }
            }
            PreparedOwnership::RequestOwnedArtifact { inner } => {
                let mut state = inner
                    .state
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                state.reserved.remove(&self.path);
                if keep_temp {
                    state.keep_paths.insert(self.path.clone());
                }
            }
        }
    }
}

impl Drop for PreparedMaterializedFile {
    fn drop(&mut self) {
        if temp_ownership_transition(self.ownership.stage(), TempOwnershipEvent::RequestDropped)
            == TempOwnershipTransition::DeleteRequestFile
            && let PreparedOwnership::RequestOwned { inner, .. }
            | PreparedOwnership::RequestOwnedArtifact { inner } = &self.ownership
        {
            delete_request_owned_file(inner, &self.path);
        }
    }
}

fn check_current(
    inner: &MaterializerInner,
    cancel: &AtomicBool,
    generation: u64,
) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) || inner.generation.load(Ordering::Acquire) != generation {
        Err("外部ツールの準備をキャンセルしました".to_string())
    } else {
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
/// 同じ出力になる要求を同じ値へ畳む指紋。
///
/// **段も含める。** 同じ編集内容でも、どこまで焼いたかで出力が違う。含めないと
/// 「AI まで」で作った一時ファイルが「編集まで」の要求へ再利用される。
fn edit_fingerprint(
    params: &crate::adjustment::AdjustParams,
    rotation: crate::rotation_db::Rotation,
    erase: Option<&(Vec<bool>, Vec<crate::mask_db::Shape>, [usize; 2])>,
    local_adjust: Option<&Vec<local_adjust_core::LocalAdjustmentLayer>>,
    conceal: Option<&(Vec<bool>, Vec<crate::mask_db::Shape>, [usize; 2])>,
    conceal_preset: &crate::conceal::ConcealPreset,
    comic: Option<&Vec<comic_core::AnnotationObject>>,
    crop: Option<&crate::export_crop::CropSettings>,
    erase_mono_tolerance: u8,
    comic_source_dims: Option<[usize; 2]>,
    stage: crate::bake_stage::BakeStage,
    // `ai_policy` は AI 段が実際に使う設定。段が AI へ届かないときだけ `None`。
    // 出力を変える値がここに入っていないと、設定を変えた後も同じ key に当たって前の
    // 出力を渡してしまう (v3.5.0 レビュー R05)。
    ai_policy: Option<crate::books::BookAiPolicy>,
    manga_snapshot: Option<&crate::mangajanai_addon::Snapshot>,
    ai_colorize_kind: Option<&crate::final_composite::AiColorizeAvailabilityKind>,
    selection_digest: Option<u64>,
) -> Result<[u8; 32], String> {
    let mut digest = sha2::Sha256::new();
    let missing = crate::mangajanai_addon::Snapshot {
        generation: 0,
        state: crate::mangajanai_addon::InstallationState::Missing,
    };
    let ai_policy = ai_policy.map(|policy| {
        let mut limits = crate::ai::upscale_selection::relevant_size_limits(
            policy.feature_mode,
            params,
            policy.upscale_limit,
            policy.manga_upscale_limit,
            policy.denoise_limit,
            manga_snapshot.unwrap_or(&missing),
        );
        limits.selection_digest = selection_digest;
        (policy.feature_mode, policy.transparent_bg_mode, limits)
    });
    for (domain, value) in [
        (
            "params",
            serde_json::to_vec(params.output_cache_params().as_ref()),
        ),
        ("rotation", serde_json::to_vec(&rotation.degrees())),
        ("erase", serde_json::to_vec(&erase)),
        ("local_adjust", serde_json::to_vec(&local_adjust)),
        ("conceal", serde_json::to_vec(&conceal)),
        ("conceal_preset", serde_json::to_vec(conceal_preset)),
        ("comic", serde_json::to_vec(&comic)),
        ("crop", serde_json::to_vec(&crop)),
        (
            "erase_mono_tolerance",
            serde_json::to_vec(&erase_mono_tolerance),
        ),
        ("comic_source_dims", serde_json::to_vec(&comic_source_dims)),
        ("stage", serde_json::to_vec(&stage)),
        ("ai_policy", serde_json::to_vec(&ai_policy)),
    ] {
        let value = value.map_err(|error| format!("編集状態を検証できません: {error}"))?;
        digest.update((domain.len() as u32).to_le_bytes());
        digest.update(domain.as_bytes());
        digest.update((value.len() as u64).to_le_bytes());
        digest.update(value);
    }
    if params.manga_overlay().is_some()
        && let Some(snapshot) = manga_snapshot
    {
        digest.update(b"mangajanai_availability");
        digest.update(
            serde_json::to_vec(&crate::ai::upscale_selection::availability(snapshot))
                .map_err(|e| e.to_string())?,
        );
    }
    if crate::books::page_requests_ai_colorize(stage, params) {
        digest.update(b"sana_colorize_availability");
        digest.update(serde_json::to_vec(&ai_colorize_kind).map_err(|e| e.to_string())?);
    }
    Ok(digest.finalize().into())
}

fn cleanup_own_process_directory(inner: &MaterializerInner) {
    let keep_paths = {
        let state = inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if !state.initialized {
            return;
        }
        state.keep_paths.clone()
    };
    if let Err(error) = validate_real_directory(&inner.process_dir, "一時フォルダー") {
        crate::logger::log(format!(
            "materializer: exit cleanup refused process directory path={} error={error}",
            inner.process_dir.display()
        ));
        return;
    }
    let Ok(entries) = std::fs::read_dir(&inner.process_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if keep_paths.contains(&path) {
            continue;
        }
        let result = remove_tree_without_following_links(&path);
        if let Err(error) = result {
            crate::logger::log(format!(
                "materializer: exit cleanup failed path={} error={error}",
                path.display()
            ));
        }
    }
    let _ = std::fs::remove_dir(&inner.process_dir);
}

fn orphan_pid(name: &str) -> Option<(u32, bool)> {
    if let Some(id) = name.strip_prefix("ext-") {
        return id.parse().ok().map(|pid| (pid, false));
    }
    let (pid, nonce) = name.strip_prefix("epub-")?.split_once('-')?;
    if nonce.is_empty() {
        return None;
    }
    pid.parse().ok().map(|pid| (pid, true))
}

/// Shared root for disposable EPUB conversions. Each conversion owns a distinct
/// `epub-<pid>-<nonce>` child; startup cleanup recognizes dead owners.
pub(crate) fn epub_temp_root() -> PathBuf {
    if cfg!(feature = "portable") {
        crate::data_dir::get().join("temp")
    } else {
        std::env::temp_dir().join("mimageviewer")
    }
}

/// Remove work directories left by a crashed sibling-PDF save. The worker output
/// lives in the data directory; only dead PID owners are eligible for cleanup.
pub(crate) fn cleanup_epub_sibling_work_startup(data_dir: &Path) {
    cleanup_startup_directories(
        &data_dir.join("epub_sibling_work"),
        std::process::id(),
        pid_is_alive,
    );
}

fn startup_cleanup_candidates<I, F>(entries: I, current_pid: u32, mut alive: F) -> Vec<PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
    F: FnMut(u32) -> bool,
{
    entries
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(orphan_pid)
                .is_some_and(|(pid, epub)| {
                    if epub {
                        pid != current_pid && !alive(pid)
                    } else {
                        pid == current_pid || !alive(pid)
                    }
                })
        })
        .collect()
}

fn cleanup_startup_directories(root: &Path, current_pid: u32, alive: impl FnMut(u32) -> bool) {
    if let Err(error) = validate_real_directory(root, "一時ファイルの親フォルダー") {
        if root.exists() {
            crate::logger::log(format!(
                "materializer: orphan cleanup refused root path={} error={error}",
                root.display()
            ));
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let paths = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path());
    for path in startup_cleanup_candidates(paths, current_pid, alive) {
        if let Err(error) = remove_tree_without_following_links(&path) {
            crate::logger::log(format!(
                "materializer: orphan cleanup failed path={} error={error}",
                path.display()
            ));
        }
    }
}

pub(crate) fn remove_tree_without_following_links(path: &Path) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata_is_link_or_reparse(&metadata) {
        return std::fs::remove_dir(path).or_else(|_| std::fs::remove_file(path));
    }
    if !metadata.is_dir() {
        return std::fs::remove_file(path);
    }
    for entry in std::fs::read_dir(path)? {
        remove_tree_without_following_links(&entry?.path())?;
    }
    std::fs::remove_dir(path)
}

fn metadata_is_link_or_reparse(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(crate) fn validate_real_directory(path: &Path, label: &str) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("{label}を確認できません: {}: {error}", path.display()))?;
    if metadata_is_link_or_reparse(&metadata) {
        return Err(format!(
            "{label}が reparse point のため安全に使用できません: {}",
            path.display()
        ));
    }
    if !metadata.is_dir() {
        return Err(format!(
            "{label}はフォルダーではありません: {}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn pid_is_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let handle = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => handle,
        Err(_) => return unsafe { GetLastError() } != ERROR_INVALID_PARAMETER,
    };
    let mut exit_code = 0u32;
    // Query failure is not proof that the process is dead. Cleanup must only select a PID
    // directory when death is certain, otherwise another live mIV can lose files in use.
    let alive = match unsafe { GetExitCodeProcess(handle, &mut exit_code) } {
        Ok(()) => exit_code == 259, // STILL_ACTIVE
        Err(_) => true,
    };
    let _ = unsafe { CloseHandle(handle) };
    alive
}

#[cfg(not(windows))]
fn pid_is_alive(pid: u32) -> bool {
    PathBuf::from("/proc").join(pid.to_string()).exists()
}

/// 焼き込みに使う params と、その params が指す Creative LUT。**両方を 1 か所で決める。**
///
/// `stored` は DB のページ個別値 (`load_page_params_from_db` のときだけ読む)。UI 側で
/// 仮置き params から LUT を解決して渡していたので、スタック内ページのように worker が
/// params を読み直す対象では、ページ個別の LUT が捨てられ親か共通の色で書き出されていた
/// (v3.5.0 レビュー F10)。
fn baked_params_and_lut(
    context: &PageEditContext,
    stored: Option<crate::adjustment::AdjustParams>,
) -> (
    crate::adjustment::AdjustParams,
    Option<(crate::creative_lut::SharedCreativeLut, f32)>,
) {
    let params = stored.unwrap_or_else(|| context.params.clone());
    let creative_lut = context
        .stage
        .includes_display_adjust()
        .then(|| context.creative_luts.resolve(&params))
        .flatten();
    (params, creative_lut)
}

#[cfg(test)]
mod tests {
    fn edit_renderer_test_data() -> crate::data_dir::TestDataDirGuard {
        let data = crate::data_dir::TestDataDirGuard::new();
        crate::adjustment_db::AdjustmentDb::open().unwrap();
        crate::rotation_db::RotationDb::open().unwrap();
        crate::mask_db::MaskDb::open().unwrap();
        crate::local_adjust_db::LocalAdjustDb::open().unwrap();
        crate::conceal_db::ConcealDb::open().unwrap();
        crate::comic_db::ComicDb::open().unwrap();
        crate::export_crop::CropDb::open().unwrap();
        data
    }

    fn render_request_pixels(
        renderer: &mut EditRenderer,
        request: &MaterializeRequest,
        cancel: &Arc<AtomicBool>,
    ) -> MaterializedPixels {
        renderer
            .render(
                &request.source,
                request.page_edits.as_ref(),
                request.pdf_render_long_edge,
                request.raw_brightness,
                cancel,
                &|| Ok(()),
            )
            .unwrap()
    }

    fn assert_pixels_match_materialized_png(
        root: &Path,
        request: &MaterializeRequest,
        cancel: &Arc<AtomicBool>,
        pixels: &MaterializedPixels,
    ) {
        let manager = Materializer::new_at(root.to_path_buf(), 975, false);
        let generation = manager.begin_generation();
        let prepared = manager
            .session()
            .materialize(request, cancel, generation)
            .unwrap();
        let png = image::open(prepared.path()).unwrap().to_rgba8();
        assert_eq!(
            png.dimensions(),
            (pixels.resolution()[0] as u32, pixels.resolution()[1] as u32)
        );
        assert_eq!(
            png.as_raw(),
            &crate::capture::color_image_to_rgba(&pixels.image)
        );
        assert_eq!(prepared.ai_results, pixels.ai_results);
    }

    #[test]
    fn edit_renderer_single_pixels_match_temp_edited_png() {
        let data = edit_renderer_test_data();
        let path = data.path().join("single.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([40u8, 160, 220, 255]))
            .save(&path)
            .unwrap();
        let zip = data.path().join("book.zip");
        write_test_zip(&zip, "single.png", &std::fs::read(&path).unwrap());
        let mut context = page_edit_context(
            crate::adjustment::AdjustParams {
                post_filter: crate::adjustment::PostFilter::Sepia,
                ..Default::default()
            },
            crate::creative_lut::CreativeLutSnapshot::default(),
            false,
        );
        context.page_key = "single".to_string();
        crate::rotation_db::RotationDb::open()
            .unwrap()
            .set_key(&context.page_key, crate::rotation_db::Rotation::Cw90)
            .unwrap();
        let mut request = zip_request(&zip, "single.png");
        request.policy = MaterializePolicy::TempEdited;
        request.page_edits = Some(MaterializePageEdits::Single(context));
        let cancel = Arc::new(AtomicBool::new(false));
        let pixels = render_request_pixels(&mut EditRenderer::new(None), &request, &cancel);

        assert_eq!(
            pixels.resolution(),
            [3, 2],
            "worker-loaded rotation is applied"
        );
        assert_ne!(pixels.pixels()[0], egui::Color32::from_rgb(40, 160, 220));
        assert_pixels_match_materialized_png(
            &data.path().join("materialized"),
            &request,
            &cancel,
            &pixels,
        );
    }

    #[test]
    fn edit_renderer_spread_pixels_match_temp_edited_png() {
        let data = edit_renderer_test_data();
        let left_path = data.path().join("left.png");
        let right_path = data.path().join("right.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([40u8, 160, 220, 255]))
            .save(&left_path)
            .unwrap();
        image::RgbaImage::from_pixel(1, 3, image::Rgba([220u8, 40, 80, 255]))
            .save(&right_path)
            .unwrap();
        let mut left = page_edit_context(
            crate::adjustment::AdjustParams {
                post_filter: crate::adjustment::PostFilter::Sepia,
                ..Default::default()
            },
            crate::creative_lut::CreativeLutSnapshot::default(),
            false,
        );
        left.page_key = "left".to_string();
        left.stage = crate::bake_stage::BakeStage::Edits;
        let mut right = left.clone();
        right.page_key = "right".to_string();
        right.stage = crate::bake_stage::BakeStage::DisplayAdjust;
        let request = MaterializeRequest {
            source: MaterializeSource::MergedSpread {
                label: "spread".to_string(),
                left: Box::new(MaterializeSource::File {
                    path: left_path,
                    image_page: true,
                }),
                right: Box::new(MaterializeSource::File {
                    path: right_path,
                    image_page: true,
                }),
            },
            policy: MaterializePolicy::TempEdited,
            page_edits: Some(MaterializePageEdits::Spread { left, right }),
            pdf_render_long_edge: 0,
            raw_brightness: crate::raw::RawBrightness::None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let pixels = render_request_pixels(&mut EditRenderer::new(None), &request, &cancel);

        assert_eq!(pixels.resolution(), [3, 3]);
        assert_eq!(pixels.pixels()[0], egui::Color32::from_rgb(40, 160, 220));
        assert_ne!(pixels.pixels()[2], egui::Color32::from_rgb(220, 40, 80));
        assert_eq!(pixels.pixels()[6], egui::Color32::TRANSPARENT);
        assert_pixels_match_materialized_png(
            &data.path().join("materialized"),
            &request,
            &cancel,
            &pixels,
        );
    }

    #[test]
    fn edit_renderer_never_creates_or_touches_materializer_temp_directory() {
        let data = edit_renderer_test_data();
        let path = data.path().join("source.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([40u8, 160, 220, 255]))
            .save(&path)
            .unwrap();
        let manager = Materializer::new_at(data.path().join("materialized"), 975, false);
        let request = MaterializeRequest {
            source: MaterializeSource::File {
                path,
                image_page: true,
            },
            policy: MaterializePolicy::TempEdited,
            page_edits: Some(MaterializePageEdits::Single(page_edit_context(
                Default::default(),
                Default::default(),
                false,
            ))),
            pdf_render_long_edge: 4096,
            raw_brightness: crate::raw::RawBrightness::None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let mut renderer = EditRenderer::new(None);
        assert!(renderer.databases.is_none(), "DB connections open lazily");
        render_request_pixels(&mut renderer, &request, &cancel);
        assert!(renderer.databases.is_some());
        assert!(!manager.inner.temp_root.exists());

        std::fs::create_dir_all(&manager.inner.process_dir).unwrap();
        let foreign = manager.inner.process_dir.join("foreign.png");
        std::fs::write(&foreign, b"foreign file").unwrap();
        let foreign_stamp = file_stamp(&foreign).unwrap();
        let directory_modified = std::fs::metadata(&manager.inner.process_dir)
            .unwrap()
            .modified()
            .unwrap();
        render_request_pixels(&mut renderer, &request, &cancel);
        drop(renderer);

        assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign file");
        assert_eq!(file_stamp(&foreign).unwrap(), foreign_stamp);
        assert_eq!(
            std::fs::metadata(&manager.inner.process_dir)
                .unwrap()
                .modified()
                .unwrap(),
            directory_modified
        );
        assert_eq!(
            std::fs::read_dir(&manager.inner.process_dir)
                .unwrap()
                .count(),
            1
        );
        let state = manager.inner.state.lock().unwrap();
        assert!(!state.initialized);
        assert!(state.reserved.is_empty());
        assert!(state.cache.is_empty());
    }

    #[test]
    fn edit_renderer_propagates_caller_cancellation_during_database_loading() {
        let _data = edit_renderer_test_data();
        let edits = MaterializePageEdits::Single(page_edit_context(
            Default::default(),
            Default::default(),
            true,
        ));
        let source = MaterializeSource::File {
            path: PathBuf::from("must-not-decode.png"),
            image_page: true,
        };
        let checks = std::cell::Cell::new(0);
        let reads_before = crate::rotation_db::read_operations_for_test();
        let error = EditRenderer::new(None)
            .render(
                &source,
                Some(&edits),
                4096,
                crate::raw::RawBrightness::None,
                &Arc::new(AtomicBool::new(false)),
                &|| {
                    checks.set(checks.get() + 1);
                    // Entry, before/after DB open, after params, after rotation.
                    if checks.get() == 5 {
                        Err("board caller cancelled during DB loading".to_string())
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap_err();

        assert_eq!(error, "board caller cancelled during DB loading");
        assert_eq!(checks.get(), 5, "no later checkpoint is reached");
        assert_eq!(
            crate::rotation_db::read_operations_for_test() - reads_before,
            2,
            "read-only open and rotation SELECT both precede cancellation"
        );
    }

    #[test]
    fn edit_renderer_rejects_video_frames_without_decoding() {
        let error = EditRenderer::new(None)
            .render(
                &MaterializeSource::VideoFrame {
                    path: PathBuf::from("must-not-decode.mp4"),
                    target_millis: 1234,
                    user_rotation: crate::rotation_db::Rotation::None,
                },
                None,
                4096,
                crate::raw::RawBrightness::None,
                &Arc::new(AtomicBool::new(false)),
                &|| Ok(()),
            )
            .unwrap_err();
        assert_eq!(error, "この対象は画像 decode 経路へ渡せません");
    }

    fn ai_colorize_params() -> crate::adjustment::AdjustParams {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.method = crate::colorize::ColorizeMethod::Ai;
        params.colorize.mode = crate::colorize::ColorizeMode::MonochromeOnly;
        params
    }

    fn ai_colorize_v6_materials(
        sana: &Arc<crate::ai::sana_colorize::service::SanaColorizeService>,
        v6: &Arc<crate::ai::sana_colorize::service::SanaColorizeService>,
    ) -> crate::books::BookAiMaterials {
        let source = crate::app::sana_colorize::AiColorizeServiceSource::default();
        source.publish(
            Some(Arc::clone(v6)),
            crate::final_composite::AiColorizeAvailability::from_admission(
                &v6.admission(),
                v6.revision(),
            ),
        );
        let limit = crate::ai::upscale::AiProcessSizeLimit::square(4096);
        crate::books::BookAiMaterials {
            sana: Some(Arc::clone(sana)),
            light_v6: Some(source),
            selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
            canonical_dims: None,
            manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                Arc::new(crate::mangajanai_addon::Snapshot {
                    generation: 1,
                    state: crate::mangajanai_addon::InstallationState::Missing,
                })
                .into(),
            ),
            manager: Arc::new(crate::ai::model_manager::ModelManager::new()),
            policy: crate::books::BookAiPolicy {
                feature_mode: crate::settings::AiFeatureMode::HighQuality,
                upscale_limit: limit,
                manga_upscale_limit: limit,
                denoise_limit: limit,
                transparent_bg_mode: 0,
            },
        }
    }

    #[test]
    fn ai_colorize_v6_materialize_session_resolves_db_models_and_retains_once_until_cancel_drop() {
        use crate::ai::sana_colorize::{AiColorizeResult, input::AiColorizeInputKind, service::*};
        use crate::colorize::ColorizeMethod;
        let _data = edit_renderer_test_data();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mixed.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([128u8, 128, 128, 255]))
            .save(&path)
            .unwrap();
        let input_image = egui::ColorImage::new([2, 3], vec![egui::Color32::from_gray(128); 6]);
        let (sana, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana);
        let (v6, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6);
        for service in [&sana, &v6] {
            let input = crate::ai::sana_colorize::input::SanaInput::from_edit_result_with_kind(
                &input_image,
                service.input_kind(),
            );
            let key = service.key_for(&input, Default::default());
            service.seed_memory_for_test(
                key,
                Arc::new(AiColorizeResult {
                    w: 1,
                    h: 1,
                    rgb: vec![210, 50, 90],
                }),
            );
        }
        let materials = ai_colorize_v6_materials(&sana, &v6);
        let db = crate::adjustment_db::AdjustmentDb::open().unwrap();
        let manager = Materializer::new_at(temp.path().join("outputs"), 1156, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut session = manager.session();
        let mut contexts = Vec::new();
        for (index, method) in [
            ColorizeMethod::Lut,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
            ColorizeMethod::Ai,
        ]
        .into_iter()
        .enumerate()
        {
            let mut params = ai_colorize_params();
            params.colorize.method = method;
            let mut context = page_edit_context(Default::default(), Default::default(), true);
            context.page_key = format!("db-mixed-{index}");
            context.ai_materials = Some(materials.clone());
            db.set_page_params(&context.page_key, &params).unwrap();
            let request = MaterializeRequest {
                source: MaterializeSource::File {
                    path: path.clone(),
                    image_page: true,
                },
                policy: MaterializePolicy::TempEdited,
                page_edits: Some(MaterializePageEdits::Single(context.clone())),
                pdf_render_long_edge: 4096,
                raw_brightness: crate::raw::RawBrightness::None,
            };
            let output = session.materialize(&request, &cancel, generation).unwrap();
            if method.is_ai() {
                assert_eq!(output.ai_results.len(), 1);
            }
            assert!(
                output
                    .ai_results
                    .iter()
                    .all(|result| !result.ai_colorize_skipped)
            );
            assert_eq!(sana.export_lease_count_for_test(), usize::from(index == 3));
            assert_eq!(v6.export_lease_count_for_test(), usize::from(index >= 1));
            contexts.push(context);
        }
        // Both models in one spread must reuse the same operation leases.
        let request = MaterializeRequest {
            source: MaterializeSource::MergedSpread {
                label: "mixed".into(),
                left: Box::new(MaterializeSource::File {
                    path: path.clone(),
                    image_page: true,
                }),
                right: Box::new(MaterializeSource::File {
                    path,
                    image_page: true,
                }),
            },
            policy: MaterializePolicy::TempEdited,
            page_edits: Some(MaterializePageEdits::Spread {
                left: contexts[2].clone(),
                right: contexts[3].clone(),
            }),
            pdf_render_long_edge: 4096,
            raw_brightness: crate::raw::RawBrightness::None,
        };
        let output = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(output.ai_results.len(), 2);
        assert!(
            output
                .ai_results
                .iter()
                .all(|result| !result.ai_colorize_skipped)
        );
        assert_eq!(sana.export_lease_count_for_test(), 1);
        assert_eq!(v6.export_lease_count_for_test(), 1);
        cancel.store(true, Ordering::Release);
        assert!(session.materialize(&request, &cancel, generation).is_err());
        drop(session);
        assert_eq!(sana.export_lease_count_for_test(), 0);
        assert_eq!(v6.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_fresh_db_spread_pins_both_models_during_first_composition_in_both_orders() {
        use crate::ai::sana_colorize::{input::AiColorizeInputKind, service::*};
        use crate::colorize::ColorizeMethod;
        let _data = edit_renderer_test_data();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("spread.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([128u8, 128, 128, 255]))
            .save(&path)
            .unwrap();
        let db = crate::adjustment_db::AdjustmentDb::open().unwrap();
        // The same renderer is reused by the reference-board FIFO; its render
        // scope must release between placements. A session instead owns leases
        // across all pages of one external-tool operation.
        for session_scope in [true, false] {
            for reverse in [false, true] {
                let (sana, sana_entered, sana_resume) =
                    gated_service_for_kind_for_test(AiColorizeInputKind::Sana);
                let (v6, v6_entered, v6_resume) =
                    gated_service_for_kind_for_test(AiColorizeInputKind::LightV6);
                for service in [&sana, &v6] {
                    service.set_admission(Admission::Accepting("fixture-models".into()));
                }
                let materials = ai_colorize_v6_materials(&sana, &v6);
                let owner =
                    crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("fake spread runtime");
                let tracker = owner.trt_worker_lifecycle().ai_use_tracker();
                drop(tracker.begin());
                let mut contexts = Vec::new();
                for (index, method) in [ColorizeMethod::Ai, ColorizeMethod::LightV6Rgb]
                    .into_iter()
                    .enumerate()
                {
                    let mut params = ai_colorize_params();
                    params.colorize.method = method;
                    let mut context =
                        page_edit_context(Default::default(), Default::default(), true);
                    context.page_key = format!("fresh-spread-{index}");
                    context.ai_materials = Some(materials.clone());
                    context.ai_runtime_init = owner.clone();
                    db.set_page_params(&context.page_key, &params).unwrap();
                    contexts.push(context);
                }
                if reverse {
                    contexts.reverse();
                }
                let file = MaterializeSource::File {
                    path: path.clone(),
                    image_page: true,
                };
                let request = MaterializeRequest {
                    source: MaterializeSource::MergedSpread {
                        label: "mixed fresh spread".into(),
                        left: Box::new(file.clone()),
                        right: Box::new(file),
                    },
                    policy: MaterializePolicy::TempEdited,
                    page_edits: Some(MaterializePageEdits::Spread {
                        left: contexts.remove(0),
                        right: contexts.remove(0),
                    }),
                    pdf_render_long_edge: 4096,
                    raw_brightness: crate::raw::RawBrightness::None,
                };
                let manager = Materializer::new_at(
                    temp.path()
                        .join(format!("outputs-{session_scope}-{reverse}")),
                    1156,
                    false,
                );
                let generation = manager.begin_generation();
                let cancel = Arc::new(AtomicBool::new(false));
                let mut session = manager.session();
                let mut renderer = EditRenderer::new(None);
                assert_eq!(sana.export_lease_count_for_test(), 0);
                assert_eq!(v6.export_lease_count_for_test(), 0);
                std::thread::scope(|scope| {
                    let render = scope.spawn(|| {
                        if session_scope {
                            session
                                .materialize(&request, &cancel, generation)
                                .unwrap()
                                .ai_results
                                .clone()
                        } else {
                            render_request_pixels(&mut renderer, &request, &cancel).ai_results
                        }
                    });
                    let gates = if reverse {
                        [(&v6_entered, &v6_resume), (&sana_entered, &sana_resume)]
                    } else {
                        [(&sana_entered, &sana_resume), (&v6_entered, &v6_resume)]
                    };
                    for (entered, resume) in gates {
                        entered
                            .recv_timeout(std::time::Duration::from_secs(10))
                            .unwrap();
                        if !session_scope {
                            // The left side may have completed before the right
                            // starts: neither side has an AiUse in this fixture.
                            assert_eq!(tracker.hold_count_for_test(), 1);
                            tracker.request_early_release();
                            assert!(!tracker.consume_release_for_test());
                        }
                        assert_eq!(sana.export_lease_count_for_test(), 1);
                        assert_eq!(v6.export_lease_count_for_test(), 1);
                        resume.send(()).unwrap();
                    }
                    let results = render.join().unwrap();
                    assert_eq!(results.len(), 2);
                    assert!(results.iter().all(|result| !result.ai_colorize_skipped));
                });
                if !session_scope {
                    assert_eq!(tracker.hold_count_for_test(), 0);
                    assert!(tracker.consume_release_for_test());
                }
                assert_eq!(
                    sana.export_lease_count_for_test(),
                    usize::from(session_scope)
                );
                assert_eq!(v6.export_lease_count_for_test(), usize::from(session_scope));
                if !session_scope {
                    // Reuse the worker's renderer without accumulating guards.
                    assert_eq!(
                        render_request_pixels(&mut renderer, &request, &cancel)
                            .ai_results
                            .len(),
                        2
                    );
                    assert_eq!(sana.export_lease_count_for_test(), 0);
                    assert_eq!(v6.export_lease_count_for_test(), 0);
                }
                drop(session);
                assert_eq!(sana.export_lease_count_for_test(), 0);
                assert_eq!(v6.export_lease_count_for_test(), 0);
            }
        }
    }

    #[test]
    fn ai_colorize_v6_disabled_materialize_session_never_waits_for_checking_or_pins_models() {
        use crate::ai::sana_colorize::{input::AiColorizeInputKind, service::*};
        use crate::colorize::{ColorizeMethod, ColorizeMode};
        let _data = edit_renderer_test_data();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("off.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([128u8, 128, 128, 255]))
            .save(&path)
            .unwrap();
        let (sana, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana);
        let (v6, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6);
        let manager = Materializer::new_at(temp.path().join("outputs"), 1156, false);
        let generation = manager.begin_generation();
        let db = crate::adjustment_db::AdjustmentDb::open().unwrap();
        for (method, checking) in [
            ColorizeMethod::Ai,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
        ]
        .into_iter()
        .flat_map(|method| [false, true].map(|checking| (method, checking)))
        {
            for service in [&sana, &v6] {
                service.set_admission(if checking {
                    Admission::Closed(ClosedReason::Checking)
                } else {
                    Admission::Accepting("fixture-models".into())
                });
            }
            let mut params = ai_colorize_params();
            params.colorize.method = method;
            params.colorize.mode = ColorizeMode::Disabled;
            let mut context = page_edit_context(ai_colorize_params(), Default::default(), true);
            context.page_key = "db-disabled-ai".into();
            context.ai_materials = Some(ai_colorize_v6_materials(&sana, &v6));
            db.set_page_params(&context.page_key, &params).unwrap();
            let request = MaterializeRequest {
                source: MaterializeSource::File {
                    path: path.clone(),
                    image_page: true,
                },
                policy: MaterializePolicy::TempEdited,
                page_edits: Some(MaterializePageEdits::Single(context)),
                pdf_render_long_edge: 4096,
                raw_brightness: crate::raw::RawBrightness::None,
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let mut session = manager.session();
            let (done, completion) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                let render = scope.spawn(|| {
                    let result = session.materialize(&request, &cancel, generation);
                    done.send(result.is_ok()).unwrap();
                    result
                });
                let completed = completion.recv_timeout(std::time::Duration::from_secs(10));
                // Unblock a regressed Checking wait before asserting, so a failed
                // test cannot strand its scoped worker.
                cancel.store(true, Ordering::Release);
                let output = render.join().unwrap();
                assert!(completed.unwrap(), "disabled {method:?} must not wait");
                let output = output.unwrap();
                assert!(
                    output
                        .ai_results
                        .iter()
                        .all(|result| !result.ai_colorize_skipped)
                );
            });
            assert_eq!(sana.export_lease_count_for_test(), 0);
            assert_eq!(v6.export_lease_count_for_test(), 0);
        }
    }

    #[test]
    fn ai_colorize_v6_all_cache_hit_fresh_session_keeps_zero_export_leases() {
        use crate::ai::sana_colorize::{AiColorizeResult, input::AiColorizeInputKind, service::*};
        use crate::colorize::ColorizeMethod;
        let _data = edit_renderer_test_data();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("cached.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([128u8, 128, 128, 255]))
            .save(&path)
            .unwrap();
        let input_image = egui::ColorImage::new([2, 3], vec![egui::Color32::from_gray(128); 6]);
        let (sana, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana);
        let (v6, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6);
        for service in [&sana, &v6] {
            let input = crate::ai::sana_colorize::input::SanaInput::from_edit_result_with_kind(
                &input_image,
                service.input_kind(),
            );
            service.seed_memory_for_test(
                service.key_for(&input, Default::default()),
                Arc::new(AiColorizeResult {
                    w: 1,
                    h: 1,
                    rgb: vec![210, 50, 90],
                }),
            );
        }
        let manager = Materializer::new_at(temp.path().join("outputs"), 1156, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        for method in [
            ColorizeMethod::Ai,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
        ] {
            let mut context = page_edit_context(ai_colorize_params(), Default::default(), false);
            context.params.colorize.method = method;
            context.ai_materials = Some(ai_colorize_v6_materials(&sana, &v6));
            let request = MaterializeRequest {
                source: MaterializeSource::File {
                    path: path.clone(),
                    image_page: true,
                },
                policy: MaterializePolicy::TempEdited,
                page_edits: Some(MaterializePageEdits::Single(context)),
                pdf_render_long_edge: 4096,
                raw_brightness: crate::raw::RawBrightness::None,
            };
            let mut populate = manager.session();
            let mut original = populate.materialize(&request, &cancel, generation).unwrap();
            assert_eq!(original.ai_results.len(), 1);
            assert!(!original.ai_results[0].ai_colorize_skipped);
            original.transfer_to_process_directory(false);
            drop(populate);
            let mut session = manager.session();
            for _ in 0..2 {
                let cached = session.materialize(&request, &cancel, generation).unwrap();
                assert_eq!(cached.path(), original.path());
                assert_eq!(cached.ai_results, original.ai_results);
                assert_eq!(sana.export_lease_count_for_test(), 0);
                assert_eq!(v6.export_lease_count_for_test(), 0);
            }
        }
    }

    #[test]
    fn light_v6_materialize_session_error_drops_only_selected_model_lease() {
        use crate::ai::sana_colorize::{input::AiColorizeInputKind, service::*};
        let _data = edit_renderer_test_data();
        let temp = tempfile::tempdir().unwrap();
        let (sana, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana);
        let (v6, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6);
        let mut context = page_edit_context(ai_colorize_params(), Default::default(), false);
        context.params.colorize.method = crate::colorize::ColorizeMethod::LightV6Rgb;
        context.ai_materials = Some(ai_colorize_v6_materials(&sana, &v6));
        let path = temp.path().join("invalid.png");
        std::fs::write(&path, b"invalid image after metadata lookup").unwrap();
        let request = MaterializeRequest {
            source: MaterializeSource::File {
                path,
                image_page: true,
            },
            policy: MaterializePolicy::TempEdited,
            page_edits: Some(MaterializePageEdits::Single(context)),
            pdf_render_long_edge: 4096,
            raw_brightness: crate::raw::RawBrightness::None,
        };
        let manager = Materializer::new_at(temp.path().join("outputs"), 1156, false);
        let generation = manager.begin_generation();
        let mut session = manager.session();
        assert!(
            session
                .materialize(&request, &Arc::new(AtomicBool::new(false)), generation)
                .is_err()
        );
        assert_eq!(sana.export_lease_count_for_test(), 0);
        assert_eq!(v6.export_lease_count_for_test(), 1);
        drop(session);
        assert_eq!(v6.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_materializer_fingerprint_selects_model_kind_and_composition() {
        use crate::ai::sana_colorize::{input::AiColorizeInputKind, service::*};
        use crate::colorize::ColorizeMethod;
        let _data = edit_renderer_test_data();
        let temp = tempfile::tempdir().unwrap();
        let (sana, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana);
        let (v6, _) =
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6);
        let manager = Materializer::new_at(temp.path().join("outputs"), 1156, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut fingerprints = Vec::new();
        for method in [
            ColorizeMethod::Ai,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
        ] {
            let (selected, other) = if method == ColorizeMethod::Ai {
                (&sana, &v6)
            } else {
                (&v6, &sana)
            };
            selected.set_admission(Admission::Closed(ClosedReason::NotInstalled));
            other.set_admission(Admission::Accepting("unused".into()));
            let mut context = page_edit_context(ai_colorize_params(), Default::default(), false);
            context.params.colorize.method = method;
            context.ai_materials = Some(ai_colorize_v6_materials(&sana, &v6));
            let load = || {
                manager
                    .session()
                    .load_page_edits(&context, &cancel, generation)
                    .unwrap()
            };
            let initial = load();
            other.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
            assert_eq!(
                initial.fingerprint,
                load().fingerprint,
                "unused service {method:?}"
            );
            selected.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
            assert_ne!(
                initial.fingerprint,
                load().fingerprint,
                "selected service {method:?}"
            );
            selected.set_admission(Admission::Closed(ClosedReason::NotInstalled));
            let same_kind = load();
            assert_eq!(initial.fingerprint, same_kind.fingerprint);
            assert_ne!(
                initial
                    .snapshot
                    .ai_colorize
                    .as_ref()
                    .unwrap()
                    .availability()
                    .unwrap()
                    .revision,
                same_kind
                    .snapshot
                    .ai_colorize
                    .as_ref()
                    .unwrap()
                    .availability()
                    .unwrap()
                    .revision
            );
            fingerprints.push(initial.fingerprint);
        }
        assert_ne!(fingerprints[0], fingerprints[1]);
        assert_ne!(fingerprints[0], fingerprints[2]);
        assert_ne!(fingerprints[1], fingerprints[2]);
    }

    #[test]
    fn ai_colorize_materializer_fingerprint_tracks_kind_and_color_conditions() {
        use crate::bake_stage::BakeStage;
        use crate::final_composite::AiColorizeAvailabilityKind as Kind;
        let fingerprint = |params: &crate::adjustment::AdjustParams, stage, kind: &Kind| {
            edit_fingerprint(
                params,
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                0,
                None,
                stage,
                None,
                None,
                Some(kind),
                None,
            )
            .unwrap()
        };
        let params = ai_colorize_params();
        let ready = fingerprint(&params, BakeStage::DisplayAdjust, &Kind::Ready);
        for kind in [
            Kind::NotInstalled,
            Kind::RemovalPending,
            Kind::ModeRestricted,
            Kind::Suspended,
            Kind::WorkerStopped,
            Kind::DirectMlUnavailable("provider".into()),
        ] {
            assert_ne!(ready, fingerprint(&params, BakeStage::DisplayAdjust, &kind));
        }
        for stage in [BakeStage::Edits, BakeStage::Ai] {
            assert_eq!(
                fingerprint(&params, stage, &Kind::Ready),
                fingerprint(&params, stage, &Kind::Suspended)
            );
        }
        for method in [
            crate::colorize::ColorizeMethod::Ai,
            crate::colorize::ColorizeMethod::LightV6Chroma,
            crate::colorize::ColorizeMethod::LightV6Rgb,
        ] {
            let mut off = params.clone();
            off.colorize.method = method;
            off.colorize.mode = crate::colorize::ColorizeMode::Disabled;
            assert_eq!(
                fingerprint(&off, BakeStage::DisplayAdjust, &Kind::Ready),
                fingerprint(&off, BakeStage::DisplayAdjust, &Kind::Suspended)
            );
        }
        let mut lut = params.clone();
        lut.colorize.method = crate::colorize::ColorizeMethod::Lut;
        assert_ne!(
            ready,
            fingerprint(&lut, BakeStage::DisplayAdjust, &Kind::Ready)
        );
        assert_eq!(
            fingerprint(&lut, BakeStage::DisplayAdjust, &Kind::Ready),
            fingerprint(&lut, BakeStage::DisplayAdjust, &Kind::Suspended)
        );
        let mut mixed = params.clone();
        mixed.colorize.ai_mix = 25;
        assert_ne!(
            ready,
            fingerprint(&mixed, BakeStage::DisplayAdjust, &Kind::Ready)
        );
        for tag in 0..5 {
            let mut tagged = params.clone();
            match tag {
                0 => tagged.colorize.ai_tags.mood = 1,
                1 => tagged.colorize.ai_tags.time_of_day = 1,
                2 => tagged.colorize.ai_tags.lighting = 1,
                3 => tagged.colorize.ai_tags.saturation = 1,
                _ => tagged.colorize.ai_tags.palette = 1,
            }
            assert_ne!(
                ready,
                fingerprint(&tagged, BakeStage::DisplayAdjust, &Kind::Ready)
            );
        }
    }

    #[test]
    fn ai_colorize_materializer_keeps_sana_only_materials_and_resolved_availability() {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason, TicketState};
        let app = crate::app::setup_app_for_test();
        let (service, _ticket) = crate::ai::sana_colorize::service::test_ticket_for_test(
            TicketState::Cancelled(Admission::Closed(ClosedReason::NotInstalled)),
        );
        service.set_admission(Admission::Closed(ClosedReason::NotInstalled));
        let mut context = page_edit_context(ai_colorize_params(), Default::default(), false);
        context.ai_materials = Some(crate::books::BookAiMaterials {
            light_v6: None,
            selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
            canonical_dims: None,
            sana: Some(service.clone()),
            manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                Arc::new(crate::mangajanai_addon::Snapshot {
                    generation: 1,
                    state: crate::mangajanai_addon::InstallationState::Missing,
                })
                .into(),
            ),
            manager: context.ai_model_manager.clone(),
            policy: crate::books::BookAiPolicy {
                feature_mode: crate::settings::AiFeatureMode::HighQuality,
                upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                transparent_bg_mode: 0,
            },
        });
        let manager = Materializer::new_at(app.tmp.path().join("ai-colorize-outputs"), 1020, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let loaded = manager
            .session()
            .load_page_edits(&context, &cancel, generation)
            .unwrap();
        assert!(
            loaded.snapshot.ai.is_none(),
            "Sana-only pages must not create a dimension AI runner"
        );
        let availability = loaded
            .snapshot
            .ai_colorize
            .as_ref()
            .unwrap()
            .availability()
            .unwrap();
        assert_eq!(
            availability.kind,
            crate::final_composite::AiColorizeAvailabilityKind::NotInstalled
        );
        service.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
        let changed = manager
            .session()
            .load_page_edits(&context, &cancel, generation)
            .unwrap();
        assert_ne!(loaded.fingerprint, changed.fingerprint);
        // A new revision of the same kind must keep the same content key.
        service.set_admission(Admission::Closed(ClosedReason::NotInstalled));
        let same_kind = manager
            .session()
            .load_page_edits(&context, &cancel, generation)
            .unwrap();
        assert_eq!(loaded.fingerprint, same_kind.fingerprint);
        assert_ne!(
            availability.revision,
            same_kind
                .snapshot
                .ai_colorize
                .as_ref()
                .unwrap()
                .availability()
                .unwrap()
                .revision
        );
    }

    fn ai_colorize_ready_edits() -> LoadedPageEdits {
        ai_colorize_ready_edits_for_method(crate::colorize::ColorizeMethod::Ai)
    }

    fn ai_colorize_ready_edits_for_method(
        method: crate::colorize::ColorizeMethod,
    ) -> LoadedPageEdits {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason, TicketState};
        let (service, _ticket) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
            TicketState::Cancelled(Admission::Closed(ClosedReason::NotInstalled)),
            method.ai_model().unwrap(),
        );
        let mut edits = loaded_stage(crate::bake_stage::BakeStage::DisplayAdjust);
        edits.snapshot.params = ai_colorize_params();
        edits.snapshot.params.colorize.method = method;
        edits.snapshot.ai_colorize = Some(
            crate::books::BookAiColorizeSnapshot::preparing(Some(service.clone()))
                .resolve(&AtomicBool::new(false))
                .unwrap(),
        );
        // Capture Ready, then model the ordinary admission change before submit.
        service.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
        edits
    }

    fn assert_ai_colorize_skip_handoff_without_cache(
        spread: bool,
        method: crate::colorize::ColorizeMethod,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("ai-colorize-source.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([128u8, 128, 128, 255]))
            .save(&source)
            .unwrap();
        let file = MaterializeSource::File {
            path: source,
            image_page: true,
        };
        let (source, edits) = if spread {
            (
                MaterializeSource::MergedSpread {
                    label: "spread".into(),
                    left: Box::new(file.clone()),
                    right: Box::new(file),
                },
                LoadedMaterializePageEdits::Spread {
                    left: loaded_stage(crate::bake_stage::BakeStage::Edits),
                    right: ai_colorize_ready_edits_for_method(method),
                },
            )
        } else {
            (
                file,
                LoadedMaterializePageEdits::Single(ai_colorize_ready_edits_for_method(method)),
            )
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let rendered =
            render_materialize_source(&source, Some(&edits), 4096, &cancel, None, None).unwrap();
        assert!(!rendered.cache_reusable);
        assert_eq!(
            rendered
                .ai_results
                .iter()
                .filter(|info| info.ai_colorize_skipped)
                .count(),
            1
        );
        let manager = Materializer::new_at(temp.path().join("outputs"), 1020, false);
        ensure_process_directory(&manager.inner).unwrap();
        let mut lease = reserve_collision_path(&manager.inner, "colorize.png").unwrap();
        use std::io::Write as _;
        lease
            .file_mut()
            .unwrap()
            .write_all(b"output for the current handoff")
            .unwrap();
        lease.flush().unwrap();
        // Give even the spread a valid source stamp: registration must be refused
        // because of the colorization mismatch, independently of the stamp gate.
        let stamp = file_stamp(lease.path()).unwrap();
        assert!(stamp.modified_ns.is_some());
        let key = CacheKey {
            source,
            policy: MaterializePolicy::TempEdited,
            pdf_render_long_edge: 4096,
            edit_fingerprint: edits.fingerprint(),
            raw_brightness: None,
        };
        let mut prepared = lease.finish(key.clone(), stamp).unwrap();
        prepared.cache_reusable = rendered.cache_reusable;
        prepared.ai_results = rendered.ai_results;
        let path = prepared.path().to_owned();
        prepared.transfer_to_process_directory(false);
        assert!(path.exists(), "the current handoff still owns its output");
        assert_eq!(
            prepared
                .ai_results
                .iter()
                .filter(|info| info.ai_colorize_skipped)
                .count(),
            1
        );
        assert!(!manager.inner.state.lock().unwrap().cache.contains_key(&key));
        drop(prepared);
        assert!(
            path.exists(),
            "a successful handoff must not delete the output"
        );
    }

    #[test]
    fn ai_colorize_materializer_ready_to_skip_single_is_not_cached() {
        assert_ai_colorize_skip_handoff_without_cache(false, crate::colorize::ColorizeMethod::Ai);
    }

    #[test]
    fn ai_colorize_materializer_ready_to_skip_one_spread_side_is_not_cached() {
        assert_ai_colorize_skip_handoff_without_cache(true, crate::colorize::ColorizeMethod::Ai);
    }

    #[test]
    fn ai_colorize_v6_materializer_admission_change_keeps_counts_without_cache_registration() {
        for method in [
            crate::colorize::ColorizeMethod::LightV6Chroma,
            crate::colorize::ColorizeMethod::LightV6Rgb,
        ] {
            for spread in [false, true] {
                assert_ai_colorize_skip_handoff_without_cache(spread, method);
            }
        }
    }

    #[test]
    fn ai_colorize_materializer_reuses_applied_and_initially_unavailable_outputs() {
        let mut edits = ai_colorize_ready_edits();
        let applied = crate::ai::upscale_selection::AiResultInfo::default();
        assert!(ai_colorize_output_reusable(&edits.snapshot, applied));
        let skipped = crate::ai::upscale_selection::AiResultInfo {
            ai_colorize_skipped: true,
            ..Default::default()
        };
        assert!(!ai_colorize_output_reusable(&edits.snapshot, skipped));
        use crate::ai::sana_colorize::service::{Admission, ClosedReason, TicketState};
        let (service, _ticket) = crate::ai::sana_colorize::service::test_ticket_for_test(
            TicketState::Cancelled(Admission::Closed(ClosedReason::NotInstalled)),
        );
        service.set_admission(Admission::Closed(ClosedReason::NotInstalled));
        edits.snapshot.ai_colorize = Some(
            crate::books::BookAiColorizeSnapshot::preparing(Some(service))
                .resolve(&AtomicBool::new(false))
                .unwrap(),
        );
        assert!(ai_colorize_output_reusable(&edits.snapshot, skipped));
    }

    #[cfg(windows)]
    #[test]
    fn video_rotation_1039_materialized_frame_cache_separates_saved_rotations() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("video-rotation"), 1039, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let path = crate::video::screenshot::timeline_test_support::fixture("small-origin.ts");
        let request = |rotation| MaterializeRequest {
            source: MaterializeSource::VideoFrame {
                path: path.clone(),
                target_millis: 500,
                user_rotation: rotation,
            },
            policy: MaterializePolicy::TempOriginal,
            page_edits: None,
            pdf_render_long_edge: 4096,
            raw_brightness: crate::raw::RawBrightness::default(),
        };
        let mut session = manager.session();
        let mut original = session
            .materialize(
                &request(crate::rotation_db::Rotation::None),
                &cancel,
                generation,
            )
            .unwrap();
        // Only a successfully transferred output enters the production reuse cache.
        original.transfer_to_process_directory(false);
        let rotated = session
            .materialize(
                &request(crate::rotation_db::Rotation::Cw90),
                &cancel,
                generation,
            )
            .unwrap();
        assert_ne!(
            original.path(),
            rotated.path(),
            "the old orientation must not be reused"
        );
        let original_pixels = image::open(original.path()).unwrap().into_rgba8();
        let rotated_pixels = image::open(rotated.path()).unwrap().into_rgba8();
        assert_eq!(
            rotated_pixels.dimensions(),
            (original_pixels.height(), original_pixels.width())
        );
        let reused = session
            .materialize(
                &request(crate::rotation_db::Rotation::None),
                &cancel,
                generation,
            )
            .unwrap();
        assert_eq!(reused.path(), original.path());
    }

    #[test]
    fn mangajanai_size_limit_materializer_reuses_ready_color_noop_with_reason() {
        use crate::ai::upscale::AiProcessSizeLimit;
        let mut pixels = image::RgbaImage::from_pixel(4, 2, image::Rgba([255u8, 0, 0, 255]));
        pixels.put_pixel(0, 0, image::Rgba([0, 0, 255, 255]));
        pixels.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
        pixels.put_pixel(2, 0, image::Rgba([255, 255, 255, 255]));
        pixels.put_pixel(3, 0, image::Rgba([0, 0, 0, 255]));
        let color_image = crate::canonical_image_loader::dynamic_image_to_color_image(
            &image::DynamicImage::ImageRgba8(pixels.clone()),
        );
        assert!(!crate::colorize::is_near_monochrome(
            &color_image,
            crate::adjustment::default_manga_mono_tolerance(),
        ));
        let app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("size-limited-color.png");
        pixels.save(&source).unwrap();
        let mut context = page_edit_context(
            crate::adjustment::AdjustParams {
                upscale_model: Some("auto".into()),
                manga_upscale: Some("mono:2x".into()),
                ..Default::default()
            },
            crate::creative_lut::CreativeLutSnapshot::default(),
            false,
        );
        context.stage = crate::bake_stage::BakeStage::Ai;
        context.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("unused");
        context.ai_materials = Some(crate::books::BookAiMaterials {
            light_v6: None,
            selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
            canonical_dims: None,
            sana: None,
            manga: crate::mangajanai_addon::AdmissionSnapshot::Ready(
                Arc::new(crate::mangajanai_addon::Snapshot::installed_for_test(1)).into(),
            ),
            manager: context.ai_model_manager.clone(),
            policy: crate::books::BookAiPolicy {
                feature_mode: crate::settings::AiFeatureMode::HighQuality,
                upscale_limit: AiProcessSizeLimit::square(2),
                manga_upscale_limit: AiProcessSizeLimit::square(8),
                denoise_limit: AiProcessSizeLimit::square(2),
                transparent_bg_mode: 0,
            },
        });
        let request = MaterializeRequest {
            source: MaterializeSource::File {
                path: source,
                image_page: true,
            },
            policy: MaterializePolicy::TempEdited,
            page_edits: Some(MaterializePageEdits::Single(context)),
            pdf_render_long_edge: 4096,
            raw_brightness: crate::raw::RawBrightness::None,
        };
        let materializer = Materializer::new_at(app.tmp.path().join("size-outputs"), 969, false);
        let generation = materializer.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut session = materializer.session();
        let mut first = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(first.ai_results.len(), 1);
        assert!(first.ai_results[0].upscale_size_limited);
        let path = first.path().to_owned();
        let info = first.ai_results.clone();
        first.transfer_to_process_directory(false);
        let reused = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(reused.path(), path);
        assert_eq!(reused.ai_results, info);
    }

    #[test]
    fn mangajanai_size_limit_materializer_fingerprint_tracks_only_relevant_limits() {
        use crate::ai::upscale::AiProcessSizeLimit;
        use crate::settings::AiFeatureMode;
        let installed = crate::mangajanai_addon::Snapshot::installed_for_test(1);
        let policy = crate::books::BookAiPolicy {
            feature_mode: AiFeatureMode::HighQuality,
            upscale_limit: AiProcessSizeLimit::square(2048),
            manga_upscale_limit: AiProcessSizeLimit {
                long_edge_px: 4096,
                short_edge_px: 2048,
            },
            denoise_limit: AiProcessSizeLimit::square(2048),
            transparent_bg_mode: 0,
        };
        let fingerprint = |params: &crate::adjustment::AdjustParams, policy| {
            edit_fingerprint(
                params,
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                0,
                None,
                crate::bake_stage::BakeStage::Ai,
                Some(policy),
                Some(&installed),
                None,
                None,
            )
            .unwrap()
        };
        for overlay in [None, Some("future:8x"), Some("mono:auto"), Some("all:auto")] {
            let params = crate::adjustment::AdjustParams {
                upscale_model: Some("auto".into()),
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            let changed = crate::books::BookAiPolicy {
                manga_upscale_limit: AiProcessSizeLimit::square(8192),
                ..policy
            };
            assert_eq!(
                fingerprint(&params, policy) == fingerprint(&params, changed),
                params.manga_overlay().is_none()
            );
            let covering = crate::books::BookAiPolicy {
                upscale_limit: AiProcessSizeLimit::square(8192),
                ..policy
            };
            assert_eq!(
                fingerprint(&params, covering),
                fingerprint(
                    &params,
                    crate::books::BookAiPolicy {
                        manga_upscale_limit: AiProcessSizeLimit::square(8192),
                        ..covering
                    }
                )
            );
            assert_eq!(
                fingerprint(&params, policy),
                fingerprint(
                    &params,
                    crate::books::BookAiPolicy {
                        denoise_limit: AiProcessSizeLimit::square(8192),
                        ..policy
                    }
                )
            );
            let disabled = crate::books::BookAiPolicy {
                feature_mode: AiFeatureMode::Disabled,
                ..policy
            };
            assert_eq!(
                fingerprint(&params, disabled),
                fingerprint(
                    &params,
                    crate::books::BookAiPolicy {
                        manga_upscale_limit: AiProcessSizeLimit::square(8192),
                        upscale_limit: AiProcessSizeLimit::square(8192),
                        denoise_limit: AiProcessSizeLimit::square(8192),
                        ..disabled
                    }
                )
            );
        }
        let params = crate::adjustment::AdjustParams::default();
        assert_eq!(
            fingerprint(&params, policy),
            fingerprint(
                &params,
                crate::books::BookAiPolicy {
                    upscale_limit: AiProcessSizeLimit::square(8192),
                    ..policy
                }
            )
        );
    }

    #[test]
    fn mangajanai_materialization_keeps_notes_on_cache_reuse_and_fingerprints_availability() {
        use crate::mangajanai_addon::{AdmissionSnapshot, InstallationState, Snapshot};
        let app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("manga-materialize.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([255u8, 255, 255, 255]))
            .save(&source)
            .unwrap();
        let missing = Arc::new(Snapshot {
            generation: 1,
            state: InstallationState::Missing,
        });
        let params = crate::adjustment::AdjustParams {
            manga_upscale: Some("all:auto".into()),
            ..Default::default()
        };
        let mut context = page_edit_context(
            params.clone(),
            crate::creative_lut::CreativeLutSnapshot::default(),
            false,
        );
        context.stage = crate::bake_stage::BakeStage::Ai;
        context.ai_materials = Some(crate::books::BookAiMaterials {
            light_v6: None,
            selection: crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
            canonical_dims: None,
            sana: None,
            manga: AdmissionSnapshot::Ready(missing.clone().into()),
            manager: context.ai_model_manager.clone(),
            policy: crate::books::BookAiPolicy {
                feature_mode: crate::settings::AiFeatureMode::HighQuality,
                upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                transparent_bg_mode: 1,
            },
        });
        let materializer = Materializer::new_at(app.tmp.path().join("manga-outputs"), 925, false);
        let generation = materializer.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut session = materializer.session();
        let old = session
            .load_page_edits(&context, &cancel, generation)
            .unwrap();
        let installed = Arc::new(Snapshot::installed_for_test(2));
        let mut next = context.clone();
        next.ai_materials.as_mut().unwrap().manga = AdmissionSnapshot::Ready(installed.into());
        let new = session.load_page_edits(&next, &cancel, generation).unwrap();
        assert_ne!(old.fingerprint, new.fingerprint);
        let info = (old.snapshot.ai.as_ref().unwrap().run)(
            &egui::ColorImage::filled([2, 3], egui::Color32::WHITE),
            &cancel,
        )
        .unwrap()
        .info;
        assert!(info.note().unwrap().contains("拡大していません"));
        let request = MaterializeRequest {
            source: MaterializeSource::File {
                path: source,
                image_page: true,
            },
            policy: MaterializePolicy::TempEdited,
            page_edits: Some(MaterializePageEdits::Single(context)),
            pdf_render_long_edge: 4096,
            raw_brightness: crate::raw::RawBrightness::None,
        };
        let mut file = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(file.ai_results, vec![info]);
        let path = file.path().to_owned();
        file.transfer_to_process_directory(false);
        let reused = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(reused.path(), path);
        assert_eq!(reused.ai_results, vec![info]);
    }

    #[test]
    fn mangajanai_tolerance_materializer_fingerprint_changes_only_for_mono() {
        let snapshot = crate::mangajanai_addon::Snapshot::installed_for_test(1);
        let fingerprint = |params: &crate::adjustment::AdjustParams| {
            edit_fingerprint(
                params,
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                0,
                None,
                crate::bake_stage::BakeStage::Ai,
                None,
                Some(&snapshot),
                None,
                None,
            )
            .unwrap()
        };
        for overlay in [None, Some("all:2x"), Some("mono:2x")] {
            let before = crate::adjustment::AdjustParams {
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            let mut after = before.clone();
            after.manga_mono_tolerance = 28;
            assert_eq!(
                fingerprint(&before) == fingerprint(&after),
                overlay != Some("mono:2x")
            );
        }
    }

    #[test]
    fn mangajanai_levels_materializer_fingerprint_changes_for_both_overlay_scopes() {
        let snapshot = crate::mangajanai_addon::Snapshot::installed_for_test(1);
        let fingerprint = |params: &crate::adjustment::AdjustParams| {
            edit_fingerprint(
                params,
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                0,
                None,
                crate::bake_stage::BakeStage::Ai,
                None,
                Some(&snapshot),
                None,
                None,
            )
            .unwrap()
        };
        for overlay in [None, Some("future:8x"), Some("all:2x"), Some("mono:2x")] {
            let before = crate::adjustment::AdjustParams {
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            for strength in [0, 1, 50, 99] {
                let mut after = before.clone();
                after.manga_levels_strength = strength;
                assert_eq!(
                    fingerprint(&before) == fingerprint(&after),
                    !matches!(overlay, Some("all:2x" | "mono:2x")),
                    "overlay={overlay:?}, strength={strength}"
                );
            }
        }
    }

    use super::*;

    #[cfg(windows)]
    #[test]
    fn raw_materialization_uses_request_brightness_and_never_reuses_old_brightness() {
        let raw = crate::raw::RawDecodeContext::new(
            Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
            crate::raw::RawBrightness::None,
        );
        let manager = Materializer::new_with_raw(raw);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let path = PathBuf::from("vendor/raw-samples/1018.cr2");
        assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let mut request = MaterializeRequest {
            source: MaterializeSource::File {
                path,
                image_page: true,
            },
            policy: MaterializePolicy::TempEdited,
            page_edits: None,
            pdf_render_long_edge: 4096,
            raw_brightness: crate::raw::RawBrightness::MatchPreview,
        };
        let mut session = manager.session();
        let mut first = session.materialize(&request, &cancel, generation).unwrap();
        first.transfer_to_process_directory(false);
        request.raw_brightness = crate::raw::RawBrightness::None;
        let second = session.materialize(&request, &cancel, generation).unwrap();
        assert_ne!(first.path(), second.path());
        assert_ne!(
            std::fs::read(first.path()).unwrap(),
            std::fs::read(second.path()).unwrap()
        );
        request.raw_brightness = crate::raw::RawBrightness::MatchPreview;
        let old_request = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(old_request.path(), first.path());
    }

    #[cfg(windows)]
    #[test]
    fn raw_external_tool_materialization_uses_full_libraw_for_file_and_zip() {
        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        let raw = crate::raw::RawDecodeContext::new(executor, crate::raw::RawBrightness::None);
        let cancel = Arc::new(AtomicBool::new(false));
        let cr2 = PathBuf::from("vendor/raw-samples/1018.cr2");
        assert!(cr2.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let file = render_materialize_source(
            &MaterializeSource::File {
                path: cr2.clone(),
                image_page: true,
            },
            None,
            4096,
            &cancel,
            Some(&raw),
            None,
        )
        .unwrap();
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(&cr2))
            .unwrap()
            .developed_dims;
        assert_eq!(file.resolution(), [dims[0] as usize, dims[1] as usize]);

        let dng = PathBuf::from("vendor/raw-samples/885.dng");
        assert!(dng.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let bytes = std::fs::read(&dng).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("pages.zip");
        write_test_zip(&zip_path, "page.dng", &bytes);
        let zip = render_materialize_source(
            &MaterializeSource::ZipEntry {
                zip_path,
                entry_name: "page.dng".to_owned(),
            },
            None,
            4096,
            &cancel,
            Some(&raw),
            None,
        )
        .unwrap();
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes))
            .unwrap()
            .developed_dims;
        assert_eq!(zip.resolution(), [dims[0] as usize, dims[1] as usize]);
    }

    fn write_test_zip(path: &Path, entry_name: &str, bytes: &[u8]) {
        use std::io::Write as _;
        let file = std::fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file(entry_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
        writer.finish().unwrap();
    }

    fn zip_request(path: &Path, entry_name: &str) -> MaterializeRequest {
        MaterializeRequest {
            raw_brightness: crate::raw::RawBrightness::default(),
            source: MaterializeSource::ZipEntry {
                zip_path: path.to_path_buf(),
                entry_name: entry_name.to_string(),
            },
            policy: MaterializePolicy::TempOriginal,
            page_edits: None,
            pdf_render_long_edge: 4096,
        }
    }

    fn lut_named(name: &str) -> crate::creative_lut::SharedCreativeLut {
        std::sync::Arc::new(local_adjust_core::CubeLutParams {
            name: name.to_string(),
            ..Default::default()
        })
    }

    fn page_edit_context(
        placeholder: crate::adjustment::AdjustParams,
        luts: crate::creative_lut::CreativeLutSnapshot,
        load_page_params_from_db: bool,
    ) -> PageEditContext {
        PageEditContext {
            page_key: "key".to_string(),
            params: placeholder,
            stage: crate::bake_stage::BakeStage::DisplayAdjust,
            creative_luts: luts,
            conceal_preset: crate::conceal::ConcealPreset::default(),
            erase_mono_tolerance: 0,
            comic_source_dims: None,
            ai_runtime_init: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
                "materializer test runtime unavailable",
            ),
            ai_model_manager: std::sync::Arc::new(crate::ai::model_manager::ModelManager::new()),
            ai_materials: None,
            load_page_params_from_db,
        }
    }

    fn params_with_lut(id: uuid::Uuid) -> crate::adjustment::AdjustParams {
        let mut params = crate::adjustment::AdjustParams::default();
        params.creative_lut = crate::creative_lut::CreativeLutSelection {
            id: Some(id),
            strength: 1.0,
        };
        params
    }

    /// ページ個別の params を worker が読み直したら、**LUT もその params から引く**。
    ///
    /// UI で仮置き params から解決した 1 本を渡していたので、一覧 index を持たない
    /// スタック内ページでは、ページ個別に設定した LUT が捨てられて親か共通の色で
    /// 書き出されていた (v3.5.0 レビュー F10)。
    #[test]
    fn the_baked_lut_follows_the_params_the_worker_actually_uses() {
        let page_lut_id = uuid::Uuid::from_u128(1);
        let parent_lut_id = uuid::Uuid::from_u128(2);
        let luts = crate::creative_lut::CreativeLutSnapshot::from_loaded(
            [
                (page_lut_id, lut_named("page")),
                (parent_lut_id, lut_named("parent")),
            ]
            .into_iter()
            .collect(),
        );
        // UI が渡すのは親 / 共通の仮置き値。実際に焼くのは DB のページ個別値。
        let context = page_edit_context(params_with_lut(parent_lut_id), luts, true);

        let (params, lut) = baked_params_and_lut(&context, Some(params_with_lut(page_lut_id)));

        assert_eq!(params.creative_lut.id, Some(page_lut_id));
        assert_eq!(lut.expect("ページ個別の LUT が選ばれる").0.name, "page");
    }

    /// DB にページ個別値が無ければ、仮置き値とその LUT で焼く。
    #[test]
    fn the_baked_lut_falls_back_to_the_placeholder_when_the_page_has_no_row() {
        let parent_lut_id = uuid::Uuid::from_u128(2);
        let luts = crate::creative_lut::CreativeLutSnapshot::from_loaded(
            [(parent_lut_id, lut_named("parent"))].into_iter().collect(),
        );
        let context = page_edit_context(params_with_lut(parent_lut_id), luts, true);

        let (params, lut) = baked_params_and_lut(&context, None);

        assert_eq!(params.creative_lut.id, Some(parent_lut_id));
        assert_eq!(lut.expect("親の LUT で焼く").0.name, "parent");
    }

    /// 表示補正を焼かない段では LUT を焼かない (段の意味を LUT だけ素通りさせない)。
    #[test]
    fn a_stage_without_display_adjust_bakes_no_lut() {
        let lut_id = uuid::Uuid::from_u128(1);
        let luts = crate::creative_lut::CreativeLutSnapshot::from_loaded(
            [(lut_id, lut_named("page"))].into_iter().collect(),
        );
        let mut context = page_edit_context(params_with_lut(lut_id), luts, true);
        context.stage = crate::bake_stage::BakeStage::Edits;

        let (_, lut) = baked_params_and_lut(&context, Some(params_with_lut(lut_id)));

        assert!(lut.is_none());
    }

    /// 一時ポリシーは**実ファイルもコピーする**。渡した先で上書き保存されても元データが
    /// 変わらないことが、この 2 値を分けている理由 (§4.3 の 2026-09-02 決定)。
    #[test]
    fn only_the_real_file_policy_hands_over_the_file_itself() {
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::ImageFile,
                MaterializePolicy::TempOriginal,
            ),
            MaterializeDecision::CopyOriginalFile
        );
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::ImageFile,
                MaterializePolicy::TempEdited
            ),
            MaterializeDecision::RenderPng
        );
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::ImageFile,
                MaterializePolicy::OriginalFile,
            ),
            MaterializeDecision::DirectOriginal
        );
    }

    /// **出力の形は編集の有無で変えない。** 同じ設定・同じツールなのにページ次第で
    /// 拡張子や EXIF の有無が変わると、受け取る側から区別できない (2026-09-02 決定)。
    #[test]
    fn the_output_shape_does_not_depend_on_whether_the_page_carries_edits() {
        for source in [
            MaterializeSourceKind::ImageFile,
            MaterializeSourceKind::ZipEntry,
        ] {
            assert_eq!(
                decide_materialization(source, MaterializePolicy::TempEdited),
                MaterializeDecision::RenderPng,
                "{source:?}: 「編集を反映」は常に焼く"
            );
        }
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::ZipEntry,
                MaterializePolicy::TempOriginal,
            ),
            MaterializeDecision::ExtractOriginal,
            "「編集前」は常に元バイト列"
        );
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::ImageFile,
                MaterializePolicy::TempOriginal,
            ),
            MaterializeDecision::CopyOriginalFile,
            "「編集前」は常に元バイト列"
        );
    }

    /// 動画・音声はどの一時ポリシーでも実ファイルを渡す。数 GB のコピーが、上書き保存に
    /// 対する安全側の利益に見合わない (§4.3 の 2026-09-02 決定)。
    #[test]
    fn video_and_audio_are_never_copied_into_the_temp_directory() {
        for policy in [
            MaterializePolicy::TempEdited,
            MaterializePolicy::TempOriginal,
            MaterializePolicy::OriginalFile,
        ] {
            assert_eq!(
                decide_materialization(MaterializeSourceKind::OtherFile, policy),
                MaterializeDecision::DirectOriginal,
                "{policy:?}"
            );
        }
    }

    #[test]
    fn pdf_pages_always_render_and_refuse_only_the_real_file_policy() {
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::PdfPage,
                MaterializePolicy::TempOriginal
            ),
            MaterializeDecision::RenderPng
        );
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::PdfPage,
                MaterializePolicy::TempEdited
            ),
            MaterializeDecision::RenderPng
        );
    }

    #[test]
    fn the_real_file_policy_refuses_virtual_pages() {
        for source in [
            MaterializeSourceKind::ZipEntry,
            MaterializeSourceKind::PdfPage,
        ] {
            assert_eq!(
                decide_materialization(source, MaterializePolicy::OriginalFile),
                MaterializeDecision::RefuseVirtualPage
            );
        }
    }

    /// 合成した見開きにも動画のフレームにも、対応する元ファイルは無い。**それらしい
    /// 一時ファイルを「元のファイル」として渡さない。**
    #[test]
    fn merged_spreads_encode_under_temp_policies_and_refuse_the_real_file_policy() {
        for policy in [
            MaterializePolicy::TempEdited,
            MaterializePolicy::TempOriginal,
        ] {
            assert_eq!(
                decide_materialization(MaterializeSourceKind::MergedSpread, policy),
                MaterializeDecision::RenderPng,
                "{policy:?}"
            );
        }
        assert_eq!(
            decide_materialization(
                MaterializeSourceKind::MergedSpread,
                MaterializePolicy::OriginalFile
            ),
            MaterializeDecision::RefuseVirtualPage
        );
    }

    /// 合成した見開きは **一時ファイル cache に載らない**。
    ///
    /// 元ファイルが無いので stamp が採れず、`lookup_reusable` も cache への insert も
    /// `modified_ns` を要求するため、どちらも通らない。つまり再利用は起きない。それでも
    /// v3.5.0 まで、cache key を作るためだけに UI 入力ハンドラ内で全画素 SHA-256 を回して
    /// いた (実測 12MP で 24ms)。読み手のいない同一性は作らない (レビュー F05)。
    #[test]
    fn a_merged_spread_is_never_cached_with_a_single_source_stamp() {
        let page = || MaterializeSource::File {
            path: PathBuf::from("page.png"),
            image_page: true,
        };
        let source = MaterializeSource::MergedSpread {
            label: "spread".to_string(),
            left: Box::new(page()),
            right: Box::new(page()),
        };

        assert!(
            source.source_path().is_none(),
            "元ファイルが無いので stamp を採れない"
        );
        assert!(
            FileStamp::default().modified_ns.is_none(),
            "空 stamp は lookup も insert も通らない"
        );
    }

    #[test]
    fn merged_spread_decodes_both_sources_and_writes_one_image() {
        let temp = tempfile::tempdir().unwrap();
        let left_path = temp.path().join("left.png");
        let right_path = temp.path().join("right.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .save(&left_path)
            .unwrap();
        image::RgbaImage::from_pixel(1, 3, image::Rgba([0, 0, 255, 255]))
            .save(&right_path)
            .unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 83, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let request = MaterializeRequest {
            raw_brightness: crate::raw::RawBrightness::default(),
            source: MaterializeSource::MergedSpread {
                label: "page04_page05".to_string(),
                left: Box::new(MaterializeSource::File {
                    path: left_path,
                    image_page: true,
                }),
                right: Box::new(MaterializeSource::File {
                    path: right_path,
                    image_page: true,
                }),
            },
            policy: MaterializePolicy::TempOriginal,
            page_edits: None,
            pdf_render_long_edge: 4096,
        };

        let prepared = manager
            .session()
            .materialize(&request, &cancel, generation)
            .unwrap();

        assert!(!prepared.is_original());
        assert_eq!(
            prepared.path().file_name().unwrap().to_string_lossy(),
            "page04_page05.png"
        );
        let image = image::open(prepared.path()).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (3, 3));
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(2, 0).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(0, 2).0, [0, 0, 0, 0]);
    }

    fn loaded_stage(stage: crate::bake_stage::BakeStage) -> LoadedPageEdits {
        let mut params = crate::adjustment::AdjustParams::default();
        params.post_filter = crate::adjustment::PostFilter::Sepia;
        let ai = None;
        LoadedPageEdits {
            snapshot: crate::books::BakedEditSnapshot {
                params,
                rotation: crate::rotation_db::Rotation::None,
                conceal: None,
                erase: None,
                local_adjust: None,
                comic: None,
                comic_source_dims: None,
                export_crop: None,
                crop_legacy_writeback: None,
                format: crate::capture::CaptureFormat::Png,
                jpeg_matte: crate::capture::JpegMatte::Black,
                stage,
                creative_lut: None,
                ai,
                ai_colorize: None,
            },
            requires_composite: true,
            fingerprint: [stage as u8; 32],
        }
    }

    #[test]
    fn merged_spread_uses_each_pages_selected_external_tool_stage() {
        let temp = tempfile::tempdir().unwrap();
        let left_path = temp.path().join("stage-left.png");
        let right_path = temp.path().join("stage-right.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([40, 160, 220, 255]))
            .save(&left_path)
            .unwrap();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([220, 40, 80, 255]))
            .save(&right_path)
            .unwrap();
        let source = MaterializeSource::MergedSpread {
            label: "stage-spread".to_string(),
            left: Box::new(MaterializeSource::File {
                path: left_path,
                image_page: true,
            }),
            right: Box::new(MaterializeSource::File {
                path: right_path,
                image_page: true,
            }),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let edits = LoadedMaterializePageEdits::Spread {
            left: loaded_stage(crate::bake_stage::BakeStage::Edits),
            right: loaded_stage(crate::bake_stage::BakeStage::Edits),
        };
        let plain =
            render_materialize_source(&source, Some(&edits), 4096, &cancel, None, None).unwrap();
        let display = LoadedMaterializePageEdits::Spread {
            left: loaded_stage(crate::bake_stage::BakeStage::DisplayAdjust),
            right: loaded_stage(crate::bake_stage::BakeStage::DisplayAdjust),
        };
        let adjusted =
            render_materialize_source(&source, Some(&display), 4096, &cancel, None, None).unwrap();

        assert_eq!(plain.resolution(), adjusted.resolution());
        assert_ne!(plain.pixels(), adjusted.pixels());
    }

    #[test]
    fn zero_pdf_edge_is_normalized_at_the_generic_materializer_boundary() {
        assert_eq!(normalized_pdf_render_long_edge(0), 4096);
        assert_eq!(normalized_pdf_render_long_edge(2048), 2048);
    }

    #[test]
    fn request_owned_lifetime_transition_deletes_only_before_successful_handoff() {
        assert_eq!(
            temp_ownership_transition(
                TempOwnershipStage::RequestOwned,
                TempOwnershipEvent::RequestDropped,
            ),
            TempOwnershipTransition::DeleteRequestFile
        );
        assert_eq!(
            temp_ownership_transition(
                TempOwnershipStage::RequestOwned,
                TempOwnershipEvent::LaunchSucceeded,
            ),
            TempOwnershipTransition::TransferToProcess
        );
        for stage in [
            TempOwnershipStage::Direct,
            TempOwnershipStage::ProcessOwned,
            TempOwnershipStage::Transferred,
        ] {
            assert_eq!(
                temp_ownership_transition(stage, TempOwnershipEvent::RequestDropped),
                TempOwnershipTransition::Retain
            );
        }
    }

    #[test]
    fn orphan_cleanup_never_selects_live_pid_or_unrelated_directory() {
        let entries = vec![
            PathBuf::from("ext-10"),
            PathBuf::from("ext-20"),
            PathBuf::from("cache"),
            PathBuf::from("ext-invalid"),
        ];
        assert_eq!(
            startup_cleanup_candidates(entries, 99, |pid| pid == 10),
            vec![PathBuf::from("ext-20")]
        );
        assert_eq!(
            startup_cleanup_candidates(
                vec![PathBuf::from("ext-10"), PathBuf::from("ext-99")],
                99,
                |_| true,
            ),
            vec![PathBuf::from("ext-99")],
            "the current PID directory predates this process and must be reclaimed before use"
        );
        assert_eq!(
            startup_cleanup_candidates(
                vec![
                    PathBuf::from("epub-10-1"),
                    PathBuf::from("epub-20-2"),
                    PathBuf::from("epub-99-3"),
                    PathBuf::from("epub-invalid-4")
                ],
                99,
                |pid| pid == 10,
            ),
            vec![PathBuf::from("epub-20-2")],
            "a live conversion owned by this PID must survive asynchronous startup cleanup"
        );
    }

    #[test]
    fn startup_cleanup_refuses_a_linked_root_without_touching_its_target() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        let linked_root = temp.path().join("linked-root");
        std::fs::create_dir(&target).unwrap();
        let sentinel = target.join("ext-7").join("sentinel.txt");
        std::fs::create_dir(target.join("ext-7")).unwrap();
        std::fs::write(&sentinel, b"keep").unwrap();

        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&target, &linked_root).is_err() {
            // Developer mode / symlink privilege is not guaranteed on every Windows test host.
            return;
        }
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&target, &linked_root).unwrap();

        cleanup_startup_directories(&linked_root, 7, |_| false);

        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep");
        assert!(validate_real_directory(&linked_root, "test root").is_err());
    }

    #[test]
    fn generation_rejects_stale_request_before_launch_boundary() {
        let manager = Materializer::new_at(PathBuf::from("unused"), 77, false);
        let current = manager.begin_generation();
        assert!(manager.generation_is_current(current));
        manager.begin_generation();
        assert!(!manager.generation_is_current(current));
        assert!(
            manager
                .session()
                .ensure_current(&AtomicBool::new(false), current)
                .is_err()
        );
    }

    #[test]
    fn file_list_writes_exact_utf8_crlf_absolute_paths_without_quoting() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 100, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut paths = vec![
            temp.path().join("日本語 空白 😀.jpg"),
            PathBuf::from("relative folder").join("不存在.jpg"),
        ];
        #[cfg(windows)]
        paths.push(PathBuf::from(r"\\server\共有\with space\😀.png"));
        let expected: Vec<u8> = paths
            .iter()
            .flat_map(|path| {
                let absolute = if path.is_absolute() {
                    path.clone()
                } else {
                    std::env::current_dir().unwrap().join(path)
                };
                format!("{}\r\n", absolute.to_str().unwrap()).into_bytes()
            })
            .collect();
        let list = manager
            .session()
            .create_file_list(&paths, &cancel, generation)
            .unwrap();
        assert_eq!(std::fs::read(list.path()).unwrap(), expected);
        assert_eq!(list.path().file_name().unwrap(), "file-list-0.txt");
        assert!(manager.inner.state.lock().unwrap().cache.is_empty());
    }

    #[test]
    fn file_list_refuses_unrepresentable_paths_and_deletes_partial_output() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 101, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let invalid_paths = ["bad\rname.jpg", "bad\nname.jpg", "bad\0name.jpg"];
        for invalid in invalid_paths {
            let paths = [temp.path().join("valid.jpg"), PathBuf::from(invalid)];
            let error = manager
                .session()
                .create_file_list(&paths, &cancel, generation)
                .err()
                .expect("an invalid line must reject the whole launch");
            assert!(error.contains("CR / LF / NUL"));
            assert_eq!(
                std::fs::read_dir(&manager.inner.process_dir)
                    .unwrap()
                    .count(),
                0
            );
            assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
        }
        #[cfg(windows)]
        let invalid_unicode = {
            use std::os::windows::ffi::OsStringExt as _;
            std::ffi::OsString::from_wide(&[b'a' as u16, 0xd800, b'b' as u16])
        };
        #[cfg(not(windows))]
        let invalid_unicode = {
            use std::os::unix::ffi::OsStringExt as _;
            std::ffi::OsString::from_vec(vec![b'a', 0xff, b'b'])
        };
        let error = manager
            .session()
            .create_file_list(&[PathBuf::from(invalid_unicode)], &cancel, generation)
            .err()
            .expect("non-Unicode paths must not undergo lossy conversion");
        assert!(error.contains("Unicode"));
        assert_eq!(
            std::fs::read_dir(&manager.inner.process_dir)
                .unwrap()
                .count(),
            0
        );
        assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
    }

    #[test]
    fn file_list_never_reuses_names_or_overwrites_prior_or_foreign_files() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 102, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        ensure_process_directory(&manager.inner).unwrap();
        let foreign = manager.inner.process_dir.join("file-list-0.txt");
        std::fs::write(&foreign, b"foreign").unwrap();
        let mut session = manager.session();
        let paths = [temp.path().join("first.jpg")];
        let mut first = session
            .create_file_list(&paths, &cancel, generation)
            .unwrap();
        let first_path = first.path().to_path_buf();
        let first_bytes = std::fs::read(&first_path).unwrap();
        assert_eq!(first_path.file_name().unwrap(), "file-list-1.txt");
        first.transfer_to_process_directory(false);
        drop(first);
        let second = session
            .create_file_list(&[temp.path().join("second.jpg")], &cancel, generation)
            .unwrap();
        let second_path = second.path().to_path_buf();
        assert_ne!(second_path, first_path);
        assert_ne!(std::fs::read(&second_path).unwrap(), first_bytes);
        drop(second);
        let third = session
            .create_file_list(&paths, &cancel, generation)
            .unwrap();
        assert_ne!(
            third.path(),
            second_path,
            "deleted lists cannot be reused either"
        );
        assert_eq!(std::fs::read(&first_path).unwrap(), first_bytes);
        assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign");
        assert!(manager.inner.state.lock().unwrap().cache.is_empty());
    }

    #[test]
    fn file_list_drop_transfer_and_keep_follow_media_lifetime() {
        let temp = tempfile::tempdir().unwrap();
        let mut manager = Materializer::new_at(temp.path().join("materialized"), 103, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let paths = [temp.path().join("page.jpg")];
        let mut session = manager.session();
        let dropped = session
            .create_file_list(&paths, &cancel, generation)
            .unwrap();
        let dropped_path = dropped.path().to_path_buf();
        drop(dropped);
        assert!(!dropped_path.exists());
        let mut normal = session
            .create_file_list(&paths, &cancel, generation)
            .unwrap();
        let normal_path = normal.path().to_path_buf();
        normal.transfer_to_process_directory(false);
        drop(normal);
        let mut kept = session
            .create_file_list(&paths, &cancel, generation)
            .unwrap();
        let kept_path = kept.path().to_path_buf();
        kept.transfer_to_process_directory(true);
        kept.transfer_to_process_directory(true);
        drop(kept);
        assert!(normal_path.exists());
        assert!(kept_path.exists());
        assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
        manager.shutdown();
        assert!(!normal_path.exists());
        assert!(kept_path.exists());
        assert!(manager.inner.state.lock().unwrap().cache.is_empty());
    }

    #[test]
    fn file_list_cancel_and_supersession_reject_before_reserving_files() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 104, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(true));
        let paths = [temp.path().join("page.jpg")];
        assert!(
            manager
                .session()
                .create_file_list(&paths, &cancel, generation)
                .is_err()
        );
        cancel.store(false, Ordering::Release);
        manager.begin_generation();
        assert!(
            manager
                .session()
                .create_file_list(&paths, &cancel, generation)
                .is_err()
        );
        assert!(!manager.inner.process_dir.exists());
        assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
    }

    #[test]
    fn file_list_checks_cancel_during_writing_and_releases_the_partial_lease() {
        struct CancellingWriter<'a> {
            file: &'a mut std::fs::File,
            cancel: &'a AtomicBool,
        }
        impl std::io::Write for CancellingWriter<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                let written = self.file.write(bytes)?;
                self.cancel.store(true, Ordering::Release);
                Ok(written)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.file.flush()
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 105, false);
        let generation = manager.begin_generation();
        let cancel = AtomicBool::new(false);
        ensure_process_directory(&manager.inner).unwrap();
        let mut lease = reserve_file_list_path(&manager.inner).unwrap();
        let path = lease.path().to_path_buf();
        let result = write_file_list(
            &[
                temp.path().join("first.jpg"),
                temp.path().join("second.jpg"),
            ],
            &mut CancellingWriter {
                file: lease.file_mut().unwrap(),
                cancel: &cancel,
            },
            || check_current(&manager.inner, &cancel, generation),
        );
        assert!(result.is_err());
        assert!(!std::fs::read(&path).unwrap().is_empty());
        drop(lease);
        assert!(!path.exists());
        assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
    }

    #[test]
    fn file_list_write_failure_releases_reservation_without_caching_output() {
        struct FailingWriter;
        impl std::io::Write for FailingWriter {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "fake disk full",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 106, false);
        ensure_process_directory(&manager.inner).unwrap();
        let lease = reserve_file_list_path(&manager.inner).unwrap();
        let path = lease.path().to_path_buf();
        let error = write_file_list(&[temp.path().join("page.jpg")], &mut FailingWriter, || {
            Ok(())
        })
        .unwrap_err();
        assert!(error.contains("fake disk full"));
        drop(lease);
        assert!(!path.exists());
        let state = manager.inner.state.lock().unwrap();
        assert!(state.reserved.is_empty());
        assert!(state.cache.is_empty());
    }

    #[test]
    fn file_list_cancel_or_supersession_after_writing_deletes_the_closed_file() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 110, false);
        ensure_process_directory(&manager.inner).unwrap();
        for supersede in [false, true] {
            let generation = manager.begin_generation();
            let cancel = AtomicBool::new(false);
            let mut lease = reserve_file_list_path(&manager.inner).unwrap();
            let path = lease.path().to_path_buf();
            write_file_list(
                &[temp.path().join("page.jpg")],
                lease.file_mut().unwrap(),
                || check_current(&manager.inner, &cancel, generation),
            )
            .unwrap();
            lease.flush().unwrap();
            assert!(path.exists());
            if supersede {
                manager.begin_generation();
            } else {
                cancel.store(true, Ordering::Release);
            }
            assert!(lease.finish_file_list(&cancel, generation).is_err());
            assert!(!path.exists());
            assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
        }
    }

    #[test]
    fn file_list_initializes_after_first_direct_original_video() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("first.mp4");
        std::fs::write(&source, b"video path only, no decoder involved").unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 107, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let request = MaterializeRequest {
            source: MaterializeSource::File {
                path: source.clone(),
                image_page: false,
            },
            raw_brightness: crate::raw::RawBrightness::default(),
            policy: MaterializePolicy::TempOriginal,
            page_edits: None,
            pdf_render_long_edge: 4096,
        };
        let mut session = manager.session();
        let original = session.materialize(&request, &cancel, generation).unwrap();
        assert!(original.is_original());
        assert!(!manager.inner.process_dir.exists());
        let list = session
            .create_file_list(&[original.path().to_path_buf()], &cancel, generation)
            .unwrap();
        assert_eq!(
            std::fs::read(list.path()).unwrap(),
            format!("{}\r\n", source.to_str().unwrap()).as_bytes()
        );
        assert!(manager.inner.state.lock().unwrap().initialized);
    }

    #[test]
    fn file_list_initialization_failure_never_reserves_or_writes_output() {
        let temp = tempfile::tempdir().unwrap();
        let blocked_root = temp.path().join("not-a-directory");
        std::fs::write(&blocked_root, b"keep").unwrap();
        let manager = Materializer::new_at(blocked_root.clone(), 108, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(
            manager
                .session()
                .create_file_list(&[temp.path().join("page.jpg")], &cancel, generation)
                .is_err()
        );
        assert_eq!(std::fs::read(&blocked_root).unwrap(), b"keep");
        let state = manager.inner.state.lock().unwrap();
        assert!(!state.initialized);
        assert!(state.reserved.is_empty());
    }

    #[test]
    fn file_list_initialization_refuses_preexisting_process_directory() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 111, false);
        std::fs::create_dir_all(&manager.inner.process_dir).unwrap();
        let sentinel = manager.inner.process_dir.join("file-list-0.txt");
        std::fs::write(&sentinel, b"prior process output").unwrap();
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let error = manager
            .session()
            .create_file_list(&[temp.path().join("page.jpg")], &cancel, generation)
            .err()
            .expect("a preexisting process directory is not safe to reuse");
        assert!(error.contains("安全のため再利用しません"));
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"prior process output");
        assert!(!manager.inner.state.lock().unwrap().initialized);
        assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
    }

    #[test]
    fn file_list_uses_configured_normal_and_portable_roots() {
        let temp = tempfile::tempdir().unwrap();
        for root in [
            temp.path().join("normal-temp").join("mimageviewer"),
            temp.path().join("portable-data").join("temp"),
        ] {
            let manager = Materializer::new_at(root.clone(), 109, false);
            let generation = manager.begin_generation();
            let cancel = Arc::new(AtomicBool::new(false));
            let list = manager
                .session()
                .create_file_list(&[temp.path().join("page.jpg")], &cancel, generation)
                .unwrap();
            assert_eq!(list.path().parent().unwrap(), root.join("ext-109"));
            assert!(list.path().exists());
        }
    }

    #[test]
    fn epub_materializer_stamp_changes_with_generation_not_source_attributes() {
        let path = Path::new("book.epub");
        let first = crate::pdf_loader::generation_target_for_test(path, 17, 4096);
        let second = crate::pdf_loader::generation_target_for_test(path, 18, 4096);
        assert_eq!(
            generation_file_stamp(&first).unwrap(),
            FileStamp {
                modified_ns: Some(17),
                size: 4096,
            }
        );
        assert_ne!(
            generation_file_stamp(&first).unwrap(),
            generation_file_stamp(&second).unwrap()
        );
    }

    #[test]
    fn reconverted_epub_materializer_reuses_only_current_generation_output() {
        let fixture = crate::epub_cache::reconverted_for_worker_test();
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 93, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let request = MaterializeRequest {
            raw_brightness: crate::raw::RawBrightness::default(),
            source: MaterializeSource::PdfPage {
                pdf_path: fixture.source.clone(),
                page_num: 0,
                password: None,
            },
            policy: MaterializePolicy::TempOriginal,
            page_edits: None,
            pdf_render_long_edge: 4096,
        };
        ensure_process_directory(&manager.inner).unwrap();
        let output = manager.inner.process_dir.join("current.png");
        std::fs::write(&output, b"already rendered in this run").unwrap();
        let key = CacheKey {
            raw_brightness: None,
            source: request.source.clone(),
            policy: request.policy,
            pdf_render_long_edge: 4096,
            edit_fingerprint: [0; 32],
        };
        let read = crate::pdf_loader::pinned_epub_target(&fixture.source).unwrap();
        manager.inner.state.lock().unwrap().cache.insert(
            key,
            CacheRecord {
                ai_results: Vec::new(),
                path: output.clone(),
                source_stamp: generation_file_stamp(&read).unwrap(),
                output_stamp: file_stamp(&output).unwrap(),
            },
        );
        let prepared = manager
            .session()
            .materialize(&request, &cancel, generation)
            .unwrap();
        assert_eq!(prepared.path(), output);
        assert_ne!(fixture.old.page_count, fixture.current.page_count);
    }

    #[test]
    fn zip_original_writes_exact_entry_bytes_and_reuses_valid_target() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        let original = b"exact compressed entry bytes\0\xff";
        write_test_zip(&zip_path, "nested/page.jpg", original);
        let manager = Materializer::new_at(temp.path().join("materialized"), 79, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let request = zip_request(&zip_path, "nested/page.jpg");
        let mut session = manager.session();
        let mut first = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(std::fs::read(first.path()).unwrap(), original);
        let first_path = first.path().to_path_buf();
        first.transfer_to_process_directory(false);
        drop(first);

        let mut second = session.materialize(&request, &cancel, generation).unwrap();
        assert_eq!(second.path(), first_path);
        std::fs::write(&first_path, b"changed output").unwrap();
        second.transfer_to_process_directory(false);
        drop(second);

        let mut after_output_change = session.materialize(&request, &cancel, generation).unwrap();
        assert_ne!(after_output_change.path(), first_path);
        assert_eq!(std::fs::read(after_output_change.path()).unwrap(), original);
        let after_output_change_path = after_output_change.path().to_path_buf();
        after_output_change.transfer_to_process_directory(false);
        drop(after_output_change);

        let changed_source = b"source entry changed and has a different size";
        write_test_zip(&zip_path, "nested/page.jpg", changed_source);
        let after_source_change = session.materialize(&request, &cancel, generation).unwrap();
        assert_ne!(after_source_change.path(), after_output_change_path);
        assert_eq!(
            std::fs::read(after_source_change.path()).unwrap(),
            changed_source
        );
    }

    #[test]
    fn atomic_lease_skips_foreign_collision_and_deletes_only_its_own_path() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 81, false);
        ensure_process_directory(&manager.inner).unwrap();
        let foreign = manager.inner.process_dir.join("page.jpg");
        std::fs::write(&foreign, b"foreign").unwrap();

        let lease = reserve_collision_path(&manager.inner, "page.jpg").unwrap();
        let leased_path = lease.path().to_path_buf();
        assert_ne!(leased_path, foreign);
        assert!(leased_path.exists());
        drop(lease);

        assert_eq!(std::fs::read(&foreign).unwrap(), b"foreign");
        assert!(!leased_path.exists());
        assert!(manager.inner.state.lock().unwrap().reserved.is_empty());
    }

    #[test]
    fn atomic_lease_writes_png_through_the_reserved_handle() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 84, false);
        ensure_process_directory(&manager.inner).unwrap();
        let mut lease = reserve_collision_path(&manager.inner, "page.png").unwrap();
        crate::capture::write_rgba_with_matte(
            lease.file_mut().unwrap(),
            crate::capture::CaptureFormat::Png,
            crate::capture::JpegMatte::Black,
            1,
            1,
            &[255, 0, 0, 255],
        )
        .unwrap();
        lease.flush().unwrap();
        let bytes = std::fs::read(lease.path()).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1, 1));
    }

    /// コピーは中身も名前も変えない。**再エンコードしない**ので、JPEG は JPEG のまま
    /// 渡り、ツールの「名前を付けて保存」にも利用者が知っている名前が出る。
    #[test]
    fn copying_a_real_file_preserves_its_bytes_and_its_name() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("original.jpg");
        std::fs::write(&source, b"not really a jpeg, but exact bytes matter").unwrap();
        let manager = Materializer::new_at(temp.path().join("materialized"), 81, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let request = MaterializeRequest {
            raw_brightness: crate::raw::RawBrightness::default(),
            source: MaterializeSource::File {
                path: source.clone(),
                image_page: true,
            },
            policy: MaterializePolicy::TempOriginal,
            page_edits: None,
            pdf_render_long_edge: 4096,
        };

        let prepared = manager
            .session()
            .materialize(&request, &cancel, generation)
            .unwrap();

        assert_ne!(
            prepared.path(),
            source,
            "元ファイルそのものを渡してはいけない"
        );
        assert!(!prepared.is_original());
        assert_eq!(
            prepared.path().file_name().unwrap().to_string_lossy(),
            "original.jpg"
        );
        assert_eq!(
            std::fs::read(prepared.path()).unwrap(),
            std::fs::read(&source).unwrap()
        );
    }
    /// 段が違えば出力が違うので、指紋も違わなければならない。同じにすると
    /// 「AI まで」で作った一時ファイルが「編集まで」の要求へ再利用される。
    #[test]
    fn the_fingerprint_separates_requests_that_bake_to_different_depths() {
        let for_stage = |stage| {
            edit_fingerprint(
                &crate::adjustment::AdjustParams::default(),
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                0,
                None,
                stage,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let edits = for_stage(crate::bake_stage::BakeStage::Edits);
        let ai = for_stage(crate::bake_stage::BakeStage::Ai);
        let display = for_stage(crate::bake_stage::BakeStage::DisplayAdjust);
        assert_ne!(edits, ai);
        assert_ne!(ai, display);
        assert_ne!(edits, display);
    }

    /// AI 段の**設定が変われば出力も変わる**ので、指紋も変わらなければならない。
    ///
    /// 実体化 cache は source stamp と指紋で再利用を決める。AI の設定が指紋に入っていな
    /// かったので、透過画像の AI 下地を黒→白に変えて再実行しても、前の黒下地のファイルを
    /// そのまま渡していた (v3.5.0 レビュー R05)。
    #[test]
    fn the_fingerprint_separates_requests_that_use_different_ai_settings() {
        let policy = |transparent_bg_mode, long_edge_px| crate::books::BookAiPolicy {
            feature_mode: crate::settings::AiFeatureMode::HighQuality,
            upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(long_edge_px),
            manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(long_edge_px),
            denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(long_edge_px),
            transparent_bg_mode,
        };
        let fingerprint = |ai_policy| {
            edit_fingerprint(
                &crate::adjustment::AdjustParams {
                    upscale_model: Some("auto".into()),
                    ..Default::default()
                },
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                0,
                None,
                crate::bake_stage::BakeStage::Ai,
                ai_policy,
                None,
                None,
                None,
            )
            .unwrap()
        };

        let black_bg = fingerprint(Some(policy(0, 4096)));

        assert_ne!(
            black_bg,
            fingerprint(Some(policy(1, 4096))),
            "AI の下地を変えたら別の出力"
        );
        assert_ne!(
            black_bg,
            fingerprint(Some(policy(0, 2048))),
            "AI の有効範囲を変えたら別の出力"
        );
        assert_ne!(
            black_bg,
            fingerprint(None),
            "AI を通す / 通さないは別の出力"
        );
    }

    #[test]
    fn edit_fingerprint_distinguishes_the_admitted_selection_definition() {
        let params = crate::adjustment::AdjustParams {
            upscale_model: Some("select:1".to_owned()),
            ..Default::default()
        };
        let fingerprint = |selection| {
            edit_fingerprint(
                &params,
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                0,
                None,
                crate::bake_stage::BakeStage::Ai,
                Some(crate::books::BookAiPolicy {
                    feature_mode: crate::settings::AiFeatureMode::HighQuality,
                    upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                    manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                    denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                    transparent_bg_mode: 0,
                }),
                None,
                None,
                selection,
            )
            .unwrap()
        };
        assert_eq!(fingerprint(Some(7)), fingerprint(Some(7)));
        assert_ne!(fingerprint(Some(7)), fingerprint(Some(8)));
        assert_ne!(fingerprint(None), fingerprint(Some(7)));
    }

    #[test]
    fn nomosuni_materializer_fingerprint_changes_with_downloaded_availability() {
        use crate::ai::upscale_slots::{
            SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot, UpscaleSelectionOwner,
        };
        let owner = UpscaleSelectionOwner::new([
            Some(UpscaleSelectSlot {
                name: "2x".into(),
                rule: UpscaleSelectRule::Size {
                    metric: SelectionSizeMetric::LongEdge,
                    threshold: 0,
                    at_least: Some("nomosuni_2x".into()),
                    below: None,
                },
            }),
            None,
            None,
            None,
            None,
        ]);
        for saved in ["nomosuni_2x", "select:1"] {
            let params = crate::adjustment::AdjustParams {
                upscale_model: Some(saved.into()),
                ..Default::default()
            };
            let fingerprint = |downloaded| {
                owner.publish_downloaded_pack(downloaded);
                let selection = owner
                    .capture()
                    .try_admit(params.upscale_request(), None)
                    .unwrap();
                edit_fingerprint(
                    &params,
                    crate::rotation_db::Rotation::None,
                    None,
                    None,
                    None,
                    &crate::conceal::ConcealPreset::default(),
                    None,
                    None,
                    0,
                    None,
                    crate::bake_stage::BakeStage::Ai,
                    Some(crate::books::BookAiPolicy {
                        feature_mode: crate::settings::AiFeatureMode::HighQuality,
                        upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                        manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                        denoise_limit: crate::ai::upscale::AiProcessSizeLimit::square(4096),
                        transparent_bg_mode: 0,
                    }),
                    None,
                    None,
                    selection.selection_digest(),
                )
                .unwrap()
            };
            assert_ne!(fingerprint(false), fingerprint(true));
        }
    }

    #[test]
    fn edit_fingerprint_covers_erase_tolerance_and_comic_source_dimensions() {
        let fingerprint = |tolerance, dimensions| {
            edit_fingerprint(
                &crate::adjustment::AdjustParams::default(),
                crate::rotation_db::Rotation::None,
                None,
                None,
                None,
                &crate::conceal::ConcealPreset::default(),
                None,
                None,
                tolerance,
                dimensions,
                crate::bake_stage::BakeStage::default(),
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let baseline = fingerprint(8, None);
        assert_ne!(baseline, fingerprint(9, None));
        assert_ne!(baseline, fingerprint(8, Some([1920, 1080])));
    }

    #[test]
    fn test_build_roots_are_unique_and_removed_with_the_last_owner() {
        let first = Materializer::new();
        let second = Materializer::new();
        // The same pid twice in one process must still get two roots: the
        // production rule refuses to reuse an existing process directory.
        assert_ne!(first.inner.temp_root, second.inner.temp_root);
        ensure_process_directory(&first.inner).unwrap();
        ensure_process_directory(&second.inner).unwrap();
        let first_root = first.inner.temp_root.clone();
        assert!(first.inner.process_dir.is_dir());

        // A session keeps the shared state (and so the root) alive.
        let session = first.session();
        drop(first);
        assert!(first_root.is_dir());
        drop(session);
        assert!(!first_root.exists());
        assert!(second.inner.process_dir.is_dir());
    }

    #[test]
    fn shutdown_removes_non_keep_files_but_retains_keep_temp_files() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        write_test_zip(&zip_path, "page.jpg", b"page");

        let mut normal = Materializer::new_at(temp.path().join("normal"), 83, false);
        let generation = normal.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut prepared = normal
            .session()
            .materialize(&zip_request(&zip_path, "page.jpg"), &cancel, generation)
            .unwrap();
        let normal_path = prepared.path().to_path_buf();
        prepared.transfer_to_process_directory(false);
        drop(prepared);
        normal.shutdown();
        assert!(!normal_path.exists());

        let mut keep = Materializer::new_at(temp.path().join("keep"), 84, false);
        let generation = keep.begin_generation();
        let mut prepared = keep
            .session()
            .materialize(&zip_request(&zip_path, "page.jpg"), &cancel, generation)
            .unwrap();
        let keep_path = prepared.path().to_path_buf();
        prepared.transfer_to_process_directory(true);
        drop(prepared);
        keep.shutdown();
        assert!(keep_path.exists());
    }

    /// 「元のファイル」を ZIP 内ページに要求されたら、**それらしい一時ファイルを黙って
    /// 渡さない**。渡すと「編集したのに反映されない」という一番分かりにくい失敗になる。
    #[test]
    fn the_real_file_policy_refuses_a_zip_page_instead_of_handing_over_a_lookalike() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        write_test_zip(&zip_path, "page.jpg", b"page");
        let manager = Materializer::new_at(temp.path().join("materialized"), 80, false);
        let generation = manager.begin_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut request = zip_request(&zip_path, "page.jpg");
        request.policy = MaterializePolicy::OriginalFile;
        let error = match manager.session().materialize(&request, &cancel, generation) {
            Ok(_) => panic!("a ZIP page has no original file to hand over"),
            Err(error) => error,
        };
        assert!(error.contains("元のファイルがありません"));
        assert!(error.contains("Ctrl+E"));
    }

    #[test]
    fn transferred_file_is_not_deleted_when_request_drops() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().to_path_buf(), 77, false);
        std::fs::create_dir_all(&manager.inner.process_dir).unwrap();
        manager.inner.state.lock().unwrap().initialized = true;
        let path = manager.inner.process_dir.join("page.png");
        std::fs::write(&path, b"png").unwrap();
        let stamp = file_stamp(&path).unwrap();
        let key = CacheKey {
            raw_brightness: None,
            source: MaterializeSource::File {
                path: temp.path().join("source.png"),
                image_page: true,
            },
            policy: MaterializePolicy::TempEdited,
            pdf_render_long_edge: 4096,
            edit_fingerprint: [0; 32],
        };
        let mut prepared = PreparedMaterializedFile::created(
            path.clone(),
            Arc::clone(&manager.inner),
            key,
            stamp,
            stamp,
        );
        prepared.transfer_to_process_directory(false);
        drop(prepared);
        assert!(path.exists());
    }

    #[test]
    fn uncommitted_file_is_deleted_when_request_drops() {
        let temp = tempfile::tempdir().unwrap();
        let manager = Materializer::new_at(temp.path().to_path_buf(), 78, false);
        std::fs::create_dir_all(&manager.inner.process_dir).unwrap();
        let path = manager.inner.process_dir.join("page.png");
        std::fs::write(&path, b"png").unwrap();
        let stamp = file_stamp(&path).unwrap();
        let key = CacheKey {
            raw_brightness: None,
            source: MaterializeSource::File {
                path: temp.path().join("source.png"),
                image_page: true,
            },
            policy: MaterializePolicy::TempEdited,
            pdf_render_long_edge: 4096,
            edit_fingerprint: [0; 32],
        };
        let prepared = PreparedMaterializedFile::created(
            path.clone(),
            Arc::clone(&manager.inner),
            key,
            stamp,
            stamp,
        );
        drop(prepared);
        assert!(!path.exists());
    }
}
