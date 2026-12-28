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

/// Signals once the settings worker waits for a place that is still writing.
fn settings_changed_while_writing(
    runtime: &Runtime,
    place: &std::path::Path,
) -> crossbeam_channel::Receiver<()> {
    let stop = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test()[&root_key(place)]
        .clone();
    let (entered, waiting) = crossbeam_channel::bounded(1);
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joining" && stop.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = entered.try_send(());
            }
        }));
    waiting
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
    let at_join = settings_changed_while_writing(&runtime, &outer.path);
    inner.auto_index_metadata = true;
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    at_join.recv_timeout(Duration::from_secs(60)).unwrap();
    // The outer write that is still held does not know the inner place and
    // removes everything below it, so the inner place must not exist yet.
    assert!(!reconfiguration_list_has(t.path(), &image));
    assert!(list_mark(t.path(), &inner.path).is_none());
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
    let at_join = settings_changed_while_writing(&runtime, &second.path);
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
    at_join.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(list_mark(t.path(), &first.path).is_none());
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

/// The watch reports ready only after the walk that repairs it. Waiting for that
/// covers a second walk by a delayed restart without depending on time.
#[cfg(windows)]
fn settings_lost_root_is_walked_once(change_settings: bool) {
    let t = tempfile::tempdir().unwrap();
    let mut favorite = favorite(631, t.path().join("photos"), true);
    favorite.auto_index_similar = true;
    // The same folder registered again changes who uses the place, not its list.
    let mut twin = favorite.clone();
    twin.id = Uuid::from_u128(632);
    twin.auto_index_metadata = false;
    let image = favorite.path.join("image.png");
    reconfiguration_png(&image);
    let similar = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    let notifier = similar.notifier();
    notifier.hold_worker_for_test();
    let mut data = stores(t.path());
    data.similar = Some(notifier.clone());
    let config = |favorites: &[FavoriteEntry]| {
        let mut config = Configuration::new(favorites, vec![]);
        config.similar_passwords = Some(crate::pdf_passwords::PdfPasswordStore::empty_for_test());
        config
    };
    let runtime = Runtime::start(data.clone(), config(&[favorite.clone()])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&favorite.path]);
    assert!(notifier.watch_is_ready_for_test(favorite.id));
    std::fs::remove_dir_all(&favorite.path).unwrap();
    reconfiguration_wait("notify did not complete the old root", || {
        crate::search_watcher::watch_lost_for_test(&favorite.path)
    });
    reconfiguration_png(&image);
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
    if change_settings {
        runtime.submit(config(&[favorite.clone(), twin]));
    } else {
        runtime.request_favorite_check(favorite.id);
    }
    started_reading
        .recv_timeout(Duration::from_secs(60))
        .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&favorite.path]);
    reconfiguration_wait("the new watch did not become ready", || {
        notifier.watch_is_ready_for_test(favorite.id)
    });
    assert_eq!(reads.take(), vec![root_key(&favorite.path)]);
    settings_closed(data, runtime);
}
#[cfg(windows)]
#[test]
fn settings_change_after_lost_root_walks_once() {
    settings_lost_root_is_walked_once(true);
}
#[cfg(windows)]
#[test]
fn settings_explicit_check_after_lost_root_walks_once() {
    settings_lost_root_is_walked_once(false);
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
