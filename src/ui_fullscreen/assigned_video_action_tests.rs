//! A4 resolved egui owner delivery, independent of the release/candidate gate.
use super::*;
mod reset_view_1391_tests;
use crate::app::assigned_action::{
    AssignedOutcome, AssignedPress, AssignedSurface, RingScriptPhase,
};
use crate::assigned_route::{AssignmentInput, action_screens, canonical};
use crate::keymap::{KeyTrigger, OperationScreenId as Screen};
use crate::ring_shortcut::RingActionId;
fn keys() -> Vec<KeyAction> {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|k| {
            k.is_user_facing()
                && k.trigger() == KeyTrigger::Press
                && action_screens(*k).contains(&Screen::Video)
                && matches!(
                    canonical(RingActionId::Key(*k), Screen::Video, AssignmentInput::Ring),
                    RingActionId::Key(_)
                )
        })
        .collect()
}
fn press(action: KeyAction, music: bool) -> AssignedPress {
    AssignedPress {
        screen: Screen::Video,
        surface: if music {
            AssignedSurface::Music
        } else {
            AssignedSurface::EguiVideo
        },
        action,
        operation_id: None,
        repeat: false,
        source: "A4-egui-owner",
    }
}
fn fixture(ctx: &egui::Context, action: KeyAction, music: bool) -> crate::app::AppTestEnvForTest {
    let mut app = assigned_image_action_tests::ready(ctx, action);
    if action == KeyAction::VideoNormalizeToggle {
        // A toggle-off fixture exercises routing without starting a scan worker.
        app.settings.audio_normalize_enabled = true;
    }
    if action == KeyAction::VideoPartVolumeToggle {
        app.settings.audio_stem_enabled = true;
        app.sync_part_configuration();
    }
    let path = app
        .tmp
        .path()
        .join(if music { "media.flac" } else { "media.mp4" });
    app.items[1] = if music {
        GridItem::Audio(path)
    } else {
        GridItem::Video(path)
    };
    app.rebuild_page_identities_for_test();
    app.visible_indices = (0..app.items.len()).collect();
    app.details_order = app.visible_indices.clone();
    assert_eq!(
        app.assigned_surface(ctx, Screen::Video),
        if music {
            AssignedSurface::Music
        } else {
            AssignedSurface::EguiVideo
        }
    );
    app
}
#[test]
fn assigned_video_egui_table_never_returns_unknown_for_any_surface() {
    let mut failures = Vec::new();
    for music in [false, true] {
        for action in keys() {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx, action, music);
            let (_, _) = root_key_effect_probe::capture(|| {
                crate::test_ui::run_1212_pass(
                    &ctx,
                    egui::RawInput {
                        focused: true,
                        ..Default::default()
                    },
                    |ctx| {
                        let result = app.run_assigned_action(
                            ctx,
                            press(action, music),
                            RingScriptPhase::DrawOwned,
                        );
                        if matches!(result, AssignedOutcome::Rejected("unknown action")) {
                            failures.push(format!(
                                "{action:?}: surface=egui music={music} entry=owner: unknown"
                            ));
                        }
                    },
                )
                .drop_without_applying_deltas();
            });
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_video_egui_common_effects_match_first_key_and_have_observable_effect() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for music in [false, true] {
        for action in [
            KeyAction::HelpShowContextShortcuts,
            KeyAction::RatingItem3,
            KeyAction::FsBackToList,
        ] {
            let mut expected = None;
            for assigned in [false, true] {
                let ctx = egui::Context::default();
                let mut app = fixture(&ctx, action, music);
                let events = if assigned {
                    vec![]
                } else {
                    vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]
                };
                crate::test_ui::run_1212_pass(&ctx, egui::RawInput{focused:true,events,..Default::default()},|ctx|{
let result=if assigned{
let request=app.assigned_image_draw_input(action,None,false,"A4-egui-owner");
let mut frame=FsScriptFrame::default();app.collect_fs_script_slot(&mut frame,Some(request),FsScriptEntry::Pointer);
let mut result=FsKeyAction::default();let destination = app.page_turn_destination(); app.finish_fs_script_frame(ctx, destination,&mut frame,&mut result,&mut None,false,false);result
}else{app.handle_fs_key_input(ctx,1,false)};
let worked=match action{KeyAction::HelpShowContextShortcuts=>app.show_context_shortcuts_help,KeyAction::RatingItem3=>app.get_rating(1)==3,_=>result.close || result.close_to_page_list};
if !worked{failures.push(format!("{action:?}: surface=egui music={music} assigned={assigned}: no effect"));}
let state=(app.show_context_shortcuts_help,app.get_rating(1),result.close,result.close_to_page_list);
if let Some(expected)=expected{if state!=expected{failures.push(format!("{action:?}: surface=egui music={music} entry=owner: mismatch {state:?} != {expected:?}"));}}else{expected=Some(state);}
}).drop_without_applying_deltas();
                crate::key_input::clear_test_frame();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_video_music_rejects_video_only_tools_and_preserves_no_repeat_policy() {
    let ctx = egui::Context::default();
    let app = fixture(&ctx, KeyAction::VideoPlayPause, true);
    assert!(!app.assigned_egui_video_rejects_repeat(1, KeyAction::VideoPlayPause));
    for action in [
        KeyAction::VideoRotateCw,
        KeyAction::VideoFrameStepForward,
        KeyAction::VideoFrameJumpBackSmall,
        KeyAction::VideoFrameJumpForwardSmall,
        KeyAction::VideoFrameJumpBackMedium,
        KeyAction::VideoFrameJumpForwardMedium,
        KeyAction::VideoFrameJumpBackLarge,
        KeyAction::VideoFrameJumpForwardLarge,
        KeyAction::VideoPerfOverlay,
        KeyAction::VideoSeekStripToggle,
        KeyAction::VideoAnime4kRemeasure,
    ] {
        assert!(
            !app.assigned_egui_video_owner_allowed(&ctx, 1, action, false),
            "{action:?}: surface=music entry=owner"
        );
    }
    assert!(app.assigned_egui_video_rejects_repeat(1, KeyAction::VideoAudioEffectsToggle));
}

fn add_player(app: &mut App, path: std::path::PathBuf) {
    let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
    drop(player.take_native_output());
    assert!(player.native_source_epoch().is_none());
    app.fs_cache.insert(
        1,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
}
fn key_event(repeat: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::F16,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers::NONE,
    }
}
crate::test_parts::in_parts!(assigned_video_egui_text_ime_modal_front_menu_and_normalize_matrix_matches_key_handler => video_egui_owner_matrix [p0 p1 p2 p3 p4 p5 p6]);
fn video_egui_owner_matrix(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for mode in [
        "normal",
        "text",
        "ime",
        "modal",
        "normalize",
        "front-menu",
        "normalize-front-menu",
    ] {
        for music in [false, true] {
            if mode.starts_with("normalize") && !music {
                continue;
            }
            for action in crate::test_parts::rows_of(keys(), part, parts) {
                if mode == "normal"
                    && !matches!(action, KeyAction::FsJumpFirst | KeyAction::FsJumpLast)
                {
                    continue;
                }
                let mut expected = None;
                for assigned in [false, true] {
                    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let ctx = egui::Context::default();
                        let mut app = fixture(&ctx, action, music);
                        if mode.starts_with("normalize") {
                            let path = app.items[1].file_operation_path().unwrap().to_path_buf();
                            add_player(&mut app, path.clone());
                            app.playback_preparation = Some(prep::PlaybackPreparation {
owner_context_id: app.projected_viewer_context_id_for_test(),
fs_idx: 1,
file_path: path,
stream_index: 1,
resume_owed: false,
step: prep::PreparationStep::Normalize(prep::NormalizeScan {
cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                                    false,
                                )),
progress: std::sync::Arc::new(
                                    crate::video::normalize_scanner::NormalizeScanProgress::default(
                                    ),
                                ),
rx: std::sync::mpsc::channel().1,
target_lufs_milli: -14000,
provisional_result: None,
_join: Some(std::thread::spawn(|| {})),
}),
});
                            assert!(app.music_normalize_modal_active(1));
                        }
                        let (state, effects) = root_key_effect_probe::capture(|| {
                            let mut state = String::new();
                            crate::test_ui::run_1212_pass(&ctx, egui::RawInput{focused:true,events:if assigned {vec![]}else{vec![key_event(false)]},..Default::default()},|ctx|{
if mode=="text" || mode=="ime" {crate::keyboard_input::cache_keyboard_owner(ctx,crate::keyboard_input::KeyboardOwner::TextInput{viewport:ctx.viewport_id(),widget_id:egui::Id::unique("A4-text"),phase:if mode=="ime" {crate::keyboard_input::TextInputPhase::ImeComposing}else{crate::keyboard_input::TextInputPhase::Focused}});}
if mode=="modal" {app.show_preferences=true;crate::keyboard_input::cache_keyboard_owner(ctx,crate::keyboard_input::KeyboardOwner::Modal);}
if mode.contains("front-menu") {egui::Popup::open_id(ctx, egui::Id::unique("A4-front-menu")); assert!(app.fs_navigation_front_menu_presented(ctx));}
let result=if assigned {match app.run_assigned_action(ctx,press(action, music),RingScriptPhase::DrawOwned){AssignedOutcome::Fullscreen{action,..}=>action,_=>FsKeyAction::default()}}else{app.handle_fs_key_input(ctx,1,false)};
if mode=="normal" && matches!(action, KeyAction::FsJumpFirst | KeyAction::FsJumpLast) {
    assert!(result.jump_to.is_some(), "{action:?}: music={music} assigned={assigned}: normal jump has no target");
}
let rating=app.get_rating(1);state=format!("{:?}|{:?}|{}|{}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",app.fullscreen_idx,result.page_nav,result.close,result.close_to_page_list,app.show_context_shortcuts_help,app.settings.always_on_top,rating,app.settings.fullscreen_side_panel_mode,app.fs_feedback_toast.as_ref().map(|t|&t.0),result.jump_to,result.ctrl_nav,result.book_nav,result.mouse_nav,ends_on(&app,&result));
}).drop_without_applying_deltas();
                            let delta = match action {
                                KeyAction::VideoTimelineRangeNarrower => Some(-1),
                                KeyAction::VideoTimelineRangeWider => Some(1),
                                _ => None,
                            };
                            if let Some(delta) = delta {
                                // Like Ctrl+wheel and the speed keys, an unrelated popup
                                // does not stop the music view.
                                let expected = if music && mode == "front-menu" {
                                    crate::ui_music_timeline::step_row_secs(30.0, delta)
                                } else {
                                    30.0
                                };
                                assert_eq!(app.settings.music_timeline_row_secs(), expected);
                            }
                            format!("{state}|{}", app.settings.music_timeline_row_secs())
                        });
                        crate::key_input::clear_test_frame();
                        (
                            state,
                            root_key_effect_probe::normalize_fixture_effects(
                                effects,
                                app.tmp.path(),
                            ),
                        )
                    }));
                    match attempt {Ok(actual)=>{if let Some(expected)=&expected {if &actual!=expected {failures.push(format!("{action:?}: surface=egui music={music} mode={mode} entry=owner: {actual:?} != {expected:?}"));}}else{expected=Some(actual);}},Err(_)=>failures.push(format!("{action:?}: surface=egui music={music} mode={mode} assigned={assigned}: panic"))}
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_video_music_browser_repeats_share_context_with_first_press() {
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for action in [
        KeyAction::VideoPlayPause,
        KeyAction::VideoAudioEffectsToggle,
    ] {
        let mut expected = None;
        for assigned in [false, true] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx, action, true);
            let path = app.items[1].file_operation_path().unwrap().to_path_buf();
            add_player(&mut app, path);
            let initial = (
                app.fs_video_player(1).unwrap().intent_playing(),
                app.audio_effects_bypassed(),
            );
            let mut states = Vec::new();
            for repeat in [false, true] {
                crate::test_ui::run_1212_pass(
                    &ctx,
                    egui::RawInput {
                        focused: true,
                        events: vec![key_event(repeat)],
                        ..Default::default()
                    },
                    |ctx| {
                        assert_eq!(
                            ctx.input(|i| i.events.iter().find_map(|e| {
                                if let egui::Event::Key { repeat, .. } = e {
                                    Some(*repeat)
                                } else {
                                    None
                                }
                            })),
                            Some(repeat)
                        );
                        if assigned {
                            let mut input = press(action, true);
                            input.repeat = repeat;
                            app.run_assigned_action(ctx, input, RingScriptPhase::DrawOwned);
                        } else {
                            app.handle_fs_key_input(ctx, 1, false);
                        }
                        states.push((
                            app.fs_video_player(1).unwrap().intent_playing(),
                            app.audio_effects_bypassed(),
                        ));
                    },
                )
                .drop_without_applying_deltas();
                crate::key_input::clear_test_frame();
            }
            if states[0] == initial {
                failures.push(format!("{action:?}: surface=music entry=Browser assigned={assigned}: first press no effect"));
            }
            if action == KeyAction::VideoPlayPause && states[1] != initial {
                failures.push(format!("{action:?}: surface=music entry=Browser assigned={assigned}: repeat not accepted"));
            }
            if action == KeyAction::VideoAudioEffectsToggle && states[1] != states[0] {
                failures.push(format!("{action:?}: surface=music entry=Browser assigned={assigned}: no-repeat action repeated"));
            }
            if let Some(expected) = &expected {
                if &states != expected {
                    failures.push(format!("{action:?}: surface=music entry=Browser: mismatch {states:?} != {expected:?}"));
                }
            } else {
                expected = Some(states);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_video_mode_identity_expires_without_index_or_path_change() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx, KeyAction::HelpShowContextShortcuts, false);
    crate::test_ui::run_1212_pass(
        &ctx,
        egui::RawInput {
            focused: true,
            ..Default::default()
        },
        |ctx| {
            let mut frame = FsScriptFrame::default();
            let request = app.assigned_image_draw_input(
                KeyAction::HelpShowContextShortcuts,
                None,
                false,
                "A4-before-mode-switch",
            );
            app.collect_fs_script_slot(&mut frame, Some(request), FsScriptEntry::Pointer);
            app.video_audio_mode = Some(1);
            let mut action = FsKeyAction::default();
            let destination = app.page_turn_destination();
            app.finish_fs_script_frame(
                ctx,
                destination,
                &mut frame,
                &mut action,
                &mut None,
                false,
                false,
            );
            assert!(
                !app.show_context_shortcuts_help,
                "HelpShowContextShortcuts: surface=video-audio entry=owner: stale mode request ran"
            );
        },
    )
    .drop_without_applying_deltas();
}

#[test]
fn assigned_video_body_inventory_is_checked_before_runtime_owner_rejection() {
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for action in keys() {
        for music in [false, true] {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let ctx = egui::Context::default();
                let mut app = fixture(&ctx, action, music);
                let (body, _) = root_key_effect_probe::capture(|| {
                    let mut body = super::assigned_image_action::ImageActionResult::Unknown;
                    crate::test_ui::run_1212_pass(
                        &ctx,
                        egui::RawInput {
                            focused: true,
                            ..Default::default()
                        },
                        |ctx| {
                            app.keyboard_owner_for_pass(ctx);
                            body = app.apply_assigned_egui_video_action(
                                ctx,
                                1,
                                action,
                                if music {
                                    VideoKeyActionSurface::EguiMusic
                                } else {
                                    VideoKeyActionSurface::EguiVideo
                                },
                                &mut FsKeyAction::default(),
                                false,
                            );
                        },
                    )
                    .drop_without_applying_deltas();
                    body
                });
                body
            }));
            match result {
                Ok(super::assigned_image_action::ImageActionResult::Unknown) => {
                    failures.push(format!(
                        "{action:?}: surface=egui music={music} entry=resolved-body: missing body"
                    ))
                }
                Err(_) => failures.push(format!(
                    "{action:?}: surface=egui music={music} entry=resolved-body: panic"
                )),
                _ => {}
            }
            crate::key_input::clear_test_frame();
        }
    }
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx, KeyAction::FsZoomIn, false);
    assert_eq!(
        app.apply_assigned_egui_video_action(
            &ctx,
            1,
            KeyAction::FsZoomIn,
            VideoKeyActionSurface::EguiVideo,
            &mut FsKeyAction::default(),
            false,
        ),
        super::assigned_image_action::ImageActionResult::Unknown
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn public_raw(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        focused: true,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        events,
        ..Default::default()
    }
}
fn public_pointer(button: egui::PointerButton, pressed: bool, pos: egui::Pos2) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}
fn configure_public(app: &mut App, action: KeyAction) {
    use crate::ring_shortcut::{MouseGestureBinding, MouseGestureDirection, RingDirection};
    let action = RingActionId::Key(action);
    app.settings.ring_shortcuts.mouse_buttons_video.back = action.clone();
    app.settings.ring_shortcuts.mouse_buttons_video.forward = action.clone();
    app.settings.ring_shortcuts.mouse_buttons_video.middle = action.clone();
    app.settings.ring_shortcuts.mouse_buttons_image.back = action.clone();
    app.settings.ring_shortcuts.mouse_buttons_image.forward = action.clone();
    app.settings.ring_shortcuts.mouse_buttons_image.middle = action.clone();
    app.settings.ring_shortcuts.video.slots[RingDirection::Right.slot_index()] = action.clone();
    app.settings.ring_shortcuts.video.slots[RingDirection::Up.slot_index()] = action.clone();
    app.settings.ring_shortcuts.mouse_gestures_video.bindings = vec![MouseGestureBinding::new(
        vec![MouseGestureDirection::Right],
        action.clone(),
    )];
    app.settings.ring_shortcuts.mouse_gestures_edit.bindings = vec![MouseGestureBinding::new(
        vec![MouseGestureDirection::Right],
        action,
    )];
}
fn public_frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> FsKeyAction {
    let expected_repeat = events.iter().find_map(|event| {
        if let egui::Event::Key { repeat, .. } = event {
            Some(*repeat)
        } else {
            None
        }
    });
    let mut result = FsKeyAction::default();
    crate::test_ui::run_1212_ui(&ctx, public_raw(events), |ui| {
        let ctx = ui.ctx().clone();
        if let Some(expected) = expected_repeat {
            assert_eq!(
                ctx.input(|i| i.events.iter().find_map(|event| {
                    if let egui::Event::Key { repeat, .. } = event {
                        Some(*repeat)
                    } else {
                        None
                    }
                })),
                Some(expected)
            );
        }
        result = app.handle_fs_key_input(&ctx, 1, false);
        let mut frame = FsScriptFrame::default();
        app.collect_fs_script_slot(
            &mut frame,
            result.script_slot.take(),
            FsScriptEntry::Pointer,
        );
        if app.fullscreen_idx.is_some() && !result.navigation_already_accepted() {
            let (pointer, _) = wheel_frame_tests::actual_merge(app, ui, false);
            app.collect_fs_script_slot(&mut frame, pointer.script_slot, FsScriptEntry::Pointer);
        }
        let destination = app.page_turn_destination();
        app.finish_fs_script_frame(
            &ctx,
            destination,
            &mut frame,
            &mut result,
            &mut None,
            false,
            false,
        );
    })
    .drop_without_applying_deltas();
    crate::key_input::clear_test_frame();
    result
}
fn public_entry(app: &mut App, ctx: &egui::Context, route: usize) -> FsKeyAction {
    use crate::ring_shortcut::{RightDragContext, RightDragMode};
    let pos = egui::pos2(300.0, 200.0);
    match route {
        0 => public_frame(app, ctx, vec![key_event(false)]),
        1 | 2 => public_frame(
            app,
            ctx,
            vec![public_pointer(
                if route == 1 {
                    egui::PointerButton::Extra1
                } else {
                    egui::PointerButton::Extra2
                },
                true,
                pos,
            )],
        ),
        3 | 4 => {
            crate::take_pending_mouse_nav();
            crate::inject_browser_keydown_for_test(route == 4, false);
            public_frame(app, ctx, vec![])
        }
        5 => public_frame(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(pos),
                public_pointer(egui::PointerButton::Middle, true, pos),
                public_pointer(egui::PointerButton::Middle, false, pos),
            ],
        ),
        6 | 7 => {
            app.settings.ring_shortcuts.set_right_drag_mode(
                RightDragContext::VideoFullscreen,
                if route == 6 {
                    RightDragMode::RingShortcut
                } else {
                    RightDragMode::MouseGesture
                },
            );
            public_frame(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    public_pointer(egui::PointerButton::Secondary, true, pos),
                ],
            );
            if let Some(flick) = &mut app.mouse_ring_flick {
                flick.start_time = std::time::Instant::now() - std::time::Duration::from_secs(1);
            }
            if let Some(gesture) = &mut app.mouse_gesture {
                gesture.start_time = std::time::Instant::now() - std::time::Duration::from_secs(1);
            }
            let end = pos + egui::vec2(100.0, 0.0);
            public_frame(app, ctx, vec![egui::Event::PointerMoved(end)]);
            public_frame(
                app,
                ctx,
                vec![public_pointer(egui::PointerButton::Secondary, false, end)],
            )
        }
        8 => {
            use crate::gamepad::{PadButton, PadEvent};
            app.settings.gamepad_enabled = true;
            app.note_viewer_input_surface_for_test();
            for events in [
                vec![
                    PadEvent::ButtonPressed(PadButton::West),
                    PadEvent::ButtonPressed(PadButton::DPadUp),
                ],
                vec![PadEvent::ButtonReleased(PadButton::West)],
            ] {
                for event in events {
                    app.gamepad.push_for_test(event);
                }
                crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                    let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
                    app.dispatch_gamepad_batch(ctx, batch);
                })
                .drop_without_applying_deltas();
            }
            FsKeyAction::default()
        }
        _ => unreachable!(),
    }
}
fn public_fixture(
    ctx: &egui::Context,
    action: KeyAction,
    surface: usize,
) -> crate::app::AppTestEnvForTest {
    let mut app = fixture(ctx, action, surface == 2);
    let path = app.items[1].file_operation_path().unwrap().to_path_buf();
    add_player(&mut app, path);
    if surface == 1 {
        app.video_audio_mode = Some(1);
    }
    configure_public(&mut app, action);
    assert_eq!(
        app.assigned_surface(ctx, Screen::Video),
        if surface == 0 {
            AssignedSurface::EguiVideo
        } else {
            AssignedSurface::Music
        }
    );
    app
}
/// The key handler returns before reporting a rebase when it leaves audio mode.
/// Compare the page the pass ends on; the assigned entry's own report is checked separately.
fn ends_on(app: &App, result: &FsKeyAction) -> Option<usize> {
    match result.page_transition {
        FsKeyPageTransition::Unchanged => app.fullscreen_idx,
        FsKeyPageTransition::Rebased { idx } => Some(idx),
        FsKeyPageTransition::Closed => None,
    }
}
fn public_state(app: &mut App, result: &FsKeyAction) -> String {
    let player = app.fs_video_player(1).map(|p| {
        (
            p.volume(),
            p.intent_playing(),
            p.is_muted(),
            p.playback_speed(),
        )
    });
    let rating = app.get_rating(1);
    let ends_on = ends_on(app, result);
    format!(
        "{:?}|{:?}|{}|{}|{:?}|{:?}|{:?}|{}|{}|{}|{:?}|{:?}|{}|{:?}|{:?}|{:?}",
        app.fullscreen_idx,
        result.page_nav,
        result.close,
        result.close_to_page_list,
        result.jump_to,
        result.ctrl_nav,
        result.book_nav,
        app.show_context_shortcuts_help,
        rating,
        app.audio_effects_bypassed(),
        player,
        app.video_audio_mode,
        app.video_perf_overlay_visible,
        app.settings.fullscreen_side_panel_mode,
        result.mouse_nav,
        ends_on
    )
}
#[cfg(windows)]
crate::test_parts::in_parts!(assigned_video_audio_mode_enter_changes_state_and_reports_rebase => audio_mode_enter_part [key assigned]);
#[cfg(windows)]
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
        let mut app = public_fixture(&ctx, KeyAction::VideoToggleAudioMode, 0);
        let path = app.items[1].file_operation_path().unwrap().to_path_buf();
        let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        // Keep the real native-output owner for admission, with no real window.
        // Hidden output leaves the egui key handler as the execution surface.
        player.set_native_presenter_hwnd_for_test(0x1234);
        player.set_native_presenter_hidden_for_test(true);
        app.fs_cache.insert(
            1,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        assert_eq!(
            app.assigned_surface(&ctx, Screen::Video),
            AssignedSurface::EguiVideo
        );
        assert_ne!(app.fs_video_player(1).unwrap().native_presenter_hwnd(), 0);
        assert_eq!(app.video_audio_mode, None);
        crate::test_ui::run_1212_pass(
            &ctx,
            public_raw(if assigned {
                vec![]
            } else {
                vec![egui::Event::Key {
                    key: egui::Key::F16,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            }),
            |ctx| {
                let result = if assigned {
                    let AssignedOutcome::Fullscreen { action, .. } = app.run_assigned_action(
                        ctx,
                        press(KeyAction::VideoToggleAudioMode, false),
                        RingScriptPhase::DrawOwned,
                    ) else {
                        panic!("entering audio mode rejected");
                    };
                    assert_eq!(
                        action.page_transition,
                        FsKeyPageTransition::Rebased { idx: 1 }
                    );
                    action
                } else {
                    let action = app.handle_fs_key_input(ctx, 1, false);
                    // Physical handler returns immediately after the mode switch.
                    assert_eq!(action.page_transition, FsKeyPageTransition::Unchanged);
                    action
                };
                assert_eq!(app.video_audio_mode, Some(1));
                assert_eq!(app.fullscreen_idx, Some(1));
                assert_eq!(ends_on(&app, &result), Some(1));
                assert_eq!(
                    app.assigned_surface(ctx, Screen::Video),
                    AssignedSurface::Music
                );
            },
        )
        .drop_without_applying_deltas();
    }
}

#[test]
fn assigned_video_audio_mode_exit_reports_rebase() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::VideoToggleAudioMode, 1);
    assert_eq!(app.video_audio_mode, Some(1));
    crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
        let outcome = app.run_assigned_action(
            ctx,
            press(KeyAction::VideoToggleAudioMode, true),
            RingScriptPhase::DrawOwned,
        );
        let AssignedOutcome::Fullscreen { action, .. } = outcome else {
            panic!("leaving audio mode was rejected");
        };
        assert_eq!(
            action.page_transition,
            FsKeyPageTransition::Rebased { idx: 1 }
        );
    })
    .drop_without_applying_deltas();
    assert_eq!(app.video_audio_mode, None);
}
crate::test_parts::in_parts!(assigned_video_public_keyboard_buttons_browser_middle_ring_gesture_and_pad_match_table_effects => video_public_entries [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15 p16 p17 p18 p19 p20 p21]);
fn video_public_entries(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for surface in 0..3 {
        for action in crate::test_parts::rows_of(keys(), part, parts) {
            if surface == 0 && action == KeyAction::UndoLastAction {
                continue;
            } // MusicOnly is the explicit assignment contract.
            let mut expected = None;
            for route in 0..9 {
                // These pad actions finish navigation immediately, while the key
                // drawing owner returns a request. Close/navigation owner parity is
                // covered separately, without opening nonexistent fixture files.
                if route == 8
                    && matches!(
                        action,
                        KeyAction::FsBackToList
                            | KeyAction::FsJumpFirst
                            | KeyAction::FsJumpLast
                            | KeyAction::FsListOrderPrev
                            | KeyAction::FsListOrderNext
                            | KeyAction::VideoPrevFile
                            | KeyAction::VideoNextFile
                    )
                {
                    continue;
                }
                if surface == 0 && (route == 6 || route == 7) {
                    continue;
                } // Native owns video right-drag ingress.
                let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let ctx = egui::Context::default();
                    let mut app = public_fixture(&ctx, action, surface);
                    let (state, effects) = root_key_effect_probe::capture(|| {
                        let result = public_entry(&mut app, &ctx, route);
                        public_state(&mut app, &result)
                    });
                    crate::take_pending_mouse_nav();
                    (
                        state,
                        root_key_effect_probe::normalize_fixture_effects(effects, app.tmp.path()),
                    )
                }));
                match attempt {
                    Ok(actual) => {
                        if let Some(expected) = &expected {
                            if &actual != expected {
                                failures.push(format!("{action:?}: surface={surface} public-entry={route}: {actual:?} != {expected:?}"));
                            }
                        } else {
                            expected = Some(actual);
                        }
                    }
                    Err(_) => failures.push(format!(
                        "{action:?}: surface={surface} public-entry={route}: panic"
                    )),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_video_public_pad_and_pointer_representatives_have_positive_effects_once() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for surface in 0..3 {
        for action in [
            KeyAction::RatingItem3,
            KeyAction::VideoVolumeUp,
            KeyAction::VideoPlayPause,
            KeyAction::VideoAudioEffectsToggle,
        ] {
            let mut expected = None;
            for route in 0..9 {
                if surface == 0 && (route == 6 || route == 7) {
                    continue;
                } // Native owns video right-drag ingress.
                let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let ctx = egui::Context::default();
                    let mut app = public_fixture(&ctx, action, surface);
                    let before = public_state(&mut app, &FsKeyAction::default());
                    let result = public_entry(&mut app, &ctx, route);
                    let state = public_state(&mut app, &result);
                    if state == before {
                        failures.push(format!("{action:?}: surface={surface} public-entry={route}: expected effect missing"));
                    }
                    public_frame(&mut app, &ctx, vec![]);
                    let after = public_state(&mut app, &FsKeyAction::default());
                    if after != state {
                        failures.push(format!(
                            "{action:?}: surface={surface} public-entry={route}: replayed next pass"
                        ));
                    }
                    crate::take_pending_mouse_nav();
                    state
                }));
                match attempt {
                    Ok(actual) => {
                        if let Some(expected) = &expected {
                            if &actual != expected {
                                failures.push(format!("{action:?}: surface={surface} public-entry={route}: {actual:?} != {expected:?}"));
                            }
                        } else {
                            expected = Some(actual);
                        }
                    }
                    Err(_) => failures.push(format!(
                        "{action:?}: surface={surface} public-entry={route}: panic"
                    )),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_video_overview_and_edit_inheritance_cannot_execute_public_key_assignments() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for surface in 0..3 {
        for overview in [false, true] {
            for route in 1..9 {
                let ctx = egui::Context::default();
                let mut app = if overview {
                    assigned_image_action_tests::ready(&ctx, KeyAction::RatingItem3)
                } else {
                    public_fixture(&ctx, KeyAction::RatingItem3, surface)
                };
                if overview {
                    configure_public(&mut app, KeyAction::RatingItem3);
                    let mut opened = false;
                    crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                        opened = app.open_page_overview_for_viewer(ctx);
                    })
                    .drop_without_applying_deltas();
                    if !opened {
                        failures.push(format!("RatingItem3: surface={surface} public-entry={route}: overview fixture unavailable"));
                        continue;
                    }
                    let path = app.tmp.path().join(if surface == 2 {
                        "inherited.flac"
                    } else {
                        "inherited.mp4"
                    });
                    app.items[1] = if surface == 2 {
                        GridItem::Audio(path.clone())
                    } else {
                        GridItem::Video(path.clone())
                    };
                    app.rebuild_page_identities_for_test();
                    add_player(&mut app, path);
                    if surface == 1 {
                        app.video_audio_mode = Some(1);
                    }
                } else {
                    app.erase_mode = true;
                }
                let before = app.get_rating(1);
                public_entry(&mut app, &ctx, route);
                if app.get_rating(1) != before {
                    failures.push(format!("RatingItem3: surface={surface} public-entry={route}: inherited Key executed overview={overview}"));
                }
                crate::take_pending_mouse_nav();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_video_public_browser_repeat_uses_one_context_and_surface_policy() {
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for surface in 0..3 {
        for action in [
            KeyAction::VideoPlayPause,
            KeyAction::VideoAudioEffectsToggle,
        ] {
            let mut expected = None;
            for route in 0..3 {
                let ctx = egui::Context::default();
                let mut app = public_fixture(&ctx, action, surface);
                let initial = public_state(&mut app, &FsKeyAction::default());
                let mut states = Vec::new();
                for repeat in [false, true] {
                    let event = if route == 0 {
                        key_event(repeat)
                    } else {
                        crate::take_pending_mouse_nav();
                        crate::inject_browser_keydown_for_test(route == 2, repeat);
                        egui::Event::Key {
                            key: egui::Key::F17,
                            physical_key: None,
                            pressed: true,
                            repeat,
                            modifiers: egui::Modifiers::NONE,
                        }
                    };
                    let result = public_frame(&mut app, &ctx, vec![event]);
                    states.push(public_state(&mut app, &result));
                }
                if states[0] == initial {
                    failures.push(format!("{action:?}: surface={surface} public-Browser={route}: first press did not work"));
                }
                if action == KeyAction::VideoAudioEffectsToggle && states[1] != states[0] {
                    failures.push(format!("{action:?}: surface={surface} public-Browser={route}: no-repeat action repeated"));
                }
                if action == KeyAction::VideoPlayPause && states[1] != initial {
                    failures.push(format!("{action:?}: surface={surface} public-Browser={route}: repeat did not toggle again"));
                }
                if let Some(expected) = &expected {
                    if &states != expected {
                        failures.push(format!("{action:?}: surface={surface} public-Browser={route}: {states:?} != {expected:?}"));
                    }
                } else {
                    expected = Some(states);
                }
                crate::take_pending_mouse_nav();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
#[test]
fn assigned_video_egui_right_drag_defers_video_to_the_native_owner() {
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for route in [6, 7] {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, KeyAction::RatingItem3, 0);
        let before = app.get_rating(1);
        public_entry(&mut app, &ctx, route);
        if app.get_rating(1) != before {
            failures.push(format!("RatingItem3: surface=egui-video public-entry={route}: native-owned right drag executed in egui"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_video_public_pad_navigation_and_close_match_the_finished_key_owner() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for surface in 0..3 {
        for action in [
            KeyAction::FsBackToList,
            KeyAction::FsJumpFirst,
            KeyAction::FsJumpLast,
            KeyAction::FsListOrderPrev,
            KeyAction::FsListOrderNext,
            KeyAction::VideoPrevFile,
            KeyAction::VideoNextFile,
        ] {
            let mut expected = None;
            for route in [0, 8] {
                let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let ctx = egui::Context::default();
                    let mut app = public_fixture(&ctx, action, surface);
                    // A single reader unit exercises boundary requests without
                    // opening another file or starting a decoder/presenter.
                    app.visible_indices = vec![1];
                    app.details_order = vec![1];
                    app.current_folder = None;
                    let (_, effects) = root_key_effect_probe::capture(|| {
                        let result = public_entry(&mut app, &ctx, route);
                        if route == 0 {
                            app.finish_fullscreen_key_action(&ctx, 1, result);
                        }
                    });
                    let state = (
                        app.fullscreen_idx,
                        app.pending_return_to_parent.is_pending(),
                    );
                    if action == KeyAction::FsBackToList && app.fullscreen_idx.is_some() {
                        failures.push(format!(
                            "{action:?}: surface={surface} public-entry={route}: close not applied"
                        ));
                    }
                    (
                        state,
                        root_key_effect_probe::normalize_fixture_effects(effects, app.tmp.path()),
                    )
                }));
                match attempt {
                    Ok(actual) => {
                        if let Some(expected) = &expected {
                            if &actual != expected {
                                failures.push(format!("{action:?}: surface={surface} finished-entry={route}: {actual:?} != {expected:?}"));
                            }
                        } else {
                            expected = Some(actual);
                        }
                    }
                    Err(_) => failures.push(format!(
                        "{action:?}: surface={surface} finished-entry={route}: panic"
                    )),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_video_egui_projection_browser_repeat_uses_the_physical_image_body() {
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    let mut expected = None;
    for route in 0..3 {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, KeyAction::FsPanoramaProjection, 0);
        let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
            panic!("egui projection fixture has no player");
        };
        player.set_panorama_metadata_for_test(
            2000,
            1000,
            1,
            1,
            crate::video::display_metadata::VideoOrientation::IDENTITY,
            None,
            crate::video::spherical_metadata::VideoStereoLayout::Mono,
        );
        app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Panorama(
            crate::panorama::PanoramaState::new(
                0.0,
                0.0,
                crate::panorama::PanoProjection::Perspective,
            ),
        );
        assert!(app.is_panorama_mode_active(1));
        assert_eq!(
            app.assigned_surface(&ctx, Screen::Video),
            AssignedSurface::EguiVideo
        );
        let initial = app.panorama_state().unwrap().projection;
        let mut states = Vec::new();
        for repeat in [false, true] {
            let event = if route == 0 {
                key_event(repeat)
            } else {
                crate::take_pending_mouse_nav();
                crate::inject_browser_keydown_for_test(route == 2, repeat);
                egui::Event::Key {
                    key: egui::Key::F17,
                    physical_key: None,
                    pressed: true,
                    repeat,
                    modifiers: egui::Modifiers::NONE,
                }
            };
            // public_frame checks egui's resolved repeat before the physical
            // handler and actual Browser delivery run in this same Context.
            public_frame(&mut app, &ctx, vec![event]);
            states.push(app.panorama_state().unwrap().projection);
        }
        if states[0] == initial || states[1] == states[0] {
            failures.push(format!("FsPanoramaProjection: surface=egui-video public-Browser={route}: first/repeat projection did not advance {states:?}"));
        }
        if let Some(expected) = &expected {
            if &states != expected {
                failures.push(format!("FsPanoramaProjection: surface=egui-video public-Browser={route}: {states:?} != {expected:?}"));
            }
        } else {
            expected = Some(states);
        }
        crate::take_pending_mouse_nav();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_video_context_menu_rejects_panorama_without_image_fallthrough() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsPanorama, 0);
    assert!(matches!(
        app.fs_exclusive_view,
        crate::fs_exclusive_view::FsExclusiveView::None
    ));
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
        panic!("panorama fixture has no player");
    };
    player.set_panorama_metadata_for_test(
        2000,
        1000,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
        None,
        crate::video::spherical_metadata::VideoStereoLayout::Mono,
    );
    assert!(app.detect_panorama(1).is_some());
    crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
        app.fs_context_menu_idx = Some(1);
        assert!(matches!(
            app.run_assigned_action(
                ctx,
                press(KeyAction::FsPanorama, false),
                RingScriptPhase::DrawOwned
            ),
            AssignedOutcome::Rejected("keyboard owner")
        ));
        assert!(matches!(
            app.fs_exclusive_view,
            crate::fs_exclusive_view::FsExclusiveView::None
        ));
        app.fs_context_menu_idx = None;
        assert!(matches!(
            app.run_assigned_action(
                ctx,
                press(KeyAction::FsPanorama, false),
                RingScriptPhase::DrawOwned
            ),
            AssignedOutcome::Fullscreen { .. }
        ));
        assert!(
            app.is_panorama_mode_active(1),
            "FsPanorama: menu-free control did not enter panorama"
        );
    })
    .drop_without_applying_deltas();
}

fn prep_1406_install_egui_scan(app: &mut App, resume_owed: bool) {
    let key = app.normalize_key_for_player(1).unwrap();
    app.settings.audio_normalize_enabled = true;
    app.audio_normalize_db = None;
    let player = app.fs_video_player(1).unwrap();
    player.set_playing(false);
    player.set_audio_preroll_suspended(true);
    app.playback_preparation = Some(prep::PlaybackPreparation {
        owner_context_id: app.projected_viewer_context_id_for_test(),
        fs_idx: 1,
        file_path: key.file_path,
        stream_index: key.stream_index,
        resume_owed,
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
}

#[test]
fn prep_1406_egui_video_key_and_canvas_toggle_only_pending_play_intent() {
    use crate::video::normalize_types::NormalizeMeasurement;
    let _serial = crate::key_input::lock_test_input();
    for click in [false, true] {
        for presses in [1, 2] {
            let ctx = egui::Context::default();
            let mut app = public_fixture(&ctx, KeyAction::VideoPlayPause, 0);
            prep_1406_install_egui_scan(&mut app, true);
            prep::take_preparation_resume_calls();
            for press in 0..presses {
                if click {
                    app.apply_fs_canvas_click(
                        FsCanvasClickAction::ToggleVideo(1),
                        &mut FsPageNavRequest::default(),
                        &mut None,
                        None,
                    );
                } else {
                    public_frame(&mut app, &ctx, vec![key_event(false)]);
                    let mut release = key_event(false);
                    if let egui::Event::Key { pressed, .. } = &mut release {
                        *pressed = false;
                    }
                    public_frame(&mut app, &ctx, vec![release]);
                }
                assert!(!app.fs_video_player(1).unwrap().intent_playing());
                assert_eq!(
                    app.playback_preparation.as_ref().unwrap().resume_owed,
                    press == 1
                );
                assert_eq!(prep::take_preparation_resume_calls(), 0);
            }
            app.finish_preparation(prep::PreparationFinishReason::Done(
                NormalizeMeasurement::without_range(prep::test_provisional_result()),
            ));
            assert_eq!(
                prep::take_preparation_resume_calls(),
                usize::from(presses == 2)
            );
            assert_eq!(
                app.fs_video_player(1).unwrap().intent_playing(),
                presses == 2
            );
            assert!(!app.fs_video_player(1).unwrap().audio_preroll_suspended());
        }
    }
}

#[test]
fn prep_1406_music_modal_norm_does_not_steal_overlapping_keys() {
    use crate::keymap::{Chord, KeyName};
    let _serial = crate::key_input::lock_test_input();
    for other in [
        Some(KeyAction::RatingItem1),
        Some(KeyAction::VideoVolumeUp),
        Some(KeyAction::VideoVolumeDown),
        Some(KeyAction::VideoAudioEffectsToggle),
        Some(KeyAction::VideoCloseFullscreen),
        Some(KeyAction::VideoPlayPause),
        Some(KeyAction::FsMinimizeWindow),
        Some(KeyAction::ClearVideoMediaMemory),
        None,
    ] {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, KeyAction::VideoNormalizeToggle, 2);
        prep_1406_install_egui_scan(&mut app, false);
        let (chord, key) = if let Some(action) = other {
            let chord = Chord::key(KeyName::F16);
            app.keymap.set_override_for_test(action, vec![chord]);
            (chord, egui::Key::F16)
        } else {
            app.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
            (Chord::key(KeyName::Enter), egui::Key::Enter)
        };
        app.keymap
            .set_override_for_test(KeyAction::VideoNormalizeToggle, vec![chord]);
        assert!(!app.music_preparation_volume_key_admitted(KeyAction::VideoNormalizeToggle, chord));
        public_frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.settings.audio_normalize_enabled);
        assert!(app.playback_preparation.is_some());
    }
}

#[test]
fn stem_1406_part_egui_assigned_routes_and_preparation_off_only() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for surface in 0..=2 {
        for route in 0..=8 {
            if surface == 0 && matches!(route, 6 | 7) {
                // Native owns ordinary video's right-drag ingress.
                continue;
            }
            for (modal, enabled) in [(false, true), (true, true), (true, false)] {
                // The existing modal mouse-delivery matrix covers music routes 1..=5.
                // The physical key is also admitted in the ordinary video path.
                if modal && (route > 5 || (surface == 0 && route != 0)) {
                    continue;
                }
                let ctx = egui::Context::default();
                let mut app = public_fixture(&ctx, KeyAction::VideoPartVolumeToggle, surface);
                app.stem_setup.part_model_for_test(true);
                app.settings.audio_stem_enabled = enabled;
                app.sync_part_configuration();
                if modal {
                    prep_1406_install_egui_scan(&mut app, false);
                }
                public_entry(&mut app, &ctx, route);
                let actual = (
                    app.settings.audio_stem_enabled,
                    app.playback_preparation.is_some(),
                );
                let expected = (false, modal);
                if actual != expected {
                    failures.push(format!("surface={surface} route={route} modal={modal} enabled={enabled}: {actual:?} != {expected:?}"));
                }
                crate::take_pending_mouse_nav();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn prep_1406_music_modal_buttons_run_only_norm_off() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    // One report of every combination, so that a single run shows which routes are wrong.
    let mut wrong = Vec::new();
    for surface in [1, 2] {
        for route in 1..=5 {
            for (action, enabled_after) in [
                (KeyAction::VideoNormalizeToggle, false),
                (KeyAction::VideoAudioEffectsToggle, true),
                (KeyAction::FsCtrlNavNext, true),
            ] {
                let ctx = egui::Context::default();
                let mut app = public_fixture(&ctx, action, surface);
                prep_1406_install_egui_scan(&mut app, false);
                let bypassed = app.audio_effects_bypassed();
                let result = public_entry(&mut app, &ctx, route);
                let actual = (
                    app.settings.audio_normalize_enabled,
                    app.playback_preparation.is_some(),
                    app.audio_effects_bypassed(),
                    result.mouse_nav.is_none(),
                    app.fullscreen_idx,
                );
                let expected = (enabled_after, enabled_after, bypassed, true, Some(1));
                if actual != expected {
                    wrong.push(format!(
                        "surface={surface} route={route} {action:?}: {actual:?} != {expected:?}"
                    ));
                }
                crate::take_pending_mouse_nav();
            }
        }
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, KeyAction::VideoNormalizeToggle, surface);
        prep_1406_install_egui_scan(&mut app, false);
        crate::take_pending_mouse_nav();
        crate::inject_browser_keydown_for_test(false, true);
        public_frame(&mut app, &ctx, vec![]);
        if !app.settings.audio_normalize_enabled {
            wrong.push(format!(
                "surface={surface} browser repeat switched Norm off"
            ));
        }
        crate::take_pending_mouse_nav();
    }
    assert!(
        wrong.is_empty(),
        "(norm, preparation, effects bypassed, no navigation, page)\n{}",
        wrong.join("\n")
    );
}

#[test]
fn normalize_toggle_1377_egui_modal_allows_off_key_and_assignment() {
    let _serial = crate::key_input::lock_test_input();
    for surface in 0..3 {
        for assigned in [false, true] {
            let ctx = egui::Context::default();
            let mut app = public_fixture(&ctx, KeyAction::VideoNormalizeToggle, surface);
            let key = app.normalize_key_for_player(1).unwrap();
            app.playback_preparation = Some(prep::PlaybackPreparation {
                owner_context_id: app.projected_viewer_context_id_for_test(),
                fs_idx: 1,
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
            assert!(app.preparation_blocks_input(1));
            if assigned {
                crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                    assert!(matches!(
                        app.run_assigned_action(
                            ctx,
                            press(KeyAction::VideoNormalizeToggle, surface != 0),
                            RingScriptPhase::DrawOwned,
                        ),
                        AssignedOutcome::Fullscreen { .. }
                    ));
                })
                .drop_without_applying_deltas();
            } else {
                public_frame(&mut app, &ctx, vec![key_event(false)]);
            }
            assert!(!app.settings.audio_normalize_enabled);
            assert!(app.playback_preparation.is_none());
        }
    }
}

#[test]
fn normalize_toggle_1377_egui_public_entries_and_repeat() {
    use crate::video::normalize_types::{NormalizeMeasurement, NormalizeResult};
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    for surface in 0..3 {
        for route in 0..9 {
            // Native video owns video right-drag ingress.
            if surface == 0 && matches!(route, 6 | 7) {
                continue;
            }
            let ctx = egui::Context::default();
            let mut app = public_fixture(&ctx, KeyAction::VideoNormalizeToggle, surface);
            app.settings.audio_normalize_enabled = true;
            public_entry(&mut app, &ctx, route);
            assert!(
                !app.settings.audio_normalize_enabled,
                "surface={surface} route={route}"
            );
            crate::take_pending_mouse_nav();
        }

        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, KeyAction::VideoNormalizeToggle, surface);
        assert!(app.assigned_egui_video_rejects_repeat(1, KeyAction::VideoNormalizeToggle));
        let path = app.fs_video_player(1).unwrap().path().to_path_buf();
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
            if !expected {
                public_frame(
                    &mut app,
                    &ctx,
                    vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: None,
                        pressed: false,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                assert!(app.settings.audio_normalize_enabled);
            }
            public_frame(&mut app, &ctx, vec![key_event(repeat)]);
            assert_eq!(
                app.settings.audio_normalize_enabled, expected,
                "surface={surface}"
            );
            assert!(app.playback_preparation.is_none());
        }
    }
}

#[test]
fn assigned_video_window_mode_is_no_repeat_on_both_egui_surfaces() {
    for music in [false, true] {
        let ctx = egui::Context::default();
        let app = fixture(&ctx, KeyAction::FsToggleWindowMode, music);
        assert!(app.assigned_egui_video_rejects_repeat(1, KeyAction::FsToggleWindowMode));
    }
}

#[test]
fn assigned_video_inventory_uses_actual_screen_canonical_results() {
    let documented = include_str!("../../docs/input-assignment-1212-a4-actions.md")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")
                .and_then(|line| line.split('`').next())
        })
        .collect::<std::collections::BTreeSet<_>>();
    let actual = keys()
        .into_iter()
        .map(|key| key.ini_name())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(actual, documented);
    assert_eq!(actual.len(), 98);
}

crate::test_parts::in_parts!(frame_jump_1354_egui_all_inputs_and_music_rejection => frame_jump_egui_part [p0 p1 p2 p3 p4 p5]);
fn frame_jump_egui_part(part: usize, parts: usize) {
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
        for route in [0, 1, 6, 7, 8] {
            for surface in 0..3 {
                for single in [false, true] {
                    let ctx = egui::Context::default();
                    let mut app = public_fixture(&ctx, action, surface);
                    (
                        app.settings.video_frame_jump_small_frames,
                        app.settings.video_frame_jump_medium_frames,
                        app.settings.video_frame_jump_large_frames,
                    ) = if single { (1, 1, 1) } else { (7, 19, 43) };
                    let count = if single { 1 } else { configured };
                    let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
                        public_entry(&mut app, &ctx, route);
                    });
                    assert_eq!(
                        moves,
                        if surface == 0 && !matches!(route, 6 | 7) {
                            vec![(direction, count)]
                        } else {
                            vec![]
                        },
                        "{action:?} route={route} surface={surface}"
                    );
                }
            }
        }
    }
}

#[test]
fn frame_jump_1354_egui_single_frame_preserved_and_seconds_suppressed() {
    let _serial = crate::key_input::lock_test_input();
    for (action, direction, count) in [
        (KeyAction::VideoFrameStepBack, -1, 1),
        (KeyAction::VideoFrameStepForward, 1, 1),
        (KeyAction::VideoFrameJumpForwardSmall, 1, 7),
    ] {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, action, 0);
        app.settings.video_frame_jump_small_frames = 7;
        app.settings.video_frame_jump_medium_frames = 300;
        app.settings.video_frame_jump_large_frames = 300;
        let mut settings = crate::keymap::KeymapSettings::from_keymap(&app.keymap);
        settings.set_override_chords(
            KeyAction::VideoSeekForwardSmall,
            vec![crate::keymap::Chord::key(crate::keymap::KeyName::F17)],
        );
        app.keymap = crate::keymap::Keymap::from_settings(&settings);
        let serial = app.fs_video_player(1).unwrap().current_seek_serial();
        let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
            let mut seek = key_event(false);
            if let egui::Event::Key { key, .. } = &mut seek {
                *key = egui::Key::F17;
            }
            public_frame(&mut app, &ctx, vec![key_event(false), seek]);
        });
        assert_eq!(moves, vec![(direction, count)]);
        assert_eq!(
            app.fs_video_player(1).unwrap().current_seek_serial(),
            serial
        );
    }
}

