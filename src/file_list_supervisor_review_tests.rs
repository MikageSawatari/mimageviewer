// Included inside supervisor::tests to reuse the deterministic watcher and clock.
#[test]
fn held_offline_or_repairing_start_forces_one_walk_despite_matching_mark() {
    for recover_while_held in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("new.jpg"), b"image").unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        db.mark_walked(&root, "f").unwrap();
        let sink = Sink::default();
        let clock = TestClock::default();
        let factory = Factory {
            answers: VecDeque::from([false, true]),
            ..Default::default()
        };
        let (tx, _) = crossbeam_channel::unbounded();
        let mut cfg = config(&root, true);
        cfg.startup = Startup::SkipMatching;
        let mut runtime = Runtime::new(
            &db,
            cfg,
            sink.clone(),
            factory,
            clock.clone(),
            CountingIo::default(),
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        if recover_while_held {
            clock.0.store(1, Ordering::SeqCst);
            runtime.health();
            assert!(matches!(runtime.watch, WatchState::Repairing(_)));
        } else {
            assert!(matches!(runtime.watch, WatchState::Offline { .. }));
        }
        runtime.command(Command::Start(vec![]));
        assert_eq!(runtime.work.len(), 1);
        assert!(db.walked(&root).unwrap().is_none());
        {
            let events = sink.0.lock().unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, PlaceEvent::Initial { .. }))
                    .count(),
                1
            );
            assert!(events.iter().any(|e| matches!(
                e,
                PlaceEvent::Initial {
                    walk: true,
                    available: true,
                    ..
                }
            )));
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, PlaceEvent::WalkStarted(_)))
                    .count(),
                1
            );
            assert!(!events.iter().any(|e| matches!(e, PlaceEvent::WatchReady)));
        }
        drain(&mut runtime);
        assert_eq!(runtime.io.reads.borrow().as_slice(), &[root.clone()]);
        assert_eq!(db.directory_images(&root).unwrap().len(), 1);
        if recover_while_held {
            let events = sink.0.lock().unwrap();
            let ready = events
                .iter()
                .position(|e| matches!(e, PlaceEvent::WatchReady))
                .unwrap();
            assert!(matches!(
                &events[ready - 1],
                PlaceEvent::RangeFinished {origins,..} if origins.iter().any(|o|o.outcome==Some(WalkOutcome::Complete))
            ));
        }
    }
}

