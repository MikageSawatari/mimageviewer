// Included inside metadata_reconfiguration::tests. Use the real place worker,
// inventory, ActivityGate and item-index receiver throughout.
fn pause_until(label: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ready() {
        assert!(Instant::now() < deadline, "{label}");
        std::thread::yield_now();
    }
}
fn pause_list_file(
    data: &std::path::Path,
    path: &std::path::Path,
) -> Option<crate::file_list_db::ListFile> {
    let key = root_key(path);
    crate::file_list_db::FileListDb::open_at(&data.join("file_list.db"))
        .unwrap()
        .read_range(&crate::metadata_ownership::OwnedRange {
            root: key.clone(),
            exclusions: vec![],
        })
        .unwrap()
        .into_iter()
        .find(|row| row.path == key)
}
fn pause_recheck(runtime: &Runtime, path: &std::path::Path) {
    runtime.shared.state.lock().unwrap().place_router.request(
        crate::file_list_supervisor::Command::Recheck(path.to_owned()),
    );
}
fn pause_grow_png(path: &std::path::Path) -> i64 {
    let mut bytes = std::fs::read(path).unwrap();
    bytes.extend_from_slice(&[0; 37]);
    std::fs::write(path, &bytes).unwrap();
    bytes.len() as i64
}

#[test]
fn idle_pause_resume_and_existing_directory_update_keep_rows_and_workers_without_walking() {
    let t = tempfile::tempdir().unwrap();
    let f = favorite(908, t.path().join("photos"), true);
    let neighbor = favorite(909, t.path().join("neighbor"), true);
    let folder = f.path.join("existing");
    let image = folder.join("image.png");
    let other_image = neighbor.path.join("other.png");
    reconfiguration_png(&image);
    reconfiguration_png(&other_image);
    let data = stores(t.path());
    let runtime = Runtime::start(
        data.clone(),
        Configuration::new(&[f.clone(), neighbor.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&f.path, &neighbor.path]);
    let router = runtime.shared.state.lock().unwrap().place_router.clone();
    let workers = router.workers_for_test();
    let controls = runtime.shared.state.lock().unwrap().controls.clone();
    let before_list = [
        pause_list_file(t.path(), &image),
        pause_list_file(t.path(), &other_image),
    ];
    let before_meta = [
        data.meta.get(&root_key(&image)).unwrap(),
        data.meta.get(&root_key(&other_image)).unwrap(),
    ];
    let before_marks = [
        list_mark(t.path(), &f.path),
        list_mark(t.path(), &neighbor.path),
    ];
    let before_docs = data.fts.searcher().num_docs();
    let before_stats = controls[&f.id].snapshot_stats();
    assert!(!before_stats.overflowed);
    let reads = ReconfigurationReads::new(t.path());
    let (observed, received) = crossbeam_channel::unbounded();
    crate::file_list_test_probe::set_before_change_hook(
        &image,
        Arc::new(move |_| {
            observed.send(()).unwrap();
        }),
    );
    data.gate.set_paused(true);
    // Recheck reaches the same current-directory observation with added=false.
    // The following image probe is a FIFO witness that the folder is finished.
    pause_recheck(&runtime, &folder);
    pause_recheck(&runtime, &image);
    received.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(reads.take().is_empty());
    data.gate.set_paused(false);
    pause_recheck(&runtime, &folder);
    pause_recheck(&runtime, &image);
    received.recv_timeout(Duration::from_secs(60)).unwrap();
    crate::file_list_test_probe::clear_before_change_hook(&image);
    // Also exercise the item receiver's actual single-change variant. Overflow
    // is used only as a FIFO completion witness; it does not schedule a walk.
    controls[&f.id].feed(crate::index_list_feed::Event::Change {
        path: folder,
        kind: crate::search_watcher::ChangeKind::Upsert,
    });
    controls[&f.id].feed(crate::index_list_feed::Event::Overflow);
    pause_until("directory update did not finish", || {
        controls[&f.id].snapshot_stats().overflowed
    });
    assert!(reads.take().is_empty());
    assert_eq!(
        [
            pause_list_file(t.path(), &image),
            pause_list_file(t.path(), &other_image)
        ],
        before_list
    );
    assert_eq!(
        [
            data.meta.get(&root_key(&image)).unwrap(),
            data.meta.get(&root_key(&other_image)).unwrap()
        ],
        before_meta
    );
    assert_eq!(
        [
            list_mark(t.path(), &f.path),
            list_mark(t.path(), &neighbor.path)
        ],
        before_marks
    );
    assert_eq!(data.fts.searcher().num_docs(), before_docs);
    assert!(has_doc(&data, &root_key(&image)) && has_doc(&data, &root_key(&other_image)));
    let after_stats = controls[&f.id].snapshot_stats();
    assert_eq!(
        (after_stats.ingested_ok, after_stats.ingested_failed),
        (before_stats.ingested_ok, before_stats.ingested_failed)
    );
    let current = runtime.shared.state.lock().unwrap();
    let current_workers = current.place_router.workers_for_test();
    for favorite in [&f, &neighbor] {
        assert!(Arc::ptr_eq(
            &workers[&root_key(&favorite.path)],
            &current_workers[&root_key(&favorite.path)]
        ));
        assert!(controls[&favorite.id].same_instance(&current.controls[&favorite.id]));
    }
    drop(current);
    settings_closed(data, runtime);
}

#[test]
fn paused_runtime_reflects_single_file_changes_without_reading_or_updating_index() {
    let t = tempfile::tempdir().unwrap();
    let f = favorite(901, t.path().join("photos"), true);
    let modified = f.path.join("modified.png");
    let removed = f.path.join("removed.png");
    let added = f.path.join("added.png");
    reconfiguration_png(&modified);
    reconfiguration_png(&removed);
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), Configuration::new(&[f.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&f.path]);
    let before = data.meta.get(&root_key(&modified)).unwrap().unwrap();
    data.gate.set_paused(true);
    let reads = ReconfigurationReads::new(&f.path);
    reconfiguration_png(&added);
    let size = pause_grow_png(&modified);
    std::fs::remove_file(&removed).unwrap();
    for path in [&added, &modified, &removed] {
        pause_recheck(&runtime, path);
    }
    pause_until(
        "paused inventory did not accept single-file changes",
        || {
            pause_list_file(t.path(), &added).is_some()
                && pause_list_file(t.path(), &modified).is_some_and(|row| row.sig_size == size)
                && pause_list_file(t.path(), &removed).is_none()
        },
    );
    assert!(reads.take().is_empty());
    assert!(data.meta.get(&root_key(&added)).unwrap().is_none());
    assert_eq!(
        data.meta
            .get(&root_key(&modified))
            .unwrap()
            .unwrap()
            .file_size,
        before.file_size
    );
    assert!(has_doc(&data, &root_key(&removed)));
    assert!(list_mark(t.path(), &f.path).is_some());
    data.gate.set_paused(false);
    pause_until("resumed index did not converge", || {
        has_doc(&data, &root_key(&added))
            && !has_doc(&data, &root_key(&removed))
            && data
                .meta
                .get(&root_key(&modified))
                .unwrap()
                .is_some_and(|row| row.file_size == size)
    });
    assert!(reads.take().is_empty());
    settings_closed(data, runtime);
}

