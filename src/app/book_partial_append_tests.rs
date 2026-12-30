use super::*;

#[test]
fn partial_append_failure_reloads_published_loop_recipe_index() {
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("books");
    app.settings.book_root = Some(root.clone());
    let source = app.tmp.path().join("first.mp4");
    std::fs::write(&source, b"first video bytes").unwrap();
    let data = crate::data_dir::get();
    crate::loop_anim::store::save_recipe(
        &data,
        &source,
        &crate::loop_anim::store::test_recipe(crate::loop_anim::store::test_doc(&source)),
    )
    .unwrap();
    app.loop_anim_index.set_keys_for_test(Default::default());
    app.loop_anim_index_stale = false;
    let generation = app.loop_anim_index.generation_for_test();
    let ctx = egui::Context::default();
    let missing = app.tmp.path().join("missing.mp4");
    app.start_book_append_to_named(
        &ctx,
        "target".into(),
        crate::books::pages_without_origin(vec![
            crate::books::BookPageSource::File {
                src: source,
                original_name: "first.mp4".into(),
            },
            crate::books::BookPageSource::File {
                src: missing,
                original_name: "missing.mp4".into(),
            },
        ]),
        0,
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.book_op_pending.is_some() {
        app.poll_book_op_pending(&ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .is_some_and(|toast| toast.0.contains("失敗"))
    );
    let output = root.join("target/0001_first.mp4");
    assert_eq!(std::fs::read(&output).unwrap(), b"first video bytes");
    assert!(!root.join("target/0002_missing.mp4").exists());
    let key = crate::adjustment_db::normalize_path(&output);
    assert!(!app.loop_anim_index.contains_or_unloaded(&key));
    assert!(app.loop_anim_index_stale);
    app.poll_loop_anim_index(&ctx);
    assert_eq!(app.loop_anim_index.generation_for_test(), generation + 1);
    while !app.loop_anim_index.contains_or_unloaded(&key) {
        app.poll_loop_anim_index(&ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
}