#[test]
fn inner_origin_finishes_before_the_outer_origin_starts_reading() {
    for incomplete in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("outer");
        let inner = root.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(root.join("outer.jpg"), b"outer").unwrap();
        std::fs::write(inner.join("inner.jpg"), b"inner").unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let mut cfg = config(&root, true);
        cfg.lists[0].roots = vec![
            WalkRoot {
                place: root_key(&root),
                path: root.clone(),
                range: OwnedRange {
                    root: root_key(&root),
                    exclusions: vec![root_key(&inner)],
                },
            },
            WalkRoot {
                place: root_key(&root),
                path: inner.clone(),
                range: OwnedRange {
                    root: root_key(&inner),
                    exclusions: vec![],
                },
            },
        ];
        let sink = Sink::default();
        let (tx, _) = crossbeam_channel::unbounded();
        let io = CountingIo {
            fault: if incomplete {
                crate::file_list_scan::tests::Fault::Read(inner.clone())
            } else {
                Default::default()
            },
            ..Default::default()
        };
        let mut runtime = Runtime::new(
            &db,
            cfg,
            sink.clone(),
            Factory::default(),
            TestClock::default(),
            io,
            tx,
            (
                Arc::new(GlobalIoSemaphore::new(1)),
                Arc::new(AtomicBool::new(false)),
            ),
        );
        runtime.command(Command::Start(vec![]));
        runtime.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
        assert_eq!(runtime.io.reads.borrow().as_slice(), &[inner.clone()]);
        assert_eq!(runtime.work.len(), 1);
        {
            let events = sink.0.lock().unwrap();
            let origins = events
                .iter()
                .filter_map(|e| match e {
                    PlaceEvent::RangeFinished { range, origins, .. } => Some((
                        range,
                        origins
                            .iter()
                            .find(|o| o.range == *range)
                            .unwrap()
                            .outcome
                            .unwrap(),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(origins.len(), 1);
            assert_eq!(origins[0].0.root, root_key(&inner));
            assert_eq!(
                origins[0].1,
                if incomplete {
                    WalkOutcome::Incomplete
                } else {
                    WalkOutcome::Complete
                }
            );
        }
        drain(&mut runtime);
        let events = sink.0.lock().unwrap();
        let origins = events
            .iter()
            .filter_map(|e| match e {
                PlaceEvent::RangeFinished { range, .. } => Some(range.root.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        // The last origin is reported only by the final completion, once.
        assert_eq!(origins, vec![root_key(&inner), root_key(&root)]);
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, PlaceEvent::RangeFinished { .. }))
                .count(),
            2
        );
    }
}
#[test]
fn unreadable_recheck_cannot_start_an_inventory_index_compare_loop() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    std::fs::create_dir(&root).unwrap();
    let image = root.join("a.jpg");
    std::fs::write(&image, b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    db.upsert_file(&crate::file_list_db::ListFile {
        path: crate::search_index_db::normalize_path(&image),
        real_path: Some(image.to_string_lossy().replace('\\', "/")),
        kind: crate::fts_index::IndexKind::Image,
        sig_mtime: 1,
        sig_size: 1,
        body_mtime_ms: None,
        body_size: None,
    })
    .unwrap();
    let meta = crate::fts_meta::FtsMetaDb::open_at(&t.path().join("fts.db")).unwrap();
    let sink = Sink::default();
    let mut runtime = review_runtime(&db, &root, sink.clone());
    runtime.phase = Phase::Running;
    runtime.io.fault = crate::file_list_scan::tests::Fault::Metadata(image.clone());
    let scope = OwnedRange {
        root: root_key(&root),
        exclusions: vec![],
    };
    let cancel = AtomicBool::new(false);
    let result = crate::index_list_compare::compare(
        &db,
        &meta,
        crate::index_list_compare::CompareScope {
            owned: &scope,
            changed: &scope,
            favorite_id: uuid::Uuid::nil(),
            favorite_root: &root,
            list_place: &root,
            gate: None,
            captions: None,
            keep_existing_books: true,
            observed_books: None,
            cancel: &cancel,
        },
        &runtime.io,
        |_, _| -> Result<crate::ingest_worker::IngestStats, String> { panic!("unreadable file") },
    )
    .unwrap();
    assert_eq!(result.recheck_paths.len(), 1);
    sink.0.lock().unwrap().clear();
    for path in result.recheck_paths {
        runtime.command(Command::Recheck(path));
    }
    assert!(
        sink.0.lock().unwrap().is_empty(),
        "unchanged recheck must emit no index work"
    );
    assert!(runtime.work.is_empty());
}
fn review_runtime<'a>(
    db: &'a FileListDb,
    root: &Path,
    sink: Sink,
) -> Runtime<'a, Factory, TestClock, CountingIo> {
    let (tx, _) = crossbeam_channel::unbounded();
    Runtime::new(
        db,
        config(root, true),
        sink,
        Factory::default(),
        TestClock::default(),
        CountingIo::default(),
        tx,
        (
            Arc::new(GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
        ),
    )
}

#[test]
fn ancestor_notice_never_deletes_an_unavailable_list_place() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("outer/group/photos");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.jpg"), b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.config.watch.path = t.path().join("outer");
    r.config.watch.root = root_key(&r.config.watch.path);
    r.command(Command::Start(vec![]));
    drain(&mut r);
    std::fs::rename(root.parent().unwrap(), t.path().join("moved")).unwrap();
    r.change(
        root.parent().unwrap().to_path_buf(),
        ChangeKind::Remove,
        false,
        true,
    );
    assert_eq!(db.directory_images(&root).unwrap().len(), 1);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    std::fs::rename(t.path().join("moved"), root.parent().unwrap()).unwrap();
    r.change(
        root.parent().unwrap().to_path_buf(),
        ChangeKind::Upsert,
        true,
        true,
    );
    assert_eq!(r.work.len(), 1);
    drain(&mut r);
    assert_eq!(
        r.io.reads
            .borrow()
            .iter()
            .filter(|p| root_key(p) == root_key(&root))
            .count(),
        2
    );
}

#[test]
fn single_write_failure_during_walk_cannot_restore_the_mark() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir_all(root.join("child")).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let sink = Sink::default();
    let mut r = review_runtime(&db, &root, sink.clone());
    r.command(Command::Start(vec![]));
    r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
    db.write(|tx| tx.execute_batch("CREATE TRIGGER reject_single BEFORE INSERT ON list_files BEGIN SELECT RAISE(FAIL,'test'); END;")).unwrap();
    let image = root.join("late.jpg");
    std::fs::write(&image, b"image").unwrap();
    r.change(image, ChangeKind::Upsert, true, true);
    db.write(|tx| tx.execute_batch("DROP TRIGGER reject_single"))
        .unwrap();
    drain(&mut r);
    assert!(db.walked(&root).unwrap().is_none());
    assert!(sink.0.lock().unwrap().iter().any(|e| matches!(
        e,
        PlaceEvent::RangeFinished {origins,..} if origins.iter().any(|o|o.outcome==Some(WalkOutcome::Incomplete))
    )));
}

