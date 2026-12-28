use super::*;
use crate::data_dir::TestDataDirGuard;

fn record(data: &Path, page: &Path, origin: PageOrigin) {
    OriginWriter::new(data)
        .prepare_destination(page, BookPageOrigin::Recorded(origin))
        .unwrap();
}

fn file_origin(data: &Path, name: &str) -> PageOrigin {
    PageOrigin::File(data.join(name))
}

fn rows(data: &Path) -> Vec<(String, String, String, Option<String>)> {
    let connection = Connection::open(data.join("book_page_origin.db")).unwrap();
    connection
        .prepare("SELECT page_key, container, kind, page FROM book_page_origins ORDER BY page_key")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn book_page_origin_all_kinds_roundtrip_preserves_original_spelling_and_zero_page() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let origins = [
        file_origin(data, "元の場所/MixedCase.JPG"),
        PageOrigin::ArchiveEntry {
            archive: data.join("元の場所/Original.ZIP"),
            entry: "Outer/Inner.zip/日本語/Page.JPG".into(),
        },
        PageOrigin::DocumentPage {
            document: data.join("Document.PDF"),
            page: 0,
        },
        PageOrigin::DocumentPage {
            document: data.join("Document.EPUB"),
            page: 42,
        },
    ];
    let mut writer = OriginWriter::new(data);
    for (index, origin) in origins.iter().enumerate() {
        let page = data.join(format!("Books/Book/000{index}_page.png"));
        writer
            .prepare_destination(&page, BookPageOrigin::Recorded(origin.clone()))
            .unwrap();
        assert_eq!(read(data, &page).unwrap(), Some(origin.clone()));
        let alternate = PathBuf::from(page.to_string_lossy().to_uppercase().replace('\\', "/"));
        assert_eq!(read(data, &alternate).unwrap(), Some(origin.clone()));
    }
    let stored = rows(data);
    assert_eq!(stored.len(), 4);
    assert_eq!(stored[0].2, "file");
    assert_eq!(stored[0].3, None);
    assert_eq!(
        stored[1].3.as_deref(),
        Some("Outer/Inner.zip/日本語/Page.JPG")
    );
    assert_eq!(stored[2].3.as_deref(), Some("0"));
    assert_eq!(stored[3].3.as_deref(), Some("42"));
    let connection = Connection::open(data.join("book_page_origin.db")).unwrap();
    let columns: Vec<String> = connection
        .prepare("PRAGMA table_info(book_page_origins)")
        .unwrap()
        .query_map([], |row| row.get(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(columns, ["page_key", "container", "kind", "page"]);
}

#[test]
fn book_page_origin_copy_none_and_missing_source_replace_only_destination() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let source = data.join("Books/source/0001.png");
    let destination = data.join("Books/destination/0001.png");
    let sibling = data.join("Books/destination/0002.png");
    let origin = PageOrigin::DocumentPage {
        document: data.join("original.pdf"),
        page: 9,
    };
    record(data, &source, origin.clone());
    record(data, &destination, file_origin(data, "stale.png"));
    record(data, &sibling, file_origin(data, "sibling.png"));
    let mut writer = OriginWriter::new(data);
    writer
        .prepare_destination(
            &destination,
            BookPageOrigin::CopyFromBookPage(source.clone()),
        )
        .unwrap();
    assert_eq!(read(data, &destination).unwrap(), Some(origin.clone()));
    assert_eq!(read(data, &source).unwrap(), Some(origin.clone()));
    writer
        .prepare_destination(&destination, BookPageOrigin::None)
        .unwrap();
    assert_eq!(read(data, &destination).unwrap(), None);
    writer
        .prepare_destination(
            &destination,
            BookPageOrigin::Recorded(file_origin(data, "stale-again.png")),
        )
        .unwrap();
    writer
        .prepare_destination(
            &destination,
            BookPageOrigin::CopyFromBookPage(data.join("missing-page.png")),
        )
        .unwrap();
    assert_eq!(read(data, &destination).unwrap(), None);
    assert_eq!(read(data, &source).unwrap(), Some(origin));
    assert_eq!(
        read(data, &sibling).unwrap(),
        Some(file_origin(data, "sibling.png"))
    );
    assert_eq!(rows(data).len(), 2);
}

#[test]
fn book_page_origin_missing_database_is_not_created_by_read_none_or_missing_copy() {
    let guard = TestDataDirGuard::new();
    let data = guard.path().join("not-created");
    let page = guard.path().join("page.png");
    assert_eq!(read(&data, &page).unwrap(), None);
    let mut writer = OriginWriter::new(&data);
    writer
        .prepare_destination(&page, BookPageOrigin::None)
        .unwrap();
    writer
        .prepare_destination(
            &page,
            BookPageOrigin::CopyFromBookPage(guard.path().join("missing.png")),
        )
        .unwrap();
    assert!(!data.exists());
    writer
        .prepare_destination(
            &page,
            BookPageOrigin::Recorded(file_origin(guard.path(), "original.png")),
        )
        .unwrap();
    assert!(data.join("book_page_origin.db").is_file());
    assert_eq!(
        read(&data, &page).unwrap(),
        Some(file_origin(guard.path(), "original.png"))
    );
}

#[test]
fn book_page_origin_missing_table_stays_absent_until_first_record() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let connection = Connection::open(data.join("book_page_origin.db")).unwrap();
    connection
        .execute_batch("CREATE TABLE unrelated(value TEXT); INSERT INTO unrelated VALUES ('keep');")
        .unwrap();
    let page = data.join("page.png");
    assert_eq!(read(data, &page).unwrap(), None);
    let mut writer = OriginWriter::new(data);
    writer
        .prepare_destination(&page, BookPageOrigin::None)
        .unwrap();
    writer
        .prepare_destination(
            &page,
            BookPageOrigin::CopyFromBookPage(data.join("missing.png")),
        )
        .unwrap();
    assert!(!has_table(&connection).unwrap());
    writer
        .prepare_destination(
            &page,
            BookPageOrigin::Recorded(file_origin(data, "original.png")),
        )
        .unwrap();
    assert!(has_table(&connection).unwrap());
    assert_eq!(
        read(data, &page).unwrap(),
        Some(file_origin(data, "original.png"))
    );
    assert_eq!(
        connection
            .query_row("SELECT value FROM unrelated", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        "keep"
    );
}

#[test]
fn book_page_origin_replacement_failure_rolls_back_stale_row_deletion() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let page = data.join("page.png");
    let sibling = data.join("sibling.png");
    record(data, &page, file_origin(data, "old-original.png"));
    record(data, &sibling, file_origin(data, "sibling-original.png"));
    let before = rows(data);
    let connection = Connection::open(data.join("book_page_origin.db")).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_origin BEFORE INSERT ON book_page_origins BEGIN SELECT RAISE(ABORT, 'origin-write-rejected'); END;").unwrap();
    for replacement in [
        BookPageOrigin::Recorded(file_origin(data, "new-original.png")),
        BookPageOrigin::CopyFromBookPage(sibling.clone()),
    ] {
        let failure = OriginWriter::new(data)
            .prepare_destination(&page, replacement)
            .unwrap_err();
        assert!(failure.contains("origin-write-rejected"), "{failure}");
        assert_eq!(rows(data), before);
    }
    connection
        .execute_batch("DROP TRIGGER reject_origin;")
        .unwrap();
    record(data, &page, file_origin(data, "new-original.png"));
    assert_eq!(
        read(data, &page).unwrap(),
        Some(file_origin(data, "new-original.png"))
    );
    assert_eq!(
        read(data, &sibling).unwrap(),
        Some(file_origin(data, "sibling-original.png"))
    );
}

