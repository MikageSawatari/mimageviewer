// ?1.1246 ?10: all filesystem paths are disposable; safety probes are injected.
fn folder1246_probe(data: &Path, b: &Path, a: &Path, shared: bool) -> StaleDestinationReport {
    park_stale_destination_in_range_with_probes_at(
        data,
        b,
        a,
        "20261228-213045",
        StaleDestinationRange::Folder,
        None,
        false,
        false,
        false,
        false,
        |_| Ok(false),
        |_| Ok(false),
        |_| Ok(shared),
    )
}
fn folder1246_put(data: &Path, table: &str, path: &Path, value: &str) {
    let store = STORES.iter().find(|store| store.table == table).unwrap();
    open(data, store.file)
        .execute(
            &format!(
                "INSERT INTO {} ({}, payload) VALUES (?1,?2)",
                store.table, store.column
            ),
            rusqlite::params![store.normalize_path(path), value],
        )
        .unwrap();
}
fn folder1246_get(data: &Path, table: &str, path: &Path) -> Option<String> {
    let store = STORES.iter().find(|store| store.table == table).unwrap();
    open(data, store.file)
        .query_row(
            &format!(
                "SELECT payload FROM {} WHERE {}=?1",
                store.table, store.column
            ),
            [store.normalize_path(path)],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
}
fn folder1246_ledger(data: &Path, source: &Path) {
    open(data, "content_identity.db").execute("INSERT INTO edit_origin(file_key,size,head_hash,hashed_mtime,kind,last_edit_at) VALUES (?1,0,'',0,'convertible',0)", [crate::path_key::normalize_keep_drive(source)]).unwrap();
}
#[test]
fn folder1246_empty_and_unsafe_destinations_do_not_write_or_probe() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("A");
    let b = dir.path().join("B");
    for state in 0..4 {
        let report = park_stale_destination_in_range_with_probes_at(
            dir.path(),
            if state == 1 { &a } else { &b },
            &a,
            "20261228-213045",
            StaleDestinationRange::Folder,
            None,
            false,
            false,
            false,
            false,
            |_| {
                if state == 2 {
                    Ok(true)
                } else if state == 3 {
                    Err(std::io::Error::other("unknown"))
                } else {
                    Ok(false)
                }
            },
            |_| panic!("empty/unsafe must not enumerate parent"),
            |_| panic!("empty/unsafe must not probe drives"),
        );
        assert_eq!(report.scope, StaleDestinationScope::None);
        assert_eq!(report.migration.rows, 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
#[test]
fn folder1246_descendants_preview_restore_and_post_rename_writes_survive() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for has_a in [false, true] {
        for has_b in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let a = dir.path().join("A");
            let b = dir.path().join("B");
            rename1227_empty_stores(dir.path(), &a);
            let faces = [
                "page.jpg",
                "child/book.zip::page.jpg",
                "child/doc.pdf::page/1",
            ];
            for face in faces {
                for table in [
                    "ratings",
                    "page_params",
                    "export_crop_pages",
                    "item_tags",
                    "view_trim_pages",
                ] {
                    if has_a {
                        folder1246_put(dir.path(), table, &a.join(face), "A");
                    }
                    if has_b {
                        folder1246_put(dir.path(), table, &b.join(face), "B");
                    }
                }
                if has_a {
                    insert_copy_test_edit_preview(
                        &open(dir.path(), "edit_preview_cache.db"),
                        dir.path(),
                        &crate::adjustment_db::normalize_path(&a.join(face)),
                        "A preview",
                    );
                }
            }
            for sibling in ["A2/page.jpg", "A (2)/page.jpg", "A.zip::page.jpg"] {
                folder1246_put(
                    dir.path(),
                    "page_params",
                    &dir.path().join(sibling),
                    "neighbor",
                );
            }
            let parked = folder1246_probe(dir.path(), &b, &a, false);
            assert!(
                parked.migration.errors.is_empty(),
                "{:?}",
                parked.migration.errors
            );
            let migrated = run_at_with_shape(dir.path(), &b, &a, true);
            assert!(migrated.errors.is_empty(), "{:?}", migrated.errors);
            for face in faces {
                for table in [
                    "ratings",
                    "page_params",
                    "export_crop_pages",
                    "item_tags",
                    "view_trim_pages",
                ] {
                    assert_eq!(
                        folder1246_get(dir.path(), table, &a.join(face)).as_deref(),
                        has_b.then_some("B")
                    );
                    assert_eq!(
                        folder1246_get(dir.path(), table, &parked.parked_path.join(face))
                            .as_deref(),
                        has_a.then_some("A")
                    );
                }
                if has_a {
                    let restore = dir.path().join("restored").join(face);
                    let copy = copy_stores_at(
                        dir.path(),
                        &[StoreCopyPathMapping::exact(
                            &parked.parked_path.join(face),
                            &restore,
                        )],
                    );
                    assert!(copy.errors.is_empty(), "{:?}", copy.errors);
                    for table in [
                        "ratings",
                        "page_params",
                        "export_crop_pages",
                        "item_tags",
                        "view_trim_pages",
                    ] {
                        assert_eq!(
                            folder1246_get(dir.path(), table, &restore).as_deref(),
                            Some("A")
                        );
                    }
                    let cached: String = open(dir.path(), "edit_preview_cache.db")
                        .query_row(
                            "SELECT cached_path FROM edit_previews WHERE item_key=?1",
                            [crate::adjustment_db::normalize_path(&restore)],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(std::fs::read(cached).unwrap(), b"A preview");
                }
            }
            for sibling in ["A2/page.jpg", "A (2)/page.jpg", "A.zip::page.jpg"] {
                assert_eq!(
                    folder1246_get(dir.path(), "page_params", &dir.path().join(sibling)).as_deref(),
                    Some("neighbor")
                );
            }
            // An edit accepted after Shell must win even when the source migration is replayed.
            let conn = open(dir.path(), "adjustment.db");
            conn.execute(
                "UPDATE page_params SET payload='after' WHERE page_path=?1",
                [crate::adjustment_db::normalize_path(&a.join(faces[0]))],
            )
            .unwrap();
            let replay = run_at_with_shape(dir.path(), &b, &a, true);
            assert!(replay.errors.is_empty());
            assert_eq!(
                folder1246_get(dir.path(), "page_params", &a.join(faces[0])).as_deref(),
                has_b.then_some("after")
            );
        }
    }
}
#[test]
fn folder1246_marked_archives_follow_parent_and_restore_page_copy() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for own_archive in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("P");
        let q = dir.path().join("Q");
        let a = p.join(if own_archive { "A.rar" } else { "A" });
        let b = p.join("B");
        rename1227_empty_stores(dir.path(), &a);
        let source = if own_archive {
            a.clone()
        } else {
            a.join("child/book.rar")
        };
        folder1246_ledger(dir.path(), &source);
        let old_cache = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &source);
        folder1246_put(
            dir.path(),
            "page_params",
            &PathBuf::from(format!("{}::p.jpg", old_cache.display())),
            "old archive page",
        );
        let parked = folder1246_probe(dir.path(), &b, &a, false);
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        assert_eq!(parked.cache_pairs.len(), 1);
        let marked_source = if own_archive {
            parked.parked_path.clone()
        } else {
            parked.parked_path.join("child/book.rar")
        };

        let before_restore = dir.path().join("before/book.rar");
        let before_cache =
            crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &before_restore);
        let marked_cache =
            crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &marked_source);
        let before = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(&marked_source, &before_restore),
                StoreCopyPathMapping::virtual_prefix(&marked_cache, &before_cache),
            ],
        );
        assert!(before.errors.is_empty(), "{:?}", before.errors);
        assert_eq!(
            folder1246_get(
                dir.path(),
                "page_params",
                &PathBuf::from(format!("{}::p.jpg", before_cache.display()))
            )
            .as_deref(),
            Some("old archive page")
        );
        #[cfg(windows)]
        let foreign = {
            let mut key =
                crate::path_key::normalize_keep_drive(&parked.parked_path.join("foreign.rar"));
            let letter = if key.starts_with('c') { "d" } else { "c" };
            key.replace_range(..1, letter);
            let source = PathBuf::from(key);
            folder1246_ledger(dir.path(), &source);
            let cache = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &source);
            let page = PathBuf::from(format!("{}::foreign.jpg", cache.display()));
            folder1246_put(dir.path(), "page_params", &page, "foreign");
            (source, page)
        };
        let migrated = run_at_with_shape(dir.path(), &p, &q, true);
        assert!(migrated.errors.is_empty(), "{:?}", migrated.errors);
        #[cfg(windows)]
        {
            assert_eq!(
                folder1246_get(dir.path(), "page_params", &foreign.1).as_deref(),
                Some("foreign")
            );
            let count: usize = open(dir.path(), "content_identity.db")
                .query_row(
                    "SELECT COUNT(*) FROM edit_origin WHERE file_key=?1",
                    [crate::path_key::normalize_keep_drive(&foreign.0)],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1);
        }

        let new_source = q.join(marked_source.strip_prefix(&p).unwrap());
        let new_cache = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &new_source);
        let page = PathBuf::from(format!("{}::p.jpg", new_cache.display()));
        assert_eq!(
            folder1246_get(dir.path(), "page_params", &page).as_deref(),
            Some("old archive page")
        );
        let restored = dir.path().join("restored/book.rar");
        let restored_cache =
            crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &restored);
        let copy = copy_stores_at(
            dir.path(),
            &[
                StoreCopyPathMapping::exact(&new_source, &restored),
                StoreCopyPathMapping::virtual_prefix(&new_cache, &restored_cache),
            ],
        );
        assert!(copy.errors.is_empty(), "{:?}", copy.errors);
        assert_eq!(
            folder1246_get(
                dir.path(),
                "page_params",
                &PathBuf::from(format!("{}::p.jpg", restored_cache.display()))
            )
            .as_deref(),
            Some("old archive page")
        );
        // Newly opened unmarked sources must never be added by a later worker.
        folder1246_ledger(dir.path(), &p.join("new.rar"));
        assert!(
            converted_archives::stale_folder_cache_pairs(dir.path(), &p, &q, true)
                .unwrap()
                .is_empty()
        );
    }
}
#[test]
fn folder1246_shared_drive_always_parks_origins_without_losing_old_rows() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for converted in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        rename1227_empty_stores(dir.path(), &a);
        folder1246_put(
            dir.path(),
            "book_page_origins",
            &a.join("page.jpg"),
            "A origin",
        );
        folder1246_put(
            dir.path(),
            "book_page_origins",
            &b.join("page.jpg"),
            "B origin",
        );
        folder1246_put(dir.path(), "book_resume", &a, "shared");
        folder1246_put(dir.path(), "page_params", &a.join("page.jpg"), "old edit");
        if converted {
            let source = a.join("book.rar");
            folder1246_ledger(dir.path(), &source);
            let cache = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &source);
            folder1246_put(
                dir.path(),
                "page_params",
                &PathBuf::from(format!("{}::p.jpg", cache.display())),
                "cache",
            );
        }
        let parked = folder1246_probe(dir.path(), &b, &a, true);
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        assert_eq!(
            parked.scope,
            if converted {
                StaleDestinationScope::OriginsOnly
            } else {
                StaleDestinationScope::KeepDriveOnly
            }
        );
        assert_eq!(
            folder1246_get(
                dir.path(),
                "book_page_origins",
                &parked.parked_path.join("page.jpg")
            )
            .as_deref(),
            Some("A origin")
        );
        assert_eq!(
            folder1246_get(dir.path(), "book_page_origins", &b.join("page.jpg")).as_deref(),
            Some("B origin")
        );
        assert_eq!(
            folder1246_get(dir.path(), "book_resume", &a).as_deref(),
            Some("shared")
        );
        let moved = run_at_with_origin_destination(dir.path(), &b, &a, true, &[], true);
        assert!(moved.errors.is_empty(), "{:?}", moved.errors);
        assert_eq!(
            folder1246_get(dir.path(), "book_page_origins", &a.join("page.jpg")).as_deref(),
            Some("B origin")
        );
        assert_eq!(
            folder1246_get(
                dir.path(),
                "book_page_origins",
                &parked.parked_path.join("page.jpg")
            )
            .as_deref(),
            Some("A origin")
        );
    }
}
#[test]
fn folder1246_dotted_names_and_intermediate_markers_are_display_only_decoded() {
    let root = Path::new("parent/Vol.1");
    let marked = stale_destination_parked_path_in_range(
        root,
        "20261228-213045",
        StaleDestinationRange::Folder,
    );
    assert_eq!(
        marked.file_name().unwrap().to_str().unwrap(),
        "Vol.1 (前の項目 20261228-213045)"
    );
    assert_eq!(
        stale_destination_original_path(&marked.join("child/page.jpg")),
        Some(root.join("child/page.jpg"))
    );
    assert_eq!(
        stale_destination_original_path(&marked),
        Some(root.to_path_buf())
    );
}

