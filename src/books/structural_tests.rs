use super::*;
use rusqlite::{Connection, OptionalExtension, params};

#[test]
fn book_entry_names_reject_case_aliases_with_later_name() {
    for (first, later) in [
        ("0001_a.jpg", "0001_A.jpg"),
        ("0001_a.jpg", "0001_a.JPG"),
        ("0001_画像_A.png", "0001_画像_a.png"),
        ("画像_Ä.png", "画像_ä.png"),
        ("folder", "FOLDER"),
        ("notes.txt", "NOTES.TXT"),
    ] {
        let names = [
            std::ffi::OsString::from(first),
            std::ffi::OsString::from(later),
        ];
        assert_eq!(
            validate_book_entry_names(&names).unwrap_err(),
            format!(
                "大文字と小文字だけが違う名前の項目があるため、番号を付け直せません。どちらかの名前を変えてからやり直してください: {later}"
            ),
        );
    }
}

#[test]
fn book_entry_names_accept_distinct_names() {
    let names = [
        "0001_a.jpg",
        "0001_a.png",
        "0002_a.JPG",
        "0001_画像_A.png",
        "0001_画像_b.png",
        "folder",
        "notes.txt",
    ]
    .into_iter()
    .map(std::ffi::OsString::from)
    .collect::<Vec<_>>();
    assert!(validate_book_entry_names(&names).is_ok());
    assert!(validate_book_entry_names(&[]).is_ok());
}

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    trim: Connection,
    identity: Connection,
    adjustment: Connection,
    tags: Connection,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("books");
        let data = temp.path().join("data");
        fs::create_dir_all(&root).unwrap();
        drop(crate::view_trim_db::ViewTrimDb::open_at(&data.join("view_trim.db")).unwrap());
        drop(crate::adjustment_db::AdjustmentDb::open_at(&data.join("adjustment.db")).unwrap());
        drop(crate::tags_db::TagsDb::open_at(&data.join("tags.db")).unwrap());
        let identity =
            crate::content_identity::open_ledger_connection_at(&data.join("content_identity.db"))
                .unwrap();
        let trim = Connection::open(data.join("view_trim.db")).unwrap();
        let adjustment = Connection::open(data.join("adjustment.db")).unwrap();
        let tags = Connection::open(data.join("tags.db")).unwrap();
        Self {
            _temp: temp,
            root,
            data,
            trim,
            identity,
            adjustment,
            tags,
        }
    }

    fn page(&self, book: &str, name: &str, content: &[u8]) -> PathBuf {
        let folder = self.root.join(book);
        fs::create_dir_all(&folder).unwrap();
        let page = folder.join(name);
        fs::write(&page, content).unwrap();
        page
    }

    fn seed(&self, page: &Path, label: &str) {
        let key = crate::path_key::normalize_keep_drive(page);
        self.trim
            .execute(
                "INSERT INTO view_trim_pages (page_path, override_json) VALUES (?1, ?2)",
                params![key, label],
            )
            .unwrap();
        self.identity
            .execute(
                "INSERT INTO edit_origin
                    (file_key, size, head_hash, full_hash, hashed_mtime, kind, last_edit_at)
                 VALUES (?1, 1, ?2, ?2, 0, 'image', 0)",
                params![key, label],
            )
            .unwrap();
        self.adjustment
            .execute(
                "INSERT INTO page_params (page_path, params_json) VALUES (?1, ?2)",
                params![key, label],
            )
            .unwrap();
        self.tags
            .execute(
                "INSERT INTO item_tags (item_key, tag, tag_key, applied_at) VALUES (?1, ?2, ?2, 0)",
                params![key, label],
            )
            .unwrap();
        self.tags
            .execute(
                "INSERT INTO tag_item_state (item_key, decided_at, source) VALUES (?1, 0, 'test')",
                [&key],
            )
            .unwrap();
    }

    fn assert_page(&self, page: &Path, expected: Option<&str>) {
        let key = crate::path_key::normalize_keep_drive(page);
        for (db, sql) in [
            (
                &self.trim,
                "SELECT override_json FROM view_trim_pages WHERE page_path = ?1",
            ),
            (
                &self.identity,
                "SELECT head_hash FROM edit_origin WHERE file_key = ?1",
            ),
            (
                &self.adjustment,
                "SELECT params_json FROM page_params WHERE page_path = ?1",
            ),
            (&self.tags, "SELECT tag FROM item_tags WHERE item_key = ?1"),
        ] {
            let actual = db
                .query_row(sql, [&key], |row| row.get::<_, String>(0))
                .optional()
                .unwrap();
            assert_eq!(actual.as_deref(), expected, "{sql}: {key}");
        }
    }

    fn bookmark(&self, book: &str, relative: &str) -> Connection {
        let path = self.data.join("book_bookmarks.db");
        crate::book_bookmarks::ensure_schema_at(&path).unwrap();
        let db = Connection::open(path).unwrap();
        let folder = self.root.join(book);
        db.execute(
            "INSERT INTO book_bookmarks
                (container_key, container_path, container_kind, page_kind, page_value,
                 page_key, page_index_hint, created_at_ms)
             VALUES (?1, ?2, 'compiled_book', 'relative_path', ?3, ?3, 4, 0)",
            params![
                crate::path_key::normalize_keep_drive(&folder),
                folder.to_string_lossy(),
                relative,
            ],
        )
        .unwrap();
        db
    }
}

fn assert_metadata(summary: &BookStoreSummary) {
    assert!(summary.errors.is_empty(), "{:?}", summary.errors);
    assert!(summary.store_mutations.content_identity_index_stale());
}

#[test]
fn structural_worker_reorder_swaps_same_named_images_with_trim_and_identity() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_same.jpg", b"a");
    let b = fixture.page("source", "0002_same.jpg", b"b");
    fixture.seed(&a, "a");
    fixture.seed(&b, "b");
    let result = flush_reorder_at(
        &fixture.data,
        fixture.root.join("source"),
        vec![b.clone(), a.clone()],
    )
    .unwrap();
    let BookOpResult::Reordered { metadata, .. } = result else {
        panic!("expected reorder");
    };
    assert_metadata(&metadata);
    assert_eq!(fs::read(&a).unwrap(), b"b");
    assert_eq!(fs::read(&b).unwrap(), b"a");
    fixture.assert_page(&a, Some("b"));
    fixture.assert_page(&b, Some("a"));
}

