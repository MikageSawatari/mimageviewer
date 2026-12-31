// Included in manager::tests. The released schema/fingerprint fixture is frozen in migration tests.
fn coverage_search_released(manager: &IndexerManager) -> Vec<String> {
    crate::metadata_reconfiguration::tests::coverage_search(
        manager,
        &manager
            .all_stats()
            .iter()
            .map(|s| s.favorite_id)
            .collect::<Vec<_>>(),
    )
}
struct CoverageFolders(std::path::PathBuf, Arc<std::sync::Mutex<Vec<String>>>);
impl CoverageFolders {
    fn new(root: &std::path::Path) -> Self {
        let paths = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = paths.clone();
        crate::search_walker::set_read_dir_hook(
            root,
            Arc::new(move |p| {
                observed
                    .lock()
                    .unwrap()
                    .push(crate::metadata_ownership::root_key(p))
            }),
        );
        Self(root.to_owned(), paths)
    }
    fn paths(&self) -> Vec<String> {
        let mut paths = self.1.lock().unwrap().clone();
        paths.sort();
        paths
    }
}
impl Drop for CoverageFolders {
    fn drop(&mut self) {
        crate::search_walker::clear_read_dir_hook(&self.0);
    }
}
#[test]
fn removing_nested_favorite_directory_uses_the_outer_list_place_for_index_deletion() {
    let t = TempDir::new().unwrap();
    let outer = t.path().join("photos");
    let inner = outer.join("inner");
    let favorites = [mk_fav("outer", &outer, true), mk_fav("inner", &inner, true)];
    released_list_fixture(t.path(), &favorites, None, false);
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &favorites,
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        true,
    )
    .unwrap();
    list_ready(&manager);
    let key = crate::search_index_db::normalize_path(&inner.join("a.png"));
    std::fs::remove_dir_all(&inner).unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while manager.meta_db.get(&key).unwrap().is_some() {
        assert!(
            Instant::now() < deadline,
            "inner index retained a deleted directory"
        );
        let view = manager.runtime.shared.state.lock().unwrap();
        drop(
            manager
                .runtime
                .shared
                .changed
                .wait_timeout(view, Duration::from_millis(20))
                .unwrap(),
        );
    }
    assert_eq!(manager.fts.searcher().num_docs(), 1);
    manager.runtime.shutdown();
}
fn list_ready(manager: &IndexerManager) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if !manager.is_reconciling()
            && manager
                .all_stats()
                .iter()
                .all(|s| s.stats.initial_scan_done)
        {
            break;
        }
        assert!(Instant::now() < deadline, "list startup did not finish");
        let view = manager.runtime.shared.state.lock().unwrap();
        drop(
            manager
                .runtime
                .shared
                .changed
                .wait_timeout(view, Duration::from_millis(20))
                .unwrap(),
        );
    }
}
pub(crate) fn released_list_fixture(
    data: &std::path::Path,
    favorites: &[FavoriteEntry],
    missing_marker: Option<Uuid>,
    failed: bool,
) {
    let connection = rusqlite::Connection::open(data.join("fts_meta.db")).unwrap();
    connection
        .execute_batch(crate::file_list_migration::tests::RELEASED)
        .unwrap();
    let fts = FtsIndex::open_at(&data.join("fts_index")).unwrap();
    let mut writer = fts.writer().unwrap();
    let ownership = crate::metadata_ownership::metadata_ownership(favorites, &[]);
    for favorite in favorites {
        let path = favorite.path.join("a.png");
        std::fs::create_dir_all(&favorite.path).unwrap();
        image::RgbImage::new(2, 2).save(&path).unwrap();
        let crate::index_candidate::CandidateObservation::Eligible(c) =
            crate::index_candidate::observe_candidate(
                &path,
                crate::search_index_db::normalize_path(&path),
                None,
                &mut crate::path_key::ExistingPathCasingCache::default(),
                &crate::search_walker::FsWalkerIo,
            )
            .unwrap()
        else {
            panic!("candidate")
        };
        connection
            .execute(
                "INSERT INTO files VALUES(?1,?2,?3,1,?4,?5,0,12,1,?6)",
                rusqlite::params![
                    c.key,
                    favorite.id.to_string(),
                    favorite.path.to_string_lossy(),
                    c.diff_mtime,
                    c.diff_size,
                    i64::from(failed)
                ],
            )
            .unwrap();
        upsert_doc(
            &writer,
            fts.fields(),
            &IndexDoc {
                path: c.key,
                display_path: path.to_string_lossy().into_owned(),
                container: Container::Fs,
                zip_entry: String::new(),
                favorite_id: favorite.id,
                kind: IndexKind::Image,
                mtime: c.diff_mtime,
                file_size: c.diff_size,
                norms: crate::ingest_text::PerSourceText {
                    name: "released".into(),
                    ..Default::default()
                },
            },
        )
        .unwrap();
        if Some(favorite.id) != missing_marker {
            crate::file_list_migration::tests::released_marker(
                &connection,
                &ownership,
                favorite.id,
                &crate::indexer_supervisor::fts_scan_extensions(),
            );
        }
    }
    writer.commit().unwrap();
}
#[test]
fn list_manager_released_startup_skip_and_default_preserve_docs_without_reingest() {
    for skip in [true, false] {
        let t = TempDir::new().unwrap();
        let root = t.path().join("photos");
        let f = mk_fav("photos", &root, true);
        released_list_fixture(t.path(), &[f.clone()], None, false);
        let folders = CoverageFolders::new(t.path());
        let mut manager = IndexerManager::new_at_with_options(
            t.path(),
            &[f],
            Default::default(),
            Arc::new(ActivityGate::new(0)),
            vec![],
            skip,
        )
        .unwrap();
        list_ready(&manager);
        assert_eq!(
            crate::file_list_test_probe::count(&root),
            usize::from(!skip)
        );
        assert_eq!(manager.fts.searcher().num_docs(), 1);
        assert_eq!(manager.all_stats()[0].stats.ingested_ok, 0);
        assert_eq!(manager.all_stats()[0].stats.initial_scan_skipped, skip);
        assert_eq!(
            folders.paths(),
            if skip {
                vec![]
            } else {
                vec![crate::metadata_ownership::root_key(&root)]
            }
        );
        assert_eq!(
            coverage_search_released(&manager),
            vec![crate::metadata_reconfiguration::tests::display_path(
                &root.join("a.png")
            )]
        );
        let list =
            crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
        assert!(list.walked(&root).unwrap().is_some());
        let rows = list
            .read_range(&crate::metadata_ownership::OwnedRange {
                root: crate::metadata_ownership::root_key(&root),
                exclusions: vec![],
            })
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].body_size.is_some(), !skip);
        assert_eq!(rows[0].body_mtime_ms.is_some(), !skip);
        assert_eq!(rows[0].real_path.is_some(), !skip);
        manager.runtime.shutdown();
    }
}
#[test]
fn list_manager_missing_inner_marker_walks_shared_place_only_and_retries_failed_rows() {
    let t = TempDir::new().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("inner");
    let other = t.path().join("other");
    let fs = vec![
        mk_fav("outer", &root, true),
        mk_fav("inner", &inner, true),
        mk_fav("other", &other, true),
    ];
    released_list_fixture(t.path(), &fs, Some(fs[1].id), false);
    let folders = CoverageFolders::new(t.path());
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &fs,
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        true,
    )
    .unwrap();
    list_ready(&manager);
    assert_eq!(crate::file_list_test_probe::count(&root), 2);
    assert_eq!(crate::file_list_test_probe::count(&other), 0);
    assert_eq!(manager.fts.searcher().num_docs(), 3);
    let mut expected = vec![
        crate::metadata_ownership::root_key(&root),
        crate::metadata_ownership::root_key(&inner),
    ];
    expected.sort();
    assert_eq!(folders.paths(), expected);
    assert_eq!(coverage_search_released(&manager).len(), 3);
    manager.runtime.shutdown();
}
#[test]
fn list_manager_migrated_unavailable_place_never_deletes_existing_index_rows() {
    let t = TempDir::new().unwrap();
    let root = t.path().join("photos");
    let f = mk_fav("photos", &root, true);
    released_list_fixture(t.path(), &[f.clone()], None, false);
    std::fs::rename(&root, t.path().join("offline")).unwrap();
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &[f],
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        true,
    )
    .unwrap();
    list_ready(&manager);
    assert_eq!(manager.fts.searcher().num_docs(), 1);
    assert_eq!(
        manager
            .meta_db
            .list_all_paths_for_favorite(manager.all_stats()[0].favorite_id)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db"))
            .unwrap()
            .directory_images(&root)
            .unwrap()
            .len(),
        1
    );
    manager.runtime.shutdown();
}
#[test]
fn list_manager_failed_released_row_and_old_version_rebuild_follow_startup_order() {
    for old_version in [false, true] {
        let t = TempDir::new().unwrap();
        let root = t.path().join("photos");
        let f = mk_fav("photos", &root, true);
        released_list_fixture(t.path(), &[f.clone()], None, !old_version);
        if old_version {
            rusqlite::Connection::open(t.path().join("fts_meta.db"))
                .unwrap()
                .pragma_update(None, "user_version", 11)
                .unwrap();
        }
        let mut manager = IndexerManager::new_at_with_options(
            t.path(),
            &[f],
            Default::default(),
            Arc::new(ActivityGate::new(0)),
            vec![],
            true,
        )
        .unwrap();
        list_ready(&manager);
        assert_eq!(manager.fts.searcher().num_docs(), 1);
        assert_eq!(manager.all_stats()[0].stats.ingested_ok, 1);
        assert_eq!(
            crate::file_list_test_probe::count(&root),
            usize::from(old_version)
        );
        manager.runtime.shutdown();
    }
}