#[test]
fn paused_runtime_queues_added_folder_and_reads_only_that_subtree_after_resume() {
    let t = tempfile::tempdir().unwrap();
    let f = favorite(902, t.path().join("photos"), true);
    reconfiguration_png(&f.path.join("old.png"));
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), Configuration::new(&[f.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&f.path]);
    data.gate.set_paused(true);
    let reads = ReconfigurationReads::new(&f.path);
    // Build outside the watched root, then use the real recursive watch's
    // single directory-add notice rather than relying on per-file notices.
    let incoming = t.path().join("incoming");
    reconfiguration_png(&incoming.join("deep/inside.png"));
    let folder = f.path.join("added");
    std::fs::rename(&incoming, &folder).unwrap();
    pause_until("directory notice was not accepted while paused", || {
        list_mark(t.path(), &f.path).is_none()
    });
    let image = folder.join("deep/inside.png");
    assert!(!reconfiguration_list_has(t.path(), &image));
    assert!(!has_doc(&data, &root_key(&image)));
    assert!(reads.take().is_empty());
    data.gate.set_paused(false);
    pause_until("resumed folder did not reach inventory and index", || {
        reconfiguration_list_has(t.path(), &image)
            && has_doc(&data, &root_key(&image))
            && list_mark(t.path(), &f.path).is_some()
    });
    let mut actual = reads.take();
    actual.sort();
    let mut expected = vec![root_key(&folder), root_key(&folder.join("deep"))];
    expected.sort();
    assert_eq!(actual, expected);
    settings_closed(data, runtime);
}

