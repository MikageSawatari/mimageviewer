// Included in file_list_runtime::tests to exercise the real Owner startup boundary.
#[test]
fn malformed_migration_source_keeps_held_monitor_and_walks_after_publishing_marker() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("new.jpg"), b"image").unwrap();
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let mut favorite = crate::settings::FavoriteEntry::new("photos".into(), root.clone());
    favorite.auto_index_metadata = true;
    let id = favorite.id;
    let mut config = Configuration::new(&[favorite], vec![]);
    config.skip_offline_change_scan = true;
    let previous = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    previous
        .mark_walked(
            &root,
            &fingerprint(
                &root_key(&root),
                &config,
                &crate::indexer_supervisor::fts_scan_extensions(),
            ),
        )
        .unwrap();
    drop(previous);
    let source = rusqlite::Connection::open(t.path().join("malformed.db")).unwrap();
    source
        .execute_batch(
            "PRAGMA user_version=12;
        CREATE TABLE index_state(key TEXT PRIMARY KEY,value INTEGER);
        CREATE TABLE scanned_once(root TEXT PRIMARY KEY,fingerprint TEXT);",
        )
        .unwrap();
    let (feed, events) = crossbeam_channel::unbounded();
    let router = Router::default();
    let mut owner = Owner::prepare_group_with_source(
        &config,
        HashMap::from([(id, feed)]),
        &stores,
        false,
        router,
        None,
        Some(&source),
    )
    .expect("bad source must not stop an installed monitor");
    assert_eq!(owner.entries.len(), 1);
    assert!(
        owner.entries[0]
            .control
            .commands
            .send(Command::Pulse)
            .is_ok()
    );
    assert!(
        !owner.entries[0]
            .control
            .cancellation()
            .load(std::sync::atomic::Ordering::SeqCst)
    );
    let list = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    assert_eq!(
        list.state("fts_inventory_migrated_v1").unwrap().as_deref(),
        Some("1")
    );
    assert!(
        list.directory_images(&root).unwrap().is_empty(),
        "worker must remain Held until migration ends"
    );
    assert!(
        !events
            .try_iter()
            .any(|e| matches!(e, Event::Initial { .. })),
        "Start must own the initial decision"
    );
    owner.start();
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("initial decision after migration failure")
        {
            Event::Initial {
                range,
                walk,
                available,
            } => {
                assert_eq!(range.root, root_key(&root));
                assert!(walk);
                assert!(available);
                break;
            }
            Event::Stop => panic!("malformed migration stopped the place"),
            _ => {}
        }
    }
    assert!(
        owner.entries[0]
            .control
            .commands
            .send(Command::Pulse)
            .is_ok()
    );
    owner.signal_stop();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

