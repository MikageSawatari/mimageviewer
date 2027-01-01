use super::*;

/// レーティングフィルタを 1 アイテムに適用し、可視かを返す。
///
/// レーティング対象 (コンテナ + 画像系) は全 6 バケット (★なし + ★1〜5) で判定し、
/// 非レーティング対象 (Separator 等) は常に可視。
/// 「★5 のみ表示」操作で未評価フォルダが残らないよう、コンテナもページ系と
/// 同じ厳密フィルタに揃えた (★なしフォルダに入りたいときは「なし」を ON に戻す)。
///
/// 前提: 呼び出し側で `rating_filter` が全 ON でないことを確認済み
/// (全 ON なら全アイテム可視なのでそもそも呼ばない)。
pub(super) fn passes_rating_filter(item: &GridItem, stars: u8, rating_filter: &[bool; 6]) -> bool {
    if item.accepts_rating() {
        let s = stars as usize;
        s <= 5 && rating_filter[s]
    } else {
        true
    }
}

pub(super) fn cmp_option_last<T: Ord>(
    a: Option<T>,
    b: Option<T>,
    ascending: bool,
) -> std::cmp::Ordering {
    match (a, b) {
        (Some(a), Some(b)) if ascending => a.cmp(&b),
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

pub(super) fn path_extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub(super) fn format_details_duration(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return String::new();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(windows)]
pub(crate) fn format_details_timestamp(secs: i64, show_seconds: bool) -> String {
    if secs <= 0 {
        return String::new();
    }
    const WINDOWS_TICKS_PER_SEC: i128 = 10_000_000;
    const UNIX_TO_WINDOWS_SECS: i128 = 11_644_473_600;
    let ticks = (secs as i128 + UNIX_TO_WINDOWS_SECS) * WINDOWS_TICKS_PER_SEC;
    if ticks <= 0 || ticks > u64::MAX as i128 {
        return String::new();
    }

    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    use windows::Win32::System::Time::FileTimeToSystemTime;

    let ticks = ticks as u64;
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local_filetime = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    if unsafe { FileTimeToLocalFileTime(&filetime, &mut local_filetime) }.is_err()
        || unsafe { FileTimeToSystemTime(&local_filetime, &mut st) }.is_err()
    {
        return String::new();
    }
    if show_seconds {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    } else {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
        )
    }
}

#[cfg(not(windows))]
pub(crate) fn format_details_timestamp(secs: i64, _show_seconds: bool) -> String {
    if secs <= 0 {
        String::new()
    } else {
        secs.to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FacetField {
    Name,
    Kind,
    Ext,
    Place,
    AiModel,
    AiTool,
    Rating,
    ContentCategory,
    Tags,
    Date,
    Size,
    Duration,
    PageCount,
    Edits,
}

pub(super) enum DetailsSortPrimary {
    None,
    Text(String),
    U8(u8),
    U32(u32),
    U64(Option<u64>),
    I64(Option<i64>),
}

pub(super) struct DetailsSortRow {
    pub(super) idx: usize,
    pub(super) primary: DetailsSortPrimary,
    pub(super) name_key: crate::filename_sort::SortNameKey,
}

pub(super) fn facet_kind_for_item(item: &GridItem) -> crate::settings::FacetItemKind {
    use crate::settings::FacetItemKind;
    match item {
        GridItem::Folder(_) => FacetItemKind::Folder,
        GridItem::Image(_) => FacetItemKind::Image,
        GridItem::Video(_) => FacetItemKind::Video,
        GridItem::Audio(_) => FacetItemKind::Audio,
        GridItem::ZipFile(_) => FacetItemKind::Zip,
        GridItem::PdfFile(_) => FacetItemKind::Pdf,
        GridItem::ConvertibleArchive { .. } => FacetItemKind::Archive,
        GridItem::ZipImage { .. } => FacetItemKind::ZipImage,
        GridItem::PdfPage { .. } => FacetItemKind::PdfPage,
        GridItem::SearchContainer { .. } => FacetItemKind::SearchContainer,
        // ZipDir はネスト ZIP ツリーの仮想サブコンテナ。ZIP 内には実フォルダが無いので、
        // facet 上は Folder バケツに入れる (= 「フォルダ」絞り込みで子コンテナだけが出る)。
        GridItem::ZipDir { .. } => FacetItemKind::Folder,
        // ファイル名スタックの集約セルは画像の集まりなので Image バケツ (= 画像絞り込みで残る)。
        GridItem::Stack { .. } => FacetItemKind::Image,
        GridItem::CollectionPlaceholder {
            last_known_kind, ..
        } => match last_known_kind {
            crate::collection_store::CollectionResolvedKind::Folder => FacetItemKind::Folder,
            crate::collection_store::CollectionResolvedKind::Image
            | crate::collection_store::CollectionResolvedKind::Unresolved => FacetItemKind::Image,
            crate::collection_store::CollectionResolvedKind::Video => FacetItemKind::Video,
            crate::collection_store::CollectionResolvedKind::Audio => FacetItemKind::Audio,
            crate::collection_store::CollectionResolvedKind::Zip => FacetItemKind::Zip,
            crate::collection_store::CollectionResolvedKind::Pdf => FacetItemKind::Pdf,
            crate::collection_store::CollectionResolvedKind::ConvertibleArchive => {
                FacetItemKind::Archive
            }
        },
    }
}

pub(super) fn facet_ext_for_item(item: &GridItem) -> String {
    match item {
        GridItem::Folder(_) | GridItem::ZipDir { .. } => String::new(),
        GridItem::Image(p)
        | GridItem::Video(p)
        | GridItem::Audio(p)
        | GridItem::ZipFile(p)
        | GridItem::PdfFile(p)
        | GridItem::ConvertibleArchive { path: p, .. }
        | GridItem::SearchContainer { path: p, .. } => path_extension_lower(p),
        // ファイル名スタックの集約セルは代表画像の拡張子で facet 絞り込みに乗せる。
        GridItem::Stack { representative, .. } => path_extension_lower(representative),
        GridItem::ZipImage { entry_name, .. } => Path::new(entry_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase(),
        GridItem::PdfPage { .. } => "pdf".to_string(),
        GridItem::CollectionPlaceholder { path, .. } => path_extension_lower(path),
    }
}

pub(crate) fn tag_item_path(item: &GridItem) -> Option<&Path> {
    match item {
        GridItem::Folder(p)
        | GridItem::Image(p)
        | GridItem::Video(p)
        | GridItem::Audio(p)
        | GridItem::ZipFile(p)
        | GridItem::PdfFile(p)
        | GridItem::ConvertibleArchive { path: p, .. } => Some(p.as_path()),
        _ => None,
    }
}

pub(super) fn item_supports_tags(item: &GridItem) -> bool {
    tag_item_path(item).is_some()
}

pub(super) fn facet_tag_filter_applies(item: &GridItem) -> bool {
    // Audio は v2.3.0 でタグ対象 (tag_item_path / tag_ops) に加わったので、ファセットの
    // タグ絞り込みでも他のリーフ (Image/Video) と同様に評価対象にする。ここに入れないと
    // タグ絞り込み中も音声だけ全件素通しになり、付けたタグで絞れない
    // (review-v2.3.0 hunt P2)。Folder の素通しは意図的仕様のまま
    // (facet_tag_passthrough_for_folder_still_applies_date_filter で固定)。
    matches!(
        item,
        GridItem::Image(_)
            | GridItem::Video(_)
            | GridItem::Audio(_)
            | GridItem::ZipFile(_)
            | GridItem::PdfFile(_)
            | GridItem::ConvertibleArchive { .. }
    )
}

/// AI モデル/ツールのファセット絞り込みを **この種別に適用するか**。
///
/// `facet_tag_filter_applies` と同じ思想で、**スタック集約セルは対象外 = 素通し**にする。
/// スタックは隠れメンバーの AI メタデータを集約セル単体では評価できず、`facet_ai_model_values`
/// が常に空を返すため、ゲートしないと AI モデル/ツール絞り込み中に**スタックが全落ち**する
/// (= タグ絞り込みでは素通しなのに AI 絞り込みでは全消えする、という不整合になる)。
/// メンバー単位メタデータ (タグ / AI モデル / AI ツール) の絞り込みでは、スタックは
/// 一貫して素通し扱いにする (種別 / 拡張子の絞り込みは従来どおり代表画像で評価される)。
///
/// Image / ZipImage 以外の通常コンテナ (Folder / ZIP / PDF / 動画) は従来どおり「非該当で落とす」
/// 挙動を維持する (= AI モデル絞り込み中は AI 画像だけを見せる既存仕様、v1.7.0〜)。
pub(super) fn facet_ai_filter_applies(item: &GridItem) -> bool {
    !matches!(item, GridItem::Stack { .. })
}

/// `current` が `anchor` 配下 (= 同一 or 子孫) かを case-insensitive に判定する。
/// Windows の case-insensitive FS 対応 (`C:\Photos` と `c:\photos` を同一扱い)。
/// ドライブ文字は保持するので、cross-drive の偶然一致を起こさない
/// (例: `C:\books\vol1.zip` と `D:\books\vol1.zip` は別扱い)。
///
/// component-boundary も守る (`/books/book-a` と `/books/book-a-extra` を別扱い)。
pub(super) fn path_in_subtree_ci(current: &std::path::Path, anchor: &std::path::Path) -> bool {
    let norm = |p: &std::path::Path| {
        let mut key = p.to_string_lossy().to_lowercase().replace('\\', "/");
        // Ignore trailing separators, retaining absolute / and C:/ roots. In
        // particular C: (drive-relative) must not become equal to C:/.
        let root_len = if key.starts_with('/') {
            1
        } else if key.as_bytes().get(1) == Some(&b':') && key.as_bytes().get(2) == Some(&b'/') {
            3
        } else {
            0
        };
        key.truncate(key.trim_end_matches('/').len().max(root_len));
        key
    };
    let cur = norm(current);
    let anc = norm(anchor);
    if cur == anc {
        return true;
    }
    cur.strip_prefix(&anc)
        .is_some_and(|tail| anc.ends_with('/') || tail.starts_with('/'))
}

/// パスからファイル名のステム部分を小文字で取得するヘルパー。
pub(super) fn stem_lower(path: &std::path::Path) -> String {
    path.file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase()
}

/// ファイルパスが AI 生成メタデータ抽出対象の画像拡張子か (大文字小文字無視)。
pub(super) fn is_ai_metadata_path(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "jfif"
        )
    })
}

/// フルスクリーン画像のメタデータ (AI プロンプト / EXIF / XMP) を読み込むワーカー本体。
/// ZipImage は ZIP エントリを 1 回だけ開いて 3 パーサー間で bytes を共有する。
/// それ以外 (Image / Video) はファイルを直接パーサーに渡す。パーサー側で
/// 必要に応じて I/O を行う。XMP の JPEG/PNG/WebP は見出し・payload の部分読み。
/// EXIF は非表示で絞らない。表示・コピー側が利用時の設定で絞る。
pub(super) fn run_metadata_load(
    key: String,
    item: GridItem,
    relative_page_provenance: Option<crate::book_bookmarks::RelativePageProvenance>,
    cancel: &AtomicBool,
) -> Option<MetadataLoadResult> {
    // 各段で cancel チェック。ZIP の bytes 読み → AI → EXIF → XMP の順で重い。
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let (metadata, exif, xmp, panorama) = match &item {
        GridItem::Image(p) => {
            let verified_bytes = match relative_page_provenance.as_ref() {
                Some(provenance) if crate::editor_format::is_editor_path(p) => provenance
                    .open_verified()
                    .ok()
                    .and_then(|file| file.into_opened().metadata_bytes(Some(cancel)).ok()),
                Some(provenance) => provenance.read_verified().ok(),
                None => None,
            };
            if relative_page_provenance.is_some() && verified_bytes.is_none() {
                return Some(MetadataLoadResult {
                    key,
                    metadata: None,
                    exif: None,
                    xmp: None,
                    panorama: None,
                    sidecar: None,
                });
            }
            let metadata = match verified_bytes.as_ref() {
                Some(bytes) => crate::png_metadata::extract_metadata_from_bytes(bytes),
                None => crate::png_metadata::extract_metadata(p),
            };
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let exif = match verified_bytes.as_ref() {
                Some(bytes) => crate::exif_reader::read_exif_from_bytes(bytes, &[]),
                None => crate::exif_reader::read_exif(p, &[]),
            };
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            // xtw (X/Twitter) と GPano は同じ XMP packet を参照するので 1 回読み +
            // 1 回のパケット抽出にまとめる (Codex P2 第 19 ラウンド: 旧コードは
            // 2 回 fs::read + 2 回 extract を実行していた)。
            let bundle = match verified_bytes.as_ref() {
                Some(bytes) => crate::xmp_reader::read_xmp_bundle_from_bytes(bytes),
                None => crate::xmp_reader::read_xmp_bundle(p),
            };
            (metadata, exif, bundle.tweet, bundle.panorama)
        }
        GridItem::Video(p) => {
            // 動画は AI/EXIF/GPano なし、XMP xtw のみ (mXD が MP4/MOV に X/Twitter 情報を埋める)
            let xmp = crate::xmp_reader::read_tweet_info(p);
            (None, None, xmp, None)
        }
        GridItem::ZipImage {
            zip_path,
            entry_name,
        } => {
            // ZIP エントリは 1 回展開して bytes を 3 パーサーで共有する。
            // XMP 系 (xtw + GPano) も bundle で 1 回 extract に統合 (Codex P2 第 19)。
            let bytes = crate::zip_loader::read_entry_bytes(zip_path, entry_name).ok();
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let metadata = bytes
                .as_ref()
                .and_then(|b| crate::png_metadata::extract_metadata_from_bytes(b));
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let exif = bytes
                .as_ref()
                .and_then(|b| crate::exif_reader::read_exif_from_bytes(b, &[]));
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let bundle = bytes
                .as_ref()
                .map(|b| crate::xmp_reader::read_xmp_bundle_from_bytes(b))
                .unwrap_or_default();
            (metadata, exif, bundle.tweet, bundle.panorama)
        }
        _ => (None, None, None, None),
    };

    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    // 外部メタデータサイドカー (FS 画像のみ。docs §11)。動画 / ZIP 内画像 / PDF ページは
    // サイドカー対象外なので None (Codex P2-6: metadata_cache_key は Video も返すため
    // GridItem::Image で明示ゲートする)。
    let sidecar = match (&item, relative_page_provenance.as_ref()) {
        (GridItem::Image(_), Some(provenance)) => {
            crate::external_metadata::read_for_display_verified(provenance)
        }
        (GridItem::Image(p), None) => crate::external_metadata::read_for_display(p),
        _ => None,
    };

    Some(MetadataLoadResult {
        key,
        metadata,
        exif,
        xmp,
        panorama,
        sidecar,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailsMetaIoStage {
    CreatedAt,
    AiMetadataFile,
    AiMetadataArchive,
    ImageCatalogLoad,
    ImageDimensionsFile,
    ImageDimensionsArchive,
    VideoProbe,
    AudioProbe,
    MediaCatalogRead,
    MediaCatalogWrite,
    MediaSourceStamp,
    ContainerCatalogOpen,
    ZipCatalogRead,
    ZipEnumerate,
    ZipCatalogWrite,
    FolderCatalogRead,
    FolderCount,
    FolderCatalogWrite,
    RarCatalogRead,
    RarInspect,
    RarCatalogWrite,
    PdfCatalogRead,
    PdfEnumerate,
    PdfCatalogWrite,
}
impl DetailsMetaIoStage {
    fn log_word(self) -> &'static str {
        match self {
            Self::CreatedAt => "CreatedAt",
            Self::AiMetadataFile => "AiMetadataFile",
            Self::AiMetadataArchive => "AiMetadataArchive",
            Self::ImageCatalogLoad => "ImageCatalogLoad",
            Self::ImageDimensionsFile => "ImageDimensionsFile",
            Self::ImageDimensionsArchive => "ImageDimensionsArchive",
            Self::VideoProbe => "VideoProbe",
            Self::AudioProbe => "AudioProbe",
            Self::MediaCatalogRead => "MediaCatalogRead",
            Self::MediaCatalogWrite => "MediaCatalogWrite",
            Self::MediaSourceStamp => "MediaSourceStamp",
            Self::ContainerCatalogOpen => "ContainerCatalogOpen",
            Self::ZipCatalogRead => "ZipCatalogRead",
            Self::ZipEnumerate => "ZipEnumerate",
            Self::ZipCatalogWrite => "ZipCatalogWrite",
            Self::FolderCatalogRead => "FolderCatalogRead",
            Self::FolderCount => "FolderCount",
            Self::FolderCatalogWrite => "FolderCatalogWrite",
            Self::RarCatalogRead => "RarCatalogRead",
            Self::RarInspect => "RarInspect",
            Self::RarCatalogWrite => "RarCatalogWrite",
            Self::PdfCatalogRead => "PdfCatalogRead",
            Self::PdfEnumerate => "PdfEnumerate",
            Self::PdfCatalogWrite => "PdfCatalogWrite",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailsMetaCancelReason {
    BeforeTarget,
    PermitWait(DetailsMetaIoStage),
    AfterIo(DetailsMetaIoStage),
    BeforePublish,
    BeforeFinished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailsMetaEventKind {
    Stale,
    Item,
    Progress,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailsMetaWorkerExit {
    Completed,
    Stale,
    Cancelled(DetailsMetaCancelReason),
    ReceiverDisconnected(DetailsMetaEventKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailsPageCountError {
    Failed,
    Stale,
    Cancelled(DetailsMetaCancelReason),
}

fn ensure_page_count_revision(
    config: &DetailsPageCountConfig,
) -> Result<(), DetailsPageCountError> {
    ensure_page_count_revision_at(config, crate::susie_loader::pool_revision())
}

fn ensure_page_count_revision_at(
    config: &DetailsPageCountConfig,
    current: u64,
) -> Result<(), DetailsPageCountError> {
    if config.pool_revision == current {
        Ok(())
    } else {
        Err(DetailsPageCountError::Stale)
    }
}

fn finish_stale_details_session(
    generation: u64,
    tx: &mpsc::Sender<DetailsMetaEvent>,
) -> DetailsMetaWorkerExit {
    if tx.send(DetailsMetaEvent::Stale { generation }).is_err() {
        DetailsMetaWorkerExit::ReceiverDisconnected(DetailsMetaEventKind::Stale)
    } else {
        DetailsMetaWorkerExit::Stale
    }
}

const PAGE_COUNT_KINDS: [&str; 6] = ["zip", "zip_nested", "folder", "rar", "pdf", "epub"];

#[derive(Default)]
struct DetailsPageCountTrace {
    cache_hit: bool,
    nested_zip: bool,
}

#[derive(Default)]
struct DetailsPageCountPerf {
    targets: [usize; 6],
    cache_hits: [usize; 6],
    counted: [usize; 6],
    failed: usize,
    ms: f64,
}

impl DetailsPageCountPerf {
    fn kind(item: &GridItem, trace: &DetailsPageCountTrace) -> usize {
        match item {
            GridItem::ZipFile(_) => usize::from(trace.nested_zip),
            GridItem::Folder(_) => 2,
            GridItem::ConvertibleArchive { .. } => 3,
            GridItem::PdfFile(path)
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("epub")) =>
            {
                5
            }
            _ => 4,
        }
    }

    fn fields(&self) -> Vec<(&'static str, mimageviewer_safe_log::SafeValue)> {
        let by_kind = |values: &[usize; 6]| {
            mimageviewer_safe_log::SafeFields::from_pairs(
                PAGE_COUNT_KINDS
                    .iter()
                    .copied()
                    .zip(values.iter().map(|value| crate::perf_value!(value))),
            )
            .into_safe_value()
        };
        vec![
            ("page_targets", by_kind(&self.targets)),
            ("page_cache_hits", by_kind(&self.cache_hits)),
            ("page_counted", by_kind(&self.counted)),
            ("page_failed", crate::perf_value!(self.failed)),
            ("page_ms", crate::perf_value!(self.ms)),
        ]
    }
}

impl From<()> for DetailsPageCountError {
    fn from(_: ()) -> Self {
        Self::Failed
    }
}

fn details_pdf_catalog_stamp(
    read: Option<&crate::pdf_loader::ReadTarget>,
    source_mtime: i64,
    source_size: i64,
) -> Result<(i64, i64), DetailsPageCountError> {
    match read {
        Some(read) => read.stamp.generation_catalog_pair().ok_or(().into()),
        None => Ok((source_mtime, source_size)),
    }
}

fn record_details_meta_worker_exit(
    generation: u64,
    exit: DetailsMetaWorkerExit,
    page_perf: &DetailsPageCountPerf,
) {
    match exit {
        DetailsMetaWorkerExit::Completed | DetailsMetaWorkerExit::Stale => {}
        DetailsMetaWorkerExit::Cancelled(reason) => {
            let (reason, stage) = match reason {
                DetailsMetaCancelReason::BeforeTarget => ("BeforeTarget", None),
                DetailsMetaCancelReason::PermitWait(stage) => {
                    ("PermitWait", Some(stage.log_word()))
                }
                DetailsMetaCancelReason::AfterIo(stage) => ("AfterIo", Some(stage.log_word())),
                DetailsMetaCancelReason::BeforePublish => ("BeforePublish", None),
                DetailsMetaCancelReason::BeforeFinished => ("BeforeFinished", None),
            };
            crate::log!(
                "details-meta-load: cancelled generation={generation} reason={reason} stage={stage:?}"
            );
            if crate::perf::is_enabled() {
                crate::perf_event!(
                    "details_meta",
                    "load_cancelled",
                    seq = generation,
                    mimageviewer_safe_log::SafeFields::from_pairs(
                        [
                            ("reason", crate::perf_value!(reason)),
                            ("stage", crate::perf_value!(stage))
                        ]
                        .into_iter()
                        .chain(page_perf.fields())
                    )
                );
            }
        }
        DetailsMetaWorkerExit::ReceiverDisconnected(event) => {
            crate::log!(
                "details-meta-load: receiver disconnected generation={generation} event={event:?}"
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_details_meta_load(
    generation: u64,
    visible_targets: Vec<DetailsMetaTarget>,
    background_targets: Vec<DetailsMetaTarget>,
    initial_done: usize,
    initial_failed: usize,
    total: usize,
    cache_dir: PathBuf,
    catalog_admission: crate::catalog::CatalogAdmission,
    io_sem: Arc<crate::io_semaphore::GlobalIoSemaphore>,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DetailsMetaEvent>,
    priority_rx: mpsc::Receiver<Vec<DetailsMetaTarget>>,
    page_count_config: DetailsPageCountConfig,
) {
    let mut page_perf = DetailsPageCountPerf::default();
    let exit = run_details_meta_load_inner(
        generation,
        visible_targets,
        background_targets,
        initial_done,
        initial_failed,
        total,
        cache_dir,
        catalog_admission,
        io_sem,
        cancel,
        tx,
        priority_rx,
        page_count_config,
        &mut page_perf,
    );
    record_details_meta_worker_exit(generation, exit, &page_perf);
}

#[allow(clippy::too_many_arguments)]
fn run_details_meta_load_inner(
    generation: u64,
    visible_targets: Vec<DetailsMetaTarget>,
    background_targets: Vec<DetailsMetaTarget>,
    initial_done: usize,
    initial_failed: usize,
    total: usize,
    cache_dir: PathBuf,
    catalog_admission: crate::catalog::CatalogAdmission,
    io_sem: Arc<crate::io_semaphore::GlobalIoSemaphore>,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DetailsMetaEvent>,
    priority_rx: mpsc::Receiver<Vec<DetailsMetaTarget>>,
    page_count_config: DetailsPageCountConfig,
    page_perf: &mut DetailsPageCountPerf,
) -> DetailsMetaWorkerExit {
    const SLOW_AI_METADATA_ITEM_MS: f64 = 100.0;

    let perf_on = crate::perf::is_enabled();
    let worker_t0 = perf_on.then(std::time::Instant::now);
    let target_count = visible_targets.len() + background_targets.len();
    let processed_len = visible_targets
        .iter()
        .chain(background_targets.iter())
        .map(|target| target.idx)
        .max()
        .map_or(0, |max_idx| max_idx.saturating_add(1));
    let mut processed = vec![DetailsLazyFieldFlags::default(); processed_len];
    let mut failed_indices = vec![false; processed_len];
    let mut priority_targets = std::collections::VecDeque::new();
    let mut visible_targets = std::collections::VecDeque::from(visible_targets);
    let mut background_targets = std::collections::VecDeque::from(background_targets);
    let mut page_count_targets_requested = false;
    let mut done = initial_done;
    let mut failed = initial_failed;
    let mut ai_targets = 0usize;
    let mut ai_success = 0usize;
    let mut ai_empty = 0usize;
    let mut ai_fs_images = 0usize;
    let mut ai_zip_images = 0usize;
    let mut ai_png = 0usize;
    let mut ai_jpeg = 0usize;
    let mut ai_other_ext = 0usize;
    let mut ai_models_total = 0usize;
    let mut ai_tools_total = 0usize;
    let mut ai_total_ms_total = 0.0f64;
    let mut ai_permit_wait_ms_total = 0.0f64;
    let mut ai_extract_ms_total = 0.0f64;
    let mut ai_model_ms_total = 0.0f64;
    let mut ai_total_ms_max = 0.0f64;
    let mut ai_permit_wait_ms_max = 0.0f64;
    let mut ai_extract_ms_max = 0.0f64;
    let mut ai_slow_items = 0usize;
    let mut catalog_maps: std::collections::HashMap<
        PathBuf,
        Option<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    > = std::collections::HashMap::new();
    let mut container_catalogs = ContainerCatalogCache::new_admitted(8, catalog_admission);

    loop {
        if cancel.load(Ordering::Relaxed) {
            return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::BeforeTarget);
        }

        while let Ok(targets) = priority_rx.try_recv() {
            for target in targets {
                if target.idx >= processed.len() {
                    processed.resize(target.idx + 1, DetailsLazyFieldFlags::default());
                    failed_indices.resize(target.idx + 1, false);
                }
                let mut remaining = target.clone();
                remaining.remove_processed_fields(processed[target.idx]);
                if remaining.requested_fields().any() {
                    priority_targets.push_back(target);
                }
            }
        }
        let Some(mut target) = priority_targets
            .pop_front()
            .or_else(|| visible_targets.pop_front())
            .or_else(|| background_targets.pop_front())
        else {
            break;
        };
        if target.idx >= processed.len() {
            processed.resize(target.idx + 1, DetailsLazyFieldFlags::default());
            failed_indices.resize(target.idx + 1, false);
        }
        target.remove_processed_fields(processed[target.idx]);
        let requested_fields = target.requested_fields();
        if !requested_fields.any() {
            continue;
        }
        // priority duplicate と元の background target が同じ field を要求しても 1 回だけ処理する。
        // page-count のように後から追加された field は同じ idx でも落とさず差分だけ処理する。
        processed[target.idx].merge(requested_fields);
        page_count_targets_requested |= target.load_page_count;

        let mut created_at = None;
        let mut ai_metadata_checked = false;
        let mut ai_models = Vec::new();
        let mut ai_tool = None;
        let mut page_count = None;
        let mut page_count_checked = false;
        let mut page_count_failed = false;
        let mut zip_entry_bytes: Option<Vec<u8>> = None;
        let mut relative_page_bytes: Option<Vec<u8>> = None;
        let mut relative_page_bytes_loaded = false;
        let mut dims = if target.load_image_dims {
            target.warm_image_dims
        } else {
            None
        };
        let mut video_probe = DetailsMediaProbeOutcome::Unreadable;
        if target.load_page_count {
            let page_t0 = perf_on.then(std::time::Instant::now);
            let mut trace = DetailsPageCountTrace::default();
            let result = load_details_page_count_traced(
                &target,
                &cache_dir,
                &mut container_catalogs,
                &io_sem,
                &cancel,
                &page_count_config,
                &mut trace,
            );
            if let Some(t0) = page_t0 {
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                let kind = DetailsPageCountPerf::kind(&target.item, &trace);
                page_perf.targets[kind] += 1;
                page_perf.ms += ms;
                if trace.cache_hit {
                    page_perf.cache_hits[kind] += 1;
                } else if result.is_ok() {
                    page_perf.counted[kind] += 1;
                }
                if matches!(result, Err(DetailsPageCountError::Failed)) {
                    page_perf.failed += 1;
                }
                if ms >= 200.0 {
                    crate::perf_event!(
                        "details_meta",
                        "page_count_slow",
                        seq = generation,
                        {
                            "kind": PAGE_COUNT_KINDS[kind],
                            "ms": ms,
                            "cache": trace.cache_hit,
                        },
                    );
                }
            }
            if ensure_page_count_revision(&page_count_config).is_err() {
                return finish_stale_details_session(generation, &tx);
            }
            match result {
                Ok(count) => {
                    page_count = count;
                    page_count_checked = true;
                }
                Err(DetailsPageCountError::Stale) => {
                    return finish_stale_details_session(generation, &tx);
                }
                Err(DetailsPageCountError::Cancelled(reason)) => {
                    return DetailsMetaWorkerExit::Cancelled(reason);
                }
                Err(DetailsPageCountError::Failed) => {
                    page_count_checked = true;
                    page_count_failed = true;
                }
            }
        }
        if target.load_created_at
            && let Some(path) = details_created_time_path(&target.item)
        {
            created_at = {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, &cancel) else {
                    return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::PermitWait(
                        DetailsMetaIoStage::CreatedAt,
                    ));
                };
                let metadata = match target.relative_page_provenance.as_ref() {
                    Some(provenance) => provenance
                        .open_verified()
                        .ok()
                        .and_then(|opened| opened.metadata().ok()),
                    None => std::fs::metadata(path).ok(),
                };
                metadata.and_then(|m| m.created().ok().and_then(|t| system_time_to_unix_secs(t)))
            };
        }

        if target.load_ai_metadata {
            ai_targets += 1;
            let (ai_source, ai_ext) = match &target.item {
                GridItem::Image(path) => {
                    ai_fs_images += 1;
                    ("fs", path_extension_lower(path))
                }
                GridItem::ZipImage { entry_name, .. } => {
                    ai_zip_images += 1;
                    (
                        "zip",
                        path_extension_lower(std::path::Path::new(entry_name)),
                    )
                }
                _ => ("other", String::new()),
            };
            match ai_ext.as_str() {
                "png" => ai_png += 1,
                "jpg" | "jpeg" | "jfif" => ai_jpeg += 1,
                _ => ai_other_ext += 1,
            }

            ai_metadata_checked = true;
            let ai_total_t0 = perf_on.then(std::time::Instant::now);
            let mut item_permit_wait_ms = 0.0f64;
            let mut item_extract_ms = 0.0f64;
            let metadata = match &target.item {
                GridItem::Image(path) => {
                    let wait_t0 = perf_on.then(std::time::Instant::now);
                    let Some(_permit) = io_sem.acquire_cancellable(target.priority, &cancel) else {
                        return DetailsMetaWorkerExit::Cancelled(
                            DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::AiMetadataFile),
                        );
                    };
                    if let Some(t0) = wait_t0 {
                        item_permit_wait_ms += t0.elapsed().as_secs_f64() * 1000.0;
                    }
                    let extract_t0 = perf_on.then(std::time::Instant::now);
                    let metadata =
                        if let Some(provenance) = target.relative_page_provenance.as_ref() {
                            if crate::editor_format::is_editor_path(path) {
                                provenance.open_verified().ok().and_then(|file| {
                                    let file = file.into_opened();
                                    crate::png_metadata::extract_metadata_from_bytes(
                                        &file.metadata_bytes(Some(&cancel)).ok()?,
                                    )
                                })
                            } else {
                                if !relative_page_bytes_loaded {
                                    relative_page_bytes = provenance.read_verified().ok();
                                    relative_page_bytes_loaded = true;
                                }
                                relative_page_bytes.as_ref().and_then(|bytes| {
                                    crate::png_metadata::extract_metadata_from_bytes(bytes)
                                })
                            }
                        } else {
                            crate::png_metadata::extract_metadata(path)
                        };
                    if let Some(t0) = extract_t0 {
                        item_extract_ms += t0.elapsed().as_secs_f64() * 1000.0;
                    }
                    metadata
                }
                GridItem::ZipImage {
                    zip_path,
                    entry_name,
                } => {
                    if zip_entry_bytes.is_none() {
                        let wait_t0 = perf_on.then(std::time::Instant::now);
                        let Some(_permit) = io_sem.acquire_cancellable(target.priority, &cancel)
                        else {
                            return DetailsMetaWorkerExit::Cancelled(
                                DetailsMetaCancelReason::PermitWait(
                                    DetailsMetaIoStage::AiMetadataArchive,
                                ),
                            );
                        };
                        if let Some(t0) = wait_t0 {
                            item_permit_wait_ms += t0.elapsed().as_secs_f64() * 1000.0;
                        }
                        let extract_t0 = perf_on.then(std::time::Instant::now);
                        zip_entry_bytes =
                            crate::zip_loader::read_entry_bytes(zip_path, entry_name).ok();
                        if let Some(t0) = extract_t0 {
                            item_extract_ms += t0.elapsed().as_secs_f64() * 1000.0;
                        }
                    }
                    if cancel.load(Ordering::Relaxed) {
                        return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::AfterIo(
                            DetailsMetaIoStage::AiMetadataArchive,
                        ));
                    }
                    let extract_t0 = perf_on.then(std::time::Instant::now);
                    let metadata = zip_entry_bytes
                        .as_ref()
                        .and_then(|bytes| crate::png_metadata::extract_metadata_from_bytes(bytes));
                    if let Some(t0) = extract_t0 {
                        item_extract_ms += t0.elapsed().as_secs_f64() * 1000.0;
                    }
                    metadata
                }
                _ => None,
            };
            if let Some(t0) = ai_total_t0 {
                let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
                ai_total_ms_total += total_ms;
                ai_total_ms_max = ai_total_ms_max.max(total_ms);
                ai_permit_wait_ms_total += item_permit_wait_ms;
                ai_permit_wait_ms_max = ai_permit_wait_ms_max.max(item_permit_wait_ms);
                ai_extract_ms_total += item_extract_ms;
                ai_extract_ms_max = ai_extract_ms_max.max(item_extract_ms);
                if total_ms >= SLOW_AI_METADATA_ITEM_MS {
                    ai_slow_items += 1;
                    crate::perf_event!(
                        "details_meta",
                        "ai_item_slow",
                        seq = generation,
                        {
                            "ms": total_ms,
                            "permit_wait_ms": item_permit_wait_ms,
                            "extract_ms": item_extract_ms,
                            "source": ai_source,
                            "ext": match ai_ext.as_str() { "png" => "png", "jpg" => "jpg", "jpeg" => "jpeg", "jfif" => "jfif", _ => "other" },
                            "source_size": u64::try_from(target.source_size()).ok().map(mimageviewer_safe_log::RoundedBytes::new),
                            "priority": target.priority as u8,
                        },
                    );
                }
            }
            if let Some(meta) = metadata.as_ref() {
                ai_success += 1;
                let ai_model_t0 = perf_on.then(std::time::Instant::now);
                ai_models = crate::png_metadata::model_names(meta);
                ai_tool = crate::png_metadata::ai_tool_name(meta).map(str::to_string);
                if let Some(t0) = ai_model_t0 {
                    ai_model_ms_total += t0.elapsed().as_secs_f64() * 1000.0;
                }
                ai_models_total += ai_models.len();
                ai_tools_total += usize::from(ai_tool.is_some());
            } else {
                ai_empty += 1;
            }
        }

        if target.load_image_dims
            && dims.is_none()
            && let (Some(folder), Some(key)) =
                (target.catalog_folder.as_ref(), target.catalog_key.as_ref())
        {
            if !catalog_maps.contains_key(folder) {
                let map = {
                    let Some(_permit) = io_sem.acquire_cancellable(target.priority, &cancel) else {
                        return DetailsMetaWorkerExit::Cancelled(
                            DetailsMetaCancelReason::PermitWait(
                                DetailsMetaIoStage::ImageCatalogLoad,
                            ),
                        );
                    };
                    crate::catalog::CatalogDb::open_admitted(&cache_dir, folder, catalog_admission)
                        .and_then(|db| db.load_all())
                        .ok()
                };
                catalog_maps.insert(folder.clone(), map);
            }
            dims = catalog_maps
                .get(folder)
                .and_then(|m| m.as_ref())
                .and_then(|m| m.get(key))
                .filter(|entry| {
                    entry.mtime == target.source_mtime() && entry.file_size == target.source_size()
                })
                .and_then(|entry| entry.source_dims);
        }

        if target.load_image_dims
            && dims.is_none()
            && let GridItem::Image(path) = &target.item
        {
            let probed = {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, &cancel) else {
                    return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::PermitWait(
                        DetailsMetaIoStage::ImageDimensionsFile,
                    ));
                };
                if let Some(provenance) = target.relative_page_provenance.as_ref() {
                    if crate::editor_format::is_editor_path(path) {
                        provenance.open_verified().ok().and_then(|file| {
                            let file = file.into_opened();
                            crate::image_decode::builtin_dimensions(
                                crate::image_decode::Source::Handle {
                                    file: &file,
                                    hint: path
                                        .file_name()
                                        .and_then(|name| name.to_str())
                                        .unwrap_or(""),
                                },
                                crate::avif_decoder::Workload::Background,
                                Some(&cancel),
                            )?
                            .ok()
                            .map(|(w, h)| [w as usize, h as usize])
                        })
                    } else {
                        if !relative_page_bytes_loaded {
                            relative_page_bytes = provenance.read_verified().ok();
                        }
                        relative_page_bytes.as_deref().and_then(|bytes| {
                            crate::fast_resize::probe_dims_from_bytes_with_context(
                                bytes,
                                path.extension().and_then(|ext| ext.to_str()).unwrap_or(""),
                                crate::avif_decoder::Workload::Background,
                                Some(&cancel),
                            )
                        })
                    }
                } else {
                    crate::fast_resize::probe_dims_with_context(
                        path,
                        crate::avif_decoder::Workload::Background,
                        Some(&cancel),
                    )
                }
            };
            dims = probed.map(|[w, h]| (w as u32, h as u32));
        }

        if target.load_image_dims
            && dims.is_none()
            && let GridItem::ZipImage {
                zip_path,
                entry_name,
            } = &target.item
        {
            if zip_entry_bytes.is_none() {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, &cancel) else {
                    return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::PermitWait(
                        DetailsMetaIoStage::ImageDimensionsArchive,
                    ));
                };
                zip_entry_bytes = crate::zip_loader::read_entry_bytes(zip_path, entry_name).ok();
            }
            if cancel.load(Ordering::Relaxed) {
                return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::AfterIo(
                    DetailsMetaIoStage::ImageDimensionsArchive,
                ));
            }
            dims = zip_entry_bytes.as_deref().and_then(|bytes| {
                probe_image_dims_from_bytes_cancellable(bytes, entry_name, Some(&cancel))
            });
        }

        if target.load_image_dims
            && dims.is_none()
            && let GridItem::PdfPage {
                content_type: Some(crate::pdf_loader::PdfPageContentType::Raster { w, h }),
                ..
            } = &target.item
            && *w > 0
            && *h > 0
        {
            dims = Some((*w, *h));
        }

        if target.load_video_meta {
            match load_details_video_meta_with_probe(
                &target,
                &cache_dir,
                &mut container_catalogs,
                &io_sem,
                &cancel,
                |path, audio, cancel| {
                    if audio {
                        probe_audio_details(path, cancel)
                    } else {
                        probe_video_details(path, cancel)
                    }
                },
            ) {
                Ok(outcome) => video_probe = outcome,
                Err(reason) => return DetailsMetaWorkerExit::Cancelled(reason),
            }
        }

        if cancel.load(Ordering::Relaxed) {
            return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::BeforePublish);
        }
        // Media values belong to the captured source identity, including cache
        // hits. Revalidate at the event publication boundary as well as in the
        // loader, after any catalog writer wait.
        if target.load_video_meta {
            match details_media_source_is_current(&target, &io_sem, &cancel) {
                Ok(false) => video_probe = DetailsMediaProbeOutcome::Interrupted,
                Ok(true) => {}
                Err(reason) => return DetailsMetaWorkerExit::Cancelled(reason),
            }
        }
        let image_dims_failed = matches!(
            &target.item,
            GridItem::Image(_) | GridItem::ZipImage { .. } | GridItem::PdfPage { .. }
        ) && target.load_image_dims
            && dims.is_none();
        let video_meta_failed = target.load_video_meta
            && matches!(target.item, GridItem::Video(_) | GridItem::Audio(_))
            && !matches!(video_probe, DetailsMediaProbeOutcome::Read(_));
        let created_at_failed = target.load_created_at && created_at.is_none();
        let item_failed =
            page_count_failed || image_dims_failed || video_meta_failed || created_at_failed;
        if item_failed && !failed_indices[target.idx] {
            failed += 1;
            failed_indices[target.idx] = true;
        }
        let mut meta = DetailsLazyMeta {
            source_mtime: target.source_mtime(),
            source_size: target.source_size(),
            ..Default::default()
        };
        if target.load_created_at {
            meta.created_at = created_at;
            meta.created_at_failed = created_at_failed;
        }
        if target.load_ai_metadata {
            meta.ai_metadata_checked = ai_metadata_checked;
            meta.ai_models = ai_models;
            meta.ai_tool = ai_tool;
        }
        if target.load_page_count {
            meta.page_count = page_count;
            meta.page_count_checked = page_count_checked;
            meta.page_count_failed = page_count_failed;
            meta.page_count_pdf_password_revision = target.pdf_password_revision;
            meta.page_count_fingerprint = page_count_config.fingerprint;
            meta.page_count_generation = matches!(&target.item, GridItem::PdfFile(path)
                if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("epub")))
            .then_some(generation);
        }
        if target.load_image_dims {
            meta.image_dims = dims;
            meta.image_dims_failed = image_dims_failed;
        }
        if target.load_video_meta {
            meta.media = match video_probe {
                DetailsMediaProbeOutcome::Read(probe) => DetailsMediaMeta::Read(probe),
                DetailsMediaProbeOutcome::Unreadable => DetailsMediaMeta::Unreadable,
                DetailsMediaProbeOutcome::Interrupted => {
                    DetailsMediaMeta::RetryLater { generation }
                }
            };
        }
        if page_count_targets_requested && ensure_page_count_revision(&page_count_config).is_err() {
            return finish_stale_details_session(generation, &tx);
        }
        if tx
            .send(DetailsMetaEvent::Item {
                generation,
                key: target.key,
                meta,
                loaded: DetailsLazyFieldFlags {
                    page_count: target.load_page_count,
                    created_at: target.load_created_at,
                    ai_metadata: target.load_ai_metadata,
                    image_dims: target.load_image_dims,
                    video_meta: target.load_video_meta,
                },
            })
            .is_err()
        {
            return DetailsMetaWorkerExit::ReceiverDisconnected(DetailsMetaEventKind::Item);
        }

        done = (done + 1).min(total);
        if tx
            .send(DetailsMetaEvent::Progress {
                generation,
                done,
                total,
            })
            .is_err()
        {
            return DetailsMetaWorkerExit::ReceiverDisconnected(DetailsMetaEventKind::Progress);
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return DetailsMetaWorkerExit::Cancelled(DetailsMetaCancelReason::BeforeFinished);
    }
    if page_count_targets_requested && ensure_page_count_revision(&page_count_config).is_err() {
        return finish_stale_details_session(generation, &tx);
    }
    if let Some(t0) = worker_t0 {
        crate::perf_event!(
            "details_meta",
            "load_done",
            seq = generation,
            mimageviewer_safe_log::SafeFields::from_pairs(
                [
                    (
                        "ms",
                        crate::perf_value!(t0.elapsed().as_secs_f64() * 1000.0)
                    ),
                    ("targets", crate::perf_value!(target_count)),
                    ("total", crate::perf_value!(total)),
                    (
                        "processed",
                        crate::perf_value!(done.saturating_sub(initial_done))
                    ),
                    ("cached_done", crate::perf_value!(initial_done)),
                    ("failed", crate::perf_value!(failed)),
                    ("ai_targets", crate::perf_value!(ai_targets)),
                    ("ai_success", crate::perf_value!(ai_success)),
                    ("ai_empty", crate::perf_value!(ai_empty)),
                    ("ai_fs_images", crate::perf_value!(ai_fs_images)),
                    ("ai_zip_images", crate::perf_value!(ai_zip_images)),
                    ("ai_png", crate::perf_value!(ai_png)),
                    ("ai_jpeg", crate::perf_value!(ai_jpeg)),
                    ("ai_other_ext", crate::perf_value!(ai_other_ext)),
                    ("ai_models_total", crate::perf_value!(ai_models_total)),
                    ("ai_tools_total", crate::perf_value!(ai_tools_total)),
                    ("ai_total_ms", crate::perf_value!(ai_total_ms_total)),
                    (
                        "ai_permit_wait_ms",
                        crate::perf_value!(ai_permit_wait_ms_total)
                    ),
                    ("ai_extract_ms", crate::perf_value!(ai_extract_ms_total)),
                    ("ai_model_ms", crate::perf_value!(ai_model_ms_total)),
                    ("ai_total_max_ms", crate::perf_value!(ai_total_ms_max)),
                    (
                        "ai_permit_wait_max_ms",
                        crate::perf_value!(ai_permit_wait_ms_max)
                    ),
                    ("ai_extract_max_ms", crate::perf_value!(ai_extract_ms_max)),
                    ("ai_slow_items", crate::perf_value!(ai_slow_items))
                ]
                .into_iter()
                .chain(page_perf.fields())
            )
        );
    }
    if tx
        .send(DetailsMetaEvent::Finished { generation, failed })
        .is_err()
    {
        DetailsMetaWorkerExit::ReceiverDisconnected(DetailsMetaEventKind::Finished)
    } else {
        DetailsMetaWorkerExit::Completed
    }
}

#[cfg(test)]
mod relative_page_tests {
    use super::*;
    use std::path::Path;

    #[cfg(windows)]
    fn create_dir_link(target: &Path, link: &Path) -> bool {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
    }

    #[cfg(unix)]
    fn create_dir_link(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    fn write_png(path: &Path, width: u32, height: u32) {
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(width, height))
            .save(path)
            .unwrap();
    }

    #[test]
    fn metadata_and_sidecar_do_not_read_swapped_external_relative_page() {
        let temp = tempfile::tempdir().unwrap();
        let album = temp.path().join("album");
        let chapter = album.join("chapter");
        let parked = album.join("chapter-safe");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(chapter.join("page.jpg"), b"inside").unwrap();
        std::fs::write(chapter.join("page.jpg.txt"), b"inside-sidecar").unwrap();
        std::fs::write(outside.join("page.jpg"), b"outside-secret").unwrap();
        std::fs::write(outside.join("page.jpg.txt"), b"outside-sidecar").unwrap();
        let crate::book_bookmarks::RelativePagePathResolution::Existing(provenance) =
            crate::book_bookmarks::resolve_relative_page_path(&album, "chapter/page.jpg")
        else {
            panic!("safe page should materialize");
        };
        let item = GridItem::Image(provenance.candidate_path());
        let cancel = AtomicBool::new(false);

        let safe = run_metadata_load(
            "safe".to_string(),
            item.clone(),
            Some(provenance.clone()),
            &cancel,
        )
        .unwrap();
        assert!(matches!(
            safe.sidecar,
            Some(crate::external_metadata::SidecarDisplay::Text(ref text))
                if text == "inside-sidecar"
        ));

        std::fs::rename(&chapter, &parked).unwrap();
        if !create_dir_link(&outside, &chapter) {
            return;
        }
        let rejected =
            run_metadata_load("rejected".to_string(), item, Some(provenance), &cancel).unwrap();
        assert!(rejected.metadata.is_none());
        assert!(rejected.exif.is_none());
        assert!(rejected.xmp.is_none());
        assert!(rejected.panorama.is_none());
        assert!(rejected.sidecar.is_none());
    }

    #[test]
    fn details_metadata_does_not_probe_swapped_external_relative_page() {
        let temp = tempfile::tempdir().unwrap();
        let album = temp.path().join("album");
        let chapter = album.join("chapter");
        let parked = album.join("chapter-safe");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        write_png(&chapter.join("page.png"), 2, 2);
        write_png(&outside.join("page.png"), 9, 7);
        let crate::book_bookmarks::RelativePagePathResolution::Existing(provenance) =
            crate::book_bookmarks::resolve_relative_page_path(&album, "chapter/page.png")
        else {
            panic!("safe page should materialize");
        };
        let item = GridItem::Image(provenance.candidate_path());

        std::fs::rename(&chapter, &parked).unwrap();
        if !create_dir_link(&outside, &chapter) {
            return;
        }
        let target = DetailsMetaTarget {
            idx: 0,
            key: "relative-page".to_string(),
            item,
            relative_page_provenance: Some(provenance),
            source_identity: Some((1, 1)),
            catalog_folder: None,
            catalog_key: None,
            warm_image_dims: None,
            pdf_password_revision: None,
            load_page_count: false,
            load_created_at: false,
            load_ai_metadata: false,
            load_image_dims: true,
            load_video_meta: false,
            priority: crate::io_semaphore::IoPriority::Normal,
        };
        let (tx, rx) = mpsc::channel();
        run_details_meta_load(
            1,
            vec![target],
            Vec::new(),
            0,
            0,
            1,
            temp.path().join("cache"),
            crate::catalog::CatalogAccess::for_cache_dir(&temp.path().join("cache")).admit(),
            Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
            tx,
            mpsc::channel().1,
            DetailsPageCountConfig {
                pool_revision: crate::susie_loader::pool_revision(),
                fingerprint: 0,
                image_folder_options: None,
                pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
            },
        );
        let meta = rx
            .into_iter()
            .find_map(|event| match event {
                DetailsMetaEvent::Item { meta, .. } => Some(meta),
                _ => None,
            })
            .expect("details metadata result");
        assert!(meta.image_dims.is_none());
        assert!(meta.image_dims_failed);
    }
}

#[cfg(test)]
fn load_details_page_count(
    target: &DetailsMetaTarget,
    cache_dir: &Path,
    catalogs: &mut ContainerCatalogCache,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &Arc<AtomicBool>,
    config: &DetailsPageCountConfig,
) -> Result<Option<u32>, DetailsPageCountError> {
    load_details_page_count_traced(
        target,
        cache_dir,
        catalogs,
        io_sem,
        cancel,
        config,
        &mut DetailsPageCountTrace::default(),
    )
}

#[allow(clippy::too_many_arguments)]
fn load_details_page_count_traced(
    target: &DetailsMetaTarget,
    cache_dir: &Path,
    catalogs: &mut ContainerCatalogCache,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &Arc<AtomicBool>,
    config: &DetailsPageCountConfig,
    trace: &mut DetailsPageCountTrace,
) -> Result<Option<u32>, DetailsPageCountError> {
    load_details_page_count_with_pdf_enumerator_traced(
        target,
        cache_dir,
        catalogs,
        io_sem,
        cancel,
        config,
        trace,
        crate::susie_loader::pool_revision,
        |path, read, password, cancel| {
            let pages = if let Some(read) = read {
                crate::pdf_loader::enumerate_pages_with_read_target(
                    path,
                    read,
                    password,
                    Some(Arc::clone(cancel)),
                    crate::pdf_loader::EnumerateOptions::default(),
                )
                .map(|result| result.pages)
            } else {
                crate::pdf_loader::enumerate_pages_with_cancel(
                    path,
                    password,
                    Some(Arc::clone(cancel)),
                )
            }
            .map_err(|_| ())?;
            u32::try_from(pages.len()).map_err(|_| ())
        },
    )
}

fn visible_archive_page_count(
    entries: &[crate::zip_loader::ZipImageEntry],
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> Result<u32, DetailsPageCountError> {
    u32::try_from(
        entries
            .iter()
            .filter(|entry| {
                policy.allows_physical_file(Path::new(&entry.entry_name))
                    && entry
                        .container_ancestry
                        .iter()
                        .all(|origin| origin.allows(policy))
            })
            .count(),
    )
    .map_err(|_| DetailsPageCountError::Failed)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn load_details_page_count_with_pdf_enumerator(
    target: &DetailsMetaTarget,
    cache_dir: &Path,
    catalogs: &mut ContainerCatalogCache,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &Arc<AtomicBool>,
    config: &DetailsPageCountConfig,
    enumerate_pdf: impl FnOnce(
        &Path,
        Option<&crate::pdf_loader::ReadTarget>,
        Option<&str>,
        &Arc<AtomicBool>,
    ) -> Result<u32, ()>,
) -> Result<Option<u32>, DetailsPageCountError> {
    load_details_page_count_with_pdf_enumerator_traced(
        target,
        cache_dir,
        catalogs,
        io_sem,
        cancel,
        config,
        &mut DetailsPageCountTrace::default(),
        crate::susie_loader::pool_revision,
        enumerate_pdf,
    )
}

#[allow(clippy::too_many_arguments)]
fn load_details_page_count_with_pdf_enumerator_traced(
    target: &DetailsMetaTarget,
    cache_dir: &Path,
    catalogs: &mut ContainerCatalogCache,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &Arc<AtomicBool>,
    config: &DetailsPageCountConfig,
    trace: &mut DetailsPageCountTrace,
    current_pool_revision: impl Fn() -> u64,
    enumerate_pdf: impl FnOnce(
        &Path,
        Option<&crate::pdf_loader::ReadTarget>,
        Option<&str>,
        &Arc<AtomicBool>,
    ) -> Result<u32, ()>,
) -> Result<Option<u32>, DetailsPageCountError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DetailsPageCountError::Cancelled(
            DetailsMetaCancelReason::BeforeTarget,
        ));
    }
    ensure_page_count_revision_at(config, current_pool_revision())?;
    let default_visibility = crate::file_type_visibility::FileTypeVisibility::default();
    let visibility = config
        .image_folder_options
        .as_ref()
        .map_or(&default_visibility, |options| &options.file_type_visibility);
    let folder = target.catalog_folder.as_ref().ok_or(())?;
    let key = target.catalog_key.as_deref().ok_or(())?;
    // Metadata acquisition can fail during directory enumeration.  In that case
    // a zero identity is not safe for persistent reuse, so compute the value but
    // deliberately skip both lookup and writeback.
    let identity_is_cacheable = target.source_mtime() > 0
        && match &target.item {
            GridItem::ZipFile(_) | GridItem::PdfFile(_) => target.source_size() > 0,
            GridItem::Folder(_) => true,
            GridItem::ConvertibleArchive { .. } => target.source_size() > 0,
            _ => false,
        };
    // The catalog is only an optimization.  A corrupt/unwritable cache must not
    // make an otherwise readable container lose its page count.
    let catalog = if identity_is_cacheable {
        catalogs
            .get_or_open(cache_dir, folder, io_sem, target.priority, cancel)
            .map_err(DetailsPageCountError::Cancelled)?
    } else {
        None
    };

    match &target.item {
        GridItem::ZipFile(path) => {
            if let Some(catalog) = catalog {
                let cached = {
                    let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                        return Err(DetailsPageCountError::Cancelled(
                            DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::ZipCatalogRead),
                        ));
                    };
                    catalog.get_container_page_meta(
                        key,
                        crate::catalog::ContainerPageKind::Zip,
                        target.source_mtime(),
                        target.source_size(),
                        config.fingerprint,
                    )
                };
                if let Ok(Some(meta)) = cached {
                    trace.cache_hit = true;
                    ensure_page_count_revision_at(config, current_pool_revision())?;
                    return Ok(meta.page_count);
                }
            }
            let entries = {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::ZipEnumerate),
                    ));
                };
                crate::zip_loader::enumerate_image_entries_detailed_with_cancel(path, Some(cancel))
                    .map_err(|_| {
                        if cancel.load(Ordering::Relaxed) {
                            DetailsPageCountError::Cancelled(DetailsMetaCancelReason::AfterIo(
                                DetailsMetaIoStage::ZipEnumerate,
                            ))
                        } else {
                            DetailsPageCountError::Failed
                        }
                    })?
            };
            if cancel.load(Ordering::Relaxed) {
                return Err(DetailsPageCountError::Cancelled(
                    DetailsMetaCancelReason::AfterIo(DetailsMetaIoStage::ZipEnumerate),
                ));
            }
            trace.nested_zip = entries
                .entries
                .iter()
                .any(|entry| !entry.container_ancestry.is_empty());
            let count = visible_archive_page_count(&entries.entries, visibility)?;
            if let Some(catalog) = catalog {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::ZipCatalogWrite),
                    ));
                };
                ensure_page_count_revision_at(config, current_pool_revision())?;
                let _ = catalog.set_container_page_meta(
                    key,
                    crate::catalog::ContainerPageKind::Zip,
                    target.source_mtime(),
                    target.source_size(),
                    config.fingerprint,
                    Some(count),
                );
            }
            Ok(Some(count))
        }
        GridItem::Folder(path) => {
            let options = config.image_folder_options.as_ref().ok_or(())?;
            if let Some(catalog) = catalog {
                let cached = {
                    let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                        return Err(DetailsPageCountError::Cancelled(
                            DetailsMetaCancelReason::PermitWait(
                                DetailsMetaIoStage::FolderCatalogRead,
                            ),
                        ));
                    };
                    catalog.get_container_page_meta(
                        key,
                        crate::catalog::ContainerPageKind::Folder,
                        target.source_mtime(),
                        target.source_size(),
                        options.fingerprint,
                    )
                };
                if let Ok(Some(meta)) = cached {
                    trace.cache_hit = true;
                    ensure_page_count_revision_at(config, current_pool_revision())?;
                    return Ok(meta.page_count);
                }
            }
            let count = {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::FolderCount),
                    ));
                };
                crate::app::folder_scan::image_folder_page_count_with_cancel(
                    path,
                    options,
                    Some(cancel),
                )
                .map_err(|_| {
                    if cancel.load(Ordering::Relaxed) {
                        DetailsPageCountError::Cancelled(DetailsMetaCancelReason::AfterIo(
                            DetailsMetaIoStage::FolderCount,
                        ))
                    } else {
                        DetailsPageCountError::Failed
                    }
                })?
            };
            if cancel.load(Ordering::Relaxed) {
                return Err(DetailsPageCountError::Cancelled(
                    DetailsMetaCancelReason::AfterIo(DetailsMetaIoStage::FolderCount),
                ));
            }
            if let Some(catalog) = catalog {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::FolderCatalogWrite),
                    ));
                };
                ensure_page_count_revision_at(config, current_pool_revision())?;
                let _ = catalog.set_container_page_meta(
                    key,
                    crate::catalog::ContainerPageKind::Folder,
                    target.source_mtime(),
                    target.source_size(),
                    options.fingerprint,
                    count,
                );
            }
            Ok(count)
        }
        GridItem::ConvertibleArchive {
            path,
            format: crate::archive_converter::ArchiveFormat::Rar,
        } => {
            if let Some(catalog) = catalog {
                let cached = {
                    let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                        return Err(DetailsPageCountError::Cancelled(
                            DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::RarCatalogRead),
                        ));
                    };
                    catalog.get_container_page_meta(
                        key,
                        crate::catalog::ContainerPageKind::Archive,
                        target.source_mtime(),
                        target.source_size(),
                        config.fingerprint,
                    )
                };
                if let Ok(Some(meta)) = cached {
                    trace.cache_hit = true;
                    ensure_page_count_revision_at(config, current_pool_revision())?;
                    return Ok(meta.page_count);
                }
            }
            let count = {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::RarInspect),
                    ));
                };
                let inspection = crate::rar_loader::inspect_for_direct_read_cancelable(
                    path, cancel,
                )
                .map_err(|_| {
                    if cancel.load(Ordering::Relaxed) {
                        DetailsPageCountError::Cancelled(DetailsMetaCancelReason::AfterIo(
                            DetailsMetaIoStage::RarInspect,
                        ))
                    } else {
                        DetailsPageCountError::Failed
                    }
                })?;
                if inspection.decision != crate::rar_loader::RarDirectReadDecision::Direct {
                    None
                } else if visibility.is_all_visible() {
                    Some(inspection.summary.image_count)
                } else {
                    // The inspection summary describes the full conversion input. Only the
                    // restricted display policy needs a member listing to derive its count.
                    let entries = crate::rar_loader::enumerate_image_entries_detailed_with_cancel(
                        path,
                        Some(cancel),
                    )
                    .map_err(|_| {
                        if cancel.load(Ordering::Relaxed) {
                            DetailsPageCountError::Cancelled(DetailsMetaCancelReason::AfterIo(
                                DetailsMetaIoStage::RarInspect,
                            ))
                        } else {
                            DetailsPageCountError::Failed
                        }
                    })?;
                    Some(visible_archive_page_count(&entries.entries, visibility)?)
                }
            };
            if cancel.load(Ordering::Relaxed) {
                return Err(DetailsPageCountError::Cancelled(
                    DetailsMetaCancelReason::AfterIo(DetailsMetaIoStage::RarInspect),
                ));
            }
            if let Some(catalog) = catalog {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::RarCatalogWrite),
                    ));
                };
                ensure_page_count_revision_at(config, current_pool_revision())?;
                let _ = catalog.set_container_page_meta(
                    key,
                    crate::catalog::ContainerPageKind::Archive,
                    target.source_mtime(),
                    target.source_size(),
                    config.fingerprint,
                    count,
                );
            }
            Ok(count)
        }
        GridItem::PdfFile(path) => {
            // DPAPI 復号は metadata worker 上で行う。UI thread は暗号化ストアと
            // credential revision の snapshot だけを渡す。
            let pdf_password = config.pdf_passwords.get(path);
            let epub_read = if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
            {
                Some(crate::pdf_loader::resolve_read_target(path).map_err(|_| ())?)
            } else {
                None
            };
            let (stamp_mtime, stamp_size) = details_pdf_catalog_stamp(
                epub_read.as_ref(),
                target.source_mtime(),
                target.source_size(),
            )?;
            if let Some(catalog) = catalog {
                let cached = {
                    let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                        return Err(DetailsPageCountError::Cancelled(
                            DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::PdfCatalogRead),
                        ));
                    };
                    catalog.get_pdf_meta(key, stamp_mtime, stamp_size)
                };
                if let Ok(Some((count, password_required))) = cached {
                    if (password_required && pdf_password.is_none()) || count > 0 {
                        trace.cache_hit = true;
                        ensure_page_count_revision_at(config, current_pool_revision())?;
                        return Ok(
                            (count > 0 && (!password_required || pdf_password.is_some()))
                                .then_some(count),
                        );
                    }
                }
            }
            let count = {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::PdfEnumerate),
                    ));
                };
                enumerate_pdf(path, epub_read.as_ref(), pdf_password.as_deref(), cancel)?
            };
            if cancel.load(Ordering::Relaxed) {
                return Err(DetailsPageCountError::Cancelled(
                    DetailsMetaCancelReason::AfterIo(DetailsMetaIoStage::PdfEnumerate),
                ));
            }
            if count == 0 {
                return Ok(None);
            }
            if let Some(catalog) = catalog {
                let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                    return Err(DetailsPageCountError::Cancelled(
                        DetailsMetaCancelReason::PermitWait(DetailsMetaIoStage::PdfCatalogWrite),
                    ));
                };
                ensure_page_count_revision_at(config, current_pool_revision())?;
                let _ = catalog.set_pdf_meta(
                    key,
                    stamp_mtime,
                    stamp_size,
                    count,
                    pdf_password.is_some(),
                );
            }
            Ok(Some(count))
        }
        _ => Ok(None),
    }
}

