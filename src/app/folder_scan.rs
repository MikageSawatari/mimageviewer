use std::path::PathBuf;

use crate::grid_item::GridItem;

/// Filename conventions are meaningful in ordinary folders only. Compiled book
/// pages keep their identity even when their names resemble video companions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderFilenamePolicy {
    compiled: bool,
}

impl FolderFilenamePolicy {
    pub(crate) fn for_path(path: &std::path::Path, settings: &crate::settings::Settings) -> Self {
        Self::with_root(path, &settings.books_root_path())
    }

    pub(crate) fn with_root(path: &std::path::Path, root: &std::path::Path) -> Self {
        Self {
            compiled: crate::books::is_direct_book_folder(root, path),
        }
    }

    pub(crate) fn skip_image_if_video_exists(&self, settings: &crate::settings::Settings) -> bool {
        !self.compiled && settings.skip_image_if_video_exists
    }

    pub(crate) fn video_sidecar_images(&self, settings: &crate::settings::Settings) -> bool {
        self.skip_image_if_video_exists(settings) && settings.video_thumb_use_sidecar_image
    }

    pub(crate) fn is_compiled(&self) -> bool {
        self.compiled
    }

    pub(crate) fn allow_upscale_derivatives(&self) -> bool {
        !self.compiled
    }
}

/// Memory-only snapshot shared by pane scans and startup resolution workers.
/// Susie recognition remains live while scanning, so startup adoption must also
/// compare its revision before/after scanning and against this snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderScanPolicy {
    books_root: Option<PathBuf>,
    include_convertible_archives: bool,
    include_epub: bool,
    show_hidden_files: bool,
    file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    duration_wanted: bool,
    page_count_fingerprint: Option<i64>,
    duration_cache_dir: PathBuf,
    pub(crate) susie_pool_revision: u64,
}

impl FolderScanPolicy {
    /// The policy and live Susie pool must describe one coherent scan. Both startup
    /// and pane completion use this proof before taking their request owner.
    pub(crate) fn scan_checked(
        &self,
        path: &std::path::Path,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> (std::io::Result<ScannedDir>, bool) {
        let before = crate::susie_loader::pool_revision();
        let scan = self.scan(path, cancel);
        let after = crate::susie_loader::pool_revision();
        (scan, before != after || before != self.susie_pool_revision)
    }

    pub(crate) fn result_is_current(&self, mixed: bool, current: &Self) -> bool {
        !mixed && self == current
    }

    pub(crate) fn capture(
        settings: &crate::settings::Settings,
        duration_wanted: bool,
        page_count_fingerprint: Option<i64>,
        duration_cache_dir: PathBuf,
    ) -> Self {
        Self {
            books_root: settings.book_root.clone(),
            include_convertible_archives: !settings.archive_file_handling_ignores_convertible(),
            include_epub: !settings.epub_file_handling_ignores_epub(),
            show_hidden_files: settings.show_hidden_files,
            file_type_visibility: settings.file_type_visibility.clone(),
            duration_wanted,
            page_count_fingerprint,
            duration_cache_dir,
            susie_pool_revision: crate::susie_loader::pool_revision(),
        }
    }

    /// Worker-only: directory metadata and optional read-only listing metadata catalog.
    pub(crate) fn scan(
        &self,
        path: &std::path::Path,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> std::io::Result<ScannedDir> {
        if cancel.is_some_and(|cancel| cancel.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "folder scan cancelled",
            ));
        }
        let mut scan = scan_directory_with_filename_policy_cancel(
            path,
            self.include_convertible_archives,
            self.include_epub,
            self.show_hidden_files,
            &self.file_type_visibility,
            FolderFilenamePolicy::with_root(
                path,
                &self
                    .books_root
                    .clone()
                    .unwrap_or_else(crate::books::default_books_root),
            ),
            cancel,
        )?;
        collect_folder_listing_metadata_facts(
            path,
            &mut scan,
            &self.duration_cache_dir,
            self.duration_wanted,
            self.page_count_fingerprint,
        );
        Ok(scan)
    }
}

#[cfg(test)]
mod folder_scan_policy_tests {
    use super::*;

    #[test]
    fn section1853_policy_snapshot_tracks_all_scan_inputs() {
        let mut settings = crate::settings::Settings::default();
        let policy = FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache-a"));
        assert_eq!(
            policy,
            FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache-a"))
        );
        let with_pages =
            FolderScanPolicy::capture(&settings, false, Some(883), PathBuf::from("cache-a"));
        assert_ne!(policy, with_pages);
        assert_ne!(
            with_pages,
            FolderScanPolicy::capture(&settings, false, Some(884), PathBuf::from("cache-a"))
        );
        settings.show_hidden_files = !settings.show_hidden_files;
        assert_ne!(
            policy,
            FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache-a"))
        );
        // The snapshot owns its visibility set rather than sharing later edits.
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("jpg".into());
        assert!(
            !policy
                .file_type_visibility
                .excluded_extensions
                .contains("jpg")
        );
        let captured = FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache-a"));
        settings.show_hidden_files = !settings.show_hidden_files;
        settings.file_type_visibility.excluded_extensions.clear();
        assert_ne!(captured, policy);
        assert_ne!(
            policy,
            FolderScanPolicy::capture(&settings, true, None, PathBuf::from("cache-a"))
        );
        assert_ne!(
            policy,
            FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache-b"))
        );
        settings.archive_file_handling = crate::settings::ArchiveFileHandling::Ignore;
        assert_ne!(
            policy,
            FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache-a"))
        );
        settings.archive_file_handling = crate::settings::ArchiveFileHandling::Ask;
        settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
        assert_ne!(
            policy,
            FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache-a"))
        );
        let mut changed = policy.clone();
        changed.susie_pool_revision = changed.susie_pool_revision.wrapping_add(1);
        assert_ne!(changed, policy);
    }

    #[test]
    fn section1853_policy_scan_collects_page_count_facts_with_captured_fingerprint() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        let images = root.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("one.jpg"), b"fixture").unwrap();
        let settings = crate::settings::Settings::default();
        let cache = temp.path().join("cache");
        let policy = FolderScanPolicy::capture(&settings, false, None, cache.clone());
        let scan = policy.scan(&root, None).unwrap();
        let item = GridItem::Folder(images);
        let stamp = scan
            .folders
            .iter()
            .find(|entry| entry.item == item)
            .unwrap()
            .display_meta
            .unwrap();
        assert!(scan.page_count_facts.is_none());
        let writer = crate::catalog::CatalogDb::open(&cache, &root).unwrap();
        writer
            .set_container_page_meta(
                "images",
                crate::catalog::ContainerPageKind::Folder,
                stamp.0,
                stamp.1,
                883,
                Some(1),
            )
            .unwrap();
        drop(writer);
        // The worker uses the captured request identity, including stale values.
        // Materialization rejects a row whose fingerprint does not match it.
        for fingerprint in [883, 884] {
            let policy =
                FolderScanPolicy::capture(&settings, false, Some(fingerprint), cache.clone());
            let scan = policy.scan(&root, None).unwrap();
            assert!(scan.duration_facts.is_none());
            let facts = scan.page_count_facts.unwrap();
            assert_eq!(facts.fingerprint(), fingerprint);
            assert_eq!(
                facts.page_count_for(&item, stamp),
                (fingerprint == 883).then_some(crate::settings::ListingPageCount::Known(1))
            );
        }
        assert!(policy.scan(&root, None).unwrap().page_count_facts.is_none());
    }

    #[test]
    fn compiled_scan_projects_visibility_before_image_book_eligibility() {
        let shelf = tempfile::tempdir().unwrap();
        let book = shelf.path().join("Book");
        std::fs::create_dir(&book).unwrap();
        std::fs::write(book.join("page.png"), b"image").unwrap();
        std::fs::write(book.join("clip.mp4"), b"video").unwrap();
        let mut settings = crate::settings::Settings {
            book_root: Some(shelf.path().to_path_buf()),
            ..Default::default()
        };
        for images_visible in [true, false] {
            settings.file_type_visibility.excluded_extensions.clear();
            if !images_visible {
                settings
                    .file_type_visibility
                    .excluded_extensions
                    .insert("png".into());
            }
            let scan = scan_directory_with_filename_policy_cancel(
                &book,
                true,
                true,
                false,
                &settings.file_type_visibility,
                FolderFilenamePolicy::for_path(&book, &settings),
                None,
            )
            .unwrap();
            assert_eq!(scan.all_media.len(), if images_visible { 2 } else { 1 });
            assert_eq!(
                crate::books::folder_is_image_book(
                    true,
                    !scan.folders.is_empty(),
                    scan.all_media.iter().map(|entry| match entry.kind {
                        ScanMediaKind::Image =>
                            crate::file_type_visibility::FileTypeCategory::Image,
                        ScanMediaKind::Video =>
                            crate::file_type_visibility::FileTypeCategory::Video,
                        ScanMediaKind::Audio =>
                            crate::file_type_visibility::FileTypeCategory::Audio,
                    })
                ),
                images_visible
            );
        }
    }

    #[test]
    fn section1853_policy_scan_preserves_visibility_and_cancellation() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("keep.jpg"), b"fixture").unwrap();
        std::fs::write(temp.path().join("omit.png"), b"fixture").unwrap();
        std::fs::write(temp.path().join("omit.7z"), b"fixture").unwrap();
        std::fs::write(temp.path().join("omit.epub"), b"fixture").unwrap();
        std::fs::create_dir(temp.path().join("directory.zip")).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.archive_file_handling = crate::settings::ArchiveFileHandling::Ignore;
        settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let cache = temp.path().join("no-catalog-created");
        let policy = FolderScanPolicy::capture(&settings, false, None, cache.clone());
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let scan = policy.scan(temp.path(), Some(&cancel)).unwrap();
        assert_eq!(scan.all_media.len(), 1);
        assert_eq!(scan.all_media[0].path, temp.path().join("keep.jpg"));
        assert_eq!(scan.omitted.counts.file_type, 1);
        assert_eq!(scan.omitted.counts.ignored_archive, 1);
        assert_eq!(scan.omitted.counts.ignored_epub, 1);
        assert!(scan.folders.iter().any(|entry| {
            matches!(&entry.item, GridItem::Folder(path) if path == &temp.path().join("directory.zip"))
        }));
        assert!(!cache.exists());
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        // A pre-cancelled request must return Interrupted before touching even
        // a missing path, which would otherwise produce NotFound.
        assert_eq!(
            policy
                .scan(&temp.path().join("missing"), Some(&cancel))
                .err()
                .unwrap()
                .kind(),
            std::io::ErrorKind::Interrupted
        );
    }
}

/// `all_media` の各要素がどの `GridItem` になるかのスキャン時分類。
/// Image → `GridItem::Image`、Video → `GridItem::Video`、Audio → `GridItem::Audio`。
/// 動画のアップスケール派生ペア除去 (`filter_upscaled_video_pairs_fast`) は Video のみ対象。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanMediaKind {
    Image,
    Video,
    Audio,
}

#[derive(Clone)]
pub(crate) struct ScannedFolderEntry {
    pub(crate) item: GridItem,
    pub(crate) display_meta: Option<(i64, i64)>,
    pub(crate) sort_meta: crate::settings::ListingSortMetadata,
}

#[derive(Clone, Debug)]
pub(crate) struct ScannedMediaEntry {
    pub(crate) path: PathBuf,
    pub(crate) kind: ScanMediaKind,
    pub(crate) mtime: i64,
    pub(crate) file_size: i64,
    pub(crate) sort_meta: crate::settings::ListingSortMetadata,
}

/// 通常フォルダ一覧を作るときに、物理フォルダ内には存在するが一覧へ出さなかった項目数。
///
/// `hidden` / `ignored_archive` / `ignored_epub` / `unsupported` / `system` は既存の `read_dir` ループ内で
/// 分類し、`same_name` は同名設定の filter が実際に除いた差分を加算する。件数表示のための
/// 追加走査や metadata I/O は行わない。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OmittedFolderEntryCounts {
    pub(crate) same_name: usize,
    /// Recognized entries excluded by the global file-type policy.
    pub(crate) file_type: usize,
    pub(crate) hidden: usize,
    /// 環境設定の書庫処理が「無視する」のため一覧へ出さなかった変換対象書庫。
    pub(crate) ignored_archive: usize,
    /// EPUB の処理が「無視する」のため一覧へ出さなかった本。
    pub(crate) ignored_epub: usize,
    pub(crate) unsupported: usize,
    /// OS / エクスプローラーが勝手に作る付随ファイル。利用者の持ち物ではないので主数字から外す。
    pub(crate) system: usize,
}

impl OmittedFolderEntryCounts {
    /// チップに出す主数字。**利用者のファイルは種類を問わず全部数える。**
    ///
    /// 当初は「対象外拡張子」を除いていたが、除外の動機だった Thumbs.db / desktop.ini は
    /// hidden 属性を持つので `hidden` 側へ入り、除外しても静かにならない。一方で `.txt` や
    /// 未対応形式という「消えたら困るかもしれない実ファイル」の signal を落としていた。
    /// ノイズ源を名前で `system` に分離し、それ以外は全部数えるほうが目的に合う。
    pub(crate) fn primary_count(self) -> usize {
        self.same_name
            .saturating_add(self.file_type)
            .saturating_add(self.hidden)
            .saturating_add(self.ignored_archive)
            .saturating_add(self.ignored_epub)
            .saturating_add(self.unsupported)
    }
}

/// Display order is also the reason grouping order; system entries always come last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum OmittedReason {
    PreferBook,
    PreferFolder,
    ZipExists,
    PdfExists,
    MediaSidecar,
    ImagePriority,
    Hidden,
    IgnoredArchive,
    IgnoredEpub,
    FileType,
    Unsupported,
    System,
}

impl OmittedReason {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::PreferBook => "同名の本を優先",
            Self::PreferFolder => "同名のフォルダを優先",
            Self::ZipExists => "同名の ZIP / CBZ を優先",
            Self::PdfExists => "同名の PDF を優先",
            Self::MediaSidecar => "同名の動画・音声を優先",
            Self::ImagePriority => "同名画像の拡張子優先順",
            Self::Hidden => "隠し項目",
            Self::IgnoredArchive => "RAR / 7z / LZH（設定で無視）",
            Self::IgnoredEpub => "EPUB（設定で無視）",
            Self::FileType => "ファイル種類",
            Self::Unsupported => "対象外",
            Self::System => "システム（件数に含めない）",
        }
    }

    fn is_same_name(self) -> bool {
        matches!(
            self,
            Self::PreferBook
                | Self::PreferFolder
                | Self::ZipExists
                | Self::PdfExists
                | Self::MediaSidecar
                | Self::ImagePriority
        )
    }

    fn count_mut(self, counts: &mut OmittedFolderEntryCounts) -> &mut usize {
        match self {
            Self::Hidden => &mut counts.hidden,
            Self::IgnoredArchive => &mut counts.ignored_archive,
            Self::IgnoredEpub => &mut counts.ignored_epub,
            Self::FileType => &mut counts.file_type,
            Self::Unsupported => &mut counts.unsupported,
            Self::System => &mut counts.system,
            Self::PreferBook
            | Self::PreferFolder
            | Self::ZipExists
            | Self::PdfExists
            | Self::MediaSidecar
            | Self::ImagePriority => &mut counts.same_name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OmittedEntry {
    pub(crate) name: String,
    pub(crate) reason: OmittedReason,
}

impl OmittedEntry {
    fn from_path(reason: OmittedReason, path: &std::path::Path) -> Self {
        Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            reason,
        }
    }
}

/// One recording boundary owns both the count view and the file-name list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OmittedFolderEntries {
    pub(crate) counts: OmittedFolderEntryCounts,
    pub(crate) entries: Vec<OmittedEntry>,
    pub(crate) sorted: bool,
}

impl OmittedFolderEntries {
    pub(crate) fn record(&mut self, reason: OmittedReason, name: String) {
        let count = reason.count_mut(&mut self.counts);
        *count = count.saturating_add(1);
        self.entries.push(OmittedEntry { name, reason });
        self.sorted = false;
    }

    fn record_path(&mut self, reason: OmittedReason, path: &std::path::Path) {
        let entry = OmittedEntry::from_path(reason, path);
        self.record(entry.reason, entry.name);
    }

    pub(super) fn record_removed(&mut self, entries: Vec<OmittedEntry>) {
        for entry in entries {
            self.record(entry.reason, entry.name);
        }
    }

    pub(super) fn reset_same_name(&mut self) {
        // Materialization historically replaces (rather than adds to) this total.
        self.entries.retain(|entry| !entry.reason.is_same_name());
        self.counts.same_name = 0;
        self.sorted = false;
    }

    pub(crate) fn sort_for_display(&mut self) -> bool {
        if self.sorted {
            return false;
        }
        // Pay for temporary keys only when this owner's list is actually shown.
        self.entries.sort_by_cached_key(|entry| {
            (
                entry.reason,
                crate::filename_sort::FileNameSortKey::new(&entry.name),
            )
        });
        self.sorted = true;
        true
    }

    #[cfg(test)]
    pub(crate) fn assert_consistent(&self) {
        let mut counts = OmittedFolderEntryCounts::default();
        for entry in &self.entries {
            *entry.reason.count_mut(&mut counts) += 1;
        }
        assert_eq!(self.counts, counts);
    }
}

#[cfg(test)]
mod omitted_entries_tests {
    use super::*;

    #[test]
    fn omitted_materialization_preserves_encounter_order_without_display_sort() {
        let temp = tempfile::tempdir().unwrap();
        let mut scan = signature_tests::fixture(temp.path());
        for (reason, name) in [
            (OmittedReason::System, "Thumbs.db"),
            (OmittedReason::Unsupported, "z.txt"),
            (OmittedReason::Unsupported, "a.txt"),
        ] {
            scan.omitted.record(reason, name.into());
        }
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &crate::settings::Settings::default(),
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert!(!listing.omitted.sorted);
        assert_eq!(
            listing
                .omitted
                .entries
                .iter()
                .take(3)
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["Thumbs.db", "z.txt", "a.txt"]
        );
        listing.omitted.assert_consistent();
    }

    fn files(names: &[&str]) -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        for name in names {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        temp
    }