#[test]
fn queued_full_or_partial_invalidates_the_mark_before_held_stop() {
    for walk in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        db.mark_walked(&root, "f").unwrap();
        let mut r = review_runtime(&db, &root, Sink::default());
        r.command(if walk {
            Command::Walk(root.join("child"))
        } else {
            Command::Full
        });
        r.command(Command::Stop);
        assert!(db.walked(&root).unwrap().is_none());
    }
}

#[test]
fn removed_sidecar_delivers_folder_change_so_consumers_apply_single_then_compare() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("a.jpg"), b"image").unwrap();
    let sidecar = root.join("a.txt");
    std::fs::write(&sidecar, b"tags").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let sink = Sink::default();
    let mut r = review_runtime(&db, &root, sink.clone());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    std::fs::remove_file(&sidecar).unwrap();
    r.change(sidecar.clone(), ChangeKind::Remove, false, true);
    assert!(
        matches!(sink.0.lock().unwrap().last(),Some(PlaceEvent::FolderChange {path,kind:ChangeKind::Remove,range,..}) if path==&sidecar && range.contains(&root_key(&sidecar)))
    );
    assert_eq!(db.directory_images(&root).unwrap()[0].sig_size, 5);
}

#[test]
fn known_absent_watch_paths_compare_subtrees_even_without_inventory_rows() {
    for (name, kind) in [
        ("books", ChangeKind::Remove),
        ("books", ChangeKind::Upsert),
        ("orphan.txt", ChangeKind::Remove),
        ("orphan.json", ChangeKind::Remove),
    ] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let path = root.join(name);
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let sink = Sink::default();
        let mut runtime = review_runtime(&db, &root, sink.clone());
        runtime.phase = Phase::Running;
        sink.0.lock().unwrap().clear();
        // No list rows exist: caption books are deliberately absent from this DB.
        runtime.change(path.clone(), kind, false, true);
        let events = sink.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert!(
            matches!(&events[0],PlaceEvent::FolderChange {path:p,kind:observed,range,..}
            if p==&path && *observed==kind && range.contains(&root_key(&path)) && range.contains(&root_key(&path.join("book.zip"))))
        );
        drop(events);
        sink.0.lock().unwrap().clear();
        runtime.command(Command::Recheck(path));
        assert!(
            sink.0.lock().unwrap().is_empty(),
            "unchanged recheck must not circulate"
        );
    }
}

#[test]
fn still_present_file_is_single_and_uncertain_absence_is_folder_change() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let path = root.join("image.jpg");
    std::fs::write(&path, b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let sink = Sink::default();
    let mut runtime = review_runtime(&db, &root, sink.clone());
    runtime.phase = Phase::Running;
    sink.0.lock().unwrap().clear();
    runtime.change(path.clone(), ChangeKind::Remove, false, true);
    assert!(
        matches!(sink.0.lock().unwrap().last(),Some(PlaceEvent::Change {path:p,kind:ChangeKind::Remove,..}) if p==&path)
    );
    std::fs::remove_file(&path).unwrap();
    runtime.io.fault = crate::file_list_scan::tests::Fault::Exists(path.clone());
    sink.0.lock().unwrap().clear();
    runtime.change(path.clone(), ChangeKind::Remove, false, true);
    assert!(
        matches!(sink.0.lock().unwrap().last(),Some(PlaceEvent::FolderChange {path:p,kind:ChangeKind::Remove,..}) if p==&path)
    );
}

#[test]
fn notification_backlog_is_bounded_and_does_not_starve_a_walk_or_stop() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    let (tx, events) = crossbeam_channel::unbounded();
    let (_commands, rx) = crossbeam_channel::unbounded();
    for _ in 0..100 {
        tx.send(DebouncedChange {
            favorite_id: uuid::Uuid::nil(),
            path: root.join("missing.jpg"),
            kind: ChangeKind::Remove,
            added_or_renamed: false,
        })
        .unwrap();
    }
    r.drain_notifications(&rx, &events);
    assert_eq!(events.len(), 36);
    r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
    assert_eq!(r.io.reads.borrow().len(), 1);
    r.cancel.store(true, Ordering::SeqCst);
    r.drain_notifications(&rx, &events);
    assert!(matches!(r.phase, Phase::Stopped));
    assert_eq!(events.len(), 36);
}

