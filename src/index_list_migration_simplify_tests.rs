// Included inside manager::tests: real Owner, feed, and disposable stores.
#[test]
fn a_slow_watch_does_not_hold_another_place_before_or_after_migration() {
    for migrated in [false, true] {
        let t = TempDir::new().unwrap();
        let a = mk_fav("a", &t.path().join("a"), true);
        let b = mk_fav("b", &t.path().join("b"), true);
        released_list_fixture(t.path(), &[a.clone(), b.clone()], None, false);
        if migrated {
            crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db"))
                .unwrap()
                .set_state(crate::file_list_migration::MIGRATED, "1")
                .unwrap();
        }
        let (entered, ready) = crossbeam_channel::bounded(1);
        let (release, wait) = crossbeam_channel::bounded(1);
        crate::file_list_supervisor::set_watch_start_hook(
            &b.path,
            Arc::new(move || {
                entered.send(()).unwrap();
                wait.recv().unwrap();
            }),
        );
        let mut manager = IndexerManager::new_at_with_options(
            t.path(),
            &[a.clone(), b.clone()],
            Default::default(),
            Arc::new(ActivityGate::new(0)),
            vec![],
            true,
        )
        .unwrap();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        wait_until("A completes while B registration is blocked", || {
            manager.all_stats().iter().any(|s| {
                s.favorite_id == a.id && s.stats.initial_scan_done && !s.stats.in_full_scan
            })
        });
        assert!(
            manager
                .all_stats()
                .iter()
                .any(|s| s.favorite_id == b.id && !s.stats.initial_scan_done)
        );
        let added = a.path.join("added.png");
        image::RgbImage::new(2, 2).save(&added).unwrap();
        let key = crate::search_index_db::normalize_path(&added);
        wait_until("A watches while B registration is blocked", || {
            manager.meta_db.get(&key).unwrap().is_some()
        });
        release.send(()).unwrap();
        list_ready(&manager);
        manager.runtime.shutdown();
    }
}

#[test]
fn stopping_at_any_migration_stage_restarts_with_a_walk_instead_of_recopying() {
    for phase in ["before_copy", "copying", "copied"] {
        let t = TempDir::new().unwrap();
        let favorite = mk_fav("photos", &t.path().join("photos"), true);
        released_list_fixture(t.path(), &[favorite.clone()], None, false);
        let (entered, at_stage) = crossbeam_channel::bounded(1);
        let (release, wait) = crossbeam_channel::bounded(1);
        crate::file_list_migration::set_stage_hook(
            &t.path().join("fts_meta.db"),
            Arc::new(move |stage| {
                if stage == phase {
                    entered.send(()).unwrap();
                    wait.recv().unwrap();
                }
            }),
        );
        let (registered, ready) = crossbeam_channel::bounded(1);
        crate::file_list_supervisor::set_watch_ready_hook(
            &favorite.path,
            Arc::new(move || {
                registered.send(()).unwrap();
            }),
        );
        let mut manager = IndexerManager::new_at_with_options(
            t.path(),
            &[favorite.clone()],
            Default::default(),
            Arc::new(ActivityGate::new(0)),
            vec![],
            true,
        )
        .unwrap();
        at_stage.recv_timeout(Duration::from_secs(10)).unwrap();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        let added = favorite.path.join("added.png");
        image::RgbImage::new(2, 2).save(&added).unwrap();
        let key = crate::search_index_db::normalize_path(&added);
        let shared = manager.runtime.shared.clone();
        let writer = Arc::downgrade(&manager.writer);
        let fts = Arc::downgrade(&manager.fts);
        let stopping = std::thread::spawn(move || {
            manager.runtime.shutdown();
            drop(manager);
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut state = shared.state.lock().unwrap();
        while state.shutdown.is_none() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero());
            state = shared.changed.wait_timeout(state, remaining).unwrap().0;
        }
        drop(state);
        release.send(()).unwrap();
        stopping.join().unwrap();
        drop(shared);
        wait_until("old stores released", || {
            writer.strong_count() == 0 && fts.strong_count() == 0
        });
        let list =
            crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
        assert!(list.walked(&favorite.path).unwrap().is_none());
        assert_eq!(
            list.state(crate::file_list_migration::MIGRATED)
                .unwrap()
                .as_deref(),
            Some("1")
        );
        drop(list);
        let mut restarted = IndexerManager::new_at_with_options(
            t.path(),
            &[favorite.clone()],
            Default::default(),
            Arc::new(ActivityGate::new(0)),
            vec![],
            true,
        )
        .unwrap();
        list_ready(&restarted);
        assert!(!restarted.all_stats()[0].stats.initial_scan_skipped);
        assert!(restarted.meta_db.get(&key).unwrap().is_some());
        assert_eq!(restarted.fts.searcher().num_docs(), 2);
        restarted.runtime.shutdown();
    }
}
