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
        drain(&mut runtime);
        runtime.clock.0.store(1000, Ordering::SeqCst);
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
fn checking_one_folder_after_a_lost_watch_walks_the_whole_place_once() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let inner = root.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut runtime = lost_watch_runtime(&db, &root, Sink::default());
    drain(&mut runtime);
    runtime.io.reads.borrow_mut().clear();
    // Added while nobody was watching, outside the folder that is checked.
    let missed = root.join("missed.jpg");
    std::fs::write(&missed, b"image").unwrap();
    runtime.factory.lost.store(true, Ordering::SeqCst);
    runtime.command(Command::Walk(inner.clone()));
    drain(&mut runtime);
    runtime.clock.0.store(1000, Ordering::SeqCst);
    runtime.health();
    drain(&mut runtime);
    assert!(db.contains_file(&root_key(&missed)).unwrap());
    assert_eq!(*runtime.io.reads.borrow(), vec![root, inner]);
    assert_eq!(runtime.factory.starts, 2);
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
fn exhausted_watch_restarts_immediately_and_only_walks_once() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut runtime = lost_watch_runtime(&db, &root, Sink::default());
    runtime.watch = WatchState::Offline {
        attempt: 5,
        next: None,
    };
    runtime.command(Command::Full);
    assert_eq!(runtime.factory.starts, 2);
    drain(&mut runtime);
    assert_eq!(*runtime.io.reads.borrow(), vec![root.clone()]);
    runtime.clock.0.store(1000, Ordering::SeqCst);
    runtime.health();
    drain(&mut runtime);
    assert_eq!(*runtime.io.reads.borrow(), vec![root]);
    assert_eq!(runtime.factory.starts, 2);
}

#[test]
fn stop_discards_rechecks_but_invalidates_queued_full_and_walk() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut runtime = review_runtime(&db, &root, Sink::default());
    runtime.command(Command::Start(vec![]));
    drain(&mut runtime);
    assert!(db.walked(&root).unwrap().is_some());
    let (tx, rx) = crossbeam_channel::unbounded();
    for _ in 0..256 {
        tx.send(Command::Recheck(root.join("missing.jpg"))).unwrap();
    }
    tx.send(Command::Full).unwrap();
    tx.send(Command::Walk(root.clone())).unwrap();
    runtime.cancel.store(true, Ordering::SeqCst);
    runtime.finish(&rx);
    assert!(db.walked(&root).unwrap().is_none());
    assert!(runtime.work.is_empty());
}

#[test]
fn a_taken_watch_notification_finishes_even_after_cancel() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let image = root.join("image.jpg");
    std::fs::write(&image, b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut runtime = review_runtime(&db, &root, Sink::default());
    runtime.cancel.store(true, Ordering::SeqCst);
    runtime.change(image.clone(), ChangeKind::Upsert, false, true);
    assert!(db.contains_file(&root_key(&image)).unwrap());
}

#[test]
fn a_live_watch_and_queued_events_are_returned_from_the_worker() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let (sender, events) = crossbeam_channel::unbounded();
    let initial = Handover {
        watch: Box::new(Handle(Arc::new(AtomicBool::new(false)))),
        events_tx: sender.clone(),
        events,
    };
    let factory = Factory::default();
    let starts = factory.starts.clone();
    let database = t.path().join("list.db");
    let control = spawn_using_handover(
        database.clone(),
        config(&root, true),
        Sink::default(),
        Arc::new(GlobalIoSemaphore::new(1)),
        || true,
        factory,
        TestClock::default(),
        FsWalkerIo,
        Some(initial),
    )
    .unwrap();
    // Held never takes a watch notification; both ordinary and overflow notices survive.
    for path in [root.join("new.jpg"), PathBuf::from(OVERFLOW_MARKER_PATH)] {
        sender
            .send(DebouncedChange {
                favorite_id: uuid::Uuid::nil(),
                path,
                kind: ChangeKind::Upsert,
                added_or_renamed: true,
            })
            .unwrap();
    }
    control.signal_handover();
    let result = control.join_handover(&crossbeam_channel::never());
    let handover = match result {
        Ok(Some(handover)) => handover,
        _ => panic!("healthy watch must transfer"),
    };
    assert_eq!(handover.events.len(), 2);
    assert!(!handover.watch.stopped());
    assert!(
        starts.lock().unwrap().is_empty(),
        "a handed-over watch is not recreated"
    );
    // The old worker has stopped, but its OS watcher and FIFO remain live.
    let image = root.join("new.jpg");
    std::fs::write(&image, b"image added during handover").unwrap();
    let (sink, notices) = crossbeam_channel::unbounded::<PlaceEvent>();
    let next_factory = Factory::default();
    let next_starts = next_factory.starts.clone();
    let next = spawn_using_handover(
        database.clone(),
        config(&root, true),
        sink,
        Arc::new(GlobalIoSemaphore::new(1)),
        || false,
        next_factory,
        TestClock::default(),
        FsWalkerIo,
        Some(handover),
    )
    .unwrap();
    next.commands.send(Command::Start(vec![])).unwrap();
    let mut received_image = false;
    let mut received_overflow = false;
    loop {
        match notices.recv_timeout(Duration::from_secs(3)).unwrap() {
            PlaceEvent::Change { path, .. } | PlaceEvent::FolderChange { path, .. }
                if path == image =>
            {
                received_image = true
            }
            PlaceEvent::Overflow => {
                assert!(
                    received_image,
                    "ordinary notice must precede the queued overflow"
                );
                received_overflow = true;
            }
            PlaceEvent::RangeFinished { .. } => break,
            _ => {}
        }
    }
    assert!(received_image && received_overflow);
    assert!(
        FileListDb::open_at(&database)
            .unwrap()
            .contains_file(&root_key(&image))
            .unwrap()
    );
    assert!(
        next_starts.lock().unwrap().is_empty(),
        "the successor uses the same OS watch"
    );
    next.signal_stop();
    assert!(next.join_until(Instant::now() + Duration::from_secs(3)));
}