/// Cross-folder details views (notably smart folders) can touch hundreds of
/// catalog DBs. Keep a small LRU instead of holding one SQLite connection per
/// parent folder until the entire metadata job finishes.
struct ContainerCatalogCache {
    capacity: usize,
    admission: crate::catalog::CatalogAdmission,
    entries: std::collections::HashMap<PathBuf, Option<crate::catalog::CatalogDb>>,
    lru: std::collections::VecDeque<PathBuf>,
}

impl ContainerCatalogCache {
    #[cfg(test)]
    fn new(capacity: usize, cache_dir: &Path) -> Self {
        Self::new_admitted(
            capacity,
            crate::catalog::CatalogAccess::for_cache_dir(cache_dir).admit(),
        )
    }

    fn new_admitted(capacity: usize, admission: crate::catalog::CatalogAdmission) -> Self {
        Self {
            capacity: capacity.max(1),
            admission,
            entries: std::collections::HashMap::new(),
            lru: std::collections::VecDeque::new(),
        }
    }

    fn get_or_open(
        &mut self,
        cache_dir: &Path,
        folder: &Path,
        io_sem: &crate::io_semaphore::GlobalIoSemaphore,
        priority: crate::io_semaphore::IoPriority,
        cancel: &AtomicBool,
    ) -> Result<Option<&crate::catalog::CatalogDb>, DetailsMetaCancelReason> {
        if let Some(position) = self.lru.iter().position(|entry| entry == folder) {
            self.lru.remove(position);
        }
        if !self.entries.contains_key(folder) {
            let opened = {
                let Some(_permit) = io_sem.acquire_cancellable(priority, cancel) else {
                    return Err(DetailsMetaCancelReason::PermitWait(
                        DetailsMetaIoStage::ContainerCatalogOpen,
                    ));
                };
                crate::catalog::CatalogDb::open_admitted(cache_dir, folder, self.admission).ok()
            };
            self.entries.insert(folder.to_path_buf(), opened);
        }
        self.lru.push_back(folder.to_path_buf());
        while self.entries.len() > self.capacity {
            let Some(oldest) = self.lru.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        Ok(self.entries.get(folder).and_then(Option::as_ref))
    }
}

pub(crate) fn probe_image_dims_from_bytes(bytes: &[u8], hint: &str) -> Option<(u32, u32)> {
    probe_image_dims_from_bytes_cancellable(bytes, hint, None)
}
fn probe_image_dims_from_bytes_cancellable(
    bytes: &[u8],
    hint: &str,
    cancel: Option<&AtomicBool>,
) -> Option<(u32, u32)> {
    if crate::raw_format::is_raw_path(std::path::Path::new(hint)) {
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(bytes))
            .ok()?
            .developed_dims;
        return Some((dims[0], dims[1]));
    }
    if let Some(result) = crate::image_decode::builtin_dimensions(
        crate::image_decode::Source::Bytes { bytes, hint },
        crate::avif_decoder::Workload::Background,
        cancel,
    ) {
        return result.ok();
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (mut w, mut h) = reader.into_dimensions().ok()?;
    let orientation = crate::thumb_loader::read_exif_orientation_from_bytes(bytes);
    if matches!(orientation, 5..=8) {
        std::mem::swap(&mut w, &mut h);
    }
    Some((w, h))
}

pub(super) fn system_time_to_unix_secs(time: std::time::SystemTime) -> Option<i64> {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
}

pub(super) fn details_created_time_path(item: &GridItem) -> Option<&Path> {
    match item {
        GridItem::Folder(path)
        | GridItem::Image(path)
        | GridItem::Video(path)
        | GridItem::Audio(path)
        | GridItem::ZipFile(path)
        | GridItem::PdfFile(path) => Some(path.as_path()),
        GridItem::ConvertibleArchive { path, .. } | GridItem::SearchContainer { path, .. } => {
            Some(path.as_path())
        }
        // ファイル名スタック: 代表画像の作成日時を使う (実ファイル)。
        GridItem::Stack { representative, .. } => Some(representative.as_path()),
        GridItem::ZipImage { .. }
        | GridItem::ZipDir { .. }
        | GridItem::PdfPage { .. }
        | GridItem::CollectionPlaceholder { .. } => None,
    }
}

pub(super) enum DetailsMediaProbeOutcome {
    Read(DetailsVideoProbe),
    Unreadable,
    /// Cancellation, deadline expiry, transient I/O and obsolete identities do
    /// not establish a persistent failure.
    Interrupted,
}

fn details_media_source_is_current(
    target: &DetailsMetaTarget,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &AtomicBool,
) -> Result<bool, DetailsMetaCancelReason> {
    let Some(identity) = target.source_identity else {
        return Ok(true);
    };
    let path = match &target.item {
        GridItem::Video(path) | GridItem::Audio(path) => path,
        _ => return Ok(true),
    };
    let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
        return Err(DetailsMetaCancelReason::PermitWait(
            DetailsMetaIoStage::MediaSourceStamp,
        ));
    };
    let current = crate::catalog::media_source_identity(path) == Some(identity);
    if cancel.load(Ordering::Relaxed) {
        return Err(DetailsMetaCancelReason::AfterIo(
            DetailsMetaIoStage::MediaSourceStamp,
        ));
    }
    Ok(current)
}

