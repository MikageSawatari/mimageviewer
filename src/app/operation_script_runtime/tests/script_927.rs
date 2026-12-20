//! §1.927: admission reads existing owners and leaves the main event baseline alone.
use super::*;

#[test]
fn script_927_eligibility_matrix_preserves_owner_placement_input_and_loader_priority() {
    let states = [
        ready("[]"),
        OperationScriptState::Disabled,
        OperationScriptState::Loading(crate::operation_script::OperationScriptLoad),
        OperationScriptState::Failed("fixture compile error".into()),
    ];
    for main_context in [false, true] {
        for placement in [
            ScriptViewerPlacement::MainWindow,
            ScriptViewerPlacement::LinkedDetachedAtRest,
            ScriptViewerPlacement::OtherDetachedOrSwitching,
        ] {
            for surface in [ScriptInputSurface::Grid, ScriptInputSurface::Viewer] {
                for invocation in [ScriptInvocation::Slot, ScriptInvocation::Event] {
                    for flags in 0..8 {
                        for (state_index, state) in states.iter().enumerate() {
                            let blocked_input = flags & 1 != 0;
                            let remote = flags & 2 != 0;
                            let enabled = flags & 4 == 0;
                            let context = if surface == ScriptInputSurface::Grid {
                                ScriptContext::Grid
                            } else {
                                ScriptContext::FsImage
                            };
                            let expected = if !main_context
                                || (surface == ScriptInputSurface::Viewer
                                    && placement == ScriptViewerPlacement::OtherDetachedOrSwitching)
                            {
                                ScriptEligibility::Notify(MAIN_WINDOW_ONLY_NOTICE.into())
                            } else if (surface == ScriptInputSurface::Viewer
                                && placement == ScriptViewerPlacement::LinkedDetachedAtRest
                                && invocation == ScriptInvocation::Event)
                                || blocked_input
                                || remote
                                || !enabled
                                || state_index == 1
                            {
                                ScriptEligibility::Silent
                            } else {
                                match state_index {
                                    0 => ScriptEligibility::Available(context),
                                    2 => ScriptEligibility::Notify(
                                        "スクリプトを読み込み中です".into(),
                                    ),
                                    3 => ScriptEligibility::Notify("fixture compile error".into()),
                                    _ => unreachable!(),
                                }
                            };
                            assert_eq!(
                                eligibility_from_facts(
                                    EligibilityFacts {
                                        main_context,
                                        viewer_placement: placement,
                                        blocked_input,
                                        remote,
                                        enabled,
                                    },
                                    surface,
                                    invocation,
                                    context,
                                    state,
                                ),
                                expected,
                                "main={main_context}, {placement:?}, {surface:?}, {invocation:?}, flags={flags}, state={state_index}",
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
fn linked_image(body: &str) -> AppTestEnv {
    let mut app = grid_app(body);
    app.settings.detached_viewer_enabled = true;
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    app.set_detached_window_binding_for_test(Some(927_001));
    app.detached_window_manager
        .create_with_purpose(
            927_001,
            true,
            crate::app::detached_window_manager::DetachedWindowPurpose::Normal,
            crate::app::external_open::MainReturn::Keep,
            crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
        )
        .unwrap();
    app.begin_active_detached_session(927_001, crate::app::DetachedSource::Image);
    app.mark_active_detached_viewport_rendered(&egui::Context::default());
    assert_eq!(
        app.detached_window_state(927_001),
        Some(crate::app::DetachedWindowState::Active)
    );
    assert_eq!(app.projected_viewer_context_id(), app.viewer_context_main());
    app
}

#[cfg(windows)]
#[test]
fn script_927_app_facts_require_active_linked_normal_image_without_switching() {
    use crate::app::DetachedWindowState;
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    let mut app = linked_image("[]");
    let ctx = egui::Context::default();
    assert_eq!(
        app.script_viewer_placement(),
        ScriptViewerPlacement::LinkedDetachedAtRest
    );
    assert_eq!(
        app.operation_script_eligibility(&ctx, ScriptInputSurface::Viewer, ScriptInvocation::Slot),
        ScriptEligibility::Available(ScriptContext::FsImage)
    );
    for state in [
        DetachedWindowState::Opening,
        DetachedWindowState::Closing,
        DetachedWindowState::Parked,
        DetachedWindowState::ParkedLive,
        DetachedWindowState::Resuming,
    ] {
        app.transition_detached_window_state(927_001, state, "script_927_fixture");
        assert_eq!(
            app.script_viewer_placement(),
            ScriptViewerPlacement::OtherDetachedOrSwitching,
            "{state:?}"
        );
    }
    app.transition_detached_window_state(
        927_001,
        DetachedWindowState::Active,
        "script_927_fixture",
    );
    app.detached_viewer_independent_active = true;
    assert_eq!(
        app.script_viewer_placement(),
        ScriptViewerPlacement::OtherDetachedOrSwitching
    );
    app.detached_viewer_independent_active = false;
    app.detached_window_manager
        .set_linked(927_001, false, false);
    assert_eq!(
        app.script_viewer_placement(),
        ScriptViewerPlacement::OtherDetachedOrSwitching
    );
    app.detached_window_manager.set_linked(927_001, true, true);
    for item in [
        GridItem::Video("C:/fixture.mp4".into()),
        GridItem::Audio("C:/fixture.mp3".into()),
    ] {
        app.items[0] = item;
        assert_eq!(
            app.script_viewer_placement(),
            ScriptViewerPlacement::OtherDetachedOrSwitching
        );
    }
    app.items[0] = GridItem::Image("C:/fixture.jpg".into());
    app.video_presentation_transition
        .reset_stable(ViewerPresentation::DetachedWindow);
    app.video_presentation_transition.request_transition(
        ViewerPresentation::Fullscreen,
        false,
        false,
        0,
        None,
        None,
    );
    assert!(app.video_presentation_transition.is_transitioning());
    assert_eq!(
        app.script_viewer_placement(),
        ScriptViewerPlacement::OtherDetachedOrSwitching
    );
    app.video_presentation_transition
        .reset_stable(ViewerPresentation::DetachedWindow);
    app.detached_window_manager.remove(927_001);
    assert_eq!(
        app.script_viewer_placement(),
        ScriptViewerPlacement::OtherDetachedOrSwitching,
        "missing runtime"
    );
    app.detached_window_manager
        .create_with_purpose(
            927_001,
            true,
            DetachedWindowPurpose::BrowserView,
            crate::app::external_open::MainReturn::Keep,
            crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
        )
        .unwrap();
    app.transition_detached_window_state(
        927_001,
        DetachedWindowState::Active,
        "script_927_browser",
    );
    assert_eq!(
        app.script_viewer_placement(),
        ScriptViewerPlacement::OtherDetachedOrSwitching
    );
}

#[cfg(windows)]
#[test]
fn script_927_linked_runtime_cannot_grant_another_context_main_context_privileges() {
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    let mut app = grid_app("[]");
    let main_target = app.operation_script_target(ScriptInputSurface::Grid);
    let other = app.build_window_context_for_test(927_002, |viewer| {
        crate::app::seed_snapshot_context_for_test(
            viewer,
            r"C:\script-other",
            &[r"C:\script-other\page.jpg"],
        );
        viewer.fullscreen_idx = Some(0);
        viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
        viewer.detached_viewer_independent_active = false;
    });
    app.detached_window_manager
        .create_with_purpose(
            927_002,
            true,
            DetachedWindowPurpose::Normal,
            crate::app::external_open::MainReturn::Keep,
            crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
        )
        .unwrap();
    app.transition_detached_window_state(
        927_002,
        crate::app::DetachedWindowState::Active,
        "script_927_other",
    );
    let ctx = egui::Context::default();
    app.with_viewer_context(other, |viewer| {
        assert_eq!(
            viewer.script_viewer_placement(),
            ScriptViewerPlacement::LinkedDetachedAtRest
        );
        for surface in [ScriptInputSurface::Grid, ScriptInputSurface::Viewer] {
            for invocation in [ScriptInvocation::Slot, ScriptInvocation::Event] {
                assert_eq!(
                    viewer.operation_script_eligibility(&ctx, surface, invocation),
                    ScriptEligibility::Notify(MAIN_WINDOW_ONLY_NOTICE.into())
                );
            }
        }
    })
    .unwrap();
    assert_eq!(
        app.operation_script_target(ScriptInputSurface::Grid),
        main_target
    );
}

#[cfg(windows)]
#[test]
fn script_927_detached_snapshot_reads_borderless_applied_and_keeps_grid_window_mode() {
    let mut app = linked_image("[]");
    for borderless in [false, true] {
        app.detached_viewer_borderless_fullscreen = borderless;
        let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
        assert_eq!(snapshot.context, ScriptContext::FsImage);
        assert_eq!(snapshot.window.mode.as_deref(), Some("detached"));
        assert_eq!(snapshot.window.fullscreen, Some(borderless));
        let grid = app.collect_operation_script_snapshot(ScriptInputSurface::Grid);
        assert_eq!(grid.window.mode.as_deref(), Some("window"));
        assert_eq!(grid.window.fullscreen, Some(false));
    }
    // Leave F12 through its owner: an active session must retire before its
    // window binding is released. Do not assemble an impossible main fixture.
    app.settings.video_in_window_mode = false;
    app.toggle_detached_viewer_mode();
    assert_eq!(app.viewer_presentation, ViewerPresentation::Fullscreen);
    assert!(app.active_detached_session.is_none());
    assert!(app.detached_viewer_window_id().is_none());
    assert_eq!(
        app.script_viewer_placement(),
        ScriptViewerPlacement::MainWindow
    );
    let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    assert_eq!(snapshot.window.mode.as_deref(), Some("fullscreen"));
    assert_eq!(snapshot.window.fullscreen, Some(true));
    app.viewer_presentation = ViewerPresentation::MainWindow;
    let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    assert_eq!(snapshot.window.mode.as_deref(), Some("window"));
    assert_eq!(snapshot.window.fullscreen, Some(false));
}

#[test]
fn script_927_feedback_surface_preserves_text_timing_kind_and_duration_setting() {
    use crate::feedback::{FeedbackKind, FeedbackTiming, resolve_duration};
    use crate::settings::NotificationDuration;
    let mut app = grid_app("[]");
    let text = "通知の本文が長い場合にも文字数による表示時間と利用者の設定をそのまま維持するための通知です";
    for setting in [
        NotificationDuration::Short,
        NotificationDuration::Standard,
        NotificationDuration::Long,
    ] {
        app.settings.notification_duration = setting;
        for surface in [ScriptInputSurface::Grid, ScriptInputSurface::Viewer] {
            for open in [false, true] {
                app.fullscreen_idx = open.then_some(0);
                for warning in [false, true] {
                    let kind = if warning {
                        FeedbackKind::Warning
                    } else {
                        FeedbackKind::Info
                    };
                    let feedback = if warning {
                        ScriptFeedback::Warning(text.into())
                    } else {
                        ScriptFeedback::Notice(text.into())
                    };
                    app.publish_script_feedback_on_surface(surface, feedback);
                    assert_eq!(toast(&app), text);
                    assert_eq!(
                        app.fs_feedback_toast.as_ref().unwrap().2,
                        resolve_duration(setting, kind, text, FeedbackTiming::Text)
                    );
                    assert_eq!(
                        app.feedback_toasts_for_test.last(),
                        Some(&(text.to_owned(), kind))
                    );
                    assert_eq!(
                        app.fs_feedback_toast_surface,
                        Some(if surface == ScriptInputSurface::Viewer && open {
                            crate::app::ActionSurface::Viewer
                        } else {
                            crate::app::ActionSurface::MainWindow
                        })
                    );
                }
            }
        }
    }
}

#[cfg(windows)]
fn media_feedback_probe(app: &mut App) -> crate::video::NativeUiProbeForTest {
    match app.fs_cache.get_mut(&0).unwrap() {
        crate::fs_animation::FsCacheEntry::Video { player, .. } => {
            player.install_native_ui_probe_for_test()
        }
        _ => panic!("video fixture"),
    }
}

#[cfg(windows)]
#[test]
fn script_927_media_feedback_retains_native_and_egui_viewer_delivery_with_text_timing() {
    use crate::app::{ActionSurface, VideoKeyActionSurface};
    use crate::feedback::{FeedbackKind, FeedbackTiming, resolve_timing};
    use crate::settings::NotificationDuration;

    for media_surface in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        let mut app = video_app("[]", media_surface == VideoKeyActionSurface::EguiMusic);
        let probe = media_feedback_probe(&mut app);
        // Installing the probe replaces native output, so set hidden afterwards.
        video_player(&app, 0)
            .set_native_presenter_hidden_for_test(media_surface != VideoKeyActionSurface::Native);
        for presentation in [
            ViewerPresentation::Fullscreen,
            ViewerPresentation::MainWindow,
        ] {
            app.viewer_presentation = presentation;
            app.native_video_in_window_active = presentation == ViewerPresentation::MainWindow;
            for setting in [
                NotificationDuration::Short,
                NotificationDuration::Standard,
                NotificationDuration::Long,
            ] {
                app.settings.notification_duration = setting;
                for warning in [false, true] {
                    let text = "a long script notification whose text timing must reach both viewer transports unchanged";
                    let kind = if warning {
                        FeedbackKind::Warning
                    } else {
                        FeedbackKind::Info
                    };
                    let expected = resolve_timing(setting, kind, text, FeedbackTiming::Text);
                    // Detect both a missing projection and a stale operation notice.
                    app.fs_feedback_toast =
                        Some(("previous operation".into(), std::time::Instant::now(), 1.2));
                    app.fs_feedback_toast_surface = Some(ActionSurface::MainWindow);
                    app.feedback_toasts_for_test.clear();
                    let _ = probe.drain_toast_timings();
                    app.publish_script_feedback_on_surface(
                        ScriptInputSurface::Viewer,
                        if warning {
                            ScriptFeedback::Warning(text.into())
                        } else {
                            ScriptFeedback::Notice(text.into())
                        },
                    );
                    assert_eq!(toast(&app), text, "{media_surface:?}, {presentation:?}");
                    assert_eq!(app.fs_feedback_toast_surface, Some(ActionSurface::Viewer));
                    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().2, expected.seconds);
                    assert_eq!(app.feedback_toasts_for_test, vec![(text.to_owned(), kind)]);
                    let native = probe.drain_toast_timings();
                    assert_eq!(native.len(), 1, "{media_surface:?}, {presentation:?}");
                    assert_eq!(native[0].0, text);
                    let native = native[0].1.expect("publisher resolves Text timing once");
                    assert_eq!(native.native_linger(), expected.native_linger());
                    for elapsed in [0.0, expected.seconds, expected.seconds + 0.5] {
                        assert_eq!(
                            native.native_opacity_at(elapsed, false),
                            expected.native_opacity_at(elapsed, false)
                        );
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn script_927_media_feedback_grid_and_closed_viewer_never_forward_to_native() {
    use crate::app::{ActionSurface, VideoKeyActionSurface};
    use crate::feedback::{FeedbackKind, FeedbackTiming, resolve_duration};
    for media_surface in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        let mut app = video_app("[]", media_surface == VideoKeyActionSurface::EguiMusic);
        let probe = media_feedback_probe(&mut app);
        video_player(&app, 0)
            .set_native_presenter_hidden_for_test(media_surface != VideoKeyActionSurface::Native);
        for origin in [ScriptInputSurface::Grid, ScriptInputSurface::Viewer] {
            // Keep the cached player alive after closing, to detect an accidental
            // delivery to that previous viewer as well as the main-list case.
            app.fullscreen_idx = (origin == ScriptInputSurface::Grid).then_some(0);
            for warning in [false, true] {
                let text = "main list script feedback";
                let kind = if warning {
                    FeedbackKind::Warning
                } else {
                    FeedbackKind::Info
                };
                let _ = probe.drain_toast_timings();
                app.publish_script_feedback_on_surface(
                    origin,
                    if warning {
                        ScriptFeedback::Warning(text.into())
                    } else {
                        ScriptFeedback::Notice(text.into())
                    },
                );
                assert_eq!(toast(&app), text);
                assert_eq!(
                    app.fs_feedback_toast_surface,
                    Some(ActionSurface::MainWindow)
                );
                assert_eq!(
                    app.fs_feedback_toast.as_ref().unwrap().2,
                    resolve_duration(
                        app.settings.notification_duration,
                        kind,
                        text,
                        FeedbackTiming::Text
                    )
                );
                assert!(
                    probe.drain_toast_timings().is_empty(),
                    "{media_surface:?}, {origin:?}"
                );
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn script_927_native_surface_default_preserves_non_script_native_only_delivery() {
    let mut app = video_app("[]", false);
    let probe = media_feedback_probe(&mut app);
    app.fs_feedback_toast = None;
    app.show_feedback_toast_on(
        "ordinary viewer notice".into(),
        crate::app::ActionSurface::Viewer,
    );
    assert!(
        app.fs_feedback_toast.is_none(),
        "ordinary surface API keeps its existing contract"
    );
    let native = probe.drain_toast_timings();
    assert_eq!(native.len(), 1);
    assert_eq!(native[0].0, "ordinary viewer notice");
}

#[cfg(windows)]
#[test]
fn script_927_viewer_event_skip_does_not_consume_root_frame_or_grid_baseline() {
    let mut app = linked_image("[]");
    app.operation_script.state = OperationScriptState::Ready(Box::new(CompiledOperationScript::compile(
        r#"fn slots() { [#{slot:1,label:"slot",run:"entry"}] }
        fn entry(s) { if s.context == "grid" { ["GridColumnCount5"] } else { ["FsZoomIn"] } }
        fn on_event(s) { if "select" in s.events { #{run:["GridColumnCount7"],notice:"select"} } else { #{run:[],notice:s.events[0]} } }"#,
    ).unwrap()));
    let ctx = egui::Context::default();
    let frame = |app: &mut App| {
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            assert!(!app.begin_operation_script_event_detection(ctx, ScriptInputSurface::Viewer));
            app.detect_operation_script_events(ctx, ScriptInputSurface::Viewer);
            app.detect_operation_script_events(ctx, ScriptInputSurface::Grid);
        })
        .drop_without_applying_deltas();
    };
    frame(&mut app);
    assert_eq!(toast(&app), "select");
    app.fs_feedback_toast = None;
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.detect_operation_script_events(ctx, ScriptInputSurface::Viewer);
        let before = app.fs_zoom;
        assert!(
            !app.run_script_slot(ctx, 1, ScriptInputSurface::Viewer, false)
                .rejected()
        );
        assert!(app.fs_zoom > before);
        app.fs_feedback_toast = None;
        app.detect_operation_script_events(ctx, ScriptInputSurface::Grid);
        assert!(
            app.fs_feedback_toast.is_none(),
            "viewer slot must not replace grid identity with viewer identity"
        );
        assert!(
            !app.run_script_slot(ctx, 1, ScriptInputSurface::Grid, false)
                .rejected()
        );
        assert_eq!(app.settings.grid_cols, 5);
    })
    .drop_without_applying_deltas();
    app.selected = Some(1);
    frame(&mut app);
    assert_eq!(toast(&app), "select");
    assert_eq!(app.settings.grid_cols, 7);
    app.toggle_detached_viewer_mode();
    assert_ne!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
    app.fs_feedback_toast = None;
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.detect_operation_script_events(ctx, ScriptInputSurface::Viewer);
    })
    .drop_without_applying_deltas();
    assert_eq!(
        toast(&app),
        "open",
        "first admitted main viewer detection observes the accumulated view change"
    );
}
