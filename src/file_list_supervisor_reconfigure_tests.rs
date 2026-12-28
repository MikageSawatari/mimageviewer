#[test]
fn reconfigure_database_open_failure_keeps_watch_delivery_and_later_reopens() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let image = root.join("image.jpg");
    std::fs::write(&image, b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let (tx, _) = crossbeam_channel::unbounded();
    let mut runtime = Runtime::new(
        None::<&FileListDb>,
        config(&root, false),
        Sink::default(),
        Factory::default(),
        TestClock::default(),
        CountingIo::default(),
        tx,
        (
            Arc::new(GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
        ),
    );
    runtime.command(Command::Start(vec![]));
    runtime.open_db = Some(Box::new(|| Err("test open failure".to_owned())));
    let failed = Sink::default();
    let manager = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = manager.notifier();
    notifier.hold_worker_for_test();
    let mut favorite = crate::settings::FavoriteEntry::new("root".into(), root.clone());
    favorite.auto_index_metadata = true;
    favorite.auto_index_similar = true;
    notifier.configure(
        &[favorite.clone()],
        crate::pdf_passwords::PdfPasswordStore::empty_for_test(),
        None,
        vec![],
    );
    let registration = notifier.begin_watch(favorite.id, &root).unwrap();
    notifier.watch_ready(&registration);
    assert_eq!(notifier.reserve_kind_for_test(), Some("full"));
    let routing = crate::metadata_reconfiguration::Configuration::new(&[favorite], vec![]);
    let (feed, _inbox) = crossbeam_channel::unbounded();
    struct Tee(Sink, Box<dyn PlaceSink>);
    impl PlaceSink for Tee {
        fn event(&mut self, event: PlaceEvent) {
            self.0.event(event.clone());
            self.1.event(event);
        }
    }
    runtime.command(Command::Reconfigure(Box::new(Reconfiguration {
        config: config(&root, true),
        sink: Box::new(Tee(
            failed.clone(),
            Box::new(crate::file_list_runtime::similar_test_sink(
                &routing,
                feed,
                notifier.clone(),
                registration,
            )),
        )),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    })));
    assert!(runtime.config.lists.is_empty());
    assert!(runtime.db.is_none());
    runtime.change(image.clone(), ChangeKind::Upsert, false, true);
    runtime.command(Command::Walk(root.clone()));
    runtime.command(Command::Full);
    assert!(runtime.work.is_empty());
    assert_eq!(notifier.reserve_kind_for_test(), Some("delta"));
    let events = failed.0.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                PlaceEvent::Initial {
                    available: false,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, PlaceEvent::Change {path,from_watch:true,..} if path == &image))
    );
    drop(events);
    runtime.open_db = Some(Box::new(|| Ok(&db)));
    let ready = Sink::default();
    runtime.command(replacement(&root, ready.clone()));
    assert_eq!(runtime.config.lists.len(), 1);
    assert!(!runtime.work.is_empty());
    drain(&mut runtime);
    assert_eq!(db.directory_images(&root).unwrap().len(), 1);
    assert_eq!(
        ready
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(
                e,
                PlaceEvent::Initial {
                    walk: true,
                    available: true,
                    ..
                }
            ))
            .count(),
        1
    );
}