#[test]
fn watch_only_and_failed_database_workers_still_prepare_and_deliver_changes() {
    for (has_list, present) in [(false, false), (false, true), (true, false), (true, true)] {
        let t = tempfile::tempdir().unwrap();
        let db_path = t.path().join("unopenable");
        std::fs::create_dir(&db_path).unwrap();
        let (sink, events) = crossbeam_channel::unbounded();
        let mut factory = Factory::default();
        let path = t.path().join("image.jpg");
        if present {
            std::fs::write(&path, b"image").unwrap();
        }
        factory.initial = Some(path.clone());
        let control = spawn_using(
            db_path.clone(),
            config(t.path(), has_list),
            sink,
            Arc::new(GlobalIoSemaphore::new(1)),
            || false,
            factory,
            TestClock::default(),
            CountingIo::default(),
        )
        .unwrap();
        if has_list {
            assert!(matches!(
                events.recv_timeout(Duration::from_secs(5)).unwrap(),
                PlaceEvent::WriteFailed { .. }
            ));
        }
        assert_eq!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            PlaceEvent::WatchReady
        );
        control.commands.send(Command::Start(vec![])).unwrap();
        let change = events.recv_timeout(Duration::from_secs(5)).unwrap();
        if present {
            assert!(matches!(change,PlaceEvent::Change {path:p,..} if p==path));
        } else {
            assert!(matches!(change,PlaceEvent::FolderChange {path:p,..} if p==path));
        }
        if has_list {
            assert!(matches!(
                events.recv_timeout(Duration::from_secs(5)).unwrap(),
                PlaceEvent::Initial {
                    available: false,
                    ..
                }
            ));
        }
        assert!(control.join_until(Instant::now() + Duration::from_secs(5)));
    }
}

#[cfg(windows)]
#[test]
fn rename_notice_discards_cached_leaf_spelling_before_observation() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let old = root.join("photo.jpg");
    let new = root.join("PHOTO.JPG");
    std::fs::write(&old, b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.change(old.clone(), ChangeKind::Upsert, false, true);
    std::fs::rename(&old, &new).unwrap();
    r.change(old, ChangeKind::Upsert, true, true);
    assert!(
        db.directory_images(&root).unwrap()[0]
            .real_path
            .as_ref()
            .unwrap()
            .ends_with("/PHOTO.JPG")
    );
}