#[test]
fn structural_worker_move_compacts_same_named_sibling_without_stealing_metadata() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_same.jpg", b"a");
    let b = fixture.page("source", "0002_same.jpg", b"b");
    fixture.seed(&a, "a");
    fixture.seed(&b, "b");
    fs::create_dir_all(fixture.root.join("target")).unwrap();
    let dest = fixture.root.join("target/0001_same.jpg");
    fixture.seed(&dest, "stale");
    let result = transfer_pages_between_books_at(
        &fixture.data,
        fixture.root.clone(),
        fixture.root.join("source"),
        vec![a.clone(), b.clone()],
        vec![a.clone()],
        "target".into(),
        BookTransferKind::Move,
    )
    .unwrap();
    let BookOpResult::Transfer(summary) = result else {
        panic!("expected transfer");
    };
    assert_metadata(&summary.metadata);
    assert_eq!(fs::read(&a).unwrap(), b"b");
    assert_eq!(fs::read(&dest).unwrap(), b"a");
    fixture.assert_page(&a, Some("b"));
    fixture.assert_page(&b, None);
    fixture.assert_page(&dest, Some("a"));
}

#[test]
fn structural_worker_copy_reads_reordered_source_and_clears_noncopy_stores() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_same.jpg", b"a");
    let b = fixture.page("source", "0002_same.jpg", b"b");
    fixture.seed(&a, "a");
    fixture.seed(&b, "b");
    fs::create_dir_all(fixture.root.join("target")).unwrap();
    let dest = fixture.root.join("target/0001_same.jpg");
    fixture.seed(&dest, "stale");
    let result = transfer_pages_between_books_at(
        &fixture.data,
        fixture.root.clone(),
        fixture.root.join("source"),
        vec![b.clone(), a.clone()],
        vec![b.clone()],
        "target".into(),
        BookTransferKind::Copy,
    )
    .unwrap();
    let BookOpResult::Transfer(summary) = result else {
        panic!("expected transfer");
    };
    assert_metadata(&summary.metadata);
    fixture.assert_page(&a, Some("b"));
    fixture.assert_page(&b, Some("a"));
    assert_eq!(fs::read(&dest).unwrap(), b"b");
    let key = crate::path_key::normalize_keep_drive(&dest);
    let copied: String = fixture
        .adjustment
        .query_row(
            "SELECT params_json FROM page_params WHERE page_path = ?1",
            [&key],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(copied, "b");
    let tags: String = fixture
        .tags
        .query_row(
            "SELECT tag FROM item_tags WHERE item_key = ?1",
            [&key],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tags, "b");
    assert_eq!(
        fixture
            .trim
            .query_row(
                "SELECT COUNT(*) FROM view_trim_pages WHERE page_path = ?1",
                [&key],
                |row| row.get::<_, usize>(0),
            )
            .unwrap(),
        0
    );
    assert_eq!(
        fixture
            .identity
            .query_row(
                "SELECT COUNT(*) FROM edit_origin WHERE file_key = ?1",
                [&key],
                |row| row.get::<_, usize>(0),
            )
            .unwrap(),
        0
    );
}

#[test]
fn structural_worker_rename_moves_folder_rows_and_journals_missing_bookmarks() {
    let fixture = Fixture::new();
    let source = fixture.page("source", "0005_same.jpg", b"a");
    fixture.seed(&source, "a");
    let bookmarks = fixture.bookmark("source", "0002_missing.jpg");
    fixture
        .trim
        .execute(
            "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, 'book-state')",
            [crate::path_key::normalize(&fixture.root.join("source"))],
        )
        .unwrap();
    let result = rename_book_at(&fixture.data, &fixture.root, "source", "target").unwrap();
    let BookOpResult::Renamed {
        metadata,
        edit_moves,
        bookmark_migration_journal_id,
        ..
    } = result
    else {
        panic!("expected rename");
    };
    assert_metadata(&metadata);
    fixture.assert_page(&source, None);
    fixture.assert_page(&fixture.root.join("target/0005_same.jpg"), Some("a"));
    let state: String = fixture
        .trim
        .query_row(
            "SELECT state_json FROM view_trim_books WHERE book_key = ?1",
            [crate::path_key::normalize(&fixture.root.join("target"))],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state, "book-state");
    let json: String = bookmarks.query_row(
        "SELECT mappings_json FROM book_bookmark_path_migrations WHERE job_id = ?1 AND phase = 'filesystem_committed'",
        [bookmark_migration_journal_id.unwrap()], |row| row.get(0),
    ).unwrap();
    let mappings: Vec<(PathBuf, PathBuf)> = serde_json::from_str(&json).unwrap();
    assert_eq!(
        mappings,
        vec![(fixture.root.join("source"), fixture.root.join("target"))]
    );
    assert_eq!(edit_moves.len(), 1);
    crate::book_bookmarks::migrate_paths_at(&fixture.data.join("book_bookmarks.db"), &mappings)
        .unwrap();
    let (container, relative, hint): (String, String, usize) = bookmarks
        .query_row(
            "SELECT container_key, page_value, page_index_hint FROM book_bookmarks",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        container,
        crate::path_key::normalize_keep_drive(&fixture.root.join("target"))
    );
    assert_eq!(relative, "0002_missing.jpg");
    assert_eq!(hint, 4);
}