#[test]
fn frame_jump_1354_egui_single_frame_wins_shared_key_press_and_repeat() {
    let _serial = crate::key_input::lock_test_input();
    for (single, jump, direction) in [
        (
            KeyAction::VideoFrameStepBack,
            KeyAction::VideoFrameJumpBackSmall,
            -1,
        ),
        (
            KeyAction::VideoFrameStepForward,
            KeyAction::VideoFrameJumpForwardSmall,
            1,
        ),
    ] {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, single, 0);
        app.settings.video_frame_jump_small_frames = 7;
        let mut settings = crate::keymap::KeymapSettings::from_keymap(&app.keymap);
        settings.set_override_chords(
            jump,
            vec![crate::keymap::Chord::key(crate::keymap::KeyName::F16)],
        );
        app.keymap = crate::keymap::Keymap::from_settings(&settings);
        let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
            public_frame(&mut app, &ctx, vec![key_event(false), key_event(true)]);
        });
        assert_eq!(moves, vec![(direction, 1)]);
    }
}

#[test]
fn timeline_range_1297_music_all_inputs_wheel_parity_endpoints_and_repeat() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    for (action, delta) in [
        (KeyAction::VideoTimelineRangeNarrower, -1),
        (KeyAction::VideoTimelineRangeWider, 1),
    ] {
        for surface in [1, 2] {
            for route in 0..9 {
                for initial in [10, 30, 120] {
                    let ctx = egui::Context::default();
                    let mut app = public_fixture(&ctx, action, surface);
                    app.settings.music_timeline_row_secs = initial;
                    app.music_timeline_reanchor_playhead_once = false;
                    let expected = crate::ui_music_timeline::step_row_secs(initial as f64, delta);
                    app.apply_music_timeline_ctrl_wheel_delta(if delta < 0 { 1.0 } else { -1.0 });
                    let wheel_toast = app.fs_feedback_toast.as_ref().map(|t| t.0.clone());
                    app.settings.music_timeline_row_secs = initial;
                    app.fs_feedback_toast = None;
                    app.music_timeline_reanchor_playhead_once = false;
                    let generation = crate::settings::save_generation();
                    public_entry(&mut app, &ctx, route);
                    assert_eq!(
                        app.settings.music_timeline_row_secs(),
                        expected,
                        "{action:?} surface={surface} route={route}"
                    );
                    // At an end the step shows nothing, so a gesture keeps its own label.
                    let expected_toast = if route == 7 && expected == initial as f64 {
                        Some(format!("[Gesture: → {}]", action.description()))
                    } else {
                        wheel_toast
                    };
                    assert_eq!(
                        app.fs_feedback_toast.as_ref().map(|t| t.0.clone()),
                        expected_toast
                    );
                    assert_eq!(
                        app.music_timeline_reanchor_playhead_once,
                        expected != initial as f64
                    );
                    if expected == initial as f64 {
                        assert_eq!(crate::settings::save_generation(), generation);
                    } else {
                        assert_eq!(
                            crate::settings::Settings::load().music_timeline_row_secs(),
                            expected
                        );
                        assert_eq!(crate::settings::save_generation(), generation + 1);
                    }
                    if route == 0 {
                        public_frame(&mut app, &ctx, vec![key_event(true)]);
                        assert_eq!(app.settings.music_timeline_row_secs(), expected);
                    }
                }
            }
        }
    }
}

