// Included inside metadata_reconfiguration::tests: exercise the product owner/feed path.
struct ReconfigurationReads {
    root: PathBuf,
    paths: Arc<Mutex<Vec<String>>>,
}
impl ReconfigurationReads {
    fn new(root: &std::path::Path) -> Self {
        let paths = Arc::new(Mutex::new(Vec::new()));
        let observed = paths.clone();
        crate::search_walker::set_read_dir_hook(
            root,
            Arc::new(move |p| {
                observed.lock().unwrap().push(root_key(p));
            }),
        );
        Self {
            root: root.to_owned(),
            paths,
        }
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.paths.lock().unwrap())
    }
}
impl Drop for ReconfigurationReads {
    fn drop(&mut self) {
        crate::search_walker::clear_read_dir_hook(&self.root);
    }
}
fn reconfiguration_png(path: &std::path::Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::new(2, 2).save(path).unwrap();
}
fn reconfiguration_wait(label: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ready() {
        assert!(Instant::now() < deadline, "{label}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn reconfiguration_complete(runtime: &Runtime, data: &std::path::Path, roots: &[&std::path::Path]) {
    settled(runtime);
    initial_done(runtime);
    reconfiguration_wait("place work did not complete", || {
        roots.iter().all(|p| list_mark(data, p).is_some())
    });
}
fn reconfiguration_list_has(data: &std::path::Path, path: &std::path::Path) -> bool {
    crate::file_list_db::FileListDb::open_at(&data.join("file_list.db"))
        .unwrap()
        .contains_file(&root_key(path))
        .unwrap()
}

#[test]
fn reconfigure_nested_add_and_remove_walk_the_whole_overlapping_place_once() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(301, t.path().join("photos"), true);
    let inner = favorite(302, outer.path.join("inner"), true);
    let other = favorite(303, t.path().join("neighbor"), true);
    let inside = inner.path.join("inside.png");
    reconfiguration_png(&inside);
    reconfiguration_png(&outer.path.join("outside.png"));
    reconfiguration_png(&other.path.join("neighbor.png"));
    let reads = ReconfigurationReads::new(t.path());
    let stores = stores(t.path());
    let mut runtime = Runtime::start(
        stores.clone(),
        Configuration::new(&[outer.clone(), other.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &other.path]);
    let router = runtime.shared.state.lock().unwrap().place_router.clone();
    let original_workers = router.workers_for_test();
    reads.take();
    runtime.submit(Configuration::new(
        &[outer.clone(), inner.clone(), other.clone()],
        vec![],
    ));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &other.path]);
    assert_eq!(
        reads.take(),
        vec![root_key(&inner.path), root_key(&outer.path)]
    );
    assert_eq!(
        stores
            .meta
            .get(&root_key(&inside))
            .unwrap()
            .unwrap()
            .favorite_id,
        inner.id
    );
    runtime.submit(Configuration::new(&[outer.clone(), other.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &other.path]);
    assert_eq!(
        reads.take(),
        vec![root_key(&outer.path), root_key(&inner.path)]
    );
    assert_eq!(
        stores
            .meta
            .get(&root_key(&inside))
            .unwrap()
            .unwrap()
            .favorite_id,
        outer.id
    );
    assert!(reconfiguration_list_has(t.path(), &inside));
    let final_workers = router.workers_for_test();
    for path in [&outer.path, &other.path] {
        assert_eq!(
            Arc::ptr_eq(
                &original_workers[&root_key(path)],
                &final_workers[&root_key(path)]
            ),
            path == &other.path
        );
    }
    runtime.shutdown();
}

#[test]
fn reconfigure_same_root_metadata_owner_switch_walks_once() {
    let t = tempfile::tempdir().unwrap();
    let mut first = favorite(304, t.path().join("photos"), true);
    let mut second = favorite(305, first.path.clone(), false);
    let image = first.path.join("photo.png");
    reconfiguration_png(&image);
    let reads = ReconfigurationReads::new(t.path());
    let stores = stores(t.path());
    let mut runtime = Runtime::start(
        stores.clone(),
        Configuration::new(&[first.clone(), second.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&first.path]);
    reads.take();
    first.auto_index_metadata = false;
    second.auto_index_metadata = true;
    runtime.submit(Configuration::new(&[first.clone(), second.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&second.path]);
    assert_eq!(reads.take(), vec![root_key(&first.path)]);
    assert_eq!(
        stores
            .meta
            .get(&root_key(&image))
            .unwrap()
            .unwrap()
            .favorite_id,
        second.id
    );
    assert!(reconfiguration_list_has(t.path(), &image));
    runtime.shutdown();
}

#[test]
fn reconfigure_explicit_inner_below_internal_name_walks_both_overlapping_places_once() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(306, t.path().join("photos"), true);
    let inner = favorite(307, outer.path.join("._work").join("inner"), true);
    let image = inner.path.join("photo.png");
    reconfiguration_png(&image);
    let reads = ReconfigurationReads::new(t.path());
    let stores = stores(t.path());
    let mut runtime =
        Runtime::start(stores.clone(), Configuration::new(&[outer.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    assert!(stores.meta.get(&root_key(&image)).unwrap().is_none());
    reads.take();
    let router = runtime.shared.state.lock().unwrap().place_router.clone();
    let old_workers = router.workers_for_test();
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    let mut actual = reads.take();
    actual.sort();
    let mut expected = vec![root_key(&outer.path), root_key(&inner.path)];
    expected.sort();
    assert_eq!(actual, expected);
    let new_workers = router.workers_for_test();
    assert!(!Arc::ptr_eq(
        &old_workers[&root_key(&outer.path)],
        &new_workers[&root_key(&outer.path)]
    ));
    assert!(new_workers.contains_key(&root_key(&inner.path)));
    assert_eq!(
        stores
            .meta
            .get(&root_key(&image))
            .unwrap()
            .unwrap()
            .favorite_id,
        inner.id
    );
    for favorite in [&outer, &inner] {
        let stats = runtime.shared.state.lock().unwrap().controls[&favorite.id].snapshot_stats();
        assert!(stats.initial_scan_done && !stats.in_full_scan);
    }
    runtime.shutdown();
}

#[test]
fn reconfigure_inner_across_link_boundary_walks_both_places_once() {
    struct LinkBoundary(PathBuf);
    impl Drop for LinkBoundary {
        fn drop(&mut self) {
            crate::file_list_runtime::set_link_boundary_for_test(&self.0, false);
        }
    }
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(308, t.path().join("photos"), true);
    let link = outer.path.join("link");
    let inner = favorite(309, link.join("inner"), true);
    let image = inner.path.join("photo.png");
    reconfiguration_png(&image);
    crate::file_list_runtime::set_link_boundary_for_test(&link, true);
    let _boundary = LinkBoundary(link.clone());
    let reads = ReconfigurationReads::new(t.path());
    let stores = stores(t.path());
    let mut runtime =
        Runtime::start(stores.clone(), Configuration::new(&[outer.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    reads.take();
    let router = runtime.shared.state.lock().unwrap().place_router.clone();
    let original = router.workers_for_test()[&root_key(&outer.path)].clone();
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    let mut actual = reads.take();
    actual.sort();
    let mut expected = vec![
        root_key(&outer.path),
        root_key(&link),
        root_key(&inner.path),
    ];
    expected.sort();
    assert_eq!(actual, expected);
    assert_eq!(
        stores
            .meta
            .get(&root_key(&image))
            .unwrap()
            .unwrap()
            .favorite_id,
        inner.id
    );
    runtime.submit(Configuration::new(&[outer.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    assert_eq!(
        reads.take(),
        vec![
            root_key(&outer.path),
            root_key(&link),
            root_key(&inner.path)
        ]
    );
    assert!(!Arc::ptr_eq(
        &original,
        &router.workers_for_test()[&root_key(&outer.path)]
    ));
    assert_eq!(
        stores
            .meta
            .get(&root_key(&image))
            .unwrap()
            .unwrap()
            .favorite_id,
        outer.id
    );
    runtime.shutdown();
}

#[test]
fn reconfigure_outer_add_remove_and_root_move_read_only_changed_places() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(311, t.path().join("photos"), true);
    let inner = favorite(312, outer.path.join("inner"), true);
    let neighbor = favorite(313, t.path().join("neighbor"), true);
    reconfiguration_png(&inner.path.join("inside.png"));
    reconfiguration_png(&outer.path.join("outside.png"));
    reconfiguration_png(&neighbor.path.join("neighbor.png"));
    let reads = ReconfigurationReads::new(t.path());
    let stores = stores(t.path());
    let mut runtime = Runtime::start(
        stores.clone(),
        Configuration::new(&[inner.clone(), neighbor.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&inner.path, &neighbor.path]);
    reads.take();
    runtime.submit(Configuration::new(
        &[outer.clone(), inner.clone(), neighbor.clone()],
        vec![],
    ));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &neighbor.path]);
    let mut actual = reads.take();
    actual.sort();
    let mut expected = vec![root_key(&outer.path), root_key(&inner.path)];
    expected.sort();
    assert_eq!(actual, expected);
    runtime.submit(Configuration::new(
        &[inner.clone(), neighbor.clone()],
        vec![],
    ));
    reconfiguration_complete(&runtime, t.path(), &[&inner.path, &neighbor.path]);
    assert_eq!(reads.take(), vec![root_key(&inner.path)]);
    let mut moved = inner.clone();
    moved.path = t.path().join("moved");
    reconfiguration_png(&moved.path.join("new.png"));
    runtime.submit(Configuration::new(
        &[moved.clone(), neighbor.clone()],
        vec![],
    ));
    reconfiguration_complete(&runtime, t.path(), &[&moved.path, &neighbor.path]);
    assert_eq!(reads.take(), vec![root_key(&moved.path)]);
    assert!(!reconfiguration_list_has(
        t.path(),
        &inner.path.join("inside.png")
    ));
    assert!(reconfiguration_list_has(
        t.path(),
        &moved.path.join("new.png")
    ));
    runtime.shutdown();
}

#[test]
fn reconfigure_exclusion_then_restore_rebuilds_inventory_and_index() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(321, t.path().join("photos"), true);
    let hidden = outer.path.join("hide");
    let image = hidden.join("inside.png");
    reconfiguration_png(&image);
    reconfiguration_png(&outer.path.join("outside.png"));
    let reads = ReconfigurationReads::new(t.path());
    let stores = stores(t.path());
    let mut runtime =
        Runtime::start(stores.clone(), Configuration::new(&[outer.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    reads.take();
    runtime.submit(Configuration::new(&[outer.clone()], vec![hidden.clone()]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    assert_eq!(reads.take(), vec![root_key(&outer.path)]);
    assert!(!reconfiguration_list_has(t.path(), &image));
    assert!(stores.meta.get(&root_key(&image)).unwrap().is_none());
    runtime.submit(Configuration::new(&[outer.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    assert_eq!(reads.take(), vec![root_key(&outer.path), root_key(&hidden)]);
    assert!(reconfiguration_list_has(t.path(), &image));
    assert!(stores.meta.get(&root_key(&image)).unwrap().is_some());
    runtime.shutdown();
}

#[test]
fn reconfigure_changes_during_index_gap_survive_in_inventory_and_new_feed() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(331, t.path().join("photos"), true);
    let inner = favorite(332, outer.path.join("inner"), true);
    let deleted = outer.path.join("deleted.png");
    let before = outer.path.join("before.png");
    let after = outer.path.join("after.png");
    let added = outer.path.join("added.png");
    reconfiguration_png(&deleted);
    reconfiguration_png(&before);
    reconfiguration_png(&inner.path.join("inside.png"));
    let stores = stores(t.path());
    let (entered, reached) = mpsc::channel();
    let (release, resumed) = crossbeam_channel::bounded(0);
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hook_armed = armed.clone();
    let hook: Arc<dyn Fn(&Configuration, &'static str) + Send + Sync> =
        Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joined" && hook_armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resumed.recv().unwrap();
            }
        });
    let mut runtime = Runtime::start_inner(
        stores.clone(),
        Configuration::new(&[outer.clone()], vec![]),
        Some(hook),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    reached.recv_timeout(Duration::from_secs(60)).unwrap();
    std::fs::remove_file(&deleted).unwrap();
    std::fs::rename(&before, &after).unwrap();
    reconfiguration_png(&added);
    // The old watch is gone. The successor starts its watch before the full
    // walk, which recovers every change made during this gap (§6 steps 4–5).
    release.send(()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    reconfiguration_wait("changes made while stopped were not reflected", || {
        !reconfiguration_list_has(t.path(), &deleted)
            && !reconfiguration_list_has(t.path(), &before)
            && reconfiguration_list_has(t.path(), &after)
            && reconfiguration_list_has(t.path(), &added)
    });
    reconfiguration_wait("replacement feed did not consume the full walk", || {
        [&deleted, &before]
            .iter()
            .all(|p| stores.meta.get(&root_key(p)).unwrap().is_none())
            && [&after, &added]
                .iter()
                .all(|p| stores.meta.get(&root_key(p)).unwrap().is_some())
    });
    for path in [&deleted, &before] {
        assert!(stores.meta.get(&root_key(path)).unwrap().is_none());
    }
    for path in [&after, &added] {
        assert!(stores.meta.get(&root_key(path)).unwrap().is_some());
    }
    runtime.shutdown();
}

#[test]
fn reconfigure_three_times_mid_scan_finishes_the_final_plan() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(341, t.path().join("photos"), true);
    let first = favorite(342, outer.path.join("first"), true);
    let second = favorite(343, outer.path.join("second"), true);
    reconfiguration_png(&first.path.join("first.png"));
    reconfiguration_png(&second.path.join("second.png"));
    let (entered, reached) = mpsc::channel();
    let (release, resumed) = crossbeam_channel::bounded(0);
    let paths = Arc::new(Mutex::new(Vec::new()));
    let observed = paths.clone();
    let blocked = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let hook_blocked = blocked.clone();
    let root = root_key(&outer.path);
    let root_in_hook = root.clone();
    crate::search_walker::set_read_dir_hook(
        &outer.path,
        Arc::new(move |p| {
            observed.lock().unwrap().push(root_key(p));
            if root_key(p) == root_in_hook && hook_blocked.load(std::sync::atomic::Ordering::SeqCst)
            {
                entered.send(()).unwrap();
                resumed.recv().unwrap();
            }
        }),
    );
    let reads = ReconfigurationReads {
        root: outer.path.clone(),
        paths,
    };
    let stores = stores(t.path());
    let mut runtime =
        Runtime::start(stores.clone(), Configuration::new(&[outer.clone()], vec![])).unwrap();
    reached.recv_timeout(Duration::from_secs(60)).unwrap();
    reads.take();
    let (sent, waiting) = mpsc::channel();
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joining" {
                sent.send(()).unwrap();
            }
        }));
    for (round, favorites) in [
        vec![outer.clone(), first.clone()],
        vec![outer.clone(), second.clone()],
        vec![outer.clone(), first.clone(), second.clone()],
    ]
    .into_iter()
    .enumerate()
    {
        runtime.submit(Configuration::new(&favorites, vec![]));
        if round == 0 {
            waiting.recv_timeout(Duration::from_secs(60)).unwrap();
        }
    }
    blocked.store(false, std::sync::atomic::Ordering::SeqCst);
    release.send(()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    // Settings received while the old folder is blocked are coalesced before
    // any replacement starts; only the final plan reads this root again.
    let root_reads = reads.take().into_iter().filter(|p| *p == root).count();
    assert_eq!(root_reads, 1);
    let view = runtime.shared.state.lock().unwrap();
    for favorite in [&outer, &first, &second] {
        let stats = view.controls[&favorite.id].snapshot_stats();
        assert!(stats.initial_scan_done);
        assert!(!stats.in_full_scan);
    }
    drop(view);
    for path in [first.path.join("first.png"), second.path.join("second.png")] {
        assert!(stores.meta.get(&root_key(&path)).unwrap().is_some());
        assert!(reconfiguration_list_has(t.path(), &path));
    }
    runtime.shutdown();
}

#[test]
fn reconfigure_then_shutdown_mid_scan_leaves_no_mark_and_restart_walks() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(351, t.path().join("photos"), true);
    let inner = favorite(352, outer.path.join("inner"), true);
    let image = inner.path.join("inside.png");
    reconfiguration_png(&image);
    let (entered, reached) = mpsc::channel();
    let (release, resumed) = crossbeam_channel::bounded(0);
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    crate::search_walker::set_read_dir_hook(
        &outer.path,
        Arc::new(move |_| {
            if once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resumed.recv().unwrap();
            }
        }),
    );
    let first_stores = stores(t.path());
    let mut runtime = Runtime::start(
        first_stores.clone(),
        Configuration::new(&[outer.clone()], vec![]),
    )
    .unwrap();
    reached.recv_timeout(Duration::from_secs(60)).unwrap();
    let mut final_config = Configuration::new(&[outer.clone(), inner.clone()], vec![]);
    final_config.skip_offline_change_scan = true;
    runtime.submit(final_config.clone());
    // The owner may be waiting for this blocked folder to finish. Shutdown
    // must cancel that wait instead of requiring configuration to settle.
    runtime.signal_shutdown();
    release.send(()).unwrap();
    runtime.shutdown();
    crate::search_walker::clear_read_dir_hook(&outer.path);
    assert!(list_mark(t.path(), &outer.path).is_none());
    let writer = Arc::downgrade(&first_stores.writer);
    let fts = Arc::downgrade(&first_stores.fts);
    drop(runtime);
    drop(first_stores);
    reconfiguration_wait("previous index store was not released", || {
        writer.strong_count() == 0 && fts.strong_count() == 0
    });
    let reads = ReconfigurationReads::new(t.path());
    let second_stores = stores(t.path());
    let mut restarted = Runtime::start(second_stores.clone(), final_config).unwrap();
    reconfiguration_complete(&restarted, t.path(), &[&outer.path]);
    assert!(!reads.take().is_empty());
    assert!(second_stores.meta.get(&root_key(&image)).unwrap().is_some());
    assert!(reconfiguration_list_has(t.path(), &image));
    restarted.shutdown();
}
