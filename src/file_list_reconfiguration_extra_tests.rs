// Included inside metadata_reconfiguration::tests.
#[test]
fn removing_registered_inner_below_internal_name_walks_outer_once_and_removes_inner_rows_and_mark()
{
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(481, t.path().join("photos"), true);
    let internal = outer.path.join("._work");
    let inner = favorite(482, internal.join("inner"), true);
    let normal_image = outer.path.join("normal.png");
    let inner_image = inner.path.join("inside.png");
    reconfiguration_png(&normal_image);
    reconfiguration_png(&inner_image);
    let reads = ReconfigurationReads::new(&outer.path);
    let stores = stores(t.path());
    let mut runtime = Runtime::start(
        stores,
        Configuration::new(&[outer.clone(), inner.clone()], vec![]),
    )
    .unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path, &inner.path]);
    assert!(reconfiguration_list_has(t.path(), &inner_image));
    assert!(reconfiguration_list_has(t.path(), &normal_image));
    reads.take();

    runtime.submit(Configuration::new(&[outer.clone()], vec![]));
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);

    let observed = reads.take();
    assert_eq!(observed, vec![root_key(&outer.path)]);
    assert!(!observed.contains(&root_key(&inner.path)));
    assert!(!observed.contains(&root_key(&internal)));
    let db = crate::file_list_db::FileListDb::open_at(&t.path().join("file_list.db")).unwrap();
    assert!(
        db.read_range(&crate::metadata_ownership::OwnedRange {
            root: root_key(&inner.path),
            exclusions: vec![],
        })
        .unwrap()
        .is_empty()
    );
    assert!(db.walked(&inner.path).unwrap().is_none());
    assert!(db.walked(&outer.path).unwrap().is_some());
    assert!(db.contains_file(&root_key(&normal_image)).unwrap());
    runtime.shutdown();
}

fn extra_wait_for_store_release(
    writer: std::sync::Weak<crate::fts_writer_dispatcher::FtsWriterDispatcher>,
    fts: std::sync::Weak<crate::fts_index::FtsIndex>,
) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while writer.strong_count() != 0 || fts.strong_count() != 0 {
        assert!(
            Instant::now() < deadline,
            "previous writer and FTS have not closed"
        );
        std::thread::yield_now();
    }
}

fn startup_pending_change_without_owner(phase_to_block: &'static str) {
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(451, t.path().join("photos"), true);
    let inner = favorite(452, outer.path.join("link/inner"), true);
    let neighbor = favorite(453, t.path().join("neighbor"), true);
    let _boundary = ReconfigurationLinkBoundary::new(outer.path.join("link"));
    reconfiguration_png(&inner.path.join("old.png"));
    reconfiguration_png(&neighbor.path.join("neighbor.png"));
    let mut original =
        Configuration::new(&[outer.clone(), inner.clone(), neighbor.clone()], vec![]);
    original.skip_offline_change_scan = true;
    let first_stores = stores(t.path());
    let mut first = Runtime::start(first_stores.clone(), original.clone()).unwrap();
    reconfiguration_complete(
        &first,
        t.path(),
        &[&outer.path, &inner.path, &neighbor.path],
    );
    let neighbor_mark = list_mark(t.path(), &neighbor.path).unwrap();
    first.shutdown();
    let writer = Arc::downgrade(&first_stores.writer);
    let fts = Arc::downgrade(&first_stores.fts);
    drop(first);
    drop(first_stores);
    extra_wait_for_store_release(writer, fts);

    let (entered, reached) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let hook: Arc<dyn Fn(&Configuration, &'static str) + Send + Sync> =
        Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == phase_to_block {
                entered.send(()).unwrap();
                resume.recv().unwrap();
            }
        });
    let second_stores = stores(t.path());
    let mut second = Runtime::start_inner(second_stores.clone(), original, Some(hook)).unwrap();
    reached.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(second.shared.state.lock().unwrap().controls.is_empty());
    let mut saved = Configuration::new(&[outer.clone(), neighbor.clone()], vec![]);
    saved.skip_offline_change_scan = true;
    second.submit(saved.clone());
    second.signal_shutdown();
    release.send(()).unwrap();
    second.shutdown();
    assert!(list_mark(t.path(), &outer.path).is_none());
    assert_eq!(
        list_mark(t.path(), &neighbor.path),
        Some(neighbor_mark.clone())
    );
    let writer = Arc::downgrade(&second_stores.writer);
    let fts = Arc::downgrade(&second_stores.fts);
    drop(second);
    drop(second_stores);
    extra_wait_for_store_release(writer, fts);

    let added = inner.path.join("added-after-stop.png");
    reconfiguration_png(&added);
    let reads = ReconfigurationReads::new(t.path());
    let final_stores = stores(t.path());
    let mut final_runtime = Runtime::start(final_stores.clone(), saved).unwrap();
    reconfiguration_complete(&final_runtime, t.path(), &[&outer.path, &neighbor.path]);
    let folders = reads.take();
    assert_eq!(
        folders
            .iter()
            .filter(|key| **key == root_key(&outer.path))
            .count(),
        1
    );
    assert!(!folders.contains(&root_key(&neighbor.path)));
    assert_eq!(list_mark(t.path(), &neighbor.path), Some(neighbor_mark));
    assert!(reconfiguration_list_has(t.path(), &added));
    assert!(has_doc(&final_stores, &root_key(&added)));
    final_runtime.shutdown();
}

