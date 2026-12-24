//! Native key and resolved action parity; no real playback or external tools.
use super::*;
use crate::app::assigned_action::{AssignedOutcome, AssignedPress, RingScriptPhase};
fn ready(action: KeyAction) -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("native-assigned.mp4");
    app.items = vec![GridItem::Video(path.clone())];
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
    app
}
fn press(action: KeyAction, repeat: bool) -> AssignedPress {
    AssignedPress {
        screen: crate::keymap::OperationScreenId::Video,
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
                    app.normalize_state = Some(crate::app::normalize::NormalizeScanState {
                        owner_context_id: app.projected_viewer_context_id(),
                        fs_idx: 0,
                        stream_index: 1,
                        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        progress: std::sync::Arc::new(
                            crate::video::normalize_scanner::NormalizeScanProgress::default(),
                        ),
                        rx: std::sync::mpsc::channel().1,
                        was_playing: false,
                        file_path: app.items[0].file_operation_path().unwrap().to_path_buf(),
                        target_lufs_milli: -14_000,
                        provisional_applied: false,
                        provisional_result: None,
                        _join: std::thread::spawn(|| {}),
                    });
                    if !app.normalize_scan_is_modal_for_current_player(0) {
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
