// Included inside metadata_reconfiguration::tests.
struct ReconfigurationLinkBoundary(PathBuf);
impl ReconfigurationLinkBoundary {
    fn new(path: PathBuf) -> Self {
        crate::file_list_runtime::set_link_boundary_for_test(&path, true);
        Self(path)
    }
}
impl Drop for ReconfigurationLinkBoundary {
    fn drop(&mut self) {
        crate::file_list_runtime::set_link_boundary_for_test(&self.0, false);
    }
}

fn shutdown_before_configuration_reflection(mode: u8) {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(381, t.path().join("photos"), true);
    let inner = favorite(
        382,
        outer
            .path
            .join(if mode == 3 { "inner" } else { "link/inner" }),
        true,
    );
    let neighbor = favorite(383, t.path().join("neighbor"), true);
    let _boundary = ReconfigurationLinkBoundary::new(outer.path.join("link"));
    reconfiguration_png(&inner.path.join("old.png"));
    reconfiguration_png(&neighbor.path.join("neighbor.png"));
    let first_stores = stores(t.path());
    let mut runtime = Runtime::start(
        first_stores.clone(),
        Configuration::new(
            &if mode == 3 {
                vec![outer.clone(), neighbor.clone()]
            } else {
                vec![outer.clone(), inner.clone(), neighbor.clone()]
            },
            vec![],
        ),
    )
    .unwrap();
    reconfiguration_complete(
        &runtime,
        t.path(),
        &if mode == 3 {
            vec![outer.path.as_path(), neighbor.path.as_path()]
        } else {
            vec![
                outer.path.as_path(),
                inner.path.as_path(),
                neighbor.path.as_path(),
            ]
        },
    );
    let neighbor_mark = list_mark(t.path(), &neighbor.path).unwrap();
    let (entered, reached) = mpsc::channel();
    let (release, resumed) = crossbeam_channel::bounded(0);
    let phase_to_block = match mode {
        1 => "applied",
        2 => "joining",
        _ => "joined",
    };
    let hold_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == phase_to_block && hold_once.swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                entered.send(()).unwrap();
                resumed.recv().unwrap();
            }
        }));
    let mut next = Configuration::new(
        &if mode == 3 {
            vec![outer.clone(), inner.clone(), neighbor.clone()]
        } else {
            vec![outer.clone(), neighbor.clone()]
        },
        vec![],
    );
    next.skip_offline_change_scan = true;
    if mode == 1 {
        // This harmless round holds the worker just before it receives the next
        // saved configuration. Its place plan and all completion marks stay intact.
        let mut renamed = outer.clone();
        renamed.name = "renamed".into();
        runtime.submit(Configuration::new(
            &[renamed, inner.clone(), neighbor.clone()],
            vec![],
        ));
        reached.recv_timeout(Duration::from_secs(60)).unwrap();
        runtime.submit(next.clone());
        assert!(runtime.shared.state.lock().unwrap().pending.is_some());
    } else {
        runtime.submit(next.clone());
        reached.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(runtime.shared.state.lock().unwrap().pending.is_none());
    }
    runtime.signal_shutdown();
    release.send(()).unwrap();
    runtime.shutdown();
    crate::search_walker::clear_read_dir_hook(&outer.path);
    assert!(list_mark(t.path(), &outer.path).is_none());
    assert_eq!(
        list_mark(t.path(), &neighbor.path),
        Some(neighbor_mark.clone())
    );
    let writer = Arc::downgrade(&first_stores.writer);
    let fts = Arc::downgrade(&first_stores.fts);
    drop(runtime);
    drop(first_stores);
    reconfiguration_wait(
        "previous writer and FTS must be released before reopening",
        || writer.strong_count() == 0 && fts.strong_count() == 0,
    );
    let added = inner.path.join("added-after-stop.png");
    reconfiguration_png(&added);
    let reads = ReconfigurationReads::new(t.path());
    let next_stores = stores(t.path());
    let mut restarted = Runtime::start(next_stores.clone(), next).unwrap();
    reconfiguration_complete(&restarted, t.path(), &[&outer.path, &neighbor.path]);
    let observed = reads.take();
    assert_eq!(
        observed
            .iter()
            .filter(|p| **p == root_key(&outer.path))
            .count(),
        1
    );
    assert!(!observed.contains(&root_key(&neighbor.path)));
    assert_eq!(list_mark(t.path(), &neighbor.path), Some(neighbor_mark));
    assert!(reconfiguration_list_has(t.path(), &added));
    assert!(next_stores.meta.get(&root_key(&added)).unwrap().is_some());
    assert!(has_doc(&next_stores, &root_key(&added)));
    restarted.shutdown();
}