#[test]
fn book_page_origin_unreadable_database_reports_error_and_preserves_bytes() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let database = data.join("book_page_origin.db");
    let bytes = b"not an sqlite database: preserve this file";
    std::fs::write(&database, bytes).unwrap();
    let page = data.join("page.png");
    assert!(read(data, &page).is_err());
    for origin in [
        BookPageOrigin::None,
        BookPageOrigin::CopyFromBookPage(data.join("missing.png")),
        BookPageOrigin::Recorded(file_origin(data, "original.png")),
    ] {
        assert!(
            OriginWriter::new(data)
                .prepare_destination(&page, origin)
                .is_err()
        );
        assert_eq!(std::fs::read(&database).unwrap(), bytes);
    }
}

#[test]
fn book_page_origin_archive_resolution_does_not_create_archive_cache_database() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let normal = data.join("ordinary.zip");
    let cache = crate::archive_cache::cache_root().join("unmapped/book.zip");
    let mut writer = OriginWriter::new(data);
    writer
        .prepare_destination(
            &data.join("unmapped.png"),
            BookPageOrigin::Recorded(PageOrigin::ArchiveEntry {
                archive: cache.clone(),
                entry: "page.png".into(),
            }),
        )
        .unwrap();
    assert!(!data.join("book_page_origin.db").exists());
    assert!(!crate::archive_cache::db_path().exists());
    let recorded = PageOrigin::ArchiveEntry {
        archive: normal.clone(),
        entry: "nested/Page.PNG".into(),
    };
    writer
        .prepare_destination(
            &data.join("normal.png"),
            BookPageOrigin::Recorded(recorded.clone()),
        )
        .unwrap();
    assert_eq!(
        read(data, &data.join("normal.png")).unwrap(),
        Some(recorded)
    );
    writer
        .prepare_destination(
            &data.join("unmapped.png"),
            BookPageOrigin::Recorded(PageOrigin::ArchiveEntry {
                archive: cache,
                entry: "page.png".into(),
            }),
        )
        .unwrap();
    assert_eq!(read(data, &data.join("unmapped.png")).unwrap(), None);
    assert!(!crate::archive_cache::db_path().exists());
    assert!(!crate::archive_cache::cache_root().exists());
    assert_eq!(rows(data).len(), 1);
}