#[test]
fn lost_watch_is_dropped_instead_of_returned_for_handover() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let (sender, events) = crossbeam_channel::unbounded();
    let control = spawn_using_handover(
        t.path().join("list.db"),
        config(&root, false),
        Sink::default(),
        Arc::new(GlobalIoSemaphore::new(1)),
        || true,
        Factory::default(),
        TestClock::default(),
        FsWalkerIo,
        Some(Handover {
            watch: Box::new(LostWatchHandle {
                lost: Arc::new(AtomicBool::new(true)),
                checks: Default::default(),
            }),
            events_tx: sender,
            events,
        }),
    )
    .unwrap();
    control.signal_handover();
    assert!(matches!(
        control.join_handover(&crossbeam_channel::never()),
        Ok(None)
    ));
}

#[test]
fn healthy_watch_is_retained_for_full_and_walk() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut runtime = lost_watch_runtime(&db, &root, Sink::default());
    runtime.command(Command::Full);
    drain(&mut runtime);
    runtime.command(Command::Walk(root));
    drain(&mut runtime);
    assert_eq!(runtime.factory.starts, 1);
    assert!(matches!(runtime.watch, WatchState::Active(_)));
}

#[test]
fn unavailable_watch_is_not_handed_over_and_successor_repairs_once() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let image = root.join("image.jpg");
    std::fs::write(&image, b"initial").unwrap();
    let database = temp.path().join("list.db");
    let (sink, notices) = crossbeam_channel::unbounded::<PlaceEvent>();
    let control = spawn_using_handover(
        database.clone(),
        config(&root, true),
        sink,
        Arc::new(GlobalIoSemaphore::new(1)),
        || false,
        Factory {
            answers: VecDeque::from([false]),
            ..Default::default()
        },
        TestClock::default(),
        FsWalkerIo,
        None,
    )
    .unwrap();
    assert!(matches!(
        notices.recv_timeout(Duration::from_secs(3)).unwrap(),
        PlaceEvent::WatchUnavailable(_)
    ));
    control.signal_handover();
    let inherited = match control.join_handover(&crossbeam_channel::never()) {
        Ok(watch) => watch,
        Err(_) => panic!("unavailable worker must stop"),
    };
    assert!(inherited.is_none(), "retry state cannot be handed over");

    let reads = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let observed_reads = reads.clone();
    crate::search_walker::set_read_dir_hook(
        &root,
        Arc::new(move |path| {
            observed_reads.lock().unwrap().push(path.to_path_buf());
        }),
    );
    let clock = TestClock::default();
    let factory = Factory::default();
    let starts = factory.starts.clone();
    let (sink, notices) = crossbeam_channel::unbounded::<PlaceEvent>();
    let next = spawn_using_handover(
        database.clone(),
        config(&root, true),
        sink,
        Arc::new(GlobalIoSemaphore::new(1)),
        || false,
        factory,
        clock.clone(),
        FsWalkerIo,
        inherited,
    )
    .unwrap();
    assert!(matches!(
        notices.recv_timeout(Duration::from_secs(3)).unwrap(),
        PlaceEvent::WatchReady
    ));
    next.commands.send(Command::Start(vec![])).unwrap();
    loop {
        if matches!(
            notices.recv_timeout(Duration::from_secs(3)).unwrap(),
            PlaceEvent::RangeFinished { .. }
        ) {
            break;
        }
    }

    clock.0.store(1000, Ordering::SeqCst);
    // Each changed single-file recheck is a channel barrier, not a walk. Two
    // barriers force a new health round after the clock advance, even if the
    // first command woke a receiver whose health check preceded that advance.
    for bytes in [&b"first change"[..], &b"second, longer change"[..]] {
        std::fs::write(&image, bytes).unwrap();
        next.commands.send(Command::Recheck(image.clone())).unwrap();
        loop {
            if matches!(notices.recv_timeout(Duration::from_secs(3)).unwrap(), PlaceEvent::Change {path,..} if path == image)
            {
                break;
            }
        }
    }
    assert_eq!(*starts.lock().unwrap(), vec![root.clone()]);
    assert_eq!(*reads.lock().unwrap(), vec![root.clone()]);
    assert_eq!(
        FileListDb::open_at(&database)
            .unwrap()
            .walked(&root)
            .unwrap()
            .as_deref(),
        Some("f")
    );
    next.signal_stop();
    assert!(next.join_until(Instant::now() + Duration::from_secs(3)));
    crate::search_walker::clear_read_dir_hook(&root);
}
