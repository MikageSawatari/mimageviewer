use super::*;
use crate::app::{App, DetachedSource, ShownViewportOutput};

/// Exercise real child registrations. An embedded egui Window has no child command sink.
fn viewport_context() -> (
    egui::Context,
    std::rc::Rc<std::cell::RefCell<Vec<egui::Event>>>,
) {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    install_fs_navigator_input_tracking(&ctx);
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let injected = events.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let mut raw = egui::RawInput {
            viewport_id: viewport.ids.this,
            focused: true,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1024.0, 768.0),
            )),
            events: std::mem::take(&mut *injected.borrow_mut()),
            ..Default::default()
        };
        raw.viewports.entry(viewport.ids.parent).or_default();
        raw.viewports.entry(viewport.ids.this).or_default().parent = Some(viewport.ids.parent);
        raw.viewports.entry(viewport.ids.this).or_default().focused = Some(true);
        crate::test_ui::headless_paint_output(ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)))
            .drop_without_applying_deltas();
    });
    (ctx, events)
}

// The renderer is thread-local. Isolate it from tests that intentionally use embedded viewports.
fn with_viewports(test: impl FnOnce() + Send + 'static) {
    std::thread::spawn(test).join().unwrap();
}

fn f12_frame(
    app: &mut App,
    ctx: &egui::Context,
    child_events: &std::cell::RefCell<Vec<egui::Event>>,
) -> egui::FullOutput {
    *child_events.borrow_mut() = vec![egui::Event::Key {
        key: egui::Key::F12,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }];
    let mut raw = egui::RawInput {
        focused: true,
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .focused = Some(true);
    crate::test_ui::headless_paint_output(ctx.run_ui(raw, |ui| app.render_fullscreen_viewport(ui)))
}

fn hidden(output: &egui::FullOutput, id: egui::ViewportId) -> bool {
    output.viewport_output.get(&id).is_some_and(|viewport| {
        viewport
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::ViewportCommand::Visible(false)))
    })
}

#[test]
fn t4_rendered_f12_first_and_existing_outputs() {
    with_viewports(|| {
        let _keys = crate::key_input::lock_test_input();
        for already_shown in [false, true] {
            for detached in [false, true] {
                let (ctx, child_events) = viewport_context();
                let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
                app.viewer_presentation = ViewerPresentation::Fullscreen;
                app.settings.video_in_window_mode = false;
                if detached {
                    app.toggle_detached_viewer_mode();
                }
                let old = app.proposed_shown_viewport_output();
                if already_shown {
                    crate::test_ui::headless_paint_output(
                        ctx.run_ui(Default::default(), |ui| app.render_fullscreen_viewport(ui)),
                    )
                    .drop_without_applying_deltas();
                    assert!(app.fs_viewport_output.unwrap().same_output(&old));
                }
                let output = f12_frame(&mut app, &ctx, &child_events);
                assert_eq!(app.viewer_session_is_detached(), !detached);
                if detached {
                    assert!(
                        app.fs_viewport_output.is_none(),
                        "retired output cannot be published at render completion"
                    );
                } else {
                    assert!(
                        app.fs_viewport_output.unwrap().same_output(&old),
                        "first visible standalone remains owned until hide"
                    );
                }
                output.drop_without_applying_deltas();
                let output = crate::test_ui::headless_paint_output(
                    ctx.run_ui(Default::default(), |ui| app.render_fullscreen_viewport(ui)),
                );
                let next = app.fs_viewport_output.expect("next output is managed");
                assert!(!next.same_output(&old));
                if detached {
                    assert!(matches!(next, ShownViewportOutput::Standalone { .. }));
                    assert!(!hidden(&output, old.viewport_id()));
                } else {
                    assert!(matches!(next, ShownViewportOutput::Detached { .. }));
                    assert!(hidden(&output, old.viewport_id()));
                    assert!(!hidden(&output, next.viewport_id()));
                }
                output.drop_without_applying_deltas();
            }
        }
    });
}

#[test]
fn t4_initial_claim_survives_destination_change_until_exact_hide() {
    with_viewports(|| {
        let mut app = crate::app::setup_app_for_test();
        let (ctx, _child_events) = viewport_context();
        let old = app.proposed_shown_viewport_output();
        app.claim_shown_viewport_output(old);
        app.begin_active_detached_session(1165, DetachedSource::Image);
        assert!(app.fs_viewport_output.unwrap().same_output(&old));
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
            app.hide_current_fullscreen_viewport_for_recreate(&ctx, 0)
        }));
        assert!(hidden(&output, old.viewport_id()));
        assert!(!hidden(
            &output,
            App::detached_image_window_viewport_id(1165)
        ));
        assert!(app.fs_viewport_output.is_none());
        output.drop_without_applying_deltas();
    });
}

