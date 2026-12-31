//! Native key and resolved action parity; no real playback or external tools.
use super::*;
#[path = "assigned_video_action_tests/reset_view_1391_tests.rs"]
mod reset_view_1391_tests;
use crate::app::assigned_action::{AssignedOutcome, AssignedPress, RingScriptPhase};
fn ready(action: KeyAction) -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    if action == KeyAction::VideoNormalizeToggle {
        // A toggle-off fixture exercises routing without starting a scan worker.
        app.settings.audio_normalize_enabled = true;
    }
    if action == KeyAction::VideoPartVolumeToggle {
        app.settings.audio_stem_enabled = true;
        app.sync_part_configuration();
    }
    let path = app.tmp.path().join("native-assigned.mp4");
    app.items = vec![GridItem::Video(path.clone())];
    app.rebuild_page_identities_for_test();
    app.visible_indices = vec![0];
    app.details_order = vec![0];
    app.fullscreen_idx = Some(0);
    app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
        "[{}]\n{} = F16\n",
        action.context().ini_name(),
        action.ini_name()
    ));
    let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
    player.set_duration_for_test(300.0);
    player.set_position_for_test(100.0);
    player.set_volume(0.5);
    player.set_playback_speed(1.0);
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    assert_eq!(
        app.assigned_surface_for_screen(crate::keymap::OperationScreenId::Video),
        crate::app::assigned_action::AssignedSurface::NativeVideo
    );
    app
}
fn press(action: KeyAction, repeat: bool) -> AssignedPress {
    AssignedPress {
        screen: crate::keymap::OperationScreenId::Video,
        surface: crate::app::assigned_action::AssignedSurface::NativeVideo,
        action,
        operation_id: None,
        repeat,
        source: "native-assigned-test",
    }
}
fn native_key(repeat: bool) -> crate::video::native_window::NativeVideoKeyEvent {
    crate::video::native_window::NativeVideoKeyEvent {
        receipt: crate::mouse_seek_debug::gamepad_receipt(),
        virtual_key: 0x7f,
        scan_code: 0,
        extended: false,
        shift: false,
        ctrl: false,
        alt: false,
        repeat,
    }
}
crate::test_parts::in_parts!(assigned_native_audio_mode_enter_from_key_and_assignment => audio_mode_enter_part [key assigned]);
fn audio_mode_enter_part(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            crate::key_input::clear_test_frame();
        }
    }
    let _cleanup = Cleanup;
    for assigned in crate::test_parts::rows_of([false, true], part, parts) {
        let ctx = egui::Context::default();
        let mut app = ready(KeyAction::VideoToggleAudioMode);
        app.viewer_presentation = ViewerPresentation::MainWindow;
        app.fs_video_player(0)
            .unwrap()
            .set_native_presenter_hwnd_for_test(0x1234);
        assert_eq!(
            app.assigned_surface_for_screen(crate::keymap::OperationScreenId::Video),
            crate::app::assigned_action::AssignedSurface::NativeVideo
        );
        assert_eq!(app.video_audio_mode, None);
        if assigned {
            assert!(matches!(
                app.run_assigned_native_video_action(
                    &ctx,
                    press(KeyAction::VideoToggleAudioMode, false),
                    RingScriptPhase::BeforeRender
                ),
                AssignedOutcome::Executed { .. }
            ));
        } else {
            let result = app.dispatch_native_video_key_event(&ctx, 0, native_key(false));
            assert_eq!(
                result,
                NativeVideoKeyOutcome::Action(KeyAction::VideoToggleAudioMode)
            );
        }
        assert_eq!(app.video_audio_mode, Some(0));
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.fs_video_player(0).unwrap().position(), 100.);
    }
}

