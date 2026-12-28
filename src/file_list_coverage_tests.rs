// Included in metadata_reconfiguration::tests. Fixtures remain frozen at v6.6.
use crate::indexer_manager::IndexerManager as CoverageManager;
pub(crate) fn coverage_search(manager: &CoverageManager, ids: &[Uuid]) -> Vec<String> {
    coverage_search_word(manager, ids, "released")
}
fn coverage_search_word(manager: &CoverageManager, ids: &[Uuid], word: &str) -> Vec<String> {
    let search = manager.spawn_search(word.into(), ids.to_vec(), Default::default(), None);
    let mut paths = Vec::new();
    loop {
        match search.rx.recv_timeout(Duration::from_secs(120)).unwrap() {
            crate::global_search::SearchStreamEvent::Batch { hits, .. } => {
                paths.extend(hits.into_iter().map(|h| h.path))
            }
            crate::global_search::SearchStreamEvent::Done { .. } => break,
            crate::global_search::SearchStreamEvent::Error(e) => panic!("search: {e}"),
        }
    }
    paths.sort();
    paths
}
/// Search returns the stored display spelling, not the normalized key.
pub(crate) fn display_path(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}
fn coverage_fixture(data: &std::path::Path, fs: &[FavoriteEntry]) {
    crate::indexer_manager::tests::released_list_fixture(data, fs, None, false);
}

#[cfg(windows)]
#[test]
fn released_index_reread_keeps_one_document_and_original_display_path() {
    released_index_reread(false);
}
/// The device namespace is readable, but its spelling cannot be restored.
#[cfg(windows)]
#[test]
fn released_index_reread_keeps_one_document_when_spelling_cannot_be_restored() {
    released_index_reread(true);
}
#[cfg(windows)]
fn released_index_reread(device: bool) {
    let t = tempfile::tempdir().unwrap();
    let native = t.path().join("photos");
    assert!(
        matches!(native.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
    );
    let root = if device {
        PathBuf::from(format!(r"\\.\{}", native.display()))
    } else {
        native
    };
    let f = favorite(921, root.clone(), true);
    coverage_fixture(t.path(), &[f.clone()]);
    let image = root.join("a.png");
    let original = display_path(&image);
    let old_size = std::fs::metadata(&image).unwrap().len();
    image::RgbImage::from_fn(31, 29, |x, y| image::Rgb([x as u8, y as u8, (x * y) as u8]))
        .save(&image)
        .unwrap();
    assert_ne!(std::fs::metadata(&image).unwrap().len(), old_size);
    let manager = CoverageManager::new_at_with_options(
        t.path(),
        &[f.clone()],
        Default::default(),
        Arc::new(crate::activity_gate::ActivityGate::new(0)),
        vec![],
        false,
    )
    .unwrap();
    reconfiguration_wait("released reread", || {
        !manager.is_reconciling()
            && manager
                .all_stats()
                .iter()
                .all(|s| s.stats.initial_scan_done)
    });
    assert_eq!(manager.all_stats()[0].stats.ingested_ok, 1);
    assert_eq!(manager.clone_fts_index().searcher().num_docs(), 1);
    let conn = rusqlite::Connection::open(t.path().join("fts_meta.db")).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        coverage_search_word(&manager, &[f.id], "png"),
        vec![original]
    );
    assert!(coverage_search(&manager, &[f.id]).is_empty());
    drop(conn);
    coverage_closed(manager);
}
fn coverage_manager(
    data: &std::path::Path,
    fs: &[FavoriteEntry],
    excluded: Vec<PathBuf>,
) -> CoverageManager {
    let manager = CoverageManager::new_at_with_options(
        data,
        fs,
        Default::default(),
        Arc::new(crate::activity_gate::ActivityGate::new(0)),
        excluded,
        true,
    )
    .unwrap();
    reconfiguration_wait("manager startup", || {
        !manager.is_reconciling()
            && manager
                .all_stats()
                .iter()
                .all(|s| s.stats.initial_scan_done)
    });
    manager
}
fn coverage_closed(manager: CoverageManager) {
    let writer = Arc::downgrade(&manager.clone_shared_writer());
    let fts = Arc::downgrade(&manager.clone_fts_index());
    drop(manager);
    reconfiguration_wait("old coverage stores released", || {
        writer.strong_count() == 0 && fts.strong_count() == 0
    });
}
fn coverage_rows(
    data: &std::path::Path,
    root: &std::path::Path,
) -> Vec<crate::file_list_db::ListFile> {
    crate::file_list_db::FileListDb::open_at(&data.join("file_list.db"))
        .unwrap()
        .read_range(&crate::metadata_ownership::OwnedRange {
            root: root_key(root),
            exclusions: vec![],
        })
        .unwrap()
}