#[test]
fn rename1381_parked_archive_survives_list_and_book_manager_roundtrip() {
    use crate::rename_key_migration::{StoreCopyPathMapping, copy_stores_at, run_at_with_shape};
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let f = Fixture::new();
    let p = f.root.join("P");
    let q = f.root.join("Q");
    fs::create_dir(&p).unwrap();
    let relative = Path::new("A (前の項目 20261228-213045)/book.rar");
    let marked = p.join(relative);
    f.identity.execute(
        "INSERT INTO edit_origin(file_key,size,head_hash,hashed_mtime,kind,last_edit_at) VALUES (?1,0,'',0,'convertible',0)",
        [crate::path_key::normalize_keep_drive(&marked)],
    ).unwrap();
    let cache = |source: &Path| crate::archive_cache::cache_zip_path_for_data_dir(&f.data, source);
    let page = |source: &Path| crate::adjustment_db::zip_entry_key(&cache(source), "p.jpg");
    f.adjustment
        .execute(
            "INSERT INTO page_params(page_path,params_json) VALUES (?1,'parked')",
            [page(&marked)],
        )
        .unwrap();
    fs::rename(&p, &q).unwrap();
    let report = run_at_with_shape(&f.data, &p, &q, true);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let get = |key: String| {
        f.adjustment
            .query_row(
                "SELECT params_json FROM page_params WHERE page_path=?1",
                [key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .unwrap()
    };
    assert_eq!(get(page(&q.join(relative))).as_deref(), Some("parked"));
    assert!(get(page(&marked)).is_none());
    let BookOpResult::Renamed { metadata, .. } =
        rename_book_at(&f.data, &f.root, "Q", "P").unwrap()
    else {
        panic!("rename")
    };
    assert_metadata(&metadata);
    assert!(p.is_dir() && !q.exists() && !marked.exists());
    assert_eq!(get(page(&marked)).as_deref(), Some("parked"));
    assert!(get(page(&q.join(relative))).is_none());
    let origin: String = f
        .identity
        .query_row("SELECT file_key FROM edit_origin", [], |row| row.get(0))
        .unwrap();
    assert_eq!(origin, crate::path_key::normalize_keep_drive(&marked));
    let restored = f.root.join("restored.rar");
    let copied = copy_stores_at(
        &f.data,
        &[
            StoreCopyPathMapping::exact(&marked, &restored),
            StoreCopyPathMapping::virtual_prefix(cache(&marked), cache(&restored)),
        ],
    );
    assert!(copied.errors.is_empty(), "{:?}", copied.errors);
    assert_eq!(get(page(&restored)).as_deref(), Some("parked"));
}

#[test]
fn rename1381_existing_archives_move_edits_ratings_and_both_resume_identities() {
    use crate::book_resume_key::BookResumeKey;
    use crate::rename_key_migration::resume_identity_tests::{
        SAVED_PAGE, archive_pages, assert_restored, read_position, record_position,
    };
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let f = Fixture::new();
    let old = f.root.join("source");
    let new = f.root.join("target");
    fs::create_dir_all(old.join("nested")).unwrap();
    let rating = crate::rating_db::RatingDb::open_at(f.data.join("rating.db")).unwrap();
    let cache = |source: &Path| crate::archive_cache::cache_zip_path_for_data_dir(&f.data, source);
    let archives = [("first.rar", true), ("nested/second.rar", false)];
    let prefix = vec!["Chapter".to_owned()];
    for (relative, logical) in archives {
        let source = old.join(relative);
        fs::write(&source, b"rar fixture").unwrap();
        let backing = cache(&source);
        let key = crate::adjustment_db::zip_entry_key(&backing, "p.jpg");
        f.adjustment
            .execute(
                "INSERT INTO page_params(page_path,params_json) VALUES (?1,?2)",
                params![key, relative],
            )
            .unwrap();
        rating.set(&key, 4).unwrap();
        for (key, pages) in [
            (
                BookResumeKey::legacy(&backing),
                archive_pages(&backing, &[]),
            ),
            (
                BookResumeKey::archive(&source, &prefix).unwrap(),
                archive_pages(&backing, &prefix),
            ),
        ] {
            record_position(
                &f.data,
                &key,
                &pages,
                logical.then_some(source.as_path()),
                SAVED_PAGE,
            );
        }
    }
    let BookOpResult::Renamed {
        metadata,
        edit_moves,
        ..
    } = rename_book_at(&f.data, &f.root, "source", "target").unwrap()
    else {
        panic!("rename")
    };
    assert_metadata(&metadata);
    assert_eq!(edit_moves.len(), 1);
    assert_eq!(metadata.converted_cache_pairs.len(), 2);
    for (relative, logical) in archives {
        let source = old.join(relative);
        let target = new.join(relative);
        assert!(target.is_file());
        let old_backing = cache(&source);
        let new_backing = cache(&target);
        let old_key = crate::adjustment_db::zip_entry_key(&old_backing, "p.jpg");
        let new_key = crate::adjustment_db::zip_entry_key(&new_backing, "p.jpg");
        let actual: String = f
            .adjustment
            .query_row(
                "SELECT params_json FROM page_params WHERE page_path=?1",
                [&new_key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(actual, relative);
        assert_eq!(rating.get(&new_key), 4);
        assert_eq!(rating.get(&old_key), 0);
        assert_eq!(
            f.adjustment
                .query_row(
                    "SELECT COUNT(*) FROM page_params WHERE page_path=?1",
                    [&old_key],
                    |row| row.get::<_, usize>(0)
                )
                .unwrap(),
            0
        );
        assert!(read_position(&f.data, &BookResumeKey::legacy(&old_backing)).is_none());
        assert!(
            read_position(&f.data, &BookResumeKey::archive(&source, &prefix).unwrap()).is_none()
        );
        assert_restored(
            &f.data,
            &BookResumeKey::legacy(&new_backing),
            &archive_pages(&new_backing, &[]),
            logical.then_some(target.as_path()),
            SAVED_PAGE,
        );
        assert_restored(
            &f.data,
            &BookResumeKey::archive(&target, &prefix).unwrap(),
            &archive_pages(&new_backing, &prefix),
            logical.then_some(target.as_path()),
            SAVED_PAGE,
        );
    }
}

#[test]
fn rename1381_cache_destination_wins_even_with_no_source_for_another_page() {
    use crate::book_resume_key::BookResumeKey;
    use crate::rename_key_migration::resume_identity_tests::{
        archive_pages, read_position, record_position,
    };
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let f = Fixture::new();
    let source = f.page("source", "book.rar", b"rar fixture");
    let target = f.root.join("target/book.rar");
    let cache = |source: &Path| crate::archive_cache::cache_zip_path_for_data_dir(&f.data, source);
    let old = cache(&source);
    let new = cache(&target);
    for (backing, entry, value) in [
        (&old, "p.jpg", "source"),
        (&new, "p.jpg", "destination"),
        (&new, "other.jpg", "destination-only"),
    ] {
        f.adjustment
            .execute(
                "INSERT INTO page_params(page_path,params_json) VALUES (?1,?2)",
                params![crate::adjustment_db::zip_entry_key(backing, entry), value],
            )
            .unwrap();
    }
    record_position(
        &f.data,
        &BookResumeKey::legacy(&old),
        &archive_pages(&old, &[]),
        Some(&source),
        1,
    );
    let key = BookResumeKey::legacy(&new);
    let destination = record_position(&f.data, &key, &archive_pages(&new, &[]), Some(&source), 2);
    let BookOpResult::Renamed { metadata, .. } =
        rename_book_at(&f.data, &f.root, "source", "target").unwrap()
    else {
        panic!("rename")
    };
    assert_metadata(&metadata);
    for (entry, value) in [("p.jpg", "destination"), ("other.jpg", "destination-only")] {
        let actual: String = f
            .adjustment
            .query_row(
                "SELECT params_json FROM page_params WHERE page_path=?1",
                [crate::adjustment_db::zip_entry_key(&new, entry)],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(actual, value);
    }
    assert_eq!(
        f.adjustment
            .query_row(
                "SELECT COUNT(*) FROM page_params WHERE page_path=?1",
                [crate::adjustment_db::zip_entry_key(&old, "p.jpg")],
                |row| row.get::<_, usize>(0),
            )
            .unwrap(),
        0
    );
    assert_eq!(read_position(&f.data, &key), Some(destination));
    assert!(read_position(&f.data, &BookResumeKey::legacy(&old)).is_none());
}

#[test]
fn rename1381_no_archives_and_case_only_leave_cache_rows_unchanged() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for case_only in [false, true] {
        let f = Fixture::new();
        let source = f.page(
            "Source",
            if case_only { "book.rar" } else { "p.jpg" },
            b"fixture",
        );
        let target = if case_only { "source" } else { "target" };
        let cache = crate::archive_cache::cache_zip_path_for_data_dir(
            &f.data,
            &source.with_file_name("book.rar"),
        );
        let key = crate::adjustment_db::zip_entry_key(&cache, "p.jpg");
        f.adjustment
            .execute(
                "INSERT INTO page_params(page_path,params_json) VALUES (?1,'untouched')",
                [&key],
            )
            .unwrap();
        let BookOpResult::Renamed { metadata, .. } =
            rename_book_at(&f.data, &f.root, "Source", target).unwrap()
        else {
            panic!("rename")
        };
        assert_metadata(&metadata);
        assert!(metadata.converted_cache_pairs.is_empty());
        let row: (String, String) = f
            .adjustment
            .query_row("SELECT page_path,params_json FROM page_params", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(row, (key, "untouched".into()));
        assert_eq!(
            f.adjustment
                .query_row("SELECT COUNT(*) FROM page_params", [], |r| r
                    .get::<_, usize>(0))
                .unwrap(),
            1
        );
    }
}

#[test]
fn rename1381_unreadable_ledger_reports_one_added_error_and_renames() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let books = temp.path().join("books");
    fs::create_dir_all(books.join("source")).unwrap();
    fs::create_dir(&data).unwrap();
    fs::write(books.join("source/book.rar"), b"fixture").unwrap();
    fs::write(data.join("content_identity.db"), b"not a database").unwrap();
    let BookOpResult::Renamed { metadata, .. } =
        rename_book_at(&data, &books, "source", "target").unwrap()
    else {
        panic!("rename")
    };
    assert!(books.join("target/book.rar").is_file());
    assert!(!books.join("source").exists());
    assert_eq!(
        metadata
            .errors
            .iter()
            .filter(|error| error.starts_with("parked archive ledger: "))
            .count(),
        1,
        "{:?}",
        metadata.errors
    );
}

#[test]
fn structural_worker_delete_purges_metadata_but_preserves_missing_bookmark_on_recreation() {
    let fixture = Fixture::new();
    let page = fixture.page("source", "0001_same.jpg", b"old");
    let unrelated = fixture.page("other", "0001_same.jpg", b"other");
    fixture.seed(&page, "old");
    fixture.seed(&unrelated, "other");
    let bookmarks = fixture.bookmark("source", "0001_same.jpg");
    let result = delete_book_at(
        &fixture.data,
        &fixture.root,
        "source",
        None,
        crate::delete_worker::recycle_tree_for_test,
    )
    .unwrap();
    let BookOpResult::Deleted {
        metadata,
        path,
        purge_deferred,
        ..
    } = result
    else {
        panic!("expected delete");
    };
    assert_metadata(&metadata);
    assert!(!purge_deferred);
    assert_eq!(path, fixture.root.join("source"));
    assert!(!path.exists());
    fixture.assert_page(&page, None);
    fixture.assert_page(&unrelated, Some("other"));
    let remaining: usize = bookmarks
        .query_row("SELECT COUNT(*) FROM book_bookmarks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(remaining, 1);
    create_book(&fixture.root, "source").unwrap();
    fixture.page("source", "0001_same.jpg", b"new");
    fixture.assert_page(&page, None);
}

#[test]
fn structural_worker_reports_store_error_after_successful_filesystem_commit() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_same.jpg", b"a");
    let b = fixture.page("source", "0002_same.jpg", b"b");
    fixture.seed(&a, "a");
    fixture.seed(&b, "b");
    fixture
        .trim
        .execute_batch("DROP TABLE view_trim_pages")
        .unwrap();
    let result = flush_reorder_at(
        &fixture.data,
        fixture.root.join("source"),
        vec![b.clone(), a.clone()],
    )
    .unwrap();
    let BookOpResult::Reordered { metadata, .. } = result else {
        panic!("expected reorder");
    };
    assert!(!metadata.errors.is_empty());
    assert!(
        metadata
            .errors
            .iter()
            .any(|error| error.contains("view_trim"))
    );
    assert_eq!(fs::read(&a).unwrap(), b"b");
    let key = crate::path_key::normalize_keep_drive(&a);
    let hash: String = fixture
        .identity
        .query_row(
            "SELECT head_hash FROM edit_origin WHERE file_key = ?1",
            [key],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hash, "b");
}

// Compare every direct file name and byte payload; page prefixes must be unique.
fn assert_hidden_page_files(folder: &Path, expected: &[(&str, &[u8])]) {
    let actual = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            (
                entry.file_name().into_string().unwrap(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let expected = expected
        .iter()
        .map(|(name, content)| (name.to_string(), content.to_vec()))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(actual, expected);
    let prefixes = actual
        .keys()
        .filter_map(|name| page_number_from_name(name).map(|_| &name[..4]))
        .collect::<Vec<_>>();
    assert_eq!(
        prefixes.iter().copied().collect::<HashSet<_>>().len(),
        prefixes.len()
    );
}

#[test]
fn reorder_hidden_page_keeps_slot_when_visible_pages_reverse() {
    let fixture = Fixture::new();
    let pages = [
        "0001_a.png",
        "0002_b.jpg",
        "0003_c.webp",
        "0004_d.png",
        "0005_e.jpg",
    ]
    .iter()
    .zip([b"a", b"b", b"c", b"d", b"e"])
    .map(|(name, content)| fixture.page("source", name, content))
    .collect::<Vec<_>>();
    let result = flush_reorder_at(
        &fixture.data,
        fixture.root.join("source"),
        vec![
            pages[4].clone(),
            pages[3].clone(),
            pages[1].clone(),
            pages[0].clone(),
        ],
    )
    .unwrap();
    let BookOpResult::Reordered {
        count,
        hidden_pages,
        ..
    } = result
    else {
        panic!("expected reorder");
    };
    assert_eq!((count, hidden_pages), (4, 1));
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[
            ("0001_e.jpg", b"e"),
            ("0002_d.png", b"d"),
            ("0003_c.webp", b"c"),
            ("0004_b.jpg", b"b"),
            ("0005_a.png", b"a"),
        ],
    );
}

#[test]
fn reorder_hidden_page_repairs_duplicate_numbers_and_migrates_tags() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let hidden = fixture.page("source", "0001_b.png", b"b");
    let c = fixture.page("source", "0002_c.png", b"c");
    fixture.seed(&hidden, "hidden");
    let result = flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![c, a]).unwrap();
    let BookOpResult::Reordered {
        metadata,
        edit_moves,
        ..
    } = result
    else {
        panic!("expected reorder");
    };
    assert_metadata(&metadata);
    let new_hidden = fixture.root.join("source/0002_b.png");
    assert!(
        edit_moves
            .iter()
            .any(|mapping| mapping.from == hidden && mapping.to == new_hidden)
    );
    fixture.assert_page(&hidden, None);
    fixture.assert_page(&new_hidden, Some("hidden"));
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[
            ("0001_c.png", b"c"),
            ("0002_b.png", b"b"),
            ("0003_a.png", b"a"),
        ],
    );
}

#[test]
fn reorder_hidden_page_with_same_original_name_and_extension() {
    let fixture = Fixture::new();
    let b = fixture.page("source", "0001_b.png", b"b");
    fixture.page("source", "0002_a.png", b"hidden");
    let a = fixture.page("source", "0004_a.png", b"visible");
    flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![a, b]).unwrap();
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[
            ("0001_a.png", b"visible"),
            ("0002_a.png", b"hidden"),
            ("0003_b.png", b"b"),
        ],
    );
}