#[test]
fn folder1246_chapter_resume_only_and_existing_case_alias_do_not_lose_rows() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for unsafe_parent in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        rename1227_empty_stores(dir.path(), &a);
        let key = crate::book_resume_key::BookResumeKey::archive(
            &a.join("nested/book.zip"),
            &["chapter".to_owned()],
        )
        .unwrap()
        .storage_key();
        let db = open(dir.path(), "book_resume.db");
        db.execute(
            "INSERT INTO book_resume(path,payload) VALUES (?1,'chapter')",
            [&key],
        )
        .unwrap();
        let parked = park_stale_destination_in_range_with_probes_at(
            dir.path(),
            &b,
            &a,
            "20261228-213045",
            StaleDestinationRange::Folder,
            None,
            false,
            false,
            false,
            false,
            |_| Ok(false),
            |_| Ok(unsafe_parent),
            |_| panic!("chapter scopes keep drives"),
        );
        assert!(
            parked.migration.errors.is_empty(),
            "{:?}",
            parked.migration.errors
        );
        let moved = crate::book_resume_key::BookResumeKey::archive(
            &parked.parked_path.join("nested/book.zip"),
            &["chapter".to_owned()],
        )
        .unwrap()
        .storage_key();
        let paths = db
            .prepare("SELECT path FROM book_resume")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(paths, vec![if unsafe_parent { key } else { moved }]);
    }
}
#[test]
fn folder1246_existing_empty_databases_remain_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("A");
    let b = dir.path().join("B");
    rename1227_empty_stores(dir.path(), &a);
    let before = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect::<Vec<_>>();
    let parked = park_stale_destination_in_range_with_probes_at(
        dir.path(),
        &b,
        &a,
        "20261228-213045",
        StaleDestinationRange::Folder,
        None,
        false,
        false,
        false,
        false,
        |_| Ok(false),
        |_| panic!("no parent probe"),
        |_| panic!("no drive probe"),
    );
    assert_eq!(parked.scope, StaleDestinationScope::None);
    assert_eq!(parked.migration.rows, 0);
    for (path, bytes) in before {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}