#[test]
fn coverage_nested_complete_markers_skip_every_folder_and_preserve_search_paths() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let fs = [
        favorite(901, root.clone(), true),
        favorite(902, root.join("inner"), true),
    ];
    coverage_fixture(t.path(), &fs);
    let reads = ReconfigurationReads::new(t.path());
    let manager = coverage_manager(t.path(), &fs, vec![]);
    assert!(reads.take().is_empty());
    let mut expected = fs
        .iter()
        .map(|f| display_path(&f.path.join("a.png")))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(
        coverage_search(&manager, &fs.iter().map(|f| f.id).collect::<Vec<_>>()),
        expected
    );
    assert_eq!(coverage_rows(t.path(), &root).len(), 2);
    assert!(list_mark(t.path(), &root).is_some());
    assert!(list_mark(t.path(), &fs[1].path).is_none());
    assert!(manager.all_stats().iter().all(|s| s.stats.ingested_ok == 0));
    coverage_closed(manager);
}
#[test]
fn coverage_legacy_fingerprint_mismatch_walks_once_for_extensions_or_exclusions() {
    for mode in ["extensions", "exclusions"] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("photos");
        let f = favorite(903, root.clone(), true);
        coverage_fixture(t.path(), &[f.clone()]);
        if mode == "extensions" {
            let conn = rusqlite::Connection::open(t.path().join("fts_meta.db")).unwrap();
            let marker = serde_json::to_string(&(
                root_key(&root),
                f.id.to_string(),
                Vec::<String>::new(),
                12,
                vec!["missing-format"],
                "caption-books-v1",
            ))
            .unwrap();
            conn.execute("UPDATE scanned_once SET fingerprint=?1", [marker])
                .unwrap();
        }
        let reads = ReconfigurationReads::new(t.path());
        let excluded = if mode == "exclusions" {
            vec![root.join("private")]
        } else {
            vec![]
        };
        let manager = coverage_manager(t.path(), &[f], excluded);
        assert_eq!(reads.take(), vec![root_key(&root)], "{mode}");
        assert!(!manager.all_stats()[0].stats.initial_scan_skipped);
        assert_eq!(coverage_rows(t.path(), &root).len(), 1);
        coverage_closed(manager);
    }
}
#[test]
fn coverage_released_versions_and_pending_rebuild_before_migration_then_walk_once() {
    for (version, pending) in [(10, false), (11, false), (12, true)] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("photos");
        let f = favorite(904, root.clone(), true);
        coverage_fixture(t.path(), &[f.clone()]);
        let conn = rusqlite::Connection::open(t.path().join("fts_meta.db")).unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        if pending {
            conn.execute(
                "INSERT INTO index_state VALUES('tantivy_rebuild_pending',1)",
                [],
            )
            .unwrap();
        }
        drop(conn);
        let reads = ReconfigurationReads::new(t.path());
        let manager = coverage_manager(t.path(), &[f], vec![]);
        assert_eq!(reads.take(), vec![root_key(&root)]);
        assert_eq!(manager.all_stats()[0].stats.ingested_ok, 1);
        assert_eq!(manager.clone_fts_index().searcher().num_docs(), 1);
        assert!(!manager.clone_fts_meta().tantivy_rebuild_pending().unwrap());
        coverage_closed(manager);
    }
}
#[test]
fn coverage_unchanged_sidecar_skips_ingest_and_remains_legacy_sql_readable() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("a.txt"), b"same sidecar").unwrap();
    let f = favorite(905, root.clone(), true);
    coverage_fixture(t.path(), &[f.clone()]);
    let reads = ReconfigurationReads::new(t.path());
    let manager = coverage_manager(t.path(), &[f.clone()], vec![]);
    assert!(reads.take().is_empty());
    assert_eq!(manager.all_stats()[0].stats.ingested_ok, 0);
    assert_eq!(
        coverage_search(&manager, &[f.id]),
        vec![display_path(&root.join("a.png"))]
    );
    let conn = rusqlite::Connection::open_with_flags(
        t.path().join("fts_meta.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let row: (String, i64, i64, i64) = conn
        .query_row(
            "SELECT favorite_id,kind,index_version,status FROM files",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(row, (f.id.to_string(), 1, 12, 0));
    let all=conn.prepare("SELECT path,favorite_id,favorite_root,kind,mtime,file_size,indexed_at,index_version,index_generation,status FROM files").unwrap().column_count();
    assert_eq!(all, 10);
    assert_eq!(
        conn.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        12
    );
    let marker: String = conn
        .query_row("SELECT fingerprint FROM scanned_once", [], |r| r.get(0))
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(&marker).unwrap();
    assert_eq!(json[3], 12);
    assert_eq!(json[5], "caption-books-v1");
    drop(conn);
    coverage_closed(manager);
}
#[test]
fn coverage_second_start_does_not_recopy_an_absent_list_path_from_old_index() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let f = favorite(906, root.clone(), true);
    coverage_fixture(t.path(), &[f.clone()]);
    coverage_closed(coverage_manager(t.path(), &[f.clone()], vec![]));
    let image = root.join("a.png");
    std::fs::remove_file(&image).unwrap();
    let list = crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    list.delete_file(&image).unwrap();
    drop(list);
    let copies = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = copies.clone();
    crate::file_list_migration::set_stage_hook(
        &t.path().join("fts_meta.db"),
        Arc::new(move |_| {
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }),
    );
    let reads = ReconfigurationReads::new(t.path());
    let manager = coverage_manager(t.path(), &[f], vec![]);
    assert_eq!(copies.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(reads.take().is_empty());
    assert_eq!(manager.clone_fts_index().searcher().num_docs(), 0);
    assert!(coverage_rows(t.path(), &root).is_empty());
    coverage_closed(manager);
}
#[test]
fn coverage_corrupt_inventory_recovers_without_rebuilding_released_search() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let f = favorite(907, root.clone(), true);
    coverage_fixture(t.path(), &[f.clone()]);
    std::fs::write(t.path().join("file_list.db"), b"broken list").unwrap();
    let reads = ReconfigurationReads::new(t.path());
    let manager = coverage_manager(t.path(), &[f.clone()], vec![]);
    assert!(reads.take().is_empty());
    assert_eq!(manager.all_stats()[0].stats.ingested_ok, 0);
    assert_eq!(
        coverage_search(&manager, &[f.id]),
        vec![display_path(&root.join("a.png"))]
    );
    assert!(!manager.clone_fts_meta().tantivy_rebuild_pending().unwrap());
    assert!(
        std::fs::read_dir(t.path())
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e
                .file_name()
                .to_string_lossy()
                .contains("file_list.db.unreadable-"))
    );
    coverage_closed(manager);
}