#[test]
#[cfg(windows)]
fn reorder_hidden_attribute_and_unnumbered_pages_include_video_exclude_audio() {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let hidden = fixture.page("source", "0002_b.jpg", b"hidden");
    set_book_test_attributes(&hidden, FILE_ATTRIBUTE_HIDDEN);
    assert!(
        fs::read_dir(hidden.parent().unwrap())
            .unwrap()
            .any(|entry| {
                let entry = entry.unwrap();
                entry.path() == hidden && crate::fs_entry::should_hide_fs_entry(&entry, false)
            })
    );
    let c = fixture.page("source", "0003_c.png", b"c");
    // Also represents an image added after the reorder window was opened.
    fixture.page("source", "loose.PNG", b"loose");
    fixture.page("source", "note.txt", b"text");
    fixture.page("source", "clip.mp4", b"video");
    fixture.page("source", "sound.mp3", b"audio");
    fixture.page("source", "archive.zip", b"zip");
    fixture.page("source", "._side.png", b"appledouble");
    let result = flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![c, a]).unwrap();
    assert!(matches!(
        result,
        BookOpResult::Reordered {
            hidden_pages: 3,
            ..
        }
    ));
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[
            ("0001_clip.mp4", b"video"),
            ("0002_loose.PNG", b"loose"),
            ("0003_c.png", b"c"),
            ("0004_b.jpg", b"hidden"),
            ("0005_a.png", b"a"),
            ("note.txt", b"text"),
            ("sound.mp3", b"audio"),
            ("archive.zip", b"zip"),
            ("._side.png", b"appledouble"),
        ],
    );
}

