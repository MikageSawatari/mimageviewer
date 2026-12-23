//! ファイルシステム上のフォルダツリー走査ヘルパー。
//!
//! - サポート画像/動画拡張子の定数
//! - フォルダ内に画像があるかの判定
//! - Ctrl+↑/↓ 用の深さ優先前順 DFS (next/prev)
//! - キャッシュ作成用の再帰サブフォルダ列挙
//!
//! ZIP ファイルもフォルダの一種としてナビゲーション対象に含める (タスク 3)。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Ctrl+↑↓ DFS / `sorted_subdirs` の挙動を変える設定パラメータ。
///
/// Phase 4 (spec §8, Codex P2 v13b フォロー) で `Settings::load()` を内部で呼ぶ代わりに、
/// 呼び出し側 (`App` 等) が `Settings` を一度だけ読み、ここに必要な値だけ詰めて渡す。
/// これで `folder_tree` モジュールは `crate::settings` に runtime 依存しなくなる
/// (= ナビゲーション中の並列 `Settings::load()` 起動を撲滅、boot race を消す)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationArchivePolicy {
    AllSupported,
    DetachedReadable,
    IgnoreConvertible,
}

impl NavigationArchivePolicy {
    pub fn includes_convertible_in_directory_scan(self) -> bool {
        matches!(self, Self::AllSupported)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FolderTreeOptions {
    pub books_root: Option<PathBuf>,
    pub file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    /// Qualifies same-name contenders only; Ctrl navigation still reaches hidden entries.
    pub show_hidden_files: bool,
    /// Shared folder/book candidate projection, after existing eligibility checks.
    pub same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy,
    /// 同名 ZIP/CBZ がある変換アーカイブをスキップする。
    pub skip_archive_if_zip_exists: bool,
    /// 同名 PDF がある EPUB をスキップする。
    pub skip_epub_if_pdf_exists: bool,
    /// EPUB をフォルダ移動候補に含める。
    pub include_epub: bool,
    /// RAR/7z/LZH などの変換アーカイブをフォルダ移動候補に含める。
    pub archive_policy: NavigationArchivePolicy,
    /// サブフォルダ / ZIP のツリー専用ソート順。
    pub sort_order: crate::settings::FolderTreeSortOrder,
}

impl FolderTreeOptions {
    /// `Settings` から関連フィールドだけ抜き出す convenience。
    pub fn from_settings(settings: &crate::settings::Settings) -> Self {
        Self {
            books_root: settings.book_root.clone(),
            file_type_visibility: settings.file_type_visibility.clone(),
            show_hidden_files: settings.show_hidden_files,
            same_name_folder_book: settings.same_name_folder_book,
            skip_archive_if_zip_exists: settings.skip_archive_if_zip_exists,
            skip_epub_if_pdf_exists: settings.skip_epub_if_pdf_exists,
            include_epub: !settings.epub_file_handling_ignores_epub(),
            archive_policy: if settings.archive_file_handling_ignores_convertible() {
                NavigationArchivePolicy::IgnoreConvertible
            } else {
                NavigationArchivePolicy::AllSupported
            },
            sort_order: settings.folder_tree_sort_order,
        }
    }
}

impl Default for FolderTreeOptions {
    fn default() -> Self {
        Self {
            books_root: None,
            file_type_visibility: crate::file_type_visibility::FileTypeVisibility::default(),
            show_hidden_files: false,
            same_name_folder_book: Default::default(),
            skip_archive_if_zip_exists: true,
            skip_epub_if_pdf_exists: true,
            include_epub: true,
            archive_policy: NavigationArchivePolicy::AllSupported,
            sort_order: crate::settings::FolderTreeSortOrder::default(),
        }
    }
}

// -----------------------------------------------------------------------
// サポート拡張子
// -----------------------------------------------------------------------

/// 標準サポートする画像拡張子。
///
/// 前半は `image` クレートで直接デコードできる形式。
/// 中盤は WIC (Windows Imaging Component) でデコードする形式で、
/// 対応コーデックが Microsoft Store からインストールされている必要がある。
/// 末尾のカメラ RAW 形式は LibRaw でデコードする:
/// - heic/heif → HEIF Image Extensions
/// - avif      → AV1 Video Extensions
/// - jxl       → JPEG XL Image Extensions
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    // image クレートで直接デコード
    "jpg", "jpeg", "png", "webp", "bmp", "gif", // WIC 経由 (モダン形式)
    "heic", "heif", "avif", "jxl",
    // WIC 経由 (TIFF: image クレートも対応するが WIC の方が高機能)
    "tiff", "tif",
    // LibRaw 経由 (カメラ RAW)。raw_format::RAW_EXTENSIONS と一致させる。
    "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "raf", "orf", "rw2", "pef", "ptx",
    "rwl", "iiq", "crw", "srw", "3fr", "erf", "kdc", "dcr", "mrw", "mos",
];
pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &["mpg", "mpeg", "mp4", "avi", "mov", "mkv", "wmv"];

/// 標準サポートする音声拡張子 (フルスクリーン音楽ビューで再生する)。
/// FFmpeg (LGPL build) がデコードできる主要なコンテナに絞る
/// (`docs/music-integration-plan.md`)。動画コンテナと共有する拡張子 (mp4 等) は
/// `SUPPORTED_VIDEO_EXTENSIONS` 側で動画として扱うので、ここには含めない。
pub const SUPPORTED_AUDIO_EXTENSIONS: &[&str] =
    &["mp3", "flac", "wav", "m4a", "aac", "ogg", "opus", "wma"];

/// 拡張子 (小文字、先頭 `.` なし) が音声ファイルとして扱えるか判定する。
pub fn is_audio_ext(ext_lower: &str) -> bool {
    SUPPORTED_AUDIO_EXTENSIONS.contains(&ext_lower)
}

#[cfg(test)]
mod audio_ext_tests {
    use super::*;

    #[test]
    fn recognizes_common_audio_extensions() {
        for ext in ["mp3", "flac", "wav", "m4a", "aac", "ogg", "opus", "wma"] {
            assert!(is_audio_ext(ext), "{ext} should be audio");
        }
    }

    #[test]
    fn rejects_non_audio_and_video_shared_extensions() {
        // 画像・動画・非対応は false。動画と共有する mp4 は動画扱いなので音声にしない。
        for ext in ["jpg", "png", "mp4", "mkv", "txt", "zip", "pdf"] {
            assert!(!is_audio_ext(ext), "{ext} should not be audio");
        }
    }
}

/// 拡張子 (小文字、先頭 `.` なし) が画像として扱えるか判定する。
///
/// ネイティブ対応の `SUPPORTED_EXTENSIONS` に加え、起動時にロードした Susie プラグイン
/// が対応する拡張子もここで画像扱いとする。Susie がロード前、または無効の場合は
/// `SUPPORTED_EXTENSIONS` のみで判定する。
pub fn is_recognized_image_ext(ext_lower: &str) -> bool {
    if SUPPORTED_EXTENSIONS.contains(&ext_lower) {
        return true;
    }
    crate::susie_loader::supports_extension(ext_lower)
}

// -----------------------------------------------------------------------
// macOS AppleDouble (._) ファイルの除外
// -----------------------------------------------------------------------

/// macOS / iPhone から FAT32/NTFS にコピーした際に生成される
/// AppleDouble メタデータファイル (`._*`) を除外する。
/// 拡張子は画像と同じだが中身はメタデータなのでデコードできない。
pub fn is_apple_double(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.starts_with("._"))
        .unwrap_or(false)
}

/// `.zip` と、その別名 (comic-book) 拡張子 `.cbz` を ZIP 仮想フォルダとして扱うかの判定。
/// 入力は小文字化済みの拡張子 (他の `is_*_ext` と同じ規約)。CBZ は実体が ZIP なので
/// 変換せずネイティブ ZIP として最速で閲覧する。
pub fn is_zip_extension(ext: &str) -> bool {
    ext == "zip" || ext == "cbz"
}

/// `.pdf` を PDF 仮想フォルダとして扱うかの判定。入力は小文字化済みの拡張子
/// (`is_zip_extension` と同じ規約)。ZIP 側と対で置くことで、仮想フォルダ判定と
/// 名前索引の分類が同じ綴りを共有する。
pub fn is_pdf_extension(ext: &str) -> bool {
    ext == "pdf"
}

/// 論理パスがページを持つ本か。実 PDF 専用の処理には `is_pdf_extension` を使う。
pub fn is_paged_document_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("pdf") || extension.eq_ignore_ascii_case("epub")
        })
}

/// .zip / .cbz / .pdf / .epub ファイルを仮想フォルダとして扱うかの判定。
pub fn is_virtual_folder(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    is_zip_extension(&ext) || is_paged_document_path(path)
}

/// Runtime container predicate for a path already opened as a page list.
/// Static scanning keeps RAR as `ConvertibleArchive`; only the active direct-read
/// RAR/CBR view uses this broader predicate.
pub fn is_open_as_container(path: &Path) -> bool {
    is_virtual_folder(path) || crate::rar_loader::is_rar_path(path)
}

/// RAR/CBR / 7z/CB7 / LZH/LHA など、クリックで ZIP に変換してから開くアーカイブか。
///
/// `is_virtual_folder` (= 変換不要でネイティブに開ける ZIP/PDF) とは別物。起動時の
/// last_folder 復元やアドレスバー入力で、変換アーカイブも「開けるパス」として扱うために使う。
/// 実際の変換 / キャッシュ参照は呼び出し側 (`load_folder_or_convert_archive`) の責務。
pub fn is_convertible_archive_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(crate::archive_converter::ArchiveFormat::from_extension)
        .is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderNavLandingKind {
    Folder,
    NativeZipPdf,
    DirectRar,
    ConversionCacheHit,
}