fn archive_mapping(data: &Path) -> (PathBuf, PathBuf) {
    let source = data.join("Original.RAR");
    std::fs::write(&source, b"source archive").unwrap();
    let database = crate::archive_cache::ArchiveCacheDb::open().unwrap();
    let cached = database.reserve_cache_zip_path(&source).unwrap();
    std::fs::write(&cached, b"converted zip").unwrap();
    let metadata = std::fs::metadata(&source).unwrap();
    database
        .record(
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
    assert!(
        database
            .snapshot_for_cached_zip(&cached)
            .unwrap()
            .is_current()
    );
    (source, cached)
}

#[test]
fn book_page_origin_valid_archive_cache_records_original_archive_and_entry() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let (source, cached) = archive_mapping(data);
    let page = data.join("page.png");
    record(
        data,
        &page,
        PageOrigin::ArchiveEntry {
            archive: cached.clone(),
            entry: "inside/Inner.zip/Mixed.PNG".into(),
        },
    );
    assert_eq!(
        read(data, &page).unwrap(),
        Some(PageOrigin::ArchiveEntry {
            archive: source.clone(),
            entry: "inside/Inner.zip/Mixed.PNG".into()
        })
    );
    let stored = rows(data);
    assert_eq!(stored[0].1, source.to_string_lossy());
    assert_ne!(stored[0].1, cached.to_string_lossy());
}

#[test]
fn book_page_origin_stale_and_missing_archive_cache_mappings_clear_old_origin() {
    for failure in [
        "source-changed",
        "source-missing",
        "cache-changed",
        "cache-missing",
        "unmapped",
    ] {
        let guard = TestDataDirGuard::new();
        let data = guard.path();
        let (source, cached) = archive_mapping(data);
        match failure {
            "source-changed" => {
                std::fs::write(&source, b"source archive changed and larger").unwrap()
            }
            "source-missing" => std::fs::remove_file(&source).unwrap(),
            "cache-changed" => {
                std::fs::write(&cached, b"converted zip changed and larger").unwrap()
            }
            "cache-missing" => std::fs::remove_file(&cached).unwrap(),
            "unmapped" => {
                Connection::open(crate::archive_cache::db_path())
                    .unwrap()
                    .execute("DELETE FROM converted_archives", [])
                    .unwrap();
            }
            _ => unreachable!(),
        }
        let page = data.join("page.png");
        record(data, &page, file_origin(data, "stale.png"));
        record(
            data,
            &page,
            PageOrigin::ArchiveEntry {
                archive: cached,
                entry: "page.png".into(),
            },
        );
        assert_eq!(read(data, &page).unwrap(), None, "{failure}");
        assert!(rows(data).is_empty(), "{failure}");
    }
}

#[test]
fn book_page_origin_folder_cleanup_missing_database_and_missing_table_do_not_create_storage() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let source = data.join("source");
    let destination = data.join("missing");
    clear_stale_folder_destination(&source, &destination, false).unwrap();
    assert!(!data.join("book_page_origin.db").exists());
    let connection = Connection::open(data.join("book_page_origin.db")).unwrap();
    connection
        .execute_batch("CREATE TABLE unrelated(value TEXT); INSERT INTO unrelated VALUES ('keep');")
        .unwrap();
    clear_stale_folder_destination(&source, &destination, false).unwrap();
    assert!(!has_table(&connection).unwrap());
    assert_eq!(
        connection
            .query_row("SELECT value FROM unrelated", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        "keep"
    );
}