    #[test]
    fn omitted_scan_records_ignored_books_and_archives_without_rejudging() {
        let temp = files(&["Book.EPUB", "book.rar", "other.7z", "third.lzh", "page.jpg"]);
        let scan =
            scan_directory_with_convertible_archives(temp.path(), false, false, true).unwrap();
        scan.omitted.assert_consistent();
        let mut actual = scan
            .omitted
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.reason))
            .collect::<Vec<_>>();
        actual.sort_by_key(|entry| entry.0);
        assert_eq!(
            actual,
            [
                ("Book.EPUB", OmittedReason::IgnoredEpub),
                ("book.rar", OmittedReason::IgnoredArchive),
                ("other.7z", OmittedReason::IgnoredArchive),
                ("third.lzh", OmittedReason::IgnoredArchive),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn omitted_hidden_judgment_preserves_case_and_system_classification() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = files(&[]);
        for name in ["Hidden.RAR", "Thumbs.db", "._Photo.jpg"] {
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .attributes(0x2)
                .open(temp.path().join(name))
                .unwrap();
        }
        let scan =
            scan_directory_with_convertible_archives(temp.path(), false, false, false).unwrap();
        scan.omitted.assert_consistent();
        let mut actual = scan
            .omitted
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.reason))
            .collect::<Vec<_>>();
        actual.sort_by_key(|entry| entry.0);
        assert_eq!(
            actual,
            [
                ("._Photo.jpg", OmittedReason::System),
                ("Hidden.RAR", OmittedReason::Hidden),
                ("Thumbs.db", OmittedReason::System),
            ]
        );
    }

    #[test]
    fn omitted_materialization_records_each_same_name_rule_and_replaces_prior_total() {
        use crate::same_name_folder_book::SameNameFolderBookPolicy;
        for policy in [
            SameNameFolderBookPolicy::PreferBook,
            SameNameFolderBookPolicy::PreferFolder,
            SameNameFolderBookPolicy::ShowBoth,
        ] {
            let temp = files(&[
                "FolderBook.zip",
                "FolderBook.pdf",
                "FolderBook.epub",
                "FolderBook.rar",
                "ZipBook.zip",
                "ZipBook.rar",
                "ZipBook.7z",
                "ZipBook.lzh",
                "Pages.pdf",
                "Pages.epub",
                "Movie.mp4",
                "Movie.jpg",
                "Song.mp3",
                "Song.png",
                "Picture.jpg",
                "Picture.png",
            ]);
            std::fs::create_dir(temp.path().join("FolderBook")).unwrap();
            std::fs::create_dir(
                temp.path()
                    .join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME),
            )
            .unwrap();
            let settings = crate::settings::Settings {
                same_name_folder_book: policy,
                skip_archive_if_zip_exists: true,
                skip_epub_if_pdf_exists: true,
                skip_image_if_video_exists: true,
                skip_duplicate_images: true,
                image_ext_priority: vec!["png".into(), "jpg".into()],
                ..Default::default()
            };
            let mut scan =
                scan_directory_with_convertible_archives(temp.path(), true, true, true).unwrap();
            // The final materializer historically assigns same_name, rather than adding.
            scan.omitted
                .record(OmittedReason::ImagePriority, "old.jpg".into());
            let listing = materialize_local_folder_listing(
                temp.path(),
                scan,
                &settings,
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            );
            listing.omitted.assert_consistent();
            assert!(!listing.omitted.sorted);
            let mut expected = vec![
                ("ZipBook.rar", OmittedReason::ZipExists),
                ("ZipBook.7z", OmittedReason::ZipExists),
                ("ZipBook.lzh", OmittedReason::ZipExists),
                ("Pages.epub", OmittedReason::PdfExists),
                ("Movie.jpg", OmittedReason::MediaSidecar),
                ("Song.png", OmittedReason::MediaSidecar),
                ("Picture.jpg", OmittedReason::ImagePriority),
            ];
            match policy {
                SameNameFolderBookPolicy::PreferBook => {
                    expected.push(("FolderBook", OmittedReason::PreferBook))
                }
                SameNameFolderBookPolicy::PreferFolder => {
                    expected.extend(
                        [
                            "FolderBook.zip",
                            "FolderBook.pdf",
                            "FolderBook.epub",
                            "FolderBook.rar",
                        ]
                        .map(|name| (name, OmittedReason::PreferFolder)),
                    );
                }
                SameNameFolderBookPolicy::ShowBoth => {}
            }
            if policy != SameNameFolderBookPolicy::PreferFolder {
                expected.push(("FolderBook.epub", OmittedReason::PdfExists));
                expected.push(("FolderBook.rar", OmittedReason::ZipExists));
            }
            expected.sort_by_key(|entry| {
                (entry.1, crate::filename_sort::FileNameSortKey::new(entry.0))
            });
            let mut actual = listing
                .omitted
                .entries
                .iter()
                .map(|entry| (entry.name.as_str(), entry.reason))
                .collect::<Vec<_>>();
            actual.sort_by_key(|entry| {
                (entry.1, crate::filename_sort::FileNameSortKey::new(entry.0))
            });
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn omitted_file_type_projection_records_inside_retain_and_is_idempotent() {
        let temp = files(&["Page.jpg", "Book.zip", "notes.txt"]);
        let mut scan =
            scan_directory_with_convertible_archives(temp.path(), true, true, true).unwrap();
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy
            .excluded_extensions
            .extend(["jpg".into(), "zip".into()]);
        project_scanned_directory(&mut scan, &policy);
        project_scanned_directory(&mut scan, &policy);
        scan.omitted.assert_consistent();
        let mut actual = scan
            .omitted
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.reason))
            .collect::<Vec<_>>();
        actual.sort_by_key(|entry| entry.0);
        assert_eq!(
            actual,
            [
                ("Book.zip", OmittedReason::FileType),
                ("Page.jpg", OmittedReason::FileType),
                ("notes.txt", OmittedReason::Unsupported)
            ]
        );
    }

    #[test]
    fn omitted_internal_entries_work_dirs_upscale_pairs_and_compiled_clears_stay_unlisted() {
        let temp = files(&["movie.mp4", "movie.jpg", "movie.miv.mkv", "movie.miv.json"]);
        for name in [
            crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME,
            "movie.miv.work",
        ] {
            std::fs::create_dir(temp.path().join(name)).unwrap();
        }
        let settings = crate::settings::Settings::default();
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan_directory_with_settings(temp.path(), &settings).unwrap(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        listing.omitted.assert_consistent();
        assert_eq!(
            listing.omitted.entries,
            [OmittedEntry {
                name: "movie.miv.json".into(),
                reason: OmittedReason::Unsupported
            }]
        );
        assert_eq!(
            listing.items,
            [GridItem::Video(temp.path().join("movie.miv.mkv"))]
        );

        let shelf = tempfile::tempdir().unwrap();
        let book = shelf.path().join("Book");
        std::fs::create_dir(&book).unwrap();
        std::fs::create_dir(book.join("child")).unwrap();
        for name in ["page.png", "document.pdf", "video.mp4"] {
            std::fs::write(book.join(name), b"fixture").unwrap();
        }
        let settings = crate::settings::Settings {
            book_root: Some(shelf.path().to_path_buf()),
            ..Default::default()
        };
        let listing = materialize_local_folder_listing(
            &book,
            scan_directory_with_settings(&book, &settings).unwrap(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        listing.omitted.assert_consistent();
        assert!(listing.omitted.entries.is_empty());
        assert_eq!(
            listing.items,
            [
                GridItem::Image(book.join("page.png")),
                GridItem::Video(book.join("video.mp4"))
            ]
        );
    }
}

/// OS / エクスプローラーが自動生成する付随ファイルか。
///
/// これらはフォルダを開いただけで現れ、利用者が意識して置いたものではない。主数字に混ぜると
/// チップが常時点灯して意味を失うので、内訳だけに出す。
pub(crate) fn is_system_metadata_name(name: &str) -> bool {
    const SYSTEM_FILES: &[&str] = &["thumbs.db", "ehthumbs.db", "desktop.ini", ".ds_store"];
    // AppleDouble (`._*`) は macOS / iPhone からのコピーで大量に付いてくる同種のもの。
    name.starts_with("._") || SYSTEM_FILES.contains(&name.to_lowercase().as_str())
}

/// ディレクトリ走査結果 (read_dir + 各エントリ metadata 取得の成果物)。
///
/// Ctrl+↑↓ 移動時は DFS スレッドで事前に走査しておき、UI スレッドの
/// `load_folder` で `read_dir` を走らせずに items を組み立てるために使う。
/// フル機能ウィンドウの直接ロードでは `scan_directory` を UI スレッドで呼ぶ経路も残る。
/// 複数ウィンドウの grid Folder 候補は worker で生成し、画像本と確定した結果だけを
/// detached context へ移譲する。
pub(crate) struct ScannedDir {
    /// Full normalized direct-child inventory, captured before any projection.
    pub(crate) folder_order_inventory: std::collections::HashSet<String>,
    /// Worker transport only; materialization receives an explicit input argument.
    pub(crate) folder_order_input: crate::folder_order::FolderOrderListingInput,
    /// Worker-only, read-only catalog snapshot. Synchronous UI scans leave this absent.
    pub(crate) duration_facts: Option<FolderDurationFacts>,
    pub(crate) page_count_facts: Option<FolderPageCountFacts>,
    pub(crate) precise_stamps: std::collections::HashMap<u64, Option<(std::time::SystemTime, u64)>>,
    pub(crate) reconcile: Option<FolderScanReconcile>,
    pub(crate) complete_embedded_art_inventory: Option<std::collections::HashSet<String>>,
    /// Folder / ZipFile / PdfFile / ConvertibleArchive と、表示用metadata・一覧sort用metadata。
    /// load_folder 内で3本を同じ順序へ並べ替える。
    pub folders: Vec<ScannedFolderEntry>,
    /// 物理mediaのpath / kind / 表示用mtime・size / 一覧sort用metadata。
    /// load_folder 内で sort_order 設定に基づいてソートされる。
    pub all_media: Vec<ScannedMediaEntry>,
    /// 走査時点で一覧へ出さなかった項目。`same_name` は後段の同名 filter 適用時に入る。
    pub omitted: OmittedFolderEntries,
    /// Source-eligible auxiliary candidates retain their original order independently
    /// of the display projection. Image visibility never changes candidate selection.
    pub(crate) auxiliary_media: AuxiliaryMediaCandidates,
}

/// UI memory copied before dispatching a worker materialization. Keys use the existing
/// normalized physical path plus the exact source stamp; unknown sizes never match.
pub(crate) type FolderDurationSnapshot =
    std::collections::HashMap<(String, i64, i64), crate::settings::ListingDuration>;

pub(crate) type FolderPageCountSnapshot =
    std::collections::HashMap<(String, i64, i64), crate::settings::ListingPageCount>;

#[derive(Clone, Debug, Default)]
pub(crate) struct FolderListingMetadataSnapshot {
    pub(crate) duration: FolderDurationSnapshot,
    pub(crate) page_count: FolderPageCountSnapshot,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FolderPageCountFacts {
    fingerprint: i64,
    containers: std::collections::HashMap<(String, i64), crate::catalog::ContainerPageCountFact>,
    pdfs: std::collections::HashMap<String, crate::catalog::PdfPageCountFact>,
}

/// Only physical book rows can supply lazy page counts. EPUB is memory-only.
pub(crate) fn listing_page_count_path(item: &GridItem) -> Option<&std::path::Path> {
    match item {
        GridItem::Folder(path) | GridItem::ZipFile(path) | GridItem::PdfFile(path) => Some(path),
        GridItem::ConvertibleArchive {
            path,
            format: crate::archive_converter::ArchiveFormat::Rar,
        } => Some(path),
        _ => None,
    }
}

impl FolderPageCountFacts {
    pub(crate) fn fingerprint(&self) -> i64 {
        self.fingerprint
    }

    pub(crate) fn page_count_for(
        &self,
        item: &GridItem,
        stamp: (i64, i64),
    ) -> Option<crate::settings::ListingPageCount> {
        use crate::catalog::ContainerPageKind;
        use crate::settings::ListingPageCount;
        let path = listing_page_count_path(item)?;
        let name = path.file_name()?.to_str()?;
        let count = match item {
            GridItem::PdfFile(_) => {
                if path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
                {
                    return None;
                }
                let row = self.pdfs.get(name)?;
                if row.password_required || (row.mtime, row.file_size) != stamp {
                    return None;
                }
                Some(row.page_count)
            }
            _ => {
                let kind = match item {
                    GridItem::Folder(_) => ContainerPageKind::Folder,
                    GridItem::ZipFile(_) => ContainerPageKind::Zip,
                    GridItem::ConvertibleArchive { .. } => ContainerPageKind::Archive,
                    _ => return None,
                };
                let row = self.containers.get(&(name.to_owned(), kind as i64))?;
                if (row.mtime, row.file_size) != stamp || row.fingerprint != self.fingerprint {
                    return None;
                }
                row.page_count
            }
        };
        Some(match count {
            Some(count) if count > 0 => ListingPageCount::Known(count),
            _ => ListingPageCount::Unavailable,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FolderDurationFacts {
    rows: std::collections::HashMap<String, crate::catalog::VideoDurationFact>,
}

impl FolderDurationFacts {
    pub(crate) fn duration_for(
        &self,
        path: &std::path::Path,
        stamp: crate::settings::ListingSortMetadata,
    ) -> Option<crate::settings::ListingDuration> {
        let size = stamp.file_size?;
        let row = self.rows.get(path.file_name()?.to_str()?)?;
        if row.mtime != stamp.mtime || row.file_size != size {
            return None;
        }
        Some(if row.readable {
            crate::settings::ListingDuration::from_seconds(row.duration_secs)
        } else {
            crate::settings::ListingDuration::Unavailable
        })
    }
}

/// Only call from a scan worker. Ordinary scans incur no additional catalog I/O.
#[cfg(test)]
pub(crate) fn collect_folder_duration_facts(
    path: &std::path::Path,
    scan: &mut ScannedDir,
    cache_dir: &std::path::Path,
    wanted: bool,
) {
    collect_folder_listing_metadata_facts(path, scan, cache_dir, wanted, None);
}

/// Only scan workers call this; both lazy metrics share one read-only open.
pub(crate) fn collect_folder_listing_metadata_facts(
    path: &std::path::Path,
    scan: &mut ScannedDir,
    cache_dir: &std::path::Path,
    duration_wanted: bool,
    page_count_fingerprint: Option<i64>,
) {
    collect_folder_listing_metadata_facts_with_open(
        scan,
        duration_wanted,
        page_count_fingerprint,
        || crate::catalog::CatalogDb::open_existing_read_only(cache_dir, path),
    );
}

fn collect_folder_listing_metadata_facts_with_open(
    scan: &mut ScannedDir,
    duration_wanted: bool,
    page_count_fingerprint: Option<i64>,
    open_catalog: impl FnOnce() -> rusqlite::Result<Option<crate::catalog::CatalogDb>>,
) {
    scan.duration_facts = None;
    scan.page_count_facts = None;
    let duration_wanted = duration_wanted
        && scan
            .all_media
            .iter()
            .any(|entry| matches!(entry.kind, ScanMediaKind::Video | ScanMediaKind::Audio));
    let page_count_fingerprint = page_count_fingerprint.filter(|_| {
        scan.folders
            .iter()
            .any(|entry| listing_page_count_path(&entry.item).is_some())
    });
    if !duration_wanted && page_count_fingerprint.is_none() {
        return;
    }
    let started = std::time::Instant::now();
    let catalog = open_catalog();
    if duration_wanted {
        let result = match &catalog {
            Ok(Some(db)) => db
                .load_video_duration_facts()
                .map(Some)
                .map_err(|error| error.to_string()),
            Ok(None) => Ok(None),
            Err(error) => Err(error.to_string()),
        };
        let (rows, failed) = match result {
            Ok(rows) => (rows.unwrap_or_default(), false),
            Err(error) => {
                log::warn!("Folder duration catalog read failed: {error}");
                (Vec::new(), true)
            }
        };
        crate::perf::event(
            "folder_scan",
            "duration_facts",
            None,
            0,
            &[
                ("rows", serde_json::Value::from(rows.len())),
                (
                    "ms",
                    serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                ),
                ("failed", serde_json::Value::from(failed)),
            ],
        );
        scan.duration_facts = Some(FolderDurationFacts {
            rows: rows
                .into_iter()
                .map(|row| (row.filename.clone(), row))
                .collect(),
        });
    }
    if let Some(fingerprint) = page_count_fingerprint {
        let result = match &catalog {
            Ok(Some(db)) => db
                .load_listing_page_count_facts()
                .map(Some)
                .map_err(|error| error.to_string()),
            Ok(None) => Ok(None),
            Err(error) => Err(error.to_string()),
        };
        let ((containers, pdfs), failed) = match result {
            Ok(rows) => (rows.unwrap_or_default(), false),
            Err(error) => {
                log::warn!("Folder page-count catalog read failed: {error}");
                (Default::default(), true)
            }
        };
        crate::perf::event(
            "listing",
            "page_count_facts",
            None,
            0,
            &[
                (
                    "rows",
                    serde_json::Value::from(containers.len() + pdfs.len()),
                ),
                (
                    "ms",
                    serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                ),
                ("failed", serde_json::Value::from(failed)),
            ],
        );
        scan.page_count_facts = Some(FolderPageCountFacts {
            fingerprint,
            containers: containers
                .into_iter()
                .map(|row| ((row.filename.clone(), row.kind), row))
                .collect(),
            pdfs: pdfs
                .into_iter()
                .map(|row| (row.filename.clone(), row))
                .collect(),
        });
    }
}

#[cfg(test)]
mod duration_tests {
    use super::*;
    use crate::settings::{ListingDuration, ListingSortMetadata, SortOrder};
    use std::path::Path;

    fn fact(name: &str, duration: Option<f64>) -> crate::catalog::VideoDurationFact {
        crate::catalog::VideoDurationFact {
            filename: name.into(),
            mtime: 7,
            file_size: 10,
            readable: true,
            duration_secs: duration,
        }
    }

    fn scan() -> ScannedDir {
        ScannedDir {
            folder_order_inventory: Default::default(),
            folder_order_input: Default::default(),
            duration_facts: None,
            page_count_facts: None,
            precise_stamps: Default::default(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders: Vec::new(),
            all_media: [
                ("memory.mp4", ScanMediaKind::Video, Some(10)),
                ("catalog.mp3", ScanMediaKind::Audio, Some(10)),
                ("unavailable.mp4", ScanMediaKind::Video, Some(10)),
                ("stale.mp4", ScanMediaKind::Video, Some(11)),
                ("unknown.mp4", ScanMediaKind::Video, None),
                ("image.jpg", ScanMediaKind::Image, Some(10)),
            ]
            .into_iter()
            .map(|(name, kind, size)| ScannedMediaEntry {
                path: Path::new(r"C:\duration").join(name),
                kind,
                mtime: 7,
                file_size: size.unwrap_or(0),
                sort_meta: ListingSortMetadata::new(7, size),
            })
            .collect(),
            omitted: Default::default(),
            auxiliary_media: Default::default(),
        }
    }

    #[test]
    fn duration_facts_match_exact_stamp_and_preserve_known_zero_size() {
        let mut row = fact("movie.mp4", Some(1.25));
        row.file_size = 0;
        let mut facts = FolderDurationFacts::default();
        facts.rows.insert(row.filename.clone(), row);
        let path = Path::new(r"C:\duration\movie.mp4");
        assert_eq!(
            facts.duration_for(path, ListingSortMetadata::new(7, Some(0))),
            Some(ListingDuration::Known(1250))
        );
        for stamp in [
            ListingSortMetadata::new(8, Some(0)),
            ListingSortMetadata::new(7, Some(1)),
            ListingSortMetadata::new(7, None),
        ] {
            assert_eq!(facts.duration_for(path, stamp), None);
        }
        for value in [None, Some(-1.0), Some(f64::INFINITY)] {
            facts.rows.get_mut("movie.mp4").unwrap().duration_secs = value;
            assert_eq!(
                facts.duration_for(path, ListingSortMetadata::new(7, Some(0))),
                Some(ListingDuration::Unavailable)
            );
        }
        let row = facts.rows.get_mut("movie.mp4").unwrap();
        row.readable = false;
        row.duration_secs = Some(2.0);
        assert_eq!(
            facts.duration_for(path, ListingSortMetadata::new(7, Some(0))),
            Some(ListingDuration::Unavailable)
        );
    }

    #[test]
    fn materialized_duration_priority_and_worker_snapshot_match() {
        let mut input = scan();
        input.duration_facts = Some(FolderDurationFacts {
            rows: [
                "memory.mp4",
                "catalog.mp3",
                "unavailable.mp4",
                "stale.mp4",
                "unknown.mp4",
                "image.jpg",
            ]
            .into_iter()
            .map(|name| (name.into(), fact(name, Some(1.0))))
            .collect(),
        });
        let settings = crate::settings::Settings::default();
        let memory: FolderDurationSnapshot = [
            (
                (
                    crate::adjustment_db::normalize_path(
                        &Path::new(r"C:\duration").join("memory.mp4"),
                    ),
                    7,
                    10,
                ),
                ListingDuration::Known(500),
            ),
            (
                (
                    crate::adjustment_db::normalize_path(
                        &Path::new(r"C:\duration").join("unavailable.mp4"),
                    ),
                    7,
                    10,
                ),
                ListingDuration::Unavailable,
            ),
            (
                (
                    crate::adjustment_db::normalize_path(
                        &Path::new(r"C:\duration").join("catalog.mp3"),
                    ),
                    7,
                    10,
                ),
                ListingDuration::Missing,
            ),
            (
                (
                    crate::adjustment_db::normalize_path(
                        &Path::new(r"C:\duration").join("stale.mp4"),
                    ),
                    7,
                    10,
                ),
                ListingDuration::Known(1),
            ),
        ]
        .into();
        let materialize = |input, memory: &FolderDurationSnapshot| {
            materialize_local_folder_listing_with_order_and_duration(
                Path::new(r"C:\duration"),
                input,
                &settings,
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                crate::rating_sort::ListingOrderRequest::Standard(SortOrder::DurationAsc),
                |_| panic!("duration order must not read ratings"),
                |path, stamp| {
                    assert_ne!(path.extension().and_then(|v| v.to_str()), Some("jpg"));
                    let size = stamp.file_size.expect("unknown size must not be looked up");
                    memory
                        .get(&(
                            crate::adjustment_db::normalize_path(path),
                            stamp.mtime,
                            size,
                        ))
                        .copied()
                },
            )
        };
        let worker_memory = std::sync::Arc::new(memory.clone());
        let from_ui = materialize(input.clone_for_projection(), &memory);
        let from_worker = materialize(input, worker_memory.as_ref());
        let names = |listing: &MaterializedFolderListing| {
            listing
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&from_ui), names(&from_worker));
        assert_eq!(
            names(&from_ui),
            [
                "memory.mp4",
                "catalog.mp3",
                "image.jpg",
                "stale.mp4",
                "unavailable.mp4",
                "unknown.mp4"
            ]
        );
        assert_eq!(from_ui.sort_metas, from_worker.sort_metas);
        let values = from_ui
            .items
            .iter()
            .zip(&from_ui.sort_metas)
            .map(|(item, meta)| (item.name().into_owned(), meta.duration))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(values["memory.mp4"], ListingDuration::Known(500));
        assert_eq!(values["catalog.mp3"], ListingDuration::Known(1000));
        assert_eq!(values["unavailable.mp4"], ListingDuration::Unavailable);
        for name in ["stale.mp4", "unknown.mp4", "image.jpg"] {
            assert_eq!(values[name], ListingDuration::Missing);
        }
    }

    #[test]
    fn materialized_duration_without_catalog_uses_memory_and_other_sorts_do_not_read_it() {
        let settings = crate::settings::Settings::default();
        let listing = materialize_local_folder_listing_with_order_and_duration(
            Path::new(r"C:\duration"),
            scan(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::DurationAsc),
            |_| panic!("duration order must not read ratings"),
            |path, _| {
                (path.file_name().unwrap() == "memory.mp4").then_some(ListingDuration::Known(1))
            },
        );
        assert_eq!(listing.items[0].name(), "memory.mp4");
        assert_eq!(listing.sort_metas[0].duration, ListingDuration::Known(1));
        materialize_local_folder_listing_with_order_and_duration(
            Path::new(r"C:\duration"),
            scan(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::FileName),
            |_| panic!("name order must not read ratings"),
            |_, _| panic!("name order must not read duration"),
        );
    }

    #[test]
    fn duration_catalog_collection_skips_unwanted_and_empty_media_without_creating_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("media");
        let cache = temp.path().join("cache");
        let mut input = scan();
        collect_folder_duration_facts(&folder, &mut input, &cache, false);
        assert!(input.duration_facts.is_none());
        assert!(!cache.exists());
        input.all_media.clear();
        collect_folder_duration_facts(&folder, &mut input, &cache, true);
        assert!(input.duration_facts.is_none());
        assert!(!cache.exists());
        let mut input = scan();
        collect_folder_duration_facts(&folder, &mut input, &cache, true);
        assert!(input.duration_facts.as_ref().unwrap().rows.is_empty());
        assert!(!cache.exists(), "a missing catalog must not be created");
    }
}

impl std::fmt::Debug for ScannedDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScannedDir")
            .field("folders", &self.folders.len())
            .field("media", &self.all_media.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default)]
pub(crate) struct AuxiliaryMediaCandidates {
    pub(super) entries: Vec<ScannedMediaEntry>,
}

impl AuxiliaryMediaCandidates {
    pub(crate) fn capture(
        media: &[ScannedMediaEntry],
        policy: &crate::file_type_visibility::FileTypeVisibility,
        entry_file_names_ci: &std::collections::HashSet<String>,
    ) -> Self {
        let mut entries = media
            .iter()
            .filter(|entry| {
                entry.kind == ScanMediaKind::Image || policy.allows_physical_file(&entry.path)
            })
            .cloned()
            .collect::<Vec<_>>();
        // Source exclusions can restore an original whose derivative is hidden.
        // Images remain metadata inputs to the same shipped eligibility rule.
        filter_upscaled_video_pairs_fast(&mut entries, entry_file_names_ci);
        let source_stems = entries
            .iter()
            .filter(|entry| matches!(entry.kind, ScanMediaKind::Video | ScanMediaKind::Audio))
            .map(|entry| super::stem_lower(&entry.path))
            .collect::<std::collections::HashSet<_>>();
        let image_stems = entries
            .iter()
            .filter(|entry| entry.kind == ScanMediaKind::Image)
            .map(|entry| super::stem_lower(&entry.path))
            .collect::<std::collections::HashSet<_>>();
        entries.retain(|entry| match entry.kind {
            ScanMediaKind::Image => source_stems.contains(&super::stem_lower(&entry.path)),
            ScanMediaKind::Video | ScanMediaKind::Audio => {
                image_stems.contains(&super::stem_lower(&entry.path))
            }
        });
        Self { entries }
    }

    pub(crate) fn sidecars(&self) -> Vec<(PathBuf, PathBuf)> {
        discover_scanned_video_sidecars(&self.entries)
    }
}

/// App::load_folder が走査結果から実際の一覧を組み立てた結果。
///
/// App::load_folder と remote IPC の通常フォルダ一覧 / 読書位置再計算が
/// この同じ pure helper を使う。表示対象・sort・重複除外を変える場合はここだけを変更し、
/// remote 側に別のオーケストレーションを増やさない。
pub(crate) struct MaterializedFolderListing {
    pub(crate) folder_order: crate::folder_order::FolderOrderState,
    pub(crate) row_record: std::sync::Arc<FolderRowRecord>,
    pub(crate) items: Vec<GridItem>,
    pub(crate) metas: Vec<Option<(i64, i64)>>,
    /// `items` とalignedな一覧sort metadata。表示/cache metadataとは別owner。
    pub(crate) sort_metas: Vec<crate::settings::ListingSortMetadata>,
    /// 走査時の除外に、ここで適用した同名 filter の件数を足した最終内訳。
    /// 走査側と filter 側の両方を見られるのはこの関数だけなので、集計者もここに置く。
    /// 呼び出し側で数え直すと本体一覧と remote 一覧で違う数が出る。
    pub(crate) omitted: OmittedFolderEntries,
    pub(crate) video_thumb_overrides: Vec<(PathBuf, PathBuf)>,
    pub(crate) folder_count: usize,
    pub(crate) media_count: usize,
    pub(crate) folder_sort: crate::settings::SortOrder,
    pub(crate) sort_ms: f64,
    pub(crate) duplicate_filter_ms: f64,
    pub(crate) rating_order: FolderRatingOrder,
}

pub(crate) enum FolderRatingOrder {
    Standard,
    Prepared {
        cache: std::collections::HashMap<usize, u8>,
        write_generation: u64,
        requested_count: usize,
        read_ms: f64,
    },
    Failed,
}

/// Cross-folder sidecar discovery result for aggregate views.
///
/// Keys are normalized full video paths. A basename/stem key is intentionally never emitted:
/// aggregate views may contain the same filename from unrelated physical parents.
#[derive(Default)]
pub(crate) struct AggregateVideoSidecars {
    pub(crate) by_video_path: std::collections::HashMap<String, PathBuf>,
    pub(crate) scanned_parents: usize,
    pub(crate) skipped_parents: usize,
    pub(crate) scan_errors: Vec<(PathBuf, String)>,
}

pub(crate) fn discover_aggregate_video_sidecars_while(
    settings: &crate::settings::Settings,
    videos: &[PathBuf],
    max_parent_scans: usize,
    mut keep_running: impl FnMut() -> bool,
) -> Option<AggregateVideoSidecars> {
    if !settings.skip_image_if_video_exists || !settings.video_thumb_use_sidecar_image {
        return Some(AggregateVideoSidecars::default());
    }
    let books_root = settings.books_root_path();
    let requested = videos
        .iter()
        .map(|path| crate::path_key::normalize_keep_drive(path))
        .collect::<std::collections::HashSet<_>>();
    if requested.is_empty() {
        return Some(AggregateVideoSidecars::default());
    }

    let mut parent_keys = std::collections::HashSet::new();
    let mut parents = Vec::new();
    let mut ordered = videos.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|path| {
        crate::folder_tree::SUPPORTED_AUDIO_EXTENSIONS
            .iter()
            .any(|ext| {
                path.extension()
                    .is_some_and(|value| value.eq_ignore_ascii_case(ext))
            })
    });
    for video in ordered {
        if !keep_running() {
            return None;
        }
        if let Some(parent) = video.parent() {
            if !FolderFilenamePolicy::with_root(parent, &books_root).video_sidecar_images(settings)
            {
                continue;
            }
            let key = crate::path_key::normalize_keep_drive(parent);
            if parent_keys.insert(key) {
                parents.push(parent.to_path_buf());
            }
        }
    }

    let mut result = AggregateVideoSidecars {
        scanned_parents: parents.len().min(max_parent_scans),
        skipped_parents: parents.len().saturating_sub(max_parent_scans),
        ..AggregateVideoSidecars::default()
    };
    for parent in parents.into_iter().take(max_parent_scans) {
        if !keep_running() {
            return None;
        }
        let scan = match scan_directory_with_filename_policy_cancel(
            &parent,
            !settings.archive_file_handling_ignores_convertible(),
            !settings.epub_file_handling_ignores_epub(),
            settings.show_hidden_files,
            &settings.file_type_visibility,
            FolderFilenamePolicy::with_root(&parent, &books_root),
            None,
        ) {
            Ok(scan) => scan,
            Err(error) => {
                result.scan_errors.push((parent, error.to_string()));
                continue;
            }
        };
        for (video, image) in scan.auxiliary_media.sidecars() {
            let key = crate::path_key::normalize_keep_drive(&video);
            if requested.contains(&key) {
                result.by_video_path.insert(key, image);
            }
        }
    }
    keep_running().then_some(result)
}

#[cfg(test)]
use super::book_materialization::materialize_local_folder_listing_with_order_and_duration;

pub(crate) use super::book_materialization::{
    materialize_local_folder_listing, materialize_local_folder_listing_with_order,
    materialize_local_folder_listing_with_order_and_metadata,
};

#[derive(Clone, Debug)]
pub(crate) struct ImageFolderPageCountOptions {
    pub(crate) books_root: Option<PathBuf>,
    pub(crate) file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    pub(crate) include_convertible_archives: bool,
    pub(crate) include_epub: bool,
    pub(crate) show_hidden_files: bool,
    pub(crate) skip_duplicate_images: bool,
    pub(crate) image_ext_priority: Vec<String>,
    pub(crate) fingerprint: i64,
    pub(crate) pool_revision: u64,
}

pub(crate) fn image_folder_page_count_options(
    settings: &crate::settings::Settings,
) -> ImageFolderPageCountOptions {
    let (fingerprint, pool_revision) = image_page_recognition_identity(settings);
    image_folder_page_count_options_with_identity(settings, fingerprint, pool_revision)
}

/// Construct worker options from the recognition identity already captured for its session.
pub(crate) fn image_folder_page_count_options_with_identity(
    settings: &crate::settings::Settings,
    fingerprint: i64,
    pool_revision: u64,
) -> ImageFolderPageCountOptions {
    // Page-count metadata is independent of auto-opening image-only folders.
    // Even when auto-open is disabled, image-only child folders should expose
    // the same background-loaded page count as ZIP and PDF containers.
    ImageFolderPageCountOptions {
        books_root: settings.book_root.clone(),
        file_type_visibility: settings.file_type_visibility.clone(),
        include_convertible_archives: !settings.archive_file_handling_ignores_convertible(),
        include_epub: !settings.epub_file_handling_ignores_epub(),
        show_hidden_files: settings.show_hidden_files,
        skip_duplicate_images: settings.skip_duplicate_images,
        image_ext_priority: settings.image_ext_priority.clone(),
        fingerprint,
        pool_revision,
    }
}

/// ZIP と画像フォルダのページ数 cache が共有する画像認識規則 fingerprint。
/// ネイティブ対応拡張子、Susie の有効/無効と対応拡張子集合も identity に含め、
/// 形式追加やプラグイン構成変更後に古いページ数を恒久再利用しない。
pub(crate) fn image_page_recognition_fingerprint(settings: &crate::settings::Settings) -> i64 {
    image_page_recognition_identity(settings).0
}

/// Capture recognition identity without cloning settings, extensions or a worker-pool Arc.
pub(crate) fn image_page_recognition_identity(settings: &crate::settings::Settings) -> (i64, u64) {
    let (extensions, revision) = crate::susie_loader::recognition_snapshot();
    (
        image_page_recognition_fingerprint_with_extensions(
            settings,
            crate::folder_tree::SUPPORTED_EXTENSIONS,
            &extensions,
        ),
        revision,
    )
}

#[cfg(test)]
fn image_page_recognition_fingerprint_with_native_extensions(
    settings: &crate::settings::Settings,
    native_extensions: &[&str],
) -> i64 {
    let (extensions, _) = crate::susie_loader::recognition_snapshot();
    image_page_recognition_fingerprint_with_extensions(settings, native_extensions, &extensions)
}

fn image_page_recognition_fingerprint_with_extensions(
    settings: &crate::settings::Settings,
    native_extensions: &[&str],
    sorted_susie_extensions: &[String],
) -> i64 {
    // 永続 cache 用の決定的 FNV-1a。拡張子以外の判定規則を変えたときは version bytes を上げる。
    let mut hash = 0xcbf29ce484222325u64;
    let mut mix = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    mix(b"image-folder-page-count-v3-compiled-video\0");
    // Raw configured root is sufficient to invalidate memory and catalog facts
    // when location recognition changes; do not resolve the default on the UI.
    match &settings.book_root {
        None => mix(&[0]),
        Some(root) => {
            mix(&[1]);
            mix(root.as_os_str().as_encoded_bytes());
            mix(&[0]);
        }
    }
    mix(&settings.file_type_visibility.fingerprint().to_le_bytes());
    mix(&[u8::from(settings.skip_image_if_video_exists)]);
    mix(&[settings.same_name_folder_book as u8]);
    mix(&[u8::from(settings.skip_archive_if_zip_exists)]);
    mix(&[u8::from(settings.skip_epub_if_pdf_exists)]);
    mix(&[u8::from(settings.show_hidden_files)]);
    mix(&[u8::from(settings.skip_duplicate_images)]);
    mix(&[u8::from(
        !settings.archive_file_handling_ignores_convertible(),
    )]);
    mix(&[u8::from(!settings.epub_file_handling_ignores_epub())]);
    mix(&[u8::from(settings.susie_enabled)]);
    // Use the scanner's native list, independently of the user's saved priority list.
    // New native formats must invalidate cached counts even if priorities already contain them.
    mix(b"native-image-extensions\0");
    for extension in native_extensions {
        mix(extension.as_bytes());
        mix(&[0]);
    }
    mix(b"native-video-extensions\0");
    for extension in crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS {
        mix(extension.as_bytes());
        mix(&[0]);
    }
    mix(b"image-extension-priority\0");
    for extension in &settings.image_ext_priority {
        mix(extension.as_bytes());
        mix(&[0]);
    }
    for extension in sorted_susie_extensions {
        mix(extension.as_bytes());
        mix(&[0]);
    }
    i64::from_ne_bytes(hash.to_ne_bytes())
}

/// 通常フォルダを実際の一覧走査と同じ規則で分類し、本扱いなら表示ページ数を返す。
/// `Ok(None)` は走査成功だが画像だけの本ではない、`Err` は走査自体の失敗。
#[cfg(test)]
pub(crate) fn image_folder_page_count(
    path: &std::path::Path,
    options: &ImageFolderPageCountOptions,
) -> std::io::Result<Option<u32>> {
    image_folder_page_count_with_cancel(path, options, None)
}

pub(crate) fn image_folder_page_count_with_cancel(
    path: &std::path::Path,
    options: &ImageFolderPageCountOptions,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<Option<u32>> {
    if cancel.is_some_and(|token| token.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "page count cancelled",
        ));
    }
    // ページ数取得では走査失敗を空フォルダとして cache できないため Result を維持する。
    // 取得済み ReadDir をそのまま共通分類へ渡し、同じディレクトリを二度開かない。
    let entries = std::fs::read_dir(path)?;
    let books_root = options
        .books_root
        .clone()
        .unwrap_or_else(crate::books::default_books_root);
    let filename_policy = FolderFilenamePolicy::with_root(path, &books_root);
    let compiled = filename_policy.compiled;
    let mut scan = scan_directory_entries(
        entries,
        filename_policy,
        options.include_convertible_archives,
        options.include_epub,
        options.show_hidden_files,
        &options.file_type_visibility,
        cancel,
    )?;
    project_scanned_directory(&mut scan, &options.file_type_visibility);
    if compiled {
        scan.all_media
            .retain(|entry| matches!(entry.kind, ScanMediaKind::Image | ScanMediaKind::Video));
    } else if !is_image_only_book_contents(!scan.folders.is_empty(), &scan.all_media) {
        return Ok(None);
    }
    if options.skip_duplicate_images {
        filter_image_ext_duplicates(&mut scan.all_media, &options.image_ext_priority);
    }
    u32::try_from(scan.all_media.len())
        .map(Some)
        .map_err(|_| std::io::Error::other("画像のみフォルダのページ数が上限を超えています"))
}

/// 1 ディレクトリ分の分類結果が「画像だけの本」かを判定する共通述語。
///
/// 通常一覧のページ数判定とサブフォルダ展開の集約判定が同じ境界を使うために分離する。
/// `has_container` は実サブフォルダ、ZIP/PDF、設定上有効な変換アーカイブのいずれかが
/// 1 件でもあれば true。テキスト等の非対応ファイルは従来どおり判定に影響しない。
pub(crate) fn is_image_only_book_contents(
    has_container: bool,
    all_media: &[ScannedMediaEntry],
) -> bool {
    crate::file_type_visibility::is_image_only_book_contents(
        has_container,
        all_media.iter().map(|entry| match entry.kind {
            ScanMediaKind::Image => crate::file_type_visibility::FileTypeCategory::Image,
            ScanMediaKind::Video => crate::file_type_visibility::FileTypeCategory::Video,
            ScanMediaKind::Audio => crate::file_type_visibility::FileTypeCategory::Audio,
        }),
    )
}

/// ディレクトリ走査: `read_dir` + 各エントリの `file_type()` / `metadata()` 呼び出し。
///
/// **Windows パフォーマンス上の注意**: `entry.file_type()` と `entry.metadata()` は
/// `FindFirstFile`/`FindNextFile` が返した WIN32_FIND_DATA をそのまま再利用するので
/// syscall は不要。対して `Path::is_dir()` は都度 `GetFileAttributes` を呼び出すため
/// 数百枚のフォルダで per-entry 1-5ms、合計 500-1000ms のブロック源になる
/// (AI 画像フォルダで計測実績あり)。必ず `entry.file_type()` 側を使うこと。
/// 方針は [docs/ui-responsiveness.md §1.1](../../docs/ui-responsiveness.md) にまとめてある。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn scan_directory(path: &std::path::Path) -> ScannedDir {
    scan_directory_with_convertible_archives(path, true, true, false).unwrap_or_else(|_| {
        ScannedDir {
            folder_order_inventory: Default::default(),
            folder_order_input: Default::default(),
            duration_facts: None,
            page_count_facts: None,
            precise_stamps: Default::default(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders: Vec::new(),
            all_media: Vec::new(),
            omitted: OmittedFolderEntries::default(),
            auxiliary_media: Default::default(),
        }
    })
}

#[cfg(test)]
thread_local! {
    static CALLER_SCAN_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn caller_scan_count_for_test() -> usize {
    CALLER_SCAN_COUNT.with(std::cell::Cell::get)
}

pub(crate) fn scan_directory_with_settings(
    path: &std::path::Path,
    settings: &crate::settings::Settings,
) -> std::io::Result<ScannedDir> {
    scan_directory_with_settings_cancel(path, settings, None)
}

/// The agent's read worker uses the same recognition policy as ordinary listings,
/// with request-owned cancellation rather than a UI context's scan token.
pub(crate) fn scan_directory_with_settings_cancel(
    path: &std::path::Path,
    settings: &crate::settings::Settings,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<ScannedDir> {
    if cancel.is_some_and(|cancel| cancel.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "folder scan cancelled",
        ));
    }
    scan_directory_with_filename_policy_cancel(
        path,
        !settings.archive_file_handling_ignores_convertible(),
        !settings.epub_file_handling_ignores_epub(),
        settings.show_hidden_files,
        &settings.file_type_visibility,
        FolderFilenamePolicy::for_path(path, settings),
        cancel,
    )
}

/// Project recognized candidates before duplicate winners and book recognition are computed.
/// Directories are structural passages and always survive the global policy.
pub(crate) fn project_scanned_directory(
    scan: &mut ScannedDir,
    policy: &crate::file_type_visibility::FileTypeVisibility,
) {
    scan.folders.retain(|entry| {
        let keep = policy.allows_grid_item(&entry.item);
        if !keep {
            scan.omitted
                .record(OmittedReason::FileType, entry.item.name().into_owned());
        }
        keep
    });
    scan.all_media.retain(|entry| {
        let keep = policy.allows_physical_file(&entry.path);
        if !keep {
            scan.omitted
                .record_path(OmittedReason::FileType, &entry.path);
        }
        keep
    });
}

pub(crate) fn discover_scanned_video_sidecars(
    media: &[ScannedMediaEntry],
) -> Vec<(PathBuf, PathBuf)> {
    scanned_media_sidecars(media, &scanned_sources_by_stem(media))
}

fn scanned_sources_by_stem(
    media: &[ScannedMediaEntry],
) -> std::collections::HashMap<String, Vec<PathBuf>> {
    let mut sources: std::collections::HashMap<String, Vec<PathBuf>> = Default::default();
    for entry in media {
        if matches!(entry.kind, ScanMediaKind::Video | ScanMediaKind::Audio) {
            sources
                .entry(super::stem_lower(&entry.path))
                .or_default()
                .push(entry.path.clone());
        }
    }
    sources
}

fn scanned_media_sidecars(
    media: &[ScannedMediaEntry],
    sources: &std::collections::HashMap<String, Vec<PathBuf>>,
) -> Vec<(PathBuf, PathBuf)> {
    let mut sidecars = Vec::new();
    if sources.is_empty() {
        return sidecars;
    }
    for entry in media {
        if entry.kind == ScanMediaKind::Image
            && crate::folder_tree::is_member_image_path(&entry.path)
            && let Some(videos) = sources.get(&super::stem_lower(&entry.path))
        {
            sidecars.extend(
                videos
                    .iter()
                    .cloned()
                    .map(|video| (video, entry.path.clone())),
            );
        }
    }
    sidecars
}

#[cfg(test)]
pub(crate) fn scan_directory_with_visibility_cancel(
    path: &std::path::Path,
    include_convertible_archives: bool,
    include_epub: bool,
    show_hidden_files: bool,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<ScannedDir> {
    scan_directory_with_filename_policy_cancel(
        path,
        include_convertible_archives,
        include_epub,
        show_hidden_files,
        policy,
        FolderFilenamePolicy { compiled: false },
        cancel,
    )
}

pub(crate) fn scan_directory_with_filename_policy_cancel(
    path: &std::path::Path,
    include_convertible_archives: bool,
    include_epub: bool,
    show_hidden_files: bool,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    filename_policy: FolderFilenamePolicy,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<ScannedDir> {
    #[cfg(test)]
    CALLER_SCAN_COUNT.with(|count| count.set(count.get() + 1));
    scan_directory_entries(
        std::fs::read_dir(path)?,
        filename_policy,
        include_convertible_archives,
        include_epub,
        show_hidden_files,
        policy,
        cancel,
    )
}

pub(crate) fn scan_directory_with_convertible_archives(
    path: &std::path::Path,
    include_convertible_archives: bool,
    include_epub: bool,
    show_hidden_files: bool,
) -> std::io::Result<ScannedDir> {
    scan_directory_with_convertible_archives_cancel(
        path,
        include_convertible_archives,
        include_epub,
        show_hidden_files,
        None,
    )
}

pub(crate) fn scan_directory_with_convertible_archives_cancel(
    path: &std::path::Path,
    include_convertible_archives: bool,
    include_epub: bool,
    show_hidden_files: bool,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<ScannedDir> {
    #[cfg(test)]
    CALLER_SCAN_COUNT.with(|count| count.set(count.get() + 1));
    let entries = std::fs::read_dir(path)?;
    scan_directory_entries(
        entries,
        FolderFilenamePolicy { compiled: false },
        include_convertible_archives,
        include_epub,
        show_hidden_files,
        &crate::file_type_visibility::FileTypeVisibility::default(),
        cancel,
    )
}

fn scan_directory_entries<I>(
    entries: I,
    filename_policy: FolderFilenamePolicy,
    include_convertible_archives: bool,
    include_epub: bool,
    show_hidden_files: bool,
    policy: &crate::file_type_visibility::FileTypeVisibility,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> std::io::Result<ScannedDir>
where
    I: IntoIterator<Item = std::io::Result<std::fs::DirEntry>>,
{
    let mut precise_stamps = std::collections::HashMap::new();
    let mut folder_order_inventory = std::collections::HashSet::new();
    let mut folders: Vec<ScannedFolderEntry> = Vec::new();
    let mut all_media: Vec<ScannedMediaEntry> = Vec::new();
    let mut omitted = OmittedFolderEntries::default();
    let mut complete_embedded_art_inventory = Some(std::collections::HashSet::new());
    let mut entry_file_names_ci: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for entry in entries {
        if cancel.is_some_and(|cancel| cancel.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "folder scan cancelled",
            ));
        }
        // A ReadDir can fail after yielding some entries (for example when a network share
        // disconnects during FindNextFile). Treating that as a successful partial snapshot lets
        // catalog delete_missing remove rows for every unseen tail entry, so discard the whole
        // scan instead.
        let entry = entry?;
        folder_order_inventory.insert(crate::folder_order::folder_key(&entry.path()));
        if crate::fs_entry::is_internal_app_entry_name(&entry.file_name()) {
            continue;
        }
        // file_type() は FindFirstFile のキャッシュ読み (syscall なし)。
        // metadata() も同様にキャッシュから返るが、失敗しても fallback 0 で続行する。
        let kind = match entry.file_type() {
            Ok(ft) => crate::fs_entry::classify_dir_entry(&entry, &ft),
            Err(_) => {
                complete_embedded_art_inventory = None;
                crate::fs_entry::DirEntryKind::Other
            }
        };
        let entry_name = entry.file_name().to_string_lossy().to_lowercase();
        // OS 由来の付随ファイルはどの経路で落ちても `system` に寄せる。分類だけで、
        // 一覧へ出す / 出さないの判定は一切変えない。
        if kind.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp3") || e.eq_ignore_ascii_case("epub"))
        {
            if let Some(inventory) = complete_embedded_art_inventory.as_mut() {
                inventory.insert(entry_name.clone());
            }
        }
        let is_system_file = is_system_metadata_name(&entry_name);
        if kind.is_directory() || policy.allows_physical_file(&entry.path()) {
            entry_file_names_ci.insert(entry_name);
        }
        if crate::fs_entry::should_hide_fs_entry(&entry, show_hidden_files) {
            if is_system_file {
                omitted.record_path(OmittedReason::System, &entry.path());
            } else {
                omitted.record_path(OmittedReason::Hidden, &entry.path());
            }
            continue;
        }
        let p = entry.path();
        if kind.is_directory() {
            if crate::video::upscale::paths::has_work_dir_suffix(&p) {
                continue;
            }
            let meta = entry.metadata().ok();
            precise_stamps.insert(
                folder_scan_path_key(&p),
                meta.as_ref()
                    .and_then(|m| m.modified().ok().map(|modified| (modified, m.len()))),
            );
            let mtime = meta
                .as_ref()
                .map_or(0, |m| crate::ui_helpers::mtime_secs(m));
            folders.push(ScannedFolderEntry {
                item: GridItem::Folder(p),
                display_meta: Some((mtime, 0)),
                sort_meta: crate::settings::ListingSortMetadata::new(mtime, None),
            });
        } else if crate::folder_tree::is_apple_double(&p) {
            // macOS/iPhone AppleDouble メタデータ - スキップ
            omitted.record_path(OmittedReason::System, &p);
        } else if kind.is_file()
            && let Some(ext) = p.extension().and_then(|e| e.to_str())
        {
            let ext_lower = ext.to_ascii_lowercase();
            let meta = entry.metadata().ok();
            precise_stamps.insert(
                folder_scan_path_key(&p),
                meta.as_ref()
                    .and_then(|m| m.modified().ok().map(|modified| (modified, m.len()))),
            );
            let (mtime, file_size) = meta.as_ref().map_or((0, 0), crate::catalog::file_stamp);
            let sort_meta = crate::settings::ListingSortMetadata::new(
                mtime,
                meta.as_ref().map(|m| m.len() as i64),
            );
            if crate::folder_tree::is_recognized_image_ext(&ext_lower) {
                all_media.push(ScannedMediaEntry {
                    path: p,
                    kind: ScanMediaKind::Image,
                    mtime,
                    file_size,
                    sort_meta,
                });
            } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&ext_lower.as_str()) {
                all_media.push(ScannedMediaEntry {
                    path: p,
                    kind: ScanMediaKind::Video,
                    mtime,
                    file_size,
                    sort_meta,
                });
            } else if crate::folder_tree::is_audio_ext(&ext_lower) {
                all_media.push(ScannedMediaEntry {
                    path: p,
                    kind: ScanMediaKind::Audio,
                    mtime,
                    file_size,
                    sort_meta,
                });
            } else if crate::folder_tree::is_zip_extension(&ext_lower) {
                folders.push(ScannedFolderEntry {
                    item: GridItem::ZipFile(p),
                    display_meta: Some((mtime, file_size)),
                    sort_meta,
                });
            } else if crate::folder_tree::is_paged_document_path(&p) {
                if include_epub || ext_lower != "epub" {
                    folders.push(ScannedFolderEntry {
                        item: GridItem::PdfFile(p),
                        display_meta: Some((mtime, file_size)),
                        sort_meta,
                    });
                } else {
                    omitted.record_path(OmittedReason::IgnoredEpub, &p);
                }
            } else if let Some(fmt) =
                crate::archive_converter::ArchiveFormat::from_extension(&ext_lower)
            {
                if include_convertible_archives {
                    folders.push(ScannedFolderEntry {
                        item: GridItem::ConvertibleArchive {
                            path: p,
                            format: fmt,
                        },
                        display_meta: Some((mtime, file_size)),
                        sort_meta,
                    });
                } else {
                    omitted.record_path(OmittedReason::IgnoredArchive, &p);
                }
            } else if is_system_file {
                omitted.record_path(OmittedReason::System, &p);
            } else {
                omitted.record_path(OmittedReason::Unsupported, &p);
            }
        } else if kind.is_file() {
            // 拡張子のない通常ファイルも、一覧対象外のファイルとして内訳に含める。
            if is_system_file {
                omitted.record_path(OmittedReason::System, &p);
            } else {
                omitted.record_path(OmittedReason::Unsupported, &p);
            }
        }
    }
    let auxiliary_media = if filename_policy.allow_upscale_derivatives() {
        AuxiliaryMediaCandidates::capture(&all_media, policy, &entry_file_names_ci)
    } else {
        AuxiliaryMediaCandidates::default()
    };
    let mut scan = ScannedDir {
        folder_order_inventory,
        folder_order_input: Default::default(),
        duration_facts: None,
        page_count_facts: None,
        precise_stamps,
        reconcile: None,
        complete_embedded_art_inventory,
        folders,
        all_media,
        omitted,
        auxiliary_media,
    };
    project_scanned_directory(&mut scan, policy);
    if filename_policy.allow_upscale_derivatives() {
        filter_upscaled_video_pairs_fast(&mut scan.all_media, &entry_file_names_ci);
    }
    Ok(scan)
}

#[derive(Debug, Default)]
pub(crate) struct VideoImageDuplicateFilterResult {
    #[cfg(test)]
    pub(crate) sidecars: Vec<(PathBuf, PathBuf)>,
    pub(crate) omitted: Vec<OmittedEntry>,
}

pub(super) fn filter_upscaled_video_pairs_fast(
    all_media: &mut Vec<ScannedMediaEntry>,
    entry_file_names_ci: &std::collections::HashSet<String>,
) {
    let mut source_stem_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for entry in all_media.iter() {
        if entry.kind != ScanMediaKind::Video || is_miv_upscaled_derivative(&entry.path) {
            continue;
        }
        if let Some(stem) = file_stem_ci(&entry.path) {
            *source_stem_counts.entry(stem).or_insert(0) += 1;
        }
    }

    let derivative_source_stems: std::collections::HashSet<String> = all_media
        .iter()
        .filter(|entry| entry.kind == ScanMediaKind::Video)
        .filter_map(|entry| {
            source_stem_for_miv_upscaled_derivative(&entry.path, entry_file_names_ci)
        })
        .filter(|source_stem| source_stem_counts.get(source_stem).copied() == Some(1))
        .collect();

    if derivative_source_stems.is_empty() {
        return;
    }

    all_media.retain(|entry| {
        if is_miv_upscaled_derivative(&entry.path) {
            return true;
        }
        // 音声はアップスケール動画の companion ではない (例: song.mp3 と song.miv.mkv は
        // 別メディア) ので、同一 stem でも常に残す (Codex P2)。元動画と companion 画像
        // (sidecar サムネ等) は従来どおり同一 stem のとき隠す。
        if entry.kind == ScanMediaKind::Audio {
            return true;
        }
        file_stem_ci(&entry.path).is_none_or(|stem| !derivative_source_stems.contains(&stem))
    });
}

/// 同じ物理フォルダ内の動画と同名 stem の画像を一覧から除外する。
///
/// `media` は必ず 1 フォルダ分だけを渡す。フラットビュー全体を渡すと、別フォルダの
/// 同名ファイルまで衝突する。`use_sidecar` が有効なら、除外画像を動画サムネイルへ
/// 引き継ぐため `(video_path, image_path)` を返す。画像の除外自体は設定に関係なく行う。
pub(crate) fn filter_video_image_duplicates(
    media: &mut Vec<ScannedMediaEntry>,
    use_sidecar: bool,
) -> VideoImageDuplicateFilterResult {
    let videos_by_stem = scanned_sources_by_stem(media);
    if videos_by_stem.is_empty() {
        return VideoImageDuplicateFilterResult::default();
    }

    // Discovery also serves auxiliary thumbnails. It must not allocate omission
    // names that would be discarded and then recorded again by materialization.
    let sidecars = if use_sidecar {
        scanned_media_sidecars(media, &videos_by_stem)
    } else {
        Vec::new()
    };

    let mut omitted = Vec::new();
    media.retain(|entry| {
        let keep = entry.kind != ScanMediaKind::Image
            || !videos_by_stem.contains_key(&super::stem_lower(&entry.path));
        if !keep {
            omitted.push(OmittedEntry::from_path(
                OmittedReason::MediaSidecar,
                &entry.path,
            ));
        }
        keep
    });
    #[cfg(not(test))]
    let _ = sidecars;
    VideoImageDuplicateFilterResult {
        #[cfg(test)]
        sidecars,
        omitted,
    }
}

/// ZIP/PDF/対応アーカイブと同名の実フォルダがあれば、実フォルダを一覧の正本にする。
fn folder_book_keep_mask(
    folders: &[GridItem],
    policy: crate::same_name_folder_book::SameNameFolderBookPolicy,
) -> Vec<bool> {
    let candidates: Vec<_> = folders
        .iter()
        .filter_map(|item| match item {
            GridItem::Folder(path) => Some((path.as_path(), true)),
            GridItem::ZipFile(path)
            | GridItem::PdfFile(path)
            | GridItem::ConvertibleArchive { path, .. } => Some((path.as_path(), false)),
            _ => None,
        })
        .collect();
    let mask = crate::same_name_folder_book::keep_mask(policy, candidates);
    let mut mask = mask.into_iter();
    folders
        .iter()
        .map(|item| match item {
            GridItem::Folder(_)
            | GridItem::ZipFile(_)
            | GridItem::PdfFile(_)
            | GridItem::ConvertibleArchive { .. } => mask.next().unwrap(),
            _ => true,
        })
        .collect()
}

pub(crate) fn filter_virtual_folder_duplicates(
    policy: crate::same_name_folder_book::SameNameFolderBookPolicy,
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
) -> usize {
    let keep = folder_book_keep_mask(folders, policy);
    let mut iter = keep.iter();
    folders.retain(|_| *iter.next().unwrap());
    let mut iter = keep.iter();
    folder_metas.retain(|_| *iter.next().unwrap());
    keep.iter().filter(|keep| !**keep).count()
}

pub(super) fn filter_virtual_folder_duplicates_with_sort_metadata(
    policy: crate::same_name_folder_book::SameNameFolderBookPolicy,
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
    sort_metas: &mut Vec<crate::settings::ListingSortMetadata>,
) -> Vec<OmittedEntry> {
    assert_eq!(folders.len(), folder_metas.len());
    assert_eq!(folders.len(), sort_metas.len());
    let keep = folder_book_keep_mask(folders, policy);
    let mut iter = keep.iter();
    let mut removed = Vec::new();
    folders.retain(|item| {
        let keep = *iter.next().unwrap();
        if !keep {
            removed.push(OmittedEntry {
                name: item.name().into_owned(),
                reason: if policy
                    == crate::same_name_folder_book::SameNameFolderBookPolicy::PreferBook
                {
                    OmittedReason::PreferBook
                } else {
                    OmittedReason::PreferFolder
                },
            });
        }
        keep
    });
    let mut iter = keep.iter();
    folder_metas.retain(|_| *iter.next().unwrap());
    let mut iter = keep.iter();
    sort_metas.retain(|_| *iter.next().unwrap());
    removed
}

/// 同名の ZIP/CBZ があれば、変換元になる RAR/7z/LZH 等を一覧から除外する。
pub(crate) fn filter_convertible_archive_duplicates(
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
) -> usize {
    let zip_stems: std::collections::HashSet<String> = folders
        .iter()
        .filter_map(|item| match item {
            GridItem::ZipFile(path) => Some(super::stem_lower(path)),
            _ => None,
        })
        .collect();
    if zip_stems.is_empty() {
        return 0;
    }
    let keep: Vec<bool> = folders
        .iter()
        .map(|item| match item {
            GridItem::ConvertibleArchive { path, .. } => {
                !zip_stems.contains(&super::stem_lower(path))
            }
            _ => true,
        })
        .collect();
    let mut iter = keep.iter();
    folders.retain(|_| *iter.next().unwrap());
    let mut iter = keep.iter();
    folder_metas.retain(|_| *iter.next().unwrap());
    keep.iter().filter(|keep| !**keep).count()
}

pub(super) fn filter_convertible_archive_duplicates_with_sort_metadata(
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
    sort_metas: &mut Vec<crate::settings::ListingSortMetadata>,
) -> Vec<OmittedEntry> {
    assert_eq!(folders.len(), folder_metas.len());
    assert_eq!(folders.len(), sort_metas.len());
    let zip_stems: std::collections::HashSet<String> = folders
        .iter()
        .filter_map(|item| match item {
            GridItem::ZipFile(path) => Some(super::stem_lower(path)),
            _ => None,
        })
        .collect();
    if zip_stems.is_empty() {
        return Vec::new();
    }
    let keep: Vec<bool> = folders
        .iter()
        .map(|item| match item {
            GridItem::ConvertibleArchive { path, .. } => {
                !zip_stems.contains(&super::stem_lower(path))
            }
            _ => true,
        })
        .collect();
    let mut iter = keep.iter();
    let mut removed = Vec::new();
    folders.retain(|item| {
        let keep = *iter.next().unwrap();
        if !keep {
            removed.push(OmittedEntry {
                name: item.name().into_owned(),
                reason: OmittedReason::ZipExists,
            });
        }
        keep
    });
    let mut iter = keep.iter();
    folder_metas.retain(|_| *iter.next().unwrap());
    let mut iter = keep.iter();
    sort_metas.retain(|_| *iter.next().unwrap());
    removed
}

/// 同じ一覧に同名 PDF がある場合だけ EPUB を隠す。双方とも論理パスを保持する。
pub(crate) fn filter_epub_pdf_duplicates(
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
) -> usize {
    let mut sort_metas = vec![crate::settings::ListingSortMetadata::new(0, None); folders.len()];
    filter_epub_pdf_duplicates_with_sort_metadata(folders, folder_metas, &mut sort_metas).len()
}

/// 通常一覧では整列用 metadata も同じ位置で間引く。
pub(super) fn filter_epub_pdf_duplicates_with_sort_metadata(
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
    sort_metas: &mut Vec<crate::settings::ListingSortMetadata>,
) -> Vec<OmittedEntry> {
    assert_eq!(folders.len(), folder_metas.len());
    assert_eq!(folders.len(), sort_metas.len());
    let pdf_stems: std::collections::HashSet<String> = folders
        .iter()
        .filter_map(|item| match item {
            GridItem::PdfFile(path)
                if path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")) =>
            {
                Some(super::stem_lower(path))
            }
            _ => None,
        })
        .collect();
    if pdf_stems.is_empty() {
        return Vec::new();
    }
    let keep: Vec<bool> = folders
        .iter()
        .map(|item| match item {
            GridItem::PdfFile(path)
                if path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("epub")) =>
            {
                !pdf_stems.contains(&super::stem_lower(path))
            }
            _ => true,
        })
        .collect();
    let mut iter = keep.iter();
    let mut removed = Vec::new();
    folders.retain(|item| {
        let keep = *iter.next().unwrap();
        if !keep {
            removed.push(OmittedEntry {
                name: item.name().into_owned(),
                reason: OmittedReason::PdfExists,
            });
        }
        keep
    });
    let mut iter = keep.iter();
    folder_metas.retain(|_| *iter.next().unwrap());
    let mut iter = keep.iter();
    sort_metas.retain(|_| *iter.next().unwrap());
    removed
}

/// 同名ステムの画像を拡張子優先順で 1 件へ絞る。一覧と画像フォルダのページ数で共有する。
pub(crate) fn filter_image_ext_duplicates(
    all_media: &mut Vec<ScannedMediaEntry>,
    priority: &[String],
) -> Vec<OmittedEntry> {
    let mut best: std::collections::HashMap<String, (usize, usize)> =
        std::collections::HashMap::new();
    for (index, entry) in all_media.iter().enumerate() {
        if entry.kind != ScanMediaKind::Image {
            continue;
        }
        let stem = super::stem_lower(&entry.path);
        let extension = entry
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_lowercase();
        let rank = priority
            .iter()
            .position(|candidate| candidate == &extension)
            .unwrap_or(usize::MAX);
        match best.get(&stem) {
            Some(&(existing_rank, _)) if rank >= existing_rank => {}
            _ => {
                best.insert(stem, (rank, index));
            }
        }
    }

    let mut stem_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for entry in all_media.iter() {
        if entry.kind == ScanMediaKind::Image {
            *stem_counts
                .entry(super::stem_lower(&entry.path))
                .or_insert(0) += 1;
        }
    }
    let keep_indices: std::collections::HashSet<usize> = best
        .iter()
        .filter(|(stem, _)| stem_counts.get(stem.as_str()).copied().unwrap_or(0) > 1)
        .map(|(_, &(_, index))| index)
        .collect();
    if keep_indices.is_empty() {
        return Vec::new();
    }
    let mut removed = Vec::new();
    let mut index = 0usize;
    all_media.retain(|entry| {
        let current = index;
        index += 1;
        if entry.kind != ScanMediaKind::Image {
            return true;
        }
        let stem = super::stem_lower(&entry.path);
        let keep =
            stem_counts.get(&stem).copied().unwrap_or(0) <= 1 || keep_indices.contains(&current);
        if !keep {
            removed.push(OmittedEntry::from_path(
                OmittedReason::ImagePriority,
                &entry.path,
            ));
        }
        keep
    });
    removed
}

pub(super) fn is_miv_upscaled_derivative(path: &std::path::Path) -> bool {
    // Fast UI-path check: a `.miv.mkv` name marks an upscaled derivative visually.
    // Pairing/hiding stays stricter and also requires the sibling `.miv.json`.
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_lowercase().ends_with(".miv.mkv"))
}

fn source_stem_for_miv_upscaled_derivative(
    path: &std::path::Path,
    entry_file_names_ci: &std::collections::HashSet<String>,
) -> Option<String> {
    let file_name = path.file_name()?.to_string_lossy().to_lowercase();
    let source_stem = file_name.strip_suffix(".miv.mkv")?;
    if source_stem.is_empty() {
        return None;
    }
    let sidecar_name = format!("{source_stem}.miv.json");
    entry_file_names_ci
        .contains(&sidecar_name)
        .then(|| source_stem.to_owned())
}

fn file_stem_ci(path: &std::path::Path) -> Option<String> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_lowercase)
}