#[test]
fn folder1246_conversion_ledger_only_nested_archives_and_foreign_drive_are_distinguished() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("P/A");
    let b = dir.path().join("P/B");
    rename1227_empty_stores(dir.path(), &a);
    let cache_db = open(dir.path(), "archive_cache.db");
    cache_db
        .execute_batch(
            "CREATE TABLE converted_archives(src_path_key TEXT PRIMARY KEY, src_path TEXT)",
        )
        .unwrap();
    for rel in ["same.rar", "child/only-a.rar"] {
        let source = a.join(rel);
        let key = crate::path_key::normalize(&source);
        cache_db
            .execute(
                "INSERT INTO converted_archives VALUES (?1,?2)",
                rusqlite::params![key, source.to_string_lossy()],
            )
            .unwrap();
        let cache = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &source);
        folder1246_put(
            dir.path(),
            "page_params",
            &PathBuf::from(format!("{}::p.jpg", cache.display())),
            "A cache",
        );
        if rel == "same.rar" {
            let b_cache =
                crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &b.join(rel));
            folder1246_put(
                dir.path(),
                "page_params",
                &PathBuf::from(format!("{}::p.jpg", b_cache.display())),
                "B cache",
            );
        }
    }
    // No disk access to this synthetic drive path: both ledgers are checked by their full source owner.
    let mut foreign = crate::path_key::normalize_keep_drive(&a.join("foreign.rar"));
    if foreign.as_bytes().get(1) == Some(&b':') {
        let letter = if foreign.starts_with('c') { "d" } else { "c" };
        foreign.replace_range(..1, letter);
    }
    cache_db
        .execute(
            "INSERT INTO converted_archives VALUES (?1,?2)",
            rusqlite::params![crate::path_key::normalize(Path::new(&foreign)), foreign],
        )
        .unwrap();
    let pairs = converted_archives::stale_folder_cache_pairs(
        dir.path(),
        &a,
        &a.with_file_name("parked"),
        false,
    )
    .unwrap();
    #[cfg(windows)]
    assert_eq!(pairs.len(), 2);
    #[cfg(not(windows))]
    assert_eq!(pairs.len(), 3);
    let parked = folder1246_probe(dir.path(), &b, &a, false);
    assert!(
        parked.migration.errors.is_empty(),
        "{:?}",
        parked.migration.errors
    );
    let report =
        run_at_with_converted_archives(dir.path(), &b, &a, true, &[PathBuf::from("same.rar")]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    for rel in ["same.rar", "child/only-a.rar"] {
        let cache = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &a.join(rel));
        let old = crate::archive_cache::cache_zip_path_for_data_dir(
            dir.path(),
            &parked.parked_path.join(rel),
        );
        assert_eq!(
            folder1246_get(
                dir.path(),
                "page_params",
                &PathBuf::from(format!("{}::p.jpg", cache.display()))
            )
            .as_deref(),
            if rel == "same.rar" {
                Some("B cache")
            } else {
                None
            }
        );
        assert_eq!(
            folder1246_get(
                dir.path(),
                "page_params",
                &PathBuf::from(format!("{}::p.jpg", old.display()))
            )
            .as_deref(),
            Some("A cache")
        );
    }
}
#[test]
fn folder1246_origin_protection_survives_journal_reload_before_migration() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for converted in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        rename1227_empty_stores(dir.path(), &a);
        folder1246_put(dir.path(), "book_page_origins", &a.join("p.jpg"), "A");
        folder1246_put(dir.path(), "book_page_origins", &b.join("p.jpg"), "B");
        folder1246_put(dir.path(), "book_resume", &a, "shared");
        if converted {
            let src = a.join("old.rar");
            folder1246_ledger(dir.path(), &src);
            let cache = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &src);
            folder1246_put(
                dir.path(),
                "page_params",
                &PathBuf::from(format!("{}::p.jpg", cache.display())),
                "cache",
            );
        }
        let parked = folder1246_probe(dir.path(), &b, &a, true);
        assert!(parked.migration.errors.is_empty());
        let mut job = PathMigrationJob::shell_rename(b.clone(), a.clone(), true);
        job.origin_destination_was_absent = true;
        journal_save(dir.path(), &[job]).unwrap();
        assert_eq!(
            folder1246_get(
                dir.path(),
                "book_page_origins",
                &parked.parked_path.join("p.jpg")
            )
            .as_deref(),
            Some("A")
        );
        assert_eq!(
            folder1246_get(dir.path(), "book_page_origins", &b.join("p.jpg")).as_deref(),
            Some("B")
        );
        for job in journal_load(dir.path()).unwrap() {
            let (old, new) = job.generic_pair().unwrap();
            let report = run_at_with_origin_destination(
                dir.path(),
                old,
                new,
                true,
                &[],
                job.origin_destination_was_absent,
            );
            assert!(report.errors.is_empty());
        }
        assert_eq!(
            folder1246_get(dir.path(), "book_page_origins", &a.join("p.jpg")).as_deref(),
            Some("B")
        );
        assert_eq!(
            folder1246_get(
                dir.path(),
                "book_page_origins",
                &parked.parked_path.join("p.jpg")
            )
            .as_deref(),
            Some("A")
        );
    }
}

