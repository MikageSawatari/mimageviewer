// Included in metadata_reconfiguration::tests. Public Runtime operations and
// pre-existing checkpoints are used except for the explicitly identified hooks below.
#[test]
fn settings_table_reads_once_for_index_changes_and_zero_for_presentation_changes() {
    // §6 table: each case starts from its own completed inventory. Features
    // that do not yet supply a ListTarget (AI/idle preparation) stay outside T3-a.
    for case in [
        "name",
        "structure",
        "thumbs",
        "skip",
        "password",
        "case",
        "similar_on",
        "similar_off",
        "metadata_on",
        "metadata_off",
        "add_off",
        "remove_off",
        "active_add",
        "active_remove",
        "root_move",
        "common_exclusion",
        "nested_inner",
        "order",
        "crop",
        "separator_metadata",
        "separator_similar",
        "similar_add_same_root",
        "similar_add_separate",
    ] {
        if case == "case" && !cfg!(windows) {
            continue;
        }
        let t = tempfile::tempdir().unwrap();
        let mut current = favorite(701, t.path().join("photos"), case != "metadata_on");
        current.auto_index_similar =
            matches!(case, "similar_off" | "metadata_on" | "separator_similar");
        reconfiguration_png(&current.path.join("image.png"));
        let off = favorite(702, current.path.join("unused"), false);
        let neighbor = favorite(703, t.path().join("neighbor"), true);
        let extra = favorite(704, t.path().join("extra"), true);
        let inner = favorite(705, current.path.join("inner"), true);
        let mut similar_added = favorite(
            706,
            if case == "similar_add_same_root" {
                current.path.clone()
            } else {
                t.path().join("similar-only")
            },
            false,
        );
        similar_added.auto_index_similar = true;
        if case == "similar_add_separate" {
            std::fs::create_dir(&similar_added.path).unwrap();
        }
        reconfiguration_png(&neighbor.path.join("neighbor.png"));
        if matches!(case, "active_add" | "active_remove") {
            reconfiguration_png(&extra.path.join("extra.png"));
        }
        if case == "nested_inner" {
            reconfiguration_png(&inner.path.join("inner.png"));
        }
        let mut favorites = vec![current.clone(), neighbor.clone()];
        if case == "remove_off" {
            favorites.push(off.clone());
        }
        if case == "active_remove" {
            favorites.push(extra.clone());
        }
        let before = Configuration::new(&favorites, vec![]);
        let data = stores(t.path());
        let runtime = Runtime::start(data.clone(), before).unwrap();
        settled(&runtime);
        initial_done(&runtime);
        if current.auto_index_metadata {
            reconfiguration_complete(&runtime, t.path(), &[&current.path]);
        }
        reconfiguration_complete(&runtime, t.path(), &[&neighbor.path]);
        if case == "active_remove" {
            reconfiguration_complete(&runtime, t.path(), &[&extra.path]);
        }
        let inventory_before = settings_inventory_snapshot(t.path());
        let current_meta_before = data
            .meta
            .get(&root_key(&current.path.join("image.png")))
            .unwrap();
        let neighbor_meta_before = data
            .meta
            .get(&root_key(&neighbor.path.join("neighbor.png")))
            .unwrap();
        let old_workers = runtime
            .shared
            .state
            .lock()
            .unwrap()
            .place_router
            .workers_for_test();
        let old_controls = runtime.shared.state.lock().unwrap().controls.clone();
        let reads = ReconfigurationReads::new(t.path());
        let mut next = current.clone();
        match case {
            "name" => next.name = "renamed".into(),
            "crop" => next.cover_auto_crop = crate::settings::FavoriteCoverAutoCropPreference::On,
            "separator_metadata" | "separator_similar" => next.path.push(""),
            "structure" => next.auto_index_structure = !next.auto_index_structure,
            "thumbs" => next.auto_index_thumbs = !next.auto_index_thumbs,
            "similar_on" => next.auto_index_similar = true,
            "similar_off" => next.auto_index_similar = false,
            "metadata_on" => next.auto_index_metadata = true,
            "metadata_off" => next.auto_index_metadata = false,
            "case" => next.path = PathBuf::from(current.path.to_string_lossy().to_uppercase()),
            "root_move" => {
                next.path = t.path().join("moved");
                reconfiguration_png(&next.path.join("new.png"));
            }
            _ => {}
        }
        let mut favorites = vec![next.clone(), neighbor.clone()];
        if case == "add_off" {
            favorites.push(off);
        }
        if case == "active_add" {
            favorites.push(extra.clone());
        }
        if case == "nested_inner" {
            favorites.push(inner.clone());
        }
        if matches!(case, "similar_add_same_root" | "similar_add_separate") {
            favorites.push(similar_added);
        }
        if case == "order" {
            favorites.reverse();
        }
        let exclusions = if case == "common_exclusion" {
            vec![t.path().join("excluded")]
        } else {
            vec![]
        };
        let mut config = Configuration::new(&favorites, exclusions);
        if case == "skip" {
            config.skip_offline_change_scan = true;
        }
        if case == "password" {
            config.similar_passwords =
                Some(crate::pdf_passwords::PdfPasswordStore::empty_for_test());
        }
        runtime.submit(config);
        settled(&runtime);
        initial_done(&runtime);
        if next.auto_index_metadata {
            reconfiguration_complete(&runtime, t.path(), &[&next.path]);
        }
        reconfiguration_complete(&runtime, t.path(), &[&neighbor.path]);
        if case == "active_add" {
            reconfiguration_complete(&runtime, t.path(), &[&extra.path]);
        }
        let folders = reads.take();
        let expected = match case {
            "similar_on"
            | "similar_off"
            | "metadata_on"
            | "active_add"
            | "root_move"
            | "separator_similar"
            | "similar_add_same_root" => 1,
            "nested_inner" | "common_exclusion" => 2,
            _ => 0,
        };
        assert_eq!(folders.len(), expected, "§6 case {case}: {folders:?}");
        let mut actual_folders = folders.clone();
        actual_folders.sort();
        let mut expected_folders = match case {
            "similar_on"
            | "similar_off"
            | "metadata_on"
            | "separator_similar"
            | "similar_add_same_root" => vec![root_key(&next.path)],
            "active_add" => vec![root_key(&extra.path)],
            "root_move" => vec![root_key(&next.path)],
            "common_exclusion" => vec![root_key(&next.path), root_key(&neighbor.path)],
            "nested_inner" => vec![root_key(&next.path), root_key(&inner.path)],
            _ => vec![],
        };
        expected_folders.sort();
        assert_eq!(
            actual_folders, expected_folders,
            "§6 case {case}: folder identities"
        );
        for (image, owner) in [
            (
                current.path.join("image.png"),
                (next.auto_index_metadata && case != "root_move").then_some(next.id),
            ),
            (neighbor.path.join("neighbor.png"), Some(neighbor.id)),
            (
                extra.path.join("extra.png"),
                (case == "active_add").then_some(extra.id),
            ),
            (
                inner.path.join("inner.png"),
                (case == "nested_inner").then_some(inner.id),
            ),
            (
                t.path().join("moved/new.png"),
                (case == "root_move").then_some(next.id),
            ),
        ] {
            assert_eq!(
                reconfiguration_list_has(t.path(), &image),
                owner.is_some(),
                "{case}: inventory {}",
                image.display()
            );
            assert_eq!(
                data.meta
                    .get(&root_key(&image))
                    .unwrap()
                    .map(|row| row.favorite_id),
                owner,
                "{case}: owner {}",
                image.display()
            );
            assert_eq!(
                has_doc(&data, &root_key(&image)),
                owner.is_some(),
                "{case}: search {}",
                image.display()
            );
        }
        if expected == 0 {
            let expected_inventory: Vec<_> = inventory_before
                .iter()
                .filter(|row| {
                    !(case == "metadata_off"
                        && crate::metadata_ownership::contains(&root_key(&current.path), &row.path))
                        && !(case == "active_remove"
                            && crate::metadata_ownership::contains(
                                &root_key(&extra.path),
                                &row.path,
                            ))
                })
                .cloned()
                .collect();
            assert_eq!(
                settings_inventory_snapshot(t.path()),
                expected_inventory,
                "{case}: inventory contents changed"
            );
            if case != "metadata_off" {
                assert_eq!(
                    data.meta
                        .get(&root_key(&current.path.join("image.png")))
                        .unwrap(),
                    current_meta_before,
                    "{case}: current metadata changed"
                );
            }
        }
        if case != "common_exclusion" {
            assert_eq!(
                data.meta
                    .get(&root_key(&neighbor.path.join("neighbor.png")))
                    .unwrap(),
                neighbor_meta_before,
                "{case}: neighbor metadata changed"
            );
        }
        if case == "metadata_off" || case == "root_move" {
            assert!(
                list_mark(t.path(), &current.path).is_none(),
                "{case}: retired list mark remained"
            );
        }
        if case == "active_remove" {
            assert!(list_mark(t.path(), &extra.path).is_none());
        }
        let view = runtime.shared.state.lock().unwrap();
        if case != "common_exclusion" {
            assert!(
                !folders.contains(&root_key(&neighbor.path)),
                "unrelated neighbor was read for {case}"
            );
            assert!(
                Arc::ptr_eq(
                    &old_workers[&root_key(&neighbor.path)],
                    &view.place_router.workers_for_test()[&root_key(&neighbor.path)]
                ),
                "neighbor worker replaced for {case}"
            );
            assert!(
                old_controls[&neighbor.id].same_instance(&view.controls[&neighbor.id]),
                "neighbor index replaced for {case}"
            );
        }
        if matches!(
            case,
            "name"
                | "order"
                | "crop"
                | "separator_metadata"
                | "similar_add_separate"
                | "structure"
                | "thumbs"
                | "skip"
                | "password"
                | "case"
                | "add_off"
                | "remove_off"
                | "active_add"
                | "active_remove"
        ) {
            assert!(
                Arc::ptr_eq(
                    &old_workers[&root_key(&current.path)],
                    &view.place_router.workers_for_test()[&root_key(&current.path)]
                ),
                "worker replaced for {case}"
            );
            assert!(
                old_controls[&current.id].same_instance(&view.controls[&current.id]),
                "index replaced for {case}"
            );
        }
        drop(view);
        settings_closed(data, runtime);
    }
}

