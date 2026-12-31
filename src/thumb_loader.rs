//! サムネイル生成ワーカーが使う型と関数群。
//!
//! - `LoadRequest`: UI スレッドが永続ワーカーに送る要求
//! - `CacheDecision`: Settings から派生する保存判定
//! - `process_load_request` / `load_one_cached`: 1 件ずつ処理する本体
//! - `build_and_save_one`: キャッシュ作成ダイアログから使う非対話版
//! - `compute_display_px`, `resize_to_display_color_image`: 表示用 ColorImage 生成
//!
//! どの関数も `App` 状態を直接触らない。スレッド境界を越えて使われるため、
//! 引数で必要な情報をすべて受け取る純粋な関数として設計されている。

use crate::cover_identity::CoverIdentity;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

#[cfg(test)]
mod auto_crop_scale_tests;
mod catalog_provider;
#[cfg(test)]
mod cover_rotation_tests;
mod folder_grid;
#[cfg(test)]
mod key_normalization_tests;
#[cfg(test)]
mod rar_key_tests;
#[cfg(test)]
mod s1_tests;
pub(crate) use catalog_provider::{ParentObservedStamp, ParentRow, RequestCatalog};
pub use catalog_provider::{ThumbnailCatalogProvider, ThumbnailSaveTarget};

// -----------------------------------------------------------------------
// ワーカーキュー優先度
// -----------------------------------------------------------------------

/// ワーカーキューの優先度キー。可視範囲を最優先、先読みは距離順 (近い方から)、
/// 同距離では forward が先。サムネイルワーカー本体と bench で共有する。
/// 返り値は `(tier, distance, direction)` の tuple で、辞書順で小さいほど優先。
pub fn worker_priority_key(
    priority: bool,
    idx: usize,
    vis: usize,
    vis_end: usize,
) -> (usize, usize, usize) {
    if priority {
        let d = if idx < vis { vis - idx } else { idx - vis };
        (0, d, 0)
    } else if idx >= vis_end {
        (1, idx - vis_end + 1, 0)
    } else {
        (1, vis.saturating_sub(idx), 1)
    }
}

/// Catalog work has no grid index and runs after visible and prefetch thumbnails.
pub(crate) fn request_worker_priority_key(
    req: &LoadRequest,
    vis: usize,
    vis_end: usize,
) -> (usize, usize, usize) {
    req.grid_index().map_or((2, 0, 0), |idx| {
        worker_priority_key(req.priority, idx, vis, vis_end)
    })
}

impl LoadRequest {
    /// Final assembly only: layout, key namespace, and crop instruction are one
    /// decision. Callers use the shared predicate before reaching this boundary.
    pub(crate) fn set_folder_thumb_layout(
        &mut self,
        layout: crate::settings::FolderThumbLayout,
        use_full_path_keys: bool,
    ) {
        self.folder_grid = layout == crate::settings::FolderThumbLayout::Grid4;
        if self.folder_grid {
            self.cache_key_override = folder_thumb_grid_cache_key_for_path(
                &self.path,
                use_full_path_keys,
                self.folder_thumb_sort
                    .unwrap_or(crate::settings::SortOrder::Numeric),
                self.folder_thumb_depth,
            )
            .map(|key| representative_cache_key_for_policy(&key, &self.file_type_visibility));
            self.auto_cover_crop = None;
        }
    }
    /// Bind the derived key and worker instruction together, without source I/O.
    pub(crate) fn set_auto_cover_crop(
        &mut self,
        identity: Option<crate::cover_auto_crop::AutoCropIdentity>,
    ) {
        let eligible = self
            .cache_key_override
            .as_deref()
            .is_some_and(is_representative_cache_key);
        self.auto_cover_crop =
            identity.filter(|_| eligible && self.cover_crop.is_none() && !self.folder_grid);
        if let Some(key) = self.cache_key_override.as_mut() {
            *key = representative_cache_key_for_policy_with_auto_in_archive(
                key,
                &self.file_type_visibility,
                self.auto_cover_crop,
                Some(&self.path),
            );
        }
        if let Some(row) = self.parent_row.as_mut() {
            row.row_key = representative_cache_key_for_policy_with_auto_in_archive(
                &row.row_key,
                &self.file_type_visibility,
                self.auto_cover_crop,
                Some(&self.path),
            );
        }
        if let RequestCatalog::Parent { row, .. } = &mut self.catalog_target {
            row.row_key = representative_cache_key_for_policy_with_auto_in_archive(
                &row.row_key,
                &self.file_type_visibility,
                self.auto_cover_crop,
                Some(&self.path),
            );
        }
    }

    /// Finish recursive source facts once; this does not resolve pins or touch disk.
    pub(crate) fn prepare_cover_refresh(
        &mut self,
        rotations: &std::collections::BTreeMap<String, crate::rotation_db::Rotation>,
    ) {
        if let Some(fallback) = self.epub_pin_fallback.as_mut() {
            fallback.books_root = self.books_root.clone();
            fallback.prepare_cover_refresh(rotations);
        }
        if !self.source_policy.allows_source()
            || self.uses_memory_pin_seed()
            || self.pinned_only.is_some()
        {
            self.cover_scope = None;
            self.propagate_cover_refresh(false);
            return;
        }
        if let Some(fallback) = self.epub_pin_fallback.as_mut() {
            if let Some(other) = fallback.cover_scope.clone() {
                self.cover_scope = Some(
                    self.cover_scope
                        .take()
                        .map_or(other.clone(), |scope| scope.union(other)),
                );
            }
        }
        self.refresh_legacy_cover = self
            .cover_scope
            .as_ref()
            .is_some_and(|scope| scope.has_rotation(rotations));
        self.propagate_cover_refresh(self.refresh_legacy_cover);
    }
    fn propagate_cover_refresh(&mut self, refresh: bool) {
        self.refresh_legacy_cover = refresh;
        if let Some(fallback) = self.epub_pin_fallback.as_mut() {
            fallback.propagate_cover_refresh(refresh);
        }
    }
    /// Capture the admitted outer row before worker-side pin/source derivation.
    pub(crate) fn capture_parent_request_key(&mut self) {
        if matches!(self.catalog_target, RequestCatalog::Parent { .. })
            && self.parent_request_key.is_none()
        {
            self.parent_request_key = cache_key_for_request(self).map(|key| key.into_owned());
        }
    }

    /// A video/frame pin is a prepared memory asset with no source decode route.
    pub(crate) fn uses_memory_pin_seed(&self) -> bool {
        self.folder_thumb_provenance == Some(crate::catalog::FolderThumbProvenance::Seeded)
            && self.resolve_override.is_none()
            && self.zip_entry.is_none()
            && self.pdf_page.is_none()
    }

    /// A derived source still completes the outer UI request, including its row.
    fn inherit_request_identity_from(&mut self, outer: &Self) {
        self.refresh_legacy_cover = outer.refresh_legacy_cover;
        self.books_root = outer.books_root.clone();
        self.idx = outer.idx;
        self.request_id = outer.request_id;
        self.items_gen = outer.items_gen;
        self.input_seq = outer.input_seq;
        self.pdf_render_validity = outer.pdf_render_validity.clone();
        self.priority = outer.priority;
        self.catalog_target = outer.catalog_target.clone();
        self.parent_observed = outer.parent_observed;
        self.parent_request_key = outer.parent_request_key.clone();
        self.cover_auto_crop_scope = outer.cover_auto_crop_scope.clone();
    }

    /// The source variant owns this distinction; idx is unused for catalog work.
    pub(crate) fn grid_index(&self) -> Option<usize> {
        match self.raw_source {
            LoadRequestSource::AudioArtPrune { .. } => None,
            _ => Some(self.idx),
        }
    }
}

/// Grid prefetch is bounded by the worker bbox. Foreground requests use the exact
/// App-owned keep set and must not force that bbox to span distant seek pages.
pub fn thumbnail_request_in_keep(
    priority: bool,
    still_seek_exact: bool,
    idx: usize,
    keep_start: usize,
    keep_end: usize,
) -> bool {
    (idx >= keep_start && idx < keep_end) || (priority && still_seek_exact)
}

/// Read the owning context's live projection at every worker cancellation checkpoint.
pub(crate) fn thumbnail_request_in_current_keep(
    req: &LoadRequest,
    still_seek_pages: Option<&std::sync::RwLock<std::collections::HashSet<usize>>>,
    keep_start: usize,
    keep_end: usize,
) -> bool {
    let exact = req.priority
        && still_seek_pages
            .and_then(|shared| shared.read().ok())
            .is_some_and(|pages| pages.contains(&req.idx));
    thumbnail_request_in_keep(req.priority, exact, req.idx, keep_start, keep_end)
}

// -----------------------------------------------------------------------
// キャッシュキー定数 (app.rs / ベンチマーク bin から参照)
// -----------------------------------------------------------------------

/// カタログ内の ZipFile サムネイル用キャッシュキープレフィックス
pub const CACHE_KEY_ZIP: &str = "zipthumb:";
/// カタログ内の PdfFile サムネイル用キャッシュキープレフィックス
pub const CACHE_KEY_PDF: &str = "pdfthumb:";
/// カタログ内の変換済みアーカイブ (RAR/7z/LZH) サムネイル用キャッシュキープレフィックス
pub const CACHE_KEY_ARCHIVE: &str = "archivethumb:";
/// カタログ内のフォルダサムネイル用キャッシュキープレフィックス
pub const CACHE_KEY_FOLDER: &str = "folderthumb:";
/// フォルダ代表サムネの自動選定アルゴリズム世代。
///
/// cache key に含めることで、番号順などの選定ロジックを変えたときだけ古い代表
/// サムネを避けて再スキャンする。フォルダ内容の変更を毎回検査する目的ではない。
/// 旧 `folderthumb:{dirname}` 形式を v1 相当とみなし、明示版は v2 から始める。
pub const FOLDER_THUMB_AUTO_ALGO_VERSION: u32 = 3;

/// 親コンテナ (フォルダ / ZIP / PDF) に手動ピンが付いているときに、cache key の
/// 後ろに `#pin:` 区切りで pin の identity を埋め込む (docs/virtual-folders.md §3.1)。
/// pin の付け替え / target 変更で自然に key が変わって古い WebP を catch しない。
pub const CACHE_KEY_PIN_SUFFIX: &str = "#pin:";

/// pin 解決時の dispatch 戦略。
///
/// 通常 (pin なし) は `LoadRequest::cache_key_override` の prefix で is_folder_thumb /
/// is_zip_thumb を判定するが、pin がある場合は cache key を親 (folderthumb 等) に
/// 揃えるので prefix では target 種別が分からない。`LoadRequest::resolve_override` を
/// `Some` にしてここで明示する。
///
/// PdfFirstPage / PdfPage / ZipEntry は `pdf_page` / `zip_entry` フィールドで
/// 暗黙に dispatch されるので、ここには載せない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolveStrategy {
    /// `req.path` を直接画像として decode
    DirectImage,
    /// `req.path` はフォルダ。`resolve_folder_thumb_image` で代表画像を選ぶ
    FolderRepresentative,
    /// `req.path` は ZIP。`zip_loader::read_first_image_bytes` で先頭画像を取り出す
    ZipFirstImage,
    /// `req.path` は ZIP。`LoadRequest::zip_dir_prefix` の部分木代表画像を取り出す
    ZipDirRepresentative,
}

/// Drive-list thumbnails are cache-only: the UI thread checks the local pin DB
/// and asks the worker to use an already-cataloged pinned thumbnail. Missing
/// cache falls back to the fixed drive icon instead of touching the drive.
#[derive(Clone)]
pub struct PinnedOnlyRequest {
    pub cache_key_prefix: String,
    pub seed_proof: Option<DriveListSeedProof>,
    /// The typed root pin. Child pin lookups run in this worker.
    pub source: crate::folder_thumb_pins::FolderPinSource,
}

#[derive(Clone)]
pub enum DriveListSeedProof {
    /// The parent catalog proof or direct root pin names an EPUB page.
    EpubPath(std::path::PathBuf),
}

fn with_pin_generation(key: String, generation: Option<(i64, i64)>) -> String {
    generation.map_or_else(|| key.clone(), |pair| pin_key_with_generation(&key, pair))
}

fn pin_key_with_generation(key: &str, (mtime, size): (i64, i64)) -> String {
    format!("{key}|generation:{mtime}:{size}")
}
/// Ctrl+G アグリゲートビューの「代表サムネ」用キャッシュキープレフィックス (v0.8.1)。
/// filename 単体だと別コンテナ同士の同名画像 (例: `cover.jpg`) でキャッシュ衝突し、
/// placeholder mtime=0 で相手の thumb を読み込んでしまうため、**コンテナ path 丸ごと**
/// をキーに含める。通常フォルダ閲覧とは別空間なので互いを上書きしない。
pub const CACHE_KEY_SEARCH_REP: &str = "searchrep:";

/// `LoadRequest` から catalog の検索キー (filename) を取り出す。
///
/// 優先順位:
/// 1. `cache_key_override` (フォルダ代表 / ZipFile / PdfFile / pin など)
/// 2. `pdf_page` → `pdf_page_cache_key(page_num)`
/// 3. `zip_entry`
/// 4. fallback: `req.path.file_name()`
///
/// `None` を返すのは `req.path` から file_name が取れない異常ケース。
/// ワーカー本体は空文字 fallback で動くが、`auto_aspect` の seed フェーズは
/// `None` を skip 対象として使うため Option で返している。
///
/// 詳細: [docs/auto-thumb-aspect-plan.md §4.1.2](../../docs/auto-thumb-aspect-plan.md)
pub fn cache_key_for_request(req: &LoadRequest) -> Option<std::borrow::Cow<'_, str>> {
    match catalog_row_kind(
        req.cache_key_override.as_deref(),
        req.zip_entry.as_deref(),
        req.pdf_page,
    ) {
        CatalogRowKind::Override(key) => {
            if is_representative_cache_key(key) {
                Some(std::borrow::Cow::Owned(
                    representative_cache_key_for_policy_with_auto_in_archive(
                        key,
                        &req.file_type_visibility,
                        req.auto_cover_crop,
                        Some(&req.path),
                    ),
                ))
            } else {
                Some(std::borrow::Cow::Borrowed(key))
            }
        }
        CatalogRowKind::PdfPage(page_num) => Some(std::borrow::Cow::Owned(
            crate::grid_item::pdf_page_cache_key(page_num),
        )),
        CatalogRowKind::ZipPage(name) => Some(std::borrow::Cow::Borrowed(name)),
        CatalogRowKind::File => req
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .map(std::borrow::Cow::Borrowed),
    }
}

/// Classify the row being saved, independently of the resolved cover's source.
/// An override always names an outer tile, even when it reads a book page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CatalogRowKind<'a> {
    Override(&'a str),
    PdfPage(u32),
    ZipPage(&'a str),
    File,
}

fn catalog_row_kind<'a>(
    key_override: Option<&'a str>,
    zip_entry: Option<&'a str>,
    pdf_page: Option<u32>,
) -> CatalogRowKind<'a> {
    if let Some(key) = key_override {
        CatalogRowKind::Override(key)
    } else if let Some(page) = pdf_page {
        CatalogRowKind::PdfPage(page)
    } else if let Some(entry) = zip_entry {
        CatalogRowKind::ZipPage(entry)
    } else {
        CatalogRowKind::File
    }
}

impl CatalogRowKind<'_> {
    fn save_dims_only(self, decision: CacheDecision) -> bool {
        decision.cache_book_cover_only
            && match self {
                Self::PdfPage(_) => true,
                Self::ZipPage(entry) => !crate::raw_format::is_raw_path(Path::new(entry)),
                Self::Override(_) | Self::File => false,
            }
    }
}

fn is_representative_cache_key(key: &str) -> bool {
    [
        CACHE_KEY_FOLDER,
        CACHE_KEY_ZIP,
        CACHE_KEY_PDF,
        CACHE_KEY_ARCHIVE,
        CACHE_KEY_SEARCH_REP,
        "zipdir:",
    ]
    .into_iter()
    .any(|prefix| key.starts_with(prefix))
}

/// Policy values belong to derived representative caches; individual page/image decode caches
/// retain their released keys. The all-visible policy may reuse released representative rows.
pub fn representative_cache_key_for_policy(
    key: &str,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> String {
    representative_cache_key_for_policy_with_auto(key, policy, None)
}

pub(crate) fn representative_cache_key_for_policy_with_auto(
    key: &str,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    auto: Option<crate::cover_auto_crop::AutoCropIdentity>,
) -> String {
    representative_cache_key_for_policy_with_auto_in_archive(key, policy, auto, None)
}

/// The logical archive tile keeps one key across Direct/CachedZip/Pending.
/// ZipDir instead belongs to the physical tree being read, including pinned
/// directories whose logical pin root can still be the original RAR.
pub(crate) fn auto_token(
    key: &str,
    physical_archive: Option<&Path>,
    identity: crate::cover_auto_crop::AutoCropIdentity,
) -> &'static str {
    if key.starts_with("archivethumb:rar:")
        || (key.starts_with("zipdir:")
            && physical_archive.is_some_and(crate::rar_loader::is_rar_path))
    {
        return match identity.binding {
            crate::settings::ReadingDirection::Rtl => "v4r:rtl",
            crate::settings::ReadingDirection::Ltr => "v4r:ltr",
        };
    }
    identity.suffix_for_key(key)
}

pub(crate) fn representative_cache_key_for_policy_with_auto_in_archive(
    key: &str,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    auto: Option<crate::cover_auto_crop::AutoCropIdentity>,
    physical_archive: Option<&Path>,
) -> String {
    if !is_representative_cache_key(key) {
        return key.to_owned();
    }
    // The builder emits exactly one auto token immediately before the first
    // #pin:, or at the end of an unpinned key. In particular, |generation: is
    // not a delimiter here: it can be literal ZIP name text, and the released
    // policy function treats an unpinned generation as part of its base.
    let without_auto =
        representative_auto_crop_key_parts(key).map(|(base, _, pin)| format!("{base}{pin}"));
    let mut normalized = released_representative_cache_key_for_policy(
        without_auto.as_deref().unwrap_or(key),
        policy,
    );
    if let Some(auto) = auto {
        let split = normalized
            .find(CACHE_KEY_PIN_SUFFIX)
            .unwrap_or(normalized.len());
        normalized.insert_str(
            split,
            &format!(
                "|autocrop:{}",
                auto_token(&normalized, physical_archive, auto)
            ),
        );
    }
    normalized
}

/// Recognize only a representative's derived suffix at the builder's position.
/// Returns the base, exact token, and pinned tail. Ordinary ZIP page names may
/// contain every delimiter here and must never be interpreted as derived keys.
pub(crate) fn representative_auto_crop_key_parts(key: &str) -> Option<(&str, &str, &str)> {
    if !is_representative_cache_key(key) {
        return None;
    }
    let split = key.find(CACHE_KEY_PIN_SUFFIX).unwrap_or(key.len());
    let (base, pin) = key.split_at(split);
    for token in [
        "|autocrop:v4:rtl",
        "|autocrop:v4:ltr",
        "|autocrop:v4f:rtl",
        "|autocrop:v4f:ltr",
        "|autocrop:v4r:rtl",
        "|autocrop:v4r:ltr",
        "|autocrop:v3:rtl",
        "|autocrop:v3:ltr",
        "|autocrop:v3f:rtl",
        "|autocrop:v3f:ltr",
        "|autocrop:v2:rtl",
        "|autocrop:v2:ltr",
        "|autocrop:v2f:rtl",
        "|autocrop:v2f:ltr",
        "|autocrop:v1:rtl",
        "|autocrop:v1:ltr",
    ] {
        if token.starts_with("|autocrop:v4r:")
            && !key.starts_with("archivethumb:rar:")
            && !key.starts_with("zipdir:")
        {
            continue;
        }
        // Folder-only versions are emitted only for folder representatives. On another kind they
        // remains literal source text, just like any unknown derived token.
        if (token.starts_with("|autocrop:v4f:")
            || token.starts_with("|autocrop:v3f:")
            || token.starts_with("|autocrop:v2f:"))
            && !key.starts_with(CACHE_KEY_FOLDER)
        {
            continue;
        }
        if let Some(base) = base.strip_suffix(token) {
            return Some((base, token, pin));
        }
    }
    None
}

/// Only K2 may reuse the old, already-cropped child pixels. Keep the same
/// unambiguous suffix position as the builder, including pinned EPUB tails.
fn legacy_auto_child_keys(key: &str) -> Option<[String; 2]> {
    let (base, token, tail) = representative_auto_crop_key_parts(key)?;
    let binding = token.strip_prefix("|autocrop:v4:")?;
    let other = if binding == "rtl" { "ltr" } else { "rtl" };
    Some([
        format!("{base}|autocrop:v1:{binding}{tail}"),
        format!("{base}|autocrop:v1:{other}{tail}"),
    ])
}

// Keep the released (c4e92e5df) policy algorithm intact. Auto normalization is
// deliberately a separate step so arbitrary ZIP names retain its exact spelling.
fn released_representative_cache_key_for_policy(
    key: &str,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> String {
    if !is_representative_cache_key(key) {
        return key.to_owned();
    }
    let split = key.find(CACHE_KEY_PIN_SUFFIX).unwrap_or(key.len());
    let (base, pin) = key.split_at(split);
    let base = base
        .rsplit_once("|types:")
        .filter(|(_, fingerprint)| {
            fingerprint.len() == 16 && fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .map_or(base, |(base, _)| base);
    if policy.is_all_visible() {
        format!("{base}{pin}")
    } else {
        let suffix = format!("|types:{:016x}", policy.fingerprint());
        format!("{base}{suffix}{pin}")
    }
}

pub fn resolved_pin_allowed(
    target: &crate::folder_thumb_pins::ResolvedPinTarget,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> bool {
    use crate::file_type_visibility::FileTypeCategory as C;
    use crate::folder_thumb_pins::ResolvedKind as K;
    match target.kind {
        K::Folder => true,
        K::Image => policy.allows_path(
            if crate::raw_format::is_raw_path(&target.abs_path) {
                C::Raw
            } else {
                C::Image
            },
            &target.abs_path,
        ),
        K::Video => policy.allows_path(C::Video, &target.abs_path),
        K::ZipEntry => {
            policy.allows_physical_file(&target.abs_path)
                && target
                    .zip_entry
                    .as_deref()
                    .is_some_and(|entry| policy.allows_physical_file(Path::new(entry)))
        }
        K::ZipFirstImage | K::ArchiveFirstImage | K::ZipDirRepresentative => {
            policy.allows_physical_file(&target.abs_path)
        }
        K::PdfFirstPage | K::PdfPage => policy.allows_path(
            if is_epub_path(&target.abs_path) {
                C::Epub
            } else {
                C::Pdf
            },
            &target.abs_path,
        ),
    }
}

pub fn folder_pin_source_allowed(
    container: &Path,
    source: &crate::folder_thumb_pins::FolderPinSource,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> bool {
    use crate::file_type_visibility::FileTypeCategory as C;
    use crate::folder_thumb_pins::{FileKind, FolderPinSource};
    match source {
        FolderPinSource::File { rel, kind } => {
            let path = container.join(rel);
            match kind {
                FileKind::Folder => true,
                FileKind::Image => policy.allows_path(
                    if crate::raw_format::is_raw_path(&path) {
                        C::Raw
                    } else {
                        C::Image
                    },
                    &path,
                ),
                FileKind::Video => policy.allows_path(C::Video, &path),
                FileKind::ZipFile => policy.allows_path(C::Zip, &path),
                FileKind::PdfFile => {
                    policy.allows_path(if is_epub_path(&path) { C::Epub } else { C::Pdf }, &path)
                }
                FileKind::ConvertibleArchive => policy.allows_physical_file(&path),
            }
        }
        FolderPinSource::ZipEntry { zip_rel, entry } => {
            let path = if zip_rel.is_empty() {
                container.to_path_buf()
            } else {
                container.join(zip_rel)
            };
            policy.allows_physical_file(&path) && policy.allows_physical_file(Path::new(entry))
        }
        FolderPinSource::ZipDir { zip_rel, .. } => {
            policy.allows_physical_file(&container.join(zip_rel))
        }
        FolderPinSource::PdfPage { pdf_rel, .. } => {
            let path = if pdf_rel.is_empty() {
                container.to_path_buf()
            } else {
                container.join(pdf_rel)
            };
            policy.allows_path(if is_epub_path(&path) { C::Epub } else { C::Pdf }, &path)
        }
    }
}

/// Run only on the direct pin's source worker. Catalog-only parent/drive reads rely on the
/// policy-scoped row written by that worker and never reopen an archive to choose a winner.
pub(crate) fn policy_archive_pin_visible(req: &LoadRequest, cancel: Option<&AtomicBool>) -> bool {
    if let Some(entry) = req.zip_entry.as_deref() {
        if !req
            .file_type_visibility
            .allows_physical_file(Path::new(entry))
        {
            return false;
        }
        if !req.file_type_visibility.requires_archive_origins() {
            return true;
        }
    }
    let Ok(enumeration) =
        crate::zip_loader::enumerate_image_entries_detailed_with_cancel(&req.path, cancel)
    else {
        return false;
    };
    enumeration.entries.iter().any(|entry| {
        req.zip_entry
            .as_deref()
            .is_none_or(|name| entry.entry_name == name)
            && req
                .zip_dir_prefix
                .as_deref()
                .is_none_or(|prefix| entry.entry_name.starts_with(prefix))
            && req
                .file_type_visibility
                .allows_physical_file(Path::new(&entry.entry_name))
            && entry
                .container_ancestry
                .iter()
                .all(|origin| origin.allows(&req.file_type_visibility))
    })
}

/// フォルダ代表サムネの自動選定用 cache key を組み立てる。
///
/// `identity` はフォルダ名または full path。ソート種別・探索深度・アルゴリズム世代を
/// key に含め、設定やロジックが変わったときだけ古い自動代表サムネを読まないようにする。
pub fn folder_thumb_auto_cache_key(
    identity: &str,
    sort: crate::settings::SortOrder,
    depth: u32,
) -> String {
    folder_thumb_cache_key(
        identity,
        sort,
        depth,
        crate::catalog::FolderThumbProvenance::AutoSelected,
    )
}

pub fn folder_thumb_cache_key(
    identity: &str,
    sort: crate::settings::SortOrder,
    depth: u32,
    provenance: crate::catalog::FolderThumbProvenance,
) -> String {
    let sort = sort.sanitized_for_folder_thumb();
    let sort_token = match sort {
        crate::settings::SortOrder::FileName => "name",
        crate::settings::SortOrder::Numeric => "numeric",
        crate::settings::SortOrder::DateAsc => "date-asc",
        crate::settings::SortOrder::DateDesc => "date-desc",
        crate::settings::SortOrder::FileNameDesc
        | crate::settings::SortOrder::NumericDesc
        | crate::settings::SortOrder::SizeAsc
        | crate::settings::SortOrder::SizeDesc
        | crate::settings::SortOrder::DurationAsc
        | crate::settings::SortOrder::DurationDesc
        | crate::settings::SortOrder::PageCountAsc
        | crate::settings::SortOrder::PageCountDesc
        | crate::settings::SortOrder::RatingAsc
        | crate::settings::SortOrder::RatingDesc
        | crate::settings::SortOrder::Shuffle => "name",
    };
    let version = match provenance {
        crate::catalog::FolderThumbProvenance::AutoSelected => FOLDER_THUMB_AUTO_ALGO_VERSION,
        crate::catalog::FolderThumbProvenance::Seeded => 2,
    };
    format!("{CACHE_KEY_FOLDER}auto-v{version}:{sort_token}:d{depth}:{identity}")
}

/// Folder item の自動代表 cache key を、通常一覧と再帰 cache-only 参照で同じ規則から作る。
///
/// ドライブルートや集約ビューは同名衝突を避けるため full path、それ以外は basename を
/// identity にする。再帰探索側は物理フォルダだけを扱うため、直上がドライブ / share root
/// かどうかから `use_full_path` を決めてこの helper を呼ぶ。
pub fn folder_thumb_auto_cache_key_for_path(
    path: &Path,
    use_full_path: bool,
    sort: crate::settings::SortOrder,
    depth: u32,
) -> Option<String> {
    folder_thumb_cache_key_for_path(
        path,
        use_full_path,
        sort,
        depth,
        crate::catalog::FolderThumbProvenance::AutoSelected,
    )
}

pub fn folder_thumb_grid_cache_key_for_path(
    path: &Path,
    use_full_path: bool,
    sort: crate::settings::SortOrder,
    depth: u32,
) -> Option<String> {
    folder_thumb_auto_cache_key_for_path(path, use_full_path, sort, depth)
        .map(|key| key.replacen("folderthumb:auto-v3:", "folderthumb:grid4-v1:", 1))
}

pub fn folder_thumb_cache_key_for_path(
    path: &Path,
    use_full_path: bool,
    sort: crate::settings::SortOrder,
    depth: u32,
    provenance: crate::catalog::FolderThumbProvenance,
) -> Option<String> {
    let identity = if use_full_path {
        path.to_string_lossy().into_owned()
    } else {
        path.file_name().and_then(|name| name.to_str())?.to_owned()
    };
    Some(folder_thumb_cache_key(&identity, sort, depth, provenance))
}

// -----------------------------------------------------------------------
// 共通型
// -----------------------------------------------------------------------

/// 編集プレビュー由来サムネイルの、色調補正用に分離した下地と注釈。
pub struct ThumbEditPreviewAdjustment {
    pub base: egui::ColorImage,
    pub annotation_layers: Vec<crate::edit_preview_cache::CachedAnnotationLayer>,
}

/// UI へ渡すサムネイル画像の生成元。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbLoadOrigin {
    /// 元画像 / ZIP entry / PDF render を、表示要求の上限を評価して生成した画像。
    ///
    /// `evaluated_display_px` は実際の出力寸法ではなく、この生成処理が満たそうと
    /// 評価した表示要求。整数アスペクト比の制約で出力が小さくなっても、同じ要求を
    /// 再実行して結果が変わらないことを UI 側で判定するために保持する。
    SourceGenerated { evaluated_display_px: u32 },
    /// 動画 Shell API など、一覧の表示要求に対する source resize ではない完成画像。
    /// この variant は表示要求を満たしたという coverage を持たない。
    SourceIntrinsic,
    /// 通常の WebP cache hit。元ソースからの idle quality-upgrade が可能。
    UpgradeableCache,
    /// 編集 preview、drive-list、再帰 pin 伝播など、WebP 自体を完成ソースとして扱う画像。
    /// `from_cache()` は true を返すが、idle quality-upgrade へ再投入しない。
    FinalCache,
    /// Drive-list child row shown while its current writer key is checked.
    /// The request remains pending until validation finishes.
    DriveListChildSeed,
    /// No current child row exists; discard a provisional seed and show the drive icon.
    DriveListChildMiss,
    /// 永続 edit-preview cache から読んだ完成画像。`epoch` は DB row read の直前に
    /// snapshot し、whole-cache clear 後に遅着した結果を UI 側で破棄する。
    EditPreviewCache { epoch: u64 },
}

impl ThumbLoadOrigin {
    pub fn from_cache(self) -> bool {
        matches!(
            self,
            Self::UpgradeableCache
                | Self::FinalCache
                | Self::DriveListChildSeed
                | Self::EditPreviewCache { .. }
        )
    }

    pub fn blocks_idle_upgrade(self) -> bool {
        matches!(
            self,
            Self::SourceIntrinsic
                | Self::FinalCache
                | Self::DriveListChildSeed
                | Self::DriveListChildMiss
                | Self::EditPreviewCache { .. }
        )
    }

    /// Whether a thumbnail result may still be installed after an edit-preview whole-cache clear.
    /// Other origins are independent of that cache generation.
    pub fn matches_edit_preview_epoch(self, current: Option<u64>) -> bool {
        match self {
            Self::EditPreviewCache { epoch } => current == Some(epoch),
            _ => true,
        }
    }

    pub fn edit_preview_epoch(self) -> Option<u64> {
        match self {
            Self::EditPreviewCache { epoch } => Some(epoch),
            _ => None,
        }
    }
}

/// Registered requests belong to one viewer lifecycle owner; standalone consumers
/// (Remote and benchmarks) do not register with that owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThumbnailRequestId {
    #[default]
    Standalone,
    Registered(u64),
}

/// One terminal/result owner; correlation stays outside the mutually exclusive payload.
pub struct ThumbMsg {
    pub idx: usize,
    pub input_seq: u64,
    pub items_gen: u64,
    pub request_id: ThumbnailRequestId,
    pub payload: ThumbMsgPayload,
}

pub enum ThumbMsgPayload {
    /// The producer has finished; only image adoption/discard remains.
    Pixels(ThumbPixels),
    /// The producer will send Finalized after cache save/admission or its omission.
    SourcePixels(ThumbPixels),
    /// Drive child seed awaiting validation or replacement by terminal Pixels.
    ProvisionalPixels(ThumbPixels),
    NoArt,
    /// Cache lookup ended without pixels; source admission awaits archive judgement.
    CacheOnlyMiss,
    /// Local RAW half development was not submitted; demand awaits foreground or size change.
    AwaitingForeground {
        display_px: u32,
    },
    Failed {
        origin: ThumbLoadOrigin,
    },
    Canceled,
    /// Source pixels were already sent; cache-save admission is now complete.
    Finalized,
}

pub struct ThumbPixels {
    pub composite_rotation: Option<crate::catalog::CompositeRotationSnapshot>,
    pub auto_material: crate::cover_auto_material::AutoMaterial,
    pub cover: CoverIdentity,
    /// Worker-observed physical archive; never persisted in catalog/cache rows.
    pub(crate) converted_source_binding: Option<ConvertedSourceBinding>,
    pub image: egui::ColorImage,
    pub origin: ThumbLoadOrigin,
    pub from_edit_preview: bool,
    pub edit_preview_adjustment: Option<ThumbEditPreviewAdjustment>,
    pub source_coverage: crate::source_coverage::SourceCoverage,
    pub source_dims: Option<(u32, u32)>,
    pub layout_dims: Option<(u32, u32)>,
}

impl ThumbMsg {
    pub fn with_composite_rotation(
        mut self,
        snapshot: Option<crate::catalog::CompositeRotationSnapshot>,
    ) -> Self {
        match &mut self.payload {
            ThumbMsgPayload::Pixels(p)
            | ThumbMsgPayload::SourcePixels(p)
            | ThumbMsgPayload::ProvisionalPixels(p) => p.composite_rotation = snapshot,
            _ => {}
        }
        self
    }
    pub(crate) fn with_converted_source_binding(
        mut self,
        binding: Option<ConvertedSourceBinding>,
    ) -> Self {
        match &mut self.payload {
            ThumbMsgPayload::Pixels(p)
            | ThumbMsgPayload::SourcePixels(p)
            | ThumbMsgPayload::ProvisionalPixels(p) => p.converted_source_binding = binding,
            _ => {}
        }
        self
    }
    pub fn with_auto_material(
        mut self,
        material: crate::cover_auto_material::AutoMaterial,
    ) -> Self {
        match &mut self.payload {
            ThumbMsgPayload::Pixels(p)
            | ThumbMsgPayload::SourcePixels(p)
            | ThumbMsgPayload::ProvisionalPixels(p) => p.auto_material = material,
            _ => {}
        }
        self
    }
    pub fn with_cover(mut self, cover: CoverIdentity) -> Self {
        match &mut self.payload {
            ThumbMsgPayload::Pixels(p)
            | ThumbMsgPayload::SourcePixels(p)
            | ThumbMsgPayload::ProvisionalPixels(p) => p.cover = cover,
            _ => {}
        }
        self
    }
    /// Migration boundary for existing producers; invalid combinations never enter a queue.
    #[allow(clippy::too_many_arguments)]
    pub fn from_legacy_parts(
        idx: usize,
        image: Option<egui::ColorImage>,
        origin: ThumbLoadOrigin,
        from_edit_preview: bool,
        edit_preview_adjustment: Option<ThumbEditPreviewAdjustment>,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
        canceled: bool,
        finalized: bool,
        input_seq: u64,
        items_gen: u64,
    ) -> Self {
        assert!(
            !(canceled && finalized),
            "thumbnail cancellation and finalization are exclusive"
        );
        assert!(
            !(image.is_some() && (canceled || finalized)),
            "thumbnail pixels cannot be a terminal-only signal"
        );
        let payload = if canceled {
            ThumbMsgPayload::Canceled
        } else if finalized {
            ThumbMsgPayload::Finalized
        } else if let Some(image) = image {
            ThumbMsgPayload::Pixels(ThumbPixels {
                composite_rotation: None,
                auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                cover: CoverIdentity::Unrotatable,
                converted_source_binding: None,
                image,
                origin,
                from_edit_preview,
                edit_preview_adjustment,
                source_coverage: if from_edit_preview {
                    crate::source_coverage::SourceCoverage::Unknown
                } else {
                    crate::source_coverage::SourceCoverage::FullSource
                },
                source_dims,
                layout_dims,
            })
        } else {
            ThumbMsgPayload::Failed { origin }
        };
        Self {
            idx,
            input_seq,
            items_gen,
            request_id: ThumbnailRequestId::Standalone,
            payload,
        }
    }

    pub fn with_request_id(mut self, request_id: ThumbnailRequestId) -> Self {
        self.request_id = request_id;
        self
    }

    /// Material metadata belongs to these pixels, never to the current crop settings.
    pub fn with_source_coverage(
        mut self,
        coverage: crate::source_coverage::SourceCoverage,
    ) -> Self {
        match &mut self.payload {
            ThumbMsgPayload::Pixels(pixels)
            | ThumbMsgPayload::SourcePixels(pixels)
            | ThumbMsgPayload::ProvisionalPixels(pixels) => pixels.source_coverage = coverage,
            _ => panic!("source coverage requires thumbnail pixels"),
        }
        self
    }

    /// Explicit producer contract; image origin does not establish completion.
    pub fn source_pixels(mut self) -> Self {
        self.payload = match self.payload {
            ThumbMsgPayload::Pixels(pixels) => ThumbMsgPayload::SourcePixels(pixels),
            _ => panic!("source_pixels requires terminal Pixels"),
        };
        self
    }

    pub fn provisional_pixels(mut self) -> Self {
        self.payload = match self.payload {
            ThumbMsgPayload::Pixels(pixels) => ThumbMsgPayload::ProvisionalPixels(pixels),
            _ => panic!("provisional_pixels requires terminal Pixels"),
        };
        self
    }

    pub fn pixels(&self) -> Option<&ThumbPixels> {
        match &self.payload {
            ThumbMsgPayload::Pixels(pixels)
            | ThumbMsgPayload::SourcePixels(pixels)
            | ThumbMsgPayload::ProvisionalPixels(pixels) => Some(pixels),
            _ => None,
        }
    }
    pub fn into_pixels(self) -> Option<ThumbPixels> {
        match self.payload {
            ThumbMsgPayload::Pixels(pixels)
            | ThumbMsgPayload::SourcePixels(pixels)
            | ThumbMsgPayload::ProvisionalPixels(pixels) => Some(pixels),
            _ => None,
        }
    }
    pub fn is_canceled(&self) -> bool {
        matches!(self.payload, ThumbMsgPayload::Canceled)
    }
    pub fn is_finalized(&self) -> bool {
        matches!(self.payload, ThumbMsgPayload::Finalized)
    }
}

/// 段階 B: サムネイル読み込み要求。
///
/// UI スレッドが `reload_queue` に push し、永続ワーカースレッドが pop して処理する。
/// ワーカーはまず `cache_map` を参照し、ヒットすれば WebP デコード、
/// ミスすれば `load_one_cached` に委譲する。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoadSourcePolicy {
    /// 永続キャッシュを先に確認し、miss なら元ソースを読む通常要求。
    #[default]
    CacheOrSource,
    /// 永続キャッシュだけを確認し、miss でも元ソースを開かない要求。
    CacheOnly,
    /// 永続キャッシュを迂回し、元ソースから再生成する品質 upgrade 要求。
    SourceOnly,
}

impl LoadSourcePolicy {
    pub fn allows_cache(self) -> bool {
        !matches!(self, Self::SourceOnly)
    }

    pub fn allows_source(self) -> bool {
        !matches!(self, Self::CacheOnly)
    }

    pub fn bypasses_cache(self) -> bool {
        matches!(self, Self::SourceOnly)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PdfStampPolicy {
    #[default]
    CallerFileAttributes,
    ResolveInWorker,
    /// The caller already pinned the target and stamped this request before queueing it.
    Resolved(crate::pdf_loader::ReadTarget),
}

pub(crate) fn stamp_resolved_pdf_request(
    req: &LoadRequest,
    read: &crate::pdf_loader::ReadTarget,
) -> Option<LoadRequest> {
    let (mtime, file_size) = read.stamp.generation_catalog_pair()?;
    let mut stamped = req.clone();
    stamped.mtime = mtime;
    stamped.file_size = file_size;
    if let Some(key) = stamped.cache_key_override.as_mut()
        && key.contains(CACHE_KEY_PIN_SUFFIX)
    {
        *key = pin_key_with_generation(key, (mtime, file_size));
    }
    Some(stamped)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrepareRequestError {
    NotConverted,
    Unavailable,
}

/// A book tile permits extraction only after UI admission captures its work context.
#[derive(Clone, Default)]
pub enum EpubCoverRequest {
    #[default]
    Disabled,
    Automatic,
    Prepared {
        cache_dir: std::path::PathBuf,
        admission: crate::catalog::CatalogAdmission,
        io_sem: Arc<crate::io_semaphore::GlobalIoSemaphore>,
    },
}

/// A book's extracted art cannot re-enter PDF resolution after NotConverted.
#[derive(Clone)]
pub enum PinFallback {
    /// Folder/archive automatic selection retains the ordinary thumbnail route.
    Automatic(Box<LoadRequest>),
    /// An EPUB book pin can fall back only to unrotatable embedded art.
    EpubBookCover(Box<LoadRequest>),
}

// Recursive request facts (scope, context, cancellation identity) apply to both
// kinds. Execution dispatch must match the enum, not infer it from those facts.
impl std::ops::Deref for PinFallback {
    type Target = LoadRequest;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Automatic(request) | Self::EpubBookCover(request) => request,
        }
    }
}
impl std::ops::DerefMut for PinFallback {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Automatic(request) | Self::EpubBookCover(request) => request,
        }
    }
}

impl LoadRequest {
    pub(crate) fn prepare_epub_cover(
        &mut self,
        io_sem: &Arc<crate::io_semaphore::GlobalIoSemaphore>,
    ) {
        if matches!(self.epub_cover, EpubCoverRequest::Automatic) {
            let cache_dir = crate::catalog::default_cache_dir();
            self.epub_cover = EpubCoverRequest::Prepared {
                admission: crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit(),
                cache_dir,
                io_sem: Arc::clone(io_sem),
            };
        }
        if let Some(fallback) = self.epub_pin_fallback.as_mut() {
            fallback.prepare_epub_cover(io_sem);
        }
    }
}

/// Resolve the EPUB lease and its cache stamp before any cache lookup.
/// The caller retains this same lease through rendering.
pub(crate) fn prepare_load_request_stamp(
    req: &LoadRequest,
) -> Result<Option<(LoadRequest, crate::pdf_loader::ReadTarget)>, PrepareRequestError> {
    match &req.pdf_stamp_policy {
        PdfStampPolicy::ResolveInWorker => {
            match crate::pdf_loader::resolve_read_target(&req.path) {
                Ok(read) => {
                    let Some(stamped) = stamp_resolved_pdf_request(req, &read) else {
                        return Err(PrepareRequestError::Unavailable);
                    };
                    Ok(Some((stamped, read)))
                }
                Err(crate::pdf_loader::PdfReadError::NotConverted) => {
                    Err(PrepareRequestError::NotConverted)
                }
                Err(_) => Err(PrepareRequestError::Unavailable),
            }
        }
        PdfStampPolicy::Resolved(read) => {
            if read
                .stamp
                .generation_catalog_pair()
                .is_some_and(|stamp| (req.mtime, req.file_size) != stamp)
            {
                return Err(PrepareRequestError::Unavailable);
            }
            Ok(Some((req.clone(), read.clone())))
        }
        PdfStampPolicy::CallerFileAttributes => Ok(None),
    }
}

/// Source selection only; cache lookup and thumbnail lifecycle stay with the caller.
#[derive(Clone, Debug)]
pub(crate) enum ReadLocation {
    File(std::path::PathBuf),
    Video(std::path::PathBuf),
    ArchiveEntry {
        archive: std::path::PathBuf,
        entry: String,
    },
    PdfPage {
        pdf: std::path::PathBuf,
        page: u32,
    },
    ChildCached,
    Unreadable {
        cancelled: bool,
    },
}

#[cfg(test)]
thread_local! {
    static VIDEO_BOOK_COVER_READER: std::cell::RefCell<Option<Box<dyn FnMut(&Path, u32) -> Option<(image::DynamicImage, f64)>>>> = const { std::cell::RefCell::new(None) };
}

fn read_video_cover_raster(path: &Path, size: u32) -> Option<(image::DynamicImage, f64)> {
    #[cfg(test)]
    if let Some(result) = VIDEO_BOOK_COVER_READER.with(|reader| {
        reader
            .borrow_mut()
            .as_mut()
            .map(|reader| reader(path, size))
    }) {
        return result;
    }
    let started = std::time::Instant::now();
    let (image, _) = crate::video_thumb::get_video_thumbnail_bounded(
        path,
        size.min(i32::MAX as u32) as i32,
        MAX_DECODED_BYTES as u64,
    );
    let image = image?;
    let rgba = image
        .pixels()
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();
    image::RgbaImage::from_raw(
        image.resolution()[0] as u32,
        image.resolution()[1] as u32,
        rgba,
    )
    .map(|raster| {
        (
            image::DynamicImage::ImageRgba8(raster),
            started.elapsed().as_secs_f64() * 1000.0,
        )
    })
}

/// Worker-only source identity. Resolve the default books directory here, never at UI admission.
pub(crate) fn cover_identity_for_location(
    location: &ReadLocation,
    books_root: Option<&Path>,
) -> CoverIdentity {
    let default_root;
    let root = match books_root {
        Some(root) => root,
        None => {
            default_root = crate::books::default_books_root();
            &default_root
        }
    };
    crate::edit_source::caption_rotation_key(location, Some(root))
        .map_or(CoverIdentity::Unrotatable, CoverIdentity::Page)
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedAutoCover {
    pub(crate) identity: crate::cover_auto_crop::AutoCropIdentity,
    pub(crate) input: AutoCoverInput,
}

#[derive(Clone, Debug)]
pub(crate) enum AutoCoverInput {
    Container,
    FolderPages(Arc<[std::path::PathBuf]>),
}

/// Source-resolution stops, shared by the worker and range dialog. Keep this
/// alongside the resolved input, rather than inferring a cause from None in UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutoCoverSkip {
    Manual { auto_eligible_after_clear: bool },
    Off,
    PinnedFolder,
    ChildRepresentative,
    FolderDisabled,
    NestedZip,
    Unsupported,
}

pub(crate) struct ResolvedRead {
    folder_composite: Option<folder_grid::FolderCompositeInput>,
    pub(crate) location: ReadLocation,
    pub(crate) cover_crop: Option<crate::folder_thumb_pins::CoverCrop>,
    pub(crate) auto_cover_crop: Result<ResolvedAutoCover, AutoCoverSkip>,
    pub(crate) folder_selection_proof: Option<crate::catalog::FolderSelectionProof>,
    pub(crate) preloaded_zip_bytes: Option<Vec<u8>>,
    pub(crate) child_selection: Option<CachedChildSelection>,
    cached_child: Option<CachedPinnedFolderThumb>,
    pub(crate) effective_stamp: (i64, i64),
    needs_heavy_io: bool,
}

impl ResolvedRead {
    fn unreadable(req: &LoadRequest, cancelled: bool) -> Self {
        Self {
            folder_composite: None,
            location: ReadLocation::Unreadable { cancelled },
            cover_crop: None,
            auto_cover_crop: Err(AutoCoverSkip::Unsupported),
            folder_selection_proof: None,
            preloaded_zip_bytes: None,
            child_selection: None,
            cached_child: None,
            effective_stamp: (req.mtime, req.file_size),
            needs_heavy_io: false,
        }
    }
}

pub(crate) fn resolve_read_after_cache_miss(
    req: &LoadRequest,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    cancel: Option<&Arc<AtomicBool>>,
) -> ResolvedRead {
    if req.uses_memory_pin_seed() {
        // A missing video-frame seed has no source decoder. Never fall through
        // to folder auto-selection under its released pinned key.
        return ResolvedRead::unreadable(req, false);
    }

    // キャッシュミス or SourceOnly: フルデコード (+ 必要なら保存)
    // load_one_cached は Source origin を送信する

    // 重い I/O (Folder / ZipFile / ConvertibleArchive / ZipDir) は専用 I/O ワーカーキューで処理されるため、
    // セマフォは不要。I/O ワーカー数 (1-2) で自然に同時実行数が制限される。
    //
    // pin 解決時 (`resolve_override` Some) は **prefix 判定をスキップ**し、
    // 明示された strategy で dispatch する。pin の cache key は親側の prefix
    // (folderthumb / zipthumb / pdfthumb) を保つので、prefix 判定だけだと
    // 「ZIP 内画像を親のフォルダ thumb として scan しようとして失敗」のような
    // ミスマッチが起きる。
    let is_folder_thumb = match req.resolve_override {
        Some(ResolveStrategy::FolderRepresentative) => true,
        Some(_) => false,
        None if req.zip_entry.is_none() && req.pdf_page.is_none() => req
            .cache_key_override
            .as_deref()
            .is_some_and(|k| k.starts_with(CACHE_KEY_FOLDER)),
        None => false,
    };
    let is_zip_thumb = match req.resolve_override {
        Some(ResolveStrategy::ZipFirstImage) => true,
        Some(_) => false,
        None if req.zip_entry.is_none() && req.pdf_page.is_none() => req
            .cache_key_override
            .as_deref()
            .is_some_and(|k| k.starts_with(CACHE_KEY_ZIP)),
        None => false,
    };
    let is_zip_dir_thumb = matches!(
        req.resolve_override,
        Some(ResolveStrategy::ZipDirRepresentative)
    );
    let needs_heavy_io = is_folder_thumb || is_zip_thumb || is_zip_dir_thumb;

    // フォルダサムネイル: フォルダ内の画像を探して代表画像のパスに差し替える。
    // pin-aware: 再帰中に見つけたサブフォルダに pin があれば cascade 解決して
    // leaf 画像、またはその子用に既に生成済みの pin WebP を採用する。
    let mut folder_composite = None;
    let mut folder_video = None;
    let (
        resolved_folder_image,
        folder_cover_crop,
        cached_pinned_folder_thumb,
        folder_selection_proof,
        folder_auto_pages,
    ) = if is_folder_thumb {
        let t_resolve = std::time::Instant::now();
        let (resolution, mut proof) = select_folder_thumb_image_with_policy_and_scope(
            &req.path,
            req.folder_thumb_sort
                .unwrap_or(crate::settings::SortOrder::Numeric),
            req.folder_thumb_depth,
            pin_db,
            &crate::catalog::default_cache_dir(),
            cancel,
            &req.file_type_visibility,
            &req.cover_auto_crop_scope,
            req.auto_cover_crop,
            req.folder_grid,
            req.books_root.as_deref(),
        );
        let resolve_ms = t_resolve.elapsed().as_secs_f64() * 1000.0;
        if resolve_ms > 10.0 {
            crate::logger::log(format!(
                "    idx={:>4} folder_resolve={resolve_ms:>6.1}ms  {}",
                req.idx,
                req.path.display(),
            ));
        }
        if req.folder_grid {
            if let Some(proof) = &mut proof {
                proof.grid = Some(folder_grid::grid_proof(req));
            }
        }
        match resolution {
            Some(FolderThumbResolution::Image(path, crop, origin)) => {
                let pages = match origin {
                    FolderImageOrigin::Direct {
                        directory,
                        pages,
                        leading,
                    } => {
                        let same_directory =
                            crate::path_key::normalize_keep_drive(directory.path())
                                == crate::path_key::normalize_keep_drive(&req.path);
                        if let FolderImageDirectory::Grid(source_directory) = directory {
                            folder_composite = Some(folder_grid::FolderCompositeInput {
                                source_directory,
                                leading,
                            });
                        }
                        if same_directory
                            && req.folder_thumb_provenance
                                != Some(crate::catalog::FolderThumbProvenance::Seeded)
                        {
                            Some(pages)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                (Some(path), crop, None, proof, pages)
            }
            Some(FolderThumbResolution::CachedPinned(cached)) => {
                (None, None, Some(cached), proof, None)
            }
            Some(FolderThumbResolution::Video(path)) => {
                folder_video = Some(path);
                (None, None, None, proof, None)
            }
            None => {
                return ResolvedRead::unreadable(
                    req,
                    cancel.is_some_and(|token| token.load(Ordering::Relaxed)),
                );
            }
        }
    } else {
        (None, None, None, None, None)
    };
    let load_path: &Path = resolved_folder_image.as_deref().unwrap_or(&req.path);

    // ZipFile (フォルダ一覧用サムネイル) の場合、UI スレッドでの ZIP I/O を避けるため
    // zip_entry が None のまま渡される。ワーカー側で遅延解決する。
    //
    // ネットワークドライブでは ZIP の open (セントラルディレクトリ読み取り) が高コスト
    // なため、first_image_entry + read_entry_bytes の 2 回 open を
    // read_first_image_bytes の 1 回 open に統合する。
    let resolved_zip_entry: Option<String>;
    let preloaded_zip_bytes: Option<Vec<u8>>;
    let zip_entry_ref: Option<&str> = if req.zip_entry.is_some() {
        preloaded_zip_bytes = None;
        req.zip_entry.as_deref()
    } else if is_zip_dir_thumb {
        let t_zip = std::time::Instant::now();
        let name = req.zip_dir_prefix.as_deref().and_then(|prefix| {
            let enumeration =
                crate::zip_loader::enumerate_image_entries_detailed(&req.path).ok()?;
            // CP932 名 ZIP のリリース済み per-page キー移行 (worker スレッド)。
            // フォルダ一覧のサムネ生成段階で済ませると、ZIP を開く前にピン/★ が直る。
            crate::zip_key_migration::migrate_if_needed(&req.path, &enumeration.legacy_renames);
            let entries = enumeration.entries;
            let tree = crate::zip_tree::ZipTree::build(req.path.clone(), entries)
                .project(&req.file_type_visibility);
            tree.representative_for_prefix_str(
                prefix,
                req.folder_thumb_sort
                    .unwrap_or(crate::settings::SortOrder::Numeric),
            )
            .map(|e| e.entry_name.clone())
        });
        let zip_ms = t_zip.elapsed().as_secs_f64() * 1000.0;
        // ZipDir 代表解決は enumerate_image_entries (ZIP セントラルディレクトリ読み = 重 I/O) +
        // ツリー構築を伴うことがあるため heavy_io_queue 側に振る。所要は regressions を
        // 追えるよう analyze_perf.py で集計できるイベントとして残す。
        if crate::perf::is_enabled() {
            crate::perf::event(
                "thumb",
                "zipdir_resolve",
                None,
                req.input_seq,
                &[
                    ("idx", serde_json::Value::from(req.idx)),
                    ("ms", serde_json::Value::from(zip_ms)),
                    ("resolved", serde_json::Value::from(name.is_some())),
                ],
            );
        }
        match name {
            Some(name) => {
                crate::logger::log(format!(
                    "    idx={:>4} zipdir_resolve={zip_ms:>6.1}ms  {}",
                    req.idx,
                    req.path.display(),
                ));
                resolved_zip_entry = Some(name);
                preloaded_zip_bytes = None;
                resolved_zip_entry.as_deref()
            }
            None => {
                return ResolvedRead::unreadable(req, false);
            }
        }
    } else if is_zip_thumb {
        // cache_key_override あり + pdf_page なし + フォルダでない = ZipFile サムネイル
        // ZIP を 1 回だけ開いてエントリ名 + バイト列を同時取得
        let t_zip = std::time::Instant::now();
        let first = if req.file_type_visibility.is_all_visible() {
            crate::zip_loader::read_first_image_bytes(&req.path)
        } else {
            crate::zip_loader::first_visible_image_entry(
                &req.path,
                cancel.map(|token| token.as_ref()),
                &req.file_type_visibility,
            )
            .and_then(|name| {
                crate::zip_loader::read_entry_bytes(&req.path, &name)
                    .ok()
                    .map(|bytes| (name, bytes))
            })
        };
        match first {
            Some((name, bytes)) => {
                let zip_ms = t_zip.elapsed().as_secs_f64() * 1000.0;
                crate::logger::log(format!(
                    "    idx={:>4} zip_resolve={zip_ms:>6.1}ms  ({} bytes)  {}",
                    req.idx,
                    bytes.len(),
                    req.path.display(),
                ));
                resolved_zip_entry = Some(name);
                preloaded_zip_bytes = Some(bytes);
                resolved_zip_entry.as_deref()
            }
            None => {
                // ZIP 内に画像が無い場合は失敗として通知
                return ResolvedRead::unreadable(req, false);
            }
        }
    } else {
        preloaded_zip_bytes = None;
        None
    };

    let location = if cached_pinned_folder_thumb.is_some() {
        ReadLocation::ChildCached
    } else if let Some(path) = folder_video {
        ReadLocation::Video(path)
    } else if let Some(entry) = zip_entry_ref {
        ReadLocation::ArchiveEntry {
            archive: load_path.to_path_buf(),
            entry: entry.to_owned(),
        }
    } else if let Some(page) = req.pdf_page {
        ReadLocation::PdfPage {
            pdf: load_path.to_path_buf(),
            page,
        }
    } else {
        ReadLocation::File(load_path.to_path_buf())
    };
    let cover_crop = folder_cover_crop.or(req.cover_crop);
    let auto_cover_crop = resolve_auto_cover_input(
        req,
        &location,
        cover_crop,
        is_folder_thumb,
        folder_auto_pages,
    );
    ResolvedRead {
        folder_composite,
        location,
        cover_crop,
        auto_cover_crop,
        folder_selection_proof,
        preloaded_zip_bytes,
        child_selection: cached_pinned_folder_thumb
            .as_ref()
            .map(|cached| CachedChildSelection {
                container: cached.row_container.clone(),
                #[cfg(test)]
                source_path: cached.source_path.clone(),
                pin: cached.selected_pin.clone(),
            }),
        cached_child: cached_pinned_folder_thumb,
        effective_stamp: (req.mtime, req.file_size),
        needs_heavy_io,
    }
}

fn resolve_auto_cover_input(
    req: &LoadRequest,
    location: &ReadLocation,
    crop: Option<crate::folder_thumb_pins::CoverCrop>,
    is_folder_thumb: bool,
    folder_pages: Option<Arc<[std::path::PathBuf]>>,
) -> Result<ResolvedAutoCover, AutoCoverSkip> {
    if matches!(location, ReadLocation::Video(_)) {
        return Err(AutoCoverSkip::Unsupported);
    }
    let folder = is_folder_thumb
        || req
            .cache_key_override
            .as_deref()
            .is_some_and(|key| key.starts_with(CACHE_KEY_FOLDER));
    if crop.is_some() {
        return Err(AutoCoverSkip::Manual {
            // Clearing keeps the page pin. Folder pins do not become automatic.
            auto_eligible_after_clear: !folder && automatic_container_location(location).is_ok(),
        });
    }
    if folder && req.folder_thumb_provenance == Some(crate::catalog::FolderThumbProvenance::Seeded)
    {
        return Err(AutoCoverSkip::PinnedFolder);
    }
    let identity = req.auto_cover_crop.ok_or(AutoCoverSkip::Off)?;
    let input = if folder {
        if !identity.folders {
            return Err(AutoCoverSkip::FolderDisabled);
        }
        AutoCoverInput::FolderPages(folder_pages.ok_or(AutoCoverSkip::ChildRepresentative)?)
    } else {
        automatic_container_location(location)?;
        AutoCoverInput::Container
    };
    Ok(ResolvedAutoCover { identity, input })
}

fn automatic_container_location(location: &ReadLocation) -> Result<(), AutoCoverSkip> {
    match location {
        ReadLocation::PdfPage { .. } => Ok(()),
        ReadLocation::ArchiveEntry { archive, entry } => {
            automatic_container_source(archive, Some(entry), None)
        }
        ReadLocation::File(_)
        | ReadLocation::Video(_)
        | ReadLocation::ChildCached
        | ReadLocation::Unreadable { .. } => Err(AutoCoverSkip::Unsupported),
    }
}

// Shared by source resolution and the decoder's last eligibility check.
pub(crate) fn automatic_container_source(
    _path: &Path,
    entry: Option<&str>,
    page: Option<u32>,
) -> Result<(), AutoCoverSkip> {
    if page.is_some() {
        return Ok(());
    }
    let entry = entry.ok_or(AutoCoverSkip::Unsupported)?;
    if crate::zip_loader::split_nested_zip_path(entry).len() != 1 {
        return Err(AutoCoverSkip::NestedZip);
    }
    if crate::raw_format::is_raw_path(Path::new(entry))
        || matches!(
            crate::file_type_visibility::category_for_extension(&ext_lower(Path::new(entry))),
            Some(
                crate::file_type_visibility::FileTypeCategory::Video
                    | crate::file_type_visibility::FileTypeCategory::Audio
            )
        )
    {
        return Err(AutoCoverSkip::Unsupported);
    }
    Ok(())
}

/// The logical candidate survives Pending/CacheOnly without guessing its physical source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConvertedSourceRequest {
    pub(crate) archive_key: String,
    pub(crate) expected_archive: Option<std::path::PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConvertedSourceBinding {
    pub(crate) archive_key: String,
    pub(crate) read_archive: String,
}

impl ConvertedSourceRequest {
    fn bind_archive(&self, archive: &Path) -> ConvertedSourceBinding {
        ConvertedSourceBinding {
            archive_key: self.archive_key.clone(),
            read_archive: crate::adjustment_db::normalize_path(archive),
        }
    }

    fn bind_cover(&self, cover: &CoverIdentity) -> Option<ConvertedSourceBinding> {
        let CoverIdentity::Page(page) = cover else {
            return None;
        };
        let (archive, _) = page.split_once("::")?;
        Some(self.bind_archive(Path::new(archive)))
    }
}

impl LoadRequest {
    fn converted_binding_for_cover(&self, cover: &CoverIdentity) -> Option<ConvertedSourceBinding> {
        self.converted_source.as_ref()?.bind_cover(cover)
    }

    fn converted_binding_for_row(
        &self,
        entry: &crate::catalog::CacheEntry,
    ) -> Option<ConvertedSourceBinding> {
        // A policy-excluded pin's automatic folder projection uses the same writer key.
        // Its provenance is the actual fallback branch, not the requested archive pin.
        if self.epub_pin_fallback.is_some()
            && entry.folder_provenance == Some(crate::catalog::FolderThumbProvenance::AutoSelected)
        {
            return None;
        }
        self.converted_binding_for_cover(&entry.cover)
    }

    fn converted_row_mismatches(&self, entry: &crate::catalog::CacheEntry) -> bool {
        self.source_policy.allows_source()
            && self.converted_source.as_ref().is_some_and(|source| {
                source.expected_archive.as_deref().is_some_and(|expected| {
                    self.converted_binding_for_row(entry)
                        .is_some_and(|binding| {
                            binding.read_archive != crate::adjustment_db::normalize_path(expected)
                        })
                })
            })
    }
}

/// One replacement obligation shared by legacy migration and physical-source changes.
#[derive(Clone, Copy)]
enum CoverRowReplacement {
    Legacy,
    ConvertedSource,
}

#[derive(Clone, Default)]
pub struct LoadRequest {
    pub(crate) converted_source: Option<ConvertedSourceRequest>,
    /// Only the owning listing pool attaches its first-page/parent correspondence.
    pub(crate) virtual_folder_parent: Option<Box<VirtualFolderParent>>,
    /// Immutable source facts, captured before representative/pin path rewriting.
    pub cover_scope: Option<crate::cover_source_scope::CoverSourceScope>,
    pub refresh_legacy_cover: bool,
    /// Explicit setting only; the default Shell path is resolved on the worker.
    pub books_root: Option<std::path::PathBuf>,
    /// Final storage branch; pin/conversion derivation retains the acceptance epoch.
    pub(crate) catalog_target: RequestCatalog,
    pub(crate) parent_row: Option<ParentRow>,
    pub(crate) parent_observed: ParentObservedStamp,
    /// Original outer memory identity; derived requests must keep it.
    pub(crate) parent_request_key: Option<String>,
    pub idx: usize,
    pub request_id: ThumbnailRequestId,
    /// 通常画像ならファイルパス、ZIP 画像なら ZIP ファイルのパス
    pub path: std::path::PathBuf,
    /// Immutable listing policy captured with the request and its representative cache identity.
    pub file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    /// manifest relative page の trust root。Some の通常画像は path から直接読まず、
    /// open 済みハンドルを containment 検証した後の bytes だけを decoder へ渡す。
    pub relative_page_provenance: Option<crate::book_bookmarks::RelativePageProvenance>,
    pub mtime: i64,
    pub file_size: i64,
    /// EPUB requests carry no cache identity from `image_metas`; the caller either
    /// resolves before queueing or asks the worker to resolve.
    pub pdf_stamp_policy: PdfStampPolicy,
    pub epub_cover: EpubCoverRequest,
    /// 非破壊編集プレビューのページキー。編集済み画像系アイテムだけに設定する。
    pub edit_preview_key: Option<String>,
    /// Representative-only crop, assigned atomically with its pinned key.
    pub(crate) cover_crop: Option<crate::folder_thumb_pins::CoverCrop>,
    pub(crate) auto_cover_crop: Option<crate::cover_auto_crop::AutoCropIdentity>,
    /// Immutable favorite resolution for K2 child rows; the parent key remains
    /// owned by `set_auto_cover_crop` and its logical parent location.
    pub(crate) cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope,
    /// ZIP/PDF 内ページを親コンテナの手動代表として読む要求。
    /// true のときは page の size ではなく、worker 上で `path` の mtime + size を読み、
    /// 保存済み container identity と照合する。UI thread へ archive stat を追加しない。
    pub edit_preview_validate_container: bool,
    /// 手動固定した親代表サムネイルが表示する、解決済み子ページの永続キー。
    /// worker はこのキーのページ個別色調補正だけを親セルへ適用する。edit-preview
    /// cache を無効にしても必要なため `edit_preview_key` とは所有権を分ける。
    pub pinned_page_adjustment_key: Option<String>,
    /// 永続キャッシュと元ソースのどちらを読める要求か。
    pub source_policy: LoadSourcePolicy,
    /// true = 画面上に見えている可視範囲のアイテム。ワーカーは priority 要求を
    /// 先読み要求より常に先に処理する。
    pub priority: bool,
    /// タスク 3: `Some(name)` なら ZIP エントリとして読む。
    /// `path` が ZIP ファイル、`name` が内部エントリ名。
    pub zip_entry: Option<String>,
    /// ZIP 内仮想ディレクトリ代表を遅延解決するときの prefix ("a/b/", root は空)。
    pub zip_dir_prefix: Option<String>,
    /// `Some(page_num)` なら PDF ページとしてレンダリングする。
    /// `path` が PDF ファイル、`page_num` が 0-indexed ページ番号。
    pub pdf_page: Option<u32>,
    /// PDF パスワード (パスワード付き PDF 用)
    pub pdf_credential: crate::pdf_passwords::PdfCredential,
    /// フォルダ一覧の ZipFile/PdfFile 用: カタログキーを上書き。
    /// None の場合はファイル名 / エントリ名 / ページキーから自動生成。
    pub cache_key_override: Option<String>,
    /// フォルダサムネイル用: フォルダ内の画像を選ぶソート順
    pub folder_thumb_sort: Option<crate::settings::SortOrder>,
    /// フォルダサムネイル用: サブフォルダを探索する最大階層数
    pub folder_thumb_depth: u32,
    /// Automatic physical-folder composition, assigned together with its key.
    pub folder_grid: bool,
    /// Content origin is explicit: only AutoSelected folder rows carry and validate a proof.
    pub folder_thumb_provenance: Option<crate::catalog::FolderThumbProvenance>,
    /// pin 解決時の dispatch 上書き。`Some` のときは `cache_key_override` の prefix
    /// 判定 (is_folder_thumb / is_zip_thumb) を無視してここで指定された戦略で
    /// resolve する。`None` のときは従来通り prefix で判定する。
    pub resolve_override: Option<ResolveStrategy>,
    /// 明示ピンだけを解決する特殊要求。未解決 / Folder leaf はアイコン fallback
    /// に倒し、通常フォルダ代表探索には進ませない。
    pub pinned_only: Option<PinnedOnlyRequest>,
    /// The typed fallback retains the pin registration and outer request identity.
    pub epub_pin_fallback: Option<PinFallback>,
    /// CachePolicy に関係なく、このリクエストの結果を catalog に保存する。
    /// ドライブ直下フォルダの明示ピン代表など、後段の cache-only 表示がユーザーの
    /// 明示操作に依存する場合だけ UI 側で true にする。
    pub force_cache: bool,
    /// パフォーマンス計装用: エンキュー時の input_seq (相関キー)。
    /// 0 は未設定を意味する。`--perf-log` 無効時は使われない。
    pub input_seq: u64,
    /// items 世代番号: `App::items_generation` のスナップショット。
    /// ワーカーは ThumbMsg にエコーバックし、UI 側は現行世代と一致しないメッセージを破棄する。
    pub items_gen: u64,
    /// UI enqueue 時点の viewer owner/snapshot。派生要求と worker は Clone して継承する。
    /// 独立 background 要求は明示 Unscoped。Default も Unscoped。
    pub pdf_render_validity: crate::pdf_loader::PdfRenderValidity,
    /// Typed source owner: the original source, a RAW development handoff, or an Audio thumbnail.
    /// Only the thumbnail worker may resize, cache, count, and signal its result.
    pub raw_source: LoadRequestSource,
}

/// Immutable correspondence captured when a PDF/ZIP listing opens. It survives
/// context swaps and is copied into matching pool requests, without a fired latch.
#[derive(Clone)]
pub(crate) struct VirtualFolderParent {
    pub source_path: std::path::PathBuf,
    pub parent_catalog: Arc<crate::catalog::CatalogDb>,
    pub parent_key: String,
    pub target_key: String,
    pub target_idx: usize,
    pub items_gen: u64,
    pub parent_entry_mtime: i64,
    pub parent_entry_size: i64,
}

impl VirtualFolderParent {
    pub(crate) fn matches(&self, req: &LoadRequest) -> bool {
        self.source_path == req.path
            && self.items_gen == req.items_gen
            && self.target_idx == req.idx
            && cache_key_for_request(req).as_deref() == Some(self.target_key.as_str())
    }

    /// Worker-only, after page admission (including omitted saves), before Finalized.
    pub(crate) fn writeback(
        &self,
        catalog: &crate::catalog::CatalogDb,
        stamp: (i64, i64),
        input_seq: u64,
    ) {
        let started = std::time::Instant::now();
        let copied = (|| -> rusqlite::Result<bool> {
            let Ok(meta) = std::fs::metadata(&self.source_path) else {
                return Ok(false);
            };
            if (crate::ui_helpers::mtime_secs(&meta), meta.len() as i64)
                != (self.parent_entry_mtime, self.parent_entry_size)
            {
                return Ok(false);
            }
            let Some(entry) = catalog
                .load_one(&self.target_key)?
                .filter(|entry| (entry.mtime, entry.file_size) == stamp)
            else {
                return Ok(false);
            };
            self.parent_catalog.save_thumb_bytes_with_layout_dims(
                &self.parent_key,
                self.parent_entry_mtime,
                self.parent_entry_size,
                entry.source_dims,
                entry.layout_dims,
                &entry.jpeg_data,
                &entry.cover,
                entry.auto_material,
            )
        })()
        .unwrap_or_else(|error| {
            crate::logger::log(format!("virtual folder writeback failed: {error}"));
            self.parent_catalog
                .record_cache_error(format!("virtual folder writeback: {error}"));
            false
        });
        crate::perf::event(
            "nav",
            "virtual_writeback",
            Some(&self.parent_key),
            input_seq,
            &[
                (
                    "ms",
                    serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                ),
                ("copied", serde_json::json!(copied)),
            ],
        );
    }
}

/// Derive the original listing identity before representative-source resolution.
/// A resolved pin can point at a different item, so it cannot establish outer identity.
#[cfg(any(test, feature = "test-script"))]
fn diagnostic_request_key(req: &LoadRequest) -> Option<String> {
    if req.resolve_override.is_some() || req.pinned_only.is_some() {
        return None;
    }
    if let Some(key) = req.cache_key_override.as_deref() {
        let prefix = if key.starts_with(CACHE_KEY_FOLDER) {
            "dir"
        } else if key.starts_with(CACHE_KEY_ZIP) {
            "zipfile"
        } else if key.starts_with(CACHE_KEY_PDF) {
            "pdffile"
        } else {
            return None;
        };
        return Some(format!("{prefix}::{}", req.path.display()));
    }
    Some(if let Some(prefix) = req.zip_dir_prefix.as_deref() {
        format!("zipdir::{}#{prefix}", req.path.display())
    } else if let Some(page) = req.pdf_page {
        crate::grid_item::pdf_page_perf_key(&req.path, page)
    } else if let Some(entry) = req.zip_entry.as_deref() {
        format!("zip::{}#{entry}", req.path.display())
    } else {
        req.path.display().to_string()
    })
}

#[cfg(test)]
mod diagnostic_request_key_tests {
    use super::*;
    use crate::grid_item::GridItem;

    #[test]
    fn derived_pdf_epub_and_pin_fallback_keep_the_original_viewer_ticket() {
        let mut owner = crate::pdf_loader::PdfRenderEpochOwner::fresh();
        let outer = LoadRequest {
            idx: 8,
            request_id: ThumbnailRequestId::Registered(41),
            items_gen: 12,
            input_seq: 7,
            priority: true,
            pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Viewer(owner.snapshot()),
            ..Default::default()
        };
        owner.advance();
        for path in ["selected.pdf", "selected.epub", "automatic-fallback.png"] {
            let mut derived = LoadRequest {
                path: path.into(),
                pdf_page: path.ends_with("pdf").then_some(0),
                ..Default::default()
            };
            derived.inherit_request_identity_from(&outer);
            assert!(
                derived
                    .pdf_render_validity
                    .same_request(&outer.pdf_render_validity)
            );
            assert!(derived.pdf_render_validity.is_stale());
            assert_eq!(derived.idx, outer.idx);
            assert_eq!(derived.request_id, outer.request_id);
            assert_eq!(derived.items_gen, outer.items_gen);
            assert_eq!(derived.input_seq, outer.input_seq);
            assert_eq!(derived.priority, outer.priority);
        }
    }

    #[test]
    fn original_item_keys_match_folder_image_and_archive_page_projections() {
        let path = std::path::PathBuf::from(r"C:\fixture\book");
        let mut req = LoadRequest {
            path: path.clone(),
            cache_key_override: Some("folderthumb:auto-v3:name:d3:book".into()),
            ..Default::default()
        };
        assert_eq!(
            diagnostic_request_key(&req),
            Some(GridItem::Folder(path.clone()).perf_key())
        );
        req.cache_key_override = None;
        assert_eq!(
            diagnostic_request_key(&req),
            Some(GridItem::Image(path.clone()).perf_key())
        );
        req.pdf_page = Some(2);
        assert_eq!(
            diagnostic_request_key(&req),
            Some(crate::grid_item::pdf_page_perf_key(&path, 2))
        );
        req.pdf_page = None;
        req.zip_entry = Some("page.jpg".into());
        assert_eq!(
            diagnostic_request_key(&req),
            Some(
                GridItem::ZipImage {
                    zip_path: path.clone(),
                    entry_name: "page.jpg".into()
                }
                .perf_key()
            )
        );
        req.zip_entry = None;
        req.zip_dir_prefix = Some("chapter/".into());
        assert_eq!(
            diagnostic_request_key(&req),
            Some(format!("zipdir::{}#chapter/", path.display()))
        );
    }

    #[test]
    fn resolved_source_cannot_invent_original_outer_item_identity() {
        let mut req = LoadRequest {
            path: std::path::PathBuf::from(r"C:\fixture\selected.jpg"),
            cache_key_override: Some("folderthumb:book#pin:image".into()),
            resolve_override: Some(ResolveStrategy::DirectImage),
            ..Default::default()
        };
        assert!(diagnostic_request_key(&req).is_none());
        req.resolve_override = None;
        req.cache_key_override = Some("archivethumb:book.7z".into());
        assert!(diagnostic_request_key(&req).is_none());
    }
}

#[cfg(all(windows, any(test, feature = "test-script")))]
fn trace_request_begin(req: &LoadRequest, display_px: u32) {
    let ThumbnailRequestId::Registered(request_id) = req.request_id else {
        return;
    };
    let Some(key) = diagnostic_request_key(req) else {
        return;
    };
    crate::test_script::release_checks::trace(
        "request_begin",
        serde_json::json!({
            "request_id": request_id,
            "key": key,
            "idx": req.idx,
            "items_gen": req.items_gen,
            "evaluated_display_px": display_px,
        }),
    );
}

fn raw_image_error(error: crate::raw::RawError) -> image::ImageError {
    image::ImageError::IoError(std::io::Error::other(error))
}

pub(crate) struct RawThumbnailRaster {
    pub image: image::DynamicImage,
    pub developed_dims: (u32, u32),
}

/// Cache creator and other dedicated workers may wait for Background half
/// development. The grid thumbnail pool uses `RawThumbHandoff` instead.
pub(crate) fn decode_raw_thumbnail_on_worker(
    source: crate::raw::RawOwnedSource,
    display_px: u32,
    executor: &crate::raw::RawDevelopExecutor,
) -> Result<RawThumbnailRaster, crate::raw::RawError> {
    decode_raw_thumbnail_on_cancellable_worker(source, display_px, executor, None)
}

pub(crate) fn decode_raw_thumbnail_on_cancellable_worker(
    source: crate::raw::RawOwnedSource,
    display_px: u32,
    executor: &crate::raw::RawDevelopExecutor,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<RawThumbnailRaster, crate::raw::RawError> {
    decode_raw_thumbnail_worker_inner(source, display_px, executor, cancel, None)
}

pub(crate) fn decode_raw_thumbnail_on_bounded_worker(
    source: crate::raw::RawOwnedSource,
    display_px: u32,
    executor: &crate::raw::RawDevelopExecutor,
    cancel: &Arc<AtomicBool>,
    max_alloc: u64,
) -> Result<RawThumbnailRaster, crate::raw::RawError> {
    decode_raw_thumbnail_worker_inner(source, display_px, executor, Some(cancel), Some(max_alloc))
}
fn decode_raw_thumbnail_worker_inner(
    source: crate::raw::RawOwnedSource,
    display_px: u32,
    executor: &crate::raw::RawDevelopExecutor,
    cancel: Option<&Arc<AtomicBool>>,
    max_alloc: Option<u64>,
) -> Result<RawThumbnailRaster, crate::raw::RawError> {
    let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Acquire));
    if cancelled() {
        return Err(crate::raw::RawError::Cancelled);
    }
    let info = match max_alloc {
        Some(budget) => crate::raw::raw_decoder::info_bounded(source.as_source(), budget),
        None => crate::raw::raw_decoder::info(source.as_source()),
    }?;
    let dims = (info.developed_dims[0], info.developed_dims[1]);
    let threshold = display_px.min(dims.0.max(dims.1));
    match match max_alloc {
        Some(budget) => crate::raw::raw_decoder::preview_bounded(source.as_source(), budget),
        None => crate::raw::raw_decoder::preview(source.as_source()),
    } {
        Ok(preview) if preview.image.width().max(preview.image.height()) >= threshold => {
            return Ok(RawThumbnailRaster {
                image: preview.image,
                developed_dims: dims,
            });
        }
        Ok(_) | Err(crate::raw::RawError::NoUsablePreview(_)) => {}
        Err(crate::raw::RawError::TooLarge) if max_alloc.is_some() => {}
        Err(error) => return Err(error),
    }
    if let crate::raw::RawDevelopSupport::Unsupported(reason) = info.develop_support {
        return Err(crate::raw::RawError::Unsupported(reason));
    }
    let (tx, rx) = mpsc::channel();
    let ticket = if let (Some(budget), Some(cancel)) = (max_alloc, cancel) {
        crate::raw::raw_decoder::bounded_thumbnail_raster(info.developed_dims, budget)?;
        executor.submit_thumbnail_half_bounded(
            source,
            crate::raw::RawPriority::Background,
            tx,
            Arc::clone(cancel),
            budget,
        )
    } else {
        executor.submit_thumbnail_half_with_cancel_flag(
            source,
            crate::raw::RawPriority::Background,
            tx,
            cancel.cloned(),
        )
    };
    let output = if cancel.is_some() {
        // A flag alone does not remove a queued executor job. Retire our ticket
        // without waiting for Background admission, or joining running native work.
        loop {
            if cancelled() {
                ticket.cancel();
                return Err(crate::raw::RawError::Cancelled);
            }
            match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(output) => break output?,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(crate::raw::RawError::Cancelled);
                }
            }
        }
    } else {
        rx.recv().map_err(|_| crate::raw::RawError::Cancelled)??
    };
    if cancelled() {
        ticket.cancel();
        return Err(crate::raw::RawError::Cancelled);
    }
    Ok(RawThumbnailRaster {
        image: output.image,
        developed_dims: dims,
    })
}

/// Audio source discovery is performed during list preparation; extraction/stat/catalog work stays in this worker.
#[derive(Clone)]
pub struct AudioThumbnailRequest {
    pub sidecar: Option<std::path::PathBuf>,
    pub cache_dir: std::path::PathBuf,
    pub admission: crate::catalog::CatalogAdmission,
}

#[derive(Clone, Default)]
pub enum LoadRequestSource {
    /// Prepared by the same heavy-I/O request, then finalized by the ordinary
    /// single-raster display/cache lifecycle. Never queued as a second request.
    FolderComposite(folder_grid::CompositeRaster),
    ReadyRaster {
        image: image::DynamicImage,
        decode_ms: f64,
    },
    AudioArtPrune {
        parent: std::path::PathBuf,
        inventory: Arc<std::collections::HashSet<String>>,
        cache_dir: std::path::PathBuf,
        admission: crate::catalog::CatalogAdmission,
    },
    #[default]
    Original,
    AudioThumbnail(AudioThumbnailRequest),
    RawHalfDeveloped {
        image: image::DynamicImage,
        developed_dims: [u32; 2],
        /// Prior executor wait/develop time, retained for cache decisions and stats.
        /// This is outside the re-enqueued thumbnail worker's diagnostic span.
        decode_ms: f64,
        folder_selection_proof: Option<crate::catalog::FolderSelectionProof>,
    },
}

/// Shared handles are scoped to one viewer context and its thumbnail workers.
#[derive(Clone)]
pub struct RawThumbLocalHandoff {
    pub(crate) executor: Arc<crate::raw::RawDevelopExecutor>,
    pub(crate) queue: Arc<crate::app::NotifyQueue>,
    pub(crate) tickets:
        Arc<Mutex<crate::items_generation_cache::ItemsGenerationMap<RawThumbPending>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawThumbUnavailable {
    NeedsHalfDevelopment,
}

#[derive(Clone)]
pub enum RawThumbHandoff {
    Local(RawThumbLocalHandoff),
    /// Only dedicated workers may wait here, with no thumbnail/I/O/PDF permit.
    /// Uses the same App-owned executor and Background admission as cache creation.
    DedicatedWorker(Arc<crate::raw::RawDevelopExecutor>),
    RemotePreviewOnly(mpsc::Sender<RawThumbUnavailable>),
}

/// One outstanding half development owned by the same context as `requested`.
pub(crate) struct RawThumbPending {
    ticket: crate::raw::RawTicket,
    submission_id: u64,
    idx: usize,
    input_seq: u64,
    items_gen: u64,
    request_id: ThumbnailRequestId,
    tx: mpsc::Sender<ThumbMsg>,
    gen_done: Arc<AtomicUsize>,
}

static NEXT_RAW_THUMB_SUBMISSION_ID: AtomicU64 = AtomicU64::new(1);

fn take_matching_raw_thumb_pending(
    map: &mut crate::items_generation_cache::ItemsGenerationMap<RawThumbPending>,
    idx: usize,
    submission_id: u64,
) -> Option<RawThumbPending> {
    if map
        .get(&idx)
        .is_some_and(|pending| pending.submission_id == submission_id)
    {
        map.remove(&idx)
    } else {
        None
    }
}

impl RawThumbPending {
    #[cfg(test)]
    pub(crate) fn for_test(
        ticket: crate::raw::RawTicket,
        tx: mpsc::Sender<ThumbMsg>,
        gen_done: Arc<AtomicUsize>,
        items_gen: u64,
    ) -> Self {
        Self {
            ticket,
            submission_id: NEXT_RAW_THUMB_SUBMISSION_ID.fetch_add(1, Ordering::Relaxed),
            idx: 0,
            input_seq: 0,
            items_gen,
            request_id: ThumbnailRequestId::Standalone,
            tx,
            gen_done,
        }
    }

    pub(crate) fn cancel(self) {
        self.ticket.cancel();
        let _ = self.tx.send(
            ThumbMsg::from_legacy_parts(
                self.idx,
                None,
                ThumbLoadOrigin::SourceIntrinsic,
                false,
                None,
                None,
                None,
                true,
                false,
                self.input_seq,
                self.items_gen,
            )
            .with_request_id(self.request_id),
        );
        self.gen_done.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn cancel_raw_thumb_tickets(
    tickets: &Arc<Mutex<crate::items_generation_cache::ItemsGenerationMap<RawThumbPending>>>,
) {
    let pending: Vec<_> = tickets.lock().unwrap().drain().map(|(_, p)| p).collect();
    for job in pending {
        job.cancel();
    }
}

pub(crate) fn cancel_raw_thumb_tickets_outside_keep(
    tickets: &Arc<Mutex<crate::items_generation_cache::ItemsGenerationMap<RawThumbPending>>>,
    keep: &std::collections::HashSet<usize>,
) {
    let exited: Vec<_> = {
        let mut tickets = tickets.lock().unwrap();
        let indices: Vec<_> = tickets
            .keys()
            .copied()
            .filter(|idx| !keep.contains(idx))
            .collect();
        indices
            .into_iter()
            .filter_map(|idx| tickets.remove(&idx))
            .collect()
    };
    for pending in exited {
        pending.cancel();
    }
}

/// Remote decides this before consulting the catalog. It accepts any usable
/// embedded preview, regardless of the PC thumbnail size threshold.
pub(crate) enum RemoteRawThumbRequirement {
    NotRaw,
    PreviewAvailable,
    CatalogOnly,
}

pub(crate) fn remote_raw_thumbnail_requirement(
    req: &LoadRequest,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
) -> RemoteRawThumbRequirement {
    let mut path = req.path.clone();
    let mut cached_pin_source = false;
    if let Some(sort) = req.folder_thumb_sort
        && path.is_dir()
    {
        match select_folder_thumb_image_with_policy(
            &path,
            sort,
            req.folder_thumb_depth,
            pin_db,
            &crate::catalog::default_cache_dir(),
            None,
            &req.file_type_visibility,
        )
        .0
        {
            Some(FolderThumbResolution::Image(selected, _, _)) => path = selected,
            Some(FolderThumbResolution::CachedPinned(cached)) => {
                path = cached.source_path;
                cached_pin_source = true;
            }
            Some(FolderThumbResolution::Video(_)) | None => {
                return RemoteRawThumbRequirement::NotRaw;
            }
        }
    }

    let selected_entry = if let Some(entry) = req.zip_entry.as_deref() {
        Some(entry.to_owned())
    } else if let Some(prefix) = req.zip_dir_prefix.as_deref() {
        let Ok(entries) = crate::zip_loader::enumerate_image_entries(&path) else {
            return RemoteRawThumbRequirement::NotRaw;
        };
        crate::zip_tree::ZipTree::build(path.clone(), entries)
            .project(&req.file_type_visibility)
            .representative_for_prefix_str(
                prefix,
                req.folder_thumb_sort
                    .unwrap_or(crate::settings::SortOrder::Numeric),
            )
            .map(|entry| entry.entry_name.clone())
    } else if req
        .cache_key_override
        .as_deref()
        .is_some_and(|key| key.starts_with(CACHE_KEY_ZIP))
        || (cached_pin_source
            && path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    crate::folder_tree::is_zip_extension(&extension.to_ascii_lowercase())
                }))
    {
        crate::zip_loader::first_visible_image_entry(&path, None, &req.file_type_visibility)
    } else {
        None
    };
    let bytes = if let Some(entry) = selected_entry {
        if !crate::raw_format::is_raw_path(Path::new(&entry)) {
            return RemoteRawThumbRequirement::NotRaw;
        }
        match crate::zip_loader::read_entry_bytes(&path, &entry) {
            Ok(bytes) => Some(bytes),
            Err(_) => return RemoteRawThumbRequirement::CatalogOnly,
        }
    } else if crate::raw_format::is_raw_path(&path) {
        None
    } else {
        return RemoteRawThumbRequirement::NotRaw;
    };
    let source = bytes.as_deref().map_or(
        crate::raw::RawSource::Path(&path),
        crate::raw::RawSource::Bytes,
    );
    if crate::raw::raw_decoder::preview(source).is_ok() {
        RemoteRawThumbRequirement::PreviewAvailable
    } else {
        RemoteRawThumbRequirement::CatalogOnly
    }
}

/// キャッシュ生成判定用のパラメータ（段階 C）。
///
/// Settings から必要なフィールドのみを抽出した Copy 可能な構造体で、
/// 複数スレッドへ安価に配布できる。
#[derive(Clone, Copy)]
pub struct CacheDecision {
    pub policy: crate::settings::CachePolicy,
    pub threshold_ms: u32,
    pub size_threshold: u64,
    pub webp_always: bool,
    pub pdf_always: bool,
    pub zip_always: bool,
    pub cache_book_cover_only: bool,
    // cache_videos_always は動画が別パス (video_thumb) を通るため load_one_cached では使わない
}

impl CacheDecision {
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        Self {
            policy: s.cache_policy,
            threshold_ms: s.cache_threshold_ms,
            size_threshold: s.cache_size_threshold_bytes,
            webp_always: s.cache_webp_always,
            pdf_always: s.cache_pdf_always,
            zip_always: s.cache_zip_always,
            cache_book_cover_only: s.cache_book_cover_only,
        }
    }

    /// サムネイルを作らない要求のための判定。**成果物がサムネイルではない**呼び出し元
    /// (= リモートのフルページ描画) が使う。
    ///
    /// フルページ要求でこれを使わないと、読み手が待っている間に 46 MP のラスタから
    /// サムネイルを作り直すことになる。実測 269ms で、読み手はその成果物を受け取らない
    /// (一覧のサムネイル要求では同じ処理が 3.6ms — 小さいラスタから作るため)。
    /// 一覧用のサムネイルは、一覧が要求したときに従来どおり生成される。
    pub fn without_thumbnail() -> Self {
        Self {
            policy: crate::settings::CachePolicy::Off,
            threshold_ms: 0,
            size_threshold: 0,
            webp_always: false,
            pdf_always: false,
            zip_always: false,
            cache_book_cover_only: false,
        }
    }

    /// 指定画像をキャッシュに保存すべきか判定する。
    ///
    /// - `Always`: 常に true
    /// - `Off`   : 常に false
    /// - `Auto`  : 事前ヒューリスティック (ext==webp/pdf/zip / サイズ) または
    ///             実測時間 (decode_ms + display_ms) がしきい値以上
    pub fn should_cache(
        &self,
        path: &Path,
        file_size: i64,
        decode_ms: f64,
        display_ms: f64,
    ) -> bool {
        use crate::settings::CachePolicy;
        match self.policy {
            CachePolicy::Always => true,
            CachePolicy::Off => false,
            CachePolicy::Auto => {
                // 事前ヒューリスティック: 拡張子ベースの無条件キャッシュ
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();
                if self.webp_always && ext == "webp" {
                    return true;
                }
                if self.pdf_always && crate::folder_tree::is_paged_document_path(path) {
                    return true;
                }
                if self.zip_always && ext == "zip" {
                    return true;
                }
                if (file_size as u64) >= self.size_threshold {
                    return true;
                }
                // 実測判定
                (decode_ms + display_ms) >= self.threshold_ms as f64
            }
        }
    }
}

/// Include the automatic work only for a completed judgement. Thresholds and
/// the format-specific always-cache policy remain owned by CacheDecision.
fn auto_cover_should_cache(
    decision: CacheDecision,
    path: &Path,
    size: i64,
    decode_ms: f64,
    display_ms: f64,
    automatic_ms: f64,
    material: crate::cover_auto_material::AutoMaterial,
) -> bool {
    let automatic_ms = if matches!(
        material,
        crate::cover_auto_material::AutoMaterial::Automatic(_)
    ) {
        automatic_ms
    } else {
        0.0
    };
    decision.should_cache(path, size, decode_ms + automatic_ms, display_ms)
}

// -----------------------------------------------------------------------
// 表示用 ColorImage の生成
// -----------------------------------------------------------------------

/// DynamicImage を `display_px` 以下に収まるよう Lanczos3 でリサイズし、
/// egui::ColorImage に変換する。
///
/// 表示用パス (段階 A) で使用。WebP 量子化を通さず元画像から直接生成するため
/// 画質劣化が無く、キャッシュの WebP(q=75) より高品質。
///
/// SIMD 実装の `fast_image_resize` を使用。image crate の `imageops::resize`
/// (スカラー) に比べてサムネイル生成が 3-5 倍速い。フィルタは同じ Lanczos3。
pub fn resize_to_display_color_image(
    img: &image::DynamicImage,
    display_px: u32,
    aspect_dims: Option<(u32, u32)>,
) -> egui::ColorImage {
    let resized = crate::fast_resize::resize_dynamic_fit_with_source_aspect(
        img,
        display_px,
        display_px,
        aspect_dims.unwrap_or((img.width(), img.height())),
        crate::fast_resize::Quality::Lanczos3,
    );
    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
}

/// 画像ファイルをデコードし、指定サイズにリサイズした ColorImage を返す。
/// 動画の同名画像サムネイルオーバーライド用。
pub fn decode_image_for_thumb(
    path: &std::path::Path,
    display_px: u32,
    raw_executor: &crate::raw::RawDevelopExecutor,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<Option<egui::ColorImage>, crate::raw::RawError> {
    decode_image_for_thumb_with_dims(path, display_px, raw_executor, cancel)
        .map(|result| result.map(|(image, _)| image))
}

/// The same image source decoder, retaining intrinsic dimensions and access errors for Audio.
pub(crate) fn decode_image_for_thumb_with_dims(
    path: &Path,
    display_px: u32,
    raw_executor: &crate::raw::RawDevelopExecutor,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<Option<(egui::ColorImage, (u32, u32))>, crate::raw::RawError> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(crate::raw::RawError::Cancelled);
    }
    if crate::raw_format::is_raw_path(path) {
        let raster = decode_raw_thumbnail_on_cancellable_worker(
            crate::raw::RawOwnedSource::Path(path.to_owned()),
            display_px,
            raw_executor,
            cancel,
        )?;
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(crate::raw::RawError::Cancelled);
        }
        return Ok(Some((
            resize_to_display_color_image(&raster.image, display_px, Some(raster.developed_dims)),
            raster.developed_dims,
        )));
    }
    // JPEG なら TurboJPEG で DCT scale 付き高速デコードを試す。
    // この関数は cache 用 thumb_px を持たないので target = display_px を使う。
    let (turbo_img, source_dims): (Option<image::DynamicImage>, Option<(u32, u32)>) =
        if is_jpeg_ext(path) {
            match decode_jpeg_turbo_scaled_from_path(path, display_px) {
                Ok((img, stats)) => (Some(img), Some((stats.src_w, stats.src_h))),
                Err(DctDecodeError::TerminalRejection(msg)) => {
                    // adversarial JPEG — fallback すると danger なので None で諦める。
                    // この関数は cosmetic helper (動画 sidecar) なので致命的ではない。
                    crate::logger::log(format!(
                        "decode_image_for_thumb: DCT terminal rejection {path:?}: {msg}"
                    ));
                    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return Err(crate::raw::RawError::Cancelled);
                    }
                    return Ok(None);
                }
                Err(DctDecodeError::Fallback(_)) => (None, None),
            }
        } else {
            (None, None)
        };
    let source = crate::image_decode::Source::Path(path);
    let img = if let Some(image) = turbo_img {
        Some(image)
    } else {
        match crate::image_decode::decode(
            source,
            crate::avif_decoder::Workload::Background,
            false,
            cancel,
        ) {
            Ok(decoded) => Some(decoded.image),
            Err(image::ImageError::IoError(error))
                if error.kind() == std::io::ErrorKind::Interrupted =>
            {
                return Err(crate::raw::RawError::Cancelled);
            }
            Err(image::ImageError::IoError(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::InvalidData
                ) =>
            {
                return Err(crate::raw::RawError::Corrupt(error.to_string()));
            }
            Err(image::ImageError::IoError(error)) => {
                return Err(crate::raw::RawError::Io(error.to_string()));
            }
            Err(image::ImageError::Limits(_)) => return Err(crate::raw::RawError::TooLarge),
            Err(image::ImageError::Decoding(error)) => {
                return Err(crate::raw::RawError::Corrupt(error.to_string()));
            }
            Err(_) => None,
        }
    };
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(crate::raw::RawError::Cancelled);
    }
    Ok(img.map(|img| {
        let dims = source_dims.unwrap_or((img.width(), img.height()));
        (
            resize_to_display_color_image(&img, display_px, Some(dims)),
            dims,
        )
    }))
}

/// EXIF Orientation に基づいて画像を回転・反転する。
/// デコード直後の DynamicImage に適用する。
pub fn apply_exif_orientation(
    img: image::DynamicImage,
    path: &std::path::Path,
) -> image::DynamicImage {
    let orientation = read_exif_orientation(path);
    apply_orientation(img, orientation)
}

/// バイト列から EXIF Orientation を読み取る（ZIP 内画像用）。
pub fn apply_exif_orientation_from_bytes(
    img: image::DynamicImage,
    bytes: &[u8],
) -> image::DynamicImage {
    let orientation = read_exif_orientation_from_bytes(bytes);
    apply_orientation(img, orientation)
}

fn read_exif_orientation(path: &std::path::Path) -> u16 {
    file_orientation_or_wic(read_exif_orientation_from_file(path), path)
}

/// The file display rule, shared with bounded folder-page sampling. A valid
/// EXIF value (including 1) wins; only an absent/invalid value queries WIC.
pub(crate) fn file_orientation_or_wic(orientation: Option<u16>, path: &Path) -> u16 {
    orientation.unwrap_or_else(|| crate::wic_decoder::read_wic_orientation(path).unwrap_or(1))
}

/// ファイルから Orientation タグだけを読む。
///
/// **デコーダが既に 1 回読んだファイルを、タグ 1 個のためにもう 1 回丸ごと読まない。**
/// `rexif::parse_file` はファイル全体をメモリへ載せるので、3 MB の JPEG を開くと
/// 合計 6 MB 読んでいた。ページ送りのたびに起きる (バックログ §1.0n)。
/// `exif_orientation::from_path` は JPEG なら SOS の手前まで、TIFF 系 (CR2 / NEF などの RAW を
/// 含む) は従来どおり全体を読む。どちらでもない形式では `None` を返し、呼び出し元が
/// これまでどおり WIC へ回す。
fn read_exif_orientation_from_file(path: &std::path::Path) -> Option<u16> {
    crate::exif_orientation::from_path(path)
}

pub(crate) fn read_exif_orientation_from_bytes(bytes: &[u8]) -> u16 {
    read_exif_orientation_from_bytes_if_present(bytes).unwrap_or(1)
}

pub(crate) fn read_exif_orientation_from_bytes_if_present(bytes: &[u8]) -> Option<u16> {
    crate::exif_orientation::from_bytes(bytes)
}

/// Convert an already-parsed rexif entry for metadata consumers.
/// Keep the existing numeric and readable-text fallback rules.
pub(crate) fn orientation_from_rexif_entry(entry: &rexif::ExifEntry) -> Option<u16> {
    entry
        .value
        .to_i64(0)
        .and_then(|v| u16::try_from(v).ok())
        .filter(|v| (1..=8).contains(v))
        .or_else(|| {
            entry
                .value_more_readable
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|v| (1..=8).contains(v))
        })
        .or_else(|| orientation_from_text(&entry.value_more_readable))
}

/// rexif の value_more_readable テキストから Orientation 値を推測する
fn orientation_from_text(text: &str) -> Option<u16> {
    let t = text.to_lowercase();
    if t.contains("straight") || t.contains("normal") {
        return Some(1);
    }
    if t.contains("rotated to left") || t.contains("90 cw") {
        return Some(6);
    }
    if t.contains("upside down") || t.contains("180") {
        return Some(3);
    }
    if t.contains("rotated to right") || t.contains("270 cw") || t.contains("90 ccw") {
        return Some(8);
    }
    if t.contains("mirrored horizontally") {
        return Some(2);
    }
    if t.contains("mirrored vertically") {
        return Some(4);
    }
    None
}

// -----------------------------------------------------------------------
// TurboJPEG 高速デコード + DCT スケール
// -----------------------------------------------------------------------
//
// JPEG ヘッダから真の寸法を読み、target_px と比較して DCT scale factor を選択する。
// libjpeg-turbo の `tj3SetScalingFactor` が `M/8` (M ∈ 1..=8) を受け付けるので、
// 「スケール後でも target を超える最小の M」を選ぶ。
//
// 設計詳細: docs/dct-scale-plan.md
// 実測: scripts/bench_dct_scale.py (Olympus PEN 20MP で 2.5× 高速化、PSNR 51dB)

/// `decode_jpeg_turbo_scaled_*` で許容する圧縮入力サイズの上限 (128 MB)。
/// これを超える JPEG は image::open / WIC chain に降ろす。
///
/// 値の根拠 (Codex 実装レビュー P2 対応):
/// - 通常のサムネ生成は複数ワーカー並列実行 (`src/app.rs::start_loading_items`、
///   `start_cache_creation` の rayon pool)。`std::fs::read(N MB)` × ワーカー数の
///   積算メモリ圧迫を考慮する必要がある。
/// - 100 MB 超の JPEG が複数あるフォルダで 8 ワーカー × 500MB = 4GB pre-decode
///   がピークに乗ると、16GB RAM クラスでスワップする可能性
/// - コンシューマー機の JPEG は通常 5-30 MB、ハイエンド mirrorless (Phase One
///   100MP RAW+JPEG 等) でも 50-100 MB が現実的上限。128 MB はそれを十分カバー
/// - 200 MB 超の JPEG (パノラマ stitch / 産業 / 航空) は image crate の 512MB
///   allocation guard へ素直に投げる方が、責務分離として綺麗
const MAX_TURBOJPEG_INPUT_SIZE: u64 = 128 * 1024 * 1024;

/// DCT スケール後の RGB 出力 buffer サイズ上限 (256 MB ≈ 9000×9000 px)。
/// adversarial JPEG (header に巨大寸法を埋め込んだもの) で巨大 allocation が
/// 発生するのを防ぐ。これを超えるケースは `TerminalRejection` で即拒否し、
/// 呼び出し側が image::open に fallback すると同じ問題が再発するため
/// **fallback してはならない**。
const MAX_DECODED_BYTES: usize = 256 * 1024 * 1024;

/// DCT スケール decode の結果メタデータ。
///
/// `src_w` / `src_h` は JPEG ヘッダから読んだ **元寸法** (EXIF orientation
/// 適用前)。catalog の `source_dims` に保存するには `source_dims_after_exif()`
/// で EXIF orientation を考慮してから使うこと。
///
/// `out_w` / `out_h` は DCT scale 適用後の decoded buffer 寸法 = 戻り値の
/// `DynamicImage::width()/height()` と一致。
#[derive(Copy, Clone, Debug)]
pub struct ScaleStats {
    pub src_w: u32,
    pub src_h: u32,
    /// DCT scale 分子 (1..=8)。分母は常に 8。M=8 は等倍 (scale 無し)。
    pub scale_num: u32,
    pub out_w: u32,
    pub out_h: u32,
}

impl ScaleStats {
    /// EXIF orientation を適用した後の元寸法を返す。orientation が 5-8
    /// (90° / 270° 系) なら w/h を swap。catalog の source_dims にこれを書く。
    pub fn source_dims_after_exif(&self, orientation: u16) -> (u32, u32) {
        match orientation {
            5..=8 => (self.src_h, self.src_w),
            _ => (self.src_w, self.src_h),
        }
    }
}

/// DCT スケール decode の失敗種別。
///
/// `Fallback` は呼び出し側が **image::open → WIC → Susie chain に降りてよい** ケース。
/// `TerminalRejection` は **降りてはいけない** ケース (= image::open 等がもっと
/// 巨大な allocation を要求して safety guard を回避する事故になる)。
#[derive(Debug)]
pub enum DctDecodeError {
    /// header read 失敗・I/O エラー・正常な subsampling 非対応・圧縮入力サイズ超過など。
    /// 呼び出し側は image::open / WIC chain に fallback してよい。
    Fallback(String),
    /// terminal: adversarial / 異常な header dims など。
    /// fallback すると danger なので、エラーを呼び出し元に伝播する。
    TerminalRejection(String),
}

/// 与えられた元寸法と target ピクセルから DCT scale 分子 M を選ぶ。
///
/// 戻り値は M ∈ 1..=8 (scale = M/8)。libjpeg-turbo の出力寸法は
/// `ceil(src * M / 8)` なので、これが `target` を超える最小の M を解く:
///
/// ```text
///   ceil(src * M / 8) >= target
///   ⇔ src * M + 7 >= 8 * target
///   ⇔ M >= (8 * target - 7) / src
///   ⇔ M = ceil((8 * target - 7) / src)
/// ```
///
/// u64 で計算して overflow を回避。`src_max_edge == 0` は 0 division を避けて
/// scale=1/1 (M=8) にフォールバック。
pub(crate) fn pick_dct_scale_num(src_max_edge: u32, target_px: u32) -> u32 {
    if src_max_edge == 0 {
        return 8;
    }
    let target = target_px as u64;
    if target == 0 {
        return 1;
    }
    let numer = (8u64).saturating_mul(target).saturating_sub(7);
    let m_raw = numer.div_ceil(src_max_edge as u64);
    // clamp は u64 上で先に行ってから u32 cast (target_px=u32::MAX 等の異常入力で
    // u32 wrap してから clamp すると意図しない値になる)。
    m_raw.clamp(1, 8) as u32
}

#[inline]
fn thumbnail_jpeg_decode_target(display_px: u32, thumb_px: u32) -> u32 {
    display_px.max(thumb_px)
}

#[inline]
fn thumbnail_pdf_render_target(display_px: u32) -> u32 {
    display_px
}

/// Decode target for an EXIF-upright representative region.
fn cover_crop_decode_target(
    target_px: u32,
    dimensions: (f64, f64),
    crop: crate::folder_thumb_pins::CoverCrop,
    limit: u32,
) -> u32 {
    let [x0, y0, x1, y1] = crop.values();
    let (width, height) = dimensions;
    let crop_edge = (width * f64::from(x1 - x0)).max(height * f64::from(y1 - y0)) / 1_000_000.0;
    ((f64::from(target_px) * width.max(height) / crop_edge).ceil() as u32).min(limit)
}

fn uncapped_material_raster_target(
    dimensions: (u32, u32),
    material: crate::cover_auto_material::AutoMaterial,
    target: u32,
) -> u32 {
    let crate::cover_auto_material::AutoMaterial::Automatic(results) = material else {
        return target;
    };
    results
        .crops()
        .into_iter()
        .flatten()
        .map(|crop| {
            cover_crop_decode_target(
                target,
                (f64::from(dimensions.0), f64::from(dimensions.1)),
                crop,
                u32::MAX,
            )
        })
        .max()
        .unwrap_or(target)
}

fn material_raster_target(
    dimensions: (u32, u32),
    material: crate::cover_auto_material::AutoMaterial,
    target: u32,
) -> u32 {
    match material {
        crate::cover_auto_material::AutoMaterial::Automatic(results)
            if results.crops().iter().any(Option::is_some) =>
        {
            let mut whole_target =
                uncapped_material_raster_target(dimensions, material, target).min(4096);
            // The existing aspect-accurate fitter can choose a slightly smaller
            // integer raster than the requested long edge. Budget against its
            // actual output, so that adjustment cannot shrink an ROI below the
            // display/storage target. This is only an automatic-material budget;
            // ordinary and manual thumbnails retain their released sizing.
            while whole_target < 4096 {
                let (width, height) = crate::fast_resize::aspect_accurate_fit_dimensions(
                    (u32::MAX, u32::MAX),
                    (whole_target, whole_target),
                    dimensions,
                );
                if results.crops().into_iter().flatten().all(|crop| {
                    let (_, _, width, height) = crop.pixel_bounds(width, height);
                    width.max(height) >= target
                }) {
                    break;
                }
                whole_target += 1;
            }
            whole_target
        }
        _ => target,
    }
}

fn apply_cover_crop(
    image: image::DynamicImage,
    source_dims: Option<(u32, u32)>,
    layout_dims: Option<(u32, u32)>,
    crop: Option<crate::folder_thumb_pins::CoverCrop>,
) -> (image::DynamicImage, Option<(u32, u32)>, Option<(u32, u32)>) {
    let Some(crop) = crop else {
        return (image, source_dims, layout_dims);
    };
    let (width, height) = source_dims.unwrap_or((image.width(), image.height()));
    let (_, _, source_width, source_height) = crop.pixel_bounds(width, height);
    let (x, y, width, height) = crop.pixel_bounds(image.width(), image.height());
    (
        image.crop_imm(x, y, width, height),
        Some((source_width, source_height)),
        None,
    )
}

// The original raster has one handoff boundary before representative-only changes.
#[cfg(test)]
fn prepare_cover_thumbnail_raster<T>(
    image: image::DynamicImage,
    source_dims: Option<(u32, u32)>,
    layout_dims: Option<(u32, u32)>,
    crop: Option<crate::folder_thumb_pins::CoverCrop>,
    offer_original: impl FnOnce(&image::DynamicImage, (u32, u32)) -> T,
) -> (
    image::DynamicImage,
    Option<(u32, u32)>,
    Option<(u32, u32)>,
    T,
) {
    let offered = offer_original(
        &image,
        source_dims.unwrap_or((image.width(), image.height())),
    );
    let (image, source_dims, layout_dims) = apply_cover_crop(image, source_dims, layout_dims, crop);
    (image, source_dims, layout_dims, offered)
}

/// バイト列から JPEG を TurboJPEG で DCT scale 付きデコードする。
///
/// `target_px` は最終 thumbnail 表示の max-edge 目安。これに対して
/// `pick_dct_scale_num` で M/8 を選び、libjpeg-turbo の `set_scaling_factor`
/// 経由でデコード時にスケールダウンする。
///
/// 詳細: docs/dct-scale-plan.md §2-§3

pub fn decode_jpeg_turbo_scaled_from_bytes(
    data: &[u8],
    target_px: u32,
) -> Result<(image::DynamicImage, ScaleStats), DctDecodeError> {
    decode_jpeg_turbo_scaled_from_bytes_with_crop(data, target_px, None)
}

fn decode_jpeg_turbo_scaled_from_bytes_with_crop(
    data: &[u8],
    target_px: u32,
    crop: Option<crate::folder_thumb_pins::CoverCrop>,
) -> Result<(image::DynamicImage, ScaleStats), DctDecodeError> {
    decode_jpeg_turbo_scaled_with_axis(data, target_px, crop, false)
}

fn decode_jpeg_turbo_scaled_with_axis(
    data: &[u8],
    target_px: u32,
    crop: Option<crate::folder_thumb_pins::CoverCrop>,
    analysis_height: bool,
) -> Result<(image::DynamicImage, ScaleStats), DctDecodeError> {
    let orientation = (analysis_height || crop.is_some())
        .then(|| read_exif_orientation_from_bytes(data))
        .unwrap_or(1);
    decode_jpeg_turbo_scaled_with_orientation(data, target_px, crop, analysis_height, orientation)
}

fn decode_jpeg_turbo_scaled_with_orientation(
    data: &[u8],
    target_px: u32,
    crop: Option<crate::folder_thumb_pins::CoverCrop>,
    analysis_height: bool,
    orientation: u16,
) -> Result<(image::DynamicImage, ScaleStats), DctDecodeError> {
    use DctDecodeError::*;
    use turbojpeg::{Decompressor, Image, PixelFormat, ScalingFactor};

    let mut dec = Decompressor::new().map_err(|e| Fallback(format!("Decompressor::new: {e}")))?;
    let header = dec
        .read_header(data)
        .map_err(|e| Fallback(format!("read_header: {e}")))?;

    // lossless JPEG は `set_scaling_factor != 1/1` がエラー。scale=1/1 強制で
    // TurboJPEG full decode を維持する (None で fallback すると遅くなるため)。
    let target_px = crop.map_or(target_px, |crop| {
        let (width, height) = if (5..=8).contains(&orientation) {
            (header.height, header.width)
        } else {
            (header.width, header.height)
        };
        cover_crop_decode_target(
            target_px,
            (width as f64, height as f64),
            crop,
            width.max(height) as u32,
        )
    });

    let m = if header.is_lossless {
        8
    } else {
        let src_max = if analysis_height {
            if (5..=8).contains(&orientation) {
                header.width as u32
            } else {
                header.height as u32
            }
        } else {
            (header.width as u32).max(header.height as u32)
        };
        pick_dct_scale_num(src_max, target_px)
    };
    let scale = ScalingFactor::new(m as usize, 8);
    dec.set_scaling_factor(scale)
        .map_err(|e| Fallback(format!("set_scaling_factor: {e}")))?;

    let scaled = header.scaled(scale);

    // allocation safety: checked_mul + max bound。失敗時は TerminalRejection
    // (= fallback NG)。adversarial JPEG が image::open でもっと巨大な allocation
    // を要求する事故を防ぐ。
    let byte_count = scaled
        .width
        .checked_mul(scaled.height)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| {
            TerminalRejection(format!(
                "decoded buffer overflow: {}x{}x3",
                scaled.width, scaled.height
            ))
        })?;
    if byte_count > MAX_DECODED_BYTES {
        return Err(TerminalRejection(format!(
            "decoded buffer too large: {} bytes > {} max",
            byte_count, MAX_DECODED_BYTES
        )));
    }
    let mut buf = vec![0u8; byte_count];

    let out = Image {
        pixels: buf.as_mut_slice(),
        width: scaled.width,
        pitch: scaled.width * 3,
        height: scaled.height,
        format: PixelFormat::RGB,
    };
    dec.decompress(data, out)
        .map_err(|e| Fallback(format!("decompress: {e}")))?;

    let rgb = image::RgbImage::from_raw(scaled.width as u32, scaled.height as u32, buf)
        .ok_or_else(|| Fallback("RgbImage::from_raw failed".into()))?;
    let img = image::DynamicImage::ImageRgb8(rgb);
    let stats = ScaleStats {
        src_w: header.width as u32,
        src_h: header.height as u32,
        scale_num: m,
        out_w: scaled.width as u32,
        out_h: scaled.height as u32,
    };
    Ok((img, stats))
}

/// JPEG ファイルパスから TurboJPEG で DCT scale 付きデコードする。
///
/// 圧縮ファイルサイズが `MAX_TURBOJPEG_INPUT_SIZE` を超える場合は
/// `Fallback` を返し、image::open / WIC chain に降ろす。
pub fn decode_jpeg_turbo_scaled_from_path(
    path: &Path,
    target_px: u32,
) -> Result<(image::DynamicImage, ScaleStats), DctDecodeError> {
    decode_jpeg_turbo_scaled_from_path_with_crop(path, target_px, None)
}

fn decode_jpeg_turbo_scaled_from_path_with_crop(
    path: &Path,
    target_px: u32,
    crop: Option<crate::folder_thumb_pins::CoverCrop>,
) -> Result<(image::DynamicImage, ScaleStats), DctDecodeError> {
    use DctDecodeError::*;
    let meta = std::fs::metadata(path).map_err(|e| Fallback(format!("metadata: {e}")))?;
    if meta.len() > MAX_TURBOJPEG_INPUT_SIZE {
        return Err(Fallback(format!(
            "input too large for TurboJPEG: {} bytes > {} max",
            meta.len(),
            MAX_TURBOJPEG_INPUT_SIZE
        )));
    }
    let data = std::fs::read(path).map_err(|e| Fallback(format!("read: {e}")))?;
    decode_jpeg_turbo_scaled_from_bytes_with_crop(&data, target_px, crop)
}

/// 拡張子 (小文字、先頭 `.` なし) が **Susie プラグイン専用** か判定する。
///
/// 「ネイティブ (image クレート / WIC) でデコード不可、かつ Susie が対応する」
/// 場合に true。MAG / PI / PIC / Q4 / MAKI 等が該当。
///
/// この場合 image::open + WIC を試行する分のオーバーヘッド (約 5ms/枚) を
/// 省くため、デコードチェーンを直接 Susie へショートカットする。
fn is_susie_only_ext(ext_lower: &str) -> bool {
    !crate::folder_tree::SUPPORTED_EXTENSIONS.contains(&ext_lower)
        && crate::susie_loader::supports_extension(ext_lower)
}

/// パスから小文字拡張子を抜き出すヘルパ。拡張子なしなら空文字列。
fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// ZIP エントリ名から小文字拡張子を抜き出すヘルパ。
fn ext_lower_str(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// ZIP エントリのバイト列を image → WIC → Susie の順にフォールバックしてデコード。
/// 成功した経路を `decode_source` に書き戻す (Native はデフォルト、変更しない)。
///
/// 拡張子が Susie 専用 (MAG/PI 等) の場合は image::open + WIC をスキップし、
/// 直接 Susie へ送ることで約 5ms/枚のオーバーヘッドを削減する。
fn decode_zip_chain(
    bytes: &[u8],
    entry_name: &str,
    priority: bool,
    cancel: Option<Arc<AtomicBool>>,
    decode_source: &mut crate::stats::DecodeSource,
    orientation: &mut crate::image_decode::Orientation,
    auto_analysis: Option<&mut Option<CoverAutoAnalysis>>,
) -> image::ImageResult<image::DynamicImage> {
    let source = crate::image_decode::Source::Bytes {
        bytes,
        hint: entry_name,
    };
    if let Some(owner) = auto_analysis
        && matches!(
            image::guess_format(bytes),
            Ok(image::ImageFormat::Png | image::ImageFormat::WebP)
        )
    {
        // Own metadata and the initial full decode together. The same upright
        // raster goes to the index, material, and detector; no metadata reread.
        let analysis = decode_cover_auto_analysis_image(source, None, cancel.as_ref())
            .map_err(|error| image::ImageError::IoError(std::io::Error::other(error)))?;
        *decode_source = analysis.decoder;
        *orientation = crate::image_decode::Orientation::Applied;
        let image = analysis.image.clone();
        *owner = Some(analysis);
        return Ok(image);
    }
    let decoded = if is_susie_only_ext(&ext_lower_str(entry_name)) {
        crate::image_decode::susie(source, priority, cancel.clone())
            .map_err(image::ImageError::IoError)?
    } else {
        crate::image_decode::decode(
            source,
            crate::avif_decoder::Workload::Background,
            priority,
            cancel.as_ref(),
        )?
    };
    *decode_source = decoded.decoder;
    *orientation = decoded.orientation;
    Ok(decoded.image)
}

const JPEG_EXTENSIONS: &[&str] = &["jpg", "jpeg", "jpe", "jfif"];

fn is_jpeg_extension(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    JPEG_EXTENSIONS.iter().any(|&e| e == lower)
}

pub fn is_jpeg_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|s| is_jpeg_extension(s))
}

pub fn is_jpeg_entry(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|s| is_jpeg_extension(s))
}

pub(crate) fn apply_orientation(img: image::DynamicImage, orientation: u16) -> image::DynamicImage {
    match orientation {
        1 => img,                    // 正常
        2 => img.fliph(),            // 左右反転
        3 => img.rotate180(),        // 180°
        4 => img.flipv(),            // 上下反転
        5 => img.rotate90().fliph(), // 転置
        6 => img.rotate90(),         // 90° CW
        7 => img.rotate90().flipv(), // 転置 + 反転
        8 => img.rotate270(),        // 270° CW
        _ => img,
    }
}

/// 表示用 ColorImage の最小ピクセル数 (起動直後で cell_size が小さすぎる場合の最低品質保証)
const DISPLAY_PX_MIN: u32 = 256;
/// 表示用 ColorImage の最大ピクセル数 (4K 2列などの巨大セルで過大メモリを防ぐ)
const DISPLAY_PX_MAX: u32 = 2048;

/// 現在のセルサイズから表示用 ColorImage の画素数を算出する。
///
/// 論理ピクセル × DPI スケールで物理ピクセルを求め、DISPLAY_PX_MIN-DISPLAY_PX_MAX px にクランプする。
/// - 下限 DISPLAY_PX_MIN: 起動直後で cell_size が小さすぎる場合の最低品質保証
/// - 上限 DISPLAY_PX_MAX: 4K 2列などの巨大セルで過大メモリを防ぐ (最大 16 MB/ColorImage)
pub fn compute_display_px(cell_w: f32, cell_h: f32, dpi: f32) -> u32 {
    let logical_max = cell_w.max(cell_h).max(1.0);
    let physical = (logical_max * dpi.max(0.5)).ceil();
    (physical as u32).clamp(DISPLAY_PX_MIN, DISPLAY_PX_MAX)
}

// -----------------------------------------------------------------------
// メインのリクエスト処理
// -----------------------------------------------------------------------

fn send_thumb_failed(req: &LoadRequest, tx: &mpsc::Sender<ThumbMsg>, gen_done: &Arc<AtomicUsize>) {
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            req.idx,
            None,
            ThumbLoadOrigin::SourceIntrinsic,
            false,
            None,
            None,
            None,
            false,
            false,
            req.input_seq,
            req.items_gen,
        )
        .with_request_id(req.request_id),
    );
    gen_done.fetch_add(1, Ordering::Relaxed);
}

#[allow(clippy::too_many_arguments)]
fn send_cached_cover(
    idx: usize,
    input_seq: u64,
    items_gen: u64,
    request_id: ThumbnailRequestId,
    entry: crate::catalog::CacheEntry,
    adjustment: Option<&crate::adjustment::AdjustParams>,
    tx: &mpsc::Sender<ThumbMsg>,
    gen_done: &Arc<AtomicUsize>,
) {
    let image = crate::catalog::decode_thumb_to_color_image(&entry.jpeg_data).map(|image| {
        adjustment.map_or_else(
            || image.clone(),
            |params| crate::adjustment::apply_adjustments_fast(&image, params),
        )
    });
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            idx,
            image,
            ThumbLoadOrigin::FinalCache,
            false,
            None,
            entry.source_dims,
            entry.layout_dims,
            false,
            false,
            input_seq,
            items_gen,
        )
        .with_composite_rotation(folder_grid::snapshot(entry.selection_proof.as_ref()))
        .with_auto_material(entry.auto_material)
        .with_cover(entry.cover)
        .with_request_id(request_id),
    );
    gen_done.fetch_add(1, Ordering::Relaxed);
}

/// Source selection and video representative failures share the empty-folder tail.
fn finish_unreadable_cover(
    req: &LoadRequest,
    cancelled: bool,
    legacy_fallback: Option<crate::catalog::CacheEntry>,
    adjustment: Option<&crate::adjustment::AdjustParams>,
    tx: &mpsc::Sender<ThumbMsg>,
    gen_done: &Arc<AtomicUsize>,
) {
    if !cancelled && let Some(entry) = legacy_fallback {
        send_cached_cover(
            req.idx,
            req.input_seq,
            req.items_gen,
            req.request_id,
            entry,
            adjustment,
            tx,
            gen_done,
        );
        return;
    }
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            req.idx,
            None,
            ThumbLoadOrigin::SourceIntrinsic,
            false,
            None,
            None,
            None,
            cancelled,
            false,
            req.input_seq,
            req.items_gen,
        )
        .with_request_id(req.request_id),
    );
    gen_done.fetch_add(1, Ordering::Relaxed);
}

fn send_pinned_child_miss(
    req: &LoadRequest,
    tx: &mpsc::Sender<ThumbMsg>,
    gen_done: &Arc<AtomicUsize>,
) {
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            req.idx,
            None,
            ThumbLoadOrigin::DriveListChildMiss,
            false,
            None,
            None,
            None,
            false,
            false,
            req.input_seq,
            req.items_gen,
        )
        .with_request_id(req.request_id),
    );
    gen_done.fetch_add(1, Ordering::Relaxed);
}

#[cfg(test)]
fn drive_list_cache_key_allowed(key: &str) -> bool {
    !key.contains("|crop:") && !key.contains("|autocrop:")
}

fn send_pinned_only_cached(
    req: &LoadRequest,
    pin: &PinnedOnlyRequest,
    _cache_map: &std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    tx: &mpsc::Sender<ThumbMsg>,
    gen_done: &Arc<AtomicUsize>,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    catalog: Option<&crate::catalog::CatalogDb>,
    cancel: Option<&Arc<AtomicBool>>,
) -> bool {
    if !folder_pin_source_allowed(&req.path, &pin.source, &req.file_type_visibility) {
        return false;
    }
    let cache_key_prefix =
        representative_cache_key_for_policy(&pin.cache_key_prefix, &req.file_type_visibility);
    let canceled = || cancel.is_some_and(|flag| flag.load(Ordering::Acquire));
    if canceled() {
        return false;
    }
    // A retired map cannot authorize a drive tile. One short successor keeps
    // the original DB identity and grants read-only catalog access only.
    let resumed = if let Some(original) = catalog.filter(|db| db.is_retired()) {
        match original.resume_cache_only_catalog_after_maintenance(&canceled) {
            Ok(Some(db)) => Some(db),
            _ => return false,
        }
    } else {
        None
    };
    if let crate::folder_thumb_pins::FolderPinSource::File {
        rel,
        kind: crate::folder_thumb_pins::FileKind::Folder,
    } = &pin.source
    {
        // Keep the pre-EPUB first-frame seed: it can be shown before the
        // child pin, PDF generation, and exact writer key are resolved. The
        // following exact lookup is authoritative and replaces or rejects it.
        let preview = resumed
            .as_ref()
            .or(catalog)
            .and_then(|db| {
                db.load_latest_uncropped_with_prefix_matching(&cache_key_prefix, None)
                    .ok()
                    .flatten()
                    .map(|(_, entry)| entry)
            })
            .filter(|entry| !req.converted_row_mismatches(entry));
        if canceled() {
            return false;
        }
        let preview = preview.and_then(|entry| {
            crate::catalog::decode_thumb_to_color_image(&entry.jpeg_data).map(|image| {
                let _ = tx.send(
                    ThumbMsg::from_legacy_parts(
                        req.idx,
                        Some(image),
                        ThumbLoadOrigin::DriveListChildSeed,
                        false,
                        None,
                        entry.source_dims,
                        entry.layout_dims,
                        false,
                        false,
                        req.input_seq,
                        req.items_gen,
                    )
                    .with_request_id(req.request_id)
                    .with_composite_rotation(folder_grid::snapshot(entry.selection_proof.as_ref()))
                    .with_auto_material(entry.auto_material)
                    .with_converted_source_binding(req.converted_binding_for_row(&entry))
                    .with_cover(entry.cover.clone())
                    .provisional_pixels(),
                );
                entry
            })
        });
        if !send_pinned_child_folder_cached(
            req,
            rel,
            preview.as_ref(),
            tx,
            gen_done,
            pin_db,
            resumed.as_ref(),
            cancel,
        ) {
            if canceled() {
                return false;
            }
            send_pinned_child_miss(req, tx, gen_done);
        }
        return true;
    }
    let epub_source = pin
        .seed_proof
        .as_ref()
        .map(|DriveListSeedProof::EpubPath(path)| path.clone());
    let epub_read = if let Some(source) = epub_source.as_ref() {
        let Ok(read) = crate::pdf_loader::resolve_read_target(source) else {
            return false;
        };
        Some(read)
    } else {
        None
    };
    let epub_stamp = match epub_read.as_ref() {
        Some(read) => Some(match read.stamp.generation_catalog_pair() {
            Some(stamp) => stamp,
            None => return false,
        }),
        None => None,
    };
    let cached = resumed.as_ref().or(catalog).and_then(|db| {
        db.load_latest_uncropped_with_prefix_matching(&cache_key_prefix, epub_stamp)
            .ok()
            .flatten()
    });
    if canceled() {
        return false;
    }
    let cached = cached.filter(|(key, entry)| {
        let mut seed_request = req.clone();
        seed_request.cache_key_override = Some(key.clone());
        seed_request.folder_thumb_provenance = Some(crate::catalog::FolderThumbProvenance::Seeded);
        folder_cached_row_usable(&seed_request, entry, pin_db)
            && !req.converted_row_mismatches(entry)
    });

    let Some((filename, entry)) = cached else {
        crate::logger::log(format!(
            "drive-list pin: cached thumbnail missing ({})",
            pin.cache_key_prefix
        ));
        return false;
    };
    let converted_source_binding = req.converted_binding_for_row(&entry);
    let crate::catalog::CacheEntry {
        cover,
        jpeg_data: webp_data,
        source_dims,
        layout_dims,
        mtime,
        file_size,
        ..
    } = entry;

    if canceled() {
        return false;
    }
    let ci = crate::catalog::decode_thumb_to_color_image(&webp_data);
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            req.idx,
            ci,
            ThumbLoadOrigin::FinalCache,
            false,
            None,
            source_dims,
            layout_dims,
            false,
            false,
            req.input_seq,
            req.items_gen,
        )
        .with_converted_source_binding(converted_source_binding)
        .with_cover(cover)
        .with_request_id(req.request_id),
    );
    gen_done.fetch_add(1, Ordering::Relaxed);
    crate::logger::log(format!(
        "    idx={:>4} drive_list_pin_cache_hit  {filename} ({mtime}/{file_size})",
        req.idx,
    ));
    true
}

/// The child writer's exact catalog key is the authority for a drive-list
/// child tile. Neither lexical newest-row order nor a stored key's text is a
/// substitute for the current child pin route.
fn send_pinned_child_folder_cached(
    req: &LoadRequest,
    rel: &str,
    preview: Option<&crate::catalog::CacheEntry>,
    tx: &mpsc::Sender<ThumbMsg>,
    gen_done: &Arc<AtomicUsize>,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    resumed: Option<&crate::catalog::CatalogDb>,
    cancel: Option<&Arc<AtomicBool>>,
) -> bool {
    let canceled = || cancel.is_some_and(|flag| flag.load(Ordering::Acquire));
    if canceled() {
        return false;
    }
    let child = req.path.join(rel);
    let Some(sort) = req.folder_thumb_sort else {
        return false;
    };
    let use_full_path = crate::path_key::is_drive_or_share_root(&req.path);
    let source = pin_db.and_then(|db| db.lookup(&child));
    let resolved = source
        .as_ref()
        .and_then(|source| {
            crate::folder_thumb_pins::resolve_pin_target_cascaded_via(
                &child,
                source,
                |path| pin_db.and_then(|db| db.lookup(path)),
                req.folder_thumb_depth as usize,
            )
        })
        .filter(|target| resolved_pin_allowed(target, &req.file_type_visibility));
    // The folder writer falls back to its automatic representative when a pin
    // target disappears. Read that exact auto row in the cache-only path too.
    let provenance = if resolved
        .as_ref()
        .is_some_and(|target| matches!(target.kind, crate::folder_thumb_pins::ResolvedKind::Folder))
        || resolved.is_none()
    {
        crate::catalog::FolderThumbProvenance::AutoSelected
    } else {
        crate::catalog::FolderThumbProvenance::Seeded
    };
    let Some(base_key) = folder_thumb_cache_key_for_path(
        &child,
        use_full_path,
        sort,
        req.folder_thumb_depth,
        provenance,
    ) else {
        return false;
    };
    let epub_read = if let Some(target) = resolved.as_ref()
        && target.pdf_page.is_some()
        && is_epub_path(&target.abs_path)
    {
        let Ok(read) = crate::pdf_loader::resolve_read_target(&target.abs_path) else {
            return false;
        };
        Some(read)
    } else {
        None
    };
    let generation = match epub_read.as_ref() {
        Some(read) => Some(match read.stamp.generation_catalog_pair() {
            Some(pair) => pair,
            None => return false,
        }),
        None => None,
    };
    let key = resolved.as_ref().map_or_else(
        || base_key.clone(),
        |target| {
            with_pin_generation(
                target.pinned_cache_key(
                    &base_key,
                    crate::folder_thumb_pins::PinKeyMode::WithoutCrop,
                    None,
                ),
                generation,
            )
        },
    );
    let key = representative_cache_key_for_policy(&key, &req.file_type_visibility);
    let local;
    let catalog = if let Some(resumed) = resumed {
        resumed
    } else {
        let cache_dir = crate::catalog::default_cache_dir();
        let access = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir);
        let Some(admission) = access.wait_read_admission_with(&canceled) else {
            return false;
        };
        let Ok(Some(db)) = crate::catalog::CatalogDb::open_existing_read_only_admitted(
            &cache_dir, &req.path, admission,
        ) else {
            return false;
        };
        local = db;
        &local
    };
    let Ok(Some(entry)) = catalog.load_one(&key) else {
        return false;
    };
    if canceled() {
        return false;
    }
    // Includes a policy-scoped automatic fallback for an excluded nested leaf pin.
    let mut child_request = req.clone();
    child_request.path = child;
    child_request.cache_key_override = Some(key.clone());
    child_request.folder_thumb_provenance = Some(provenance);
    if !folder_cached_row_usable(&child_request, &entry, pin_db)
        || req.converted_row_mismatches(&entry)
    {
        return false;
    }
    if let Some(target) = resolved.as_ref() {
        let (mtime, size) = generation.unwrap_or((target.mtime, target.file_size));
        if entry.mtime != mtime || entry.file_size != size {
            return false;
        }
    }
    if canceled() {
        return false;
    }
    if preview.is_some_and(|seed| {
        seed.mtime == entry.mtime
            && seed.file_size == entry.file_size
            && seed.source_dims == entry.source_dims
            && seed.layout_dims == entry.layout_dims
            && seed.jpeg_data == entry.jpeg_data
            && seed.cover == entry.cover
    }) {
        // The UI may already have uploaded the seed. Complete the request
        // without creating another texture for the identical current row.
        let _ = tx.send(
            ThumbMsg::from_legacy_parts(
                req.idx,
                None,
                ThumbLoadOrigin::DriveListChildSeed,
                false,
                None,
                None,
                None,
                false,
                true,
                req.input_seq,
                req.items_gen,
            )
            .with_request_id(req.request_id),
        );
        gen_done.fetch_add(1, Ordering::Relaxed);
        return true;
    }
    let Some(image) = crate::catalog::decode_thumb_to_color_image(&entry.jpeg_data) else {
        return false;
    };
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            req.idx,
            Some(image),
            ThumbLoadOrigin::FinalCache,
            false,
            None,
            entry.source_dims,
            entry.layout_dims,
            false,
            false,
            req.input_seq,
            req.items_gen,
        )
        .with_composite_rotation(folder_grid::snapshot(entry.selection_proof.as_ref()))
        .with_auto_material(entry.auto_material)
        .with_converted_source_binding(req.converted_binding_for_row(&entry))
        .with_cover(entry.cover)
        .with_request_id(req.request_id),
    );
    gen_done.fetch_add(1, Ordering::Relaxed);
    true
}

/// 段階 B: 1 つの `LoadRequest` を処理する。
///
/// - 通常: `cache_map` を参照しキャッシュヒットしていれば WebP を復号して送信する
///   (`ThumbLoadOrigin::UpgradeableCache`)
/// - ミスまたは `SourceOnly`: `load_one_cached` に委譲してフルデコード
///   (`ThumbLoadOrigin::SourceGenerated`、段階 E のアップグレード経路)
#[allow(clippy::too_many_arguments)]
pub fn process_load_request(
    req: &mut LoadRequest,
    cache_map: &std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    tx: &mpsc::Sender<ThumbMsg>,
    catalog: impl Into<ThumbnailCatalogProvider>,
    thumb_px: u32,
    thumb_quality: u8,
    display_px: u32,
    cache_decision: CacheDecision,
    gen_done: &Arc<AtomicUsize>,
    stats: &Arc<Mutex<crate::stats::ThumbStats>>,
    cancel: Option<&Arc<AtomicBool>>,
    keep_start: &Arc<AtomicUsize>,
    keep_end: &Arc<AtomicUsize>,
    still_seek_thumbnail_pages: Option<&Arc<std::sync::RwLock<std::collections::HashSet<usize>>>>,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    edit_preview_db: Option<&Arc<crate::edit_preview_cache::EditPreviewCacheDb>>,
    adjustment_db: Option<&crate::adjustment_db::AdjustmentDb>,
    raw_handoff: Option<&RawThumbHandoff>,
) {
    process_load_request_with_provider(
        req,
        cache_map,
        tx,
        catalog.into(),
        thumb_px,
        thumb_quality,
        display_px,
        cache_decision,
        gen_done,
        stats,
        cancel,
        keep_start,
        keep_end,
        still_seek_thumbnail_pages,
        pin_db,
        edit_preview_db,
        adjustment_db,
        raw_handoff,
    );
}

fn observe_parent_stamp(req: &mut LoadRequest) {
    let RequestCatalog::Parent { row, work } = &req.catalog_target else {
        return;
    };
    if req.parent_observed != ParentObservedStamp::Unresolved {
        return;
    }
    let started = std::time::Instant::now();
    let pair = if is_epub_path(&row.source) {
        Some((req.mtime, req.file_size))
    } else {
        #[cfg(test)]
        PARENT_STAT_COUNT.with(|count| count.set(count.get() + 1));
        match std::fs::metadata(&row.source) {
            Ok(meta) => Some(crate::catalog::file_stamp(&meta)),
            Err(error) => {
                crate::logger::log(format!(
                    "parent thumbnail stat failed: {}: {error}",
                    row.source.display()
                ));
                let access = work.access();
                if access.is_admitted(work.identity().1) {
                    access.record_cache_error(format!("parent thumbnail stat: {error}"));
                }
                None
            }
        }
    };
    req.parent_observed = pair.map_or(ParentObservedStamp::Unavailable, |(mtime, size)| {
        ParentObservedStamp::Observed(mtime, size)
    });
    if crate::perf::is_enabled() {
        crate::perf::event(
            "thumb",
            "thumb_catalog_stat",
            None,
            req.input_seq,
            &[
                ("catalog_kind", serde_json::json!("parent")),
                (
                    "ms",
                    serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                ),
                ("observed", serde_json::json!(pair.is_some())),
            ],
        );
    }
}
#[cfg(test)]
thread_local! { static PARENT_STAT_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// Terminal embedded-art route. Deliberately receives no PDF/catalog provider
/// or cache_map: neither ordinary resolution nor PDF/parent writes belong here.
#[allow(clippy::too_many_arguments)]
fn process_epub_cover_request(
    req: &LoadRequest,
    tx: &mpsc::Sender<ThumbMsg>,
    thumb_px: u32,
    thumb_quality: u8,
    display_px: u32,
    cache_decision: CacheDecision,
    gen_done: &Arc<AtomicUsize>,
    cancel: Option<&Arc<AtomicBool>>,
    keep_start: &Arc<AtomicUsize>,
    keep_end: &Arc<AtomicUsize>,
    still_seek_thumbnail_pages: Option<&Arc<std::sync::RwLock<std::collections::HashSet<usize>>>>,
) {
    let EpubCoverRequest::Prepared {
        cache_dir,
        admission,
        io_sem,
    } = &req.epub_cover
    else {
        send_thumb_failed(req, tx, gen_done);
        return;
    };
    let should_cancel = || {
        cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
            || !thumbnail_request_in_current_keep(
                req,
                still_seek_thumbnail_pages.map(|pages| pages.as_ref()),
                keep_start.load(Ordering::Relaxed),
                keep_end.load(Ordering::Relaxed),
            )
    };
    let options = crate::epub_cover_thumbnail::EpubCoverThumbnailOptions {
        thumb_px,
        thumb_quality: thumb_quality as f32,
        cache_dir: cache_dir.clone(),
        cache_decision,
        io_sem: Arc::clone(io_sem),
    };
    let payload = match crate::epub_cover_thumbnail::generate_with_options(
        &req.path,
        &options,
        req.source_policy,
        *admission,
        display_px,
        &should_cancel,
    ) {
        Ok(Some(pixels)) => ThumbMsgPayload::Pixels(ThumbPixels {
            composite_rotation: None,
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: CoverIdentity::Unrotatable,
            converted_source_binding: None,
            image: pixels.image,
            origin: pixels.origin,
            from_edit_preview: false,
            edit_preview_adjustment: None,
            source_coverage: crate::source_coverage::SourceCoverage::FullSource,
            source_dims: Some(pixels.source_dims),
            layout_dims: None,
        }),
        Ok(None) => {
            send_thumb_failed(req, tx, gen_done);
            return;
        }
        Err(crate::epub_cover_thumbnail::EpubCoverThumbnailError::Canceled) => {
            ThumbMsgPayload::Canceled
        }
        Err(crate::epub_cover_thumbnail::EpubCoverThumbnailError::Failed(error)) => {
            crate::logger::log(format!(
                "epub cover thumbnail failed {}: {error}",
                req.path.display()
            ));
            send_thumb_failed(req, tx, gen_done);
            return;
        }
    };
    let _ = tx.send(ThumbMsg {
        idx: req.idx,
        input_seq: req.input_seq,
        items_gen: req.items_gen,
        request_id: req.request_id,
        payload,
    });
    gen_done.fetch_add(1, Ordering::Relaxed);
}

#[allow(clippy::too_many_arguments)]
fn process_load_request_with_provider(
    req: &mut LoadRequest,
    cache_map: &std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    tx: &mpsc::Sender<ThumbMsg>,
    // **v1.0.0**: `Arc` 経由で受け取る (= 内部の WebP cache hit catch-up worker が
    // `Arc::clone` で所有権を持ったまま background スレッドに移すため)。既存 `&CatalogDb`
    // を期待する内部関数 (`load_one_cached` 等) には `.as_ref()` で透過的に渡せる。
    catalog: ThumbnailCatalogProvider,
    thumb_px: u32,
    thumb_quality: u8,
    display_px: u32,
    cache_decision: CacheDecision,
    gen_done: &Arc<AtomicUsize>,
    stats: &Arc<Mutex<crate::stats::ThumbStats>>,
    cancel: Option<&Arc<AtomicBool>>,
    keep_start: &Arc<AtomicUsize>,
    keep_end: &Arc<AtomicUsize>,
    still_seek_thumbnail_pages: Option<&Arc<std::sync::RwLock<std::collections::HashSet<usize>>>>,
    // pin-aware auto-pick 用の DB ハンドル。`resolve_folder_thumb_image` が
    // recursive auto-pick の各段でサブフォルダの pin を引いて leaf 画像へ
    // cascade 解決する。`None` のとき従来の純粋 auto-pick になる。
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    edit_preview_db: Option<&Arc<crate::edit_preview_cache::EditPreviewCacheDb>>,
    adjustment_db: Option<&crate::adjustment_db::AdjustmentDb>,
    raw_handoff: Option<&RawThumbHandoff>,
) {
    let provider = catalog;
    #[cfg(all(windows, any(test, feature = "test-script")))]
    trace_request_begin(req, display_px);
    if let Some(key) = req.cache_key_override.as_mut() {
        *key = representative_cache_key_for_policy_with_auto_in_archive(
            key,
            &req.file_type_visibility,
            req.auto_cover_crop,
            Some(&req.path),
        );
    }
    if let RequestCatalog::Parent { row, .. } = &mut req.catalog_target {
        row.row_key = representative_cache_key_for_policy_with_auto_in_archive(
            &row.row_key,
            &req.file_type_visibility,
            req.auto_cover_crop,
            Some(&req.path),
        );
    }
    if matches!(req.catalog_target, RequestCatalog::Parent { .. }) {
        let key = cache_key_for_request(req)
            .map(|key| key.into_owned())
            .unwrap_or_default();
        if let Some(outer_key) = &req.parent_request_key {
            if *outer_key != key {
                crate::logger::log(format!(
                    "parent thumbnail derived key mismatch: {outer_key} != {key}"
                ));
                debug_assert_eq!(*outer_key, key, "Parent request changed its outer key");
                send_thumb_failed(req, tx, gen_done);
                return;
            }
        } else {
            // Direct worker callers have no UI admission step. Capture their identity
            // here too; admitted requests already carry it across all derivations.
            req.capture_parent_request_key();
        }
    }
    if let LoadRequestSource::AudioThumbnail(audio) = &req.raw_source {
        // Display/ordering stamps (notably bookmarks/history) never participate in Audio source identity.
        let should_cancel = || {
            cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
                || !thumbnail_request_in_current_keep(
                    req,
                    still_seek_thumbnail_pages.map(|pages| pages.as_ref()),
                    keep_start.load(Ordering::Relaxed),
                    keep_end.load(Ordering::Relaxed),
                )
        };
        let raw_executor = match raw_handoff {
            Some(RawThumbHandoff::Local(handoff)) => Some(Arc::clone(&handoff.executor)),
            Some(RawThumbHandoff::DedicatedWorker(executor)) => Some(Arc::clone(executor)),
            _ => None,
        };
        let options = crate::audio_thumbnail::AudioThumbnailOptions {
            thumb_px,
            thumb_quality: thumb_quality as f32,
            cache_dir: audio.cache_dir.clone(),
            cache_decision,
            raw_executor,
            cancel: cancel.cloned(),
        };
        let payload = match crate::audio_thumbnail::generate_with_options(
            &req.path,
            audio.sidecar.as_deref(),
            &options,
            req.source_policy,
            audio.admission,
            display_px,
            &should_cancel,
        ) {
            Ok(Some(pixels)) => ThumbMsgPayload::Pixels(ThumbPixels {
                composite_rotation: None,
                auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                cover: CoverIdentity::Unrotatable,
                converted_source_binding: None,
                image: pixels.image,
                origin: pixels.origin,
                from_edit_preview: false,
                edit_preview_adjustment: None,
                source_coverage: crate::source_coverage::SourceCoverage::FullSource,
                source_dims: Some(pixels.source_dims),
                layout_dims: None,
            }),
            Ok(None) => ThumbMsgPayload::NoArt,
            Err(crate::audio_thumbnail::AudioThumbnailError::Canceled) => ThumbMsgPayload::Canceled,
            Err(crate::audio_thumbnail::AudioThumbnailError::Failed(error)) => {
                crate::logger::log(format!(
                    "audio thumbnail failed {}: {error}",
                    req.path.display()
                ));
                ThumbMsgPayload::Failed {
                    origin: ThumbLoadOrigin::SourceIntrinsic,
                }
            }
        };
        let _ = tx.send(ThumbMsg {
            idx: req.idx,
            input_seq: req.input_seq,
            items_gen: req.items_gen,
            request_id: req.request_id,
            payload,
        });
        // Unlike the generic source path, the shared generator has completed cache admission before returning.
        gen_done.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let initial_catalog = if provider.uses_lazy_catalog(req) {
        None
    } else {
        provider.resolve(req, cancel)
    };
    let catalog = initial_catalog.as_ref();
    if matches!(req.raw_source, LoadRequestSource::RawHalfDeveloped { .. }) {
        let raw_source = std::mem::take(&mut req.raw_source);
        let proof = match &raw_source {
            LoadRequestSource::RawHalfDeveloped {
                folder_selection_proof,
                ..
            } => folder_selection_proof.clone(),
            LoadRequestSource::ReadyRaster { .. }
            | LoadRequestSource::FolderComposite(_)
            | LoadRequestSource::Original
            | LoadRequestSource::AudioThumbnail(_)
            | LoadRequestSource::AudioArtPrune { .. } => unreachable!(),
        };
        let pinned_adjustment = req
            .pinned_page_adjustment_key
            .as_deref()
            .and_then(|key| adjustment_db.and_then(|db| db.get_page_params(key)))
            .filter(|params| !params.is_color_identity());
        load_one_cached(
            req.virtual_folder_parent.as_deref(),
            &req.path,
            req.zip_entry.as_deref(),
            None,
            None,
            req.pdf_page,
            None,
            &req.pdf_credential,
            req.cache_key_override.as_deref(),
            req.idx,
            tx,
            provider.save_target(req),
            Some(cache_map),
            req.mtime,
            req.file_size,
            gen_done,
            thumb_px,
            thumb_quality,
            display_px,
            cache_decision,
            stats,
            cancel,
            req.priority,
            req.input_seq,
            req.items_gen,
            req.request_id,
            req.pdf_render_validity.clone(),
            crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
            req.force_cache,
            true,
            pinned_adjustment.as_ref(),
            req.folder_thumb_provenance,
            proof.as_ref(),
            raw_source,
            None,
            None,
            cover_identity_for_location(
                &if let Some(entry) = &req.zip_entry {
                    ReadLocation::ArchiveEntry {
                        archive: req.path.clone(),
                        entry: entry.clone(),
                    }
                } else {
                    ReadLocation::File(req.path.clone())
                },
                req.books_root.as_deref(),
            ),
            None,
            req.cover_crop,
            None, // RAW development never enters automatic cover detection.
            req.zip_dir_prefix.as_deref(),
            req.converted_source
                .as_ref()
                .filter(|_| req.zip_entry.is_some())
                .map(|source| source.bind_archive(&req.path)),
        );
        return;
    }
    if let Some(pin) = req.pinned_only.as_ref() {
        if !send_pinned_only_cached(
            req,
            pin,
            cache_map,
            tx,
            gen_done,
            pin_db,
            catalog.map(|db| db.as_ref()),
            cancel,
        ) {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                let _ = tx.send(ThumbMsg {
                    idx: req.idx,
                    input_seq: req.input_seq,
                    items_gen: req.items_gen,
                    request_id: req.request_id,
                    payload: ThumbMsgPayload::Canceled,
                });
                gen_done.fetch_add(1, Ordering::Relaxed);
            } else {
                send_thumb_failed(req, tx, gen_done);
            }
        }
        return;
    }

    if !req.file_type_visibility.is_all_visible()
        && req.source_policy.allows_source()
        && matches!(req.epub_pin_fallback, Some(PinFallback::Automatic(_)))
        && req
            .cache_key_override
            .as_deref()
            .is_some_and(|key| key.contains(CACHE_KEY_PIN_SUFFIX))
        && (req.zip_entry.is_some()
            || matches!(
                req.resolve_override,
                Some(ResolveStrategy::ZipDirRepresentative | ResolveStrategy::ZipFirstImage)
            ))
        && !policy_archive_pin_visible(req, cancel.map(AsRef::as_ref))
    {
        let mut fallback = req.epub_pin_fallback.as_deref().unwrap().clone();
        fallback.inherit_request_identity_from(req);
        // Keep the writer/reader pin route and stamp: parent and drive consumers must find
        // the completed automatic projection without inspecting archive ancestry themselves.
        if req.cover_crop.is_none() {
            fallback.cache_key_override = req.cache_key_override.clone();
            fallback.auto_cover_crop = req.auto_cover_crop;
        }
        fallback.mtime = req.mtime;
        fallback.file_size = req.file_size;
        fallback.force_cache = req.force_cache;
        process_load_request(
            &mut fallback,
            cache_map,
            tx,
            provider.clone(),
            thumb_px,
            thumb_quality,
            display_px,
            cache_decision,
            gen_done,
            stats,
            cancel,
            keep_start,
            keep_end,
            still_seek_thumbnail_pages,
            pin_db,
            edit_preview_db,
            adjustment_db,
            raw_handoff,
        );
        return;
    }

    let fallback_or_fail = || {
        if let Some(PinFallback::Automatic(fallback)) = req.epub_pin_fallback.as_ref() {
            let mut fallback = fallback.as_ref().clone();
            fallback.inherit_request_identity_from(req);
            if req.cover_crop.is_none() && req.auto_cover_crop.is_some() {
                fallback.cache_key_override = req.cache_key_override.clone();
                fallback.auto_cover_crop = req.auto_cover_crop;
            }
            process_load_request(
                &mut fallback,
                cache_map,
                tx,
                provider.clone(),
                thumb_px,
                thumb_quality,
                display_px,
                cache_decision,
                gen_done,
                stats,
                cancel,
                keep_start,
                keep_end,
                still_seek_thumbnail_pages,
                pin_db,
                edit_preview_db,
                adjustment_db,
                raw_handoff,
            );
        } else {
            send_thumb_failed(req, tx, gen_done);
        }
    };

    let resolved_request = match prepare_load_request_stamp(req) {
        Ok(prepared) => prepared,
        Err(PrepareRequestError::NotConverted) => {
            match req.epub_pin_fallback.as_ref() {
                Some(PinFallback::EpubBookCover(fallback)) => {
                    let mut fallback = fallback.as_ref().clone();
                    fallback.inherit_request_identity_from(req);
                    // NotConverted is the completed resolution decision for
                    // this request. A newly published generation must not turn
                    // the unrotatable substitute into ordinary PDF page 0.
                    process_epub_cover_request(
                        &fallback,
                        tx,
                        thumb_px,
                        thumb_quality,
                        display_px,
                        cache_decision,
                        gen_done,
                        cancel,
                        keep_start,
                        keep_end,
                        still_seek_thumbnail_pages,
                    );
                }
                _ if matches!(req.epub_cover, EpubCoverRequest::Prepared { .. }) => {
                    process_epub_cover_request(
                        req,
                        tx,
                        thumb_px,
                        thumb_quality,
                        display_px,
                        cache_decision,
                        gen_done,
                        cancel,
                        keep_start,
                        keep_end,
                        still_seek_thumbnail_pages,
                    );
                }
                _ => fallback_or_fail(),
            }
            return;
        }
        Err(_) => {
            fallback_or_fail();
            return;
        }
    };
    let epub_read = resolved_request.as_ref().map(|(_, read)| read);
    let mut effective_request = resolved_request
        .as_ref()
        .map_or_else(|| req.clone(), |(stamped, _)| stamped.clone());
    let req = &mut effective_request;
    // カタログキーを共通 helper で組み立て (auto_aspect の seed フェーズと共有)。
    // None ケース (path に file_name が無い等の異常) は既存挙動に合わせて空文字 fallback。
    let key_cow = cache_key_for_request(req)
        .map(|key| key.into_owned())
        .unwrap_or_default();
    let filename: &str = key_cow.as_ref();

    // 編集済みページは通常 catalog より先に、source 解像度 edit-result 由来の
    // 永続プレビューを試す。ディスク上は最大辺 2048px / q=90 を保持し、ここで
    // display_px へ縮小した完成済み派生画像を受け取る。後段の idle quality-upgrade で
    // 元画像に差し替えてはいけない。
    let pinned_page_adjustment = req
        .pinned_page_adjustment_key
        .as_deref()
        .and_then(|key| adjustment_db.and_then(|db| db.get_page_params(key)))
        .filter(|params| !params.is_color_identity());

    let edit_preview = if req.cover_crop.is_some() || req.source_policy.bypasses_cache() {
        None
    } else if let (Some(item_key), Some(db)) = (req.edit_preview_key.as_deref(), edit_preview_db) {
        // Sample immediately before the DB lookup. `EditPreviewCacheDb::clear` increments this
        // epoch while holding the same connection mutex after DELETE succeeds, so a successful
        // pre-clear read is always distinguishable when its message reaches the UI later.
        let epoch = db.epoch();
        let preview = if matches!(
            req.pdf_stamp_policy,
            PdfStampPolicy::ResolveInWorker | PdfStampPolicy::Resolved(_)
        ) {
            db.load_for_container(item_key, req.mtime, req.file_size, display_px)
        } else if req.edit_preview_validate_container {
            std::fs::metadata(&req.path).ok().and_then(|meta| {
                db.load_for_container(
                    item_key,
                    crate::ui_helpers::mtime_secs(&meta),
                    meta.len() as i64,
                    display_px,
                )
            })
        } else {
            db.load(item_key, req.mtime, req.file_size, display_px)
        };
        preview.map(|preview| (preview, epoch))
    } else {
        None
    };
    if let Some((preview, epoch)) = edit_preview {
        let cover = if req.zip_entry.is_none()
            && req.pdf_page.is_none()
            && cover_identity_for_location(
                &ReadLocation::File(req.path.clone()),
                req.books_root.as_deref(),
            ) == CoverIdentity::Unrotatable
        {
            CoverIdentity::Unrotatable
        } else {
            CoverIdentity::Page(req.edit_preview_key.clone().expect("preview key"))
        };
        let image = if let Some(params) = pinned_page_adjustment.as_ref() {
            let adjusted =
                crate::adjustment::apply_adjustments_fast(&preview.adjustment_base, params);
            crate::edit_preview_cache::composite_cached_annotation_layers(
                &adjusted,
                &preview.annotation_layers,
            )
        } else {
            preview.image
        };
        let _ = tx.send(
            ThumbMsg::from_legacy_parts(
                req.idx,
                Some(image),
                ThumbLoadOrigin::EditPreviewCache { epoch },
                true,
                Some(ThumbEditPreviewAdjustment {
                    base: preview.adjustment_base,
                    annotation_layers: preview.annotation_layers,
                }),
                Some(preview.source_dims),
                preview.layout_dims,
                false,
                false,
                req.input_seq,
                req.items_gen,
            )
            .with_source_coverage(preview.coverage)
            .with_converted_source_binding(req.converted_binding_for_cover(&cover))
            .with_cover(cover)
            .with_request_id(req.request_id),
        );
        gen_done.fetch_add(1, Ordering::Relaxed);
        crate::logger::log(format!(
            "    idx={:>4} edit_preview_cache_hit  {filename}",
            req.idx,
        ));
        return;
    }

    let req_t0 = std::time::Instant::now();
    if crate::perf::is_enabled() {
        crate::perf::event(
            "thumb",
            "decode_begin",
            Some(filename),
            req.input_seq,
            &[
                ("idx", serde_json::Value::from(req.idx)),
                ("priority", serde_json::Value::from(req.priority)),
                (
                    "skip_cache",
                    serde_json::Value::from(req.source_policy.bypasses_cache()),
                ),
            ],
        );
    }

    // 段階 E: SourceOnly のときはキャッシュヒット判定を飛ばして
    // 必ず元画像からデコードする (アイドル時の画質アップグレード用)
    let retired_cache_only = req.source_policy == LoadSourcePolicy::CacheOnly
        && (catalog.is_some_and(|db| db.is_retired())
            || (req.catalog_target.is_retired() && !req.uses_memory_pin_seed()));
    let memory = if req.source_policy.allows_cache() && !retired_cache_only {
        cache_map.read().ok().and_then(|map| {
            map.get(filename)
                .filter(|entry| entry.mtime == req.mtime && entry.file_size == req.file_size)
                .cloned()
        })
    } else {
        None
    };
    // Rejected memory rows take the ordinary miss path, including Parent observation.
    let mut legacy_fallback = None;
    let mut replacement = None;
    let memory = memory.filter(|entry| {
        if req.refresh_legacy_cover && entry.cover == CoverIdentity::Legacy {
            legacy_fallback = Some(entry.clone());
            if matches!(req.catalog_target, RequestCatalog::Fixed { .. }) {
                replacement = Some(CoverRowReplacement::Legacy);
            }
            false
        } else if req.converted_row_mismatches(entry) {
            if matches!(req.catalog_target, RequestCatalog::Fixed { .. }) {
                replacement = Some(CoverRowReplacement::ConvertedSource);
            }
            false
        } else {
            true
        }
    });
    // Synthetic search memory alone is not evidence that a Parent row exists.
    if memory.is_none() && req.source_policy.allows_source() {
        observe_parent_stamp(req);
    }
    let resolved_catalog = if memory.is_none() {
        provider.resolve(req, cancel)
    } else {
        None
    };
    let memory_hit = memory.is_some();
    let (lookup_key, lookup_mtime, lookup_size) = provider.lookup_identity(req, filename);
    if req.source_policy.allows_cache() {
        let cached = memory.or_else(|| {
            let db = resolved_catalog.as_ref()?;
            if !provider.looks_up_catalog_on_miss(req, db) && !retired_cache_only {
                return None;
            }
            let started = std::time::Instant::now();
            let entry = if retired_cache_only && db.is_retired() {
                provider.resume_cache_only_lookup(req, db, &lookup_key, cancel)
            } else {
                db.load_one(&lookup_key)
            };
            let entry = match entry {
                Ok(entry) => entry
                    .filter(|entry| entry.mtime == lookup_mtime && entry.file_size == lookup_size),
                Err(error) => {
                    crate::logger::log(format!("thumbnail catalog lookup failed: {error}"));
                    db.record_cache_error(format!("thumbnail catalog lookup: {error}"));
                    None
                }
            };
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "thumb",
                    "thumb_catalog_lookup",
                    None,
                    req.input_seq,
                    &[
                        (
                            "catalog_kind",
                            serde_json::json!(if matches!(
                                req.catalog_target,
                                RequestCatalog::Parent { .. }
                            ) {
                                "parent"
                            } else if matches!(req.catalog_target, RequestCatalog::Fixed { .. }) {
                                "fixed"
                            } else {
                                "collection"
                            }),
                        ),
                        (
                            "ms",
                            serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                        ("hit", serde_json::json!(entry.is_some())),
                    ],
                );
            }
            entry
        });
        let cached = cached.filter(|entry| folder_cached_row_usable(req, entry, pin_db));
        let cached = cached.filter(|entry| {
            if req.refresh_legacy_cover && entry.cover == CoverIdentity::Legacy {
                legacy_fallback = Some(entry.clone());
                replacement = Some(CoverRowReplacement::Legacy);
                false
            } else if req.converted_row_mismatches(entry) {
                replacement = Some(CoverRowReplacement::ConvertedSource);
                false
            } else {
                true
            }
        });
        if let Some(entry) = cached {
            let ci = crate::catalog::decode_thumb_to_color_image(&entry.jpeg_data).map(|image| {
                match pinned_page_adjustment.as_ref() {
                    Some(params) => crate::adjustment::apply_adjustments_fast(&image, params),
                    None => image,
                }
            });
            if (provider.uses_lazy_catalog(req) || !memory_hit) && ci.is_none() {
                crate::logger::log(format!("thumbnail: invalid cached WebP: {filename}"));
                if let Some(db) = resolved_catalog.as_ref() {
                    db.record_cache_error("thumbnail: invalid cached WebP");
                }
            } else {
                if matches!(req.catalog_target, RequestCatalog::Parent { .. }) {
                    let mut memory_entry = entry.clone();
                    memory_entry.mtime = req.mtime;
                    memory_entry.file_size = req.file_size;
                    if let Ok(mut map) = cache_map.write() {
                        map.insert(filename.to_owned(), memory_entry);
                    }
                }
                let cache_ms = req_t0.elapsed().as_secs_f64() * 1000.0;
                // 通常 cache hit: 元ソースからの idle quality-upgrade 対象
                // source_dims はカタログ由来 (旧バージョンで作成された
                // エントリには None が入っている)
                let _ = tx.send(
                    ThumbMsg::from_legacy_parts(
                        req.idx,
                        ci,
                        ThumbLoadOrigin::UpgradeableCache,
                        false,
                        None,
                        entry.source_dims,
                        entry.layout_dims,
                        false,
                        false,
                        req.input_seq,
                        req.items_gen,
                    )
                    .with_composite_rotation(folder_grid::snapshot(entry.selection_proof.as_ref()))
                    .with_auto_material(entry.auto_material)
                    .with_converted_source_binding(req.converted_binding_for_row(&entry))
                    .with_cover(entry.cover.clone())
                    .with_request_id(req.request_id),
                );
                gen_done.fetch_add(1, Ordering::Relaxed);
                crate::logger::log(format!(
                    "    idx={:>4} cache_hit={cache_ms:>5.1}ms  {filename}",
                    req.idx,
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "thumb",
                        "decode_end",
                        Some(filename),
                        req.input_seq,
                        &[
                            ("idx", serde_json::Value::from(req.idx)),
                            ("ms", serde_json::Value::from(cache_ms)),
                            ("from_cache", serde_json::Value::from(true)),
                        ],
                    );
                }
                // ── pdf_meta catch-up (v1.0.0) ──
                // PDF ファイルサムネが WebP cache hit したケース (= render_page を skip した
                // ケース) では `pdf_meta` テーブルが populate されない。v0.x 時代の WebP
                // サムネ済みユーザーがアップグレードした場合、初回 Enter で cache miss
                // になり 800ms 級の待ちが入る。サムネを表示した直後に裏で enumerate して
                // pdf_meta を埋めることで、その PDF の初回 Enter から瞬時にする。
                // Parent memory hits must not open a DB, even when a derived request
                // carries an earlier observation. Only an observed parent-DB hit
                // can start catch-up; Fixed retains its existing memory-hit behavior.
                let catchup_allowed = match &req.catalog_target {
                    RequestCatalog::Fixed { .. } => true,
                    RequestCatalog::Parent { .. } => {
                        !memory_hit
                            && matches!(req.parent_observed, ParentObservedStamp::Observed(..))
                    }
                    RequestCatalog::CollectionSourceParent { .. } => false,
                };
                if req.pdf_page.is_some()
                    && catchup_allowed
                    && req
                        .cache_key_override
                        .as_deref()
                        .is_some_and(|key| key.starts_with(CACHE_KEY_PDF))
                {
                    let catchup_catalog = provider.save_target(req).open_if(true, false);
                    let catchup_arc = match catchup_catalog {
                        Some(catalog_provider::SaveCatalog::Parent(db)) => Some(db),
                        Some(catalog_provider::SaveCatalog::Fixed(_)) => initial_catalog.clone(),
                        None => None,
                    };
                    let mut catchup_request = req.clone();
                    if let ParentObservedStamp::Observed(mtime, size) = req.parent_observed {
                        catchup_request.mtime = mtime;
                        catchup_request.file_size = size;
                    }
                    maybe_spawn_pdf_meta_catchup(&catchup_request, catchup_arc.as_ref());
                }
                return;
            }
        }
    }
    let save_target = provider.save_target(req);

    // CacheOnly miss completes both worker and image terminals without opening the source.
    // The UI owner retires this request and retains only archive-judgement demand admission.
    if !req.source_policy.allows_source() {
        let _ = tx.send(ThumbMsg {
            idx: req.idx,
            input_seq: req.input_seq,
            items_gen: req.items_gen,
            request_id: req.request_id,
            payload: ThumbMsgPayload::CacheOnlyMiss,
        });
        gen_done.fetch_add(1, Ordering::Relaxed);
        if crate::perf::is_enabled() {
            crate::perf::event(
                "thumb",
                "cache_only_miss",
                Some(filename),
                req.input_seq,
                &[("idx", serde_json::Value::from(req.idx))],
            );
        }
        return;
    }

    let resolved = resolve_read_after_cache_miss(req, pin_db, cancel);
    let mut cover = cover_identity_for_location(&resolved.location, req.books_root.as_deref());
    let converted_source_binding = match &resolved.location {
        ReadLocation::ArchiveEntry { archive, .. } => req
            .converted_source
            .as_ref()
            .map(|source| source.bind_archive(archive)),
        _ => None,
    };
    let (load_path, zip_entry_ref) = match &resolved.location {
        ReadLocation::File(path) => (path.as_path(), None),
        ReadLocation::ArchiveEntry { archive, entry } => (archive.as_path(), Some(entry.as_str())),
        ReadLocation::PdfPage { pdf, .. } => (pdf.as_path(), None),
        ReadLocation::Video(path) => (path.as_path(), None),
        ReadLocation::ChildCached => (req.path.as_path(), None),
        ReadLocation::Unreadable { cancelled } => {
            finish_unreadable_cover(
                req,
                *cancelled,
                legacy_fallback,
                pinned_page_adjustment.as_ref(),
                tx,
                gen_done,
            );
            return;
        }
    };
    debug_assert_eq!(resolved.effective_stamp, (req.mtime, req.file_size));
    let cover_crop = resolved.cover_crop;
    let auto_cover_crop = resolved.auto_cover_crop.ok();
    let needs_heavy_io = resolved.needs_heavy_io;
    let mut folder_selection_proof = resolved.folder_selection_proof;
    let folder_composite = resolved.folder_composite;
    let cached_pinned_folder_thumb = resolved.cached_child;
    let preloaded_zip_bytes = resolved.preloaded_zip_bytes;

    // 重い I/O (ZIP/フォルダ) 完了後の stale チェック:
    // resolve に数秒かかった場合、スクロールで keep_range 外になっている可能性がある。
    // 不要な decode + send を省き、UI 側の requested 除去を早める。
    // canceled=true で送信 → poll_thumbnails で Evicted (retriable) に戻す。
    // Failed にしないのは、scroll 戻り時に再ロードできるようにするため。
    if needs_heavy_io {
        let ks = keep_start.load(Ordering::Relaxed);
        let ke = keep_end.load(Ordering::Relaxed);
        if !thumbnail_request_in_current_keep(
            req,
            still_seek_thumbnail_pages.map(AsRef::as_ref),
            ks,
            ke,
        ) {
            crate::logger::log(format!(
                "    idx={:>4} STALE (after I/O resolve)  {}",
                req.idx,
                req.path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "thumb",
                    "skip",
                    None,
                    req.input_seq,
                    &[
                        ("idx", serde_json::Value::from(req.idx)),
                        ("reason", serde_json::Value::from("stale_after_io")),
                    ],
                );
            }
            let _ = tx.send(
                ThumbMsg::from_legacy_parts(
                    req.idx,
                    None,
                    ThumbLoadOrigin::SourceIntrinsic,
                    false,
                    None,
                    None,
                    None,
                    true,
                    false,
                    req.input_seq,
                    req.items_gen,
                )
                .with_request_id(req.request_id),
            );
            gen_done.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }

    let composite_raster = if let ReadLocation::Video(path) = &resolved.location {
        cover = CoverIdentity::Unrotatable;
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            finish_unreadable_cover(
                req,
                true,
                legacy_fallback,
                pinned_page_adjustment.as_ref(),
                tx,
                gen_done,
            );
            return;
        }
        let raster = read_video_cover_raster(path, display_px.max(thumb_px));
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            finish_unreadable_cover(
                req,
                true,
                legacy_fallback,
                pinned_page_adjustment.as_ref(),
                tx,
                gen_done,
            );
            return;
        }
        match raster {
            Some((image, decode_ms)) => Some(LoadRequestSource::ReadyRaster { image, decode_ms }),
            None => {
                crate::logger::log(format!(
                    "video-only book cover unavailable: {}",
                    path.display()
                ));
                finish_unreadable_cover(
                    req,
                    cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)),
                    legacy_fallback,
                    pinned_page_adjustment.as_ref(),
                    tx,
                    gen_done,
                );
                return;
            }
        }
    } else if let Some(input) = folder_composite {
        let result = folder_selection_proof
            .as_mut()
            .ok_or(false)
            .and_then(|proof| {
                folder_grid::compose(req, input, proof, display_px.max(thumb_px), cancel)
            });
        match result {
            Ok(raster) => {
                cover = CoverIdentity::Unrotatable;
                Some(LoadRequestSource::FolderComposite(raster))
            }
            Err(cancelled) => {
                if !cancelled {
                    if let Ok(mut stats) = stats.lock() {
                        stats.record_failed();
                    }
                }
                let _ = tx.send(
                    ThumbMsg::from_legacy_parts(
                        req.idx,
                        None,
                        ThumbLoadOrigin::SourceIntrinsic,
                        false,
                        None,
                        None,
                        None,
                        cancelled,
                        false,
                        req.input_seq,
                        req.items_gen,
                    )
                    .with_request_id(req.request_id),
                );
                gen_done.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
    } else {
        None
    };

    // 再帰先の非画像 pin は、直上一覧で生成済みだった WebP を完成ソースとして使う。
    // DB miss / stale / decode failure は resolver 側で従来の画像 auto-pick へ戻っており、
    // ここから PDF render や ZIP scan を起動することはない。
    if let Some(cached) = cached_pinned_folder_thumb {
        let cover = if cached.cover == CoverIdentity::Legacy {
            cached
                .selected_pin
                .as_ref()
                .and_then(|pin| {
                    let target = &pin.target;
                    if let Some(entry) = &target.zip_entry {
                        Some(CoverIdentity::Page(crate::adjustment_db::zip_entry_key(
                            &target.abs_path,
                            entry,
                        )))
                    } else if let Some(page) = target.pdf_page {
                        Some(CoverIdentity::Page(crate::edit_source::page_key_for_pdf(
                            &target.abs_path,
                            page,
                        )))
                    } else if matches!(
                        target.kind,
                        crate::folder_thumb_pins::ResolvedKind::Image
                            | crate::folder_thumb_pins::ResolvedKind::Video
                    ) {
                        Some(cover_identity_for_location(
                            &ReadLocation::File(target.abs_path.clone()),
                            req.books_root.as_deref(),
                        ))
                    } else {
                        None
                    }
                })
                .unwrap_or(CoverIdentity::Unknown)
        } else {
            cached.cover.clone()
        };
        let policy_should_save =
            cache_decision.should_cache(&cached.source_path, cached.source_file_size, 0.0, 0.0);
        let mut mirrored = false;
        // Legacy pin bytes may be mirrored only to the existing fixed catalog,
        // never to the new source-parent namespace. Request origin is irrelevant.
        if let Some(cat) = save_target
            .fixed_catalog()
            .filter(|_| req.force_cache || replacement.is_some() || policy_should_save)
        {
            match cat.save_auto_folder_bytes(
                filename,
                req.mtime,
                req.file_size,
                cached.source_dims,
                cached.layout_dims,
                &cached.webp_data,
                folder_selection_proof.as_ref(),
                &cover,
                cached.auto_material,
            ) {
                Ok(true) => {
                    if let Ok(mut map) = cache_map.write() {
                        map.insert(
                            filename.to_owned(),
                            crate::catalog::CacheEntry {
                                auto_material: cached.auto_material,
                                cover: cover.clone(),
                                mtime: req.mtime,
                                file_size: req.file_size,
                                jpeg_data: cached.webp_data.clone(),
                                source_dims: cached.source_dims,
                                layout_dims: cached.layout_dims,
                                folder_provenance: Some(
                                    crate::catalog::FolderThumbProvenance::AutoSelected,
                                ),
                                selection_proof: folder_selection_proof.clone(),
                            },
                        );
                    }
                    mirrored = true;
                }
                Ok(false) => {
                    crate::logger::log(format!(
                        "    idx={:>4} recursive pin cache mirror skipped: invalid bytes  {}",
                        req.idx, cached.cache_key
                    ));
                }
                Err(error) => {
                    crate::logger::log(format!(
                        "    idx={:>4} recursive pin cache mirror failed: {error}  {}",
                        req.idx, cached.cache_key
                    ));
                }
            }
        }
        let _ = tx.send(
            ThumbMsg::from_legacy_parts(
                req.idx,
                Some(cached.image),
                ThumbLoadOrigin::FinalCache,
                false,
                None,
                cached.source_dims,
                cached.layout_dims,
                false,
                false,
                req.input_seq,
                req.items_gen,
            )
            .with_auto_material(cached.auto_material)
            .with_converted_source_binding(None)
            .with_cover(cover)
            .with_request_id(req.request_id),
        );
        gen_done.fetch_add(1, Ordering::Relaxed);
        crate::logger::log(format!(
            "    idx={:>4} recursive_pin_cache_hit mirrored={} source={}/{}  {}",
            req.idx, mirrored, cached.source_mtime, cached.source_file_size, cached.cache_key
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "thumb",
                "decode_end",
                Some(filename),
                req.input_seq,
                &[
                    ("idx", serde_json::Value::from(req.idx)),
                    (
                        "ms",
                        serde_json::Value::from(req_t0.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("from_cache", serde_json::Value::from(true)),
                    ("recursive_pin_cache", serde_json::Value::from(true)),
                ],
            );
        }
        return;
    }

    // PDF ページの stale チェック:
    // PDFium レンダは 1 枚 1 秒クラスの重処理なので、cache miss 時にも
    // 開始前に keep_range 外になっていれば中断する。これがないと
    // スクロール往復で同じページが複数回レンダされる事故が起きる。
    if req.pdf_page.is_some() && req.source_policy.allows_cache() {
        let ks = keep_start.load(Ordering::Relaxed);
        let ke = keep_end.load(Ordering::Relaxed);
        if !thumbnail_request_in_current_keep(
            req,
            still_seek_thumbnail_pages.map(AsRef::as_ref),
            ks,
            ke,
        ) {
            crate::logger::log(format!(
                "    idx={:>4} STALE (pdf before render)  {}",
                req.idx,
                req.path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "thumb",
                    "skip",
                    None,
                    req.input_seq,
                    &[
                        ("idx", serde_json::Value::from(req.idx)),
                        ("reason", serde_json::Value::from("stale_pdf_before_render")),
                    ],
                );
            }
            let _ = tx.send(
                ThumbMsg::from_legacy_parts(
                    req.idx,
                    None,
                    ThumbLoadOrigin::SourceIntrinsic,
                    false,
                    None,
                    None,
                    None,
                    true,
                    false,
                    req.input_seq,
                    req.items_gen,
                )
                .with_request_id(req.request_id),
            );
            gen_done.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }

    // PDF render 経路 (pdf_page=Some) で cache 保存可能なら HarvestOnCancel に切替。
    // = 「PDFium が既に処理した結果を捨てない」ための投資回収。
    // 静的 gate: SourceOnly / catalog 無し / cache_map 無し のいずれかが該当すれば
    // どうせ cache 保存しないので harvest 待ちの意味が無く AbortOnCancel に倒す。
    // (詳細は docs/pdf-pool-harvest-on-cancel-plan.md)
    let cancel_policy = if req.pdf_page.is_some()
        && req.source_policy.allows_cache()
        && save_target.can_harvest(req.force_cache || replacement.is_some(), cache_decision)
    {
        crate::pdf_loader::CancelWaitPolicy::HarvestOnCancel
    } else {
        crate::pdf_loader::CancelWaitPolicy::AbortOnCancel
    };

    let verified_source_bytes = match req.relative_page_provenance.as_ref() {
        Some(provenance) => match if crate::editor_format::is_editor_path(load_path) {
            provenance
                .open_verified()
                .map(|file| VerifiedSource::Editor(file.into_opened()))
        } else {
            with_verified_relative_page_bytes(provenance, VerifiedSource::Bytes)
        } {
            Ok(bytes) => Some(bytes),
            Err(error) => {
                crate::logger::log(format!(
                    "thumb_loader: rejected relative bookmark page {}: {error}",
                    req.path.display()
                ));
                send_thumb_failed(req, tx, gen_done);
                return;
            }
        },
        None => None,
    };

    let deferred_req = matches!(req.raw_source, LoadRequestSource::Original).then(|| req.clone());
    let raw_source = composite_raster.unwrap_or_else(|| req.raw_source.clone());
    load_one_cached(
        req.virtual_folder_parent.as_deref(),
        load_path,
        zip_entry_ref,
        preloaded_zip_bytes,
        verified_source_bytes,
        req.pdf_page,
        epub_read,
        &req.pdf_credential,
        req.cache_key_override.as_deref(),
        req.idx,
        tx,
        save_target,
        Some(cache_map),
        req.mtime,
        req.file_size,
        gen_done,
        thumb_px,
        thumb_quality,
        display_px,
        cache_decision,
        stats,
        cancel,
        req.priority,
        req.input_seq,
        req.items_gen,
        req.request_id,
        req.pdf_render_validity.clone(),
        cancel_policy,
        req.force_cache || replacement.is_some(),
        req.source_policy.bypasses_cache(),
        pinned_page_adjustment.as_ref(),
        req.folder_thumb_provenance,
        folder_selection_proof.as_ref(),
        raw_source,
        raw_handoff,
        deferred_req,
        cover,
        legacy_fallback,
        cover_crop,
        auto_cover_crop,
        req.zip_dir_prefix.as_deref(),
        converted_source_binding,
    );
    if crate::perf::is_enabled() {
        let total_ms = req_t0.elapsed().as_secs_f64() * 1000.0;
        crate::perf::event(
            "thumb",
            "decode_end",
            Some(filename),
            req.input_seq,
            &[
                ("idx", serde_json::Value::from(req.idx)),
                ("ms", serde_json::Value::from(total_ms)),
                ("from_cache", serde_json::Value::from(false)),
            ],
        );
    }
}

/// open / containment check / use を1つの境界にまとめる。consumer は検証完了後の
/// owned bytes だけを受け取り、candidate path を再 open できない。
pub(crate) fn with_verified_relative_page_bytes<T>(
    provenance: &crate::book_bookmarks::RelativePageProvenance,
    consume: impl FnOnce(Vec<u8>) -> T,
) -> std::io::Result<T> {
    provenance.read_verified().map(consume)
}

// ─────────────────────────────────────────────────────────────────────
// pdf_meta catch-up worker (v1.0.0)
// ─────────────────────────────────────────────────────────────────────
//
// WebP cache hit で PDF サムネが表示されたが、`pdf_meta` テーブルに行が
// 無いケースで裏で enumerate を実行して populate するためのヘルパー。
//
// 主な発動シーン:
//   - v0.x → v1.0.0 アップグレードユーザー: catalog 内の thumb は既に WebP で
//     キャッシュ済みなので render_page が走らず、`pdf_meta` は空のまま。初回
//     Enter で 800ms 級の待ちが発生する。
//   - サムネ表示時にこの catch-up が裏で走れば、ユーザーが「サムネを見て一拍
//     置いて Enter」する自然な間に pdf_meta が埋まる → 初回 Enter から瞬時化。
//
// 安全策 (Codex round 1-5 で確立したルール):
//   1. `pdf_password=None` で enumerate を試みる (= session pw を持ち込まない)。
//      成功すれば「password 不要」確定 → `set_pdf_meta(false)`。失敗すれば PDF が
//      暗号化されている可能性が高いので何も書かない (= 次回 Enter で
//      poll_pdf_enumerate がパスワードダイアログを出して正しい flag を書く)。
//   2. **CatchupQueue + pending HashSet** (= 旧「in-flight set」相当) で同 path の
//      重複 enqueue を防ぎ、優先度別 bounded VecDeque (high cap 16 / low cap 256)
//      で総作業量を抑える。lane が満杯のときだけ drop、lane 間は独立 (= low の flood
//      が high の neighbor prefetch を蝕まない)。詳細は下の `CatchupQueueState` 定義
//      とその周辺コメント参照。

use std::collections::{HashSet, VecDeque};
use std::sync::OnceLock;

// ── catch-up / neighbor prefetch ジョブの種類 ──

enum CatchupJobKind {
    /// WebP cache hit 経由: `enumerate_pages(password=None)` のみ、書き込みは pdf_meta のみ
    MetaOnly {
        catalog: Arc<crate::catalog::CatalogDb>,
    },
    /// load_pdf_as_folder の neighbor 経由: `render_page(page=0, password=None)` を実行し、
    /// pdf_meta + parent catalog の `pdfthumb:` WebP まで populate
    NeighborPrefetch {
        catalog: Arc<crate::catalog::CatalogDb>,
        thumb_px: u32,
        thumb_quality: u8,
        pdf_credential: crate::pdf_passwords::PdfCredential,
    },
}

struct CatchupJob {
    path: std::path::PathBuf,
    kind: CatchupJobKind,
    /// **review #11/#13 対応**: enqueue 時点の `current_cancel` を握っておく。
    /// フォルダ移動 (`bump_catchup_epoch`) で worker / 各種 PDFium ジョブを
    /// 即中断するため、render_page に渡すと共に、job 取り出し時にも
    /// `is_cancelled()` で早期 skip 判定する。
    cancel: Arc<AtomicBool>,
}

// ── キュー本体 (Codex P2 round 2 対応) ──
//
// 旧設計 (request ごとに `std::thread::spawn`、in-flight HashSet サイズ cap=8 で drop)
// は PDF 多数フォルダで「8 件超 cache hit が永久に retry されない」「catch-up が
// 直近の neighbor prefetch 枠を食う」問題があった (Codex round 3 指摘)。
//
// 新設計: 単一 worker スレッド + 優先度別 bounded VecDeque + dedup HashSet:
//   - high (= neighbor prefetch、cap 16): load_pdf_as_folder 直後の Ctrl+↑↓ 想定
//   - low (= cache-hit catch-up、cap 256): scroll で滑り込む cache hit の大波対応
//   - worker は high → low の順で 1 件ずつ pop、PDF worker pool 経由で実作業
//   - 同一 path 重複は HashSet で 1 件に集約 (= dedup)
//   - cap 超過時のみ drop。drop しても機能不整合なし (Enter で必ず populate される)

struct CatchupQueueState {
    high: VecDeque<CatchupJob>,
    low: VecDeque<CatchupJob>,
    /// queue に入っている (or 現在 worker が処理中) の path 集合。dedup 用。
    pending: HashSet<std::path::PathBuf>,
    shutdown: bool,
    /// **review #11/#13 対応**: 現行 epoch の cancel flag。enqueue する job に焼き
    /// 付けて、フォルダ移動時に `bump_epoch` で旧 epoch を一括キャンセルする。
    current_cancel: Arc<AtomicBool>,
}

struct CatchupQueue {
    state: Mutex<CatchupQueueState>,
    cv: Condvar,
}

impl CatchupQueue {
    /// 現行 epoch の cancel flag を立てて、新しい epoch を開始する。フォルダ移動
    /// (= 新しい `load_folder` / `load_pdf_as_folder`) のときに呼ぶ。
    ///
    /// **挙動 (review #11/#13)**:
    ///   - 既存の `high` / `low` queue を全て drop。pending HashSet もクリア。
    ///     → 未処理ジョブを即座に捨てる。`Arc<CatalogDb>` への参照もここで切れる。
    ///   - 旧 cancel flag を true にセット。worker が今まさに走らせている
    ///     render_page / enumerate_pages は cancel を読んで Interrupted で抜ける。
    ///   - 新 cancel flag を生成。以降の enqueue はこれを焼き付ける。
    fn bump_epoch(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.current_cancel.store(true, Ordering::Relaxed);
        state.current_cancel = Arc::new(AtomicBool::new(false));
        state.high.clear();
        state.low.clear();
        state.pending.clear();
        // worker は wait 中なら新しい job を待っているだけなので notify 不要。
        // 進行中の job は cancel flag を読んで自発的に抜ける。
    }
}

/// 外部から呼ぶ public API。フォルダ移動の入口 (`App::load_folder` /
/// `load_pdf_as_folder` 等) で呼んで、前フォルダ向け catch-up を全部キャンセルする。
pub fn bump_catchup_epoch() {
    catchup_queue().bump_epoch();
}

/// high (neighbor prefetch) の queue 上限。Ctrl+↑↓ で連打しても 16 件先まで温める。
const MAX_NEIGHBOR_PENDING: usize = 16;
/// low (cache-hit catch-up) の queue 上限。100+ PDF フォルダの scroll でも収まる規模。
const MAX_CATCHUP_PENDING: usize = 256;

static CATCHUP_QUEUE: OnceLock<Arc<CatchupQueue>> = OnceLock::new();

fn catchup_queue() -> &'static Arc<CatchupQueue> {
    CATCHUP_QUEUE.get_or_init(|| {
        let queue = Arc::new(CatchupQueue {
            state: Mutex::new(CatchupQueueState {
                high: VecDeque::new(),
                low: VecDeque::new(),
                pending: HashSet::new(),
                shutdown: false,
                current_cancel: Arc::new(AtomicBool::new(false)),
            }),
            cv: Condvar::new(),
        });
        let q = Arc::clone(&queue);
        std::thread::Builder::new()
            .name("pdf-meta-catchup".into())
            .spawn(move || catchup_worker_loop(q))
            .expect("spawn pdf-meta-catchup worker");
        queue
    })
}

/// `catchup_worker_loop` が処理中の job について、関数を抜ける (= 正常 return も
/// panic unwind も) ときに pending HashSet から確実に取り除く RAII guard。
///
/// **review #2 対応**: 旧実装は `process_meta_only` / `process_neighbor_prefetch`
/// が成功 return したパスだけで pending を削除していたので、panic が起きると path が
/// 永続的に pending に残り、以降の `maybe_spawn_pdf_meta_catchup` がその path を
/// 永久に dedup でスキップ → cache hit 経由 catch-up が無音で停止していた。
/// Drop は unwind しても呼ばれるので、ここで除去すれば panic 後も catch-up 機能は
/// 1 件の path 漏れだけで済む。
struct PendingGuard<'a> {
    queue: &'a CatchupQueue,
    path: &'a std::path::PathBuf,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        // Mutex poisoning にも対応: poisoned でも内側の HashSet は触れる
        let mut state = match self.queue.state.lock() {
            Ok(s) => s,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.pending.remove(self.path);
    }
}

/// バックグラウンドワーカーループ。high → low の順で pop し、1 件ずつ実作業。
///
/// **panic 回復 (review #2 対応)**: 1 件の job 処理が panic しても worker thread が
/// 死なないように `catch_unwind` で囲う。worker が死ぬと `OnceLock` で再起動できず、
/// cache hit 経由 pdf_meta catch-up が無音で停止して PDF Enter latency が
/// 旧バージョン (≈700ms cold) に静かに退行する。
fn catchup_worker_loop(queue: Arc<CatchupQueue>) {
    loop {
        // queue から 1 件取り出す。空なら Condvar で寝る。
        let job = {
            let mut state = queue.state.lock().unwrap();
            loop {
                if state.shutdown {
                    return;
                }
                if let Some(j) = state.high.pop_front() {
                    break j;
                }
                if let Some(j) = state.low.pop_front() {
                    break j;
                }
                state = queue.cv.wait(state).unwrap();
            }
        };

        let path = job.path.clone();
        // Drop guard で pending 削除を保証 (panic unwind でも実行される)
        let _pending_guard = PendingGuard {
            queue: &queue,
            path: &path,
        };
        let kind = job.kind;
        let cancel = job.cancel;
        // **review #11/#13 対応**: job 取り出し時に cancel チェック。フォルダ移動で
        // bump_epoch されていれば、まだ走り出していない job をここで早期 skip
        // (= PDFium IPC を無駄に発行しない)。
        if cancel.load(Ordering::Relaxed) {
            continue;
        }
        let path_for_job = path.clone();
        let cancel_for_job = Arc::clone(&cancel);
        let panic_result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || match kind {
                CatchupJobKind::MetaOnly { catalog } => {
                    process_meta_only(&path_for_job, &catalog, &cancel_for_job)
                }
                CatchupJobKind::NeighborPrefetch {
                    catalog,
                    thumb_px,
                    thumb_quality,
                    pdf_credential,
                } => process_neighbor_prefetch(
                    &path_for_job,
                    &catalog,
                    thumb_px,
                    thumb_quality,
                    &cancel_for_job,
                    &pdf_credential,
                ),
            }));
        if let Err(payload) = panic_result {
            let msg = panic_payload_to_string(&payload);
            crate::logger::log(format!(
                "pdf-meta-catchup: job panicked, worker survived (path={}): {msg}",
                path.display()
            ));
        }
        // _pending_guard ここで drop → pending HashSet から path 除去
    }
}

fn panic_payload_to_string(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

/// 実作業: cache hit 経由の pdf_meta catch-up (enumerate のみ、確信値 false で書き込み)
fn process_meta_only(path: &Path, catalog: &crate::catalog::CatalogDb, cancel: &Arc<AtomicBool>) {
    process_meta_only_with(path, catalog, cancel, |path, read, cancel| {
        if let Some(read) = read {
            crate::pdf_loader::enumerate_pages_with_read_target(
                path,
                read,
                None,
                Some(Arc::clone(cancel)),
                crate::pdf_loader::EnumerateOptions::default(),
            )
            .map(|result| result.pages.len() as u32)
        } else {
            crate::pdf_loader::enumerate_pages_with_cancel(path, None, Some(Arc::clone(cancel)))
                .map(|pages| pages.len() as u32)
        }
    });
}

fn process_meta_only_with(
    path: &Path,
    catalog: &crate::catalog::CatalogDb,
    cancel: &Arc<AtomicBool>,
    enumerate: impl FnOnce(
        &Path,
        Option<&crate::pdf_loader::ReadTarget>,
        &Arc<AtomicBool>,
    ) -> std::io::Result<u32>,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let Some((mtime, file_size, epub_read)) = pdf_derived_stamp(path) else {
        return;
    };

    // pdf_meta が既に populate 済みなら skip (= enqueue から処理開始までの間に他経路が
    // 書き込んだケース)
    if catalog
        .get_pdf_meta(filename, mtime, file_size)
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }

    // password=None で試行。
    // **review #10 対応 (negative cache)**: 暗号化 PDF だと毎回 enumerate が失敗する
    // が、旧実装は失敗時に何も書かなかったため pdf_meta 行が無いまま残り、
    // scroll でまた同じ thumb が cache-hit するたびに maybe_spawn_pdf_meta_catchup
    // が同じ path を再 enqueue → 50 件保護 PDF だと毎スクロール 5-65 秒の IPC を
    // 無限にバーンしていた。失敗時は (page_count=0, password_required=true) で
    // negative cache 行を書いて re-enqueue を止める。
    // **Codex P3-2 対応**: cancel を enumerate にも伝搬する (cancel-aware 版を使う)。
    // `bump_catchup_epoch` によるフォルダ移動キャンセルが、走行中の MetaOnly enumerate も
    // Interrupted で抜けさせる (旧実装: cancel 非対応の `enumerate_pages` を呼んでいて
    // 走行中の MetaOnly は完走するまで PDF worker を占有していた)。
    let result = enumerate(path, epub_read.as_ref(), cancel);
    match result {
        Ok(count) => {
            if let Err(e) = catalog.set_pdf_meta(
                filename, mtime, file_size, count,
                false, // password not required (enumerate succeeded without pw)
            ) {
                crate::logger::log(format!(
                    "pdf-meta-catchup: set_pdf_meta failed for {filename}: {e}"
                ));
            }
        }
        Err(e) => {
            let msg = format!("{e}");
            if is_password_required_error(&msg) {
                // negative cache: 0 ページ + password_required=true。
                // `try_apply_pdf_meta_cache` 側で has_saved_password=false なら
                // placeholder を出さずに通常 enumerate (= ユーザーへ password 入力
                // ダイアログ) に倒れる。
                if let Err(e2) = catalog.set_pdf_meta(filename, mtime, file_size, 0, true) {
                    crate::logger::log(format!(
                        "pdf-meta-catchup: negative cache write failed for {filename}: {e2}"
                    ));
                }
            } else {
                crate::logger::log(format!(
                    "pdf-meta-catchup: enumerate failed for {filename}: {msg}"
                ));
            }
        }
    }
}

/// PDFium のパスワード要求エラーかを判定する。`PdfiumError::PdfiumLibraryInternalError(
/// PdfiumInternalError::PasswordError)` の Display 文字列に "Password" が含まれる
/// ことを利用する (`src/app.rs:6376` と同じ pattern)。
fn is_password_required_error(msg: &str) -> bool {
    msg.contains("Password") || msg.contains("password")
}

/// Called on a background worker. EPUB uses one pinned generation for the whole
/// derived-data operation; plain PDFs keep their existing file-stat behavior.
fn pdf_derived_stamp(path: &Path) -> Option<(i64, i64, Option<crate::pdf_loader::ReadTarget>)> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
    {
        let read = crate::pdf_loader::resolve_read_target(path).ok()?;
        return resolved_epub_derived_stamp(read);
    }
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Some((mtime, meta.len() as i64, None))
}

fn resolved_epub_derived_stamp(
    read: crate::pdf_loader::ReadTarget,
) -> Option<(i64, i64, Option<crate::pdf_loader::ReadTarget>)> {
    let (mtime, size) = read.stamp.generation_catalog_pair()?;
    Some((mtime, size, Some(read)))
}

fn is_epub_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
}

/// 実作業: neighbor prefetch (render page 0 + pdf_meta + WebP サムネ)
fn process_neighbor_prefetch(
    path: &Path,
    parent_catalog: &crate::catalog::CatalogDb,
    thumb_px: u32,
    thumb_quality: u8,
    cancel: &Arc<AtomicBool>,
    pdf_credential: &crate::pdf_passwords::PdfCredential,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let Some((mtime, file_size, epub_read)) = pdf_derived_stamp(path) else {
        return;
    };
    let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };

    // 既に pdf_meta + thumb 両方 cache 済みなら skip
    let meta = parent_catalog
        .get_pdf_meta(filename, mtime, file_size)
        .ok()
        .flatten();
    let meta_present = meta.is_some();
    // **review #10 対応**: negative cache (password_required=true) を持つ PDF は
    // None で render しても失敗確定。thumb がまだ無くても retry しない。
    // これを忘れると thumb_present=false で毎回 render_page → 同じ password エラーで
    // IPC を浪費する loop に陥る。
    if matches!(meta, Some((_, true))) && !pdf_credential.is_saved() {
        return;
    }
    let folder_key = format!("{}{}", CACHE_KEY_PDF, filename);
    let thumb_present = parent_catalog
        .load_one(&folder_key)
        .ok()
        .flatten()
        .map(|e| e.mtime == mtime && e.file_size == file_size)
        .unwrap_or(false);
    if meta_present && thumb_present {
        return;
    }

    // render_page (page 0、Normal 優先度) — password=None で試行。
    // **review #10 対応**: 失敗時に password 起因かを判定して negative cache
    // (page_count=0, password_required=true) を書き、scroll で同じ neighbor が
    // 再 enqueue され続けるのを止める。
    // **review #11/#13 対応**: cancel をプール経由で render_page にも渡す。
    // フォルダ移動で bump_epoch されたら、走行中の PDFium 描画も Interrupted で
    // 抜けて Normal 枠を即座に解放する。
    // neighbor prefetch は background なので Unscoped (UI nav の bump で巻き込まれない)
    // + AbortOnCancel (background は cancel=フォルダ移動意図、harvest 不要)
    let password = pdf_credential.resolve();
    let render = render_cover_pdf(
        path,
        epub_read.as_ref(),
        0,
        thumb_px,
        password.as_deref(),
        Some(cancel),
        crate::pdf_loader::JobPriority::Normal,
        crate::pdf_loader::PdfRenderValidity::Unscoped,
        crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
    );
    let res = match render {
        Ok(r) => r,
        Err(e) => {
            let msg = format!("{e}");
            if is_password_required_error(&msg) && !meta_present {
                if let Err(e2) = parent_catalog.set_pdf_meta(filename, mtime, file_size, 0, true) {
                    crate::logger::log(format!(
                        "pdf-neighbor-prefetch: negative cache write failed for {filename}: {e2}"
                    ));
                }
            } else {
                crate::logger::log(format!(
                    "pdf-neighbor-prefetch: render failed for {filename}: {msg}"
                ));
            }
            return;
        }
    };

    if !meta_present || pdf_credential.is_saved() {
        if let Err(e) = parent_catalog.set_pdf_meta(
            filename,
            mtime,
            file_size,
            res.page_count,
            pdf_credential.is_saved(),
        ) {
            crate::logger::log(format!(
                "pdf-neighbor-prefetch: set_pdf_meta failed for {filename}: {e}"
            ));
        }
    }
    if !thumb_present {
        if let Some(bytes) = encode_and_save_with_geometry(
            &res.image,
            None,
            res.page_size_points.catalog_layout_dims(),
            &folder_key,
            parent_catalog,
            mtime,
            file_size,
            thumb_px,
            thumb_quality,
            &CoverIdentity::Page(crate::edit_source::page_key_for_pdf(path, 0)),
        ) {
            crate::logger::log(format!(
                "pdf-neighbor-prefetch: thumb saved for {filename} ({bytes} bytes)"
            ));
        }
    }
}

// ── enqueue API ──

/// WebP cache hit 経由の catch-up enqueue。`process_load_request` の cache hit 分岐から呼ばれる。
fn save_rendered_pdf_meta(
    catalog: &crate::catalog::CatalogDb,
    filename: &str,
    mtime: i64,
    file_size: i64,
    page_count: u32,
    password: Option<&str>,
) -> rusqlite::Result<()> {
    if password.is_none() {
        catalog.set_pdf_meta_safe(filename, mtime, file_size, page_count)
    } else {
        catalog.set_pdf_meta_thumb(filename, mtime, file_size, page_count)
    }
}

fn maybe_spawn_pdf_meta_catchup(
    req: &LoadRequest,
    catalog: Option<&Arc<crate::catalog::CatalogDb>>,
) {
    let Some(key) = req.cache_key_override.as_deref() else {
        return;
    };
    if !key.starts_with(CACHE_KEY_PDF) {
        return;
    }
    if req.pdf_page.is_none() {
        return;
    }
    let Some(cat_arc) = catalog else {
        return;
    };
    let Some(filename) = req.path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    // pdf_meta が既に populate 済みなら enqueue 不要
    if cat_arc
        .get_pdf_meta(filename, req.mtime, req.file_size)
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }

    #[cfg(test)]
    if PDF_META_CATCHUP_CAPTURE.with(|capture| {
        let mut capture = capture.borrow_mut();
        if let Some(jobs) = capture.as_mut() {
            jobs.push((req.path.clone(), Arc::clone(cat_arc)));
            true
        } else {
            false
        }
    }) {
        return;
    }

    let queue = catchup_queue();
    let mut state = queue.state.lock().unwrap();
    // dedup: 同 path が既に queue or 処理中なら skip
    if state.pending.contains(&req.path) {
        return;
    }
    // capacity guard: low queue 上限を超えていたら drop (= best-effort)
    if state.low.len() >= MAX_CATCHUP_PENDING {
        return;
    }
    state.pending.insert(req.path.clone());
    let cancel = Arc::clone(&state.current_cancel);
    state.low.push_back(CatchupJob {
        path: req.path.clone(),
        kind: CatchupJobKind::MetaOnly {
            catalog: Arc::clone(cat_arc),
        },
        cancel,
    });
    drop(state);
    queue.cv.notify_one();
}

#[cfg(test)]
type CapturedPdfMetaCatchups = Vec<(std::path::PathBuf, Arc<crate::catalog::CatalogDb>)>;

#[cfg(test)]
thread_local! {
    // Capture the normal enqueue boundary without starting a PDF worker process.
    static PDF_META_CATCHUP_CAPTURE: std::cell::RefCell<Option<CapturedPdfMetaCatchups>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn with_test_pdf_meta_catchup_capture<T>(run: impl FnOnce() -> T) -> (T, CapturedPdfMetaCatchups) {
    struct Reset(Option<CapturedPdfMetaCatchups>);
    impl Drop for Reset {
        fn drop(&mut self) {
            PDF_META_CATCHUP_CAPTURE.with(|capture| *capture.borrow_mut() = self.0.take());
        }
    }
    let _reset = Reset(PDF_META_CATCHUP_CAPTURE.with(|capture| capture.replace(Some(Vec::new()))));
    let result = run();
    let jobs = PDF_META_CATCHUP_CAPTURE.with(|capture| capture.borrow_mut().take().unwrap());
    (result, jobs)
}

/// 隣接 PDF prefetch enqueue。`load_pdf_as_folder` の最後で呼ばれる。
///
/// 重要: 呼び出し側 (UI スレッド) は **既に warm な catalog (= LRU hit) のみ** をここに
/// 渡すこと。cold catalog の `CatalogDb::open` を UI スレッドで走らせると Enter の体感が
/// 削れる (Codex P3 round 2)。`App::spawn_neighbor_pdf_prefetch_tasks` が `catalog_cache`
/// を `get` で見て hit したものだけ enqueue する。
///
/// **upgrade 動作 (Codex P2 round 3 対応)**: 同 path が既に low (= MetaOnly) に
/// **queue 中** (= 未処理) で居る場合、それを取り除いて high (= NeighborPrefetch) に
/// 積み直す。MetaOnly では page 0 render + WebP 温め + OS cache 温めが行われないので、
/// 用が大きいほうに昇格させる。すでに worker が処理中の path は low queue に居ない
/// ので upgrade できず skip するが、その場合 enumerate は完了済みなので Enter は
/// instant になる (= 失うのは render の事前温めだけ、許容範囲)。
pub fn spawn_pdf_neighbor_prefetch(
    pdf_path: std::path::PathBuf,
    parent_catalog: Arc<crate::catalog::CatalogDb>,
    thumb_px: u32,
    thumb_quality: u8,
    pdf_credential: crate::pdf_passwords::PdfCredential,
) {
    let queue = catchup_queue();
    let mut state = queue.state.lock().unwrap();
    if state.pending.contains(&pdf_path) {
        // 既に queue にあるか、worker が処理中。
        // queue 中の MetaOnly なら NeighborPrefetch に昇格させる (upgrade)。
        // (high 側に同 path がある場合は何もしない、すでに NeighborPrefetch なので)
        //
        // **重要 (Codex P2 round 4 対応)**: 「low から remove する前に high の空きを
        // 確認する」順序にすること。逆順だと high 満杯時に既存の MetaOnly を破棄
        // するだけで終わってしまい、low と high が互いに影響しないという設計
        // メモの不変条件が崩れる (= catch-up を取りこぼす)。
        if state.high.len() < MAX_NEIGHBOR_PENDING {
            if let Some(pos) = state.low.iter().position(|j| j.path == pdf_path) {
                // queued MetaOnly + high に空きあり: 安全に upgrade できる
                state.low.remove(pos);
                let cancel = Arc::clone(&state.current_cancel);
                state.high.push_back(CatchupJob {
                    path: pdf_path,
                    kind: CatchupJobKind::NeighborPrefetch {
                        catalog: parent_catalog,
                        thumb_px,
                        thumb_quality,
                        pdf_credential,
                    },
                    cancel,
                });
                // pending は path がそのまま存在し続けるので insert/remove なし
                drop(state);
                queue.cv.notify_one();
                return;
            }
            // low にも居ない (= worker が処理中 or 既に high): upgrade 不可、skip
        }
        // それ以外 (high 満杯、または low に居ない既存 pending):
        //   - high 満杯時: 既存 MetaOnly はそのまま実行させる (catch-up は取りこぼさない)
        //   - 処理中 / high 既存: 既存 job がカバーする
        return;
    }
    if state.high.len() >= MAX_NEIGHBOR_PENDING {
        return;
    }
    state.pending.insert(pdf_path.clone());
    let cancel = Arc::clone(&state.current_cancel);
    state.high.push_back(CatchupJob {
        path: pdf_path,
        kind: CatchupJobKind::NeighborPrefetch {
            catalog: parent_catalog,
            thumb_px,
            thumb_quality,
            pdf_credential,
        },
        cancel,
    });
    drop(state);
    queue.cv.notify_one();
}

/// フォルダ代表の解決結果。
///
/// 再帰先の pin が PDF / ZIP 等を指す場合、その子フォルダの表示用に既に生成済みの
/// WebP だけを採用できる。元コンテナへ戻って生成してはいけないため、通常の画像パスと
/// 完成済み cache を型で分ける。
enum FolderThumbResolution {
    Image(
        std::path::PathBuf,
        Option<crate::folder_thumb_pins::CoverCrop>,
        FolderImageOrigin,
    ),
    CachedPinned(CachedPinnedFolderThumb),
    Video(std::path::PathBuf),
}

/// A directory listing belongs to the directory that actually selected this
/// image, never to a parent that reached it recursively or through a pin.
enum FolderImageDirectory {
    Single(std::path::PathBuf),
    Grid(crate::catalog::CompositeSourceDirectory),
}

impl FolderImageDirectory {
    fn path(&self) -> &Path {
        match self {
            Self::Single(path) => path,
            Self::Grid(observed) => &observed.path,
        }
    }
}

enum FolderImageOrigin {
    Direct {
        directory: FolderImageDirectory,
        pages: Arc<[std::path::PathBuf]>,
        leading: Vec<std::path::PathBuf>,
    },
    Pinned,
}

struct CachedPinnedFolderThumb {
    auto_material: crate::cover_auto_material::AutoMaterial,
    cover: CoverIdentity,
    image: egui::ColorImage,
    webp_data: Vec<u8>,
    source_dims: Option<(u32, u32)>,
    layout_dims: Option<(u32, u32)>,
    source_path: std::path::PathBuf,
    source_mtime: i64,
    source_file_size: i64,
    cache_key: String,
    selected_pin: Option<SelectedChildPin>,
    automatic_fallback: bool,
    row_container: std::path::PathBuf,
}

/// The original selection remains authoritative even when the catalog winner is
/// the leaf PDF/archive rather than the folder that owns its fixed cover.
#[derive(Clone, Debug)]
pub(crate) struct SelectedChildPin {
    pub(crate) container: std::path::PathBuf,
    pub(crate) target: crate::folder_thumb_pins::ResolvedPinTarget,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedChildSelection {
    /// Original child tile, before an automatic row's proof is flattened to
    /// its leaf source. Its own selection preserves further child pins.
    pub(crate) container: std::path::PathBuf,
    #[cfg(test)]
    pub(crate) source_path: std::path::PathBuf,
    pub(crate) pin: Option<SelectedChildPin>,
}

#[cfg(test)]
struct SelectionStampHook {
    queries: std::sync::atomic::AtomicUsize,
    cancel_after: usize,
    token: Arc<AtomicBool>,
}

#[cfg(test)]
fn selection_stamp_hooks()
-> &'static std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Arc<SelectionStampHook>>>
{
    static HOOKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Arc<SelectionStampHook>>>,
    > = std::sync::OnceLock::new();
    HOOKS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

struct FolderResolveContext<'a> {
    cache_dir: &'a Path,
    policy: &'a crate::file_type_visibility::FileTypeVisibility,
    cover_auto_crop_scope: &'a crate::cover_auto_crop::CoverAutoCropScope,
    // Direct image sampling belongs to the requesting tile, even after a folder pin.
    direct_image_auto_crop: Option<crate::cover_auto_crop::AutoCropIdentity>,
    folder_grid: bool,
    pin_db: Option<&'a crate::folder_thumb_pins::FolderThumbPinDb>,
    cancel: Option<&'a Arc<AtomicBool>>,
    catalogs: std::collections::HashMap<std::path::PathBuf, Option<crate::catalog::CatalogDb>>,
    dependencies: Vec<crate::catalog::CatalogProofDependency>,
    pin_store: Option<crate::catalog::CatalogProofState>,
}

impl FolderResolveContext<'_> {
    fn cancelled(&self) -> bool {
        self.cancel
            .is_some_and(|token| token.load(Ordering::Relaxed))
    }

    fn pin_lookup(
        &mut self,
        pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
        path: &Path,
    ) -> Option<crate::folder_thumb_pins::FolderPin> {
        use crate::catalog::CatalogProofState;
        let Some(pin_db) = pin_db else {
            self.pin_store = Some(CatalogProofState::Unverifiable);
            return None;
        };
        match pin_db.lookup_for_selection(path) {
            Ok((source, revision)) => {
                let state = CatalogProofState::Present(revision);
                match self.pin_store.as_ref() {
                    None => self.pin_store = Some(state),
                    Some(previous) if *previous != state => {
                        self.pin_store = Some(CatalogProofState::Unverifiable)
                    }
                    _ => {}
                }
                source
            }
            Err(error) => {
                crate::logger::log(format!(
                    "folder selection pin lookup failed: {}: {error}",
                    path.display()
                ));
                self.pin_store = Some(CatalogProofState::Unverifiable);
                None
            }
        }
    }

    fn record_dependency(&mut self, directory: &Path, state: crate::catalog::CatalogProofState) {
        if let Some(previous) = self
            .dependencies
            .iter_mut()
            .find(|dependency| dependency.directory == directory)
        {
            if previous.state != state {
                previous.state = crate::catalog::CatalogProofState::Unverifiable;
            }
            return;
        }
        self.dependencies
            .push(crate::catalog::CatalogProofDependency {
                directory: directory.to_path_buf(),
                state,
            });
    }

    fn ensure_catalog(&mut self, directory: &Path) {
        if self.catalogs.contains_key(directory) {
            return;
        }
        use crate::catalog::{CatalogDb, CatalogProofState};
        let opened = CatalogDb::open_for_folder_selection(self.cache_dir, directory);
        let catalog = match opened {
            Ok(Some(catalog)) => Some(catalog),
            Ok(None) => {
                self.record_dependency(directory, CatalogProofState::Absent);
                None
            }
            Err(error) => {
                crate::logger::log(format!(
                    "folder selection catalog open failed: {}: {error}",
                    directory.display()
                ));
                self.record_dependency(directory, CatalogProofState::Unverifiable);
                None
            }
        };
        self.catalogs.insert(directory.to_path_buf(), catalog);
    }

    fn cached_candidate(
        &mut self,
        directory: &Path,
        key: &str,
        source_path: &Path,
        expected_mtime: i64,
        expected_size: i64,
    ) -> Option<CachedPinnedFolderThumb> {
        let row_container = source_path.to_owned();
        self.ensure_catalog(directory);
        if self.cancelled() {
            return None;
        }
        let snapshot = self
            .catalogs
            .get(directory)?
            .as_ref()?
            .load_stamp_snapshot(key);
        #[cfg(test)]
        if let Some(hook) = selection_stamp_hooks()
            .lock()
            .unwrap()
            .get(directory)
            .cloned()
        {
            let queries = hook.queries.fetch_add(1, Ordering::Relaxed) + 1;
            if queries == hook.cancel_after {
                hook.token.store(true, Ordering::Relaxed);
            }
        }
        let (mut state, mut stamp) = match snapshot {
            Ok(snapshot) => snapshot,
            Err(error) => {
                crate::logger::log(format!(
                    "folder selection stamp lookup failed: {}: {error}",
                    directory.display()
                ));
                self.record_dependency(directory, crate::catalog::CatalogProofState::Unverifiable);
                return None;
            }
        };
        let mut legacy_key = None;
        if stamp.is_none()
            && let Some(old_keys) = legacy_auto_child_keys(key)
        {
            for old_key in old_keys {
                self.record_dependency(directory, state.clone());
                match self
                    .catalogs
                    .get(directory)?
                    .as_ref()?
                    .load_stamp_snapshot(&old_key)
                {
                    Ok((old_state, old_stamp)) => {
                        state = old_state;
                        stamp = old_stamp;
                        legacy_key = Some(old_key);
                        if stamp == Some((expected_mtime, expected_size)) {
                            break;
                        }
                    }
                    Err(error) => {
                        crate::logger::log(format!("K2 v1 compatibility lookup failed: {error}"));
                        return None;
                    }
                }
            }
        }
        self.record_dependency(directory, state);
        if self.cancelled() || stamp != Some((expected_mtime, expected_size)) {
            return None;
        }
        let entry = self
            .catalogs
            .get(directory)?
            .as_ref()?
            .load_one(legacy_key.as_deref().unwrap_or(key))
            .ok()??;
        if (entry.mtime, entry.file_size) != (expected_mtime, expected_size) {
            return None;
        }
        if entry.folder_provenance == Some(crate::catalog::FolderThumbProvenance::AutoSelected) {
            let automatic = LoadRequest {
                cache_key_override: Some(key.to_owned()),
                folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
                file_type_visibility: self.policy.clone(),
                pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Unscoped,
                ..Default::default()
            };
            if !folder_cached_row_usable_in_cache_dir_with_pins(
                &automatic,
                &entry,
                self.cache_dir,
                self.pin_db,
            ) {
                return None;
            }
        }
        let (source_path, source_mtime, source_file_size) = if let Some(proof) =
            entry.selection_proof.as_ref()
            && entry.folder_provenance == Some(crate::catalog::FolderThumbProvenance::AutoSelected)
        {
            // A parent proof must inherit the automatic fallback's true winning source and
            // dependencies, rather than monitoring only the excluded pin's archive stamp.
            for dependency in &proof.directories {
                self.record_dependency(&dependency.directory, dependency.state.clone());
            }
            if let crate::catalog::PinStoreProof::Observed(state) = &proof.pin_store {
                match self.pin_store.as_ref() {
                    None => self.pin_store = Some(state.clone()),
                    Some(previous) if previous != state => {
                        self.pin_store = Some(crate::catalog::CatalogProofState::Unverifiable)
                    }
                    _ => {}
                }
            }
            (
                proof.winner.path.clone(),
                proof.winner.mtime,
                proof.winner.file_size,
            )
        } else {
            (source_path.to_path_buf(), expected_mtime, expected_size)
        };
        let image = crate::catalog::decode_thumb_to_color_image(&entry.jpeg_data)?;
        Some(CachedPinnedFolderThumb {
            auto_material: if legacy_key.is_some() {
                crate::cover_auto_material::AutoMaterial::LegacyV1
            } else {
                entry.auto_material
            },
            cover: entry.cover,
            image,
            webp_data: entry.jpeg_data,
            source_dims: entry.source_dims,
            layout_dims: entry.layout_dims,
            source_path,
            source_mtime,
            source_file_size,
            cache_key: key.to_owned(),
            selected_pin: None,
            automatic_fallback: entry.folder_provenance
                == Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            row_container,
        })
    }
}

fn folder_cached_row_usable(
    req: &LoadRequest,
    entry: &crate::catalog::CacheEntry,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
) -> bool {
    folder_cached_row_usable_in_cache_dir_with_pins(
        req,
        entry,
        &crate::catalog::default_cache_dir(),
        pin_db,
    )
}

#[cfg(test)]
fn folder_cached_row_usable_in_cache_dir(
    req: &LoadRequest,
    entry: &crate::catalog::CacheEntry,
    cache_dir: &Path,
) -> bool {
    folder_cached_row_usable_in_cache_dir_with_pins(req, entry, cache_dir, None)
}

fn folder_cached_row_usable_in_cache_dir_with_pins(
    req: &LoadRequest,
    entry: &crate::catalog::CacheEntry,
    cache_dir: &Path,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
) -> bool {
    use crate::catalog::{CatalogDb, CatalogProofState, FolderThumbProvenance};
    match req.folder_thumb_provenance {
        None => true,
        Some(FolderThumbProvenance::Seeded) => {
            if entry.folder_provenance == Some(FolderThumbProvenance::AutoSelected)
                && !req.file_type_visibility.is_all_visible()
                && req.cache_key_override.as_deref().is_some_and(|key| {
                    key.contains(CACHE_KEY_PIN_SUFFIX)
                        && key
                            == representative_cache_key_for_policy_with_auto(
                                key,
                                &req.file_type_visibility,
                                req.auto_cover_crop,
                            )
                })
            {
                // A policy-excluded archive pin can be served by an automatic folder result
                // under the same pinned writer key. Validate its complete automatic proof.
                let mut automatic = req.clone();
                automatic.folder_thumb_provenance = Some(FolderThumbProvenance::AutoSelected);
                return folder_cached_row_usable_in_cache_dir_with_pins(
                    &automatic, entry, cache_dir, pin_db,
                );
            }
            // Released leaf-pin and video-frame rows have no provenance field.
            entry.folder_provenance != Some(FolderThumbProvenance::AutoSelected)
        }
        Some(FolderThumbProvenance::AutoSelected) => {
            let started = std::time::Instant::now();
            let proof = entry.selection_proof.as_ref();
            let (grid_valid, slots_ms, rotation_ms) = if req.folder_grid {
                proof.map_or((false, 0.0, 0.0), |proof| {
                    folder_grid::cached_grid_current(req, proof)
                })
            } else {
                (true, 0.0, 0.0)
            };
            let valid = entry.folder_provenance == Some(FolderThumbProvenance::AutoSelected)
                && grid_valid
                && proof.is_some_and(|proof| {
                    // A child's pinned video frame carries its row key and may represent
                    // any ordinary parent; only an automatic book cover has none.
                    let video_winner = proof.winner.archive_row_key.is_none()
                        && crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS
                            .contains(&ext_lower(&proof.winner.path).as_str());
                    if video_winner
                        && !crate::books::is_direct_book_folder(
                            &folder_grid::effective_books_root(req),
                            &req.path,
                        )
                    {
                        return false;
                    }
                    let pins_valid = match &proof.pin_store {
                        crate::catalog::PinStoreProof::NotConsulted => true,
                        crate::catalog::PinStoreProof::Observed(CatalogProofState::Present(
                            expected,
                        )) => pin_db
                            .and_then(|db| db.selection_revision().ok())
                            .is_some_and(|current| current == *expected),
                        crate::catalog::PinStoreProof::Observed(
                            CatalogProofState::Absent | CatalogProofState::Unverifiable,
                        ) => false,
                    };
                    let dependencies_valid = proof.directories.iter().all(|dependency| {
                        if dependency.state == CatalogProofState::Unverifiable {
                            return false;
                        }
                        let current = match CatalogDb::open_for_folder_selection(
                            cache_dir,
                            &dependency.directory,
                        ) {
                            Ok(Some(db)) => db.revision_state(),
                            Ok(None) => CatalogProofState::Absent,
                            Err(_) => CatalogProofState::Unverifiable,
                        };
                        current == dependency.state
                    });
                    let winner_valid = if is_epub_path(&proof.winner.path) {
                        pdf_derived_stamp(&proof.winner.path).is_some_and(|(mtime, size, _)| {
                            mtime == proof.winner.mtime && size == proof.winner.file_size
                        })
                    } else {
                        std::fs::metadata(&proof.winner.path).is_ok_and(|metadata| {
                            crate::ui_helpers::mtime_secs(&metadata) == proof.winner.mtime
                                && (if metadata.is_dir() {
                                    0
                                } else {
                                    metadata.len() as i64
                                }) == proof.winner.file_size
                        })
                    };
                    pins_valid && dependencies_valid && winner_valid
                });
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "thumb",
                    "folder_proof_validate",
                    req.cache_key_override.as_deref(),
                    req.input_seq,
                    &[
                        (
                            "composite",
                            serde_json::json!(
                                proof
                                    .and_then(|p| p.grid.as_ref())
                                    .is_some_and(|g| g.composite.is_some())
                            ),
                        ),
                        ("slots_ms", serde_json::json!(slots_ms)),
                        ("rotation_ms", serde_json::json!(rotation_ms)),
                        (
                            "length",
                            serde_json::Value::from(proof.map_or(0, |p| {
                                p.directories.len()
                                    + usize::from(matches!(
                                        &p.pin_store,
                                        crate::catalog::PinStoreProof::Observed(_)
                                    ))
                            })),
                        ),
                        (
                            "ms",
                            serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                        ("valid", serde_json::Value::from(valid)),
                        (
                            "outcome",
                            serde_json::Value::from(if valid { "hit" } else { "reselect" }),
                        ),
                    ],
                );
            }
            valid
        }
    }
}

/// `child_folder` が直上の一覧で表示されたときの pin WebP を完全一致キーで読む。
///
/// この経路は cache-only。DB ファイルや行が無い、metadata が古い、WebP が壊れている
/// 場合はいずれも `None` とし、呼び出し元が従来の自動選定へ戻る。PDF render / ZIP scan
/// など元ソースの生成処理は一切呼ばない。
fn load_cached_pinned_folder_thumb(
    context: &mut FolderResolveContext<'_>,
    parent_folder: &Path,
    child_folder: &Path,
    sort: crate::settings::SortOrder,
    configured_depth: u32,
    resolved: &crate::folder_thumb_pins::ResolvedPinTarget,
) -> Option<CachedPinnedFolderThumb> {
    let use_full_path = crate::path_key::is_drive_or_share_root(parent_folder);
    let base_key = folder_thumb_cache_key_for_path(
        child_folder,
        use_full_path,
        sort,
        configured_depth,
        crate::catalog::FolderThumbProvenance::Seeded,
    )?;
    let (mtime, size, generation) =
        if resolved.pdf_page.is_some() && is_epub_path(&resolved.abs_path) {
            let (mtime, size, _) = pdf_derived_stamp(&resolved.abs_path)?;
            (mtime, size, Some((mtime, size)))
        } else {
            (resolved.mtime, resolved.file_size, None)
        };
    let cache_key = with_pin_generation(
        resolved.pinned_cache_key(&base_key, crate::folder_thumb_pins::PinKeyMode::Exact, None),
        generation,
    );
    let cache_key = representative_cache_key_for_policy(&cache_key, context.policy);
    let mut cached =
        context.cached_candidate(parent_folder, &cache_key, &resolved.abs_path, mtime, size)?;
    cached.row_container = child_folder.to_path_buf();
    if !cached.automatic_fallback {
        cached.selected_pin = Some(SelectedChildPin {
            container: child_folder.to_path_buf(),
            target: resolved.clone(),
        });
    }
    Some(cached)
}

/// フォルダ内をスキャンして代表画像、または再利用可能な pin WebP を返す。
/// 各階層で direct image を指定ソート順で優先し、その後に子フォルダと
/// 既存 catalog WebP を持つ ZIP/PDF を同じソート列で調べる。
/// サブフォルダ再帰は最大 `remaining_depth` 階層。
///
/// `pin_db` が `Some` のとき、サブフォルダ再帰の各段で「そのサブフォルダ自身に
/// folder_thumb_pin が設定されていないか」を確認する。設定されていれば cascade
/// 解決して leaf 画像があればそれを採用する (= 親 grid に対して**自分の pin を
/// 連鎖的に伝える**動作)。`None` のときは従来の純粋 auto-pick になる。
#[cfg(test)]
fn resolve_folder_thumb_image(
    folder: &Path,
    sort: crate::settings::SortOrder,
    remaining_depth: u32,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
) -> Option<FolderThumbResolution> {
    resolve_folder_thumb_image_with_cache_dir(
        folder,
        sort,
        remaining_depth,
        pin_db,
        &crate::catalog::default_cache_dir(),
    )
}

#[cfg(test)]
pub(crate) fn parent_cached_selection_for_test(folder: &Path, cache_dir: &Path) -> Option<String> {
    match resolve_folder_thumb_image_with_cache_dir(
        folder,
        crate::settings::SortOrder::Numeric,
        3,
        None,
        cache_dir,
    ) {
        Some(FolderThumbResolution::CachedPinned(cached)) => Some(cached.cache_key),
        _ => None,
    }
}

#[cfg(test)]
fn resolve_folder_thumb_image_with_cache_dir(
    folder: &Path,
    sort: crate::settings::SortOrder,
    remaining_depth: u32,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    cache_dir: &Path,
) -> Option<FolderThumbResolution> {
    select_folder_thumb_image_with_cache_dir(folder, sort, remaining_depth, pin_db, cache_dir, None)
        .0
}

#[cfg(test)]
fn select_folder_thumb_image_with_cache_dir(
    folder: &Path,
    sort: crate::settings::SortOrder,
    remaining_depth: u32,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    cache_dir: &Path,
    cancel: Option<&Arc<AtomicBool>>,
) -> (
    Option<FolderThumbResolution>,
    Option<crate::catalog::FolderSelectionProof>,
) {
    select_folder_thumb_image_with_policy(
        folder,
        sort,
        remaining_depth,
        pin_db,
        cache_dir,
        cancel,
        &crate::file_type_visibility::FileTypeVisibility::default(),
    )
}

fn select_folder_thumb_image_with_policy(
    folder: &Path,
    sort: crate::settings::SortOrder,
    remaining_depth: u32,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    cache_dir: &Path,
    cancel: Option<&Arc<AtomicBool>>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> (
    Option<FolderThumbResolution>,
    Option<crate::catalog::FolderSelectionProof>,
) {
    select_folder_thumb_image_with_policy_and_scope(
        folder,
        sort,
        remaining_depth,
        pin_db,
        cache_dir,
        cancel,
        policy,
        &crate::cover_auto_crop::CoverAutoCropScope::default(),
        None,
        false,
        None,
    )
}

#[cfg(test)]
fn select_folder_thumb_image_with_policy_and_auto(
    folder: &Path,
    sort: crate::settings::SortOrder,
    remaining_depth: u32,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    cache_dir: &Path,
    cancel: Option<&Arc<AtomicBool>>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    auto_cover_crop: Option<crate::cover_auto_crop::AutoCropIdentity>,
) -> (
    Option<FolderThumbResolution>,
    Option<crate::catalog::FolderSelectionProof>,
) {
    select_folder_thumb_image_with_policy_and_scope(
        folder,
        sort,
        remaining_depth,
        pin_db,
        cache_dir,
        cancel,
        policy,
        &crate::cover_auto_crop::CoverAutoCropScope::for_identity(auto_cover_crop),
        auto_cover_crop,
        false,
        None,
    )
}

fn select_folder_thumb_image_with_policy_and_scope(
    folder: &Path,
    sort: crate::settings::SortOrder,
    remaining_depth: u32,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    cache_dir: &Path,
    cancel: Option<&Arc<AtomicBool>>,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    cover_auto_crop_scope: &crate::cover_auto_crop::CoverAutoCropScope,
    direct_image_auto_crop: Option<crate::cover_auto_crop::AutoCropIdentity>,
    folder_grid: bool,
    books_root: Option<&Path>,
) -> (
    Option<FolderThumbResolution>,
    Option<crate::catalog::FolderSelectionProof>,
) {
    let mut context = FolderResolveContext {
        cache_dir,
        policy,
        cover_auto_crop_scope,
        direct_image_auto_crop,
        folder_grid,
        pin_db,
        cancel,
        catalogs: std::collections::HashMap::new(),
        dependencies: Vec::new(),
        pin_store: None,
    };
    let mut result = resolve_folder_thumb_image_inner(
        folder,
        sort,
        remaining_depth,
        remaining_depth,
        pin_db,
        &mut context,
    );
    if result.is_none() && !context.cancelled() {
        let default_root;
        let root = match books_root {
            Some(root) => root,
            None => {
                default_root = crate::books::default_books_root();
                &default_root
            }
        };
        if crate::books::is_direct_book_folder(root, folder) {
            match crate::books::enumerate_book_page_paths_numeric(folder) {
                Ok(pages) => {
                    if context.cancelled() {
                        return (None, None);
                    }
                    // Hidden images still prevent selecting a video-only cover.
                    let has_image = pages
                        .iter()
                        .any(|path| crate::folder_tree::is_recognized_image_ext(&ext_lower(path)));
                    if !has_image {
                        result = pages
                            .into_iter()
                            .find(|path| {
                                policy.allows_physical_file(path)
                                    && matches!(
                                        crate::file_type_visibility::category_for_extension(
                                            &ext_lower(path)
                                        ),
                                        Some(crate::file_type_visibility::FileTypeCategory::Video)
                                    )
                            })
                            .map(FolderThumbResolution::Video);
                    }
                }
                Err(error) => {
                    crate::logger::log(format!("video-only book cover enumeration failed: {error}"))
                }
            }
        }
    }
    // pin 経路の切り分け用診断ログ (= 最上位 entry 点のみ。再帰ステップ内側は出さない)
    let result_label = match result.as_ref() {
        Some(FolderThumbResolution::Image(path, _, _))
        | Some(FolderThumbResolution::Video(path)) => path.display().to_string(),
        Some(FolderThumbResolution::CachedPinned(cached)) => {
            format!("<cached-pin:{}>", cached.cache_key)
        }
        None => "<none>".to_string(),
    };
    crate::logger::log(format!(
        "  resolve_folder_thumb_image: folder={} sort={:?} depth={} pin_aware={} -> {}",
        folder.display(),
        sort,
        remaining_depth,
        pin_db.is_some(),
        result_label,
    ));
    let proof = result.as_ref().and_then(|resolution| {
        let (path, archive_row_key, epub_stamp) = match resolution {
            FolderThumbResolution::Image(path, _, _) | FolderThumbResolution::Video(path) => {
                (path.as_path(), None, None)
            }
            FolderThumbResolution::CachedPinned(cached) => (
                cached.source_path.as_path(),
                Some(cached.cache_key.clone()),
                is_epub_path(&cached.source_path)
                    .then_some((cached.source_mtime, cached.source_file_size)),
            ),
        };
        let stamp = if let Some(stamp) = epub_stamp {
            stamp
        } else {
            let metadata = std::fs::metadata(path).ok()?;
            (
                crate::ui_helpers::mtime_secs(&metadata),
                if metadata.is_dir() {
                    0
                } else {
                    metadata.len() as i64
                },
            )
        };
        Some(crate::catalog::FolderSelectionProof {
            grid: None,
            directories: context.dependencies,
            pin_store: context.pin_store.map_or(
                crate::catalog::PinStoreProof::NotConsulted,
                crate::catalog::PinStoreProof::Observed,
            ),
            winner: crate::catalog::FolderSelectionWinner {
                path: path.to_path_buf(),
                mtime: stamp.0,
                file_size: stamp.1,
                archive_row_key,
            },
        })
    });
    (result, proof)
}

/// Write-side invalidation needs only the direct representative identity. Depth
/// zero shares the normal sort/visibility selection while never reaching a K2
/// cached child (and therefore never decoding its raster or generating a child).
pub(crate) fn direct_folder_representative_key(
    folder: &Path,
    sort: crate::settings::SortOrder,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) -> Option<String> {
    let (selected, _) =
        select_folder_thumb_image_with_policy(folder, sort, 0, None, folder, None, policy);
    match selected {
        Some(FolderThumbResolution::Image(
            path,
            None,
            FolderImageOrigin::Direct { directory, .. },
        )) if crate::path_key::eq_keep_drive(directory.path(), folder) => {
            Some(crate::adjustment_db::normalize_path(&path))
        }
        _ => None,
    }
}

struct FolderCandidate {
    path: std::path::PathBuf,
    sort_mtime: i64,
    is_dir: bool,
    pin: Option<crate::folder_thumb_pins::ResolvedPinTarget>,
    has_active_pin: bool,
    cache_key: Option<String>,
    expected_stamp: Option<(i64, i64)>,
}

fn archive_tile_key(path: &Path, parent: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let prefix = if crate::folder_tree::is_zip_extension(&ext) {
        CACHE_KEY_ZIP
    } else if crate::folder_tree::is_paged_document_path(path) {
        CACHE_KEY_PDF
    } else {
        return None;
    };
    let identity = if crate::path_key::is_drive_or_share_root(parent) {
        path.to_string_lossy().into_owned()
    } else {
        path.file_name()?.to_str()?.to_owned()
    };
    Some(format!("{prefix}{identity}"))
}

fn resolve_folder_thumb_image_inner(
    folder: &Path,
    sort: crate::settings::SortOrder,
    remaining_depth: u32,
    configured_depth: u32,
    pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    context: &mut FolderResolveContext<'_>,
) -> Option<FolderThumbResolution> {
    if context.cancelled() {
        return None;
    }
    let sort = sort.sanitized_for_folder_thumb();
    fn mtime_for_sort(entry: &std::fs::DirEntry, sort: crate::settings::SortOrder) -> i64 {
        match sort {
            crate::settings::SortOrder::DateAsc | crate::settings::SortOrder::DateDesc => entry
                .metadata()
                .ok()
                .map_or(0, |m| crate::ui_helpers::mtime_secs(&m)),
            crate::settings::SortOrder::FileName
            | crate::settings::SortOrder::FileNameDesc
            | crate::settings::SortOrder::Numeric
            | crate::settings::SortOrder::NumericDesc
            | crate::settings::SortOrder::SizeAsc
            | crate::settings::SortOrder::SizeDesc
            | crate::settings::SortOrder::DurationAsc
            | crate::settings::SortOrder::DurationDesc
            | crate::settings::SortOrder::PageCountAsc
            | crate::settings::SortOrder::PageCountDesc
            | crate::settings::SortOrder::RatingAsc
            | crate::settings::SortOrder::RatingDesc
            | crate::settings::SortOrder::Shuffle => 0,
        }
    }

    // Bind the selected entries to the directory state from before enumeration.
    // Single keeps its released path without this Grid4-only metadata lookup.
    let directory = if context.folder_grid {
        let metadata = std::fs::metadata(folder)
            .map_err(|error| {
                crate::logger::log(format!(
                    "folder grid selection directory stamp failed {}: {error}",
                    folder.display()
                ));
            })
            .ok()?;
        FolderImageDirectory::Grid(crate::catalog::CompositeSourceDirectory {
            path: folder.to_owned(),
            mtime: crate::ui_helpers::mtime_secs(&metadata),
        })
    } else {
        FolderImageDirectory::Single(folder.to_owned())
    };
    let entries = std::fs::read_dir(folder).ok()?;
    let mut images: Vec<(std::path::PathBuf, i64)> = Vec::new();
    let mut children: Vec<FolderCandidate> = Vec::new();

    for entry in entries.flatten() {
        if context.cancelled() {
            return None;
        }
        // DirEntry::file_type/metadata use the enumeration data on Windows.
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        let kind = crate::fs_entry::classify_dir_entry(&entry, &ft);
        let sort_mtime = mtime_for_sort(&entry, sort);
        if kind.is_directory() {
            children.push(FolderCandidate {
                path,
                sort_mtime,
                is_dir: true,
                pin: None,
                has_active_pin: false,
                cache_key: None,
                expected_stamp: None,
            });
        } else if kind.is_file() {
            if !context.policy.allows_physical_file(&path) {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            if ext
                .as_deref()
                .is_some_and(crate::folder_tree::is_recognized_image_ext)
            {
                images.push((path, sort_mtime));
            } else if remaining_depth > 0
                && ext.as_deref().is_some_and(|ext| {
                    crate::folder_tree::is_zip_extension(ext)
                        || crate::folder_tree::is_paged_document_path(&path)
                })
            {
                let stamp = if is_epub_path(&path) {
                    // Resolve only when this candidate reaches the cache lookup below.
                    None
                } else {
                    entry.metadata().ok().map(|metadata| {
                        (
                            crate::ui_helpers::mtime_secs(&metadata),
                            metadata.len() as i64,
                        )
                    })
                };
                children.push(FolderCandidate {
                    path,
                    sort_mtime,
                    is_dir: false,
                    pin: None,
                    has_active_pin: false,
                    cache_key: None,
                    expected_stamp: stamp,
                });
            }
        }
    }

    if !images.is_empty() {
        let mut keyed_images: Vec<_> = images
            .into_iter()
            .map(|(path, mtime)| {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let name_key = sort.name_key(name);
                (path, mtime, name_key)
            })
            .collect();
        keyed_images
            .sort_by(|(_, a_mt, ak), (_, b_mt, bk)| sort.compare_name_keys(ak, *a_mt, bk, *b_mt));
        let mut pages: Vec<_> = if context
            .direct_image_auto_crop
            .is_some_and(|auto| auto.folders)
        {
            keyed_images
                .iter()
                .map(|(path, _, _)| path.clone())
                .collect()
        } else {
            Vec::new()
        };
        pages.sort_by_cached_key(|path| {
            crate::filename_sort::FileNameSortKey::new(
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(""),
            )
        });
        let leading = keyed_images
            .iter()
            .take(4)
            .map(|(path, _, _)| path.clone())
            .collect();
        return Some(FolderThumbResolution::Image(
            keyed_images.remove(0).0,
            None,
            FolderImageOrigin::Direct {
                directory,
                pages: pages.into(),
                leading,
            },
        ));
    }
    if remaining_depth == 0 {
        return None;
    }

    let mut keyed_children: Vec<_> = children
        .into_iter()
        .map(|candidate| {
            let name = candidate
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            let key = sort.name_key(name);
            (candidate, key)
        })
        .collect();
    keyed_children
        .sort_by(|(a, ak), (b, bk)| sort.compare_name_keys(ak, a.sort_mtime, bk, b.sort_mtime));
    let children: Vec<FolderCandidate> = keyed_children
        .into_iter()
        .map(|(candidate, _)| candidate)
        .collect();

    // Resolve and query only the candidate currently under consideration.
    // In particular, a winning first archive never queries later archive rows.
    for mut candidate in children {
        if context.cancelled() {
            return None;
        }
        let active_source = context.pin_lookup(pin_db, &candidate.path);
        candidate.has_active_pin = active_source.is_some();
        let resolved_pin = active_source.as_ref().and_then(|source| {
            crate::folder_thumb_pins::resolve_pin_target_cascaded_via(
                &candidate.path,
                source,
                |path| context.pin_lookup(pin_db, path),
                configured_depth as usize,
            )
        });
        // An excluded pin remains registered, but is not an active representative for this policy.
        if resolved_pin
            .as_ref()
            .is_some_and(|target| !resolved_pin_allowed(target, context.policy))
        {
            candidate.has_active_pin = false;
        }
        candidate.pin = resolved_pin.filter(|target| resolved_pin_allowed(target, context.policy));
        if candidate.is_dir {
            if let Some(pin) = candidate.pin.as_ref()
                && !matches!(
                    pin.kind,
                    crate::folder_thumb_pins::ResolvedKind::Image
                        | crate::folder_thumb_pins::ResolvedKind::Folder
                )
            {
                let use_full_path = crate::path_key::is_drive_or_share_root(folder);
                if let Some(base) = folder_thumb_cache_key_for_path(
                    &candidate.path,
                    use_full_path,
                    sort,
                    configured_depth,
                    crate::catalog::FolderThumbProvenance::Seeded,
                ) {
                    candidate.cache_key = Some(pin.pinned_cache_key(
                        &base,
                        crate::folder_thumb_pins::PinKeyMode::Exact,
                        None,
                    ));
                    candidate.expected_stamp = Some((pin.mtime, pin.file_size));
                }
            }
        } else if !candidate.has_active_pin || candidate.pin.is_some() {
            let Some(base) = archive_tile_key(&candidate.path, folder) else {
                continue;
            };
            candidate.cache_key = Some(match candidate.pin.as_ref() {
                Some(pin) => {
                    pin.pinned_cache_key(&base, crate::folder_thumb_pins::PinKeyMode::Exact, None)
                }
                None => base,
            });
            if let Some(pin) = candidate.pin.as_ref() {
                candidate.expected_stamp = Some((pin.mtime, pin.file_size));
            }
        }
        if !candidate.is_dir {
            let target = candidate
                .pin
                .as_ref()
                .map_or(candidate.path.as_path(), |pin| pin.abs_path.as_path());
            if is_epub_path(target) {
                let Some((mtime, size, _)) = pdf_derived_stamp(target) else {
                    continue;
                };
                candidate.expected_stamp = Some((mtime, size));
                if let Some(key) = candidate.cache_key.as_mut()
                    && key.contains(CACHE_KEY_PIN_SUFFIX)
                {
                    key.push_str(&format!("|generation:{mtime}:{size}"));
                }
            }
        }
        if let Some(key) = candidate.cache_key.as_mut() {
            let manual_crop = candidate.pin.as_ref().is_some_and(|pin| {
                let mut leaf = LoadRequest {
                    path: pin.abs_path.clone(),
                    zip_entry: pin.zip_entry.clone(),
                    ..Default::default()
                };
                pin.assign_to_load_request(
                    &mut leaf,
                    "",
                    crate::folder_thumb_pins::PinKeyMode::Exact,
                    None,
                );
                let path = leaf
                    .zip_entry
                    .as_deref()
                    .map_or(leaf.path.as_path(), Path::new);
                leaf.cover_crop.is_some()
                    || crate::raw_format::is_raw_path(path)
                    || matches!(
                        crate::file_type_visibility::category_for_extension(&ext_lower(path)),
                        Some(
                            crate::file_type_visibility::FileTypeCategory::Video
                                | crate::file_type_visibility::FileTypeCategory::Audio
                        )
                    )
            });
            // K2 reads the child's writer identity at its logical tile location,
            // even when the parent resolves to a different favorite preference.
            // Explicit folder pins retain Seeded keys for file-book leaves.
            let automatic_folder = key.starts_with("folderthumb:auto-v3:");
            *key = representative_cache_key_for_policy_with_auto(
                key,
                context.policy,
                context
                    .cover_auto_crop_scope
                    .identity_for(&candidate.path)
                    .filter(|_| (automatic_folder || !candidate.is_dir) && !manual_crop),
            );
        }
        if context.cancelled() {
            return None;
        }
        if candidate.is_dir {
            if let Some(pin) = candidate.pin.as_ref() {
                use crate::folder_thumb_pins::ResolvedKind;
                match pin.kind {
                    ResolvedKind::Image => {
                        let mut leaf = LoadRequest::default();
                        pin.assign_to_load_request(
                            &mut leaf,
                            "",
                            crate::folder_thumb_pins::PinKeyMode::Exact,
                            None,
                        );
                        return Some(FolderThumbResolution::Image(
                            pin.abs_path.clone(),
                            leaf.cover_crop,
                            FolderImageOrigin::Pinned,
                        ));
                    }
                    ResolvedKind::Folder => {
                        if let Some(result) = resolve_folder_thumb_image_inner(
                            &pin.abs_path,
                            sort,
                            remaining_depth - 1,
                            configured_depth,
                            pin_db,
                            context,
                        ) {
                            return Some(result);
                        }
                        continue;
                    }
                    _ => {
                        if let Some(cached) = load_cached_pinned_folder_thumb(
                            context,
                            folder,
                            &candidate.path,
                            sort,
                            configured_depth,
                            pin,
                        ) {
                            return Some(FolderThumbResolution::CachedPinned(cached));
                        }
                    }
                }
            }
            if let Some(result) = resolve_folder_thumb_image_inner(
                &candidate.path,
                sort,
                remaining_depth - 1,
                configured_depth,
                pin_db,
                context,
            ) {
                return Some(result);
            }
        } else if let (Some(key), Some((mtime, size))) =
            (candidate.cache_key.as_deref(), candidate.expected_stamp)
        {
            if let Some(mut cached) =
                context.cached_candidate(folder, key, &candidate.path, mtime, size)
            {
                if !cached.automatic_fallback {
                    cached.selected_pin = candidate.pin.clone().map(|target| SelectedChildPin {
                        container: candidate.path.clone(),
                        target,
                    });
                }
                return Some(FolderThumbResolution::CachedPinned(cached));
            }
        }
    }
    None
}

/// `load_one_cached` の区間。**入れ子を型で分ける**のが目的で、`render` と `orientation` は
/// `decode` の内側にある (`decode_ms` は `apply_orientation` の後で計測される)。内訳を
/// 合計へ足すと `unaccounted_ms` が過小になり、**名前の付いていない時間が消えて見える** —
/// この計装が唯一守ろうとしている信号なので、足せない形にしておく。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ThumbLoadPhases {
    /// Decode within this worker span, including PDF render and orientation.
    decode_ms: f64,
    /// Prior RAW executor wait/develop, outside this span and its thread cycles.
    /// Diagnostic detail only; never add to or subtract from the worker total.
    raw_async_decode_ms: Option<f64>,
    display_ms: f64,
    send_display_ms: f64,
    cache_encode_ms: f64,
    cache_save_ms: f64,
    cache_map_ms: f64,
    offer_raster: crate::perf::stall::Timing,
    stats: crate::perf::stall::Timing,
    normal_log: crate::perf::stall::Timing,
    perf_log: crate::perf::stall::Timing,
    /// Nested in offer_raster; mutex acquisition plus similar prefill SQL.
    prefill_db: crate::perf::stall::Timing,
    /// 以下は `decode_ms` の内訳。合計には入れない。
    render_ms: Option<f64>,
    orientation_ms: f64,
}

impl ThumbLoadPhases {
    /// 互いに重ならない区間だけの合計。
    fn disjoint_total_ms(&self) -> f64 {
        self.decode_ms
            + self.display_ms
            + self.send_display_ms
            + self.cache_encode_ms
            + self.cache_save_ms
            + self.cache_map_ms
            + self.offer_raster.ms
            + self.stats.ms
            + self.normal_log.ms
            + self.perf_log.ms
    }

    /// 名前の付いていない時間。負にはしない (計測誤差で負値を出さない)。
    fn unaccounted_ms(&self, total_ms: f64) -> f64 {
        (total_ms - self.disjoint_total_ms()).max(0.0)
    }
}

#[track_caller]
fn measured_thumbnail_log(message: String, total: &mut crate::perf::stall::Timing) {
    let at = crate::perf::stall::Span::start();
    crate::logger::log(message);
    if let Some(at) = at {
        let timing = at.finish();
        total.ms += timing.ms;
        total.cycles += timing.cycles;
    }
}

/// 1枚の画像をデコードしてサムネイルを生成し、(条件を満たせば) カタログに保存して
/// チャネルへ送信する。
/// catalog が None の場合はカタログへの保存をスキップする。
/// gen_done は処理完了時にインクリメントする進捗カウンタ。
///
/// 段階 A 以降のフロー:
/// 1. `image::open` でフルデコード
/// 2. **表示用 ColorImage を直接生成してチャネル送信** (UI を先に更新)
/// 3. 段階 C: `CacheDecision` で保存要否を判定
/// 4. 保存対象かつ catalog が指定されていれば WebP エンコード → DB 保存
///
/// 2 → 3/4 の順にすることで、UI 応答性を優先しつつキャッシュも作成する。
/// 表示は元画像から直接生成するため WebP 量子化の画質劣化が無い。
#[allow(clippy::too_many_arguments)]
fn render_cover_pdf(
    path: &Path,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
    page_num: u32,
    render_target: u32,
    pdf_password: Option<&str>,
    cancel: Option<&Arc<AtomicBool>>,
    pdf_priority: crate::pdf_loader::JobPriority,
    pdf_render_validity: crate::pdf_loader::PdfRenderValidity,
    cancel_policy: crate::pdf_loader::CancelWaitPolicy,
) -> std::io::Result<crate::pdf_loader::RenderResult> {
    #[cfg(test)]
    if let Some(result) =
        tests::auto_crop_pdf_render_fixture(path, epub_read, pdf_password, page_num, render_target)
    {
        return result;
    }
    // Intercept only the render boundary in tests, after production target selection.
    #[cfg(test)]
    if let Some(result) = tests::take_pdf_render_result(
        cancel_policy,
        &pdf_render_validity,
        tests::PdfBoundaryRequest::new(
            path,
            epub_read,
            pdf_password,
            Some((page_num, render_target)),
        ),
    ) {
        return result;
    }
    if let Some(read) = epub_read {
        crate::pdf_loader::render_page_with_read_target(
            path,
            read,
            page_num,
            render_target,
            pdf_password,
            cancel.map(Arc::clone),
            pdf_priority,
            pdf_render_validity,
            cancel_policy,
        )
    } else {
        crate::pdf_loader::render_page(
            path,
            page_num,
            render_target,
            pdf_password,
            cancel.map(Arc::clone),
            pdf_priority,
            pdf_render_validity,
            cancel_policy,
        )
    }
}
fn cover_pdf_page_sizes(
    path: &Path,
    read: Option<&crate::pdf_loader::ReadTarget>,
    password: Option<&str>,
) -> std::io::Result<Vec<(f32, f32)>> {
    #[cfg(test)]
    if let Some(result) = tests::auto_crop_pdf_sizes_fixture(path, read, password) {
        return Ok(result);
    }
    #[cfg(test)]
    if let Some(result) = tests::pdf_page_sizes_fixture(path, read, password) {
        return result;
    }
    if let Some(read) = read {
        crate::pdf_loader::get_page_sizes_with_read_target(path, read, password)
    } else {
        crate::pdf_loader::get_page_sizes(path, password)
    }
}

pub(crate) enum VerifiedSource {
    Bytes(Vec<u8>),
    Editor(crate::image_decode::OpenedFile),
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn load_one_cached(
    virtual_folder_parent: Option<&VirtualFolderParent>,
    path: &Path,
    zip_entry: Option<&str>,
    // プリロード済み ZIP エントリバイト列。Some の場合 read_entry_bytes を省略する。
    // `read_first_image_bytes` で ZIP 1 回 open に統合した場合に使用。
    preloaded_zip_bytes: Option<Vec<u8>>,
    // manifest relative page の検証済み同一ハンドルから読み出した bytes。
    // Some のとき通常ファイル path を decoder へ渡してはならない。
    verified_source_bytes: Option<VerifiedSource>,
    pdf_page: Option<u32>,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
    pdf_credential: &crate::pdf_passwords::PdfCredential,
    cache_key_override: Option<&str>,
    idx: usize,
    tx: &mpsc::Sender<ThumbMsg>,
    save_target: ThumbnailSaveTarget<'_>,
    cache_map: Option<
        &std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    >,
    mtime: i64,
    file_size: i64,
    gen_done: &Arc<AtomicUsize>,
    thumb_px: u32,
    thumb_quality: u8,
    display_px: u32,
    cache_decision: CacheDecision,
    stats: &Arc<Mutex<crate::stats::ThumbStats>>,
    cancel: Option<&Arc<AtomicBool>>,
    // 可視セルの要求は true。Susie プールへ priority=true で渡され、キュー先頭に挿入される。
    priority: bool,
    // エンキュー元の `LoadRequest::input_seq`。perf 相関用に ThumbMsg にそのまま載せる。
    // 0 は未設定 (計装無効時)。
    input_seq: u64,
    // エンキュー元の `LoadRequest::items_gen`。世代不一致検出用 (Codex P2)。
    items_gen: u64,
    // Echo the request's producer/consumer ownership through all worker branches.
    request_id: ThumbnailRequestId,
    // Enqueue 時点の immutable ticket をそのまま PDF render pool まで継承する。
    pdf_render_validity: crate::pdf_loader::PdfRenderValidity,
    // PDF render の cancel 時挙動。HarvestOnCancel なら in-flight IPC を harvest して
    // cache 保存に進む (cache savable な PDF render thumbnail のみ)。
    // 詳細は `pdf_loader::CancelWaitPolicy` doc 参照。
    cancel_policy: crate::pdf_loader::CancelWaitPolicy,
    // CachePolicy に関係なく catalog に残す。ユーザー明示ピンなど cache-only 復元が
    // 後続で必要なリクエストに限って使う。
    force_cache: bool,
    // 呼び出し元が cache read を飛ばしたかどうか。計装用で、保存判定には使わない。
    skip_cache: bool,
    // 手動固定した親代表へ伝播する、固定元ページの個別色調補正。
    // 通常ページは UI 側の `effective_params` で処理するため None。
    pinned_page_adjustment: Option<&crate::adjustment::AdjustParams>,
    folder_provenance: Option<crate::catalog::FolderThumbProvenance>,
    folder_selection_proof: Option<&crate::catalog::FolderSelectionProof>,
    raw_source: LoadRequestSource,
    raw_handoff: Option<&RawThumbHandoff>,
    deferred_req: Option<LoadRequest>,
    cover: CoverIdentity,
    legacy_fallback: Option<crate::catalog::CacheEntry>,
    cover_crop: Option<crate::folder_thumb_pins::CoverCrop>,
    auto_cover_crop: Option<ResolvedAutoCover>,
    auto_zip_prefix: Option<&str>,
    converted_source_binding: Option<ConvertedSourceBinding>,
) {
    let catalog = save_target.fixed_catalog();
    // The existing continuation clone preserves the outer folder item even when
    // `path` is now its selected image. Diagnostics never register another owner.
    #[cfg(all(windows, any(test, feature = "test-script")))]
    let diagnostic_key = deferred_req.as_ref().and_then(diagnostic_request_key);
    // Capture before the RAW continuation can consume deferred_req. Folder
    // source resolution has replaced path with its selected leaf.
    let auto_book_display = auto_cover_crop.as_ref().map(|_| {
        deferred_req
            .as_ref()
            .map_or(path, |req| req.path.as_path())
            .display()
            .to_string()
    });
    let total_started = std::time::Instant::now();
    let total_cycles_started = crate::perf::stall::TotalCycles::start();
    // カタログキー (保存・参照で一致させる) と表示名 (ログ用) を分離。
    // process_load_request 側と同じキー形式を使うこと。
    // cache_key_override が Some のとき: フォルダ一覧の ZipFile/PdfFile 用キーを優先。
    let auto_key_buf: String;
    let display_buf: String;
    let row_kind = catalog_row_kind(cache_key_override, zip_entry, pdf_page);
    let (name, display_name): (&str, &str) = match row_kind {
        CatalogRowKind::Override(key) => {
            let dn = path.file_name().and_then(|n| n.to_str()).unwrap_or("?");
            (key, dn)
        }
        CatalogRowKind::PdfPage(page_num) => {
            auto_key_buf = crate::grid_item::pdf_page_cache_key(page_num);
            display_buf = format!("Page {}", page_num + 1);
            (&auto_key_buf, &display_buf)
        }
        CatalogRowKind::ZipPage(n) => (n, n),
        CatalogRowKind::File => {
            let n = path.file_name().and_then(|n| n.to_str()).unwrap_or("?");
            (n, n)
        }
    };
    let (save_name, save_mtime, save_file_size) = save_target.row_identity(name, mtime, file_size);
    let t = std::time::Instant::now();

    // ── デコード経路 ──
    // 0. PDF ページ:     PDFium でラスタライズ → DynamicImage
    // 1. ZIP エントリ:    ZIP を開いてエントリのバイト列を取り出してから image クレートで decode
    //                     失敗時は WIC (SHCreateMemStream + CreateDecoderFromStream) にフォールバック
    // 2. 通常ファイル:    image クレート (拡張子 → マジックバイトの二段構え)
    //                     失敗時は WIC にフォールバック (HEIC / AVIF / JXL 等)
    // RAW は上記より先に LibRaw の preview または half 現像へ分岐する。
    //
    // どのデコーダ経路で成功したかを `decode_source` に記録し、後段の統計に渡す。
    // JPEG パスでは TurboJPEG DCT scale も試み、成功時は `dct_stats` を立てて
    // source_dims を **元寸法** で保存する (DCT scaled buffer ではない)。
    let mut decode_source = crate::stats::DecodeSource::Native;
    let mut decoded_orientation = crate::image_decode::Orientation::NeedsExif;
    let mut dct_stats: Option<ScaleStats> = None;
    let mut auto_jpeg_bytes: Option<Vec<u8>> = None;
    let mut predecoded_auto_analysis = None;
    // PDF thumbnail の整数丸め後 raster ではなく、PDFium が読んだ page box の
    // 縦横比を catalog に残す。値は 1/1000 point の固定小数点レイアウト寸法。
    let mut pdf_layout_dims: Option<(u32, u32)> = None;
    let mut parent_pdf_page_count: Option<u32> = None;
    let mut byte_orientation: u16 = 1;
    let mut render_ms: Option<f64> = None;
    let has_verified_source = verified_source_bytes.is_some();
    let (verified_source_bytes, verified_editor) = match verified_source_bytes {
        Some(VerifiedSource::Bytes(bytes)) => (Some(bytes), None),
        Some(VerifiedSource::Editor(file)) => (None, Some(file)),
        None => (None, None),
    };
    let is_raw = zip_entry
        .map(|entry| crate::raw_format::is_raw_path(Path::new(entry)))
        .unwrap_or_else(|| crate::raw_format::is_raw_path(path));
    let mut raw_developed_dims = None;
    let mut raw_decode_ms = None;
    enum RawHandoffControl {
        Continue,
        Deferred,
    }
    let mut raw_handoff_control = RawHandoffControl::Continue;
    let composite_info = match &raw_source {
        LoadRequestSource::FolderComposite(raster) => Some((
            raster.source_dims,
            raster.slots,
            raster.failed,
            raster.raw_preview,
            raster.decode_ms,
            raster.compose_ms,
        )),
        _ => None,
    };
    let mut resolved_password = None;
    let completed_raster = matches!(
        &raw_source,
        LoadRequestSource::ReadyRaster { .. } | LoadRequestSource::FolderComposite(_)
    );
    let img_result = if let LoadRequestSource::ReadyRaster { image, decode_ms } = raw_source {
        decoded_orientation = crate::image_decode::Orientation::Applied;
        raw_decode_ms = Some(decode_ms);
        Ok(image)
    } else if let LoadRequestSource::FolderComposite(raster) = raw_source {
        decoded_orientation = crate::image_decode::Orientation::Applied;
        raw_decode_ms = Some(raster.decode_ms + raster.compose_ms);
        Ok(raster.image)
    } else if let LoadRequestSource::RawHalfDeveloped {
        image,
        developed_dims,
        decode_ms,
        ..
    } = raw_source
    {
        decode_source = crate::stats::DecodeSource::Raw;
        raw_developed_dims = Some((developed_dims[0], developed_dims[1]));
        raw_decode_ms = Some(decode_ms);
        Ok(image)
    } else if is_raw {
        decode_source = crate::stats::DecodeSource::Raw;
        let source_result: Result<crate::raw::RawOwnedSource, image::ImageError> =
            if let Some(bytes) = verified_source_bytes {
                Ok(crate::raw::RawOwnedSource::Bytes(Arc::from(bytes)))
            } else if let Some(entry_name) = zip_entry {
                match preloaded_zip_bytes {
                    Some(bytes) => Ok(bytes),
                    None => crate::zip_loader::read_entry_bytes(path, entry_name)
                        .map_err(image::ImageError::IoError),
                }
                .map(|bytes| crate::raw::RawOwnedSource::Bytes(Arc::from(bytes)))
            } else {
                Ok(crate::raw::RawOwnedSource::Path(path.to_owned()))
            };
        source_result.and_then(|source| {
            if let Some(RawThumbHandoff::DedicatedWorker(executor)) = raw_handoff {
                let raster = decode_raw_thumbnail_on_cancellable_worker(
                    source, display_px, executor, cancel,
                )
                .map_err(raw_image_error)?;
                raw_developed_dims = Some(raster.developed_dims);
                return Ok(raster.image);
            }
            let info =
                crate::raw::raw_decoder::info(source.as_source()).map_err(raw_image_error)?;
            let developed_dims = info.developed_dims;
            raw_developed_dims = Some((developed_dims[0], developed_dims[1]));
            let preview = crate::raw::raw_decoder::preview(source.as_source());
            let threshold = display_px.min(developed_dims[0].max(developed_dims[1]));
            match preview {
                Ok(preview)
                    if matches!(raw_handoff, Some(RawThumbHandoff::RemotePreviewOnly(_)))
                        || preview.image.width().max(preview.image.height()) >= threshold =>
                {
                    Ok(preview.image)
                }
                Ok(_) | Err(crate::raw::RawError::NoUsablePreview(_)) => {
                    if let Some(RawThumbHandoff::RemotePreviewOnly(notify)) = raw_handoff {
                        let _ = notify.send(RawThumbUnavailable::NeedsHalfDevelopment);
                        return Err(raw_image_error(crate::raw::RawError::NoUsablePreview(
                            crate::raw::RawPreviewUnavailableReason::NoSupportedCandidate,
                        )));
                    }
                    if let crate::raw::RawDevelopSupport::Unsupported(reason) = info.develop_support
                    {
                        return Err(raw_image_error(crate::raw::RawError::Unsupported(reason)));
                    }
                    let handoff = match raw_handoff {
                        Some(RawThumbHandoff::Local(handoff)) => handoff,
                        Some(
                            RawThumbHandoff::RemotePreviewOnly(_)
                            | RawThumbHandoff::DedicatedWorker(_),
                        ) => unreachable!(),
                        None => return Err(raw_image_error(crate::raw::RawError::Internal(-1))),
                    };
                    let Some(mut next_req) = deferred_req else {
                        return Err(raw_image_error(crate::raw::RawError::Internal(-1)));
                    };
                    if !priority {
                        let _ = tx.send(ThumbMsg {
                            idx,
                            request_id,
                            items_gen,
                            input_seq,
                            payload: ThumbMsgPayload::AwaitingForeground { display_px },
                        });
                        gen_done.fetch_add(1, Ordering::Relaxed);
                        crate::logger::log(format!(
                            "  idx={idx} raw-half deferred until foreground (display_px={display_px})  {display_name}"
                        ));
                        raw_handoff_control = RawHandoffControl::Deferred;
                        return Err(raw_image_error(crate::raw::RawError::Cancelled));
                    }
                    next_req.request_id = request_id;
                    next_req.path = path.to_owned();
                    next_req.zip_entry = zip_entry.map(str::to_owned);
                    next_req.source_policy = LoadSourcePolicy::SourceOnly;
                    next_req.force_cache = force_cache;
                    let failed_cover = legacy_fallback.clone();
                    let failed_adjustment = pinned_page_adjustment.cloned();
                    let tickets = Arc::clone(&handoff.tickets);
                    let callback_tickets = Arc::clone(&tickets);
                    let queue = Arc::clone(&handoff.queue);
                    let tx = tx.clone();
                    let pending_tx = tx.clone();
                    let gen_done = Arc::clone(gen_done);
                    let pending_gen_done = Arc::clone(&gen_done);
                    let start = std::time::Instant::now();
                    let folder_selection_proof = folder_selection_proof.cloned();
                    let mut map = tickets.lock().unwrap();
                    if !map.accepts_generation(idx, items_gen) {
                        return Err(raw_image_error(crate::raw::RawError::Cancelled));
                    }
                    let submission_id =
                        NEXT_RAW_THUMB_SUBMISSION_ID.fetch_add(1, Ordering::Relaxed);
                    let ticket = handoff
                        .executor
                        .submit_thumbnail_half_with_completion(
                            source,
                            crate::raw::RawPriority::Normal,
                            move |result| {
                                let mut map = callback_tickets.lock().unwrap();
                                if take_matching_raw_thumb_pending(&mut map, idx, submission_id)
                                    .is_none()
                                {
                                    return;
                                }
                                match result {
                                    Ok(output) => {
                                        next_req.raw_source = LoadRequestSource::RawHalfDeveloped {
                                            image: output.image,
                                            developed_dims,
                                            decode_ms: start.elapsed().as_secs_f64() * 1000.0,
                                            folder_selection_proof,
                                        };
                                        let (lock, wake) = &*queue;
                                        lock.lock().unwrap().push(next_req);
                                        wake.notify_one();
                                    }
                                    Err(error) => {
                                        if error != crate::raw::RawError::Cancelled
                                            && let Some(entry) = failed_cover
                                        {
                                            send_cached_cover(idx, input_seq, items_gen, request_id, entry, failed_adjustment.as_ref(), &tx, &gen_done);
                                            return;
                                        }
                                        let _ = tx.send(
                                            ThumbMsg::from_legacy_parts(
                                                idx,
                                                None,
                                                ThumbLoadOrigin::SourceIntrinsic,
                                                false,
                                                None,
                                                None,
                                                None,
                                                error == crate::raw::RawError::Cancelled,
                                                false,
                                                input_seq,
                                                items_gen,
                                            )
                                            .with_request_id(request_id),
                                        );
                                        gen_done.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                            },
                        )
                        .map_err(raw_image_error)?;
                    map.insert_for_generation(
                        idx,
                        items_gen,
                        RawThumbPending {
                            ticket,
                            submission_id,
                            idx,
                            input_seq,
                            items_gen,
                            request_id,
                            tx: pending_tx,
                            gen_done: pending_gen_done,
                        },
                    );
                    // A submitted half job produces no ThumbMsg here. Its completion
                    // returns to the existing queue after the executor slot is free.
                    raw_handoff_control = RawHandoffControl::Deferred;
                    return Err(raw_image_error(crate::raw::RawError::Cancelled));
                }
                Err(error) => Err(raw_image_error(error)),
            }
        })
    } else if let Some(page_num) = pdf_page {
        // All memory/catalog cache hits have returned before this source boundary.
        resolved_password = pdf_credential.resolve();
        let pdf_password = resolved_password.as_deref();
        // サムネイル用 PDF レンダ: 可視セル (priority=true) は HighNormal、
        // 先読みは Normal。プールの予約ワーカーはフルスクリーン現在ページ
        // (Critical) 用に空けておく。cancel_policy は caller (process_load_request)
        // が cache savable かどうかを判定して渡す。
        let pdf_priority = if priority {
            crate::pdf_loader::JobPriority::HighNormal
        } else {
            crate::pdf_loader::JobPriority::Normal
        };
        let render_started = std::time::Instant::now();
        let render_result = (|| {
            let render_target = if let Some(crop) = cover_crop {
                let sizes = cover_pdf_page_sizes(path, epub_read, pdf_password)?;
                let (width, height) = sizes.get(page_num as usize).copied().ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "cover crop page size missing",
                    )
                })?;
                if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid cover crop page size",
                    ));
                }
                cover_crop_decode_target(
                    thumbnail_pdf_render_target(display_px),
                    (f64::from(width), f64::from(height)),
                    crop,
                    crate::pdf_loader::PDF_RENDER_MAX_LONG_PX,
                )
            } else {
                thumbnail_pdf_render_target(display_px)
            };
            render_cover_pdf(
                path,
                epub_read,
                page_num,
                render_target,
                pdf_password,
                cancel,
                pdf_priority,
                pdf_render_validity.clone(),
                cancel_policy,
            )
        })();
        render_ms = Some(render_started.elapsed().as_secs_f64() * 1000.0);
        render_result
            .map(|res| {
                pdf_layout_dims = res.page_size_points.catalog_layout_dims();
                if save_target.is_parent()
                    && cache_key_override.is_some_and(|key| key.starts_with(CACHE_KEY_PDF))
                {
                    parent_pdf_page_count = Some(res.page_count);
                }
                // C-thumb (v1.0.0): 親フォルダ内の PDF サムネ render の場合、ついでに
                // pdf_meta テーブルへページ数を書き込む。`cache_key_override` が
                // "pdfthumb:" 始まりのときが「親フォルダ catalog 経路」の signature。
                // PDF 自身を仮想フォルダとして開いている経路 (= cache_key_override None
                // で pdf_page Some) は catalog が PDF 内サムネ用なので skip。
                //
                // **password_required の決定** (Codex P1/P2 follow-up 対応):
                //   - pdf_password=None で render 成功 = 「パスワード不要」確信あり
                //     → `set_pdf_meta_safe` (新規行 OK、既存 password_required は保持)
                //   - pdf_password=Some = session-level pw が居座っているだけかもしれず、
                //     PDF が本当に保護されているか確信できない (= unknown)
                //     → `set_pdf_meta_thumb` (UPDATE only、新規行は作らない)
                // unknown を false-default で挿入すると、保護 PDF が永続的に
                // 「非保護」記録されて次回 placeholder で page 数が露出する bypass を
                // 生むので、新規行は確信できる経路 (= enumerate 成功時) のみで作る。
                if let (Some(cat), Some(key)) = (catalog, cache_key_override) {
                    if key.starts_with(CACHE_KEY_PDF) {
                        if let Some(filename) = path.file_name().and_then(|n| n.to_str()) {
                            let write_result = save_rendered_pdf_meta(
                                cat,
                                filename,
                                mtime,
                                file_size,
                                res.page_count,
                                pdf_password,
                            );
                            if let Err(e) = write_result {
                                crate::logger::log(format!(
                                    "thumb_loader: pdf_meta write failed for {filename}: {e}"
                                ));
                            }
                        }
                    }
                }
                res.image
            })
            .map_err(|e| image::ImageError::IoError(e))
    } else if let Some(file) = verified_editor.as_ref() {
        let source = crate::image_decode::Source::Handle {
            file,
            hint: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(""),
        };
        let result = crate::image_decode::decode(
            source,
            crate::avif_decoder::Workload::Background,
            priority,
            cancel,
        );
        result.map(|decoded| {
            decode_source = decoded.decoder;
            decoded_orientation = decoded.orientation;
            if decoded.orientation == crate::image_decode::Orientation::NeedsExif {
                byte_orientation = file
                    .metadata_bytes(cancel.map(Arc::as_ref))
                    .ok()
                    .map(|bytes| read_exif_orientation_from_bytes(&bytes))
                    .unwrap_or(1);
            }
            decoded.image
        })
    } else if let Some(bytes) = verified_source_bytes {
        if auto_cover_crop.is_some() {
            auto_jpeg_bytes = Some(bytes.clone());
        }
        byte_orientation = read_exif_orientation_from_bytes(&bytes);
        let hint = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if is_jpeg_ext(path) {
            let target_px = thumbnail_jpeg_decode_target(display_px, thumb_px);
            match decode_jpeg_turbo_scaled_from_bytes_with_crop(&bytes, target_px, cover_crop) {
                Ok((img, stats)) => {
                    dct_stats = Some(stats);
                    Ok(img)
                }
                Err(DctDecodeError::TerminalRejection(msg)) => {
                    crate::logger::log(format!(
                        "DCT terminal rejection verified relative page {path:?}: {msg}"
                    ));
                    Err(image::ImageError::Limits(
                        image::error::LimitError::from_kind(
                            image::error::LimitErrorKind::InsufficientMemory,
                        ),
                    ))
                }
                Err(DctDecodeError::Fallback(_)) => decode_zip_chain(
                    &bytes,
                    hint,
                    priority,
                    cancel.cloned(),
                    &mut decode_source,
                    &mut decoded_orientation,
                    auto_cover_crop
                        .as_ref()
                        .map(|_| &mut predecoded_auto_analysis),
                ),
            }
        } else {
            decode_zip_chain(
                &bytes,
                hint,
                priority,
                cancel.cloned(),
                &mut decode_source,
                &mut decoded_orientation,
                auto_cover_crop
                    .as_ref()
                    .map(|_| &mut predecoded_auto_analysis),
            )
        }
    } else if let Some(entry_name) = zip_entry {
        // プリロード済みバイト列があれば ZIP を再度 open せずにデコード
        let bytes_result = if let Some(bytes) = preloaded_zip_bytes {
            Ok(bytes)
        } else {
            crate::zip_loader::read_entry_bytes(path, entry_name)
                .map_err(image::ImageError::IoError)
        };
        match bytes_result {
            Err(e) => Err(e),
            Ok(bytes) => {
                // 非 RAW の ZIP entry は EXIF を読む。RAW は上の LibRaw 分岐で
                // 向きが適用済みなので、ここには来ない。
                byte_orientation = read_exif_orientation_from_bytes(&bytes);
                // JPEG なら TurboJPEG DCT scale で高速デコードを試す
                let decoded = if is_jpeg_entry(entry_name) {
                    let target_px = thumbnail_jpeg_decode_target(display_px, thumb_px);
                    match decode_jpeg_turbo_scaled_from_bytes_with_crop(
                        &bytes, target_px, cover_crop,
                    ) {
                        Ok((img, stats)) => {
                            dct_stats = Some(stats);
                            Ok(img)
                        }
                        Err(DctDecodeError::TerminalRejection(msg)) => {
                            // ZIP 内 adversarial — fallback すると danger なのでエラー返却
                            crate::logger::log(format!(
                                "DCT terminal rejection ZIP {path:?}/{entry_name}: {msg}"
                            ));
                            Err(image::ImageError::Limits(
                                image::error::LimitError::from_kind(
                                    image::error::LimitErrorKind::InsufficientMemory,
                                ),
                            ))
                        }
                        Err(DctDecodeError::Fallback(_)) => decode_zip_chain(
                            &bytes,
                            entry_name,
                            priority,
                            cancel.cloned(),
                            &mut decode_source,
                            &mut decoded_orientation,
                            auto_cover_crop
                                .as_ref()
                                .map(|_| &mut predecoded_auto_analysis),
                        ),
                    }
                } else {
                    decode_zip_chain(
                        &bytes,
                        entry_name,
                        priority,
                        cancel.cloned(),
                        &mut decode_source,
                        &mut decoded_orientation,
                        auto_cover_crop
                            .as_ref()
                            .map(|_| &mut predecoded_auto_analysis),
                    )
                };
                if auto_cover_crop.is_some() {
                    auto_jpeg_bytes = Some(bytes);
                }
                decoded
            }
        }
    } else if auto_cover_crop.is_some() && ["png", "webp"].contains(&ext_lower(path).as_str()) {
        // Capture decoder metadata on the same initial full decode/file handle.
        // Later analysis reuses this owner instead of opening the file for G1.
        decode_cover_auto_analysis_image(crate::image_decode::Source::Path(path), None, cancel)
            .map(|analysis| {
                decoded_orientation = crate::image_decode::Orientation::Applied;
                decode_source = analysis.decoder;
                let image = analysis.image.clone();
                predecoded_auto_analysis = Some(analysis);
                image
            })
            .map_err(|error| image::ImageError::IoError(std::io::Error::other(error)))
    } else if is_susie_only_ext(&ext_lower(path)) {
        // Susie 専用拡張子の高速パス: image::open + WIC をスキップして直接 Susie へ。
        // MAG / PI / PIC / Q4 / MAKI 等で 1 枚あたり約 5ms 短縮。
        match crate::susie_loader::decode_file(path, priority, cancel.cloned()) {
            Ok(img) => {
                decode_source = crate::stats::DecodeSource::Susie;
                Ok(img)
            }
            Err(e) => Err(image::ImageError::IoError(e)),
        }
    } else {
        // 通常ファイル: JPEG なら TurboJPEG DCT scale を最初に試す
        let turbo_img: Option<Result<image::DynamicImage, image::ImageError>> = if is_jpeg_ext(path)
        {
            let target_px = thumbnail_jpeg_decode_target(display_px, thumb_px);
            match decode_jpeg_turbo_scaled_from_path_with_crop(path, target_px, cover_crop) {
                Ok((img, stats)) => {
                    dct_stats = Some(stats);
                    Some(Ok(img))
                }
                Err(DctDecodeError::TerminalRejection(msg)) => {
                    // adversarial — fallback すると danger。エラーを caller に伝播。
                    crate::logger::log(format!("DCT terminal rejection {path:?}: {msg}"));
                    Some(Err(image::ImageError::Limits(
                        image::error::LimitError::from_kind(
                            image::error::LimitErrorKind::InsufficientMemory,
                        ),
                    )))
                }
                Err(DctDecodeError::Fallback(_)) => None,
            }
        } else {
            None
        };
        if let Some(result) = turbo_img {
            result
        } else {
            let source = crate::image_decode::Source::Path(path);
            crate::image_decode::decode_with_native(
                source,
                crate::avif_decoder::Workload::Background,
                None,
                cancel.map(Arc::as_ref),
                Some(crate::image_decode::SusieStep {
                    priority,
                    cancel: cancel.cloned(),
                }),
                || {
                    image::open(path).or_else(|_| {
                        use std::io::BufReader;
                        let f = std::fs::File::open(path)?;
                        image::ImageReader::new(BufReader::new(f))
                            .with_guessed_format()
                            .map_err(image::ImageError::IoError)?
                            .decode()
                    })
                },
            )
            .map(|decoded| {
                decode_source = decoded.decoder;
                decoded_orientation = decoded.orientation;
                decoded.image
            })
        }
    };

    if matches!(raw_handoff_control, RawHandoffControl::Deferred) {
        return;
    }
    let pdf_password = resolved_password.as_deref();
    let img = match img_result {
        Ok(i) => i,
        Err(e) => {
            // **PDF render pool の context epoch prune** (`pool_prune_stale_epoch` /
            // `pool_stale_epoch_skip`) や **dispatcher pop 時 cancel skip** は
            // `image::ImageError::IoError(io)` で wrap した `io::ErrorKind::Interrupted`
            // を返す。これらは「systemic な諦め」シグナルなので Failed 化せず silent
            // 経路に乗せる。Susie / ZIP / native decode 由来の Interrupted を巻き込まないよう
            // `pdf_page.is_some()` でガードする (= PDF 経路のみ対象)。
            let pdf_interrupted = pdf_page.is_some()
                && matches!(
                    &e,
                    image::ImageError::IoError(io) if io.kind() == std::io::ErrorKind::Interrupted
                );
            let raw_cancelled = is_raw
                && matches!(
                    &e,
                    image::ImageError::IoError(io)
                        if io.get_ref().and_then(|error| error.downcast_ref::<crate::raw::RawError>())
                            == Some(&crate::raw::RawError::Cancelled)
                );
            let cancelled =
                raw_cancelled || cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));

            // **Codex P2 対応 (2026-05)**:
            // `pdf_interrupted` は cancel_token を flip せず epoch だけ進めた経路
            // (= `load_folder` 入口の viewer owner の `advance` から `start_loading_items` の
            // `invalidate_idx_state_and_queues` までの window) でも発生し得る。この window では
            // 旧フォルダの items_generation が生きており、`requested` が wipe されていない。
            // ここで silent return すると `requested` に dangling entry が残り、Pending のまま
            // 再エンキューが弾かれて (`requested.contains_key=true` で skip) サムネが固着する。
            // STALE 経路 ([docs/async-architecture.md §3.4](docs/async-architecture.md)) と同じく
            // `canceled=true` を送って UI 側 (`poll_thumbnails`) に `requested.remove + Evicted`
            // で掃除させる (Failed 化しない、retriable)。
            //
            // 純粋 cancel (= folder change) 経由はその後の `invalidate_idx_state_and_queues` で
            // `requested` が wipe される上、items_generation も bump されるので `canceled=true`
            // を送る必要は本来ない。ただし両者を区別せず常に送る方がシンプルで、
            // items_gen mismatch で UI 側が無視するので副作用も無い。
            if cancelled || pdf_interrupted {
                let reason = if pdf_interrupted {
                    "pdf-interrupted"
                } else {
                    "cancelled"
                };
                crate::logger::log(format!("    idx={idx:>4} {reason}  {display_name}"));
                let _ = tx.send(
                    ThumbMsg::from_legacy_parts(
                        idx,
                        None,
                        ThumbLoadOrigin::SourceIntrinsic,
                        false,
                        None,
                        None,
                        None,
                        true,
                        false,
                        input_seq,
                        items_gen,
                    )
                    .with_request_id(request_id),
                );
                gen_done.fetch_add(1, Ordering::Relaxed);
                return;
            }
            crate::logger::log(format!("    idx={idx:>4} FAIL {e}  {display_name}"));
            if let Some(entry) = legacy_fallback {
                send_cached_cover(
                    idx,
                    input_seq,
                    items_gen,
                    request_id,
                    entry,
                    pinned_page_adjustment,
                    tx,
                    gen_done,
                );
                return;
            }
            let _ = tx.send(
                ThumbMsg::from_legacy_parts(
                    idx,
                    None,
                    ThumbLoadOrigin::SourceIntrinsic,
                    false,
                    None,
                    None,
                    None,
                    false,
                    false,
                    input_seq,
                    items_gen,
                )
                .with_request_id(request_id),
            );
            gen_done.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut s) = stats.lock() {
                s.record_failed();
            }
            return;
        }
    };

    // EXIF Orientation に基づいて自動回転。
    // ZIP の非 RAW はエントリのバイト列から読む。RAW は LibRaw が orientation
    // をすでに適用しており、PDF もレンダ済みなので追加回転をしない。
    let orientation: u16 = if is_raw
        || pdf_page.is_some()
        || decoded_orientation == crate::image_decode::Orientation::Applied
    {
        1
    } else if zip_entry.is_some() || has_verified_source {
        byte_orientation
    } else {
        read_exif_orientation(path)
    };
    let orientation_started = std::time::Instant::now();
    let img = apply_orientation(img, orientation);
    let orientation_ms = orientation_started.elapsed().as_secs_f64() * 1000.0;

    let decode_ms = raw_decode_ms.unwrap_or_else(|| t.elapsed().as_secs_f64() * 1000.0);
    // Keep the existing cache/stat timing above. A RAW continuation's earlier
    // executor wait/develop belongs outside this worker's wall/cycle window.
    let diagnostic_decode_ms = if raw_decode_ms.is_some() && crate::perf::is_enabled() {
        t.elapsed().as_secs_f64() * 1000.0
    } else {
        decode_ms
    };

    // source_dims は常にピクセル座標系。PDF page box の正確な比率は layout_dims に
    // 分離し、リリース済みの source_* 契約を別の単位で上書きしない。
    // DCT scale 経由なら `img.width()/height()` は scaled buffer の寸法なので
    // 使わず、`dct_stats.src_w/src_h` から EXIF 適用後寸法を算出する。
    // 非 DCT 経路 (image::open / WIC / Susie / ZIP image::load_from_memory)
    // は img の現寸法 = 元寸法 (EXIF 適用済み) なので従来通り。
    let source_dims: Option<(u32, u32)> = if let Some(info) = composite_info {
        Some(info.0)
    } else if let Some(dims) = raw_developed_dims {
        Some(dims)
    } else if let Some(stats) = dct_stats {
        Some(stats.source_dims_after_exif(orientation))
    } else {
        Some((img.width(), img.height()))
    };
    let layout_dims = pdf_page.is_some().then_some(pdf_layout_dims).flatten();

    // 保存済み thumbnail ではなく、この元 source decode buffer を prefill 候補にする。
    // 索引側が実寸を見て正準サイズ未満の raster を拒否するため、ここで decode target を
    // 引き上げてはならない。背景索引が全件を保証し、prefill は既存 decode の再利用だけ行う。
    let offer_started = crate::perf::stall::Span::start();
    let prefill_db = if completed_raster {
        crate::perf::stall::Timing::default()
    } else {
        crate::similar_index::offer_thumbnail_raster(
            path,
            zip_entry,
            pdf_page,
            mtime,
            file_size,
            &img,
            source_dims.unwrap_or_else(|| (img.width(), img.height())),
        )
    };
    let offer_raster = offer_started.map(|at| at.finish()).unwrap_or_default();
    let mut img = img;
    let mut source_dims = source_dims;
    let mut auto_evaluation = Ok(crate::cover_auto_material::AutoMaterial::NotAutomatic);
    let mut automatic_ms = 0.0;
    if let Some(auto) = auto_cover_crop.filter(|_| cover_crop.is_none()) {
        let started = std::time::Instant::now();
        let book_display = auto_book_display.as_deref().unwrap_or("?");
        let native = layout_dims
            .or(source_dims)
            .unwrap_or((img.width(), img.height()));
        let supported = !is_raw
            && (matches!(auto.input, AutoCoverInput::FolderPages(_))
                || automatic_container_source(path, zip_entry, pdf_page).is_ok());
        let pdf_priority = if priority {
            crate::pdf_loader::JobPriority::HighNormal
        } else {
            crate::pdf_loader::JobPriority::Normal
        };
        let mut reason = "unsupported_source";
        let mut sample_ms = 0.0;
        if supported {
            #[cfg(test)]
            cover_auto_rar_tests::before_sample();
            // Source/decode worker only. Cache hits and CacheOnly never reach
            // this bounded page sampling or open the rotation store.
            let sample_rotations = crate::cover_auto_sample::SampleRotations::for_worker();
            // A harvested PDF result is completed work. Other formats stop at
            // every sampling boundary when their owning request is cancelled.
            let sample_cancel = if pdf_page.is_some()
                && cancel_policy == crate::pdf_loader::CancelWaitPolicy::HarvestOnCancel
            {
                None
            } else {
                cancel.map(Arc::as_ref)
            };
            let sample_started = std::time::Instant::now();
            let sample = match &auto.input {
                AutoCoverInput::FolderPages(pages) => {
                    crate::cover_auto_sample::sample_folder_pages_with_rotations_cancellable(
                        pages,
                        path,
                        |key| sample_rotations.get(key),
                        sample_cancel,
                    )
                }
                AutoCoverInput::Container => {
                    if let Some(page) = pdf_page {
                        let sizes = crate::cover_auto_sample::page_sizes_read_result(
                            cover_pdf_page_sizes(path, epub_read, pdf_password),
                        );
                        let mut metrics = crate::cover_auto_sample::SampleMetrics::default();
                        metrics.list_ms = sample_started.elapsed().as_secs_f64() * 1000.0;
                        if let Ok(sizes) = &sizes {
                            metrics.selected = crate::cover_auto_sample::sample_indices(
                                sizes.len(),
                                page as usize,
                            )
                            .len();
                            metrics.read = metrics.selected;
                        }
                        let result = sizes.map(|sizes| {
                            crate::cover_auto_sample::page_aspect_from_sizes_with_rotations_report(
                                &sizes,
                                page as usize,
                                path,
                                |key| sample_rotations.get(key),
                            )
                        });
                        metrics.emit(path, "pdf", &result);
                        result
                    } else {
                        crate::cover_auto_sample::sample_container_pages_with_rotations_cancellable(
                            path,
                            zip_entry.expect("supported archive leaf"),
                            auto_zip_prefix,
                            path,
                            |key| sample_rotations.get(key),
                            sample_cancel,
                        )
                    }
                }
            };
            sample_ms = sample_started.elapsed().as_secs_f64() * 1000.0;
            let evaluated = sample.and_then(|sample| {
                let aspect_result = sample;
                #[cfg(test)]
                cover_auto_rar_tests::before_analysis();
            let analysis = if let Some(analysis) = predecoded_auto_analysis.take() {
                Ok(analysis)
            } else if let Some(page) = pdf_page {
                decode_cover_auto_analysis_pdf(
                    path,
                    epub_read,
                    page,
                    pdf_password,
                    cancel,
                    pdf_priority,
                    pdf_render_validity.clone(),
                    cancel_policy,
                )
            } else if let Some(file)=verified_editor.as_ref(){
                decode_cover_auto_analysis_image(crate::image_decode::Source::Handle{file,hint:path.to_str().unwrap_or("")},Some(&img),cancel)
            } else if let Some(bytes) = auto_jpeg_bytes.as_deref() {
                decode_cover_auto_analysis_image(
                    crate::image_decode::Source::Bytes {
                        bytes,
                        hint: zip_entry.unwrap_or(""),
                    },
                    Some(&img),
                    cancel,
                )
            } else {
                decode_cover_auto_analysis_image(
                    crate::image_decode::Source::Path(path),
                    Some(&img),
                    cancel,
                )
            };
            match analysis {
                Ok(analysis) => {
                    let results =
                        crate::cover_auto_crop::detect_cover_crops_with_photo_detailed_report(
                            &analysis.image,
                            analysis.native_dims,
                            sample.ok(),
                            analysis.shot_exif,
                            auto.identity.binding,
                            |rotation, result| {
                                let reason = result.map_or_else(
                                    |decline| decline.as_str(),
                                    |success| success.as_str(),
                                );
                                crate::logger::log(format!(
                                    "auto cover: rotation={rotation:?} {reason} page-aspect={} book={} leaf={display_name}",
                                    aspect_result.map_or_else(|reason| reason.as_str(), |_| "ok"),
                                    book_display
                                ));
                            },
                        );
                    let auto_material = crate::cover_auto_material::AutoMaterial::Automatic(results);
                    reason = if results.crops().iter().any(Option::is_some) {
                        "cropped-at-draw"
                    } else {
                        "declined-all-directions"
                    };
                    let requested = uncapped_material_raster_target(
                        native,
                        auto_material,
                        display_px.max(thumb_px),
                    );
                    let wanted =
                        material_raster_target(native, auto_material, display_px.max(thumb_px));
                    if wanted == 4096 {
                        crate::logger::log(format!(
                            "auto cover material resolution capped at 4096: requested={requested} {display_name}"
                        ));
                    }
                    if results.crops().iter().any(Option::is_some)
                        && img.width().max(img.height()) < wanted
                    {
                        if analysis.image.width().max(analysis.image.height()) >= wanted {
                            img = analysis.image;
                            if pdf_page.is_some() {
                                source_dims = Some((img.width(), img.height()));
                            }
                        } else if let Some(bytes) = auto_jpeg_bytes
                            .as_deref()
                            .filter(|bytes| bytes.starts_with(&[0xff, 0xd8]))
                        {
                            match decode_jpeg_turbo_scaled_from_bytes(bytes, wanted) {
                                Ok((decoded, stats)) => {
                                    img = apply_orientation(decoded, orientation);
                                    source_dims = Some(stats.source_dims_after_exif(orientation));
                                    dct_stats = Some(stats);
                                }
                                Err(error) => crate::logger::log(format!(
                                    "auto cover larger JPEG decode failed: {error:?}"
                                )),
                            }
                        } else if let Some(page) = pdf_page {
                            match render_cover_pdf(
                                path,
                                epub_read,
                                page,
                                wanted,
                                pdf_password,
                                cancel,
                                pdf_priority,
                                pdf_render_validity.clone(),
                                cancel_policy,
                            ) {
                                Ok(rendered) => {
                                    img = rendered.image;
                                    source_dims = Some((img.width(), img.height()));
                                }
                                Err(error) => crate::logger::log(format!(
                                    "auto cover larger PDF render failed: {error}"
                                )),
                            }
                        }
                    }
                    crate::cover_auto_sample::check_cancel(sample_cancel)?;
                    return Ok(auto_material);
                }
                Err(CoverAutoAnalysisError::Cancelled) => {
                    return Err(crate::cover_auto_sample::SampleAbort::Cancelled);
                }
                Err(CoverAutoAnalysisError::ReadFailed(error)) => {
                    return Err(crate::cover_auto_sample::SampleAbort::ReadFailed(error));
                }
                Err(CoverAutoAnalysisError::Decode(error)) => {
                    reason = "analysis-decode-failed";
                    crate::logger::log(format!("auto cover analysis decode failed: {error}"));
                }
            }
            Ok(crate::cover_auto_material::AutoMaterial::NotAutomatic)
            });
            auto_evaluation = evaluated;
            automatic_ms = started.elapsed().as_secs_f64() * 1000.0;
            #[cfg(test)]
            {
                automatic_ms = cover_auto_rar_tests::automatic_ms(automatic_ms);
            }
            match &auto_evaluation {
                Err(crate::cover_auto_sample::SampleAbort::Cancelled) => reason = "cancelled",
                Err(crate::cover_auto_sample::SampleAbort::ReadFailed(error)) => {
                    reason = "read-failed";
                    crate::logger::log(format!("auto cover sample interrupted: {error}"));
                }
                Ok(_) => {}
            }
        }
        crate::logger::log(format!(
            "auto cover material: {reason} book={book_display} leaf={display_name}"
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "thumb",
                "auto_cover_crop",
                Some(name),
                input_seq,
                &[
                    ("reason", serde_json::json!(reason)),
                    ("sample_ms", serde_json::json!(sample_ms)),
                    (
                        "ms",
                        serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                    ),
                ],
            );
        }
    }
    if (composite_info.is_some() && cancel.is_some_and(|token| token.load(Ordering::Relaxed)))
        || matches!(
            auto_evaluation,
            Err(crate::cover_auto_sample::SampleAbort::Cancelled)
        )
    {
        let _ = tx.send(
            ThumbMsg::from_legacy_parts(
                idx,
                None,
                ThumbLoadOrigin::SourceIntrinsic,
                false,
                None,
                None,
                None,
                true,
                false,
                input_seq,
                items_gen,
            )
            .with_request_id(request_id),
        );
        gen_done.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let auto_material = auto_evaluation
        .as_ref()
        .copied()
        .unwrap_or(crate::cover_auto_material::AutoMaterial::NotAutomatic);
    // Manual ranges remain destructive and do not carry automatic material.
    let (img, source_dims, layout_dims) =
        apply_cover_crop(img, source_dims, layout_dims, cover_crop);

    let perf_log_started = crate::perf::stall::Span::start();
    if let Some(stats) = dct_stats {
        if crate::perf::is_enabled() {
            crate::perf::event(
                "thumb",
                "dct_scale",
                Some(name),
                input_seq,
                &[
                    ("scale_num", serde_json::Value::from(stats.scale_num)),
                    ("src_w", serde_json::Value::from(stats.src_w)),
                    ("src_h", serde_json::Value::from(stats.src_h)),
                    ("out_w", serde_json::Value::from(stats.out_w)),
                    ("out_h", serde_json::Value::from(stats.out_h)),
                    ("decode_ms", serde_json::Value::from(decode_ms)),
                ],
            );
        }
    }
    let perf_log = perf_log_started.map(|at| at.finish()).unwrap_or_default();

    // (A) 表示用パス: 元画像から直接セルサイズにリサイズして UI へ送信
    //     WebP 量子化を経由しないため画質劣化なし、かつ WebP encode を待たない
    //     from_cache = false: 元画像由来の高画質 (段階 E アップグレード不要)
    let t_display = std::time::Instant::now();
    let display_target = material_raster_target(
        layout_dims
            .or(source_dims)
            .unwrap_or((img.width(), img.height())),
        auto_material,
        display_px,
    );
    let display_ci =
        resize_to_display_color_image(&img, display_target, layout_dims.or(source_dims));
    let display_ci = match pinned_page_adjustment {
        Some(params) => crate::adjustment::apply_adjustments_fast(&display_ci, params),
        None => display_ci,
    };
    let [display_output_width, display_output_height] = display_ci.resolution();
    let display_ms = t_display.elapsed().as_secs_f64() * 1000.0;
    // SourcePixels explicitly requires the later Finalized signal, independent
    // of origin or the current display state. The owner retains both worker
    // completion and image adoption/discard before permitting another request.
    let send_display_started = std::time::Instant::now();
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            idx,
            Some(display_ci),
            ThumbLoadOrigin::SourceGenerated {
                evaluated_display_px: display_px,
            },
            false,
            None,
            source_dims,
            layout_dims,
            false,
            false,
            input_seq,
            items_gen,
        )
        .with_request_id(request_id)
        .with_converted_source_binding(converted_source_binding)
        .with_cover(cover.clone())
        .with_auto_material(auto_material)
        .with_composite_rotation(folder_grid::snapshot(folder_selection_proof))
        .source_pixels(),
    );
    let send_display_ms = send_display_started.elapsed().as_secs_f64() * 1000.0;

    // 統計: 画像のフルデコード時間・サイズ・フォーマット・デコーダ経路を記録
    let stats_started = crate::perf::stall::Span::start();
    {
        // 拡張子の取得元: PDF ページなら "pdf"、ZIP エントリならエントリ名、通常ならファイルパス
        let ext_source: &str = if pdf_page.is_some() {
            "page.pdf"
        } else if let Some(n) = zip_entry {
            n
        } else {
            path.to_str().unwrap_or("")
        };
        let ext = ext_source.rsplit('.').next().unwrap_or("");
        if let Ok(mut s) = stats.lock() {
            s.record_image(
                decode_ms + display_ms,
                file_size.max(0) as u64,
                ext,
                decode_source,
            );
        }
    }
    let stats_timing = stats_started.map(|at| at.finish()).unwrap_or_default();

    // (B) キャッシュ保存判定 (段階 C)
    // The destination opens a Collection writer only after the measured policy
    // decision. A missing lookup DB does not disable future saving.
    let policy_should_save = auto_cover_should_cache(
        cache_decision,
        path,
        file_size,
        decode_ms,
        display_ms,
        automatic_ms,
        auto_material,
    );
    // Even force-cache must not persist an interrupted automatic decision.
    let save_catalog = (auto_evaluation.is_ok()
        && !(composite_info.is_some()
            && cancel.is_some_and(|token| token.load(Ordering::Relaxed))))
    .then(|| save_target.open_if(force_cache, policy_should_save))
    .flatten();
    let should_save = save_catalog.is_some();
    #[cfg(all(windows, any(test, feature = "test-script")))]
    if let (ThumbnailRequestId::Registered(request_id), Some(key)) = (request_id, diagnostic_key) {
        crate::test_script::release_checks::trace(
            "source",
            serde_json::json!({
                "request_id": request_id,
                "key": key,
                "idx": idx,
                "items_gen": items_gen,
                "evaluated_display_px": display_px,
                "origin": "source_generated",
                "from_cache": false,
                "should_save": should_save,
                "force_cache": force_cache,
            }),
        );
    }
    let mut cache_encode_ms = 0.0;
    let mut cache_save_ms = 0.0;
    let mut cache_map_ms = 0.0;
    let mut normal_log = crate::perf::stall::Timing::default();

    if let Some(save_catalog) = save_catalog {
        let cat = save_catalog.as_ref();
        if let Some(page_count) = parent_pdf_page_count {
            if let Some(filename) = path.file_name().and_then(|name| name.to_str()) {
                let result = save_rendered_pdf_meta(
                    cat,
                    filename,
                    save_mtime,
                    save_file_size,
                    page_count,
                    pdf_password,
                );
                if let Err(error) = result {
                    crate::logger::log(format!(
                        "thumb_loader: parent pdf_meta write failed for {filename}: {error}"
                    ));
                    cat.record_cache_error(format!("parent pdf_meta write: {error}"));
                }
            }
        }
        if row_kind.save_dims_only(cache_decision) {
            let cache_save_started = std::time::Instant::now();
            if let Err(error) = cat.save_page_dims(name, mtime, file_size, source_dims, layout_dims)
            {
                cat.record_cache_error(format!("page dimensions catalog save: {error}"));
                measured_thumbnail_log(
                    format!("    idx={idx:>4} page dimensions save: {error}"),
                    &mut normal_log,
                );
            }
            cache_save_ms = cache_save_started.elapsed().as_secs_f64() * 1000.0;
        } else {
            let t_enc = std::time::Instant::now();
            let encode = if composite_info.is_some() {
                crate::catalog::encode_thumb_webp_rgba_with_aspect_dims
            } else {
                crate::catalog::encode_thumb_webp_with_aspect_dims
            };
            let encoded = encode(
                &img,
                material_raster_target(
                    layout_dims
                        .or(source_dims)
                        .unwrap_or((img.width(), img.height())),
                    auto_material,
                    thumb_px,
                ),
                thumb_quality as f32,
                layout_dims
                    .or(source_dims)
                    .unwrap_or((img.width(), img.height())),
            );
            cache_encode_ms = t_enc.elapsed().as_secs_f64() * 1000.0;
            match encoded {
                Some((webp_data, w, h)) => {
                    let encode_ms = cache_encode_ms;
                    let cache_save_started = std::time::Instant::now();
                    let save_result = cat.save_with_folder_proof(
                        save_name,
                        save_mtime,
                        save_file_size,
                        w,
                        h,
                        source_dims,
                        layout_dims,
                        &webp_data,
                        folder_provenance,
                        folder_selection_proof,
                        &cover,
                        auto_material,
                    );
                    cache_save_ms = cache_save_started.elapsed().as_secs_f64() * 1000.0;
                    if let Err(e) = save_result {
                        cat.record_cache_error(format!("thumbnail catalog save: {e}"));
                        measured_thumbnail_log(
                            format!("    idx={idx:>4} catalog save: {e}"),
                            &mut normal_log,
                        );
                    } else if let Some(cm) = cache_map {
                        // DB 保存成功 → in-memory cache_map にも反映する。
                        // Evicted → 再ロード時にキャッシュヒットさせるために必要。
                        let cache_map_started = std::time::Instant::now();
                        if let Ok(mut map) = cm.write() {
                            map.insert(
                                name.to_owned(),
                                crate::catalog::CacheEntry {
                                    auto_material,
                                    cover: cover.clone(),
                                    mtime,
                                    file_size,
                                    jpeg_data: webp_data,
                                    source_dims,
                                    layout_dims,
                                    folder_provenance,
                                    selection_proof: folder_selection_proof.cloned(),
                                },
                            );
                        }
                        cache_map_ms = cache_map_started.elapsed().as_secs_f64() * 1000.0;
                        // **HarvestOnCancel ROI 計測**: cache_map.insert 完了後に
                        // cancel が立っているか確認する (encode/save 中に flip した
                        // ケースも拾う、Codex round 1 P3-1 対応)。立っていれば「投資回収
                        // に成功した」イベントを発火 — pdf_page 経路のみ意味がある。
                        if pdf_page.is_some()
                            && crate::perf::is_enabled()
                            && cancel.is_some_and(|c| c.load(Ordering::Relaxed))
                        {
                            crate::perf::event(
                                "pdf",
                                "pdf_thumb_cache_saved_after_cancel",
                                Some(name),
                                input_seq,
                                &[("idx", serde_json::Value::from(idx))],
                            );
                        }
                    }
                    let force_note = if force_cache && !policy_should_save {
                        " force-cache"
                    } else {
                        ""
                    };
                    measured_thumbnail_log(
                        format!(
                            "    idx={idx:>4} decode={decode_ms:>6.1}ms display={display_ms:>5.1}ms encode={encode_ms:>5.1}ms{force_note}  {display_name}  -> save_key=`{name}`"
                        ),
                        &mut normal_log,
                    );
                }
                None => {
                    measured_thumbnail_log(
                        format!("    idx={idx:>4} WebP encode FAIL  {display_name}"),
                        &mut normal_log,
                    );
                }
            }
        }
    } else {
        measured_thumbnail_log(
            format!(
                "    idx={idx:>4} decode={decode_ms:>6.1}ms display={display_ms:>5.1}ms (skip cache)  {display_name}"
            ),
            &mut normal_log,
        );
    }

    if let Some((_, slots, failed, raw_preview, decode_ms, compose_ms)) = composite_info {
        if crate::perf::is_enabled() {
            crate::perf::event(
                "thumb",
                "folder_grid_compose",
                Some(name),
                input_seq,
                &[
                    ("slots", serde_json::json!(slots)),
                    ("failed", serde_json::json!(failed)),
                    ("decode_ms", serde_json::json!(decode_ms)),
                    ("compose_ms", serde_json::json!(compose_ms)),
                    ("encode_ms", serde_json::json!(cache_encode_ms)),
                    ("raw_preview", serde_json::json!(raw_preview)),
                ],
            );
        }
    }
    if let (Some(parent), Some(catalog)) = (virtual_folder_parent, catalog) {
        parent.writeback(catalog, (mtime, file_size), input_seq);
    }

    // 成功・失敗を問わず完了としてカウント（タイトルバーの進捗に反映）
    gen_done.fetch_add(1, Ordering::Relaxed);

    // Finalized proves cache save/admission (or skip) is complete. The request
    // owner still retains any image awaiting adoption/discard.
    let _ = tx.send(
        ThumbMsg::from_legacy_parts(
            idx,
            None,
            ThumbLoadOrigin::SourceIntrinsic,
            false,
            None,
            None,
            None,
            false,
            true,
            input_seq,
            items_gen,
        )
        .with_request_id(request_id),
    );

    if crate::perf::is_enabled() {
        let total_ended = std::time::Instant::now();
        let total_cycles = total_cycles_started.map(|start| start.finish());
        let total_ms = total_ended.duration_since(total_started).as_secs_f64() * 1000.0;
        let phases = ThumbLoadPhases {
            decode_ms: diagnostic_decode_ms,
            raw_async_decode_ms: raw_decode_ms,
            display_ms,
            send_display_ms,
            cache_encode_ms,
            cache_save_ms,
            cache_map_ms,
            offer_raster,
            stats: stats_timing,
            normal_log,
            perf_log,
            prefill_db,
            render_ms,
            orientation_ms,
        };
        let unaccounted_ms = phases.unaccounted_ms(total_ms);
        let key = if let Some(page_num) = pdf_page {
            crate::grid_item::pdf_page_perf_key(path, page_num)
        } else if let Some(entry_name) = zip_entry {
            format!("{}::{entry_name}", path.display())
        } else {
            path.display().to_string()
        };
        // `decode_parts` は `decode_ms` の**内側**の内訳。入れ子であることが読み手に
        // 分かる形で運び、解析側が他の区間と並べて足してしまわないようにする。
        let mut decode_parts = serde_json::Map::new();
        decode_parts.insert(
            "orientation_ms".into(),
            serde_json::Value::from(phases.orientation_ms),
        );
        if let Some(render_ms) = phases.render_ms {
            decode_parts.insert("render_ms".into(), serde_json::Value::from(render_ms));
        }
        let mut extras = vec![
            ("start_t", crate::perf::stall::seconds(total_started).into()),
            ("end_t", crate::perf::stall::seconds(total_ended).into()),
            ("total_ms", serde_json::Value::from(total_ms)),
            ("decode_ms", serde_json::Value::from(phases.decode_ms)),
            ("display_ms", serde_json::Value::from(phases.display_ms)),
            (
                "send_display_ms",
                serde_json::Value::from(phases.send_display_ms),
            ),
            (
                "cache_encode_ms",
                serde_json::Value::from(phases.cache_encode_ms),
            ),
            (
                "cache_save_ms",
                serde_json::Value::from(phases.cache_save_ms),
            ),
            ("cache_map_ms", serde_json::Value::from(phases.cache_map_ms)),
            ("unaccounted_ms", serde_json::Value::from(unaccounted_ms)),
            ("decode_parts", serde_json::Value::Object(decode_parts)),
            ("should_save", serde_json::Value::from(should_save)),
            ("skip_cache", serde_json::Value::from(skip_cache)),
            ("evaluated_display_px", serde_json::Value::from(display_px)),
            (
                "display_output_width",
                serde_json::Value::from(display_output_width),
            ),
            (
                "display_output_height",
                serde_json::Value::from(display_output_height),
            ),
            ("pdf_page", serde_json::Value::from(pdf_page)),
            ("idx", serde_json::Value::from(idx)),
            ("input_seq", serde_json::Value::from(input_seq)),
        ];
        // New disjoint intervals shrink unaccounted. prefill_db is a nested detail
        // of offer_raster, and cache_save already includes catalog mutex + SQL.
        for (ms_key, timing) in [
            ("offer_raster_ms", phases.offer_raster),
            ("stats_ms", phases.stats),
            ("normal_log_ms", phases.normal_log),
            ("perf_log_ms", phases.perf_log),
            ("prefill_db_ms", phases.prefill_db),
        ] {
            extras.push((ms_key, timing.ms.into()));
        }
        if let Some(cycles) = total_cycles {
            extras.push(("total_cycles", cycles.into()));
        }
        if let Some(ms) = phases.raw_async_decode_ms {
            extras.push(("raw_async_decode_ms", ms.into()));
        }
        crate::perf::event("thumb", "load_phases", Some(&key), input_seq, &extras);
    }
}

// -----------------------------------------------------------------------
// キャッシュ作成ダイアログ用の非対話版
// -----------------------------------------------------------------------

// -----------------------------------------------------------------------
// テスト
// -----------------------------------------------------------------------

#[cfg(test)]
#[path = "thumb_loader/cover_auto_rar_tests.rs"]
mod cover_auto_rar_tests;

#[cfg(test)]
pub(crate) fn with_test_pdf_render_result<T>(
    result: crate::pdf_loader::RenderResult,
    run: impl FnOnce() -> T,
) -> T {
    tests::with_pdf_render_result(result, run)
}

#[cfg(test)]
#[path = "thumb_loader/cover_auto_eval_decode.rs"]
pub(crate) mod cover_auto_eval_decode;

#[path = "thumb_loader/cover_auto_analysis.rs"]
mod cover_auto_analysis;
pub(crate) use cover_auto_analysis::{
    CoverAutoAnalysis, CoverAutoAnalysisError, decode_cover_auto_analysis_image,
    decode_cover_auto_analysis_pdf,
};

#[cfg(test)]
mod tests {
    include!("thumb_loader/auto_material_tests.rs");
    include!("thumb_loader/folder_auto_tests.rs");
    include!("thumb_loader/saved_rotation_sample_tests.rs");
    include!("thumb_loader/converted_source_tests.rs");
    include!("thumb_loader/pdf_credentials_tests.rs");
    use super::*;
    use crate::settings::{CachePolicy, Settings, SortOrder};
    use std::collections::HashMap;
    use std::path::PathBuf;
    use tempfile::TempDir;

    thread_local! {
        static PDF_RENDER_FIXTURE: std::cell::RefCell<Option<PdfRenderFixture>> = const { std::cell::RefCell::new(None) };
    }

    struct AutoCropPdfFixture {
        sizes: Vec<(f32, f32)>,
        renders: std::collections::VecDeque<crate::pdf_loader::RenderResult>,
        observed: Arc<Mutex<Vec<PdfBoundaryRequest>>>,
    }
    thread_local! {
        static AUTO_CROP_PDF_FIXTURE: std::cell::RefCell<Option<AutoCropPdfFixture>> = const { std::cell::RefCell::new(None) };
    }
    pub(super) fn auto_crop_pdf_sizes_fixture(
        path: &Path,
        read: Option<&crate::pdf_loader::ReadTarget>,
        password: Option<&str>,
    ) -> Option<Vec<(f32, f32)>> {
        AUTO_CROP_PDF_FIXTURE.with(|current| {
            let current = current.borrow();
            let fixture = current.as_ref()?;
            fixture
                .observed
                .lock()
                .unwrap()
                .push(PdfBoundaryRequest::new(path, read, password, None));
            Some(fixture.sizes.clone())
        })
    }
    pub(super) fn auto_crop_pdf_render_fixture(
        path: &Path,
        read: Option<&crate::pdf_loader::ReadTarget>,
        password: Option<&str>,
        page: u32,
        target: u32,
    ) -> Option<std::io::Result<crate::pdf_loader::RenderResult>> {
        AUTO_CROP_PDF_FIXTURE.with(|current| {
            let mut current = current.borrow_mut();
            let fixture = current.as_mut()?;
            fixture
                .observed
                .lock()
                .unwrap()
                .push(PdfBoundaryRequest::new(
                    path,
                    read,
                    password,
                    Some((page, target)),
                ));
            Some(Ok(fixture
                .renders
                .pop_front()
                .expect("at most two auto crop decodes")))
        })
    }

    struct PdfRenderFixture {
        result: std::io::Result<crate::pdf_loader::RenderResult>,
        cancel_on_reply: Option<Arc<AtomicBool>>,
        observed_policy: Arc<Mutex<Option<crate::pdf_loader::CancelWaitPolicy>>>,
        observed_validity: Option<Arc<Mutex<Option<crate::pdf_loader::PdfRenderValidity>>>>,
        observed_requests: Option<Arc<Mutex<Vec<PdfBoundaryRequest>>>>,
    }

    #[derive(Debug)]
    pub(super) struct PdfBoundaryRequest {
        path: PathBuf,
        read: Option<crate::pdf_loader::ReadTarget>,
        read_address: Option<usize>,
        password: Option<String>,
        // None identifies PageSizes; Some identifies Render(page, target).
        render: Option<(u32, u32)>,
    }

    impl PdfBoundaryRequest {
        pub(super) fn new(
            path: &Path,
            read: Option<&crate::pdf_loader::ReadTarget>,
            password: Option<&str>,
            render: Option<(u32, u32)>,
        ) -> Self {
            Self {
                path: path.to_owned(),
                read: read.cloned(),
                read_address: read.map(|read| read as *const _ as usize),
                password: password.map(str::to_owned),
                render,
            }
        }
    }

    struct PdfRenderFixtureScope(Option<PdfRenderFixture>);

    pub(super) fn with_pdf_render_result<T>(
        result: crate::pdf_loader::RenderResult,
        run: impl FnOnce() -> T,
    ) -> T {
        let _scope = PdfRenderFixtureScope::install(PdfRenderFixture {
            result: Ok(result),
            cancel_on_reply: None,
            observed_policy: Arc::new(Mutex::new(None)),
            observed_validity: None,
            observed_requests: None,
        });
        run()
    }

    impl PdfRenderFixtureScope {
        fn install(fixture: PdfRenderFixture) -> Self {
            Self(PDF_RENDER_FIXTURE.with(|current| current.replace(Some(fixture))))
        }
    }

    impl Drop for PdfRenderFixtureScope {
        fn drop(&mut self) {
            PDF_RENDER_FIXTURE.with(|current| {
                current.replace(self.0.take());
            });
        }
    }

    pub(super) fn pdf_page_sizes_fixture(
        path: &Path,
        read: Option<&crate::pdf_loader::ReadTarget>,
        password: Option<&str>,
    ) -> Option<std::io::Result<Vec<(f32, f32)>>> {
        PDF_RENDER_FIXTURE.with(|current| {
            let current = current.borrow();
            let fixture = current.as_ref()?;
            if let Some(observed) = &fixture.observed_requests {
                observed
                    .lock()
                    .unwrap()
                    .push(PdfBoundaryRequest::new(path, read, password, None));
            }
            let result = fixture
                .result
                .as_ref()
                .expect("page sizes require a PDF result");
            Some(Ok(vec![
                (
                    result.page_size_points.width,
                    result.page_size_points.height
                );
                result.page_count as usize
            ]))
        })
    }

    pub(super) fn take_pdf_render_result(
        policy: crate::pdf_loader::CancelWaitPolicy,
        validity: &crate::pdf_loader::PdfRenderValidity,
        request: PdfBoundaryRequest,
    ) -> Option<std::io::Result<crate::pdf_loader::RenderResult>> {
        PDF_RENDER_FIXTURE
            .with(|current| current.borrow_mut().take())
            .map(|fixture| {
                *fixture.observed_policy.lock().unwrap() = Some(policy);
                if let Some(observed) = fixture.observed_validity {
                    *observed.lock().unwrap() = Some(validity.clone());
                }
                if let Some(observed) = fixture.observed_requests {
                    observed.lock().unwrap().push(request);
                }
                if let Some(cancel) = fixture.cancel_on_reply {
                    cancel.store(true, Ordering::Relaxed);
                }
                fixture.result
            })
    }

    #[test]
    fn pdf_worker_save_skip_and_harvested_reply_keep_request_correlation() {
        for (force_cache, harvested) in [(false, false), (true, false), (true, true)] {
            let tmp = TempDir::new().unwrap();
            let catalog =
                Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
            let cancel = Arc::new(AtomicBool::new(false));
            let observed_policy = Arc::new(Mutex::new(None));
            let observed_validity = Arc::new(Mutex::new(None));
            let mut pdf_owner = crate::pdf_loader::PdfRenderEpochOwner::fresh();
            let _scope = PdfRenderFixtureScope::install(PdfRenderFixture {
                result: Ok(crate::pdf_loader::RenderResult {
                    image: image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                        8,
                        8,
                        image::Rgba([32, 64, 128, 255]),
                    )),
                    content_type: crate::pdf_loader::PdfPageContentType::Vector,
                    page_count: 1,
                    page_size_points: crate::pdf_loader::PdfPageSizePoints {
                        width: 8.0,
                        height: 8.0,
                    },
                }),
                cancel_on_reply: harvested.then(|| Arc::clone(&cancel)),
                observed_policy: Arc::clone(&observed_policy),
                observed_validity: Some(Arc::clone(&observed_validity)),
                observed_requests: None,
            });
            let mut request = LoadRequest {
                path: tmp.path().join("injected.pdf"),
                pdf_page: Some(0),
                input_seq: 12,
                items_gen: 19,
                request_id: ThumbnailRequestId::Registered(114),
                mtime: 7,
                file_size: 9,
                force_cache,
                pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Viewer(
                    pdf_owner.snapshot(),
                ),
                ..Default::default()
            };
            pdf_owner.advance();
            let (messages, done) =
                collect_protocol_messages(&mut request, Some(&catalog), Some(&cancel), 1);
            assert_eq!(done, 1);
            assert_eq!(messages.len(), 2);
            assert!(
                messages
                    .iter()
                    .all(|m| (m.request_id, m.input_seq, m.items_gen)
                        == (request.request_id, 12, 19))
            );
            assert!(matches!(
                messages[0].payload,
                ThumbMsgPayload::SourcePixels(_)
            ));
            assert!(messages[1].is_finalized());
            assert_eq!(
                *observed_policy.lock().unwrap(),
                Some(crate::pdf_loader::CancelWaitPolicy::HarvestOnCancel)
            );
            assert_eq!(cancel.load(Ordering::Relaxed), harvested);
            let observed_validity = observed_validity.lock().unwrap();
            let observed_validity = observed_validity.as_ref().expect("PDF dispatch observed");
            assert!(observed_validity.same_request(&request.pdf_render_validity));
            assert!(
                observed_validity.is_stale(),
                "worker must never refresh the ticket"
            );
            let row = catalog
                .load_one(&crate::grid_item::pdf_page_cache_key(0))
                .unwrap();
            assert_eq!(row.is_some(), force_cache);
            if let Some(row) = row {
                assert_eq!(row.mtime, 7);
                assert_eq!(row.file_size, 9);
                assert_eq!(row.layout_dims, Some((8000, 8000)));
            }
        }
    }

    fn collect_protocol_messages(
        request: &mut LoadRequest,
        catalog: Option<&Arc<crate::catalog::CatalogDb>>,
        cancel: Option<&Arc<AtomicBool>>,
        keep_end: usize,
    ) -> (Vec<ThumbMsg>, usize) {
        let cache = std::sync::RwLock::new(std::collections::HashMap::new());
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        process_load_request(
            request,
            &cache,
            &tx,
            catalog,
            64,
            75,
            64,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            &done,
            &stats,
            cancel,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(keep_end)),
            None,
            None,
            None,
            None,
            None,
        );
        (rx.try_iter().collect(), done.load(Ordering::Relaxed))
    }

    #[test]
    fn zip_and_folder_save_skip_and_resolve_cancel_keep_request_correlation() {
        use std::io::Write;
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("00-image.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([32, 64, 128, 255]))
            .save(&image)
            .unwrap();
        let archive = root.join("10-source.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        zip.start_file("page.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(&image).unwrap()).unwrap();
        zip.finish().unwrap();
        for folder in [false, true] {
            for (force_cache, keep_end) in [(false, 1), (true, 1), (false, 0)] {
                let cache_dir = tmp
                    .path()
                    .join(format!("cache-{folder}-{force_cache}-{keep_end}"));
                let catalog = Arc::new(crate::catalog::CatalogDb::open(&cache_dir, &root).unwrap());
                let key = if folder {
                    "folderthumb:library"
                } else {
                    "zipthumb:10-source.zip"
                };
                let mut request = LoadRequest {
                    path: if folder {
                        root.clone()
                    } else {
                        archive.clone()
                    },
                    resolve_override: Some(if folder {
                        ResolveStrategy::FolderRepresentative
                    } else {
                        ResolveStrategy::ZipFirstImage
                    }),
                    folder_thumb_sort: Some(SortOrder::Numeric),
                    folder_thumb_depth: 1,
                    cache_key_override: Some(key.to_owned()),
                    mtime: 7,
                    file_size: 9,
                    input_seq: 12,
                    items_gen: 19,
                    request_id: ThumbnailRequestId::Registered(110),
                    force_cache,
                    source_policy: LoadSourcePolicy::SourceOnly,
                    ..Default::default()
                };
                let (messages, done) =
                    collect_protocol_messages(&mut request, Some(&catalog), None, keep_end);
                assert_eq!(done, 1);
                assert!(
                    messages
                        .iter()
                        .all(|m| (m.request_id, m.input_seq, m.items_gen)
                            == (request.request_id, 12, 19))
                );
                if keep_end == 0 {
                    assert_eq!(messages.len(), 1);
                    assert!(messages[0].is_canceled());
                } else {
                    assert_eq!(messages.len(), 2);
                    assert!(matches!(
                        messages[0].payload,
                        ThumbMsgPayload::SourcePixels(_)
                    ));
                    assert!(messages[1].is_finalized());
                }
                assert_eq!(catalog.load_one(key).unwrap().is_some(), force_cache);
            }
        }
    }

    #[test]
    fn pdf_interrupted_worker_sends_one_correlated_cancellation() {
        let tmp = TempDir::new().unwrap();
        for token_canceled in [true, false] {
            let cancel = Arc::new(AtomicBool::new(token_canceled));
            // The false-token case proves Interrupted itself is cancellation,
            // independent of a token flip (e.g. context-epoch queue retirement).
            let _scope = (!token_canceled).then(|| {
                PdfRenderFixtureScope::install(PdfRenderFixture {
                    result: Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "context retired",
                    )),
                    cancel_on_reply: None,
                    observed_policy: Arc::new(Mutex::new(None)),
                    observed_validity: None,
                    observed_requests: None,
                })
            });
            let mut request = LoadRequest {
                path: tmp.path().join("never-rendered.pdf"),
                pdf_page: Some(0),
                input_seq: 12,
                items_gen: 19,
                request_id: ThumbnailRequestId::Registered(111),
                source_policy: LoadSourcePolicy::SourceOnly,
                ..Default::default()
            };
            let (messages, done) = collect_protocol_messages(&mut request, None, Some(&cancel), 1);
            assert_eq!(done, 1);
            assert_eq!(messages.len(), 1);
            assert!(messages[0].is_canceled());
            assert_eq!(
                (
                    messages[0].request_id,
                    messages[0].input_seq,
                    messages[0].items_gen
                ),
                (request.request_id, 12, 19)
            );
            assert_eq!(cancel.load(Ordering::Relaxed), token_canceled);
        }
    }

    #[test]
    fn cover_auto_epub_fallback_off_keeps_stage_one_base_row() {
        let data = crate::data_dir::TestDataDirGuard::new();
        for enabled in [false, true] {
            let root = data.path().join(if enabled { "on" } else { "off" });
            std::fs::create_dir_all(&root).unwrap();
            image::RgbImage::from_pixel(12, 8, image::Rgb([30_u8, 80, 170]))
                .save(root.join("cover.png"))
                .unwrap();
            let epub = root.join("updated.epub");
            std::fs::write(&epub, b"no converted generation").unwrap();
            let _unconverted = crate::pdf_loader::fail_epub_for_test(
                &epub,
                crate::pdf_loader::PdfReadError::NotConverted,
            );
            let base =
                folder_thumb_auto_cache_key_for_path(&root, false, SortOrder::Numeric, 3).unwrap();
            let fallback = LoadRequest {
                path: root.clone(),
                cache_key_override: Some(base.clone()),
                folder_thumb_sort: Some(SortOrder::Numeric),
                folder_thumb_depth: 3,
                folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
                source_policy: LoadSourcePolicy::SourceOnly,
                force_cache: true,
                ..Default::default()
            };
            let mut request = LoadRequest {
                path: epub,
                pdf_page: Some(0),
                pdf_stamp_policy: PdfStampPolicy::ResolveInWorker,
                cache_key_override: Some("folderthumb:root#pin:pdf|updated.epub||0|1|2".into()),
                source_policy: LoadSourcePolicy::SourceOnly,
                force_cache: true,
                epub_pin_fallback: Some(PinFallback::Automatic(Box::new(fallback))),
                ..Default::default()
            };
            request.set_auto_cover_crop(enabled.then(|| {
                crate::cover_auto_crop::AutoCropIdentity::new(
                    crate::settings::ReadingDirection::Rtl,
                )
            }));
            let pinned = cache_key_for_request(&request).unwrap().into_owned();
            let catalog = Arc::new(
                crate::catalog::CatalogDb::open(&data.path().join("cache"), &root).unwrap(),
            );
            let messages = run_cover_crop_request(&mut request, &catalog, None);
            assert!(messages.iter().any(|message| message.pixels().is_some()));
            let saved = if enabled { &pinned } else { &base };
            let absent = if enabled { &base } else { &pinned };
            assert_eq!(
                catalog.load_one(saved).unwrap().unwrap().source_dims,
                Some((12, 8))
            );
            assert!(catalog.load_one(absent).unwrap().is_none());
        }
    }

    #[test]
    fn epub_fallback_worker_uses_outer_request_correlation_and_completes_once() {
        let pdf_owner = crate::pdf_loader::PdfRenderEpochOwner::fresh();
        let tmp = TempDir::new().unwrap();
        let image = tmp.path().join("fallback.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([32, 64, 128, 255]))
            .save(&image)
            .unwrap();
        let fallback = LoadRequest {
            path: image,
            ..Default::default()
        };
        let mut request = LoadRequest {
            path: tmp.path().join("missing.epub"),
            pdf_stamp_policy: PdfStampPolicy::ResolveInWorker,
            epub_pin_fallback: Some(PinFallback::Automatic(Box::new(fallback))),
            input_seq: 12,
            items_gen: 19,
            pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Viewer(pdf_owner.snapshot()),
            priority: true,
            request_id: ThumbnailRequestId::Registered(112),
            ..Default::default()
        };
        let _unconverted = crate::pdf_loader::fail_epub_for_test(
            &request.path,
            crate::pdf_loader::PdfReadError::NotConverted,
        );
        let (messages, done) = collect_protocol_messages(&mut request, None, None, 1);
        assert_eq!(done, 1);
        assert_eq!(messages.len(), 2);
        assert!(matches!(
            messages[0].payload,
            ThumbMsgPayload::SourcePixels(_)
        ));
        assert!(messages[1].is_finalized());
        assert!(
            messages
                .iter()
                .all(|m| (m.request_id, m.input_seq, m.items_gen) == (request.request_id, 12, 19))
        );
    }

    #[cfg(windows)]
    #[test]
    fn raw_test_pending_cancellation_preserves_registered_request_id() {
        let executor = crate::raw::RawDevelopExecutor::new(1).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let ticket = executor.block_one_slot_for_test(started_tx, release_rx);
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let mut pending = RawThumbPending::for_test(ticket, tx, Arc::clone(&done), 19);
        assert_eq!(pending.request_id, ThumbnailRequestId::Standalone);
        pending.request_id = ThumbnailRequestId::Registered(113);
        pending.input_seq = 12;
        pending.cancel();
        let message = rx.try_recv().unwrap();
        assert!(message.is_canceled());
        assert_eq!(
            (message.request_id, message.input_seq, message.items_gen),
            (ThumbnailRequestId::Registered(113), 12, 19)
        );
        assert_eq!(done.load(Ordering::Relaxed), 1);
        assert!(rx.try_recv().is_err());
        release_tx.send(()).unwrap();
    }

    #[test]
    fn drive_cache_only_pins_resume_retained_rows_after_expiry_without_old_map() {
        use crate::catalog::{CatalogAccess, CatalogDeleteOperation};
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};
        for child_folder in [false, true] {
            let temp = TempDir::new().unwrap();
            let fixture = prepare_pdf_pin_fixture(&temp, 3);
            let bytes = fixture_webp();
            let key = if child_folder {
                save_pdf_pin_webp(&fixture, 3, &bytes)
            } else {
                "image#pin:current".to_owned()
            };
            let catalog = Arc::new(
                crate::catalog::CatalogDb::open(&fixture.cache_dir, &fixture.root).unwrap(),
            );
            if !child_folder {
                catalog
                    .save_thumb_bytes(
                        &key,
                        4,
                        5,
                        Some((8, 8)),
                        &bytes,
                        &CoverIdentity::Legacy,
                        crate::cover_auto_material::AutoMaterial::NotAutomatic,
                    )
                    .unwrap();
            }
            let mut stale = catalog.load_all().unwrap();
            let old = stale.get_mut(&key).unwrap();
            old.jpeg_data = b"stale invalid map bytes".to_vec();
            old.mtime = 9999;
            let map = std::sync::RwLock::new(stale);
            let pin = PinnedOnlyRequest {
                cache_key_prefix: key,
                seed_proof: None,
                source: FolderPinSource::File {
                    rel: if child_folder {
                        "01-child"
                    } else {
                        "never-decode.jpg"
                    }
                    .to_owned(),
                    kind: if child_folder {
                        FileKind::Folder
                    } else {
                        FileKind::Image
                    },
                },
            };
            let request = LoadRequest {
                path: fixture.root.clone(),
                request_id: ThumbnailRequestId::Registered(101),
                folder_thumb_sort: Some(SortOrder::Numeric),
                folder_thumb_depth: 3,
                source_policy: LoadSourcePolicy::CacheOnly,
                ..Default::default()
            };
            let deletion = CatalogAccess::for_cache_dir(&fixture.cache_dir)
                .begin_delete(CatalogDeleteOperation::OlderThan(365))
                .unwrap();
            deletion.retire_connections();
            assert_eq!(
                crate::catalog::delete_old_cache_under_delete(&fixture.cache_dir, 365).deleted,
                0
            );
            let (ready_tx, ready_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let pins = fixture.pin_db;
            let worker_catalog = Arc::clone(&catalog);
            let handle = std::thread::spawn(move || {
                let (tx, rx) = mpsc::channel();
                let done = Arc::new(AtomicUsize::new(0));
                ready_tx.send(()).unwrap();
                let hit = send_pinned_only_cached(
                    &request,
                    &pin,
                    &map,
                    &tx,
                    &done,
                    Some(&pins),
                    Some(&worker_catalog),
                    None,
                );
                done_tx
                    .send((
                        hit,
                        rx.try_iter().collect::<Vec<_>>(),
                        done.load(Ordering::Relaxed),
                    ))
                    .unwrap();
            });
            ready_rx.recv().unwrap();
            assert!(
                done_rx
                    .recv_timeout(std::time::Duration::from_millis(20))
                    .is_err()
            );
            drop(deletion);
            let (hit, messages, done) = done_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
            handle.join().unwrap();
            assert!(hit);
            assert_eq!(done, 1);
            assert!(messages.iter().any(|message| message.pixels().is_some()));
            assert!(
                messages
                    .iter()
                    .all(|message| message.request_id == ThumbnailRequestId::Registered(101))
            );
            if child_folder {
                assert!(matches!(
                    messages[0].payload,
                    ThumbMsgPayload::ProvisionalPixels(_)
                ));
                assert!(matches!(messages[1].payload, ThumbMsgPayload::Finalized));
                assert_eq!(messages.len(), 2);
            } else {
                assert!(matches!(messages[0].payload, ThumbMsgPayload::Pixels(_)));
                assert_eq!(messages.len(), 1);
            }
            assert!(catalog.is_retired());
        }
    }

    #[test]
    fn drive_cache_only_pins_do_not_resurrect_old_map_after_clear_or_cancel() {
        use crate::catalog::{CatalogAccess, CatalogDeleteOperation};
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};
        for child_folder in [false, true] {
            let temp = TempDir::new().unwrap();
            let fixture = prepare_pdf_pin_fixture(&temp, 3);
            let bytes = fixture_webp();
            let key = if child_folder {
                save_pdf_pin_webp(&fixture, 3, &bytes)
            } else {
                "image#pin:current".to_owned()
            };
            let catalog =
                crate::catalog::CatalogDb::open(&fixture.cache_dir, &fixture.root).unwrap();
            if !child_folder {
                catalog
                    .save_thumb_bytes(
                        &key,
                        4,
                        5,
                        Some((8, 8)),
                        &bytes,
                        &CoverIdentity::Legacy,
                        crate::cover_auto_material::AutoMaterial::NotAutomatic,
                    )
                    .unwrap();
            }
            let map = std::sync::RwLock::new(catalog.load_all().unwrap());
            let pin = PinnedOnlyRequest {
                cache_key_prefix: key,
                seed_proof: None,
                source: FolderPinSource::File {
                    rel: if child_folder {
                        "01-child"
                    } else {
                        "never-decode.jpg"
                    }
                    .to_owned(),
                    kind: if child_folder {
                        FileKind::Folder
                    } else {
                        FileKind::Image
                    },
                },
            };
            let request = LoadRequest {
                path: fixture.root.clone(),
                folder_thumb_sort: Some(SortOrder::Numeric),
                folder_thumb_depth: 3,
                source_policy: LoadSourcePolicy::CacheOnly,
                ..Default::default()
            };
            let deletion = CatalogAccess::for_cache_dir(&fixture.cache_dir)
                .begin_delete(CatalogDeleteOperation::All)
                .unwrap();
            deletion.retire_connections();
            let cancel = Arc::new(AtomicBool::new(true));
            let (tx, rx) = mpsc::channel();
            let done = Arc::new(AtomicUsize::new(0));
            assert!(!send_pinned_only_cached(
                &request,
                &pin,
                &map,
                &tx,
                &done,
                Some(&fixture.pin_db),
                Some(&catalog),
                Some(&cancel)
            ));
            assert_eq!(
                crate::catalog::delete_all_cache_under_delete(&fixture.cache_dir).deleted,
                1
            );
            drop(deletion);
            cancel.store(false, Ordering::Relaxed);
            assert!(!send_pinned_only_cached(
                &request,
                &pin,
                &map,
                &tx,
                &done,
                Some(&fixture.pin_db),
                Some(&catalog),
                Some(&cancel)
            ));
            assert!(rx.try_recv().is_err());
            assert_eq!(done.load(Ordering::Relaxed), 0);
            assert!(!crate::catalog::db_path_for(&fixture.cache_dir, &fixture.root).exists());
            // The user-created pin store remains intact after thumbnail cache deletion.
            assert!(fixture.pin_db.lookup(&fixture.child).is_some());
        }
    }

    #[test]
    fn thumbnail_message_payload_preserves_drive_miss_and_correlation() {
        let message = ThumbMsg::from_legacy_parts(
            7,
            None,
            ThumbLoadOrigin::DriveListChildMiss,
            false,
            None,
            None,
            None,
            false,
            false,
            12,
            19,
        );
        assert_eq!(
            (message.idx, message.input_seq, message.items_gen),
            (7, 12, 19)
        );
        assert_eq!(message.request_id, ThumbnailRequestId::Standalone);
        assert!(matches!(
            message.payload,
            ThumbMsgPayload::Failed {
                origin: ThumbLoadOrigin::DriveListChildMiss
            }
        ));
        for (canceled, finalized) in [(true, false), (false, true)] {
            let message = ThumbMsg::from_legacy_parts(
                7,
                None,
                ThumbLoadOrigin::SourceIntrinsic,
                false,
                None,
                None,
                None,
                canceled,
                finalized,
                12,
                19,
            );
            assert_eq!(message.is_canceled(), canceled);
            assert_eq!(message.is_finalized(), finalized);
            assert!(message.pixels().is_none());
        }
    }

    #[test]
    fn thumbnail_pixel_contracts_preserve_provenance_and_standalone_accessors() {
        for contract in 0..3 {
            // Deliberately use the same origin for every contract: origin must
            // not establish whether the producer will send another notification.
            let message = ThumbMsg::from_legacy_parts(
                7,
                Some(egui::ColorImage::new([2, 1], vec![egui::Color32::RED; 2])),
                ThumbLoadOrigin::SourceGenerated {
                    evaluated_display_px: 374,
                },
                false,
                None,
                Some((884, 444)),
                Some((2000, 1000)),
                false,
                false,
                12,
                19,
            )
            .with_request_id(ThumbnailRequestId::Registered(105));
            let message = match contract {
                0 => message,
                1 => message.source_pixels(),
                _ => message.provisional_pixels(),
            };
            assert_eq!(message.request_id, ThumbnailRequestId::Registered(105));
            assert_eq!(
                (message.idx, message.input_seq, message.items_gen),
                (7, 12, 19)
            );
            assert!(matches!(
                (&message.payload, contract),
                (ThumbMsgPayload::Pixels(_), 0)
                    | (ThumbMsgPayload::SourcePixels(_), 1)
                    | (ThumbMsgPayload::ProvisionalPixels(_), 2)
            ));
            assert!(!message.is_finalized() && !message.is_canceled());
            assert_eq!(message.pixels().unwrap().source_dims, Some((884, 444)));
            let pixels = message.into_pixels().unwrap();
            assert_eq!(pixels.layout_dims, Some((2000, 1000)));
            assert_eq!(pixels.image.resolution(), [2, 1]);
            assert_eq!(
                pixels.origin,
                ThumbLoadOrigin::SourceGenerated {
                    evaluated_display_px: 374
                }
            );
        }
    }

    #[test]
    fn source_save_omission_and_cache_hit_have_explicit_completion() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("image.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([32, 64, 128, 255]))
            .save(&path)
            .unwrap();
        let cache = std::sync::RwLock::new(std::collections::HashMap::new());
        let mut request = LoadRequest {
            path,
            mtime: 7,
            file_size: 9,
            request_id: ThumbnailRequestId::Registered(106),
            ..Default::default()
        };
        for cached in [false, true] {
            if cached {
                cache.write().unwrap().insert(
                    "image.png".to_owned(),
                    crate::catalog::CacheEntry {
                        auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                        cover: CoverIdentity::Legacy,
                        mtime: 7,
                        file_size: 9,
                        jpeg_data: fixture_webp(),
                        source_dims: Some((8, 8)),
                        layout_dims: None,
                        folder_provenance: None,
                        selection_proof: None,
                    },
                );
                request.request_id = ThumbnailRequestId::Registered(107);
                request.source_policy = LoadSourcePolicy::CacheOnly;
            }
            let (tx, rx) = mpsc::channel();
            let done = Arc::new(AtomicUsize::new(0));
            let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
            process_load_request(
                &mut request,
                &cache,
                &tx,
                None,
                64,
                75,
                64,
                make_decision(CachePolicy::Off, 25, 2_000_000),
                &done,
                &stats,
                None,
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(1)),
                None,
                None,
                None,
                None,
                None,
            );
            let messages: Vec<_> = rx.try_iter().collect();
            assert!(
                messages
                    .iter()
                    .all(|message| message.request_id == request.request_id)
            );
            assert_eq!(done.load(Ordering::Relaxed), 1);
            if cached {
                assert_eq!(messages.len(), 1);
                assert!(matches!(messages[0].payload, ThumbMsgPayload::Pixels(_)));
            } else {
                assert_eq!(messages.len(), 2);
                assert!(matches!(
                    messages[0].payload,
                    ThumbMsgPayload::SourcePixels(_)
                ));
                assert!(matches!(messages[1].payload, ThumbMsgPayload::Finalized));
            }
        }
    }

    #[test]
    fn drive_child_validation_confirms_seed_or_sends_terminal_replacement() {
        let tmp = TempDir::new().unwrap();
        let fixture = prepare_pdf_pin_fixture(&tmp, 3);
        let key = save_pdf_pin_webp(&fixture, 3, &fixture_webp());
        let catalog = crate::catalog::CatalogDb::open(&fixture.cache_dir, &fixture.root).unwrap();
        let preview = catalog.load_one(&key).unwrap().unwrap();
        let request = LoadRequest {
            path: fixture.root.clone(),
            folder_thumb_sort: Some(SortOrder::Numeric),
            folder_thumb_depth: 3,
            request_id: ThumbnailRequestId::Registered(108),
            ..Default::default()
        };
        for same in [true, false] {
            let mut seed = preview.clone();
            if !same {
                seed.source_dims = Some((1, 1));
            }
            let (tx, rx) = mpsc::channel();
            let done = Arc::new(AtomicUsize::new(0));
            assert!(send_pinned_child_folder_cached(
                &request,
                "01-child",
                Some(&seed),
                &tx,
                &done,
                Some(&fixture.pin_db),
                Some(&catalog),
                None,
            ));
            let message = rx.try_recv().unwrap();
            assert_eq!(message.request_id, request.request_id);
            assert_eq!(done.load(Ordering::Relaxed), 1);
            if same {
                assert!(matches!(message.payload, ThumbMsgPayload::Finalized));
            } else {
                assert!(matches!(message.payload, ThumbMsgPayload::Pixels(_)));
                assert_eq!(message.pixels().unwrap().source_dims, Some((8, 8)));
            }
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    #[should_panic(expected = "cancellation and finalization are exclusive")]
    fn thumbnail_message_payload_rejects_invalid_terminal_combination() {
        let _ = ThumbMsg::from_legacy_parts(
            0,
            None,
            ThumbLoadOrigin::SourceIntrinsic,
            false,
            None,
            None,
            None,
            true,
            true,
            0,
            0,
        );
    }

    #[test]
    fn audio_thumbnail_handler_reports_one_terminal_without_display_stamp_identity() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("song.mp3");
        std::fs::write(&path, b"not an ID3 tag").unwrap();
        let cache_dir = temp.path().join("cache");
        let admission = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit();
        for canceled in [false, true] {
            let mut request = LoadRequest {
                path: path.clone(),
                // A bookmark creation date or unknown history stamp is unrelated to source metadata.
                request_id: ThumbnailRequestId::Registered(102),
                mtime: 123,
                file_size: 0,
                input_seq: 12,
                items_gen: 19,
                raw_source: LoadRequestSource::AudioThumbnail(AudioThumbnailRequest {
                    sidecar: None,
                    cache_dir: cache_dir.clone(),
                    admission,
                }),
                ..Default::default()
            };
            let cache = std::sync::RwLock::new(std::collections::HashMap::new());
            let (tx, rx) = mpsc::channel();
            let done = Arc::new(AtomicUsize::new(0));
            let cancel = Arc::new(AtomicBool::new(canceled));
            let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
            process_load_request(
                &mut request,
                &cache,
                &tx,
                None,
                64,
                75,
                64,
                make_decision(CachePolicy::Off, 25, 2_000_000),
                &done,
                &stats,
                Some(&cancel),
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(1)),
                None,
                None,
                None,
                None,
                None,
            );
            let message = rx.try_recv().unwrap();
            assert_eq!(message.request_id, request.request_id);
            assert_eq!((message.input_seq, message.items_gen), (12, 19));
            assert!(if canceled {
                matches!(message.payload, ThumbMsgPayload::Canceled)
            } else {
                matches!(message.payload, ThumbMsgPayload::NoArt)
            });
            assert_eq!(done.load(Ordering::Relaxed), 1);
            assert!(
                rx.try_recv().is_err(),
                "No duplicate finalized/canceled result"
            );
        }
    }

    #[test]
    fn audio_thumbnail_handler_uses_fresh_source_for_bookmark_and_unknown_history_stamps() {
        use image::ImageEncoder;
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("song.mp3");
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[40, 90, 160], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut picture = b"\x00image/png\x00\x03\x00".to_vec();
        picture.extend(png);
        let mut frame = b"APIC".to_vec();
        frame.extend((picture.len() as u32).to_be_bytes());
        frame.extend([0, 0]);
        frame.extend(picture);
        let size = frame.len() as u32;
        let mut tag = b"ID3\x03\x00\x00".to_vec();
        tag.extend([
            (size >> 21) as u8 & 127,
            (size >> 14) as u8 & 127,
            (size >> 7) as u8 & 127,
            size as u8 & 127,
        ]);
        tag.extend(frame);
        std::fs::write(&path, tag).unwrap();
        let cache_dir = temp.path().join("cache");
        let admission = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit();
        for (idx, display_stamp) in [(0, 1_234_567), (1, 2_345_678), (2, 0)] {
            let mut request = LoadRequest {
                idx,
                request_id: ThumbnailRequestId::Registered(103 + idx as u64),
                path: path.clone(),
                mtime: display_stamp,
                file_size: 0,
                input_seq: 12,
                items_gen: 19,
                raw_source: LoadRequestSource::AudioThumbnail(AudioThumbnailRequest {
                    sidecar: None,
                    cache_dir: cache_dir.clone(),
                    admission,
                }),
                ..Default::default()
            };
            let cache = std::sync::RwLock::new(std::collections::HashMap::new());
            let (tx, rx) = mpsc::channel();
            let done = Arc::new(AtomicUsize::new(0));
            let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
            process_load_request(
                &mut request,
                &cache,
                &tx,
                None,
                64,
                75,
                64,
                make_decision(CachePolicy::Off, 25, 2_000_000),
                &done,
                &stats,
                None,
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(3)),
                None,
                None,
                None,
                None,
                None,
            );
            let message = rx.try_recv().unwrap();
            assert_eq!(message.idx, idx);
            assert_eq!(message.request_id, request.request_id);
            assert!(matches!(message.payload, ThumbMsgPayload::Pixels(_)));
            let pixels = message
                .into_pixels()
                .expect("the source art is independent of display/ordering metadata");
            assert_eq!(pixels.source_dims, Some((1, 1)));
            assert_eq!(done.load(Ordering::Relaxed), 1);
            assert!(
                rx.try_recv().is_err(),
                "one completed result per bookmark/history request"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn late_old_raw_completion_cannot_remove_new_same_idx_submission() {
        let executor = crate::raw::RawDevelopExecutor::new(1).unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (old_ticket, old_result) =
            executor.block_one_slot_with_result_for_test(started_tx, release_rx);
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let (tx, _rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let mut map = crate::items_generation_cache::ItemsGenerationMap::new("raw_overlap_test");
        map.set_items_generation(1);
        let old = RawThumbPending::for_test(old_ticket, tx.clone(), Arc::clone(&done), 1);
        let old_id = old.submission_id;
        map.insert(0, old);
        map.set_items_generation(2);
        let (result_tx, _result_rx) = mpsc::channel();
        let new_ticket = executor.submit_thumbnail_half(
            crate::raw::RawOwnedSource::Path(PathBuf::from("vendor/raw-samples/1018.cr2")),
            crate::raw::RawPriority::Normal,
            result_tx,
        );
        let new = RawThumbPending::for_test(new_ticket, tx, done, 2);
        let new_id = new.submission_id;
        map.insert(0, new);
        release_tx.send(()).unwrap();
        old_result
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
            .unwrap();
        // This is the old completion callback after the newer submission exists.
        assert!(take_matching_raw_thumb_pending(&mut map, 0, old_id).is_none());
        assert_eq!(map.get(&0).unwrap().submission_id, new_id);
        let current = take_matching_raw_thumb_pending(&mut map, 0, new_id).unwrap();
        current.ticket.cancel();
    }

    #[cfg(windows)]
    fn raw_thumb_request(
        path: &Path,
        zip_entry: Option<&str>,
        cache_map: &std::sync::RwLock<
            std::collections::HashMap<String, crate::catalog::CacheEntry>,
        >,
        tx: &mpsc::Sender<ThumbMsg>,
        catalog: Option<&Arc<crate::catalog::CatalogDb>>,
        gen_done: &Arc<AtomicUsize>,
        stats: &Arc<Mutex<crate::stats::ThumbStats>>,
        handoff: &RawThumbHandoff,
        pdf_render_validity: crate::pdf_loader::PdfRenderValidity,
    ) {
        let metadata = std::fs::metadata(path).unwrap();
        let mut request = LoadRequest {
            idx: 0,
            path: path.to_owned(),
            request_id: ThumbnailRequestId::Registered(104),
            zip_entry: zip_entry.map(str::to_owned),
            mtime: 123,
            file_size: metadata.len() as i64,
            priority: true,
            input_seq: 7,
            items_gen: 1,
            force_cache: catalog.is_some(),
            source_policy: LoadSourcePolicy::SourceOnly,
            pdf_render_validity,
            ..Default::default()
        };
        process_load_request(
            &mut request,
            cache_map,
            tx,
            catalog,
            512,
            75,
            2048,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            gen_done,
            stats,
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            Some(handoff),
        );
    }

    #[cfg(windows)]
    #[test]
    fn raw_half_handoff_releases_executor_slot_then_sends_both_signals_and_gen_done() {
        let path = PathBuf::from("vendor/raw-samples/1018.cr2");
        assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let tmp = TempDir::new().unwrap();
        let catalog = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
        let (tx, rx) = mpsc::channel();
        let gen_done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        let queue: Arc<crate::app::NotifyQueue> =
            Arc::new((Mutex::new(Vec::new()), std::sync::Condvar::new()));
        let tickets = Arc::new(Mutex::new(
            crate::items_generation_cache::ItemsGenerationMap::new("raw_thumb_test"),
        ));
        tickets.lock().unwrap().set_items_generation(1);
        let handoff = RawThumbHandoff::Local(RawThumbLocalHandoff {
            executor: Arc::clone(&executor),
            queue: Arc::clone(&queue),
            tickets: Arc::clone(&tickets),
        });
        let mut pdf_owner = crate::pdf_loader::PdfRenderEpochOwner::fresh();
        let pdf_render_validity =
            crate::pdf_loader::PdfRenderValidity::Viewer(pdf_owner.snapshot());
        pdf_owner.advance();
        raw_thumb_request(
            &path,
            None,
            &cache_map,
            &tx,
            Some(&catalog),
            &gen_done,
            &stats,
            &handoff,
            pdf_render_validity.clone(),
        );
        assert!(rx.try_recv().is_err(), "submit must send no ThumbMsg");
        assert_eq!(gen_done.load(Ordering::Relaxed), 0);
        let (lock, wake) = &*queue;
        let mut queued = lock.lock().unwrap();
        while queued.is_empty() {
            let (next, timeout) = wake
                .wait_timeout(queued, std::time::Duration::from_secs(180))
                .unwrap();
            assert!(
                !timeout.timed_out(),
                "RAW half completion did not enqueue follow-up"
            );
            queued = next;
        }
        let mut followup = queued.pop().unwrap();
        drop(queued);
        assert_eq!(followup.request_id, ThumbnailRequestId::Registered(104));
        assert!(
            followup
                .pdf_render_validity
                .same_request(&pdf_render_validity)
        );
        assert!(followup.pdf_render_validity.is_stale());
        assert!(matches!(
            followup.raw_source,
            LoadRequestSource::RawHalfDeveloped { .. }
        ));
        assert_eq!(
            executor.running_jobs_for_test(),
            0,
            "executor slot must be free before resize/cache"
        );
        assert!(!tickets.lock().unwrap().contains_key(&0));
        process_load_request(
            &mut followup,
            &cache_map,
            &tx,
            Some(&catalog),
            512,
            75,
            2048,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            &gen_done,
            &stats,
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            None,
        );
        let display = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let finalized = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(display.request_id, ThumbnailRequestId::Registered(104));
        assert_eq!(finalized.request_id, display.request_id);
        assert!(matches!(display.payload, ThumbMsgPayload::SourcePixels(_)));
        assert!(display.pixels().is_some() && !display.is_finalized() && !display.is_canceled());
        assert!(
            finalized.pixels().is_none() && finalized.is_finalized() && !finalized.is_canceled()
        );
        let developed = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(&path))
            .unwrap()
            .developed_dims;
        assert_eq!(
            display.pixels().and_then(|pixels| pixels.source_dims),
            Some((developed[0], developed[1]))
        );
        assert_eq!(gen_done.load(Ordering::Relaxed), 1);
        let cover = CoverIdentity::Page(crate::adjustment_db::normalize_path(&path));
        assert_eq!(display.pixels().unwrap().cover, cover);
        assert_eq!(catalog.load_one("1018.cr2").unwrap().unwrap().cover, cover);
        assert_eq!(cache_map.read().unwrap()["1018.cr2"].cover, cover);
        let stats = stats.lock().unwrap();
        assert_eq!(stats.count_raw, 1);
        assert_eq!(stats.count_wic, 0);
        assert_eq!(stats.count_susie, 0);
    }

    #[cfg(windows)]
    #[test]
    fn raw_half_offscreen_defers_once_without_executor_submission_but_small_preview_loads() {
        let path = PathBuf::from("vendor/raw-samples/5424.orf");
        assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        for display_px in [256, 128] {
            let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
            let queue: Arc<crate::app::NotifyQueue> =
                Arc::new((Mutex::new(Vec::new()), std::sync::Condvar::new()));
            let tickets = Arc::new(Mutex::new(
                crate::items_generation_cache::ItemsGenerationMap::new("raw_deferred_test"),
            ));
            tickets.lock().unwrap().set_items_generation(7);
            let handoff = RawThumbHandoff::Local(RawThumbLocalHandoff {
                executor: Arc::clone(&executor),
                queue: Arc::clone(&queue),
                tickets: Arc::clone(&tickets),
            });
            let mut request = LoadRequest {
                path: path.clone(),
                idx: 3,
                request_id: ThumbnailRequestId::Registered(104),
                items_gen: 7,
                input_seq: 9,
                priority: false,
                source_policy: LoadSourcePolicy::SourceOnly,
                ..Default::default()
            };
            let (tx, rx) = mpsc::channel();
            let done = Arc::new(AtomicUsize::new(0));
            process_load_request(
                &mut request,
                &std::sync::RwLock::new(std::collections::HashMap::new()),
                &tx,
                None,
                512,
                75,
                display_px,
                CacheDecision::without_thumbnail(),
                &done,
                &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
                None,
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(8)),
                None,
                None,
                None,
                None,
                Some(&handoff),
            );
            let messages = rx.try_iter().collect::<Vec<_>>();
            if display_px == 256 {
                assert_eq!(messages.len(), 1);
                assert!(matches!(
                    messages[0].payload,
                    ThumbMsgPayload::AwaitingForeground { display_px: 256 }
                ));
            } else {
                assert_eq!(messages.len(), 2);
                assert!(matches!(
                    messages[0].payload,
                    ThumbMsgPayload::SourcePixels(_)
                ));
                assert!(matches!(messages[1].payload, ThumbMsgPayload::Finalized));
            }
            for message in messages {
                assert_eq!(message.idx, 3);
                assert_eq!(message.request_id, request.request_id);
                assert_eq!(message.items_gen, 7);
                assert_eq!(message.input_seq, 9);
            }
            assert_eq!(done.load(Ordering::Relaxed), 1);
            assert_eq!(executor.running_jobs_for_test(), 0);
            assert_eq!(executor.waiting_jobs_for_test(), 0);
            assert!(!tickets.lock().unwrap().contains_key(&3));
            assert!(
                queue.0.lock().unwrap().is_empty(),
                "no half follow-up may be queued"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn remote_cr2_preview_is_available_from_zip_bytes() {
        use std::io::Write;

        let path = Path::new("vendor/raw-samples/1018.cr2");
        assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let bytes = std::fs::read(path).unwrap();
        let path_preview = crate::raw::raw_decoder::preview(crate::raw::RawSource::Path(path))
            .expect("path preview");
        let bytes_preview = crate::raw::raw_decoder::preview(crate::raw::RawSource::Bytes(&bytes))
            .expect("ZIP bytes preview");
        assert_eq!(
            (path_preview.image.width(), path_preview.image.height()),
            (bytes_preview.image.width(), bytes_preview.image.height())
        );
        let temp = TempDir::new().unwrap();
        let archive = temp.path().join("book.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        writer
            .start_file("chapter/page.cr2", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        let first = crate::zip_loader::read_first_image_bytes(&archive).unwrap();
        assert_eq!(first.0, "chapter/page.cr2");
        assert_eq!(first.1, bytes);
        let metadata = std::fs::metadata(&archive).unwrap();
        let mut request = LoadRequest {
            path: archive,
            mtime: crate::ui_helpers::mtime_secs(&metadata),
            file_size: metadata.len() as i64,
            source_policy: LoadSourcePolicy::SourceOnly,
            cache_key_override: Some("zipthumb:book.zip".to_owned()),
            ..Default::default()
        };
        assert!(matches!(
            remote_raw_thumbnail_requirement(&request, None),
            RemoteRawThumbRequirement::PreviewAvailable
        ));
        let cache_map = Arc::new(std::sync::RwLock::new(std::collections::HashMap::new()));
        let (tx, rx) = mpsc::channel();
        let (raw_unavailable_tx, raw_unavailable_rx) = mpsc::channel();
        let raw_handoff = RawThumbHandoff::RemotePreviewOnly(raw_unavailable_tx);
        let done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        process_load_request(
            &mut request,
            &cache_map,
            &tx,
            None,
            2048,
            80,
            2048,
            CacheDecision::without_thumbnail(),
            &done,
            &stats,
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(usize::MAX)),
            None,
            None,
            None,
            None,
            Some(&raw_handoff),
        );
        assert!(raw_unavailable_rx.try_recv().is_err());
        drop(tx);
        assert!(rx.into_iter().any(|message| message.pixels().is_some()));
    }

    #[cfg(windows)]
    #[test]
    fn zip_raw_thumbnail_uses_libraw_preview_and_developed_dimensions() {
        use std::io::Write;
        let source = Path::new("vendor/raw-samples/885.dng");
        assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let bytes = std::fs::read(source).unwrap();
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes))
            .unwrap()
            .developed_dims;
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("pages.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        writer
            .start_file("chapter/page.dng", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
        let portrait = std::fs::read("vendor/raw-samples/1230.cr2").unwrap();
        writer
            .start_file(
                "chapter/portrait.cr2",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.write_all(&portrait).unwrap();
        writer.finish().unwrap();
        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        let queue = Arc::new((Mutex::new(Vec::new()), std::sync::Condvar::new()));
        let tickets = Arc::new(Mutex::new(
            crate::items_generation_cache::ItemsGenerationMap::new("zip_raw_thumb_test"),
        ));
        tickets.lock().unwrap().set_items_generation(1);
        let handoff = RawThumbHandoff::Local(RawThumbLocalHandoff {
            executor,
            queue: Arc::clone(&queue),
            tickets,
        });
        let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
        let (tx, rx) = mpsc::channel();
        let gen_done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        raw_thumb_request(
            &path,
            Some("chapter/page.dng"),
            &cache_map,
            &tx,
            None,
            &gen_done,
            &stats,
            &handoff,
            crate::pdf_loader::PdfRenderValidity::Unscoped,
        );
        let display = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(display.pixels().is_some() && !display.is_canceled());
        assert_eq!(
            display.pixels().and_then(|pixels| pixels.source_dims),
            Some((dims[0], dims[1]))
        );
        let finalized = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(finalized.is_finalized());
        assert_eq!(display.request_id, ThumbnailRequestId::Registered(104));
        assert_eq!(finalized.request_id, display.request_id);
        assert!(matches!(display.payload, ThumbMsgPayload::SourcePixels(_)));
        assert!(
            queue.0.lock().unwrap().is_empty(),
            "sufficient preview must not queue development"
        );
        assert_eq!(stats.lock().unwrap().count_raw, 1);
        assert_eq!(gen_done.load(Ordering::Relaxed), 1);
        for (idx, strategy, prefix) in [
            (1, ResolveStrategy::ZipFirstImage, None),
            (2, ResolveStrategy::ZipDirRepresentative, Some("chapter/")),
        ] {
            let mut request = LoadRequest {
                idx,
                path: path.clone(),
                zip_dir_prefix: prefix.map(str::to_owned),
                resolve_override: Some(strategy),
                cache_key_override: Some(format!("zipthumb:{idx}")),
                priority: true,
                items_gen: 1,
                source_policy: LoadSourcePolicy::SourceOnly,
                ..Default::default()
            };
            process_load_request(
                &mut request,
                &cache_map,
                &tx,
                None,
                512,
                75,
                2048,
                make_decision(CachePolicy::Off, 25, 2_000_000),
                &gen_done,
                &stats,
                None,
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(3)),
                None,
                None,
                None,
                None,
                Some(&handoff),
            );
            let display = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            assert_eq!(display.idx, idx);
            assert!(display.pixels().is_some() && !display.is_canceled());
            assert_eq!(
                display.pixels().and_then(|pixels| pixels.source_dims),
                Some((dims[0], dims[1]))
            );
            assert!(
                rx.recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap()
                    .is_finalized()
            );
        }
        assert_eq!(stats.lock().unwrap().count_raw, 3);
        assert_eq!(gen_done.load(Ordering::Relaxed), 3);
        let portrait_dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&portrait))
            .unwrap()
            .developed_dims;
        let mut portrait_request = LoadRequest {
            idx: 3,
            path,
            zip_entry: Some("chapter/portrait.cr2".to_owned()),
            priority: true,
            items_gen: 1,
            source_policy: LoadSourcePolicy::SourceOnly,
            ..Default::default()
        };
        process_load_request(
            &mut portrait_request,
            &cache_map,
            &tx,
            None,
            512,
            75,
            512,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            &gen_done,
            &stats,
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(4)),
            None,
            None,
            None,
            None,
            Some(&handoff),
        );
        let display = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(
            display.pixels().and_then(|pixels| pixels.source_dims),
            Some((portrait_dims[0], portrait_dims[1]))
        );
        let image = display.into_pixels().unwrap().image;
        assert!(
            image.resolution()[1] > image.resolution()[0],
            "LibRaw flip 5 keeps portrait orientation"
        );
        assert!(
            rx.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .is_finalized()
        );
        assert_eq!(stats.lock().unwrap().count_raw, 4);
        assert_eq!(gen_done.load(Ordering::Relaxed), 4);
    }

    #[cfg(windows)]
    #[test]
    fn raw_half_ticket_exiting_keep_or_context_cancels_and_clears_requested() {
        let path = PathBuf::from("vendor/raw-samples/1018.cr2");
        assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        for context_exit in [false, true] {
            let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let _blocker = executor.block_one_slot_for_test(started_tx, release_rx);
            started_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            let queue: Arc<crate::app::NotifyQueue> =
                Arc::new((Mutex::new(Vec::new()), std::sync::Condvar::new()));
            let tickets = Arc::new(Mutex::new(
                crate::items_generation_cache::ItemsGenerationMap::new("raw_thumb_cancel_test"),
            ));
            tickets.lock().unwrap().set_items_generation(1);
            let handoff = RawThumbHandoff::Local(RawThumbLocalHandoff {
                executor: Arc::clone(&executor),
                queue,
                tickets: Arc::clone(&tickets),
            });
            let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
            let (tx, rx) = mpsc::channel();
            let gen_done = Arc::new(AtomicUsize::new(0));
            let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
            raw_thumb_request(
                &path,
                None,
                &cache_map,
                &tx,
                None,
                &gen_done,
                &stats,
                &handoff,
                crate::pdf_loader::PdfRenderValidity::Unscoped,
            );
            executor.wait_for_queued_job_for_test();
            assert!(tickets.lock().unwrap().contains_key(&0));
            assert!(rx.try_recv().is_err());
            if context_exit {
                cancel_raw_thumb_tickets(&tickets);
            } else {
                cancel_raw_thumb_tickets_outside_keep(&tickets, &std::collections::HashSet::new());
            }
            let canceled = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            assert!(
                canceled.is_canceled() && !canceled.is_finalized() && canceled.pixels().is_none()
            );
            assert_eq!(canceled.idx, 0);
            assert_eq!(canceled.request_id, ThumbnailRequestId::Registered(104));
            assert_eq!(gen_done.load(Ordering::Relaxed), 1);
            assert!(!tickets.lock().unwrap().contains_key(&0));
            release_tx.send(()).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn cache_thumbnail_decode_honors_the_idle_stop_flag() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("picture.png");
        image::RgbImage::new(4, 3).save(&path).unwrap();
        let executor = crate::raw::RawDevelopExecutor::new(1).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        assert!(decode_cache_thumbnail(&path, 64, &executor, Some(&stop)).is_some());
        stop.store(true, Ordering::Release);
        assert!(decode_cache_thumbnail(&path, 64, &executor, Some(&stop)).is_none());
        assert!(decode_cache_thumbnail(&path, 64, &executor, None).is_some());
    }

    #[test]
    fn raw_sidecar_and_cache_creator_use_libraw_for_path_and_zip() {
        use std::io::Write;

        let cr2 = PathBuf::from("vendor/raw-samples/1018.cr2");
        let dng = PathBuf::from("vendor/raw-samples/885.dng");
        assert!(
            cr2.is_file() && dng.is_file(),
            "Run .\\scripts\\setup-raw-samples.ps1"
        );
        let executor = crate::raw::RawDevelopExecutor::new(1).unwrap();
        let cr2_info = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(&cr2)).unwrap();
        let expected_dims = (cr2_info.developed_dims[0], cr2_info.developed_dims[1]);
        let sidecar = decode_image_for_thumb(&cr2, 2048, &executor, None)
            .unwrap()
            .unwrap();
        assert!(sidecar.resolution()[0].max(sidecar.resolution()[1]) <= 2048);
        assert!(
            sidecar.resolution()[0].max(sidecar.resolution()[1]) > 1536,
            "the small CR2 preview must not win"
        );

        let temp = TempDir::new().unwrap();
        let misleading = temp.path().join("misleading.dng");
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(2, 2))
            .save_with_format(&misleading, image::ImageFormat::Png)
            .unwrap();
        assert!(decode_image_for_thumb(&misleading, 512, &executor, None).is_err());
        let catalog = crate::catalog::CatalogDb::open(temp.path(), temp.path()).unwrap();
        assert!(build_and_save_one(&cr2, &catalog, 11, 12, 2048, 75, &executor, None).is_some());
        assert_eq!(
            catalog.load_one("1018.cr2").unwrap().unwrap().cover,
            CoverIdentity::Page(crate::adjustment_db::normalize_path(&cr2))
        );
        assert_eq!(
            catalog.load_one("1018.cr2").unwrap().unwrap().source_dims,
            Some(expected_dims)
        );

        let zip_path = temp.path().join("pages.zip");
        let bytes = std::fs::read(&dng).unwrap();
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        writer
            .start_file("page.dng", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
        writer.finish().unwrap();
        let dng_dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes))
            .unwrap()
            .developed_dims;
        assert!(
            build_and_save_one_zip(&zip_path, "page.dng", &catalog, 13, 14, 512, 75, &executor,)
                .is_some()
        );
        assert_eq!(
            catalog.load_one("page.dng").unwrap().unwrap().source_dims,
            Some((dng_dims[0], dng_dims[1])),
        );
        assert_eq!(
            catalog.load_one("page.dng").unwrap().unwrap().cover,
            CoverIdentity::Page(crate::adjustment_db::zip_entry_key(&zip_path, "page.dng"))
        );
    }

    #[test]
    fn edit_preview_origin_is_cache_final_and_requires_the_exact_epoch() {
        let origin = ThumbLoadOrigin::EditPreviewCache { epoch: 7 };
        assert!(origin.from_cache());
        assert!(origin.blocks_idle_upgrade());
        assert!(origin.matches_edit_preview_epoch(Some(7)));
        assert!(!origin.matches_edit_preview_epoch(Some(8)));
        assert!(!origin.matches_edit_preview_epoch(None));
        assert!(ThumbLoadOrigin::FinalCache.matches_edit_preview_epoch(None));
    }

    #[test]
    fn foreground_thumbnail_requests_do_not_need_a_widened_worker_bbox() {
        assert!(!thumbnail_request_in_keep(false, false, 5_000, 2, 8));
        assert!(!thumbnail_request_in_keep(true, false, 5_000, 2, 8));
        assert!(thumbnail_request_in_keep(true, true, 5_000, 2, 8));
        assert!(thumbnail_request_in_keep(false, false, 4, 2, 8));
    }

    #[test]
    fn unmeasured_time_is_all_of_it_when_nothing_was_timed() {
        assert_eq!(ThumbLoadPhases::default().unaccounted_ms(12.5), 12.5);
    }

    #[test]
    fn unmeasured_time_is_what_the_named_phases_left_behind() {
        let phases = ThumbLoadPhases {
            decode_ms: 2.0,
            display_ms: 3.0,
            cache_encode_ms: 1.0,
            ..ThumbLoadPhases::default()
        };

        assert_eq!(phases.unaccounted_ms(10.0), 4.0);
    }

    #[test]
    fn raw_async_decode_is_outside_the_thumbnail_worker_span() {
        let phases = ThumbLoadPhases {
            decode_ms: 1.0,
            raw_async_decode_ms: Some(500.0),
            orientation_ms: 0.5,
            display_ms: 5.0,
            ..ThumbLoadPhases::default()
        };
        assert_eq!(phases.disjoint_total_ms(), 6.0);
        assert_eq!(phases.unaccounted_ms(10.0), 4.0);
        assert_eq!(
            phases.unaccounted_ms(10.0),
            ThumbLoadPhases {
                raw_async_decode_ms: None,
                ..phases
            }
            .unaccounted_ms(10.0)
        );
    }

    #[test]
    fn raw_async_decode_still_drives_cache_policy_and_load_statistics() {
        let tmp = TempDir::new().unwrap();
        let catalog = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
        let (tx, rx) = mpsc::channel();
        let gen_done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        let mut request = LoadRequest {
            path: tmp.path().join("half.cr2"),
            file_size: 1, // Below the size heuristic; only decode time should trigger cache.
            priority: true,
            source_policy: LoadSourcePolicy::SourceOnly,
            raw_source: LoadRequestSource::RawHalfDeveloped {
                image: image::DynamicImage::new_rgb8(8, 8),
                developed_dims: [16, 16],
                decode_ms: 500.0,
                folder_selection_proof: None,
            },
            ..Default::default()
        };
        process_load_request(
            &mut request,
            &cache_map,
            &tx,
            Some(&catalog),
            32,
            75,
            32,
            make_decision(CachePolicy::Auto, 250, 2_000_000),
            &gen_done,
            &stats,
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            None,
        );
        let display = rx.try_recv().unwrap();
        let finalized = rx.try_recv().unwrap();
        assert!(display.pixels().is_some() && !display.is_finalized());
        assert!(finalized.is_finalized() && !finalized.is_canceled());
        assert_eq!(gen_done.load(Ordering::Relaxed), 1);
        assert!(catalog.load_one("half.cr2").unwrap().is_some());
        let stats = stats.lock().unwrap();
        assert_eq!(stats.count_raw, 1);
        assert!(stats.time_raw >= 500.0);
    }

    /// これが落ちたら、`decode_ms` の内側にある区間が合計へ入っている。
    /// 二重に引かれると「名前の付いていない時間」が消え、計装そのものが嘘になる。
    #[test]
    fn phases_nested_inside_decode_do_not_shrink_the_unmeasured_time() {
        let outer_only = ThumbLoadPhases {
            decode_ms: 10.0,
            display_ms: 4.0,
            ..ThumbLoadPhases::default()
        };
        let with_breakdown = ThumbLoadPhases {
            render_ms: Some(8.0),
            orientation_ms: 1.0,
            ..outer_only
        };

        assert_eq!(with_breakdown.unaccounted_ms(20.0), 6.0);
        assert_eq!(
            with_breakdown.unaccounted_ms(20.0),
            outer_only.unaccounted_ms(20.0)
        );
    }

    #[test]
    fn unmeasured_time_never_goes_negative() {
        let phases = ThumbLoadPhases {
            decode_ms: 3.0,
            display_ms: 4.0,
            ..ThumbLoadPhases::default()
        };

        assert_eq!(phases.unaccounted_ms(5.0), 0.0);
    }

    #[test]
    fn known_stall_candidates_shrink_unaccounted_without_double_counting_prefill() {
        let timing = |ms| crate::perf::stall::Timing { ms, cycles: 10 };
        let phases = ThumbLoadPhases {
            decode_ms: 20.0,
            offer_raster: timing(5.0),
            prefill_db: timing(4.0),
            stats: timing(1.0),
            normal_log: timing(800.0),
            perf_log: timing(2.0),
            ..ThumbLoadPhases::default()
        };
        assert_eq!(phases.disjoint_total_ms(), 828.0);
        assert_eq!(phases.unaccounted_ms(830.0), 2.0);
    }

    #[cfg(windows)]
    fn create_dir_link(target: &Path, link: &Path) -> bool {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
    }

    #[cfg(unix)]
    fn create_dir_link(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[test]
    fn relative_page_thumbnail_decoder_is_not_called_after_ancestor_swap() {
        let temp = tempfile::tempdir().unwrap();
        let album = temp.path().join("album");
        let chapter = album.join("chapter");
        let parked = album.join("chapter-safe");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(chapter.join("page.jpg"), b"inside").unwrap();
        std::fs::write(outside.join("page.jpg"), b"outside-secret").unwrap();
        let crate::book_bookmarks::RelativePagePathResolution::Existing(provenance) =
            crate::book_bookmarks::resolve_relative_page_path(&album, "chapter/page.jpg")
        else {
            panic!("safe page should materialize");
        };

        std::fs::rename(&chapter, &parked).unwrap();
        if !create_dir_link(&outside, &chapter) {
            return;
        }
        let decoder_called = std::sync::atomic::AtomicBool::new(false);
        let result = with_verified_relative_page_bytes(&provenance, |_| {
            decoder_called.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        assert!(result.is_err());
        assert!(!decoder_called.load(std::sync::atomic::Ordering::Relaxed));
    }

    fn make_decision(policy: CachePolicy, threshold_ms: u32, size_bytes: u64) -> CacheDecision {
        CacheDecision {
            policy,
            threshold_ms,
            size_threshold: size_bytes,
            webp_always: true,
            pdf_always: true,
            zip_always: true,
            cache_book_cover_only: false,
        }
    }

    fn cover_only_decision(policy: CachePolicy, enabled: bool) -> CacheDecision {
        CacheDecision {
            cache_book_cover_only: enabled,
            ..make_decision(policy, u32::MAX, u64::MAX)
        }
    }

    fn cover_only_worker(
        request: &mut LoadRequest,
        catalog: &Arc<crate::catalog::CatalogDb>,
        cache: &std::sync::RwLock<HashMap<String, crate::catalog::CacheEntry>>,
        decision: CacheDecision,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Vec<ThumbMsg> {
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        process_load_request(
            request,
            cache,
            &tx,
            Some(catalog),
            64,
            75,
            64,
            decision,
            &done,
            &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
            cancel,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(done.load(Ordering::Relaxed), 1);
        rx.try_iter().collect()
    }

    fn cover_only_pdf_result() -> crate::pdf_loader::RenderResult {
        crate::pdf_loader::RenderResult {
            image: image::DynamicImage::new_rgb8(12, 8),
            content_type: crate::pdf_loader::PdfPageContentType::Vector,
            page_count: 1,
            page_size_points: crate::pdf_loader::PdfPageSizePoints {
                width: 120.0,
                height: 80.0,
            },
        }
    }

    #[test]
    fn book_cover_only_row_classification_and_cache_decision_matrix() {
        assert!(!CacheDecision::without_thumbnail().cache_book_cover_only);
        for enabled in [false, true] {
            let settings = Settings {
                cache_book_cover_only: enabled,
                ..Default::default()
            };
            let decision = CacheDecision::from_settings(&settings);
            assert_eq!(decision.cache_book_cover_only, enabled);
            for override_key in [None, Some("zipthumb:book.zip#pin:page")] {
                for entry in [None, Some("chapter/page.png"), Some("chapter/PAGE.CR2")] {
                    for page in [None, Some(3)] {
                        let row = catalog_row_kind(override_key, entry, page);
                        let expected = enabled
                            && override_key.is_none()
                            && (page.is_some() || entry == Some("chapter/page.png"));
                        assert_eq!(
                            row.save_dims_only(decision),
                            expected,
                            "{row:?} ON={enabled}"
                        );
                        let req = LoadRequest {
                            path: PathBuf::from("book.png"),
                            zip_entry: entry.map(str::to_owned),
                            pdf_page: page,
                            cache_key_override: override_key.map(str::to_owned),
                            ..Default::default()
                        };
                        let key = cache_key_for_request(&req).unwrap();
                        let expected_key = override_key
                            .map(str::to_owned)
                            .or_else(|| page.map(crate::grid_item::pdf_page_cache_key))
                            .or_else(|| entry.map(str::to_owned))
                            .unwrap_or("book.png".into());
                        assert_eq!(key, expected_key);
                    }
                }
            }
        }
    }

    #[test]
    fn book_cover_only_worker_pages_and_outer_tiles_follow_policy() {
        use std::io::Write;
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("book.zip");
        let image = image::DynamicImage::new_rgb8(12, 8);
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("chapter/page.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes.get_ref()).unwrap();
        zip.finish().unwrap();
        for policy in [CachePolicy::Always, CachePolicy::Auto, CachePolicy::Off] {
            for enabled in [false, true] {
                // These outer keys cover ZipFile, ConvertibleArchive, ZipDir and pinned/aggregate tiles.
                for outer in [
                    None,
                    Some("zipthumb:book.zip"),
                    Some("archivethumb:rar:book.rar"),
                    Some("zipdir:chapter/"),
                    Some("zipthumb:book.zip#pin:page"),
                    Some("searchrep:book#pin:page"),
                ] {
                    let db_root = TempDir::new().unwrap();
                    let catalog =
                        Arc::new(crate::catalog::CatalogDb::open(db_root.path(), &path).unwrap());
                    let cache = std::sync::RwLock::new(HashMap::new());
                    let mut req = LoadRequest {
                        path: path.clone(),
                        zip_entry: Some("chapter/page.png".into()),
                        cache_key_override: outer.map(str::to_owned),
                        mtime: 7,
                        file_size: 9,
                        // Explicit leaf dispatch also models a resolved pin.
                        resolve_override: outer.map(|_| ResolveStrategy::DirectImage),
                        ..Default::default()
                    };
                    let messages = cover_only_worker(
                        &mut req,
                        &catalog,
                        &cache,
                        cover_only_decision(policy, enabled),
                        None,
                    );
                    assert_eq!(messages.len(), 2, "{outer:?}");
                    assert!(matches!(
                        messages[0].payload,
                        ThumbMsgPayload::SourcePixels(_)
                    ));
                    assert!(messages[1].is_finalized());
                    let key = cache_key_for_request(&req).unwrap();
                    let saves = policy != CachePolicy::Off;
                    let dims_only = saves && enabled && outer.is_none();
                    let cover = CoverIdentity::Page(crate::adjustment_db::zip_entry_key(
                        &path,
                        "chapter/page.png",
                    ));
                    assert_eq!(messages[0].pixels().unwrap().cover, cover);
                    if saves && !dims_only {
                        assert_eq!(catalog.load_one(&key).unwrap().unwrap().cover, cover);
                        assert_eq!(cache.read().unwrap()[key.as_ref()].cover, cover);
                    }
                    assert_eq!(
                        catalog.load_one(&key).unwrap().is_some(),
                        saves && !dims_only,
                        "{outer:?}"
                    );
                    assert_eq!(
                        cache.read().unwrap().contains_key(key.as_ref()),
                        saves && !dims_only
                    );
                    assert_eq!(
                        catalog
                            .load_source_dims_matching(7, 9)
                            .unwrap()
                            .get(key.as_ref()),
                        saves.then_some(&Some((12, 8)))
                    );
                }
                for outer in [
                    None,
                    Some("pdfthumb:book.pdf"),
                    Some("pdfthumb:book.pdf#pin:page"),
                ] {
                    let db_root = TempDir::new().unwrap();
                    let pdf = tmp.path().join("book.pdf");
                    let catalog =
                        Arc::new(crate::catalog::CatalogDb::open(db_root.path(), &pdf).unwrap());
                    let cache = std::sync::RwLock::new(HashMap::new());
                    let page = if outer.is_some_and(|key| key.contains("#pin:")) {
                        3
                    } else {
                        0
                    };
                    let mut req = LoadRequest {
                        path: pdf,
                        pdf_page: Some(page),
                        cache_key_override: outer.map(str::to_owned),
                        mtime: 7,
                        file_size: 9,
                        ..Default::default()
                    };
                    let messages = with_pdf_render_result(cover_only_pdf_result(), || {
                        cover_only_worker(
                            &mut req,
                            &catalog,
                            &cache,
                            cover_only_decision(policy, enabled),
                            None,
                        )
                    });
                    assert_eq!(messages.len(), 2);
                    assert!(matches!(
                        messages[0].payload,
                        ThumbMsgPayload::SourcePixels(_)
                    ));
                    assert!(messages[1].is_finalized());
                    let key = cache_key_for_request(&req).unwrap();
                    let saves = policy != CachePolicy::Off;
                    assert_eq!(
                        catalog.load_one(&key).unwrap().is_some(),
                        saves && (!enabled || outer.is_some())
                    );
                    let cover =
                        CoverIdentity::Page(crate::edit_source::page_key_for_pdf(&req.path, page));
                    assert_eq!(messages[0].pixels().unwrap().cover, cover);
                    if saves && (!enabled || outer.is_some()) {
                        assert_eq!(catalog.load_one(&key).unwrap().unwrap().cover, cover);
                        assert_eq!(cache.read().unwrap()[key.as_ref()].cover, cover);
                    }
                    assert_eq!(
                        catalog
                            .load_source_dims_matching(7, 9)
                            .unwrap()
                            .get(key.as_ref()),
                        saves.then_some(&Some((12, 8)))
                    );
                }
            }
        }
    }

    #[test]
    fn book_cover_only_source_only_preserves_old_webp_and_cache_hits() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("book.pdf");
        let catalog = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), &path).unwrap());
        let key = crate::grid_item::pdf_page_cache_key(0);
        let old_bytes =
            crate::catalog::encode_thumb_webp(&image::DynamicImage::new_rgb8(8, 12), 64, 75.0)
                .unwrap()
                .0;
        catalog
            .save_thumb_bytes(
                &key,
                1,
                2,
                Some((8, 12)),
                &old_bytes,
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let cache = std::sync::RwLock::new(catalog.load_all().unwrap());
        let mut req = LoadRequest {
            path,
            pdf_page: Some(0),
            mtime: 7,
            file_size: 9,
            source_policy: LoadSourcePolicy::SourceOnly,
            ..Default::default()
        };
        let messages = with_pdf_render_result(cover_only_pdf_result(), || {
            cover_only_worker(
                &mut req,
                &catalog,
                &cache,
                cover_only_decision(CachePolicy::Always, true),
                None,
            )
        });
        assert!(matches!(
            messages[0].payload,
            ThumbMsgPayload::SourcePixels(_)
        ));
        assert!(messages[1].is_finalized());
        assert_eq!(
            catalog.load_one(&key).unwrap().unwrap().jpeg_data,
            old_bytes
        );
        assert_eq!(cache.read().unwrap()[&key].mtime, 1);
        assert_eq!(
            catalog.load_source_dims_matching(7, 9).unwrap()[&key],
            Some((12, 8))
        );
        assert!(catalog.load_source_dims_matching(8, 9).unwrap().is_empty());
        // A matching existing image remains readable while ON, without rendering a source.
        req.mtime = 1;
        req.file_size = 2;
        req.source_policy = LoadSourcePolicy::CacheOnly;
        let messages = cover_only_worker(
            &mut req,
            &catalog,
            &cache,
            cover_only_decision(CachePolicy::Always, true),
            None,
        );
        assert_eq!(messages.len(), 1);
        assert!(messages[0].pixels().is_some());
        assert!(!matches!(
            messages[0].payload,
            ThumbMsgPayload::SourcePixels(_)
        ));
    }

    #[test]
    fn book_cover_only_pdf_cancel_harvest_saves_dimensions_and_layout() {
        let tmp = TempDir::new().unwrap();
        let catalog = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        let cancel = Arc::new(AtomicBool::new(false));
        let observed_policy = Arc::new(Mutex::new(None));
        let _scope = PdfRenderFixtureScope::install(PdfRenderFixture {
            result: Ok(cover_only_pdf_result()),
            cancel_on_reply: Some(Arc::clone(&cancel)),
            observed_policy: Arc::clone(&observed_policy),
            observed_validity: None,
            observed_requests: None,
        });
        let mut req = LoadRequest {
            path: tmp.path().join("book.pdf"),
            pdf_page: Some(0),
            mtime: 7,
            file_size: 9,
            ..Default::default()
        };
        let cache = std::sync::RwLock::new(HashMap::new());
        let messages = cover_only_worker(
            &mut req,
            &catalog,
            &cache,
            cover_only_decision(CachePolicy::Always, true),
            Some(&cancel),
        );
        assert_eq!(
            *observed_policy.lock().unwrap(),
            Some(crate::pdf_loader::CancelWaitPolicy::HarvestOnCancel)
        );
        assert!(cancel.load(Ordering::Relaxed));
        assert!(messages[0].pixels().is_some());
        assert!(messages[1].is_finalized());
        let key = crate::grid_item::pdf_page_cache_key(0);
        assert!(catalog.load_one(&key).unwrap().is_none());
        assert_eq!(
            catalog.load_source_dims_matching(7, 9).unwrap()[&key],
            Some((12, 8))
        );
        // The PDF page box (1/1000 point) is kept alongside the raster dimensions.
        let conn = rusqlite::Connection::open(crate::catalog::db_path_for(tmp.path(), tmp.path()))
            .unwrap();
        let layout: (Option<u32>, Option<u32>) = conn
            .query_row(
                "SELECT layout_width, layout_height FROM page_dims WHERE filename = ?1",
                [&key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(layout, (Some(120_000), Some(80_000)));
        assert!(cache.read().unwrap().is_empty());
    }

    #[test]
    fn book_cover_only_force_cache_keeps_page_rows_dimensions_only() {
        let tmp = TempDir::new().unwrap();
        let catalog = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        let cache = std::sync::RwLock::new(HashMap::new());
        let mut req = LoadRequest {
            path: tmp.path().join("book.pdf"),
            pdf_page: Some(0),
            mtime: 7,
            file_size: 9,
            force_cache: true,
            ..Default::default()
        };
        let messages = with_pdf_render_result(cover_only_pdf_result(), || {
            cover_only_worker(
                &mut req,
                &catalog,
                &cache,
                cover_only_decision(CachePolicy::Off, true),
                None,
            )
        });
        assert!(messages[0].pixels().is_some());
        assert!(messages[1].is_finalized());
        let key = crate::grid_item::pdf_page_cache_key(0);
        assert!(catalog.load_one(&key).unwrap().is_none());
        assert_eq!(
            catalog.load_source_dims_matching(7, 9).unwrap()[&key],
            Some((12, 8))
        );
        assert!(cache.read().unwrap().is_empty());
    }

    #[test]
    fn book_cover_only_raw_development_continuation_still_saves_webp() {
        let tmp = TempDir::new().unwrap();
        let catalog = Arc::new(crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap());
        let cache = std::sync::RwLock::new(HashMap::new());
        let mut req = LoadRequest {
            path: tmp.path().join("book.zip"),
            zip_entry: Some("chapter/page.CR2".into()),
            mtime: 7,
            file_size: 9,
            source_policy: LoadSourcePolicy::SourceOnly,
            raw_source: LoadRequestSource::RawHalfDeveloped {
                image: image::DynamicImage::new_rgb8(12, 8),
                developed_dims: [120, 80],
                decode_ms: 1.0,
                folder_selection_proof: None,
            },
            ..Default::default()
        };
        let messages = cover_only_worker(
            &mut req,
            &catalog,
            &cache,
            cover_only_decision(CachePolicy::Always, true),
            None,
        );
        assert!(matches!(
            messages[0].payload,
            ThumbMsgPayload::SourcePixels(_)
        ));
        assert!(messages[1].is_finalized());
        let row = catalog.load_one("chapter/page.CR2").unwrap().unwrap();
        let cover = CoverIdentity::Page(crate::adjustment_db::zip_entry_key(
            &req.path,
            "chapter/page.CR2",
        ));
        assert_eq!(messages[0].pixels().unwrap().cover, cover);
        assert_eq!(row.cover, cover);
        assert_eq!(cache.read().unwrap()["chapter/page.CR2"].cover, cover);
        assert_eq!(row.source_dims, Some((120, 80)));
        assert!(cache.read().unwrap().contains_key("chapter/page.CR2"));
    }

    fn orientation_exif_payload(value: u16) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"Exif\0\0");
        payload.extend_from_slice(b"II");
        payload.extend_from_slice(&0x002A_u16.to_le_bytes());
        payload.extend_from_slice(&8_u32.to_le_bytes());
        payload.extend_from_slice(&1_u16.to_le_bytes());
        payload.extend_from_slice(&0x0112_u16.to_le_bytes());
        payload.extend_from_slice(&3_u16.to_le_bytes());
        payload.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend_from_slice(&value.to_le_bytes());
        payload.extend_from_slice(&0_u16.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
        payload
    }

    fn jpeg_with_orientation(value: u16) -> Vec<u8> {
        let rgb = image::RgbImage::from_fn(8, 8, |x, y| {
            image::Rgb([(x * 31) as u8, (y * 29) as u8, 128])
        });
        let jpeg = turbojpeg::compress_image(&rgb, 85, turbojpeg::Subsamp::Sub2x2)
            .expect("compress")
            .to_vec();
        let payload = orientation_exif_payload(value);
        let len = payload.len() + 2;
        let mut out = Vec::with_capacity(jpeg.len() + payload.len() + 4);
        out.extend_from_slice(&jpeg[..2]);
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.push((len >> 8) as u8);
        out.push((len & 0xff) as u8);
        out.extend_from_slice(&payload);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn read_exif_orientation_from_bytes_reads_all_values() {
        for orientation in 1..=8 {
            let bytes = jpeg_with_orientation(orientation);
            assert_eq!(super::read_exif_orientation_from_bytes(&bytes), orientation);
            assert_eq!(
                crate::exif_orientation_tests::legacy_from_bytes(&bytes),
                Some(orientation)
            );
        }
    }

    /// ファイル経路と bytes 経路が同じ向きを返すこと。
    ///
    /// ファイル経路は §1.0n で全体読みから prefix 読みへ変えた。読む範囲を変えたので、
    /// **8 値すべてで bytes 経路と一致すること**を固定する。走査データを後ろへ足しても
    /// 結果が変わらないことも見る (prefix が SOS の手前で止まっている証拠になる)。
    #[test]
    fn file_and_bytes_orientation_paths_agree_even_with_trailing_scan_data() {
        let dir = TempDir::new().expect("tempdir");
        for orientation in 1..=8 {
            let bytes = jpeg_with_orientation(orientation);

            let path = dir.path().join(format!("o{orientation}.jpg"));
            std::fs::write(&path, &bytes).unwrap();
            let old = crate::exif_reader::read_rexif_from_path(&path)
                .exif
                .unwrap();
            assert_eq!(
                old.entries
                    .iter()
                    .find(|e| e.ifd.tag == 274)
                    .unwrap()
                    .value
                    .to_i64(0),
                Some(i64::from(orientation))
            );
            assert_eq!(
                super::read_exif_orientation_from_file(&path),
                Some(orientation),
                "file path disagreed for orientation {orientation}"
            );

            let padded_path = dir.path().join(format!("o{orientation}_padded.jpg"));
            let mut padded = bytes.clone();
            padded.extend(std::iter::repeat_n(0_u8, 256 * 1024));
            std::fs::write(&padded_path, &padded).unwrap();
            assert_eq!(
                super::read_exif_orientation_from_file(&padded_path),
                Some(orientation),
                "trailing scan data changed the answer for orientation {orientation}"
            );
        }
    }

    #[test]
    fn apply_exif_orientation_from_bytes_swaps_dimensions() {
        let bytes = jpeg_with_orientation(6);
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(2, 3, |x, y| {
            image::Rgba([(x * 80) as u8, (y * 80) as u8, 0, 255])
        }));

        let rotated = super::apply_exif_orientation_from_bytes(img, &bytes);

        assert_eq!((rotated.width(), rotated.height()), (3, 2));
    }

    #[test]
    fn compute_display_px_clamps_low() {
        // セルサイズ 50 → 50 だが 256 で下限クランプ
        assert_eq!(compute_display_px(50.0, 50.0, 1.0), 256);
        // 0 や負も 256 にクランプ
        assert_eq!(compute_display_px(0.0, 0.0, 1.0), 256);
    }

    #[test]
    fn compute_display_px_clamps_high() {
        // 巨大セル → 2048 で上限クランプ
        assert_eq!(compute_display_px(5000.0, 5000.0, 1.0), 2048);
        // DPI 倍率込みでも上限
        assert_eq!(compute_display_px(2000.0, 2000.0, 2.0), 2048);
    }

    #[test]
    fn compute_display_px_normal_range() {
        // 通常のセルは そのまま物理ピクセル化
        assert_eq!(compute_display_px(400.0, 400.0, 1.0), 400);
        assert_eq!(compute_display_px(400.0, 400.0, 1.5), 600);
        // cell_w と cell_h の最大値を取る
        assert_eq!(compute_display_px(300.0, 500.0, 1.0), 500);
    }

    // ── DCT スケール: 詳細は docs/dct-scale-plan.md ───────────────────────

    #[test]
    fn thumbnail_decode_targets_do_not_change_when_similar_store_is_open() {
        let display_px = 300;
        let thumb_px = 512;
        let before = (
            super::thumbnail_jpeg_decode_target(display_px, thumb_px),
            super::thumbnail_pdf_render_target(display_px),
        );

        let store = Arc::new(crate::similar_db::SimilarDb::open_in_memory().unwrap());
        crate::similar_index::register_prefill_db_for_test(&store);
        let while_store_is_open = (
            super::thumbnail_jpeg_decode_target(display_px, thumb_px),
            super::thumbnail_pdf_render_target(display_px),
        );

        assert_eq!(before, (display_px.max(thumb_px), display_px));
        assert_eq!(while_store_is_open, before);
    }

    #[test]
    fn pick_dct_scale_num_clamps_low() {
        // src 巨大、target 普通 → 最小 scale 1/8
        assert_eq!(super::pick_dct_scale_num(50000, 512), 1);
        assert_eq!(super::pick_dct_scale_num(10000, 512), 1);
    }

    #[test]
    fn pick_dct_scale_num_picks_smallest_above_target() {
        // 5184*1/8 = ceil(648) = 648 >= 512 → M=1
        assert_eq!(super::pick_dct_scale_num(5184, 512), 1);
        // 4000*1/8 = 500 < 512、4000*2/8 = 1000 >= 512 → M=2
        assert_eq!(super::pick_dct_scale_num(4000, 512), 2);
        // 6000*2/8 = 1500 < 2048、6000*3/8 = 2250 >= 2048 → M=3
        assert_eq!(super::pick_dct_scale_num(6000, 2048), 3);
        // turbojpeg の ceil rounding 境界: 1023*4/8 = ceil(511.5) = 512 = target → M=4
        // (旧 formula `ceil(8*target/src)` は M=5 を返してしまう)
        assert_eq!(super::pick_dct_scale_num(1023, 512), 4);
        // 4095*1/8 = ceil(511.875) = 512 >= 512 → M=1
        assert_eq!(super::pick_dct_scale_num(4095, 512), 1);
    }

    #[test]
    fn pick_dct_scale_num_clamps_high() {
        // src が target 未満 → scaling 不可、M=8 (= 1/1)
        assert_eq!(super::pick_dct_scale_num(500, 512), 8);
        assert_eq!(super::pick_dct_scale_num(100, 512), 8);
    }

    #[test]
    fn pick_dct_scale_num_exact_match() {
        // src == target → M=8 (scaling 不要)
        assert_eq!(super::pick_dct_scale_num(512, 512), 8);
        // src = 8*target → 1/8 でちょうど = target
        assert_eq!(super::pick_dct_scale_num(4096, 512), 1);
    }

    #[test]
    fn pick_dct_scale_num_safe_against_overflow() {
        // u32::MAX 入力 → overflow せず安全
        assert_eq!(super::pick_dct_scale_num(u32::MAX, 2048), 1);
        // src=0 → 0-division 回避、M=8
        assert_eq!(super::pick_dct_scale_num(0, 512), 8);
        // target=0 → M=1 (最小)
        assert_eq!(super::pick_dct_scale_num(5184, 0), 1);
    }

    #[test]
    fn scale_stats_source_dims_after_exif_no_swap() {
        let s = super::ScaleStats {
            src_w: 5184,
            src_h: 3888,
            scale_num: 1,
            out_w: 648,
            out_h: 486,
        };
        // orientation 1-4 は w/h 維持
        assert_eq!(s.source_dims_after_exif(1), (5184, 3888));
        assert_eq!(s.source_dims_after_exif(2), (5184, 3888));
        assert_eq!(s.source_dims_after_exif(3), (5184, 3888));
        assert_eq!(s.source_dims_after_exif(4), (5184, 3888));
    }

    #[test]
    fn scale_stats_source_dims_after_exif_swap() {
        let s = super::ScaleStats {
            src_w: 5184,
            src_h: 3888,
            scale_num: 1,
            out_w: 648,
            out_h: 486,
        };
        // orientation 5-8 は 90°/270° 系で w/h swap
        assert_eq!(s.source_dims_after_exif(5), (3888, 5184));
        assert_eq!(s.source_dims_after_exif(6), (3888, 5184));
        assert_eq!(s.source_dims_after_exif(7), (3888, 5184));
        assert_eq!(s.source_dims_after_exif(8), (3888, 5184));
    }

    #[test]
    fn decode_jpeg_turbo_scaled_normal_jpeg_returns_orig_dims() {
        // 5184x3888 baseline JPEG を runtime 生成 → DCT 1/8 で decode、source_dims
        // が元寸法と一致することを検証 (Codex 2nd round P1 対応: source_dims 契約)。
        let src_w = 5184u32;
        let src_h = 3888u32;
        let rgb = image::RgbImage::from_fn(src_w, src_h, |x, y| {
            image::Rgb([
                ((x ^ y) & 0xff) as u8,
                ((x.wrapping_mul(2)) & 0xff) as u8,
                ((y.wrapping_mul(2)) & 0xff) as u8,
            ])
        });
        let bytes =
            turbojpeg::compress_image(&rgb, 85, turbojpeg::Subsamp::Sub2x2).expect("compress");
        let (img, stats) =
            super::decode_jpeg_turbo_scaled_from_bytes(&bytes, 512).expect("DCT decode ok");
        // 元寸法は header から正しく取れる
        assert_eq!(stats.src_w, src_w);
        assert_eq!(stats.src_h, src_h);
        // pick_dct_scale_num(5184, 512) = 1 → 1/8 scale
        assert_eq!(stats.scale_num, 1);
        // ceil(5184 * 1 / 8) = 648, ceil(3888 * 1 / 8) = 486
        assert_eq!(stats.out_w, 648);
        assert_eq!(stats.out_h, 486);
        assert_eq!(img.width(), 648);
        assert_eq!(img.height(), 486);
        // EXIF=1 (no swap) で source_dims が元寸法
        assert_eq!(stats.source_dims_after_exif(1), (src_w, src_h));
    }

    #[test]
    fn decode_jpeg_turbo_scaled_target_above_src_uses_full_decode() {
        // src < target なら scale=1/1 (M=8) で full decode
        let src_w = 400u32;
        let src_h = 300u32;
        let rgb = image::RgbImage::from_fn(src_w, src_h, |x, y| {
            image::Rgb([(x & 0xff) as u8, (y & 0xff) as u8, 128])
        });
        let bytes =
            turbojpeg::compress_image(&rgb, 85, turbojpeg::Subsamp::Sub2x2).expect("compress");
        let (img, stats) =
            super::decode_jpeg_turbo_scaled_from_bytes(&bytes, 1024).expect("DCT decode ok");
        assert_eq!(stats.scale_num, 8); // M=8 = 1/1
        assert_eq!(img.width(), src_w);
        assert_eq!(img.height(), src_h);
    }

    /// 小さな real JPEG を生成してから SOF0 マーカー (FF C0) の width/height
    /// フィールドを書き換える test fixture helper。
    ///
    /// libjpeg-turbo の `read_header` は SOF を parse して dims を返すので、
    /// この helper で「巨大な header dims を主張する偽 JPEG」を作れる。
    /// decode 自体は body と不整合で失敗するが、本来は MAX_DECODED_BYTES guard が
    /// それより先に発火して TerminalRejection を返すべき。
    ///
    /// JPEG SOF0 構造 (RFC):
    /// `FF C0 <len:2> <precision:1> <height:2 big-endian> <width:2 big-endian> ...`
    fn mutate_jpeg_sof_dims(bytes: &mut Vec<u8>, new_w: u16, new_h: u16) {
        // SOF0 (FF C0) または SOF3 (FF C3) マーカーを探す
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == 0xFF && (bytes[i + 1] == 0xC0 || bytes[i + 1] == 0xC3) {
                // marker(2) + len(2) + precision(1) = 5 bytes 後に height
                let h_off = i + 5;
                let w_off = i + 7;
                if w_off + 1 < bytes.len() {
                    bytes[h_off] = (new_h >> 8) as u8;
                    bytes[h_off + 1] = (new_h & 0xff) as u8;
                    bytes[w_off] = (new_w >> 8) as u8;
                    bytes[w_off + 1] = (new_w & 0xff) as u8;
                    return;
                }
            }
            i += 1;
        }
        panic!("SOF marker not found");
    }

    #[test]
    fn decode_bytes_rejects_oversized_output_with_terminal() {
        // 小さな実 JPEG を作って SOF dims を 65500x65500 (= libjpeg-turbo の最大
        // サポート寸法、JPEG 仕様の 65535 ではなく実装上の上限) に書き換える。
        // target_px=10000 にすると pick_dct_scale_num = 2 (= 1/4)、出力は
        // ceil(65500*2/8) = 16375 px square = 16375*16375*3 ≈ 804 MB >
        // MAX_DECODED_BYTES (256MB)。allocation 前に TerminalRejection で弾かれること。
        //
        // (target_px=512 の場合は M=1 で出力 ≈8188 px square ≈ 201 MB で guard 内に
        //  収まるので、ここでは target_px=10000 にして M=2 を強制する。)
        let rgb = image::RgbImage::from_fn(16, 16, |x, y| {
            image::Rgb([(x * 16) as u8, (y * 16) as u8, 128])
        });
        let mut bytes = turbojpeg::compress_image(&rgb, 85, turbojpeg::Subsamp::Sub2x2)
            .expect("compress")
            .to_vec();
        mutate_jpeg_sof_dims(&mut bytes, 65500, 65500);

        let result = super::decode_jpeg_turbo_scaled_from_bytes(&bytes, 10000);
        assert!(
            matches!(result, Err(super::DctDecodeError::TerminalRejection(_))),
            "expected TerminalRejection, got {:?}",
            result.as_ref().map(|_| "Ok").or_else(|e| Err(e))
        );
    }

    #[test]
    fn decode_path_rejects_oversized_input_with_fallback() {
        // 圧縮入力 > MAX_TURBOJPEG_INPUT_SIZE (128 MB) は Fallback を返す。
        // tempfile を sparse に拡張 (set_len) して metadata.len() の guard 経路だけ
        // 確認する。実バイトは書き込まないので disk I/O / AV scanner と無関係に走る。
        // read_header には到達せず、早期 Fallback で抜けることを検証。
        let tmp = tempfile::NamedTempFile::new().expect("tempfile");
        tmp.as_file()
            .set_len(super::MAX_TURBOJPEG_INPUT_SIZE + 1)
            .expect("set_len");

        let result = super::decode_jpeg_turbo_scaled_from_path(tmp.path(), 512);
        match result {
            Err(super::DctDecodeError::Fallback(msg)) => {
                assert!(
                    msg.contains("too large"),
                    "expected size-related Fallback, got: {msg}"
                );
            }
            other => panic!("expected Fallback, got {other:?}"),
        }
    }

    #[test]
    fn cache_decision_always_returns_true() {
        let d = make_decision(CachePolicy::Always, 25, 2_000_000);
        let p = PathBuf::from("foo.jpg");
        assert!(d.should_cache(&p, 100, 0.0, 0.0));
        assert!(d.should_cache(&p, 0, 0.0, 0.0));
    }

    #[test]
    fn cache_decision_off_returns_false() {
        let d = make_decision(CachePolicy::Off, 25, 2_000_000);
        let p = PathBuf::from("huge.jpg");
        assert!(!d.should_cache(&p, 100_000_000, 999.0, 999.0));
    }

    #[test]
    fn force_cache_saves_even_when_policy_off() {
        let tmp = TempDir::new().expect("tempdir");
        let img_path = tmp.path().join("img.png");
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([32, 64, 128, 255]));
        image::DynamicImage::ImageRgba8(img)
            .save(&img_path)
            .expect("write image");

        let cache_dir = tmp.path().join("cache");
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, tmp.path()).unwrap();
        let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
        let (tx, rx) = std::sync::mpsc::channel();
        let gen_done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stats = std::sync::Arc::new(std::sync::Mutex::new(crate::stats::ThumbStats::default()));

        load_one_cached(
            None,
            &img_path,
            None,
            None,
            None,
            None,
            None,
            &crate::pdf_passwords::PdfCredential::None,
            None,
            0,
            &tx,
            Some(&catalog).into(),
            Some(&cache_map),
            123,
            0,
            &gen_done,
            64,
            75,
            64,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            &stats,
            None,
            true,
            1,
            1,
            ThumbnailRequestId::Registered(109),
            crate::pdf_loader::PdfRenderValidity::Unscoped,
            crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
            true,
            false,
            None,
            None,
            None,
            LoadRequestSource::Original,
            None,
            None,
            CoverIdentity::Page(crate::adjustment_db::normalize_path(&img_path)),
            None,
            None,
            None,
            None,
            None,
        );

        let source = rx.try_recv().unwrap();
        let finalized = rx.try_recv().unwrap();
        assert!(matches!(source.payload, ThumbMsgPayload::SourcePixels(_)));
        assert!(matches!(finalized.payload, ThumbMsgPayload::Finalized));
        assert_eq!(source.request_id, ThumbnailRequestId::Registered(109));
        assert_eq!(finalized.request_id, source.request_id);
        assert!(rx.try_recv().is_err());

        let entry = catalog
            .load_one("img.png")
            .unwrap()
            .expect("force_cache should write catalog entry");
        assert_eq!(entry.mtime, 123);
        assert_eq!(entry.file_size, 0);
        assert!(cache_map.read().unwrap().contains_key("img.png"));
    }

    #[test]
    fn pinned_parent_applies_only_the_leaf_page_override() {
        let tmp = TempDir::new().expect("tempdir");
        let img_path = tmp.path().join("leaf.png");
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([40, 40, 40, 255]),
        ))
        .save(&img_path)
        .unwrap();
        let key = crate::adjustment_db::normalize_path(&img_path);
        let adjustment_db =
            crate::adjustment_db::AdjustmentDb::open_at(&tmp.path().join("adjustment.db")).unwrap();
        let mut params = crate::adjustment::AdjustParams::default();
        params.brightness = 50.0;
        adjustment_db.set_page_params(&key, &params).unwrap();

        let run = |apply_pinned_page_adjustment: bool| {
            let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
            let (tx, rx) = std::sync::mpsc::channel();
            let gen_done = Arc::new(AtomicUsize::new(0));
            let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
            let keep_start = Arc::new(AtomicUsize::new(0));
            let keep_end = Arc::new(AtomicUsize::new(1));
            let still_seek_thumbnail_pages =
                Arc::new(std::sync::RwLock::new(std::collections::HashSet::new()));
            let req = LoadRequest {
                idx: 0,
                path: img_path.clone(),
                edit_preview_key: Some(key.clone()),
                pinned_page_adjustment_key: apply_pinned_page_adjustment.then(|| key.clone()),
                source_policy: LoadSourcePolicy::SourceOnly,
                items_gen: 1,
                ..Default::default()
            };
            process_load_request(
                &mut req.clone(),
                &cache_map,
                &tx,
                None,
                64,
                75,
                64,
                make_decision(CachePolicy::Off, 25, 2_000_000),
                &gen_done,
                &stats,
                None,
                &keep_start,
                &keep_end,
                Some(&still_seek_thumbnail_pages),
                None,
                None,
                Some(&adjustment_db),
                None,
            );
            rx.try_iter()
                .find_map(|msg| msg.into_pixels().map(|pixels| pixels.image))
                .expect("decoded thumbnail")
        };

        let pinned = run(true);
        let ordinary_parent = run(false);
        assert_ne!(pinned.pixels()[0], ordinary_parent.pixels()[0]);
        assert_eq!(ordinary_parent.pixels()[0].to_srgba_unmultiplied()[0], 40);
    }

    #[test]
    fn cache_decision_auto_uses_size_threshold() {
        let d = make_decision(CachePolicy::Auto, 25, 2_000_000);
        let p = PathBuf::from("foo.jpg");
        // サイズが 2 MB 以上ならキャッシュ
        assert!(d.should_cache(&p, 2_000_000, 0.0, 0.0));
        assert!(d.should_cache(&p, 5_000_000, 0.0, 0.0));
        // サイズが小さく、時間も短ければキャッシュなし
        assert!(!d.should_cache(&p, 100_000, 5.0, 5.0));
    }

    #[test]
    fn cache_decision_auto_uses_time_threshold() {
        let d = make_decision(CachePolicy::Auto, 25, 100_000_000);
        let p = PathBuf::from("foo.jpg");
        // 合計時間 < 25 ms → キャッシュなし
        assert!(!d.should_cache(&p, 100, 10.0, 10.0));
        // 合計時間 == 25 ms → キャッシュ
        assert!(d.should_cache(&p, 100, 12.0, 13.0));
        // 合計時間 > 25 ms → キャッシュ
        assert!(d.should_cache(&p, 100, 30.0, 0.0));
    }

    #[test]
    fn cache_decision_auto_webp_always_caches() {
        let mut paged = make_decision(CachePolicy::Auto, 25, 100_000_000);
        paged.pdf_always = true;
        assert!(paged.should_cache(Path::new("book.EPUB"), 100, 0.0, 0.0));
        assert!(paged.should_cache(Path::new("book.pdf"), 100, 0.0, 0.0));
        let d = make_decision(CachePolicy::Auto, 25, 100_000_000);
        let webp = PathBuf::from("img.webp");
        // .webp は常にキャッシュ (size/time 関係なし)
        assert!(d.should_cache(&webp, 100, 0.0, 0.0));
        // 大文字 .WEBP も同じ
        let webp_upper = PathBuf::from("IMG.WEBP");
        assert!(d.should_cache(&webp_upper, 100, 0.0, 0.0));
    }

    #[test]
    fn cache_decision_auto_webp_can_be_disabled() {
        let mut d = make_decision(CachePolicy::Auto, 25, 100_000_000);
        d.webp_always = false;
        let webp = PathBuf::from("img.webp");
        assert!(!d.should_cache(&webp, 100, 0.0, 0.0));
    }

    #[test]
    fn folder_thumb_auto_cache_key_includes_policy_version() {
        let numeric = folder_thumb_auto_cache_key("folder", SortOrder::Numeric, 3);
        let name = folder_thumb_auto_cache_key("folder", SortOrder::FileName, 3);
        let depth = folder_thumb_auto_cache_key("folder", SortOrder::Numeric, 4);

        assert!(numeric.starts_with(CACHE_KEY_FOLDER));
        assert!(numeric.contains("auto-v3:numeric:d3:folder"));
        assert_ne!(numeric, name);
        assert_ne!(numeric, depth);
        assert_eq!(
            folder_thumb_auto_cache_key("folder", SortOrder::SizeDesc, 3),
            name,
            "list-only size values are sanitized to the existing name policy"
        );
        for list_only in [SortOrder::FileNameDesc, SortOrder::NumericDesc] {
            assert_eq!(
                folder_thumb_auto_cache_key("folder", list_only, 3),
                name,
                "list-only descending values must not enter representative selection"
            );
        }
    }

    fn resolved_image_path(result: Option<FolderThumbResolution>) -> Option<PathBuf> {
        match result {
            Some(FolderThumbResolution::Image(path, _, _)) => Some(path),
            Some(FolderThumbResolution::Video(_))
            | Some(FolderThumbResolution::CachedPinned(_))
            | None => None,
        }
    }

    fn manual_cover_crop(values: [u32; 4]) -> crate::folder_thumb_pins::CoverCrop {
        crate::folder_thumb_pins::CoverCrop::new(values)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn auto_cover_crop_key_is_canonical_before_pin_and_generation() {
        let rtl = crate::cover_auto_crop::AutoCropIdentity {
            binding: crate::settings::ReadingDirection::Rtl,
            folders: false,
        };
        let ltr = crate::cover_auto_crop::AutoCropIdentity {
            binding: crate::settings::ReadingDirection::Ltr,
            folders: false,
        };
        let policy = crate::file_type_visibility::FileTypeVisibility::default();
        let key = "zipthumb:book.zip|autocrop:v4:ltr#pin:entry|generation:10:20";
        let expected = "zipthumb:book.zip|autocrop:v4:rtl#pin:entry|generation:10:20";
        assert_eq!(
            representative_cache_key_for_policy_with_auto(key, &policy, Some(rtl)),
            expected
        );
        assert_eq!(
            representative_cache_key_for_policy_with_auto(expected, &policy, Some(rtl)),
            expected
        );
        assert_eq!(
            representative_cache_key_for_policy_with_auto(expected, &policy, Some(ltr)),
            key
        );
        assert_eq!(
            representative_cache_key_for_policy(expected, &policy),
            "zipthumb:book.zip#pin:entry|generation:10:20"
        );
        assert_eq!(
            representative_cache_key_for_policy_with_auto("page.png", &policy, Some(rtl)),
            "page.png"
        );
    }

    #[test]
    fn auto_cover_crop_request_binds_instruction_and_key_and_manual_wins() {
        let identity = crate::cover_auto_crop::AutoCropIdentity {
            binding: crate::settings::ReadingDirection::Rtl,
            folders: false,
        };
        let mut request = LoadRequest {
            cache_key_override: Some("zipthumb:book.zip#pin:entry".into()),
            ..Default::default()
        };
        request.set_auto_cover_crop(Some(identity));
        assert_eq!(request.auto_cover_crop, Some(identity));
        assert_eq!(
            cache_key_for_request(&request).unwrap(),
            "zipthumb:book.zip|autocrop:v4:rtl#pin:entry"
        );
        request.cover_crop = Some(manual_cover_crop([0, 0, 500_000, 1_000_000]));
        request.set_auto_cover_crop(Some(identity));
        assert_eq!(request.auto_cover_crop, None);
        assert_eq!(
            cache_key_for_request(&request).unwrap(),
            "zipthumb:book.zip#pin:entry"
        );
        request.cover_crop = None;
        request.cache_key_override = Some("page.png".into());
        request.set_auto_cover_crop(Some(identity));
        assert_eq!(request.auto_cover_crop, None);
    }

    #[test]
    fn auto_cover_crop_version_upgrade_normalizes_old_tokens_without_legacy_v3_fallback() {
        let policy = crate::file_type_visibility::FileTypeVisibility::default();
        let identity =
            crate::cover_auto_crop::AutoCropIdentity::new(crate::settings::ReadingDirection::Rtl);
        let tail = "#pin:page|generation:17:4096";
        for version in ["v1", "v2", "v3", "v4"] {
            let key = format!("zipthumb:book.zip|autocrop:{version}:ltr{tail}");
            assert_eq!(
                representative_cache_key_for_policy_with_auto(&key, &policy, Some(identity)),
                format!("zipthumb:book.zip|autocrop:v4:rtl{tail}")
            );
            assert_eq!(
                representative_cache_key_for_policy(&key, &policy),
                format!("zipthumb:book.zip{tail}")
            );
            assert_eq!(legacy_auto_child_keys(&key).is_some(), version == "v4");
        }
        let folders = crate::cover_auto_crop::AutoCropIdentity {
            folders: true,
            ..identity
        };
        for version in ["v2f", "v3", "v3f", "v4", "v4f"] {
            let key = format!("folderthumb:book|autocrop:{version}:ltr{tail}");
            assert_eq!(
                representative_cache_key_for_policy_with_auto(&key, &policy, Some(folders)),
                format!("folderthumb:book|autocrop:v4f:rtl{tail}")
            );
            assert_eq!(
                representative_cache_key_for_policy(&key, &policy),
                format!("folderthumb:book{tail}")
            );
        }
        for version in ["v3f", "v4f"] {
            let literal = format!("zipthumb:book.zip|autocrop:{version}:rtl");
            assert!(representative_auto_crop_key_parts(&literal).is_none());
            assert_eq!(
                representative_cache_key_for_policy(&literal, &policy),
                literal
            );
        }
        assert_eq!(
            legacy_auto_child_keys(&format!("zipthumb:book.zip|autocrop:v4:rtl{tail}")),
            Some([
                format!("zipthumb:book.zip|autocrop:v1:rtl{tail}"),
                format!("zipthumb:book.zip|autocrop:v1:ltr{tail}"),
            ])
        );
    }

    #[test]
    fn cover_crop_key_normalization_preserves_released_spelling_and_pin_generation() {
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["gif".into()].into_iter().collect(),
            ..Default::default()
        };
        let visible = crate::file_type_visibility::FileTypeVisibility::default();
        for key in [
            "zipthumb:a.zip",
            "pdfthumb:a.epub#pin:pdf||page|1|17|4096|generation:17:4096",
            "zipdir:chapter/#pin:chapter/cover.jpg",
            "folderthumb:auto-v3:numeric:d3:child",
        ] {
            assert_eq!(representative_cache_key_for_policy(key, &visible), key);
        }
        let tail = "#pin:image|cover.jpg|||crop:0,0,500000,1000000|7|9|generation:17:4096";
        let dirty = format!("zipthumb:a.zip|types:0000000000000002|autocrop:v1:ltr{tail}");
        let expected = format!("zipthumb:a.zip|types:{:016x}{tail}", policy.fingerprint());
        assert_eq!(
            representative_cache_key_for_policy(&dirty, &policy),
            expected
        );
        assert_eq!(
            representative_cache_key_for_policy(&expected, &policy),
            expected
        );
        assert_eq!(
            representative_cache_key_for_policy(&expected, &visible),
            format!("zipthumb:a.zip{tail}")
        );
        assert_eq!(
            representative_cache_key_for_policy(
                "pdfthumb:a.epub|autocrop:v1:rtl|generation:17:4096",
                &policy
            ),
            format!(
                "pdfthumb:a.epub|autocrop:v1:rtl|generation:17:4096|types:{:016x}",
                policy.fingerprint()
            )
        );
        assert_eq!(
            representative_cache_key_for_policy("page.jpg|autocrop:v1:rtl", &policy),
            "page.jpg|autocrop:v1:rtl"
        );
        assert!(drive_list_cache_key_allowed(
            "folderthumb:child#pin:image|x|||7|9"
        ));
        assert!(!drive_list_cache_key_allowed(&dirty));
        assert!(!drive_list_cache_key_allowed(&expected));
    }

    #[test]
    fn cover_crop_key_normalization_preserves_literal_zip_names_and_unknown_identities() {
        let visible = crate::file_type_visibility::FileTypeVisibility::default();
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["gif".into()].into_iter().collect(),
            ..Default::default()
        };
        // These are released ZipDir keys, whose inner names may contain literal pipes.
        let one = "zipdir:book|autocrop:one/";
        let two = "zipdir:book|autocrop:two/";
        for key in [
            one,
            two,
            "zipdir:chapter/|autocrop:v1:rtl/",
            "zipdir:chapter/|autocrop:v1:ltr/",
            "zipdir:chapter/|autocrop:v1:rtl|suffix/",
            "zipdir:chapter/|autocrop:v1:ltr|suffix/",
            "zipdir:chapter/|types:0000000000000001|suffix/",
            "zipthumb:a.zip|autocrop:v5:ltr",
            "zipdir:chapter/|types:not-a-fingerprint/",
        ] {
            assert_eq!(representative_cache_key_for_policy(key, &visible), key);
            let scoped = format!("{key}|types:{:016x}", policy.fingerprint());
            assert_eq!(representative_cache_key_for_policy(key, &policy), scoped);
            assert_eq!(representative_cache_key_for_policy(&scoped, &visible), key);
        }
        assert_ne!(
            representative_cache_key_for_policy(one, &visible),
            representative_cache_key_for_policy(two, &visible)
        );
    }

    #[test]
    fn cover_crop_offers_exif_upright_original_before_cropping_and_keeps_native_dims() {
        let original = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(12, 8, |x, y| {
            image::Rgb([x as u8, y as u8, 99])
        }));
        let crop = manual_cover_crop([250_000, 250_000, 750_000, 750_000]);
        for orientation in 1..=8 {
            let upright = apply_orientation(original.clone(), orientation);
            let dims = (upright.width(), upright.height());
            let expected_pixel = upright.to_rgb8().get_pixel(dims.0 / 4, dims.1 / 4).0;
            let (image, source_dims, layout_dims, offered) = prepare_cover_thumbnail_raster(
                upright,
                Some((dims.0 * 10, dims.1 * 10)),
                Some((123, 456)),
                Some(crop),
                |raster, source| {
                    assert_eq!((raster.width(), raster.height()), dims);
                    assert_eq!(source, (dims.0 * 10, dims.1 * 10));
                    raster.to_rgb8().get_pixel(0, 0).0
                },
            );
            assert_eq!((image.width(), image.height()), (dims.0 / 2, dims.1 / 2));
            assert_eq!(image.to_rgb8().get_pixel(0, 0).0, expected_pixel);
            assert_eq!(source_dims, Some((dims.0 * 5, dims.1 * 5)));
            assert_eq!(layout_dims, None);
            assert_ne!(offered, expected_pixel);
        }
    }

    #[test]
    fn cover_crop_widens_jpeg_dct_in_upright_coordinates_and_caps_decode_targets() {
        let image = image::RgbImage::from_pixel(1600, 800, image::Rgb([40, 80, 160]));
        let jpeg = turbojpeg::compress_image(&image, 85, turbojpeg::Subsamp::Sub2x2)
            .unwrap()
            .to_vec();
        let crop = manual_cover_crop([0, 0, 250_000, 500_000]);
        for orientation in [1, 6] {
            let payload = orientation_exif_payload(orientation);
            let len = payload.len() + 2;
            let mut bytes = jpeg[..2].to_vec();
            bytes.extend([0xff, 0xe1, (len >> 8) as u8, len as u8]);
            bytes.extend(payload);
            bytes.extend_from_slice(&jpeg[2..]);
            let (_, normal) = decode_jpeg_turbo_scaled_from_bytes(&bytes, 256).unwrap();
            let (decoded, stats) =
                decode_jpeg_turbo_scaled_from_bytes_with_crop(&bytes, 256, Some(crop)).unwrap();
            assert!(stats.scale_num > normal.scale_num);
            let upright = apply_orientation(decoded, orientation);
            let (_, _, width, height) = crop.pixel_bounds(upright.width(), upright.height());
            assert!(width.max(height) >= 256);
        }
        assert_eq!(
            cover_crop_decode_target(256, (2000.0, 1000.0), crop, 8192),
            1024
        );
        assert_eq!(
            cover_crop_decode_target(256, (1000.0, 2000.0), crop, 8192),
            512
        );
        assert_eq!(
            cover_crop_decode_target(
                1000,
                (2000.0, 1000.0),
                manual_cover_crop([0, 0, 10_000, 10_000]),
                8192
            ),
            8192
        );
        assert_eq!(
            cover_crop_decode_target(1000, (2000.0, 1000.0), crop, 2000),
            2000
        );
    }

    fn run_cover_crop_request(
        request: &mut LoadRequest,
        catalog: &Arc<crate::catalog::CatalogDb>,
        pins: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    ) -> Vec<ThumbMsg> {
        run_cover_crop_request_with_size(request, catalog, pins, 64)
    }

    fn run_cover_crop_request_with_size(
        request: &mut LoadRequest,
        catalog: &Arc<crate::catalog::CatalogDb>,
        pins: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
        display_px: u32,
    ) -> Vec<ThumbMsg> {
        // Source-generation fixtures explicitly select SourceOnly; an empty S1
        // record alone no longer bypasses the DB. CacheOnly also exercises memory hits.
        let map = std::sync::RwLock::new(if request.source_policy == LoadSourcePolicy::CacheOnly {
            catalog.load_all().unwrap()
        } else {
            HashMap::new()
        });
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        process_load_request(
            request,
            &map,
            &tx,
            Some(catalog),
            64,
            75,
            display_px,
            make_decision(CachePolicy::Always, 0, 0),
            &done,
            &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            pins,
            None,
            None,
            None,
        );
        assert_eq!(done.load(Ordering::Relaxed), 1);
        rx.try_iter().collect()
    }

    fn auto_cover_jacket() -> image::DynamicImage {
        crate::cover_auto_sample::rar_tests::fixture_jacket()
    }

    #[test]
    fn auto_cover_crop_zip_worker_saves_full_material_and_cache_only_reuses_exact_identity() {
        use std::io::Write;
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("book.zip");
        let mut cover = std::io::Cursor::new(Vec::new());
        auto_cover_jacket()
            .write_to(&mut cover, image::ImageFormat::Png)
            .unwrap();
        let mut body = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(70, 100)
            .write_to(&mut body, image::ImageFormat::Png)
            .unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for i in 0..9 {
            zip.start_file(
                format!("{i:03}.png"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(if i == 0 {
                cover.get_ref()
            } else {
                body.get_ref()
            })
            .unwrap();
        }
        zip.finish().unwrap();
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&temp.path().join("cache"), temp.path()).unwrap(),
        );
        let mut request = LoadRequest {
            path: path.clone(),
            zip_entry: Some("000.png".into()),
            cache_key_override: Some("zipthumb:book.zip".into()),
            source_policy: LoadSourcePolicy::SourceOnly,
            force_cache: true,
            mtime: 7,
            file_size: 9,
            ..Default::default()
        };
        request.set_auto_cover_crop(Some(crate::cover_auto_crop::AutoCropIdentity::new(
            crate::settings::ReadingDirection::Rtl,
        )));
        let messages = run_cover_crop_request(&mut request, &catalog, None);
        let pixels = messages.iter().find_map(ThumbMsg::pixels).unwrap();
        let dims = pixels.source_dims.unwrap();
        assert_eq!(dims, (892, 512));
        let material = pixels.auto_material;
        auto_material_assert_roi(material, pixels.image.resolution(), 64);
        assert_eq!(pixels.layout_dims, None);
        let key = cache_key_for_request(&request).unwrap().into_owned();
        let stored = catalog.load_one(&key).unwrap().unwrap();
        assert_eq!(stored.source_dims, Some(dims));
        assert_eq!(stored.auto_material, material);
        assert!(catalog.load_one("zipthumb:book.zip").unwrap().is_none());
        // An excluded pinned leaf uses its substitute's pixels and automatic
        // instruction, but publishes under the original pinned identity (K3).
        let mut fallback = request.clone();
        fallback
            .file_type_visibility
            .excluded_extensions
            .insert("gif".into());
        fallback.cache_key_override = Some("zipthumb:substitute.zip".into());
        fallback.set_auto_cover_crop(None);
        let fallback_key = cache_key_for_request(&fallback).unwrap().into_owned();
        let mut excluded = request.clone();
        excluded.zip_entry = Some("missing.gif".into());
        excluded.file_type_visibility = fallback.file_type_visibility.clone();
        excluded.cache_key_override = Some("zipthumb:book.zip#pin:excluded-page".into());
        excluded.epub_pin_fallback = Some(PinFallback::Automatic(Box::new(fallback)));
        excluded.set_auto_cover_crop(request.auto_cover_crop);
        let pinned_key = cache_key_for_request(&excluded).unwrap().into_owned();
        let messages = run_cover_crop_request(&mut excluded, &catalog, None);
        assert_eq!(
            messages
                .iter()
                .find_map(ThumbMsg::pixels)
                .unwrap()
                .source_dims,
            Some(dims)
        );
        assert_eq!(
            catalog.load_one(&pinned_key).unwrap().unwrap().source_dims,
            Some(dims)
        );
        assert!(catalog.load_one(&fallback_key).unwrap().is_none());
        std::fs::remove_file(&path).unwrap();
        request.source_policy = LoadSourcePolicy::CacheOnly;
        let messages = run_cover_crop_request(&mut request, &catalog, None);
        assert_eq!(
            messages
                .iter()
                .find_map(ThumbMsg::pixels)
                .unwrap()
                .source_dims,
            Some(dims)
        );
    }

    #[test]
    fn auto_cover_crop_pdf_fixed_analysis_keeps_password_and_read_lease() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("book.epub");
        let read = Some(crate::pdf_loader::generation_target_for_test(
            &path, 17, 4096,
        ));
        let observed = Arc::new(Mutex::new(Vec::new()));
        let jacket = auto_cover_jacket();
        let mut first = cover_only_pdf_result();
        first.image = jacket.resize_exact(224, 128, image::imageops::FilterType::CatmullRom);
        first.page_size_points = crate::pdf_loader::PdfPageSizePoints {
            width: 892.0,
            height: 512.0,
        };
        let mut second = cover_only_pdf_result();
        second.image = jacket.resize_exact(1784, 1024, image::imageops::FilterType::CatmullRom);
        let mut sizes = vec![(70.0, 100.0); 9];
        sizes[0] = (892.0, 512.0);
        AUTO_CROP_PDF_FIXTURE.with(|current| {
            *current.borrow_mut() = Some(AutoCropPdfFixture {
                sizes,
                renders: [first, second].into_iter().collect(),
                observed: Arc::clone(&observed),
            })
        });
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let identity =
            crate::cover_auto_crop::AutoCropIdentity::new(crate::settings::ReadingDirection::Rtl);
        load_one_cached(
            None,
            &path,
            None,
            None,
            None,
            Some(0),
            read.as_ref(),
            &crate::pdf_passwords::PdfCredential::Plain("session password".into()),
            None,
            0,
            &tx,
            None.into(),
            None,
            7,
            9,
            &done,
            64,
            75,
            256,
            make_decision(CachePolicy::Off, 0, 0),
            &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
            None,
            true,
            1,
            1,
            ThumbnailRequestId::Registered(109),
            crate::pdf_loader::PdfRenderValidity::Unscoped,
            crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
            false,
            false,
            None,
            None,
            None,
            LoadRequestSource::Original,
            None,
            None,
            CoverIdentity::Page(crate::adjustment_db::normalize_path(&path)),
            None,
            None,
            Some(ResolvedAutoCover {
                identity,
                input: AutoCoverInput::Container,
            }),
            None,
            None,
        );
        assert_eq!(done.load(Ordering::Relaxed), 1);
        let messages: Vec<_> = rx.try_iter().collect();
        let pixels = messages.iter().find_map(ThumbMsg::pixels).unwrap();
        assert_eq!(pixels.source_dims, Some((1784, 1024)));
        auto_material_assert_roi(pixels.auto_material, pixels.image.resolution(), 256);
        AUTO_CROP_PDF_FIXTURE
            .with(|current| assert!(current.borrow_mut().take().unwrap().renders.is_empty()));
        let observed = observed.lock().unwrap();
        assert_eq!(observed.len(), 4);
        assert_eq!(observed[0].render, Some((0, 256)));
        assert_eq!(observed[1].render, None);
        assert_eq!(observed[2].render, None);
        assert_eq!(observed[3].render, Some((0, 1784)));
        for request in observed.iter() {
            assert_eq!(request.password.as_deref(), Some("session password"));
            assert_eq!(request.read_address, observed[0].read_address);
            assert_eq!(request.read.as_ref(), read.as_ref());
        }
    }

    #[test]
    fn cover_crop_worker_direct_zip_and_pdf_store_selected_pixels_and_dimensions() {
        use crate::folder_thumb_pins::{FileKind, FolderPin, FolderPinSource, PinKeyMode};
        use std::io::Write;
        let tmp = TempDir::new().unwrap();
        let page = tmp.path().join("cover.png");
        image::RgbImage::from_fn(12, 8, |x, _| {
            image::Rgb(if x < 6 { [220, 20, 20] } else { [20, 20, 220] })
        })
        .save(&page)
        .unwrap();
        let zip_path = tmp.path().join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("cover.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(&page).unwrap()).unwrap();
        zip.finish().unwrap();
        let pdf_path = tmp.path().join("book.pdf");
        std::fs::write(&pdf_path, b"fixture pdf").unwrap();
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("cache"), tmp.path()).unwrap(),
        );
        let crop = manual_cover_crop([500_000, 0, 1_000_000, 1_000_000]);
        for (base, source) in [
            (
                "folderthumb:folder",
                FolderPinSource::File {
                    rel: "cover.png".into(),
                    kind: FileKind::Image,
                },
            ),
            (
                "zipthumb:book.zip",
                FolderPinSource::ZipEntry {
                    zip_rel: "book.zip".into(),
                    entry: "cover.png".into(),
                },
            ),
            (
                "pdfthumb:book.pdf",
                FolderPinSource::PdfPage {
                    pdf_rel: "book.pdf".into(),
                    page: 0,
                },
            ),
        ] {
            let pin = FolderPin {
                source,
                cover_crop: Some(crop),
            };
            let target = crate::folder_thumb_pins::resolve_pin_target(tmp.path(), &pin).unwrap();
            let mut req = LoadRequest {
                path: target.abs_path.clone(),
                zip_entry: target.zip_entry.clone(),
                pdf_page: target.pdf_page,
                mtime: target.mtime,
                file_size: target.file_size,
                source_policy: LoadSourcePolicy::SourceOnly,
                resolve_override: Some(ResolveStrategy::DirectImage),
                force_cache: true,
                ..Default::default()
            };
            target.assign_to_load_request(&mut req, base, PinKeyMode::Exact, None);
            let messages = if req.pdf_page.is_some() {
                let mut result = cover_only_pdf_result();
                result.image = image::open(&page).unwrap();
                with_pdf_render_result(result, || run_cover_crop_request(&mut req, &catalog, None))
            } else {
                run_cover_crop_request(&mut req, &catalog, None)
            };
            let pixels = messages.iter().find_map(ThumbMsg::pixels).unwrap();
            assert_eq!(pixels.source_dims, Some((6, 8)));
            assert_eq!(pixels.layout_dims, None);
            assert_eq!(pixels.image.resolution(), [6, 8]);
            assert!(pixels.image.pixels()[0].b() > pixels.image.pixels()[0].r());
            let key = cache_key_for_request(&req).unwrap();
            let row = catalog.load_one(&key).unwrap().unwrap();
            assert_eq!(row.source_dims, Some((6, 8)));
            assert_eq!(row.layout_dims, None);
            assert_eq!(row.cover, pixels.cover);
        }
    }

    #[test]
    fn cover_crop_pdf_render_boundary_widens_target_with_same_lease_and_password() {
        for leased in [false, true] {
            for cropped in [false, true] {
                let tmp = TempDir::new().unwrap();
                let path = tmp
                    .path()
                    .join(if leased { "book.epub" } else { "book.pdf" });
                let read =
                    leased.then(|| crate::pdf_loader::generation_target_for_test(&path, 17, 4096));
                let observed = Arc::new(Mutex::new(Vec::new()));
                let mut result = cover_only_pdf_result();
                result.page_count = 2;
                result.page_size_points = crate::pdf_loader::PdfPageSizePoints {
                    width: 2000.0,
                    height: 1000.0,
                };
                let _scope = PdfRenderFixtureScope::install(PdfRenderFixture {
                    result: Ok(result),
                    cancel_on_reply: None,
                    observed_policy: Arc::new(Mutex::new(None)),
                    observed_validity: None,
                    observed_requests: Some(Arc::clone(&observed)),
                });
                let (tx, rx) = mpsc::channel();
                let done = Arc::new(AtomicUsize::new(0));
                load_one_cached(
                    None,
                    &path,
                    None,
                    None,
                    None,
                    Some(1),
                    read.as_ref(),
                    &crate::pdf_passwords::PdfCredential::Plain("session password".into()),
                    None,
                    0,
                    &tx,
                    None.into(),
                    None,
                    7,
                    9,
                    &done,
                    64,
                    75,
                    64,
                    make_decision(CachePolicy::Off, 0, 0),
                    &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
                    None,
                    true,
                    1,
                    1,
                    ThumbnailRequestId::Registered(109),
                    crate::pdf_loader::PdfRenderValidity::Unscoped,
                    crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
                    false,
                    false,
                    None,
                    None,
                    None,
                    LoadRequestSource::Original,
                    None,
                    None,
                    CoverIdentity::Page(crate::adjustment_db::normalize_path(&path)),
                    None,
                    cropped.then(|| manual_cover_crop([750_000, 0, 1_000_000, 1_000_000])),
                    None,
                    None,
                    None,
                );
                assert_eq!(done.load(Ordering::Relaxed), 1);
                assert!(rx.try_iter().any(|message| message.pixels().is_some()));
                let observed = observed.lock().unwrap();
                assert_eq!(observed.len(), if cropped { 2 } else { 1 });
                for request in observed.iter() {
                    assert_eq!(request.path, path);
                    assert_eq!(request.read.as_ref(), read.as_ref());
                    assert_eq!(request.password.as_deref(), Some("session password"));
                }
                if cropped {
                    assert_eq!(observed[0].render, None);
                    // Both boundaries borrow the exact same ReadTarget instance (and lease).
                    assert_eq!(observed[0].read_address, observed[1].read_address);
                    assert_eq!(observed[0].read_address.is_some(), leased);
                }
                // A 2000x1000 page's right quarter is 500x1000: target doubles.
                assert_eq!(
                    observed.last().unwrap().render,
                    Some((1, if cropped { 128 } else { 64 }))
                );
            }
        }
    }

    #[test]
    fn auto_cover_crop_parent_reads_raw_and_media_pin_writer_without_auto_identity() {
        use crate::folder_thumb_pins::{FolderPinSource, PinKeyMode};
        let identity =
            crate::cover_auto_crop::AutoCropIdentity::new(crate::settings::ReadingDirection::Rtl);
        let policy = crate::file_type_visibility::FileTypeVisibility::default();
        for entry in ["cover.jpg", "cover.cr3", "movie.mp4", "audio.mp3"] {
            let temp = TempDir::new().unwrap();
            let root = temp.path().join("library");
            std::fs::create_dir(&root).unwrap();
            let book = root.join("book.zip");
            std::fs::write(&book, b"cached row must avoid archive decoding").unwrap();
            let cache_dir = temp.path().join("cache");
            let pins =
                crate::folder_thumb_pins::FolderThumbPinDb::open_at(&temp.path().join("pins.db"))
                    .unwrap();
            let source = FolderPinSource::ZipEntry {
                zip_rel: String::new(),
                entry: entry.into(),
            };
            pins.set(&book, &source).unwrap();
            let target = crate::folder_thumb_pins::resolve_pin_target(&book, &source).unwrap();
            let key = target.pinned_cache_key("zipthumb:book.zip", PinKeyMode::Exact, None);
            let key = representative_cache_key_for_policy_with_auto(
                &key,
                &policy,
                (entry == "cover.jpg").then_some(identity),
            );
            let stamp = crate::catalog::file_stamp(&std::fs::metadata(&book).unwrap());
            let catalog = crate::catalog::CatalogDb::open(&cache_dir, &root).unwrap();
            catalog
                .save_thumb_bytes(
                    &key,
                    stamp.0,
                    stamp.1,
                    Some((7, 11)),
                    &fixture_webp(),
                    &CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
            let (selected, _) = select_folder_thumb_image_with_policy_and_auto(
                &root,
                SortOrder::Numeric,
                2,
                Some(&pins),
                &cache_dir,
                None,
                &policy,
                Some(identity),
            );
            let Some(FolderThumbResolution::CachedPinned(cached)) = selected else {
                panic!("must use the child's actual leaf type for {entry}: {key}");
            };
            assert_eq!(cached.cache_key, key);
        }
    }

    #[test]
    fn auto_cover_crop_parent_reads_each_child_writer_identity_without_recropping() {
        use crate::folder_thumb_pins::{FolderPin, FolderPinSource, PinKeyMode};
        let identity =
            crate::cover_auto_crop::AutoCropIdentity::new(crate::settings::ReadingDirection::Rtl);
        let policy = crate::file_type_visibility::FileTypeVisibility::default();
        for manual in [false, true] {
            let temp = TempDir::new().unwrap();
            let root = temp.path().join("library");
            std::fs::create_dir(&root).unwrap();
            let book = root.join("book.pdf");
            std::fs::write(&book, b"not rendered").unwrap();
            let cache_dir = temp.path().join("cache");
            let pins =
                crate::folder_thumb_pins::FolderThumbPinDb::open_at(&temp.path().join("pins.db"))
                    .unwrap();
            let crop = manual.then(|| manual_cover_crop([0, 0, 500_000, 1_000_000]));
            let mut key = "pdfthumb:book.pdf".to_owned();
            let stamp = crate::catalog::file_stamp(&std::fs::metadata(&book).unwrap());
            if manual {
                let pin = FolderPin {
                    source: FolderPinSource::PdfPage {
                        pdf_rel: String::new(),
                        page: 0,
                    },
                    cover_crop: crop,
                };
                pins.set_with_cover_crop(&book, &pin.source, crop).unwrap();
                let target = crate::folder_thumb_pins::resolve_pin_target(&book, &pin).unwrap();
                key = target.pinned_cache_key(&key, PinKeyMode::Exact, None);
            }
            key = representative_cache_key_for_policy_with_auto(
                &key,
                &policy,
                (!manual).then_some(identity),
            );
            let catalog = crate::catalog::CatalogDb::open(&cache_dir, &root).unwrap();
            catalog
                .save_thumb_bytes(
                    &key,
                    stamp.0,
                    stamp.1,
                    Some((7, 11)),
                    &fixture_webp(),
                    &CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
            let (selected, _) = select_folder_thumb_image_with_policy_and_auto(
                &root,
                SortOrder::Numeric,
                2,
                Some(&pins),
                &cache_dir,
                None,
                &policy,
                Some(identity),
            );
            let Some(FolderThumbResolution::CachedPinned(cached)) = selected else {
                panic!("must read the child writer key: {key}");
            };
            assert_eq!(cached.cache_key, key);
            assert_eq!(cached.source_dims, Some((7, 11)));
        }
        let temp = TempDir::new().unwrap();
        let fixture = prepare_pdf_pin_fixture(&temp, 3);
        let key = save_pdf_pin_webp(&fixture, 3, &fixture_webp());
        let (selected, _) = select_folder_thumb_image_with_policy_and_auto(
            &fixture.root,
            SortOrder::Numeric,
            3,
            Some(&fixture.pin_db),
            &fixture.cache_dir,
            None,
            &policy,
            Some(identity),
        );
        let Some(FolderThumbResolution::CachedPinned(cached)) = selected else {
            panic!("explicit folder pin keeps its released writer key");
        };
        assert_eq!(cached.cache_key, key);
    }

    fn favorite_cover_auto_crop_settings(
        parent: &Path,
        child: &Path,
        parent_on: bool,
        child_on: bool,
    ) -> crate::settings::Settings {
        use crate::settings::{FavoriteCoverAutoCropPreference as Preference, FavoriteEntry};
        let mut parent_favorite = FavoriteEntry::new("parent".into(), parent.to_owned());
        parent_favorite.cover_auto_crop = if parent_on {
            Preference::On
        } else {
            Preference::Off
        };
        let mut child_favorite = FavoriteEntry::new("child".into(), child.to_owned());
        child_favorite.cover_auto_crop = if child_on {
            Preference::On
        } else {
            Preference::Off
        };
        crate::settings::Settings {
            favorites: vec![parent_favorite, child_favorite],
            thumb_cover_auto_crop_binding: crate::settings::ReadingDirection::Rtl,
            ..Default::default()
        }
    }

    #[test]
    fn favorite_cover_auto_crop_parent_reads_opposite_child_writer_identity() {
        use crate::cover_auto_crop::CoverAutoCropScope;
        for parent_on in [false, true] {
            let temp = TempDir::new().unwrap();
            let parent = temp.path().join("library");
            let child = parent.join("nested");
            std::fs::create_dir_all(&child).unwrap();
            let book = child.join("book.pdf");
            std::fs::write(&book, b"cache-only selection must not render this PDF").unwrap();
            let cache = temp.path().join("cache");
            let pins =
                crate::folder_thumb_pins::FolderThumbPinDb::open_at(&temp.path().join("pins.db"))
                    .unwrap();
            let settings =
                favorite_cover_auto_crop_settings(&parent, &child, parent_on, !parent_on);
            let scope = CoverAutoCropScope::from_settings(&settings);
            let mut writer = LoadRequest {
                path: book.clone(),
                cache_key_override: Some("pdfthumb:book.pdf".into()),
                cover_auto_crop_scope: scope.clone(),
                ..Default::default()
            };
            writer.set_auto_cover_crop(scope.identity_for(&book));
            let child_key = cache_key_for_request(&writer).unwrap().into_owned();
            save_archive_tile(&cache, &child, &book, &child_key);

            let (selected, proof) = select_folder_thumb_image_with_policy_and_scope(
                &parent,
                SortOrder::Numeric,
                2,
                Some(&pins),
                &cache,
                None,
                &settings.file_type_visibility,
                &scope,
                scope.identity_for(&parent),
                false,
                None,
            );
            let Some(FolderThumbResolution::CachedPinned(cached)) = selected else {
                panic!("parent must read the nested favorite's completed child row");
            };
            assert_eq!(cached.cache_key, child_key);
            assert_eq!(cached.source_path, book);
            assert_eq!(
                proof.unwrap().winner.archive_row_key.as_deref(),
                Some(child_key.as_str())
            );

            let mut request = LoadRequest {
                path: parent.clone(),
                cache_key_override: folder_thumb_auto_cache_key_for_path(
                    &parent,
                    false,
                    SortOrder::Numeric,
                    2,
                ),
                folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
                cover_auto_crop_scope: scope.clone(),
                ..Default::default()
            };
            request.set_auto_cover_crop(scope.identity_for(&parent));
            let expected = if parent_on {
                "folderthumb:auto-v3:numeric:d2:library|autocrop:v4:rtl"
            } else {
                "folderthumb:auto-v3:numeric:d2:library"
            };
            assert_eq!(cache_key_for_request(&request).as_deref(), Some(expected));
        }
    }

    #[test]
    fn favorite_cover_auto_crop_child_save_and_delete_missing_invalidate_parent_proof() {
        use crate::cover_auto_crop::CoverAutoCropScope;
        use crate::settings::FavoriteCoverAutoCropPreference as Preference;
        let temp = TempDir::new().unwrap();
        let parent = temp.path().join("library");
        let child = parent.join("nested");
        std::fs::create_dir_all(&child).unwrap();
        let book = child.join("book.pdf");
        std::fs::write(&book, b"cache-only PDF").unwrap();
        let cache = temp.path().join("cache");
        let pins =
            crate::folder_thumb_pins::FolderThumbPinDb::open_at(&temp.path().join("pins.db"))
                .unwrap();
        let mut settings = favorite_cover_auto_crop_settings(&parent, &child, true, false);
        let original_scope = CoverAutoCropScope::from_settings(&settings);
        let base = "pdfthumb:book.pdf";
        let auto =
            crate::cover_auto_crop::AutoCropIdentity::new(crate::settings::ReadingDirection::Rtl);
        let auto_key = representative_cache_key_for_policy_with_auto(
            base,
            &settings.file_type_visibility,
            Some(auto),
        );
        // Both variants already exist: reading either must leave revisions unchanged.
        save_archive_tile(&cache, &child, &book, base);
        save_archive_tile(&cache, &child, &book, &auto_key);
        let select = |scope: &CoverAutoCropScope| {
            select_folder_thumb_image_with_policy_and_scope(
                &parent,
                SortOrder::Numeric,
                2,
                Some(&pins),
                &cache,
                None,
                &crate::file_type_visibility::FileTypeVisibility::default(),
                scope,
                scope.identity_for(&parent),
                false,
                None,
            )
        };
        let (selected, proof) = select(&original_scope);
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(ref row)) if row.cache_key == base)
        );
        let mut request = LoadRequest {
            path: parent.clone(),
            cache_key_override: folder_thumb_auto_cache_key_for_path(
                &parent,
                false,
                SortOrder::Numeric,
                2,
            ),
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            cover_auto_crop_scope: original_scope,
            ..Default::default()
        };
        request.set_auto_cover_crop(request.cover_auto_crop_scope.identity_for(&parent));
        let parent_key = cache_key_for_request(&request).unwrap().into_owned();
        let parent_catalog = crate::catalog::CatalogDb::open(&cache, temp.path()).unwrap();
        parent_catalog
            .save_auto_folder_bytes(
                &parent_key,
                0,
                0,
                None,
                None,
                &fixture_webp(),
                proof.as_ref(),
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let old_row = parent_catalog.load_one(&parent_key).unwrap().unwrap();

        settings.favorites[1].cover_auto_crop = Preference::On;
        let changed_scope = CoverAutoCropScope::from_settings(&settings);
        request.cover_auto_crop_scope = changed_scope.clone();
        request.set_auto_cover_crop(changed_scope.identity_for(&parent));
        assert_eq!(
            cache_key_for_request(&request).as_deref(),
            Some(parent_key.as_str())
        );
        let (selected, _) = select(&changed_scope);
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(ref row)) if row.cache_key == auto_key)
        );
        assert!(
            folder_cached_row_usable_in_cache_dir_with_pins(
                &request,
                &old_row,
                &cache,
                Some(&pins),
            ),
            "changing the scope and reading an existing child row may retain the old parent"
        );

        save_archive_tile(&cache, &child, &book, &auto_key);
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &old_row,
            &cache,
            Some(&pins),
        ));
        let (selected, proof) = select(&changed_scope);
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(ref row)) if row.cache_key == auto_key)
        );
        let updated_row = proof_entry(proof.unwrap());
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &updated_row,
            &cache,
            Some(&pins),
        ));

        settings.favorites[1].cover_auto_crop = Preference::Off;
        let off_scope = CoverAutoCropScope::from_settings(&settings);
        request.cover_auto_crop_scope = off_scope.clone();
        request.set_auto_cover_crop(off_scope.identity_for(&parent));
        assert_eq!(
            cache_key_for_request(&request).as_deref(),
            Some(parent_key.as_str())
        );
        let keys = crate::app::folder_thumb_existing_keys_for_with_auto_crop(
            &crate::grid_item::GridItem::PdfFile(book.clone()),
            Some(crate::catalog::file_stamp(
                &std::fs::metadata(&book).unwrap(),
            )),
            &Default::default(),
            Some(&pins),
            Some(SortOrder::Numeric),
            2,
            false,
            &settings.file_type_visibility,
            off_scope.identity_for(&book),
        );
        let child_catalog = crate::catalog::CatalogDb::open(&cache, &child).unwrap();
        child_catalog
            .delete_missing(&keys.into_iter().collect())
            .unwrap();
        assert!(child_catalog.load_one(base).unwrap().is_some());
        assert!(child_catalog.load_one(&auto_key).unwrap().is_none());
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &updated_row,
            &cache,
            Some(&pins),
        ));
        let (selected, _) = select(&off_scope);
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(ref row)) if row.cache_key == base)
        );
    }

    #[test]
    fn cover_crop_child_image_pin_is_inherited_and_crop_change_invalidates_selection() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        let page = child.join("cover.png");
        image::RgbImage::new(12, 8).save(&page).unwrap();
        let pins = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        let source = FolderPinSource::File {
            rel: "cover.png".into(),
            kind: FileKind::Image,
        };
        let crop = manual_cover_crop([500_000, 0, 1_000_000, 1_000_000]);
        pins.set_with_cover_crop(&child, &source, Some(crop))
            .unwrap();
        let key =
            folder_thumb_auto_cache_key_for_path(&root, false, SortOrder::Numeric, 2).unwrap();
        let mut request = LoadRequest {
            path: root.clone(),
            cache_key_override: Some(key.clone()),
            folder_thumb_sort: Some(SortOrder::Numeric),
            folder_thumb_depth: 2,
            source_policy: LoadSourcePolicy::SourceOnly,
            force_cache: true,
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        };
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("cache"), tmp.path()).unwrap(),
        );
        let messages = run_cover_crop_request(&mut request, &catalog, Some(&pins));
        assert_eq!(
            messages
                .iter()
                .find_map(ThumbMsg::pixels)
                .unwrap()
                .source_dims,
            Some((6, 8))
        );
        let row = catalog.load_one(&key).unwrap().unwrap();
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &row,
            &tmp.path().join("cache"),
            Some(&pins)
        ));
        pins.set_with_cover_crop(
            &child,
            &source,
            Some(manual_cover_crop([0, 0, 500_000, 1_000_000])),
        )
        .unwrap();
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &row,
            &tmp.path().join("cache"),
            Some(&pins)
        ));
    }

    #[test]
    fn cover_crop_excluded_pin_fallback_never_writes_uncropped_pixels_to_crop_key() {
        use crate::folder_thumb_pins::{FolderPin, FolderPinSource, PinKeyMode};
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        image::RgbImage::new(12, 8)
            .save(root.join("cover.png"))
            .unwrap();
        let archive = root.join("book.cbz");
        visibility_archive_fixture(&archive);
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["zip".into()].into_iter().collect(),
            ..Default::default()
        };
        let target = crate::folder_thumb_pins::resolve_pin_target(
            &root,
            &FolderPin {
                source: FolderPinSource::ZipEntry {
                    zip_rel: "book.cbz".into(),
                    entry: "inner.zip/page.png".into(),
                },
                cover_crop: Some(manual_cover_crop([0, 0, 500_000, 1_000_000])),
            },
        )
        .unwrap();
        let fallback = LoadRequest {
            path: root.clone(),
            cache_key_override: Some("folderthumb:fallback".into()),
            folder_thumb_sort: Some(SortOrder::Numeric),
            file_type_visibility: policy.clone(),
            force_cache: true,
            source_policy: LoadSourcePolicy::SourceOnly,
            ..Default::default()
        };
        let fallback_key = cache_key_for_request(&fallback).unwrap().into_owned();
        let mut request = LoadRequest {
            path: target.abs_path.clone(),
            zip_entry: target.zip_entry.clone(),
            mtime: target.mtime,
            file_size: target.file_size,
            resolve_override: Some(ResolveStrategy::DirectImage),
            file_type_visibility: policy,
            force_cache: true,
            source_policy: LoadSourcePolicy::SourceOnly,
            epub_pin_fallback: Some(PinFallback::Automatic(Box::new(fallback))),
            ..Default::default()
        };
        target.assign_to_load_request(&mut request, "folderthumb:root", PinKeyMode::Exact, None);
        let crop_key = cache_key_for_request(&request).unwrap().into_owned();
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("cache"), tmp.path()).unwrap(),
        );
        let messages = run_cover_crop_request(&mut request, &catalog, None);
        assert_eq!(
            messages
                .iter()
                .find_map(ThumbMsg::pixels)
                .unwrap()
                .source_dims,
            Some((12, 8))
        );
        assert!(catalog.load_one(&crop_key).unwrap().is_none());
        assert_eq!(
            catalog
                .load_one(&fallback_key)
                .unwrap()
                .unwrap()
                .source_dims,
            Some((12, 8))
        );
    }

    #[test]
    fn cover_crop_bypasses_ready_edit_preview_and_preserves_individual_color_adjustment() {
        use crate::folder_thumb_pins::{FileKind, FolderPin, FolderPinSource, PinKeyMode};
        let data = crate::data_dir::TestDataDirGuard::new();
        let root = data.path().join("cover-crop-preview");
        std::fs::create_dir_all(&root).unwrap();
        let page = root.join("cover.png");
        image::RgbImage::from_pixel(12, 8, image::Rgb([40, 40, 40]))
            .save(&page)
            .unwrap();
        let source = FolderPinSource::File {
            rel: "cover.png".into(),
            kind: FileKind::Image,
        };
        let target = crate::folder_thumb_pins::resolve_pin_target(
            &root,
            &FolderPin {
                source,
                cover_crop: Some(manual_cover_crop([0, 0, 500_000, 1_000_000])),
            },
        )
        .unwrap();
        let key = crate::adjustment_db::normalize_path(&page);
        let adjustments =
            crate::adjustment_db::AdjustmentDb::open_at(&data.path().join("adjustments.db"))
                .unwrap();
        let mut params = crate::adjustment::AdjustParams::default();
        params.brightness = 50.0;
        adjustments.set_page_params(&key, &params).unwrap();
        let previews = crate::edit_preview_cache::EditPreviewCacheService::open().unwrap();
        previews.save(
            key.clone(),
            target.mtime,
            target.file_size,
            None,
            crate::page_dims::CanonicalPageDimensions::new(12, 8),
            None,
            Arc::new(egui::ColorImage::filled(
                [12, 8],
                egui::Color32::from_rgb(0, 220, 0),
            )),
            None,
            None,
            crate::edit_preview_cache::DEFAULT_MAX_BYTES,
            None,
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match previews.try_recv() {
                Ok(crate::edit_preview_cache::EditPreviewEvent::Saved { item_key }) => {
                    assert_eq!(item_key, key);
                    break;
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(mpsc::TryRecvError::Disconnected) => panic!("preview service disconnected"),
            }
        }
        let db = previews.db();
        let mut request = LoadRequest {
            path: page,
            // Match the real pin producer: the outer folder key reads a leaf file.
            resolve_override: Some(ResolveStrategy::DirectImage),
            mtime: target.mtime,
            file_size: target.file_size,
            pinned_page_adjustment_key: Some(key.clone()),
            ..Default::default()
        };
        target.assign_to_load_request(
            &mut request,
            "folderthumb:cover-crop-preview",
            PinKeyMode::Exact,
            None,
        );
        assert!(request.edit_preview_key.is_none());
        // Even a legacy producer carrying the key must not override a manual region.
        request.edit_preview_key = Some(key);
        for (cropped, automatic) in [(false, false), (false, true), (true, false)] {
            let mut req = request.clone();
            if !cropped {
                req.cover_crop = None;
            }
            if automatic {
                req.cache_key_override = Some("zipthumb:preview.zip#pin:page".into());
                let identity = crate::cover_auto_crop::AutoCropIdentity::new(
                    crate::settings::ReadingDirection::Rtl,
                );
                req.set_auto_cover_crop(Some(identity));
                assert_eq!(req.auto_cover_crop, Some(identity));
            }
            let map = std::sync::RwLock::new(HashMap::new());
            let (tx, rx) = mpsc::channel();
            let done = Arc::new(AtomicUsize::new(0));
            process_load_request(
                &mut req,
                &map,
                &tx,
                None,
                64,
                75,
                64,
                make_decision(CachePolicy::Off, 0, 0),
                &done,
                &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
                None,
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(1)),
                None,
                None,
                Some(&db),
                Some(&adjustments),
                None,
            );
            assert_eq!(done.load(Ordering::Relaxed), 1);
            let pixels = rx
                .try_iter()
                .find_map(ThumbMsg::into_pixels)
                .expect("direct-image pin fixture must return preview or source pixels");
            if cropped {
                assert!(!pixels.from_edit_preview);
                assert_eq!(pixels.source_dims, Some((6, 8)));
                let color = pixels.image.pixels()[0];
                assert!(color.r() > 40);
                assert_eq!(color.r(), color.g());
            } else {
                assert!(pixels.from_edit_preview);
                assert_eq!(pixels.source_dims, Some((12, 8)));
            }
        }
    }

    #[test]
    fn cover_crop_cache_only_miss_does_not_decode_or_create_crop_row() {
        let tmp = TempDir::new().unwrap();
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("cache"), tmp.path()).unwrap(),
        );
        let mut req = LoadRequest {
            path: tmp.path().join("unreadable.jpg"),
            cache_key_override: Some(
                "folderthumb:root#pin:image|x|||crop:0,0,500000,1000000|7|9".into(),
            ),
            source_policy: LoadSourcePolicy::CacheOnly,
            cover_crop: Some(manual_cover_crop([0, 0, 500_000, 1_000_000])),
            ..Default::default()
        };
        let messages = run_cover_crop_request(&mut req, &catalog, None);
        assert_eq!(messages.len(), 1);
        assert!(matches!(
            messages[0].payload,
            ThumbMsgPayload::CacheOnlyMiss
        ));
        assert!(catalog.load_all().unwrap().is_empty());
    }

    fn fixture_webp() -> Vec<u8> {
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([20, 80, 160, 255]),
        ));
        crate::catalog::encode_thumb_webp(&image, 8, 75.0)
            .unwrap()
            .0
    }

    #[test]
    fn visibility_representative_keys_separate_catalog_seed_without_changing_leaf_decode() {
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["png".into()].into_iter().collect(),
            ..Default::default()
        };
        let base = "folderthumb:auto-v3:name:d3:book#pin:image|cover.jpg";
        let key = representative_cache_key_for_policy(base, &policy);
        assert_ne!(key, base);
        assert!(key.contains("|types:"));
        assert_eq!(key, representative_cache_key_for_policy(&key, &policy));
        let other = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["gif".into()].into_iter().collect(),
            ..Default::default()
        };
        assert_eq!(
            representative_cache_key_for_policy(&key, &other),
            representative_cache_key_for_policy(base, &other)
        );
        assert_eq!(
            base,
            representative_cache_key_for_policy(&key, &Default::default())
        );
        assert_eq!(
            base,
            representative_cache_key_for_policy(base, &Default::default())
        );
        let request = LoadRequest {
            cache_key_override: Some(base.into()),
            file_type_visibility: policy.clone(),
            ..Default::default()
        };
        assert_eq!(cache_key_for_request(&request).unwrap(), key);
        let page = LoadRequest {
            path: "page.jpg".into(),
            file_type_visibility: policy.clone(),
            ..Default::default()
        };
        assert_eq!(cache_key_for_request(&page).as_deref(), Some("page.jpg"));
        let tmp = tempfile::tempdir().unwrap();
        let catalog = crate::catalog::CatalogDb::open(tmp.path(), Path::new("book")).unwrap();
        catalog
            .save_thumb_bytes(
                base,
                0,
                0,
                Some((8, 8)),
                &fixture_webp(),
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        assert!(
            catalog.load_one(&key).unwrap().is_none(),
            "released seed must not cross the policy boundary"
        );
    }

    fn visibility_archive_fixture(path: &Path) {
        use std::io::Write;
        let mut inner = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        inner
            .start_file("page.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        inner.write_all(b"nested page not decoded").unwrap();
        let inner = inner.finish().unwrap().into_inner();
        let mut outer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        outer
            .start_file("inner.zip", zip::write::SimpleFileOptions::default())
            .unwrap();
        outer.write_all(&inner).unwrap();
        outer
            .start_file(
                "notes.zip/page.png",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        outer.write_all(b"physical directory not decoded").unwrap();
        outer.finish().unwrap();
    }

    #[test]
    fn visibility_pins_use_actual_nested_ancestry_and_keep_suffix_directories() {
        use crate::folder_thumb_pins::{FolderPinSource, resolve_pin_target};
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("book.cbz");
        visibility_archive_fixture(&path);
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["zip".into()].into_iter().collect(),
            ..Default::default()
        };
        let mut request = LoadRequest {
            path: path.clone(),
            file_type_visibility: policy.clone(),
            zip_entry: Some("inner.zip/page.png".into()),
            ..Default::default()
        };
        assert!(!policy_archive_pin_visible(&request, None));
        request.zip_entry = Some("notes.zip/page.png".into());
        assert!(policy_archive_pin_visible(&request, None));
        let source = FolderPinSource::ZipEntry {
            zip_rel: "book.cbz".into(),
            entry: "notes.zip/page.png".into(),
        };
        assert!(folder_pin_source_allowed(tmp.path(), &source, &policy));
        let resolved = resolve_pin_target(tmp.path(), &source).unwrap();
        assert!(resolved_pin_allowed(&resolved, &policy));
        let mut outer_hidden = policy;
        outer_hidden.excluded_extensions.insert("cbz".into());
        assert!(!folder_pin_source_allowed(
            tmp.path(),
            &source,
            &outer_hidden
        ));
        assert!(!resolved_pin_allowed(&resolved, &outer_hidden));
    }

    #[test]
    fn visibility_nested_pin_fallback_cache_validates_for_seeded_parent_without_archive_scan() {
        use crate::catalog::FolderThumbProvenance as P;
        use crate::folder_thumb_pins::{FolderPinSource, resolve_pin_target};
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let winner = root.join("cover.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([20_u8, 80, 160, 255]))
            .save(&winner)
            .unwrap();
        let archive = root.join("book.cbz");
        visibility_archive_fixture(&archive);
        let source = FolderPinSource::ZipEntry {
            zip_rel: "book.cbz".into(),
            entry: "inner.zip/page.png".into(),
        };
        let resolved = resolve_pin_target(&root, &source).unwrap();
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["zip".into()].into_iter().collect(),
            ..Default::default()
        };
        let key = resolved.pinned_cache_key(
            &folder_thumb_cache_key_for_path(&root, false, SortOrder::Numeric, 3, P::Seeded)
                .unwrap(),
            crate::folder_thumb_pins::PinKeyMode::Exact,
            None,
        );
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("cache"), tmp.path()).unwrap(),
        );
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        let fallback = LoadRequest {
            idx: 7,
            path: root.clone(),
            folder_thumb_sort: Some(SortOrder::Numeric),
            folder_thumb_depth: 3,
            folder_thumb_provenance: Some(P::AutoSelected),
            file_type_visibility: policy.clone(),
            source_policy: LoadSourcePolicy::SourceOnly,
            ..Default::default()
        };
        let pdf_owner = crate::pdf_loader::PdfRenderEpochOwner::fresh();
        let mut request = LoadRequest {
            request_id: ThumbnailRequestId::Registered(1360),
            items_gen: 19,
            input_seq: 12,
            pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Viewer(pdf_owner.snapshot()),
            priority: true,
            path: archive.clone(),
            zip_entry: Some("inner.zip/page.png".into()),
            cache_key_override: Some(key.clone()),
            mtime: resolved.mtime,
            file_size: resolved.file_size,
            file_type_visibility: policy.clone(),
            source_policy: LoadSourcePolicy::SourceOnly,
            force_cache: true,
            folder_thumb_provenance: Some(P::Seeded),
            epub_pin_fallback: Some(PinFallback::Automatic(Box::new(fallback))),
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        process_load_request(
            &mut request,
            &map,
            &tx,
            Some(&catalog),
            64,
            75,
            64,
            make_decision(CachePolicy::Always, 0, 0),
            &done,
            &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            None,
        );
        let messages: Vec<_> = rx.try_iter().collect();
        assert_eq!(messages.len(), 2);
        assert!(matches!(
            messages[0].payload,
            ThumbMsgPayload::SourcePixels(_)
        ));
        assert!(matches!(messages[1].payload, ThumbMsgPayload::Finalized));
        for message in messages {
            assert_eq!(message.idx, request.idx);
            assert_eq!(message.request_id, request.request_id);
            assert_eq!(message.items_gen, request.items_gen);
            assert_eq!(message.input_seq, request.input_seq);
        }
        assert_eq!(done.load(Ordering::Relaxed), 1);
        let scoped_key = representative_cache_key_for_policy(&key, &policy);
        let entry = catalog.load_one(&scoped_key).unwrap().unwrap();
        assert_eq!(
            (entry.mtime, entry.file_size),
            (resolved.mtime, resolved.file_size)
        );
        assert_eq!(entry.folder_provenance, Some(P::AutoSelected));
        assert_eq!(entry.selection_proof.as_ref().unwrap().winner.path, winner);
        let cache_dir = tmp.path().join("cache");
        let mut context = FolderResolveContext {
            cover_auto_crop_scope: &crate::cover_auto_crop::CoverAutoCropScope::default(),
            direct_image_auto_crop: None,
            folder_grid: false,
            cache_dir: &cache_dir,
            policy: &policy,
            pin_db: None,
            cancel: None,
            catalogs: Default::default(),
            dependencies: Vec::new(),
            pin_store: None,
        };
        let child = load_cached_pinned_folder_thumb(
            &mut context,
            tmp.path(),
            &root,
            SortOrder::Numeric,
            3,
            &resolved,
        )
        .unwrap();
        assert!(child.automatic_fallback);
        assert!(child.selected_pin.is_none());
        assert_eq!(child.row_container, root);
        assert_eq!(child.source_path, winner);
        assert!(catalog.load_one(&key).unwrap().is_none());
        request.cache_key_override = Some(scoped_key);
        // Pure proof validation must not enumerate the archive. Removing the winning image,
        // independently of the requested pin stamp, invalidates this automatic fallback.
        assert!(folder_cached_row_usable_in_cache_dir(
            &request,
            &entry,
            &tmp.path().join("cache")
        ));
        let pins = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        pins.set(&root, &source).unwrap();
        let (parent_result, parent_proof) = select_folder_thumb_image_with_policy(
            tmp.path(),
            SortOrder::Numeric,
            3,
            Some(&pins),
            &tmp.path().join("cache"),
            None,
            &policy,
        );
        let Some(FolderThumbResolution::CachedPinned(parent_result)) = parent_result else {
            panic!("parent must use the completed same-policy fallback catalog row");
        };
        assert_eq!(parent_result.source_path, winner);
        assert_eq!(parent_proof.unwrap().winner.path, winner);
        let mut all_visible = request.clone();
        all_visible.file_type_visibility = Default::default();
        assert!(!folder_cached_row_usable_in_cache_dir(
            &all_visible,
            &entry,
            &tmp.path().join("cache")
        ));
        std::fs::remove_file(&winner).unwrap();
        assert!(!folder_cached_row_usable_in_cache_dir(
            &request,
            &entry,
            &tmp.path().join("cache")
        ));
    }

    #[test]
    fn visibility_folder_auto_skips_hidden_image_and_preserves_hidden_child_pin() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("1.png"), b"hidden").unwrap();
        std::fs::write(child.join("2.jpg"), b"visible").unwrap();
        let pins = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        let source = FolderPinSource::File {
            rel: "1.png".into(),
            kind: FileKind::Image,
        };
        pins.set(&child, &source).unwrap();
        let policy = crate::file_type_visibility::FileTypeVisibility {
            excluded_extensions: ["png".into()].into_iter().collect(),
            ..Default::default()
        };
        let (result, _) = select_folder_thumb_image_with_policy(
            &root,
            SortOrder::FileName,
            3,
            Some(&pins),
            &tmp.path().join("catalogs"),
            None,
            &policy,
        );
        assert_eq!(resolved_image_path(result), Some(child.join("2.jpg")));
        assert_eq!(pins.lookup(&child).map(|pin| pin.source), Some(source));
    }

    #[test]
    fn archive_tile_key_matches_aggregate_full_path_catalog_identity() {
        let root = Path::new(r"C:\");
        let pdf = Path::new(r"C:\book.pdf");
        let cbz = Path::new(r"C:\book.cbz");
        assert_eq!(
            archive_tile_key(pdf, root).as_deref(),
            Some(r"pdfthumb:C:\book.pdf")
        );
        assert_eq!(
            archive_tile_key(cbz, root).as_deref(),
            Some(r"zipthumb:C:\book.cbz")
        );
        assert_eq!(
            archive_tile_key(pdf, Path::new(r"C:\library")).as_deref(),
            Some("pdfthumb:book.pdf")
        );
    }

    fn save_archive_tile(cache_dir: &Path, folder: &Path, archive: &Path, key: &str) {
        let metadata = std::fs::metadata(archive).unwrap();
        let catalog = crate::catalog::CatalogDb::open(cache_dir, folder).unwrap();
        assert!(
            catalog
                .save_thumb_bytes(
                    key,
                    crate::ui_helpers::mtime_secs(&metadata),
                    metadata.len() as i64,
                    Some((8, 8)),
                    &fixture_webp(),
                    &CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap()
        );
    }

    #[test]
    fn automatic_folder_uses_sorted_valid_archive_tile_without_opening_archive() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        let later = root.join("20-child");
        std::fs::create_dir_all(&later).unwrap();
        std::fs::write(later.join("image.jpg"), b"not decoded").unwrap();
        let archive = root.join("10-broken.cbz");
        std::fs::write(&archive, b"this is not an archive").unwrap();
        save_archive_tile(&cache, &root, &archive, "zipthumb:10-broken.cbz");

        let (result, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            None,
            &cache,
            None,
        );
        match result {
            Some(FolderThumbResolution::CachedPinned(value)) => {
                assert_eq!(value.source_path, archive);
                assert_eq!(value.cache_key, "zipthumb:10-broken.cbz");
            }
            _ => panic!("expected existing WebP without archive decode"),
        }
        assert_eq!(proof.unwrap().directories.len(), 1);
    }

    #[test]
    fn direct_images_win_under_every_configured_folder_sort() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let child = root.join("00-child");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("cover.jpg"), b"child").unwrap();
        let two = root.join("2.jpg");
        let ten = root.join("10.jpg");
        std::fs::write(&two, b"two").unwrap();
        std::fs::write(&ten, b"ten").unwrap();
        let older = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        let newer = older + std::time::Duration::from_secs(100);
        std::fs::File::options()
            .write(true)
            .open(&two)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(older))
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&ten)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(newer))
            .unwrap();
        for (sort, expected) in [
            // Windows filename collation places 2 before 10 here as well.
            (SortOrder::FileName, &two),
            (SortOrder::Numeric, &two),
            (SortOrder::DateAsc, &two),
            (SortOrder::DateDesc, &ten),
        ] {
            let (selected, proof) = select_folder_thumb_image_with_cache_dir(
                &root,
                sort,
                3,
                None,
                &tmp.path().join("cache"),
                None,
            );
            assert_eq!(
                resolved_image_path(selected),
                Some(expected.clone()),
                "{sort:?}"
            );
            let proof = proof.unwrap();
            assert!(proof.directories.is_empty());
            assert_eq!(proof.pin_store, crate::catalog::PinStoreProof::NotConsulted);
        }
    }

    #[test]
    fn mixed_archive_and_folder_candidates_follow_one_sort_order() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        let child = root.join("2-child");
        std::fs::create_dir_all(&child).unwrap();
        let image = child.join("cover.jpg");
        std::fs::write(&image, b"image").unwrap();
        let zip = root.join("10-book.cbz");
        let pdf = root.join("3-book.pdf");
        std::fs::write(&zip, b"invalid zip").unwrap();
        std::fs::write(&pdf, b"invalid pdf").unwrap();
        save_archive_tile(&cache, &root, &zip, "zipthumb:10-book.cbz");
        save_archive_tile(&cache, &root, &pdf, "pdfthumb:3-book.pdf");
        let pins = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        assert_eq!(
            resolved_image_path(
                select_folder_thumb_image_with_cache_dir(
                    &root,
                    SortOrder::Numeric,
                    2,
                    Some(&pins),
                    &cache,
                    None,
                )
                .0
            ),
            Some(image.clone()),
        );
        let selected = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::FileName,
            2,
            Some(&pins),
            &cache,
            None,
        )
        .0;
        assert_eq!(resolved_image_path(selected), Some(image.clone()));
        std::fs::remove_file(&image).unwrap();
        let selected = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pins),
            &cache,
            None,
        )
        .0;
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(value)) if value.source_path == pdf)
        );
        crate::catalog::CatalogDb::open(&cache, &root)
            .unwrap()
            .delete_one("pdfthumb:3-book.pdf")
            .unwrap();
        let selected = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pins),
            &cache,
            None,
        )
        .0;
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(value)) if value.source_path == zip)
        );
    }

    #[test]
    fn stale_and_corrupt_unpinned_archive_rows_are_skipped() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&root).unwrap();
        let stale = root.join("01-stale.cbz");
        let corrupt = root.join("02-corrupt.pdf");
        let valid = root.join("03-valid.cbz");
        for path in [&stale, &corrupt, &valid] {
            std::fs::write(path, b"invalid archive bytes").unwrap();
        }
        let catalog = crate::catalog::CatalogDb::open(&cache, &root).unwrap();
        catalog
            .save_thumb_bytes(
                "zipthumb:01-stale.cbz",
                0,
                -1,
                Some((8, 8)),
                &fixture_webp(),
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let meta = std::fs::metadata(&corrupt).unwrap();
        catalog
            .save(
                "pdfthumb:02-corrupt.pdf",
                crate::ui_helpers::mtime_secs(&meta),
                meta.len() as i64,
                8,
                8,
                Some((8, 8)),
                b"not webp",
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        assert!(
            catalog
                .load_one("pdfthumb:02-corrupt.pdf")
                .unwrap()
                .is_some(),
            "the corrupt candidate must exist in the catalog"
        );
        save_archive_tile(&cache, &root, &valid, "zipthumb:03-valid.cbz");
        let selected = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            1,
            None,
            &cache,
            None,
        )
        .0;
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(value)) if value.source_path == valid)
        );
    }

    #[test]
    fn archive_stamp_queries_stop_on_cancel_and_first_winner() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("000-book.cbz");
        for index in 0..100 {
            std::fs::write(
                root.join(format!("{index:03}-book.cbz")),
                b"invalid archive",
            )
            .unwrap();
        }
        let _catalog = crate::catalog::CatalogDb::open(&cache, &root).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let hook = Arc::new(SelectionStampHook {
            queries: std::sync::atomic::AtomicUsize::new(0),
            cancel_after: 3,
            token: cancel.clone(),
        });
        selection_stamp_hooks()
            .lock()
            .unwrap()
            .insert(root.clone(), hook.clone());
        let selected = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            1,
            None,
            &cache,
            Some(&cancel),
        )
        .0;
        selection_stamp_hooks().lock().unwrap().remove(&root);
        assert!(selected.is_none());
        assert_eq!(hook.queries.load(Ordering::Relaxed), 3);

        save_archive_tile(&cache, &root, &first, "zipthumb:000-book.cbz");
        let hook = Arc::new(SelectionStampHook {
            queries: std::sync::atomic::AtomicUsize::new(0),
            cancel_after: usize::MAX,
            token: Arc::new(AtomicBool::new(false)),
        });
        selection_stamp_hooks()
            .lock()
            .unwrap()
            .insert(root.clone(), hook.clone());
        let selected = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            1,
            None,
            &cache,
            None,
        )
        .0;
        selection_stamp_hooks().lock().unwrap().remove(&root);
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(value)) if value.source_path == first)
        );
        assert_eq!(hook.queries.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn archive_row_creation_deletion_and_instance_recreation_invalidate_proof() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        let pin_db =
            crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
                .unwrap();
        let later = root.join("20-child");
        std::fs::create_dir_all(&later).unwrap();
        let image = later.join("image.jpg");
        std::fs::write(&image, b"not decoded").unwrap();
        let archive = root.join("10-book.pdf");
        std::fs::write(&archive, b"invalid pdf").unwrap();
        let (_, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pin_db),
            &cache,
            None,
        );
        let proof = proof.unwrap();
        assert_eq!(
            proof.directories[0].state,
            crate::catalog::CatalogProofState::Absent
        );
        let request = LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        };
        let entry = |proof: crate::catalog::FolderSelectionProof| crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: CoverIdentity::Legacy,
            mtime: 0,
            file_size: 0,
            jpeg_data: fixture_webp(),
            source_dims: None,
            layout_dims: None,
            folder_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            selection_proof: Some(proof),
        };
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry(proof.clone()),
            &cache,
            Some(&pin_db),
        ));
        save_archive_tile(&cache, &root, &archive, "pdfthumb:10-book.pdf");
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry(proof),
            &cache,
            Some(&pin_db),
        ));
        let (_, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pin_db),
            &cache,
            None,
        );
        let proof = proof.unwrap();
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry(proof.clone()),
            &cache,
            Some(&pin_db),
        ));
        let catalog = crate::catalog::CatalogDb::open(&cache, &root).unwrap();
        catalog.delete_one("pdfthumb:10-book.pdf").unwrap();
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry(proof.clone()),
            &cache,
            Some(&pin_db),
        ));
        drop(catalog);
        assert_eq!(crate::catalog::delete_all_cache(&cache), 1);
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry(proof),
            &cache,
            Some(&pin_db),
        ));
        save_archive_tile(&cache, &root, &archive, "pdfthumb:10-book.pdf");
        // Fresh catalog instance cannot accidentally validate a released revision pair.
        let (_, new_proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pin_db),
            &cache,
            None,
        );
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry(new_proof.unwrap()),
            &cache,
            Some(&pin_db),
        ));
    }

    #[test]
    fn released_seeded_row_stays_usable_but_auto_requires_proof() {
        let tmp = TempDir::new().unwrap();
        let image = tmp.path().join("video.mp4");
        std::fs::write(&image, b"video").unwrap();
        let legacy = crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: CoverIdentity::Legacy,
            mtime: 0,
            file_size: 0,
            jpeg_data: fixture_webp(),
            source_dims: None,
            layout_dims: None,
            folder_provenance: None,
            selection_proof: None,
        };
        let seeded = LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::Seeded),
            ..Default::default()
        };
        let automatic = LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        };
        assert!(folder_cached_row_usable_in_cache_dir(
            &seeded,
            &legacy,
            tmp.path()
        ));
        assert!(!folder_cached_row_usable_in_cache_dir(
            &automatic,
            &legacy,
            tmp.path()
        ));
        assert!(
            folder_thumb_cache_key(
                "folder",
                SortOrder::Numeric,
                3,
                crate::catalog::FolderThumbProvenance::Seeded
            )
            .contains("auto-v2")
        );
    }

    #[test]
    fn archive_active_pin_requires_exact_pinned_row() {
        use crate::folder_thumb_pins::FolderPinSource;
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        let later = root.join("20-child");
        std::fs::create_dir_all(&later).unwrap();
        let fallback = later.join("image.jpg");
        std::fs::write(&fallback, b"not decoded").unwrap();
        let archive = root.join("10-book.pdf");
        std::fs::write(&archive, b"invalid pdf").unwrap();
        save_archive_tile(&cache, &root, &archive, "pdfthumb:10-book.pdf");
        let pin_db =
            crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
                .unwrap();
        let source = FolderPinSource::PdfPage {
            pdf_rel: String::new(),
            page: 3,
        };
        pin_db.set(&archive, &source).unwrap();
        assert_eq!(
            resolved_image_path(resolve_folder_thumb_image_with_cache_dir(
                &root,
                SortOrder::Numeric,
                2,
                Some(&pin_db),
                &cache,
            )),
            Some(fallback)
        );

        let resolved = crate::folder_thumb_pins::resolve_pin_target_cascaded_via(
            &archive,
            &source,
            |path| pin_db.lookup(path),
            2,
        )
        .unwrap();
        let key = resolved.pinned_cache_key(
            "pdfthumb:10-book.pdf",
            crate::folder_thumb_pins::PinKeyMode::Exact,
            None,
        );
        let catalog = crate::catalog::CatalogDb::open(&cache, &root).unwrap();
        catalog
            .save_thumb_bytes(
                &key,
                resolved.mtime,
                resolved.file_size,
                Some((8, 8)),
                &fixture_webp(),
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let result = resolve_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pin_db),
            &cache,
        );
        assert!(
            matches!(result, Some(FolderThumbResolution::CachedPinned(value)) if value.cache_key == key)
        );
    }

    fn proof_entry(proof: crate::catalog::FolderSelectionProof) -> crate::catalog::CacheEntry {
        crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: CoverIdentity::Legacy,
            mtime: 0,
            file_size: 0,
            jpeg_data: fixture_webp(),
            source_dims: None,
            layout_dims: None,
            folder_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            selection_proof: Some(proof),
        }
    }

    fn auto_request() -> LoadRequest {
        LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        }
    }

    #[test]
    fn pinning_archive_without_new_tile_invalidates_parent_selection() {
        use crate::folder_thumb_pins::FolderPinSource;
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        let child = root.join("20-child");
        std::fs::create_dir_all(&child).unwrap();
        let fallback = child.join("cover.jpg");
        std::fs::write(&fallback, b"image").unwrap();
        let archive = root.join("10-book.pdf");
        std::fs::write(&archive, b"invalid pdf").unwrap();
        save_archive_tile(&cache, &root, &archive, "pdfthumb:10-book.pdf");
        let pins = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        let (selected, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pins),
            &cache,
            None,
        );
        assert!(matches!(
            selected,
            Some(FolderThumbResolution::CachedPinned(_))
        ));
        let entry = proof_entry(proof.unwrap());
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &auto_request(),
            &entry,
            &cache,
            Some(&pins),
        ));
        pins.set(
            &archive,
            &FolderPinSource::PdfPage {
                pdf_rel: String::new(),
                page: 2,
            },
        )
        .unwrap();
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &auto_request(),
            &entry,
            &cache,
            Some(&pins),
        ));
        assert_eq!(
            resolved_image_path(
                select_folder_thumb_image_with_cache_dir(
                    &root,
                    SortOrder::Numeric,
                    2,
                    Some(&pins),
                    &cache,
                    None,
                )
                .0
            ),
            Some(fallback),
        );
    }

    #[test]
    fn changing_child_image_pin_invalidates_parent_selection() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let child = root.join("child");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&child).unwrap();
        let first = child.join("first.jpg");
        let second = child.join("second.jpg");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let pins = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        let pin = |name: &str| FolderPinSource::File {
            rel: name.to_owned(),
            kind: FileKind::Image,
        };
        pins.set(&child, &pin("first.jpg")).unwrap();
        let (selected, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pins),
            &cache,
            None,
        );
        assert_eq!(resolved_image_path(selected), Some(first));
        let entry = proof_entry(proof.unwrap());
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &auto_request(),
            &entry,
            &cache,
            Some(&pins),
        ));
        pins.set(&child, &pin("second.jpg")).unwrap();
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &auto_request(),
            &entry,
            &cache,
            Some(&pins),
        ));
        assert_eq!(
            resolved_image_path(
                select_folder_thumb_image_with_cache_dir(
                    &root,
                    SortOrder::Numeric,
                    2,
                    Some(&pins),
                    &cache,
                    None,
                )
                .0
            ),
            Some(second),
        );
    }

    #[test]
    fn unavailable_pin_store_produces_unverifiable_proof() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&root).unwrap();
        let archive = root.join("book.cbz");
        std::fs::write(&archive, b"invalid archive").unwrap();
        save_archive_tile(&cache, &root, &archive, "zipthumb:book.cbz");
        let (selected, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            1,
            None,
            &cache,
            None,
        );
        assert!(matches!(
            selected,
            Some(FolderThumbResolution::CachedPinned(_))
        ));
        let proof = proof.unwrap();
        assert_eq!(
            proof.pin_store,
            crate::catalog::PinStoreProof::Observed(
                crate::catalog::CatalogProofState::Unverifiable
            )
        );
        assert!(!folder_cached_row_usable_in_cache_dir(
            &auto_request(),
            &proof_entry(proof),
            &cache,
        ));
    }

    #[test]
    fn failed_legacy_catalog_initialization_selects_row_but_proof_fails_closed() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&root).unwrap();
        let archive = root.join("book.pdf");
        std::fs::write(&archive, b"invalid pdf bytes").unwrap();
        let metadata = std::fs::metadata(&archive).unwrap();
        let db_path = crate::catalog::db_path_for(&cache, &root);
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE thumbnails (
            filename TEXT NOT NULL PRIMARY KEY, mtime INTEGER NOT NULL,
            file_size INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
            thumb_data BLOB NOT NULL, source_width INTEGER, source_height INTEGER
        ); CREATE TABLE folder_selection_revision (wrong INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO thumbnails VALUES (?1, ?2, ?3, 8, 8, ?4, 8, 8)",
            rusqlite::params![
                "pdfthumb:book.pdf",
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                fixture_webp()
            ],
        )
        .unwrap();
        drop(conn);
        let (selected, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            1,
            None,
            &cache,
            None,
        );
        assert!(matches!(
            selected,
            Some(FolderThumbResolution::CachedPinned(_))
        ));
        let proof = proof.unwrap();
        assert_eq!(
            proof.directories[0].state,
            crate::catalog::CatalogProofState::Unverifiable
        );
        let request = LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        };
        let entry = crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: CoverIdentity::Legacy,
            mtime: 0,
            file_size: 0,
            jpeg_data: fixture_webp(),
            source_dims: None,
            layout_dims: None,
            folder_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            selection_proof: Some(proof),
        };
        assert!(!folder_cached_row_usable_in_cache_dir(
            &request, &entry, &cache
        ));
    }

    #[test]
    fn folder_pin_to_deep_directory_records_archive_dependency() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let child = root.join("01-child");
        let deep = child.join("deep");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&deep).unwrap();
        let archive = deep.join("book.cbz");
        std::fs::write(&archive, b"invalid archive").unwrap();
        save_archive_tile(&cache, &deep, &archive, "zipthumb:book.cbz");
        let pin_db =
            crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
                .unwrap();
        pin_db
            .set(
                &child,
                &FolderPinSource::File {
                    rel: "deep".to_owned(),
                    kind: FileKind::Folder,
                },
            )
            .unwrap();
        let (result, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            3,
            Some(&pin_db),
            &cache,
            None,
        );
        assert!(matches!(
            result,
            Some(FolderThumbResolution::CachedPinned(_))
        ));
        let proof = proof.unwrap();
        assert!(
            proof
                .directories
                .iter()
                .any(|entry| entry.directory == deep)
        );
        let request = LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        };
        let entry = crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: CoverIdentity::Legacy,
            mtime: 0,
            file_size: 0,
            jpeg_data: fixture_webp(),
            source_dims: None,
            layout_dims: None,
            folder_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            selection_proof: Some(proof),
        };
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry,
            &cache,
            Some(&pin_db)
        ));
        crate::catalog::CatalogDb::open(&cache, &deep)
            .unwrap()
            .delete_one("zipthumb:book.cbz")
            .unwrap();
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &entry,
            &cache,
            Some(&pin_db)
        ));
    }

    #[test]
    fn archive_mutation_after_capture_rejects_later_saved_folder_row() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("library");
        let child = root.join("20-child");
        let cache = tmp.path().join("cache");
        let pins = crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
            .unwrap();
        std::fs::create_dir_all(&child).unwrap();
        let image = child.join("image.jpg");
        std::fs::write(&image, b"not decoded").unwrap();
        let archive = root.join("00-book.cbz");
        std::fs::write(&archive, b"invalid archive").unwrap();
        let (_, proof) = select_folder_thumb_image_with_cache_dir(
            &root,
            SortOrder::Numeric,
            2,
            Some(&pins),
            &cache,
            None,
        );
        let proof = proof.unwrap();
        assert!(folder_cached_row_usable_in_cache_dir_with_pins(
            &auto_request(),
            &proof_entry(proof.clone()),
            &cache,
            Some(&pins),
        ));
        save_archive_tile(&cache, &root, &archive, "zipthumb:00-book.cbz");
        let parent = tmp.path();
        let catalog = crate::catalog::CatalogDb::open(&cache, parent).unwrap();
        let key = folder_thumb_auto_cache_key("library", SortOrder::Numeric, 2);
        let metadata = std::fs::metadata(&root).unwrap();
        catalog
            .save_auto_folder_bytes(
                &key,
                crate::ui_helpers::mtime_secs(&metadata),
                0,
                None,
                None,
                &fixture_webp(),
                Some(&proof),
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let stored = catalog.load_one(&key).unwrap().unwrap();
        assert_eq!(stored.selection_proof.as_ref(), Some(&proof));
        let request = LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            cache_key_override: Some(key),
            ..Default::default()
        };
        assert!(!folder_cached_row_usable_in_cache_dir_with_pins(
            &request,
            &stored,
            &cache,
            Some(&pins)
        ));
    }

    #[test]
    fn winning_image_removal_rejects_empty_dependency_proof() {
        let tmp = TempDir::new().unwrap();
        let image = tmp.path().join("cover.jpg");
        std::fs::write(&image, b"not decoded").unwrap();
        let (_, proof) = select_folder_thumb_image_with_cache_dir(
            tmp.path(),
            SortOrder::Numeric,
            3,
            None,
            tmp.path(),
            None,
        );
        let proof = proof.unwrap();
        assert!(proof.directories.is_empty());
        let request = LoadRequest {
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        };
        let entry = crate::catalog::CacheEntry {
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover: CoverIdentity::Legacy,
            mtime: 0,
            file_size: 0,
            jpeg_data: fixture_webp(),
            source_dims: None,
            layout_dims: None,
            folder_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            selection_proof: Some(proof),
        };
        assert!(folder_cached_row_usable_in_cache_dir(
            &request,
            &entry,
            tmp.path()
        ));
        std::fs::remove_file(image).unwrap();
        assert!(!folder_cached_row_usable_in_cache_dir(
            &request,
            &entry,
            tmp.path()
        ));
    }

    struct PdfPinFixture {
        root: PathBuf,
        child: PathBuf,
        pdf: PathBuf,
        fallback: PathBuf,
        cache_dir: PathBuf,
        pin_db: crate::folder_thumb_pins::FolderThumbPinDb,
        resolved: crate::folder_thumb_pins::ResolvedPinTarget,
    }

    fn prepare_pdf_pin_fixture(tmp: &TempDir, depth: u32) -> PdfPinFixture {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};

        let root = tmp.path().join("library");
        let child = root.join("01-child");
        std::fs::create_dir_all(&child).unwrap();
        let pdf = child.join("book.pdf");
        std::fs::write(&pdf, b"fake pdf bytes").unwrap();
        let fallback_dir = root.join("99-fallback");
        std::fs::create_dir_all(&fallback_dir).unwrap();
        let fallback = fallback_dir.join("fallback.jpg");
        std::fs::write(&fallback, b"not decoded").unwrap();
        let pin_db =
            crate::folder_thumb_pins::FolderThumbPinDb::open_at(&tmp.path().join("pins.db"))
                .unwrap();
        let source = FolderPinSource::File {
            rel: "book.pdf".to_owned(),
            kind: FileKind::PdfFile,
        };
        pin_db.set(&child, &source).unwrap();
        let resolved = crate::folder_thumb_pins::resolve_pin_target_cascaded_via(
            &child,
            &source,
            |path| pin_db.lookup(path),
            depth as usize,
        )
        .unwrap();
        PdfPinFixture {
            root,
            child,
            pdf,
            fallback,
            cache_dir: tmp.path().join("cache"),
            pin_db,
            resolved,
        }
    }

    fn save_pdf_pin_webp(fixture: &PdfPinFixture, depth: u32, bytes: &[u8]) -> String {
        let base_key = folder_thumb_cache_key_for_path(
            &fixture.child,
            false,
            SortOrder::Numeric,
            depth,
            crate::catalog::FolderThumbProvenance::Seeded,
        )
        .unwrap();
        let cache_key = fixture.resolved.pinned_cache_key(
            &base_key,
            crate::folder_thumb_pins::PinKeyMode::Exact,
            None,
        );
        let catalog = crate::catalog::CatalogDb::open(&fixture.cache_dir, &fixture.root).unwrap();
        assert!(
            catalog
                .save_thumb_bytes(
                    &cache_key,
                    fixture.resolved.mtime,
                    fixture.resolved.file_size,
                    Some((8, 8)),
                    bytes,
                    &CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap()
        );
        cache_key
    }

    #[test]
    fn collection_parent_recursive_legacy_pin_is_displayed_without_mirroring() {
        check_recursive_legacy_pin_destination(true, true);
        check_recursive_legacy_pin_destination(false, false);
    }

    #[test]
    fn fixed_catalog_with_collection_scope_saves_recursive_pin_and_reuses_on_revisit() {
        check_recursive_legacy_pin_destination(false, true);
    }

    fn check_recursive_legacy_pin_destination(collection: bool, collection_scope: bool) {
        let data = crate::data_dir::TestDataDirGuard::new();
        let tmp = TempDir::new().unwrap();
        let mut fixture = prepare_pdf_pin_fixture(&tmp, 3);
        fixture.cache_dir = data.path().join("cache");
        save_pdf_pin_webp(&fixture, 3, &fixture_webp());
        let mut req = LoadRequest {
            path: fixture.root.clone(),
            mtime: 1,
            file_size: 2,
            cache_key_override: folder_thumb_cache_key_for_path(
                &fixture.root,
                true,
                SortOrder::Numeric,
                3,
                crate::catalog::FolderThumbProvenance::AutoSelected,
            ),
            folder_thumb_sort: Some(SortOrder::Numeric),
            folder_thumb_depth: 3,
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            ..Default::default()
        };
        if collection_scope && collection {
            req.catalog_target = RequestCatalog::collection(
                &fixture.root,
                crate::catalog::CatalogWork::capture(&fixture.cache_dir),
            );
        }
        let provider = if collection {
            ThumbnailCatalogProvider::collection()
        } else {
            ThumbnailCatalogProvider::fixed(Some(Arc::new(
                crate::catalog::CatalogDb::open(&fixture.cache_dir, fixture.root.parent().unwrap())
                    .unwrap(),
            )))
        };
        assert_eq!(
            provider.uses_collection_source_parents(&req),
            collection && collection_scope
        );
        assert!(
            !ThumbnailCatalogProvider::collection()
                .uses_collection_source_parents(&LoadRequest::default())
        );
        let hook = Arc::new(SelectionStampHook {
            queries: AtomicUsize::new(0),
            cancel_after: usize::MAX,
            token: Arc::new(AtomicBool::new(false)),
        });
        selection_stamp_hooks()
            .lock()
            .unwrap()
            .insert(fixture.root.clone(), hook.clone());
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        let run = |req: &mut LoadRequest,
                   map: &std::sync::RwLock<_>,
                   provider: ThumbnailCatalogProvider| {
            let (tx, rx) = mpsc::channel();
            process_load_request(
                req,
                map,
                &tx,
                provider,
                64,
                75,
                32,
                make_decision(CachePolicy::Always, 25, 2_000_000),
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
                None,
                &Arc::new(AtomicUsize::new(0)),
                &Arc::new(AtomicUsize::new(1)),
                None,
                Some(&fixture.pin_db),
                None,
                None,
                None,
            );
            rx.try_recv().unwrap()
        };
        let first = run(&mut req, &map, provider.clone());
        assert!(first.pixels().is_some(), "legacy pin display preserved");
        assert_eq!(first.pixels().unwrap().origin, ThumbLoadOrigin::FinalCache);
        let recursive_queries = hook.queries.load(Ordering::Relaxed);
        assert!(recursive_queries > 0, "first visit resolves the child pin");
        let db = provider.resolve(&req, None);
        if collection {
            assert!(db.is_none(), "display-only legacy pin must not create a DB");
        } else {
            let db = db.unwrap();
            assert!(
                db.load_one(req.cache_key_override.as_deref().unwrap())
                    .unwrap()
                    .is_some()
            );
            // Returning while the pool remains alive uses the mirrored map.
            let revisit = run(&mut req, &map, provider.clone());
            assert_eq!(
                revisit.pixels().unwrap().origin,
                ThumbLoadOrigin::UpgradeableCache
            );
            // A fresh pool/map models reopening the physical folder: load
            // the actual persisted rows as the folder preparation does.
            drop(provider);
            drop(db);
            let reopened = Arc::new(
                crate::catalog::CatalogDb::open(&fixture.cache_dir, fixture.root.parent().unwrap())
                    .unwrap(),
            );
            let reloaded_map = std::sync::RwLock::new(reopened.load_all().unwrap());
            let revisit = run(
                &mut req,
                &reloaded_map,
                ThumbnailCatalogProvider::fixed(Some(reopened)),
            );
            assert_eq!(
                revisit.pixels().unwrap().origin,
                ThumbLoadOrigin::UpgradeableCache
            );
            assert_eq!(
                hook.queries.load(Ordering::Relaxed),
                recursive_queries,
                "both revisits must bypass recursive pin resolution"
            );
        }
        assert_eq!(map.read().unwrap().is_empty(), collection);
        selection_stamp_hooks()
            .lock()
            .unwrap()
            .remove(&fixture.root);
    }

    #[test]
    fn resolve_folder_thumb_reuses_existing_pdf_pin_webp_across_levels() {
        let tmp = TempDir::new().unwrap();
        let depth = 3;
        let fixture = prepare_pdf_pin_fixture(&tmp, depth);
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([20, 80, 160, 255]),
        ));
        let (webp, _, _) = crate::catalog::encode_thumb_webp(&image, 8, 75.0).unwrap();
        let expected_key = save_pdf_pin_webp(&fixture, depth, &webp);

        let result = resolve_folder_thumb_image_with_cache_dir(
            &fixture.root,
            SortOrder::Numeric,
            depth,
            Some(&fixture.pin_db),
            &fixture.cache_dir,
        );

        match result {
            Some(FolderThumbResolution::Video(path)) => {
                panic!("expected cached PDF pin, got video {}", path.display())
            }
            Some(FolderThumbResolution::CachedPinned(cached)) => {
                assert_eq!(cached.cache_key, expected_key);
                assert_eq!(cached.source_path, fixture.pdf);
                assert_eq!(cached.image.resolution(), [8, 8]);
                assert_eq!(cached.webp_data, webp);
            }
            Some(FolderThumbResolution::Image(path, _, _)) => {
                panic!("expected cached PDF pin, got image {}", path.display())
            }
            None => panic!("expected cached PDF pin"),
        }
    }

    #[test]
    fn late_child_pin_row_creation_and_deletion_change_parent_proof() {
        let tmp = TempDir::new().unwrap();
        let fixture = prepare_pdf_pin_fixture(&tmp, 3);
        let (_, before) = select_folder_thumb_image_with_cache_dir(
            &fixture.root,
            SortOrder::Numeric,
            3,
            Some(&fixture.pin_db),
            &fixture.cache_dir,
            None,
        );
        let before = before.unwrap();
        assert_eq!(
            before.directories[0].state,
            crate::catalog::CatalogProofState::Absent
        );
        let key = save_pdf_pin_webp(&fixture, 3, &fixture_webp());
        let (selected, after) = select_folder_thumb_image_with_cache_dir(
            &fixture.root,
            SortOrder::Numeric,
            3,
            Some(&fixture.pin_db),
            &fixture.cache_dir,
            None,
        );
        assert!(
            matches!(selected, Some(FolderThumbResolution::CachedPinned(value)) if value.cache_key == key)
        );
        let after = after.unwrap();
        assert_ne!(before.directories[0].state, after.directories[0].state);
        let catalog = crate::catalog::CatalogDb::open(&fixture.cache_dir, &fixture.root).unwrap();
        catalog.delete_one(&key).unwrap();
        let (selected, _) = select_folder_thumb_image_with_cache_dir(
            &fixture.root,
            SortOrder::Numeric,
            3,
            Some(&fixture.pin_db),
            &fixture.cache_dir,
            None,
        );
        assert_eq!(resolved_image_path(selected), Some(fixture.fallback));
        let current = catalog.revision_state();
        assert_ne!(after.directories[0].state, current);
    }

    #[test]
    fn resolve_folder_thumb_falls_back_after_pdf_pin_cache_is_deleted() {
        let tmp = TempDir::new().unwrap();
        let depth = 3;
        let fixture = prepare_pdf_pin_fixture(&tmp, depth);
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([20, 80, 160, 255]),
        ));
        let (webp, _, _) = crate::catalog::encode_thumb_webp(&image, 8, 75.0).unwrap();
        save_pdf_pin_webp(&fixture, depth, &webp);
        assert_eq!(crate::catalog::delete_all_cache(&fixture.cache_dir), 1);

        let result = resolve_folder_thumb_image_with_cache_dir(
            &fixture.root,
            SortOrder::Numeric,
            depth,
            Some(&fixture.pin_db),
            &fixture.cache_dir,
        );

        assert_eq!(resolved_image_path(result), Some(fixture.fallback));
        assert!(!crate::catalog::db_path_for(&fixture.cache_dir, &fixture.root).exists());
    }

    #[test]
    fn resolve_folder_thumb_ignores_corrupt_pdf_pin_cache() {
        let tmp = TempDir::new().unwrap();
        let depth = 3;
        let fixture = prepare_pdf_pin_fixture(&tmp, depth);
        let base_key = folder_thumb_cache_key_for_path(
            &fixture.child,
            false,
            SortOrder::Numeric,
            depth,
            crate::catalog::FolderThumbProvenance::Seeded,
        )
        .unwrap();
        let cache_key = fixture.resolved.pinned_cache_key(
            &base_key,
            crate::folder_thumb_pins::PinKeyMode::Exact,
            None,
        );
        let catalog = crate::catalog::CatalogDb::open(&fixture.cache_dir, &fixture.root).unwrap();
        catalog
            .save(
                &cache_key,
                fixture.resolved.mtime,
                fixture.resolved.file_size,
                8,
                8,
                Some((8, 8)),
                b"not a webp",
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        drop(catalog);

        let result = resolve_folder_thumb_image_with_cache_dir(
            &fixture.root,
            SortOrder::Numeric,
            depth,
            Some(&fixture.pin_db),
            &fixture.cache_dir,
        );

        assert_eq!(resolved_image_path(result), Some(fixture.fallback));
    }

    #[test]
    fn resolve_folder_thumb_sorts_subdirs_numerically() {
        let tmp = TempDir::new().unwrap();
        let dir10 = tmp.path().join("dir10");
        let dir2 = tmp.path().join("dir2");
        std::fs::create_dir_all(&dir10).unwrap();
        std::fs::create_dir_all(&dir2).unwrap();
        std::fs::write(dir10.join("a.jpg"), b"not decoded").unwrap();
        let expected = dir2.join("a.jpg");
        std::fs::write(&expected, b"not decoded").unwrap();

        let picked = resolve_folder_thumb_image(tmp.path(), SortOrder::Numeric, 1, None);

        assert_eq!(resolved_image_path(picked), Some(expected));
    }

    #[test]
    fn default_folder_thumb_sort_picks_cover_before_numbered_sibling() {
        let tmp = TempDir::new().unwrap();
        let expected = tmp.path().join("00表紙.jpg");
        std::fs::write(&expected, b"not decoded").unwrap();
        std::fs::write(tmp.path().join("00表紙2.jpg"), b"not decoded").unwrap();

        let picked = resolve_folder_thumb_image_with_cache_dir(
            tmp.path(),
            Settings::default().folder_thumb_sort,
            0,
            None,
            tmp.path(),
        );

        assert_eq!(resolved_image_path(picked), Some(expected));
    }

    #[test]
    fn extracted_read_resolution_keeps_explicit_leaf_dispatch_and_stamp() {
        for path in [
            "image.png",
            "book.zip",
            "book.rar",
            "converted.zip",
            "book.pdf",
        ] {
            for (entry, page) in [
                (None, None),
                (Some("nested/cover.png"), None),
                (None, Some(2)),
            ] {
                let req = LoadRequest {
                    path: PathBuf::from(path),
                    zip_entry: entry.map(str::to_owned),
                    pdf_page: page,
                    mtime: 17,
                    file_size: 4096,
                    // A pin retains the parent's key, so explicit leaves must win over it.
                    cache_key_override: entry
                        .or(page.map(|_| ""))
                        .map(|_| "folderthumb:parent#pin:leaf".into()),
                    ..Default::default()
                };
                assert!(prepare_load_request_stamp(&req).unwrap().is_none());
                let resolved = resolve_read_after_cache_miss(&req, None, None);
                match (&resolved.location, entry, page) {
                    (ReadLocation::File(actual), None, None) => assert_eq!(actual, &req.path),
                    (
                        ReadLocation::ArchiveEntry {
                            archive,
                            entry: actual,
                        },
                        Some(expected),
                        None,
                    ) => {
                        assert_eq!(archive, &req.path);
                        assert_eq!(actual, expected);
                    }
                    (ReadLocation::PdfPage { pdf, page: actual }, None, Some(expected)) => {
                        assert_eq!(pdf, &req.path);
                        assert_eq!(*actual, expected);
                    }
                    _ => panic!("changed leaf dispatch: {path}"),
                }
                assert_eq!(resolved.effective_stamp, (17, 4096));
                assert!(resolved.preloaded_zip_bytes.is_none());
                assert!(resolved.folder_selection_proof.is_none());
            }
        }
        let req = LoadRequest {
            path: PathBuf::from("book.epub"),
            pdf_page: Some(2),
            pdf_stamp_policy: PdfStampPolicy::Resolved(
                crate::pdf_loader::generation_target_for_test(Path::new("book.epub"), 17, 4096),
            ),
            mtime: 17,
            file_size: 4096,
            ..Default::default()
        };
        let (prepared, read) = prepare_load_request_stamp(&req).unwrap().unwrap();
        assert_eq!(read.stamp.generation_catalog_pair(), Some((17, 4096)));
        assert!(matches!(
            resolve_read_after_cache_miss(&prepared, None, None).location,
            ReadLocation::PdfPage { page: 2, .. }
        ));
    }

    #[test]
    fn extracted_read_resolution_preserves_first_zip_bytes_and_saved_identity() {
        use std::io::Write;
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(12, 8)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        for name in ["nested/cover.png", "002.png"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap();
        let mut req = LoadRequest {
            path: path.clone(),
            cache_key_override: Some("zipthumb:book.zip".into()),
            mtime: 71,
            file_size: 92,
            force_cache: true,
            ..Default::default()
        };
        let resolved = resolve_read_after_cache_miss(&req, None, None);
        assert!(
            matches!(&resolved.location, ReadLocation::ArchiveEntry { archive, entry }
            if archive == &path && entry == "nested/cover.png")
        );
        assert_eq!(
            resolved.preloaded_zip_bytes.as_deref(),
            Some(bytes.as_slice())
        );
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("cache"), tmp.path()).unwrap(),
        );
        let (messages, done) = collect_protocol_messages(&mut req, Some(&catalog), None, 1);
        assert_eq!(done, 1);
        assert!(messages.iter().any(|message| message.is_finalized()));
        let row = catalog.load_one("zipthumb:book.zip").unwrap().unwrap();
        assert_eq!(
            (row.mtime, row.file_size, row.source_dims),
            (71, 92, Some((12, 8)))
        );

        req.resolve_override = Some(ResolveStrategy::ZipDirRepresentative);
        req.zip_dir_prefix = Some("nested/".into());
        let resolved = resolve_read_after_cache_miss(&req, None, None);
        assert!(
            matches!(&resolved.location, ReadLocation::ArchiveEntry { entry, .. } if entry == "nested/cover.png")
        );
        assert!(resolved.preloaded_zip_bytes.is_none());
    }

    #[test]
    fn extracted_read_resolution_preserves_folder_winner_proof_for_save() {
        let tmp = TempDir::new().unwrap();
        let image_path = tmp.path().join("00-cover.png");
        image::DynamicImage::new_rgb8(12, 8)
            .save(&image_path)
            .unwrap();
        let mut req = LoadRequest {
            path: tmp.path().to_path_buf(),
            cache_key_override: Some("folderthumb:test".into()),
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            mtime: 71,
            file_size: 0,
            force_cache: true,
            ..Default::default()
        };
        let resolved = resolve_read_after_cache_miss(&req, None, None);
        assert!(matches!(&resolved.location, ReadLocation::File(path) if path == &image_path));
        let proof = resolved.folder_selection_proof.unwrap();
        assert_eq!(proof.winner.path, image_path);
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("cache"), tmp.path()).unwrap(),
        );
        let (_, done) = collect_protocol_messages(&mut req, Some(&catalog), None, 1);
        assert_eq!(done, 1);
        let row = catalog.load_one("folderthumb:test").unwrap().unwrap();
        assert_eq!(row.selection_proof.as_ref(), Some(&proof));
        assert_eq!(
            (row.mtime, row.file_size, row.source_dims),
            (71, 0, Some((12, 8)))
        );
    }

    #[test]
    fn extracted_read_resolution_reads_direct_rar_and_converted_zip_and_saves_outer_stamp() {
        use std::io::Write;
        let tmp = TempDir::new().unwrap();
        let rar = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression/○×△□ Vol.2.rar");
        let (name, bytes) = crate::rar_loader::read_first_image_bytes(&rar).unwrap();
        assert_eq!(name, "test_no_metadata.png");
        let decoded = image::load_from_memory(&bytes).unwrap();
        let converted = tmp.path().join("converted.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&converted).unwrap());
        zip.start_file(
            "normalized/cover.png",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(&bytes).unwrap();
        zip.finish().unwrap();
        for (path, entry) in [(&rar, name.as_str()), (&converted, "normalized/cover.png")] {
            let mut req = LoadRequest {
                path: path.clone(),
                resolve_override: Some(ResolveStrategy::ZipFirstImage),
                cache_key_override: Some("archivethumb:rar:source.rar".into()),
                mtime: 17,
                file_size: 4096,
                force_cache: true,
                ..Default::default()
            };
            let resolved = resolve_read_after_cache_miss(&req, None, None);
            assert!(
                matches!(&resolved.location, ReadLocation::ArchiveEntry { archive, entry: actual }
                if archive == path && actual == entry)
            );
            assert_eq!(
                resolved.preloaded_zip_bytes.as_deref(),
                Some(bytes.as_slice())
            );
            let catalog = Arc::new(
                crate::catalog::CatalogDb::open(
                    &tmp.path().join(entry.replace('/', "-")),
                    tmp.path(),
                )
                .unwrap(),
            );
            let (_, done) = collect_protocol_messages(&mut req, Some(&catalog), None, 1);
            assert_eq!(done, 1);
            let row = catalog
                .load_one("archivethumb:rar:source.rar")
                .unwrap()
                .unwrap();
            assert_eq!((row.mtime, row.file_size), (17, 4096));
            assert_eq!(row.source_dims, Some((decoded.width(), decoded.height())));
        }
    }

    #[test]
    fn extracted_read_resolution_keeps_child_webp_and_proof_when_mirroring() {
        let _data = crate::data_dir::TestDataDirGuard::new();
        let tmp = TempDir::new().unwrap();
        let mut fixture = prepare_pdf_pin_fixture(&tmp, 3);
        fixture.cache_dir = crate::catalog::default_cache_dir();
        let webp = fixture_webp();
        let child_key = save_pdf_pin_webp(&fixture, 3, &webp);
        let mut req = LoadRequest {
            path: fixture.root.clone(),
            cache_key_override: Some("folderthumb:parent".into()),
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
            folder_thumb_depth: 3,
            mtime: 71,
            force_cache: true,
            ..Default::default()
        };
        let resolved = resolve_read_after_cache_miss(&req, Some(&fixture.pin_db), None);
        assert!(matches!(resolved.location, ReadLocation::ChildCached));
        let selection = resolved.child_selection.as_ref().unwrap();
        assert_eq!(selection.container, fixture.child);
        assert_eq!(selection.source_path, fixture.pdf);
        let selected_pin = selection.pin.as_ref().unwrap();
        assert_eq!(selected_pin.container, fixture.child);
        assert_eq!(selected_pin.target.abs_path, fixture.pdf);
        assert_eq!(selected_pin.target.kind, fixture.resolved.kind);
        let cached = resolved.cached_child.as_ref().unwrap();
        assert_eq!(cached.cache_key, child_key);
        assert_eq!(cached.webp_data, webp);
        let proof = resolved.folder_selection_proof.as_ref().unwrap();
        assert_eq!(proof.winner.path, fixture.pdf);
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&tmp.path().join("parent-cache"), &fixture.root)
                .unwrap(),
        );
        let (tx, rx) = mpsc::channel();
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        let done = Arc::new(AtomicUsize::new(0));
        process_load_request(
            &mut req,
            &map,
            &tx,
            Some(&catalog),
            512,
            75,
            512,
            make_decision(CachePolicy::Off, 0, 0),
            &done,
            &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            Some(&fixture.pin_db),
            None,
            None,
            None,
        );
        assert_eq!(done.load(Ordering::Relaxed), 1);
        let messages: Vec<_> = rx.try_iter().collect();
        assert_eq!(messages.len(), 1);
        let row = catalog.load_one("folderthumb:parent").unwrap().unwrap();
        assert_eq!(row.jpeg_data, webp);
        assert_eq!(row.source_dims, cached.source_dims);
        assert_eq!(row.layout_dims, cached.layout_dims);
        assert_eq!(row.selection_proof.as_ref(), Some(proof));
    }

    #[test]
    fn extracted_pin_strategies_keep_parent_key_without_using_its_prefix_for_dispatch() {
        use std::io::Write;
        let tmp = TempDir::new().unwrap();
        let leaf = tmp.path().join("cover.png");
        std::fs::write(&leaf, b"selection only").unwrap();
        let archive = tmp.path().join("child.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        for name in ["first.png", "nested/cover.png"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"selection only").unwrap();
        }
        zip.finish().unwrap();
        for strategy in [
            ResolveStrategy::DirectImage,
            ResolveStrategy::FolderRepresentative,
            ResolveStrategy::ZipFirstImage,
            ResolveStrategy::ZipDirRepresentative,
        ] {
            let path = match strategy {
                ResolveStrategy::DirectImage => leaf.clone(),
                ResolveStrategy::FolderRepresentative => tmp.path().to_path_buf(),
                _ => archive.clone(),
            };
            let req = LoadRequest {
                path,
                resolve_override: Some(strategy),
                zip_dir_prefix: matches!(strategy, ResolveStrategy::ZipDirRepresentative)
                    .then(|| "nested/".into()),
                cache_key_override: Some("folderthumb:parent#pin:leaf".into()),
                ..Default::default()
            };
            let resolved = resolve_read_after_cache_miss(&req, None, None);
            match strategy {
                ResolveStrategy::DirectImage | ResolveStrategy::FolderRepresentative => {
                    assert!(
                        matches!(&resolved.location, ReadLocation::File(path) if path == &leaf)
                    );
                }
                ResolveStrategy::ZipFirstImage => {
                    assert!(
                        matches!(&resolved.location, ReadLocation::ArchiveEntry { archive: path, entry }
                        if path == &archive && entry == "first.png")
                    );
                    assert_eq!(
                        resolved.preloaded_zip_bytes.as_deref(),
                        Some(b"selection only".as_slice())
                    );
                }
                ResolveStrategy::ZipDirRepresentative => {
                    assert!(
                        matches!(&resolved.location, ReadLocation::ArchiveEntry { archive: path, entry }
                        if path == &archive && entry == "nested/cover.png")
                    );
                }
            }
        }
        let seeded = LoadRequest {
            path: tmp.path().to_path_buf(),
            folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::Seeded),
            cache_key_override: Some("folderthumb:parent#pin:video".into()),
            ..Default::default()
        };
        assert!(matches!(
            resolve_read_after_cache_miss(&seeded, None, None).location,
            ReadLocation::Unreadable { cancelled: false }
        ));
    }

    #[test]
    fn resolve_folder_thumb_sorts_subdirs_by_date_desc() {
        let tmp = TempDir::new().unwrap();
        let old_dir = tmp.path().join("old");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(old_dir.join("a.jpg"), b"not decoded").unwrap();

        // mtime_secs は秒精度なので、日付順の差が確実に出るまで待つ。
        std::thread::sleep(std::time::Duration::from_millis(1_100));

        let new_dir = tmp.path().join("new");
        std::fs::create_dir_all(&new_dir).unwrap();
        let expected = new_dir.join("a.jpg");
        std::fs::write(&expected, b"not decoded").unwrap();

        let picked = resolve_folder_thumb_image(tmp.path(), SortOrder::DateDesc, 1, None);

        assert_eq!(resolved_image_path(picked), Some(expected));
    }

    #[test]
    fn resolve_folder_thumb_prefers_direct_images_before_child_folders() {
        let tmp = TempDir::new().unwrap();
        let sub = tmp.path().join("01-sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("09.jpg"), b"not decoded").unwrap();
        let expected = tmp.path().join("00.jpg");
        std::fs::write(&expected, b"not decoded").unwrap();

        let picked = resolve_folder_thumb_image(tmp.path(), SortOrder::Numeric, 1, None);

        assert_eq!(resolved_image_path(picked), Some(expected));
    }

    #[test]
    fn resolve_folder_thumb_depth_zero_uses_direct_images() {
        let tmp = TempDir::new().unwrap();
        let sub = tmp.path().join("01-sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("00.jpg"), b"not decoded").unwrap();
        let expected = tmp.path().join("01.jpg");
        std::fs::write(&expected, b"not decoded").unwrap();

        let picked = resolve_folder_thumb_image(tmp.path(), SortOrder::Numeric, 0, None);

        assert_eq!(resolved_image_path(picked), Some(expected));
    }

    #[test]
    fn pdf_geometry_save_keeps_raster_pixels_and_page_layout_separate() {
        let tmp = TempDir::new().unwrap();
        let catalog = crate::catalog::CatalogDb::open(
            &tmp.path().join("cache"),
            &tmp.path().join("book.pdf"),
        )
        .unwrap();
        let raster = image::DynamicImage::new_rgb8(1135, 1730);
        let page_layout = (468_600, 714_360);

        encode_and_save_with_geometry(
            &raster,
            None,
            Some(page_layout),
            "page_0000",
            &catalog,
            1,
            10,
            512,
            75,
            &CoverIdentity::Page(crate::edit_source::page_key_for_pdf(
                &tmp.path().join("book.pdf"),
                0,
            )),
        )
        .expect("encode PDF thumbnail geometry");

        let entry = catalog.load_one("page_0000").unwrap().unwrap();
        assert_eq!(entry.source_dims, Some((1135, 1730)));
        assert_eq!(entry.layout_dims, Some(page_layout));
        let (thumb_w, thumb_h) = crate::catalog::decode_thumb_dims(&entry.jpeg_data).unwrap();
        let thumb_aspect = thumb_w as f64 / thumb_h as f64;
        let layout_aspect = page_layout.0 as f64 / page_layout.1 as f64;
        assert!(
            ((thumb_aspect - layout_aspect) / layout_aspect).abs() < 0.001,
            "thumb={thumb_w}x{thumb_h} layout={:?}",
            page_layout
        );
    }

    #[test]
    fn epub_thumb_request_replaces_display_metadata_with_generation_identity() {
        let path = Path::new("book.epub");
        let read = crate::pdf_loader::generation_target_for_test(path, 17, 4096);
        let mut pdf_owner = crate::pdf_loader::PdfRenderEpochOwner::fresh();
        let req = LoadRequest {
            path: path.to_path_buf(),
            pdf_page: Some(0),
            mtime: 123,
            file_size: 456,
            pdf_stamp_policy: PdfStampPolicy::ResolveInWorker,
            cache_key_override: Some("pdfthumb:book.epub#pin:pdfpage".into()),
            pdf_render_validity: crate::pdf_loader::PdfRenderValidity::Viewer(pdf_owner.snapshot()),
            ..Default::default()
        };
        pdf_owner.advance();
        let stamped = stamp_resolved_pdf_request(&req, &read).unwrap();
        assert!(
            stamped
                .pdf_render_validity
                .same_request(&req.pdf_render_validity)
        );
        assert!(stamped.pdf_render_validity.is_stale());
        assert_eq!((stamped.mtime, stamped.file_size), (17, 4096));
        assert_eq!(
            stamped.cache_key_override.as_deref(),
            Some("pdfthumb:book.epub#pin:pdfpage|generation:17:4096")
        );
        assert_eq!((req.mtime, req.file_size), (123, 456));
        let new_generation = crate::pdf_loader::generation_target_for_test(path, 18, 4096);
        let fresh = stamp_resolved_pdf_request(&req, &new_generation).unwrap();
        assert!(
            fresh
                .pdf_render_validity
                .same_request(&req.pdf_render_validity)
        );
        assert!(fresh.pdf_render_validity.is_stale());
        assert_ne!(
            (stamped.mtime, stamped.file_size),
            (fresh.mtime, fresh.file_size)
        );
        assert_ne!(stamped.cache_key_override, fresh.cache_key_override);
    }

    fn cached_epub_cover_request(root: &Path, no_art: bool) -> LoadRequest {
        let source = root.join("book.epub");
        std::fs::write(
            &source,
            b"synthetic source; cached result avoids a child process",
        )
        .unwrap();
        let cache_dir = root.join("cover-cache");
        let admission = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit();
        let state = crate::epub_cache::source_state(&std::fs::metadata(&source).unwrap());
        let stamp = crate::catalog::AudioArtSourceStamp {
            mtime_secs: state.mtime_ticks as i64,
            file_size: state.size as i64,
        };
        let scope = crate::catalog::AudioArtCatalogScope::new(root);
        let key = scope.key_for_kind(&source, crate::catalog::EmbeddedArtKind::EpubCoverV1);
        if no_art {
            crate::catalog::save_audio_art_absence(
                &cache_dir,
                &scope,
                &key,
                stamp,
                admission,
                &AtomicBool::new(false),
            )
            .unwrap();
        } else {
            let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                64,
                96,
                image::Rgba([17, 53, 119, 255]),
            ));
            let (jpeg_data, _, _) = crate::catalog::encode_thumb_webp(&image, 96, 75.0).unwrap();
            let entry = crate::catalog::CacheEntry {
                mtime: stamp.mtime_secs,
                file_size: stamp.file_size,
                jpeg_data,
                source_dims: Some((640, 960)),
                layout_dims: None,
                cover: CoverIdentity::Unrotatable,
                auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                folder_provenance: None,
                selection_proof: None,
            };
            crate::catalog::save_audio_art_pixels(
                &cache_dir,
                &scope,
                &key,
                &entry,
                admission,
                &AtomicBool::new(false),
            )
            .unwrap();
        }
        LoadRequest {
            path: source,
            pdf_page: Some(0),
            pdf_stamp_policy: PdfStampPolicy::ResolveInWorker,
            cache_key_override: Some("pdfthumb:book.epub".into()),
            epub_cover: EpubCoverRequest::Prepared {
                cache_dir,
                admission,
                io_sem: Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            },
            source_policy: LoadSourcePolicy::CacheOnly,
            ..Default::default()
        }
    }

    fn unconverted_epub_cover_request(
        root: &Path,
        no_art: bool,
    ) -> (LoadRequest, crate::pdf_loader::TestEpubFailure) {
        let req = cached_epub_cover_request(root, no_art);
        let guard = crate::pdf_loader::fail_epub_for_test(
            &req.path,
            crate::pdf_loader::PdfReadError::NotConverted,
        );
        assert!(matches!(
            prepare_load_request_stamp(&req),
            Err(PrepareRequestError::NotConverted)
        ));
        (req, guard)
    }

    fn run_epub_cover_request(
        req: &LoadRequest,
    ) -> (
        ThumbMsg,
        std::collections::HashMap<String, crate::catalog::CacheEntry>,
    ) {
        let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        process_load_request(
            &mut req.clone(),
            &cache_map,
            &tx,
            None,
            96,
            75,
            96,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            &done,
            &stats,
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(done.load(Ordering::Relaxed), 1);
        assert_eq!(stats.lock().unwrap().count_failed, 0);
        (rx.try_recv().unwrap(), cache_map.into_inner().unwrap())
    }

    #[test]
    fn marked_unconverted_epub_tile_uses_final_unrotatable_art_without_pdf_cache_writes() {
        let root = tempfile::tempdir().unwrap();
        let (mut req, _unconverted) = unconverted_epub_cover_request(root.path(), false);
        for key in [
            "pdfthumb:book.epub".to_owned(),
            format!("pdfthumb:{}", req.path.display()),
        ] {
            req.cache_key_override = Some(key.clone());
            let (message, map) = run_epub_cover_request(&req);
            let pixels = message.pixels().expect("cached EPUB cover");
            assert_eq!(pixels.cover, CoverIdentity::Unrotatable);
            assert_eq!(pixels.origin, ThumbLoadOrigin::FinalCache);
            assert!(pixels.origin.blocks_idle_upgrade());
            assert_eq!(pixels.source_dims, Some((640, 960)));
            assert!(matches!(
                pixels.auto_material,
                crate::cover_auto_material::AutoMaterial::NotAutomatic
            ));
            assert!(map.is_empty());
            let EpubCoverRequest::Prepared { cache_dir, .. } = &req.epub_cover else {
                unreachable!()
            };
            let catalog = crate::catalog::CatalogDb::open(cache_dir, root.path()).unwrap();
            assert!(catalog.load_one(&key).unwrap().is_none());
            assert!(catalog.load_all().unwrap().is_empty());
        }
    }

    #[test]
    fn extracted_epub_cover_bypasses_parent_row_writeback() {
        let root = tempfile::tempdir().unwrap();
        let (mut req, _unconverted) = unconverted_epub_cover_request(root.path(), false);
        let EpubCoverRequest::Prepared {
            cache_dir,
            admission,
            ..
        } = &req.epub_cover
        else {
            unreachable!()
        };
        let cache_dir = cache_dir.clone();
        let key = req.cache_key_override.clone().unwrap();
        req.catalog_target = RequestCatalog::Parent {
            row: ParentRow {
                source: req.path.clone(),
                folder: root.path().to_path_buf(),
                row_key: key.clone(),
            },
            work: crate::catalog::CatalogWork::with_admission(&cache_dir, *admission),
        };
        let (message, map) = run_epub_cover_request(&req);
        assert!(message.pixels().is_some());
        assert!(map.is_empty());
        let catalog = crate::catalog::CatalogDb::open(&cache_dir, root.path()).unwrap();
        assert!(catalog.load_one(&key).unwrap().is_none());
        assert!(catalog.load_all().unwrap().is_empty());
    }

    #[test]
    fn unmarked_epub_page_does_not_use_saved_cover() {
        let root = tempfile::tempdir().unwrap();
        let (mut req, _unconverted) = unconverted_epub_cover_request(root.path(), false);
        req.epub_cover = EpubCoverRequest::Disabled;
        assert!(run_epub_cover_request(&req).0.pixels().is_none());
    }

    #[test]
    fn marked_epub_unavailable_does_not_use_saved_cover() {
        let root = tempfile::tempdir().unwrap();
        let req = cached_epub_cover_request(root.path(), false);
        let _failure = crate::pdf_loader::fail_epub_for_test(
            &req.path,
            crate::pdf_loader::PdfReadError::EpubUnavailable {
                reason: "test startup gate".into(),
            },
        );
        assert!(matches!(
            prepare_load_request_stamp(&req),
            Err(PrepareRequestError::Unavailable)
        ));
        assert!(run_epub_cover_request(&req).0.pixels().is_none());
    }

    #[test]
    fn epub_book_pin_uses_automatic_cover_only_after_not_converted() {
        let root = tempfile::tempdir().unwrap();
        let (fallback, _unconverted) = unconverted_epub_cover_request(root.path(), false);
        let req = LoadRequest {
            epub_cover: EpubCoverRequest::Disabled,
            pdf_page: Some(7),
            epub_pin_fallback: Some(PinFallback::EpubBookCover(Box::new(fallback.clone()))),
            ..fallback
        };
        assert!(run_epub_cover_request(&req).0.pixels().is_some());
    }

    #[test]
    fn epub_book_pin_fallback_stays_embedded_when_next_resolve_is_converted() {
        for no_art in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let mut fallback = cached_epub_cover_request(root.path(), no_art);
            let source = fallback.path.clone();
            let EpubCoverRequest::Prepared {
                cache_dir,
                admission,
                ..
            } = &fallback.epub_cover
            else {
                unreachable!()
            };
            let cache_dir = cache_dir.clone();
            let work = crate::catalog::CatalogWork::with_admission(&cache_dir, *admission);
            // The first result is NotConverted. If a caller resolves again,
            // publication is observable as this converted generation instead.
            let _generation = crate::pdf_loader::pin_epub_for_test(&source, 981, 4096);
            let _first_failure = crate::pdf_loader::fail_epub_once_for_test(
                &source,
                crate::pdf_loader::PdfReadError::NotConverted,
            );
            let resolves = crate::pdf_loader::RemoteResolveTestCounter::for_path(&source);
            fallback.idx = 99; // Only the outer request belongs to keep 0..1.
            let key = "pdfthumb:book.epub#pin:cover-race".to_owned();
            let req = LoadRequest {
                idx: 0,
                request_id: ThumbnailRequestId::Registered(501),
                input_seq: 12,
                items_gen: 19,
                pdf_page: Some(7),
                epub_cover: EpubCoverRequest::Disabled,
                cache_key_override: Some(key.clone()),
                catalog_target: RequestCatalog::Parent {
                    row: ParentRow {
                        source: source.clone(),
                        folder: root.path().to_path_buf(),
                        row_key: key.clone(),
                    },
                    work,
                },
                epub_pin_fallback: Some(PinFallback::EpubBookCover(Box::new(fallback.clone()))),
                ..fallback
            };
            let (message, map) = run_epub_cover_request(&req);
            assert_eq!(
                resolves.take(),
                1,
                "book art must not resolve PDF page 0 again"
            );
            assert_eq!(
                (
                    message.idx,
                    message.request_id,
                    message.input_seq,
                    message.items_gen
                ),
                (0, req.request_id, 12, 19)
            );
            if no_art {
                assert!(message.pixels().is_none());
                assert!(!message.is_canceled());
            } else {
                let pixels = message.pixels().expect("the cached embedded cover");
                assert_eq!(pixels.cover, CoverIdentity::Unrotatable);
                assert_eq!(pixels.origin, ThumbLoadOrigin::FinalCache);
                assert!(pixels.origin.blocks_idle_upgrade());
                assert_eq!(pixels.source_dims, Some((640, 960)));
                assert!(matches!(
                    pixels.auto_material,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic
                ));
            }
            assert!(map.is_empty());
            let catalog = crate::catalog::CatalogDb::open(&cache_dir, root.path()).unwrap();
            assert!(catalog.load_one(&key).unwrap().is_none());
            assert!(catalog.load_one("pdfthumb:book.epub").unwrap().is_none());
            assert!(catalog.load_all().unwrap().is_empty());
            // Confirm the one-shot seam did not leave a permanent failure: a
            // second resolution really would have entered the converted route.
            let read = crate::pdf_loader::resolve_read_target(&source).unwrap();
            assert_eq!(read.stamp.generation_catalog_pair(), Some((981, 4096)));
        }
    }

    #[test]
    fn epub_book_pin_cover_fallback_cancels_outside_outer_keep() {
        let root = tempfile::tempdir().unwrap();
        let (fallback, _unconverted) = unconverted_epub_cover_request(root.path(), false);
        let req = LoadRequest {
            idx: 1,
            pdf_page: Some(7),
            epub_cover: EpubCoverRequest::Disabled,
            epub_pin_fallback: Some(PinFallback::EpubBookCover(Box::new(fallback.clone()))),
            ..fallback
        };
        assert!(run_epub_cover_request(&req).0.is_canceled());
    }

    #[test]
    fn epub_book_pin_cover_fallback_does_not_extract_when_unavailable() {
        let root = tempfile::tempdir().unwrap();
        let fallback = cached_epub_cover_request(root.path(), false);
        let _unavailable = crate::pdf_loader::fail_epub_for_test(
            &fallback.path,
            crate::pdf_loader::PdfReadError::EpubUnavailable {
                reason: "test startup gate".into(),
            },
        );
        let resolves = crate::pdf_loader::RemoteResolveTestCounter::for_path(&fallback.path);
        let req = LoadRequest {
            pdf_page: Some(7),
            epub_cover: EpubCoverRequest::Disabled,
            epub_pin_fallback: Some(PinFallback::EpubBookCover(Box::new(fallback.clone()))),
            ..fallback
        };
        let (message, map) = run_epub_cover_request(&req);
        assert!(message.pixels().is_none());
        assert_eq!(resolves.take(), 1);
        assert!(map.is_empty());
    }

    #[test]
    fn marked_epub_out_of_keep_uses_cancel_terminal() {
        let root = tempfile::tempdir().unwrap();
        let (mut req, _unconverted) = unconverted_epub_cover_request(root.path(), false);
        req.idx = 1;
        assert!(run_epub_cover_request(&req).0.is_canceled());
    }

    #[test]
    fn converted_epub_pin_keeps_page_and_does_not_use_automatic_fallback() {
        let root = tempfile::tempdir().unwrap();
        let automatic = cached_epub_cover_request(root.path(), false);
        let _pin = crate::pdf_loader::pin_epub_for_test(&automatic.path, 773, 4096);
        let req = LoadRequest {
            pdf_page: Some(7),
            epub_cover: EpubCoverRequest::Disabled,
            epub_pin_fallback: Some(PinFallback::EpubBookCover(Box::new(automatic.clone()))),
            cache_key_override: Some("pdfthumb:book.epub#pin:pdfpage".into()),
            ..automatic
        };
        let (stamped, read) = prepare_load_request_stamp(&req).unwrap().unwrap();
        assert_eq!(stamped.pdf_page, Some(7));
        assert_eq!((stamped.mtime, stamped.file_size), (773, 4096));
        assert_eq!(
            cache_key_for_request(&stamped).unwrap().as_ref(),
            pin_key_with_generation("pdfthumb:book.epub#pin:pdfpage", (773, 4096))
        );
        assert_eq!(read.stamp.generation_catalog_pair(), Some((773, 4096)));
        // No PDF row is available: a converted CacheOnly miss must never substitute the saved art.
        assert!(run_epub_cover_request(&req).0.pixels().is_none());
    }

    #[test]
    fn marked_epub_no_cover_keeps_existing_icon_terminal() {
        let root = tempfile::tempdir().unwrap();
        let (req, _unconverted) = unconverted_epub_cover_request(root.path(), true);
        let (message, map) = run_epub_cover_request(&req);
        assert!(message.pixels().is_none());
        assert!(!message.is_canceled());
        assert!(map.is_empty());
    }

    #[test]
    fn epub_resolution_distinguishes_not_converted_from_other_errors() {
        let root = tempfile::tempdir().unwrap();
        let (req, _unconverted) = unconverted_epub_cover_request(root.path(), false);
        assert!(matches!(
            prepare_load_request_stamp(&req),
            Err(PrepareRequestError::NotConverted)
        ));
    }

    #[test]
    fn unconverted_epub_tile_uses_icon_fallback_without_recording_failure() {
        let temp = tempfile::tempdir().unwrap();
        let (req, _unconverted) = unconverted_epub_cover_request(temp.path(), true);
        let cache_map = std::sync::RwLock::new(std::collections::HashMap::new());
        let (tx, rx) = std::sync::mpsc::channel();
        let gen_done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        process_load_request(
            &mut req.clone(),
            &cache_map,
            &tx,
            None,
            64,
            75,
            64,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            &gen_done,
            &stats,
            None,
            &Arc::new(AtomicUsize::new(0)),
            &Arc::new(AtomicUsize::new(1)),
            None,
            None,
            None,
            None,
            None,
        );
        let message = rx.try_recv().expect("icon fallback result");
        assert!(message.pixels().is_none());
        assert!(!message.is_canceled());
        assert_eq!(stats.lock().unwrap().count_failed, 0);
    }

    #[test]
    fn reconverted_epub_thumbnail_worker_hits_current_generation_row() {
        let fixture = crate::epub_cache::reconverted_for_worker_test();
        let source_meta = std::fs::metadata(&fixture.source).unwrap();
        let cache_dir = fixture.source.parent().unwrap().join("cover-cache");
        let admission = crate::catalog::CatalogAccess::for_cache_dir(&cache_dir).admit();
        let req = LoadRequest {
            idx: 0,
            path: fixture.source.clone(),
            pdf_page: Some(0),
            mtime: crate::ui_helpers::mtime_secs(&source_meta),
            file_size: source_meta.len() as i64,
            pdf_stamp_policy: PdfStampPolicy::ResolveInWorker,
            epub_cover: EpubCoverRequest::Prepared {
                cache_dir,
                admission,
                io_sem: Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
            },
            ..Default::default()
        };
        let key = cache_key_for_request(&req).unwrap().into_owned();
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([30, 80, 160, 255]));
        let mut webp = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut webp),
                image::ImageFormat::WebP,
            )
            .unwrap();
        let cache_map = std::sync::RwLock::new(std::collections::HashMap::from([(
            key,
            crate::catalog::CacheEntry {
                auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                cover: CoverIdentity::Legacy,
                mtime: fixture.current.generation_id,
                file_size: fixture.current.pdf_size as i64,
                jpeg_data: webp,
                source_dims: Some((4, 4)),
                layout_dims: None,
                folder_provenance: None,
                selection_proof: None,
            },
        )]));
        let (tx, rx) = std::sync::mpsc::channel();
        let gen_done = Arc::new(AtomicUsize::new(0));
        let stats = Arc::new(Mutex::new(crate::stats::ThumbStats::default()));
        let keep_start = Arc::new(AtomicUsize::new(0));
        let keep_end = Arc::new(AtomicUsize::new(1));
        process_load_request(
            &mut req.clone(),
            &cache_map,
            &tx,
            None,
            64,
            75,
            64,
            make_decision(CachePolicy::Off, 25, 2_000_000),
            &gen_done,
            &stats,
            None,
            &keep_start,
            &keep_end,
            None,
            None,
            None,
            None,
            None,
        );
        let message = rx.try_recv().unwrap();
        assert!(
            message.pixels().is_some(),
            "worker must hit the current WebP row"
        );
        assert_ne!(fixture.old.page_count, fixture.current.page_count);
    }

    #[test]
    fn reconverted_epub_catchup_worker_writes_current_generation_page_count() {
        let fixture = crate::epub_cache::reconverted_for_worker_test();
        let tmp = tempfile::tempdir().unwrap();
        let catalog = crate::catalog::CatalogDb::open(tmp.path(), tmp.path()).unwrap();
        let filename = fixture.source.file_name().unwrap().to_str().unwrap();
        catalog
            .set_pdf_meta(
                filename,
                fixture.old.generation_id,
                fixture.old.pdf_size as i64,
                fixture.old.page_count,
                false,
            )
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut calls = 0;
        process_meta_only_with(&fixture.source, &catalog, &cancel, |_, read, _| {
            calls += 1;
            assert_eq!(
                read.unwrap().stamp.generation_catalog_pair(),
                Some((
                    fixture.current.generation_id,
                    fixture.current.pdf_size as i64
                ))
            );
            Ok(fixture.current.page_count)
        });
        assert_eq!(calls, 1);
        assert_eq!(
            catalog
                .get_pdf_meta(
                    filename,
                    fixture.current.generation_id,
                    fixture.current.pdf_size as i64,
                )
                .unwrap()
                .unwrap()
                .0,
            fixture.current.page_count
        );
    }

    #[test]
    fn epub_catchup_neighbor_and_folder_resolution_share_generation_stamp() {
        let path = Path::new("book.epub");
        let first = crate::pdf_loader::generation_target_for_test(path, 17, 4096);
        let second = crate::pdf_loader::generation_target_for_test(path, 18, 4096);
        let (mtime, size, read) = resolved_epub_derived_stamp(first.clone()).unwrap();
        assert_eq!((mtime, size), (17, 4096));
        assert_eq!(read, Some(first));
        let (next_mtime, next_size, _) = resolved_epub_derived_stamp(second).unwrap();
        assert_ne!((mtime, size), (next_mtime, next_size));
    }
}

/// 画像1枚をデコード・エンコード・カタログ保存する。成功時は WebP バイト数を返す。
/// load_one_cached と違い、mpsc 送信・ログ出力・進捗更新は行わないバッチ処理専用版。
pub fn build_and_save_one(
    path: &Path,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    raw_executor: &crate::raw::RawDevelopExecutor,
    books_root: Option<&Path>,
) -> Option<usize> {
    let decoded = decode_cache_thumbnail(path, thumb_px, raw_executor, None)?;
    save_cache_thumbnail(
        path,
        decoded,
        catalog,
        mtime,
        file_size,
        thumb_px,
        thumb_quality,
        books_root,
    )
    .ok()
}

pub(crate) struct DecodedCacheThumbnail {
    image: image::DynamicImage,
    source_dims: Option<(u32, u32)>,
}

#[derive(Debug)]
pub(crate) enum CacheThumbnailError {
    Unreadable,
    Save(rusqlite::Error),
    Cancelled,
}

/// The same raster/EXIF path used by manual cache creation. Idle preparation
/// wraps just this decode in its panic/reading-marker boundary, and passes its
/// stop flag so that a stop does not wait behind other large pictures.
pub(crate) fn decode_cache_thumbnail(
    path: &Path,
    thumb_px: u32,
    raw_executor: &crate::raw::RawDevelopExecutor,
    cancel: Option<&Arc<AtomicBool>>,
) -> Option<DecodedCacheThumbnail> {
    if crate::raw_format::is_raw_path(path) {
        let raster = decode_raw_thumbnail_on_worker(
            crate::raw::RawOwnedSource::Path(path.to_owned()),
            thumb_px,
            raw_executor,
        )
        .ok()?;
        return Some(DecodedCacheThumbnail {
            image: raster.image,
            source_dims: Some(raster.developed_dims),
        });
    }
    // JPEG なら TurboJPEG DCT scale を先に試す (load_one_cached と同じ方針)。
    // cache creator は UI セルサイズに依存しない bulk worker なので target は thumb_px。
    let mut dct_stats: Option<ScaleStats> = None;
    let turbo_img = if is_jpeg_ext(path) {
        match decode_jpeg_turbo_scaled_from_path(path, thumb_px) {
            Ok((img, stats)) => {
                dct_stats = Some(stats);
                Some(img)
            }
            Err(DctDecodeError::TerminalRejection(msg)) => {
                crate::logger::log(format!(
                    "build_and_save_one: DCT terminal rejection {path:?}: {msg}"
                ));
                return None;
            }
            Err(DctDecodeError::Fallback(_)) => None,
        }
    } else {
        None
    };
    // 拡張子ベース → マジックバイト fallback（load_one_cached と同じ方針）
    let source = crate::image_decode::Source::Path(path);
    let decoded = match turbo_img {
        Some(img) => crate::image_decode::Decoded::legacy(img, crate::stats::DecodeSource::Native),
        None => crate::image_decode::decode_with_native(
            source,
            crate::avif_decoder::Workload::Background,
            None,
            cancel.map(Arc::as_ref),
            Some(crate::image_decode::SusieStep {
                priority: false,
                cancel: cancel.cloned(),
            }),
            || {
                image::open(path).or_else(|_| {
                    use std::io::BufReader;
                    let f = std::fs::File::open(path)?;
                    image::ImageReader::new(BufReader::new(f))
                        .with_guessed_format()
                        .map_err(image::ImageError::IoError)?
                        .decode()
                })
            },
        )
        .ok()?,
    };
    let orientation = if decoded.orientation == crate::image_decode::Orientation::Applied {
        1
    } else {
        read_exif_orientation(path)
    };
    let img = apply_orientation(decoded.image, orientation);
    let source_dims = dct_stats.map(|s| s.source_dims_after_exif(orientation));

    Some(DecodedCacheThumbnail {
        image: img,
        source_dims,
    })
}

pub(crate) fn save_cache_thumbnail(
    path: &Path,
    raster: DecodedCacheThumbnail,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    books_root: Option<&Path>,
) -> Result<usize, CacheThumbnailError> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(CacheThumbnailError::Unreadable)?;
    encode_and_save_with_geometry_result(
        &raster.image,
        raster.source_dims,
        None,
        name,
        catalog,
        mtime,
        file_size,
        thumb_px,
        thumb_quality,
        &cover_identity_for_location(&ReadLocation::File(path.to_owned()), books_root),
    )
}

/// デコード済み画像を WebP エンコードしてカタログに保存する共通ヘルパー。
///
/// `source_dims` は `img` の現寸法 (= DCT scale 適用前提なら元寸法ではないので注意)。
/// DCT scale 経由で渡される caller は `encode_and_save_with_source_dims` を使う。
pub fn encode_and_save(
    img: &image::DynamicImage,
    key: &str,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    cover: &CoverIdentity,
) -> Option<usize> {
    encode_and_save_with_source_dims(
        img,
        None,
        key,
        catalog,
        mtime,
        file_size,
        thumb_px,
        thumb_quality,
        cover,
    )
}

/// `encode_and_save` の source_dims override 付き版。
///
/// DCT スケール経由で `img` が縮小済みの場合、catalog の `source_dims` は
/// **元寸法** (decode 前の寸法) を保存する必要があるため、caller が
/// `ScaleStats.source_dims_after_exif()` で算出した override 値を渡す。
///
/// `source_dims_override = None` のときは旧 `encode_and_save` と同じ動作で
/// `(img.width(), img.height())` を保存する。
pub fn encode_and_save_with_source_dims(
    img: &image::DynamicImage,
    source_dims_override: Option<(u32, u32)>,
    key: &str,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    cover: &CoverIdentity,
) -> Option<usize> {
    encode_and_save_with_geometry(
        img,
        source_dims_override,
        None,
        key,
        catalog,
        mtime,
        file_size,
        thumb_px,
        thumb_quality,
        cover,
    )
}

/// Pixel coordinate dimensions and layout-only dimensions are persisted in
/// separate columns. `layout_dims` controls thumbnail fitting when present but
/// never changes the pixel meaning of `source_dims`.
#[allow(clippy::too_many_arguments)]
fn encode_and_save_with_geometry(
    img: &image::DynamicImage,
    source_dims_override: Option<(u32, u32)>,
    layout_dims: Option<(u32, u32)>,
    key: &str,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    cover: &CoverIdentity,
) -> Option<usize> {
    encode_and_save_with_geometry_result(
        img,
        source_dims_override,
        layout_dims,
        key,
        catalog,
        mtime,
        file_size,
        thumb_px,
        thumb_quality,
        cover,
    )
    .ok()
}

#[allow(clippy::too_many_arguments)]
fn encode_and_save_with_geometry_result(
    img: &image::DynamicImage,
    source_dims_override: Option<(u32, u32)>,
    layout_dims: Option<(u32, u32)>,
    key: &str,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    cover: &CoverIdentity,
) -> Result<usize, CacheThumbnailError> {
    let source_dims = source_dims_override.or(Some((img.width(), img.height())));
    let (webp_data, w, h) = crate::catalog::encode_thumb_webp_with_aspect_dims(
        img,
        thumb_px,
        thumb_quality as f32,
        layout_dims
            .or(source_dims)
            .unwrap_or((img.width(), img.height())),
    )
    .ok_or(CacheThumbnailError::Unreadable)?;
    catalog
        .save_with_layout_dims(
            key,
            mtime,
            file_size,
            w,
            h,
            source_dims,
            layout_dims,
            &webp_data,
            cover,
            crate::cover_auto_material::AutoMaterial::NotAutomatic,
        )
        .map_err(|error| {
            if catalog.is_retired() {
                CacheThumbnailError::Cancelled
            } else {
                CacheThumbnailError::Save(error)
            }
        })?;
    Ok(webp_data.len())
}

/// ZIP 内の画像エントリ1つをデコードしてキャッシュに保存する。
/// バッチキャッシュ作成用。**現状 unused** だが、将来再利用に備えて
/// DCT scale 経路と source_dims override 対応を入れてある (= source 監査時の整合性維持)。
pub fn build_and_save_one_zip(
    zip_path: &Path,
    entry_name: &str,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
    raw_executor: &crate::raw::RawDevelopExecutor,
) -> Option<usize> {
    let bytes = crate::zip_loader::read_entry_bytes(zip_path, entry_name).ok()?;
    if crate::raw_format::is_raw_path(Path::new(entry_name)) {
        let raster = decode_raw_thumbnail_on_worker(
            crate::raw::RawOwnedSource::Bytes(Arc::from(bytes)),
            thumb_px,
            raw_executor,
        )
        .ok()?;
        return encode_and_save_with_source_dims(
            &raster.image,
            Some(raster.developed_dims),
            entry_name,
            catalog,
            mtime,
            file_size,
            thumb_px,
            thumb_quality,
            &cover_identity_for_location(
                &ReadLocation::ArchiveEntry {
                    archive: zip_path.to_owned(),
                    entry: entry_name.to_owned(),
                },
                None,
            ),
        );
    }
    // JPEG なら DCT scale を試す + 元寸法を source_dims に保存
    let orientation = read_exif_orientation_from_bytes(&bytes);
    let (img, source_dims) = if is_jpeg_entry(entry_name) {
        match decode_jpeg_turbo_scaled_from_bytes(&bytes, thumb_px) {
            Ok((img, stats)) => (Some(img), Some(stats.source_dims_after_exif(orientation))),
            Err(DctDecodeError::TerminalRejection(_)) => return None,
            Err(DctDecodeError::Fallback(_)) => (None, None),
        }
    } else {
        (None, None)
    };
    let source = crate::image_decode::Source::Bytes {
        bytes: &bytes,
        hint: entry_name,
    };
    let decoded = match img {
        Some(image) => {
            crate::image_decode::Decoded::legacy(image, crate::stats::DecodeSource::Native)
        }
        None => crate::image_decode::decode(
            source,
            crate::avif_decoder::Workload::Background,
            false,
            None,
        )
        .ok()?,
    };
    let orientation = if decoded.orientation == crate::image_decode::Orientation::Applied {
        1
    } else {
        orientation
    };
    let img = apply_orientation(decoded.image, orientation);
    encode_and_save_with_source_dims(
        &img,
        source_dims,
        entry_name,
        catalog,
        mtime,
        file_size,
        thumb_px,
        thumb_quality,
        &cover_identity_for_location(
            &ReadLocation::ArchiveEntry {
                archive: zip_path.to_owned(),
                entry: entry_name.to_owned(),
            },
            None,
        ),
    )
}

/// PDF の1ページをレンダリングしてキャッシュに保存する。
/// バッチキャッシュ作成用。
pub fn build_and_save_one_pdf(
    pdf_path: &Path,
    epub_read: Option<&crate::pdf_loader::ReadTarget>,
    page_num: u32,
    password: Option<&str>,
    catalog: &crate::catalog::CatalogDb,
    mtime: i64,
    file_size: i64,
    thumb_px: u32,
    thumb_quality: u8,
) -> Option<usize> {
    // バッチキャッシュ作成は Normal 優先度 + 非 UI 経路なので Unscoped:
    // フルスクリーン操作より優先されない、かつ UI nav の bump で巻き込まれない
    // + AbortOnCancel (bulk は cancel=明示中断意図)
    let res = if let Some(read) = epub_read {
        crate::pdf_loader::render_page_with_read_target(
            pdf_path,
            read,
            page_num,
            thumb_px,
            password,
            None,
            crate::pdf_loader::JobPriority::Normal,
            crate::pdf_loader::PdfRenderValidity::Unscoped,
            crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
        )
    } else {
        crate::pdf_loader::render_page(
            pdf_path,
            page_num,
            thumb_px,
            password,
            None,
            crate::pdf_loader::JobPriority::Normal,
            crate::pdf_loader::PdfRenderValidity::Unscoped,
            crate::pdf_loader::CancelWaitPolicy::AbortOnCancel,
        )
    }
    .ok()?;
    let key = crate::grid_item::pdf_page_cache_key(page_num);
    encode_and_save_with_geometry(
        &res.image,
        None,
        res.page_size_points.catalog_layout_dims(),
        &key,
        catalog,
        mtime,
        file_size,
        thumb_px,
        thumb_quality,
        &cover_identity_for_location(
            &ReadLocation::PdfPage {
                pdf: pdf_path.to_owned(),
                page: page_num,
            },
            None,
        ),
    )
}

#[cfg(all(test, windows))]
mod avif_tests {
    use super::*;
    #[test]
    fn avif_thumbnail_uses_transformed_non_square_source_dimensions() {
        let bytes = crate::avif_decoder::tests::with_clap_and_mirror(true);
        let mut decoder = crate::stats::DecodeSource::Native;
        let mut orientation = crate::image_decode::Orientation::NeedsExif;
        let image = decode_zip_chain(
            &bytes,
            "page.avif",
            false,
            None,
            &mut decoder,
            &mut orientation,
            None,
        )
        .unwrap();
        assert_eq!(orientation, crate::image_decode::Orientation::Applied);
        let source_dims = (image.width(), image.height());
        assert_eq!(source_dims, (64, 32));
        let thumb = resize_to_display_color_image(&image, 64, Some(source_dims));
        assert_eq!(thumb.resolution(), [64, 32]);
    }
    #[test]
    fn avif_thumbnail_zip_chain_preserves_transform_alpha_and_source_dims() {
        for name in ["quadrant_irot90cw", "quadrant_alpha_444"] {
            let bytes = std::fs::read(crate::avif_decoder::tests::fixture(name)).unwrap();
            let mut decoder = crate::stats::DecodeSource::Native;
            let mut orientation = crate::image_decode::Orientation::NeedsExif;
            let image = decode_zip_chain(
                &bytes,
                "page.AVIF",
                false,
                None,
                &mut decoder,
                &mut orientation,
                None,
            )
            .unwrap();
            assert_eq!(decoder, crate::stats::DecodeSource::Libavif);
            assert_eq!(orientation, crate::image_decode::Orientation::Applied);
            assert_eq!((image.width(), image.height()), (64, 64));
            let thumb = resize_to_display_color_image(&image, 64, Some((64, 64)));
            assert_eq!(thumb.resolution(), [64, 64]);
            if name == "quadrant_irot90cw" {
                crate::avif_decoder::tests::assert_quadrants(&image, [2, 0, 3, 1]);
            } else {
                assert_eq!(thumb.pixels()[16 * 64 + 16].a(), 0);
                assert_eq!(thumb.pixels()[16 * 64 + 48].a(), 255);
            }
        }
    }
}