#[derive(Clone, Debug)]
pub struct FolderNavLanding {
    pub logical_source: PathBuf,
    pub backing_path: PathBuf,
    pub kind: FolderNavLandingKind,
    /// Positive metadata evidence captured by the DFS worker, independently of extension.
    pub source_kind: FolderNavSourceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderNavSourceKind {
    Directory,
    File,
}

/// One DFS request owns its archive decisions. Enumeration, stop qualification,
/// and target construction reuse the same inspected backing without rereading
/// headers or the conversion-cache database.
#[derive(Default)]
pub struct FolderNavDecisionMemo(RefCell<HashMap<String, Option<FolderNavLanding>>>);

impl FolderNavDecisionMemo {
    pub fn resolve(
        &self,
        path: &Path,
        opts: FolderTreeOptions,
        cancel: Option<&AtomicBool>,
        cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    ) -> Option<FolderNavLanding> {
        if cancelled(cancel) {
            return None;
        }
        let key = crate::path_key::normalize_keep_drive(path);
        if let Some(landing) = self.0.borrow().get(&key) {
            return landing.clone();
        }
        let landing = resolve_folder_nav_landing(path, opts.clone(), cancel, cache);
        if cancelled(cancel) {
            return None;
        }
        self.0.borrow_mut().insert(key, landing.clone());
        landing
    }
}

fn resolve_with_memo(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> Option<FolderNavLanding> {
    match memo {
        Some(memo) => memo.resolve(path, opts.clone(), cancel, cache),
        None => resolve_folder_nav_landing(path, opts.clone(), cancel, cache),
    }
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Resolve a detached archive on the DFS worker. The RAR inspector is the same decision
/// owner as explicit open; a conversion-cache record alone does not prove playable pages.
pub fn resolve_folder_nav_landing(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> Option<FolderNavLanding> {
    if cancelled(cancel) {
        return None;
    }
    let metadata = std::fs::metadata(path).ok()?;
    let source_kind = if metadata.is_dir() {
        FolderNavSourceKind::Directory
    } else if metadata.is_file() {
        FolderNavSourceKind::File
    } else {
        return None;
    };
    let (kind, backing_path) = if source_kind == FolderNavSourceKind::Directory {
        (FolderNavLandingKind::Folder, path.to_path_buf())
    } else if !opts.file_type_visibility.allows_physical_file(path) {
        return None;
    } else if is_virtual_folder(path) {
        (FolderNavLandingKind::NativeZipPdf, path.to_path_buf())
    } else if is_convertible_archive_path(path) {
        if opts.archive_policy == NavigationArchivePolicy::IgnoreConvertible {
            return None;
        }
        let subsequent_volume = is_confirmed_subsequent_rar_volume(path);
        if cancelled(cancel) || subsequent_volume {
            return None;
        }
        if opts.archive_policy == NavigationArchivePolicy::AllSupported {
            // The full-feature owner retains its existing conversion routing.
            (FolderNavLandingKind::NativeZipPdf, path.to_path_buf())
        } else {
            let mut cache_source = path.to_path_buf();
            if crate::rar_loader::is_rar_path(path) {
                let no_cancel = AtomicBool::new(false);
                let inspection = crate::rar_loader::inspect_for_direct_read_cancelable(
                    path,
                    cancel.unwrap_or(&no_cancel),
                );
                if cancelled(cancel) {
                    return None;
                }
                let inspection = inspection.ok()?;
                if inspection.volume_kind == crate::rar_loader::RarVolumeKind::Subsequent {
                    return None;
                }
                cache_source = inspection.resolved_path.clone();
                if inspection.decision == crate::rar_loader::RarDirectReadDecision::Direct
                    && crate::zip_loader::first_visible_image_entry(
                        &inspection.resolved_path,
                        cancel,
                        &opts.file_type_visibility,
                    )
                    .is_some()
                {
                    return Some(FolderNavLanding {
                        logical_source: path.to_path_buf(),
                        backing_path: inspection.resolved_path,
                        kind: FolderNavLandingKind::DirectRar,
                        source_kind,
                    });
                }
            }
            if cancelled(cancel) {
                return None;
            }
            let metadata = std::fs::metadata(&cache_source).ok()?;
            if cancelled(cancel) {
                return None;
            }
            let cached = cache?.peek_with_visibility(
                &cache_source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                &opts.file_type_visibility,
            )?;
            if cancelled(cancel)
                || crate::zip_loader::first_visible_image_entry(
                    &cached,
                    cancel,
                    &opts.file_type_visibility,
                )
                .is_none()
                || cancelled(cancel)
            {
                return None;
            }
            (FolderNavLandingKind::ConversionCacheHit, cached)
        }
    } else {
        return None;
    };
    (!cancelled(cancel)).then(|| FolderNavLanding {
        logical_source: path.to_path_buf(),
        backing_path,
        kind,
        source_kind,
    })
}

fn is_folder_nav_file_candidate(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> bool {
    if cancelled(cancel) {
        return false;
    }
    if !opts.file_type_visibility.allows_physical_file(path) {
        return false;
    }
    if !opts.include_epub
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
    {
        return false;
    }
    if is_virtual_folder(path) {
        return true;
    }
    if !is_convertible_archive_path(path) {
        return false;
    }
    match opts.archive_policy {
        NavigationArchivePolicy::AllSupported => {
            let subsequent = is_confirmed_subsequent_rar_volume(path);
            !cancelled(cancel) && !subsequent
        }
        NavigationArchivePolicy::IgnoreConvertible => false,
        NavigationArchivePolicy::DetachedReadable => {
            resolve_with_memo(path, opts.clone(), cancel, cache, memo).is_some()
        }
    }
}

/// Folder navigation runs on its DFS worker and checks every RAR/CBR header before admitting
/// a source. Only a proven subsequent volume is excluded; unreadable or encrypted-header files
/// retain the existing navigation policy instead of being hidden on a filename guess.
fn is_confirmed_subsequent_rar_volume(path: &Path) -> bool {
    crate::rar_loader::is_rar_path(path)
        && matches!(
            crate::rar_loader::volume_proof(path),
            Ok(crate::rar_loader::RarVolumeProof::Subsequent { .. })
        )
}

// -----------------------------------------------------------------------
// 画像有無の判定
// -----------------------------------------------------------------------

/// Ctrl+↑↓ でフォルダをスキップすべきか判定する。
/// スキップしない（＝立ち寄る）条件:
/// - PDF ファイル → 常に立ち寄る（ページが必ずある）
/// - ZIP ファイル → 中に画像エントリが 1 つでもあれば立ち寄る
/// - 通常フォルダ → 画像・動画が 1 つでもあれば立ち寄る
///
/// ZIP の中身検査はセントラルディレクトリを開くのみで、インストーラ等の
/// 画像なし ZIP をスキップ扱いにするための判定。以前はフォルダ直下の
/// ZIP/PDF を 2 個以上数えて立ち寄る実装だったが、ドキュメント/インストーラ
/// ZIP だけのフォルダで誤ヒットしたため廃止した。DFS は `sorted_subdirs`
/// 経由で ZIP/PDF ファイル自体を個別に訪問するので通常フォルダ側で束ねる
/// 必要がない。
///
/// `cancel` が指定された場合、エントリ走査中に定期的に確認し、
/// セットされていれば `false` を返して早期離脱する (呼び出し元もキャンセルを
/// 見ている想定なので、この戻り値は「止まるべきではない」ではなく
/// 「判定を打ち切った」という意味で使われる)。
pub fn folder_should_stop(path: &Path, cancel: Option<&AtomicBool>) -> bool {
    folder_should_stop_with_options(path, cancel, FolderTreeOptions::default())
}

pub fn folder_should_stop_with_options(
    path: &Path,
    cancel: Option<&AtomicBool>,
    opts: FolderTreeOptions,
) -> bool {
    folder_qualifies(path, cancel, true, opts.clone(), None, None)
}

pub fn folder_should_stop_with_context(
    path: &Path,
    cancel: Option<&AtomicBool>,
    opts: FolderTreeOptions,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> bool {
    folder_should_stop_with_memo(path, cancel, opts.clone(), cache, None)
}

pub fn folder_should_stop_with_memo(
    path: &Path,
    cancel: Option<&AtomicBool>,
    opts: FolderTreeOptions,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> bool {
    folder_qualifies(path, cancel, true, opts.clone(), cache, memo)
}

/// スライドショーの次フォルダ判定用: 静止画系コンテンツがあるか。
/// `folder_should_stop` と同じだが、**動画拡張子は「コンテンツあり」と数えない**
/// (= 動画のみフォルダ・画像なしフォルダは false)。これにより NextFolder スライドショーが
/// 動画のみフォルダを skip-walk で飛ばし、静止画フォルダに直接着地できる。
/// PDF / 画像入り ZIP は静止画系コンテナとして true。
pub fn folder_has_still_image(path: &Path, cancel: Option<&AtomicBool>) -> bool {
    folder_has_still_image_with_options(path, cancel, FolderTreeOptions::default())
}

pub fn folder_has_still_image_with_options(
    path: &Path,
    cancel: Option<&AtomicBool>,
    opts: FolderTreeOptions,
) -> bool {
    folder_qualifies(path, cancel, false, opts.clone(), None, None)
}

pub fn folder_has_still_image_with_context(
    path: &Path,
    cancel: Option<&AtomicBool>,
    opts: FolderTreeOptions,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> bool {
    folder_has_still_image_with_memo(path, cancel, opts.clone(), cache, None)
}

pub fn folder_has_still_image_with_memo(
    path: &Path,
    cancel: Option<&AtomicBool>,
    opts: FolderTreeOptions,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> bool {
    folder_qualifies(path, cancel, false, opts.clone(), cache, memo)
}

/// `folder_should_stop` / `folder_has_still_image` の共通実装。
/// `include_video=true` なら動画拡張子も「立ち寄る」条件に含める。
fn folder_qualifies(
    path: &Path,
    cancel: Option<&AtomicBool>,
    include_video: bool,
    opts: FolderTreeOptions,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> bool {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return false;
    }

    if path.is_file() {
        if !opts.file_type_visibility.allows_physical_file(path) {
            return false;
        }
        if !opts.include_epub
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
        {
            return false;
        }
        if is_convertible_archive_path(path) {
            return resolve_with_memo(path, opts.clone(), cancel, cache, memo).is_some();
        }
        if !is_virtual_folder(path) {
            return false;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        return match ext.as_str() {
            _ if is_paged_document_path(path) => true,
            e if is_zip_extension(e) => crate::zip_loader::first_visible_image_entry(
                path,
                cancel,
                &opts.file_type_visibility,
            )
            .is_some(),
            _ => false,
        };
    }

    let entries = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => return false,
    };
    for e in entries.flatten() {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return false;
        }
        let Ok(file_type) = e.file_type() else {
            continue;
        };
        if !crate::fs_entry::classify_dir_entry(&e, &file_type).is_file() {
            continue;
        }
        let p = e.path();
        if is_apple_double(&p) || !opts.file_type_visibility.allows_physical_file(&p) {
            continue;
        }
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            let ext_lower = ext.to_lowercase();
            if is_recognized_image_ext(&ext_lower)
                || (include_video
                    && (SUPPORTED_VIDEO_EXTENSIONS.contains(&ext_lower.as_str())
                        || is_audio_ext(&ext_lower)))
            {
                return true;
            }
        }
    }

    false
}

// -----------------------------------------------------------------------
// フォルダツリー走査（深さ優先・前順）
// -----------------------------------------------------------------------

/// `navigate_folder_with_skip` の結果。画像フォルダを見つけたか、
/// skip_limit / DFS 末端でのフォールバックかを呼び出し側が区別できるようにする。
pub struct FolderNavOutcome {
    /// 移動先フォルダ (DFS が示した次候補、または画像ありフォルダ)。
    pub path: PathBuf,
    /// `folder_should_stop` をパスした (= 画像/動画/ZIP/PDF を含む) フォルダか。
    /// `false` のときは skip_limit 尽きまたは DFS 末端でのフォールバックで、
    /// 呼び出し側は「見つからなかった」扱いにできる。
    pub hit_image_folder: bool,
}

/// Ctrl+↑↓ フォルダ移動：画像なしフォルダを最大 skip_limit 回スキップする。
/// skip_limit 回以内に画像ありフォルダが見つかればそこへ移動
/// (`hit_image_folder = true`)。見つからなければ直近の隣フォルダ（1ステップ先）に
/// フォールバックして `hit_image_folder = false` で返す。
/// DFS 末端 (nav_fn が None を返す) に達した場合も同様。
///
/// `cancel` が指定された場合、各ステップ開始時に確認し、セットされていれば
/// `None` を返して早期離脱する。連打で新しい要求が入ったときに旧スレッドの
/// DFS をすぐ畳めるようにするための機構。
pub fn navigate_folder_with_skip<F, S>(
    start: &Path,
    nav_fn: F,
    should_stop: S,
    skip_limit: usize,
    cancel: Option<&AtomicBool>,
) -> Option<FolderNavOutcome>
where
    F: Fn(&Path) -> Option<PathBuf>,
    S: Fn(&Path, Option<&AtomicBool>) -> bool,
{
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return None;
    }
    let first = nav_fn(start)?;
    if cancelled(cancel) {
        return None;
    }
    let mut candidate = first.clone();
    // skip_limit == 0 のとき (設定 JSON 手編集等で 0 が入った場合) でも、
    // 最低 1 回は first を評価する。さもないと first が画像フォルダでも
    // hit_image_folder = false で返って、フルスクリーン側が「見つからなかった」
    // 扱いで移動を取り消してしまう。
    let iterations = skip_limit.max(1);
    for _ in 0..iterations {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        if should_stop(&candidate, cancel) {
            if cancelled(cancel) {
                return None;
            }
            return Some(FolderNavOutcome {
                path: candidate,
                hit_image_folder: true,
            });
        }
        match nav_fn(&candidate) {
            Some(next) => candidate = next,
            None => {
                if cancelled(cancel) {
                    return None;
                }
                return Some(FolderNavOutcome {
                    path: first,
                    hit_image_folder: false,
                });
            }
        }
    }
    // skip_limit 回分全て画像なし → 直近の隣フォルダにフォールバック
    if cancelled(cancel) {
        return None;
    }
    Some(FolderNavOutcome {
        path: first,
        hit_image_folder: false,
    })
}

/// 深さ優先前順で次のフォルダを返す。
/// 子があれば最初の子、なければ次の兄弟、なければ祖先の次の兄弟。
///
/// ただし `current` 自身やその祖先へ戻る循環 junction / ディレクトリシンボリック
/// リンクの子には潜らない (葉として扱い、次の子 → 兄弟へ進める)。junction を
/// フォルダ候補に含めるようにした (v1.6.x) ため、自己参照 junction に潜ると
/// `loop\loop\…` と 1 ステップずつ無限に前進し、junction 後ろの実フォルダへ
/// 到達できなくなる。後方 DFS (`last_descendant_dir_inner`) の visited-set ガードと
/// 対になる前方側の循環対策。
pub fn next_folder_dfs(current: &Path, opts: FolderTreeOptions) -> Option<PathBuf> {
    next_folder_dfs_with_context(current, opts.clone(), None, None)
}

pub fn next_folder_dfs_with_context(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> Option<PathBuf> {
    next_folder_dfs_with_memo(current, opts.clone(), cancel, cache, None)
}

pub fn next_folder_dfs_with_memo(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> Option<PathBuf> {
    // 1. 子フォルダがあれば最初の (循環でない) 子へ
    let children = sorted_subdirs_for_nav(current, opts.clone(), cancel, cache, None, memo)?;
    if !children.is_empty() {
        let current_ancestor_keys = canonical_ancestor_keys(current);
        for (child, candidate) in children {
            if !candidate || cancelled(cancel) {
                continue;
            }
            if !directory_descent_creates_cycle(&current_ancestor_keys, &child) {
                return Some(child);
            }
        }
    }
    // 2. 子がない / 子がすべて循環なら、次の兄弟または祖先の次の兄弟を探す
    next_sibling_or_ancestor_sibling(current, opts.clone(), cancel, cache, memo)
}

/// `current` を canonicalize し、その実体パスと全祖先の正規化キーを返す。
/// canonicalize に失敗した場合 (壊れた junction / 権限なし) は空 `Vec` を返し、
/// 循環判定をすべて false に倒して従来の DFS 動作へフォールバックする。
fn canonical_ancestor_keys(current: &Path) -> Vec<String> {
    let Ok(real) = std::fs::canonicalize(current) else {
        return Vec::new();
    };
    real.ancestors()
        .map(crate::path_key::normalize_keep_drive)
        .collect()
}

/// `child` ディレクトリへ DFS で潜ると無限ループになるか (= `child` の実体が
/// `current` 自身またはその祖先へ戻る循環か) を判定する。`current_ancestor_keys`
/// が空 (= current を解決できなかった) なら常に false。`child` の canonicalize に
/// 失敗した場合 (壊れた junction / 権限なし) も安全側で false を返し、skip_limit /
/// 深さ上限のバックストップに委ねる。
fn directory_descent_creates_cycle(current_ancestor_keys: &[String], child: &Path) -> bool {
    if current_ancestor_keys.is_empty() {
        return false;
    }
    let Ok(child_real) = std::fs::canonicalize(child) else {
        return false;
    };
    let child_key = crate::path_key::normalize_keep_drive(&child_real);
    current_ancestor_keys.iter().any(|k| k == &child_key)
}

/// 深さ優先前順で前のフォルダを返す。
/// 前の兄弟がいればその最後の子孫、最初の子であれば親。
pub fn prev_folder_dfs(current: &Path, opts: FolderTreeOptions) -> Option<PathBuf> {
    prev_folder_dfs_with_context(current, opts.clone(), None, None)
}

pub fn prev_folder_dfs_with_context(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> Option<PathBuf> {
    prev_folder_dfs_with_memo(current, opts.clone(), cancel, cache, None)
}

pub fn prev_folder_dfs_with_memo(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> Option<PathBuf> {
    let parent = current.parent()?;
    let siblings =
        sorted_subdirs_for_nav(parent, opts.clone(), cancel, cache, Some(current), memo)?;
    let pos = siblings.iter().position(|(s, _)| path_eq(s, current))?;

    if let Some((previous, _)) = siblings[..pos]
        .iter()
        .rev()
        .find(|(_, candidate)| *candidate)
    {
        Some(last_descendant_dir_with_memo(
            previous,
            opts.clone(),
            cancel,
            cache,
            memo,
        ))
    } else {
        // 最初の子 → 親へ
        Some(parent.to_path_buf())
    }
}

/// 現在のフォルダ / 仮想フォルダと同じ親を持つ、次の兄弟を返す。
/// 子や祖先の兄弟へは移動しない (Ctrl+PageDown 用)。
pub fn next_sibling_folder(current: &Path, opts: FolderTreeOptions) -> Option<PathBuf> {
    next_sibling_folder_with_context(current, opts.clone(), None, None)
}

pub fn next_sibling_folder_with_context(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> Option<PathBuf> {
    next_sibling_folder_with_memo(current, opts.clone(), cancel, cache, None)
}

pub fn next_sibling_folder_with_memo(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> Option<PathBuf> {
    let parent = current.parent()?;
    let siblings =
        sorted_subdirs_for_nav(parent, opts.clone(), cancel, cache, Some(current), memo)?;
    let pos = siblings.iter().position(|(s, _)| path_eq(s, current))?;
    siblings[pos + 1..]
        .iter()
        .find(|(_, candidate)| *candidate)
        .map(|(path, _)| path.clone())
}

/// 現在のフォルダ / 仮想フォルダと同じ親を持つ、前の兄弟を返す。
/// 前の兄弟の末端へ潜らず、兄弟そのものを返す (Ctrl+PageUp 用)。
pub fn prev_sibling_folder(current: &Path, opts: FolderTreeOptions) -> Option<PathBuf> {
    prev_sibling_folder_with_context(current, opts.clone(), None, None)
}

pub fn prev_sibling_folder_with_context(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> Option<PathBuf> {
    prev_sibling_folder_with_memo(current, opts.clone(), cancel, cache, None)
}

pub fn prev_sibling_folder_with_memo(
    current: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> Option<PathBuf> {
    let parent = current.parent()?;
    let siblings =
        sorted_subdirs_for_nav(parent, opts.clone(), cancel, cache, Some(current), memo)?;
    let pos = siblings.iter().position(|(s, _)| path_eq(s, current))?;
    siblings[..pos]
        .iter()
        .rev()
        .find(|(_, candidate)| *candidate)
        .map(|(path, _)| path.clone())
}

/// path の次の兄弟を返す。兄弟がなければ親で再帰する。
fn next_sibling_or_ancestor_sibling(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> Option<PathBuf> {
    let parent = path.parent()?;
    let siblings = sorted_subdirs_for_nav(parent, opts.clone(), cancel, cache, Some(path), memo)?;
    let pos = siblings.iter().position(|(s, _)| path_eq(s, path))?;

    if let Some((next, _)) = siblings[pos + 1..].iter().find(|(_, candidate)| *candidate) {
        Some(next.clone())
    } else {
        next_sibling_or_ancestor_sibling(parent, opts.clone(), cancel, cache, memo)
    }
}

pub(crate) fn last_descendant_dir_with_context(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
) -> PathBuf {
    last_descendant_dir_with_memo(path, opts.clone(), cancel, cache, None)
}

fn last_descendant_dir_with_memo(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
) -> PathBuf {
    let mut visited = HashSet::new();
    last_descendant_dir_inner(path, opts.clone(), cancel, cache, memo, 0, &mut visited)
}

fn last_descendant_dir_inner(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    memo: Option<&FolderNavDecisionMemo>,
    depth: u32,
    visited: &mut HashSet<String>,
) -> PathBuf {
    const MAX_DESCEND_DEPTH: u32 = 64;
    if depth >= MAX_DESCEND_DEPTH || !crate::fs_entry::mark_directory_visited(path, visited) {
        return path.to_path_buf();
    }
    let children =
        sorted_subdirs_for_nav(path, opts.clone(), cancel, cache, None, memo).unwrap_or_default();
    match children.iter().rev().find(|(_, candidate)| *candidate) {
        Some((last, _)) => {
            last_descendant_dir_inner(last, opts.clone(), cancel, cache, memo, depth + 1, visited)
        }
        None => path.to_path_buf(),
    }
}

// -----------------------------------------------------------------------
// 再帰的サブフォルダ列挙 (キャッシュ作成用)
// -----------------------------------------------------------------------

/// path 以下のすべてのサブフォルダ（path 自身を含む）を再帰的に収集する。
pub fn walk_dirs_recursive(path: &Path, out: &mut Vec<PathBuf>, cancel: &AtomicBool) {
    walk_dirs_recursive_with_progress(path, out, cancel, &mut |_| {}, &mut |_, _| {}, None);
}

/// `walk_dirs_recursive` の進捗通知付きバージョン。
/// 訪問するディレクトリごとに `on_visit(path)` を呼ぶ。
/// `read_dir` 失敗時は `on_error(path, &err)` を呼ぶ (汎用 DFS なのでこの関数自体は
/// log を出さず、callback を経由して呼び出し側が用途別に判断する。鳥小屋論理を
/// `name_bulk_indexer` 等の利用者に集中させ、他用途 (キャッシュ作成等) には影響させない
/// ため — Codex P2 レビュー指摘)。`on_visit` 同様にスロットリング (rate limit) は
/// 呼び出し側の責務。
///
/// `yield_check` を渡すと、各ディレクトリの entries ループ内で 64 件ごとに
/// `ActivityGate::wait_until_idle` を呼ぶ。大量ファイル (1 フォルダ 10000+ 件) を
/// 持つフォルダの file_type 連続呼び出し中でも、UI 操作 (動画オープン等) で
/// 64 entry 以内に indexer が停止する。
pub fn walk_dirs_recursive_with_progress(
    path: &Path,
    out: &mut Vec<PathBuf>,
    cancel: &AtomicBool,
    on_visit: &mut dyn FnMut(&Path),
    on_error: &mut dyn FnMut(&Path, &std::io::Error),
    yield_check: Option<&crate::activity_gate::ActivityGate>,
) {
    walk_dirs_recursive_with_progress_excluding(
        path,
        out,
        cancel,
        on_visit,
        on_error,
        yield_check,
        &[],
    );
}

/// `walk_dirs_recursive_with_progress` と同じだが、`excluded_roots` 配下には入らない。
pub fn walk_dirs_recursive_with_progress_excluding(
    path: &Path,
    out: &mut Vec<PathBuf>,
    cancel: &AtomicBool,
    on_visit: &mut dyn FnMut(&Path),
    on_error: &mut dyn FnMut(&Path, &std::io::Error),
    yield_check: Option<&crate::activity_gate::ActivityGate>,
    excluded_roots: &[PathBuf],
) {
    let mut visited = HashSet::new();
    walk_dirs_recursive_with_progress_inner(
        path,
        out,
        cancel,
        on_visit,
        on_error,
        yield_check,
        excluded_roots,
        0,
        &mut visited,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_dirs_recursive_with_progress_inner(
    path: &Path,
    out: &mut Vec<PathBuf>,
    cancel: &AtomicBool,
    on_visit: &mut dyn FnMut(&Path),
    on_error: &mut dyn FnMut(&Path, &std::io::Error),
    yield_check: Option<&crate::activity_gate::ActivityGate>,
    excluded_roots: &[PathBuf],
    depth: u32,
    visited: &mut HashSet<String>,
) {
    const MAX_WALK_DEPTH: u32 = 64;
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    if depth > MAX_WALK_DEPTH || !crate::fs_entry::mark_directory_visited(path, visited) {
        return;
    }
    if crate::books::path_is_under_any(path, excluded_roots) {
        return;
    }
    if !path.is_dir() {
        return;
    }
    on_visit(path);
    // on_visit 内で ActivityGate 等の待機が入るケースがある。待機中に cancel が
    // 立った場合、ここで弾かないと「停止要求後にもう 1 フォルダ分だけ read_dir
    // が走る」挙動になる (Codex P3)。
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    out.push(path.to_path_buf());
    match std::fs::read_dir(path) {
        Ok(entries) => {
            const YIELD_EVERY_N: usize = 64;
            let mut processed: usize = 0;
            for entry in entries.flatten() {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if processed > 0
                    && processed % YIELD_EVERY_N == 0
                    && let Some(gate) = yield_check
                {
                    gate.wait_until_idle(cancel);
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                }
                processed += 1;
                if crate::fs_entry::is_internal_app_entry_name(&entry.file_name()) {
                    continue;
                }
                // file_type() で GetFileAttributes syscall を避ける (scan_directory と同様)
                let is_dir = entry
                    .file_type()
                    .map(|ft| crate::fs_entry::classify_dir_entry(&entry, &ft).is_directory())
                    .unwrap_or(false);
                if is_dir {
                    let child = entry.path();
                    if crate::books::path_is_under_any(&child, excluded_roots) {
                        continue;
                    }
                    walk_dirs_recursive_with_progress_inner(
                        &child,
                        out,
                        cancel,
                        on_visit,
                        on_error,
                        yield_check,
                        excluded_roots,
                        depth + 1,
                        visited,
                    );
                }
            }
        }
        Err(e) => on_error(path, &e),
    }
}

// -----------------------------------------------------------------------
// 共通ユーティリティ
// -----------------------------------------------------------------------

/// path 配下の "子フォルダ + 開けるコンテナファイル" をソート済みで返す。
/// ZIP/PDF と変換アーカイブもナビゲーション対象として扱う。
///
/// Phase 4 (spec §8): 旧版は内部で `Settings::load()` を呼んでいたが、boot race を
/// 撲滅するため `FolderTreeOptions` を呼び出し側から受け取る形に変更
/// (= ナビ中の並列 Settings::load() を 0 件に)。
pub fn sorted_subdirs(path: &Path, opts: FolderTreeOptions) -> Vec<PathBuf> {
    sorted_subdirs_for_nav(path, opts.clone(), None, None, None, None)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(path, candidate)| candidate.then_some(path))
        .collect()
}

fn sorted_subdirs_for_nav(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    anchor: Option<&Path>,
    memo: Option<&FolderNavDecisionMemo>,
) -> Option<Vec<(PathBuf, bool)>> {
    sorted_subdirs_for_nav_observed(path, opts.clone(), cancel, cache, anchor, memo, &mut |_| {})
}

#[cfg(test)]
thread_local! {
    static BREADCRUMB_LISTING_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn breadcrumb_listing_call_count_for_test() -> usize {
    BREADCRUMB_LISTING_CALLS.with(std::cell::Cell::get)
}

/// Visible Ctrl-navigation candidates, with cached entry classification for menus.
/// Must run on a worker: candidate inspection can read archive headers.
/// Cancellation discards partial results and returns `Interrupted`.
pub(crate) fn sorted_nav_candidates_listing(
    path: &Path,
    opts: FolderTreeOptions,
    show_hidden_files: bool,
    cancel: Option<&AtomicBool>,
) -> std::io::Result<Vec<(PathBuf, bool)>> {
    #[cfg(test)]
    BREADCRUMB_LISTING_CALLS.with(|calls| calls.set(calls.get() + 1));
    sorted_nav_candidates_listing_observed(path, opts, show_hidden_files, cancel, &mut |_| {})
}

fn sorted_nav_candidates_listing_observed(
    path: &Path,
    mut opts: FolderTreeOptions,
    show_hidden_files: bool,
    cancel: Option<&AtomicBool>,
    after_file_inspection: &mut dyn FnMut(&Path),
) -> std::io::Result<Vec<(PathBuf, bool)>> {
    opts.show_hidden_files = show_hidden_files;
    let entries =
        scan_sorted_nav_candidates(path, opts, cancel, None, None, None, after_file_inspection)?
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "breadcrumb listing cancelled",
                )
            })?;
    Ok(entries
        .into_iter()
        .filter(|entry| entry.candidate && entry.visible)
        .map(|entry| (entry.path, entry.is_directory))
        .collect())
}

struct FolderNavCandidate {
    path: PathBuf,
    candidate: bool,
    is_directory: bool,
    visible: bool,
}

fn sorted_subdirs_for_nav_observed(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    anchor: Option<&Path>,
    memo: Option<&FolderNavDecisionMemo>,
    after_file_inspection: &mut dyn FnMut(&Path),
) -> Option<Vec<(PathBuf, bool)>> {
    // Ctrl navigation historically treats unreadable directories as empty.
    // Breadcrumb menus retain the I/O error so they can explain the failure.
    scan_sorted_nav_candidates(
        path,
        opts,
        cancel,
        cache,
        anchor,
        memo,
        after_file_inspection,
    )
    .unwrap_or_else(|_| (!cancelled(cancel)).then(Vec::new))
    .map(|entries| {
        entries
            .into_iter()
            .map(|entry| (entry.path, entry.candidate))
            .collect()
    })
}

fn scan_sorted_nav_candidates(
    path: &Path,
    opts: FolderTreeOptions,
    cancel: Option<&AtomicBool>,
    cache: Option<&crate::archive_cache::ArchiveCacheDb>,
    anchor: Option<&Path>,
    memo: Option<&FolderNavDecisionMemo>,
    after_file_inspection: &mut dyn FnMut(&Path),
) -> std::io::Result<Option<Vec<FolderNavCandidate>>> {
    if cancelled(cancel) {
        return Ok(None);
    }

    let sort_order = opts.sort_order;

    // Retain the cached directory kind alongside path and sort timestamp.
    let mut dirs: Vec<(PathBuf, i64, bool)> = Vec::new();
    let mut real_folder_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut container_candidates: Vec<(PathBuf, i64)> = Vec::new();
    // Listing visibility determines who can suppress another entry. It does not
    // restrict the historical Ctrl-navigation landing set (including OS-hidden rows).
    let mut listing_candidates: HashSet<PathBuf> = HashSet::new();
    let mut found_anchor: Option<(PathBuf, i64, bool)> = None;

    {
        let entries = std::fs::read_dir(path)?;
        for e in entries.flatten() {
            if cancelled(cancel) {
                return Ok(None);
            }
            if crate::fs_entry::is_internal_app_entry_name(&e.file_name()) {
                continue;
            }
            if crate::fs_entry::is_book_delete_staging_for_scan(
                opts.books_root.as_deref(),
                &e.path(),
            ) {
                continue;
            }
            // Windows: `DirEntry::file_type()` は FindFirstFile のキャッシュ読み
            // (追加 syscall なし)。`Path::is_dir()` / `is_file()` は都度
            // `GetFileAttributes` を呼ぶので、数百ファイルのフォルダで
            // 数百 ms のブロック源になる。DFS は毎ステップ sorted_subdirs を
            // 呼ぶため影響が大きい。必ず file_type 経由で判定する。
            let ft = match e.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            let p = e.path();
            // mtime は DateAsc/Desc のソートでだけ意味を持つので、それ以外なら
            // 0 でも構わない。`metadata()` が追加 syscall になるので、必要なときだけ取る。
            let mtime: i64 = if sort_order.uses_mtime() {
                e.metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0)
            } else {
                0
            };
            let kind = crate::fs_entry::classify_dir_entry(&e, &ft);
            if anchor.is_some_and(|anchor| path_eq(&p, anchor))
                && (kind.is_directory() || kind.is_file())
            {
                found_anchor = Some((p.clone(), mtime, kind.is_directory()));
            }
            if kind.is_directory() {
                if !crate::fs_entry::should_hide_fs_entry(&e, opts.show_hidden_files) {
                    listing_candidates.insert(p.clone());
                }
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    real_folder_names.insert(name.to_lowercase());
                }
                dirs.push((p, mtime, true));
            } else if kind.is_file() {
                let candidate = is_folder_nav_file_candidate(&p, opts.clone(), cancel, cache, memo);
                after_file_inspection(&p);
                if cancelled(cancel) {
                    return Ok(None);
                }
                if candidate {
                    if !crate::fs_entry::should_hide_fs_entry(&e, opts.show_hidden_files) {
                        listing_candidates.insert(p.clone());
                    }
                    container_candidates.push((p, mtime));
                }
            }
        }
    }

    let native_zip_stems: std::collections::HashSet<String> = container_candidates
        .iter()
        .filter(|(path, _)| listing_candidates.contains(path))
        .filter_map(|(path, _)| {
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            is_zip_extension(&ext).then(|| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("")
                    .to_lowercase()
            })
        })
        .collect();

    let pdf_stems: std::collections::HashSet<String> = container_candidates
        .iter()
        .filter(|(path, _)| listing_candidates.contains(path))
        .filter(|(path, _)| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        })
        .map(|(path, _)| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("")
                .to_lowercase()
        })
        .collect();

    // Existing book-vs-book precedence, followed by the shared folder/book policy.
    for (zp, mtime) in container_candidates {
        if listing_candidates.contains(&zp)
            && opts.skip_archive_if_zip_exists
            && is_convertible_archive_path(&zp)
            && native_zip_stems.contains(
                &zp.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("")
                    .to_lowercase(),
            )
        {
            continue;
        }
        if listing_candidates.contains(&zp)
            && opts.skip_epub_if_pdf_exists
            && zp
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
            && pdf_stems.contains(
                &zp.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("")
                    .to_lowercase(),
            )
        {
            continue;
        }
        dirs.push((zp, mtime, false));
    }

    let mask = crate::same_name_folder_book::keep_mask(
        opts.same_name_folder_book,
        dirs.iter()
            .filter(|(path, _, _)| listing_candidates.contains(path))
            .map(|(path, _, _)| {
                (
                    path.as_path(),
                    real_folder_names.contains(
                        &path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_lowercase(),
                    ),
                )
            }),
    );
    let mut mask = mask.into_iter();
    dirs.retain(|(path, _, _)| !listing_candidates.contains(path) || mask.next().unwrap());

    // Locate the physical current entry in the same sort order even if policy, same-name
    // suppression, or a failed archive inspection makes it ineligible as a destination.
    // Never invent an anchor that read_dir did not see.
    let anchor_is_candidate = found_anchor.as_ref().is_some_and(|(anchor_path, _, _)| {
        dirs.iter().any(|(path, _, _)| path_eq(path, anchor_path))
    });
    if let Some((anchor_path, mtime, is_directory)) = found_anchor.as_ref()
        && !dirs.iter().any(|(path, _, _)| path_eq(path, &anchor_path))
    {
        dirs.push((anchor_path.clone(), *mtime, *is_directory));
    }

    // 左paneと同じツリー専用比較規則を使う。名前キーは候補ごとに 1 回だけ作る。
    let mut keyed_dirs: Vec<_> = dirs
        .into_iter()
        .map(|(path, mtime, is_directory)| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let key = sort_order.name_key(name);
            (path, mtime, key, is_directory)
        })
        .collect();
    keyed_dirs.sort_by(|(_, a_mt, ak, _), (_, b_mt, bk, _)| {
        sort_order.compare_name_keys(ak, *a_mt, bk, *b_mt)
    });
    let sorted = keyed_dirs
        .into_iter()
        .map(|(path, _, _, is_directory)| {
            let candidate = !anchor.is_some_and(|a| path_eq(a, &path)) || anchor_is_candidate;
            let visible = listing_candidates.contains(&path);
            FolderNavCandidate {
                path,
                candidate,
                is_directory,
                visible,
            }
        })
        .collect();
    Ok((!cancelled(cancel)).then_some(sorted))
}

// Physical path identity keeps the drive and ignores case/separator spelling.
pub use crate::path_key::eq_keep_drive as path_eq;

/// `resolve_openable_path_detailed` が返した「開けるパス」の実体種別。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenablePathKind {
    Directory,
    File,
}

/// 与えられたパスを「開けるパス」に解決した結果。
///
/// `requested_is_file` は、通常画像ファイルを起動引数で受け取ったときに
/// 親フォルダを開いてそのファイルを選択するために使う。UI スレッドで
/// `Path::is_file` を再実行しないよう、解決時点の判定をここに載せる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenablePathResolution {
    pub path: PathBuf,
    pub kind: OpenablePathKind,
    pub requested_is_file: bool,
}

/// 与えられたパスを「開けるパス」に解決する。
///
/// - 通常のディレクトリならそのまま返す
/// - `.zip` / `.cbz` / `.pdf` ファイル (ファイルとして存在) ならそのまま返す
/// - RAR/CBR / 7z/CB7 / LZH/LHA など変換対応アーカイブ (ファイルとして存在) もそのまま返す
///   (実際の変換 / キャッシュ参照は呼び出し側 `load_folder_or_convert_archive` が行う)
/// - 存在しない/開けない場合は親ディレクトリを再帰的に遡り、最初に見つかった
///   有効なディレクトリを返す
/// - どこにも辿り着けない場合 (ドライブ自体が存在しない等) は `None`
///
/// 起動時の last_folder 復元やアドレスバー入力で、削除済み・移動済み・取り外された
/// ドライブのパスでもクラッシュせず最も近い場所を表示するために使う。
pub fn resolve_openable_path(path: &Path) -> Option<std::path::PathBuf> {
    resolve_openable_path_detailed(path).map(|r| r.path)
}

// Navigation probes share one observable boundary. The counter is caller-local,
// so a worker doing real I/O never hides a UI-thread probe in a process total.
#[cfg(test)]
thread_local! {
    static NAVIGATION_PATH_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn navigation_path_probe_count_for_test() -> usize {
    NAVIGATION_PATH_PROBES.with(std::cell::Cell::get)
}

pub(crate) fn navigation_path_is_file(path: &Path) -> bool {
    #[cfg(test)]
    NAVIGATION_PATH_PROBES.with(|count| count.set(count.get() + 1));
    path.is_file()
}

pub(crate) fn navigation_path_is_dir(path: &Path) -> bool {
    #[cfg(test)]
    NAVIGATION_PATH_PROBES.with(|count| count.set(count.get() + 1));
    path.is_dir()
}

/// `resolve_openable_path` の詳細版。返却 path の種別と、元リクエストが
/// ファイルだったかを同じ filesystem stat の流れで返す。
pub fn resolve_openable_path_detailed(path: &Path) -> Option<OpenablePathResolution> {
    let accepted_path = crate::path_key::normalize_input_path(path);
    let path = accepted_path.as_path();
    // そのまま開けるか
    if navigation_path_is_dir(path) {
        return Some(OpenablePathResolution {
            path: path.to_path_buf(),
            kind: OpenablePathKind::Directory,
            requested_is_file: false,
        });
    }
    let requested_is_file = navigation_path_is_file(path);
    if requested_is_file && (is_virtual_folder(path) || is_convertible_archive_path(path)) {
        return Some(OpenablePathResolution {
            path: path.to_path_buf(),
            kind: OpenablePathKind::File,
            requested_is_file,
        });
    }

    // 親を再帰的に遡る
    let mut current = path.parent();
    while let Some(p) = current {
        if p.as_os_str().is_empty() {
            return None;
        }
        if navigation_path_is_dir(p) {
            return Some(OpenablePathResolution {
                path: p.to_path_buf(),
                kind: OpenablePathKind::Directory,
                requested_is_file,
            });
        }
        current = p.parent();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_eq_ignores_separator_spelling_but_keeps_path_identity() {
        assert!(path_eq(
            Path::new(r"g:/Home/comfyui\genshin_random"),
            Path::new(r"G:\home\comfyui\genshin_random")
        ));
        assert!(path_eq(
            Path::new("//Server/Share/book.zip"),
            Path::new(r"\\server\share\book.zip")
        ));
        for other in [
            r"H:\home\comfyui\genshin_random",
            r"G:\home\comfyui\genshin_random_extra",
            r"G:\home\comfyui\..\genshin_random",
        ] {
            assert!(!path_eq(
                Path::new("g:/home/comfyui/genshin_random"),
                Path::new(other)
            ));
        }
        assert!(!path_eq(Path::new(r"\\?\G:\home"), Path::new(r"G:\home")));
    }

    // Deliberately bypass input normalization: navigation must also handle old
    // saved paths and read_dir's different separator spelling at every ancestor.
    #[cfg(windows)]
    fn mixed_input_spelling(path: &Path) -> PathBuf {
        let raw = path.to_str().unwrap();
        assert!(raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':');
        let (parent, name) = raw.rsplit_once('\\').unwrap();
        PathBuf::from(format!(
            "{}\\{name}",
            parent.replace('\\', "/").to_lowercase()
        ))
    }

    #[cfg(windows)]
    #[test]
    fn mixed_path_dfs_reaches_ancestor_sibling_and_returns_backwards() {
        let (_temp, nodes) = build_seven_node_tree();
        let [root, a, _a1, a2, b, _c, _c1] = &nodes;
        let next =
            next_folder_dfs(&mixed_input_spelling(a2), FolderTreeOptions::default()).unwrap();
        assert!(path_eq(&next, b));
        let previous =
            prev_folder_dfs(&mixed_input_spelling(b), FolderTreeOptions::default()).unwrap();
        assert!(path_eq(&previous, a2));
        // Backward preorder first visits the parent, then its previous sibling.
        assert!(path_eq(
            &prev_folder_dfs(&mixed_input_spelling(a), FolderTreeOptions::default()).unwrap(),
            root
        ));
    }

    #[cfg(windows)]
    #[test]
    fn mixed_path_sibling_navigation_stays_at_same_level() {
        let (_temp, nodes) = build_seven_node_tree();
        let [_root, a, _a1, a2, b, c, _c1] = &nodes;
        assert!(path_eq(
            &next_sibling_folder(&mixed_input_spelling(a), FolderTreeOptions::default()).unwrap(),
            b
        ));
        assert!(path_eq(
            &prev_sibling_folder(&mixed_input_spelling(c), FolderTreeOptions::default()).unwrap(),
            b
        ));
        assert!(path_eq(
            &prev_sibling_folder(&mixed_input_spelling(b), FolderTreeOptions::default()).unwrap(),
            a
        ));
        assert!(
            next_sibling_folder(&mixed_input_spelling(a2), FolderTreeOptions::default()).is_none()
        );
        assert!(
            prev_sibling_folder(&mixed_input_spelling(a), FolderTreeOptions::default()).is_none()
        );
    }

    #[cfg(windows)]
    #[test]
    fn mixed_path_navigation_keeps_zip_pdf_in_the_tree() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let leaf = root.join("a").join("last");
        let zip = root.join("b.zip");
        let pdf = root.join("c.pdf");
        let folder = root.join("d");
        std::fs::create_dir_all(&leaf).unwrap();
        std::fs::create_dir(&folder).unwrap();
        // Navigation lists container files, without decoding their contents.
        std::fs::write(&zip, b"").unwrap();
        std::fs::write(&pdf, b"").unwrap();
        let opts = FolderTreeOptions::default();
        for (from, to) in [(&leaf, &zip), (&zip, &pdf), (&pdf, &folder)] {
            assert!(path_eq(
                &next_folder_dfs(&mixed_input_spelling(from), opts.clone()).unwrap(),
                to
            ));
            assert!(path_eq(
                &prev_folder_dfs(&mixed_input_spelling(to), opts.clone()).unwrap(),
                from
            ));
        }
        assert!(path_eq(
            &next_sibling_folder(&mixed_input_spelling(&zip), opts.clone()).unwrap(),
            &pdf
        ));
        assert!(path_eq(
            &prev_sibling_folder(&mixed_input_spelling(&pdf), opts).unwrap(),
            &zip
        ));
        let resolved = resolve_openable_path(&mixed_input_spelling(&leaf)).unwrap();
        assert_eq!(
            resolved.as_os_str(),
            crate::path_key::normalize_input_path(&mixed_input_spelling(&leaf)).as_os_str()
        );
    }

    fn labels(paths: Vec<PathBuf>) -> Vec<String> {
        paths
            .into_iter()
            .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
            .collect()
    }

    #[test]
    fn folder_tree_sort_order_covers_all_six_modes_and_date_ties() {
        use crate::settings::FolderTreeSortOrder as Order;

        let sort = |order: Order, entries: &[(&str, i64)]| {
            let mut keyed = entries
                .iter()
                .map(|(name, mtime)| (name.to_string(), *mtime, order.name_key(name)))
                .collect::<Vec<_>>();
            keyed.sort_by(|(_, a_time, a), (_, b_time, b)| {
                order.compare_name_keys(a, *a_time, b, *b_time)
            });
            keyed
                .into_iter()
                .map(|(name, _, _)| name)
                .collect::<Vec<_>>()
        };

        let alphabetic = [("beta", 0), ("alpha", 0)];
        assert_eq!(sort(Order::NameAsc, &alphabetic), ["alpha", "beta"]);
        assert_eq!(sort(Order::NameDesc, &alphabetic), ["beta", "alpha"]);

        let numbered = [("chapter10", 0), ("chapter2", 0), ("chapter1", 0)];
        assert_eq!(
            sort(Order::NumericAsc, &numbered),
            ["chapter1", "chapter2", "chapter10"]
        );
        assert_eq!(
            sort(Order::NumericDesc, &numbered),
            ["chapter10", "chapter2", "chapter1"]
        );

        let dated = [("beta", 20), ("alpha", 20), ("old", 10)];
        assert_eq!(sort(Order::DateAsc, &dated), ["old", "alpha", "beta"]);
        assert_eq!(sort(Order::DateDesc, &dated), ["alpha", "beta", "old"]);
        assert_eq!(Order::ALL.len(), 6);
    }

    #[test]
    fn folder_tree_options_ignore_list_sort_and_use_the_independent_tree_setting() {
        let mut settings = crate::settings::Settings::default();
        settings.sort_order = crate::settings::SortOrder::DateDesc;
        settings.folder_tree_sort_order = crate::settings::FolderTreeSortOrder::NumericDesc;
        settings.show_hidden_files = true;

        let options = FolderTreeOptions::from_settings(&settings);

        assert_eq!(
            options.sort_order,
            crate::settings::FolderTreeSortOrder::NumericDesc
        );
        assert!(options.show_hidden_files);
    }

    #[test]
    fn tree_sort_drives_dfs_and_sibling_navigation_in_the_same_order() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        for name in ["chapter1", "chapter2", "chapter10"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        let options = FolderTreeOptions {
            sort_order: crate::settings::FolderTreeSortOrder::NumericDesc,
            ..FolderTreeOptions::default()
        };

        assert_eq!(
            labels(sorted_subdirs(&root, options.clone())),
            ["chapter10", "chapter2", "chapter1"]
        );
        let first = next_folder_dfs(&root, options.clone()).expect("first DFS child");
        assert_eq!(first.file_name().unwrap(), "chapter10");
        let second = next_sibling_folder(&first, options.clone()).expect("second sibling");
        assert_eq!(second.file_name().unwrap(), "chapter2");
        let previous = prev_sibling_folder(&second, options.clone()).expect("previous sibling");
        assert!(path_eq(&previous, &first));
    }

    #[test]
    fn sorted_subdirs_excludes_portable_metadata_bundle() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(temp.path().join("visible")).unwrap();
        std::fs::create_dir(
            temp.path()
                .join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME),
        )
        .unwrap();
        let names = sorted_subdirs(temp.path(), FolderTreeOptions::default())
            .into_iter()
            .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["visible"]);
    }

    #[test]
    fn path_eq_same() {
        assert!(path_eq(Path::new("C:/foo/bar"), Path::new("C:/foo/bar")));
    }

    #[test]
    fn path_eq_case_insensitive() {
        // Windows 想定: 大文字小文字を無視する
        assert!(path_eq(Path::new("C:/Foo/Bar"), Path::new("c:/foo/bar")));
        assert!(path_eq(Path::new("D:/IMG.JPG"), Path::new("d:/img.jpg")));
    }

    #[test]
    fn path_eq_different() {
        assert!(!path_eq(Path::new("C:/foo"), Path::new("C:/bar")));
        assert!(!path_eq(Path::new("C:/foo/a"), Path::new("C:/foo/b")));
    }

    #[test]
    fn supported_extensions_contains_common_formats() {
        for ext in ["jpg", "jpeg", "png", "webp", "bmp", "gif"] {
            assert!(SUPPORTED_EXTENSIONS.contains(&ext), "missing: {}", ext);
        }
    }

    #[test]
    fn zip_extension_includes_cbz() {
        // CBZ は実体が ZIP なのでネイティブ ZIP として扱う (入力は小文字化済み拡張子)。
        assert!(is_zip_extension("zip"));
        assert!(is_zip_extension("cbz"));
        assert!(!is_zip_extension("pdf"));
        assert!(!is_zip_extension("rar"));
        assert!(!is_zip_extension("cbr"));
        assert!(!is_zip_extension("7z"));
        assert!(!is_zip_extension("cb7"));
    }

    #[test]
    fn virtual_folder_recognizes_cbz_and_zip_and_pdf() {
        assert!(is_virtual_folder(Path::new(r"C:\books\a.cbz")));
        assert!(is_virtual_folder(Path::new(r"C:\books\a.CBZ"))); // 大文字も
        assert!(is_virtual_folder(Path::new(r"C:\books\a.zip")));
        assert!(is_virtual_folder(Path::new(r"C:\books\a.pdf")));
        // RAR/7z 系は変換対象であって仮想フォルダ (ネイティブ閲覧) ではない。
        assert!(!is_virtual_folder(Path::new(r"C:\books\a.cbr")));
        assert!(!is_virtual_folder(Path::new(r"C:\books\a.cb7")));
        assert!(!is_virtual_folder(Path::new(r"C:\books\a.jpg")));
    }

    #[test]
    fn opened_container_predicate_covers_direct_read_rar_without_reclassifying_scans() {
        for path in [r"C:\books\a.rar", r"C:\books\a.CBR"] {
            assert!(is_open_as_container(Path::new(path)));
            assert!(!is_virtual_folder(Path::new(path)));
        }
        assert!(is_open_as_container(Path::new(r"C:\books\a.zip")));
        assert!(is_open_as_container(Path::new(r"C:\books\a.pdf")));
        assert!(!is_open_as_container(Path::new(r"C:\books\a.7z")));
        assert!(!is_open_as_container(Path::new(r"C:\books\a.jpg")));
    }

    #[test]
    fn convertible_archive_path_detection() {
        for ext in ["rar", "cbr", "7z", "cb7", "lzh", "lha", "RAR", "CBR"] {
            assert!(
                is_convertible_archive_path(&PathBuf::from(format!(r"C:\books\a.{ext}"))),
                "{ext} should be a convertible archive"
            );
        }
        // ネイティブ ZIP/PDF は変換対象ではない (is_virtual_folder の領分)。
        for ext in ["zip", "cbz", "pdf", "jpg"] {
            assert!(
                !is_convertible_archive_path(&PathBuf::from(format!(r"C:\books\a.{ext}"))),
                "{ext} should not be a convertible archive"
            );
        }
    }

    #[test]
    fn resolve_openable_path_keeps_convertible_archive() {
        // 変換アーカイブ (CBR) は親フォルダに丸めず、そのパス自身を返す。
        // (旧実装は is_virtual_folder=false で親フォルダへ落ちていた → 起動時に元の本を
        //  開き直せなかった回帰の防止)
        let tmp = tempfile::TempDir::new().unwrap();
        let cbr = tmp.path().join("book.cbr");
        std::fs::write(&cbr, b"rar").unwrap();
        assert_eq!(resolve_openable_path(&cbr).as_deref(), Some(cbr.as_path()));

        let detailed = resolve_openable_path_detailed(&cbr).unwrap();
        assert_eq!(detailed.path, cbr);
        assert_eq!(detailed.kind, OpenablePathKind::File);
        assert!(detailed.requested_is_file);
    }

    #[test]
    fn resolve_openable_path_detailed_marks_requested_file_parent_fallback() {
        let tmp = tempfile::TempDir::new().unwrap();
        let image = tmp.path().join("page.jpg");
        std::fs::write(&image, b"jpg").unwrap();

        let detailed = resolve_openable_path_detailed(&image).unwrap();

        assert_eq!(detailed.path, tmp.path());
        assert_eq!(detailed.kind, OpenablePathKind::Directory);
        assert!(detailed.requested_is_file);
    }

    #[test]
    fn epub_file_is_resolved_as_openable_without_parent_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let epub = temp.path().join("book.EPUB");
        std::fs::write(&epub, b"epub").unwrap();
        let resolved = resolve_openable_path_detailed(&epub).unwrap();
        assert_eq!(resolved.path, epub);
        assert_eq!(resolved.kind, OpenablePathKind::File);
    }

    #[test]
    fn bug766_folder_should_stop_convertible_archive_true() {
        let tmp = tempfile::TempDir::new().unwrap();
        let rar = tmp.path().join("book.rar");
        std::fs::write(&rar, b"rar").unwrap();

        assert!(folder_should_stop(&rar, None));
        assert!(folder_has_still_image(&rar, None));
    }

    #[test]
    fn bug766_sorted_subdirs_includes_convertible_archives() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        std::fs::create_dir(root.join("folder")).unwrap();
        for name in ["a.zip", "b.pdf", "c.rar", "d.7z", "e.lzh"] {
            std::fs::write(root.join(name), b"").unwrap();
        }

        let names: Vec<_> = sorted_subdirs(root, FolderTreeOptions::default())
            .into_iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();

        for expected in ["a.zip", "b.pdf", "c.rar", "d.7z", "e.lzh", "folder"] {
            assert!(
                names.iter().any(|n| n == expected),
                "missing {expected}: {names:?}"
            );
        }
    }

    #[test]
    fn sorted_subdirs_uses_rar_header_truth_for_volume_filtering() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression");
        let standalone = sorted_subdirs(&fixture, FolderTreeOptions::default());
        let standalone_names: Vec<_> = standalone
            .iter()
            .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
            .collect();
        for name in [
            "○×△□ Vol.1.rar",
            "○×△□ Vol.2.rar",
            "○×△□ Vol.2a.rar",
            "○×△□ Vol.10.rar",
            "○×△□ Vol.10a.rar",
            "○×△□ Vol.123.rar",
            "○×△□ Vol.１.rar",
        ] {
            assert!(standalone_names.contains(&name), "missing {name}");
        }

        let split = fixture.join("real-split-control");
        let split_names: Vec<_> = sorted_subdirs(&split, FolderTreeOptions::default())
            .into_iter()
            .filter_map(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
            })
            .collect();
        assert!(split_names.contains(&"real-split-control.part1.rar".to_string()));
        assert!(!split_names.contains(&"real-split-control.part2.rar".to_string()));
    }

