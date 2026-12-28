// Included in metadata_reconfiguration::tests. Public Runtime operations and
// pre-existing checkpoints are used except for the explicitly identified hooks below.
fn settings_closed(stores: Stores, mut runtime: Runtime) {
    runtime.shutdown();
    let writer = Arc::downgrade(&stores.writer);
    let fts = Arc::downgrade(&stores.fts);
    drop(runtime);
    drop(stores);
    extra_wait_for_store_release(writer, fts);
}

#[test]
fn settings_internal_watch_only_place_waits_for_outer_write_before_becoming_listed() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(601, t.path().join("photos"), true);
    let mut inner = favorite(602, outer.path.join("._work/inner"), false);
    inner.auto_index_similar = true;
    let image = inner.path.join("inside.png");
    reconfiguration_png(&image);
    reconfiguration_png(&outer.path.join("outside.png"));
    let (entered, at_write) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    // New hook, absent in 5caf0ca86: read_dir alone cannot stop after the
    // complete child list was observed but before reconciliation writes it.
    crate::file_list_test_probe::set_before_reconcile_hook(
        &outer.path,
        Arc::new(move |_: &std::path::Path| {
            if once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        }),
    );
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[outer.clone(), inner.clone()], vec![]),
    )
    .unwrap();
    at_write.recv_timeout(Duration::from_secs(60)).unwrap();
    let (joining, at_join) = crossbeam_channel::bounded(1);
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joining" {
                let _ = joining.try_send(());
            }
        }));
    inner.auto_index_metadata = true;
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    at_join.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(!reconfiguration_list_has(t.path(), &image));
    release.send(()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    assert!(reconfiguration_list_has(t.path(), &image));
    assert!(list_mark(t.path(), &inner.path).is_some());
    crate::file_list_test_probe::clear_before_reconcile_hook(&outer.path);
    settings_closed(data, runtime);
}

#[test]
fn settings_two_places_rollback_while_stopping_rebuilds_missing_ranges_after_restart() {
    let t = tempfile::tempdir().unwrap();
    let mut first = favorite(611, t.path().join("first"), false);
    first.auto_index_similar = true;
    let mut second = favorite(612, t.path().join("second"), false);
    second.auto_index_similar = true;
    let inside_first = favorite(613, first.path.join("inner"), true);
    let inside_second = favorite(614, second.path.join("inner"), true);
    for root in [&inside_first.path, &inside_second.path] {
        reconfiguration_png(&root.join("image.png"));
    }
    let original = Configuration::new(
        &[
            first.clone(),
            second.clone(),
            inside_first.clone(),
            inside_second.clone(),
        ],
        vec![],
    );
    let (read, at_read) = crossbeam_channel::bounded(1);
    let (release_read, resume_read) = crossbeam_channel::bounded(0);
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    crate::file_list_test_probe::set_before_reconcile_hook(
        &inside_second.path,
        Arc::new(move |_: &std::path::Path| {
            if once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                read.send(()).unwrap();
                resume_read.recv().unwrap();
            }
        }),
    );
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), original.clone()).unwrap();
    at_read.recv_timeout(Duration::from_secs(60)).unwrap();
    settled(&runtime);
    reconfiguration_wait("first original place did not complete", || {
        list_mark(t.path(), &inside_first.path).is_some()
    });
    let old_second = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test()[&root_key(&second.path)]
        .clone();
    let (entered, at_join) = crossbeam_channel::bounded(1);
    // Both barriers identify the same transition in the implementation being
    // tested. The historical swap could publish the first intermediate place
    // while the second still ran; stop-all must not start either replacement.
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joining" && old_second.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = entered.try_send(false);
            }
            if phase == "awaiting_reconfigure" {
                let _ = entered.try_send(true);
            }
        }));
    first.auto_index_metadata = true;
    second.auto_index_metadata = true;
    runtime.submit(Configuration::new(
        &[
            first.clone(),
            second.clone(),
            inside_first.clone(),
            inside_second.clone(),
        ],
        vec![],
    ));
    let legacy_partial = at_join.recv_timeout(Duration::from_secs(60)).unwrap();
    if legacy_partial {
        reconfiguration_wait(
            "legacy first place never installed its intermediate mark",
            || list_mark(t.path(), &first.path).is_some(),
        );
    }
    runtime.submit(original.clone());
    runtime.signal_shutdown();
    release_read.send(()).unwrap();
    settings_closed(data, runtime);
    crate::file_list_test_probe::clear_before_reconcile_hook(&inside_second.path);
    assert!(
        list_mark(t.path(), &first.path).is_none(),
        "an unregistered intermediate place must not keep its mark"
    );
    let mut saved = original;
    saved.skip_offline_change_scan = true;
    let data = stores(t.path());
    let restarted = Runtime::start(data.clone(), saved).unwrap();
    reconfiguration_complete(
        &restarted,
        t.path(),
        &[&inside_first.path, &inside_second.path],
    );
    settings_closed(data, restarted);
    let added = first.path.join("outside.png");
    reconfiguration_png(&added);
    let mut enabled = Configuration::new(
        &[
            first.clone(),
            second.clone(),
            inside_first.clone(),
            inside_second.clone(),
        ],
        vec![],
    );
    enabled.skip_offline_change_scan = true;
    let data = stores(t.path());
    let restarted = Runtime::start(data.clone(), enabled).unwrap();
    reconfiguration_complete(&restarted, t.path(), &[&first.path, &second.path]);
    assert!(reconfiguration_list_has(t.path(), &added));
    assert!(has_doc(&data, &root_key(&added)));
    settings_closed(data, restarted);
}