#[test]
fn shutdown_after_join_before_reconfigure_invalidates_only_taken_over_place() {
    shutdown_before_configuration_reflection(0);
}

#[test]
fn shutdown_with_pending_reconfiguration_invalidates_only_taken_over_place() {
    shutdown_before_configuration_reflection(1);
}

#[test]
fn shutdown_while_joining_changed_group_invalidates_taken_over_place() {
    shutdown_before_configuration_reflection(2);
}
#[test]
fn shutdown_before_adding_normal_inner_invalidates_its_outer_place_mark() {
    shutdown_before_configuration_reflection(3);
}

#[test]
fn changed_watch_root_forces_one_inventory_walk_even_when_startup_scan_is_skipped() {
    let t = tempfile::tempdir().unwrap();
    let inner = favorite(391, t.path().join("photos/inner"), true);
    reconfiguration_png(&inner.path.join("photo.png"));
    let mut outer = favorite(392, t.path().join("photos"), false);
    outer.auto_index_similar = true;
    let stores = stores(t.path());
    let reads = ReconfigurationReads::new(t.path());
    let mut runtime =
        Runtime::start(stores.clone(), Configuration::new(&[inner.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&inner.path]);
    let before = list_mark(t.path(), &inner.path).unwrap();
    reads.take();
    let mut next = Configuration::new(&[outer, inner.clone()], vec![]);
    next.skip_offline_change_scan = true;
    runtime.submit(next);
    reconfiguration_complete(&runtime, t.path(), &[&inner.path]);
    assert_eq!(reads.take(), vec![root_key(&inner.path)]);
    assert_eq!(list_mark(t.path(), &inner.path), Some(before));
    let stats = runtime.shared.state.lock().unwrap().controls[&inner.id].snapshot_stats();
    assert!(stats.initial_scan_done && !stats.initial_scan_skipped && !stats.in_full_scan);
    assert!(has_doc(&stores, &root_key(&inner.path.join("photo.png"))));
    runtime.shutdown();
}

#[test]
fn internal_inner_worker_starts_only_after_outer_group_has_joined() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(401, t.path().join("photos"), true);
    let inner = favorite(402, outer.path.join("._work/inner"), true);
    reconfiguration_png(&inner.path.join("image.png"));
    let (entered, reading) = mpsc::channel();
    let (release, resumed) = crossbeam_channel::bounded(0);
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let count = Arc::new(Mutex::new(Vec::new()));
    let observed = count.clone();
    let root = root_key(&outer.path);
    crate::search_walker::set_read_dir_hook(
        &outer.path,
        Arc::new(move |path| {
            observed.lock().unwrap().push(root_key(path));
            if root_key(path) == root && once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resumed.recv().unwrap();
            }
        }),
    );
    let reads = ReconfigurationReads {
        root: outer.path.clone(),
        paths: count,
    };
    let stores = stores(t.path());
    let mut runtime =
        Runtime::start(stores.clone(), Configuration::new(&[outer.clone()], vec![])).unwrap();
    reading.recv_timeout(Duration::from_secs(60)).unwrap();
    let (sent, waiting) = mpsc::channel();
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joining" {
                sent.send(()).unwrap();
            }
        }));
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    waiting.recv_timeout(Duration::from_secs(60)).unwrap();
    let workers = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    assert!(!workers.contains_key(&root_key(&inner.path)));
    release.send(()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    let observed = reads.take();
    assert_eq!(
        observed
            .iter()
            .filter(|p| **p == root_key(&inner.path))
            .count(),
        1
    );
    // The cancelled scan is not transferred; the new worker completes one walk.
    assert_eq!(
        observed
            .iter()
            .filter(|p| **p == root_key(&outer.path))
            .count(),
        2
    );
    assert!(reconfiguration_list_has(
        t.path(),
        &inner.path.join("image.png")
    ));
    runtime.shutdown();
}