/// Lossless, process-local physical row identity. Path hashing treats Windows
/// separators consistently without allocating or folding the displayed filename's case.
pub(crate) fn folder_scan_path_key(path: &std::path::Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hash);
    hash.finish()
}

#[derive(Clone, Debug)]
pub(crate) struct FolderScanRow {
    pub(crate) key: u64,
    pub(crate) parent_key: u64,
    kind: &'static str,
    size: i64,
    folder_mtime: i64,
    modified: Option<std::time::SystemTime>,
    auxiliary: Option<(u64, Option<(std::time::SystemTime, u64)>)>,
}

impl PartialEq for FolderScanRow {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.parent_key == other.parent_key
            && self.kind == other.kind
            && self.size == other.size
            && self.modified == other.modified
            && self.auxiliary == other.auxiliary
    }
}
impl Eq for FolderScanRow {}

#[derive(Debug)]
pub(crate) struct FolderRowRecord {
    pub(crate) rows: Vec<FolderScanRow>,
    pub(crate) known: bool,
}

#[cfg(test)]
thread_local! {
    static ROW_RECORD_DROPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn row_record_drops_for_test() -> usize {
    ROW_RECORD_DROPS.with(std::cell::Cell::get)
}

#[cfg(test)]
impl Drop for FolderRowRecord {
    fn drop(&mut self) {
        ROW_RECORD_DROPS.with(|count| count.set(count.get() + 1));
    }
}

impl FolderRowRecord {
    pub(super) fn from_projection(
        physical_source: &std::path::Path,
        items: &[GridItem],
        metas: &[Option<(i64, i64)>],
        stamps: &std::collections::HashMap<u64, Option<(std::time::SystemTime, u64)>>,
        sidecars: &[(PathBuf, PathBuf)],
    ) -> Self {
        let auxiliaries = sidecars
            .iter()
            .map(|(source, image)| (source, image))
            .collect::<std::collections::HashMap<_, _>>();
        let mut known = true;
        // Production ScannedDir entries come from one read_dir(physical_source).
        // Projection only excludes/reorders those direct children; it never joins sources.
        // Reuse that boundary instead of parsing the same parent for every row on UI load.
        let parent_key = folder_scan_path_key(physical_source);
        let mut rows = Vec::with_capacity(items.len());
        rows.extend(items.iter().zip(metas).filter_map(|(item, meta)| {
            let (path, kind) = match item {
                GridItem::Folder(p) => (p, "folder"),
                GridItem::ZipFile(p) => (p, "zip"),
                GridItem::PdfFile(p) => (p, "pdf"),
                GridItem::ConvertibleArchive { path, .. } => (path, "archive"),
                GridItem::Image(p) => (p, "image"),
                GridItem::Video(p) => (p, "video"),
                GridItem::Audio(p) => (p, "audio"),
                _ => {
                    known = false;
                    return None;
                }
            };
            let key = folder_scan_path_key(path);
            let modified = if kind == "folder" {
                None
            } else {
                stamps
                    .get(&key)
                    .copied()
                    .map(|stamp| stamp.map(|(modified, _)| modified))
                    .unwrap_or_else(|| {
                        #[cfg(test)]
                        {
                            meta.map(|(seconds, _)| {
                                std::time::SystemTime::UNIX_EPOCH
                                    + std::time::Duration::from_secs(seconds.max(0) as u64)
                            })
                        }
                        #[cfg(not(test))]
                        {
                            None
                        }
                    })
            };
            if kind != "folder" && modified.is_none() {
                known = false;
            }
            let auxiliary = auxiliaries.get(path).map(|aux| {
                let aux_key = folder_scan_path_key(aux);
                let modified = stamps.get(&aux_key).copied().flatten();
                if modified.is_none() {
                    known = false;
                }
                (aux_key, modified)
            });
            Some(FolderScanRow {
                key,
                parent_key,
                kind,
                size: meta.map_or(0, |(_, size)| size),
                folder_mtime: meta.map_or(0, |(mtime, _)| mtime),
                modified,
                auxiliary,
            })
        }));
        Self { rows, known }
    }

    pub(crate) fn preserve_directory_sort_stamps(&self, scan: &mut ScannedDir) {
        let stamps = self
            .rows
            .iter()
            .filter(|row| row.kind == "folder")
            .map(|row| (row.key, row.folder_mtime))
            .collect::<std::collections::HashMap<_, _>>();
        for entry in &mut scan.folders {
            if let GridItem::Folder(path) = &entry.item
                && let Some(mtime) = stamps.get(&folder_scan_path_key(path))
            {
                entry.sort_meta.mtime = *mtime;
                let size = entry.display_meta.map_or(0, |(_, size)| size);
                entry.display_meta = Some((*mtime, size));
            }
        }
    }

    pub(crate) fn same_remaining_rows<'a>(
        &self,
        previous: &Self,
        removed: impl Iterator<Item = &'a PathBuf>,
        scope: &std::path::Path,
    ) -> bool {
        if !self.known || !previous.known {
            return false;
        }
        let removed = removed
            .map(|path| folder_scan_path_key(path))
            .collect::<std::collections::HashSet<_>>();
        let parent = folder_scan_path_key(scope);
        self.rows.iter().eq(previous
            .rows
            .iter()
            .filter(|row| row.parent_key == parent && !removed.contains(&row.key)))
    }
}

