// Included inside file_list_runtime::tests.
fn await_place_mark(db: &FileListDb, root: &Path) -> String {
    let deadline = Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(mark) = db.walked(root).unwrap() {
            return mark;
        }
        assert!(Instant::now() < deadline, "place did not finish");
        std::thread::yield_now();
    }
}

#[test]
fn adding_similar_registration_to_unavailable_retained_watch_reports_unavailability() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    file_list_supervisor::set_watch_failure_for_test(&root, "test unavailable");
    let mut a = reconfigure_favorite(71, &root);
    a.auto_index_similar = false;
    let mut b = reconfigure_favorite(72, &inner);
    b.auto_index_metadata = false;
    b.auto_index_similar = false;
    let mut stores = crate::metadata_reconfiguration::tests::stores(t.path());
    stores.gate.set_paused(true);
    let manager = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = manager.notifier();
    notifier.hold_worker_for_test();
    stores.similar = Some(notifier.clone());
    let old = Configuration::new(&[a.clone(), b.clone()], vec![]);
    notifier.configure(
        &old.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        vec![],
    );
    let (feed, inbox) = crossbeam_channel::unbounded();
    let router = Router::default();
    let mut owner = Owner::prepare_group_with_source(
        &old,
        HashMap::from([(a.id, feed.clone())]),
        &stores,
        false,
        router.clone(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    await_initial(&inbox);
    let original = router.workers_for_test()[&root_key(&root)].clone();
    b.auto_index_similar = true;
    let next = Configuration::new(&[a.clone(), b.clone()], vec![]);
    notifier.configure(
        &next.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        vec![],
    );
    assert!(owner.reconfigure(
        &next,
        plan(&next),
        HashMap::from([(a.id, feed)]),
        &stores,
        &HashSet::from([b.id]),
        || false,
        &crossbeam_channel::never(),
        || {}
    ));
    assert!(Arc::ptr_eq(
        &original,
        &router.workers_for_test()[&root_key(&root)]
    ));
    assert!(!notifier.watch_is_ready_for_test(b.id));
    let calls = notifier.watch_calls_for_test(b.id);
    // Native retries may report unavailability again. The added registration
    // is reserved once and receives unavailable through the real owner path;
    // the sink-only test separately verifies its one-shot status delivery.
    assert_eq!(calls.iter().filter(|call| **call == "begin").count(), 1);
    assert!(calls.iter().any(|call| *call == "unavailable"));
    assert!(!calls.contains(&"ready"));
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    file_list_supervisor::clear_watch_failure_for_test(&root);
}

#[test]
fn owner_extension_change_rebuilds_the_fingerprint_and_walks_once() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let mut f = reconfigure_favorite(51, &root);
    f.auto_index_similar = false;
    let config = Configuration::new(&[f.clone()], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let (feed, inbox) = crossbeam_channel::unbounded();
    let mut owner = Owner::prepare_group_with_source(
        &config,
        HashMap::from([(f.id, feed.clone())]),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    await_initial(&inbox);
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    let old_mark = await_place_mark(&db, &root);
    let reads = Arc::new(Mutex::new(Vec::new()));
    let counted = reads.clone();
    crate::search_walker::set_read_dir_hook(
        &root,
        Arc::new(move |path: &Path| counted.lock().unwrap().push(path.to_owned())),
    );
    owner.extension_override = Some(vec!["jpg".into(), "added-test-format".into()]);
    assert!(owner.reconfigure(
        &config,
        plan(&config),
        HashMap::from([(f.id, feed)]),
        &stores,
        &HashSet::new(),
        || false,
        &crossbeam_channel::never(),
        || {}
    ));
    let new_mark = await_place_mark(&db, &root);
    assert_ne!(old_mark, new_mark);
    assert_eq!(*reads.lock().unwrap(), vec![root.clone()]);
    crate::search_walker::clear_read_dir_hook(&root);
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

#[test]
fn cleanup_stays_with_the_old_list_owner_instead_of_an_inner_watch_only_place() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("link");
    let hidden = inner.join("hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    let image = hidden.join("image.jpg");
    std::fs::write(&image, b"image").unwrap();
    set_link_boundary_for_test(&inner, true);
    let mut a = reconfigure_favorite(61, &root);
    a.auto_index_similar = false;
    let mut b = reconfigure_favorite(62, &inner);
    b.auto_index_metadata = false;
    let old = Configuration::new(&[a.clone(), b.clone()], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let mut owner = Owner::prepare_group_with_source(
        &old,
        HashMap::new(),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    await_place_mark(&db, &root);
    assert!(db.contains_file(&root_key(&image)).unwrap());
    assert_eq!(
        cleanup_watch(&owner.places, &root_key(&hidden)),
        Some(root_key(&root).as_str())
    );
    stores.gate.set_paused(true);
    let next = Configuration::new(&[a, b], vec![hidden]);
    let planned = plan(&next);
    cleanup_removed_stopped(&owner.places, &planned, &stores).unwrap();
    assert!(db.contains_file(&root_key(&image)).unwrap());
    assert!(owner.reconfigure(
        &next,
        planned,
        HashMap::new(),
        &stores,
        &HashSet::new(),
        || false,
        &crossbeam_channel::never(),
        || {}
    ));
    assert!(!db.contains_file(&root_key(&image)).unwrap());
    assert!(db.walked(&root).unwrap().is_none());
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    set_link_boundary_for_test(&inner, false);
}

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
fn old_routing_snapshot_delivers_changes_after_similar_exclusion_is_removed() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let hidden = root.join("hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    let a = reconfigure_favorite(41, &root);
    let old = Configuration::new(&[a.clone()], vec![hidden]);
    let manager = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = manager.notifier();
    notifier.hold_worker_for_test();
    notifier.configure(
        &old.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        None,
        old.excluded.clone(),
    );
    let registration = notifier.begin_watch(a.id, &root).unwrap();
    notifier.watch_ready(&registration);
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    let (feed, _inbox) = crossbeam_channel::unbounded();
    let mut sink = similar_test_sink(&old, feed, notifier.clone(), registration);
    notifier.configure(
        &old.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        None,
        vec![],
    );
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    sink.event(PlaceEvent::Change {
        path: root.join("hidden/new.jpg"),
        kind: crate::search_watcher::ChangeKind::Upsert,
        from_watch: true,
    });
    assert_eq!(notifier.reserve_kind_for_test(), Some("delta"));
}

#[test]
fn all_removed_places_are_signalled_before_the_first_join() {
    let t = tempfile::tempdir().unwrap();
    let first = t.path().join("a");
    let second = t.path().join("b");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let (entered, at_read) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(0);
    crate::search_walker::set_read_dir_hook(
        &first,
        Arc::new(move |_| {
            entered.send(()).unwrap();
            wait.recv().unwrap();
        }),
    );
    let mut a = reconfigure_favorite(31, &first);
    a.auto_index_similar = false;
    let mut b = reconfigure_favorite(32, &second);
    b.auto_index_similar = false;
    let config = Configuration::new(&[a, b], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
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
    at_read
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap();
    let flags = router.workers_for_test();
    let stopped = std::thread::spawn(move || {
        owner.stop_removed(&Places::default());
        owner
    });
    let deadline = Instant::now() + std::time::Duration::from_secs(60);
    while !flags
        .values()
        .all(|flag| flag.load(std::sync::atomic::Ordering::SeqCst))
    {
        assert!(
            Instant::now() < deadline,
            "every stop must precede the blocked first join"
        );
        std::thread::yield_now();
    }
    assert!(!stopped.is_finished());
    release.send(()).unwrap();
    let owner = stopped.join().unwrap();
    assert!(owner.entries.is_empty());
    crate::search_walker::clear_read_dir_hook(&first);
}

#[test]
fn excluded_registration_moving_under_retained_watch_begins_once_and_receives_changes() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let excluded = t.path().join("excluded");
    std::fs::create_dir_all(root.join("inner")).unwrap();
    std::fs::create_dir(&excluded).unwrap();
    let a = reconfigure_favorite(21, &root);
    let mut b = reconfigure_favorite(22, &excluded);
    let mut stores = crate::metadata_reconfiguration::tests::stores(t.path());
    stores.gate.set_paused(true);
    let manager = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = manager.notifier();
    notifier.hold_worker_for_test();
    stores.similar = Some(notifier.clone());
    let old = Configuration::new(&[a.clone(), b.clone()], vec![excluded.clone()]);
    notifier.configure(
        &old.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        old.excluded.clone(),
    );
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut owner = Owner::prepare_group_with_source(
        &old,
        HashMap::from([(b.id, tx.clone())]),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    await_initial(&rx);
    let before = notifier
        .watch_calls_for_test(b.id)
        .iter()
        .filter(|c| **c == "begin")
        .count();
    b.path = root.join("inner");
    let next = Configuration::new(&[a, b.clone()], vec![excluded]);
    notifier.configure(
        &next.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        next.excluded.clone(),
    );
    let planned = plan(&next);
    owner.stop_removed(&planned);
    assert!(owner.reconfigure(
        &next,
        planned.clone(),
        HashMap::from([(b.id, tx)]),
        &stores,
        &HashSet::from([b.id]),
        || false,
        &crossbeam_channel::never(),
        || {}
    ));
    assert_eq!(
        rx.try_iter()
            .filter(|e| matches!(e, Event::Initial { .. }))
            .count(),
        1
    );
    assert!(owner.empty.is_empty());
    assert_eq!(
        notifier
            .watch_calls_for_test(b.id)
            .iter()
            .filter(|c| **c == "begin")
            .count(),
        before + 1
    );
    assert!(notifier.watch_is_ready_for_test(b.id));
    // A root move queues cleanup of the old root before the pending Full.
    assert_eq!(notifier.reserve_kind_for_test(), Some("purge"));
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    let mut sink = RoutingSink {
        watch: planned.watches[0].clone(),
        places: planned,
        ownership: next.ownership,
        feeds: HashMap::new(),
        similar: vec![(b.id, b.path.clone())],
        registrations: owner.entries[0].registrations.clone(),
        notifier: Some(notifier.clone()),
        added: vec![],
    };
    sink.event(PlaceEvent::Change {
        path: b.path.join("new.jpg"),
        kind: crate::search_watcher::ChangeKind::Upsert,
        from_watch: true,
    });
    assert_eq!(notifier.reserve_kind_for_test(), Some("delta"));
    owner.signal_stop();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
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
    let planned = plan(&next);
    owner.stop_removed(&planned);
    owner.reconfigure(
        &next,
        planned,
        HashMap::from([(a.id, tx.clone())]),
        &stores,
        &HashSet::from([a.id, b.id]),
        || false,
        &crossbeam_channel::never(),
        || {},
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
    let planned = plan(&config);
    owner.stop_removed(&planned);
    owner.reconfigure(
        &config,
        planned,
        HashMap::from([(a.id, tx)]),
        &stores,
        &HashSet::from([a.id, b.id]),
        || false,
        &crossbeam_channel::never(),
        || {},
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
    let command_count = router.reconfigure_count_for_test(&root_key(&root));
    let planned = plan(&config);
    owner.stop_removed(&planned);
    owner.reconfigure(
        &config,
        planned,
        HashMap::from([(f.id, tx)]),
        &stores,
        &HashSet::new(),
        || false,
        &crossbeam_channel::never(),
        || {},
    );
    assert!(Arc::ptr_eq(
        &before[&root_key(&root)],
        &router.workers_for_test()[&root_key(&root)]
    ));
    assert!(rx.try_recv().is_err());
    assert_eq!(
        router.reconfigure_count_for_test(&root_key(&root)),
        command_count
    );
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
    let planned = plan(&next);
    owner.stop_removed(&planned);
    let (tx, rx) = crossbeam_channel::unbounded();
    owner.reconfigure(
        &next,
        planned,
        HashMap::from([(f.id, tx)]),
        &stores,
        &HashSet::from([f.id]),
        || false,
        &crossbeam_channel::never(),
        || {},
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