#[test]
fn t9_failed_switch_cleanup_uses_saved_output_id_and_hwnd() {
    with_viewports(|| {
        let mut app = crate::app::setup_app_for_test();
        let (ctx, _child_events) = viewport_context();
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.set_detached_window_host_for_test(1165, 0x1165);
        app.set_detached_window_host_for_test(1170, 0x1170);
        let old = ShownViewportOutput::Detached { window_id: 1165 };
        app.fs_viewport_output = Some(old);
        let generation = app.fs_viewport_generation;
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
            app.hide_current_fullscreen_viewport_for_recreate(&ctx, 0)
        }));
        assert!(hidden(&output, old.viewport_id()));
        assert!(!hidden(
            &output,
            App::detached_image_window_viewport_id(1170)
        ));
        assert_eq!(app.detached_window_hwnd_raw_for_window_id(1165), 0);
        assert_eq!(app.detached_window_hwnd_raw_for_window_id(1170), 0x1170);
        assert_eq!(app.fs_viewport_generation, generation);
        assert!(app.fs_viewport_output.is_none());
        output.drop_without_applying_deltas();
    });
}

#[test]
fn t10_embedded_hide_leaves_unowned_detached_output_untouched() {
    with_viewports(|| {
        let mut app = crate::app::setup_app_for_test();
        let (ctx, _child_events) = viewport_context();
        let identity = ShownViewportOutput::Detached { window_id: 1165 };
        app.fs_viewport_output = Some(identity);
        assert!(!app.owns_shown_viewport_output());
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
            app.hide_embedded_still_viewport_if_shown(&ctx)
        }));
        assert!(app.fs_viewport_output.unwrap().same_output(&identity));
        assert!(!hidden(&output, identity.viewport_id()));
        output.drop_without_applying_deltas();
    });
}

#[test]
fn t11_cleanup_is_consumed_once_by_keepalive() {
    with_viewports(|| {
        let mut app = crate::app::setup_app_for_test();
        let (ctx, _child_events) = viewport_context();
        let identity = app.proposed_shown_viewport_output();
        app.claim_shown_viewport_output(identity);
        assert!(app.shown_viewport_cleanup_pending());
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
            app.keep_fullscreen_viewport_alive(&ctx)
        }));
        assert!(hidden(&output, identity.viewport_id()));
        assert!(!app.shown_viewport_cleanup_pending());
        output.drop_without_applying_deltas();
        let output = crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
            app.keep_fullscreen_viewport_alive(&ctx)
        }));
        assert!(!hidden(&output, identity.viewport_id()));
        assert!(app.fs_viewport_output.is_none());
        output.drop_without_applying_deltas();
    });
}

#[test]
fn t11_real_close_before_or_after_keepalive_requests_zero_or_one_cleanup_frame() {
    with_viewports(|| {
        for close_after_keepalive in [false, true] {
            let (ctx, _child_events) = viewport_context();
            let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.settings.video_in_window_mode = false;
            crate::test_ui::headless_paint_output(
                ctx.run_ui(Default::default(), |ui| app.render_fullscreen_viewport(ui)),
            )
            .drop_without_applying_deltas();
            let identity = app
                .fs_viewport_output
                .expect("real render begins output management");
            assert!(matches!(identity, ShownViewportOutput::Standalone { .. }));
            if close_after_keepalive {
                crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
                    app.keep_fullscreen_viewport_alive(&ctx)
                }))
                .drop_without_applying_deltas();
                assert!(app.fullscreen_idx.is_some());
            }
            app.close_fullscreen_to_completion(&ctx).unwrap();
            assert!(app.fullscreen_idx.is_none());
            if !close_after_keepalive {
                let output =
                    crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
                        app.keep_fullscreen_viewport_alive(&ctx)
                    }));
                assert!(hidden(&output, identity.viewport_id()));
                output.drop_without_applying_deltas();
            }
            // This is the product root-tail predicate, after the same close/keep-alive ordering.
            let first_tail = app.fs_viewport_cleanup_pending(None);
            assert_eq!(first_tail, close_after_keepalive);
            crate::test_ui::headless_paint_output(ctx.run_ui(Default::default(), |_| {
                app.keep_fullscreen_viewport_alive(&ctx)
            }))
            .drop_without_applying_deltas();
            let second_tail = app.fs_viewport_cleanup_pending(None);
            assert!(!second_tail);
            assert_eq!(
                usize::from(first_tail) + usize::from(second_tail),
                usize::from(close_after_keepalive)
            );
            assert!(app.fs_viewport_output.is_none());
        }
    });
}