#[test]
fn reconfigured_sink_suppresses_ready_after_stop_for_events_and_new_registrations() {
    struct ReadySink(Arc<Mutex<usize>>);
    impl PlaceSink for ReadySink {
        fn event(&mut self, event: PlaceEvent) {
            if matches!(event, PlaceEvent::WatchReady) {
                *self.0.lock().unwrap() += 1;
            }
        }
        fn watch_status(&mut self, status: Result<(), String>) {
            if status.is_ok() {
                *self.0.lock().unwrap() += 1;
            }
        }
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut runtime = review_runtime(&db, &root, Sink::default());
    runtime.command(Command::Start(vec![]));
    drain(&mut runtime);
    let delivered = Arc::new(Mutex::new(0));
    runtime.command(Command::Reconfigure(Box::new(Reconfiguration {
        config: config(&root, true),
        sink: Box::new(ReadySink(delivered.clone())),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    })));
    assert_eq!(*delivered.lock().unwrap(), 1);
    runtime.cancel.store(true, Ordering::SeqCst);
    runtime.sink.event(PlaceEvent::WatchReady);
    runtime.sink.watch_status(Ok(()));
    assert_eq!(*delivered.lock().unwrap(), 1);
}

fn replacement(root: &Path, sink: Sink) -> Command {
    Command::Reconfigure(Box::new(Reconfiguration {
        config: config(root, true),
        sink: Box::new(sink),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    }))
}

#[test]
fn reconfigure_matching_mark_keeps_monitor_and_does_not_read_folders() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    let before = r.io.reads.borrow().len();
    let next = Sink::default();
    r.command(replacement(&root, next.clone()));
    drain(&mut r);
    assert_eq!(r.factory.starts.lock().unwrap().len(), 1);
    assert_eq!(r.io.reads.borrow().len(), before);
    assert!(next.0.lock().unwrap().iter().any(|e| matches!(
        e,
        PlaceEvent::Initial {
            walk: false,
            available: true,
            ..
        }
    )));
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn reconfigure_drains_old_notifications_before_replacing_the_sink() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let old = Sink::default();
    let mut r = review_runtime(&db, &root, old.clone());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    old.0.lock().unwrap().clear();
    let image = root.join("new.jpg");
    std::fs::write(&image, b"new").unwrap();
    let (tx, rx) = crossbeam_channel::unbounded();
    tx.send(DebouncedChange {
        favorite_id: uuid::Uuid::nil(),
        path: image.clone(),
        kind: ChangeKind::Upsert,
        added_or_renamed: true,
    })
    .unwrap();
    let next = Sink::default();
    r.command_with_events(replacement(&root, next.clone()), &rx);
    assert!(rx.is_empty());
    assert!(old.0.lock().unwrap().iter().any(|e| matches!(e,
        PlaceEvent::Change {path,..} if path == &image)));
    assert!(!next.0.lock().unwrap().iter().any(|e| matches!(
        e,
        PlaceEvent::Change { .. } | PlaceEvent::FolderChange { .. }
    )));
    assert_eq!(db.directory_images(&root).unwrap().len(), 1);
}

#[test]
fn reconfigure_cancels_old_walk_and_three_replacements_finish_with_latest_mark() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir_all(root.join("child")).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let old = Sink::default();
    let mut r = review_runtime(&db, &root, old.clone());
    r.command(Command::Start(vec![]));
    r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
    for number in 1..=3 {
        let mut cfg = config(&root, true);
        cfg.lists[0].fingerprint = number.to_string();
        r.command(Command::Reconfigure(Box::new(Reconfiguration {
            config: cfg,
            sink: Box::new(Sink::default()),
            delete_ranges: vec![],
            clear_walked: vec![],
            walks: vec![],
        })));
        assert_eq!(r.work.len(), 1);
        assert_eq!(db.walked(&root).unwrap(), None);
    }
    assert!(old.0.lock().unwrap().iter().any(|e| matches!(e,
        PlaceEvent::RangeFinished {origins,..} if origins.iter()
            .any(|o|o.outcome==Some(WalkOutcome::Cancelled)))));
    drain(&mut r);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("3"));
    assert_eq!(r.factory.starts.lock().unwrap().len(), 1);
}

#[test]
fn reconfigure_then_stop_leaves_no_mark_and_next_start_walks() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    let mut cfg = config(&root, true);
    cfg.lists[0].fingerprint = "new".into();
    r.command(Command::Reconfigure(Box::new(Reconfiguration {
        config: cfg,
        sink: Box::new(Sink::default()),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    })));
    r.command(Command::Stop);
    assert_eq!(db.walked(&root).unwrap(), None);
    drop(r);
    let mut next = review_runtime(&db, &root, Sink::default());
    next.config.startup = Startup::SkipMatching;
    next.command(Command::Start(vec![]));
    assert_eq!(next.work.len(), 1);
    drain(&mut next);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn reconfigure_matching_place_walks_only_the_added_registered_origin() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let inner = root.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    r.io.reads.borrow_mut().clear();
    let mut cfg = config(&root, true);
    let mut added = cfg.lists[0].roots[0].clone();
    added.path = inner.clone();
    added.range.root = root_key(&inner);
    cfg.lists[0].roots.push(added.clone());
    let sink = Sink::default();
    r.command(Command::Reconfigure(Box::new(Reconfiguration {
        config: cfg,
        sink: Box::new(sink.clone()),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![added],
    })));
    drain(&mut r);
    assert_eq!(*r.io.reads.borrow(), vec![inner.clone()]);
    let events = sink.0.lock().unwrap();
    assert!(events.iter().any(|event| {
        matches!(event, PlaceEvent::Initial {range,walk:true,..}
            if range.root == root_key(&inner))
    }));
    assert!(events.iter().any(|event| {
        matches!(event, PlaceEvent::Initial {range,walk:false,..}
            if range.root == root_key(&root) && !range.contains(&root_key(&inner)))
    }));
}

