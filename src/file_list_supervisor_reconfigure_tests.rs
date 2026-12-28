#[test]
fn reconfigure_acknowledges_after_current_folder_without_reading_old_pending_children() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    for child in ["one/deep", "two/deep", "three/deep"] {
        std::fs::create_dir_all(root.join(child)).unwrap();
    }
    let reads = Arc::new(Mutex::new(Vec::new()));
    let observed = reads.clone();
    let (entered, reading) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    crate::search_walker::set_read_dir_hook(
        &root,
        Arc::new(move |path: &Path| {
            observed.lock().unwrap().push(path.to_owned());
            entered.send(()).unwrap();
            resume.recv().unwrap();
        }),
    );
    let control = spawn_using(
        t.path().join("list.db"),
        config(&root, true),
        Sink::default(),
        Arc::new(GlobalIoSemaphore::new(1)),
        || false,
        Factory::default(),
        TestClock::default(),
        FsWalkerIo,
    )
    .unwrap();
    control.commands.send(Command::Start(vec![])).unwrap();
    reading.recv_timeout(Duration::from_secs(60)).unwrap();
    let (reply, applied) = crossbeam_channel::bounded(1);
    control
        .commands
        .send(Command::Reconfigure(Box::new(Reconfiguration {
            reply,
            config: config(&root, false),
            sink: Box::new(Sink::default()),
            delete_ranges: vec![],
            clear_walked: vec![],
            walks: vec![],
        })))
        .unwrap();
    assert!(matches!(
        applied.try_recv(),
        Err(crossbeam_channel::TryRecvError::Empty)
    ));
    release.send(()).unwrap();
    applied.recv_timeout(Duration::from_secs(60)).unwrap();
    control.signal_stop();
    assert!(control.join_until(Instant::now() + Duration::from_secs(60)));
    crate::search_walker::clear_read_dir_hook(&root);
    assert_eq!(
        reads
            .lock()
            .unwrap()
            .iter()
            .map(|p| root_key(p))
            .collect::<Vec<_>>(),
        vec![root_key(&root)]
    );
}

#[test]
fn reconfigure_precedes_a_large_notification_backlog() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let path = root.join("image.jpg");
    std::fs::write(&path, b"image").unwrap();
    let (events_tx, events) = crossbeam_channel::unbounded();
    let old = Sink::default();
    let mut runtime = Runtime::new(
        None::<&FileListDb>,
        config(&root, false),
        old.clone(),
        Factory::default(),
        TestClock::default(),
        CountingIo::default(),
        events_tx.clone(),
        (
            Arc::new(GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
        ),
    );
    runtime.command(Command::Start(vec![]));
    for _ in 0..256 {
        events_tx
            .send(DebouncedChange {
                favorite_id: uuid::Uuid::nil(),
                path: path.clone(),
                kind: ChangeKind::Upsert,
                added_or_renamed: false,
            })
            .unwrap();
    }
    let (commands, received) = crossbeam_channel::unbounded();
    let next = Sink::default();
    let (reply, applied) = crossbeam_channel::bounded(1);
    commands
        .send(Command::Reconfigure(Box::new(Reconfiguration {
            reply,
            config: config(&root, false),
            sink: Box::new(next.clone()),
            delete_ranges: vec![],
            clear_walked: vec![],
            walks: vec![],
        })))
        .unwrap();
    runtime.drain_notifications(&received, &events);
    applied.try_recv().unwrap();
    assert!(!old.0.lock().unwrap().iter().any(|e| matches!(
        e,
        PlaceEvent::Change { .. } | PlaceEvent::FolderChange { .. }
    )));
    assert_eq!(
        next.0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, PlaceEvent::Change { .. }))
            .count(),
        64
    );
    assert_eq!(events.len(), 192);
    assert!(runtime.io.reads.borrow().is_empty());
}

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
        reply: crossbeam_channel::bounded(1).0,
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
        reply: crossbeam_channel::bounded(1).0,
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
        reply: crossbeam_channel::bounded(1).0,
        config: config(root, true),
        sink: Box::new(sink),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    }))
}

