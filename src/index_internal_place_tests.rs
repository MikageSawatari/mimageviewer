// Included inside indexer_manager::tests; uses the real reconfiguration Owner and feeds.
#[test]
fn explicitly_registered_inner_place_under_internal_name_completes_and_indexes_its_own_images() {
    let t = TempDir::new().unwrap();
    let outer = t.path().join("photos");
    let inner = outer.join("._work/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let image = inner.join("a.png");
    image::RgbImage::new(1, 1).save(&image).unwrap();
    let a = mk_fav("outer", &outer, true);
    let b = mk_fav("inner", &inner, true);
    let mut manager = IndexerManager::new_at_with_options(
        t.path(),
        &[a.clone(), b.clone()],
        Default::default(),
        Arc::new(ActivityGate::new(0)),
        vec![],
        false,
    )
    .unwrap();
    list_ready(&manager);
    let stats = manager.all_stats();
    assert_eq!(stats.len(), 2);
    assert!(
        stats
            .iter()
            .all(|s| s.stats.initial_scan_done && !s.stats.in_full_scan)
    );
    let key = crate::search_index_db::normalize_path(&image);
    let row = manager.meta_db.get(&key).unwrap().unwrap();
    assert_eq!(row.favorite_id, b.id);
    assert_ne!(row.favorite_id, a.id);
    assert_eq!(manager.fts.searcher().num_docs(), 1);
    manager.runtime.shutdown();
}