fn settings_inventory_snapshot(data: &std::path::Path) -> Vec<crate::file_list_db::ListFile> {
    let mut rows = crate::file_list_db::FileListDb::open_at(&data.join("file_list.db"))
        .unwrap()
        .read_range(&crate::metadata_ownership::OwnedRange {
            root: root_key(data),
            exclusions: vec![],
        })
        .unwrap();
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    rows
}

#[test]
fn settings_all_off_ancestor_does_not_bridge_disjoint_active_places() {
    let t = tempfile::tempdir().unwrap();
    let bridge = favorite(711, t.path().join("photos"), false);
    let mut left = favorite(712, bridge.path.join("left"), true);
    let right = favorite(713, bridge.path.join("right"), true);
    reconfiguration_png(&left.path.join("left.png"));
    reconfiguration_png(&right.path.join("right.png"));
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[bridge.clone(), left.clone(), right.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&left.path, &right.path]);
    let old = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    let controls = runtime.shared.state.lock().unwrap().controls.clone();
    let reads = ReconfigurationReads::new(t.path());
    left.auto_index_similar = true;
    runtime.submit(Configuration::new(
        &[bridge, left.clone(), right.clone()],
        vec![],
    ));
    reconfiguration_complete(&runtime, t.path(), &[&left.path, &right.path]);
    assert_eq!(reads.take(), vec![root_key(&left.path)]);
    let view = runtime.shared.state.lock().unwrap();
    assert!(Arc::ptr_eq(
        &old[&root_key(&right.path)],
        &view.place_router.workers_for_test()[&root_key(&right.path)]
    ));
    assert!(controls[&right.id].same_instance(&view.controls[&right.id]));
    drop(view);
    settings_closed(data, runtime);
}

