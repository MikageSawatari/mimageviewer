// Included inside indexer_manager::tests to exercise the real restart owner.
#[test]
fn comparison_rebuild_reservation_restores_inventory_rows_on_skipped_restart() {
    let t = TempDir::new().unwrap();
    let root = t.path().join("photos");
    let favorite = mk_fav("photos", &root, true);
    released_list_fixture(t.path(), &[favorite.clone()], None, false);
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &[favorite.clone()],
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        true,
    )
    .unwrap();
    list_ready(&manager);
    let key = crate::search_index_db::normalize_path(&root.join("a.png"));
    // Break only this disposable store, then use the same typed error boundary
    // as the feed (whose per-reason notification test covers the call itself).
    rusqlite::Connection::open(t.path().join("fts_meta.db"))
        .unwrap()
        .execute_batch("DROP TABLE files")
        .unwrap();
    let scope = crate::metadata_ownership::OwnedRange {
        root: crate::metadata_ownership::root_key(&root),
        exclusions: vec![],
    };
    let error = manager.meta_db.list_range_files(&scope).unwrap_err();
    crate::index_list_compare::CompareError::IndexMetadata(error).report(&manager.writer);
    assert!(manager.meta_db.tantivy_rebuild_pending().unwrap());
    manager.runtime.shutdown();
    // A real restart is another process. In this one, the finalizer still maps the
    // old index files until every worker of the first manager has let them go.
    let writer = Arc::downgrade(&manager.writer);
    let fts = Arc::downgrade(&manager.fts);
    drop(manager);
    wait_until("store finalizer released", || {
        writer.strong_count() == 0 && fts.strong_count() == 0
    });
    let (restarted, log) = crate::logger::capture_for_test(|| {
        IndexerManager::new_at_with_options(
            t.path(),
            &[favorite.clone()],
            Default::default(),
            Arc::new(ActivityGate::new(0)),
            vec![],
            true,
        )
    });
    let mut restarted = restarted.unwrap_or_else(|| panic!("restart failed: {log:#?}"));
    list_ready(&restarted);
    assert!(restarted.all_stats()[0].stats.initial_scan_skipped);
    assert!(restarted.meta_db.get(&key).unwrap().is_some());
    assert_eq!(restarted.fts.searcher().num_docs(), 1);
    assert!(!restarted.meta_db.tantivy_rebuild_pending().unwrap());
    restarted.runtime.shutdown();
}