    #[test]
    fn rar_nav_part2_named_standalone_remains_eligible() {
        let temp = tempfile::TempDir::new().unwrap();
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/multiwindow-rar-nav/01-direct.rar");
        for (index, extension) in ["rar", "RAR", "cbr", "CBR"].into_iter().enumerate() {
            let source = temp
                .path()
                .join(format!("standalone-{index}.part2.{extension}"));
            std::fs::copy(&fixture, &source).unwrap();
            assert!(sorted_subdirs(temp.path(), FolderTreeOptions::default()).contains(&source));
            let opts = FolderTreeOptions {
                archive_policy: NavigationArchivePolicy::DetachedReadable,
                ..FolderTreeOptions::default()
            };
            let landing = resolve_folder_nav_landing(&source, opts, None, None).unwrap();
            assert_eq!(landing.kind, FolderNavLandingKind::DirectRar);
            assert_eq!(landing.backing_path, source);
        }
    }

    #[test]
    fn rar_nav_renamed_split_volumes_resolve_first_part_from_header() {
        let temp = tempfile::TempDir::new().unwrap();
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression/real-split-control");
        for (index, extension) in ["RAR", "cbr", "CBR"].into_iter().enumerate() {
            let first = temp.path().join(format!("{index}.part1.{extension}"));
            let later = temp.path().join(format!("{index}.part2.{extension}"));
            std::fs::copy(fixtures.join("real-split-control.part1.rar"), &first).unwrap();
            std::fs::copy(fixtures.join("real-split-control.part2.rar"), &later).unwrap();
            let (resolved, kind) = crate::rar_loader::resolved_volume_path(&later).unwrap();
            assert_eq!(kind, crate::rar_loader::RarVolumeKind::Subsequent);
            assert_eq!(
                resolved, first,
                "{extension}: a proven later volume needs its true part1"
            );
            let (resolved, kind) = crate::rar_loader::resolved_volume_path(&first).unwrap();
            assert_eq!(kind, crate::rar_loader::RarVolumeKind::First);
            assert_eq!(resolved, first);
        }
    }