fn settings_closed(stores: Stores, mut runtime: Runtime) {
    runtime.shutdown();
    let writer = Arc::downgrade(&stores.writer);
    let fts = Arc::downgrade(&stores.fts);
    drop(runtime);
    drop(stores);
    extra_wait_for_store_release(writer, fts);
}

#[test]
fn settings_changed_during_migration_start_initial_then_walk_entire_changed_group() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(721, t.path().join("photos"), true);
    let inner = favorite(722, outer.path.join("inner"), true);
    let neighbor = favorite(723, t.path().join("neighbor"), true);
    let old = outer.path.join("old.png");
    reconfiguration_png(&old);
    let data = stores(t.path());
    let path = root_key(&old);
    data.meta
        .upsert_meta_ok(
            &path,
            outer.id,
            &outer.path,
            crate::fts_index::IndexKind::Image,
            1,
            1,
        )
        .unwrap();
    seed_documents(&data, [(path, outer.id)]);
    let fingerprint = indexer_supervisor::fts_scan_fingerprint(
        &outer.path,
        outer.id,
        &[],
        &indexer_supervisor::fts_scan_extensions(),
    );
    data.meta
        .mark_scanned_once(&root_key(&outer.path), &fingerprint)
        .unwrap();
    let neighbor_image = neighbor.path.join("neighbor.png");
    reconfiguration_png(&neighbor_image);
    let neighbor_key = root_key(&neighbor_image);
    data.meta
        .upsert_meta_ok(
            &neighbor_key,
            neighbor.id,
            &neighbor.path,
            crate::fts_index::IndexKind::Image,
            1,
            1,
        )
        .unwrap();
    seed_documents(&data, [(neighbor_key, neighbor.id)]);
    let fingerprint = indexer_supervisor::fts_scan_fingerprint(
        &neighbor.path,
        neighbor.id,
        &[],
        &indexer_supervisor::fts_scan_extensions(),
    );
    data.meta
        .mark_scanned_once(&root_key(&neighbor.path), &fingerprint)
        .unwrap();
    let (entered, copying) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    crate::file_list_migration::set_stage_hook(
        &t.path().join("meta.db"),
        Arc::new(move |phase: &str| {
            if phase == "before_copy" {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        }),
    );
    let mut original = Configuration::new(&[outer.clone(), neighbor.clone()], vec![]);
    original.skip_offline_change_scan = true;
    let runtime = Runtime::start(data.clone(), original).unwrap();
    copying.recv_timeout(Duration::from_secs(60)).unwrap();
    let added = inner.path.join("added-during-migration.png");
    reconfiguration_png(&added);
    let reads = ReconfigurationReads::new(t.path());
    let mut next = Configuration::new(&[outer.clone(), inner.clone(), neighbor.clone()], vec![]);
    next.skip_offline_change_scan = true;
    runtime.submit(next);
    release.send(()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &neighbor.path]);
    assert!(reconfiguration_list_has(t.path(), &added));
    assert!(has_doc(&data, &root_key(&added)));
    let folders = reads.take();
    assert_eq!(
        folders
            .iter()
            .filter(|p| **p == root_key(&outer.path))
            .count(),
        1
    );
    // The live creation may also cause a Partial before settings are applied.
    // It cannot replace the full check of the enclosing root.
    assert!(folders.contains(&root_key(&inner.path)));
    assert!(
        !folders.contains(&root_key(&neighbor.path)),
        "migration plus unrelated settings must not walk a completed neighbor"
    );
    settings_closed(data, runtime);
}