#[test]
fn list_manager_released_mixed_types_keep_books_and_retry_failure_without_walk() {
    let t = TempDir::new().unwrap();
    let root = t.path().join("photos");
    let favorite = mk_fav("photos", &root, true);
    released_list_fixture(t.path(), &[favorite.clone()], None, true);
    let conn = rusqlite::Connection::open(t.path().join("fts_meta.db")).unwrap();
    let fts = FtsIndex::open_at(&t.path().join("fts_index")).unwrap();
    {
        let mut writer = fts.writer().unwrap();
        for (name, kind) in [
            ("page.pdf", IndexKind::Pdf),
            ("page.epub", IndexKind::Pdf),
            ("video.mp4", IndexKind::Video),
            ("audio.mp3", IndexKind::Audio),
            ("book.zip", IndexKind::Zip),
            ("folder", IndexKind::Folder),
        ] {
            let path = root.join(name);
            if kind == IndexKind::Folder {
                std::fs::create_dir(&path).unwrap();
            } else {
                std::fs::write(&path, b"fixture").unwrap();
            }
            let metadata = std::fs::metadata(&path).unwrap();
            let mtime = metadata
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            let size = if kind == IndexKind::Folder {
                0
            } else {
                metadata.len() as i64
            };
            let key = crate::search_index_db::normalize_path(&path);
            conn.execute(
                "INSERT INTO files VALUES(?1,?2,?3,?4,?5,?6,0,12,1,0)",
                rusqlite::params![
                    key,
                    favorite.id.to_string(),
                    root.to_string_lossy(),
                    kind.to_i64(),
                    mtime,
                    size
                ],
            )
            .unwrap();
            upsert_doc(
                &writer,
                fts.fields(),
                &IndexDoc {
                    path: key,
                    display_path: path.to_string_lossy().into_owned(),
                    container: Container::Fs,
                    zip_entry: String::new(),
                    favorite_id: favorite.id,
                    kind,
                    mtime,
                    file_size: size,
                    norms: Default::default(),
                },
            )
            .unwrap();
        }
        writer.commit().unwrap();
    }
    drop(fts);
    drop(conn);
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &[favorite],
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        true,
    )
    .unwrap();
    list_ready(&manager);
    assert_eq!(crate::file_list_test_probe::count(&root), 0);
    assert_eq!(manager.fts.searcher().num_docs(), 7);
    assert_eq!(manager.all_stats()[0].stats.ingested_ok, 1);
    let list = crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    assert_eq!(
        list.read_range(&crate::metadata_ownership::OwnedRange {
            root: crate::metadata_ownership::root_key(&root),
            exclusions: vec![]
        })
        .unwrap()
        .len(),
        5
    );
    manager.runtime.shutdown();
}