    #[test]
    fn rar_nav_renamed_split_volumes_skip_valid_legacy_later_cache() {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let db = crate::archive_cache::ArchiveCacheDb::open().unwrap();
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression/real-split-control");
        let valid_zip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/multiwindow-rar-nav/06-control.zip");
        let cache_zip = guard.path().join("legacy-cache.zip");
        std::fs::copy(&valid_zip, &cache_zip).unwrap();
        assert!(crate::zip_loader::first_image_entry(&cache_zip, None).is_some());
        for (index, extension) in ["RAR", "cbr", "CBR"].into_iter().enumerate() {
            let root = guard.path().join(index.to_string());
            std::fs::create_dir(&root).unwrap();
            let first = root.join(format!("02-book.part1.{extension}"));
            let later = root.join(format!("02-book.part2.{extension}"));
            let before = root.join("01-before.zip");
            let after = root.join("03-after.zip");
            std::fs::copy(&valid_zip, &before).unwrap();
            std::fs::copy(&valid_zip, &after).unwrap();
            std::fs::copy(fixtures.join("real-split-control.part1.rar"), &first).unwrap();
            std::fs::copy(fixtures.join("real-split-control.part2.rar"), &later).unwrap();
            for source in [&first, &later] {
                let metadata = std::fs::metadata(source).unwrap();
                db.record(
                    source,
                    crate::ui_helpers::mtime_secs(&metadata),
                    metadata.len() as i64,
                    crate::archive_converter::ArchiveFormat::Rar,
                    &cache_zip,
                    std::fs::metadata(&cache_zip).unwrap().len() as i64,
                    1,
                    false,
                )
                .unwrap();
                assert_eq!(
                    db.peek(
                        source,
                        crate::ui_helpers::mtime_secs(&metadata),
                        metadata.len() as i64,
                    ),
                    Some(cache_zip.clone()),
                    "the later-volume cache is valid before the navigation gate",
                );
            }
            for archive_policy in [
                NavigationArchivePolicy::AllSupported,
                NavigationArchivePolicy::DetachedReadable,
            ] {
                let opts = FolderTreeOptions {
                    archive_policy,
                    ..FolderTreeOptions::default()
                };
                let memo = FolderNavDecisionMemo::default();
                assert!(
                    memo.resolve(&later, opts.clone(), None, Some(&db))
                        .is_none(),
                    "{extension}/{archive_policy:?}: a valid cache cannot admit a later volume",
                );
                assert!(
                    memo.resolve(&first, opts.clone(), None, Some(&db))
                        .is_some()
                );
                assert_eq!(
                    next_folder_dfs_with_memo(&first, opts.clone(), None, Some(&db), Some(&memo)),
                    Some(after.clone()),
                    "{extension}/{archive_policy:?}: forward DFS must skip part2",
                );
                assert_eq!(
                    prev_folder_dfs_with_memo(&after, opts, None, Some(&db), Some(&memo)),
                    Some(first.clone()),
                    "{extension}/{archive_policy:?}: backward DFS must skip part2",
                );
            }
        }
    }