#[test]
fn startup_pending_change_without_place_owner_invalidates_previous_startup_marks() {
    startup_pending_change_without_owner("snapshot");
}

#[test]
fn shutdown_before_first_configuration_is_received_preserves_the_startup_baseline() {
    startup_pending_change_without_owner("before_snapshot");
}

#[test]
fn shutdown_wakes_reconfigure_wait_while_read_is_blocked_and_submit_stays_nonblocking() {
    struct ReleaseRead(Option<crossbeam_channel::Sender<()>>);
    impl Drop for ReleaseRead {
        fn drop(&mut self) {
            if let Some(release) = self.0.take() {
                let _ = release.send(());
            }
        }
    }
    let t = tempfile::tempdir().unwrap();
    let outer = favorite(471, t.path().join("photos"), true);
    let inner = favorite(472, outer.path.join("inner"), true);
    reconfiguration_png(&inner.path.join("image.png"));
    let stores = stores(t.path());
    let mut runtime = Runtime::start(stores, Configuration::new(&[outer.clone()], vec![])).unwrap();
    reconfiguration_complete(&runtime, t.path(), &[&outer.path]);
    let (entered, reading) = crossbeam_channel::bounded(1);
    let (release, resume) = crossbeam_channel::bounded(0);
    let read_finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finished = read_finished.clone();
    let once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    crate::search_walker::set_read_dir_hook(
        &outer.path,
        Arc::new(move |_: &std::path::Path| {
            if once.swap(false, std::sync::atomic::Ordering::SeqCst) {
                entered.send(()).unwrap();
                resume.recv().unwrap();
                finished.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }),
    );
    runtime.shared.state.lock().unwrap().place_router.request(
        crate::file_list_supervisor::Command::Walk(outer.path.clone()),
    );
    reading.recv_timeout(Duration::from_secs(60)).unwrap();
    let (waiting, at_wait) = crossbeam_channel::bounded(1);
    let (cancelled, wait_cancelled) = crossbeam_channel::bounded(1);
    *runtime.shared.gate.lock().unwrap() =
        Some(Arc::new(move |_: &Configuration, phase: &'static str| {
            if phase == "awaiting_reconfigure" {
                let _ = waiting.send(());
            }
            if phase == "reconfigure_wait_cancelled" {
                let _ = cancelled.send(());
            }
        }));
    let next = Configuration::new(&[outer.clone(), inner.clone()], vec![]);
    runtime.submit(next.clone());
    at_wait.recv_timeout(Duration::from_secs(60)).unwrap();
    let deadline = std::thread::scope(|scope| {
        let _release = ReleaseRead(Some(release));
        let (submitted, returned) = crossbeam_channel::bounded(1);
        let this = &runtime;
        scope.spawn(move || {
            this.submit(next);
            submitted.send(()).unwrap();
        });
        returned.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(runtime.shared.state.lock().unwrap().pending.is_some());
        let deadline = runtime.signal_shutdown();
        wait_cancelled
            .recv_timeout(Duration::from_secs(60))
            .unwrap();
        assert!(
            !read_finished.load(std::sync::atomic::Ordering::SeqCst),
            "wait must end before the blocked folder returns"
        );
        assert_eq!(
            runtime.shared.state.lock().unwrap().shutdown,
            Some(deadline)
        );
        deadline
    });
    runtime.shutdown();
    assert_eq!(
        runtime.shared.state.lock().unwrap().shutdown,
        Some(deadline)
    );
    crate::search_walker::clear_read_dir_hook(&outer.path);
    assert!(list_mark(t.path(), &outer.path).is_none());
}