#[test]
fn reconfigure_restarts_exhausted_watch_but_keeps_an_existing_retry_deadline() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    r.watch = WatchState::Offline {
        attempt: RETRIES.len(),
        next: None,
    };
    let (reply, received) = crossbeam_channel::bounded(1);
    r.command(Command::Reconfigure(Box::new(Reconfiguration {
        reply,
        config: config(&root, true),
        sink: Box::new(Sink::default()),
        delete_ranges: vec![],
        clear_walked: vec![],
        walks: vec![],
    })));
    received.try_recv().unwrap();
    assert!(matches!(
        r.watch,
        WatchState::Offline {
            attempt: 0,
            next: Some(_)
        }
    ));
    r.clock.0.store(1, Ordering::SeqCst);
    r.health();
    assert_eq!(r.factory.starts.lock().unwrap().len(), 2);
    r.watch = WatchState::Offline {
        attempt: 2,
        next: Some(Duration::from_secs(11)),
    };
    r.command(replacement(&root, Sink::default()));
    assert!(
        matches!(r.watch, WatchState::Offline {attempt:2,next:Some(deadline)} if deadline == Duration::from_secs(11))
    );
}

#[test]
fn stopping_the_worker_disconnects_an_unhandled_reconfigure_reply() {
    struct BlockedFactory {
        entered: Sender<()>,
        release: Receiver<()>,
    }
    impl WatchFactory for BlockedFactory {
        fn start(
            &mut self,
            _: &Path,
            _: Sender<DebouncedChange>,
        ) -> Result<Box<dyn WatchHandle>, String> {
            self.entered.send(()).unwrap();
            self.release.recv().unwrap();
            Ok(Box::new(Handle(Arc::new(AtomicBool::new(false)))))
        }
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let (entered, registered) = crossbeam_channel::bounded(1);
    let (release, wait) = crossbeam_channel::bounded(1);
    let control = spawn_using(
        t.path().join("list.db"),
        config(&root, false),
        Sink::default(),
        Arc::new(GlobalIoSemaphore::new(1)),
        || true,
        BlockedFactory {
            entered,
            release: wait,
        },
        TestClock::default(),
        FsWalkerIo,
    )
    .unwrap();
    registered.recv_timeout(Duration::from_secs(5)).unwrap();
    let (reply, received) = crossbeam_channel::bounded(1);
    control
        .commands
        .send(Command::Reconfigure(Box::new(Reconfiguration {
            reply,
            config: config(&root, false),
            sink: Box::new(Sink::default()),
            delete_ranges: vec![],
            clear_walked: vec![],
            walks: vec![],
        })))
        .unwrap();
    control.signal_stop();
    release.send(()).unwrap();
    assert!(matches!(
        received.recv_timeout(Duration::from_secs(5)),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected)
    ));
    assert!(control.join_until(Instant::now() + Duration::from_secs(5)));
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
fn reconfigure_leaves_notifications_for_the_new_plan_and_sink() {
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
    assert_eq!(rx.len(), 1);
    assert!(!old.0.lock().unwrap().iter().any(|e| matches!(
        e,
        PlaceEvent::Change { .. } | PlaceEvent::FolderChange { .. }
    )));
    let change = rx.try_recv().unwrap();
    r.change(change.path, change.kind, change.added_or_renamed, true);
    assert!(
        next.0
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, PlaceEvent::Change {path,..} if path == &image))
    );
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
            reply: crossbeam_channel::bounded(1).0,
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
        reply: crossbeam_channel::bounded(1).0,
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
    cfg.lists[0].roots[0]
        .range
        .exclusions
        .push(root_key(&inner));
    cfg.lists[0].roots.push(added.clone());
    let sink = Sink::default();
    r.command(Command::Reconfigure(Box::new(Reconfiguration {
        reply: crossbeam_channel::bounded(1).0,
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
        reply: crossbeam_channel::bounded(1).0,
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
        reply: crossbeam_channel::bounded(1).0,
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
#[derive(Default)]
struct LostWatchFactory {
    lost: Arc<AtomicBool>,
    checks: Arc<std::sync::atomic::AtomicUsize>,
    starts: usize,
}
struct LostWatchHandle {
    lost: Arc<AtomicBool>,
    checks: Arc<std::sync::atomic::AtomicUsize>,
}
impl WatchHandle for LostWatchHandle {
    fn stopped(&self) -> bool {
        false
    }
    fn watch_lost(&self) -> bool {
        self.checks.fetch_add(1, Ordering::SeqCst);
        self.lost.load(Ordering::SeqCst)
    }
}
impl WatchFactory for LostWatchFactory {
    fn start(
        &mut self,
        _: &Path,
        _: Sender<DebouncedChange>,
    ) -> Result<Box<dyn WatchHandle>, String> {
        self.starts += 1;
        self.lost.store(false, Ordering::SeqCst);
        Ok(Box::new(LostWatchHandle {
            lost: self.lost.clone(),
            checks: self.checks.clone(),
        }))
    }
}
fn lost_watch_runtime<'a>(
    db: &'a FileListDb,
    root: &Path,
    sink: Sink,
) -> Runtime<'a, LostWatchFactory, TestClock, CountingIo> {
    let (events, _) = crossbeam_channel::unbounded();
    let mut runtime = Runtime::new(
        db,
        config(root, true),
        sink,
        LostWatchFactory::default(),
        TestClock::default(),
        CountingIo::default(),
        events,
        (
            Arc::new(GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
        ),
    );
    runtime.command(Command::Start(vec![]));
    drain(&mut runtime);
    runtime.io.reads.borrow_mut().clear();
    runtime
}

#[test]
fn reconfigure_observes_lost_os_watch_then_repairs_once_before_ready() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut runtime = lost_watch_runtime(&db, &root, Sink::default());
    runtime.factory.lost.store(true, Ordering::SeqCst);
    let sink = Sink::default();
    runtime.command(replacement(&root, sink.clone()));
    assert!(matches!(
        sink.0.lock().unwrap().first(),
        Some(PlaceEvent::WatchUnavailable(_))
    ));
    assert!(matches!(
        runtime.watch,
        WatchState::Offline {
            attempt: 0,
            next: Some(_)
        }
    ));
    assert_eq!(runtime.work.len(), 1);
    runtime.clock.0.store(1, Ordering::SeqCst);
    runtime.health();
    assert!(matches!(runtime.watch, WatchState::Repairing(_)));
    assert_eq!(runtime.factory.starts, 2);
    assert_eq!(runtime.work.len(), 1);
    drain(&mut runtime);
    assert_eq!(*runtime.io.reads.borrow(), vec![root]);
    let events = sink.0.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, PlaceEvent::RangeFinished { .. }))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, PlaceEvent::WatchUnavailable(_)))
            .count(),
        1
    );
    assert!(matches!(events.last(), Some(PlaceEvent::WatchReady)));
}