#[test]
fn migration_checkpoint_replays_sidecar_removal_and_folder_rename_from_fake_watch() {
    use crate::file_list_places::{ListTarget, plan_places};
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos");
    let old = root.join("old");
    let new = root.join("new");
    std::fs::create_dir_all(&old).unwrap();
    let image = root.join("a.jpg");
    let sidecar = root.join("a.txt");
    std::fs::write(&image, b"image").unwrap();
    std::fs::write(&sidecar, b"caption").unwrap();
    std::fs::write(old.join("child.jpg"), b"child").unwrap();
    let favorite = crate::settings::FavoriteEntry {
        id: uuid::Uuid::nil(),
        name: String::new(),
        path: root.clone(),
        cover_auto_crop: Default::default(),
        auto_index_metadata: true,
        auto_index_structure: false,
        auto_index_similar: false,
        auto_index_thumbs: false,
        idle_prepare_auto_tags: false,
        idle_prepare_captions: false,
        idle_prepare_range: crate::settings::IdlePrepareRange::All,
    };
    let owners = crate::metadata_ownership::metadata_ownership(&[favorite], &[]);
    let places = plan_places(
        &[ListTarget {
            favorite_id: uuid::Uuid::nil(),
            path: root.clone(),
            wants_list: true,
            wants_similar_watch: true,
        }],
        &[],
        |_| false,
    );
    let source = t.path().join("fts.db");
    let conn = rusqlite::Connection::open(&source).unwrap();
    conn.execute_batch("CREATE TABLE files(path TEXT PRIMARY KEY,kind INTEGER,mtime INTEGER,file_size INTEGER);CREATE TABLE index_state(key TEXT PRIMARY KEY,value INTEGER);CREATE TABLE scanned_once(root TEXT PRIMARY KEY,fingerprint TEXT);PRAGMA user_version=12;").unwrap();
    for path in [&image, &old.join("child.jpg")] {
        let crate::index_candidate::CandidateObservation::Eligible(c) =
            crate::index_candidate::observe_candidate(
                path,
                crate::search_index_db::normalize_path(path),
                None,
                &mut ExistingPathCasingCache::default(),
                &FsWalkerIo,
            )
            .unwrap()
        else {
            panic!("candidate")
        };
        conn.execute(
            "INSERT INTO files VALUES(?1,1,?2,?3)",
            rusqlite::params![c.key, c.diff_mtime, c.diff_size],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO scanned_once VALUES(?1,?2)",
        rusqlite::params![
            root_key(&root),
            crate::indexer_supervisor::fts_scan_fingerprint(&root, uuid::Uuid::nil(), &[], &[])
        ],
    )
    .unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let (notify, events) = crossbeam_channel::unbounded();
    let mut cfg = config(&root, true);
    cfg.startup = Startup::SkipMatching;
    let mut r = Runtime::new(
        &db,
        cfg,
        Sink::default(),
        Factory::default(),
        TestClock::default(),
        CountingIo::default(),
        notify.clone(),
        (
            Arc::new(GlobalIoSemaphore::new(1)),
            Arc::new(AtomicBool::new(false)),
        ),
    );
    let mut checkpoints = 0;
    let migration = crate::file_list_migration::migrate_inner(
        &db,
        &source,
        &places,
        &owners,
        &[],
        |_| "f".into(),
        |_| {
            checkpoints += 1;
            if checkpoints > 1 {
                return Ok(());
            }
            std::fs::remove_file(&sidecar).unwrap();
            std::fs::rename(&old, &new).unwrap();
            for (path, kind, added) in [
                (sidecar.clone(), ChangeKind::Remove, false),
                (old.clone(), ChangeKind::Remove, false),
                (new.clone(), ChangeKind::Upsert, true),
            ] {
                notify
                    .send(DebouncedChange {
                        favorite_id: uuid::Uuid::nil(),
                        path,
                        kind,
                        added_or_renamed: added,
                    })
                    .unwrap();
            }
            assert!(matches!(r.phase, Phase::Held));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(checkpoints, 1 + places.walks.len());
    assert_eq!(events.len(), 3);
    assert!(r.io.reads.borrow().is_empty());
    r.command_with_events(Command::Start(migration.handoffs), &events);
    assert!(events.is_empty());
    drain(&mut r);
    assert!(db.directory_images(&old).unwrap().is_empty());
    assert_eq!(db.directory_images(&new).unwrap().len(), 1);
    assert_eq!(db.directory_images(&root).unwrap()[0].sig_size, 5);
    assert_eq!(r.io.reads.borrow().as_slice(), &[new]);
}

#[test]
fn whole_place_walk_sets_missing_mark_and_watch_only_directory_notice_is_scoped() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.phase = Phase::Running;
    r.command(Command::Walk(root.clone()));
    drain(&mut r);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    r.config.lists.clear();
    let sink = Sink::default();
    r.sink = Box::new(sink.clone());
    for path in [root.clone(), root.join("missing")] {
        r.change(path.clone(), ChangeKind::Upsert, true, true);
        assert!(
            matches!(sink.0.lock().unwrap().last(),Some(PlaceEvent::FolderChange {path:p,from_watch:true,..}) if p==&path)
        );
    }
}

#[test]
fn start_drains_accepted_notifications_before_initial_decision() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let image = root.join("a.jpg");
    std::fs::write(&image, b"image").unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    db.mark_walked(&root, "f").unwrap();
    let sink = Sink::default();
    let mut r = review_runtime(&db, &root, sink.clone());
    r.config.startup = Startup::SkipMatching;
    let (tx, rx) = crossbeam_channel::unbounded();
    tx.send(DebouncedChange {
        favorite_id: uuid::Uuid::nil(),
        path: image,
        kind: ChangeKind::Upsert,
        added_or_renamed: false,
    })
    .unwrap();
    r.command_with_events(Command::Start(vec![]), &rx);
    let e = sink.0.lock().unwrap();
    let change = e
        .iter()
        .position(|e| matches!(e, PlaceEvent::Change { .. }))
        .unwrap();
    let initial = e
        .iter()
        .position(|e| matches!(e, PlaceEvent::Initial { .. }))
        .unwrap();
    assert!(change < initial);
    assert_eq!(db.directory_images(&root).unwrap().len(), 1);
}

#[test]
fn immutable_full_resumes_after_front_partial_and_publishes_only_when_all_work_finishes() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let old = root.join("old");
    std::fs::create_dir_all(&old).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let sink = Sink::default();
    let mut r = review_runtime(&db, &root, sink.clone());
    r.command(Command::Start(vec![]));
    let sem = GlobalIoSemaphore::new(1);
    let stop = AtomicBool::new(false);
    r.step(&sem, &stop);
    assert_eq!(r.io.reads.borrow().as_slice(), &[root.clone()]);
    let fresh = root.join("fresh");
    std::fs::create_dir(&fresh).unwrap();
    std::fs::write(fresh.join("a.jpg"), b"image").unwrap();
    r.command(Command::Walk(fresh.clone()));
    assert_eq!(r.work.len(), 2);
    assert!(db.walked(&root).unwrap().is_none());
    r.step(&sem, &stop);
    assert_eq!(r.io.reads.borrow().last(), Some(&fresh));
    assert!(db.walked(&root).unwrap().is_none());
    assert_eq!(
        sink.0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, PlaceEvent::PartialFinished(_)))
            .count(),
        1
    );
    r.command(Command::Full);
    drain(&mut r);
    let reads = r.io.reads.borrow();
    for p in [&root, &old, &fresh] {
        assert_eq!(
            reads.iter().filter(|r| *r == p).count(),
            2,
            "{}",
            p.display()
        );
    }
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    assert_eq!(db.directory_images(&fresh).unwrap().len(), 1);
}
#[test]
fn queued_work_stop_keeps_mark_absent_and_partial_failure_does_not_restore_it() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let child = root.join("child");
    std::fs::create_dir_all(&child).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    db.mark_walked(&root, "f").unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.config.startup = Startup::SkipMatching;
    r.command(Command::Start(vec![]));
    assert!(r.work.is_empty());
    r.command(Command::Walk(child.clone()));
    assert!(db.walked(&root).unwrap().is_none());
    r.command(Command::Stop);
    assert!(db.walked(&root).unwrap().is_none());
    let mut restarted = review_runtime(&db, &root, Sink::default());
    restarted.config.startup = Startup::SkipMatching;
    restarted.command(Command::Start(vec![]));
    assert_eq!(restarted.work.len(), 1);
    drain(&mut restarted);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    restarted.io.fault = crate::file_list_scan::tests::Fault::Read(child.clone());
    restarted.command(Command::Walk(child));
    drain(&mut restarted);
    assert!(db.walked(&root).unwrap().is_none());
    let mut next = review_runtime(&db, &root, Sink::default());
    next.config.startup = Startup::SkipMatching;
    next.command(Command::Start(vec![]));
    assert_eq!(next.work.len(), 1);
}
#[test]
fn unstarted_requests_merge_into_the_wider_one_in_either_order() {
    for narrow_first in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let mut r = review_runtime(&db, &root, Sink::default());
        if narrow_first {
            r.command(Command::Walk(child.clone()));
        }
        r.command(Command::Full);
        r.command(Command::Full);
        r.command(Command::Walk(child.clone()));
        assert_eq!(r.work.len(), 1);
        r.command(Command::Start(vec![]));
        assert_eq!(r.work.len(), 1);
        drain(&mut r);
        assert_eq!(r.io.reads.borrow().as_slice(), &[root.clone(), child]);
        assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    }
}