#[test]
fn list_manager_replays_changes_collected_while_migration_is_in_progress() {
    let t = TempDir::new().unwrap();
    let root = t.path().join("photos");
    let favorite = mk_fav("photos", &root, true);
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("a.txt"), b"caption").unwrap();
    released_list_fixture(t.path(), &[favorite.clone()], None, false);
    let old = root.join("old");
    let new = root.join("new");
    std::fs::create_dir(&old).unwrap();
    image::RgbImage::new(2, 2)
        .save(old.join("child.png"))
        .unwrap();
    let source = t.path().join("fts_meta.db");
    {
        let path = old.join("child.png");
        let metadata = std::fs::metadata(&path).unwrap();
        let mtime = metadata
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let size = metadata.len() as i64;
        let key = crate::search_index_db::normalize_path(&path);
        let conn = rusqlite::Connection::open(&source).unwrap();
        conn.execute(
            "INSERT INTO files VALUES(?1,?2,?3,1,?4,?5,0,12,1,0)",
            rusqlite::params![
                key,
                favorite.id.to_string(),
                root.to_string_lossy(),
                mtime,
                size
            ],
        )
        .unwrap();
        let fts = FtsIndex::open_at(&t.path().join("fts_index")).unwrap();
        let mut writer = fts.writer().unwrap();
        upsert_doc(
            &writer,
            fts.fields(),
            &IndexDoc {
                path: key,
                display_path: path.to_string_lossy().into_owned(),
                container: Container::Fs,
                zip_entry: String::new(),
                favorite_id: favorite.id,
                kind: IndexKind::Image,
                mtime,
                file_size: size,
                norms: Default::default(),
            },
        )
        .unwrap();
        writer.commit().unwrap();
    }
    let deleted = root.join("deleted.png");
    std::fs::copy(root.join("a.png"), &deleted).unwrap();
    {
        let key = crate::search_index_db::normalize_path(&deleted);
        let source_key = crate::search_index_db::normalize_path(&root.join("a.png"));
        let connection = rusqlite::Connection::open(&source).unwrap();
        connection.execute("INSERT INTO files SELECT ?1,favorite_id,favorite_root,kind,mtime,file_size,indexed_at,index_version,index_generation,status FROM files WHERE path=?2",rusqlite::params![key,source_key]).unwrap();
        let fts = FtsIndex::open_at(&t.path().join("fts_index")).unwrap();
        let mut writer = fts.writer().unwrap();
        upsert_doc(
            &writer,
            fts.fields(),
            &IndexDoc {
                path: key,
                display_path: deleted.to_string_lossy().into_owned(),
                container: Container::Fs,
                zip_entry: String::new(),
                favorite_id: favorite.id,
                kind: IndexKind::Image,
                mtime: 0,
                file_size: 0,
                norms: Default::default(),
            },
        )
        .unwrap();
        writer.commit().unwrap();
    }
    let (registered, watching) = crossbeam_channel::bounded(1);
    crate::file_list_supervisor::set_watch_ready_hook(
        &root,
        Arc::new(move || registered.send(()).unwrap()),
    );
    let hook_root = root.clone();
    let hook_old = old.clone();
    let hook_new = new.clone();
    crate::file_list_migration::set_checkpoint_hook(
        source,
        Arc::new(move |_| {
            watching.recv_timeout(Duration::from_secs(10)).unwrap();
            std::fs::remove_file(hook_root.join("a.txt")).unwrap();
            std::fs::remove_file(hook_root.join("deleted.png")).unwrap();
            image::RgbImage::new(5, 3)
                .save(hook_root.join("a.png"))
                .unwrap();
            std::fs::rename(&hook_old, &hook_new).unwrap();
            image::RgbImage::new(2, 2)
                .save(hook_root.join("fresh.png"))
                .unwrap();
        }),
    );
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &[favorite],
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        true,
    )
    .unwrap();
    list_ready(&manager);
    let current = crate::index_candidate::observe_candidate(
        &root.join("a.png"),
        crate::search_index_db::normalize_path(&root.join("a.png")),
        None,
        &mut crate::path_key::ExistingPathCasingCache::default(),
        &crate::search_walker::FsWalkerIo,
    )
    .unwrap();
    let crate::index_candidate::CandidateObservation::Eligible(current) = current else {
        panic!("image")
    };
    let deadline = Instant::now() + Duration::from_secs(120);
    // The notices are handled one by one, so wait for each of them: the removed
    // sidecar changes the signature of a.png and not the number of documents.
    loop {
        if manager.fts.searcher().num_docs() == 3
            && manager
                .meta_db
                .get(&crate::search_index_db::normalize_path(&deleted))
                .unwrap()
                .is_none()
            && manager
                .meta_db
                .get(&crate::search_index_db::normalize_path(
                    &old.join("child.png"),
                ))
                .unwrap()
                .is_none()
            && manager
                .meta_db
                .get(&crate::search_index_db::normalize_path(
                    &root.join("fresh.png"),
                ))
                .unwrap()
                .is_some()
            && manager
                .meta_db
                .get(&crate::search_index_db::normalize_path(
                    &new.join("child.png"),
                ))
                .unwrap()
                .is_some()
            && manager
                .meta_db
                .get(&current.key)
                .unwrap()
                .is_some_and(|row| row.file_size == current.diff_size)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Held watch changes were not replayed"
        );
        let state = manager.runtime.shared.state.lock().unwrap();
        drop(
            manager
                .runtime
                .shared
                .changed
                .wait_timeout(state, Duration::from_millis(20))
                .unwrap(),
        );
    }
    assert!(manager.all_stats()[0].stats.initial_scan_skipped);
    let list = crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    assert!(list.directory_images(&old).unwrap().is_empty());
    assert_eq!(list.directory_images(&new).unwrap().len(), 1);
    manager.runtime.shutdown();
}