    #[test]
    fn sorted_subdirs_can_ignore_convertible_archives() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        std::fs::create_dir(root.join("folder")).unwrap();
        for name in ["a.zip", "b.pdf", "c.rar", "d.7z", "e.lzh"] {
            std::fs::write(root.join(name), b"").unwrap();
        }
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::IgnoreConvertible,
            ..FolderTreeOptions::default()
        };

        let names: Vec<_> = sorted_subdirs(root, opts.clone())
            .into_iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();

        for expected in ["a.zip", "b.pdf", "folder"] {
            assert!(
                names.iter().any(|n| n == expected),
                "missing {expected}: {names:?}"
            );
        }
        for ignored in ["c.rar", "d.7z", "e.lzh"] {
            assert!(
                !names.iter().any(|n| n == ignored),
                "unexpected {ignored}: {names:?}"
            );
        }
    }

    #[test]
    fn rar_nav_excluded_current_still_has_forward_and_backward_tree_positions() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let fixtures =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/archives/multiwindow-rar-nav");
        for name in [
            "01-direct.rar",
            "02-solid.rar",
            "06-control.zip",
            "08-direct.cbr",
        ] {
            std::fs::copy(fixtures.join(name), root.join(name)).unwrap();
        }
        std::fs::create_dir(root.join("10-images")).unwrap();
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::DetachedReadable,
            ..FolderTreeOptions::default()
        };

        assert_eq!(
            next_folder_dfs(&root.join("01-direct.rar"), opts.clone()),
            Some(root.join("06-control.zip")),
            "forward DFS must locate a current RAR even when conversion candidates are excluded"
        );
        assert_eq!(
            prev_folder_dfs(&root.join("08-direct.cbr"), opts.clone()),
            Some(root.join("06-control.zip")),
            "backward DFS must locate a current CBR even when conversion candidates are excluded"
        );
    }

    #[test]
    fn rar_nav_direct_read_archives_are_detached_landing_candidates() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let fixtures =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/archives/multiwindow-rar-nav");
        for name in [
            "01-direct.rar",
            "02-solid.rar",
            "06-control.zip",
            "08-direct.cbr",
        ] {
            std::fs::copy(fixtures.join(name), root.join(name)).unwrap();
        }
        std::fs::create_dir(root.join("10-images")).unwrap();
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::DetachedReadable,
            ..FolderTreeOptions::default()
        };

        assert_eq!(
            next_folder_dfs(&root.join("06-control.zip"), opts.clone()),
            Some(root.join("08-direct.cbr")),
            "a direct-read CBR must be reachable from ZIP"
        );
        assert_eq!(
            prev_folder_dfs(&root.join("10-images"), opts.clone()),
            Some(root.join("08-direct.cbr")),
            "a direct-read CBR must be reachable from an image folder"
        );
    }

    #[test]
    fn rar_nav_full_feature_tree_control_includes_convertible_archive() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let fixtures =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/archives/multiwindow-rar-nav");
        for name in ["01-direct.rar", "02-solid.rar", "06-control.zip"] {
            std::fs::copy(fixtures.join(name), root.join(name)).unwrap();
        }

        let opts = FolderTreeOptions::default();
        assert_eq!(
            next_folder_dfs(&root.join("01-direct.rar"), opts.clone()),
            Some(root.join("02-solid.rar")),
        );
        assert_eq!(
            prev_folder_dfs(&root.join("02-solid.rar"), opts.clone()),
            Some(root.join("01-direct.rar")),
        );
    }

    #[test]
    fn rar_nav_sibling_and_ignore_use_excluded_current_as_anchor() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let fixtures =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/archives/multiwindow-rar-nav");
        for name in [
            "01-direct.rar",
            "02-solid.rar",
            "06-control.zip",
            "08-direct.cbr",
        ] {
            std::fs::copy(fixtures.join(name), root.join(name)).unwrap();
        }
        let ignore = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::IgnoreConvertible,
            ..FolderTreeOptions::default()
        };
        assert_eq!(
            next_sibling_folder(&root.join("01-direct.rar"), ignore.clone()),
            Some(root.join("06-control.zip"))
        );
        assert_eq!(
            prev_sibling_folder(&root.join("08-direct.cbr"), ignore.clone()),
            Some(root.join("06-control.zip"))
        );
        assert_eq!(
            next_folder_dfs(&root.join("01-direct.rar"), ignore.clone()),
            Some(root.join("06-control.zip"))
        );
        assert_eq!(
            prev_folder_dfs(&root.join("08-direct.cbr"), ignore.clone()),
            Some(root.join("06-control.zip"))
        );
        assert_eq!(
            next_sibling_folder(&root.join("06-control.zip"), ignore),
            None
        );
    }

    #[test]
    fn rar_nav_slideshow_skip_walk_leaves_excluded_rar() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("testdata/archives/multiwindow-rar-nav/01-direct.rar"),
            root.join("01-direct.rar"),
        )
        .unwrap();
        let images = root.join("02-images");
        std::fs::create_dir(&images).unwrap();
        std::fs::write(images.join("page.jpg"), b"test").unwrap();
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::IgnoreConvertible,
            ..FolderTreeOptions::default()
        };
        let outcome = navigate_folder_with_skip(
            &root.join("01-direct.rar"),
            |path| next_folder_dfs(path, opts.clone()),
            |path, cancel| folder_has_still_image_with_options(path, cancel, opts.clone()),
            8,
            None,
        )
        .unwrap();
        assert_eq!(outcome.path, images);
        assert!(outcome.hit_image_folder);
    }

    #[test]
    fn rar_nav_excluded_anchor_obeys_numeric_sort() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        for name in ["1.zip", "10.zip"] {
            std::fs::write(root.join(name), b"zip").unwrap();
        }
        std::fs::write(root.join("2.rar"), b"rar").unwrap();
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::IgnoreConvertible,
            sort_order: crate::settings::FolderTreeSortOrder::NumericAsc,
            ..FolderTreeOptions::default()
        };
        assert_eq!(
            prev_sibling_folder(&root.join("2.rar"), opts.clone()),
            Some(root.join("1.zip"))
        );
        assert_eq!(
            next_sibling_folder(&root.join("2.rar"), opts.clone()),
            Some(root.join("10.zip"))
        );
        assert_eq!(
            next_sibling_folder(&root.join("missing.rar"), opts.clone()),
            None
        );
    }

    #[test]
    fn same_name_folder_book_navigation_and_excluded_current_anchor() {
        use crate::same_name_folder_book::SameNameFolderBookPolicy as Policy;
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        std::fs::create_dir(root.join("book")).unwrap();
        std::fs::create_dir(root.join("next")).unwrap();
        std::fs::write(root.join("book.zip"), b"zip").unwrap();
        for (policy, folder, book) in [
            (Policy::PreferBook, false, true),
            (Policy::PreferFolder, true, false),
            (Policy::ShowBoth, true, true),
        ] {
            let opts = FolderTreeOptions {
                same_name_folder_book: policy,
                ..FolderTreeOptions::default()
            };
            let candidates = sorted_subdirs(root, opts.clone());
            assert_eq!(candidates.contains(&root.join("book")), folder);
            assert_eq!(candidates.contains(&root.join("book.zip")), book);
            let excluded = if policy == Policy::PreferBook {
                root.join("book")
            } else {
                root.join("book.zip")
            };
            if policy != Policy::ShowBoth {
                let observed =
                    sorted_subdirs_for_nav(root, opts, None, None, Some(&excluded), None).unwrap();
                assert!(
                    observed
                        .iter()
                        .any(|(path, eligible)| path == &excluded && !eligible)
                );
            }
        }
    }

    #[test]
    fn rar_nav_same_name_suppression_does_not_erase_current_position() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        std::fs::write(root.join("book.rar"), b"rar").unwrap();
        std::fs::write(root.join("book.zip"), b"zip").unwrap();
        std::fs::write(root.join("next.zip"), b"zip").unwrap();
        let opts = FolderTreeOptions {
            same_name_folder_book:
                crate::same_name_folder_book::SameNameFolderBookPolicy::PreferFolder,
            ..FolderTreeOptions::default()
        };
        assert!(!sorted_subdirs(root, opts.clone()).contains(&root.join("book.rar")));
        assert_eq!(
            next_sibling_folder(&root.join("book.rar"), opts.clone()),
            Some(root.join("book.zip"))
        );
        std::fs::create_dir(root.join("book")).unwrap();
        assert!(!sorted_subdirs(root, opts.clone()).contains(&root.join("book.zip")));
        assert_eq!(
            next_sibling_folder(&root.join("book.zip"), opts.clone()),
            Some(root.join("next.zip"))
        );
    }

    #[test]
    fn rar_nav_cancel_during_multi_candidate_inspection_discards_enumeration() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/multiwindow-rar-nav/01-direct.rar");
        std::fs::copy(&fixture, root.join("01-direct.rar")).unwrap();
        std::fs::copy(&fixture, root.join("02-direct.rar")).unwrap();
        let cancel = AtomicBool::new(false);
        let mut inspected = 0;
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::DetachedReadable,
            ..FolderTreeOptions::default()
        };
        let result = sorted_subdirs_for_nav_observed(
            root,
            opts.clone(),
            Some(&cancel),
            None,
            None,
            None,
            &mut |_| {
                inspected += 1;
                cancel.store(true, Ordering::Relaxed);
            },
        );
        assert_eq!(inspected, 1);
        assert!(
            result.is_none(),
            "partial candidates must never become a landing"
        );
    }

    #[test]
    fn rar_nav_cache_landing_requires_pages_and_direct_read_wins() {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let db = crate::archive_cache::ArchiveCacheDb::open().unwrap();
        let root = guard.path();
        let fixtures =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/archives/multiwindow-rar-nav");
        let solid = root.join("02-solid.rar");
        let direct = root.join("01-direct.rar");
        let cache_zip = root.join("cache.zip");
        std::fs::copy(fixtures.join("02-solid.rar"), &solid).unwrap();
        std::fs::copy(fixtures.join("01-direct.rar"), &direct).unwrap();
        std::fs::write(&cache_zip, b"invalid ZIP without pages").unwrap();
        for source in [&solid, &direct] {
            let meta = std::fs::metadata(source).unwrap();
            db.record(
                source,
                crate::ui_helpers::mtime_secs(&meta),
                meta.len() as i64,
                crate::archive_converter::ArchiveFormat::Rar,
                &cache_zip,
                0,
                1,
                false,
            )
            .unwrap();
        }
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::DetachedReadable,
            ..FolderTreeOptions::default()
        };
        assert!(resolve_folder_nav_landing(&solid, opts.clone(), None, Some(&db)).is_none());
        let direct_target =
            resolve_folder_nav_landing(&direct, opts.clone(), None, Some(&db)).unwrap();
        assert_eq!(direct_target.kind, FolderNavLandingKind::DirectRar);
        assert_eq!(direct_target.backing_path, direct);
        std::fs::copy(fixtures.join("06-control.zip"), &cache_zip).unwrap();
        let solid_target =
            resolve_folder_nav_landing(&solid, opts.clone(), None, Some(&db)).unwrap();
        assert_eq!(solid_target.kind, FolderNavLandingKind::ConversionCacheHit);
        assert_eq!(solid_target.backing_path, cache_zip);
    }

    #[test]
    fn rar_nav_inspection_error_does_not_fall_through_to_valid_cache() {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let db = crate::archive_cache::ArchiveCacheDb::open().unwrap();
        let source = guard.path().join("broken.rar");
        let cached = guard.path().join("valid-cache.zip");
        std::fs::write(&source, b"not a RAR header").unwrap();
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("testdata/archives/multiwindow-rar-nav/06-control.zip"),
            &cached,
        )
        .unwrap();
        assert!(crate::rar_loader::inspect_for_direct_read(&source).is_err());
        let metadata = std::fs::metadata(&source).unwrap();
        db.record(
            &source,
            crate::ui_helpers::mtime_secs(&metadata),
            metadata.len() as i64,
            crate::archive_converter::ArchiveFormat::Rar,
            &cached,
            std::fs::metadata(&cached).unwrap().len() as i64,
            1,
            false,
        )
        .unwrap();
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::DetachedReadable,
            ..FolderTreeOptions::default()
        };
        assert!(resolve_folder_nav_landing(&source, opts.clone(), None, Some(&db)).is_none());
    }

    #[test]
    fn rar_nav_worker_reuses_inspected_candidate_for_final_target() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("01-direct.rar");
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("testdata/archives/multiwindow-rar-nav/01-direct.rar"),
            &source,
        )
        .unwrap();
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::DetachedReadable,
            ..FolderTreeOptions::default()
        };
        let memo = FolderNavDecisionMemo::default();
        let candidates =
            sorted_subdirs_for_nav(temp.path(), opts.clone(), None, None, None, Some(&memo))
                .unwrap();
        assert!(
            candidates
                .iter()
                .any(|(path, eligible)| path == &source && *eligible)
        );
        std::fs::write(&source, b"header changed after enumeration").unwrap();
        assert!(folder_has_still_image_with_memo(
            &source,
            None,
            opts.clone(),
            None,
            Some(&memo)
        ));
        let target = memo.resolve(&source, opts.clone(), None, None).unwrap();
        assert_eq!(target.kind, FolderNavLandingKind::DirectRar);
        assert_eq!(target.logical_source, source);
    }

    #[test]
    fn paged_document_navigation_skips_same_name_epub_with_pdf() {
        let temp = tempfile::TempDir::new().unwrap();
        for name in ["Book.EPUB", "book.PDF", "other.epub"] {
            std::fs::write(temp.path().join(name), b"book").unwrap();
        }
        assert!(is_paged_document_path(&temp.path().join("Book.EPUB")));
        assert!(is_virtual_folder(&temp.path().join("Book.EPUB")));
        assert!(folder_should_stop(&temp.path().join("Book.EPUB"), None));
        assert!(is_paged_document_path(&temp.path().join("book.PDF")));
        assert!(!is_paged_document_path(&temp.path().join("comic.zip")));
        let paths = sorted_subdirs(temp.path(), FolderTreeOptions::default());
        assert!(
            !paths
                .iter()
                .any(|path| path.file_name().unwrap() == "Book.EPUB")
        );
        assert!(
            paths
                .iter()
                .any(|path| path.file_name().unwrap() == "book.PDF")
        );
        assert!(
            paths
                .iter()
                .any(|path| path.file_name().unwrap() == "other.epub")
        );
        let paths = sorted_subdirs(
            temp.path(),
            FolderTreeOptions {
                skip_epub_if_pdf_exists: false,
                ..FolderTreeOptions::default()
            },
        );
        assert!(
            paths
                .iter()
                .any(|path| path.file_name().unwrap() == "Book.EPUB")
        );
    }

    #[test]
    fn epub_ignore_removes_epub_but_keeps_pdf_and_archive_navigation_candidates() {
        let temp = tempfile::TempDir::new().unwrap();
        for name in ["book.epub", "document.pdf", "archive.7z"] {
            std::fs::write(temp.path().join(name), b"book").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
        let options = FolderTreeOptions::from_settings(&settings);
        let paths = sorted_subdirs(temp.path(), options.clone());
        assert!(!paths.iter().any(|path| path.ends_with("book.epub")));
        assert!(paths.iter().any(|path| path.ends_with("document.pdf")));
        assert!(paths.iter().any(|path| path.ends_with("archive.7z")));
        assert!(!folder_should_stop_with_options(
            &temp.path().join("book.epub"),
            None,
            options.clone()
        ));
    }

    #[test]
    fn sorted_subdirs_prefers_same_name_zip_over_convertible_archives() {
        let tmp = tempfile::TempDir::new().unwrap();
        for name in ["book.zip", "book.rar", "other.7z"] {
            std::fs::write(tmp.path().join(name), b"").unwrap();
        }
        let names: Vec<_> = sorted_subdirs(tmp.path(), FolderTreeOptions::default())
            .into_iter()
            .filter_map(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .collect();
        assert!(names.iter().any(|name| name == "book.zip"));
        assert!(!names.iter().any(|name| name == "book.rar"));
        assert!(names.iter().any(|name| name == "other.7z"));

        let options = FolderTreeOptions {
            skip_archive_if_zip_exists: false,
            ..FolderTreeOptions::default()
        };
        let names: Vec<_> = sorted_subdirs(tmp.path(), options.clone())
            .into_iter()
            .filter_map(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .collect();
        assert!(names.iter().any(|name| name == "book.zip"));
        assert!(names.iter().any(|name| name == "book.rar"));
    }

    #[test]
    fn folder_should_stop_can_ignore_convertible_archive_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        let rar = tmp.path().join("book.rar");
        std::fs::write(&rar, b"rar").unwrap();
        let opts = FolderTreeOptions {
            archive_policy: NavigationArchivePolicy::IgnoreConvertible,
            ..FolderTreeOptions::default()
        };

        assert!(!folder_should_stop_with_options(&rar, None, opts.clone()));
        assert!(!folder_has_still_image_with_options(
            &rar,
            None,
            opts.clone()
        ));
    }

    #[cfg(windows)]
    #[test]
    fn sorted_subdirs_includes_windows_directory_symlink() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        let target = root.join("target");
        let link = root.join("link");
        std::fs::create_dir(&target).unwrap();
        if std::os::windows::fs::symlink_dir(&target, &link).is_err() {
            return;
        }

        let names: Vec<_> = sorted_subdirs(root, FolderTreeOptions::default())
            .into_iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();

        assert_eq!(names, vec!["link", "target"]);
    }

    #[test]
    fn supported_video_extensions_contains_common_formats() {
        for ext in ["mp4", "mov", "mkv", "avi"] {
            assert!(
                SUPPORTED_VIDEO_EXTENSIONS.contains(&ext),
                "missing: {}",
                ext
            );
        }
    }

    /// skip_limit == 0 でも隣フォルダ `first` を 1 回評価する回帰テスト。
    /// `first` が画像フォルダなら hit_image_folder=true で返ること。
    #[test]
    fn navigate_skip_limit_zero_returns_image_folder() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let start = root.join("start");
        let image_folder = root.join("images");
        std::fs::create_dir(&start).unwrap();
        std::fs::create_dir(&image_folder).unwrap();
        std::fs::write(image_folder.join("a.jpg"), b"").unwrap();

        let target = image_folder.clone();
        let nav_fn = move |_: &Path| Some(target.clone());

        let result = navigate_folder_with_skip(&start, nav_fn, folder_should_stop, 0, None)
            .expect("outcome");
        assert_eq!(result.path, image_folder);
        assert!(result.hit_image_folder);
    }

    /// skip_limit == 0 で `first` が画像フォルダでないときはフォールバックで
    /// first を返し、hit_image_folder=false を立てること。
    #[test]
    fn navigate_skip_limit_zero_falls_back_when_first_empty() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let start = root.join("start");
        let empty_folder = root.join("empty");
        std::fs::create_dir(&start).unwrap();
        std::fs::create_dir(&empty_folder).unwrap();

        let target = empty_folder.clone();
        let nav_fn = move |_: &Path| Some(target.clone());

        let result = navigate_folder_with_skip(&start, nav_fn, folder_should_stop, 0, None)
            .expect("outcome");
        assert_eq!(result.path, empty_folder);
        assert!(!result.hit_image_folder);
    }

    /// skip_limit >= 1 の既存挙動が壊れていないこと: 画像を含まない first を
    /// 1 回スキップして 2 番目の候補 (画像あり) を返す。
    #[test]
    fn navigate_skip_limit_one_skips_to_image_folder() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let start = root.join("start");
        let empty_folder = root.join("empty");
        let image_folder = root.join("images");
        std::fs::create_dir(&start).unwrap();
        std::fs::create_dir(&empty_folder).unwrap();
        std::fs::create_dir(&image_folder).unwrap();
        std::fs::write(image_folder.join("a.jpg"), b"").unwrap();

        let empty_clone = empty_folder.clone();
        let image_clone = image_folder.clone();
        let nav_fn = move |p: &Path| {
            if path_eq(p, &empty_clone) {
                Some(image_clone.clone())
            } else {
                Some(empty_clone.clone())
            }
        };

        // skip_limit=1 だと first (empty) は評価されるが advance 後の検査はしない想定。
        // 現実装: iter 0 で empty をチェック→スキップ→advance して image へ。ループ終了。
        // → fallback path=first=empty, hit_image_folder=false
        let result = navigate_folder_with_skip(&start, nav_fn, folder_should_stop, 1, None)
            .expect("outcome");
        assert_eq!(result.path, empty_folder);
        assert!(!result.hit_image_folder);

        // skip_limit=2 なら image_folder まで検査されて hit=true になる。
        let empty_clone2 = empty_folder.clone();
        let image_clone2 = image_folder.clone();
        let nav_fn2 = move |p: &Path| {
            if path_eq(p, &empty_clone2) {
                Some(image_clone2.clone())
            } else {
                Some(empty_clone2.clone())
            }
        };
        let result = navigate_folder_with_skip(&start, nav_fn2, folder_should_stop, 2, None)
            .expect("outcome");
        assert_eq!(result.path, image_folder);
        assert!(result.hit_image_folder);
    }

    fn make_zip_with_entries(zip_path: &Path, entry_names: &[&str]) {
        use std::io::Write;
        let file = std::fs::File::create(zip_path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts: zip::write::FileOptions<()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for name in entry_names {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(b"dummy").unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn folder_should_stop_pdf_file_always_true() {
        let temp = tempfile::TempDir::new().unwrap();
        let pdf = temp.path().join("doc.pdf");
        std::fs::write(&pdf, b"%PDF-1.4 dummy").unwrap();
        assert!(folder_should_stop(&pdf, None));
    }

    #[test]
    fn folder_should_stop_zip_with_image_true() {
        let temp = tempfile::TempDir::new().unwrap();
        let zip_path = temp.path().join("comic.zip");
        make_zip_with_entries(&zip_path, &["page01.jpg"]);
        assert!(folder_should_stop(&zip_path, None));
    }

    #[test]
    fn folder_should_stop_zip_without_image_false() {
        let temp = tempfile::TempDir::new().unwrap();
        let zip_path = temp.path().join("installer.zip");
        make_zip_with_entries(&zip_path, &["readme.pdf"]);
        assert!(!folder_should_stop(&zip_path, None));
    }

    /// 以前の「2+ ヒューリスティクス」による偽陽性を避ける回帰テスト。
    #[test]
    fn folder_should_stop_dir_with_only_zips_false() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path().join("installer_collection");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.zip"), b"").unwrap();
        std::fs::write(dir.join("b.zip"), b"").unwrap();
        std::fs::write(dir.join("c.pdf"), b"").unwrap();
        assert!(!folder_should_stop(&dir, None));
    }

    #[test]
    fn folder_should_stop_dir_with_image_true() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path().join("photos");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.jpg"), b"").unwrap();
        assert!(folder_should_stop(&dir, None));
    }

    /// `folder_has_still_image`: 静止画があれば true。
    #[test]
    fn folder_has_still_image_dir_with_image_true() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path().join("photos");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.jpg"), b"").unwrap();
        assert!(folder_has_still_image(&dir, None));
    }

    /// `folder_has_still_image`: 動画のみのフォルダは false (folder_should_stop とは
    /// ここが異なる)。スライドショー NextFolder が動画のみフォルダを飛ばす根拠。
    #[test]
    fn folder_has_still_image_dir_with_only_video_false() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path().join("movies");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("clip.mp4"), b"").unwrap();
        // folder_should_stop は動画込みなので true、folder_has_still_image は false。
        assert!(folder_should_stop(&dir, None));
        assert!(!folder_has_still_image(&dir, None));
    }

    /// `folder_has_still_image`: 空フォルダは false。
    #[test]
    fn folder_has_still_image_empty_dir_false() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path().join("empty");
        std::fs::create_dir(&dir).unwrap();
        assert!(!folder_has_still_image(&dir, None));
    }

    /// `folder_has_still_image`: PDF は静止画系コンテナとして true、画像入り ZIP も true。
    #[test]
    fn folder_has_still_image_pdf_and_zip_true() {
        let temp = tempfile::TempDir::new().unwrap();
        let pdf = temp.path().join("doc.pdf");
        std::fs::write(&pdf, b"%PDF-1.4 dummy").unwrap();
        assert!(folder_has_still_image(&pdf, None));

        let zip_path = temp.path().join("comic.zip");
        make_zip_with_entries(&zip_path, &["page01.jpg"]);
        assert!(folder_has_still_image(&zip_path, None));
    }

    // -----------------------------------------------------------------------
    // next_folder_dfs / prev_folder_dfs の DFS 前順走査 (Ctrl+↑↓ の根幹)。
    // 既存テストは `navigate_folder_with_skip` のスキップ挙動を nav_fn closure 経由で
    // 確認していたが、DFS 自体は実 read_dir に依存するためここで実フォルダを作って
    // 検証する。ZIP との同名コリジョンが発生しない構造に絞ることで、ユーザー設定
    // (`skip_zip_if_folder_exists`) の値に依らず決定的にする。
    // -----------------------------------------------------------------------

    /// 7 ノード DFS テスト用の共通フィクスチャ:
    /// ```
    /// root/{a/{a1,a2}, b, c/{c1}}
    /// ```
    fn build_seven_node_tree() -> (tempfile::TempDir, [PathBuf; 7]) {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let a = root.join("a");
        let a1 = a.join("a1");
        let a2 = a.join("a2");
        let b = root.join("b");
        let c = root.join("c");
        let c1 = c.join("c1");
        for d in [&a1, &a2, &b, &c1] {
            std::fs::create_dir_all(d).unwrap();
        }
        (temp, [root, a, a1, a2, b, c, c1])
    }

    /// 深さ優先前順 (preorder) のシーケンスを root から完走させて確認する。
    /// 期待される next の連鎖: root → a → a1 → a2 → b → c → c1 → (None)
    #[test]
    fn next_folder_dfs_preorder_traversal_full_chain() {
        let (_temp, nodes) = build_seven_node_tree();
        let [root, a, a1, a2, b, c, c1] = &nodes;

        let order = [a, a1, a2, b, c, c1];
        let mut cur = root.clone();
        for expected in order {
            let next =
                next_folder_dfs(&cur, FolderTreeOptions::default()).expect("next_folder_dfs Some");
            assert!(
                path_eq(&next, expected),
                "expected {:?}, got {:?}",
                expected,
                next
            );
            cur = next;
        }
        // 末尾の c1 から見て次は無い (tempdir 親には OS 上の他フォルダが見える可能性が
        // あるので Some/None どちらでも許容して「少なくとも root 配下ではない」だけ保証)。
        if let Some(beyond) = next_folder_dfs(&cur, FolderTreeOptions::default()) {
            assert!(
                !beyond.starts_with(root),
                "c1 から先は root より外に抜けるはず, got {:?}",
                beyond
            );
        }
    }

    /// `prev_folder_dfs` の連鎖を末端から root に向けて辿る。
    /// `next_folder_dfs` の正確な逆順を期待する (= round-trip 性質)。
    #[test]
    fn prev_folder_dfs_is_reverse_of_next_chain() {
        let (_temp, nodes) = build_seven_node_tree();
        let [root, a, a1, a2, b, c, c1] = &nodes;

        let chain = [root, a, a1, a2, b, c, c1];
        for w in chain.windows(2).rev() {
            let from = w[1];
            let expected_prev = w[0];
            let prev =
                prev_folder_dfs(from, FolderTreeOptions::default()).expect("prev_folder_dfs Some");
            assert!(
                path_eq(&prev, expected_prev),
                "from {:?}: expected prev {:?}, got {:?}",
                from,
                expected_prev,
                prev
            );
        }
    }

    /// 深い枝の最後の子孫から、上位フォルダの次の兄弟へ正しく "ジャンプ" する。
    /// ```
    /// root/
    ///   a/
    ///     deep/
    ///       deeper/
    ///   b/
    /// ```
    /// `root/a/deep/deeper` から next は `root/b` (ancestor-sibling jump)。
    #[test]
    fn next_folder_dfs_jumps_from_deep_leaf_to_ancestor_sibling() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let deeper = root.join("a").join("deep").join("deeper");
        let b = root.join("b");
        std::fs::create_dir_all(&deeper).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        let next = next_folder_dfs(&deeper, FolderTreeOptions::default()).expect("Some");
        assert!(
            path_eq(&next, &b),
            "deep leaf → ancestor sibling: expected root/b, got {:?}",
            next
        );
    }

    /// `prev_folder_dfs` で「最初の子」から親に戻るときに、誤って前の枝の最後の子孫を
    /// 返さないこと。`root/a/a1` の prev は `root/a` (親) であって `root/a/a2` ではない。
    #[test]
    fn prev_folder_dfs_first_child_returns_parent() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let a = root.join("a");
        let a1 = a.join("a1");
        let a2 = a.join("a2");
        for d in [&a1, &a2] {
            std::fs::create_dir_all(d).unwrap();
        }
        let prev = prev_folder_dfs(&a1, FolderTreeOptions::default()).expect("Some");
        assert!(
            path_eq(&prev, &a),
            "first child の prev は親, got {:?}",
            prev
        );
    }

    /// `prev` が前の兄弟の **最も深い** 末端まで一気に降りる。
    /// `root/{a/x/y, b}` で b の prev は a/x/y。
    #[test]
    fn prev_folder_dfs_descends_into_last_sibling_depth() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let y = root.join("a").join("x").join("y");
        let b = root.join("b");
        std::fs::create_dir_all(&y).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let prev = prev_folder_dfs(&b, FolderTreeOptions::default()).expect("Some");
        assert!(
            path_eq(&prev, &y),
            "前の兄弟の最深子孫まで降りる, got {:?}",
            prev
        );
    }

    /// Ctrl+PageDown 用の sibling 移動は DFS と違い、子へ潜らず同じ親の次だけを見る。
    #[test]
    fn next_sibling_folder_stays_at_same_depth() {
        let (_temp, nodes) = build_seven_node_tree();
        let [_root, a, _a1, _a2, b, c, c1] = &nodes;

        let next = next_sibling_folder(a, FolderTreeOptions::default()).expect("a next sibling");
        assert!(path_eq(&next, b), "a の次兄弟は b, got {:?}", next);

        let next = next_sibling_folder(b, FolderTreeOptions::default()).expect("b next sibling");
        assert!(path_eq(&next, c), "b の次兄弟は c, got {:?}", next);

        assert!(
            next_sibling_folder(c, FolderTreeOptions::default()).is_none(),
            "最後の兄弟 c の次は無い"
        );
        assert!(
            next_sibling_folder(c1, FolderTreeOptions::default()).is_none(),
            "深い末端 c1 から祖先の次兄弟へは出ない"
        );
    }

    /// sibling 移動は空フォルダを skip せず、直近の兄弟そのものを返す。
    #[test]
    fn sibling_folder_returns_empty_direct_sibling() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let a = root.join("Folder-A");
        let b = root.join("Folder-B");
        let b1 = b.join("Folder-B-1");
        let b2 = b.join("Folder-B-2");
        let c = root.join("Folder-C");
        for d in [&a, &b1, &b2, &c] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(b1.join("b1.jpg"), b"").unwrap();
        std::fs::write(b2.join("b2.jpg"), b"").unwrap();
        std::fs::write(c.join("c.jpg"), b"").unwrap();

        assert!(
            !folder_should_stop(&b, None),
            "Folder-B 自身に画像が無いことを確認"
        );

        let next = next_sibling_folder(&a, FolderTreeOptions::default()).expect("a next sibling");
        assert!(path_eq(&next, &b), "a の次兄弟は空の b, got {:?}", next);

        let prev = prev_sibling_folder(&c, FolderTreeOptions::default()).expect("c prev sibling");
        assert!(path_eq(&prev, &b), "c の前兄弟は空の b, got {:?}", prev);
    }

    /// Ctrl+PageUp 用の sibling 移動は、前兄弟の最深子孫へ潜らず兄弟自身を返す。
    #[test]
    fn prev_sibling_folder_does_not_descend_into_previous_branch() {
        let (_temp, nodes) = build_seven_node_tree();
        let [_root, a, _a1, _a2, b, c, _c1] = &nodes;

        let prev = prev_sibling_folder(c, FolderTreeOptions::default()).expect("c prev sibling");
        assert!(path_eq(&prev, b), "c の前兄弟は b, got {:?}", prev);

        let prev = prev_sibling_folder(b, FolderTreeOptions::default()).expect("b prev sibling");
        assert!(path_eq(&prev, a), "b の前兄弟は a, got {:?}", prev);

        assert!(
            prev_sibling_folder(a, FolderTreeOptions::default()).is_none(),
            "最初の兄弟 a の前は無い"
        );
    }

    /// 自己参照 junction (`root/a_loop` → `root`) の子には潜らず、実在する次の子
    /// (`root/z_real`) を返す。junction をフォルダ候補に含めた後の循環対策の回帰テスト。
    /// 修正前は `a_loop\a_loop\…` と無限に前進していた。
    #[cfg(windows)]
    #[test]
    fn next_folder_dfs_skips_self_referential_junction_and_descends_into_real_child() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let real = root.join("z_real");
        let loop_link = root.join("a_loop");
        std::fs::create_dir_all(&real).unwrap();
        // a_loop → root (= current 自身に戻る循環)。権限が無い環境では skip。
        if std::os::windows::fs::symlink_dir(&root, &loop_link).is_err() {
            return;
        }

        let next = next_folder_dfs(&root, FolderTreeOptions::default()).expect("Some");
        assert!(
            path_eq(&next, &real),
            "自己 junction を飛ばして実在の子 z_real へ, got {:?}",
            next
        );
    }

    /// 祖先へ戻る junction (`root/mid/only_loop` → `root`) が唯一の子のとき、そこへ
    /// 潜らず `mid` の次の兄弟 (`root/other`) へ進む。祖先循環 + 兄弟フォールスルーの検証。
    #[cfg(windows)]
    #[test]
    fn next_folder_dfs_skips_ancestor_junction_and_advances_to_sibling() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let mid = root.join("mid");
        let other = root.join("other");
        let loop_link = mid.join("only_loop");
        std::fs::create_dir_all(&mid).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        // only_loop → root (= 祖先に戻る循環)。権限が無い環境では skip。
        if std::os::windows::fs::symlink_dir(&root, &loop_link).is_err() {
            return;
        }

        let next = next_folder_dfs(&mid, FolderTreeOptions::default()).expect("Some");
        assert!(
            path_eq(&next, &other),
            "祖先 junction には潜らず mid の次兄弟 other へ, got {:?}",
            next
        );
    }
}