fn load_details_video_meta_with_probe(
    target: &DetailsMetaTarget,
    cache_dir: &Path,
    catalogs: &mut ContainerCatalogCache,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    cancel: &AtomicBool,
    probe: impl FnOnce(&Path, bool, &AtomicBool) -> DetailsMediaProbeOutcome,
) -> Result<DetailsMediaProbeOutcome, DetailsMetaCancelReason> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DetailsMetaCancelReason::BeforeTarget);
    }
    let (path, audio, stage) = match &target.item {
        GridItem::Video(path) => (path, false, DetailsMetaIoStage::VideoProbe),
        GridItem::Audio(path) => (path, true, DetailsMetaIoStage::AudioProbe),
        _ => return Ok(DetailsMediaProbeOutcome::Unreadable),
    };
    // Unavailable enumeration stamps must not become reusable zero identities.
    // Missing keys or an unavailable DB leave the original probe path intact.
    let catalog_identity = target
        .catalog_folder
        .as_ref()
        .zip(target.catalog_key.as_deref())
        .filter(|_| target.source_identity.is_some());
    let catalog = if let Some((folder, _)) = catalog_identity {
        catalogs.get_or_open(cache_dir, folder, io_sem, target.priority, cancel)?
    } else {
        None
    };
    if let (Some(catalog), Some((_, key))) = (catalog, catalog_identity) {
        let cached = {
            let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                return Err(DetailsMetaCancelReason::PermitWait(
                    DetailsMetaIoStage::MediaCatalogRead,
                ));
            };
            catalog.get_video_meta(key, target.source_mtime(), target.source_size())
        };
        if cancel.load(Ordering::Relaxed) {
            return Err(DetailsMetaCancelReason::AfterIo(
                DetailsMetaIoStage::MediaCatalogRead,
            ));
        }
        if let Ok(Some(cached)) = cached {
            if !details_media_source_is_current(target, io_sem, cancel)? {
                return Ok(DetailsMediaProbeOutcome::Interrupted);
            }
            let outcome = match cached {
                crate::catalog::VideoMeta::Read {
                    duration_secs,
                    dims,
                    codec,
                } => DetailsMediaProbeOutcome::Read(DetailsVideoProbe {
                    duration_secs,
                    dims,
                    codec,
                }),
                crate::catalog::VideoMeta::Unreadable => DetailsMediaProbeOutcome::Unreadable,
            };
            media_metadata_perf(target, "media_cache_hit", &outcome, None);
            return Ok(outcome);
        }
    }
    let started = crate::perf::is_enabled().then(std::time::Instant::now);
    let outcome = {
        let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
            return Err(DetailsMetaCancelReason::PermitWait(stage));
        };
        probe(path, audio, cancel)
    };
    media_metadata_perf(target, "media_probe", &outcome, started);
    if cancel.load(Ordering::Relaxed) {
        return Err(DetailsMetaCancelReason::AfterIo(stage));
    }
    if !details_media_source_is_current(target, io_sem, cancel)? {
        return Ok(DetailsMediaProbeOutcome::Interrupted);
    }
    if let (Some(catalog), Some((_, key))) = (catalog, catalog_identity) {
        let persisted = match &outcome {
            DetailsMediaProbeOutcome::Read(probe) => Some(crate::catalog::VideoMeta::Read {
                duration_secs: probe.duration_secs,
                dims: probe.dims,
                codec: probe.codec.clone(),
            }),
            DetailsMediaProbeOutcome::Unreadable => Some(crate::catalog::VideoMeta::Unreadable),
            DetailsMediaProbeOutcome::Interrupted => None,
        };
        if let Some(persisted) = persisted {
            let Some(_permit) = io_sem.acquire_cancellable(target.priority, cancel) else {
                return Err(DetailsMetaCancelReason::PermitWait(
                    DetailsMetaIoStage::MediaCatalogWrite,
                ));
            };
            let saved = catalog.set_video_meta(
                path,
                key,
                target.source_mtime(),
                target.source_size(),
                &persisted,
                cancel,
            );
            if cancel.load(Ordering::Relaxed) {
                return Err(DetailsMetaCancelReason::AfterIo(
                    DetailsMetaIoStage::MediaCatalogWrite,
                ));
            }
            if matches!(saved, Ok(false)) {
                return Ok(DetailsMediaProbeOutcome::Interrupted);
            }
        }
    }
    Ok(
        if details_media_source_is_current(target, io_sem, cancel)? {
            outcome
        } else {
            DetailsMediaProbeOutcome::Interrupted
        },
    )
}