#[test]
fn timeline_range_1297_music_bookmark_and_context_menu_reject() {
    let _serial = crate::key_input::lock_test_input();
    for action in [
        KeyAction::VideoTimelineRangeNarrower,
        KeyAction::VideoTimelineRangeWider,
    ] {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, action, 2);
        app.fs_context_menu_idx = Some(1);
        assert!(!app.assigned_egui_video_owner_allowed(&ctx, 1, action, false));
        assert_eq!(app.settings.music_timeline_row_secs(), 30.0);
        assert!(app.assigned_egui_video_rejects_repeat(1, action));
        assert!(!App::egui_video_only_key(action));
        app.fs_context_menu_idx = None;
        app.music_bookmark_title_edit =
            Some(crate::video::native_presenter::NativeBookmarkTitleEdit {
                id: 1,
                title: "bookmark".into(),
                request_focus: false,
            });
        assert!(!app.assigned_egui_video_owner_allowed(&ctx, 1, action, false));
        app.music_bookmark_title_edit = None;
        app.music_bulk_bookmark_dialog = Some(Default::default());
        assert!(!app.assigned_egui_video_owner_allowed(&ctx, 1, action, false));
    }
}

#[test]
fn timeline_range_1297_music_arrow_assignment_owns_seek_arrow() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    for surface in [1, 2] {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, KeyAction::VideoTimelineRangeNarrower, surface);
        app.keymap =
            crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoTimelineRangeNarrower = Left\n");
        let serial = app.fs_video_player(1).unwrap().current_seek_serial();
        let mut event = key_event(false);
        if let egui::Event::Key { key, .. } = &mut event {
            *key = egui::Key::ArrowLeft;
        }
        public_frame(&mut app, &ctx, vec![event]);
        assert_eq!(app.settings.music_timeline_row_secs(), 15.0);
        assert_eq!(
            app.fs_video_player(1).unwrap().current_seek_serial(),
            serial
        );
    }
}