#[cfg(all(test, windows))]
mod hidden_same_name_qualification_tests {
    use super::*;
    use crate::same_name_folder_book::SameNameFolderBookPolicy as Policy;

    fn set_attributes(path: &Path, attributes: u32) {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let existing = std::fs::metadata(path).unwrap().file_attributes();
        unsafe {
            SetFileAttributesW(
                windows::core::PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(existing | attributes),
            )
        }
        .unwrap();
    }

    fn listing_paths(root: &Path, opts: &FolderTreeOptions) -> HashSet<PathBuf> {
        let scan = crate::app::folder_scan::scan_directory_with_convertible_archives(
            root,
            true,
            true,
            opts.show_hidden_files,
        )
        .unwrap();
        let settings = crate::settings::Settings {
            show_hidden_files: opts.show_hidden_files,
            same_name_folder_book: opts.same_name_folder_book,
            skip_archive_if_zip_exists: opts.skip_archive_if_zip_exists,
            skip_epub_if_pdf_exists: opts.skip_epub_if_pdf_exists,
            ..Default::default()
        };
        let listing = crate::app::book_materialization::materialize_local_folder_listing_with_order(
            root,
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            |_| panic!("standard ordering must not read the rating DB"),
        );
        assert_eq!(listing.items.len(), listing.metas.len());
        assert_eq!(listing.items.len(), listing.sort_metas.len());
        listing
            .items
            .iter()
            .filter_map(|item| item.container_path().map(Path::to_path_buf))
            .collect()
    }