#[test]
fn a_request_during_a_walk_is_always_read_afterwards_at_most_once_more() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let unread = root.join("unread");
    std::fs::create_dir_all(&unread).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    let sem = GlobalIoSemaphore::new(1);
    let stop = AtomicBool::new(false);
    r.step(&sem, &stop);
    for _ in 0..5 {
        r.command(Command::Walk(unread.clone()));
    }
    assert_eq!(r.work.len(), 2);
    r.step(&sem, &stop);
    assert!(db.walked(&root).unwrap().is_none());
    drain(&mut r);
    assert_eq!(
        r.io.reads.borrow().as_slice(),
        &[root.clone(), unread.clone(), unread]
    );
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn an_added_folder_is_read_even_when_the_running_walk_cannot_get_there() {
    for unreadable in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let mut parent = root.join("d");
        if !unreadable {
            for _ in 0..crate::search_walker::MAX_DEPTH {
                parent.push("d");
            }
        }
        let fresh = parent.join("new");
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(fresh.join("a.jpg"), b"image").unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let mut r = review_runtime(&db, &root, Sink::default());
        if unreadable {
            r.io.fault = crate::file_list_scan::tests::Fault::Read(parent.clone());
        }
        r.command(Command::Start(vec![]));
        r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
        r.change(fresh.clone(), ChangeKind::Upsert, true, true);
        assert_eq!(r.work.len(), 2);
        drain(&mut r);
        assert_eq!(db.directory_images(&fresh).unwrap().len(), 1);
        assert!(db.walked(&root).unwrap().is_none());
    }
}