#[test]
fn stopping_only_item_index_does_not_revoke_the_places_similar_registration() {
    let t = TempDir::new().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    image::RgbImage::new(2, 2).save(root.join("a.png")).unwrap();
    let mut favorite = mk_fav("photos", &root, true);
    favorite.auto_index_similar = true;
    let similar = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = similar.notifier();
    let (meta, fts) =
        open_stores_with_rebuild_sync(t.path(), "place ownership test", None).unwrap();
    let gate = Arc::new(ActivityGate::new(0));
    gate.set_paused(true);
    let mut manager = IndexerManager::new_with_stores(
        t.path().join("ai_caption.db"),
        meta,
        fts,
        &[favorite.clone()],
        Default::default(),
        gate,
        vec![],
        Some(notifier.clone()),
        Some(crate::pdf_passwords::PdfPasswordStore::empty_for_test()),
        None,
        false,
        None,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while !manager.all_stats().iter().any(|s| s.stats.in_full_scan) {
        assert!(Instant::now() < deadline, "place did not queue its walk");
        let view = manager.runtime.shared.state.lock().unwrap();
        drop(
            manager
                .runtime
                .shared
                .changed
                .wait_timeout(view, Duration::from_millis(20))
                .unwrap(),
        );
    }
    assert!(notifier.watch_is_ready_for_test(favorite.id));
    let control = manager.runtime.shared.state.lock().unwrap().controls[&favorite.id].clone();
    control.signal_stop();
    assert!(control.is_cancelled());
    while !control.snapshot_stats().initial_scan_done {
        assert!(
            Instant::now() < deadline,
            "item-only stop left initial work waiting"
        );
        let view = manager.runtime.shared.state.lock().unwrap();
        drop(
            manager
                .runtime
                .shared
                .changed
                .wait_timeout(view, Duration::from_millis(20))
                .unwrap(),
        );
    }
    assert_eq!(
        control.snapshot_stats().last_full_outcome,
        Some(crate::indexer_supervisor::FullScanOutcome::Stopped)
    );
    assert!(notifier.watch_is_ready_for_test(favorite.id));
    manager.runtime.shutdown();
    assert!(!notifier.watch_is_ready_for_test(favorite.id));
}

#[test]
fn skipped_startup_restores_missing_caption_book_even_when_caption_was_already_indexed() {
    let t = TempDir::new().unwrap();
    let root = t.path().join("photos");
    let favorite = mk_fav("photos", &root, true);
    released_list_fixture(t.path(), &[favorite.clone()], None, false);
    let book = root.join("book.zip");
    std::fs::write(&book, b"book").unwrap();
    let caption_path = t.path().join("ai_caption.db");
    let _captions = crate::ai_caption_db::CaptionDb::open_at(&caption_path).unwrap();
    crate::index_candidate::tests::save_caption(
        &caption_path,
        &crate::search_index_db::normalize_path(&book),
    );
    rusqlite::Connection::open(&caption_path)
        .unwrap()
        .execute("UPDATE captions SET indexed=1", [])
        .unwrap();
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &[favorite],
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        true,
    )
    .unwrap();
    list_ready(&manager);
    assert!(manager.all_stats()[0].stats.initial_scan_skipped);
    assert_eq!(crate::file_list_test_probe::count(&root), 0);
    assert_eq!(manager.fts.searcher().num_docs(), 2);
    manager.runtime.shutdown();
}