fn paused_runtime_stop_and_restart(folder: bool) {
    let t = tempfile::tempdir().unwrap();
    let f = favorite(903, t.path().join("photos"), true);
    let modified = f.path.join("old.png");
    let removed = f.path.join("removed.png");
    let rename_from = f.path.join("before.png");
    let renamed = f.path.join("after.png");
    reconfiguration_png(&modified);
    if !folder {
        reconfiguration_png(&removed);
        reconfiguration_png(&rename_from);
    }
    let mut config = Configuration::new(&[f.clone()], vec![]);
    config.skip_offline_change_scan = true;
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), config.clone()).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&f.path]);
    data.gate.set_paused(true);
    let added = if folder {
        f.path.join("new/inside.png")
    } else {
        f.path.join("new.png")
    };
    let mut changed_size = None;
    if folder {
        let incoming = t.path().join("incoming");
        reconfiguration_png(&incoming.join("inside.png"));
        std::fs::rename(&incoming, f.path.join("new")).unwrap();
        pause_until("paused folder was not queued", || {
            list_mark(t.path(), &f.path).is_none()
        });
    } else {
        reconfiguration_png(&added);
        pause_recheck(&runtime, &added);
        let size = pause_grow_png(&modified);
        changed_size = Some(size);
        std::fs::remove_file(&removed).unwrap();
        std::fs::rename(&rename_from, &renamed).unwrap();
        pause_recheck(&runtime, &modified);
        pause_recheck(&runtime, &removed);
        pause_recheck(&runtime, &rename_from);
        pause_recheck(&runtime, &renamed);
        pause_until("paused file changes were not reflected", || {
            reconfiguration_list_has(t.path(), &added)
                && pause_list_file(t.path(), &modified).is_some_and(|row| row.sig_size == size)
                && pause_list_file(t.path(), &removed).is_none()
                && pause_list_file(t.path(), &rename_from).is_none()
                && pause_list_file(t.path(), &renamed).is_some()
        });
        assert!(list_mark(t.path(), &f.path).is_some());
        assert!(has_doc(&data, &root_key(&removed)));
        assert!(has_doc(&data, &root_key(&rename_from)));
        assert!(!has_doc(&data, &root_key(&renamed)));
        assert_ne!(
            data.meta
                .get(&root_key(&modified))
                .unwrap()
                .unwrap()
                .file_size,
            size
        );
    }
    assert!(!has_doc(&data, &root_key(&added)));
    settings_closed(data, runtime);
    let reads = ReconfigurationReads::new(&f.path);
    let next = stores(t.path());
    let restarted = Runtime::start(next.clone(), config).unwrap();
    reconfiguration_complete(&restarted, t.path(), &[&f.path]);
    pause_until("restart index did not catch up", || {
        has_doc(&next, &root_key(&added))
            && changed_size.is_none_or(|size| {
                !has_doc(&next, &root_key(&removed))
                    && !has_doc(&next, &root_key(&rename_from))
                    && has_doc(&next, &root_key(&renamed))
                    && next
                        .meta
                        .get(&root_key(&modified))
                        .unwrap()
                        .is_some_and(|row| row.file_size == size)
            })
    });
    let observed = reads.take();
    if folder {
        assert_eq!(
            observed
                .iter()
                .filter(|key| **key == root_key(&f.path))
                .count(),
            1
        );
        assert_eq!(
            observed
                .iter()
                .filter(|key| **key == root_key(&f.path.join("new")))
                .count(),
            1
        );
        assert_eq!(observed.len(), 2);
    } else {
        assert!(observed.is_empty());
    }
    settings_closed(next, restarted);
}
#[test]
fn paused_file_changes_survive_shutdown_and_skip_restart_without_walking() {
    paused_runtime_stop_and_restart(false);
}
#[test]
fn paused_removal_keeps_index_rows_when_the_place_disappears_before_resume() {
    let t = tempfile::tempdir().unwrap();
    let f = favorite(907, t.path().join("photos"), true);
    let image = f.path.join("removed.png");
    reconfiguration_png(&image);
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), Configuration::new(&[f.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&f.path]);
    data.gate.set_paused(true);
    let control = runtime.shared.state.lock().unwrap().controls[&f.id].clone();
    assert!(!control.snapshot_stats().overflowed);
    std::fs::remove_file(&image).unwrap();
    pause_recheck(&runtime, &image);
    pause_until("paused deletion was not reflected in the inventory", || {
        pause_list_file(t.path(), &image).is_none()
    });
    assert!(has_doc(&data, &root_key(&image)));
    // The deletion remains in the receiver while ingestion is paused. Use the
    // existing feed mouth to put an ordered completion witness behind it;
    // this does not ask the place worker for a new full walk.
    control.feed(crate::index_list_feed::Event::FolderChange {
        path: image.clone(),
        kind: crate::search_watcher::ChangeKind::Remove,
        range: crate::metadata_ownership::OwnedRange {
            root: root_key(&image),
            exclusions: vec![],
        },
    });
    control.feed(crate::index_list_feed::Event::Overflow);
    std::fs::rename(&f.path, t.path().join("offline")).unwrap();
    data.gate.set_paused(false);
    pause_until("queued deletion did not finish after resume", || {
        control.snapshot_stats().overflowed
    });
    assert!(data.meta.get(&root_key(&image)).unwrap().is_some());
    assert!(has_doc(&data, &root_key(&image)));
    settings_closed(data, runtime);
}

