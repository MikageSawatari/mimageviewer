//! Output ownership at the session/build/mount boundaries (?1.1165).
use super::*;

#[test]
fn section1165_t7_building_adopt_abort_never_publishes_output() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let window_id = 116507;
    app.push_window_context_for_test(&ctx, window_id, |_| {});
    app.transition_detached_window_state(window_id, DetachedWindowState::Parked, "t7");
    app.transition_detached_window_state(window_id, DetachedWindowState::Resuming, "t7");
    let built = app.build_viewer_context("t7_aborted_resume", |viewer, _| {
        viewer.adopt_active_detached_viewport_runtime_from_passive("t7_building");
        assert!(viewer.fs_viewport_output.is_none());
        BuildOutcome::Abort("t7")
    });
    assert!(built.is_none());
    assert!(app.fs_viewport_output.is_none());
    assert!(app.locate_window_context(window_id).is_some());
}

#[test]
fn section1165_t5_handoff_adopt_preserves_passive_identity() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let a = 116501;
    let b = 116502;
    let configure = |viewer: &mut App, label: &str| {
        viewer
            .items
            .push(GridItem::Image(std::path::PathBuf::from(format!(
                "C:/pics/{label}.jpg"
            ))));
        viewer.fullscreen_idx = Some(0);
        viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
        viewer.detached_viewer_independent_active = true;
        let pixels = egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE; 2]);
        let tex = ctx.load_texture(label, pixels.clone(), egui::TextureOptions::LINEAR);
        viewer.fs_cache.insert(
            0,
            FsCacheEntry::Static {
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels: std::sync::Arc::new(pixels),
                source_dims: Some([2, 1]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
    };
    app.build_active_context_for_test(Some(a), DetachedSource::Image, |viewer| {
        configure(viewer, "a")
    });
    app.push_window_context_for_test(&ctx, b, |viewer| configure(viewer, "b"));
    app.claim_shown_viewport_output(ShownViewportOutput::Detached { window_id: a });
    for window_id in [b, a] {
        let output = ctx.run_ui(Default::default(), |ui| {
            assert!(app.activate_detached_image_window_snapshot(ui.ctx(), window_id));
        });
        for viewport in output.viewport_output.values() {
            assert!(
                !viewport
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::Visible(false))),
                "handoff must leave the passive window visible"
            );
        }
        output.drop_without_applying_deltas();
        assert!(
            matches!(app.fs_viewport_output, Some(ShownViewportOutput::Detached { window_id: actual }) if actual == window_id)
        );
        assert!(app.locate_window_context(a).is_some());
        assert!(app.locate_window_context(b).is_some());
    }
}

#[test]
fn section1165_t12_password_holdover_uses_child_mount_and_cancel() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let window_id = 116512;
    let owner =
        app.build_active_context_for_test(Some(window_id), DetachedSource::Book, |viewer| {
            viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
            viewer.pdf_password_request = Some(PdfPasswordRequest::legacy(
                std::path::PathBuf::from("child.pdf"),
            ));
        });
    app.claim_shown_viewport_output(ShownViewportOutput::Detached { window_id });
    assert_eq!(app.fullscreen_idx, None);
    assert!(!app.owns_shown_viewport_output());
    let mounted_pending = app
        .with_viewer_context(owner, |viewer| {
            assert_eq!(viewer.fullscreen_idx, None);
            assert!(viewer.shown_viewport_holdover_wanted());
            viewer
                .fs_viewport_output
                .map(|output| (output, viewer.shown_viewport_cleanup_pending()))
        })
        .unwrap();
    assert!(!mounted_pending.unwrap().1);
    assert!(!app.fs_viewport_cleanup_pending(mounted_pending));
    app.pdf_password_request = Some(PdfPasswordRequest::legacy(std::path::PathBuf::from(
        "main.pdf",
    )));
    assert!(!app.fs_viewport_cleanup_pending(mounted_pending));
    app.pdf_password_request = None;
    app.with_viewer_context(owner, |viewer| {
        viewer.begin_active_detached_session_close("t12_cancel");
        assert!(viewer.pdf_password_request.is_some());
        assert!(!viewer.shown_viewport_holdover_wanted());
        assert!(viewer.shown_viewport_cleanup_pending());
        viewer.pdf_password_request = None;
    })
    .unwrap();
    assert!(
        app.fs_viewport_cleanup_pending(mounted_pending),
        "Closing after unmount supersedes the previous holdover result"
    );
    app.retire_context(owner, "t12_cancel", |_| ()).unwrap();
    assert!(app.fs_viewport_output.is_none());
    assert_eq!(app.fullscreen_idx, None);
}

#[test]
fn section1165_t8_sessionless_retirement_releases_only_its_output() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let a = 116508;
    let b = 116509;
    let owner_a = app.push_window_context_for_test(&ctx, a, |_| {});
    app.build_active_context_for_test(Some(b), DetachedSource::Image, |_| {});
    app.claim_shown_viewport_output(ShownViewportOutput::Detached { window_id: b });
    let output = app.fs_viewport_output.unwrap();
    app.retire_context(owner_a, "t8_sessionless", |_| ())
        .unwrap();
    assert!(app.fs_viewport_output.unwrap().same_output(&output));
    assert!(app.locate_window_context(b).is_some());
}

#[test]
fn section1165_t5_always_new_rebind_resets_new_window_transients() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    for path in [r"C:/pics/a.jpg", r"C:/pics/b.jpg"] {
        app.items
            .push(GridItem::Image(std::path::PathBuf::from(path)));
    }
    let pixels = egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE; 2]);
    let tex = ctx.load_texture("t5_rebind", pixels.clone(), egui::TextureOptions::LINEAR);
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex,
            pixels: std::sync::Arc::new(pixels),
            source_dims: Some([2, 1]),
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    app.settings.detached_viewer_open_images_in_window = true;
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    let old = app.ensure_detached_viewer_window_id();
    app.begin_mounted_detached_session_for_test(old, DetachedSource::Image);
    app.claim_shown_viewport_output(ShownViewportOutput::Detached { window_id: old });
    app.fs_open_intent_from_grid = true.into();
    app.fs_prev_foreground_hwnd = 0x1165;
    app.fs_prev_focused = true;
    app.detached_viewer_focus_requested = true;
    app.fs_front_pointer = crate::ui_fullscreen::FsFrontPointerOwnership::primary_for_test();
    app.prepare_detached_image_windows_for_open(1);
    let new = app.detached_viewer_window_id().unwrap();
    assert_ne!(old, new);
    assert!(app.fs_viewport_output.is_none());
    assert!(app.locate_window_context(old).is_none());
    assert!(app.locate_window_context(new).is_some());
    assert_eq!(app.fs_prev_foreground_hwnd, 0);
    assert!(!app.fs_prev_focused);
    assert!(!app.detached_viewer_focus_requested);
    assert!(!app.fs_front_pointer.is_active());
    assert!(!app.detached_viewer_borderless_fullscreen);
    assert!(app.detached_viewer_borderless_transition.is_none());
}
