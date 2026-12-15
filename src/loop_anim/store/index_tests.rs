use super::*;

#[test]
fn loop_anim_index_worker_reloads_recipe_keys_after_publication_and_invalidation() {
    let data = tempfile::tempdir().unwrap();
    let first = data.path().join("first.mp4");
    let second = data.path().join("second.gif");
    save_recipe(
        data.path(),
        &first,
        &test_recipe(test_doc(&data.path().join("material.png"))),
    )
    .unwrap();
    let mut index = LoopAnimIndex::default();
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !index.loaded {
        assert!(index.poll(data.path(), &ctx).is_none());
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let first_key = crate::adjustment_db::normalize_path(&first);
    let second_key = crate::adjustment_db::normalize_path(&second);
    assert!(index.contains_or_unloaded(&first_key));
    assert!(!index.contains_or_unloaded(&second_key));
    save_recipe(
        data.path(),
        &second,
        &test_recipe(test_doc(&data.path().join("material.png"))),
    )
    .unwrap();
    index.mark_stale();
    assert!(!index.contains_or_unloaded(&second_key));
    while !index.contains_or_unloaded(&second_key) {
        assert!(index.poll(data.path(), &ctx).is_none());
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(index.contains_or_unloaded(&first_key));
}

#[test]
fn loop_anim_index_delayed_old_results_never_replace_latest_or_failed_snapshot() {
    let mut index = LoopAnimIndex::default();
    assert!(index.contains_or_unloaded("anything"));
    index.reload = IndexReloadState::Loading;
    index.generation = 2;
    index
        .tx
        .send((2, Ok(HashSet::from(["new".into()]))))
        .unwrap();
    index
        .tx
        .send((1, Ok(HashSet::from(["old".into()]))))
        .unwrap();
    while let Ok((generation, result)) = index.rx.try_recv() {
        assert!(index.apply(generation, result).is_none());
    }
    assert!(index.contains_or_unloaded("new"));
    assert!(!index.contains_or_unloaded("old"));
    index.generation = 3;
    index.reload = IndexReloadState::Loading;
    assert_eq!(
        index.apply(3, Err("read failed".into())),
        Some("read failed".into())
    );
    assert!(index.contains_or_unloaded("new"));
    assert!(!index.contains_or_unloaded("absent"));
}

#[test]
fn loop_anim_index_read_failure_preserves_keys_notifies_once_and_does_not_retry() {
    let data = tempfile::tempdir().unwrap();
    let database = data.path().join("loop_animation.db");
    let corrupt_bytes = b"not a SQLite database";
    std::fs::write(&database, corrupt_bytes).unwrap();
    let ctx = egui::Context::default();
    let mut index = LoopAnimIndex::default();
    index.set_keys_for_test(HashSet::from(["preserved".into()]));

    // Run the exact read job inline to avoid scheduling/timing dependencies in this test.
    let mut job = None;
    index.request_reload_with(data.path().to_owned(), ctx.clone(), |worker| {
        job = Some(worker);
        Ok(())
    });
    job.unwrap()();
    let generation = index.generation;
    let error = index
        .poll(data.path(), &ctx)
        .expect("read failure must notify");
    assert!(!error.is_empty());
    assert!(index.contains_or_unloaded("preserved"));
    assert!(!index.contains_or_unloaded("absent"));
    assert_eq!(std::fs::read(database).unwrap(), corrupt_bytes);

    // Even a duplicate failure/success cannot notify again or replace this generation's outcome.
    index
        .tx
        .send((generation, Err("duplicate failure".into())))
        .unwrap();
    index
        .tx
        .send((generation, Ok(HashSet::from(["duplicate".into()]))))
        .unwrap();
    for _ in 0..3 {
        assert!(index.poll(data.path(), &ctx).is_none());
        assert_eq!(
            index.generation, generation,
            "failure must not trigger a retry"
        );
    }
    assert!(index.contains_or_unloaded("preserved"));
    assert!(!index.contains_or_unloaded("duplicate"));
}

#[test]
fn loop_anim_index_stale_generation_failure_is_suppressed_before_and_after_latest() {
    let data = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut index = LoopAnimIndex::default();
    index.set_keys_for_test(HashSet::from(["preserved".into()]));
    index.request_reload_with(data.path().to_owned(), ctx.clone(), |_| Ok(()));
    let old_generation = index.generation;
    index.request_reload_with(data.path().to_owned(), ctx.clone(), |_| Ok(()));
    let latest_generation = index.generation;
    index
        .tx
        .send((old_generation, Err("old read failure".into())))
        .unwrap();
    index
        .tx
        .send((latest_generation, Ok(HashSet::from(["latest".into()]))))
        .unwrap();
    index
        .tx
        .send((old_generation, Err("late old read failure".into())))
        .unwrap();
    assert!(index.poll(data.path(), &ctx).is_none());
    assert!(index.contains_or_unloaded("latest"));
    assert!(!index.contains_or_unloaded("preserved"));
    assert_eq!(index.generation, latest_generation);
}

#[test]
fn loop_anim_index_injected_worker_start_failure_notifies_latest_only_once() {
    let data = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut index = LoopAnimIndex::default();
    index.set_keys_for_test(HashSet::from(["preserved".into()]));
    index.fail_worker_start_for_test("old spawn failure");
    index.fail_worker_start_for_test("latest spawn failure");
    let generation = index.generation;
    let error = index
        .poll(data.path(), &ctx)
        .expect("spawn failure must notify");
    assert!(error.contains("worker could not start"));
    assert!(error.contains("latest spawn failure"));
    assert!(!error.contains("old spawn failure"));
    assert!(index.contains_or_unloaded("preserved"));
    assert!(!index.contains_or_unloaded("absent"));
    assert!(index.poll(data.path(), &ctx).is_none());
    assert_eq!(index.generation, generation, "spawn failure must not retry");

    // A newer successful reload suppresses an unconsumed failure from the preceding request.
    index.fail_worker_start_for_test("superseded spawn failure");
    index.request_reload_with(data.path().to_owned(), ctx.clone(), |_| Ok(()));
    index
        .tx
        .send((index.generation, Ok(HashSet::from(["latest".into()]))))
        .unwrap();
    assert!(index.poll(data.path(), &ctx).is_none());
    assert!(index.contains_or_unloaded("latest"));
}
