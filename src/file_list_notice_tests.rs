// Included inside file_list_runtime::tests.
fn notice_wait<T>(label: &str, mut read: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(Instant::now() < deadline, "{label}");
        std::thread::yield_now();
    }
}

#[test]
fn inventory_open_failure_notifies_without_reserving_an_index_rebuild() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let f = reconfigure_favorite(801, &root);
    let config = Configuration::new(&[f.clone()], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    std::fs::create_dir(t.path().join("file_list.db")).unwrap();
    let (feed, inbox) = crossbeam_channel::unbounded();
    let mut owner = Owner::prepare_planned(
        &config,
        HashMap::from([(f.id, feed)]),
        &stores,
        Router::default(),
        None,
        None,
        plan(&config),
        || false,
    )
    .unwrap();
    owner.start();
    loop {
        if let Event::Initial { available, .. } = inbox
            .recv_timeout(std::time::Duration::from_secs(60))
            .unwrap()
        {
            assert!(!available);
            break;
        }
    }
    assert_eq!(
        stores.reporter.take_file_list_notification(),
        Some(crate::fts_integrity::FILE_LIST_FAILURE_NOTICE)
    );
    assert!(stores.reporter.take_file_list_notification().is_none());
    assert!(!stores.meta.tantivy_rebuild_pending().unwrap());
    assert_eq!(
        stores.reporter.snapshot(),
        crate::fts_integrity::MaintenanceState::Ready
    );
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
}

#[test]
fn inventory_cleanup_failures_mark_corruption_and_notify_only_once() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("fiction");
    std::fs::create_dir(&root).unwrap();
    let favorite = reconfigure_favorite(803, &root);
    let config = Configuration::new(&[favorite.clone()], vec![]);
    let places = plan(&config);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let path = t.path().join("file_list.db");
    let bytes = b"broken inventory fixture";
    std::fs::write(&path, bytes).unwrap();
    let group = HashSet::from([favorite.id]);
    assert!(clear_group_marks(&places, &places, &group, &stores).is_err());
    assert!(t.path().join("file_list.db.rebuild").exists());
    assert_eq!(
        stores.reporter.take_file_list_notification(),
        Some(crate::fts_integrity::FILE_LIST_FAILURE_NOTICE)
    );
    // With no affected roots, cleanup itself opens the inventory.
    assert!(cleanup(&places, &places, &HashSet::new(), &stores).is_err());
    assert!(stores.reporter.take_file_list_notification().is_none());
    assert!(!stores.meta.tantivy_rebuild_pending().unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn inventory_write_failure_clears_mark_and_skipped_restart_walks_again() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let f = reconfigure_favorite(802, &root);
    let config = Configuration::new(&[f.clone()], vec![]);
    let stores = crate::metadata_reconfiguration::tests::stores(t.path());
    let router = Router::default();
    let mut owner = Owner::prepare_group_with_source(
        &config,
        HashMap::new(),
        &stores,
        router.clone(),
        None,
        None,
    )
    .unwrap();
    owner.start();
    let db = FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    notice_wait("initial inventory mark", || db.walked(&root).unwrap());
    let sql = rusqlite::Connection::open(t.path().join("file_list.db")).unwrap();
    sql.execute_batch("CREATE TRIGGER reject_new BEFORE INSERT ON list_files BEGIN SELECT RAISE(FAIL,'injected list failure'); END;").unwrap();
    let image = root.join("new.jpg");
    std::fs::write(&image, b"image").unwrap();
    router.request(Command::Recheck(image.clone()));
    assert_eq!(
        notice_wait("file list notice", || stores
            .reporter
            .take_file_list_notification()),
        crate::fts_integrity::FILE_LIST_FAILURE_NOTICE
    );
    assert!(!t.path().join("file_list.db.rebuild").exists());
    notice_wait("failed write must invalidate mark", || {
        db.walked(&root).unwrap().is_none().then_some(())
    });
    assert!(!stores.meta.tantivy_rebuild_pending().unwrap());
    assert_eq!(
        stores.reporter.snapshot(),
        crate::fts_integrity::MaintenanceState::Ready
    );
    assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    sql.execute_batch("DROP TRIGGER reject_new").unwrap();
    let reads = Arc::new(Mutex::new(Vec::new()));
    let observed = reads.clone();
    crate::search_walker::set_read_dir_hook(
        &root,
        Arc::new(move |path| observed.lock().unwrap().push(path.to_owned())),
    );
    let mut next = config;
    next.skip_offline_change_scan = true;
    let (feed, inbox) = crossbeam_channel::unbounded();
    let mut restarted = Owner::prepare_group_with_source(
        &next,
        HashMap::from([(f.id, feed)]),
        &stores,
        Router::default(),
        None,
        None,
    )
    .unwrap();
    restarted.start();
    loop {
        if let Event::Initial {
            walk, available, ..
        } = inbox
            .recv_timeout(std::time::Duration::from_secs(60))
            .unwrap()
        {
            assert!(walk && available);
            break;
        }
    }
    notice_wait("restart inventory mark", || db.walked(&root).unwrap());
    assert_eq!(*reads.lock().unwrap(), vec![root.clone()]);
    assert!(db.contains_file(&root_key(&image)).unwrap());
    assert!(stores.reporter.take_file_list_notification().is_none());
    assert!(restarted.join_until(Instant::now() + std::time::Duration::from_secs(4)));
    crate::search_walker::clear_read_dir_hook(&root);
}