    #[test]
    fn hidden_same_name_contenders_match_listing_without_filtering_navigation_landings() {
        // System alone remains visible; Hidden+System is excluded even with Show hidden ON.
        for attributes in [0x2, 0x6, 0x4] {
            for hidden_folder in [false, true] {
                for extension in [
                    "zip", "cbz", "pdf", "epub", "rar", "cbr", "7z", "cb7", "lzh", "lha",
                ] {
                    let temp = tempfile::tempdir().unwrap();
                    let root = temp.path();
                    let folder = root.join("book");
                    let book = root.join(format!("book.{extension}"));
                    let before = root.join("00-before");
                    let after = root.join("zz-after");
                    for path in [&folder, &before, &after] {
                        std::fs::create_dir(path).unwrap();
                    }
                    std::fs::write(&book, b"container").unwrap();
                    let hidden = if hidden_folder { &folder } else { &book };
                    set_attributes(hidden, attributes);
                    for show_hidden_files in [false, true] {
                        let invisible =
                            crate::fs_entry::should_hide_dir_entry(attributes, show_hidden_files);
                        for policy in [Policy::PreferBook, Policy::PreferFolder, Policy::ShowBoth] {
                            let opts = FolderTreeOptions {
                                show_hidden_files,
                                same_name_folder_book: policy,
                                ..Default::default()
                            };
                            let listed = listing_paths(root, &opts);
                            let landed = sorted_subdirs(root, opts.clone());
                            let visible_landed: HashSet<_> = landed
                                .iter()
                                .filter(|path| !invisible || *path != hidden)
                                .cloned()
                                .collect();
                            assert_eq!(
                                visible_landed, listed,
                                "attributes={attributes}, hidden_folder={hidden_folder}, {extension}, show={show_hidden_files}, {policy:?}"
                            );
                            if invisible {
                                assert!(
                                    landed.contains(hidden),
                                    "hidden entries remain navigation destinations"
                                );
                                assert!(
                                    resolve_folder_nav_landing(hidden, opts.clone(), None, None)
                                        .is_some()
                                );
                            }
                            let expected_next =
                                landed.iter().find(|path| *path != &before).cloned();
                            let expected_prev =
                                landed.iter().rev().find(|path| *path != &after).cloned();
                            assert_eq!(next_sibling_folder(&before, opts.clone()), expected_next);
                            assert_eq!(prev_sibling_folder(&after, opts.clone()), expected_prev);
                            assert_eq!(next_folder_dfs(&before, opts.clone()), expected_next);
                            assert_eq!(prev_folder_dfs(&after, opts), expected_prev);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn hidden_same_name_book_precedence_qualifies_visible_survivors_first() {
        for attributes in [0x2, 0x6, 0x4] {
            for (winner_extension, loser_extension) in [("zip", "rar"), ("pdf", "epub")] {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path();
                let folder = root.join("book");
                let winner = root.join(format!("book.{winner_extension}"));
                let loser = root.join(format!("book.{loser_extension}"));
                std::fs::create_dir(&folder).unwrap();
                std::fs::write(&winner, b"container").unwrap();
                std::fs::write(&loser, b"container").unwrap();
                set_attributes(&winner, attributes);
                for show_hidden_files in [false, true] {
                    let invisible =
                        crate::fs_entry::should_hide_dir_entry(attributes, show_hidden_files);
                    for policy in [Policy::PreferBook, Policy::PreferFolder, Policy::ShowBoth] {
                        let opts = FolderTreeOptions {
                            show_hidden_files,
                            same_name_folder_book: policy,
                            ..Default::default()
                        };
                        let listed = listing_paths(root, &opts);
                        let landed = sorted_subdirs(root, opts);
                        let visible_landed: HashSet<_> = landed
                            .iter()
                            .filter(|path| !invisible || *path != &winner)
                            .cloned()
                            .collect();
                        assert_eq!(
                            visible_landed, listed,
                            "attributes={attributes}, {winner_extension}/{loser_extension}, show={show_hidden_files}, {policy:?}"
                        );
                        if invisible {
                            assert!(landed.contains(&winner));
                            assert_eq!(landed.contains(&loser), policy != Policy::PreferFolder);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod file_type_visibility_navigation_tests {
    use super::*;
    use crate::file_type_visibility::FileTypeCategory;

    #[test]
    fn visibility_landing_preserves_a_real_directory_with_archive_suffix() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("notes.zip");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("page.jpg"), b"image").unwrap();
        let mut options = FolderTreeOptions::default();
        options
            .file_type_visibility
            .excluded_categories
            .insert(FileTypeCategory::Zip);
        options
            .file_type_visibility
            .excluded_extensions
            .insert("zip".into());
        let landing = resolve_folder_nav_landing(&directory, options, None, None).unwrap();
        assert_eq!(landing.kind, FolderNavLandingKind::Folder);
        assert_eq!(landing.source_kind, FolderNavSourceKind::Directory);
        assert_eq!(landing.backing_path, directory);
    }

    #[test]
    fn section1062_native_landing_requires_positive_file_evidence() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("book.pdf");
        assert!(
            resolve_folder_nav_landing(&path, FolderTreeOptions::default(), None, None).is_none()
        );
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        let landing =
            resolve_folder_nav_landing(&path, FolderTreeOptions::default(), None, None).unwrap();
        assert_eq!(landing.kind, FolderNavLandingKind::NativeZipPdf);
        assert_eq!(landing.source_kind, FolderNavSourceKind::File);
    }

    #[test]
    fn hidden_media_folder_is_skipped_while_directory_passages_remain() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::create_dir_all(root.join("01-video/child")).unwrap();
        std::fs::create_dir(root.join("02-image")).unwrap();
        std::fs::write(root.join("01-video/movie.mp4"), b"video").unwrap();
        std::fs::write(root.join("01-video/child/page.jpg"), b"image").unwrap();
        std::fs::write(root.join("02-image/page.jpg"), b"image").unwrap();
        let mut options = FolderTreeOptions::default();
        options
            .file_type_visibility
            .excluded_categories
            .insert(FileTypeCategory::Video);
        assert!(!folder_should_stop_with_options(
            &root.join("01-video"),
            None,
            options.clone()
        ));
        assert_eq!(
            next_folder_dfs(&root.join("01-video"), options.clone()),
            Some(root.join("01-video/child"))
        );
        assert!(folder_should_stop_with_options(
            &root.join("01-video/child"),
            None,
            options
        ));
    }

    #[test]
    fn excluded_zip_does_not_suppress_same_name_rar_candidate() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("book.zip"), b"zip").unwrap();
        std::fs::write(temp.path().join("book.rar"), b"rar").unwrap();
        let mut options = FolderTreeOptions::default();
        options
            .file_type_visibility
            .excluded_categories
            .insert(FileTypeCategory::Zip);
        let entries = sorted_subdirs(temp.path(), options);
        assert_eq!(entries, vec![temp.path().join("book.rar")]);
    }
}

#[cfg(test)]
mod breadcrumb_listing_tests {
    use super::*;
    use crate::same_name_folder_book::SameNameFolderBookPolicy as Policy;

    #[cfg(windows)]
    fn set_attributes(path: &Path, attributes: u32) {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let existing = std::fs::metadata(path).unwrap().file_attributes();
        unsafe {
            SetFileAttributesW(
                windows::core::PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(existing | attributes),
            )
        }
        .unwrap();
    }

    #[test]
    fn matches_ctrl_navigation_candidates_and_order_for_all_tree_sorts() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let folders: HashSet<_> = ["2-dir", "10-dir", "photos.zip", "book"]
            .into_iter()
            .map(|name| {
                let path = root.join(name);
                std::fs::create_dir(&path).unwrap();
                path
            })
            .collect();
        std::fs::create_dir(root.join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME)).unwrap();
        for name in [
            "book.zip",
            "document.pdf",
            "document.epub",
            "other.epub",
            "converted.7z",
            "comic.cbz",
            "ordinary.png",
        ] {
            std::fs::write(root.join(name), b"book").unwrap();
        }
        for sort_order in crate::settings::FolderTreeSortOrder::ALL {
            for policy in [Policy::ShowBoth, Policy::PreferBook, Policy::PreferFolder] {
                let opts = FolderTreeOptions {
                    sort_order,
                    same_name_folder_book: policy,
                    ..FolderTreeOptions::default()
                };
                let listing =
                    sorted_nav_candidates_listing(root, opts.clone(), false, None).unwrap();
                let paths: Vec<_> = listing.iter().map(|(path, _)| path.clone()).collect();
                assert_eq!(
                    paths,
                    sorted_subdirs(root, opts),
                    "{sort_order:?}, {policy:?}"
                );
                for (path, has_submenu) in &listing {
                    assert_eq!(*has_submenu, folders.contains(path), "{}", path.display());
                }
                assert!(listing.contains(&(root.join("photos.zip"), true)));
                for name in ["document.pdf", "other.epub", "converted.7z", "comic.cbz"] {
                    assert!(listing.contains(&(root.join(name), false)), "{name}");
                }
                assert!(!paths.contains(&root.join("document.epub")));
                assert!(!paths.contains(&root.join("ordinary.png")));
                assert!(
                    !paths.contains(&root.join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME))
                );
            }
        }
    }

    #[test]
    fn filters_hidden_entries_without_changing_ctrl_navigation() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path();
        let hidden_folder = root.join(".hidden");
        let hidden_book = root.join(".hidden-book.zip");
        std::fs::create_dir(&hidden_folder).unwrap();
        std::fs::write(&hidden_book, b"zip").unwrap();
        // A hidden same-name folder must not suppress its visible book.
        std::fs::write(root.join(".hidden.zip"), b"zip").unwrap();
        std::fs::create_dir(root.join("visible")).unwrap();
        #[cfg(windows)]
        {
            set_attributes(&hidden_folder, 0x2);
            set_attributes(&hidden_book, 0x2);
        }
        for show_hidden in [false, true] {
            let opts = FolderTreeOptions {
                show_hidden_files: show_hidden,
                same_name_folder_book: Policy::PreferFolder,
                ..FolderTreeOptions::default()
            };
            let nav = sorted_subdirs(root, opts.clone());
            let hidden_paths: HashSet<_> = std::fs::read_dir(root)
                .unwrap()
                .map(Result::unwrap)
                .filter(|entry| crate::fs_entry::should_hide_fs_entry(entry, show_hidden))
                .map(|entry| entry.path())
                .collect();
            let expected: Vec<_> = nav
                .iter()
                .filter(|path| !hidden_paths.contains(*path))
                .cloned()
                .collect();
            let mut mismatched_options = opts;
            mismatched_options.show_hidden_files = !show_hidden;
            let listing =
                sorted_nav_candidates_listing(root, mismatched_options, show_hidden, None).unwrap();
            assert_eq!(
                listing
                    .iter()
                    .map(|(path, _)| path.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(
                nav.contains(&hidden_folder),
                "Ctrl navigation keeps hidden folders"
            );
            assert_eq!(
                listing.contains(&(hidden_folder.clone(), true)),
                show_hidden
            );
            assert_eq!(listing.contains(&(hidden_book.clone(), false)), show_hidden);
        }
    }

    #[test]
    fn missing_or_non_directory_is_error() {
        let temp = tempfile::TempDir::new().unwrap();
        let missing = temp.path().join("missing");
        let error =
            sorted_nav_candidates_listing(&missing, FolderTreeOptions::default(), false, None)
                .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        let file = temp.path().join("book.zip");
        std::fs::write(&file, b"zip").unwrap();
        assert!(
            sorted_nav_candidates_listing(&file, FolderTreeOptions::default(), false, None)
                .is_err()
        );
        assert!(sorted_subdirs(&missing, FolderTreeOptions::default()).is_empty());
    }

    #[test]
    fn cancelled_before_scan_returns_interrupted() {
        let temp = tempfile::TempDir::new().unwrap();
        let cancel = AtomicBool::new(true);
        let error = sorted_nav_candidates_listing(
            &temp.path().join("missing"),
            FolderTreeOptions::default(),
            false,
            Some(&cancel),
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    }

    #[test]
    fn cancel_during_inspection_discards_partial_listing() {
        let temp = tempfile::TempDir::new().unwrap();
        for name in ["first.zip", "second.zip", "third.zip"] {
            std::fs::write(temp.path().join(name), b"zip").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut inspected = 0;
        let error = sorted_nav_candidates_listing_observed(
            temp.path(),
            FolderTreeOptions::default(),
            false,
            Some(&cancel),
            &mut |_| {
                inspected += 1;
                cancel.store(true, Ordering::Relaxed);
            },
        )
        .unwrap_err();
        assert_eq!(
            inspected, 1,
            "cancel stops before inspecting the next entry"
        );
        assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    }

    #[cfg(windows)]
    #[test]
    fn hidden_system_is_always_filtered_but_system_only_is_visible() {
        let temp = tempfile::TempDir::new().unwrap();
        for (name, attributes) in [("system", 0x4), ("protected", 0x6)] {
            let path = temp.path().join(name);
            std::fs::create_dir(&path).unwrap();
            set_attributes(&path, attributes);
        }
        for show_hidden in [false, true] {
            let listing = sorted_nav_candidates_listing(
                temp.path(),
                FolderTreeOptions::default(),
                show_hidden,
                None,
            )
            .unwrap();
            assert_eq!(listing, vec![(temp.path().join("system"), true)]);
        }
    }

    #[cfg(windows)]
    #[test]
    fn directory_symlink_has_submenu() {
        let temp = tempfile::TempDir::new().unwrap();
        let target = temp.path().join("target");
        let link = temp.path().join("link");
        std::fs::create_dir(&target).unwrap();
        if std::os::windows::fs::symlink_dir(&target, &link).is_err() {
            return; // Windows without symlink permission follows existing test policy.
        }
        let listing =
            sorted_nav_candidates_listing(temp.path(), FolderTreeOptions::default(), false, None)
                .unwrap();
        assert_eq!(listing, vec![(link, true), (target, true)]);
    }
}

#[cfg(test)]
mod book_delete_staging_tests {
    use super::*;

    #[test]
    fn book_delete_staging_is_not_a_navigation_candidate() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        let staging = ".miv-book-delete-83eba13c-8930-4db5-963f-00853373ead9";
        let similar = ".miv-book-delete-holiday";
        std::fs::create_dir_all(root.join(staging)).unwrap();
        std::fs::create_dir_all(root.join(similar)).unwrap();
        let opts = FolderTreeOptions {
            books_root: Some(root.clone()),
            show_hidden_files: true,
            ..Default::default()
        };
        assert_eq!(sorted_subdirs(&root, opts.clone()), [root.join(similar)]);
        let other = temp.path().join("photos");
        std::fs::create_dir_all(other.join(staging)).unwrap();
        assert_eq!(sorted_subdirs(&other, opts), [other.join(staging)]);
    }
}