#[test]
fn paused_folder_work_survives_shutdown_and_forces_one_full_on_skip_restart() {
    paused_runtime_stop_and_restart(true);
}

#[test]
fn pausing_mid_walk_finishes_one_folder_keeps_single_changes_and_resumes_without_restarts() {
    let t = tempfile::tempdir().unwrap();
    let f = favorite(904, t.path().join("photos"), true);
    let direct = f.path.join("direct.png");
    reconfiguration_png(&direct);
    reconfiguration_png(&f.path.join("a/a.png"));
    reconfiguration_png(&f.path.join("b/b.png"));
    let (entered, reading) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let paths = Arc::new(Mutex::new(Vec::new()));
    let observed = paths.clone();
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    crate::search_walker::set_read_dir_hook(
        &f.path,
        Arc::new(move |path| {
            observed.lock().unwrap().push(root_key(path));
            if once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        }),
    );
    let reads = ReconfigurationReads {
        root: f.path.clone(),
        paths,
    };
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), Configuration::new(&[f.clone()], vec![])).unwrap();
    reading.recv_timeout(Duration::from_secs(60)).unwrap();
    data.gate.set_paused(true);
    release.send(()).unwrap();
    pause_until("in-progress root folder did not finish", || {
        reconfiguration_list_has(t.path(), &direct)
    });
    assert_eq!(*reads.paths.lock().unwrap(), vec![root_key(&f.path)]);
    let size = pause_grow_png(&direct);
    pause_recheck(&runtime, &direct);
    pause_until("single-file update did not pass paused traversal", || {
        pause_list_file(t.path(), &direct).is_some_and(|row| row.sig_size == size)
    });
    assert_eq!(*reads.paths.lock().unwrap(), vec![root_key(&f.path)]);
    assert!(list_mark(t.path(), &f.path).is_none());
    data.gate.set_paused(false);
    reconfiguration_complete(&runtime, t.path(), &[&f.path]);
    let mut actual = reads.take();
    actual.sort();
    let mut expected = vec![
        root_key(&f.path),
        root_key(&f.path.join("a")),
        root_key(&f.path.join("b")),
    ];
    expected.sort();
    assert_eq!(actual, expected);
    assert!(has_doc(&data, &root_key(&direct)));
    settings_closed(data, runtime);
}

#[test]
fn paused_runtime_accepts_settings_and_full_check_and_can_shutdown() {
    let t = tempfile::tempdir().unwrap();
    let f = favorite(905, t.path().join("photos"), true);
    let inner = favorite(906, f.path.join("inner"), true);
    reconfiguration_png(&f.path.join("image.png"));
    // Create the physical folder before monitoring so this checks a settings
    // addition, not a directory notification's separate partial walk.
    reconfiguration_png(&inner.path.join("inner.png"));
    let data = stores(t.path());
    let runtime = Runtime::start(data.clone(), Configuration::new(&[f.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&f.path]);
    data.gate.set_paused(true);
    let reads = ReconfigurationReads::new(&f.path);
    runtime.submit(Configuration::new(&[f.clone(), inner], vec![]));
    settled(&runtime);
    runtime.request_full_check();
    runtime.wait_full_check_dispatched_for_test();
    pause_until("paused settings did not queue its full check", || {
        list_mark(t.path(), &f.path).is_none()
    });
    assert!(reads.take().is_empty());
    settings_closed(data, runtime);
    assert!(list_mark(t.path(), &f.path).is_none());
}
