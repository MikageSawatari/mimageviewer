// Included inside metadata_reconfiguration::tests.
#[test]
fn global_check_requests_one_user_check_even_without_watch_registrations() {
    let t = tempfile::tempdir().unwrap();
    let mut stores = stores(t.path());
    let similar = crate::similar_index::SimilarIndexManager::new(t.path().join("similar"));
    stores.similar = Some(similar.notifier());
    let (entered, ready) = mpsc::channel();
    let (release, wait) = crossbeam_channel::bounded(0);
    let checkpoint = Arc::new(move |_: &Configuration, phase: &'static str| {
        if phase == "before_snapshot" {
            entered.send(()).unwrap();
            wait.recv().unwrap();
        }
    });
    let mut runtime =
        Runtime::start_inner(stores, Configuration::new(&[], vec![]), Some(checkpoint)).unwrap();
    ready.recv_timeout(Duration::from_secs(60)).unwrap();
    runtime.request_full_check();
    release.send(()).unwrap();
    runtime.wait_full_check_dispatched_for_test();
    assert_eq!(similar.full_check_request_count_for_test(), 1);
    runtime.shutdown();
}
#[test]
fn favorite_checks_queue_without_an_index_handle_and_full_supersedes_them() {
    let t = tempfile::tempdir().unwrap();
    let stores = stores(t.path());
    let (entered, ready) = mpsc::channel();
    let (release, wait) = crossbeam_channel::bounded(0);
    let checkpoint = Arc::new(move |_: &Configuration, phase: &'static str| {
        if phase == "before_snapshot" {
            entered.send(()).unwrap();
            wait.recv().unwrap();
        }
    });
    let mut runtime =
        Runtime::start_inner(stores, Configuration::new(&[], vec![]), Some(checkpoint)).unwrap();
    ready.recv_timeout(Duration::from_secs(60)).unwrap();
    let id = Uuid::from_u128(7);
    runtime.request_favorite_check(id);
    runtime.request_favorite_check(id);
    {
        let view = runtime.shared.state.lock().unwrap();
        assert!(view.controls.is_empty());
        assert!(
            matches!(&view.checks, PendingChecks::Favorites(ids) if ids == &HashSet::from([id]))
        );
    }
    runtime.request_full_check();
    runtime.request_favorite_check(Uuid::from_u128(8));
    assert!(matches!(
        runtime.shared.state.lock().unwrap().checks,
        PendingChecks::All
    ));
    release.send(()).unwrap();
    runtime.wait_full_check_dispatched_for_test();
    runtime.shutdown();
}

#[test]
fn shared_watch_targets_are_closed_under_the_existing_overlap_group() {
    let t = tempfile::tempdir().unwrap();
    let mut outer = favorite(1, t.path().join("outer"), false);
    outer.auto_index_similar = true;
    let inner = favorite(2, outer.path.join("photos"), true);
    let unrelated = favorite(3, t.path().join("other"), true);
    let old = Configuration::new(&[outer.clone(), inner.clone(), unrelated.clone()], vec![]);
    let mut changed_inner = inner.clone();
    changed_inner.auto_index_metadata = false;
    let next = Configuration::new(&[outer, changed_inner, unrelated.clone()], vec![]);
    let group = crate::file_list_runtime::change_group(
        &old,
        &next,
        &crate::file_list_runtime::ChangeGroup::default(),
    );
    assert!(group.contains(&inner.id));
    assert!(!group.contains(&unrelated.id));
    for config in [&old, &next] {
        let places = crate::file_list_runtime::plan(config);
        for watch in &places.watches {
            let ids = places
                .targets
                .iter()
                .filter(|target| {
                    crate::metadata_ownership::contains(&watch.root, &root_key(&target.path))
                        && !watch.excluded_roots.iter().any(|excluded| {
                            crate::metadata_ownership::contains(excluded, &root_key(&target.path))
                        })
                })
                .map(|target| target.favorite_id)
                .collect::<HashSet<_>>();
            if !ids.is_disjoint(&group) {
                assert!(ids.is_subset(&group));
            }
        }
    }
}