#[test]
fn a_long_copy_does_not_reread_folders_in_proportion_to_its_length() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let copy = root.join("copy");
    std::fs::create_dir_all(&copy).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    let sem = GlobalIoSemaphore::new(1);
    let stop = AtomicBool::new(false);
    r.step(&sem, &stop);
    for i in 0..30 {
        let folder = copy.join(format!("{i:02}"));
        std::fs::create_dir_all(folder.join("in")).unwrap();
        std::fs::write(folder.join("in/a.jpg"), b"image").unwrap();
        if i == 0 {
            r.change(copy.clone(), ChangeKind::Upsert, true, true);
        }
        r.change(folder.clone(), ChangeKind::Upsert, true, true);
        r.change(folder.join("in"), ChangeKind::Upsert, true, true);
        r.step(&sem, &stop);
    }
    while !r.work.is_empty() {
        r.step(&sem, &stop);
    }
    let mut counts = std::collections::HashMap::new();
    for path in r.io.reads.borrow().iter() {
        *counts.entry(root_key(path)).or_insert(0) += 1;
    }
    assert_eq!(counts.len(), 62);
    // The full walk, the walk of the copied folder, and the folder's own.
    assert!(counts.values().all(|n| *n <= 3), "{counts:?}");
    for i in 0..30 {
        let folder = copy.join(format!("{i:02}/in"));
        assert_eq!(db.directory_images(&folder).unwrap().len(), 1);
    }
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn a_front_partial_does_not_restart_the_paused_full_and_idle_marks_skip_the_next_start() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let remaining = root.join("remaining");
    std::fs::create_dir_all(&remaining).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    let sem = GlobalIoSemaphore::new(1);
    let stop = AtomicBool::new(false);
    r.step(&sem, &stop);
    let fresh = root.join("fresh");
    std::fs::create_dir(&fresh).unwrap();
    r.command(Command::Walk(fresh.clone()));
    r.step(&sem, &stop);
    assert_eq!(
        r.io.reads.borrow().as_slice(),
        &[root.clone(), fresh.clone()]
    );
    drain(&mut r);
    assert_eq!(
        r.io.reads.borrow().as_slice(),
        &[root.clone(), fresh, remaining]
    );
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    r.command(Command::Stop);
    let mut next = review_runtime(&db, &root, Sink::default());
    next.config.startup = Startup::SkipMatching;
    next.command(Command::Start(vec![]));
    assert!(next.work.is_empty());
    assert!(next.io.reads.borrow().is_empty());
}

#[test]
fn a_folder_gone_before_its_partial_is_read_keeps_the_mark() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    drain(&mut r);
    let gone = root.join("new folder");
    r.command(Command::Walk(gone));
    assert!(db.walked(&root).unwrap().is_none());
    let reads = r.io.reads.borrow().len();
    drain(&mut r);
    assert_eq!(r.io.reads.borrow().len(), reads);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn a_running_full_cannot_prove_completeness_after_a_failed_partial() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir_all(root.join("old")).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
    let fresh = root.join("fresh");
    std::fs::create_dir(&fresh).unwrap();
    r.io.fault = crate::file_list_scan::tests::Fault::Read(fresh.clone());
    r.command(Command::Walk(fresh));
    drain(&mut r);
    assert!(db.walked(&root).unwrap().is_none());
    r.io.fault = Default::default();
    r.command(Command::Full);
    drain(&mut r);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn a_full_that_cannot_be_queued_still_reports_its_end() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    db.mark_walked(&root, "stale").unwrap();
    db.write(|tx| tx.execute_batch("CREATE TRIGGER keep_mark BEFORE DELETE ON walked BEGIN SELECT RAISE(FAIL,'test'); END;")).unwrap();
    let sink = Sink::default();
    let mut r = review_runtime(&db, &root, sink.clone());
    r.command(Command::Start(vec![]));
    assert!(r.work.is_empty());
    assert!(sink.0.lock().unwrap().iter().any(|e| matches!(
        e,
        PlaceEvent::RangeFinished { origins, .. }
            if origins.iter().all(|o| o.outcome == Some(WalkOutcome::Incomplete))
    )));
}

#[test]
fn an_added_folder_behind_a_visited_link_is_read_before_the_mark_is_published() {
    for link_read in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let real = root.join("p/real");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        // Both paths are direct children of this disposable fixture.
        let output = {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(root.join("alias"))
                .arg(root.join("p").join("real"))
                .creation_flags(0x08000000)
                .output()
                .unwrap()
        };
        assert!(output.status.success(), "{output:?}");
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let mut r = review_runtime(&db, &root, Sink::default());
        // The exclusion below the link keeps the running walk away from the
        // new folder, whether or not it has read the link yet.
        r.config.common_excluded = vec![root.join("alias").join("sub")];
        r.command(Command::Start(vec![]));
        let sem = GlobalIoSemaphore::new(1);
        let stop = AtomicBool::new(false);
        r.step(&sem, &stop);
        if link_read {
            r.step(&sem, &stop);
            assert!(r.io.reads.borrow().contains(&root.join("alias")));
        }
        let fresh = real.join("sub").join("new");
        std::fs::create_dir(&fresh).unwrap();
        std::fs::write(fresh.join("a.jpg"), b"image").unwrap();
        r.change(fresh.clone(), ChangeKind::Upsert, true, true);
        assert_eq!(r.work.len(), 2);
        while !r.work.is_empty() {
            assert!(db.walked(&root).unwrap().is_none());
            r.step(&sem, &stop);
        }
        assert_eq!(db.directory_images(&fresh).unwrap().len(), 1);
        assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
        std::fs::remove_dir(root.join("alias")).unwrap();
    }
}

