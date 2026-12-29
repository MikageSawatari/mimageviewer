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
fn stopping_a_taken_change_cancels_io_wait_while_the_permit_is_still_held() {
    for watched in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let image = root.join("image.jpg");
        std::fs::write(&image, b"image").unwrap();
        let database = temp.path().join("list.db");
        let sem = Arc::new(GlobalIoSemaphore::new(1));
        let permit = sem.acquire(crate::io_semaphore::IoPriority::High);
        let (entered, reached) = crossbeam_channel::bounded(1);
        let (release, released) = crossbeam_channel::bounded(1);
        crate::file_list_test_probe::set_before_change_hook(
            &image,
            Arc::new(move |_| {
                entered.send(()).unwrap();
                released.recv().unwrap();
            }),
        );
        let (sink, events) = crossbeam_channel::unbounded::<PlaceEvent>();
        let control = spawn_using(
            database.clone(),
            config(&root, true),
            sink,
            sem.clone(),
            || true,
            Factory {
                initial: watched.then(|| image.clone()),
                ..Default::default()
            },
            TestClock::default(),
            FsWalkerIo,
        )
        .unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(3)).unwrap(),
            PlaceEvent::WatchReady
        ));
        control
            .commands
            .send(if watched {
                Command::Start(vec![])
            } else {
                Command::Recheck(image.clone())
            })
            .unwrap();
        reached.recv_timeout(Duration::from_secs(3)).unwrap();
        release.send(()).unwrap();
        // The permit remains unavailable until after join. This observes actual
        // queueing, and avoids relying on how quickly the worker reaches acquire.
        let deadline = Instant::now() + Duration::from_secs(3);
        while sem.waiting_for_test(crate::io_semaphore::IoPriority::Low) == 0 {
            assert!(
                Instant::now() < deadline,
                "change never reached the I/O permit wait"
            );
            std::thread::yield_now();
        }
        control.signal_stop();
        assert!(control.join_until(Instant::now() + Duration::from_secs(3)));
        assert_eq!(sem.stats(), (0, 1));
        assert!(
            !FileListDb::open_at(&database)
                .unwrap()
                .contains_file(&root_key(&image))
                .unwrap()
        );
        crate::file_list_test_probe::clear_before_change_hook(&image);
        drop(permit);
    }
}

#[test]
fn stopping_held_worker_discards_unstarted_confirmations_without_changing_mark() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
    db.mark_walked(&root, "f").unwrap();
    let mut runtime = review_runtime(&db, &root, Sink::default());
    let (_, events) = crossbeam_channel::unbounded();
    runtime.cancel.store(true, Ordering::SeqCst);
    runtime.command_with_events(Command::Full, &events);
    runtime.command_with_events(Command::Walk(root.clone()), &events);
    assert!(runtime.work.is_empty());
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn adding_inner_origin_rewalks_outer_alias_target_with_unchanged_common_exclusion() {
    struct AliasIo {
        alias: PathBuf,
        target: PathBuf,
        reads: std::cell::RefCell<Vec<PathBuf>>,
    }
    impl WalkerIo for AliasIo {
        type Entries = std::vec::IntoIter<std::io::Result<std::fs::DirEntry>>;
        fn read_dir(&self, path: &Path) -> std::io::Result<Self::Entries> {
            self.reads.borrow_mut().push(path.to_path_buf());
            let mut entries = std::fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|e| e.path());
            Ok(entries.into_iter().map(Ok).collect::<Vec<_>>().into_iter())
        }
        fn file_type(&self, e: &std::fs::DirEntry) -> std::io::Result<std::fs::FileType> {
            e.file_type()
        }
        fn metadata(&self, e: &std::fs::DirEntry) -> std::io::Result<std::fs::Metadata> {
            e.metadata()
        }
        fn mark_visited(&self, path: &Path, visited: &mut HashSet<String>) -> bool {
            crate::fs_entry::mark_directory_visited(
                if path == self.alias {
                    &self.target
                } else {
                    path
                },
                visited,
            )
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("outer");
    let inner = root.join("a_inner");
    let alias = inner.join("link");
    let target = root.join("z_real");
    // Mirror the two names for one physical subtree. Identity is supplied by
    // mark_visited, so neither privileged symlink creation nor read order matters.
    for directory in [alias.join("hidden"), target.join("hidden")] {
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("image.jpg"), b"image").unwrap();
    }
    let excluded = vec![alias.join("hidden")];
    let image = target.join("hidden/image.jpg");
    let outer_id = uuid::Uuid::new_v4();
    let inner_id = uuid::Uuid::new_v4();
    let make_config = |include_inner: bool| {
        let mut targets = vec![crate::file_list_places::ListTarget {
            favorite_id: outer_id,
            path: root.clone(),
            wants_list: true,
            wants_similar_watch: false,
        }];
        if include_inner {
            targets.push(crate::file_list_places::ListTarget {
                favorite_id: inner_id,
                path: inner.clone(),
                wants_list: true,
                wants_similar_watch: false,
            });
        }
        let places = crate::file_list_places::plan_places(&targets, &excluded, |_| false);
        assert_eq!(places.watches.len(), 1);
        assert_eq!(places.list.len(), 1);
        PlaceConfig {
            watch: places.watches[0].clone(),
            lists: places
                .list
                .iter()
                .map(|place| ListPlan {
                    place: place.clone(),
                    roots: places
                        .walks
                        .iter()
                        .filter(|r| r.place == place.root)
                        .cloned()
                        .collect(),
                    fingerprint: "same-exclusion".into(),
                })
                .collect(),
            common_excluded: excluded.clone(),
            startup: Startup::Check,
            review_after_initial: false,
        }
    };
    let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
    for with_inner in [false, true] {
        let (events, _) = crossbeam_channel::unbounded();
        let mut runtime = Runtime::new(
            &db,
            make_config(with_inner),
            Sink::default(),
            Factory::default(),
            TestClock::default(),
            AliasIo {
                alias: alias.clone(),
                target: target.clone(),
                reads: Default::default(),
            },
            events,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        runtime.command(Command::Start(vec![]));
        drain(&mut runtime);
        let reads = runtime.io.reads.borrow();
        assert_eq!(reads.iter().filter(|p| **p == root).count(), 1);
        assert!(reads.contains(&alias));
        assert_eq!(reads.contains(&target), with_inner);
        assert_eq!(reads.contains(&target.join("hidden")), with_inner);
        assert_eq!(db.contains_file(&root_key(&image)).unwrap(), with_inner);
        assert!(!reads.contains(&excluded[0]));
        assert_eq!(db.walked(&root).unwrap().as_deref(), Some("same-exclusion"));
    }
}