#[test]
fn consecutive_inventory_then_watch_disable_remove_rows_and_marks() {
    let t = tempfile::tempdir().unwrap();
    let mut outer = favorite(411, t.path().join("photos"), false);
    outer.auto_index_similar = true;
    let mut inner = favorite(412, outer.path.join("inner"), true);
    let image = inner.path.join("image.png");
    reconfiguration_png(&image);
    let stores = stores(t.path());
    let mut runtime = Runtime::start(
        stores.clone(),
        Configuration::new(&[outer.clone(), inner.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&inner.path]);
    let (release, resumed) = crossbeam_channel::bounded(0);
    let (sent, waiting) = mpsc::channel();
    let hold_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joining" && hold_once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                sent.send(()).unwrap();
                resumed.recv().unwrap();
            }
        }));
    inner.auto_index_metadata = false;
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    waiting.recv_timeout(Duration::from_secs(60)).unwrap();
    outer.auto_index_similar = false;
    runtime.submit(Configuration::new(&[outer, inner.clone()], vec![]));
    release.send(()).unwrap();
    settled(&runtime);
    crate::search_walker::clear_read_dir_hook(&inner.path);
    assert!(!reconfiguration_list_has(t.path(), &image));
    assert!(list_mark(t.path(), &inner.path).is_none());
    runtime.shutdown();
}

#[test]
fn unrelated_setting_change_keeps_previous_link_boundary_and_owners() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(421, t.path().join("photos"), true);
    let inner = favorite(422, outer.path.join("link/inner"), true);
    let mut neighbor = favorite(423, t.path().join("neighbor"), true);
    let boundary = ReconfigurationLinkBoundary::new(outer.path.join("link"));
    reconfiguration_png(&inner.path.join("before.png"));
    reconfiguration_png(&neighbor.path.join("neighbor.png"));
    let stores = stores(t.path());
    let mut runtime = Runtime::start(
        stores.clone(),
        Configuration::new(&[outer.clone(), inner.clone(), neighbor.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(
        &runtime,
        t.path(),
        &[&outer.path, &inner.path, &neighbor.path],
    );
    let controls = runtime.shared.state.lock().unwrap().controls.clone();
    let workers = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    let reads = ReconfigurationReads::new(t.path());
    crate::file_list_runtime::set_link_boundary_for_test(&boundary.0, false);
    neighbor.name = "name only".into();
    runtime.submit(Configuration::new(
        &[outer.clone(), inner.clone(), neighbor.clone()],
        vec![],
    ));
    reconfiguration_complete(
        &runtime,
        t.path(),
        &[&outer.path, &inner.path, &neighbor.path],
    );
    assert!(reads.take().is_empty());
    for favorite in [&outer, &inner, &neighbor] {
        assert!(Arc::ptr_eq(
            &workers[&root_key(&favorite.path)],
            &runtime
                .shared
                .state
                .lock()
                .unwrap()
                .place_router
                .workers_for_test()[&root_key(&favorite.path)]
        ));
    }
    neighbor.auto_index_metadata = false;
    runtime.submit(Configuration::new(
        &[outer.clone(), inner.clone(), neighbor],
        vec![],
    ));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    for favorite in [&outer, &inner] {
        assert!(
            controls[&favorite.id]
                .same_instance(&runtime.shared.state.lock().unwrap().controls[&favorite.id])
        );
    }
    let added = inner.path.join("after.png");
    reconfiguration_png(&added);
    // An unrelated setting must not re-probe this link boundary (§6).
    reconfiguration_wait("unchanged owner did not receive a watched addition", || {
        has_doc(&stores, &root_key(&added))
    });
    assert_eq!(
        stores
            .meta
            .get(&root_key(&added))
            .unwrap()
            .unwrap()
            .favorite_id,
        inner.id
    );
    runtime.shutdown();
}