fn transfer_with_hidden_page(kind: BookTransferKind, all_visible: bool) {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let hidden = fixture.page("source", "0002_b.png", b"b");
    let c = fixture.page("source", "0003_c.png", b"c");
    fixture.seed(&hidden, "hidden");
    let selected = if all_visible {
        vec![c.clone(), a.clone()]
    } else {
        vec![c.clone()]
    };
    let result = transfer_pages_between_books_at(
        &fixture.data,
        fixture.root.clone(),
        fixture.root.join("source"),
        vec![c, a],
        selected,
        "target".into(),
        kind,
    )
    .unwrap();
    let BookOpResult::Transfer(summary) = result else {
        panic!("expected transfer");
    };
    assert_metadata(&summary.metadata);
    assert_eq!(summary.hidden_pages, 1);
    assert_eq!(summary.pages, if all_visible { 2 } else { 1 });
    let source = fixture.root.join("source");
    let expected_entries = match (kind, all_visible) {
        (BookTransferKind::Copy, _) => {
            assert_hidden_page_files(
                &source,
                &[
                    ("0001_c.png", b"c"),
                    ("0002_b.png", b"b"),
                    ("0003_a.png", b"a"),
                ],
            );
            fixture.assert_page(&hidden, Some("hidden"));
            vec![source.join("0001_c.png"), source.join("0003_a.png")]
        }
        (BookTransferKind::Move, false) => {
            assert_hidden_page_files(&source, &[("0001_b.png", b"b"), ("0002_a.png", b"a")]);
            fixture.assert_page(&source.join("0001_b.png"), Some("hidden"));
            vec![source.join("0002_a.png")]
        }
        (BookTransferKind::Move, true) => {
            assert_hidden_page_files(&source, &[("0001_b.png", b"b")]);
            fixture.assert_page(&source.join("0001_b.png"), Some("hidden"));
            vec![]
        }
    };
    assert_eq!(
        summary
            .source_entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        expected_entries
    );
    let mut target_files: Vec<(&str, &[u8])> = vec![("0001_c.png", b"c")];
    if all_visible {
        target_files.push(("0002_a.png", b"a"));
    }
    assert_hidden_page_files(&fixture.root.join("target"), &target_files);
}

#[test]
fn move_hidden_page_stays_and_compacts_without_entering_source_entries() {
    transfer_with_hidden_page(BookTransferKind::Move, false);
}

#[test]
fn move_all_visible_pages_leaves_hidden_page_and_empty_source_entries() {
    transfer_with_hidden_page(BookTransferKind::Move, true);
}

#[test]
fn copy_hidden_page_preserves_slot_during_source_order_commit() {
    transfer_with_hidden_page(BookTransferKind::Copy, false);
}

#[test]
fn reorder_missing_caller_page_rejected_before_journal_preparation() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let missing = fixture.root.join("source/0003_missing.png");
    let bookmarks = fixture.bookmark("source", "0001_a.png");
    for with_hidden in [false, true] {
        if with_hidden {
            fixture.page("source", "0002_b.png", b"b");
        }
        let error = flush_reorder_at(
            &fixture.data,
            fixture.root.join("source"),
            vec![missing.clone(), a.clone()],
        )
        .unwrap_err();
        assert_eq!(
            error,
            "一覧と本の中身が変わっています。並べ替えをやめて、本を開き直してからやり直してください: 0003_missing.png"
        );
        let rows: usize = bookmarks
            .query_row(
                "SELECT COUNT(*) FROM book_bookmark_path_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
        if !with_hidden {
            assert_hidden_page_files(&fixture.root.join("source"), &[("0001_a.png", b"a")]);
        }
    }
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[("0001_a.png", b"a"), ("0002_b.png", b"b")],
    );
}

#[test]
fn merge_and_validate_book_pages_enumeration_failure_precedes_filesystem_changes() {
    let fixture = Fixture::new();
    let missing = fixture.root.join("missing");
    assert!(flush_reorder_at(&fixture.data, missing.clone(), vec![]).is_err());
    assert!(!missing.exists());
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 0);
}