fn seed_range_owner_regression(app: &mut App) {
    let path = app.items[1].file_operation_path().unwrap().to_path_buf();
    let worker = crate::video::seek_strip_wave::SeekStripWaveWorker::spawn(
        path.clone(),
        Some(1),
        Some(1),
        None,
    );
    app.settings.video_seek_strip_state = crate::settings::VideoSeekStripState::Waveform;
    app.settings.video_seek_strip_span = crate::video::seek_strip_layout::SeekStripSpan::Window;
    app.settings.video_seek_strip_waveform_span_secs = 30.0;
    app.seed_video_seek_strip_context_for_test(path, worker, 1, 9, 2);
}

#[test]
fn timeline_range_1297_open_strip_text_normalize_and_music_vst_owner() {
    let _serial = crate::key_input::lock_test_input();
    for action in [
        KeyAction::VideoTimelineRangeNarrower,
        KeyAction::VideoTimelineRangeWider,
    ] {
        for surface in 0..3 {
            for block in ["none", "text", "normalize", "vst"] {
                if block == "vst" && surface == 0 {
                    continue;
                }
                let ctx = egui::Context::default();
                let mut app = public_fixture(&ctx, action, surface);
                seed_range_owner_regression(&mut app);
                if block == "normalize" {
                    let player = app.fs_video_player(1).unwrap();
                    let path = player.path().clone();
                    let stream_index = player.applied_audio_stream_index().unwrap();
                    app.playback_preparation = Some(prep::PlaybackPreparation {
                        owner_context_id: app.projected_viewer_context_id_for_test(),
                        fs_idx: 1,
                        file_path: path,
                        stream_index,
                        resume_owed: false,
                        step: prep::PreparationStep::Normalize(prep::NormalizeScan {
                            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                            progress: std::sync::Arc::new(
                                crate::video::normalize_scanner::NormalizeScanProgress::default(),
                            ),
                            rx: std::sync::mpsc::channel().1,
                            target_lufs_milli: -14000,
                            provisional_result: None,
                            _join: Some(std::thread::spawn(|| {})),
                        }),
                    });
                    assert!(app.preparation_blocks_input(1));
                }
                if block == "vst" {
                    app.music_vst_shell = Some(crate::app::MusicVstShell {
                        fs_idx: 1,
                        phase: crate::app::MusicVstShellPhase::Active,
                    });
                }
                crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                    if block == "text" {
                        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("range-owner-text")));
                        assert!(ctx.egui_wants_keyboard_input());
                    }
                    let allowed = app.assigned_egui_video_owner_allowed(ctx, 1, action, false);
                    assert_eq!(
                        allowed,
                        block == "none",
                        "{action:?} surface={surface} block={block}"
                    );
                    if allowed {
                        let result = app.apply_assigned_egui_video_action(
                            ctx,
                            1,
                            action,
                            if surface == 0 {
                                VideoKeyActionSurface::EguiVideo
                            } else {
                                VideoKeyActionSurface::EguiMusic
                            },
                            &mut FsKeyAction::default(),
                            false,
                        );
                        assert_eq!(
                            result,
                            super::assigned_image_action::ImageActionResult::Executed
                        );
                    }
                })
                .drop_without_applying_deltas();
                let value = if surface == 0 {
                    app.settings.video_seek_strip_waveform_span_secs
                } else {
                    app.settings.music_timeline_row_secs()
                };
                if block == "none" {
                    assert_ne!(value, 30.0);
                } else {
                    assert_eq!(value, 30.0);
                }
            }
        }
    }
}

