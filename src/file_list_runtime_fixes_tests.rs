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