#[test]
fn folder1246_post_shell_edit_wins_in_normal_and_journal_replay() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for replay in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        rename1227_empty_stores(dir.path(), &a);
        folder1246_put(dir.path(), "page_params", &a.join("p.jpg"), "A");
        folder1246_put(dir.path(), "page_params", &b.join("p.jpg"), "B");
        let parked = folder1246_probe(dir.path(), &b, &a, false);
        assert!(parked.migration.errors.is_empty());
        folder1246_put(dir.path(), "page_params", &a.join("p.jpg"), "after-Shell");
        let job = PathMigrationJob::shell_rename(b.clone(), a.clone(), true);
        let jobs = if replay {
            journal_save(dir.path(), &[job]).unwrap();
            journal_load(dir.path()).unwrap()
        } else {
            vec![job]
        };
        for job in jobs {
            let (old, new) = job.generic_pair().unwrap();
            let report = run_at_with_shape(dir.path(), old, new, true);
            assert!(report.errors.is_empty());
        }
        assert_eq!(
            folder1246_get(dir.path(), "page_params", &a.join("p.jpg")).as_deref(),
            Some("after-Shell")
        );
        assert_eq!(
            folder1246_get(dir.path(), "page_params", &parked.parked_path.join("p.jpg")).as_deref(),
            Some("A")
        );
    }
}