fn snapshot(app: &mut App) -> String {
    let player = app.fs_video_player(0).unwrap();
    let values = (
        player.volume(),
        player.is_muted(),
        player.playback_speed(),
        player.is_playing(),
    );
    let ab = app.player_ab_repeat(0);
    let rating = app.get_rating(0);
    format!(
        "{values:?}|{}|{ab:?}|{rating}|{:?}",
        app.video_perf_overlay_visible, app.fullscreen_idx
    )
}
#[test]
fn assigned_native_representative_resolved_effects_match_physical_keys() {
    let mut failures = Vec::new();
    for action in [
        KeyAction::VideoVolumeUp,
        KeyAction::VideoVolumeDown,
        KeyAction::VideoSpeedUp,
        KeyAction::VideoSpeedDown,
        KeyAction::VideoSpeedFineUp,
        KeyAction::VideoSpeedFineDown,
        KeyAction::VideoAbRepeatSetStart,
        KeyAction::VideoPerfOverlay,
        KeyAction::RatingItem3,
    ] {
        let mut expected = None;
        for assigned in [false, true] {
            let ctx = egui::Context::default();
            let mut app = ready(action);
            let before = snapshot(&mut app);
            if assigned {
                if matches!(
                    app.run_assigned_native_video_action(
                        &ctx,
                        press(action, false),
                        RingScriptPhase::BeforeRender
                    ),
                    AssignedOutcome::Rejected(_)
                ) {
                    failures.push(format!("{action:?}: native/resolved rejected"));
                }
            } else {
                let outcome = app.dispatch_native_video_key_event(&ctx, 0, native_key(false));
                if outcome == NativeVideoKeyOutcome::NoMatch {
                    failures.push(format!("{action:?}: native/key unresolved"));
                }
            }
            let after = snapshot(&mut app);
            if before == after {
                failures.push(format!(
                    "{action:?}: native/assigned={assigned}: no observable effect"
                ));
            }
            if let Some(expected) = &expected {
                if &after != expected {
                    failures.push(format!("{action:?}: native/resolved {after} != {expected}"));
                }
            } else {
                expected = Some(after);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_repeat_policy_matches_physical_branch_admission() {
    let mut failures = Vec::new();
    for action in [
        KeyAction::VideoVolumeUp,
        KeyAction::VideoSpeedUp,
        KeyAction::VideoSpeedFineUp,
        KeyAction::VideoSpeedFineDown,
        KeyAction::VideoPlayPause,
        KeyAction::VideoPerfOverlay,
    ] {
        let mut expected = None;
        for assigned in [false, true] {
            let ctx = egui::Context::default();
            let mut app = ready(action);
            for repeat in [false, true] {
                if assigned {
                    app.run_assigned_native_video_action(
                        &ctx,
                        press(action, repeat),
                        RingScriptPhase::BeforeRender,
                    );
                } else {
                    app.dispatch_native_video_key_event(&ctx, 0, native_key(repeat));
                }
            }
            let state = snapshot(&mut app);
            if let Some(expected) = &expected {
                if &state != expected {
                    failures.push(format!(
                        "{action:?}: native/Browser-repeat resolved={state} key={expected}"
                    ));
                }
            } else {
                expected = Some(state);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_video_table_has_no_unknown_resolved_body() {
    let mut failures = Vec::new();
    for action in KeyAction::all().iter().copied().filter(|key| {
        key.is_user_facing()
            && key.trigger() == crate::keymap::KeyTrigger::Press
            && crate::assigned_route::action_screens(*key)
                .contains(&crate::keymap::OperationScreenId::Video)
            && matches!(
                crate::assigned_route::canonical(
                    crate::ring_shortcut::RingActionId::Key(*key),
                    crate::keymap::OperationScreenId::Video,
                    crate::assigned_route::AssignmentInput::Ring
                ),
                crate::ring_shortcut::RingActionId::Key(_)
            )
    }) {
        let ctx = egui::Context::default();
        let mut app = ready(action);
        // Exactly one reader item gives file/boundary actions no other source to
        // open. Canonical excludes external launch and capture operations.
        if matches!(
            app.run_assigned_native_video_action(
                &ctx,
                press(action, false),
                RingScriptPhase::DrawOwned
            ),
            AssignedOutcome::Rejected("unknown action")
        ) {
            failures.push(format!("{action:?}: native/resolved initial press unknown"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_presenter_text_and_modal_owners_reject_before_effects() {
    let mut failures = Vec::new();
    for (text, modal) in [(true, false), (false, true), (true, true)] {
        for action in [
            KeyAction::VideoVolumeUp,
            KeyAction::VideoPerfOverlay,
            KeyAction::FsBackToList,
        ] {
            let mut app = ready(action);
            let ctx = egui::Context::default();
            if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
                player.install_native_ui_probe_for_test();
                player.set_native_overlay_input_routing_for_test(
                    crate::video::native_presenter::NativeOverlayInputRouting {
                        text_input_active: text,
                        modal_dialog_active: modal,
                        ..Default::default()
                    },
                );
            }
            let before = snapshot(&mut app);
            let result = app.run_assigned_native_video_action(
                &ctx,
                press(action, false),
                RingScriptPhase::BeforeRender,
            );
            if !matches!(result, AssignedOutcome::Rejected("native input owner"))
                || snapshot(&mut app) != before
            {
                failures.push(format!("{action:?}: native/resolved text={text} modal={modal}: ownership/effect mismatch"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_normalize_and_music_vst_admission_matches_key_owner() {
    let mut failures = Vec::new();
    for mode in ["normalize", "music-vst"] {
        for action in [
            KeyAction::VideoPerfOverlay,
            KeyAction::VideoAudioEffectsToggle,
            KeyAction::FsJumpFirst,
        ] {
            let mut expected = None;
            for assigned in [false, true] {
                let mut app = ready(action);
                let ctx = egui::Context::default();
                if mode == "music-vst" {
                    app.music_vst_shell = Some(crate::app::MusicVstShell {
                        fs_idx: 0,
                        phase: crate::app::MusicVstShellPhase::Active,
                    });
                } else {
                    app.playback_preparation = Some(prep::PlaybackPreparation {
                        owner_context_id: app.projected_viewer_context_id(),
                        fs_idx: 0,
                        file_path: app.items[0].file_operation_path().unwrap().to_path_buf(),
                        stream_index: 1,
                        resume_owed: false,
                        step: prep::PreparationStep::Normalize(prep::NormalizeScan {
                            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                            progress: std::sync::Arc::new(
                                crate::video::normalize_scanner::NormalizeScanProgress::default(),
                            ),
                            rx: std::sync::mpsc::channel().1,
                            target_lufs_milli: -14_000,
                            provisional_result: None,
                            _join: Some(std::thread::spawn(|| {})),
                        }),
                    });
                    if !app.preparation_blocks_input(0) {
                        failures.push(format!(
                            "{action:?}: native/resolved normalize fixture is not modal"
                        ));
                        continue;
                    }
                }
                let accepted = if assigned {
                    !matches!(
                        app.run_assigned_native_video_action(
                            &ctx,
                            press(action, false),
                            RingScriptPhase::BeforeRender
                        ),
                        AssignedOutcome::Rejected(_)
                    )
                } else {
                    !matches!(
                        app.dispatch_native_video_key_event(&ctx, 0, native_key(false)),
                        NativeVideoKeyOutcome::Blocked(_)
                    )
                };
                let expected_acceptance = if mode == "music-vst" {
                    action == KeyAction::VideoAudioEffectsToggle
                } else {
                    action == KeyAction::FsJumpFirst
                };
                if accepted != expected_acceptance {
                    failures.push(format!("{action:?}: native/assigned={assigned} mode={mode}: admission={accepted} expected={expected_acceptance}"));
                }
                let after = snapshot(&mut app);
                if let Some(expected) = &expected {
                    if &after != expected {
                        failures.push(format!(
                            "{action:?}: native/resolved mode={mode}: {after} != {expected}"
                        ));
                    }
                } else {
                    expected = Some(after);
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_detached_close_owner_is_returned_once_for_the_mounted_window() {
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    let mut failures = Vec::new();
    for purpose in [
        DetachedWindowPurpose::Normal,
        DetachedWindowPurpose::BrowserView,
    ] {
        let mut app =
            super::super::section1463_close_route_tests::fixture_for(purpose, MainReturn::Keep);
        let ctx = egui::Context::default();
        let owner = app
            .projected_detached_close_owner(crate::app::ViewerCloseCause::User)
            .unwrap();
        let result = app.run_assigned_native_video_action(
            &ctx,
            press(KeyAction::VideoCloseFullscreen, false),
            RingScriptPhase::BeforeRender,
        );
        let AssignedOutcome::Executed { close_results, .. } = result else {
            failures.push(format!(
                "VideoCloseFullscreen: native/resolved purpose={purpose:?}: close rejected"
            ));
            continue;
        };
        if close_results.detached != [owner] {
            failures.push(format!(
                "VideoCloseFullscreen: native/resolved purpose={purpose:?}: owner list differs"
            ));
        }
        if app.fullscreen_idx.is_some()
            || !matches!(
                app.run_assigned_native_video_action(
                    &ctx,
                    press(KeyAction::VideoCloseFullscreen, false),
                    RingScriptPhase::BeforeRender
                ),
                AssignedOutcome::Rejected("viewer closed")
            )
        {
            failures.push(format!(
                "VideoCloseFullscreen: native/resolved purpose={purpose:?}: closed owner reused"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_audio_vst_toggle_exits_the_same_shell_as_key() {
    let mut failures = Vec::new();
    let mut expected = None;
    for assigned in [false, true] {
        let action = KeyAction::VideoToggleAudioMode;
        let mut app = ready(action);
        let ctx = egui::Context::default();
        app.video_audio_mode = Some(0);
        app.video_audio_vst = Some(crate::app::VideoAudioVstState {
            fs_idx: 0,
            phase: crate::app::VideoAudioVstPhase::Active,
        });
        if !app.video_audio_vst_active_for(0) {
            failures.push(format!(
                "{action:?}: native/assigned={assigned}: VST fixture inactive"
            ));
            continue;
        }
        if assigned {
            if matches!(
                app.run_assigned_native_video_action(
                    &ctx,
                    press(action, false),
                    RingScriptPhase::BeforeRender
                ),
                AssignedOutcome::Rejected(_)
            ) {
                failures.push(format!(
                    "{action:?}: native/resolved audio-VST exit rejected"
                ));
            }
        } else {
            app.dispatch_native_video_key_event(&ctx, 0, native_key(false));
        }
        if app.video_audio_vst_active_for(0) || app.video_audio_mode != Some(0) {
            failures.push(format!(
                "{action:?}: native/assigned={assigned}: VST did not return to audio mode"
            ));
        }
        let state = snapshot(&mut app);
        if let Some(expected) = &expected {
            if &state != expected {
                failures.push(format!(
                    "{action:?}: native/resolved audio-VST {state} != {expected}"
                ));
            }
        } else {
            expected = Some(state);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_tile_play_failure_is_rejected_without_a_second_execution() {
    let mut app = ready(KeyAction::VideoPlayPause);
    let ctx = egui::Context::default();
    app.video_tile_mode_active = true;
    app.video_tile_state = None;
    let before = snapshot(&mut app);
    assert!(matches!(
        app.run_assigned_native_video_action(
            &ctx,
            press(KeyAction::VideoPlayPause, false),
            RingScriptPhase::BeforeRender
        ),
        AssignedOutcome::Rejected("action admission")
    ));
    assert_eq!(snapshot(&mut app), before);
}

fn public_keys() -> Vec<KeyAction> {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|a| {
            a.is_user_facing()
                && a.trigger() == crate::keymap::KeyTrigger::Press
                && crate::assigned_route::action_screens(*a)
                    .contains(&crate::keymap::OperationScreenId::Video)
                && matches!(
                    crate::assigned_route::canonical(
                        crate::ring_shortcut::RingActionId::Key(*a),
                        crate::keymap::OperationScreenId::Video,
                        crate::assigned_route::AssignmentInput::Ring
                    ),
                    crate::ring_shortcut::RingActionId::Key(_)
                )
        })
        .collect()
}
fn public_ready(action: KeyAction, preparing: bool) -> crate::app::AppTestEnvForTest {
    let mut app = ready(action);
    app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    app.settings.video_in_window_mode = true;
    app.native_video_in_window_active = true;
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
        player.configure_native_timing_for_test(100.0, 300.0, false, preparing);
    }
    let key = crate::ring_shortcut::RingActionId::Key(action);
    let profile = &mut app.settings.ring_shortcuts.mouse_buttons_video;
    profile.back = key.clone();
    profile.forward = key.clone();
    profile.middle = key.clone();
    app.settings.ring_shortcuts.video.slots
        [crate::ring_shortcut::RingDirection::Right.slot_index()] = key.clone();
    app.settings.ring_shortcuts.video.slots[crate::ring_shortcut::RingDirection::Up.slot_index()] =
        key.clone();
    app.settings.ring_shortcuts.mouse_gestures_video.bindings =
        vec![crate::ring_shortcut::MouseGestureBinding::new(
            vec![crate::ring_shortcut::MouseGestureDirection::Right],
            key,
        )];
    assert_eq!(
        app.assigned_surface_for_screen(crate::keymap::OperationScreenId::Video),
        crate::app::assigned_action::AssignedSurface::NativeVideo
    );
    app
}
fn public_snapshot(app: &mut App) -> String {
    let player = app.fs_video_player(0).map(|p| {
        (
            p.volume(),
            p.is_muted(),
            p.playback_speed(),
            p.intent_playing(),
            p.current_seek_serial(),
        )
    });
    let rating = app.get_rating(0);
    let rotation = app.get_rotation(0);
    let ab = app.player_ab_repeat(0);
    let fx = app.audio_effects_bypassed();
    let loop_mode = app.settings.video_loop_mode;
    format!(
        "{player:?}|{rating}|{:?}|{:?}|{}|{}|{:?}|{ab:?}|{rotation:?}|{fx}|{loop_mode:?}",
        app.fullscreen_idx,
        app.video_audio_mode,
        app.video_perf_overlay_visible,
        app.display_mirror.is_enabled(),
        app.settings.fullscreen_side_panel_mode
    )
}
const PUBLIC_ENTRIES: [&str; 9] = [
    "native-key",
    "mouse-back",
    "mouse-forward",
    "Browser-back",
    "Browser-forward",
    "middle-click",
    "mouse-ring",
    "gesture",
    "pad-X-direction",
];
fn native_window_input(
    app: &mut App,
    ctx: &egui::Context,
    event: crate::video::native_window::NativeVideoWindowEvent,
) -> Option<crate::app::DetachedCloseOwner> {
    let epoch = app
        .fs_video_player(0)
        .and_then(|p| p.native_source_epoch())
        .unwrap();
    app.handle_native_video_output_event(
        ctx,
        0,
        epoch,
        crate::video::NativeVideoOutputEvent::Window(event),
    )
}
fn mouse_input(
    app: &mut App,
    ctx: &egui::Context,
    button: crate::video::native_window::NativeVideoMouseButton,
    down: bool,
    x: i32,
    y: i32,
) -> Option<crate::app::DetachedCloseOwner> {
    let hwnd = app.fs_video_player(0).unwrap().native_presenter_hwnd();
    native_window_input(
        app,
        ctx,
        crate::video::native_window::NativeVideoWindowEvent::MouseButton(
            crate::video::native_window::NativeVideoMouseButtonEvent {
                receipt: crate::mouse_seek_debug::test_receipt(121204),
                owner: crate::video::native_window::NativeVideoMouseInputOwner {
                    window_source: crate::video::native_window::NativeVideoWindowSource::Presenter,
                    receiver_hwnd: hwnd,
                    window_generation: 1,
                },
                button,
                down,
                double_click: false,
                x,
                y,
                shift: false,
                ctrl: false,
                #[cfg(feature = "test-script")]
                smoke_metadata: None,
            },
        ),
    )
}
fn public_delivery(
    app: &mut App,
    ctx: &egui::Context,
    entry: usize,
    repeat: bool,
) -> Vec<crate::app::DetachedCloseOwner> {
    use crate::video::native_window::{NativeVideoMouseButton as B, NativeVideoWindowEvent as E};
    let mut owners = Vec::new();
    let owner = match entry {
        0 | 3 | 4 => {
            let mut key = native_key(repeat);
            if entry != 0 {
                key.virtual_key = if entry == 3 { 0xa6 } else { 0xa7 };
            }
            native_window_input(app, ctx, E::KeyDown(key))
        }
        1 | 2 => mouse_input(
            app,
            ctx,
            if entry == 1 { B::Extra1 } else { B::Extra2 },
            true,
            120,
            80,
        ),
        5 => {
            mouse_input(app, ctx, B::Middle, true, 120, 80);
            mouse_input(app, ctx, B::Middle, false, 120, 80)
        }
        6 | 7 => {
            app.settings.ring_shortcuts.set_right_drag_mode(
                crate::ring_shortcut::RightDragContext::VideoFullscreen,
                if entry == 6 {
                    crate::ring_shortcut::RightDragMode::RingShortcut
                } else {
                    crate::ring_shortcut::RightDragMode::MouseGesture
                },
            );
            mouse_input(app, ctx, B::Right, true, 120, 80);
            if let Some(state) = &mut app.mouse_ring_flick {
                state.start_time = std::time::Instant::now() - std::time::Duration::from_secs(1);
            }
            if let Some(state) = &mut app.mouse_gesture {
                state.start_time = std::time::Instant::now() - std::time::Duration::from_secs(1);
            }
            let moved = native_window_input(
                app,
                ctx,
                E::MouseMove(crate::video::native_window::NativeVideoMouseEvent {
                    x: 240,
                    y: 80,
                    shift: false,
                    ctrl: false,
                }),
            );
            if let Some(owner) = moved {
                owners.push(owner);
            }
            if app.fullscreen_idx.is_some() {
                mouse_input(app, ctx, B::Right, false, 240, 80)
            } else {
                None
            }
        }
        8 => {
            use crate::gamepad::{PadButton, PadEvent};
            app.settings.gamepad_enabled = true;
            app.detached_window_manager
                .note_input_surface(crate::app::ActionSurface::Viewer);
            // This route uses the flag as release phase, never as key repeat.
            let events = if repeat {
                vec![PadEvent::ButtonReleased(PadButton::West)]
            } else {
                vec![
                    PadEvent::ButtonPressed(PadButton::West),
                    PadEvent::ButtonPressed(PadButton::DPadUp),
                ]
            };
            for event in events {
                app.gamepad.push_for_test(event);
            }
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            owners.extend(
                app.dispatch_gamepad_batch(ctx, batch)
                    .close_results
                    .detached,
            );
            None
        }
        _ => unreachable!(),
    };
    if let Some(owner) = owner {
        owners.push(owner);
    }
    owners
}
fn public_pass(
    app: &mut App,
    ctx: &egui::Context,
    entry: usize,
    repeat: bool,
) -> Vec<crate::app::DetachedCloseOwner> {
    let mut result = Vec::new();
    let phases = if entry == 8 {
        vec![false, true]
    } else {
        vec![repeat]
    };
    for phase in phases {
        crate::test_ui::run_1212_pass(
            &ctx,
            egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 400.),
                )),
                ..Default::default()
            },
            |ctx| {
                result.extend(public_delivery(app, ctx, entry, phase));
            },
        )
        .drop_without_applying_deltas();
    }
    crate::key_input::clear_test_frame();
    result
}
#[test]
fn assigned_native_public_mouse_browser_middle_ring_gesture_pad_effects_match_keys() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for action in [
        KeyAction::VideoVolumeUp,
        KeyAction::VideoSpeedUp,
        KeyAction::VideoSpeedFineUp,
        KeyAction::VideoSpeedFineDown,
        KeyAction::VideoMute,
        KeyAction::VideoLoop,
        KeyAction::VideoAbRepeatSetStart,
        KeyAction::VideoPerfOverlay,
        KeyAction::RatingItem3,
    ] {
        let mut expected = None;
        for entry in 0..PUBLIC_ENTRIES.len() {
            let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let ctx = egui::Context::default();
                crate::key_input::install_operation_input_plugin(&ctx);
                let mut app = public_ready(action, false);
                let before = public_snapshot(&mut app);
                let (owners, effects) =
                    crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                        public_pass(&mut app, &ctx, entry, false)
                    });
                let after = public_snapshot(&mut app);
                if after == before {
                    failures.push(format!(
                        "{action:?}: surface=native entry={}: no positive effect",
                        PUBLIC_ENTRIES[entry]
                    ));
                }
                (
                    after,
                    owners,
                    crate::ui_fullscreen::root_key_effect_probe::normalize_fixture_effects(
                        effects,
                        app.tmp.path(),
                    ),
                )
            }));
            match attempt {
                Ok(actual) => {
                    if let Some(expected) = &expected {
                        if &actual != expected {
                            failures.push(format!(
                                "{action:?}: surface=native entry={}: {actual:?} != {expected:?}",
                                PUBLIC_ENTRIES[entry]
                            ));
                        }
                    } else {
                        expected = Some(actual);
                    }
                }
                Err(_) => failures.push(format!(
                    "{action:?}: surface=native entry={}: panic",
                    PUBLIC_ENTRIES[entry]
                )),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_public_browser_repeats_match_native_key_policy() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for action in [
        KeyAction::VideoPlayPause,
        KeyAction::VideoVolumeUp,
        KeyAction::VideoSpeedUp,
        KeyAction::VideoSpeedFineUp,
        KeyAction::VideoSpeedFineDown,
    ] {
        let mut expected = None;
        for entry in [0, 3, 4] {
            let ctx = egui::Context::default();
            let mut app = public_ready(action, false);
            let before = public_snapshot(&mut app);
            let mut states = Vec::new();
            for repeat in [false, true] {
                public_pass(&mut app, &ctx, entry, repeat);
                states.push(public_snapshot(&mut app));
            }
            if states[0] == before {
                failures.push(format!(
                    "{action:?}: surface=native entry={}: no initial effect",
                    PUBLIC_ENTRIES[entry]
                ));
            }
            if let Some(expected) = &expected {
                if &states != expected {
                    failures.push(format!("{action:?}: surface=native entry={}: repeat differs {states:?} != {expected:?}",PUBLIC_ENTRIES[entry]));
                }
            } else {
                expected = Some(states);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
crate::test_parts::in_parts!(assigned_native_public_table_effects_and_requests_match_keys_without_seek_hold => native_public_table_effects [p0 p1 p2 p3 p4]);
fn native_public_table_effects(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for action in crate::test_parts::rows_of(public_keys(), part, parts) {
        let mut expected = None;
        for entry in 0..PUBLIC_ENTRIES.len() {
            let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let ctx = egui::Context::default();
                let mut app = public_ready(action, false);
                let (owners, effects) =
                    crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                        public_pass(&mut app, &ctx, entry, false)
                    });
                if app.native_video_mouse_seek_holds.back.is_some()
                    || app.native_video_mouse_seek_holds.forward.is_some()
                {
                    failures.push(format!(
                        "{action:?}: surface=native entry={}: Key created a seek hold",
                        PUBLIC_ENTRIES[entry]
                    ));
                }
                (
                    public_snapshot(&mut app),
                    owners,
                    crate::ui_fullscreen::root_key_effect_probe::normalize_fixture_effects(
                        effects,
                        app.tmp.path(),
                    ),
                )
            }));
            match attempt {
                Ok(actual) => {
                    if let Some(expected) = &expected {
                        if &actual != expected {
                            failures.push(format!(
                                "{action:?}: surface=native entry={}: {actual:?} != {expected:?}",
                                PUBLIC_ENTRIES[entry]
                            ));
                        }
                    } else {
                        expected = Some(actual);
                    }
                }
                Err(_) => failures.push(format!(
                    "{action:?}: surface=native entry={}: panic",
                    PUBLIC_ENTRIES[entry]
                )),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_public_text_modal_tile_and_inherited_overview_do_not_leak() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for mode in ["text", "help-modal", "tile", "overview", "edit"] {
        for entry in 1..PUBLIC_ENTRIES.len() {
            let ctx = egui::Context::default();
            let mut app = public_ready(KeyAction::VideoPlayPause, false);
            if mode == "overview" {
                let video = app.items[0].clone();
                app.items[0] = GridItem::Image(app.tmp.path().join("before-video.png"));
                app.items_generation += 1;
                app.rebuild_page_identities_for_test();
                crate::test_ui::run_1212_pass(
                    &ctx,
                    egui::RawInput {
                        focused: true,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 400.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        assert!(app.open_page_overview_for_viewer(ctx));
                    },
                )
                .drop_without_applying_deltas();
                app.items[0] = video;
            }
            if mode == "edit" {
                app.erase_mode = true;
            }
            if mode == "tile" {
                app.video_tile_mode_active = true;
                app.video_tile_state = None;
            }
            if mode == "text" || mode == "help-modal" {
                let player = match app.fs_cache.get_mut(&0).unwrap() {
                    FsCacheEntry::Video { player, .. } => player,
                    _ => unreachable!(),
                };
                player.install_native_ui_probe_for_test();
                player.set_native_overlay_input_routing_for_test(
                    crate::video::native_presenter::NativeOverlayInputRouting {
                        text_input_active: mode == "text",
                        modal_dialog_active: mode == "help-modal",
                        ..Default::default()
                    },
                );
            }
            let before = public_snapshot(&mut app);
            public_pass(&mut app, &ctx, entry, false);
            if public_snapshot(&mut app) != before {
                failures.push(format!(
                    "VideoPlayPause: surface=native entry={} mode={mode}: changed behind owner",
                    PUBLIC_ENTRIES[entry]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_public_legacy_browser_close_keeps_navigation_only_result() {
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for purpose in [
        DetachedWindowPurpose::Normal,
        DetachedWindowPurpose::BrowserView,
    ] {
        for main_return in [MainReturn::Keep, MainReturn::Tray, MainReturn::Minimize] {
            for entry in 1..PUBLIC_ENTRIES.len() {
                let mut app =
                    super::super::section1463_close_route_tests::fixture_for(purpose, main_return);
                let owner = app
                    .projected_detached_close_owner(crate::app::ViewerCloseCause::User)
                    .unwrap();
                if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
                    player.configure_native_timing_for_test(100., 300., false, false);
                }
                let key = crate::ring_shortcut::RingActionId::CloseFullscreen;
                app.settings.ring_shortcuts.mouse_buttons_video.back = key.clone();
                app.settings.ring_shortcuts.mouse_buttons_video.forward = key.clone();
                app.settings.ring_shortcuts.mouse_buttons_video.middle = key.clone();
                for d in [
                    crate::ring_shortcut::RingDirection::Right,
                    crate::ring_shortcut::RingDirection::Up,
                ] {
                    app.settings.ring_shortcuts.video.slots[d.slot_index()] = key.clone();
                }
                app.settings.ring_shortcuts.mouse_gestures_video.bindings =
                    vec![crate::ring_shortcut::MouseGestureBinding::new(
                        vec![crate::ring_shortcut::MouseGestureDirection::Right],
                        key,
                    )];
                let ctx = egui::Context::default();
                let sibling_path = app.tmp.path().join("unrelated-video.mp4");
                let sibling = app.push_window_context_for_test(&ctx, 9121204, |other| {
                    other.items = vec![GridItem::Video(sibling_path)];
                    other.rebuild_page_identities_for_test();
                    other.visible_indices = vec![0];
                    other.details_order = vec![0];
                    other.fullscreen_idx = Some(0);
                    other.video_perf_overlay_visible = true;
                });
                let sibling_before = app.with_window_context_for_test(sibling, |other| {
                    (
                        other
                            .items
                            .iter()
                            .map(|item| {
                                item.file_operation_path().map(std::path::Path::to_path_buf)
                            })
                            .collect::<Vec<_>>(),
                        other.items_generation,
                        other.fullscreen_idx,
                        other.video_perf_overlay_visible,
                    )
                });
                let actual = public_pass(&mut app, &ctx, entry, false);
                let sibling_after = app.with_window_context_for_test(sibling, |other| {
                    (
                        other
                            .items
                            .iter()
                            .map(|item| {
                                item.file_operation_path().map(std::path::Path::to_path_buf)
                            })
                            .collect::<Vec<_>>(),
                        other.items_generation,
                        other.fullscreen_idx,
                        other.video_perf_overlay_visible,
                    )
                });
                if sibling_before != sibling_after {
                    failures.push(format!("VideoCloseFullscreen: surface=native purpose={purpose:?} entry={}: mutated sibling",PUBLIC_ENTRIES[entry]));
                }
                let expected_owners = if matches!(entry, 3 | 4) {
                    Vec::new()
                } else {
                    vec![owner]
                };
                if actual != expected_owners || app.fullscreen_idx.is_some() {
                    failures.push(format!("VideoCloseFullscreen: surface=native purpose={purpose:?} entry={}: owners={actual:?}, closed={}",PUBLIC_ENTRIES[entry],app.fullscreen_idx.is_none()));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_public_preparation_transition_and_terminal_close_admission() {
    use crate::app::presentation_transition::PresentationTransitionEvent;
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for mode in ["preparing", "transition", "terminal"] {
        let mut expected = None;
        for entry in 0..PUBLIC_ENTRIES.len() {
            if mode == "terminal" && entry == 0 {
                continue;
            }
            let ctx = egui::Context::default();
            let mut app = public_ready(KeyAction::VideoVolumeUp, mode == "preparing");
            if mode != "preparing" {
                app.video_presentation_transition.request_transition(
                    crate::app::ViewerPresentation::Fullscreen,
                    false,
                    false,
                    0,
                    None,
                    None,
                );
            }
            if mode == "terminal" {
                app.video_presentation_transition
                    .dispatch(PresentationTransitionEvent::TerminalClose);
                assert!(
                    app.video_presentation_transition
                        .has_pending_terminal_close()
                );
            }
            let before = public_snapshot(&mut app);
            public_pass(&mut app, &ctx, entry, false);
            let after = public_snapshot(&mut app);
            if mode == "terminal" && before != after {
                failures.push(format!("VideoVolumeUp: surface=native entry={} mode={mode}: changed after terminal close",PUBLIC_ENTRIES[entry]));
            }
            if let Some(expected) = &expected {
                if &after != expected {
                    failures.push(format!(
                        "VideoVolumeUp: surface=native entry={} mode={mode}: {after} != {expected}",
                        PUBLIC_ENTRIES[entry]
                    ));
                }
            } else {
                expected = Some(after);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_source_swap_pending_drain_uses_native_surface_and_snapshot() {
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    use crate::video::{NativeVideoOutputEvent as O, native_window::NativeVideoWindowEvent as E};
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for (text, modal) in [(false, false), (true, false), (false, true)] {
        let blocked = text || modal;
        for browser in [false, true] {
            let mut app = super::super::section1463_close_route_tests::fixture_for(
                DetachedWindowPurpose::Normal,
                MainReturn::Keep,
            );
            app.keymap = crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoPerfOverlay = F16\n");
            app.settings.ring_shortcuts.mouse_buttons_video.back =
                crate::ring_shortcut::RingActionId::Key(KeyAction::VideoPerfOverlay);
            let probe = super::super::section1463_close_route_tests::install_swap(&mut app, false);
            assert_eq!(
                app.assigned_surface_for_screen(crate::keymap::OperationScreenId::Video),
                crate::app::assigned_action::AssignedSurface::NativeVideo
            );
            probe.send_event(O::OverlayInputRouting(
                crate::video::native_presenter::NativeOverlayInputRouting {
                    text_input_active: text,
                    modal_dialog_active: modal,
                    ..Default::default()
                },
            ));
            let mut key = native_key(false);
            if browser {
                key.virtual_key = 0xa6;
            }
            // The text/modal-owning presenter does not forward the physical F16 key.
            if browser || !blocked {
                probe.send_event(O::Window(E::KeyDown(key)));
            }
            let before = app.video_perf_overlay_visible;
            app.drain_native_video_source_swap_pending_events(&egui::Context::default());
            if app.video_perf_overlay_visible != (before ^ !blocked) {
                failures.push(format!("VideoPerfOverlay: pending-drain Browser={browser} text={text} modal={modal}: wrong effect"));
            }
            if app.fullscreen_idx != Some(1) {
                failures.push(format!(
                    "VideoPerfOverlay: pending-drain Browser={browser}: replacement changed"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_pending_drain_key_and_browser_use_same_source_and_target() {
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    use crate::video::{NativeVideoOutputEvent as O, native_window::NativeVideoWindowEvent as E};
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for action in [
        KeyAction::VideoVolumeUp,
        KeyAction::VideoPlayPause,
        KeyAction::RatingItem3,
    ] {
        let mut expected = None;
        for browser in [false, true] {
            let mut app = super::super::section1463_close_route_tests::fixture_for(
                DetachedWindowPurpose::Normal,
                MainReturn::Keep,
            );
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[{}]\n{} = F16\n",
                action.context().ini_name(),
                action.ini_name()
            ));
            app.settings.ring_shortcuts.mouse_buttons_video.back =
                crate::ring_shortcut::RingActionId::Key(action);
            let probe = super::super::section1463_close_route_tests::install_swap(&mut app, false);
            assert_eq!(
                app.assigned_surface_for_screen(crate::keymap::OperationScreenId::Video),
                crate::app::assigned_action::AssignedSurface::NativeVideo
            );
            let source_rating = app.get_rating(0);
            let mut key = native_key(false);
            if browser {
                key.virtual_key = 0xa6;
            }
            probe.send_event(O::Window(E::KeyDown(key)));
            app.drain_native_video_source_swap_pending_events(&egui::Context::default());
            let source_after = app.get_rating(0);
            let target_after = app.get_rating(1);
            let cached = [0, 1].map(|idx| {
                app.fs_video_player(idx)
                    .map(|p| (p.volume(), p.intent_playing()))
            });
            let after = (source_after, target_after, cached, app.fullscreen_idx);
            if source_after != source_rating
                || (action == KeyAction::RatingItem3 && target_after != 3)
            {
                failures.push(format!("{action:?}: pending-drain Browser={browser}: wrong source/target rating: {after:?}"));
            }
            if let Some(expected) = &expected {
                if &after != expected {
                    failures.push(format!(
                        "{action:?}: pending-drain Browser={browser}: {after:?} != {expected:?}"
                    ));
                }
            } else {
                expected = Some(after);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn install_prep_1406_public_scan(app: &mut App) {
    let key = app.normalize_key_for_player(0).unwrap();
    app.playback_preparation = Some(prep::PlaybackPreparation {
        owner_context_id: app.projected_viewer_context_id(),
        fs_idx: 0,
        file_path: key.file_path,
        stream_index: key.stream_index,
        resume_owed: false,
        step: prep::PreparationStep::Normalize(prep::NormalizeScan {
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress: std::sync::Arc::new(
                crate::video::normalize_scanner::NormalizeScanProgress::default(),
            ),
            rx: std::sync::mpsc::channel().1,
            target_lufs_milli: app.settings.clamped_audio_normalize_target_lufs_milli(),
            provisional_result: None,
            _join: None,
        }),
    });
    assert!(app.preparation_blocks_input(0));
}

#[test]
fn stem_1406_part_native_assigned_all_public_routes() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let action = KeyAction::VideoPartVolumeToggle;
    let mut failures = Vec::new();
    for entry in 0..PUBLIC_ENTRIES.len() {
        for (modal, enabled) in [(false, true), (true, true), (true, false)] {
            let ctx = egui::Context::default();
            let mut app = public_ready(action, false);
            app.stem_setup.part_model_for_test(true);
            app.settings.audio_stem_enabled = enabled;
            app.sync_part_configuration();
            if modal {
                app.settings.audio_normalize_enabled = true;
                install_prep_1406_public_scan(&mut app);
            }
            public_pass(&mut app, &ctx, entry, false);
            let actual = (
                app.settings.audio_stem_enabled,
                app.playback_preparation.is_some(),
            );
            let expected = (false, modal);
            if actual != expected {
                failures.push(format!(
                    "{} modal={modal} enabled={enabled}: {actual:?} != {expected:?}",
                    PUBLIC_ENTRIES[entry]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn prep_1406_public_delivery_modal_off_only_and_existing_navigation() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    for (action, enabled) in [
        (KeyAction::VideoNormalizeToggle, true),
        (KeyAction::VideoNormalizeToggle, false),
        (KeyAction::VideoAudioEffectsToggle, true),
        (KeyAction::VideoPrevFile, true),
        (KeyAction::VideoNextFile, true),
        (KeyAction::FsVideoScriptSlot1, true),
    ] {
        for entry in 0..8 {
            let ctx = egui::Context::default();
            let mut app = public_ready(action, false);
            app.settings.audio_normalize_enabled = enabled;
            install_prep_1406_public_scan(&mut app);
            if action == KeyAction::FsVideoScriptSlot1 {
                use crate::operation_script::{CompiledOperationScript, OperationScriptState};
                app.settings.operation_script_enabled = true;
                app.operation_script.state = OperationScriptState::Ready(Box::new(
                    CompiledOperationScript::compile("fn slots() { [#{slot:1,label:\"mute\",run:\"entry\"}] }\nfn entry(s) { [\"VideoMute\"] }").unwrap()
                ));
            }
            let navigation = matches!(action, KeyAction::VideoPrevFile | KeyAction::VideoNextFile);
            let (request_tx, request_rx) = std::sync::mpsc::channel();
            let (_result_tx, result_rx) = std::sync::mpsc::channel();
            if navigation {
                let other_path = app.tmp.path().join("other.mp4");
                app.items.push(GridItem::Video(other_path));
                app.rebuild_page_identities_for_test();
                app.visible_indices = if action == KeyAction::VideoPrevFile {
                    vec![1, 0]
                } else {
                    vec![0, 1]
                };
                app.details_order = app.visible_indices.clone();
                app.media_navigation_resolver = Some(crate::app::MediaNavigationResolver {
                    request_tx,
                    result_rx,
                    next_request_id: 0,
                });
            }
            let before = public_snapshot(&mut app);
            let seq = app.input_seq;
            public_pass(&mut app, &ctx, entry, false);
            if navigation {
                let allowed = matches!(entry, 0 | 6 | 7);
                assert_eq!(
                    request_rx.try_recv().is_ok(),
                    allowed,
                    "{action:?} {}",
                    PUBLIC_ENTRIES[entry]
                );
                assert_eq!(app.media_navigation_pending.is_some(), allowed);
            }
            let off = action == KeyAction::VideoNormalizeToggle && enabled;
            assert_eq!(
                app.settings.audio_normalize_enabled,
                enabled && !off,
                "{action:?} {}",
                PUBLIC_ENTRIES[entry]
            );
            if off {
                assert!(
                    app.playback_preparation.is_none(),
                    "{}",
                    PUBLIC_ENTRIES[entry]
                );
            } else if (1..=5).contains(&entry)
                || !matches!(action, KeyAction::VideoPrevFile | KeyAction::VideoNextFile)
            {
                assert!(app.playback_preparation.is_some());
                assert_eq!(
                    public_snapshot(&mut app),
                    before,
                    "{action:?} {}",
                    PUBLIC_ENTRIES[entry]
                );
                if (1..=5).contains(&entry) {
                    assert_eq!(app.input_seq, seq, "{action:?} {}", PUBLIC_ENTRIES[entry]);
                }
            }
        }
    }
}

#[test]
fn prep_1406_modal_browser_key_repeat_stays_blocked() {
    let mut app = public_ready(KeyAction::VideoNormalizeToggle, false);
    install_prep_1406_public_scan(&mut app);
    let ctx = egui::Context::default();
    for vk in [0xa6, 0xa7] {
        let mut event = native_key(true);
        event.virtual_key = vk;
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, 0, event),
            NativeVideoKeyOutcome::Blocked(NativeVideoKeyBlockReason::NormalizeModal)
        );
        assert!(app.settings.audio_normalize_enabled);
        assert!(app.playback_preparation.is_some());
    }
}

#[test]
fn normalize_toggle_1377_native_public_entries_and_shell_admission() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    for shell in [false, true] {
        for entry in 0..PUBLIC_ENTRIES.len() {
            let mut accepted = Vec::new();
            for action in [
                KeyAction::VideoAudioEffectsToggle,
                KeyAction::VideoNormalizeToggle,
            ] {
                let ctx = egui::Context::default();
                let mut app = public_ready(action, false);
                app.settings.audio_normalize_enabled = true;
                if shell {
                    app.music_vst_shell = Some(crate::app::MusicVstShell {
                        fs_idx: 0,
                        phase: crate::app::MusicVstShellPhase::Active,
                    });
                }
                public_pass(&mut app, &ctx, entry, false);
                accepted.push(if action == KeyAction::VideoAudioEffectsToggle {
                    app.audio_effects_bypassed()
                } else {
                    !app.settings.audio_normalize_enabled
                });
            }
            assert_eq!(
                accepted[0], accepted[1],
                "shell={shell} entry={}",
                PUBLIC_ENTRIES[entry]
            );
            if !shell || entry == 0 {
                assert!(accepted[1], "shell={shell} entry={}", PUBLIC_ENTRIES[entry]);
            } else if (1..8).contains(&entry) {
                assert!(
                    !accepted[1],
                    "shell={shell} entry={}",
                    PUBLIC_ENTRIES[entry]
                );
            }
        }
    }
}

#[test]
fn normalize_toggle_1377_native_modal_allows_off_key_and_assignment() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    for assigned in [false, true] {
        let mut app = ready(KeyAction::VideoNormalizeToggle);
        let key = app.normalize_key_for_player(0).unwrap();
        app.playback_preparation = Some(prep::PlaybackPreparation {
            owner_context_id: app.projected_viewer_context_id(),
            fs_idx: 0,
            file_path: key.file_path,
            stream_index: key.stream_index,
            resume_owed: false,
            step: prep::PreparationStep::Normalize(prep::NormalizeScan {
                cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                progress: std::sync::Arc::new(
                    crate::video::normalize_scanner::NormalizeScanProgress::default(),
                ),
                rx: std::sync::mpsc::channel().1,
                target_lufs_milli: app.settings.clamped_audio_normalize_target_lufs_milli(),
                provisional_result: None,
                _join: Some(std::thread::spawn(|| {})),
            }),
        });
        assert!(app.preparation_blocks_input(0));
        let probe = match app.fs_cache.get_mut(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => player.install_native_ui_probe_for_test(),
            _ => unreachable!(),
        };
        if assigned {
            assert!(matches!(
                app.run_assigned_native_video_action(
                    &ctx,
                    press(KeyAction::VideoNormalizeToggle, false),
                    RingScriptPhase::BeforeRender
                ),
                AssignedOutcome::Executed { .. }
            ));
        } else {
            assert_eq!(
                app.dispatch_native_video_key_event(&ctx, 0, native_key(false)),
                NativeVideoKeyOutcome::Action(KeyAction::VideoNormalizeToggle)
            );
        }
        assert!(!app.settings.audio_normalize_enabled);
        assert!(app.playback_preparation.is_none());
        assert_eq!(probe.drain_toasts().len(), 1);
    }
}

#[test]
fn normalize_toggle_1377_native_key_twice_and_repeat() {
    use crate::video::normalize_types::{NormalizeMeasurement, NormalizeResult};
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(KeyAction::VideoNormalizeToggle);
    assert!(!App::native_video_assigned_repeat_allowed(
        KeyAction::VideoNormalizeToggle,
        true
    ));
    let path = app.fs_video_player(0).unwrap().path().to_path_buf();
    std::fs::write(&path, b"cached measurement fixture").unwrap();
    let measurement = NormalizeMeasurement::without_range(NormalizeResult {
        gain_db: -1.9,
        integrated_lufs: -12.1,
        true_peak_db: -4.0,
        target_lufs_milli: app.settings.clamped_audio_normalize_target_lufs_milli(),
    });
    app.audio_normalize_db
        .as_ref()
        .unwrap()
        .upsert(&path, 1, &measurement)
        .unwrap()
        .unwrap();
    app.settings.audio_normalize_enabled = false;
    for (repeat, expected) in [(false, true), (true, true), (false, false)] {
        app.dispatch_native_video_key_event(&ctx, 0, native_key(repeat));
        assert_eq!(app.settings.audio_normalize_enabled, expected);
        assert!(app.playback_preparation.is_none());
    }
}

#[test]
fn assigned_native_public_music_vst_keeps_existing_pointer_and_browser_ingress_closed() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for entry in 1..8 {
        let ctx = egui::Context::default();
        let mut app = public_ready(KeyAction::VideoAudioEffectsToggle, false);
        app.music_vst_shell = Some(crate::app::MusicVstShell {
            fs_idx: 0,
            phase: crate::app::MusicVstShellPhase::Active,
        });
        let before = public_snapshot(&mut app);
        public_pass(&mut app, &ctx, entry, false);
        if public_snapshot(&mut app) != before {
            failures.push(format!("VideoAudioEffectsToggle: surface=native music-VST entry={}: existing ingress bypassed",PUBLIC_ENTRIES[entry]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_native_public_video_audio_vst_toggle_uses_existing_exception() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    let mut expected = None;
    for entry in 0..PUBLIC_ENTRIES.len() {
        let ctx = egui::Context::default();
        let mut app = public_ready(KeyAction::VideoToggleAudioMode, false);
        app.video_audio_mode = Some(0);
        app.video_audio_vst = Some(crate::app::VideoAudioVstState {
            fs_idx: 0,
            phase: crate::app::VideoAudioVstPhase::Active,
        });
        public_pass(&mut app, &ctx, entry, false);
        if app.video_audio_vst_active_for(0) || app.video_audio_mode != Some(0) {
            failures.push(format!(
                "VideoToggleAudioMode: surface=native audio-VST entry={}: did not exit only VST",
                PUBLIC_ENTRIES[entry]
            ));
        }
        let state = public_snapshot(&mut app);
        if let Some(expected) = &expected {
            if &state != expected {
                failures.push(format!("VideoToggleAudioMode: surface=native audio-VST entry={}: {state} != {expected}",PUBLIC_ENTRIES[entry]));
            }
        } else {
            expected = Some(state);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_help_request_is_observed_for_each_public_entry_and_vst_shell() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    let mut failures = Vec::new();
    for entry in 1..PUBLIC_ENTRIES.len() {
        let ctx = egui::Context::default();
        let mut app = public_ready(KeyAction::HelpShowContextShortcuts, false);
        let probe = match app.fs_cache.get_mut(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => player.install_native_ui_probe_for_test(),
            _ => unreachable!(),
        };
        public_pass(&mut app, &ctx, entry, false);
        if probe.drain_assigned_feedback_requests().0 != 1 {
            failures.push(format!("HelpShowContextShortcuts: native public entry={entry}: OpenShortcutHelp not sent once"));
        }
    }
    for context_menu in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(KeyAction::HelpShowContextShortcuts);
        app.music_vst_shell = Some(crate::app::MusicVstShell {
            fs_idx: 0,
            phase: crate::app::MusicVstShellPhase::Active,
        });
        app.fs_context_menu_idx = context_menu.then_some(0);
        let probe = match app.fs_cache.get_mut(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => player.install_native_ui_probe_for_test(),
            _ => unreachable!(),
        };
        let outcome = app.run_assigned_native_video_action(
            &ctx,
            press(KeyAction::HelpShowContextShortcuts, false),
            RingScriptPhase::BeforeRender,
        );
        if matches!(outcome, AssignedOutcome::Rejected(_))
            || probe.drain_assigned_feedback_requests().0 != 1
        {
            failures.push(format!("HelpShowContextShortcuts: native music-VST context-menu={context_menu} did not send open"));
        }
    }
    let mut app = super::super::section1463_close_route_tests::fixture_for(
        crate::app::detached_window_manager::DetachedWindowPurpose::Normal,
        crate::app::external_open::MainReturn::Keep,
    );
    app.settings.ring_shortcuts.mouse_buttons_video.back =
        crate::ring_shortcut::RingActionId::Key(KeyAction::HelpShowContextShortcuts);
    let probe = super::super::section1463_close_route_tests::install_swap(&mut app, false);
    let mut key = native_key(false);
    key.virtual_key = 0xa6;
    probe.send_event(crate::video::NativeVideoOutputEvent::Window(
        crate::video::native_window::NativeVideoWindowEvent::KeyDown(key),
    ));
    app.drain_native_video_source_swap_pending_events(&egui::Context::default());
    if probe.drain_assigned_feedback_requests().0 != 1 {
        failures
            .push("HelpShowContextShortcuts: pending native output did not receive open".into());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_rejected_body_preserves_hud_activity_request() {
    let ctx = egui::Context::default();
    let mut app = ready(KeyAction::VideoScaleFilterNext);
    app.fs_cache.remove(&0);
    let observed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sink = observed.clone();
    for _ in 0..3 {
        crate::test_ui::run_1212_pass(&ctx, egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
    }
    ctx.set_request_repaint_callback(move |_| {
        sink.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    let result = app.run_assigned_native_video_action(
        &ctx,
        press(KeyAction::VideoScaleFilterNext, false),
        RingScriptPhase::BeforeRender,
    );
    assert!(matches!(
        result,
        AssignedOutcome::Rejected("action admission")
    ));
    assert!(observed.load(std::sync::atomic::Ordering::Relaxed) > 0);
}

crate::test_parts::in_parts!(assigned_native_canonical_table_never_returns_detached_close_owner => canonical_close_part [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15 p16 p17 p18 p19 p20 p21 p22 p23 p24 p25 p26 p27 p28 p29]);
fn canonical_close_part(part: usize, parts: usize) {
    let keys = public_keys();
    assert_eq!(keys.len(), 98);
    let mut failures = Vec::new();
    for action in crate::test_parts::rows_of(keys, part, parts) {
        let mut app = super::super::section1463_close_route_tests::fixture_for(
            crate::app::detached_window_manager::DetachedWindowPurpose::Normal,
            crate::app::external_open::MainReturn::Keep,
        );
        if app
            .projected_detached_close_owner(crate::app::ViewerCloseCause::User)
            .is_none()
        {
            failures.push(format!("{action:?}: missing detached owner in fixture"));
        }
        let ctx = egui::Context::default();
        let (result, _) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            app.run_assigned_native_video_action(
                &ctx,
                press(action, false),
                RingScriptPhase::BeforeRender,
            )
        });
        if let AssignedOutcome::Executed { close_results, .. } = result {
            if !close_results.detached.is_empty() {
                failures.push(format!("{action:?}: canonical Video close owner"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_native_browser_ingress_overrides_hidden_presenter_once_and_restores_surface() {
    use crate::app::assigned_action::AssignedSurface;
    use crate::keymap::OperationScreenId as Screen;
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(0x1234, 0x1234, true);
    for forward in [false, true] {
        let ctx = egui::Context::default();
        let mut app = public_ready(KeyAction::VideoPerfOverlay, false);
        app.fs_video_player(0)
            .unwrap()
            .set_native_presenter_hidden_for_test(true);
        assert_eq!(
            app.assigned_surface(&ctx, Screen::Video),
            AssignedSurface::EguiVideo
        );
        let before = app.video_perf_overlay_visible;
        let mut key = native_key(false);
        key.virtual_key = if forward { 0xa7 } else { 0xa6 };
        let owner = native_window_input(
            &mut app,
            &ctx,
            crate::video::native_window::NativeVideoWindowEvent::KeyDown(key),
        );
        assert!(owner.is_none());
        assert_eq!(
            app.video_perf_overlay_visible, !before,
            "VideoPerfOverlay: hidden native Browser forward={forward} did not execute once"
        );
        assert_eq!(
            app.assigned_surface(&ctx, Screen::Video),
            AssignedSurface::EguiVideo
        );
        // A leaked draw request would execute again at the egui owner. The real
        // key path has already finished this native event synchronously.
        crate::test_ui::run_1212_pass(
            &ctx,
            egui::RawInput {
                focused: true,
                ..Default::default()
            },
            |ctx| {
                let result = app.handle_fs_key_input(ctx, 0, false);
                assert!(result.script_slot.is_none());
            },
        )
        .drop_without_applying_deltas();
        assert_eq!(app.video_perf_overlay_visible, !before);
    }
}

crate::test_parts::in_parts!(frame_jump_1354_native_all_public_inputs => frame_jump_native_part [p0 p1 p2 p3 p4 p5]);
fn frame_jump_native_part(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    for (action, direction, configured) in crate::test_parts::rows_of(
        [
            (KeyAction::VideoFrameJumpBackSmall, -1, 7),
            (KeyAction::VideoFrameJumpForwardSmall, 1, 7),
            (KeyAction::VideoFrameJumpBackMedium, -1, 19),
            (KeyAction::VideoFrameJumpForwardMedium, 1, 19),
            (KeyAction::VideoFrameJumpBackLarge, -1, 43),
            (KeyAction::VideoFrameJumpForwardLarge, 1, 43),
        ]
        .to_vec(),
        part,
        parts,
    ) {
        for entry in [0, 1, 6, 7, 8] {
            for counts in [(7, 19, 43), (1, 1, 1)] {
                let ctx = egui::Context::default();
                let mut app = public_ready(action, false);
                (
                    app.settings.video_frame_jump_small_frames,
                    app.settings.video_frame_jump_medium_frames,
                    app.settings.video_frame_jump_large_frames,
                ) = counts;
                let count = if counts.0 == 1 { 1 } else { configured };
                let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
                    public_pass(&mut app, &ctx, entry, false);
                });
                assert_eq!(moves, vec![(direction, count)], "{action:?} entry={entry}");
            }
        }
    }
}
#[test]
fn frame_jump_1354_native_single_frame_and_bar_preserved() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    for action in [
        KeyAction::VideoFrameStepBack,
        KeyAction::VideoFrameStepForward,
    ] {
        let ctx = egui::Context::default();
        let mut app = public_ready(action, false);
        app.settings.video_frame_jump_small_frames = 300;
        let direction = if action == KeyAction::VideoFrameStepBack {
            -1
        } else {
            1
        };
        let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
            public_pass(&mut app, &ctx, 0, false);
        });
        assert_eq!(moves, vec![(direction, 1)]);
        let epoch = app
            .fs_video_player(0)
            .unwrap()
            .native_source_epoch()
            .unwrap();
        let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
            app.handle_native_video_output_event(
                &ctx,
                0,
                epoch,
                crate::video::NativeVideoOutputEvent::FrameStep { direction },
            );
        });
        assert_eq!(moves, vec![(direction, 1)]);
    }
}

#[test]
fn timeline_range_all_native_peers_and_untrapped_order() {
    use crate::ui_fullscreen::root_key_effect_probe as probe;
    let _serial = crate::key_input::lock_test_input();
    let ranges = [
        KeyAction::VideoTimelineRangeNarrower,
        KeyAction::VideoTimelineRangeWider,
    ];
    // This branch changes the window host directly, before the resolved effect owner.
    const UNTRAPPED: &[(KeyAction, &str)] = &[
        (
            KeyAction::ToggleDetachedViewerMode,
            "direct window-host transition; no admission substitution",
        ),
        (
            KeyAction::FsMinimizeWindow,
            "legacy native window command bypasses the resolved effect trap",
        ),
        (
            KeyAction::FsQuitApplication,
            "legacy native quit command bypasses the resolved effect trap",
        ),
        (
            KeyAction::FsOpenFavoritePicker,
            "legacy picker command bypasses the resolved effect trap",
        ),
    ];
    assert_eq!(UNTRAPPED.len(), 4);
    let source: String = include_str!("native_video.rs")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let dispatch = source
        .split("fndispatch_native_video_key_event_owned(")
        .nth(1)
        .unwrap()
        .split("pub(crate)fnrequest_native_video_scale_settings")
        .next()
        .unwrap();
    let range_pos = dispatch
        .find("matches_vk_action(KeyAction::VideoTimelineRangeNarrower,&key)")
        .unwrap();
    assert_eq!(
        dispatch[range_pos..]
            .matches("matches_vk_action(KeyAction::")
            .count(),
        2,
        "existing native arm after range arms"
    );
    let resolver = source
        .split("fnresolve_native_video_key_action(")
        .nth(1)
        .unwrap()
        .split("fndispatch_native_video_key_event_owned(")
        .next()
        .unwrap();
    assert!(resolver.contains("KeyAction::VideoNextAudioTrack,KeyAction::VideoTimelineRangeNarrower,KeyAction::VideoTimelineRangeWider,]{"));

    for (action, reason) in UNTRAPPED {
        assert!(!reason.is_empty());
        assert!(
            resolver.find(&format!("KeyAction::{action:?}")).unwrap()
                < resolver
                    .find("KeyAction::VideoTimelineRangeNarrower")
                    .unwrap()
        );
        assert!(dispatch.find(&format!("KeyAction::{action:?}")).unwrap() < range_pos);
    }
    let fresh = |action| {
        let mut app = public_ready(action, false);
        let path = app.fs_video_player(0).unwrap().path().clone();
        let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
            path.clone(),
            Some(1),
            Some(1),
            None,
        );
        app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Waveform;
        app.settings.video_seek_strip_waveform_span_secs = 30.0;
        app.seed_video_seek_strip_context_for_test(path, worker, 1, 9, 2);
        app
    };
    let press = |app: &mut App, keys: &[KeyAction]| {
        let ini: String = keys
            .iter()
            .map(|k| format!("[{}]\n{} = F16\n", k.context().ini_name(), k.ini_name()))
            .collect();
        app.keymap = crate::keymap::Keymap::from_ini_str(&ini);
        let ctx = egui::Context::default();
        let (outcome, _) = probe::capture_admissions(|| {
            app.dispatch_native_video_key_event(&ctx, 0, native_key(false))
        });
        assert_eq!(app.settings.video_seek_strip_waveform_span_secs, 30.0);
        assert_eq!(app.settings.music_timeline_row_secs(), 30.0);
        outcome
    };
    // Rows share one App; see assert_peers_keep_shared_press for the two checks against
    // state left by an earlier row.
    let mut accepted = std::collections::BTreeSet::new();
    let mut rejected = Vec::new();
    let mut shared = fresh(ranges[0]);
    // Keys added later yield to every earlier key, and to each other in this order.
    let added = [ranges[0], ranges[1], KeyAction::FsResetView];
    for old in probe::press_peers(crate::keymap::FS_VIDEO_ACTIVE_SCOPES, &added) {
        if UNTRAPPED.iter().any(|(key, _)| *key == old) {
            continue;
        }
        if press(&mut shared, &[old]) != NativeVideoKeyOutcome::Action(old) {
            rejected.push(old);
            continue;
        }
        accepted.insert(old.ini_name());
        for new in added {
            let both = press(&mut shared, &[old, new]);
            assert_eq!(
                both,
                NativeVideoKeyOutcome::Action(old),
                "{old:?} lost to {new:?}"
            );
            let alone = press(&mut shared, &[new]);
            assert_eq!(
                alone,
                NativeVideoKeyOutcome::Action(new),
                "state left by {old:?} blocks {new:?}"
            );
        }
    }
    for range in ranges {
        assert_eq!(
            press(&mut shared, &[range, KeyAction::FsResetView]),
            NativeVideoKeyOutcome::Action(range)
        );
    }
    // The App owns the process-wide test locks: drop it before building a fresh one.
    drop(shared);
    for old in rejected {
        assert_ne!(
            press(&mut fresh(old), &[old]),
            NativeVideoKeyOutcome::Action(old),
            "state left by an earlier row hid {old:?}"
        );
    }
    assert!(!accepted.is_empty());
    for required in [
        KeyAction::FsJumpFirst,
        KeyAction::FsJumpLast,
        KeyAction::VideoNextFile,
        KeyAction::VideoPlayPause,
        KeyAction::VideoBookmark,
        KeyAction::VideoToggleAudioMode,
        KeyAction::VideoNextAudioTrack,
    ] {
        assert!(
            accepted.contains(required.ini_name()),
            "missing {required:?}"
        );
    }
}

#[cfg(all(test, windows))]
use crate::app::playback_preparation as prep;