#[test]
fn full_and_walk_observe_lost_watch_before_enqueuing_work() {
    for full in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let sink = Sink::default();
        let mut runtime = lost_watch_runtime(&db, &root, sink.clone());
        sink.0.lock().unwrap().clear();
        runtime.factory.lost.store(true, Ordering::SeqCst);
        runtime.command(if full {
            Command::Full
        } else {
            Command::Walk(root.clone())
        });
        assert!(matches!(
            sink.0.lock().unwrap().first(),
            Some(PlaceEvent::WatchUnavailable(_))
        ));
        assert_eq!(runtime.work.len(), 1);
        runtime.clock.0.store(1, Ordering::SeqCst);
        runtime.health();
        drain(&mut runtime);
        assert_eq!(runtime.factory.starts, 2);
        assert_eq!(*runtime.io.reads.borrow(), vec![root]);
        assert!(matches!(
            sink.0.lock().unwrap().last(),
            Some(PlaceEvent::WatchReady)
        ));
    }
}

#[test]
fn periodic_health_does_not_inspect_or_repair_os_watch_loss() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let sink = Sink::default();
    let mut runtime = lost_watch_runtime(&db, &root, sink.clone());
    sink.0.lock().unwrap().clear();
    runtime.factory.lost.store(true, Ordering::SeqCst);
    for seconds in [1, 16, 1000] {
        runtime.clock.0.store(seconds, Ordering::SeqCst);
        runtime.health();
    }
    assert_eq!(runtime.factory.checks.load(Ordering::SeqCst), 0);
    assert_eq!(runtime.factory.starts, 1);
    assert!(runtime.io.reads.borrow().is_empty());
    assert!(runtime.work.is_empty());
    assert!(sink.0.lock().unwrap().is_empty());
    assert!(matches!(runtime.watch, WatchState::Active(_)));
}

#[test]
fn healthy_watch_is_retained_for_reconfigure_full_and_walk() {
    for request in 0..3 {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let sink = Sink::default();
        let mut runtime = lost_watch_runtime(&db, &root, sink.clone());
        sink.0.lock().unwrap().clear();
        runtime.command(match request {
            0 => replacement(&root, sink.clone()),
            1 => Command::Full,
            _ => Command::Walk(root),
        });
        runtime.clock.0.store(1000, Ordering::SeqCst);
        runtime.health();
        drain(&mut runtime);
        assert_eq!(runtime.factory.starts, 1);
        assert!(
            !sink
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, PlaceEvent::WatchUnavailable(_)))
        );
        assert!(matches!(runtime.watch, WatchState::Active(_)));
    }
}