#[test]
fn queued_reconfigure_then_shutdown_invalidates_idle_mark_before_next_start() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    let inner = root.join("inner");
    std::fs::create_dir(&inner).unwrap();
    std::fs::write(inner.join("new.jpg"), b"new").unwrap();
    let mut cfg = config(&root, true);
    let mut added = cfg.lists[0].roots[0].clone();
    added.path = inner;
    added.range.root = root_key(&added.path);
    cfg.lists[0].roots.push(added.clone());
    let (tx, rx) = crossbeam_channel::unbounded();
    tx.send(Command::Reconfigure(Box::new(Reconfiguration {
        config: cfg,
        sink: Box::new(Sink::default()),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![added],
    })))
    .unwrap();
    r.cancel.store(true, Ordering::SeqCst);
    r.stop_with_commands(&rx);
    assert_eq!(db.walked(&root).unwrap(), None);
    drop(r);
    let mut next = review_runtime(&db, &root, Sink::default());
    next.config.startup = Startup::SkipMatching;
    next.command(Command::Start(vec![]));
    assert!(!next.work.is_empty());
    drain(&mut next);
    assert_eq!(db.directory_images(&root.join("inner")).unwrap().len(), 1);
}

#[test]
fn cancellation_during_reconfigure_notification_snapshot_invalidates_idle_mark() {
    struct CancelOnChange(Arc<AtomicBool>);
    impl PlaceSink for CancelOnChange {
        fn event(&mut self, event: PlaceEvent) {
            if matches!(event, PlaceEvent::Change { .. }) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    r.sink = Box::new(CancelOnChange(r.cancel.clone()));
    let image = root.join("new.jpg");
    std::fs::write(&image, b"new").unwrap();
    let (tx, rx) = crossbeam_channel::unbounded();
    tx.send(DebouncedChange {
        favorite_id: uuid::Uuid::nil(),
        path: image,
        kind: ChangeKind::Upsert,
        added_or_renamed: true,
    })
    .unwrap();
    r.command_with_events(replacement(&root, Sink::default()), &rx);
    assert!(matches!(r.phase, Phase::Stopped));
    assert_eq!(db.walked(&root).unwrap(), None);
}

#[test]
fn reconfigure_offline_watch_reports_current_unavailability_once_without_restarting() {
    struct StatusSink(Arc<Mutex<Vec<Result<(), String>>>>);
    impl PlaceSink for StatusSink {
        fn event(&mut self, _: PlaceEvent) {}
        fn watch_status(&mut self, status: Result<(), String>) {
            self.0.lock().unwrap().push(status);
        }
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let (tx, _) = crossbeam_channel::unbounded();
    let mut r = Runtime::new(
        &db,
        config(&root, true),
        Sink::default(),
        Factory {
            answers: VecDeque::from([false]),
            ..Default::default()
        },
        TestClock::default(),
        CountingIo::default(),
        tx,
        (
            Arc::new(GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
        ),
    );
    r.command(Command::Start(vec![]));
    drain(&mut r);
    let statuses = Arc::new(Mutex::new(vec![]));
    r.command(Command::Reconfigure(Box::new(Reconfiguration {
        config: config(&root, true),
        sink: Box::new(StatusSink(statuses.clone())),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    })));
    assert_eq!(r.factory.starts.lock().unwrap().len(), 1);
    let observed = statuses.lock().unwrap();
    assert_eq!(observed.len(), 1);
    assert!(observed[0].is_err());
}

#[test]
fn reconfigure_changed_extension_fingerprint_rewalks_completed_place_once() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    r.io.reads.borrow_mut().clear();
    let mut cfg = config(&root, true);
    cfg.lists[0].fingerprint = "changed extensions".into();
    r.command(Command::Reconfigure(Box::new(Reconfiguration {
        config: cfg,
        sink: Box::new(Sink::default()),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    })));
    drain(&mut r);
    assert_eq!(*r.io.reads.borrow(), vec![root.clone()]);
    assert_eq!(
        db.walked(&root).unwrap().as_deref(),
        Some("changed extensions")
    );
}