#[test]
fn timeline_range_1297_egui_existing_video_key_has_priority() {
    let _serial = crate::key_input::lock_test_input();
    for surface in 0..3 {
        for old in [
            KeyAction::VideoPlayPause,
            KeyAction::VideoSeekForwardSmall,
            KeyAction::VideoSeekStripToggle,
            KeyAction::VideoNextFile,
        ] {
            if surface != 0 && old == KeyAction::VideoSeekStripToggle {
                continue;
            }
            let ctx = egui::Context::default();
            let mut app = public_fixture(&ctx, old, surface);
            seed_range_owner_regression(&mut app);
            app.fs_video_player(1).unwrap().set_position_for_test(5.0);
            let playing = app.fs_video_player(1).unwrap().intent_playing();
            let seek_serial = app.fs_video_player(1).unwrap().current_seek_serial();
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[FsVideo]\n{} = F16\nVideoTimelineRangeNarrower = F16\n",
                old.ini_name()
            ));
            let events = vec![key_event(false), key_event(true)];
            crate::test_ui::run_1212_pass(&ctx, public_raw(events), |ctx| {
                let result = app.handle_fs_key_input(ctx, 1, false);
                if old == KeyAction::VideoNextFile {
                    assert!(
                        result.navigation_already_accepted() || app.fullscreen_idx != Some(1),
                        "file navigation lost: surface={surface}"
                    );
                }
            })
            .drop_without_applying_deltas();
            assert_eq!(
                app.settings.video_seek_strip_waveform_span_secs, 30.0,
                "{old:?} surface={surface}"
            );
            assert_eq!(
                app.settings.music_timeline_row_secs(),
                30.0,
                "{old:?} surface={surface}"
            );
            if old == KeyAction::VideoPlayPause {
                assert_ne!(app.fs_video_player(1).unwrap().intent_playing(), playing);
            }
            if old == KeyAction::VideoSeekForwardSmall {
                assert_ne!(
                    app.fs_video_player(1).unwrap().current_seek_serial(),
                    seek_serial
                );
            }
        }
    }
}

