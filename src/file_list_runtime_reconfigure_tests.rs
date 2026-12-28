// Included inside file_list_runtime::tests.
fn reconfigure_favorite(id: u128, path: &Path) -> crate::settings::FavoriteEntry {
    crate::settings::FavoriteEntry {
        id: Uuid::from_u128(id),
        name: String::new(),
        path: path.to_owned(),
        cover_auto_crop: Default::default(),
        auto_index_metadata: true,
        auto_index_structure: false,
        auto_index_similar: true,
        auto_index_thumbs: false,
    }
}
fn await_initial(rx: &crossbeam_channel::Receiver<Event>) {
    loop {
        if matches!(
            rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap(),
            Event::Initial { .. }
        ) {
            return;
        }
    }
}
#[test]
fn retained_watch_keeps_similar_registration_and_only_added_removed_keys_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let inner = root.join("inner");
    std::fs::create_dir(&inner).unwrap();
    let similar = crate::similar_index::SimilarIndexManager::new(tmp.path().join("similar"));
    let mut stores = crate::metadata_reconfiguration::tests::stores(tmp.path());
    stores.similar = Some(similar.notifier());
    stores.gate.set_paused(true);
    let a = reconfigure_favorite(1, &root);
    let b = reconfigure_favorite(2, &inner);
    let configure = |favorites: &[crate::settings::FavoriteEntry]| {
        similar.configure(
            favorites,
            crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
            Some(stores.gate.clone()),
            vec![],
        )
    };
    configure(&[a.clone()]);
    let config = Configuration::new(&[a.clone()], vec![]);
    let (tx, rx) = crossbeam_channel::unbounded();
    let router = Router::default();
    let mut owner = Owner::prepare_group_with_source(
        &config,
        HashMap::from([(a.id, tx.clone())]),
        &stores,
        false,
        router.clone(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    await_initial(&rx);
    let token = router.workers_for_test()[&root_key(&root)].clone();
    let calls = similar.notifier().watch_calls_for_test(a.id);
    assert_eq!(calls, vec!["begin", "ready"]);
    let next = Configuration::new(&[a.clone(), b.clone()], vec![]);
    configure(&next.favorites);
    let planned = owner.stop_removed(&next);
    owner.reconfigure(
        &next,
        planned,
        HashMap::from([(a.id, tx.clone())]),
        &stores,
        &HashSet::from([a.id, b.id]),
    );
    await_initial(&rx);
    assert!(Arc::ptr_eq(
        &token,
        &router.workers_for_test()[&root_key(&root)]
    ));
    assert_eq!(similar.notifier().watch_calls_for_test(a.id), calls);
    assert_eq!(
        similar.notifier().watch_calls_for_test(b.id),
        vec!["begin", "ready"]
    );
    configure(&config.favorites);
    let planned = owner.stop_removed(&config);
    owner.reconfigure(
        &config,
        planned,
        HashMap::from([(a.id, tx)]),
        &stores,
        &HashSet::from([a.id, b.id]),
    );
    await_initial(&rx);
    assert_eq!(similar.notifier().watch_calls_for_test(a.id), calls);
    assert_eq!(
        similar.notifier().watch_calls_for_test(b.id),
        vec!["begin", "ready", "revoke"]
    );
    owner.signal_stop();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}
#[test]
fn unchanged_owner_receives_no_plan_command_or_inbox_event() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let stores = crate::metadata_reconfiguration::tests::stores(tmp.path());
    stores.gate.set_paused(true);
    let mut f = reconfigure_favorite(1, &root);
    f.auto_index_similar = false;
    let config = Configuration::new(&[f.clone()], vec![]);
    let (tx, rx) = crossbeam_channel::unbounded();
    let router = Router::default();
    let mut owner = Owner::prepare_group_with_source(
        &config,
        HashMap::from([(f.id, tx.clone())]),
        &stores,
        false,
        router.clone(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    await_initial(&rx);
    loop {
        if matches!(
            rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap(),
            Event::WalkStarted(_)
        ) {
            break;
        }
    }
    while rx.try_recv().is_ok() {}
    let before = router.workers_for_test();
    let planned = owner.stop_removed(&config);
    owner.reconfigure(
        &config,
        planned,
        HashMap::from([(f.id, tx)]),
        &stores,
        &HashSet::new(),
    );
    assert!(Arc::ptr_eq(
        &before[&root_key(&root)],
        &router.workers_for_test()[&root_key(&root)]
    ));
    assert!(rx.try_recv().is_err());
    owner.signal_stop();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

#[test]
fn new_similar_registration_receives_current_unavailable_state_only_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("photos");
    let inner = root.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let manager = crate::similar_index::SimilarIndexManager::new(tmp.path().join("similar"));
    let gate = Arc::new(crate::activity_gate::ActivityGate::new(0));
    gate.set_paused(true);
    let a = reconfigure_favorite(1, &root);
    let b = reconfigure_favorite(2, &inner);
    manager.configure(
        &[a.clone()],
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(gate.clone()),
        vec![],
    );
    let notifier = manager.notifier();
    let old = notifier.begin_watch(a.id, &a.path).unwrap();
    notifier.watch_unavailable(&old, "test watch failure");
    let old_calls = notifier.watch_calls_for_test(a.id);
    manager.configure(
        &[a.clone(), b.clone()],
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(gate),
        vec![],
    );
    let new = notifier.begin_watch(b.id, &b.path).unwrap();
    let config = Configuration::new(&[a.clone(), b.clone()], vec![]);
    let places = plan(&config);
    let mut sink = RoutingSink {
        watch: places.watches[0].clone(),
        places,
        ownership: config.ownership,
        feeds: HashMap::new(),
        similar: vec![(a.id, a.path.clone()), (b.id, b.path.clone())],
        registrations: vec![(a.id, a.path, old), (b.id, b.path.clone(), new.clone())],
        notifier: Some(notifier.clone()),
        added: vec![(b.id, b.path, new)],
    };
    sink.watch_status(Err("test watch failure".into()));
    sink.watch_status(Err("test watch failure".into()));
    assert_eq!(notifier.watch_calls_for_test(a.id), old_calls);
    assert_eq!(
        notifier.watch_calls_for_test(b.id),
        vec!["begin", "unavailable"]
    );
}

#[test]
fn watch_only_to_first_inventory_reserves_migration_before_starting_full() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let stores = crate::metadata_reconfiguration::tests::stores(tmp.path());
    stores.gate.set_paused(true);
    let mut f = reconfigure_favorite(1, &root);
    f.auto_index_metadata = false;
    let config = Configuration::new(&[f.clone()], vec![]);
    let router = Router::default();
    let mut owner = Owner::prepare_group_with_source(
        &config,
        HashMap::new(),
        &stores,
        false,
        router.clone(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    assert!(!tmp.path().join("file_list.db").exists());
    let before = router.workers_for_test();
    f.auto_index_metadata = true;
    let next = Configuration::new(&[f.clone()], vec![]);
    let planned = owner.stop_removed(&next);
    let (tx, rx) = crossbeam_channel::unbounded();
    owner.reconfigure(
        &next,
        planned,
        HashMap::from([(f.id, tx)]),
        &stores,
        &HashSet::from([f.id]),
    );
    let db = FileListDb::open_at(&tmp.path().join("file_list.db")).unwrap();
    assert_eq!(
        db.state(crate::file_list_migration::MIGRATED)
            .unwrap()
            .as_deref(),
        Some("1")
    );
    assert!(Arc::ptr_eq(
        &before[&root_key(&root)],
        &router.workers_for_test()[&root_key(&root)]
    ));
    loop {
        if let Event::Initial {
            walk, available, ..
        } = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap()
        {
            assert!(walk && available);
            break;
        }
    }
    owner.signal_stop();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}