#[test]
fn settings_changed_after_cleanup_before_start_does_not_restore_an_obsolete_mark() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(731, t.path().join("photos"), true);
    let inner = favorite(732, outer.path.join("inner"), true);
    reconfiguration_png(&outer.path.join("old.png"));
    let data = stores(t.path());
    let runtime =
        Runtime::start(data.clone(), Configuration::new(&[outer.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    let (entered, cleaned) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "cleaned" && once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        }));
    runtime.submit(Configuration::new(&[outer.clone(), inner], vec![]));
    cleaned.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(list_mark(t.path(), &outer.path).is_none());
    let added = outer.path.join("late.png");
    reconfiguration_png(&added);
    let mut final_config = Configuration::new(&[outer.clone()], vec![]);
    final_config.skip_offline_change_scan = true;
    runtime.submit(final_config);
    release.send(()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    assert!(reconfiguration_list_has(t.path(), &added));
    assert!(has_doc(&data, &root_key(&added)));
    let stats = runtime.shared.state.lock().unwrap().controls[&outer.id].snapshot_stats();
    assert!(!stats.in_full_scan && stats.initial_scan_done && !stats.initial_scan_skipped);
    settings_closed(data, runtime);
}

#[test]
fn settings_removing_common_exclusion_across_link_walks_both_places_and_finds_new_files() {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(741, t.path().join("photos"), true);
    let link = outer.path.join("link");
    let inner = favorite(742, link.join("inner"), true);
    let _boundary = ReconfigurationLinkBoundary::new(link.clone());
    let normal = outer.path.join("normal.png");
    reconfiguration_png(&normal);
    std::fs::create_dir_all(&inner.path).unwrap();
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[outer.clone(), inner.clone()], vec![inner.path.clone()]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    let (entered, joined) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "joined" && once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        }));
    let reads = ReconfigurationReads::new(t.path());
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    joined.recv_timeout(Duration::from_secs(60)).unwrap();
    let added = inner.path.join("during-change.png");
    reconfiguration_png(&added);
    release.send(()).unwrap();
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
    assert!(reconfiguration_list_has(t.path(), &added));
    assert!(has_doc(&data, &root_key(&added)));
    assert!(data.meta.get(&root_key(&normal)).unwrap().is_some());
    settings_closed(data, runtime);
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
    let (started, start_signal) = crossbeam_channel::bounded(1);
    crate::file_list_supervisor::set_watch_start_hook(
        &inner.path,
        Arc::new(move || {
            started.send(()).unwrap();
        }),
    );
    inner.auto_index_metadata = true;
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    at_join.recv_timeout(Duration::from_secs(60)).unwrap();
    // The outer write that is still held does not know the inner place and
    // removes everything below it, so the inner place must not exist yet.
    assert!(
        matches!(
            start_signal.try_recv(),
            Err(crossbeam_channel::TryRecvError::Empty)
        ),
        "new inner monitor cannot start before the outer writer joins"
    );
    assert!(list_mark(t.path(), &inner.path).is_none());
    release.send(()).unwrap();
    start_signal.recv_timeout(Duration::from_secs(60)).unwrap();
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