fn settings_overwritten_initial_walks_taken_over_scope(restart: bool) {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(621, t.path().join("photos"), true);
    let inner = favorite(622, outer.path.join("link/inner"), true);
    let _boundary = ReconfigurationLinkBoundary::new(outer.path.join("link"));
    let image = inner.path.join("image.png");
    reconfiguration_png(&image);
    let mut original = Configuration::new(&[outer.clone(), inner.clone()], vec![]);
    original.skip_offline_change_scan = true;
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), original.clone()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    settings_closed(data, runtime);
    let (entered, at_start) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let hook: Arc<dyn Fn(&Configuration, &'static str) + Send + Sync> =
        Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "before_snapshot" {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        });
    let mut saved = Configuration::new(&[outer.clone()], vec![]);
    saved.skip_offline_change_scan = true;
    let data = stores(t.path());
    let runtime = Runtime::start_inner(data.clone(), original, Some(hook)).unwrap();
    at_start.recv_timeout(Duration::from_secs(60)).unwrap();
    runtime.submit(saved.clone());
    if restart {
        runtime.signal_shutdown();
    }
    let reads = ReconfigurationReads::new(&outer.path);
    release.send(()).unwrap();
    if restart {
        settings_closed(data, runtime);
        let data = stores(t.path());
        let restarted = Runtime::start(data.clone(), saved).unwrap();
        reconfiguration_complete(&restarted, t.path(), &[&outer.path]);
        assert!(reads.take().contains(&root_key(&inner.path)));
        assert!(reconfiguration_list_has(t.path(), &image));
        settings_closed(data, restarted);
    } else {
        reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
        assert!(reads.take().contains(&root_key(&inner.path)));
        assert!(reconfiguration_list_has(t.path(), &image));
        settings_closed(data, runtime);
    }
}
#[test]
fn settings_overwrites_initial_before_receipt_and_still_walks_new_scope() {
    settings_overwritten_initial_walks_taken_over_scope(false);
}
#[test]
fn settings_overwrites_initial_then_exits_and_restart_walks_new_scope() {
    settings_overwritten_initial_walks_taken_over_scope(true);
}

#[cfg(windows)]
#[test]
fn settings_and_explicit_check_of_lost_root_each_walk_once() {
    let t = tempfile::tempdir().unwrap();
    let mut favorite = favorite(631, t.path().join("photos"), true);
    reconfiguration_png(&favorite.path.join("image.png"));
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[favorite.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&favorite.path]);
    for configure in [true, false] {
        std::fs::remove_dir_all(&favorite.path).unwrap();
        reconfiguration_wait("notify did not complete the old root", || {
            crate::search_watcher::watch_lost_for_test(&favorite.path)
        });
        reconfiguration_png(&favorite.path.join("image.png"));
        let paths = Arc::new(Mutex::new(Vec::new()));
        let observed = paths.clone();
        let (read, started_reading) = crossbeam_channel::bounded(1);
        crate::search_walker::set_read_dir_hook(
            &favorite.path,
            Arc::new(move |path: &std::path::Path| {
                observed.lock().unwrap().push(root_key(path));
                let _ = read.try_send(());
            }),
        );
        let reads = ReconfigurationReads {
            root: favorite.path.clone(),
            paths,
        };
        if configure {
            favorite.auto_index_similar = true;
            runtime.submit(Configuration::new(&[favorite.clone()], vec![]));
        } else {
            runtime.request_favorite_check(favorite.id);
        }
        started_reading
            .recv_timeout(Duration::from_secs(60))
            .unwrap();
        reconfiguration_complete(&runtime, t.path(), &[&favorite.path]);
        assert_eq!(reads.take(), vec![root_key(&favorite.path)]);
    }
    settings_closed(data, runtime);
}

#[test]
fn settings_stop_discards_recheck_backlog_before_processing_a_second_one() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(641, t.path().join("photos"), true);
    let inner = favorite(642, outer.path.join("inner"), true);
    let image = outer.path.join("image.png");
    reconfiguration_png(&image);
    std::fs::create_dir_all(&inner.path).unwrap();
    let data = stores(t.path());
    let runtime =
        Runtime::start(data.clone(), Configuration::new(&[outer.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    let processed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = processed.clone();
    let (changing, at_change) = crossbeam_channel::bounded(1);
    let (finish_change, change_finished) = crossbeam_channel::bounded(0);
    // New hook, absent in 5caf0ca86: the existing read_dir hook does not see
    // per-file Recheck observation, so it cannot count this backlog.
    crate::file_list_test_probe::set_before_change_hook(
        &image,
        Arc::new(move |_: &std::path::Path| {
            if count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                changing.send(()).unwrap();
                change_finished.recv().unwrap();
            }
        }),
    );
    let router = runtime.shared.state.lock().unwrap().place_router.clone();
    router.request(crate::file_list_supervisor::Command::Recheck(image.clone()));
    at_change.recv_timeout(Duration::from_secs(60)).unwrap();
    for _ in 0..512 {
        router.request(crate::file_list_supervisor::Command::Recheck(image.clone()));
    }
    let (entered, at_join) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let hold_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joining" && hold_once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                let _ = entered.try_send(());
                resume.recv().unwrap();
            }
        }));
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    at_join.recv_timeout(Duration::from_secs(60)).unwrap();
    finish_change.send(()).unwrap();
    release.send(()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    assert!(processed.load(std::sync::atomic::Ordering::SeqCst) <= 1);
    crate::file_list_test_probe::clear_before_change_hook(&image);
    assert!(reconfiguration_list_has(t.path(), &image));
    settings_closed(data, runtime);
}
