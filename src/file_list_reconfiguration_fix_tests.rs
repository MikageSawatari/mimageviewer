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

fn shutdown_before_configuration_reflection(pending: bool) {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(381, t.path().join("photos"), true);
    let inner = favorite(382, outer.path.join("link/inner"), true);
    let neighbor = favorite(383, t.path().join("neighbor"), true);
    let _boundary = ReconfigurationLinkBoundary::new(outer.path.join("link"));
    reconfiguration_png(&inner.path.join("old.png"));
    reconfiguration_png(&neighbor.path.join("neighbor.png"));
    let first_stores = stores(t.path());
    let mut runtime = Runtime::start(
        first_stores.clone(),
        Configuration::new(&[outer.clone(), inner.clone(), neighbor.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(
        &runtime,
        t.path(),
        &[&outer.path, &inner.path, &neighbor.path],
    );
    let neighbor_mark = list_mark(t.path(), &neighbor.path).unwrap();
    let (entered, reached) = mpsc::channel();
    let (release, resumed) = crossbeam_channel::bounded(0);
    let phase_to_block = if pending { "applied" } else { "joined" };
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == phase_to_block {
                entered.send(()).unwrap();
                resumed.recv().unwrap();
            }
        }));
    let mut next = Configuration::new(&[outer.clone(), neighbor.clone()], vec![]);
    next.skip_offline_change_scan = true;
    if pending {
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
    shutdown_before_configuration_reflection(false);
}

#[test]
fn shutdown_with_pending_reconfiguration_invalidates_only_taken_over_place() {
    shutdown_before_configuration_reflection(true);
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