crate::test_parts::in_parts!(timeline_range_all_egui_peers => timeline_range_peer_surface [video audio_mode music]);
fn timeline_range_peer_surface(surface: usize, _: usize) {
    let _serial = crate::key_input::lock_test_input();
    let ranges = [
        KeyAction::VideoTimelineRangeNarrower,
        KeyAction::VideoTimelineRangeWider,
    ];
    let accepted = assigned_image_action_tests::assert_peers_keep_shared_press(
        FS_VIDEO_ACTIVE_SCOPES,
        // The view reset was added later, so it yields to these keys instead.
        &[ranges[0], ranges[1], KeyAction::FsResetView],
        &ranges,
        |ctx, old| {
            let mut app = public_fixture(ctx, old, surface);
            seed_range_owner_regression(&mut app);
            app
        },
        |app| {
            assert_eq!(app.settings.music_timeline_row_secs(), 30.0);
            assert_eq!(app.settings.video_seek_strip_waveform_span_secs, 30.0);
        },
    );
    for required in [
        KeyAction::FsJumpFirst,
        KeyAction::FsJumpLast,
        KeyAction::VideoNextFile,
        KeyAction::VideoPlayPause,
    ] {
        assert!(
            accepted.contains(required.ini_name()),
            "surface={surface}: missing {required:?}"
        );
    }
}

#[test]
fn timeline_range_home_keeps_real_home_navigation() {
    let _serial = crate::key_input::lock_test_input();
    for surface in 0..3 {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, KeyAction::FsJumpFirst, surface);
        seed_range_owner_regression(&mut app);
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsCommon]\nFsJumpFirst = Home\n[FsVideo]\nVideoTimelineRangeNarrower = Home\n",
        );
        let mut event = key_event(false);
        if let egui::Event::Key { key, .. } = &mut event {
            *key = egui::Key::Home;
        }
        crate::test_ui::run_1212_pass(&ctx, public_raw(vec![event]), |ctx| {
            let result = app.handle_fs_key_input(ctx, 1, false);
            assert!(result.jump_to.is_some());
        })
        .drop_without_applying_deltas();
        assert_eq!(app.settings.music_timeline_row_secs(), 30.0);
        assert_eq!(app.settings.video_seek_strip_waveform_span_secs, 30.0);
    }
}

#[cfg(all(test, windows))]
use crate::app::playback_preparation as prep;