fn media_metadata_perf(
    target: &DetailsMetaTarget,
    event: &str,
    outcome: &DetailsMediaProbeOutcome,
    started: Option<std::time::Instant>,
) {
    if crate::perf::is_enabled() {
        {
            let fields = crate::perf_fields!(    "outcome": match outcome {
                        DetailsMediaProbeOutcome::Read(_) => "read",
                        DetailsMediaProbeOutcome::Unreadable => "unreadable",
                        DetailsMediaProbeOutcome::Interrupted => "interrupted",
                    },
    "ms": started.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0),
    "audio": matches!(target.item, GridItem::Audio(_)));
            crate::perf_event!(
                "details_meta",
                event,
                optional_key = Some(&target.key),
                seq = 0,
                fields
            )
        };
    }
}

/// Owns interruption classification across the FFmpeg callback and final result.
/// The latch preserves a callback interruption even if FFmpeg later returns success.
struct DetailsProbeInterrupt<'a> {
    cancel: &'a AtomicBool,
    deadline: std::time::Instant,
    interrupted: std::cell::Cell<bool>,
}

impl DetailsProbeInterrupt<'_> {
    fn should_interrupt(&self) -> bool {
        if self.cancel.load(Ordering::Relaxed) || std::time::Instant::now() >= self.deadline {
            self.interrupted.set(true);
        }
        self.interrupted.get()
    }

    fn finish(
        &self,
        result: Result<DetailsVideoProbe, ffmpeg_the_third::Error>,
    ) -> DetailsMediaProbeOutcome {
        if self.should_interrupt() {
            DetailsMediaProbeOutcome::Interrupted
        } else {
            match result {
                Ok(result) => DetailsMediaProbeOutcome::Read(result),
                Err(
                    ffmpeg_the_third::Error::InvalidData
                    | ffmpeg_the_third::Error::DecoderNotFound
                    | ffmpeg_the_third::Error::DemuxerNotFound
                    | ffmpeg_the_third::Error::StreamNotFound,
                ) => DetailsMediaProbeOutcome::Unreadable,
                // Only file-content errors are eligible for the negative cache.
                // In particular errno, access, missing files, and unknown errors
                // remain retryable even when FFmpeg did not invoke the callback.
                Err(_) => DetailsMediaProbeOutcome::Interrupted,
            }
        }
    }
}

pub(super) fn probe_video_details(path: &Path, cancel: &AtomicBool) -> DetailsMediaProbeOutcome {
    probe_media_details(path, cancel, false)
}

/// Audio retains the same duration/codec semantics and stores NULL dimensions.
pub(super) fn probe_audio_details(path: &Path, cancel: &AtomicBool) -> DetailsMediaProbeOutcome {
    probe_media_details(path, cancel, true)
}

fn probe_media_details(path: &Path, cancel: &AtomicBool, audio: bool) -> DetailsMediaProbeOutcome {
    use ffmpeg_the_third as ffmpeg;

    let interrupt = DetailsProbeInterrupt {
        cancel,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(10),
        interrupted: std::cell::Cell::new(false),
    };
    if interrupt.should_interrupt() {
        return DetailsMediaProbeOutcome::Interrupted;
    }
    // Initialization failure says nothing definitive about this file.
    if ffmpeg::init().is_err() {
        return DetailsMediaProbeOutcome::Interrupted;
    }
    let result = (|| {
        let input = ffmpeg::format::input_with_interrupt(path, || interrupt.should_interrupt())?;
        if interrupt.should_interrupt() {
            return Err(ffmpeg::Error::Exit);
        }
        let details =
            crate::media_tags::probe_input_details(&input, audio, || interrupt.should_interrupt())?;
        Ok(DetailsVideoProbe {
            duration_secs: details.duration_secs,
            dims: details.dims,
            codec: details.codec,
        })
    })();
    interrupt.finish(result)
}

pub(super) fn ctrl_f_progress_total(items: &[GridItem], eligible: Option<&[bool]>) -> usize {
    eligible
        .map(|flags| flags.iter().take(items.len()).filter(|&&flag| flag).count())
        .unwrap_or(items.len())
}

pub(super) fn mark_ctrl_f_progress(progress: Option<&SearchProgressShared>, matched: bool) {
    if let Some(progress) = progress {
        progress.mark_item_done(matched);
    }
}

const METADATA_SEARCH_PASS2_THREADS: usize = 8;

struct MetadataSearchXmpRead {
    value: Option<crate::xmp_reader::XmpTweetInfo>,
    bytes_read: u64,
}

type MetadataSearchXmpSlots = std::sync::Mutex<
    std::collections::HashMap<String, std::sync::Arc<std::sync::OnceLock<MetadataSearchXmpRead>>>,
>;

struct MetadataSearchItemResult {
    idx: usize,
    matched: bool,
    read_key: Option<String>,
    bytes_read: u64,
    unmeasured_video_read: bool,
}

struct MetadataSearchPass2<'a> {
    tokens: &'a [crate::search_query::Token],
    xmp_snapshot: &'a std::collections::HashMap<String, Option<crate::xmp_reader::XmpTweetInfo>>,
    derived_texts: &'a std::collections::HashMap<usize, String>,
    mode: crate::search_query::MatchMode,
    cancel: &'a AtomicBool,
    progress: Option<&'a SearchProgressShared>,
    use_name: bool,
    use_png: bool,
    use_exif: bool,
    use_xmp: bool,
    use_video_meta: bool,
    use_sidecar: bool,
    fallback_contributes: bool,
    xmp_slots: MetadataSearchXmpSlots,
}