pub(crate) struct FolderScanReconcile {
    pub(crate) observed_signature: FolderScanSignature,
    pub(crate) parent_mtime: std::time::SystemTime,
    pub(crate) materialized: Box<MaterializedFolderListing>,
}

impl ScannedDir {
    /// The rescan worker duplicates raw scan input; UI never clones the listing.
    pub(crate) fn clone_for_projection(&self) -> Self {
        Self {
            folder_order_inventory: self.folder_order_inventory.clone(),
            folder_order_input: self.folder_order_input.clone(),
            duration_facts: self.duration_facts.clone(),
            page_count_facts: self.page_count_facts.clone(),
            precise_stamps: self.precise_stamps.clone(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders: self.folders.clone(),
            all_media: self.all_media.clone(),
            omitted: self.omitted.clone(),
            auxiliary_media: self.auxiliary_media.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FolderScanSignature {
    full: u64,
    listing: u64,
}

impl PartialEq for FolderScanSignature {
    fn eq(&self, other: &Self) -> bool {
        self.full == other.full
    }
}

impl Eq for FolderScanSignature {}

impl FolderScanSignature {
    pub(crate) fn same_listing(self, other: Self) -> bool {
        self.listing == other.listing
    }

    #[cfg(test)]
    pub(crate) fn for_test(value: u64) -> Self {
        Self {
            full: value,
            listing: value,
        }
    }
}

/// `ScannedDir` の内容シグネチャ (path + mtime + size + 種別) をハッシュ化する。
/// フォーカス復帰時の差分判定用。`read_dir` の返却順は NTFS で保証されないので
/// 並び順非依存にするため path で明示的にソートしてからハッシュする。
/// プロセス内比較専用 (DefaultHasher は Rust バージョン間で安定でないため永続化しない)。
///
/// 従来の秒精度の tuple stream を維持する。同秒・同サイズの書換えはこの signature では
/// 区別しない。§1.375 の監視更新は別の FolderRowRecord が取得済み modified() を使って
/// 精密比較するため、この既存 signature の精度へ依存しない。
pub(crate) fn signature_from_scan(scan: &ScannedDir) -> FolderScanSignature {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut entries: Vec<(&std::ffi::OsStr, i64, i64, &'static str)> =
        Vec::with_capacity(scan.folders.len() + scan.all_media.len());
    for entry in &scan.folders {
        let (path, kind) = match &entry.item {
            GridItem::Folder(p) => (p.as_os_str(), "folder"),
            GridItem::ZipFile(p) => (p.as_os_str(), "zip"),
            GridItem::PdfFile(p) => (p.as_os_str(), "pdf"),
            GridItem::ConvertibleArchive { path, .. } => (path.as_os_str(), "archive"),
            _ => continue,
        };
        let (mtime, size) = entry.display_meta.unwrap_or((0, 0));
        entries.push((path, mtime, size, kind));
    }
    for entry in &scan.all_media {
        let kind = match entry.kind {
            ScanMediaKind::Image => "image",
            ScanMediaKind::Video => "video",
            ScanMediaKind::Audio => "audio",
        };
        entries.push((entry.path.as_os_str(), entry.mtime, entry.file_size, kind));
    }
    let visible_source_stems = scan
        .all_media
        .iter()
        .filter(|entry| matches!(entry.kind, ScanMediaKind::Video | ScanMediaKind::Audio))
        .map(|entry| super::stem_lower(&entry.path))
        .collect::<std::collections::HashSet<_>>();
    let display_paths = scan
        .all_media
        .iter()
        .map(|entry| &entry.path)
        .collect::<std::collections::HashSet<_>>();
    for entry in &scan.auxiliary_media.entries {
        if entry.kind == ScanMediaKind::Image
            && visible_source_stems.contains(&super::stem_lower(&entry.path))
            && !display_paths.contains(&entry.path)
        {
            entries.push((
                entry.path.as_os_str(),
                entry.mtime,
                entry.file_size,
                "image",
            ));
        }
    }
    entries.sort();
    let mut hasher = DefaultHasher::new();
    let mut listing_hasher = DefaultHasher::new();
    entries.len().hash(&mut hasher);
    entries.len().hash(&mut listing_hasher);
    // `omitted` は意図的に含めない。この signature は「一覧を差し替える必要があるか」を
    // 判定するもので、`hidden` / `unsupported` には Explorer が書く Thumbs.db / desktop.ini
    // (どちらも hidden 属性) が入る。これを含めるとサムネイルキャッシュが書かれるたびに
    // items 差し替えと AI / PDF キャッシュ破棄が走り、この signature が防いでいるはずの
    // ちらつきを自ら起こす。チップは一覧を作った同じ走査から導出するので、表示中の一覧とは
    // 常に整合しており、実際に一覧が変わったときの再ロードで更新される。
    for e in &entries {
        e.hash(&mut hasher);
        let &(path, mtime, size, kind) = e;
        (path, if kind == "folder" { 0 } else { mtime }, size, kind).hash(&mut listing_hasher);
    }
    FolderScanSignature {
        full: hasher.finish(),
        listing: listing_hasher.finish(),
    }
}

#[cfg(test)]
pub(crate) mod signature_tests {
    use super::*;

    pub(crate) fn fixture(root: &std::path::Path) -> ScannedDir {
        let folders = [
            GridItem::Folder(root.join("child")),
            GridItem::ZipFile(root.join("book.zip")),
            GridItem::PdfFile(root.join("book.pdf")),
            GridItem::PdfFile(root.join("book.epub")),
            GridItem::ConvertibleArchive {
                path: root.join("book.rar"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
        ]
        .into_iter()
        .map(|item| ScannedFolderEntry {
            display_meta: Some((
                10,
                if matches!(item, GridItem::Folder(_)) {
                    0
                } else {
                    20
                },
            )),
            sort_meta: crate::settings::ListingSortMetadata::new(10, None),
            item,
        })
        .collect();
        let all_media = [
            ScanMediaKind::Image,
            ScanMediaKind::Video,
            ScanMediaKind::Audio,
        ]
        .into_iter()
        .zip(["image.png", "video.mp4", "audio.mp3"])
        .map(|(kind, name)| ScannedMediaEntry {
            path: root.join(name),
            kind,
            mtime: 10,
            file_size: 20,
            sort_meta: crate::settings::ListingSortMetadata::new(10, Some(20)),
        })
        .collect();
        ScannedDir {
            folder_order_inventory: Default::default(),
            folder_order_input: Default::default(),
            duration_facts: None,
            page_count_facts: None,
            precise_stamps: Default::default(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders,
            all_media,
            omitted: Default::default(),
            auxiliary_media: Default::default(),
        }
    }

    pub(crate) fn real_changes(root: &std::path::Path) -> Vec<(&'static str, ScannedDir)> {
        let mut cases = Vec::new();
        for (label, modify) in [
            ("file added", 0),
            ("file removed", 1),
            ("file renamed", 2),
            ("folder added", 3),
            ("folder removed", 4),
            ("folder renamed", 5),
            ("folder kind", 6),
            ("folder size", 7),
            ("media kind", 8),
        ] {
            let mut scan = fixture(root);
            match modify {
                0 => {
                    let mut entry = scan.all_media[0].clone();
                    entry.path = root.join("new.png");
                    scan.all_media.push(entry);
                }
                1 => {
                    scan.all_media.remove(0);
                }
                2 => scan.all_media[0].path = root.join("renamed.png"),
                3 => {
                    let mut entry = scan.folders[0].clone();
                    entry.item = GridItem::Folder(root.join("new_child"));
                    scan.folders.push(entry);
                }
                4 => {
                    scan.folders.remove(0);
                }
                5 => scan.folders[0].item = GridItem::Folder(root.join("renamed_child")),
                6 => scan.folders[0].item = GridItem::ZipFile(root.join("child")),
                7 => scan.folders[0].display_meta = Some((10, 1)),
                8 => scan.all_media[0].kind = ScanMediaKind::Video,
                _ => unreachable!(),
            }
            cases.push((label, scan));
        }
        for index in 1..5 {
            for size_change in [false, true] {
                let mut scan = fixture(root);
                scan.folders[index].display_meta =
                    Some(if size_change { (10, 21) } else { (11, 20) });
                cases.push(("archive/PDF/EPUB stamp", scan));
            }
        }
        for index in 0..3 {
            for size_change in [false, true] {
                let mut scan = fixture(root);
                if size_change {
                    scan.all_media[index].file_size += 1;
                } else {
                    scan.all_media[index].mtime += 1;
                }
                cases.push(("media stamp", scan));
            }
        }
        cases
    }

    #[test]
    fn hidden_video_sidecar_remains_in_focus_return_signature() {
        let mut scan = fixture(std::path::Path::new("sidecar_fixture"));
        let image = scan
            .all_media
            .iter()
            .find(|entry| entry.kind == ScanMediaKind::Image)
            .unwrap()
            .path
            .clone();
        let video = scan
            .all_media
            .iter()
            .find(|entry| entry.kind == ScanMediaKind::Video)
            .unwrap()
            .path
            .clone();
        let video_entry = scan
            .all_media
            .iter_mut()
            .find(|entry| entry.path == video)
            .unwrap();
        video_entry.path = image.with_extension("mp4");
        scan.auxiliary_media = AuxiliaryMediaCandidates::capture(
            &scan.all_media,
            &Default::default(),
            &Default::default(),
        );
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Image);
        project_scanned_directory(&mut scan, &policy);
        assert!(!scan.all_media.iter().any(|entry| entry.path == image));
        assert_eq!(
            scan.auxiliary_media
                .entries
                .iter()
                .filter(|entry| entry.kind == ScanMediaKind::Image)
                .count(),
            1
        );
        let before = signature_from_scan(&scan);
        project_scanned_directory(&mut scan, &policy);
        assert_eq!(
            before,
            signature_from_scan(&scan),
            "reprojection cannot duplicate auxiliary stamps"
        );
        scan.auxiliary_media
            .entries
            .iter_mut()
            .find(|entry| entry.kind == ScanMediaKind::Image)
            .unwrap()
            .mtime += 1;
        assert_ne!(before, signature_from_scan(&scan));
        assert!(!before.same_listing(signature_from_scan(&scan)));
    }

    #[test]
    fn signature_from_scan_splits_only_real_folder_mtimes() {
        let root = std::path::Path::new("signature_fixture");
        let scan = fixture(root);
        let initial = signature_from_scan(&scan);
        let mut changed = fixture(root);
        changed.folders[0].display_meta = Some((11, 0));
        let updated = signature_from_scan(&changed);
        assert_ne!(
            initial, updated,
            "normal signature equality must include folder mtime"
        );
        assert!(initial.same_listing(updated));
        for (label, scan) in real_changes(root) {
            let changed = signature_from_scan(&scan);
            assert_ne!(initial, changed, "{label}");
            assert!(!initial.same_listing(changed), "{label}");
        }
    }

    #[test]
    fn signature_from_scan_preserves_original_hash_and_order_independence() {
        use std::hash::{Hash, Hasher};
        let root = std::path::Path::new("signature_fixture");
        let mut scan = fixture(root);
        let signature = signature_from_scan(&scan);
        // Original signature's exact tuple stream, independent of the new implementation.
        let mut entries = vec![
            (root.join("child"), 10i64, 0i64, "folder"),
            (root.join("book.zip"), 10, 20, "zip"),
            (root.join("book.pdf"), 10, 20, "pdf"),
            (root.join("book.epub"), 10, 20, "pdf"),
            (root.join("book.rar"), 10, 20, "archive"),
            (root.join("image.png"), 10, 20, "image"),
            (root.join("video.mp4"), 10, 20, "video"),
            (root.join("audio.mp3"), 10, 20, "audio"),
        ];
        entries.sort();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        entries.len().hash(&mut hasher);
        for (path, mtime, size, kind) in entries {
            (path.as_os_str(), mtime, size, kind).hash(&mut hasher);
        }
        assert_eq!(signature.full, hasher.finish());
        scan.folders.reverse();
        scan.all_media.reverse();
        scan.omitted.counts.unsupported = 99;
        let reordered = signature_from_scan(&scan);
        assert_eq!(signature, reordered);
        assert!(signature.same_listing(reordered));
    }
}

#[cfg(test)]
mod page_count_tests {
    use super::*;

    #[test]
    fn compiled_page_count_recognition_rejects_legacy_cache_values() {
        // Preserve the pre-snapshot byte stream independently of the production mixing helper.
        fn legacy_fingerprint(
            settings: &crate::settings::Settings,
            native_extensions: &[&str],
            pool_extensions: &[String],
        ) -> i64 {
            let mut bytes = b"image-folder-page-count-v2\0".to_vec();
            bytes.extend(settings.file_type_visibility.fingerprint().to_le_bytes());
            bytes.extend([
                u8::from(settings.skip_image_if_video_exists),
                settings.same_name_folder_book as u8,
                u8::from(settings.skip_archive_if_zip_exists),
                u8::from(settings.skip_epub_if_pdf_exists),
                u8::from(settings.show_hidden_files),
                u8::from(settings.skip_duplicate_images),
                u8::from(!settings.archive_file_handling_ignores_convertible()),
                u8::from(!settings.epub_file_handling_ignores_epub()),
                u8::from(settings.susie_enabled),
            ]);
            bytes.extend(b"native-image-extensions\0");
            for extension in native_extensions {
                bytes.extend(extension.as_bytes());
                bytes.push(0);
            }
            bytes.extend(b"image-extension-priority\0");
            for extension in &settings.image_ext_priority {
                bytes.extend(extension.as_bytes());
                bytes.push(0);
            }
            let mut extensions = pool_extensions.to_vec();
            extensions.sort();
            for extension in extensions {
                bytes.extend(extension.as_bytes());
                bytes.push(0);
            }
            let hash = bytes.into_iter().fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
            i64::from_ne_bytes(hash.to_ne_bytes())
        }
        let default = crate::settings::Settings::default();
        let mut changed = default.clone();
        changed.skip_image_if_video_exists = !default.skip_image_if_video_exists;
        changed.skip_archive_if_zip_exists = !default.skip_archive_if_zip_exists;
        changed.skip_epub_if_pdf_exists = !default.skip_epub_if_pdf_exists;
        changed.show_hidden_files = !default.show_hidden_files;
        changed.skip_duplicate_images = !default.skip_duplicate_images;
        changed.susie_enabled = !default.susie_enabled;
        changed.image_ext_priority.reverse();
        for settings in [&default, &changed] {
            for native in [
                crate::folder_tree::SUPPORTED_EXTENSIONS,
                &["jpg", "png"][..],
            ] {
                for pool_extensions in [vec![], vec!["xyz".to_owned(), "abc".to_owned()]] {
                    let expected = legacy_fingerprint(settings, native, &pool_extensions);
                    let mut published = pool_extensions;
                    published.sort();
                    let current = image_page_recognition_fingerprint_with_extensions(
                        settings, native, &published,
                    );
                    assert_ne!(current, expected);
                    let options =
                        image_folder_page_count_options_with_identity(settings, current, 7);
                    assert_eq!(options.fingerprint, current);
                    assert_eq!(options.pool_revision, 7);
                    assert_eq!(options.file_type_visibility, settings.file_type_visibility);
                    assert_eq!(options.image_ext_priority, settings.image_ext_priority);
                }
            }
        }
    }

    #[test]
    fn epub_is_paged_grid_item_and_same_name_pdf_wins_only_when_enabled() {
        let temp = tempfile::TempDir::new().unwrap();
        for name in [
            "Book.EPUB",
            "book.PDF",
            "other.epub",
            "comic.zip",
            "archive.rar",
        ] {
            std::fs::write(temp.path().join(name), b"source").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert!(scan.folders.iter().any(|entry| matches!(&entry.item, GridItem::PdfFile(path) if path.file_name().unwrap() == "Book.EPUB")));
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.omitted.counts.same_name, 1);
        assert!(!listing.items.iter().any(|item| matches!(item, GridItem::PdfFile(path) if path.file_name().unwrap() == "Book.EPUB")));
        assert!(listing.items.iter().any(|item| matches!(item, GridItem::PdfFile(path) if path.file_name().unwrap() == "book.PDF")));
        assert!(listing.items.iter().any(|item| matches!(item, GridItem::PdfFile(path) if path.file_name().unwrap() == "other.epub")));
        assert!(
            listing
                .items
                .iter()
                .any(|item| matches!(item, GridItem::ZipFile(_)))
        );
        assert!(
            listing
                .items
                .iter()
                .any(|item| matches!(item, GridItem::ConvertibleArchive { .. }))
        );

        settings.skip_epub_if_pdf_exists = false;
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert!(listing.items.iter().any(|item| matches!(item, GridItem::PdfFile(path) if path.file_name().unwrap() == "Book.EPUB")));
        assert!(listing.items.iter().any(|item| matches!(item, GridItem::PdfFile(path) if path.file_name().unwrap() == "book.PDF")));
    }

    fn options(skip_duplicate_images: bool) -> ImageFolderPageCountOptions {
        ImageFolderPageCountOptions {
            books_root: Some(PathBuf::from("unused-bookshelf")),
            file_type_visibility: Default::default(),
            include_convertible_archives: true,
            include_epub: true,
            show_hidden_files: true,
            skip_duplicate_images,
            image_ext_priority: vec!["png".to_owned(), "jpg".to_owned()],
            fingerprint: 1,
            pool_revision: crate::susie_loader::pool_revision(),
        }
    }

    #[test]
    fn image_folder_page_count_cancellation_is_not_an_empty_book() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("page.jpg"), b"image").unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let error =
            image_folder_page_count_with_cancel(temp.path(), &options(false), Some(&cancel))
                .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    }

    #[test]
    fn page_count_scan_cancellation_discards_a_partially_enumerated_folder() {
        let temp = tempfile::TempDir::new().unwrap();
        for name in ["one.jpg", "two.jpg"] {
            std::fs::write(temp.path().join(name), b"image").unwrap();
        }
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let yielded = std::cell::Cell::new(0usize);
        let entries = std::fs::read_dir(temp.path()).unwrap().inspect(|_| {
            yielded.set(yielded.get() + 1);
            if yielded.get() == 2 {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        let result = scan_directory_entries(
            entries,
            FolderFilenamePolicy { compiled: false },
            true,
            true,
            true,
            &Default::default(),
            Some(&cancel),
        );
        assert_eq!(yielded.get(), 2);
        assert!(matches!(result, Err(error) if error.kind() == std::io::ErrorKind::Interrupted));
    }

    #[test]
    fn page_count_options_do_not_depend_on_image_folder_auto_open() {
        let mut settings = crate::settings::Settings::default();
        settings.auto_fullscreen_zip_pdf = false;
        settings.detached_viewer_open_images_in_window = false;
        settings.auto_fullscreen_image_folders = false;

        assert!(!settings.auto_fullscreen_image_folders_enabled());
        let options = image_folder_page_count_options(&settings);
        assert_eq!(options.show_hidden_files, settings.show_hidden_files);
        assert_eq!(
            options.skip_duplicate_images,
            settings.skip_duplicate_images
        );
    }

    #[test]
    fn sibling_output_temp_is_absent_from_real_folder_scan() {
        let temp = tempfile::TempDir::new().unwrap();
        let shelf = temp.path().join("shelf");
        std::fs::create_dir(&shelf).unwrap();
        std::fs::write(shelf.join("book.pdf"), b"PDF").unwrap();
        let mut cache = crate::epub_cache::EpubCache::open_at(&temp.path().join("data")).unwrap();
        let reserved = cache
            .reserve_sibling_output(&shelf.join("new-book.pdf"))
            .unwrap();
        let _held_temp = reserved.create_file().unwrap();
        let token = "a".repeat(64);
        let old_temp = shelf.join(format!(".miv-part-{token}.pdf"));
        let new_temp = shelf.join(format!(".miv-part-{token}.tmp"));
        std::fs::write(&old_temp, b"temporary").unwrap();
        std::fs::write(&new_temp, b"temporary").unwrap();
        let scan = scan_directory_with_convertible_archives(&shelf, true, true, true).unwrap();
        assert_eq!(scan.folders.len(), 1);
        assert!(
            matches!(&scan.folders[0].item, GridItem::PdfFile(path) if path == &shelf.join("book.pdf"))
        );
    }

    #[test]
    fn image_folder_page_count_accepts_images_and_ignores_unrelated_files() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("001.jpg"), b"not decoded during scan").unwrap();
        std::fs::write(temp.path().join("002.png"), b"not decoded during scan").unwrap();
        std::fs::write(temp.path().join("notes.txt"), b"metadata").unwrap();

        assert_eq!(
            image_folder_page_count(temp.path(), &options(false)).unwrap(),
            Some(2)
        );
    }

    #[test]
    fn compiled_page_counts_keep_all_image_video_pages_and_match_listing() {
        let shelf = tempfile::tempdir().unwrap();
        let book = shelf.path().join("Book");
        std::fs::create_dir(&book).unwrap();
        std::fs::create_dir(book.join("chapter")).unwrap();
        for name in [
            "0001.jpg",
            "0001.png",
            "0001.mp4",
            "0001.miv.mkv",
            "0001.miv.json",
            "audio.mp3",
            "archive.zip",
        ] {
            std::fs::write(book.join(name), b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings {
            book_root: Some(shelf.path().to_path_buf()),
            skip_image_if_video_exists: true,
            video_thumb_use_sidecar_image: true,
            ..Default::default()
        };
        for duplicate_images in [false, true] {
            settings.skip_duplicate_images = duplicate_images;
            let options = image_folder_page_count_options(&settings);
            let listing = materialize_local_folder_listing(
                &book,
                scan_directory_with_settings(&book, &settings).unwrap(),
                &settings,
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            );
            let count = image_folder_page_count(&book, &options).unwrap();
            assert_eq!(count, Some(if duplicate_images { 3 } else { 4 }));
            assert_eq!(count, Some(listing.items.len() as u32));
            assert!(listing.video_thumb_overrides.is_empty());
        }
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("mkv".into());
        assert_eq!(
            image_folder_page_count(&book, &image_folder_page_count_options(&settings)).unwrap(),
            Some(2)
        );
        settings.book_root = Some(shelf.path().join("elsewhere"));
        assert_eq!(
            image_folder_page_count(&book, &image_folder_page_count_options(&settings)).unwrap(),
            None
        );
    }

    #[test]
    fn compiled_video_only_and_empty_books_have_page_counts() {
        let shelf = tempfile::tempdir().unwrap();
        let book = shelf.path().join("Book");
        std::fs::create_dir(&book).unwrap();
        let settings = crate::settings::Settings {
            book_root: Some(shelf.path().to_path_buf()),
            ..Default::default()
        };
        let options = image_folder_page_count_options(&settings);
        assert_eq!(image_folder_page_count(&book, &options).unwrap(), Some(0));
        std::fs::write(book.join("clip.mp4"), b"video").unwrap();
        assert_eq!(image_folder_page_count(&book, &options).unwrap(), Some(1));
    }

    #[test]
    fn compiled_location_changes_fingerprint_and_scan_snapshot() {
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(PathBuf::from("shelf-a"));
        let first = image_folder_page_count_options(&settings);
        let policy = FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache"));
        settings.book_root = Some(PathBuf::from("shelf-b"));
        let second = image_folder_page_count_options(&settings);
        assert_ne!(first.fingerprint, second.fingerprint);
        assert_ne!(first.books_root, second.books_root);
        assert_ne!(
            policy,
            FolderScanPolicy::capture(&settings, false, None, PathBuf::from("cache"))
        );
        assert_eq!(
            second.fingerprint,
            image_folder_page_count_options(&settings).fingerprint
        );
        settings.book_root = None;
        assert_ne!(
            second.fingerprint,
            image_folder_page_count_options(&settings).fingerprint
        );
    }

    #[test]
    fn image_folder_page_count_rejects_empty_mixed_and_nested_folders() {
        let empty = tempfile::TempDir::new().unwrap();
        assert_eq!(
            image_folder_page_count(empty.path(), &options(false)).unwrap(),
            None
        );

        let mixed = tempfile::TempDir::new().unwrap();
        std::fs::write(mixed.path().join("001.jpg"), b"image").unwrap();
        std::fs::write(mixed.path().join("clip.mp4"), b"video").unwrap();
        assert_eq!(
            image_folder_page_count(mixed.path(), &options(false)).unwrap(),
            None
        );

        let nested = tempfile::TempDir::new().unwrap();
        std::fs::write(nested.path().join("001.jpg"), b"image").unwrap();
        std::fs::create_dir(nested.path().join("chapter-2")).unwrap();
        assert_eq!(
            image_folder_page_count(nested.path(), &options(false)).unwrap(),
            None
        );
    }

    #[test]
    fn editor_folder_page_count_and_priority() {
        let temp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        for name in ["cover.png", "cover.psd", "page.psd"] {
            std::fs::write(temp.path().join(name), b"data").unwrap();
        }
        assert_eq!(
            image_folder_page_count(temp.path(), &options(false)).unwrap(),
            Some(3)
        );
        assert_eq!(
            image_folder_page_count(temp.path(), &options(true)).unwrap(),
            Some(2)
        );
        let mut scan =
            scan_directory_with_convertible_archives(temp.path(), true, true, false).unwrap();
        filter_image_ext_duplicates(
            &mut scan.all_media,
            &crate::settings::default_image_ext_priority(),
        );
        assert!(
            scan.all_media
                .iter()
                .any(|entry| entry.path.ends_with("cover.png"))
        );
        assert!(
            scan.all_media
                .iter()
                .any(|entry| entry.path.ends_with("page.psd"))
        );
        assert!(
            !scan
                .all_media
                .iter()
                .any(|entry| entry.path.ends_with("cover.psd"))
        );
    }
    #[test]
    fn editor_scanned_media_sidecar_support() {
        for supported in [false, true] {
            crate::susie_loader::with_editor_test_support(supported, || {
                for (kind, ext) in [(ScanMediaKind::Audio, "mp3"), (ScanMediaKind::Video, "mp4")] {
                    let source = PathBuf::from(format!("album/x.{ext}"));
                    let media = [
                        ScannedMediaEntry {
                            path: source.clone(),
                            kind,
                            mtime: 1,
                            file_size: 5,
                            sort_meta: crate::settings::ListingSortMetadata::new(1, Some(5)),
                        },
                        ScannedMediaEntry {
                            path: source.with_extension("psd"),
                            kind: ScanMediaKind::Image,
                            mtime: 1,
                            file_size: 5,
                            sort_meta: crate::settings::ListingSortMetadata::new(1, Some(5)),
                        },
                    ];
                    assert_eq!(
                        discover_scanned_video_sidecars(&media).len(),
                        usize::from(supported)
                    );
                }
            });
        }
    }

    #[test]
    fn image_folder_page_count_uses_the_same_duplicate_rule_as_the_grid() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("001.jpg"), b"jpg").unwrap();
        std::fs::write(temp.path().join("001.png"), b"png").unwrap();
        std::fs::write(temp.path().join("002.jpg"), b"jpg").unwrap();

        assert_eq!(
            image_folder_page_count(temp.path(), &options(false)).unwrap(),
            Some(3)
        );
        assert_eq!(
            image_folder_page_count(temp.path(), &options(true)).unwrap(),
            Some(2)
        );
    }

    #[test]
    fn omitted_counts_reuse_scan_results_and_separate_system_files() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("001.jpg"), b"jpg").unwrap();
        std::fs::write(temp.path().join("001.png"), b"png").unwrap();
        std::fs::write(temp.path().join("notes.txt"), b"text").unwrap();
        std::fs::write(temp.path().join("state"), b"extensionless").unwrap();
        std::fs::write(temp.path().join("._finder.jpg"), b"apple double").unwrap();
        std::fs::write(temp.path().join("Thumbs.db"), b"explorer cache").unwrap();
        std::fs::write(temp.path().join("desktop.ini"), b"explorer view").unwrap();

        // 内訳はこの既存 read_dir の結果から導出する。件数取得専用の再走査 API は持たない。
        let mut scan =
            scan_directory_with_convertible_archives(temp.path(), true, true, false).unwrap();
        scan.omitted.record_removed(filter_image_ext_duplicates(
            &mut scan.all_media,
            &["png".to_owned(), "jpg".to_owned()],
        ));

        assert_eq!(scan.omitted.counts.same_name, 1);
        assert_eq!(scan.omitted.counts.hidden, 0);
        assert_eq!(scan.omitted.counts.unsupported, 2, "notes.txt と拡張子なし");
        assert_eq!(
            scan.omitted.counts.system, 3,
            "AppleDouble / Thumbs.db / desktop.ini"
        );
        // 利用者のファイルは種類を問わず数え、OS 由来の 3 件だけを主数字から外す。
        assert_eq!(scan.omitted.counts.primary_count(), 3);
        assert_eq!(scan.all_media.len(), 1);
        scan.omitted.assert_consistent();
        let names = |reason| {
            let mut names = scan
                .omitted
                .entries
                .iter()
                .filter(|entry| entry.reason == reason)
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        assert_eq!(names(OmittedReason::ImagePriority), ["001.jpg"]);
        assert_eq!(names(OmittedReason::Unsupported), ["notes.txt", "state"]);
        assert_eq!(
            names(OmittedReason::System),
            ["._finder.jpg", "Thumbs.db", "desktop.ini"]
        );
    }

    #[test]
    fn materialized_listing_reports_scan_and_same_name_omissions_together() {
        // チップの数字は走査時の除外と同名 filter の両方から出る。両方を見られるのは
        // `materialize_local_folder_listing` だけなので、集計もここが持つ。呼び出し側で
        // 数え直すと本体一覧と remote 一覧で違う数字が出る (v2.12.0 取り込み時の実害)。
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("001.jpg"), b"jpg").unwrap();
        std::fs::write(temp.path().join("001.png"), b"png").unwrap();
        std::fs::write(temp.path().join("notes.txt"), b"text").unwrap();
        std::fs::write(temp.path().join("Thumbs.db"), b"explorer cache").unwrap();

        let scan =
            scan_directory_with_convertible_archives(temp.path(), true, true, false).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.skip_duplicate_images = true;
        settings.image_ext_priority = vec!["png".to_owned(), "jpg".to_owned()];

        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );

        assert_eq!(
            listing.omitted.counts.same_name, 1,
            "001.jpg が png に負ける"
        );
        assert_eq!(listing.omitted.counts.ignored_archive, 0);
        assert_eq!(listing.omitted.counts.unsupported, 1, "notes.txt");
        assert_eq!(listing.omitted.counts.system, 1, "Thumbs.db");
        assert_eq!(listing.items.len(), 1, "残るのは 001.png だけ");
        listing.omitted.assert_consistent();
    }

    #[test]
    fn rating_order_reads_survivors_once_and_failure_uses_name_order() {
        use crate::rating_sort::{
            ListingOrderRequest, RatingSortDirection, RatingSortSpec, RatingSortUnratedPosition,
        };
        let temp = tempfile::TempDir::new().unwrap();
        let db = crate::rating_db::RatingDb::open_at(temp.path().join("ratings.db")).unwrap();
        let path = |name: &str| temp.path().join(name);
        let key = |name: &str| crate::adjustment_db::normalize_path(&path(name));
        db.set_user_rating(&key("z.jpg"), 5, None).unwrap();
        db.set_user_rating(&key("a.jpg"), 4, None).unwrap();
        let scan = || ScannedDir {
            folder_order_inventory: Default::default(),
            folder_order_input: Default::default(),
            duration_facts: None,
            page_count_facts: None,
            precise_stamps: Default::default(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders: Vec::new(),
            all_media: ["a.jpg", "z.jpg", "x.jpg", "x.png"]
                .into_iter()
                .map(|name| ScannedMediaEntry {
                    path: path(name),
                    kind: ScanMediaKind::Image,
                    mtime: 0,
                    file_size: 1,
                    sort_meta: crate::settings::ListingSortMetadata::new(0, Some(1)),
                })
                .collect(),
            omitted: OmittedFolderEntries::default(),
            auxiliary_media: Default::default(),
        };
        let mut settings = crate::settings::Settings::default();
        settings.skip_duplicate_images = true;
        settings.image_ext_priority = vec!["png".into(), "jpg".into()];
        let request = ListingOrderRequest::Rating(RatingSortSpec {
            direction: RatingSortDirection::Desc,
            unrated_position: RatingSortUnratedPosition::BelowAll,
        });
        let mut reads = 0;
        let listing = materialize_local_folder_listing_with_order(
            temp.path(),
            scan(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            request,
            |keys| {
                reads += 1;
                assert_eq!(keys.len(), 3, "excluded x.jpg must not be requested");
                assert!(!keys.contains(&key("x.jpg")));
                db.get_many_complete(keys, 7)
                    .map_err(|error| error.to_string())
            },
        );
        assert_eq!(reads, 1);
        assert_eq!(
            listing
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["z.jpg", "a.jpg", "x.png"]
        );
        let FolderRatingOrder::Prepared {
            cache,
            write_generation,
            ..
        } = listing.rating_order
        else {
            panic!("complete facts expected")
        };
        assert_eq!(write_generation, 7);
        assert_eq!(cache, [(0, 5), (1, 4), (2, 0)].into());

        let failed = materialize_local_folder_listing_with_order(
            temp.path(),
            scan(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            request,
            |_| Err("injected".into()),
        );
        assert!(matches!(failed.rating_order, FolderRatingOrder::Failed));
        assert_eq!(
            failed
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a.jpg", "x.png", "z.jpg"]
        );
    }

    #[test]
    fn unsupported_files_are_counted_but_system_files_are_not() {
        let counts = OmittedFolderEntryCounts {
            file_type: 0,
            same_name: 0,
            hidden: 0,
            ignored_archive: 0,
            ignored_epub: 0,
            unsupported: 5,
            system: 0,
        };
        assert_eq!(
            counts.primary_count(),
            5,
            "見えていない実ファイルは対象外拡張子でも数える"
        );

        let system_only = OmittedFolderEntryCounts {
            file_type: 0,
            same_name: 0,
            hidden: 0,
            ignored_archive: 0,
            ignored_epub: 0,
            unsupported: 0,
            system: 7,
        };
        assert_eq!(
            system_only.primary_count(),
            0,
            "Thumbs.db だけのフォルダでチップを点けない"
        );
    }

    #[test]
    fn materialized_size_sort_keeps_real_zero_known_and_display_unknown_legacy_meta() {
        let media = |name: &str, file_size: i64, known: bool| ScannedMediaEntry {
            path: PathBuf::from(format!(r"C:\sizes\{name}")),
            kind: ScanMediaKind::Image,
            mtime: 7,
            file_size,
            sort_meta: crate::settings::ListingSortMetadata::new(7, known.then_some(file_size)),
        };
        let scan = || ScannedDir {
            folder_order_inventory: Default::default(),
            folder_order_input: Default::default(),
            duration_facts: None,
            page_count_facts: None,
            precise_stamps: Default::default(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders: vec![ScannedFolderEntry {
                item: GridItem::Folder(PathBuf::from(r"C:\sizes\child")),
                display_meta: Some((7, 0)),
                sort_meta: crate::settings::ListingSortMetadata::new(7, None),
            }],
            all_media: vec![
                media("unknown.jpg", 0, false),
                media("ten.jpg", 10, true),
                media("zero.jpg", 0, true),
            ],
            omitted: OmittedFolderEntries::default(),
            auxiliary_media: Default::default(),
        };
        let mut settings = crate::settings::Settings::default();
        settings.sort_order = crate::settings::SortOrder::SizeAsc;
        let listing = materialize_local_folder_listing(
            std::path::Path::new(r"C:\sizes"),
            scan(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        let image_names = listing
            .items
            .iter()
            .filter_map(|item| match item {
                GridItem::Image(path) => path.file_name()?.to_str().map(str::to_owned),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(image_names, ["zero.jpg", "ten.jpg", "unknown.jpg"]);
        let unknown_index = listing
            .items
            .iter()
            .position(|item| item.name().as_ref() == "unknown.jpg")
            .unwrap();
        assert_eq!(listing.metas[unknown_index], Some((7, 0)));

        settings.sort_order = crate::settings::SortOrder::SizeDesc;
        let listing = materialize_local_folder_listing(
            std::path::Path::new(r"C:\sizes"),
            scan(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        let image_names = listing
            .items
            .iter()
            .filter_map(|item| match item {
                GridItem::Image(path) => path.file_name()?.to_str().map(str::to_owned),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(image_names, ["ten.jpg", "zero.jpg", "unknown.jpg"]);
    }

    #[test]
    fn ignored_archive_reclassification_preserves_the_primary_total() {
        let counts = OmittedFolderEntryCounts {
            file_type: 0,
            same_name: 3,
            hidden: 2,
            ignored_archive: 4,
            ignored_epub: 0,
            unsupported: 1,
            system: 7,
        };
        let before_reclassification = counts
            .same_name
            .saturating_add(counts.hidden)
            .saturating_add(counts.unsupported.saturating_add(counts.ignored_archive));
        let current_breakdown_sum = counts
            .same_name
            .saturating_add(counts.hidden)
            .saturating_add(counts.ignored_archive)
            .saturating_add(counts.unsupported);

        assert_eq!(counts.primary_count(), 10);
        assert_eq!(
            counts.primary_count(),
            before_reclassification,
            "旧 unsupported に含まれていた書庫を分離しても主数字は変えない"
        );
        assert_eq!(
            counts.primary_count(),
            current_breakdown_sum,
            "主数字は現在の主内訳の和と一致する"
        );
    }

    #[test]
    fn system_metadata_names_are_matched_case_insensitively() {
        for name in [
            "thumbs.db",
            "Thumbs.db",
            "DESKTOP.INI",
            ".DS_Store",
            "._img.jpg",
        ] {
            assert!(is_system_metadata_name(name), "{name} should be system");
        }
        for name in ["notes.txt", "001.jpg", "thumbs.jpg", "my_desktop.ini.txt"] {
            assert!(
                !is_system_metadata_name(name),
                "{name} should not be system"
            );
        }
    }

    #[test]
    fn video_image_filter_returns_the_actual_folded_difference() {
        let mut media = vec![
            ScannedMediaEntry {
                path: PathBuf::from(r"C:\media\clip.mp4"),
                kind: ScanMediaKind::Video,
                mtime: 0,
                file_size: 0,
                sort_meta: crate::settings::ListingSortMetadata::new(0, Some(0)),
            },
            ScannedMediaEntry {
                path: PathBuf::from(r"C:\media\clip.jpg"),
                kind: ScanMediaKind::Image,
                mtime: 0,
                file_size: 0,
                sort_meta: crate::settings::ListingSortMetadata::new(0, Some(0)),
            },
            ScannedMediaEntry {
                path: PathBuf::from(r"C:\media\other.jpg"),
                kind: ScanMediaKind::Image,
                mtime: 0,
                file_size: 0,
                sort_meta: crate::settings::ListingSortMetadata::new(0, Some(0)),
            },
        ];

        let filtered = filter_video_image_duplicates(&mut media, false);

        assert_eq!(filtered.omitted.len(), 1);
        assert!(filtered.sidecars.is_empty());
        assert_eq!(media.len(), 2);
    }

    #[test]
    fn aggregate_video_sidecars_are_full_path_scoped_and_cancel_atomically() {
        let temp = tempfile::TempDir::new().unwrap();
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        let left_video = left.join("same.mp4");
        let right_video = right.join("same.mp4");
        let left_image = left.join("same.jpg");
        let right_image = right.join("same.jpg");
        for path in [&left_video, &right_video, &left_image, &right_image] {
            std::fs::write(path, b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.skip_image_if_video_exists = true;
        settings.video_thumb_use_sidecar_image = true;

        let found = discover_aggregate_video_sidecars_while(
            &settings,
            &[left_video.clone(), right_video.clone()],
            64,
            || true,
        )
        .unwrap();
        assert_eq!(found.scanned_parents, 2);
        assert_eq!(found.skipped_parents, 0);
        assert_eq!(
            found
                .by_video_path
                .get(&crate::path_key::normalize_keep_drive(&left_video)),
            Some(&left_image)
        );
        assert_eq!(
            found
                .by_video_path
                .get(&crate::path_key::normalize_keep_drive(&right_video)),
            Some(&right_image)
        );
        assert!(!found.by_video_path.contains_key("same"));

        let mut polls = 0;
        assert!(
            discover_aggregate_video_sidecars_while(
                &settings,
                &[left_video, right_video],
                64,
                || {
                    polls += 1;
                    polls < 2
                },
            )
            .is_none(),
            "cancelled discovery must not publish a partial source map"
        );
    }

    #[test]
    fn image_folder_page_count_propagates_scan_errors() {
        let temp = tempfile::TempDir::new().unwrap();
        let missing = temp.path().join("missing");
        assert!(image_folder_page_count(&missing, &options(false)).is_err());
    }

    #[test]
    fn directory_scan_discards_partial_result_after_entry_error() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("001.jpg"), b"image").unwrap();
        let first_entry = std::fs::read_dir(temp.path())
            .unwrap()
            .next()
            .expect("fixture entry")
            .unwrap();
        let entries = vec![
            Ok(first_entry),
            Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "simulated FindNextFile failure",
            )),
        ];

        let error = match scan_directory_entries(
            entries,
            FolderFilenamePolicy { compiled: false },
            true,
            true,
            false,
            &Default::default(),
            None,
        ) {
            Ok(_) => panic!("a partial directory snapshot must not be published"),
            Err(error) => error,
        };

        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
    }

    #[test]
    fn page_count_fingerprint_changes_with_susie_enablement() {
        let mut disabled = crate::settings::Settings::default();
        disabled.susie_enabled = false;
        let mut enabled = disabled.clone();
        enabled.susie_enabled = true;

        assert_ne!(
            image_page_recognition_fingerprint(&disabled),
            image_page_recognition_fingerprint(&enabled)
        );
    }

    #[test]
    fn image_ext_priority_completion_changes_page_count_fingerprint_only_once() {
        let mut settings = crate::settings::Settings::default();
        settings.susie_enabled = false;
        settings.image_ext_priority.truncate(27);
        let old = image_page_recognition_fingerprint(&settings);
        crate::settings::apply_load_time_migrations(&mut settings);
        let completed = image_page_recognition_fingerprint(&settings);
        assert_ne!(old, completed);
        crate::settings::apply_load_time_migrations(&mut settings);
        assert_eq!(completed, image_page_recognition_fingerprint(&settings));
    }

    #[test]
    fn native_raw_addition_invalidates_page_counts_with_already_complete_priorities() {
        use crate::catalog::{CatalogDb, ContainerPageKind, ContainerPageMeta};

        let mut settings = crate::settings::Settings::default();
        settings.susie_enabled = false;
        let saved_priority = settings.image_ext_priority.clone();
        assert!(!crate::settings::normalize_image_ext_priority(
            &mut settings.image_ext_priority
        ));
        crate::settings::apply_load_time_migrations(&mut settings);
        assert_eq!(settings.image_ext_priority, saved_priority);

        // Model format support before the eight RAW additions, keeping every setting unchanged.
        let added_raw = ["crw", "srw", "3fr", "erf", "kdc", "dcr", "mrw", "mos"];
        let released_native: Vec<_> = crate::folder_tree::SUPPORTED_EXTENSIONS
            .iter()
            .copied()
            .filter(|extension| !added_raw.contains(extension))
            .collect();
        let old_fingerprint =
            image_page_recognition_fingerprint_with_native_extensions(&settings, &released_native);
        let options = image_folder_page_count_options(&settings);
        assert_ne!(old_fingerprint, options.fingerprint);

        let temp = tempfile::TempDir::new().unwrap();
        let catalog = CatalogDb::open(&temp.path().join("cache"), temp.path()).unwrap();
        let kind = ContainerPageKind::Folder;
        // Keep the source identity unchanged: only native recognition changed across the upgrade.
        for (name, stale_count, expected_count) in [("raw-only", None, 1), ("pictures", Some(1), 2)]
        {
            let folder = temp.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("001.crw"), b"not decoded during scan").unwrap();
            if stale_count.is_some() {
                std::fs::write(folder.join("002.jpg"), b"not decoded during scan").unwrap();
            }
            catalog
                .set_container_page_meta(name, kind, 200, 0, old_fingerprint, stale_count)
                .unwrap();
            assert_eq!(
                catalog
                    .get_container_page_meta(name, kind, 200, 0, old_fingerprint)
                    .unwrap(),
                Some(ContainerPageMeta {
                    page_count: stale_count
                })
            );
            assert_eq!(
                catalog
                    .get_container_page_meta(name, kind, 200, 0, options.fingerprint)
                    .unwrap(),
                None
            );
            assert_eq!(
                image_folder_page_count(&folder, &options).unwrap(),
                Some(expected_count)
            );
        }
        assert_eq!(settings.image_ext_priority, saved_priority);
    }

    #[test]
    fn audio_and_video_sidecars_share_all_four_released_flag_combinations() {
        let temp = tempfile::tempdir().unwrap();
        for name in ["Song.MP3", "song.flac", "song.mp4", "song.jpg", "SONG.png"] {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        for skip in [false, true] {
            for use_sidecar in [false, true] {
                let mut settings = crate::settings::Settings::default();
                settings.skip_image_if_video_exists = skip;
                settings.video_thumb_use_sidecar_image = use_sidecar;
                settings.skip_duplicate_images = false;
                settings.sort_order = crate::settings::SortOrder::FileName;
                let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
                let listing = materialize_local_folder_listing(
                    temp.path(),
                    scan,
                    &settings,
                    crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                );
                assert_eq!(
                    listing
                        .items
                        .iter()
                        .filter(|item| matches!(item, GridItem::Audio(_)))
                        .count(),
                    2,
                );
                assert_eq!(
                    listing
                        .items
                        .iter()
                        .filter(|item| matches!(item, GridItem::Video(_)))
                        .count(),
                    1,
                );
                assert_eq!(
                    listing
                        .items
                        .iter()
                        .filter(|item| matches!(item, GridItem::Image(_)))
                        .count(),
                    if skip { 0 } else { 2 },
                );
                assert_eq!(listing.omitted.counts.same_name, if skip { 2 } else { 0 });
                if skip && use_sidecar {
                    assert_eq!(listing.video_thumb_overrides.len(), 6);
                    let selected = listing
                        .video_thumb_overrides
                        .iter()
                        .map(|(source, image)| {
                            (crate::path_key::normalize_keep_drive(source), image)
                        })
                        .collect::<std::collections::HashMap<_, _>>();
                    let video = selected
                        [&crate::path_key::normalize_keep_drive(&temp.path().join("song.mp4"))];
                    assert_eq!(
                        selected
                            [&crate::path_key::normalize_keep_drive(&temp.path().join("Song.MP3"))],
                        video,
                    );
                    assert_eq!(
                        selected[&crate::path_key::normalize_keep_drive(
                            &temp.path().join("song.flac")
                        )],
                        video,
                    );
                } else {
                    assert!(listing.video_thumb_overrides.is_empty());
                }
            }
        }
    }

    #[test]
    fn audio_sidecar_candidates_keep_video_order_and_last_candidate_adoption() {
        let root = std::path::Path::new(r"C:\same-parent");
        let entry = |name: &str, kind| ScannedMediaEntry {
            path: root.join(name),
            kind,
            mtime: 0,
            file_size: 1,
            sort_meta: crate::settings::ListingSortMetadata::new(0, Some(1)),
        };
        for candidates in [["song.jpg", "song.png"], ["song.png", "song.jpg"]] {
            let mut media = vec![
                entry("song.mp4", ScanMediaKind::Video),
                entry("song.mp3", ScanMediaKind::Audio),
                entry("song.flac", ScanMediaKind::Audio),
                entry(candidates[0], ScanMediaKind::Image),
                entry(candidates[1], ScanMediaKind::Image),
            ];
            let filtered = filter_video_image_duplicates(&mut media, true);
            let selected = filtered
                .sidecars
                .into_iter()
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(filtered.omitted.len(), 2);
            assert_eq!(media.len(), 3);
            for source in ["song.mp4", "song.mp3", "song.flac"] {
                assert_eq!(
                    selected.get(&root.join(source)),
                    Some(&root.join(candidates[1]))
                );
            }
        }
    }

    #[test]
    fn aggregate_audio_sidecars_are_full_path_scoped_and_video_parents_keep_priority() {
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        let left_audio = left.join("same.mp3");
        let right_audio = right.join("same.FLAC");
        let right_video = right.join("same.mp4");
        let left_image = left.join("same.jpg");
        let right_image = right.join("same.png");
        for path in [
            &left_audio,
            &right_audio,
            &right_video,
            &left_image,
            &right_image,
        ] {
            std::fs::write(path, b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.skip_image_if_video_exists = true;
        settings.video_thumb_use_sidecar_image = true;
        // The audio parent appears first in the request, yet the released video budget wins.
        let sources = [left_audio.clone(), right_audio.clone(), right_video.clone()];
        let complete =
            discover_aggregate_video_sidecars_while(&settings, &sources, 64, || true).unwrap();
        assert_eq!(complete.by_video_path.len(), 3);
        assert_eq!(
            complete
                .by_video_path
                .get(&crate::path_key::normalize_keep_drive(&left_audio)),
            Some(&left_image),
        );
        for source in [&right_audio, &right_video] {
            assert_eq!(
                complete
                    .by_video_path
                    .get(&crate::path_key::normalize_keep_drive(source)),
                Some(&right_image),
            );
        }
        let capped =
            discover_aggregate_video_sidecars_while(&settings, &sources, 1, || true).unwrap();
        assert_eq!(capped.scanned_parents, 1);
        assert_eq!(capped.skipped_parents, 1);
        assert_eq!(capped.by_video_path.len(), 2);
        assert!(
            !capped
                .by_video_path
                .contains_key(&crate::path_key::normalize_keep_drive(&left_audio))
        );

        let mut polls = 0;
        assert!(
            discover_aggregate_video_sidecars_while(&settings, &sources, 64, || {
                polls += 1;
                polls < 5
            })
            .is_none()
        );
        assert_eq!(
            polls, 5,
            "cancellation after the first parent discards partial provenance"
        );
    }

    #[test]
    fn auxiliary_candidates_keep_selected_sidecar_in_each_explicit_candidate_order() {
        for source_kind in [ScanMediaKind::Audio, ScanMediaKind::Video] {
            let source = PathBuf::from(if source_kind == ScanMediaKind::Audio {
                "album/song.mp3"
            } else {
                "album/song.mp4"
            });
            for extensions in [["jpg", "png"], ["png", "jpg"]] {
                let mut media = vec![ScannedMediaEntry {
                    path: source.clone(),
                    kind: source_kind,
                    mtime: 1,
                    file_size: 5,
                    sort_meta: crate::settings::ListingSortMetadata::new(1, Some(5)),
                }];
                media.extend(extensions.iter().map(|ext| ScannedMediaEntry {
                    path: source.with_extension(ext),
                    kind: ScanMediaKind::Image,
                    mtime: 1,
                    file_size: 5,
                    sort_meta: crate::settings::ListingSortMetadata::new(1, Some(5)),
                }));
                for hide_adopted in [false, true] {
                    let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
                    if hide_adopted {
                        policy.excluded_extensions.insert(extensions[1].into());
                    }
                    let selected =
                        AuxiliaryMediaCandidates::capture(&media, &policy, &Default::default())
                            .sidecars()
                            .into_iter()
                            .collect::<std::collections::HashMap<_, _>>();
                    assert_eq!(
                        selected.get(&source),
                        Some(&source.with_extension(extensions[1]))
                    );
                }
            }
        }
    }

    #[test]
    fn folder_keeps_selected_sidecar_when_only_its_image_kind_is_hidden() {
        use crate::settings::SortOrder;
        let temp = tempfile::tempdir().unwrap();
        for source_name in ["song.mp3", "movie.mp4"] {
            let source = temp.path().join(source_name);
            let jpg = source.with_extension("jpg");
            let png = source.with_extension("png");
            std::fs::write(&source, b"media").unwrap();
            std::fs::write(&jpg, b"jpg").unwrap();
            std::fs::write(&png, b"png-longer").unwrap();
            for (sort, adopted) in [
                (SortOrder::FileName, &png),
                (SortOrder::FileNameDesc, &jpg),
                (SortOrder::SizeAsc, &png),
                (SortOrder::SizeDesc, &jpg),
            ] {
                let mut settings = crate::settings::Settings::default();
                settings.sort_order = sort;
                settings.skip_image_if_video_exists = true;
                settings.video_thumb_use_sidecar_image = true;
                for hide_adopted in [false, true] {
                    if hide_adopted {
                        settings
                            .file_type_visibility
                            .excluded_extensions
                            .insert(adopted.extension().unwrap().to_str().unwrap().to_owned());
                    }
                    let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
                    let listing = materialize_local_folder_listing(
                        temp.path(),
                        scan,
                        &settings,
                        crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                    );
                    let selected = listing
                        .video_thumb_overrides
                        .into_iter()
                        .collect::<std::collections::HashMap<_, _>>();
                    assert_eq!(
                        selected.get(&source),
                        Some(adopted),
                        "{sort:?}, hidden={hide_adopted}"
                    );
                    assert!(listing.items.iter().any(|item| matches!(item,
                        GridItem::Audio(path) | GridItem::Video(path) if path == &source)));
                    assert!(
                        !listing
                            .items
                            .iter()
                            .any(|item| matches!(item, GridItem::Image(_)))
                    );
                }
            }
        }
    }

    #[test]
    fn visibility_hidden_images_remain_audio_sidecars_and_hidden_audio_keeps_prune_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let audio = temp.path().join("song.mp3");
        let image = temp.path().join("song.png");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(&image, b"sidecar").unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.skip_image_if_video_exists = true;
        settings.video_thumb_use_sidecar_image = true;
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert_eq!(
            scan.auxiliary_media
                .entries
                .iter()
                .filter(|entry| entry.kind == ScanMediaKind::Image)
                .count(),
            1
        );
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.items, vec![GridItem::Audio(audio.clone())]);
        assert_eq!(listing.video_thumb_overrides, vec![(audio.clone(), image)]);
        assert_eq!(listing.omitted.counts.file_type, 1);
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("mp3".into());
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert_eq!(
            scan.complete_embedded_art_inventory.as_ref().unwrap(),
            &std::collections::HashSet::from(["song.mp3".into()])
        );
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert!(listing.items.is_empty());
        assert!(listing.video_thumb_overrides.is_empty());
        assert_eq!(listing.omitted.counts.file_type, 2);
    }

    #[test]
    fn epub_cover_inventory_keeps_epub_before_ignore_and_same_name_pdf_filters() {
        let temp = tempfile::tempdir().unwrap();
        for name in ["Book.EPUB", "book.pdf", "song.mp3", "ignored.flac"] {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        std::fs::create_dir(temp.path().join("directory.epub")).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert_eq!(
            scan.complete_embedded_art_inventory.as_ref().unwrap(),
            &std::collections::HashSet::from(["book.epub".to_owned(), "song.mp3".to_owned()])
        );
    }

    #[test]
    fn complete_embedded_art_inventory_keeps_hidden_mp3_before_display_and_duplicate_filters() {
        let temp = tempfile::tempdir().unwrap();
        for name in [
            "Shown.MP3",
            ".hidden.mp3",
            "shown.mp4",
            "shown.jpg",
            "other.flac",
        ] {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        std::fs::create_dir(temp.path().join("directory.mp3")).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
            let wide = temp
                .path()
                .join(".hidden.mp3")
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect::<Vec<_>>();
            unsafe {
                SetFileAttributesW(windows::core::PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_HIDDEN)
            }
            .unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.show_hidden_files = false;
        settings.skip_image_if_video_exists = true;
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert_eq!(
            scan.complete_embedded_art_inventory.as_ref().unwrap(),
            &std::collections::HashSet::from(["shown.mp3".to_owned(), ".hidden.mp3".to_owned()]),
        );
        assert!(
            !scan
                .all_media
                .iter()
                .any(|entry| entry.path.file_name().unwrap() == ".hidden.mp3")
        );
        let inventory = scan.complete_embedded_art_inventory.clone();
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert!(listing.items.iter().any(
            |item| matches!(item, GridItem::Audio(path) if path.file_name().unwrap() == "Shown.MP3")
        ));
        assert!(
            !listing
                .items
                .iter()
                .any(|item| matches!(item, GridItem::Image(_)))
        );
        assert_eq!(
            inventory.unwrap().len(),
            2,
            "prune ownership is independent of visible rows"
        );
    }

    #[test]
    fn failed_or_canceled_directory_scans_never_supply_a_complete_embedded_art_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing");
        let fallback = scan_directory(&missing);
        assert!(fallback.complete_embedded_art_inventory.is_none());
        assert!(fallback.all_media.is_empty());
        assert!(
            scan_directory_with_settings(&missing, &crate::settings::Settings::default()).is_err()
        );

        std::fs::write(temp.path().join("song.mp3"), b"audio").unwrap();
        let entry = std::fs::read_dir(temp.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let interrupted = std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            "incomplete audio inventory",
        );
        assert!(
            scan_directory_entries(
                vec![Ok(entry), Err(interrupted)],
                FolderFilenamePolicy { compiled: false },
                true,
                true,
                false,
                &Default::default(),
                None
            )
            .is_err()
        );

        let cancel = std::sync::atomic::AtomicBool::new(true);
        let canceled = scan_directory_with_convertible_archives_cancel(
            temp.path(),
            true,
            true,
            false,
            Some(&cancel),
        );
        assert!(matches!(canceled, Err(error) if error.kind() == std::io::ErrorKind::Interrupted));
    }
}

#[cfg(test)]
mod file_type_visibility_tests {
    use super::*;
    use crate::file_type_visibility::FileTypeCategory;

    fn fixture(names: &[&str]) -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        for name in names {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        temp
    }

    #[test]
    fn compiled_book_reorder_from_listing_preserves_type_and_duplicate_omissions() {
        let names = ["0001_a.jpg", "0001_a.png", "0002_b.webp", "0003_c.png"];
        let temp = fixture(&names);
        for name in names {
            std::fs::write(temp.path().join(name), name.as_bytes()).unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(temp.path().parent().unwrap().to_path_buf());
        settings.skip_duplicate_images = true;
        settings.image_ext_priority = vec!["png".into(), "jpg".into()];
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("webp".into());
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.omitted.counts.file_type, 1);
        assert_eq!(listing.omitted.counts.same_name, 1);
        let mut paths = listing
            .items
            .into_iter()
            .map(|item| match item {
                GridItem::Image(path) => path,
                _ => panic!("expected image"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            vec![
                temp.path().join("0001_a.png"),
                temp.path().join("0003_c.png")
            ]
        );
        paths.reverse();
        let data = tempfile::tempdir().unwrap();
        let result =
            crate::books::flush_reorder_at(data.path(), temp.path().to_path_buf(), paths).unwrap();
        assert!(matches!(
            result,
            crate::books::BookOpResult::Reordered {
                count: 2,
                hidden_pages: 2,
                ..
            }
        ));
        let actual = std::fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.file_name().into_string().unwrap(),
                    std::fs::read(entry.path()).unwrap(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let expected = [
            ("0001_a.jpg", "0001_a.jpg"),
            ("0002_c.png", "0003_c.png"),
            ("0003_b.webp", "0002_b.webp"),
            ("0004_a.png", "0001_a.png"),
        ]
        .into_iter()
        .map(|(name, content)| (name.to_owned(), content.as_bytes().to_vec()))
        .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(actual, expected);
        let prefixes = actual
            .keys()
            .map(|name| &name[..4])
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(prefixes.len(), 4);
    }

    #[test]
    fn policy_precedes_same_name_winners_and_keeps_aligned_metadata() {
        let temp = fixture(&[
            "movie.mp4",
            "movie.jpg",
            "book.zip",
            "book.rar",
            "raw.cr2",
            "._page.jpg",
        ]);
        std::fs::create_dir(temp.path().join("passage.zip")).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.file_type_visibility.excluded_categories.extend([
            FileTypeCategory::Video,
            FileTypeCategory::Zip,
            FileTypeCategory::Raw,
        ]);
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert_eq!(scan.omitted.counts.file_type, 3);
        assert_eq!(scan.omitted.counts.system, 1);
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        let names = listing
            .items
            .iter()
            .map(|item| item.name().into_owned())
            .collect::<Vec<_>>();
        assert!(names.contains(&"movie.jpg".to_owned()));
        assert!(names.contains(&"book.rar".to_owned()));
        assert!(names.contains(&"passage.zip".to_owned()));
        assert_eq!(listing.items.len(), listing.metas.len());
        assert_eq!(listing.items.len(), listing.sort_metas.len());
        assert_eq!(listing.omitted.counts.file_type, 3);
        assert_eq!(listing.omitted.counts.same_name, 0);
        listing.omitted.assert_consistent();
        let excluded = listing
            .omitted
            .entries
            .iter()
            .filter(|entry| entry.reason == OmittedReason::FileType)
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(excluded, ["book.zip", "movie.mp4", "raw.cr2"]);
    }

    #[test]
    fn hidden_images_remain_video_sidecar_resources() {
        let temp = fixture(&["movie.mp4", "movie.jpg"]);
        let mut settings = crate::settings::Settings::default();
        settings.skip_image_if_video_exists = true;
        settings.video_thumb_use_sidecar_image = true;
        settings
            .file_type_visibility
            .excluded_categories
            .insert(FileTypeCategory::Image);
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.items.len(), 1);
        assert!(matches!(listing.items[0], GridItem::Video(_)));
        assert_eq!(listing.omitted.counts.file_type, 1);
        assert_eq!(listing.omitted.counts.same_name, 0);
        assert_eq!(
            listing.video_thumb_overrides,
            vec![(temp.path().join("movie.mp4"), temp.path().join("movie.jpg"))]
        );
    }

    #[test]
    fn visible_projection_controls_image_book_count_and_fingerprint() {
        let temp = fixture(&["page.jpg", "page.png", "clip.mp4", "book.zip"]);
        let mut settings = crate::settings::Settings::default();
        settings.skip_duplicate_images = true;
        let old = image_page_recognition_fingerprint(&settings);
        settings
            .file_type_visibility
            .excluded_categories
            .extend([FileTypeCategory::Video, FileTypeCategory::Zip]);
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        assert_ne!(old, image_page_recognition_fingerprint(&settings));
        assert_eq!(
            image_folder_page_count(temp.path(), &image_folder_page_count_options(&settings))
                .unwrap(),
            Some(1)
        );
        std::fs::create_dir(temp.path().join("child")).unwrap();
        assert_eq!(
            image_folder_page_count(temp.path(), &image_folder_page_count_options(&settings))
                .unwrap(),
            None
        );
        std::fs::remove_dir(temp.path().join("child")).unwrap();
        settings
            .file_type_visibility
            .excluded_categories
            .insert(FileTypeCategory::Image);
        assert_eq!(
            image_folder_page_count(temp.path(), &image_folder_page_count_options(&settings))
                .unwrap(),
            None
        );
    }

    #[test]
    fn hidden_upscaled_derivative_does_not_remove_visible_original() {
        let temp = fixture(&[
            "movie.mp4",
            "movie.miv.mkv",
            "movie.miv.json",
            "movie.jpg",
            "movie.png",
        ]);
        let mut settings = crate::settings::Settings::default();
        settings.skip_image_if_video_exists = true;
        settings.video_thumb_use_sidecar_image = true;
        let initial = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert!(
            !initial
                .all_media
                .iter()
                .any(|entry| entry.path == temp.path().join("movie.mp4")),
            "the JSON inventory must activate the shipped derivative-pair rule"
        );
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("mkv".into());
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        assert!(
            scan.all_media
                .iter()
                .any(|entry| entry.path == temp.path().join("movie.mp4"))
        );
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(
            listing.items,
            vec![GridItem::Video(temp.path().join("movie.mp4"))]
        );
        assert_eq!(
            listing
                .video_thumb_overrides
                .into_iter()
                .collect::<std::collections::HashMap<_, _>>()
                .get(&temp.path().join("movie.mp4")),
            Some(&temp.path().join("movie.png"))
        );
    }
}

#[cfg(test)]
mod section1375_row_tests {
    use super::*;
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};

    #[cfg(windows)]
    #[test]
    fn section1375_scan_record_and_delete_share_windows_separator_identity() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("spelling");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("page.png"), b"same-source").unwrap();
        let slash_folder = PathBuf::from(folder.to_string_lossy().replace('\\', "/"));
        let settings = crate::settings::Settings::default();
        let previous = materialize_local_folder_listing(
            &folder,
            scan_directory_with_settings(&slash_folder, &settings).unwrap(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        let current = materialize_local_folder_listing(
            &folder,
            scan_directory_with_settings(&folder, &settings).unwrap(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert!(current.row_record.same_remaining_rows(
            &previous.row_record,
            std::iter::empty(),
            &folder,
        ));
        let removed = slash_folder.join("page.png");
        std::fs::remove_file(&removed).unwrap();
        let empty = materialize_local_folder_listing(
            &folder,
            scan_directory_with_settings(&folder, &settings).unwrap(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert!(empty.row_record.same_remaining_rows(
            &previous.row_record,
            std::iter::once(&removed),
            &folder,
        ));
        assert_ne!(
            folder_scan_path_key(std::path::Path::new(r"C:\scope\page.png")),
            folder_scan_path_key(std::path::Path::new(r"D:\scope\page.png")),
        );
        assert_ne!(
            folder_scan_path_key(std::path::Path::new(r"C:\scope\page.png")),
            folder_scan_path_key(std::path::Path::new(r"C:\scope\Page.png")),
        );
    }

    #[test]
    fn section1375_scan_projection_keeps_one_physical_scope_after_filter_and_order() {
        let temp = tempfile::tempdir().unwrap();
        let settings = crate::settings::Settings {
            skip_duplicate_images: true,
            image_ext_priority: vec!["jpg".into(), "png".into()],
            ..Default::default()
        };
        let mut records = Vec::new();
        for name in ["a", "b"] {
            let folder = temp.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            std::fs::create_dir(folder.join("child")).unwrap();
            for file in ["z.jpg", "cover.jpg", "cover.png", "book.zip", "book.pdf"] {
                std::fs::write(folder.join(file), b"same-content").unwrap();
            }
            let scan = scan_directory_with_settings(&folder, &settings).unwrap();
            let listing = materialize_local_folder_listing(
                &folder,
                scan,
                &settings,
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            );
            assert_eq!(listing.omitted.counts.same_name, 1);
            assert_eq!(listing.row_record.rows.len(), 5);
            assert!(listing.row_record.known);
            assert!(
                listing
                    .row_record
                    .rows
                    .iter()
                    .all(|row| { row.parent_key == folder_scan_path_key(&folder) })
            );
            assert!(listing.row_record.same_remaining_rows(
                &listing.row_record,
                std::iter::empty(),
                &folder,
            ));
            records.push((folder, listing.row_record));
        }
        assert!(!records[0].1.same_remaining_rows(
            &records[1].1,
            std::iter::empty(),
            &records[0].0,
        ));
    }

    #[test]
    fn section1375_signature_precision_order_tail_and_unknown() {
        let root = std::path::Path::new(r"C:\section1375");
        let mut old = signature_tests::fixture(root);
        let path = old.all_media[0].path.clone();
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        old.precise_stamps
            .insert(folder_scan_path_key(&path), Some((t, 20)));
        let settings = crate::settings::Settings::default();
        let previous = materialize_local_folder_listing(
            root,
            old.clone_for_projection(),
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        )
        .row_record;
        let mut new = old.clone_for_projection();
        new.precise_stamps.insert(
            folder_scan_path_key(&path),
            Some((t + Duration::from_micros(1), 20)),
        );
        assert_eq!(
            signature_from_scan(&old),
            signature_from_scan(&new),
            "the legacy seconds signature stays unchanged; row records own precise comparison"
        );
        let current = materialize_local_folder_listing(
            root,
            new,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        )
        .row_record;
        assert!(!current.same_remaining_rows(&previous, std::iter::empty(), root));
        let mut rows = previous.rows.clone();
        rows.reverse();
        let changed_order = FolderRowRecord { rows, known: true };
        assert!(!changed_order.same_remaining_rows(&previous, std::iter::empty(), root));
        let mut unknown = old;
        unknown
            .precise_stamps
            .insert(folder_scan_path_key(&path), None);
        let current = materialize_local_folder_listing(
            root,
            unknown,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        )
        .row_record;
        assert!(!current.known);
        assert!(!current.same_remaining_rows(&current, std::iter::empty(), root));
    }

    #[test]
    fn section1375_large_10k_100k_projection_compare_delete_and_first_fork() {
        for count in [10_000, 100_000] {
            let root = std::path::Path::new(r"C:\section1375-large");
            let mut scan = signature_tests::fixture(root);
            scan.folders.clear();
            scan.all_media.clear();
            scan.all_media
                .extend((0..count).map(|index| ScannedMediaEntry {
                    path: root.join(format!("image-{index:06}.jpg")),
                    kind: ScanMediaKind::Image,
                    mtime: 10,
                    file_size: 20,
                    sort_meta: crate::settings::ListingSortMetadata::new(10, Some(20)),
                }));
            scan.precise_stamps
                .extend(scan.all_media.iter().map(|entry| {
                    (
                        folder_scan_path_key(&entry.path),
                        Some((SystemTime::UNIX_EPOCH + Duration::from_secs(10), 20)),
                    )
                }));
            let worker = std::thread::spawn(move || {
                let settings = crate::settings::Settings::default();
                let start = Instant::now();
                let projected = materialize_local_folder_listing(
                    root,
                    scan.clone_for_projection(),
                    &settings,
                    crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                );
                let projection_ms = start.elapsed().as_secs_f64() * 1000.0;
                let mut initial_record_samples = Vec::with_capacity(5);
                for _ in 0..5 {
                    let initial_start = Instant::now();
                    let initial = FolderRowRecord::from_projection(
                        root,
                        &projected.items,
                        &projected.metas,
                        &scan.precise_stamps,
                        &projected.video_thumb_overrides,
                    );
                    initial_record_samples.push(initial_start.elapsed().as_secs_f64() * 1000.0);
                    assert!(initial.known);
                    assert_eq!(initial.rows, projected.row_record.rows);
                }
                initial_record_samples.sort_by(f64::total_cmp);
                let initial_record_ms = initial_record_samples[2];
                let initial_record_max_ms = initial_record_samples[4];
                let previous = projected.row_record.clone();
                let start = Instant::now();
                assert!(previous.same_remaining_rows(&previous, std::iter::empty(), root));
                let compare_ms = start.elapsed().as_secs_f64() * 1000.0;
                let fork = Arc::clone(&previous);
                assert!(previous.same_remaining_rows(&fork, std::iter::empty(), root));
                for (label, variant) in [("tail", 0), ("all", 1), ("order", 2), ("unknown", 3)] {
                    let mut changed = FolderRowRecord {
                        rows: previous.rows.clone(),
                        known: true,
                    };
                    match variant {
                        0 => changed.rows.last_mut().unwrap().size += 1,
                        1 => changed.rows.iter_mut().for_each(|row| row.size += 1),
                        2 => changed.rows.reverse(),
                        _ => changed.known = false,
                    }
                    let start = Instant::now();
                    assert!(!changed.same_remaining_rows(&previous, std::iter::empty(), root));
                    eprintln!(
                        "section1375 rows={count} compare_{label}_ms={:.3}",
                        start.elapsed().as_secs_f64() * 1000.0
                    );
                }

                let removed = scan.all_media.last().unwrap().path.clone();
                scan.all_media.pop();
                let current = materialize_local_folder_listing(
                    root,
                    scan,
                    &settings,
                    crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                )
                .row_record;
                assert!(!current.same_remaining_rows(&previous, std::iter::empty(), root));
                assert!(current.same_remaining_rows(&previous, std::iter::once(&removed), root));
                eprintln!(
                    "section1375 rows={count} projection_ms={projection_ms:.3} initial_record_ms={initial_record_ms:.3} initial_record_max_ms={initial_record_max_ms:.3} samples=5 precise_stamp_entries={count} compare_ms={compare_ms:.3} scalar_record_bytes={} shared_fork=true",
                    previous.rows.capacity() * std::mem::size_of::<FolderScanRow>()
                );
                previous
            });
            let previous = worker.join().unwrap();
            let start = Instant::now();
            let fork = previous.clone();
            assert!(Arc::ptr_eq(&previous, &fork));
            eprintln!(
                "section1375 rows={count} ui_fork_enqueue_us={:.3}",
                start.elapsed().as_secs_f64() * 1_000_000.0
            );
        }
    }
}

#[cfg(test)]
mod section1375_scan_perf_tests {
    use super::*;
    #[test]
    fn section1375_large_physical_scan_10k_100k() {
        for count in [10_000, 100_000] {
            let temp = tempfile::tempdir().unwrap();
            for index in 0..count {
                std::fs::write(temp.path().join(format!("row-{index:06}.jpg")), b"x").unwrap();
            }
            let worker = std::thread::spawn(move || {
                let start = std::time::Instant::now();
                let scan = scan_directory_with_visibility_cancel(
                    temp.path(),
                    true,
                    true,
                    false,
                    &Default::default(),
                    None,
                )
                .unwrap();
                let scan_ms = start.elapsed().as_secs_f64() * 1000.0;
                let start = std::time::Instant::now();
                let listing = materialize_local_folder_listing(
                    temp.path(),
                    scan,
                    &Default::default(),
                    crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                );
                let projection_ms = start.elapsed().as_secs_f64() * 1000.0;
                assert_eq!(listing.items.len(), count);
                assert!(listing.row_record.known);
                eprintln!(
                    "section1375 physical_rows={count} scan_ms={scan_ms:.3} projection_record_ms={projection_ms:.3}"
                );
            });
            worker.join().unwrap();
        }
    }
}

#[cfg(test)]
mod page_count_listing_883_tests {
    use super::*;
    use crate::catalog::{ContainerPageCountFact, ContainerPageKind, PdfPageCountFact};
    use crate::settings::{ListingDuration, ListingPageCount, ListingSortMetadata, SortOrder};
    use std::path::Path;

    const FINGERPRINT: i64 = 77;
    const ROOT: &str = r"C:\page-count-883";

    fn item(name: &str) -> GridItem {
        let path = Path::new(ROOT).join(name);
        match name.rsplit('.').next().unwrap() {
            "zip" => GridItem::ZipFile(path),
            "pdf" | "epub" | "EPUB" => GridItem::PdfFile(path),
            "rar" => GridItem::ConvertibleArchive {
                path,
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            "7z" => GridItem::ConvertibleArchive {
                path,
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            },
            _ => GridItem::Folder(path),
        }
    }

    fn scan() -> ScannedDir {
        ScannedDir {
            folder_order_inventory: Default::default(),
            folder_order_input: Default::default(),
            duration_facts: None,
            page_count_facts: None,
            precise_stamps: Default::default(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders: [
                "memory.zip",
                "catalog.zip",
                "images",
                "ordinary",
                "book.rar",
                "book.pdf",
                "locked.pdf",
                "book.epub",
                "stale.zip",
                "unknown.zip",
                "unsupported.7z",
            ]
            .into_iter()
            .map(|name| {
                let item = item(name);
                let folder = matches!(&item, GridItem::Folder(_));
                ScannedFolderEntry {
                    item,
                    display_meta: Some((7, if folder { 0 } else { 10 })),
                    sort_meta: ListingSortMetadata::new(7, if folder { None } else { Some(10) }),
                }
            })
            .collect(),
            all_media: vec![ScannedMediaEntry {
                path: Path::new(ROOT).join("movie.mp4"),
                kind: ScanMediaKind::Video,
                mtime: 7,
                file_size: 10,
                sort_meta: ListingSortMetadata::new(7, Some(10)),
            }],
            omitted: Default::default(),
            auxiliary_media: Default::default(),
        }
    }

    fn facts() -> FolderPageCountFacts {
        let containers = [
            ("memory.zip", ContainerPageKind::Zip, 10, Some(99)),
            ("catalog.zip", ContainerPageKind::Zip, 10, Some(4)),
            ("images", ContainerPageKind::Folder, 0, Some(3)),
            ("ordinary", ContainerPageKind::Folder, 0, None),
            ("book.rar", ContainerPageKind::Archive, 10, Some(5)),
            ("stale.zip", ContainerPageKind::Zip, 11, Some(1)),
            ("unsupported.7z", ContainerPageKind::Archive, 10, Some(1)),
        ]
        .into_iter()
        .map(|(filename, kind, file_size, page_count)| {
            let row = ContainerPageCountFact {
                filename: filename.into(),
                kind: kind as i64,
                mtime: 7,
                file_size,
                fingerprint: FINGERPRINT,
                page_count,
            };
            ((row.filename.clone(), row.kind), row)
        })
        .collect();
        let pdfs = [
            ("book.pdf", false),
            ("locked.pdf", true),
            ("book.epub", false),
        ]
        .into_iter()
        .map(|(filename, password_required)| {
            let row = PdfPageCountFact {
                filename: filename.into(),
                mtime: 7,
                file_size: 10,
                page_count: 6,
                password_required,
            };
            (row.filename.clone(), row)
        })
        .collect();
        FolderPageCountFacts {
            fingerprint: FINGERPRINT,
            containers,
            pdfs,
        }
    }

    fn materialize(
        input: ScannedDir,
        fingerprint: i64,
        read_page: impl FnMut(&GridItem, (i64, i64)) -> Option<ListingPageCount>,
    ) -> MaterializedFolderListing {
        let mut settings = crate::settings::Settings::default();
        settings.skip_epub_if_pdf_exists = false;
        materialize_local_folder_listing_with_order_and_metadata(
            Path::new(ROOT),
            input,
            &settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::PageCountAsc),
            |_| panic!("page count must not read ratings"),
            |_, _| panic!("page count must not read duration"),
            fingerprint,
            read_page,
        )
    }

    #[test]
    fn page_count_883_facts_match_kind_stamp_and_fingerprint_but_exclude_epub_and_password_pdf() {
        let mut facts = facts();
        assert_eq!(
            facts.page_count_for(&item("images"), (7, 0)),
            Some(ListingPageCount::Known(3))
        );
        assert_eq!(
            facts.page_count_for(&item("ordinary"), (7, 0)),
            Some(ListingPageCount::Unavailable)
        );
        assert_eq!(
            facts.page_count_for(&item("catalog.zip"), (7, 10)),
            Some(ListingPageCount::Known(4))
        );
        assert_eq!(
            facts.page_count_for(&item("book.rar"), (7, 10)),
            Some(ListingPageCount::Known(5))
        );
        assert_eq!(
            facts.page_count_for(&item("book.pdf"), (7, 10)),
            Some(ListingPageCount::Known(6))
        );
        for name in [
            "locked.pdf",
            "book.epub",
            "unsupported.7z",
            "unknown.zip",
            "stale.zip",
        ] {
            assert_eq!(facts.page_count_for(&item(name), (7, 10)), None, "{name}");
        }
        for stamp in [(8, 0), (7, 10)] {
            assert_eq!(facts.page_count_for(&item("images"), stamp), None);
        }
        facts
            .containers
            .get_mut(&("catalog.zip".into(), ContainerPageKind::Zip as i64))
            .unwrap()
            .fingerprint += 1;
        assert_eq!(facts.page_count_for(&item("catalog.zip"), (7, 10)), None);
        assert_eq!(
            facts.page_count_for(
                &GridItem::Folder(Path::new(ROOT).join("catalog.zip")),
                (7, 10)
            ),
            None
        );
    }

    #[test]
    fn page_count_883_materialized_memory_facts_missing_and_worker_snapshot_agree() {
        let mut input = scan();
        input.page_count_facts = Some(facts());
        let mut memory = FolderListingMetadataSnapshot::default();
        for (name, value) in [
            ("memory.zip", ListingPageCount::Known(2)),
            ("catalog.zip", ListingPageCount::Missing),
            ("locked.pdf", ListingPageCount::Unavailable),
            ("book.epub", ListingPageCount::Known(1)),
        ] {
            memory.page_count.insert(
                (
                    crate::adjustment_db::normalize_path(&Path::new(ROOT).join(name)),
                    7,
                    10,
                ),
                value,
            );
        }
        memory.duration.insert(
            ("duration-kept".into(), 7, 10),
            ListingDuration::Known(1000),
        );
        let read = |memory: &FolderListingMetadataSnapshot, item: &GridItem, (mtime, size)| {
            let path = listing_page_count_path(item).unwrap();
            memory
                .page_count
                .get(&(crate::adjustment_db::normalize_path(path), mtime, size))
                .copied()
        };
        let ui = materialize(input.clone_for_projection(), FINGERPRINT, |path, stamp| {
            read(&memory, path, stamp)
        });
        let worker_memory = std::sync::Arc::new(memory);
        let worker = materialize(input, FINGERPRINT, |path, stamp| {
            read(&worker_memory, path, stamp)
        });
        assert_eq!(ui.items, worker.items);
        assert_eq!(ui.sort_metas, worker.sort_metas);
        assert_eq!(
            worker_memory.duration.values().next(),
            Some(&ListingDuration::Known(1000))
        );
        let names = ui
            .items
            .iter()
            .map(|row| row.name().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            &names[..6],
            [
                "book.epub",
                "memory.zip",
                "images",
                "catalog.zip",
                "book.rar",
                "book.pdf"
            ]
        );
        let values = ui
            .items
            .iter()
            .zip(ui.sort_metas.iter())
            .map(|(item, meta)| (item.name().into_owned(), *meta))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(values["memory.zip"].page_count, ListingPageCount::Known(2));
        assert_eq!(values["catalog.zip"].page_count, ListingPageCount::Known(4));
        assert_eq!(values["images"].page_count, ListingPageCount::Known(3));
        assert_eq!(
            values["images"].file_size, None,
            "page identity must not turn directory size into known zero"
        );
        assert_eq!(values["ordinary"].page_count, ListingPageCount::Unavailable);
        assert_eq!(
            values["locked.pdf"].page_count,
            ListingPageCount::Unavailable
        );
        for name in ["stale.zip", "unknown.zip", "unsupported.7z", "movie.mp4"] {
            assert_eq!(values[name].page_count, ListingPageCount::Missing, "{name}");
        }
    }

    #[test]
    fn page_count_883_materialized_stale_facts_and_absent_facts_use_only_memory() {
        for stale in [false, true] {
            let mut input = scan();
            if stale {
                input.page_count_facts = Some(facts());
            }
            let listing = materialize(input, FINGERPRINT + 1, |item, stamp| {
                let path = listing_page_count_path(item).unwrap();
                assert_eq!(stamp.0, 7);
                if path.file_name().unwrap() == "images" {
                    assert_eq!(stamp.1, 0);
                    Some(ListingPageCount::Known(2))
                } else {
                    None
                }
            });
            assert_eq!(listing.items[0].name(), "images");
            for (row, meta) in listing.items.iter().zip(&listing.sort_metas) {
                assert_eq!(
                    meta.page_count,
                    if row.name() == "images" {
                        ListingPageCount::Known(2)
                    } else {
                        ListingPageCount::Missing
                    }
                );
            }
        }
    }

    #[test]
    fn page_count_883_unavailable_memory_overrides_known_catalog_value() {
        let mut input = scan();
        input.page_count_facts = Some(facts());
        let listing = materialize(input, FINGERPRINT, |item, _| {
            let path = listing_page_count_path(item).unwrap();
            (path.file_name().unwrap() == "memory.zip").then_some(ListingPageCount::Unavailable)
        });
        let meta = listing
            .items
            .iter()
            .zip(&listing.sort_metas)
            .find(|(item, _)| item.name() == "memory.zip")
            .unwrap()
            .1;
        assert_eq!(meta.page_count, ListingPageCount::Unavailable);
    }

    #[test]
    fn page_count_883_real_folder_scan_matches_details_catalog_stamp_without_known_size() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        let images = root.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("one.jpg"), b"image").unwrap();
        std::fs::write(images.join("two.jpg"), b"image").unwrap();
        let settings = crate::settings::Settings::default();
        let options = image_folder_page_count_options(&settings);
        let mut input = scan_directory_with_settings(&root, &settings).unwrap();
        assert!(
            input.page_count_facts.is_none(),
            "synchronous scans do not open catalogs"
        );
        let entry = input
            .folders
            .iter()
            .find(|entry| entry.item == GridItem::Folder(images.clone()))
            .unwrap();
        let stamp = entry.display_meta.unwrap();
        assert_eq!(stamp.1, 0);
        assert_eq!(entry.sort_meta.file_size, None);
        let count = image_folder_page_count(&images, &options).unwrap();
        assert_eq!(count, Some(2));
        let cache = temp.path().join("cache");
        let writer = crate::catalog::CatalogDb::open(&cache, &root).unwrap();
        writer
            .set_container_page_meta(
                "images",
                ContainerPageKind::Folder,
                stamp.0,
                stamp.1,
                options.fingerprint,
                count,
            )
            .unwrap();
        collect_folder_listing_metadata_facts(
            &root,
            &mut input,
            &cache,
            false,
            Some(options.fingerprint),
        );
        let materialize = |input, from_memory: bool| {
            materialize_local_folder_listing_with_order_and_metadata(
                &root,
                input,
                &settings,
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                crate::rating_sort::ListingOrderRequest::Standard(SortOrder::PageCountAsc),
                |_| panic!("page order must not read ratings"),
                |_, _| panic!("page order must not read duration"),
                options.fingerprint,
                |item, received_stamp| {
                    assert_eq!(item, &GridItem::Folder(images.clone()));
                    assert_eq!(received_stamp, stamp);
                    from_memory.then_some(ListingPageCount::Known(2))
                },
            )
        };
        let memory = materialize(input.clone_for_projection(), true);
        let catalog = materialize(input, false);
        assert_eq!(memory.sort_metas, catalog.sort_metas);
        assert_eq!(catalog.sort_metas[0].page_count, ListingPageCount::Known(2));
        assert_eq!(catalog.sort_metas[0].file_size, None);
    }

    #[test]
    fn page_count_883_non_page_sorts_never_read_page_memory() {
        for sort in [
            SortOrder::FileName,
            SortOrder::SizeAsc,
            SortOrder::DurationAsc,
        ] {
            let mut input = scan();
            input.page_count_facts = Some(facts());
            let listing = materialize_local_folder_listing_with_order_and_metadata(
                Path::new(ROOT),
                input,
                &Default::default(),
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
                crate::rating_sort::ListingOrderRequest::Standard(sort),
                |_| panic!("these sorts must not read ratings"),
                |_, _| None,
                FINGERPRINT,
                |_, _| panic!("non-page sort must not read page count"),
            );
            assert!(
                listing
                    .sort_metas
                    .iter()
                    .all(|meta| meta.page_count == ListingPageCount::Missing)
            );
        }
    }

    #[test]
    fn page_count_883_catalog_collection_skips_unwanted_and_empty_and_missing_catalog_is_empty() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let folder = temp.path().join("books");
        let mut input = scan();
        collect_folder_listing_metadata_facts_with_open(&mut input, false, None, || {
            panic!("unwanted facts must not open a catalog")
        });
        assert!(input.page_count_facts.is_none());
        let mut empty = scan();
        empty.folders.clear();
        empty.all_media.clear();
        collect_folder_listing_metadata_facts_with_open(
            &mut empty,
            true,
            Some(FINGERPRINT),
            || panic!("empty inventory must not open a catalog"),
        );
        assert!(empty.duration_facts.is_none());
        assert!(empty.page_count_facts.is_none());
        collect_folder_listing_metadata_facts(
            &folder,
            &mut input,
            &cache,
            false,
            Some(FINGERPRINT),
        );
        let facts = input.page_count_facts.unwrap();
        assert!(facts.containers.is_empty() && facts.pdfs.is_empty());
        assert!(!cache.exists(), "read-only facts must not create a catalog");
    }

    #[test]
    fn page_count_883_duration_and_page_catalog_facts_share_exactly_one_open() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("books");
        std::fs::create_dir(&folder).unwrap();
        let movie = folder.join("movie.mp4");
        std::fs::write(&movie, b"media").unwrap();
        let (mtime, size) = crate::catalog::file_stamp(&std::fs::metadata(&movie).unwrap());
        let writer = crate::catalog::CatalogDb::open(temp.path(), &folder).unwrap();
        writer
            .set_container_page_meta(
                "images",
                ContainerPageKind::Folder,
                7,
                0,
                FINGERPRINT,
                Some(3),
            )
            .unwrap();
        writer.set_pdf_meta("book.pdf", 7, 10, 6, false).unwrap();
        assert!(
            writer
                .set_video_meta(
                    &movie,
                    "movie.mp4",
                    mtime,
                    size,
                    &crate::catalog::VideoMeta::Read {
                        duration_secs: Some(1.25),
                        dims: None,
                        codec: None,
                    },
                    &std::sync::atomic::AtomicBool::new(false)
                )
                .unwrap()
        );
        let mut input = scan();
        input.all_media[0].path = movie.clone();
        input.all_media[0].sort_meta = ListingSortMetadata::new(mtime, Some(size));
        let mut opens = 0;
        collect_folder_listing_metadata_facts_with_open(
            &mut input,
            true,
            Some(FINGERPRINT),
            || {
                opens += 1;
                crate::catalog::CatalogDb::open_existing_read_only(temp.path(), &folder)
            },
        );
        assert_eq!(opens, 1);
        assert_eq!(
            input
                .duration_facts
                .unwrap()
                .duration_for(&movie, ListingSortMetadata::new(mtime, Some(size))),
            Some(ListingDuration::Known(1250))
        );
        let facts = input.page_count_facts.unwrap();
        assert_eq!(
            facts.page_count_for(&item("images"), (7, 0)),
            Some(ListingPageCount::Known(3))
        );
        assert_eq!(
            facts.page_count_for(&item("book.pdf"), (7, 10)),
            Some(ListingPageCount::Known(6))
        );
    }
}

#[cfg(test)]
mod folder_manual_order_tests {
    use super::*;
    use crate::folder_order::{FolderOrderListingInput, FolderOrderRecord};
    use crate::settings::{GridDisplayOrder, GridItemDisplayKind, ListingSortMetadata, SortOrder};
    use std::collections::HashSet;
    use std::path::Path;

    fn read(active: bool, items: Vec<String>) -> FolderOrderListingInput {
        FolderOrderListingInput::from_read(Ok(Some(FolderOrderRecord {
            active,
            revision: 7,
            items,
        })))
    }
    fn names(listing: &MaterializedFolderListing) -> Vec<String> {
        listing
            .items
            .iter()
            .map(|item| item.name().into_owned())
            .collect()
    }

    #[test]
    fn section1911_inventory_precedes_internal_hidden_kind_and_duplicate_projection() {
        let temp = tempfile::tempdir().unwrap();
        let token = "a".repeat(64);
        let internal = format!(".miv-part-{token}.tmp");
        let files = [
            "same.jpg",
            "same.png",
            "notes.txt",
            "Thumbs.db",
            "._metadata.jpg",
            &internal,
        ];
        for name in files {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        std::fs::create_dir(temp.path().join("child")).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.skip_duplicate_images = true;
        settings.image_ext_priority = vec!["png".into(), "jpg".into()];
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let scan = scan_directory_with_settings(temp.path(), &settings).unwrap();
        let expected = files
            .into_iter()
            .chain(["child"])
            .map(|name| crate::folder_order::folder_key(&temp.path().join(name)))
            .collect::<HashSet<_>>();
        assert_eq!(scan.folder_order_inventory, expected);
        let clone = scan.clone_for_projection();
        assert_eq!(clone.folder_order_inventory, expected);
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan,
            &settings,
            FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.folder_order.inventory, expected);
        assert!(!listing.items.iter().any(|item| item.name() == internal));
        assert!(!listing.items.iter().any(|item| item.name() == "same.png"));
    }

    #[test]
    fn section1911_materialization_flat_order_crosses_default_four_and_unassigned_rows() {
        use GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        let root = Path::new(r"C:\manual");
        let key = |name: &str| crate::folder_order::folder_key(&root.join(name));
        let scan = || ScannedDir {
            folder_order_inventory: [
                "a-folder",
                "b.zip",
                "c.jpg",
                "d.mp4",
                "unknown-folder",
                "unknown.jpg",
            ]
            .into_iter()
            .map(key)
            .collect(),
            folder_order_input: Default::default(),
            duration_facts: None,
            page_count_facts: None,
            precise_stamps: Default::default(),
            reconcile: None,
            complete_embedded_art_inventory: None,
            folders: [
                GridItem::Folder(root.join("a-folder")),
                GridItem::ZipFile(root.join("b.zip")),
                GridItem::Folder(root.join("unknown-folder")),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, item)| ScannedFolderEntry {
                item,
                display_meta: Some((index as i64, index as i64 + 1)),
                sort_meta: ListingSortMetadata::new(index as i64, Some(index as i64 + 1)),
            })
            .collect(),
            all_media: [
                ("c.jpg", ScanMediaKind::Image),
                ("d.mp4", ScanMediaKind::Video),
                ("unknown.jpg", ScanMediaKind::Image),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (name, kind))| ScannedMediaEntry {
                path: root.join(name),
                kind,
                mtime: index as i64 + 10,
                file_size: index as i64 + 20,
                sort_meta: ListingSortMetadata::new(index as i64 + 10, Some(index as i64 + 20)),
            })
            .collect(),
            omitted: Default::default(),
            auxiliary_media: Default::default(),
        };
        for display in [
            GridDisplayOrder::default(),
            GridDisplayOrder::from_rows([
                vec![VideoAudio],
                vec![Image],
                vec![Archive],
                vec![Folder],
            ]),
            GridDisplayOrder::from_rows([vec![Folder], vec![], vec![], vec![]]),
        ] {
            let mut settings = crate::settings::Settings::default();
            settings.sort_order = SortOrder::FileName;
            settings.grid_display_order = display;
            settings.skip_image_if_video_exists = false;
            let baseline = materialize_local_folder_listing(
                root,
                scan(),
                &settings,
                FolderOrderListingInput::from_read(Ok(None)),
            );
            let expected_meta = baseline
                .items
                .iter()
                .zip(&baseline.metas)
                .zip(&baseline.sort_metas)
                .map(|((item, meta), sort_meta)| (item.name().into_owned(), (*meta, *sort_meta)))
                .collect::<std::collections::HashMap<_, _>>();
            // Display/cache stamps and typed sort metadata have separate contracts:
            // real folders retain their display stamp, but never have a sortable size.
            assert_eq!(
                expected_meta["a-folder"],
                (Some((0, 1)), ListingSortMetadata::new(0, None))
            );
            let base_unknown = names(&baseline)
                .into_iter()
                .filter(|name| name.starts_with("unknown"))
                .collect::<Vec<_>>();
            let listing = materialize_local_folder_listing(
                root,
                scan(),
                &settings,
                read(
                    true,
                    ["d.mp4", "a-folder", "c.jpg", "gone.jpg", "b.zip"]
                        .into_iter()
                        .map(key)
                        .collect(),
                ),
            );
            let mut expected = vec![
                "d.mp4".to_string(),
                "a-folder".into(),
                "c.jpg".into(),
                "b.zip".into(),
            ];
            expected.extend(base_unknown);
            assert_eq!(names(&listing), expected);
            settings.details_sort_key = crate::settings::DetailsSortKey::Name;
            let with_details_header = materialize_local_folder_listing(
                root,
                scan(),
                &settings,
                read(
                    true,
                    ["d.mp4", "a-folder", "c.jpg", "gone.jpg", "b.zip"]
                        .into_iter()
                        .map(key)
                        .collect(),
                ),
            );
            assert_eq!(names(&with_details_header), expected);
            assert_eq!(
                settings.details_sort_key,
                crate::settings::DetailsSortKey::Name
            );
            for projected in [&baseline, &listing, &with_details_header] {
                assert_eq!(projected.items.len(), expected_meta.len());
                assert_eq!(projected.items.len(), projected.metas.len());
                assert_eq!(projected.items.len(), projected.sort_metas.len());
                for ((item, meta), sort_meta) in projected
                    .items
                    .iter()
                    .zip(&projected.metas)
                    .zip(&projected.sort_metas)
                {
                    assert_eq!((*meta, *sort_meta), expected_meta[item.name().as_ref()]);
                }
            }
        }
    }

    #[test]
    fn section1911_manual_permutation_keeps_prepared_rating_cache_aligned() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("folder");
        std::fs::create_dir(&root).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            std::fs::write(root.join(name), b"fixture").unwrap();
        }
        let db = crate::rating_db::RatingDb::open_at(temp.path().join("ratings.db")).unwrap();
        let key = |name: &str| crate::adjustment_db::normalize_path(&root.join(name));
        db.set_user_rating(&key("a.jpg"), 1, None).unwrap();
        db.set_user_rating(&key("b.jpg"), 5, None).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.sort_order = SortOrder::RatingDesc;
        let input = read(
            true,
            ["a.jpg", "b.jpg"]
                .into_iter()
                .map(|name| crate::folder_order::folder_key(&root.join(name)))
                .collect(),
        );
        let listing = materialize_local_folder_listing_with_order(
            &root,
            scan_directory_with_settings(&root, &settings).unwrap(),
            &settings,
            input,
            crate::rating_sort::ListingOrderRequest::from_settings(&settings),
            |keys| {
                db.get_many_complete(keys, 7)
                    .map_err(|error| error.to_string())
            },
        );
        assert_eq!(names(&listing), ["a.jpg", "b.jpg"]);
        let FolderRatingOrder::Prepared { cache, .. } = listing.rating_order else {
            panic!("prepared ratings expected")
        };
        assert_eq!(cache, [(0, 1), (1, 5)].into());
    }

    #[test]
    fn section1911_book_policy_and_stack_suppress_manual_without_losing_active_record() {
        let temp = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg"] {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.sort_order = SortOrder::FileName;
        let input = read(
            true,
            ["b.jpg", "a.jpg"]
                .into_iter()
                .map(|name| crate::folder_order::folder_key(&temp.path().join(name)))
                .collect(),
        );
        let scan = || scan_directory_with_settings(temp.path(), &settings).unwrap();
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan(),
            &settings,
            input.clone().with_stack(true),
        );
        assert_eq!(names(&listing), ["a.jpg", "b.jpg"]);
        assert!(listing.folder_order.manual_active());
        assert!(!listing.folder_order.applies_to_physical_listing(
            &settings,
            temp.path(),
            &listing.items
        ));
        settings.auto_fullscreen_zip_pdf = true;
        settings.auto_fullscreen_image_folders = true;
        let listing = materialize_local_folder_listing(
            temp.path(),
            scan_directory_with_settings(temp.path(), &settings).unwrap(),
            &settings,
            input,
        );
        assert_eq!(names(&listing), ["a.jpg", "b.jpg"]);
        assert!(listing.folder_order.manual_active());
        assert!(!listing.folder_order.applies_to_physical_listing(
            &settings,
            temp.path(),
            &listing.items
        ));
    }
}

#[cfg(test)]
mod book_delete_staging_tests {
    use super::*;

    #[test]
    fn book_delete_staging_stays_out_of_listing_inventory_and_rescans() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        let nested = root.join("nested");
        let staging = ".miv-book-delete-83eba13c-8930-4db5-963f-00853373ead9";
        let similar = ".miv-book-delete-holiday";
        std::fs::create_dir_all(root.join(staging)).unwrap();
        std::fs::create_dir_all(root.join(similar)).unwrap();
        std::fs::create_dir_all(nested.join(staging)).unwrap();
        let settings = crate::settings::Settings {
            book_root: None,
            show_hidden_files: true,
            ..Default::default()
        };
        for _ in 0..2 {
            let scan = scan_directory_with_settings(&root, &settings).unwrap();
            assert_eq!(scan.folders.len(), 2);
            assert!(
                scan.folder_order_inventory
                    .contains(&crate::folder_order::folder_key(&root.join(staging)))
            );
            assert!(
                scan.folder_order_inventory
                    .contains(&crate::folder_order::folder_key(&root.join(similar)))
            );
        }
        let scan = scan_directory_with_settings(&nested, &settings).unwrap();
        assert!(scan.folders.is_empty());
        let policy = FolderScanPolicy::capture(&settings, false, None, temp.path().into());
        assert_eq!(policy.scan(&root, None).unwrap().folders.len(), 2);
    }
}

#[cfg(test)]
mod listing_shuffle_tests {
    use super::*;
    use crate::app::book_materialization::materialize_local_folder_listing;

    #[test]
    fn shuffle_folder_listing_reuses_seed_and_preserves_book_page_order() {
        let temp = tempfile::tempdir().unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.sort_order = crate::settings::SortOrder::Shuffle;
        settings.listing_shuffle_seed = 53;
        settings.auto_fullscreen_image_folders = false;
        for name in ["10.jpg", "2.jpg", "1.jpg"] {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        let list = |settings: &crate::settings::Settings| {
            materialize_local_folder_listing(
                temp.path(),
                scan_directory_with_settings(temp.path(), settings).unwrap(),
                settings,
                crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
            )
        };
        let first = list(&settings);
        let expected = {
            let mut paths = ["10.jpg", "2.jpg", "1.jpg"].map(|name| temp.path().join(name));
            paths.sort_by_key(|path| {
                crate::slideshow_shuffle::path_rank(53, &crate::adjustment_db::normalize_path(path))
            });
            paths.to_vec()
        };
        let paths = |listing: &MaterializedFolderListing| {
            listing
                .items
                .iter()
                .map(|item| item.drag_source_path().unwrap().to_path_buf())
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(&first), expected);
        assert_eq!(paths(&list(&settings)), expected);
        settings.auto_fullscreen_zip_pdf = true;
        settings.auto_fullscreen_image_folders = true;
        let book = list(&settings);
        assert_eq!(
            book.items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["1.jpg", "2.jpg", "10.jpg"]
        );
        settings.listing_shuffle_seed = 54;
        assert_eq!(paths(&list(&settings)), paths(&book));
        settings.auto_fullscreen_image_folders = false;
        settings.book_root = Some(temp.path().parent().unwrap().to_path_buf());
        assert_eq!(paths(&list(&settings)), paths(&book));
        settings.listing_shuffle_seed = 55;
        assert_eq!(paths(&list(&settings)), paths(&book));
    }
}