#[test]
fn favorite_manual_check_targets_only_its_similar_registration_not_walk_recipients() {
    let t = tempfile::tempdir().unwrap();
    let outer_path = t.path().join("outer");
    let metadata_path = outer_path.join("metadata");
    let grand_path = metadata_path.join("versions");
    std::fs::create_dir_all(&grand_path).unwrap();
    let mut outer = crate::settings::FavoriteEntry::new("outer".into(), outer_path);
    outer.auto_index_metadata = false;
    outer.auto_index_similar = true;
    let mut metadata =
        crate::settings::FavoriteEntry::new("metadata".into(), metadata_path.clone());
    metadata.auto_index_metadata = true;
    metadata.auto_index_similar = false;
    let mut grand = crate::settings::FavoriteEntry::new("versions".into(), grand_path);
    grand.auto_index_metadata = false;
    grand.auto_index_similar = true;
    let favorites = [outer.clone(), metadata.clone(), grand.clone()];
    let mut stores = crate::metadata_reconfiguration::tests::stores(t.path());
    stores.gate.set_paused(true);
    let similar = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = similar.notifier();
    notifier.configure(
        &favorites,
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        vec![],
    );
    stores.similar = Some(notifier.clone());
    let config = Configuration::new(&favorites, vec![]);
    let router = Router::default();
    let (feed, _events) = crossbeam_channel::unbounded();
    let owner = Owner::prepare_group_with_source(
        &config,
        HashMap::from([(metadata.id, feed)]),
        &stores,
        false,
        router.clone(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(owner.entries.len(), 1);
    assert_eq!(owner.entries[0].registrations.len(), 2);
    router.request(Command::Walk(metadata_path));
    router.request(Command::Full);
    owner.request_favorite(metadata.id);
    assert_eq!(notifier.manual_full_requests_for_test(outer.id), 0);
    assert_eq!(notifier.manual_full_requests_for_test(grand.id), 0);
    assert_eq!(notifier.manual_full_requests_for_test(metadata.id), 0);
    owner.request_favorite(grand.id);
    assert_eq!(notifier.manual_full_requests_for_test(grand.id), 1);
    assert_eq!(notifier.manual_full_requests_for_test(outer.id), 0);
    assert_eq!(notifier.manual_full_requests_for_test(metadata.id), 0);
    owner.signal_stop();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    stores.gate.set_paused(false);
}

#[test]
fn unknown_link_splits_places_and_equivalent_fingerprints_match() {
    let t = tempfile::tempdir().unwrap();
    let outer = t.path().join("missing");
    let inner = outer.join("link/inner");
    let mut a = crate::settings::FavoriteEntry::new("a".into(), outer.clone());
    a.auto_index_metadata = true;
    let mut b = crate::settings::FavoriteEntry::new("b".into(), inner);
    b.auto_index_metadata = true;
    assert_eq!(
        plan(&Configuration::new(&[a.clone(), b], vec![]))
            .list
            .len(),
        2
    );
    let mut c = Configuration::new(&[a], vec![outer.join("B"), outer.join("a")]);
    let old = fingerprint(&root_key(&outer), &c, &["PNG".into(), "jpg".into()]);
    c.excluded = vec![outer.join("A"), outer.join("b"), outer.join("b")];
    assert_eq!(
        old,
        fingerprint(
            &root_key(&outer),
            &c,
            &["jpg".into(), "png".into(), "PNG".into()]
        )
    );
}
#[test]
fn mixed_excluded_and_normal_registrations_receive_one_initial_and_can_start_similar() {
    let t = tempfile::tempdir().unwrap();
    let normal = t.path().join("normal");
    let excluded = t.path().join("excluded");
    std::fs::create_dir(&normal).unwrap();
    std::fs::create_dir(&excluded).unwrap();
    let mut a = crate::settings::FavoriteEntry::new("a".into(), normal);
    a.auto_index_metadata = true;
    a.auto_index_similar = true;
    let mut b = crate::settings::FavoriteEntry::new("b".into(), excluded.clone());
    b.auto_index_metadata = true;
    b.auto_index_similar = true;
    let config = Configuration::new(&[a.clone(), b.clone()], vec![excluded]);
    let mut stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let similar = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = similar.notifier();
    notifier.hold_worker_for_test();
    notifier.configure(
        &[a.clone(), b.clone()],
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        Some(stores.gate.clone()),
        config.excluded.clone(),
    );
    stores.similar = Some(notifier.clone());
    let (ta, ra) = crossbeam_channel::unbounded();
    let (tb, rb) = crossbeam_channel::unbounded();
    let mut owner = Owner::prepare_group_with_source(
        &config,
        HashMap::from([(a.id, ta), (b.id, tb)]),
        &stores,
        false,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(owner.entries.len(), 1);
    assert_eq!(owner.empty.len(), 1);
    assert!(rb.try_recv().is_err());
    owner.start();
    assert!(matches!(
        rb.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
        Event::Initial {
            walk: false,
            available: true,
            ..
        }
    ));
    assert!(rb.try_recv().is_err());
    while !matches!(
        ra.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
        Event::Initial { .. }
    ) {}
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    let mut sink = RoutingSink {
        watch: owner.places.watches[0].clone(),
        places: owner.places.clone(),
        ownership: config.ownership.clone(),
        feeds: HashMap::new(),
        similar: vec![(a.id, a.path.clone()), (b.id, b.path.clone())],
        registrations: owner.entries[0].registrations.clone(),
        notifier: Some(notifier.clone()),
    };
    sink.event(PlaceEvent::Change {
        path: a.path.join("new.jpg"),
        kind: crate::search_watcher::ChangeKind::Upsert,
        from_watch: true,
    });
    assert_eq!(notifier.reserve_kind_for_test(), Some("delta"));
    sink.event(PlaceEvent::Change {
        path: a.path.join("new.jpg"),
        kind: crate::search_watcher::ChangeKind::Upsert,
        from_watch: false,
    });
    assert_eq!(notifier.reserve_kind_for_test(), None);
    owner.signal_stop();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

#[test]
fn owner_does_not_begin_migration_until_initial_watch_registration_returns() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    stores
        .meta
        .upsert_meta_ok(
            &crate::search_index_db::normalize_path(&root.join("a.jpg")),
            Uuid::nil(),
            &root,
            crate::fts_index::IndexKind::Image,
            1,
            1,
        )
        .unwrap();
    let mut favorite = crate::settings::FavoriteEntry::new("photos".into(), root.clone());
    favorite.auto_index_metadata = true;
    let config = Configuration::new(&[favorite], vec![]);
    let (entered, ready) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(1);
    crate::file_list_supervisor::set_watch_start_hook(
        &root,
        Arc::new(move || {
            entered.send(()).unwrap();
            wait.recv().unwrap();
        }),
    );
    let (copied, checkpoint) = crossbeam_channel::unbounded();
    crate::file_list_migration::set_checkpoint_hook(
        stores.meta.database_path().unwrap(),
        Arc::new(move |_| {
            copied.send(()).unwrap();
        }),
    );
    let worker = std::thread::spawn(move || {
        Owner::prepare_group_with_source(
            &config,
            HashMap::new(),
            &stores,
            false,
            Router::default(),
            None,
            None,
        )
        .unwrap()
    });
    ready
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(checkpoint.try_recv().is_err());
    release.send(()).unwrap();
    checkpoint
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let owner = worker.join().unwrap();
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}
#[test]
fn failed_source_snapshot_publishes_migration_mark_and_walks_without_recopying() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let mut f = crate::settings::FavoriteEntry::new("photos".into(), root.clone());
    f.auto_index_metadata = true;
    let mut config = Configuration::new(&[f.clone()], vec![]);
    config.skip_offline_change_scan = true;
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut owner = Owner::prepare_group_cancellable(
        &config,
        HashMap::from([(f.id, tx)]),
        &stores,
        false,
        Router::default(),
        None,
        None,
        true,
        || false,
    )
    .unwrap();
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    assert_eq!(
        db.state("fts_inventory_migrated_v1").unwrap().as_deref(),
        Some("1")
    );
    owner.start();
    loop {
        if let Event::Initial {
            walk, available, ..
        } = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
        {
            assert!(walk && available);
            break;
        }
    }
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    assert!(!migration_needed(&stores));
}