fn settings_initial_precedes_pending_change(restart: bool) {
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
    let (published, published_configs) = crossbeam_channel::unbounded();
    let hook: Arc<dyn Fn(&Configuration, &'static str) + Send + Sync> =
        Arc::new(move |config: &Configuration, phase: &'static str| {
            if phase == "before_snapshot" {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
            if phase == "applied" {
                published.send(config.favorites.len()).unwrap();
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
        assert_eq!(
            published_configs.recv().unwrap(),
            2,
            "initial must start first"
        );
        assert_eq!(
            published_configs.recv().unwrap(),
            1,
            "pending follows as an ordinary change"
        );
        assert!(reads.take().contains(&root_key(&inner.path)));
        assert!(reconfiguration_list_has(t.path(), &image));
        settings_closed(data, runtime);
    }
}
#[test]
fn settings_starts_initial_before_pending_change_and_walks_new_scope() {
    settings_initial_precedes_pending_change(false);
}
#[test]
fn settings_pending_before_initial_then_exits_and_restart_walks_new_scope() {
    settings_initial_precedes_pending_change(true);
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

#[test]
fn unrelated_change_keeps_shared_similar_watch_and_inner_inventory() {
    let t = tempfile::tempdir().unwrap();
    let mut outer = favorite(801, t.path().join("outer"), false);
    outer.auto_index_similar = true;
    let inner = favorite(802, outer.path.join("inner"), true);
    let mut other = favorite(803, t.path().join("other"), true);
    reconfiguration_png(&inner.path.join("image.png"));
    reconfiguration_png(&other.path.join("image.png"));
    let data = stores(t.path());
    let initial = Configuration::new(&[outer.clone(), inner.clone(), other.clone()], vec![]);
    let runtime = Runtime::start(data.clone(), initial).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&inner.path, &other.path]);
    let workers = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    assert_eq!(workers.len(), 2);
    assert!(!workers.contains_key(&root_key(&inner.path)));
    let controls = runtime.shared.state.lock().unwrap().controls.clone();
    let reads = ReconfigurationReads::new(t.path());
    other.auto_index_similar = true;
    runtime.submit(Configuration::new(
        &[outer.clone(), inner.clone(), other.clone()],
        vec![],
    ));
    reconfiguration_complete(&runtime, t.path(), &[&inner.path, &other.path]);
    assert_eq!(reads.take(), vec![root_key(&other.path)]);
    let view = runtime.shared.state.lock().unwrap();
    let after = view.place_router.workers_for_test();
    assert_eq!(after.len(), 2);
    assert!(!after.contains_key(&root_key(&inner.path)));
    assert!(Arc::ptr_eq(
        &workers[&root_key(&outer.path)],
        &after[&root_key(&outer.path)]
    ));
    assert!(controls[&inner.id].same_instance(&view.controls[&inner.id]));
    drop(view);
    settings_closed(data, runtime);
}
#[test]
fn settings_move_disabled_registration_under_unchanged_place_does_not_replan_it() {
    let t = tempfile::tempdir().unwrap();
    let mut a = favorite(811, t.path().join("a"), true);
    let b = favorite(812, t.path().join("b"), true);
    let c = favorite(813, b.path.join("inner"), true);
    let retired = a.path.clone();
    let old_image = retired.join("a.png");
    let b_image = b.path.join("b.png");
    let c_image = c.path.join("c.png");
    for image in [&old_image, &b_image, &c_image] {
        reconfiguration_png(image);
    }
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[a.clone(), b.clone(), c.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&a.path, &b.path]);
    let old_workers = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    let old_controls = runtime.shared.state.lock().unwrap().controls.clone();
    let b_mark = list_mark(t.path(), &b.path).unwrap();
    let _boundary = ReconfigurationLinkBoundary::new(c.path.clone());
    // Reclassifying B's child would split it. An inactive moved A must not
    // bridge these places and cause B to be planned again.
    a.path = c.path.join("disabled");
    a.auto_index_metadata = false;
    let reads = ReconfigurationReads::new(t.path());
    runtime.submit(Configuration::new(&[a, b.clone(), c.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&b.path]);
    assert!(reads.take().is_empty());
    let view = runtime.shared.state.lock().unwrap();
    let workers = view.place_router.workers_for_test();
    assert_eq!(workers.len(), 1);
    assert!(Arc::ptr_eq(
        &old_workers[&root_key(&b.path)],
        &workers[&root_key(&b.path)]
    ));
    assert!(old_controls[&b.id].same_instance(&view.controls[&b.id]));
    assert!(old_controls[&c.id].same_instance(&view.controls[&c.id]));
    drop(view);
    assert!(list_mark(t.path(), &retired).is_none());
    assert!(!reconfiguration_list_has(t.path(), &old_image));
    assert_eq!(list_mark(t.path(), &b.path), Some(b_mark));
    assert!(has_doc(&data, &root_key(&b_image)) && has_doc(&data, &root_key(&c_image)));
    settings_closed(data, runtime);
}

#[test]
fn settings_link_classification_is_recomputed_after_join_in_both_directions() {
    let t = tempfile::tempdir().unwrap();
    let mut outer = favorite(831, t.path().join("photos"), true);
    let inner = favorite(832, outer.path.join("inner"), true);
    let inside = inner.path.join("inside.png");
    reconfiguration_png(&inside);
    reconfiguration_png(&outer.path.join("outside.png"));
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[outer.clone(), inner.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    let boundary_path = inner.path.clone();
    *runtime.shared.gate.lock().unwrap() = Some(Arc::new(
        move |config: &Configuration, phase: &'static str| {
            if phase == "joined" {
                let split = config
                    .favorites
                    .iter()
                    .find(|f| f.id == Uuid::from_u128(831))
                    .unwrap()
                    .auto_index_similar;
                crate::file_list_runtime::set_link_boundary_for_test(&boundary_path, split);
            }
        },
    ));
    let _clear_boundary = ReconfigurationLinkBoundary(inner.path.clone());
    outer.auto_index_similar = true;
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    let split = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    assert_eq!(split.len(), 2);
    assert!(
        split.contains_key(&root_key(&outer.path)) && split.contains_key(&root_key(&inner.path))
    );
    assert!(has_doc(&data, &root_key(&inside)));
    outer.auto_index_similar = false;
    runtime.submit(Configuration::new(&[outer.clone(), inner.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    let merged = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    assert_eq!(merged.len(), 1);
    assert!(merged.contains_key(&root_key(&outer.path)));
    assert!(list_mark(t.path(), &inner.path).is_none());
    assert!(has_doc(&data, &root_key(&inside)));
    settings_closed(data, runtime);
}
#[test]
fn settings_interrupted_startup_migration_invalidates_only_changed_legacy_scan_marker() {
    for database_already_exists in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let mut b = favorite(821, t.path().join("b"), true);
        let c = favorite(822, t.path().join("c"), true);
        let b_image = b.path.join("b.png");
        let c_image = c.path.join("c.png");
        for image in [&b_image, &c_image] {
            reconfiguration_png(image);
        }
        let data = stores(t.path());
        let extensions = indexer_supervisor::fts_scan_extensions();
        for (favorite, image) in [(&b, &b_image), (&c, &c_image)] {
            let key = root_key(image);
            data.meta
                .upsert_meta_ok(
                    &key,
                    favorite.id,
                    &favorite.path,
                    crate::fts_index::IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
            seed_documents(&data, [(key, favorite.id)]);
            let fingerprint = indexer_supervisor::fts_scan_fingerprint(
                &favorite.path,
                favorite.id,
                &[],
                &extensions,
            );
            data.meta
                .mark_scanned_once(&root_key(&favorite.path), &fingerprint)
                .unwrap();
        }
        if database_already_exists {
            let db =
                crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
            assert!(
                db.state(crate::file_list_migration::MIGRATED)
                    .unwrap()
                    .is_none()
            );
        }
        let (entered, at_snapshot) = crossbeam_channel::bounded(1);
        let (release, resume) = crossbeam_channel::bounded(0);
        let hook = Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "snapshot" {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        });
        let mut original = Configuration::new(&[b.clone(), c.clone()], vec![]);
        original.skip_offline_change_scan = true;
        let runtime = Runtime::start_inner(data.clone(), original, Some(hook)).unwrap();
        at_snapshot.recv_timeout(Duration::from_secs(60)).unwrap();
        b.auto_index_similar = true;
        let mut saved = Configuration::new(&[b.clone(), c.clone()], vec![]);
        saved.skip_offline_change_scan = true;
        runtime.submit(saved.clone());
        runtime.signal_shutdown();
        release.send(()).unwrap();
        settings_closed(data, runtime);
        let added = b.path.join("added-while-closed.png");
        reconfiguration_png(&added);
        let reads = ReconfigurationReads::new(t.path());
        let next_data = stores(t.path());
        let restarted = Runtime::start(next_data.clone(), saved).unwrap();
        reconfiguration_complete(&restarted, t.path(), &[&b.path, &c.path]);
        assert_eq!(
            reads.take(),
            vec![root_key(&b.path)],
            "DB existed without migration mark: {database_already_exists}"
        );
        assert!(reconfiguration_list_has(t.path(), &added));
        assert!(has_doc(&next_data, &root_key(&added)));
        assert!(list_mark(t.path(), &c.path).is_some());
        assert!(
            crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db"))
                .unwrap()
                .state(crate::file_list_migration::MIGRATED)
                .unwrap()
                .is_some()
        );
        settings_closed(next_data, restarted);
    }
}

#[test]
fn settings_disabled_alias_before_migration_preserves_unchanged_place_marker() {
    let t = tempfile::tempdir().unwrap();
    let mut a = favorite(841, t.path().join("a"), true);
    let b = favorite(842, t.path().join("b"), true);
    let retired = a.path.clone();
    let a_image = retired.join("a.png");
    let b_image = b.path.join("b.png");
    for image in [&a_image, &b_image] {
        reconfiguration_png(image);
    }
    let data = stores(t.path());
    let extensions = indexer_supervisor::fts_scan_extensions();
    for (favorite, image) in [(&a, &a_image), (&b, &b_image)] {
        let key = root_key(image);
        data.meta
            .upsert_meta_ok(
                &key,
                favorite.id,
                &favorite.path,
                crate::fts_index::IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        seed_documents(&data, [(key, favorite.id)]);
        let fingerprint =
            indexer_supervisor::fts_scan_fingerprint(&favorite.path, favorite.id, &[], &extensions);
        data.meta
            .mark_scanned_once(&root_key(&favorite.path), &fingerprint)
            .unwrap();
    }
    let (entered, at_snapshot) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let hook = Arc::new(move |_: &Configuration, phase: &'static str| {
        if phase == "snapshot" {
            entered.send(()).unwrap();
            resume.recv().unwrap();
        }
    });
    let mut original = Configuration::new(&[a.clone(), b.clone()], vec![]);
    original.skip_offline_change_scan = true;
    let runtime = Runtime::start_inner(data.clone(), original, Some(hook)).unwrap();
    at_snapshot.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(!t.path().join("file_list.db").exists());
    a.path = b.path.clone();
    a.auto_index_metadata = false;
    let mut saved = Configuration::new(&[a, b.clone()], vec![]);
    saved.skip_offline_change_scan = true;
    runtime.submit(saved.clone());
    runtime.signal_shutdown();
    release.send(()).unwrap();
    settings_closed(data, runtime);

    let reads = ReconfigurationReads::new(t.path());
    let next_data = stores(t.path());
    assert!(
        next_data
            .meta
            .scanned_once(&root_key(&retired))
            .unwrap()
            .is_none()
    );
    assert!(
        next_data
            .meta
            .scanned_once(&root_key(&b.path))
            .unwrap()
            .is_some()
    );
    let restarted = Runtime::start(next_data.clone(), saved).unwrap();
    reconfiguration_complete(&restarted, t.path(), &[&b.path]);
    assert!(reads.take().is_empty());
    assert!(list_mark(t.path(), &b.path).is_some());
    assert!(list_mark(t.path(), &retired).is_none());
    assert!(reconfiguration_list_has(t.path(), &b_image));
    assert!(!reconfiguration_list_has(t.path(), &a_image));
    assert!(has_doc(&next_data, &root_key(&b_image)));
    settings_closed(next_data, restarted);
}
#[test]
fn settings_root_move_walks_both_overlapping_groups_and_preserves_the_neighbor() {
    let t = tempfile::tempdir().unwrap();
    let left = favorite(851, t.path().join("left"), true);
    let right = favorite(852, t.path().join("right"), true);
    let mut moved = favorite(853, left.path.join("old"), true);
    let neighbor = favorite(854, t.path().join("neighbor"), true);
    let old_image = moved.path.join("old.png");
    let new_root = right.path.join("new");
    let new_image = new_root.join("new.png");
    let left_image = left.path.join("left.png");
    let right_image = right.path.join("right.png");
    let neighbor_image = neighbor.path.join("neighbor.png");
    for path in [
        &old_image,
        &new_image,
        &left_image,
        &right_image,
        &neighbor_image,
    ] {
        reconfiguration_png(path);
    }
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(
            &[left.clone(), right.clone(), moved.clone(), neighbor.clone()],
            vec![],
        ),
    )
    .unwrap();
    reconfiguration_complete(
        &runtime,
        t.path(),
        &[&left.path, &right.path, &neighbor.path],
    );
    let workers = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    let controls = runtime.shared.state.lock().unwrap().controls.clone();
    let neighbor_before = data.meta.get(&root_key(&neighbor_image)).unwrap();
    let reads = ReconfigurationReads::new(t.path());
    moved.path = new_root.clone();
    runtime.submit(Configuration::new(
        &[left.clone(), right.clone(), moved.clone(), neighbor.clone()],
        vec![],
    ));
    reconfiguration_complete(
        &runtime,
        t.path(),
        &[&left.path, &right.path, &neighbor.path],
    );
    let mut actual = reads.take();
    actual.sort();
    let mut expected = vec![
        root_key(&left.path),
        root_key(old_image.parent().unwrap()),
        root_key(&right.path),
        root_key(&new_root),
    ];
    expected.sort();
    assert_eq!(actual, expected);
    for (path, id) in [
        (&old_image, left.id),
        (&new_image, moved.id),
        (&left_image, left.id),
        (&right_image, right.id),
        (&neighbor_image, neighbor.id),
    ] {
        assert!(reconfiguration_list_has(t.path(), path));
        assert_eq!(
            data.meta.get(&root_key(path)).unwrap().unwrap().favorite_id,
            id
        );
        assert!(has_doc(&data, &root_key(path)));
    }
    let view = runtime.shared.state.lock().unwrap();
    assert!(Arc::ptr_eq(
        &workers[&root_key(&neighbor.path)],
        &view.place_router.workers_for_test()[&root_key(&neighbor.path)]
    ));
    assert!(controls[&neighbor.id].same_instance(&view.controls[&neighbor.id]));
    drop(view);
    assert_eq!(
        data.meta.get(&root_key(&neighbor_image)).unwrap(),
        neighbor_before
    );
    settings_closed(data, runtime);
}

#[test]
fn healthy_runtime_manual_checks_read_exact_requested_places_and_keep_workers() {
    let t = tempfile::tempdir().unwrap();
    let a = favorite(861, t.path().join("a"), true);
    let b = favorite(862, t.path().join("b"), true);
    let image = a.path.join("child/image.png");
    let neighbor = b.path.join("neighbor.png");
    reconfiguration_png(&image);
    reconfiguration_png(&neighbor);
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[a.clone(), b.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&a.path, &b.path]);
    let workers = runtime
        .shared
        .state
        .lock()
        .unwrap()
        .place_router
        .workers_for_test();
    let controls = runtime.shared.state.lock().unwrap().controls.clone();
    let inventory = settings_inventory_snapshot(t.path());
    let meta = data.meta.get(&root_key(&neighbor)).unwrap();
    for full in [false, true] {
        let reads = ReconfigurationReads::new(t.path());
        let mut expected = vec![root_key(&a.path), root_key(&a.path.join("child"))];
        if full {
            expected.push(root_key(&b.path));
            runtime.request_full_check();
            runtime.wait_full_check_dispatched_for_test();
        } else {
            runtime.request_favorite_check(a.id);
        }
        reconfiguration_wait("manual confirmation did not finish requested roots", || {
            reads.paths.lock().unwrap().len() == expected.len()
                && list_mark(t.path(), &a.path).is_some()
                && list_mark(t.path(), &b.path).is_some()
                && runtime
                    .shared
                    .state
                    .lock()
                    .unwrap()
                    .controls
                    .values()
                    .all(|c| !c.snapshot_stats().in_full_scan)
        });
        let mut actual = reads.take();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
        assert_eq!(settings_inventory_snapshot(t.path()), inventory);
        assert_eq!(data.meta.get(&root_key(&neighbor)).unwrap(), meta);
        for path in [&image, &neighbor] {
            assert!(has_doc(&data, &root_key(path)));
        }
        let view = runtime.shared.state.lock().unwrap();
        for f in [&a, &b] {
            assert!(Arc::ptr_eq(
                &workers[&root_key(&f.path)],
                &view.place_router.workers_for_test()[&root_key(&f.path)]
            ));
            assert!(controls[&f.id].same_instance(&view.controls[&f.id]));
        }
    }
    settings_closed(data, runtime);
}
