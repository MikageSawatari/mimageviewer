use super::*;
use crate::app::{App, DetachedSource, ShownViewportOutput};

fn f12_frame(app: &mut App, ctx: &egui::Context) -> egui::FullOutput {
    let mut raw = egui::RawInput {
        focused: true,
        events: vec![egui::Event::Key {
            key: egui::Key::F12,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .focused = Some(true);
    ctx.run_ui(raw, |ui| app.render_fullscreen_viewport(ui))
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
    let _keys = crate::key_input::lock_test_input();
    for already_shown in [false, true] {
        for detached in [false, true] {
            let ctx = egui::Context::default();
            let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.settings.video_in_window_mode = false;
            if detached {
                app.toggle_detached_viewer_mode();
            }
            let old = app.proposed_shown_viewport_output();
            if already_shown {
                ctx.run_ui(Default::default(), |ui| app.render_fullscreen_viewport(ui))
                    .drop_without_applying_deltas();
                assert!(app.fs_viewport_output.unwrap().same_output(&old));
            }
            let output = f12_frame(&mut app, &ctx);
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
            let output = ctx.run_ui(Default::default(), |ui| app.render_fullscreen_viewport(ui));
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
}

#[test]
fn t4_initial_claim_survives_destination_change_until_exact_hide() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    let old = app.proposed_shown_viewport_output();
    app.claim_shown_viewport_output(old);
    app.begin_active_detached_session(1165, DetachedSource::Image);
    assert!(app.fs_viewport_output.unwrap().same_output(&old));
    let output = ctx.run_ui(Default::default(), |_| {
        app.hide_current_fullscreen_viewport_for_recreate(&ctx, 0)
    });
    assert!(hidden(&output, old.viewport_id()));
    assert!(!hidden(
        &output,
        App::detached_image_window_viewport_id(1165)
    ));
    assert!(app.fs_viewport_output.is_none());
    output.drop_without_applying_deltas();
}

#[test]
fn t9_failed_switch_cleanup_uses_saved_output_id_and_hwnd() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.set_detached_window_host_for_test(1165, 0x1165);
    app.set_detached_window_host_for_test(1170, 0x1170);
    let old = ShownViewportOutput::Detached { window_id: 1165 };
    app.fs_viewport_output = Some(old);
    let generation = app.fs_viewport_generation;
    let output = ctx.run_ui(Default::default(), |_| {
        app.hide_current_fullscreen_viewport_for_recreate(&ctx, 0)
    });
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
}

#[test]
fn t10_embedded_hide_leaves_unowned_detached_output_untouched() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    let identity = ShownViewportOutput::Detached { window_id: 1165 };
    app.fs_viewport_output = Some(identity);
    assert!(!app.owns_shown_viewport_output());
    let output = ctx.run_ui(Default::default(), |_| {
        app.hide_embedded_still_viewport_if_shown(&ctx)
    });
    assert!(app.fs_viewport_output.unwrap().same_output(&identity));
    assert!(!hidden(&output, identity.viewport_id()));
    output.drop_without_applying_deltas();
}

#[test]
fn t11_cleanup_is_consumed_once_by_keepalive() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    let identity = app.proposed_shown_viewport_output();
    app.claim_shown_viewport_output(identity);
    assert!(app.shown_viewport_cleanup_pending());
    let output = ctx.run_ui(Default::default(), |_| {
        app.keep_fullscreen_viewport_alive(&ctx)
    });
    assert!(hidden(&output, identity.viewport_id()));
    assert!(!app.shown_viewport_cleanup_pending());
    output.drop_without_applying_deltas();
    let output = ctx.run_ui(Default::default(), |_| {
        app.keep_fullscreen_viewport_alive(&ctx)
    });
    assert!(!hidden(&output, identity.viewport_id()));
    assert!(app.fs_viewport_output.is_none());
    output.drop_without_applying_deltas();
}

#[test]
fn t11_real_close_before_or_after_keepalive_requests_zero_or_one_cleanup_frame() {
    for close_after_keepalive in [false, true] {
        let ctx = egui::Context::default();
        let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.settings.video_in_window_mode = false;
        ctx.run_ui(Default::default(), |ui| app.render_fullscreen_viewport(ui))
            .drop_without_applying_deltas();
        let identity = app
            .fs_viewport_output
            .expect("real render begins output management");
        assert!(matches!(identity, ShownViewportOutput::Standalone { .. }));
        if close_after_keepalive {
            ctx.run_ui(Default::default(), |_| {
                app.keep_fullscreen_viewport_alive(&ctx)
            })
            .drop_without_applying_deltas();
            assert!(app.fullscreen_idx.is_some());
        }
        app.close_fullscreen_to_completion(&ctx).unwrap();
        assert!(app.fullscreen_idx.is_none());
        if !close_after_keepalive {
            let output = ctx.run_ui(Default::default(), |_| {
                app.keep_fullscreen_viewport_alive(&ctx)
            });
            assert!(hidden(&output, identity.viewport_id()));
            output.drop_without_applying_deltas();
        }
        // This is the product root-tail predicate, after the same close/keep-alive ordering.
        let first_tail = app.fs_viewport_cleanup_pending(None);
        assert_eq!(first_tail, close_after_keepalive);
        ctx.run_ui(Default::default(), |_| {
            app.keep_fullscreen_viewport_alive(&ctx)
        })
        .drop_without_applying_deltas();
        let second_tail = app.fs_viewport_cleanup_pending(None);
        assert!(!second_tail);
        assert_eq!(
            usize::from(first_tail) + usize::from(second_tail),
            usize::from(close_after_keepalive)
        );
        assert!(app.fs_viewport_output.is_none());
    }
}