#[test]
fn book_completion_messages_cover_hidden_and_visible_only_pages() {
    assert_eq!(
        reorder_completion_message(5, 0),
        "ページ順を保存しました: 5 ページ"
    );
    assert_eq!(
        reorder_completion_message(5, 3),
        "ページ順を保存しました: 5 ページ (一覧に出ていない 3 ページは元の順番のままです)"
    );
    assert_eq!(
        transfer_completion_message("本", 2, BookTransferKind::Move, 0),
        "「本」へ 2 ページ移動しました"
    );
    assert_eq!(
        transfer_completion_message("本", 2, BookTransferKind::Move, 3),
        "「本」へ 2 ページ移動しました (一覧に出ていない 3 ページは元の本に残しました)"
    );
    assert_eq!(
        transfer_completion_message("本", 2, BookTransferKind::Copy, 0),
        "「本」へ 2 ページコピーしました"
    );
    assert_eq!(
        transfer_completion_message("本", 2, BookTransferKind::Copy, 3),
        "「本」へ 2 ページコピーしました (元の本の一覧に出ていない 3 ページは元の順番のままです)"
    );
}

#[test]
fn reorder_existing_nonpage_caller_path_is_rejected() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let text = fixture.page("source", "note.txt", b"text");
    assert!(flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![text, a]).is_err());
    assert!(!fixture.data.join("book_bookmarks.db").exists());
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[("0001_a.png", b"a"), ("note.txt", b"text")],
    );
}

#[cfg(windows)]
fn set_book_test_attributes(
    path: &Path,
    attributes: windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
) {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::SetFileAttributesW;
    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    unsafe { SetFileAttributesW(windows::core::PCWSTR(wide.as_ptr()), attributes) }.unwrap();
}

#[test]
#[cfg(windows)]
fn reorder_hidden_only_is_page_but_hidden_system_is_untouched() {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let hidden = fixture.page("source", "0002_b.png", b"hidden");
    let system = fixture.page("source", "0000_os.png", b"system");
    let c = fixture.page("source", "0003_c.png", b"c");
    set_book_test_attributes(&hidden, FILE_ATTRIBUTE_HIDDEN);
    set_book_test_attributes(&system, FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
    let result = flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![c, a]).unwrap();
    let BookOpResult::Reordered {
        count,
        hidden_pages,
        edit_moves,
        ..
    } = result
    else {
        panic!("expected reorder");
    };
    assert_eq!((count, hidden_pages, edit_moves.len()), (2, 1, 3));
    assert!(edit_moves.iter().all(|mapping| mapping.from != system));
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[
            ("0000_os.png", b"system"),
            ("0001_c.png", b"c"),
            ("0002_b.png", b"hidden"),
            ("0003_a.png", b"a"),
        ],
    );
}

#[test]
#[cfg(windows)]
fn reorder_unchanged_hidden_page_can_stay_exclusively_open() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let hidden = fixture.page("source", "0002_b.png", b"hidden");
    let c = fixture.page("source", "0003_c.png", b"c");
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&hidden)
        .unwrap();
    let result = flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![c, a]).unwrap();
    assert!(matches!(
        result,
        BookOpResult::Reordered {
            hidden_pages: 1,
            ..
        }
    ));
    drop(lock);
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[
            ("0001_c.png", b"c"),
            ("0002_b.png", b"hidden"),
            ("0003_a.png", b"a"),
        ],
    );
}

#[test]
fn reorder_unchanged_names_succeeds_with_empty_plan_and_no_journal() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let b = fixture.page("source", "0002_b.png", b"b");
    let bookmarks = fixture.bookmark("source", "0002_b.png");
    let folder = fixture.root.join("source");
    let mappings = plan_reorder_paths(&folder, &[a.clone(), b.clone()]).unwrap();
    for label in ["reorder", "commit", "compact"] {
        assert!(
            plan_reorder_filesystem_steps(&folder, &mappings, "test", label)
                .unwrap()
                .is_empty()
        );
    }
    let result = flush_reorder_at(&fixture.data, folder.clone(), vec![a, b]).unwrap();
    let BookOpResult::Reordered {
        count,
        hidden_pages,
        edit_moves,
        bookmark_migration_journal_id,
        metadata,
        ..
    } = result
    else {
        panic!("expected reorder");
    };
    assert_eq!((count, hidden_pages, edit_moves.len()), (2, 0, 2));
    assert!(edit_moves.iter().all(|mapping| mapping.from == mapping.to));
    assert!(metadata.errors.is_empty());
    assert!(bookmark_migration_journal_id.is_none());
    let rows: usize = bookmarks
        .query_row(
            "SELECT COUNT(*) FROM book_bookmark_path_migrations",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
    assert_hidden_page_files(&folder, &[("0001_a.png", b"a"), ("0002_b.png", b"b")]);
}