#[test]
fn a_nested_copy_during_a_walk_adds_one_walk_of_the_copied_folder() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let parent = root.join("parent");
    std::fs::create_dir_all(&parent).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
    let fresh = parent.join("a/b");
    std::fs::create_dir_all(&fresh).unwrap();
    std::fs::write(fresh.join("a.jpg"), b"image").unwrap();
    r.change(parent.join("a"), ChangeKind::Upsert, true, true);
    r.change(fresh.clone(), ChangeKind::Upsert, true, true);
    assert_eq!(r.work.len(), 2);
    drain(&mut r);
    // The running walk reads four folders and the added one repeats two.
    assert_eq!(r.io.reads.borrow().len(), 6);
    assert_eq!(db.directory_images(&fresh).unwrap().len(), 1);
}

#[test]
fn a_queued_folder_renamed_only_in_case_is_listed_with_the_new_spelling() {
    for started in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("root");
        let old = root.join("before");
        std::fs::create_dir_all(old.join("nested")).unwrap();
        std::fs::write(old.join("nested/a.jpg"), b"image").unwrap();
        let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let mut r = review_runtime(&db, &root, Sink::default());
        r.command(Command::Start(vec![]));
        for _ in 0..1 + usize::from(started) {
            r.step(&GlobalIoSemaphore::new(1), &AtomicBool::new(false));
        }
        let new = root.join("BEFORE");
        std::fs::rename(&old, &new).unwrap();
        r.change(new, ChangeKind::Upsert, true, true);
        // A late notice about an intermediate spelling must not bring it back.
        r.change(root.join("Before"), ChangeKind::Remove, true, true);
        drain(&mut r);
        let rows = db
            .read_range(&OwnedRange {
                root: root_key(&root),
                exclusions: vec![],
            })
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0]
                .real_path
                .as_ref()
                .unwrap()
                .contains("/BEFORE/nested/")
        );
    }
}

#[test]
fn a_steady_stream_of_added_folders_does_not_hold_a_full_walk() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    for i in 0..3 {
        std::fs::create_dir_all(root.join(format!("old{i}"))).unwrap();
    }
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let mut r = review_runtime(&db, &root, Sink::default());
    r.command(Command::Start(vec![]));
    let sem = GlobalIoSemaphore::new(1);
    let stop = AtomicBool::new(false);
    r.step(&sem, &stop);
    for i in 0..8 {
        let fresh = root.join(format!("new{i}"));
        std::fs::create_dir(&fresh).unwrap();
        r.change(fresh, ChangeKind::Upsert, true, true);
        r.step(&sem, &stop);
    }
    for i in 0..3 {
        assert!(
            r.io.reads
                .borrow()
                .iter()
                .any(|p| *p == root.join(format!("old{i}")))
        );
    }
    drain(&mut r);
    assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
}

#[test]
fn a_folder_outside_every_list_place_is_still_a_folder_change() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("photos/items");
    let group = t.path().join("photos/group");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&group).unwrap();
    let db = FileListDb::open_at(&t.path().join("list.db")).unwrap();
    let sink = Sink::default();
    let mut r = review_runtime(&db, &root, sink.clone());
    r.config.watch.path = t.path().join("photos");
    r.config.watch.root = root_key(&r.config.watch.path);
    r.command(Command::Start(vec![]));
    drain(&mut r);
    sink.0.lock().unwrap().clear();
    r.change(group.clone(), ChangeKind::Upsert, false, true);
    std::fs::remove_dir(&group).unwrap();
    r.change(group.clone(), ChangeKind::Remove, false, true);
    let events = sink.0.lock().unwrap();
    assert!(matches!(&events[0], PlaceEvent::Change { path, .. } if *path == group));
    assert!(matches!(&events[1], PlaceEvent::FolderChange { path, .. } if *path == group));
    assert_eq!(events.len(), 2);
}