impl MetadataSearchPass2<'_> {
    fn process(&self, idx: usize, item: &GridItem) -> Option<MetadataSearchItemResult> {
        if self.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let (path, is_image) = match item {
            GridItem::Image(path) => (path, true),
            GridItem::Video(path) => (path, false),
            _ => return None,
        };
        if !self.fallback_contributes && !self.derived_texts.contains_key(&idx) {
            mark_ctrl_f_progress(self.progress, false);
            return Some(MetadataSearchItemResult {
                idx,
                matched: false,
                read_key: None,
                bytes_read: 0,
                unmeasured_video_read: false,
            });
        }

        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_string();
        let mut bytes_read = 0_u64;
        let mut read_any = false;
        let mut unmeasured_video_read = false;
        let (mut meta_text, meta_origin) = if is_image && self.use_png && is_ai_metadata_path(path)
        {
            let read = crate::png_metadata::build_searchable_from_path_counted(path);
            bytes_read = bytes_read.saturating_add(read.bytes_read);
            read_any |= read.bytes_read > 0;
            (read.text, read.origin)
        } else {
            (String::new(), None)
        };
        if let Some(caption) = self.derived_texts.get(&idx) {
            meta_text.push('\n');
            meta_text.push_str(caption);
        }
        // 1 項目のうちに最大 4 回 file を読むので、読み終えるたびに取消を見る。
        // これが無いと、取り消した検索の worker が残りの読みを最後まで続け、
        // 次の検索が新しい pool を建てるたびに並列読みが積み上がる。
        if self.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let name_for_hay = if self.use_name { name.as_str() } else { "" };
        let hay_no_xmp = hay_of(&meta_text, name_for_hay, None);
        let matched = match crate::search_query::decide_partial_with_mode(
            self.tokens,
            &hay_no_xmp,
            self.mode,
        ) {
            crate::search_query::PartialResult::Decided(value) => value,
            crate::search_query::PartialResult::NeedsMore => {
                if self.cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let key = crate::adjustment_db::normalize_path(path);
                let xmp_opt = if self.use_xmp {
                    if let Some(cached) = self.xmp_snapshot.get(&key) {
                        cached.clone()
                    } else {
                        let slot =
                            {
                                let mut slots = self.xmp_slots.lock().unwrap();
                                std::sync::Arc::clone(slots.entry(key.clone()).or_insert_with(
                                    || std::sync::Arc::new(std::sync::OnceLock::new()),
                                ))
                            };
                        let read = slot.get_or_init(|| {
                            let read = crate::xmp_reader::read_tweet_info_counted(path);
                            MetadataSearchXmpRead {
                                value: read.info,
                                bytes_read: read.bytes_read,
                            }
                        });
                        read_any |= read.bytes_read > 0;
                        read.value.clone()
                    }
                } else {
                    None
                };

                if self.cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let mut extended_meta = meta_text;
                if is_image && self.use_exif {
                    let read = crate::exif_reader::read_exif_counted(path, &[]);
                    bytes_read = bytes_read.saturating_add(read.bytes_read);
                    read_any |= read.bytes_read > 0;
                    if let Some(exif) = read.info {
                        let exif_part = exif_hay(
                            &exif,
                            meta_origin.is_some_and(|origin| origin.suppresses_exif_user_comment()),
                        );
                        if !exif_part.is_empty() {
                            if !extended_meta.is_empty() {
                                extended_meta.push('\n');
                            }
                            extended_meta.push_str(&exif_part);
                        }
                    }
                }
                if self.cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if !is_image && self.use_video_meta {
                    // FFmpeg の demux I/O バイト数は取得できないが、file read 件数には含める。
                    read_any = true;
                    unmeasured_video_read = true;
                    let video_meta = crate::ingest_text::build_video_metadata_text(path);
                    if !video_meta.is_empty() {
                        if !extended_meta.is_empty() {
                            extended_meta.push('\n');
                        }
                        extended_meta.push_str(&video_meta);
                    }
                }
                if self.cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if is_image && self.use_sidecar {
                    let read = crate::external_metadata::read_search_text_counted(path);
                    bytes_read = bytes_read.saturating_add(read.bytes_read);
                    read_any |= read.bytes_read > 0;
                    if let Some(sidecar_text) = read.text
                        && !sidecar_text.is_empty()
                    {
                        if !extended_meta.is_empty() {
                            extended_meta.push('\n');
                        }
                        extended_meta.push_str(&sidecar_text);
                    }
                }
                let hay = hay_of(&extended_meta, name_for_hay, xmp_opt.as_ref());
                crate::search_query::matches_with_mode(self.tokens, &hay, self.mode)
            }
        };

        mark_ctrl_f_progress(self.progress, matched);
        Some(MetadataSearchItemResult {
            idx,
            matched,
            read_key: read_any.then(|| crate::adjustment_db::normalize_path(path)),
            bytes_read,
            unmeasured_video_read,
        })
    }
}

/// Ctrl+F メタデータ検索のワーカー本体。UI スレッドから spawn され、結果は
/// `SearchPending.rx` で受信される。`cancel` が立ったら中断して Cancelled を返す
/// (呼び出し側はキャンセル時に Pending をクリアするので Done のみ送る実装でも OK)。
pub(super) fn run_metadata_search(
    tokens: &[crate::search_query::Token],
    items: &[GridItem],
    eligible: Option<&[bool]>,
    xmp_snapshot: &std::collections::HashMap<String, Option<crate::xmp_reader::XmpTweetInfo>>,
    _fts_meta: Option<&std::sync::Arc<crate::fts_meta::FtsMetaDb>>,
    pdf_passwords: &crate::pdf_passwords::PdfPasswordStore,
    target: &crate::fts_index::SearchTarget,
    mode: crate::search_query::MatchMode,
    cancel: &AtomicBool,
    progress: Option<&SearchProgressShared>,
) -> SearchThreadResult {
    run_metadata_search_at(
        tokens,
        items,
        eligible,
        xmp_snapshot,
        pdf_passwords,
        target,
        mode,
        cancel,
        progress,
        &crate::ai_caption_db::CaptionDb::db_path(),
    )
}

/// 派生テキストの接続・読取は現在地フィルタのworkerだけが持つ。
fn metadata_search_derived_text(
    items: &[GridItem],
    eligible: Option<&[bool]>,
    caption_db_path: &Path,
    cancel: &AtomicBool,
    target: &crate::fts_index::SearchTarget,
) -> std::collections::HashMap<usize, String> {
    use crate::derived_text::{DerivedTextKind, DerivedTextPaths, Reader};
    let mut texts = std::collections::HashMap::<usize, String>::new();
    let paths = DerivedTextPaths::with_caption_path(caption_db_path.to_owned());
    for (kind, path) in paths
        .iter()
        .filter(|(kind, _)| target.includes(kind.source()))
    {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let reader = match Reader::open(kind, path) {
            Ok(Some(reader)) => reader,
            Ok(None) => continue,
            Err(error) => {
                crate::log!("metadata search: opening {kind:?} failed: {error}");
                continue;
            }
        };
        for (idx, item) in items.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if eligible.is_some_and(|flags| !flags.get(idx).copied().unwrap_or(false)) {
                continue;
            }
            let path = match (kind, item) {
                (
                    DerivedTextKind::Caption,
                    GridItem::Image(path)
                    | GridItem::Folder(path)
                    | GridItem::ZipFile(path)
                    | GridItem::PdfFile(path)
                    | GridItem::ConvertibleArchive { path, .. },
                ) => path,
                (DerivedTextKind::Transcript, GridItem::Video(path) | GridItem::Audio(path)) => {
                    path
                }
                _ => continue,
            };
            match reader.text(&crate::adjustment_db::normalize_path(path)) {
                Ok(text) if !text.is_empty() => {
                    let joined = texts.entry(idx).or_default();
                    if !joined.is_empty() {
                        joined.push(' ');
                    }
                    joined.push_str(&text);
                }
                Ok(_) => {}
                Err(error) => {
                    crate::log!("metadata search: reading {kind:?} failed: {error}")
                }
            }
        }
    }
    texts
}

fn run_metadata_search_at(
    tokens: &[crate::search_query::Token],
    items: &[GridItem],
    eligible: Option<&[bool]>,
    xmp_snapshot: &std::collections::HashMap<String, Option<crate::xmp_reader::XmpTweetInfo>>,
    pdf_passwords: &crate::pdf_passwords::PdfPasswordStore,
    target: &crate::fts_index::SearchTarget,
    mode: crate::search_query::MatchMode,
    cancel: &AtomicBool,
    progress: Option<&SearchProgressShared>,
    caption_db_path: &Path,
) -> SearchThreadResult {
    // Ctrl+F (現在地フィルタ) はインデックスを使わず、表示中アイテムを on-demand に
    // 判定する (docs/search-container-item-redesign.md §4.1)。構造アイテム
    // (Folder / ZipFile / PdfFile / ZipImage) も「持っている次元」で一貫して
    // 絞り込む: ファイル名は全種別が持ち、PDF は document info も持つ。
    let total_started = std::time::Instant::now();
    let pass1_started = total_started;
    let mut matches: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut scanned_items = 0_usize;
    let eligible_total = ctrl_f_progress_total(items, eligible);

    // §19 target フィルタ: target が含むソースだけを判定対象にする。
    let use_name = target.includes(crate::fts_index::SourceKind::Filename);
    let use_png = target.includes(crate::fts_index::SourceKind::PngPrompt);
    let use_exif = target.includes(crate::fts_index::SourceKind::Exif);
    let use_xmp = target.includes(crate::fts_index::SourceKind::XmpTweet);
    let use_video_meta = target.includes(crate::fts_index::SourceKind::VideoMeta);
    let use_pdf_meta = target.includes(crate::fts_index::SourceKind::PdfMeta);
    // 外部メタデータサイドカー (FS 画像のみ。docs §14-5)。TARGET_CHOICES は Ctrl+F/Ctrl+G
    // で共有されるので、ここで対応しないと「サイドカー」絞り込みが無反応・「すべて」が
    // サイドカーを取りこぼす。
    let use_sidecar = target.includes(crate::fts_index::SourceKind::Sidecar);
    let use_derived_text = crate::derived_text::stores()
        .any(|store| target.includes(store.derived_text.unwrap().source()));
    let derived_texts = if use_derived_text && !cancel.load(Ordering::Relaxed) {
        metadata_search_derived_text(items, eligible, caption_db_path, cancel, target)
    } else {
        std::collections::HashMap::new()
    };
    // Image / Video の fallback 経路は name/png/exif/xmp/video_meta/sidecar のいずれかが
    // 対象外なら、読み込んだ派生テキストだけで評価できる項目以外の per-file 走査を避ける。
    let fallback_contributes =
        use_name || use_png || use_exif || use_xmp || use_video_meta || use_sidecar;

    // Pass 1: 構造アイテム + ZIP 内画像 (名前照合中心、PDF のみ document info I/O)。
    // 構造アイテムも一貫して絞り込む (§4.1): 名前がマッチしないものは非表示にする。
    // 本は保存済みの説明文も持つ。EXIF 等、持たない次元だけの指定なら非表示になる。
    for (idx, item) in items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if eligible.is_some_and(|flags| !flags.get(idx).copied().unwrap_or(false)) {
            continue;
        }
        let processed_in_pass1 = match item {
            GridItem::Folder(_)
            | GridItem::ZipFile(_)
            | GridItem::ConvertibleArchive { .. }
            | GridItem::ZipDir { .. }
            | GridItem::Stack { .. } => {
                // フォルダ / ZIP / 変換対象アーカイブ / ネスト ZIP 子コンテナ / スタック集約セル:
                // ファイル名 (basename = ZipDir は最後のセグメント、Stack は prefix キー) で照合。
                // 子/メンバーは読まず、本自身に保存された説明文だけを名前へ加える。
                let name = item.name();
                let hay = hay_of(
                    derived_texts.get(&idx).map(String::as_str).unwrap_or(""),
                    if use_name { &name } else { "" },
                    None,
                );
                if (use_name || derived_texts.contains_key(&idx))
                    && crate::search_query::matches_with_mode(tokens, &hay, mode)
                {
                    matches.insert(idx);
                }
                true
            }
            GridItem::CollectionPlaceholder { .. } => {
                if use_name && crate::search_query::matches_with_mode(tokens, &item.name(), mode) {
                    matches.insert(idx);
                }
                true
            }
            GridItem::PdfFile(path) => {
                let name = item.name();
                let name_hay = hay_of(
                    derived_texts.get(&idx).map(String::as_str).unwrap_or(""),
                    if use_name { &name } else { "" },
                    None,
                );
                // EPUB は変換済みでも内部タイトル・著者を検索しない。
                // 元ファイル名と保存済み説明文を対象にし、PDF Info の worker 要求は出さない。
                if path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
                {
                    if (use_name || derived_texts.contains_key(&idx))
                        && crate::search_query::matches_with_mode(tokens, &name_hay, mode)
                    {
                        matches.insert(idx);
                    }
                } else {
                    // PDF: ファイル名 + PDF document info を 1 つの hay にまとめて判定する
                    // (§4.1.1)。filename と title をまたぐクエリや exclude トークンを
                    // 正しく扱うため、Image/Video と同じ combined-hay 方式にする
                    // (2 つの hay を別々に matches すると "scan invoice" や
                    // "scan -draft" を取りこぼす — Codex P2)。まずファイル名だけで
                    // 部分判定し、結論が出れば document info の IPC を省く。
                    if use_pdf_meta {
                        match crate::search_query::decide_partial_with_mode(tokens, &name_hay, mode)
                        {
                            crate::search_query::PartialResult::Decided(true) => {
                                matches.insert(idx);
                            }
                            crate::search_query::PartialResult::Decided(false) => {}
                            crate::search_query::PartialResult::NeedsMore => {
                                // 保護 PDF でパスワード未保存なら get_document_info は
                                // 失敗 → doc_text 空 = ファイル名のみで判定 (= 非マッチ)。
                                let password = pdf_passwords.get(path);
                                let doc_text =
                                    crate::pdf_loader::get_document_info(path, password.as_deref())
                                        .map(|info| info.as_search_text())
                                        .unwrap_or_default();
                                let hay = hay_of(&doc_text, &name_hay, None);
                                if crate::search_query::matches_with_mode(tokens, &hay, mode) {
                                    matches.insert(idx);
                                }
                            }
                        }
                    } else if (use_name || derived_texts.contains_key(&idx))
                        && crate::search_query::matches_with_mode(tokens, &name_hay, mode)
                    {
                        // PDF メタが検索対象外 → ファイル名と保存済み説明文で照合。
                        matches.insert(idx);
                    }
                }
                true
            }
            GridItem::Image(_) | GridItem::Video(_) => {
                // Pass 2 で処理 (on-demand メタ読み取り)。
                false
            }
            GridItem::Audio(_) => {
                // 音声は画像メタを読まず、選択された名前と保存済み文字起こしを照合する。
                let name = item.name();
                let hay = hay_of(
                    derived_texts.get(&idx).map(String::as_str).unwrap_or(""),
                    if use_name { &name } else { "" },
                    None,
                );
                if (use_name || derived_texts.contains_key(&idx))
                    && crate::search_query::matches_with_mode(tokens, &hay, mode)
                {
                    matches.insert(idx);
                }
                true
            }
            GridItem::ZipImage { entry_name, .. } => {
                // §4.1.2: ZIP 内画像は常にファイル名 (エントリ basename) のみで照合。
                // ZIP を開いてメタを読む経路 (旧 Pass 3) は廃止した。
                if use_name {
                    let name = crate::zip_loader::entry_basename(entry_name);
                    if crate::search_query::matches_with_mode(tokens, name, mode) {
                        matches.insert(idx);
                    }
                }
                true
            }
            GridItem::PdfPage { .. } => {
                // PDF ページ表示中は Ctrl+F 自体を無効化する (§4.1.1) ため通常は
                // ここに来ない。防御的に "Page N" のファイル名照合だけ残す。
                if use_name && crate::search_query::matches_with_mode(tokens, &item.name(), mode) {
                    matches.insert(idx);
                }
                true
            }
            GridItem::SearchContainer { .. } => {
                // Ctrl+F と Ctrl+G は排他なので通常出現しない。防御的に常に残す。
                matches.insert(idx);
                true
            }
        };
        if processed_in_pass1 {
            scanned_items += 1;
            mark_ctrl_f_progress(progress, matches.contains(&idx));
        }
    }
    let pass1_ms = pass1_started.elapsed().as_secs_f64() * 1000.0;

    // Pass 2 だけを専用 8-thread pool で実行する。Ctrl+F は利用者が完了を待つ
    // foreground 処理なので ActivityGate には載せない。
    let pass2_started = std::time::Instant::now();
    let pass2 = MetadataSearchPass2 {
        tokens,
        xmp_snapshot,
        derived_texts: &derived_texts,
        mode,
        cancel,
        progress,
        use_name,
        use_png,
        use_exif,
        use_xmp,
        use_video_meta,
        use_sidecar,
        fallback_contributes,
        xmp_slots: std::sync::Mutex::new(std::collections::HashMap::new()),
    };
    let pass2_results: Vec<MetadataSearchItemResult> = if cancel.load(Ordering::Relaxed) {
        Vec::new()
    } else {
        match rayon::ThreadPoolBuilder::new()
            .num_threads(METADATA_SEARCH_PASS2_THREADS)
            .thread_name(|idx| format!("metadata-search-pass2-{idx}"))
            .build()
        {
            Ok(pool) => {
                use rayon::prelude::*;
                pool.install(|| {
                    items
                        .par_iter()
                        .enumerate()
                        .filter(|(idx, _)| {
                            eligible.is_none_or(|flags| flags.get(*idx).copied().unwrap_or(false))
                        })
                        .filter_map(|(idx, item)| pass2.process(idx, item))
                        .collect()
                })
            }
            Err(error) => {
                crate::log!(
                    "metadata search: failed to build dedicated rayon pool; running sequentially: {error}"
                );
                items
                    .iter()
                    .enumerate()
                    .filter(|(idx, _)| {
                        eligible.is_none_or(|flags| flags.get(*idx).copied().unwrap_or(false))
                    })
                    .filter_map(|(idx, item)| pass2.process(idx, item))
                    .collect()
            }
        }
    };

    let pass2_items = pass2_results.len();
    scanned_items = scanned_items.saturating_add(pass2_items);
    let mut read_keys = std::collections::HashSet::new();
    let mut bytes_read = 0_u64;
    let mut unmeasured_video_reads = 0_usize;
    for result in pass2_results {
        if result.matched {
            matches.insert(result.idx);
        }
        if let Some(key) = result.read_key {
            read_keys.insert(key);
        }
        bytes_read = bytes_read.saturating_add(result.bytes_read);
        unmeasured_video_reads += usize::from(result.unmeasured_video_read);
    }

    // OnceLock を path ごとの単一 producer にするため、同じ正規化 path が items に
    // 重複しても XMP 読みと addition は 1 回だけ。呼び出し側は key で cache へ
    // merge するだけで順序非依存だが、診断とテストを安定させるため key 順にする。
    let mut xmp_additions = Vec::new();
    {
        let slots = pass2.xmp_slots.lock().unwrap();
        for (key, slot) in slots.iter() {
            if let Some(read) = slot.get() {
                bytes_read = bytes_read.saturating_add(read.bytes_read);
                if read.bytes_read > 0 {
                    read_keys.insert(key.clone());
                }
                xmp_additions.push((key.clone(), read.value.clone()));
            }
        }
    }
    xmp_additions.sort_by(|a, b| a.0.cmp(&b.0));

    let pass2_ms = pass2_started.elapsed().as_secs_f64() * 1000.0;
    let cancelled = cancel.load(Ordering::Relaxed);
    if crate::perf::is_enabled() {
        crate::perf_event!(
            "search",
            "metadata_filter_done",
            seq = 0,
            {
                "pass1_ms": pass1_ms,
                "pass2_ms": pass2_ms,
                "total_ms": total_started.elapsed().as_secs_f64() * 1000.0,
                "items_total": eligible_total,
                "items_scanned": scanned_items,
                "pass2_items": pass2_items,
                "pass2_file_reads": read_keys.len(),
                "bytes_read": bytes_read,
                "matches": matches.len(),
                "cancelled": cancelled,
                "unmeasured_video_reads": unmeasured_video_reads,
            },
        );
    }

    SearchThreadResult::Done {
        matches,
        xmp_additions,
    }
}

/// メタデータ文字列とファイル名を改行で繋いだ検索対象文字列を構築する。
/// mXD が埋めた XMP tweet 情報 (本文・投稿者・引用元) があれば末尾に追記する。
///
/// **Codex round-8 Should-fix #1 + round-9 #1 対応**:
/// fts_meta.db fast path (ingest_text::build_all_text_for_file → append_xmp) と互換な
/// 検索対象を作る。EXIF は呼び出し側で meta_text に含めて渡し、XMP 全フィールドは
/// この関数内で `ingest_text::append_xmp` と同じフィールド集合を連結する。
pub(super) fn hay_of(
    meta_text: &str,
    name: &str,
    xmp: Option<&crate::xmp_reader::XmpTweetInfo>,
) -> String {
    let mut out = if meta_text.is_empty() {
        name.to_string()
    } else {
        format!("{meta_text}\n{name}")
    };
    if let Some(x) = xmp {
        // ingest_text::append_xmp と同じ 9 フィールドを連結 (Codex round-9 Should-fix #1)
        for field in [
            x.tweet_id.as_deref(),
            x.author_screen_name.as_deref(),
            x.author_display_name.as_deref(),
            x.posted_at.as_deref(),
            x.description.as_deref(),
            x.creator.as_deref(),
            x.quoted_by_screen_name.as_deref(),
            x.quoted_by_tweet_id.as_deref(),
            x.source.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            out.push('\n');
            out.push_str(field);
        }
    }
    out
}

