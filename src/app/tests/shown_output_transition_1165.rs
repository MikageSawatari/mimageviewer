use super::*;

#[test]
fn t9_precommit_video_host_failure_retires_its_actual_output_without_hidden_recreation() {
    std::thread::spawn(|| {
        let mut app = phase_c_support::setup_app();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024.0, 768.0),
                )),
                ..Default::default()
            };
            input.viewports.entry(viewport.ids.parent).or_default();
            input.viewports.entry(viewport.ids.this).or_default().parent =
                Some(viewport.ids.parent);
            crate::test_ui::headless_paint_output(
                ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui)),
            )
            .drop_without_applying_deltas();
        });
        app.items.push(GridItem::Video(PathBuf::from(
            "C:/clips/precommit-1165.mp4",
        )));
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        let window_id = 0xD370;
        app.set_detached_window_binding_for_test(Some(window_id));
        app.ensure_detached_window_runtime_placement(window_id, "test_precommit_video_host");
        let request_id = begin_test_detached_host_wait(&mut app);
        assert!(app.active_detached_session.is_none());
        assert!(app.viewer_session_is_detached_or_switching());
        // The regular producer creates/manages the host before native placement commits.
        let output = crate::test_ui::headless_paint_output(
            ctx.run_ui(Default::default(), |ui| app.render_fullscreen_viewport(ui)),
        );
        let shown = app.fs_viewport_output.expect("precommit host is managed");
        assert!(
            matches!(shown, ShownViewportOutput::Detached { window_id: id } if id == window_id)
        );
        assert!(app.active_detached_session.is_none());
        output.drop_without_applying_deltas();
        app.set_detached_window_host_for_test(window_id, 0x1165);
        app.video_presentation_transition
            .dispatch(PresentationTransitionEvent::NativeFailed { request_id });
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
            app.execute_video_presentation_transition_effects_owned(&ctx);
        }));
        assert!(
            app.fs_viewport_output.is_none(),
            "DestroyHost releases even a precommit output without an active session"
        );
        assert_eq!(app.detached_window_hwnd_raw_for_window_id(window_id), 0);
        output.drop_without_applying_deltas();
        app.fullscreen_idx = None;
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
            app.keep_fullscreen_viewport_alive(&ctx)
        }));
        assert!(app.fs_viewport_output.is_none());
        assert!(
            !output
                .viewport_output
                .get(&shown.viewport_id())
                .is_some_and(|viewport| {
                    viewport
                        .commands
                        .iter()
                        .any(|cmd| matches!(cmd, egui::ViewportCommand::Visible(false)))
                }),
            "retirement must not be followed by a hidden host recreation"
        );
        output.drop_without_applying_deltas();
    })
    .join()
    .unwrap();
}