#[test]
fn coverage_frozen_migration_defers_add_remove_and_off_until_initial_start() {
    for change in ["add", "remove", "off"] {
        let t = tempfile::tempdir().unwrap();
        let outer = favorite(908, t.path().join("photos"), true);
        let mut inner = favorite(909, outer.path.join("inner"), true);
        let neighbor = favorite(910, t.path().join("neighbor"), true);
        let initial = if change == "add" {
            vec![outer.clone(), neighbor.clone()]
        } else {
            vec![outer.clone(), inner.clone(), neighbor.clone()]
        };
        coverage_fixture(t.path(), &initial);
        std::fs::rename(t.path().join("fts_meta.db"), t.path().join("meta.db")).unwrap();
        std::fs::rename(t.path().join("fts_index"), t.path().join("fts")).unwrap();
        let (entered, copying) = crossbeam_channel::bounded(1);
        let (release, resume) = crossbeam_channel::bounded(0);
        crate::file_list_migration::set_stage_hook(
            &t.path().join("meta.db"),
            Arc::new(move |phase| {
                if phase == "before_copy" {
                    entered.send(()).unwrap();
                    resume.recv().unwrap();
                }
            }),
        );
        if change == "add" {
            reconfiguration_png(&inner.path.join("added.png"));
        }
        let data = stores(t.path());
        let mut config = Configuration::new(&initial, vec![]);
        config.skip_offline_change_scan = true;
        let mut runtime = Runtime::start(data.clone(), config).unwrap();
        copying.recv_timeout(Duration::from_secs(60)).unwrap();
        let next = match change {
            "add" => vec![outer.clone(), inner.clone(), neighbor.clone()],
            "remove" => vec![outer.clone(), neighbor.clone()],
            _ => {
                inner.auto_index_metadata = false;
                vec![outer.clone(), inner.clone(), neighbor.clone()]
            }
        };
        let reads = ReconfigurationReads::new(t.path());
        runtime.submit(Configuration::new(&next, vec![]));
        release.send(()).unwrap();
        reconfiguration_complete(&runtime, t.path(), &[&outer.path, &neighbor.path]);
        let mut folders = reads.take();
        folders.sort();
        let mut expected = vec![root_key(&outer.path), root_key(&inner.path)];
        expected.sort();
        assert_eq!(folders, expected, "{change}");
        let key = root_key(&inner.path.join(if change == "add" {
            "added.png"
        } else {
            "a.png"
        }));
        assert!(reconfiguration_list_has(
            t.path(),
            std::path::Path::new(&key)
        ));
        assert!(has_doc(&data, &key));
        let row = data.meta.get(&key).unwrap().unwrap();
        assert_eq!(
            row.favorite_id,
            if change == "add" { inner.id } else { outer.id }
        );
        assert_eq!(
            runtime
                .shared
                .state
                .lock()
                .unwrap()
                .controls
                .contains_key(&inner.id),
            change == "add"
        );
        runtime.shutdown();
        let writer = Arc::downgrade(&data.writer);
        let fts = Arc::downgrade(&data.fts);
        drop(runtime);
        drop(data);
        reconfiguration_wait("migration settings stores released", || {
            writer.strong_count() == 0 && fts.strong_count() == 0
        });
    }
}

#[test]
fn coverage_index_version_rebuild_retains_completed_inventory_without_walking() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let f = favorite(911, root.clone(), true);
    coverage_fixture(t.path(), &[f.clone()]);
    coverage_closed(coverage_manager(t.path(), &[f.clone()], vec![]));
    let before = coverage_rows(t.path(), &root);
    let mark = list_mark(t.path(), &root);
    rusqlite::Connection::open(t.path().join("fts_meta.db"))
        .unwrap()
        .pragma_update(None, "user_version", 11)
        .unwrap();
    let reads = ReconfigurationReads::new(t.path());
    let manager = coverage_manager(t.path(), &[f], vec![]);
    assert!(reads.take().is_empty());
    assert_eq!(coverage_rows(t.path(), &root), before);
    assert_eq!(list_mark(t.path(), &root), mark);
    assert_eq!(manager.all_stats()[0].stats.ingested_ok, 1);
    assert!(manager.all_stats()[0].stats.initial_scan_skipped);
    assert_eq!(manager.clone_fts_index().searcher().num_docs(), 1);
    coverage_closed(manager);
}
