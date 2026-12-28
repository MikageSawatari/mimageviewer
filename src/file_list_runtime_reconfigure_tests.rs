// Stopped-group contracts replace live-reconfiguration implementation tests.
fn reconfigure_favorite(id: u128, path: &Path) -> crate::settings::FavoriteEntry {
    let mut f = crate::settings::FavoriteEntry::new(id.to_string(), path.to_owned());
    f.id = Uuid::from_u128(id);
    f.auto_index_metadata = true;
    f.auto_index_similar = false;
    f
}
#[test]
fn unchanged_watch_and_index_assignments_produce_empty_group() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let config = Configuration::new(&[reconfigure_favorite(1, &root)], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let owner = Owner::prepare_group_with_source(
        &config,
        HashMap::new(),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    let group = owner.change_group(&config, &config, &plan(&config), &ChangeGroup::default());
    assert!(group.ids.is_empty());
    assert!(group.watches.is_empty());
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}
#[test]
fn changed_watch_closes_group_over_every_index_it_owns() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("inner");
    let neighbor = t.path().join("other");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::create_dir(&neighbor).unwrap();
    let mut outer = reconfigure_favorite(1, &root);
    outer.auto_index_metadata = false;
    outer.auto_index_similar = true;
    let mut inside = reconfigure_favorite(2, &inner);
    let other = reconfigure_favorite(3, &neighbor);
    let old = Configuration::new(&[outer.clone(), inside.clone(), other.clone()], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let owner = Owner::prepare_group_with_source(
        &old,
        HashMap::new(),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    inside.auto_index_metadata = false;
    let next = Configuration::new(&[outer.clone(), inside.clone(), other.clone()], vec![]);
    let group = owner.change_group(&old, &next, &plan(&next), &ChangeGroup::default());
    assert!(group.ids.contains(&outer.id));
    assert!(group.ids.contains(&inside.id));
    assert!(!group.ids.contains(&other.id));
    assert_eq!(group.watches, HashSet::from([root_key(&root)]));
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}
#[test]
fn stopped_group_preserves_the_native_watch_registration_without_a_gap() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let mut outer = reconfigure_favorite(1, &root);
    outer.auto_index_similar = true;
    let inside = reconfigure_favorite(2, &inner);
    let old = Configuration::new(&[outer.clone()], vec![]);
    let next = Configuration::new(&[outer.clone(), inside.clone()], vec![]);
    let manager = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = manager.notifier();
    notifier.hold_worker_for_test();
    let mut stores = crate::metadata_reconfiguration::tests::stores(t.path());
    stores.similar = Some(notifier.clone());
    stores.gate.set_paused(true);
    notifier.configure(
        &old.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        vec![],
    );
    let (tx, rx) = crossbeam_channel::unbounded();
    let router = Router::default();
    let mut owner = Owner::prepare_group_with_source(
        &old,
        HashMap::from([(outer.id, tx.clone())]),
        &stores,
        false,
        router.clone(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    while !matches!(
        rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap(),
        Event::Initial { .. }
    ) {}
    let calls = notifier.watch_calls_for_test(outer.id);
    let group = owner.change_group(&old, &next, &plan(&next), &ChangeGroup::default());
    owner.signal_group(&group, &plan(&next));
    assert!(owner.join_group(&group, &crossbeam_channel::never()));
    assert_eq!(owner.held.len(), 1);
    notifier.configure(
        &next.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        vec![],
    );
    let planned = plan(&next);
    let hints = owner
        .cleanup_after_stop(&owner.places, &planned, &next, &stores)
        .unwrap();
    let mut prepared = owner
        .rebuild(
            &next,
            HashMap::from([(outer.id, tx)]),
            &stores,
            &group,
            planned,
            hints,
        )
        .unwrap();
    prepared.start();
    owner.absorb(prepared);
    while !matches!(
        rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap(),
        Event::Initial { .. }
    ) {}
    let stable = |values: Vec<&'static str>| {
        values
            .into_iter()
            .filter(|call| *call != "ready")
            .collect::<Vec<_>>()
    };
    assert_eq!(
        stable(notifier.watch_calls_for_test(outer.id)),
        stable(calls)
    );
    assert!(notifier.watch_is_ready_for_test(outer.id));
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

fn await_initial(rx: &crossbeam_channel::Receiver<Event>) {
    while !matches!(
        rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap(),
        Event::Initial { .. }
    ) {}
}
fn restart_group(
    owner: &mut Owner,
    old: &Configuration,
    next: &Configuration,
    feeds: HashMap<Uuid, Sender<Event>>,
    stores: &Stores,
) {
    let planned = plan(next);
    let group = owner.change_group(old, next, &planned, &ChangeGroup::default());
    owner.signal_group(&group, &planned);
    assert!(owner.join_group(&group, &crossbeam_channel::never()));
    let hints = owner
        .cleanup_after_stop(&owner.places, &planned, next, stores)
        .unwrap();
    let mut prepared = owner
        .rebuild(next, feeds, stores, &group, planned, hints)
        .unwrap();
    prepared.start();
    owner.absorb(prepared);
}
#[test]
fn adding_similar_registration_to_unavailable_rebuilt_watch_reports_unavailability() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    file_list_supervisor::set_watch_failure_for_test(&root, "test unavailable");
    let a = reconfigure_favorite(71, &root);
    let mut b = reconfigure_favorite(72, &inner);
    b.auto_index_metadata = false;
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
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut owner = Owner::prepare_group_with_source(
        &old,
        HashMap::from([(a.id, tx.clone())]),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    await_initial(&rx);
    b.auto_index_similar = true;
    let next = Configuration::new(&[a.clone(), b.clone()], vec![]);
    notifier.configure(
        &next.favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        vec![],
    );
    restart_group(
        &mut owner,
        &old,
        &next,
        HashMap::from([(a.id, tx)]),
        &stores,
    );
    await_initial(&rx);
    let calls = notifier.watch_calls_for_test(b.id);
    assert_eq!(calls.iter().filter(|c| **c == "begin").count(), 1);
    assert!(calls.contains(&"unavailable"));
    assert!(!calls.contains(&"ready"));
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    file_list_supervisor::clear_watch_failure_for_test(&root);
}

#[test]
fn old_routing_snapshot_delivers_changes_after_similar_exclusion_is_removed() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let hidden = root.join("hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    let mut a = reconfigure_favorite(41, &root);
    a.auto_index_similar = true;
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
fn excluded_registration_moving_under_rebuilt_watch_begins_once_and_receives_changes() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let excluded = t.path().join("excluded");
    std::fs::create_dir_all(root.join("inner")).unwrap();
    std::fs::create_dir(&excluded).unwrap();
    let mut a = reconfigure_favorite(21, &root);
    a.auto_index_similar = true;
    let mut b = reconfigure_favorite(22, &excluded);
    b.auto_index_similar = true;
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
    restart_group(
        &mut owner,
        &old,
        &next,
        HashMap::from([(b.id, tx)]),
        &stores,
    );
    await_initial(&rx);
    assert!(rx.try_iter().all(|e| !matches!(e, Event::Initial { .. })));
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
    assert_eq!(notifier.reserve_kind_for_test(), Some("purge"));
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    let mut sink = RoutingSink {
        watch: owner.places.watches[0].clone(),
        places: owner.places.clone(),
        ownership: next.ownership,
        feeds: HashMap::new(),
        similar: vec![(b.id, b.path.clone())],
        registrations: owner.entries[0].registrations.clone(),
        notifier: Some(notifier.clone()),
    };
    sink.event(PlaceEvent::Change {
        path: b.path.join("new.jpg"),
        kind: crate::search_watcher::ChangeKind::Upsert,
        from_watch: true,
    });
    assert_eq!(notifier.reserve_kind_for_test(), Some("delta"));
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

#[test]
fn changed_extensions_rebuild_through_owner_and_walk_once() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let key = root_key(&root);
    struct Extensions(String);
    impl Drop for Extensions {
        fn drop(&mut self) {
            test_extensions().lock().unwrap().remove(&self.0);
        }
    }
    test_extensions()
        .lock()
        .unwrap()
        .insert(key.clone(), vec!["jpg".into()]);
    let _reset = Extensions(key.clone());
    let cfg = Configuration::new(&[reconfigure_favorite(51, &root)], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut owner = Owner::prepare_group_with_source(
        &cfg,
        HashMap::from([(cfg.favorites[0].id, tx.clone())]),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    await_initial(&rx);
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    let mark = |db: &FileListDb| {
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some(mark) = db.walked(&root).unwrap() {
                break mark;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
    };
    let before = mark(&db);
    let reads = Arc::new(Mutex::new(vec![]));
    let counted = reads.clone();
    crate::search_walker::set_read_dir_hook(
        &root,
        Arc::new(move |path: &Path| counted.lock().unwrap().push(root_key(path))),
    );
    test_extensions()
        .lock()
        .unwrap()
        .insert(key.clone(), vec!["jpg".into(), "new-format".into()]);
    restart_group(
        &mut owner,
        &cfg,
        &cfg,
        HashMap::from([(cfg.favorites[0].id, tx)]),
        &stores,
    );
    await_initial(&rx);
    assert_ne!(mark(&db), before);
    assert_eq!(*reads.lock().unwrap(), vec![key]);
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    crate::search_walker::clear_read_dir_hook(&root);
}

#[test]
fn stopped_group_signals_every_place_before_the_first_join() {
    let t = tempfile::tempdir().unwrap();
    let first = t.path().join("a");
    let second = t.path().join("b");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let cfg = Configuration::new(
        &[
            reconfigure_favorite(81, &first),
            reconfigure_favorite(82, &second),
        ],
        vec![],
    );
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let mut owner = Owner::prepare_group_with_source(
        &cfg,
        HashMap::new(),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    let next = Places::default();
    let group = ChangeGroup::all(&cfg, &Configuration::new(&[], vec![]), &owner.places, &next);
    owner.signal_group(&group, &next);
    assert_eq!(owner.entries.len(), 2);
    assert!(
        owner.entries.iter().all(|entry| entry
            .control
            .cancellation()
            .load(std::sync::atomic::Ordering::SeqCst)),
        "every place must receive cancellation before the first join"
    );
    assert!(owner.join_group(&group, &crossbeam_channel::never()));
    assert!(owner.entries.is_empty());
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

#[test]
fn first_inventory_cleanup_reserves_migration_before_any_worker_starts() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let mut favorite = reconfigure_favorite(91, &root);
    favorite.auto_index_metadata = false;
    favorite.auto_index_similar = true;
    let old = Configuration::new(&[favorite.clone()], vec![]);
    favorite.auto_index_metadata = true;
    let next = Configuration::new(&[favorite], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let old_places = plan(&old);
    let next_places = plan(&next);
    assert!(old_places.list.is_empty());
    assert_eq!(next_places.list.len(), 1);
    assert!(!t.path().join("file_list.db").exists());
    cleanup(&old_places, &next_places, &next, &stores, &HashSet::new()).unwrap();
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    assert_eq!(
        db.state(crate::file_list_migration::MIGRATED)
            .unwrap()
            .as_deref(),
        Some("1")
    );
    assert!(db.walked(&root).unwrap().is_none());
}

#[test]
fn joined_cleanup_removes_rows_and_marks_owned_outside_an_inner_watch_only_place() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let inner = root.join("link");
    let hidden = inner.join("hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    set_link_boundary_for_test(&inner, true);
    struct Boundary(PathBuf);
    impl Drop for Boundary {
        fn drop(&mut self) {
            set_link_boundary_for_test(&self.0, false);
        }
    }
    let _reset = Boundary(inner.clone());
    let outer = reconfigure_favorite(101, &root);
    let mut inside = reconfigure_favorite(102, &inner);
    inside.auto_index_metadata = false;
    inside.auto_index_similar = true;
    let old = Configuration::new(&[outer.clone(), inside.clone()], vec![]);
    let next = Configuration::new(&[outer, inside], vec![hidden.clone()]);
    let old_places = plan(&old);
    let next_places = plan(&next);
    assert_eq!(
        old_places
            .list
            .iter()
            .map(|p| p.root.clone())
            .collect::<Vec<_>>(),
        vec![root_key(&root)]
    );
    let inner_watch = old_places
        .watches
        .iter()
        .find(|p| p.root == root_key(&inner))
        .unwrap();
    assert!(watch_plan(&old_places, inner_watch, &old, &[]).1.is_empty());
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    let removed = hidden.join("image.jpg");
    let kept = root.join("keep.jpg");
    for image in [&removed, &kept] {
        db.upsert_file(&crate::file_list_db::ListFile {
            path: crate::search_index_db::normalize_path(image),
            real_path: Some(image.to_string_lossy().replace('\\', "/")),
            kind: crate::fts_index::IndexKind::Image,
            sig_mtime: 1,
            sig_size: 1,
            body_mtime_ms: None,
            body_size: None,
        })
        .unwrap();
    }
    db.mark_walked(&root, "old complete inventory").unwrap();
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    cleanup(&old_places, &next_places, &next, &stores, &HashSet::new()).unwrap();
    assert!(!db.contains_file(&root_key(&removed)).unwrap());
    assert!(db.contains_file(&root_key(&kept)).unwrap());
    assert!(db.walked(&root).unwrap().is_none());
}