#[test]
fn move_hidden_same_name_reuses_selected_old_path_without_stealing_metadata_or_bookmark() {
    let fixture = Fixture::new();
    let selected = fixture.page("source", "0001_same.png", b"selected");
    let hidden = fixture.page("source", "0002_same.png", b"hidden");
    fixture.seed(&selected, "selected");
    fixture.seed(&hidden, "hidden");
    let bookmarks = fixture.bookmark("source", "0002_same.png");
    drop(fixture.bookmark("source", "0001_same.png"));
    let result = transfer_pages_between_books_at(
        &fixture.data,
        fixture.root.clone(),
        fixture.root.join("source"),
        vec![selected.clone()],
        vec![selected.clone()],
        "target".into(),
        BookTransferKind::Move,
    )
    .unwrap();
    let BookOpResult::Transfer(summary) = result else {
        panic!("expected transfer");
    };
    assert_metadata(&summary.metadata);
    assert!(summary.source_entries.is_empty());
    fixture.assert_page(&selected, Some("hidden"));
    fixture.assert_page(&hidden, None);
    fixture.assert_page(&fixture.root.join("target/0001_same.png"), Some("selected"));
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[("0001_same.png", b"hidden")],
    );
    assert_hidden_page_files(
        &fixture.root.join("target"),
        &[("0001_same.png", b"selected")],
    );
    let mappings = summary
        .edit_moves
        .iter()
        .map(|mapping| (mapping.from.clone(), mapping.to.clone()))
        .collect::<Vec<_>>();
    crate::book_bookmarks::migrate_paths_at(&fixture.data.join("book_bookmarks.db"), &mappings)
        .unwrap();
    // Relative paths become identical, but the two bookmark IDs retain their owners.
    for (id, book) in [(1, "source"), (2, "target")] {
        let (container, relative, hint): (String, String, usize) = bookmarks.query_row(
            "SELECT container_key, page_value, page_index_hint FROM book_bookmarks WHERE id = ?1",
            [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(
            container,
            crate::path_key::normalize_keep_drive(&fixture.root.join(book))
        );
        assert_eq!(relative, "0001_same.png");
        assert_eq!(hint, 0);
    }
}

#[test]
fn reorder_parent_case_alias_makes_no_filesystem_steps() {
    let fixture = Fixture::new();
    fixture.page("source", "0001_a.png", b"a");
    let folder = fixture.root.join("source");
    let original = vec![PathBuf::from(folder.to_string_lossy().to_uppercase()).join("0001_a.png")];
    let mappings = plan_reorder_paths(&folder, &original).unwrap();
    assert!(
        plan_reorder_filesystem_steps(&folder, &mappings, "test", "reorder")
            .unwrap()
            .is_empty()
    );
    validate_reorder_destinations(&mappings, &original).unwrap();
}

#[test]
fn move_compact_conflict_rejected_before_any_change_or_journal() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    fixture.page("source", "0002_b.png", b"hidden");
    let c = fixture.page("source", "0003_c.png", b"c");
    let folder = fixture.root.join("source");
    fs::create_dir(folder.join("0001_b.png")).unwrap();
    fs::write(folder.join("0001_b.png/keep.txt"), b"conflict").unwrap();
    let db = fixture.bookmark("source", "0002_b.png");
    let result = transfer_pages_between_books_at(
        &fixture.data,
        fixture.root.clone(),
        folder.clone(),
        vec![a.clone(), c],
        vec![a],
        "target".into(),
        BookTransferKind::Move,
    );
    assert_eq!(
        result.unwrap_err(),
        "「0001_b.png」という別の項目が本の中にあるため、番号を付け直せません。移動するか名前を変えてからやり直してください"
    );
    assert!(!fixture.root.join("target").exists());
    let rows: usize = db
        .query_row(
            "SELECT COUNT(*) FROM book_bookmark_path_migrations",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
    let actual = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let bytes = if entry.file_type().unwrap().is_dir() {
                fs::read(entry.path().join("keep.txt")).unwrap()
            } else {
                fs::read(entry.path()).unwrap()
            };
            (name, bytes)
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let expected = [
        ("0001_a.png", b"a".as_slice()),
        ("0002_b.png", b"hidden"),
        ("0003_c.png", b"c"),
        ("0001_b.png", b"conflict"),
    ]
    .into_iter()
    .map(|(name, bytes)| (name.to_owned(), bytes.to_vec()))
    .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(actual, expected);
}

#[test]
#[cfg(windows)]
fn reorder_protected_final_name_rejected_without_journal() {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    let fixture = Fixture::new();
    let protected = fixture.page("source", "0001_a.png", b"protected");
    let a = fixture.page("source", "0002_a.png", b"a");
    set_book_test_attributes(&protected, FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
    assert_eq!(
        flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![a]).unwrap_err(),
        "「0001_a.png」という別の項目が本の中にあるため、番号を付け直せません。移動するか名前を変えてからやり直してください"
    );
    assert!(!fixture.data.join("book_bookmarks.db").exists());
    assert_hidden_page_files(
        &fixture.root.join("source"),
        &[("0001_a.png", b"protected"), ("0002_a.png", b"a")],
    );
}

#[test]
fn reorder_caller_page_replaced_by_directory_is_rejected() {
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    let folder_page = fixture.root.join("source/0002_b.png");
    fs::create_dir(&folder_page).unwrap();
    fs::write(folder_page.join("keep.txt"), b"keep").unwrap();
    assert!(
        flush_reorder_at(
            &fixture.data,
            fixture.root.join("source"),
            vec![a.clone(), folder_page.clone()],
        )
        .is_err()
    );
    assert_eq!(fs::read(a).unwrap(), b"a");
    assert_eq!(fs::read(folder_page.join("keep.txt")).unwrap(), b"keep");
    assert!(!fixture.data.join("book_bookmarks.db").exists());
}

#[test]
#[cfg(windows)]
fn reorder_caller_page_now_protected_is_rejected() {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    let fixture = Fixture::new();
    let a = fixture.page("source", "0001_a.png", b"a");
    set_book_test_attributes(&a, FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
    assert!(flush_reorder_at(&fixture.data, fixture.root.join("source"), vec![a]).is_err());
    assert_hidden_page_files(&fixture.root.join("source"), &[("0001_a.png", b"a")]);
    assert!(!fixture.data.join("book_bookmarks.db").exists());
}

#[test]
fn folder1246_book_manager_parks_old_rows_before_source_wins_and_returns_preparation_on_fs_failure()
{
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            RENAME1246_BEFORE_FS.with(|hook| *hook.borrow_mut() = None);
        }
    }
    for fail in [false, true] {
        let fixture = Fixture::new();
        let source = fixture.page("source", "0001_same.jpg", b"B");
        fixture.seed(&source, "B");
        let old = fixture.root.join("target/0001_same.jpg");
        fixture.seed(&old, "A");
        let _reset = Reset;
        if fail {
            let moved = fixture.root.join("externally-moved");
            RENAME1246_BEFORE_FS.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move |from| fs::rename(from, &moved).unwrap()))
            });
        }
        let result = rename_book_at(&fixture.data, &fixture.root, "source", "target").unwrap();
        let parking = match result {
            BookOpResult::Renamed {
                parking, metadata, ..
            } if !fail => {
                assert_metadata(&metadata);
                parking.unwrap()
            }
            BookOpResult::RenamePreparationFailed { parking, error, .. } if fail => {
                assert!(!error.is_empty());
                parking
            }
            result => panic!("unexpected {result:?}"),
        };
        assert!(
            parking.report.migration.errors.is_empty(),
            "{:?}",
            parking.report.migration.errors
        );
        fixture.assert_page(&parking.report.parked_path.join("0001_same.jpg"), Some("A"));
        fixture.assert_page(if fail { &source } else { &old }, Some("B"));
    }
}
#[test]
fn folder1246_book_manager_loaded_only_parent_backup_is_preparation_material() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let fixture = Fixture::new();
    fixture.page("source", "0001_same.jpg", b"B");
    let loaded = std::collections::HashMap::from([(
        crate::path_key::normalize_keep_drive(&fixture.root),
        vec!["target".to_owned()],
    )]);
    let result = rename_book_at_with_backup(
        &fixture.data,
        &fixture.root,
        "source",
        "target",
        true,
        loaded,
        false,
    )
    .unwrap();
    let BookOpResult::Renamed {
        parking: Some(parking),
        ..
    } = result
    else {
        panic!("rename")
    };
    assert_eq!(
        parking.report.scope,
        crate::rename_key_migration::StaleDestinationScope::All
    );
}