/// EXIF 全タグ値を 1 つの文字列に連結 (空白区切り)。
///
/// Tantivy 側 `exif_text` STORED (ingest_text::append_exif 経由で生成) と同じ形に揃え、
/// Ctrl+F の on-demand fallback 経路でも EXIF を検索対象に含める。
pub(super) fn exif_hay(info: &crate::exif_reader::ExifInfo, skip_user_comment: bool) -> String {
    let mut out = String::new();
    for (_group, tags) in &info.sections {
        for (_name, value) in tags {
            if skip_user_comment && _name == "UserComment" {
                continue;
            }
            if !value.is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(value);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_copy_worker_keeps_raw_tags_for_file_and_zip_and_pdf_has_no_exif() {
        use std::io::Write as _;
        let temp = tempfile::tempdir().unwrap();
        let bytes = crate::exif_reader::tests::gps_fixture_bytes(35, 139);
        let image = temp.path().join("photo.tiff");
        std::fs::write(&image, &bytes).unwrap();
        let zip_path = temp.path().join("photos.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("photo.tiff", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
        zip.finish().unwrap();
        let cancel = AtomicBool::new(false);
        for item in [
            GridItem::Image(image),
            GridItem::ZipImage {
                zip_path,
                entry_name: "photo.tiff".into(),
            },
        ] {
            let info = run_metadata_load("photo".into(), item, None, &cancel)
                .unwrap()
                .exif
                .unwrap();
            assert!(info.gps_coordinates().is_some());
            let visible = info.visible(&["GPSLatitude".into()]).unwrap();
            assert!(visible.gps_coordinates().is_none());
            assert!(
                !crate::exif_reader::exif_clipboard_text(&visible)
                    .unwrap()
                    .contains("緯度: ")
            );
            assert!(info.visible(&[]).unwrap().gps_coordinates().is_some());
        }
        let pdf = GridItem::PdfPage {
            pdf_path: temp.path().join("book.pdf"),
            page_num: 0,
            content_type: None,
        };
        assert!(
            run_metadata_load("pdf".into(), pdf, None, &cancel)
                .unwrap()
                .exif
                .is_none()
        );
    }

    #[test]
    fn ctrl_f_transcript_media_only_and_source_filters_share_async_caption_path() {
        use crate::fts_index::{SearchTarget, SourceKind};
        let temp = tempfile::tempdir().unwrap();
        let db =
            crate::transcript_db::TranscriptDb::open_at(temp.path().join("transcript.db")).unwrap();
        let items = [
            GridItem::Video(temp.path().join("mango.mp4")),
            GridItem::Audio(temp.path().join("music.mp3")),
            GridItem::Audio(temp.path().join("failed.mp3")),
            GridItem::Image(temp.path().join("image.png")),
        ];
        for (index, item) in items.iter().enumerate() {
            crate::derived_text::test_support::save(
                &db,
                item.file_operation_path().unwrap(),
                if index == 2 {
                    None
                } else {
                    Some("Orchard garden")
                },
            );
        }
        std::fs::write(
            items[0].file_operation_path().unwrap(),
            b"stale saved signature",
        )
        .unwrap();
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let run = |query: &str, target: SearchTarget, eligible: Option<&[bool]>| {
            let SearchThreadResult::Done { matches, .. } = run_metadata_search_at(
                &crate::search_query::parse(query),
                &items,
                eligible,
                &std::collections::HashMap::new(),
                &passwords,
                &target,
                crate::search_query::MatchMode::And,
                &AtomicBool::new(false),
                None,
                &temp.path().join("ai_caption.db"),
            );
            matches
        };
        let target = || SearchTarget::Only(vec![SourceKind::Transcript]);
        assert_eq!(run("orchard", target(), None), [0, 1].into_iter().collect());
        assert_eq!(
            run("mango orchard", SearchTarget::All, None),
            [0].into_iter().collect()
        );
        assert_eq!(
            run("music orchard", SearchTarget::All, None),
            [1].into_iter().collect()
        );
        assert!(run("orchard -garden", target(), None).is_empty());
        assert!(
            run(
                "orchard",
                SearchTarget::Only(vec![SourceKind::Filename]),
                None
            )
            .is_empty()
        );
        assert!(
            run(
                "orchard",
                SearchTarget::Only(vec![SourceKind::AiCaption]),
                None
            )
            .is_empty()
        );
        assert_eq!(
            run("orchard", target(), Some(&[false, true])),
            [1].into_iter().collect()
        );
        db.delete(&crate::transcript_db::TranscriptDb::normalize_path(
            items[1].file_operation_path().unwrap(),
        ))
        .unwrap();
        assert_eq!(run("orchard", target(), None), [0].into_iter().collect());
    }

    #[test]
    fn ctrl_f_searches_ok_captions_for_images_and_books_with_combined_hay() {
        use crate::fts_index::{SearchTarget, SourceKind};
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("ai_caption.db");
        let db = crate::ai_caption_db::CaptionDb::open_at(&db_path).unwrap();
        drop(db);
        let items = [
            GridItem::Image(temp.path().join("image.png")),
            GridItem::Folder(temp.path().join("folder")),
            GridItem::ZipFile(temp.path().join("archive.zip")),
            GridItem::PdfFile(temp.path().join("document.pdf")),
            GridItem::PdfFile(temp.path().join("book.epub")),
            GridItem::ConvertibleArchive {
                path: temp.path().join("converted.rar"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::Image(temp.path().join("failed.png")),
            GridItem::ZipImage {
                zip_path: temp.path().join("archive.zip"),
                entry_name: "member.png".into(),
            },
            GridItem::Video(temp.path().join("video.mp4")),
        ];
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        for item in &items {
            let path = match item {
                GridItem::Folder(path) => path.as_path(),
                GridItem::ZipImage { entry_name, .. } => Path::new(entry_name),
                _ => item.file_operation_path().unwrap(),
            };
            conn.execute(
                "INSERT INTO captions (item_key, mtime_ms, size, model_id, prompt_version,
                 lang, caption, visible_text, keywords, cover_ref, status, created_at)
                 VALUES (?1, 0, 0, 'fixture', 1, 'ja', 'sunflower', 'PrintedWords',
                         '[\"yellowpetals\"]', '', ?2, 0)",
                rusqlite::params![
                    crate::adjustment_db::normalize_path(path),
                    if path.ends_with("failed.png") {
                        "failed"
                    } else {
                        "ok"
                    },
                ],
            )
            .unwrap();
        }
        drop(conn);
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let run = |query: &str, target: SearchTarget, eligible: Option<&[bool]>| {
            let SearchThreadResult::Done { matches, .. } = run_metadata_search_at(
                &crate::search_query::parse(query),
                &items,
                eligible,
                &std::collections::HashMap::new(),
                &passwords,
                &target,
                crate::search_query::MatchMode::And,
                &AtomicBool::new(false),
                None,
                &db_path,
            );
            matches
        };
        let caption_only = || SearchTarget::Only(vec![SourceKind::AiCaption]);
        let expected = (0..6).collect::<std::collections::HashSet<_>>();
        for query in [
            "sunflower",
            "printedwords",
            "yellowpetals",
            "sunflower -absent",
        ] {
            assert_eq!(run(query, caption_only(), None), expected, "{query}");
        }
        assert!(run("sunflower -printedwords", caption_only(), None).is_empty());
        assert!(
            run(
                "sunflower",
                SearchTarget::Only(vec![SourceKind::Filename]),
                None
            )
            .is_empty()
        );
        assert_eq!(
            run("image sunflower", SearchTarget::All, None),
            [0].into_iter().collect()
        );
        assert_eq!(
            run("document sunflower", SearchTarget::All, None),
            [3].into_iter().collect()
        );
        assert_eq!(
            run("book sunflower", SearchTarget::All, None),
            [4].into_iter().collect()
        );
        assert_eq!(
            run("sunflower", caption_only(), Some(&[false, true])),
            [1].into_iter().collect()
        );
        assert!(
            metadata_search_derived_text(
                &items,
                None,
                &db_path,
                &AtomicBool::new(true),
                &SearchTarget::All
            )
            .is_empty()
        );
        let absent = temp.path().join("absent/ai_caption.db");
        assert!(
            metadata_search_derived_text(
                &items,
                None,
                &absent,
                &AtomicBool::new(false),
                &SearchTarget::All
            )
            .is_empty()
        );
        assert!(!absent.parent().unwrap().exists());
        // Ctrl+F reads the current DB on every request; deleting a saved caption
        // must remove its hit without any additional search invalidation path.
        let image_key = crate::ai_caption_db::CaptionDb::normalize_path(
            items[0].file_operation_path().unwrap(),
        );
        let db = crate::ai_caption_db::CaptionDb::open_existing_for_write(&db_path).unwrap();
        assert_eq!(db.delete_keys(&[image_key]).unwrap(), 1);
        let remaining = run("sunflower", caption_only(), None);
        assert!(!remaining.contains(&0));
        assert_eq!(remaining, (1..6).collect());
    }

    #[test]
    fn ctrl_f_keeps_short_terms_and_phrase_matching_without_global_length_policy() {
        let items = [
            GridItem::Folder(PathBuf::from("C:/EOS R5 sd ai 夕海")),
            GridItem::Folder(PathBuf::from("C:/R5 separate EOS")),
            GridItem::Folder(PathBuf::from("C:/EOS only")),
        ];
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        for (query, mode, expected) in [
            ("EOS R5", crate::search_query::MatchMode::And, vec![0, 1]),
            (r#""EOS R5""#, crate::search_query::MatchMode::And, vec![0]),
            ("r5", crate::search_query::MatchMode::And, vec![0, 1]),
            ("sd ai", crate::search_query::MatchMode::And, vec![0]),
            ("夕 海", crate::search_query::MatchMode::And, vec![0]),
            ("e", crate::search_query::MatchMode::And, vec![0, 1, 2]),
            ("EOS R5", crate::search_query::MatchMode::Or, vec![0, 1, 2]),
        ] {
            let SearchThreadResult::Done { matches, .. } = run_metadata_search(
                &crate::search_query::parse(query),
                &items,
                None,
                &std::collections::HashMap::new(),
                None,
                &passwords,
                &crate::fts_index::SearchTarget::Only(vec![crate::fts_index::SourceKind::Filename]),
                mode,
                &AtomicBool::new(false),
                None,
            );
            assert_eq!(
                matches,
                expected.into_iter().collect(),
                "{query:?} / {mode:?}"
            );
        }
    }

    #[test]
    fn current_folder_filter_searches_epub_name_but_not_generated_pdf_info() {
        let tmp = tempfile::tempdir().unwrap();
        let logical = tmp.path().join("sunflower_book.epub");
        std::fs::write(&logical, b"epub source").unwrap();
        let _pin = crate::pdf_loader::pin_epub_for_test(&logical, 1, 42);
        let _info = crate::pdf_loader::pin_document_info_for_test(
            &logical,
            crate::pdf_loader::PdfDocumentInfo {
                title: Some("SecretMetadataTitle".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            crate::pdf_loader::get_document_info(&logical, None)
                .unwrap()
                .title
                .as_deref(),
            Some("SecretMetadataTitle"),
        );
        let items = [GridItem::PdfFile(logical)];
        let passwords = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
        let run = |query: &str| {
            let result = run_metadata_search(
                &crate::search_query::parse(query),
                &items,
                None,
                &std::collections::HashMap::new(),
                None,
                &passwords,
                &crate::fts_index::SearchTarget::All,
                crate::search_query::MatchMode::And,
                &AtomicBool::new(false),
                None,
            );
            let SearchThreadResult::Done { matches, .. } = result;
            matches
        };
        assert!(run("sunflower_book").contains(&0));
        assert!(run("SecretMetadataTitle").is_empty());
    }

    #[test]
    fn epub_details_page_count_uses_generation_and_pdf_keeps_source_stamp() {
        let read = crate::pdf_loader::generation_target_for_test(Path::new("book.epub"), 17, 4096);
        assert_eq!(
            details_pdf_catalog_stamp(Some(&read), 123, 456).unwrap(),
            (17, 4096)
        );
        assert_eq!(
            details_pdf_catalog_stamp(None, 123, 456).unwrap(),
            (123, 456)
        );
    }

    #[test]
    fn reconverted_epub_details_worker_reads_current_generation_page_count() {
        let fixture = crate::epub_cache::reconverted_for_worker_test();
        let temp = tempfile::tempdir().unwrap();
        let cache_dir = temp.path().join("catalog");
        let folder = fixture.source.parent().unwrap();
        let key = fixture.source.file_name().unwrap().to_str().unwrap();
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, folder).unwrap();
        catalog
            .set_pdf_meta(
                key,
                fixture.old.generation_id,
                fixture.old.pdf_size as i64,
                fixture.old.page_count,
                false,
            )
            .unwrap();
        catalog
            .set_pdf_meta(
                key,
                fixture.current.generation_id,
                fixture.current.pdf_size as i64,
                fixture.current.page_count,
                false,
            )
            .unwrap();
        let source_meta = std::fs::metadata(&fixture.source).unwrap();
        let target = DetailsMetaTarget {
            idx: 0,
            key: crate::adjustment_db::normalize_path(&fixture.source),
            item: GridItem::PdfFile(fixture.source.clone()),
            relative_page_provenance: None,
            source_identity: crate::catalog::media_source_identity_from_metadata(&source_meta),
            catalog_folder: Some(folder.to_path_buf()),
            catalog_key: Some(key.into()),
            warm_image_dims: None,
            pdf_password_revision: None,
            load_page_count: true,
            load_created_at: false,
            load_ai_metadata: false,
            load_image_dims: false,
            load_video_meta: false,
            priority: crate::io_semaphore::IoPriority::Normal,
        };
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        let config = DetailsPageCountConfig {
            pool_revision: crate::susie_loader::pool_revision(),
            fingerprint: 0,
            image_folder_options: None,
            pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        };
        let count = load_details_page_count_with_pdf_enumerator(
            &target,
            &cache_dir,
            &mut catalogs,
            &io_sem,
            &cancel,
            &config,
            |_, _, _, _| panic!("current generation must hit pdf_meta before PDFium"),
        )
        .unwrap();
        assert_eq!(count, Some(fixture.current.page_count));
    }

    /// pass 2 は 1 項目のうちに複数の file を読む。取消を見ずに読みを続けると、
    /// 取り消した検索の worker が残り、次の検索の pool と並んで走ってしまう。
    /// 「どの読みの直前にも、その読みより後に評価される取消の観測がある」ことを
    /// 本文から固定する。
    fn assert_every_pass2_read_is_preceded_by_a_cancel_check(source: &str) {
        const READS: [&str; 5] = [
            "build_searchable_from_path_counted",
            "read_tweet_info_counted",
            "read_exif_counted",
            "build_video_metadata_text",
            "read_search_text_counted",
        ];
        const CANCEL: &str = "self.cancel.load(";

        let source = source.replace("\r\n", "\n");
        let start = source
            .find("    fn process(&self, idx: usize, item: &GridItem)")
            .expect("pass 2 item entry point");
        let end = start
            + source[start..]
                .find(
                    "
    }
",
                )
                .expect("end of the item entry point");
        let body = &source[start..end];

        let mut events: Vec<(usize, &str)> = Vec::new();
        for (offset, _) in body.match_indices(CANCEL) {
            events.push((offset, CANCEL));
        }
        for read in READS {
            let mut found = false;
            for (offset, _) in body.match_indices(read) {
                events.push((offset, read));
                found = true;
            }
            assert!(found, "{read} should still be read from pass 2");
        }
        events.sort_by_key(|(offset, _)| *offset);

        let mut cancel_since_last_read = 0_usize;
        for (_, kind) in events {
            if kind == CANCEL {
                cancel_since_last_read += 1;
                continue;
            }
            assert!(
                cancel_since_last_read > 0,
                "{kind} runs without observing the cancel flag since the previous read"
            );
            cancel_since_last_read = 0;
        }
    }

    #[test]
    fn every_pass2_read_is_preceded_by_a_cancel_check() {
        const SOURCE: &str = include_str!("metadata_ops.rs");

        let lf_source = SOURCE.replace("\r\n", "\n");
        let crlf_source = lf_source.replace('\n', "\r\n");
        assert_every_pass2_read_is_preceded_by_a_cancel_check(&lf_source);
        assert_every_pass2_read_is_preceded_by_a_cancel_check(&crlf_source);
    }

    fn write_zip_with_nested_images(path: &Path) {
        use std::io::Write as _;

        let inner_cursor = std::io::Cursor::new(Vec::new());
        let mut inner = zip::ZipWriter::new(inner_cursor);
        let options: zip::write::FileOptions<'_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        inner.start_file("chapter/page02.png", options).unwrap();
        inner.write_all(b"inner image").unwrap();
        let inner_bytes = inner.finish().unwrap().into_inner();

        let file = std::fs::File::create(path).unwrap();
        let mut outer = zip::ZipWriter::new(file);
        outer.start_file("page01.jpg", options).unwrap();
        outer.write_all(b"outer image").unwrap();
        outer.start_file("chapter.zip", options).unwrap();
        outer.write_all(&inner_bytes).unwrap();
        outer.finish().unwrap();
    }

    #[test]
    fn details_page_count_uses_exact_nested_zip_enumeration_and_cache() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("book.zip");
        write_zip_with_nested_images(&path);
        let source_size = std::fs::metadata(&path).unwrap().len() as i64;
        let target = DetailsMetaTarget {
            idx: 0,
            key: crate::adjustment_db::normalize_path(&path),
            item: GridItem::ZipFile(path.clone()),
            relative_page_provenance: None,
            source_identity: Some((123, source_size)),
            catalog_folder: Some(temp.path().to_path_buf()),
            catalog_key: Some("book.zip".to_owned()),
            warm_image_dims: None,
            pdf_password_revision: None,
            load_page_count: true,
            load_created_at: false,
            load_ai_metadata: false,
            load_image_dims: false,
            load_video_meta: false,
            priority: crate::io_semaphore::IoPriority::Normal,
        };
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        let mut config = DetailsPageCountConfig {
            pool_revision: crate::susie_loader::pool_revision(),
            fingerprint: 77,
            image_folder_options: None,
            pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        };

        let mut first_trace = DetailsPageCountTrace::default();
        assert_eq!(
            load_details_page_count_traced(
                &target,
                &cache_dir,
                &mut catalogs,
                &io_sem,
                &cancel,
                &config,
                &mut first_trace,
            ),
            Ok(Some(2)),
            "外側画像と実 nested ZIP 内画像を同じ閲覧ページ列として数える"
        );

        assert!(first_trace.nested_zip);
        assert!(!first_trace.cache_hit);

        // 元 ZIP を壊しても同じ identity なら永続 catalog hit から値を返す。
        std::fs::write(&path, b"broken after cache").unwrap();
        let mut cached_trace = DetailsPageCountTrace::default();
        assert_eq!(
            load_details_page_count_traced(
                &target,
                &cache_dir,
                &mut catalogs,
                &io_sem,
                &cancel,
                &config,
                &mut cached_trace,
            ),
            Ok(Some(2))
        );

        assert!(cached_trace.cache_hit);
        config.fingerprint += 1;
        assert_eq!(
            load_details_page_count(
                &target,
                &cache_dir,
                &mut catalogs,
                &io_sem,
                &cancel,
                &config,
            ),
            Err(DetailsPageCountError::Failed),
            "画像認識規則が変わったら古いZIPページ数cacheを再利用しない"
        );
    }

    #[test]
    fn details_page_count_reads_and_caches_direct_rar() {
        let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression/real-split-control");
        let temp = tempfile::TempDir::new().unwrap();
        for name in [
            "real-split-control.part1.rar",
            "real-split-control.part2.rar",
        ] {
            std::fs::copy(fixture_dir.join(name), temp.path().join(name)).unwrap();
        }
        let path = temp.path().join("real-split-control.part1.rar");
        let expected = u32::try_from(
            crate::zip_loader::enumerate_image_entries(&path)
                .unwrap()
                .len(),
        )
        .unwrap();
        assert!(expected > 0);
        let source_size = std::fs::metadata(&path).unwrap().len() as i64;
        let target = DetailsMetaTarget {
            idx: 0,
            key: crate::adjustment_db::normalize_path(&path),
            item: GridItem::ConvertibleArchive {
                path: path.clone(),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            relative_page_provenance: None,
            source_identity: Some((456, source_size)),
            catalog_folder: Some(temp.path().to_path_buf()),
            catalog_key: Some("real-split-control.part1.rar".to_owned()),
            warm_image_dims: None,
            pdf_password_revision: None,
            load_page_count: true,
            load_created_at: false,
            load_ai_metadata: false,
            load_image_dims: false,
            load_video_meta: false,
            priority: crate::io_semaphore::IoPriority::Normal,
        };
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        let config = DetailsPageCountConfig {
            pool_revision: crate::susie_loader::pool_revision(),
            fingerprint: 88,
            image_folder_options: None,
            pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        };

        assert_eq!(
            load_details_page_count(
                &target,
                &cache_dir,
                &mut catalogs,
                &io_sem,
                &cancel,
                &config,
            ),
            Ok(Some(expected))
        );

        // The second lookup must come from the catalog rather than reopening the RAR.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            load_details_page_count(
                &target,
                &cache_dir,
                &mut catalogs,
                &io_sem,
                &cancel,
                &config,
            ),
            Ok(Some(expected))
        );
    }

    fn archive_details_target(path: &Path, item: GridItem) -> DetailsMetaTarget {
        let mut target = no_io_details_target(0);
        target.key = crate::adjustment_db::normalize_path(path);
        target.item = item;
        target.source_identity = Some((123, std::fs::metadata(path).unwrap().len() as i64));
        target.catalog_folder = Some(path.parent().unwrap().to_path_buf());
        target.catalog_key = Some(path.file_name().unwrap().to_string_lossy().into_owned());
        target.load_page_count = true;
        target.load_ai_metadata = false;
        target
    }

    fn archive_details_config(
        policy: crate::file_type_visibility::FileTypeVisibility,
    ) -> DetailsPageCountConfig {
        let settings = crate::settings::Settings {
            file_type_visibility: policy,
            ..Default::default()
        };
        let options = crate::app::folder_scan::image_folder_page_count_options(&settings);
        DetailsPageCountConfig {
            pool_revision: options.pool_revision,
            fingerprint: options.fingerprint,
            image_folder_options: Some(options),
            pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        }
    }

    #[test]
    fn compiled_folder_page_cache_rejects_old_none_and_root_changes_then_reuses_counts() {
        let temp = tempfile::tempdir().unwrap();
        let shelf = temp.path().join("shelf");
        let book = shelf.join("Book");
        std::fs::create_dir_all(&book).unwrap();
        for name in ["0001.png", "0001.mp4", "notes.mp3", "archive.zip"] {
            std::fs::write(book.join(name), b"fixture").unwrap();
        }
        std::fs::create_dir(book.join("chapter")).unwrap();
        let target = archive_details_target(&book, GridItem::Folder(book.clone()));
        let cache_dir = temp.path().join("cache");
        let mut settings = crate::settings::Settings {
            book_root: Some(temp.path().join("elsewhere")),
            ..Default::default()
        };
        let old = crate::app::folder_scan::image_folder_page_count_options(&settings);
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, &shelf).unwrap();
        catalog
            .set_container_page_meta(
                "Book",
                crate::catalog::ContainerPageKind::Folder,
                target.source_mtime(),
                target.source_size(),
                old.fingerprint,
                None,
            )
            .unwrap();
        drop(catalog);
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        for (root, expected) in [
            (shelf.clone(), Some(2)),
            (temp.path().join("elsewhere"), None),
            (shelf.clone(), Some(2)),
        ] {
            settings.book_root = Some(root);
            let options = crate::app::folder_scan::image_folder_page_count_options(&settings);
            let config = DetailsPageCountConfig {
                pool_revision: options.pool_revision,
                fingerprint: options.fingerprint,
                image_folder_options: Some(options),
                pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
            };
            let mut trace = DetailsPageCountTrace::default();
            assert_eq!(
                load_details_page_count_traced(
                    &target,
                    &cache_dir,
                    &mut catalogs,
                    &io_sem,
                    &cancel,
                    &config,
                    &mut trace
                ),
                Ok(expected)
            );
            assert!(
                !trace.cache_hit,
                "the source stamp is unchanged, but root policy changed"
            );
            let mut trace = DetailsPageCountTrace::default();
            assert_eq!(
                load_details_page_count_traced(
                    &target,
                    &cache_dir,
                    &mut catalogs,
                    &io_sem,
                    &cancel,
                    &config,
                    &mut trace
                ),
                Ok(expected)
            );
            assert!(
                trace.cache_hit,
                "unchanged policy reuses both known and unavailable counts"
            );
        }
    }

    #[test]
    fn page_count_revision_change_during_enumeration_never_writes_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("book.pdf");
        std::fs::write(&path, b"pdf source").unwrap();
        let target = archive_details_target(&path, GridItem::PdfFile(path.clone()));
        let config = archive_details_config(Default::default());
        let revision = std::cell::Cell::new(config.pool_revision);
        let cache_dir = temp.path().join("cache");
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        let result = load_details_page_count_with_pdf_enumerator_traced(
            &target,
            &cache_dir,
            &mut catalogs,
            &crate::io_semaphore::GlobalIoSemaphore::new(1),
            &Arc::new(AtomicBool::new(false)),
            &config,
            &mut DetailsPageCountTrace::default(),
            || revision.get(),
            |_, _, _, _| {
                revision.set(config.pool_revision.wrapping_add(1));
                Ok(7)
            },
        );
        assert_eq!(result, Err(DetailsPageCountError::Stale));
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
        assert_eq!(
            catalog
                .get_pdf_meta("book.pdf", target.source_mtime(), target.source_size())
                .unwrap(),
            None
        );
    }

    #[test]
    fn page_count_cancelled_during_enumeration_never_writes_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("book.pdf");
        std::fs::write(&path, b"pdf source").unwrap();
        let target = archive_details_target(&path, GridItem::PdfFile(path.clone()));
        let config = archive_details_config(Default::default());
        let cache_dir = temp.path().join("cache");
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        let cancel = Arc::new(AtomicBool::new(false));
        let result = load_details_page_count_with_pdf_enumerator(
            &target,
            &cache_dir,
            &mut catalogs,
            &crate::io_semaphore::GlobalIoSemaphore::new(1),
            &cancel,
            &config,
            |_, _, _, token| {
                token.store(true, Ordering::Relaxed);
                Ok(7)
            },
        );
        assert!(matches!(result, Err(DetailsPageCountError::Cancelled(_))));
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
        assert_eq!(
            catalog
                .get_pdf_meta("book.pdf", target.source_mtime(), target.source_size())
                .unwrap(),
            None
        );
    }

    #[test]
    fn precancelled_rar_and_folder_page_workers_publish_no_checked_value_or_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let rar = temp.path().join("book.rar");
        std::fs::write(&rar, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
        let folder = temp.path().join("pages");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("one.jpg"), b"image").unwrap();
        let cache_dir = temp.path().join("cache");
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
        for (path, item, kind) in [
            (
                rar.clone(),
                GridItem::ConvertibleArchive {
                    path: rar,
                    format: crate::archive_converter::ArchiveFormat::Rar,
                },
                crate::catalog::ContainerPageKind::Archive,
            ),
            (
                folder.clone(),
                GridItem::Folder(folder),
                crate::catalog::ContainerPageKind::Folder,
            ),
        ] {
            let target = archive_details_target(&path, item);
            let source_mtime = target.source_mtime();
            let source_size = target.source_size();
            let config = archive_details_config(Default::default());
            let fingerprint = config.fingerprint;
            let (tx, rx) = mpsc::channel();
            run_details_meta_load(
                82,
                vec![target],
                Vec::new(),
                0,
                0,
                1,
                cache_dir.clone(),
                crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit(),
                Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(true)),
                tx,
                mpsc::channel().1,
                config,
            );
            assert!(
                rx.into_iter().next().is_none(),
                "a cancelled worker must publish neither checked metadata nor a completion proof"
            );
            assert!(
                catalog
                    .get_container_page_meta(
                        path.file_name().unwrap().to_str().unwrap(),
                        kind,
                        source_mtime,
                        source_size,
                        fingerprint,
                    )
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn stale_page_count_worker_emits_no_item_or_finished_proof() {
        let temp = tempfile::tempdir().unwrap();
        let cache_dir = temp.path().join("cache");
        let mut config = archive_details_config(Default::default());
        config.pool_revision = config.pool_revision.wrapping_add(1);
        let mut target = no_io_details_target(0);
        target.load_ai_metadata = false;
        target.load_page_count = true;
        let (tx, rx) = mpsc::channel();
        run_details_meta_load(
            81,
            vec![target],
            Vec::new(),
            0,
            0,
            1,
            cache_dir.clone(),
            crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit(),
            Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
            tx,
            mpsc::channel().1,
            config,
        );
        let events: Vec<_> = rx.into_iter().collect();
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0],
            DetailsMetaEvent::Stale { generation: 81 }
        ));
    }

    #[test]
    fn page_facet_1036_worker_without_pages_completes_with_unrelated_stale_pool_identity() {
        let temp = tempfile::tempdir().unwrap();
        let cache_dir = temp.path().join("cache");
        let mut config = archive_details_config(Default::default());
        config.pool_revision = config.pool_revision.wrapping_add(1);
        // The queue helper requests metadata with no source I/O and no pages.
        let target = no_io_details_target(0);
        assert!(!target.load_page_count);
        let (tx, rx) = mpsc::channel();
        run_details_meta_load(
            1036,
            vec![target],
            Vec::new(),
            0,
            0,
            1,
            cache_dir.clone(),
            crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit(),
            Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
            tx,
            mpsc::channel().1,
            config,
        );
        let events: Vec<_> = rx.into_iter().collect();
        assert!(events.iter().any(|event| matches!(event,
            DetailsMetaEvent::Item { loaded, .. } if loaded.ai_metadata && !loaded.page_count)));
        assert!(events.iter().any(|event| matches!(
            event,
            DetailsMetaEvent::Finished {
                generation: 1036,
                failed: 0
            }
        )));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, DetailsMetaEvent::Stale { .. }))
        );
    }

    #[test]
    fn details_page_count_projects_zip_leaves_and_actual_nested_boundaries() {
        use std::io::Write as _;

        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("book.cbz");
        write_zip_with_nested_images(&path);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let mut zip = zip::ZipWriter::new_append(file).unwrap();
        for name in ["notes.zip/page03.jpg", "page04.png", "page05.dng"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"recognized image, not decoded").unwrap();
        }
        zip.finish().unwrap();
        let target = archive_details_target(&path, GridItem::ZipFile(path.clone()));
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        let cases: &[(&[&str], u32)] = &[
            (&[], 5),
            (&["jpg"], 3),
            (&["png"], 3),
            (&["zip"], 4),
            (&["zip", "png"], 3),
        ];
        for &(extensions, expected) in cases {
            let config = archive_details_config(crate::file_type_visibility::FileTypeVisibility {
                excluded_extensions: extensions
                    .iter()
                    .map(|extension| (*extension).into())
                    .collect(),
                ..Default::default()
            });
            assert_eq!(
                load_details_page_count(
                    &target,
                    &cache_dir,
                    &mut catalogs,
                    &io_sem,
                    &cancel,
                    &config,
                ),
                Ok(Some(expected)),
                "member exclusions {extensions:?}; notes.zip is a real directory"
            );
        }
        // Changing back to a previous policy must not reuse the most recent projection's
        // count. An ordinary directory with an archive suffix still contributes its page.
        let config = archive_details_config(crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["zip".into()].into_iter().collect(),
            ..Default::default()
        });
        assert_eq!(
            load_details_page_count(
                &target,
                &cache_dir,
                &mut catalogs,
                &io_sem,
                &cancel,
                &config,
            ),
            Ok(Some(4))
        );
    }

    #[test]
    fn details_page_count_projects_direct_rar_and_caches_the_policy_count() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("duplicate-names.rar");
        std::fs::write(&path, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
        let target = archive_details_target(
            &path,
            GridItem::ConvertibleArchive {
                path: path.clone(),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
        );
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut catalogs = ContainerCatalogCache::new(8, &cache_dir);
        for (policy, expected) in [
            (
                crate::file_type_visibility::FileTypeVisibility::default(),
                2,
            ),
            (
                crate::file_type_visibility::FileTypeVisibility {
                    excluded_extensions: ["png".into()].into_iter().collect(),
                    ..Default::default()
                },
                0,
            ),
        ] {
            let config = archive_details_config(policy);
            assert_eq!(
                load_details_page_count(
                    &target,
                    &cache_dir,
                    &mut catalogs,
                    &io_sem,
                    &cancel,
                    &config,
                ),
                Ok(Some(expected))
            );
        }
        assert_eq!(
            crate::rar_loader::inspect_for_direct_read(&path)
                .unwrap()
                .summary
                .image_count,
            2,
            "conversion preview continues to describe all recognized input images"
        );
        std::fs::remove_file(&path).unwrap();
        let config = archive_details_config(crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["png".into()].into_iter().collect(),
            ..Default::default()
        });
        assert_eq!(
            load_details_page_count(
                &target,
                &cache_dir,
                &mut catalogs,
                &io_sem,
                &cancel,
                &config,
            ),
            Ok(Some(0)),
            "restricted count is reusable without reopening the direct RAR"
        );
    }

    #[test]
    fn details_archive_page_count_classifies_raw_independently_of_images() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("duplicate-names.rar");
        std::fs::write(&path, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
        let mut entries = crate::rar_loader::enumerate_image_entries_detailed(&path)
            .unwrap()
            .entries;
        // Existing real RAR fixtures contain PNGs. Adapt one recognized leaf to exercise
        // the shared projection's RAW classification without adding a decoder fixture.
        entries[1].entry_name = "page.dng".into();
        for policy in [
            crate::file_type_visibility::FileTypeVisibility {
                excluded_categories: [crate::file_type_visibility::FileTypeCategory::Raw]
                    .into_iter()
                    .collect(),
                ..Default::default()
            },
            crate::file_type_visibility::FileTypeVisibility {
                excluded_extensions: ["png".into()].into_iter().collect(),
                ..Default::default()
            },
            crate::file_type_visibility::FileTypeVisibility {
                excluded_categories: [crate::file_type_visibility::FileTypeCategory::Image]
                    .into_iter()
                    .collect(),
                ..Default::default()
            },
        ] {
            assert_eq!(visible_archive_page_count(&entries, &policy), Ok(1));
        }
    }

    fn no_io_details_target(idx: usize) -> DetailsMetaTarget {
        DetailsMetaTarget {
            idx,
            key: format!("target-{idx}"),
            item: GridItem::Folder(PathBuf::from(format!(r"C:\Smart\folder-{idx}"))),
            relative_page_provenance: None,
            source_identity: Some((1, 1)),
            catalog_folder: None,
            catalog_key: None,
            warm_image_dims: None,
            pdf_password_revision: None,
            load_page_count: false,
            load_created_at: false,
            // Folder は AI metadata の I/O 対象外なので、worker queue の順序だけを検証できる。
            load_ai_metadata: true,
            load_image_dims: false,
            load_video_meta: false,
            priority: crate::io_semaphore::IoPriority::Low,
        }
    }

    #[test]
    fn details_meta_worker_cancelled_while_waiting_for_io_exits_without_failure_event() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("waiting.png");
        std::fs::write(&path, b"not decoded by this test").unwrap();
        let mut target = no_io_details_target(0);
        target.key = crate::adjustment_db::normalize_path(&path);
        target.item = GridItem::Image(path);
        target.source_identity = Some((target.source_mtime(), 24));
        target.load_ai_metadata = false;
        target.load_created_at = true;
        target.priority = crate::io_semaphore::IoPriority::Normal;

        let io_sem = Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1));
        let holder = io_sem.acquire(crate::io_semaphore::IoPriority::Normal);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let worker_sem = Arc::clone(&io_sem);
        let worker_cancel = Arc::clone(&cancel);
        let cache_dir = temp.path().join("cache");
        let catalog_admission = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit();
        let worker = std::thread::spawn(move || {
            run_details_meta_load(
                23,
                vec![target],
                Vec::new(),
                0,
                0,
                1,
                cache_dir,
                catalog_admission,
                worker_sem,
                worker_cancel,
                tx,
                mpsc::channel().1,
                DetailsPageCountConfig {
                    pool_revision: crate::susie_loader::pool_revision(),
                    fingerprint: 0,
                    image_folder_options: None,
                    pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
                },
            );
            done_tx.send(()).unwrap();
        });

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while io_sem.waiting_for_test(crate::io_semaphore::IoPriority::Normal) != 1 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        cancel.store(true, Ordering::Relaxed);
        if let Err(error) = done_rx.recv_timeout(std::time::Duration::from_secs(2)) {
            drop(holder);
            worker.join().unwrap();
            panic!("cancelled worker did not exit while permit stayed held: {error}");
        }

        assert_eq!(io_sem.stats().0, 0, "worker acquired the held permit");
        assert_eq!(
            io_sem.waiting_for_test(crate::io_semaphore::IoPriority::Normal),
            0,
            "cancelled waiter remained registered"
        );
        drop(holder);
        worker.join().unwrap();
        let replacement = io_sem
            .try_acquire(crate::io_semaphore::IoPriority::Normal)
            .expect("replacement worker must not be blocked by the cancelled waiter");
        drop(replacement);
        let events = rx.into_iter().collect::<Vec<_>>();
        assert!(
            events.is_empty(),
            "cancellation emitted {} events",
            events.len()
        );
    }

    #[test]
    fn details_meta_worker_prioritizes_visible_without_dropping_background_targets() {
        let temp = tempfile::TempDir::new().unwrap();
        let background_targets = (0..3).map(no_io_details_target).collect::<Vec<_>>();
        let mut priority_target = background_targets[2].clone();
        priority_target.priority = crate::io_semaphore::IoPriority::Normal;
        priority_target.load_ai_metadata = false;
        priority_target.load_video_meta = true;
        let (priority_tx, priority_rx) = mpsc::channel();
        priority_tx.send(vec![priority_target]).unwrap();
        let (tx, rx) = mpsc::channel();

        run_details_meta_load(
            11,
            Vec::new(),
            background_targets,
            0,
            0,
            3,
            temp.path().join("cache"),
            crate::catalog::CatalogAccess::for_cache_dir(&temp.path().join("cache")).admit(),
            Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
            tx,
            priority_rx,
            DetailsPageCountConfig {
                pool_revision: crate::susie_loader::pool_revision(),
                fingerprint: 0,
                image_folder_options: None,
                pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
            },
        );

        let events = rx.into_iter().collect::<Vec<_>>();
        let item_events = events
            .iter()
            .filter_map(|event| match event {
                DetailsMetaEvent::Item { key, loaded, .. } => Some((key.as_str(), *loaded)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            item_events.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            ["target-2", "target-0", "target-1", "target-2"]
        );
        assert!(item_events[0].1.video_meta);
        assert!(item_events[3].1.ai_metadata);
        assert!(matches!(
            events.last(),
            Some(DetailsMetaEvent::Finished {
                generation: 11,
                failed: 0
            })
        ));
    }

    #[test]
    fn staged_metadata_job_preserves_existing_page_count() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join("book.zip");
        std::fs::write(&path, b"metadata-only").unwrap();
        let target = DetailsMetaTarget {
            idx: 0,
            key: crate::adjustment_db::normalize_path(&path),
            item: GridItem::ZipFile(path),
            relative_page_provenance: None,
            source_identity: Some((123, 13)),
            catalog_folder: None,
            catalog_key: None,
            warm_image_dims: None,
            pdf_password_revision: None,
            load_page_count: false,
            load_created_at: true,
            load_ai_metadata: false,
            load_image_dims: false,
            load_video_meta: false,
            priority: crate::io_semaphore::IoPriority::Normal,
        };
        let (tx, rx) = mpsc::channel();
        run_details_meta_load(
            7,
            vec![target],
            Vec::new(),
            0,
            0,
            1,
            temp.path().join("cache"),
            crate::catalog::CatalogAccess::for_cache_dir(&temp.path().join("cache")).admit(),
            Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
            tx,
            mpsc::channel().1,
            DetailsPageCountConfig {
                pool_revision: crate::susie_loader::pool_revision(),
                fingerprint: 0,
                image_folder_options: None,
                pdf_passwords: crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
            },
        );
        let (patch, loaded) = rx
            .into_iter()
            .find_map(|event| match event {
                DetailsMetaEvent::Item { meta, loaded, .. } => Some((meta, loaded)),
                _ => None,
            })
            .expect("metadata item");
        let mut meta = DetailsLazyMeta {
            source_mtime: 123,
            source_size: 13,
            page_count: Some(42),
            page_count_checked: true,
            ..Default::default()
        };
        meta.apply_patch(patch, loaded);
        assert_eq!(meta.page_count, Some(42));
        assert!(meta.page_count_checked);
    }

    #[test]
    fn media_metadata_cache_reuses_all_values_after_reopen_and_invalidates_stamps() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        for audio in [false, true] {
            let mut target = media_test_target(temp.path(), audio);
            let mut cache = ContainerCatalogCache::new(8, &cache_dir);
            let first = load_details_video_meta_with_probe(
                &target,
                &cache_dir,
                &mut cache,
                &io_sem,
                &cancel,
                |_, actual_audio, _| {
                    assert_eq!(actual_audio, audio);
                    media_test_read(audio)
                },
            )
            .unwrap();
            assert_media_test_read(first, audio);
            // A new job/revisit has no connection or in-memory metadata to reuse.
            drop(cache);
            let mut cache = ContainerCatalogCache::new(8, &cache_dir);
            let cached = load_details_video_meta_with_probe(
                &target,
                &cache_dir,
                &mut cache,
                &io_sem,
                &cancel,
                |_, _, _| panic!("warm persistent metadata must skip probe"),
            )
            .unwrap();
            assert_media_test_read(cached, audio);
            for changed_size in [false, true] {
                if changed_size {
                    let (mtime, size) = target.source_identity.unwrap();
                    write_media_test_source(
                        target.item.file_operation_path().unwrap(),
                        mtime,
                        size + 1,
                    );
                    target.source_identity = crate::catalog::media_source_identity(
                        target.item.file_operation_path().unwrap(),
                    );
                } else {
                    let (mtime, size) = target.source_identity.unwrap();
                    write_media_test_source(
                        target.item.file_operation_path().unwrap(),
                        mtime + 1,
                        size,
                    );
                    target.source_identity = crate::catalog::media_source_identity(
                        target.item.file_operation_path().unwrap(),
                    );
                }
                let calls = std::cell::Cell::new(0);
                load_details_video_meta_with_probe(
                    &target,
                    &cache_dir,
                    &mut cache,
                    &io_sem,
                    &cancel,
                    |_, _, _| {
                        calls.set(calls.get() + 1);
                        media_test_read(audio)
                    },
                )
                .unwrap();
                assert_eq!(calls.get(), 1, "changed identity must probe again");
            }
        }
    }

    #[test]
    fn media_metadata_only_definitive_failure_is_persisted() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let target = media_test_target(temp.path(), false);
        let mut cache = ContainerCatalogCache::new(8, &cache_dir);
        let interrupted = load_details_video_meta_with_probe(
            &target,
            &cache_dir,
            &mut cache,
            &io_sem,
            &cancel,
            |_, _, _| DetailsMediaProbeOutcome::Interrupted,
        )
        .unwrap();
        assert!(matches!(interrupted, DetailsMediaProbeOutcome::Interrupted));
        let db = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
        assert_eq!(db.get_video_meta("movie.mp4", 123, 1024).unwrap(), None);
        let failed = load_details_video_meta_with_probe(
            &target,
            &cache_dir,
            &mut cache,
            &io_sem,
            &cancel,
            |_, _, _| DetailsMediaProbeOutcome::Unreadable,
        )
        .unwrap();
        assert!(matches!(failed, DetailsMediaProbeOutcome::Unreadable));
        drop(cache);
        let cached = load_details_video_meta_with_probe(
            &target,
            &cache_dir,
            &mut ContainerCatalogCache::new(8, &cache_dir),
            &io_sem,
            &cancel,
            |_, _, _| panic!("definitive failure must be cached"),
        )
        .unwrap();
        assert!(matches!(cached, DetailsMediaProbeOutcome::Unreadable));
        assert_eq!(
            db.get_video_meta("movie.mp4", 123, 1024).unwrap(),
            Some(crate::catalog::VideoMeta::Unreadable)
        );
    }

    #[test]
    fn media_metadata_cache_unavailable_or_identity_unknown_preserves_probe() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let mut target = media_test_target(temp.path(), false);
        let mut cache = ContainerCatalogCache::new(8, &cache_dir);
        for mode in 0..3 {
            target.source_identity = if mode == 0 { None } else { Some((123, 1024)) };
            target.catalog_key = if mode == 1 {
                None
            } else {
                Some("movie.mp4".into())
            };
            target.catalog_folder = if mode == 2 {
                None
            } else {
                Some(temp.path().to_path_buf())
            };
            assert_media_test_read(
                load_details_video_meta_with_probe(
                    &target,
                    &cache_dir,
                    &mut cache,
                    &io_sem,
                    &cancel,
                    |_, _, _| media_test_read(false),
                )
                .unwrap(),
                false,
            );
            assert!(
                cache.entries.is_empty(),
                "invalid identity must skip DB open"
            );
        }
        // A file at the cache directory prevents opening any catalog DB.
        std::fs::write(&cache_dir, b"not a directory").unwrap();
        target = media_test_target(temp.path(), false);
        assert_media_test_read(
            load_details_video_meta_with_probe(
                &target,
                &cache_dir,
                &mut cache,
                &io_sem,
                &cancel,
                |_, _, _| media_test_read(false),
            )
            .unwrap(),
            false,
        );
    }

    #[test]
    fn media_metadata_catalog_read_and_write_errors_preserve_probe_result() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let target = media_test_target(temp.path(), false);
        let mut cache = ContainerCatalogCache::new(8, &cache_dir);
        cache
            .get_or_open(&cache_dir, temp.path(), &io_sem, target.priority, &cancel)
            .unwrap();
        let connection =
            rusqlite::Connection::open(crate::catalog::db_path_for(&cache_dir, temp.path()))
                .unwrap();
        connection.execute("DROP TABLE video_meta", []).unwrap();
        for _ in 0..2 {
            let calls = std::cell::Cell::new(0);
            assert_media_test_read(
                load_details_video_meta_with_probe(
                    &target,
                    &cache_dir,
                    &mut cache,
                    &io_sem,
                    &cancel,
                    |_, _, _| {
                        calls.set(calls.get() + 1);
                        media_test_read(false)
                    },
                )
                .unwrap(),
                false,
            );
            assert_eq!(calls.get(), 1, "unavailable cache must continue probing");
        }
    }

    #[test]
    fn media_metadata_cancel_during_probe_never_writes_or_publishes() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let target = media_test_target(temp.path(), false);
        let result = load_details_video_meta_with_probe(
            &target,
            &cache_dir,
            &mut ContainerCatalogCache::new(8, &cache_dir),
            &io_sem,
            &cancel,
            |_, _, cancel| {
                cancel.store(true, Ordering::Relaxed);
                media_test_read(false)
            },
        );
        assert!(matches!(
            result,
            Err(DetailsMetaCancelReason::AfterIo(
                DetailsMetaIoStage::VideoProbe
            ))
        ));
        let db = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
        assert_eq!(db.get_video_meta("movie.mp4", 123, 1024).unwrap(), None);
    }

    #[test]
    fn media_probe_interruption_latches_and_classifies_deadline() {
        let cancel = AtomicBool::new(false);
        let expired = DetailsProbeInterrupt {
            cancel: &cancel,
            deadline: std::time::Instant::now(),
            interrupted: std::cell::Cell::new(false),
        };
        assert!(matches!(
            expired.finish(Err(ffmpeg_the_third::Error::InvalidData)),
            DetailsMediaProbeOutcome::Interrupted
        ));
        let active = DetailsProbeInterrupt {
            cancel: &cancel,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(10),
            interrupted: std::cell::Cell::new(false),
        };
        assert!(matches!(
            active.finish(Err(ffmpeg_the_third::Error::InvalidData)),
            DetailsMediaProbeOutcome::Unreadable
        ));
        cancel.store(true, Ordering::Relaxed);
        assert!(active.should_interrupt());
        cancel.store(false, Ordering::Relaxed);
        let DetailsMediaProbeOutcome::Read(read) = media_test_read(false) else {
            unreachable!()
        };
        assert!(matches!(
            active.finish(Ok(read)),
            DetailsMediaProbeOutcome::Interrupted
        ));
    }

    #[test]
    fn media_probe_real_ffmpeg_error_codes_only_persist_content_failures() {
        use ffmpeg_the_third::{Error, ffi};
        let cancel = AtomicBool::new(false);
        // FFmpeg AVERROR values, not preclassified mocked probe outcomes.
        for (code, definitive) in [
            (ffi::AVERROR_INVALIDDATA, true),
            (ffi::AVERROR_DECODER_NOT_FOUND, true),
            (ffi::AVERROR_DEMUXER_NOT_FOUND, true),
            (ffi::AVERROR_STREAM_NOT_FOUND, true),
            (ffi::AVERROR(13), false), // EACCES: access denied / CRT sharing failure
            (ffi::AVERROR(1), false),  // EPERM
            (ffi::AVERROR(2), false),  // ENOENT
            (ffi::AVERROR(5), false),  // EIO
            (ffi::AVERROR(11), false), // EAGAIN
            (ffi::AVERROR(32), false), // unrecognized OS/sharing error remains retryable
            (ffi::AVERROR(22), false), // EINVAL is not a content diagnosis
            (ffi::AVERROR_EXIT, false),
            (ffi::AVERROR_UNKNOWN, false),
        ] {
            let temp = tempfile::TempDir::new().unwrap();
            let target = media_test_target(temp.path(), false);
            let cache_dir = temp.path().join("cache");
            let outcome = load_details_video_meta_with_probe(
                &target,
                &cache_dir,
                &mut ContainerCatalogCache::new(8, &cache_dir),
                &crate::io_semaphore::GlobalIoSemaphore::new(1),
                &cancel,
                |_, _, _| {
                    DetailsProbeInterrupt {
                        cancel: &cancel,
                        deadline: std::time::Instant::now() + std::time::Duration::from_secs(10),
                        interrupted: std::cell::Cell::new(false),
                    }
                    .finish(Err(Error::from(code)))
                },
            )
            .unwrap();
            assert_eq!(
                matches!(outcome, DetailsMediaProbeOutcome::Unreadable),
                definitive,
                "FFmpeg error {code}"
            );
            assert_eq!(
                matches!(outcome, DetailsMediaProbeOutcome::Interrupted),
                !definitive,
                "FFmpeg error {code}"
            );
            let db = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
            assert_eq!(
                db.get_video_meta("movie.mp4", 123, 1024).unwrap(),
                definitive.then_some(crate::catalog::VideoMeta::Unreadable)
            );
        }
    }

    #[test]
    fn media_metadata_real_empty_files_are_negatively_cached_after_reopen() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        for audio in [false, true] {
            let mut target = media_test_target(temp.path(), audio);
            let path = target.item.file_operation_path().unwrap().to_path_buf();
            write_media_test_source(&path, 123, 0);
            target.source_identity = crate::catalog::media_source_identity(&path);
            let result = load_details_video_meta_with_probe(
                &target,
                &cache_dir,
                &mut ContainerCatalogCache::new(8, &cache_dir),
                &io_sem,
                &cancel,
                |path, audio, cancel| {
                    if audio {
                        probe_audio_details(path, cancel)
                    } else {
                        probe_video_details(path, cancel)
                    }
                },
            )
            .unwrap();
            assert!(matches!(result, DetailsMediaProbeOutcome::Unreadable));
            let cached = load_details_video_meta_with_probe(
                &target,
                &cache_dir,
                &mut ContainerCatalogCache::new(8, &cache_dir),
                &io_sem,
                &cancel,
                |_, _, _| panic!("known empty file failure must survive reopen"),
            )
            .unwrap();
            assert!(matches!(cached, DetailsMediaProbeOutcome::Unreadable));
        }
    }

    #[test]
    fn media_metadata_obsolete_probe_cannot_publish_or_replace_newer_connection_result() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let target = media_test_target(temp.path(), false);
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let mut cache = ContainerCatalogCache::new(8, &cache_dir);
        let result = load_details_video_meta_with_probe(
            &target,
            &cache_dir,
            &mut cache,
            &io_sem,
            &cancel,
            |path, _, _| {
                write_media_test_source(path, 122, 2048);
                let newer = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
                assert!(
                    newer
                        .set_video_meta(
                            path,
                            "movie.mp4",
                            122,
                            2048,
                            &crate::catalog::VideoMeta::Unreadable,
                            &cancel,
                        )
                        .unwrap()
                );
                media_test_read(false)
            },
        )
        .unwrap();
        assert!(matches!(result, DetailsMediaProbeOutcome::Interrupted));
        let db = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
        assert_eq!(
            db.get_video_meta("movie.mp4", 122, 2048).unwrap(),
            Some(crate::catalog::VideoMeta::Unreadable)
        );
        assert_eq!(db.get_video_meta("movie.mp4", 123, 1024).unwrap(), None);
    }

    #[test]
    fn media_metadata_obsolete_cache_hit_is_not_published() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let target = media_test_target(temp.path(), false);
        let path = target.item.file_operation_path().unwrap();
        let db = crate::catalog::CatalogDb::open(&cache_dir, temp.path()).unwrap();
        assert!(
            db.set_video_meta(
                path,
                "movie.mp4",
                123,
                1024,
                &crate::catalog::VideoMeta::Unreadable,
                &AtomicBool::new(false),
            )
            .unwrap()
        );
        write_media_test_source(path, 124, 1024);
        let result = load_details_video_meta_with_probe(
            &target,
            &cache_dir,
            &mut ContainerCatalogCache::new(8, &cache_dir),
            &crate::io_semaphore::GlobalIoSemaphore::new(1),
            &AtomicBool::new(false),
            |_, _, _| panic!("obsolete cache hit should be discarded before probing"),
        )
        .unwrap();
        assert!(matches!(result, DetailsMediaProbeOutcome::Interrupted));
    }

    fn write_media_test_source(path: &Path, mtime: i64, size: i64) {
        std::fs::write(path, vec![0; size as usize]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime as u64),
                ),
            )
            .unwrap();
        assert_eq!(
            crate::catalog::media_source_identity(path),
            Some((mtime, size))
        );
    }

    fn media_test_target(folder: &Path, audio: bool) -> DetailsMetaTarget {
        let name = if audio { "music.flac" } else { "movie.mp4" };
        let path = folder.join(name);
        if !path.exists() {
            write_media_test_source(&path, 123, 1024);
        }
        let source_identity = crate::catalog::media_source_identity(&path);
        DetailsMetaTarget {
            idx: 0,
            key: crate::adjustment_db::normalize_path(&path),
            item: if audio {
                GridItem::Audio(path)
            } else {
                GridItem::Video(path)
            },
            relative_page_provenance: None,
            source_identity,
            catalog_folder: Some(folder.to_path_buf()),
            catalog_key: Some(name.into()),
            warm_image_dims: None,
            pdf_password_revision: None,
            load_page_count: false,
            load_created_at: false,
            load_ai_metadata: false,
            load_image_dims: false,
            load_video_meta: true,
            priority: crate::io_semaphore::IoPriority::Normal,
        }
    }

    fn media_test_read(audio: bool) -> DetailsMediaProbeOutcome {
        DetailsMediaProbeOutcome::Read(DetailsVideoProbe {
            duration_secs: Some(123.456789),
            dims: (!audio).then_some((1920, 1080)),
            codec: Some(if audio { "flac" } else { "h264" }.into()),
        })
    }

    fn assert_media_test_read(outcome: DetailsMediaProbeOutcome, audio: bool) {
        let DetailsMediaProbeOutcome::Read(read) = outcome else {
            panic!("expected readable media")
        };
        assert_eq!(read.duration_secs, Some(123.456789));
        assert_eq!(read.dims, (!audio).then_some((1920, 1080)));
        assert_eq!(
            read.codec.as_deref(),
            Some(if audio { "flac" } else { "h264" })
        );
    }

    #[test]
    fn details_catalog_admission_does_not_recreate_unvisited_folder_after_delete() {
        let temp = tempfile::tempdir().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let mut cache = ContainerCatalogCache::new(2, &cache_dir);
        let first = temp.path().join("first");
        assert!(
            cache
                .get_or_open(
                    &cache_dir,
                    &first,
                    &io_sem,
                    crate::io_semaphore::IoPriority::Normal,
                    &cancel
                )
                .unwrap()
                .is_some()
        );
        assert_eq!(crate::catalog::delete_all_cache(&cache_dir), 1);
        let later = temp.path().join("unvisited");
        assert!(
            cache
                .get_or_open(
                    &cache_dir,
                    &later,
                    &io_sem,
                    crate::io_semaphore::IoPriority::Normal,
                    &cancel
                )
                .unwrap()
                .is_none()
        );
        assert!(!crate::catalog::db_path_for(&cache_dir, &later).exists());
    }

    #[test]
    fn container_catalog_cache_bounds_open_connections() {
        let temp = tempfile::TempDir::new().unwrap();
        let cache_dir = temp.path().join("cache");
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let mut cache = ContainerCatalogCache::new(2, &cache_dir);
        for name in ["one", "two", "three"] {
            let folder = temp.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            assert!(
                cache
                    .get_or_open(
                        &cache_dir,
                        &folder,
                        &io_sem,
                        crate::io_semaphore::IoPriority::Normal,
                        &cancel,
                    )
                    .unwrap()
                    .is_some()
            );
            assert!(cache.entries.len() <= 2);
        }
        assert_eq!(cache.entries.len(), 2);
        assert!(!cache.entries.contains_key(&temp.path().join("one")));
    }

    #[test]
    fn probe_image_dims_from_bytes_reads_png_dimensions() {
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::new(13, 7));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();

        assert_eq!(
            probe_image_dims_from_bytes(&cursor.into_inner(), "sample.png"),
            Some((13, 7))
        );
    }

    #[test]
    fn probe_image_dims_from_bytes_rejects_invalid_data() {
        assert_eq!(
            probe_image_dims_from_bytes(b"not an image", "bad.png"),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn raw_metadata_probe_uses_libraw_developed_dimensions() {
        for name in ["885.dng", "1018.cr2"] {
            let path = std::path::Path::new("vendor/raw-samples").join(name);
            assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
            let bytes = std::fs::read(path).unwrap();
            let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes))
                .unwrap()
                .developed_dims;
            assert_eq!(
                probe_image_dims_from_bytes(&bytes, name),
                Some((dims[0], dims[1]))
            );
        }
    }

    #[test]
    fn facet_member_metadata_filters_exempt_stack_consistently() {
        use std::path::PathBuf;
        let img = GridItem::Image(PathBuf::from("a.png"));
        let stack = GridItem::Stack {
            key: "a".into(),
            representative: PathBuf::from("a_0.png"),
            count: 3,
        };
        let folder = GridItem::Folder(PathBuf::from("dir"));

        // 通常画像はタグ / AI ファセットの対象。
        assert!(facet_tag_filter_applies(&img));
        assert!(facet_ai_filter_applies(&img));

        // スタック集約セルは **両方とも対象外 = 素通し** (= 全落ちしない。タグと AI で挙動を揃える)。
        assert!(!facet_tag_filter_applies(&stack));
        assert!(!facet_ai_filter_applies(&stack));

        // フォルダはタグ対象外だが AI ファセットは従来どおり「非該当で落とす」挙動を維持
        // (= facet_ai_filter_applies はスタック以外を対象にする)。
        assert!(!facet_tag_filter_applies(&folder));
        assert!(facet_ai_filter_applies(&folder));

        // 音声はタグ対象 (tag_item_path が Some を返す) なので、タグファセットの評価対象
        // でもある。ここが false だとタグ絞り込み中も音声だけ全件素通しになる
        // (review-v2.3.0 hunt P2)。
        let audio = GridItem::Audio(PathBuf::from("a.flac"));
        assert!(facet_tag_filter_applies(&audio));
        assert_eq!(
            facet_kind_for_item(&audio),
            crate::settings::FacetItemKind::Audio
        );
    }
}

#[cfg(all(test, windows))]
mod avif_dimension_tests {
    #[test]
    fn avif_details_probe_uses_applied_crop_rotation_dimensions() {
        let bytes = crate::avif_decoder::tests::with_clap_and_mirror(true);
        assert_eq!(
            super::probe_image_dims_from_bytes(&bytes, "page.avif"),
            Some((64, 32))
        );
    }
}