#[test]
fn book_page_origin_folder_cleanup_skips_pending_existing_and_identical_keys() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let source = data.join("source");
    let destination = data.join("Destination");
    let page = destination.join("nested/page.png");
    record(data, &page, file_origin(data, "original.png"));
    let before = rows(data);
    clear_stale_folder_destination(&source, &destination, true).unwrap();
    assert_eq!(
        rows(data),
        before,
        "overlapping pending migration must preserve its rows"
    );
    let same_key = PathBuf::from(
        destination
            .to_string_lossy()
            .to_uppercase()
            .replace('\\', "/"),
    );
    clear_stale_folder_destination(&same_key, &destination, false).unwrap();
    assert_eq!(
        rows(data),
        before,
        "case-only rename must preserve its rows"
    );
    std::fs::create_dir_all(&destination).unwrap();
    clear_stale_folder_destination(&source, &destination, false).unwrap();
    assert_eq!(rows(data), before, "existing folder must preserve its rows");
    std::fs::remove_dir(&destination).unwrap();
    std::fs::write(&destination, b"existing file").unwrap();
    clear_stale_folder_destination(&source, &destination, false).unwrap();
    assert_eq!(rows(data), before, "existing file must preserve its rows");
}

#[test]
fn book_page_origin_folder_cleanup_deletes_only_destination_descendants() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let source = data.join("source");
    let destination = data.join("missing-destination");
    let removed = [
        destination.join("0001.png"),
        destination.join("nested/0002.png"),
    ];
    let kept = [
        source.join("0001.png"),
        data.join("missing-destination-other/0001.png"),
        destination.clone(),
        data.join("another/0001.png"),
    ];
    for page in removed.iter().chain(kept.iter()) {
        record(
            data,
            page,
            PageOrigin::File(destination.join("original-file.png")),
        );
    }
    let before = rows(data);
    let connection = Connection::open(data.join("book_page_origin.db")).unwrap();
    connection
        .execute_batch("CREATE TABLE other_metadata(page_key TEXT PRIMARY KEY, value TEXT);")
        .unwrap();
    let removed_key = crate::adjustment_db::normalize_path(&removed[0]);
    connection
        .execute(
            "INSERT INTO other_metadata VALUES (?1, 'keep-other-table')",
            [&removed_key],
        )
        .unwrap();
    clear_stale_folder_destination(&source, &destination, false).unwrap();
    let removed_keys: Vec<_> = removed
        .iter()
        .map(|page| crate::adjustment_db::normalize_path(page))
        .collect();
    let expected: Vec<_> = before
        .into_iter()
        .filter(|row| !removed_keys.contains(&row.0))
        .collect();
    assert_eq!(rows(data), expected);
    assert_eq!(expected.len(), 4);
    let other: (String, String) = connection
        .query_row("SELECT page_key, value FROM other_metadata", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(other, (removed_key, "keep-other-table".into()));
    clear_stale_folder_destination(&source, &destination, false).unwrap();
    assert_eq!(rows(data), expected, "cleanup is idempotent");
}

#[test]
fn book_page_origin_folder_rename_replaces_stale_destination_with_source_record() {
    for source_has_origin in [false, true] {
        let guard = TestDataDirGuard::new();
        let data = guard.path();
        let old = data.join("B");
        let destination = data.join("A");
        let old_page = old.join("0001.jpg");
        let new_page = destination.join("0001.jpg");
        record(data, &new_page, file_origin(data, "stale-A.jpg"));
        let expected = source_has_origin.then(|| file_origin(data, "B-source.jpg"));
        if let Some(origin) = &expected {
            record(data, &old_page, origin.clone());
        }
        clear_stale_folder_destination(&old, &destination, false).unwrap();
        let result = crate::rename_key_migration::run_at_with_shape(data, &old, &destination, true);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(read(data, &new_page).unwrap(), expected);
        assert_eq!(read(data, &old_page).unwrap(), None);
    }
}

#[test]
fn book_page_origin_pending_folder_rename_roundtrip_preserves_source_record() {
    let guard = TestDataDirGuard::new();
    let data = guard.path();
    let a = data.join("A");
    let b = data.join("B");
    let page = a.join("0001.jpg");
    let origin = file_origin(data, "original.jpg");
    record(data, &page, origin.clone());
    // The first physical rename is done; its migration still owns A.
    clear_stale_folder_destination(&b, &a, true).unwrap();
    for (source, destination) in [(&a, &b), (&b, &a)] {
        let result =
            crate::rename_key_migration::run_at_with_shape(data, source, destination, true);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            read(data, &destination.join("0001.jpg")).unwrap(),
            Some(origin.clone())
        );
        assert_eq!(read(data, &source.join("0001.jpg")).unwrap(), None);
    }
    assert_eq!(read(data, &page).unwrap(), Some(origin));
}