#[test]
fn folder1246_book_manager_shared_drive_keeps_existing_replacement_rules_and_parks_origins() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            crate::rename_key_migration::FOLDER1246_OTHER_FIXED_DRIVE.with(|p| p.set(None));
        }
    }
    for converted in [false, true] {
        let f = Fixture::new();
        let b = f.page("source", "0001_same.jpg", b"B");
        let a = f.root.join("target/0001_same.jpg");
        f.seed(&b, "B");
        f.seed(&a, "A");
        for (page, label) in [(&a, "A"), (&b, "B")] {
            crate::book_page_origin::OriginWriter::new(&f.data)
                .prepare_destination(
                    page,
                    crate::book_page_origin::BookPageOrigin::Recorded(
                        crate::book_page_origin::PageOrigin::File(f.root.join(label)),
                    ),
                )
                .unwrap();
        }
        crate::book_composition::initialize_database_at(&f.data.join("book_composition.db"))
            .unwrap();
        let comps = Connection::open(f.data.join("book_composition.db")).unwrap();
        for (name, label) in [("source", "B.jpg"), ("target", "A.jpg")] {
            let value = crate::book_composition::BookComposition::new(
                crate::book_composition::ReadingDirection::Ltr,
                vec![crate::book_composition::CompositionPageRef::RelativePath {
                    path: label.into(),
                }],
            );
            crate::book_composition::store::replace_row_in(
                &comps,
                "book_compositions",
                &crate::path_key::normalize_keep_drive(&f.root.join(name)),
                &crate::book_composition::PageDomain::ImageFolder,
                &value,
            )
            .unwrap();
        }
        if converted {
            let src = f.root.join("target/old.rar");
            f.identity.execute("INSERT INTO edit_origin(file_key,size,head_hash,hashed_mtime,kind,last_edit_at) VALUES (?1,0,'',0,'convertible',0)",[crate::path_key::normalize_keep_drive(&src)]).unwrap();
            let cache = crate::archive_cache::cache_zip_path_for_data_dir(&f.data, &src);
            f.adjustment
                .execute(
                    "INSERT INTO page_params(page_path,params_json) VALUES (?1,'old-cache')",
                    [crate::adjustment_db::normalize_path(&PathBuf::from(
                        format!("{}::p.jpg", cache.display()),
                    ))],
                )
                .unwrap();
        }
        let marks = f.bookmark("source", "0001_same.jpg");
        drop(f.bookmark("target", "0001_same.jpg"));
        marks
            .execute(
                "UPDATE book_bookmarks SET title=CASE WHEN container_key=?1 THEN 'B' ELSE 'A' END",
                [crate::path_key::normalize_keep_drive(
                    &f.root.join("source"),
                )],
            )
            .unwrap();
        // Only a store whose key drops the drive letter is shared with the other drive.
        for (name, label) in [("source", "B"), ("target", "A")] {
            f.trim
                .execute(
                    "INSERT INTO view_trim_books (book_key, state_json) VALUES (?1, ?2)",
                    params![crate::path_key::normalize(&f.root.join(name)), label],
                )
                .unwrap();
        }
        crate::rename_key_migration::FOLDER1246_OTHER_FIXED_DRIVE.with(|p| p.set(Some(true)));
        let _reset = Reset;
        let result = rename_book_at(&f.data, &f.root, "source", "target").unwrap();
        let BookOpResult::Renamed {
            parking: Some(parking),
            edit_moves,
            metadata,
            ..
        } = result
        else {
            panic!("rename")
        };
        assert_metadata(&metadata);
        assert_eq!(
            parking.report.scope,
            if converted {
                crate::rename_key_migration::StaleDestinationScope::OriginsOnly
            } else {
                crate::rename_key_migration::StaleDestinationScope::KeepDriveOnly
            }
        );
        f.assert_page(&a, Some("B"));
        for (page, label) in [
            (&a, "B"),
            (&parking.report.parked_path.join("0001_same.jpg"), "A"),
        ] {
            assert_eq!(
                crate::book_page_origin::read(&f.data, page).unwrap(),
                Some(crate::book_page_origin::PageOrigin::File(
                    f.root.join(label)
                ))
            );
        }
        // The app moves the book's own page order through this service when it adopts
        // the rename result (`apply_book_page_edit_moves_with_journal_and_cache`).
        let (service, owner) =
            crate::book_composition::BookCompositionService::spawn_at(f.data.clone(), None)
                .unwrap();
        service
            .rename_book_root_with_collision(
                &f.root.join("source"),
                &f.root.join("target"),
                crate::rename_key_migration::PathMigrationCollision::SourceWins,
            )
            .unwrap();
        // The reply of a later read shows that the move has been written.
        let _ = service
            .prepare(
                crate::book_scope::BookScopeKey::folder(&f.root.join("target")).unwrap(),
                crate::book_composition::PageDomain::ImageFolder,
            )
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        owner.shutdown_and_join();
        let composition = |path: &Path| {
            comps
                .query_row(
                    "SELECT composition_json FROM book_compositions WHERE book_key=?1",
                    [crate::path_key::normalize_keep_drive(path)],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .unwrap()
        };
        let json = composition(&f.root.join("target")).unwrap();
        assert!(json.contains("B.jpg"));
        assert!(!json.contains("A.jpg"));
        assert_eq!(composition(&f.root.join("source")), None);
        // Only when the old rows are left in place (another drive shares them) does
        // the renamed book replace the old book's page order, as it did before.
        assert_eq!(
            composition(&parking.report.parked_path).map(|json| json.contains("A.jpg")),
            (!converted).then_some(true)
        );
        let shared = f
            .trim
            .prepare("SELECT book_key, state_json FROM view_trim_books")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            shared,
            [(
                crate::path_key::normalize(&f.root.join("target")),
                "B".to_owned()
            )]
        );
        let mappings = edit_moves
            .iter()
            .map(|m| (m.from.clone(), m.to.clone()))
            .collect::<Vec<_>>();
        crate::book_bookmarks::migrate_paths_at(&f.data.join("book_bookmarks.db"), &mappings)
            .unwrap();
        let got = marks
            .prepare("SELECT container_key,page_value,title FROM book_bookmarks ORDER BY 1,2")
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let target = crate::path_key::normalize_keep_drive(&f.root.join("target"));
        let mut expected = vec![(
            target,
            "0001_same.jpg".to_owned(),
            if converted {
                "A".to_owned()
            } else {
                "B".to_owned()
            },
        )];
        if !converted {
            expected.push((
                crate::path_key::normalize_keep_drive(&parking.report.parked_path),
                "0001_same.jpg".to_owned(),
                "A".to_owned(),
            ));
        }
        expected.sort();
        assert_eq!(got, expected);
    }
}

#[test]
fn folder1246_book_manager_case_only_rename_never_parks_its_own_rows_or_backup() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let f = Fixture::new();
    let page = f.page("Source", "0001_same.jpg", b"B");
    f.seed(&page, "B");
    let loaded = std::collections::HashMap::from([(
        crate::path_key::normalize_keep_drive(&f.root),
        vec!["source".into()],
    )]);
    let result =
        rename_book_at_with_backup(&f.data, &f.root, "Source", "source", true, loaded, false)
            .unwrap();
    let BookOpResult::Renamed {
        parking, metadata, ..
    } = result
    else {
        panic!("rename")
    };
    assert!(parking.is_none());
    assert_metadata(&metadata);
    f.assert_page(&f.root.join("source/0001_same.jpg"), Some("B"));
}