#[test]
fn folder1246_rows_are_unchanged_for_case_only_existing_unknown_and_case_sensitive_alias() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for reason in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        rename1227_empty_stores(dir.path(), &a);
        folder1246_put(dir.path(), "page_params", &a.join("p.jpg"), "A");
        let report = park_stale_destination_in_range_with_probes_at(
            dir.path(),
            if reason == 0 { &a } else { &b },
            &a,
            "20261228-213045",
            StaleDestinationRange::Folder,
            None,
            false,
            false,
            false,
            false,
            |_| {
                if reason == 2 {
                    Err(std::io::Error::other("unknown"))
                } else {
                    Ok(reason == 1)
                }
            },
            |_| Ok(reason == 3),
            |_| panic!("unsafe must not probe drives"),
        );
        assert_eq!(report.scope, StaleDestinationScope::None);
        assert_eq!(report.migration.rows, 0);
        assert_eq!(
            folder1246_get(dir.path(), "page_params", &a.join("p.jpg")).as_deref(),
            Some("A")
        );
        let count: usize = open(dir.path(), "adjustment.db")
            .query_row("SELECT COUNT(*) FROM page_params", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }
}
#[test]
fn folder1246_post_shell_rar_page_edit_wins_even_when_migration_is_loaded_from_journal() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for replay in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        rename1227_empty_stores(dir.path(), &a);
        folder1246_ledger(dir.path(), &a.join("book.rar"));
        let ac = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &a.join("book.rar"));
        let bc = crate::archive_cache::cache_zip_path_for_data_dir(dir.path(), &b.join("book.rar"));
        let page = |path: &Path| PathBuf::from(format!("{}::p.jpg", path.display()));
        folder1246_put(dir.path(), "page_params", &page(&ac), "A");
        folder1246_put(dir.path(), "page_params", &page(&bc), "B");
        let parked = folder1246_probe(dir.path(), &b, &a, false);
        assert!(parked.migration.errors.is_empty());
        folder1246_put(dir.path(), "page_params", &page(&ac), "after-Shell");
        let mut job = PathMigrationJob::shell_rename(b, a, true);
        job.converted_archive_rels = vec![PathBuf::from("book.rar")];
        let jobs = if replay {
            journal_save(dir.path(), &[job]).unwrap();
            journal_load(dir.path()).unwrap()
        } else {
            vec![job]
        };
        for job in jobs {
            let (old, new) = job.generic_pair().unwrap();
            let report = run_at_with_converted_archives(
                dir.path(),
                old,
                new,
                true,
                &job.converted_archive_rels,
            );
            assert!(report.errors.is_empty(), "{:?}", report.errors);
        }
        assert_eq!(
            folder1246_get(dir.path(), "page_params", &page(&ac)).as_deref(),
            Some("after-Shell")
        );
        let pc = crate::archive_cache::cache_zip_path_for_data_dir(
            dir.path(),
            &parked.parked_path.join("book.rar"),
        );
        assert_eq!(
            folder1246_get(dir.path(), "page_params", &page(&pc)).as_deref(),
            Some("A")
        );
    }
}

#[test]
fn folder1246_unreadable_archive_ledger_is_reported_by_the_parent_rename() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("content_identity.db"), b"not a database").unwrap();
    let report = run_at_with_shape(dir.path(), &dir.path().join("P"), &dir.path().join("Q"), true);
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.starts_with("parked archive ledger: ")),
        "{:?}",
        report.errors
    );
}
