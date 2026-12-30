//! A3: resolved dispatch, owner-pass arbitration and physical ingress.
use super::*;
#[cfg(windows)]
mod reset_view_1391_tests;
use crate::app::assigned_action::{AssignedOutcome, AssignedPress, RingScriptPhase};
use crate::assigned_route::{AssignmentInput, action_screens, canonical};
use crate::keyboard_input::{KeyboardOwner, TextInputPhase};
use crate::keymap::{KeyTrigger, OperationScreenId as Screen};
use crate::ring_shortcut::{
    MouseButtonSlot, RightDragCommand, RightDragContext, RingActionId, RingDirection,
    RingShortcutContext,
};

fn image_keys() -> Vec<KeyAction> {
    KeyAction::all()
        .iter()
        .copied()
        .filter(|key| {
            key.is_user_facing()
                && key.trigger() == KeyTrigger::Press
                && action_screens(*key).contains(&Screen::Image)
                && matches!(
                    canonical(
                        RingActionId::Key(*key),
                        Screen::Image,
                        AssignmentInput::Ring
                    ),
                    RingActionId::Key(_)
                )
        })
        .collect()
}

pub(crate) fn ready(ctx: &egui::Context, key: KeyAction) -> crate::app::AppTestEnvForTest {
    install_fs_navigator_input_tracking(ctx);
    crate::key_input::install_operation_input_plugin(ctx);
    let mut app = page_turn_submission_tests::ready_app(ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = false;
    app.settings.video_in_window_mode = true;
    app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    #[cfg(windows)]
    {
        app.native_video_in_window_active = true;
    }
    app.fullscreen_idx = Some(1);
    app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
        "[{}]\n{} = F16\n",
        key.context().ini_name(),
        key.ini_name()
    ));
    // Use disposable paths, including for rating writes and bookmark requests.
    for idx in 0..app.items.len() {
        app.items[idx] = GridItem::Image(app.tmp.path().join(format!("{idx}.png")));
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    app.rebuild_page_identities_for_test();
    app
}

fn raw(events: Vec<egui::Event>) -> egui::RawInput {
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
fn key(repeat: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::F16,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers::NONE,
    }
}
fn press(action: KeyAction, repeat: bool) -> AssignedPress {
    AssignedPress {
        surface: crate::app::assigned_action::AssignedSurface::Image,
        screen: Screen::Image,
        action,
        operation_id: None,
        repeat,
        source: "assigned-image-test",
    }
}

fn finish(app: &mut App, ctx: &egui::Context, frame: &mut FsScriptFrame, action: &mut FsKeyAction) {
    let destination = app.page_turn_destination();
    app.finish_fs_script_frame(ctx, destination, frame, action, &mut None, false, false);
}

fn recognized(action: KeyAction, gesture: bool) -> FsSecondaryAction {
    let action = RingActionId::Key(action);
    let command = if gesture {
        RightDragCommand::MouseGesture {
            origin: crate::assigned_route::AssignmentOrigin::Legacy(
                crate::assigned_route::screen_for_right_drag(RightDragContext::ImageFullscreen),
            ),
            context: RightDragContext::ImageFullscreen,
            action,
            pattern_label: "R".into(),
            show_result_toast: false,
        }
    } else {
        RightDragCommand::RingShortcut {
            origin: crate::assigned_route::AssignmentOrigin::Legacy(
                crate::assigned_route::screen_for_context(RingShortcutContext::ImageFullscreen),
            ),
            context: RingShortcutContext::ImageFullscreen,
            action,
            direction: RingDirection::Right,
            source: "assigned-image-test",
        }
    };
    FsSecondaryAction::Recognized {
        context: RightDragContext::ImageFullscreen,
        pos: egui::pos2(300.0, 200.0),
        egui_click: false,
        recognition: crate::ring_shortcut::RightDragRecognition::command(command),
    }
}

fn delivered(
    app: &mut App,
    ctx: &egui::Context,
    key: KeyAction,
    route: usize,
    repeat: bool,
) -> FsKeyAction {
    let mut frame = FsScriptFrame::default();
    let input = match route {
        0..=2 => {
            let slot = [
                MouseButtonSlot::Back,
                MouseButtonSlot::Forward,
                MouseButtonSlot::Middle,
            ][route];
            match slot {
                MouseButtonSlot::Back => {
                    app.settings.ring_shortcuts.mouse_buttons_image.back = RingActionId::Key(key)
                }
                MouseButtonSlot::Forward => {
                    app.settings.ring_shortcuts.mouse_buttons_image.forward = RingActionId::Key(key)
                }
                MouseButtonSlot::Middle => {
                    app.settings.ring_shortcuts.mouse_buttons_image.middle = RingActionId::Key(key)
                }
            }
            app.dispatch_mouse_button_with_repeat(
                ctx,
                slot,
                crate::app::ActionSurface::Viewer,
                "assigned-image-test",
                repeat,
            )
            .script_slot
        }
        3 | 4 => {
            let FsSecondaryInputOutcome::ScriptSlot(request) = app.apply_fs_secondary_input(
                ctx,
                recognized(key, route == 4),
                FullscreenSidePanelClickChrome::default(),
            ) else {
                return FsKeyAction::default();
            };
            app.collect_fs_script_request_value(&mut frame, request);
            None
        }
        _ => unreachable!(),
    };
    app.collect_fs_script_slot(&mut frame, input, FsScriptEntry::Pointer);
    let mut action = FsKeyAction::default();
    finish(app, ctx, &mut frame, &mut action);
    action
}

fn snapshot(app: &mut App, action: &FsKeyAction) -> String {
    let ratings = (app.get_rating(1), app.get_rating(2), app.get_rating(3));
    format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        (
            action.page_transition,
            action.close,
            action.close_to_page_list,
            action.page_nav,
            action.ctrl_nav,
            &action.book_nav,
            action.jump_to,
            &action.mouse_nav
        ),
        (
            app.fullscreen_idx,
            app.spread_mode,
            app.reading_flow,
            app.reading_direction,
            app.page_alone_preferences
        ),
        (
            app.fs_zoom,
            app.fs_pan,
            app.fs_vertical_scroll,
            app.analysis_mode,
            app.analysis_mosaic_grid,
            app.fs_loupe_locked
        ),
        (
            app.settings.fullscreen_navigator_visible,
            app.settings.page_turn_animation_enabled,
            app.fs_pixel_grid_enabled
        ),
        (
            app.erase_mode,
            app.local_adjust_mode,
            app.conceal_mode,
            app.text_mode,
            app.sns_split.is_some(),
            app.show_context_shortcuts_help
        ),
        app.checked
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>(),
        app.effective_params(1),
        ratings,
        app.fs_feedback_toast.as_ref().map(|t| &t.0),
        (
            app.fs_exclusive_view.is_depth(),
            app.fs_exclusive_view.is_plane_view(),
            app.compare_view_mode,
            app.slideshow_playing,
            app.fs_exclusive_view
                .panorama_state()
                .map(|p| (p.yaw, p.pitch, p.fov_y, p.projection))
        )
    )
}

#[test]
fn assigned_image_inventory_uses_actual_screen_canonical_results() {
    let actual = image_keys()
        .into_iter()
        .map(|k| k.ini_name())
        .collect::<std::collections::BTreeSet<_>>();
    let documented = include_str!("../../docs/input-assignment-1212-a3-actions.md")
        .lines()
        .filter_map(|line| {
            line.strip_prefix("| `")
                .and_then(|line| line.split('`').next())
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(actual, documented);
    assert_eq!(actual.len(), 194);
    for input in AssignmentInput::all() {
        let per_input = KeyAction::all()
            .iter()
            .copied()
            .filter(|key| {
                key.is_user_facing()
                    && key.trigger() == KeyTrigger::Press
                    && action_screens(*key).contains(&Screen::Image)
                    && matches!(
                        canonical(RingActionId::Key(*key), Screen::Image, input),
                        RingActionId::Key(_)
                    )
            })
            .map(|key| key.ini_name())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(actual, per_input, "{input:?}");
    }
}

#[test]
fn assigned_image_table_has_no_unknown_execution_body() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for key in image_keys() {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, key);
        // Exit Depth without acquiring a model or starting a depth worker.
        if key == KeyAction::FsDepthParallax {
            app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
                crate::depth_parallax::DepthViewState::new(app.edit_request_owner_context()),
            ));
        }
        root_key_effect_probe::capture(|| {
            crate::test_ui::run_1212_pass(&ctx, raw(vec![self::key(false)]), |ctx| {
                let result =
                    app.run_assigned_action(ctx, press(key, false), RingScriptPhase::DrawOwned);
                if matches!(
                    result,
                    AssignedOutcome::Rejected("unknown action")
                        | AssignedOutcome::Rejected("keyboard owner")
                ) {
                    failures.push(format!(
                        "{key:?}: direct assigned entry: unknown body or owner rejected"
                    ));
                }
            })
            .drop_without_applying_deltas();
        });
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

crate::test_parts::in_parts!(assigned_image_after_delivery_effects_match_physical_key_handler => image_after_delivery_effects [p0 p1 p2 p3 p4 p5]);
fn image_after_delivery_effects(part: usize, parts: usize) {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for key in crate::test_parts::rows_of(image_keys(), part, parts) {
        let mut expected = None;
        let mut expected_effects = None;
        for route in 0..6 {
            let entry = [
                "key",
                "mouse-back",
                "mouse-forward",
                "wheel-click",
                "mouse-ring",
                "gesture",
            ][route];
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, key);
            if key == KeyAction::FsDepthParallax {
                app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
                    crate::depth_parallax::DepthViewState::new(app.edit_request_owner_context()),
                ));
            }
            let (_, effects) = root_key_effect_probe::capture(|| {
                crate::test_ui::run_1212_pass(
                    &ctx,
                    raw(if route == 0 {
                        vec![self::key(false)]
                    } else {
                        vec![]
                    }),
                    |ctx| {
                        let action = if route == 0 {
                            app.handle_fs_key_input(ctx, 1, false)
                        } else {
                            delivered(&mut app, ctx, key, route - 1, false)
                        };
                        let value = snapshot(&mut app, &action);
                        if let Some(expected) = &expected {
                            if &value != expected { failures.push(format!("{key:?}: entry={entry}: state\nactual={value}\nexpected={expected}")); }
                        } else {
                            expected = Some(value);
                        }
                    },
                )
                .drop_without_applying_deltas();
            });
            // Target locators contain each test environment's own disposable root.
            let resolved_effects =
                root_key_effect_probe::normalize_fixture_effects(effects, app.tmp.path());
            if let Some(expected) = &expected_effects {
                if &resolved_effects != expected {
                    failures.push(format!(
                        "{key:?}: entry={entry}: requests {resolved_effects:?} != {expected:?}"
                    ));
                }
            } else {
                expected_effects = Some(resolved_effects);
            }
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

crate::test_parts::in_parts!(assigned_image_text_ime_modal_edit_and_overview_reject_all_image_keys => ownership_part [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15 p16 p17 p18 p19 p20 p21 p22 p23 p24 p25 p26 p27 p28 p29 p30 p31 p32 p33 p34 p35 p36 p37 p38 p39 p40 p41 p42 p43 p44 p45 p46 p47]);
fn ownership_part(part: usize, parts: usize) {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    #[cfg(windows)]
    struct Cleanup;
    #[cfg(windows)]
    impl Drop for Cleanup {
        fn drop(&mut self) {
            crate::key_input::clear_test_frame();
        }
    }
    #[cfg(windows)]
    let _cleanup = Cleanup;
    for (key, mode) in crate::test_parts::rows_of(
        image_keys()
            .into_iter()
            .flat_map(|key| (0..6).map(move |mode| (key, mode))),
        part,
        parts,
    ) {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, key);
        crate::test_ui::run_1212_pass(&ctx, raw(vec![self::key(false)]), |ctx| {
            match mode {
                0 | 1 => crate::keyboard_input::cache_keyboard_owner(
                    ctx,
                    KeyboardOwner::TextInput {
                        viewport: ctx.viewport_id(),
                        widget_id: egui::Id::unique("image-input"),
                        phase: if mode == 0 {
                            TextInputPhase::Focused
                        } else {
                            TextInputPhase::ImeComposing
                        },
                    },
                ),
                2 => {
                    app.show_preferences = true;
                    crate::keyboard_input::cache_keyboard_owner(ctx, KeyboardOwner::Modal);
                }
                3 => app.erase_mode = true,
                4 => {
                    assert!(app.open_page_overview_for_viewer(ctx));
                }
                5 => app.capture_region_selection = Some(CaptureRegionSelection::new(1, false)),
                _ => unreachable!(),
            }
            let before = snapshot(&mut app, &FsKeyAction::default());
            if mode < 3 {
                let action = app.handle_fs_key_input(ctx, 1, false);
                assert_eq!(
                    snapshot(&mut app, &action),
                    before,
                    "physical key: {key:?} mode={mode}"
                );
            }
            assert!(
                matches!(
                    app.run_assigned_action(ctx, press(key, false), RingScriptPhase::DrawOwned),
                    AssignedOutcome::Rejected(_)
                ),
                "{key:?} mode={mode}"
            );
            assert_eq!(
                snapshot(&mut app, &FsKeyAction::default()),
                before,
                "{key:?} mode={mode}"
            );
        })
        .drop_without_applying_deltas();
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn assigned_image_same_pass_inputs_do_not_repeat_or_replace_earlier_navigation() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsZoomIn);
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        let mut frame = FsScriptFrame::default();
        for _ in 0..2 {
            let input =
                app.assigned_image_draw_input(KeyAction::FsZoomIn, None, false, "same-pass");
            app.collect_fs_script_slot(&mut frame, Some(input), FsScriptEntry::Pointer);
        }
        let mut action = FsKeyAction::default();
        let zoom = app.fs_zoom;
        finish(&mut app, ctx, &mut frame, &mut action);
        let twice = app.fs_zoom;
        assert!((twice - zoom * 1.25 * 1.25).abs() < 0.0001);
        let mut empty = FsKeyAction::default();
        finish(&mut app, ctx, &mut frame, &mut empty);
        assert_eq!(app.fs_zoom, twice);
        let request =
            app.assigned_image_draw_input(KeyAction::FsPageNext, None, false, "same-pass");
        app.collect_fs_script_slot(&mut frame, Some(request), FsScriptEntry::Pointer);
        action.page_nav = FsPageNav::Delta(-1).into();
        finish(&mut app, ctx, &mut frame, &mut action);
        assert_eq!(action.page_nav, FsPageNav::Delta(-1));
        for to_list in [false, true] {
            let input =
                app.assigned_image_draw_input(KeyAction::FsZoomIn, None, false, "same-pass-close");
            app.collect_fs_script_slot(&mut frame, Some(input), FsScriptEntry::Pointer);
            let mut close = FsKeyAction {
                close: !to_list,
                close_to_page_list: to_list,
                ..Default::default()
            };
            finish(&mut app, ctx, &mut frame, &mut close);
            assert_eq!(app.fs_zoom, twice);
            assert_eq!((close.close, close.close_to_page_list), (!to_list, to_list));
        }
    })
    .drop_without_applying_deltas();
}

#[test]
fn assigned_image_recognition_identity_expires_before_owner_execution() {
    for changed in 0..5 {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::FsZoomIn);
        crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
            let input = app.assigned_image_draw_input(KeyAction::FsZoomIn, None, false, "identity");
            let mut frame = FsScriptFrame::default();
            app.collect_fs_script_slot(&mut frame, Some(input), FsScriptEntry::Pointer);
            match changed {
                0 => app.items_generation += 1,
                1 => app.fullscreen_idx = Some(2),
                2 => app.fullscreen_idx = None,
                3 => app.fullscreen_page_slice = crate::page_split::PageSlice::Left,
                4 => {
                    let before = app.page_turn_destination();
                    app.settings.video_in_window_mode = false;
                    #[cfg(windows)]
                    {
                        app.native_video_in_window_active = false;
                    }
                    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
                    assert_ne!(app.page_turn_destination(), before);
                }
                _ => unreachable!(),
            }
            let before = app.fs_zoom;
            finish(&mut app, ctx, &mut frame, &mut FsKeyAction::default());
            assert_eq!(app.fs_zoom, before, "changed={changed}");
            assert!(!matches!(frame.request, FsScriptRequestState::Pending(_)));
        })
        .drop_without_applying_deltas();
    }
}

#[test]
fn assigned_image_representatives_have_observable_page_value_and_target_effects() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for key in [
        KeyAction::FsPageNext,
        KeyAction::FsFixedJumpNextNoRtl,
        KeyAction::FsZoomIn,
        KeyAction::FsSpreadSplitLtr,
        KeyAction::FsReadingDirectionToggle,
        KeyAction::FsSpaceCheck,
        KeyAction::RatingItem3,
        KeyAction::FsAdjustSlot1,
        KeyAction::FsPostFilterSepia,
        KeyAction::FsCompareWipe,
        KeyAction::FsNavigatorToggle,
        KeyAction::FsPageTurnAnimationToggle,
        KeyAction::HelpShowContextShortcuts,
        KeyAction::FsEraseMode,
        KeyAction::FsBackToList,
        KeyAction::FsAiModelAuto,
        KeyAction::FsBookBookmark,
        KeyAction::FsLoupeLockToggle,
        KeyAction::FsPlaneTiltReset,
        KeyAction::FsPageNScrollNext,
        KeyAction::FsContinuousScrollForward,
    ] {
        for route in 0..6 {
            let entry = [
                "key",
                "mouse-back",
                "mouse-forward",
                "wheel-click",
                "mouse-ring",
                "gesture",
            ][route];
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, key);
                app.checked.extend([2, 3]);
                app.settings.fullscreen_jump_mode = crate::settings::FullscreenJumpMode::FixedPages;
                app.settings.fullscreen_fixed_jump_count = 2;
                let mut params = crate::adjustment::AdjustParams::default();
                params.brightness = 35.0;
                app.settings.preset_slots.slots[0] = Some(crate::adjustment::PresetSlot {
                    name: "A3".into(),
                    params,
                });
                let initial_navigator = app.settings.fullscreen_navigator_visible;
                let initial_direction = app.reading_direction;
                if key == KeyAction::FsAiModelAuto {
                    let mut params = app.effective_params(1).clone();
                    params.upscale_model = None;
                    app.adjustment_page_params.insert(1, params);
                    assert!(app.effective_params(1).upscale_model.is_none());
                }
                if key == KeyAction::FsPlaneTiltReset {
                    let mut state =
                        crate::plane_view::PlaneViewState::new(crate::plane_view::PlaneViewPose {
                            anchor: app.plane_view_anchor(1),
                            strength: 0.4,
                            lens_center: egui::Vec2::ZERO,
                        });
                    state.tilt =
                        crate::plane_view::PlaneTilt::from_rotation_vector([0.2, 0.0, 0.0]);
                    app.fs_exclusive_view =
                        crate::fs_exclusive_view::FsExclusiveView::PlaneView(state);
                }
                if key == KeyAction::FsContinuousScrollForward {
                    app.reading_flow = ReadingFlow::Vertical;
                }
                if key == KeyAction::FsPageNScrollNext {
                    app.fs_zoom = 2.0;
                    in_page_scroll::handler_tests::seed(&ctx, &mut app);
                }
                let pan_before = app.fs_pan;
                if key == KeyAction::FsCompareWipe {
                    let pixels = Arc::new(egui::ColorImage::filled(
                        [80, 120],
                        egui::Color32::LIGHT_BLUE,
                    ));
                    app.pinned_compare_slot = Some(crate::app::PinnedCompareSlot {
                        original_source: crate::app::PinnedOriginalSource::SameAsProcessed,
                        pixels: pixels.clone(),
                        indicator_pixels: pixels,
                        indicator_texture: None,
                        display_name: "pinned".into(),
                        source_idx: 2,
                        external_item_key: None,
                        source_size: [80, 120],
                    });
                }
                let (_, effects) = root_key_effect_probe::capture(|| {
                    crate::test_ui::run_1212_pass(&ctx, raw(if route == 0 { vec![self::key(false)] } else { vec![] }), |ctx| {
                    if key == KeyAction::FsPageNScrollNext { assert!(app.fs_scroll_layout_matches(ctx)); }
                    let action = if route == 0 { app.handle_fs_key_input(ctx, 1, false) }
                        else { delivered(&mut app, ctx, key, route - 1, false) };
                    match key {
                        KeyAction::FsPageNext => assert_eq!(action.page_nav, FsPageNav::Delta(1)),
                        KeyAction::FsFixedJumpNextNoRtl => assert_eq!(action.jump_to, Some(3)),
                        KeyAction::FsZoomIn => assert!(app.fs_zoom > 1.0),
                        KeyAction::FsSpreadSplitLtr => assert_eq!(app.spread_mode, SpreadMode::SplitLtr),
                        KeyAction::FsReadingDirectionToggle => assert_ne!(app.reading_direction, initial_direction),
                        KeyAction::FsSpaceCheck => assert!(app.checked.contains(&1)),
                        KeyAction::RatingItem3 => {
                            assert_eq!(app.get_rating(1), 3);
                            assert_eq!(app.get_rating(2), 0);
                            assert_eq!(app.get_rating(3), 0);
                        }
                        KeyAction::FsAdjustSlot1 => {
                            assert_eq!(app.effective_params(1).brightness, 35.0);
                            assert_eq!(app.effective_params(2).brightness, 0.0);
                            assert_eq!(app.effective_params(3).brightness, 0.0);
                        }
                        KeyAction::FsPostFilterSepia => assert_eq!(app.effective_params(1).post_filter, PostFilter::Sepia),
                        KeyAction::FsCompareWipe => assert!(matches!(app.compare_view_mode, crate::app::CompareViewMode::Wipe { .. })),
                        KeyAction::FsNavigatorToggle => assert_ne!(app.settings.fullscreen_navigator_visible, initial_navigator),
                        KeyAction::FsPageTurnAnimationToggle => assert!(app.settings.page_turn_animation_enabled),
                        KeyAction::HelpShowContextShortcuts => assert!(app.show_context_shortcuts_help),
                        KeyAction::FsEraseMode => assert!(app.erase_mode),
                        KeyAction::FsBackToList => assert!(action.close || action.close_to_page_list),
                        KeyAction::FsAiModelAuto => assert_eq!(app.effective_params(1).upscale_model.as_deref(), Some("auto")),
                        KeyAction::FsBookBookmark => assert_eq!(app.items[1].drag_source_path().unwrap().file_name().unwrap().to_string_lossy(), "1.png"),
                        KeyAction::FsLoupeLockToggle => assert!(app.fs_loupe_locked),
                        KeyAction::FsPlaneTiltReset => assert!(matches!(&app.fs_exclusive_view,
                            crate::fs_exclusive_view::FsExclusiveView::PlaneView(state) if state.tilt == crate::plane_view::PlaneTilt::default())),
                        KeyAction::FsPageNScrollNext => assert_ne!(app.fs_pan, pan_before),
                        KeyAction::FsContinuousScrollForward => assert!(app.fs_vertical_scroll > 0.0),
                        _ => unreachable!(),
                    }
                }).drop_without_applying_deltas();
                });
                if key == KeyAction::FsBookBookmark {
                    assert_eq!(effects, vec!["bookmark_add:1"]);
                }
            }));
            if let Err(error) = result {
                let reason = error
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| error.downcast_ref::<&str>().copied())
                    .unwrap_or("panic");
                failures.push(format!("{key:?}: entry={entry}: {reason}"));
            }
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

crate::test_parts::in_parts!(assigned_image_browser_repeats_match_event_based_keys_in_the_same_context => image_browser_repeats [p0 p1 p2]);
fn image_browser_repeats(part: usize, parts: usize) {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for action in crate::test_parts::rows_of(image_keys(), part, parts) {
        // These keys additionally sample the OS's physical held state. Browser
        // repeats already mean held input; test that contract separately below.
        if matches!(action, KeyAction::FsPageNext | KeyAction::FsPagePrev) {
            continue;
        }
        let mut expected = None;
        let mut expected_effects = None;
        for route in 0..3 {
            let entry = ["key", "Browser-back", "Browser-forward"][route];
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, action);
            if action == KeyAction::FsDepthParallax {
                app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
                    crate::depth_parallax::DepthViewState::new(app.edit_request_owner_context()),
                ));
            }
            let mut states = Vec::new();
            let (_, effects) = root_key_effect_probe::capture(|| {
                for repeat in [false, true] {
                    crate::test_ui::run_1212_pass(&ctx, raw(vec![key(repeat)]), |ctx| {
                        assert_eq!(
                            ctx.input(|i| i.events.iter().find_map(|e| {
                                if let egui::Event::Key { repeat, .. } = e {
                                    Some(*repeat)
                                } else {
                                    None
                                }
                            })),
                            Some(repeat),
                            "egui repeat: {action:?}"
                        );
                        let outcome = if route == 0 {
                            // The first press can move the anchor; the next pass uses the new page.
                            let current = app.fullscreen_idx.unwrap_or(1);
                            app.handle_fs_key_input(ctx, current, false)
                        } else {
                            delivered(&mut app, ctx, action, route - 1, repeat)
                        };
                        states.push(snapshot(&mut app, &outcome));
                    })
                    .drop_without_applying_deltas();
                    #[cfg(windows)]
                    crate::key_input::clear_test_frame();
                }
            });
            if let Some(expected) = &expected {
                if &states != expected {
                    failures.push(format!(
                        "{action:?}: Browser entry={entry}: states {states:?} != {expected:?}"
                    ));
                }
            } else {
                expected = Some(states);
            }
            let effects = root_key_effect_probe::normalize_fixture_effects(effects, app.tmp.path());
            if let Some(expected) = &expected_effects {
                if &effects != expected {
                    failures.push(format!(
                        "{action:?}: Browser entry={entry}: requests {effects:?} != {expected:?}"
                    ));
                }
            } else {
                expected_effects = Some(effects);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_browser_page_repeats_are_logical_held_deliveries() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for action in [KeyAction::FsPageNext, KeyAction::FsPagePrev] {
        assert!(
            image_keys().contains(&action),
            "Image canonical: {action:?}"
        );
        let mut initial_key = None;
        for route in 0..3 {
            let entry = ["key-initial", "Browser-back", "Browser-forward"][route];
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, action);
            for repeat in [false, true] {
                if route == 0 && repeat {
                    // The keymap's released-repeat tests own the OS-level rule;
                    // no synthetic F16 event claims that F16 is physically held.
                    continue;
                }
                crate::test_ui::run_1212_pass(&ctx, raw(vec![key(repeat)]), |ctx| {
                    assert_eq!(
                        ctx.input(|i| i.events.iter().find_map(|event| match event {
                            egui::Event::Key { repeat, .. } => Some(*repeat),
                            _ => None,
                        })),
                        Some(repeat),
                        "{action:?}: entry={entry}"
                    );
                    let result = if route == 0 {
                        app.handle_fs_key_input(ctx, 1, false)
                    } else {
                        delivered(&mut app, ctx, action, route - 1, repeat)
                    };
                    let expected_nav: FsPageNavRequest =
                        FsPageNav::Delta(if action == KeyAction::FsPageNext {
                            1
                        } else {
                            -1
                        })
                        .into();
                    if result.page_nav != expected_nav {
                        failures.push(format!(
                            "{action:?}: entry={entry} repeat={repeat}: {:?} != {expected_nav:?}",
                            result.page_nav
                        ));
                    }
                    let state = snapshot(&mut app, &result);
                    if let Some(expected) = &initial_key {
                        if &state != expected {
                            failures.push(format!(
                                "{action:?}: entry={entry} repeat={repeat}: {state} != {expected}"
                            ));
                        }
                    } else {
                        initial_key = Some(state);
                    }
                })
                .drop_without_applying_deltas();
                #[cfg(windows)]
                crate::key_input::clear_test_frame();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

crate::test_parts::in_parts!(assigned_image_depth_admission_and_effects_match_the_key_handler => image_depth_admission [p0 p1 p2 p3]);
fn image_depth_admission(part: usize, parts: usize) {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for panorama in [false, true] {
        for action in crate::test_parts::rows_of(image_keys(), part, parts) {
            let mut expected = None;
            for assigned in [false, true] {
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, action);
                app.fs_exclusive_view = if panorama {
                    crate::fs_exclusive_view::FsExclusiveView::Panorama(
                        crate::panorama::PanoramaState::new(
                            0.0,
                            0.0,
                            crate::panorama::PanoProjection::Perspective,
                        ),
                    )
                } else {
                    crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
                        crate::depth_parallax::DepthViewState::new(
                            app.edit_request_owner_context(),
                        ),
                    ))
                };
                if panorama {
                    if let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&1)
                    {
                        *source_dims = Some([2000, 1000]);
                    }
                    if !app.is_panorama_mode_active(1) {
                        failures.push(format!(
                            "{action:?}: assigned={assigned}: panorama fixture inactive"
                        ));
                        continue;
                    }
                }
                root_key_effect_probe::capture(|| {
                    crate::test_ui::run_1212_pass(
                        &ctx,
                        raw(if assigned { vec![] } else { vec![key(false)] }),
                        |ctx| {
                            let outcome = if assigned {
                                delivered(&mut app, ctx, action, 0, false)
                            } else {
                                app.handle_fs_key_input(ctx, 1, false)
                            };
                            let state = snapshot(&mut app, &outcome);
                            if let Some(expected) = &expected {
                                if &state != expected { failures.push(format!("{action:?}: assigned={assigned}, projection={panorama}: {state} != {expected}")); }
                            } else {
                                expected = Some(state);
                            }
                        },
                    )
                    .drop_without_applying_deltas();
                });
                #[cfg(windows)]
                crate::key_input::clear_test_frame();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_animation_play_pause_rejects_stills_and_toggles_only_its_page() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for animated in [false, true] {
        for route in 0..6 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, KeyAction::VideoPlayPause);
            if animated {
                let pixels = Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
                let tex = ctx.load_texture(
                    "assigned-animation",
                    pixels.clone(),
                    egui::TextureOptions::LINEAR,
                );
                app.fs_cache.insert(
                    1,
                    FsCacheEntry::Animated {
                        frames: vec![(tex.clone(), 0.1), (tex, 0.1)],
                        frame_pixels: vec![pixels.clone(), pixels],
                        current_frame: 0,
                        playback: crate::fs_animation::AnimationPlayback::Paused,
                        stream: None,
                        source_dims: Some([2, 2]),
                        load_seq: 1,
                    },
                );
            }
            crate::test_ui::run_1212_pass(
                &ctx,
                raw(if route == 0 { vec![key(false)] } else { vec![] }),
                |ctx| {
                    if route == 0 {
                        app.handle_fs_key_input(ctx, 1, false);
                    } else {
                        delivered(&mut app, ctx, KeyAction::VideoPlayPause, route - 1, false);
                    }
                    assert_eq!(
                        matches!(
                            app.fs_cache.get(&1),
                            Some(FsCacheEntry::Animated {
                                playback: crate::fs_animation::AnimationPlayback::Playing { .. },
                                ..
                            })
                        ),
                        animated
                    );
                    assert!(!app.fs_entry_is_animated(2));
                    assert_eq!(app.fullscreen_idx, Some(1));
                },
            )
            .drop_without_applying_deltas();
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
        }
    }
}

#[test]
fn assigned_image_connection_includes_video_and_keeps_inherited_surfaces_closed() {
    // C2b's own fields are connected for all six editors; inherited Key remains refused below.
    for screen in Screen::all().filter(|screen| screen.is_edit()) {
        for input in AssignmentInput::all() {
            let route = crate::assigned_route::assigned_route(
                &RingActionId::Key(KeyAction::HelpShowContextShortcuts),
                screen,
                input,
                &[screen],
            );
            if input == AssignmentInput::Ring {
                assert_eq!(
                    route.execution,
                    Err(crate::assigned_route::Unavailable::EditRing)
                );
            } else {
                assert_eq!(
                    route.execution.unwrap().connection,
                    crate::assigned_route::Connection::Connected
                );
            }
        }
    }
    for key in image_keys() {
        for input in AssignmentInput::all() {
            assert!(crate::assigned_route::runtime_action_allowed(
                &RingActionId::Key(key),
                Screen::Image,
                input
            ));
            assert_eq!(
                crate::assigned_route::runtime_action_allowed(
                    &RingActionId::Key(key),
                    Screen::Video,
                    input
                ),
                action_screens(key).contains(&Screen::Video)
            );
            for screen in
                Screen::all().filter(|s| !matches!(s, Screen::Grid | Screen::Image | Screen::Video))
            {
                assert_eq!(
                    crate::assigned_route::runtime_action_allowed(
                        &RingActionId::Key(key),
                        screen,
                        input
                    ),
                    crate::assigned_route::assigned_route(
                        &RingActionId::Key(key),
                        screen,
                        input,
                        &[]
                    )
                    .execution
                    .is_ok_and(|r| r.connection == crate::assigned_route::Connection::Connected)
                );
                assert!(
                    crate::assigned_route::inherited_route(
                        &RingActionId::Key(key),
                        screen,
                        input,
                        &[]
                    )
                    .execution
                    .is_err()
                );
                assert!(
                    crate::assigned_route::assigned_route(
                        &RingActionId::Key(key),
                        screen,
                        input,
                        &[]
                    )
                    .selectable
                    .is_err()
                );
            }
        }
        assert_eq!(
            RingActionId::Key(key).label_for_context(RingShortcutContext::ImageFullscreen),
            key.description()
        );
    }
}

#[test]
fn assigned_image_scroll_or_turn_browser_repeat_does_not_turn_again_at_the_edge() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    for route in 0..3 {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::FsPageScrollOrTurnNext);
        in_page_scroll::handler_tests::seed(&ctx, &mut app);
        for repeat in [false, true] {
            crate::test_ui::run_1212_pass(&ctx, raw(vec![key(repeat)]), |ctx| {
                assert_eq!(
                    ctx.input(|i| i.events.iter().find_map(|e| match e {
                        egui::Event::Key { repeat, .. } => Some(*repeat),
                        _ => None,
                    })),
                    Some(repeat)
                );
                assert!(app.fs_scroll_layout_matches(ctx));
                let action = if route == 0 {
                    app.handle_fs_key_input(ctx, 1, false)
                } else {
                    delivered(
                        &mut app,
                        ctx,
                        KeyAction::FsPageScrollOrTurnNext,
                        route - 1,
                        repeat,
                    )
                };
                if repeat {
                    assert!(action.page_nav.is_none());
                } else {
                    assert_eq!(
                        action.page_nav,
                        FsPageNavRequest {
                            nav: FsPageNav::Delta(1),
                            landing: Some(FsPageLanding::Start)
                        }
                    );
                }
            })
            .drop_without_applying_deltas();
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
        }
    }
}

#[test]
fn assigned_image_scripts_keep_their_duplicate_limit_without_limiting_key_inputs() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsZoomIn);
    app.settings.operation_script_enabled = true;
    app.operation_script.state = crate::operation_script::OperationScriptState::Ready(Box::new(
        crate::operation_script::CompiledOperationScript::compile(
            "fn slots() { [#{slot:1,label:\"A3\",run:\"entry\"}] } fn entry(s) { [\"FsZoomIn\"] }",
        )
        .unwrap(),
    ));
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        let mut frame = FsScriptFrame::default();
        for slot in [None, Some(1), None, Some(2)] {
            let input = slot
                .map(|slot| app.fullscreen_script_input(slot))
                .unwrap_or_else(|| {
                    app.assigned_image_draw_input(KeyAction::FsZoomIn, None, false, "mixed-pass")
                });
            app.collect_fs_script_slot(&mut frame, Some(input), FsScriptEntry::Pointer);
        }
        let before = app.fs_zoom;
        finish(&mut app, ctx, &mut frame, &mut FsKeyAction::default());
        assert!((app.fs_zoom - before * 1.25 * 1.25 * 1.25).abs() < 0.0001);
        app.notify_fs_script_frame(&mut frame);
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("スクリプト操作 2")
        );
        let after = app.fs_zoom;
        assert!(matches!(
            app.run_assigned_action(
                ctx,
                press(KeyAction::FsImageScriptSlot1, false),
                RingScriptPhase::BeforeRender
            ),
            AssignedOutcome::Rejected("noncanonical script")
        ));
        assert_eq!(app.fs_zoom, after);
    })
    .drop_without_applying_deltas();
}

#[test]
fn assigned_image_script_entry_does_not_execute_assignment_only_bodies() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsSpaceCheck);
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        let (_, rejected, _) = app.execute_fullscreen_script_action(ctx, KeyAction::FsSpaceCheck);
        assert!(rejected);
        assert!(!app.checked.contains(&1));
        assert!(matches!(
            app.run_assigned_action(
                ctx,
                press(KeyAction::FsSpaceCheck, false),
                RingScriptPhase::DrawOwned
            ),
            AssignedOutcome::Fullscreen { .. }
        ));
        assert!(app.checked.contains(&1));
    })
    .drop_without_applying_deltas();
}

#[test]
fn assigned_image_prior_navigation_blocks_every_later_key_body() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsSpreadSingle);
    let _ = root_key_effect_probe::capture(|| {
        crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
            let mut failures = Vec::new();
            for key in image_keys() {
                for prior in ["action", "frame", "continuation"] {
                    let mut frame = FsScriptFrame::default();
                    let request =
                        app.assigned_image_draw_input(key, None, false, "prior-navigation");
                    app.collect_fs_script_slot(&mut frame, Some(request), FsScriptEntry::Pointer);
                    frame.navigation_accepted = prior == "frame";
                    let mut action = FsKeyAction::default();
                    if prior == "action" {
                        action.page_nav = FsPageNav::Delta(1).into();
                    }
                    let before = snapshot(&mut app, &action);
                    let destination = app.page_turn_destination();
                    app.finish_fs_script_frame(
                        ctx,
                        destination,
                        &mut frame,
                        &mut action,
                        &mut None,
                        false,
                        prior == "continuation",
                    );
                    if snapshot(&mut app, &action) != before {
                        failures.push(format!("{key:?}: draw-owned after {prior}-only navigation"));
                    }
                }
            }
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        })
        .drop_without_applying_deltas();
    });
}

#[test]
fn assigned_image_popup_owner_admission_matches_key_for_zoom_and_mirror() {
    let mut failures = Vec::new();
    for action in [
        KeyAction::FsZoomIn,
        KeyAction::FsDisplayMirrorToggle,
        KeyAction::FsBackToList,
        KeyAction::UndoLastAction,
    ] {
        let mut expected = None;
        for assigned in [false, true] {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, action);
            crate::test_ui::run_1212_pass(&ctx, raw(if assigned { vec![] } else { vec![key(false)] }), |ctx| {
                egui::Popup::open_id(ctx, egui::Id::unique("image-review-popup"));
                let before = app.fs_zoom;
                let result = if assigned { delivered(&mut app, ctx, action, 0, false) } else { app.handle_fs_key_input(ctx, 1, false) };
                if action == KeyAction::FsZoomIn && app.fs_zoom <= before { failures.push(format!("{action:?} assigned={assigned}: popup zoom rejected")); }
                let state = format!("{}|mirror={}", snapshot(&mut app, &result), app.display_mirror_effective_for_view());
                if let Some(expected) = &expected { if &state != expected { failures.push(format!("{action:?}: mouse-back after delivery in popup: {state} != {expected}")); } }
                else { expected = Some(state); }
            }).drop_without_applying_deltas();
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_split_navigation_keeps_its_composition_through_final_dispatch() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsSpreadSingle);
    app.spread_mode = SpreadMode::SplitLtr;
    app.fullscreen_page_slice = crate::page_split::PageSlice::Left;
    if let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&1) {
        *source_dims = Some([2000, 1000]);
    }
    app.record_page_dims_for_spread(1, (2000, 1000));
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        let nav = app.spread_page_nav(1);
        assert!(matches!(nav, FsPageNav::Split(_)));
        let mut frame = FsScriptFrame::default();
        let input = app.assigned_image_draw_input(
            KeyAction::FsSpreadSingle,
            None,
            false,
            "split-after-nav",
        );
        app.collect_fs_script_slot(&mut frame, Some(input), FsScriptEntry::Pointer);
        let mut action = FsKeyAction {
            page_nav: nav.into(),
            ..Default::default()
        };
        finish(&mut app, ctx, &mut frame, &mut action);
        assert_eq!(app.spread_mode, SpreadMode::SplitLtr);
        assert_eq!(action.page_nav.nav, nav);
        app.finish_fullscreen_key_action(ctx, 1, action);
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(
            app.fullscreen_page_slice,
            crate::page_split::PageSlice::Right
        );
    })
    .drop_without_applying_deltas();
}

#[test]
fn assigned_image_identity_is_bounded_to_the_current_page_and_configuration() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsZoomIn);
    let input = app.assigned_image_draw_input(KeyAction::FsZoomIn, None, false, "bounded-identity");
    let script = app.fs_script_display_identity();
    app.items[3] = GridItem::Image(app.tmp.path().join("unrelated.png"));
    let next = app.assigned_image_draw_input(KeyAction::FsZoomIn, None, false, "bounded-identity");
    assert_eq!(input.identity, next.identity);
    assert_ne!(script, app.fs_script_display_identity());
    app.settings.ring_shortcuts.mouse_buttons_image.back =
        RingActionId::Key(KeyAction::FsRefBoardPlaceImage);
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        assert!(
            app.dispatch_mouse_button_with_repeat(
                ctx,
                MouseButtonSlot::Back,
                crate::app::ActionSurface::Viewer,
                "browser-repeat-before-identity",
                true
            )
            .script_slot
            .is_none()
        );
    })
    .drop_without_applying_deltas();
}

#[test]
fn assigned_image_rotation_spread_and_fit_popups_match_key_effects() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for menu in ["rotation", "spread", "fit"] {
        for action in [
            KeyAction::FsZoomIn,
            KeyAction::FsAdjustSlot1,
            KeyAction::RatingItem3,
            KeyAction::FsBackToList,
            KeyAction::FsPageNext,
        ] {
            let mut expected = None;
            for route in 0..6 {
                let entry = [
                    "key",
                    "mouse-back",
                    "mouse-forward",
                    "wheel-click",
                    "mouse-ring",
                    "gesture",
                ][route];
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, action);
                let mut params = crate::adjustment::AdjustParams::default();
                params.brightness = 35.0;
                app.settings.preset_slots.slots[0] = Some(crate::adjustment::PresetSlot {
                    name: "popup-review".into(),
                    params,
                });
                crate::test_ui::run_1212_pass(&ctx, raw(if route == 0 { vec![key(false)] } else { vec![] }), |ctx| {
                    let popup = match menu {
                        "rotation" => fs_rotation_popup_id(),
                        "spread" => { app.spread_popup_open = true; egui::Id::unique("fs_spread_btn").with("popup") },
                        _ => { app.fit_popup_open = true; egui::Id::unique("fs_margin_fit_btn").with("popup") },
                    };
                    egui::Popup::open_id(ctx, popup);
                    let zoom = app.fs_zoom;
                    let result = if route == 0 { app.handle_fs_key_input(ctx, 1, false) }
                        else { delivered(&mut app, ctx, action, route - 1, false) };
                    let worked = match action {
                        KeyAction::FsZoomIn => app.fs_zoom > zoom,
                        KeyAction::FsAdjustSlot1 => app.effective_params(1).brightness == 35.0,
                        KeyAction::RatingItem3 => app.get_rating(1) == 3,
                        KeyAction::FsBackToList => result.close || result.close_to_page_list,
                        KeyAction::FsPageNext => result.page_nav.is_none(),
                        _ => unreachable!(),
                    };
                    if !worked { failures.push(format!("{action:?}: entry={entry} menu={menu}: expected effect/admission missing")); }
                    let state = snapshot(&mut app, &result);
                    if let Some(expected) = &expected {
                        if &state != expected { failures.push(format!("{action:?}: entry={entry} menu={menu}: {state} != {expected}")); }
                    } else { expected = Some(state); }
                }).drop_without_applying_deltas();
                #[cfg(windows)]
                crate::key_input::clear_test_frame();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_continuous_edit_notices_match_key_before_adjustment_and_animation_gates() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for animated in [false, true] {
        for action in [
            KeyAction::FsEraseMode,
            KeyAction::FsLocalAdjustMode,
            KeyAction::FsConcealMode,
            KeyAction::FsTextMode,
            KeyAction::FsSnsSplitMode,
        ] {
            let mut expected = None;
            for route in 0..6 {
                let entry = [
                    "key",
                    "mouse-back",
                    "mouse-forward",
                    "wheel-click",
                    "mouse-ring",
                    "gesture",
                ][route];
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, action);
                app.reading_flow = ReadingFlow::Vertical;
                app.adjustment_mode = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
                app.fs_info_panel.left_locked = false;
                if animated {
                    let pixels =
                        std::sync::Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
                    let tex = ctx.load_texture(
                        "continuous-edit-animation",
                        (*pixels).clone(),
                        egui::TextureOptions::LINEAR,
                    );
                    app.fs_cache.insert(
                        1,
                        FsCacheEntry::Animated {
                            frames: vec![(tex.clone(), 0.1), (tex, 0.1)],
                            frame_pixels: vec![pixels.clone(), pixels],
                            current_frame: 0,
                            playback: crate::fs_animation::AnimationPlayback::Paused,
                            stream: None,
                            source_dims: Some([2, 2]),
                            load_seq: 1,
                        },
                    );
                }
                crate::test_ui::run_1212_pass(&ctx, raw(if route == 0 { vec![key(false)] } else { vec![] }), |ctx| {
                    if !app.continuous_reading_active_for_idx(1)
                        || (!animated && !app.still_adjustment_blocks_actions())
                        || app.fs_entry_is_animated(1) != animated
                    {
                        failures.push(format!("{action:?}: entry={entry} animated={animated}: fixture not continuous + adjustment/animation"));
                        return;
                    }
                    let result = if route == 0 { app.handle_fs_key_input(ctx, 1, false) }
                        else { delivered(&mut app, ctx, action, route - 1, false) };
                    // E must report the continuous-reading restriction even when
                    // the later adjustment/animation gates would prevent entry.
                    let notice = match app.fs_boundary_hint {
                        Some(FsBoundaryHint::NavNoOp { reason, .. }) => Some(reason),
                        _ => None,
                    };
                    let expected_notice = (action == KeyAction::FsEraseMode).then_some(
                        FsNavNoOpReason::ContinuousReadingUnavailable(FsContinuousReadingUnavailableFeature::Erase)
                    );
                    if notice != expected_notice {
                        failures.push(format!("{action:?}: entry={entry} animated={animated}: notice {notice:?} != {expected_notice:?}"));
                    }
                    if app.erase_mode || app.local_adjust_mode || app.conceal_mode || app.text_mode || app.sns_split.is_some() {
                        failures.push(format!("{action:?}: entry={entry} animated={animated}: entered an edit tool"));
                    }
                    let state = format!("{}|notice={notice:?}", snapshot(&mut app, &result));
                    if let Some(expected) = &expected {
                        if &state != expected { failures.push(format!("{action:?}: entry={entry} animated={animated}: {state} != {expected}")); }
                    } else { expected = Some(state); }
                }).drop_without_applying_deltas();
                #[cfg(windows)]
                crate::key_input::clear_test_frame();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_rejected_pointer_keeps_focused_overflow_panel() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for panel in [FsOverflowPanelState::Root, FsOverflowPanelState::Slideshow] {
        for route in 0..6 {
            let entry = [
                "key",
                "mouse-back",
                "mouse-forward",
                "wheel-click",
                "mouse-ring",
                "gesture",
            ][route];
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, KeyAction::FsZoomIn);
            app.fs_overflow_panel_state = panel;
            crate::test_ui::run_1212_pass(&ctx, raw(if route == 0 { vec![key(false)] } else { vec![] }), |ctx| {
                let widget_id = egui::Id::unique("focused-overflow-control");
                ctx.memory_mut(|m| m.request_focus(widget_id));
                crate::keyboard_input::cache_keyboard_owner(ctx, KeyboardOwner::FocusedUi {
                    viewport: ctx.viewport_id(), widget_id,
                });
                let zoom = app.fs_zoom;
                if route == 0 { app.handle_fs_key_input(ctx, 1, false); }
                else { delivered(&mut app, ctx, KeyAction::FsZoomIn, route - 1, false); }
                let expected = if route == 0 && panel == FsOverflowPanelState::Root {
                    FsOverflowPanelState::Closed
                } else { panel };
                if app.fs_overflow_panel_state != expected || app.fs_zoom != zoom {
                    failures.push(format!("FsZoomIn: entry={entry} panel={panel:?}: focused overflow dismissal/effect"));
                }
            }).drop_without_applying_deltas();
            #[cfg(windows)]
            crate::key_input::clear_test_frame();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_deferred_wheel_rejection_logs_without_script_notice() {
    #[cfg(windows)]
    let _serial = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for gesture in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::FsNavigatorToggle);
        let before = app.settings.fullscreen_navigator_visible;
        let wheel = |y, modifiers| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            modifiers,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        };
        crate::test_ui::run_1212_ui(&ctx, raw(vec![egui::Event::PointerMoved(egui::pos2(300.0, 200.0)),
            wheel(-120.0, egui::Modifiers::NONE), wheel(120.0, egui::Modifiers::CTRL),
            wheel(-120.0, egui::Modifiers::NONE)]), |ui| {
            let (mut result, mut operation) = wheel_frame_tests::collect_actual_merge(&mut app, ui, false);
            let Some(mut proposal) = result.deferred.take() else {
                failures.push(format!("FsNavigatorToggle: ring/gesture={gesture}: missing mixed wheel proposal"));
                return;
            };
            proposal.secondary_action = recognized(KeyAction::FsNavigatorToggle, gesture);
            app.claim_fs_wheel_frame_after_ui(&mut proposal);
            let result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
            if result.script_slot.is_some() || !result.script_feedback.is_empty()
                || app.fs_feedback_toast.is_some() || app.settings.fullscreen_navigator_visible != before
            {
                failures.push(format!("FsNavigatorToggle: ring/gesture={gesture}: deferred input executed or showed script feedback"));
            }
        }).drop_without_applying_deltas();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_viewer_frame_and_continuation_alone_block_every_later_key_body() {
    let mut failures = Vec::new();
    for surface in ["image", "video", "music"] {
        for prior in ["frame", "continuation"] {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, KeyAction::HelpShowContextShortcuts);
            if surface != "image" {
                let path = app.tmp.path().join("guard-media");
                app.items[1] = if surface == "music" {
                    GridItem::Audio(path)
                } else {
                    GridItem::Video(path)
                };
            }
            crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
                let request = app.assigned_image_draw_input(KeyAction::HelpShowContextShortcuts, None, false, "frame-only");
                let screen = if surface == "image" { Screen::Image } else { Screen::Video };
                let mut initial = press(KeyAction::HelpShowContextShortcuts, false);
                initial.screen = screen;
                initial.surface = app.assigned_surface(ctx, screen);
                let _ = app.run_assigned_action(ctx, initial, RingScriptPhase::DrawOwned);
                if !app.show_context_shortcuts_help { failures.push(format!("HelpShowContextShortcuts: {surface}: control input did not open help")); }
                app.show_context_shortcuts_help = false;
                let mut frame = FsScriptFrame::default();
                app.collect_fs_script_slot(&mut frame, Some(request), FsScriptEntry::Pointer);
                frame.navigation_accepted = prior == "frame";
                let mut action = FsKeyAction::default();
                assert!(!action.navigation_already_accepted());
                let destination = app.page_turn_destination(); app.finish_fs_script_frame(ctx, destination, &mut frame, &mut action, &mut None, false, prior == "continuation");
                if app.show_context_shortcuts_help { failures.push(format!("HelpShowContextShortcuts: {surface}: owner executed after {prior}-only navigation")); }
            }).drop_without_applying_deltas();
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_partner_only_changes_invalidate_adjustment_without_mutating_identity_queries() {
    for change in ["none", "rotation", "key"] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::FsAdjustSlot1);
        app.spread_mode = SpreadMode::LtrCover;
        app.rotation_cache
            .insert(2, crate::rotation_db::Rotation::None);
        app.record_page_dims_for_spread(2, (1600, 900));
        if let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&2) {
            *source_dims = Some([1600, 900]);
        }
        assert_eq!(app.resolve_spread_pair(1), SpreadPair::Single);
        if change == "key" {
            app.rotation_cache
                .insert(2, crate::rotation_db::Rotation::Cw90);
            app.reconcile_spread_landscape_with_rotation(2, crate::rotation_db::Rotation::Cw90);
            assert_eq!(
                app.resolve_spread_pair(1),
                SpreadPair::Double { left: 1, right: 2 }
            );
        }
        let mut params = crate::adjustment::AdjustParams::default();
        params.brightness = 35.0;
        app.settings.preset_slots.slots[0] = Some(crate::adjustment::PresetSlot {
            name: "partner-proof".into(),
            params,
        });
        crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
            let generation = app.items_generation;
            let anchor_key = app.page_path_key(1);
            let scalars = app.operation_script_page_scalars();
            let builds = spread_display_units_build_count_for_test();
            let readonly: &App = &app;
            let request = readonly.assigned_image_draw_input(
                KeyAction::FsAdjustSlot1,
                None,
                false,
                "partner-proof",
            );
            let again = readonly.assigned_image_draw_input(
                KeyAction::FsAdjustSlot1,
                None,
                false,
                "partner-proof",
            );
            assert_eq!(request.identity, again.identity);
            assert_eq!(
                spread_display_units_build_count_for_test(),
                builds,
                "pure identity cannot rebuild topology"
            );
            if change == "rotation" {
                app.rotation_cache
                    .insert(2, crate::rotation_db::Rotation::Cw90);
                app.reconcile_spread_landscape_with_rotation(2, crate::rotation_db::Rotation::Cw90);
                assert_eq!(
                    app.resolve_spread_pair(1),
                    SpreadPair::Double { left: 1, right: 2 }
                );
            } else if change == "key" {
                app.items[2] = GridItem::Image(app.tmp.path().join("different-partner.png"));
            }
            assert_eq!(app.items_generation, generation);
            assert_eq!(app.page_path_key(1), anchor_key);
            assert_eq!(app.operation_script_page_scalars(), scalars);
            let before = (
                app.effective_params(1).brightness,
                app.effective_params(2).brightness,
            );
            let current = app.assigned_image_draw_input(
                KeyAction::FsAdjustSlot1,
                None,
                false,
                "partner-proof",
            );
            assert_eq!(request.identity == current.identity, change == "none");
            let mut frame = FsScriptFrame::default();
            app.collect_fs_script_slot(&mut frame, Some(request), FsScriptEntry::Pointer);
            finish(&mut app, ctx, &mut frame, &mut FsKeyAction::default());
            let after = (
                app.effective_params(1).brightness,
                app.effective_params(2).brightness,
            );
            if change == "none" {
                assert_eq!(after.0, 35.0, "working control must apply adjustment");
            } else {
                assert_eq!(
                    after, before,
                    "partner-only {change} must discard adjustment"
                );
            }
        })
        .drop_without_applying_deltas();
    }
}

#[test]
fn assigned_video_and_music_identity_contains_only_the_single_display_unit() {
    for music in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::HelpShowContextShortcuts);
        let path = app.tmp.path().join("single-media");
        app.items[1] = if music {
            GridItem::Audio(path)
        } else {
            GridItem::Video(path)
        };
        app.spread_mode = SpreadMode::Ltr;
        let before = app.assigned_image_draw_input(
            KeyAction::HelpShowContextShortcuts,
            None,
            false,
            "single-media",
        );
        app.items[2] = GridItem::Image(app.tmp.path().join("irrelevant-partner.png"));
        let after = app.assigned_image_draw_input(
            KeyAction::HelpShowContextShortcuts,
            None,
            false,
            "single-media",
        );
        assert_eq!(
            before.identity, after.identity,
            "media has no spread partner"
        );
    }
}

#[cfg(windows)]
#[test]
fn assigned_viewer_surface_is_fixed_and_queued_surface_changes_are_discarded() {
    use crate::app::assigned_action::AssignedSurface;
    let mut failures = Vec::new();
    for (initial_native, change) in [(false, false), (false, true), (true, true)] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::VideoPerfOverlay);
        let path = app.tmp.path().join("fixed-surface.mp4");
        app.items[1] = GridItem::Video(path.clone());
        let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_native_presenter_hidden_for_test(!initial_native);
        app.fs_cache.insert(
            1,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
            let press = app.assigned_press(
                ctx,
                Screen::Video,
                KeyAction::VideoPerfOverlay,
                None,
                false,
                "fixed-surface",
            );
            assert_eq!(
                press.surface,
                if initial_native {
                    AssignedSurface::NativeVideo
                } else {
                    AssignedSurface::EguiVideo
                }
            );
            let request = if initial_native {
                None
            } else {
                Some(app.assigned_draw_input(press))
            };
            if change {
                app.fs_video_player(1)
                    .unwrap()
                    .set_native_presenter_hidden_for_test(initial_native);
            }
            let before = app.video_perf_overlay_visible;
            if initial_native {
                if !matches!(
                    app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                    AssignedOutcome::Executed { .. }
                ) {
                    failures
                        .push("VideoPerfOverlay: native->hidden changed result form".to_owned());
                }
                if app.video_perf_overlay_visible == before {
                    failures.push("VideoPerfOverlay: fixed native body did not execute".to_owned());
                }
            } else {
                let mut frame = FsScriptFrame::default();
                app.collect_fs_script_slot(&mut frame, request, FsScriptEntry::Pointer);
                finish(&mut app, ctx, &mut frame, &mut FsKeyAction::default());
                if (app.video_perf_overlay_visible != before) == change {
                    failures.push(format!(
                        "VideoPerfOverlay: egui->native={change}: wrong execution admission"
                    ));
                }
            }
        })
        .drop_without_applying_deltas();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn page_jump_1312_key_assignments_script_rtl_amount_and_edges() {
    let _serial = crate::key_input::lock_test_input();
    for (key, forward, count) in [
        (KeyAction::FsPageJumpBackSmall, false, 7),
        (KeyAction::FsPageJumpForwardSmall, true, 7),
        (KeyAction::FsPageJumpBackMedium, false, 11),
        (KeyAction::FsPageJumpForwardMedium, true, 11),
        (KeyAction::FsPageJumpBackLarge, false, 19),
        (KeyAction::FsPageJumpForwardLarge, true, 19),
    ] {
        for rtl in [false, true] {
            for route in 0..7 {
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, key);
                app.reading_direction = if rtl {
                    ReadingDirection::Rtl
                } else {
                    ReadingDirection::Ltr
                };
                app.settings.fullscreen_jump_mode = crate::settings::FullscreenJumpMode::Percent;
                app.settings.fullscreen_jump_percent = 100;
                app.items = (0..201)
                    .map(|i| GridItem::Image(app.tmp.path().join(format!("page-{i}.png"))))
                    .collect();
                app.visible_indices = (0..201).collect();
                app.details_order = (0..201).collect();
                app.rebuild_page_identities_for_test();
                app.fullscreen_idx = Some(100);
                app.settings.fullscreen_page_jump_small_pages = 7;
                app.settings.fullscreen_page_jump_medium_pages = 11;
                app.settings.fullscreen_page_jump_large_pages = 19;
                let expected = Some(if forward { 100 + count } else { 100 - count });
                crate::test_ui::run_1212_pass(
                    &ctx,
                    raw(if route == 0 {
                        vec![self::key(false)]
                    } else {
                        vec![]
                    }),
                    |ctx| {
                        let action = if route == 0 {
                            app.handle_fs_key_input(ctx, 100, false)
                        } else if route == 6 {
                            app.execute_fullscreen_script_action(ctx, key).0
                        } else {
                            delivered(&mut app, ctx, key, route - 1, false)
                        };
                        assert_eq!(action.jump_to, expected, "{key:?} rtl={rtl} route={route}");
                    },
                )
                .drop_without_applying_deltas();
                let edge = if forward { app.items.len() - 1 } else { 0 };
                app.fullscreen_idx = Some(edge);
                let mut action = FsKeyAction::default();
                app.apply_fullscreen_shared_key_action(&ctx, edge, key, &mut action);
                assert!(action.jump_to.is_none());
                assert!(
                    matches!(app.fs_boundary_hint,Some(FsBoundaryHint::Edge{at_end,..}) if at_end==forward)
                );
            }
        }
    }
}

#[test]
fn page_jump_1312_legacy_shared_key_wins_press_and_repeat() {
    let _serial = crate::key_input::lock_test_input();
    for old in [
        KeyAction::FsPageNext,
        KeyAction::FsFixedJumpNext,
        KeyAction::FsFixedJumpNextNoRtl,
        KeyAction::FsContinuousScrollForward,
        KeyAction::FsJumpFirst,
        KeyAction::FsStackJumpNext,
        KeyAction::FsSlideshow,
        KeyAction::FsPageScrollOrTurnNext,
    ] {
        for repeat in [false, true] {
            if old == KeyAction::FsSlideshow && repeat {
                continue;
            }
            let mut expected = None;
            for overlap in [false, true] {
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, old);
                app.settings.fullscreen_jump_mode = crate::settings::FullscreenJumpMode::FixedPages;
                app.settings.fullscreen_fixed_jump_count = 1;
                if old == KeyAction::FsContinuousScrollForward {
                    app.reading_flow = ReadingFlow::Vertical;
                }
                if old == KeyAction::FsStackJumpNext {
                    app.stack_showing_flat = true;
                }
                if old == KeyAction::FsPageScrollOrTurnNext {
                    app.settings.fullscreen_fit_mode = FullscreenFitMode::Width;
                    app.settings.margin_fit_enabled = false;
                    app.settings.fullscreen_up_down_key_action =
                        crate::settings::FullscreenUpDownKeyAction::InPageScroll;
                    in_page_scroll::handler_tests::seed(&ctx, &mut app);
                }
                app.settings.page_turn_animation_enabled = matches!(
                    old,
                    KeyAction::FsContinuousScrollForward
                        | KeyAction::FsStackJumpNext
                        | KeyAction::FsSlideshow
                        | KeyAction::FsPageScrollOrTurnNext
                );
                if overlap {
                    app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                        "[FsImage]\n{} = F16\nFsPageJumpForwardLarge = F16\n",
                        old.ini_name()
                    ));
                }
                let mut events = vec![key(false)];
                if repeat {
                    events.push(key(true));
                }
                let mut state = None;
                crate::test_ui::run_1212_pass(&ctx, raw(events), |ctx| {
                    let mut operation = None;
                    let action =
                        app.handle_fs_key_input_with_operation(ctx, 1, false, &mut operation);
                    // No new jump or operation may appear alongside the legacy effect.
                    if !matches!(
                        old,
                        KeyAction::FsFixedJumpNext
                            | KeyAction::FsFixedJumpNextNoRtl
                            | KeyAction::FsJumpFirst
                    ) {
                        assert!(
                            action.jump_to.is_none(),
                            "{old:?} repeat={repeat} overlap={overlap}"
                        );
                        if action.page_nav.is_none() {
                            assert!(operation.is_none(), "unexpected jump operation: {old:?}");
                        }
                    }
                    state = Some((
                        snapshot(&mut app, &action),
                        app.slideshow_playing,
                        app.fullscreen_idx,
                        operation.is_some(),
                    ));
                })
                .drop_without_applying_deltas();
                if let Some(expected) = &expected {
                    assert_eq!(&state, expected, "{old:?} repeat={repeat}");
                } else {
                    expected = Some(state);
                }
            }
        }
    }
}

#[test]
fn page_jump_1312_mixed_images_spread_continuous_media_and_menu() {
    let _serial = crate::key_input::lock_test_input();
    for mode in [
        SpreadMode::Single,
        SpreadMode::Ltr,
        SpreadMode::Rtl,
        SpreadMode::Vertical,
    ] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::FsPageJumpForwardSmall);
        app.items = (0..8)
            .map(|i| GridItem::Image(app.tmp.path().join(format!("mixed-{i}.png"))))
            .collect();
        app.visible_indices = (0..8).collect();
        app.details_order = (0..8).collect();
        app.spread_mode = mode;
        app.reading_flow = if mode == SpreadMode::Vertical {
            ReadingFlow::Vertical
        } else {
            ReadingFlow::Paged
        };
        app.settings.fullscreen_page_jump_small_pages = 1;
        app.items[2] = GridItem::Video(app.tmp.path().join("skip.mp4"));
        app.rebuild_page_identities_for_test();
        let mut action = FsKeyAction::default();
        app.apply_fullscreen_shared_key_action(
            &ctx,
            1,
            KeyAction::FsPageJumpForwardSmall,
            &mut action,
        );
        assert_eq!(action.jump_to, Some(if mode.is_spread() { 4 } else { 3 }));
        for media in [
            GridItem::Video(app.tmp.path().join("video.mp4")),
            GridItem::Audio(app.tmp.path().join("audio.flac")),
        ] {
            app.items[1] = media;
            app.rebuild_page_identities_for_test();
            let mut out = FsKeyAction::default();
            assert_eq!(
                app.apply_fullscreen_shared_key_action(
                    &ctx,
                    1,
                    KeyAction::FsPageJumpForwardSmall,
                    &mut out
                ),
                super::assigned_image_action::ImageActionResult::Rejected
            );
            assert!(out.jump_to.is_none());
        }
    }
    // The same menu ownership as the legacy fixed jump, not a new blanket popup rule.
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsPageJumpForwardSmall);
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        app.fs_context_menu_idx = Some(1);
        let old = app.execute_fullscreen_script_action(ctx, KeyAction::FsFixedJumpNext);
        let new = app.execute_fullscreen_script_action(ctx, KeyAction::FsPageJumpForwardSmall);
        assert_eq!(new.1, old.1);
        assert_eq!(new.0.jump_to, old.0.jump_to);
    })
    .drop_without_applying_deltas();
}

#[cfg(windows)]
#[test]
fn page_jump_1312_gamepad_assignment_moves_the_image() {
    use crate::gamepad::{PadButton, PadEvent};
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsPageJumpForwardSmall);
    app.settings.fullscreen_page_jump_small_pages = 1;
    app.settings.gamepad_enabled = true;
    app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
        RingActionId::Key(KeyAction::FsPageJumpForwardSmall);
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
        crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            app.dispatch_gamepad_batch(ctx, batch);
        })
        .drop_without_applying_deltas();
    }
    assert_eq!(app.fullscreen_idx, Some(2));
}

#[test]
fn page_jump_1312_arrow_binding_suppresses_fixed_navigation() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsPageJumpForwardSmall);
    app.settings.fullscreen_page_jump_small_pages = 2;
    app.keymap = crate::keymap::Keymap::from_ini_str("[FsImage]\nFsPageJumpForwardSmall = Right\n");
    assert!(app.arrow_action_state_allowed(
        1,
        arrow_owner::ArrowRoute::Image,
        KeyAction::FsPageJumpForwardSmall
    ));
    let mut event = key(false);
    if let egui::Event::Key { key, .. } = &mut event {
        *key = egui::Key::ArrowRight;
    }
    crate::test_ui::run_1212_pass(&ctx, raw(vec![event]), |ctx| {
        let action = app.handle_fs_key_input(ctx, 1, false);
        assert_eq!(action.jump_to, Some(3));
        assert!(action.page_nav.is_none());
    })
    .drop_without_applying_deltas();
}

/// One F16 press through the real key handler. Admission-only capture stops before effects.
struct PeerPress {
    consumed: bool,
    jumped: bool,
    effects: Vec<String>,
}

fn press_peer_keys(app: &mut App, keys: &[KeyAction]) -> PeerPress {
    let ctx = egui::Context::default();
    install_fs_navigator_input_tracking(&ctx);
    crate::key_input::install_operation_input_plugin(&ctx);
    let ini: String = keys
        .iter()
        .map(|k| format!("[{}]\n{} = F16\n", k.context().ini_name(), k.ini_name()))
        .collect();
    app.keymap = crate::keymap::Keymap::from_ini_str(&ini);
    let (mut consumed, mut jumped) = (false, false);
    let (_, effects) = root_key_effect_probe::capture_admissions(|| {
        crate::test_ui::run_1212_pass(&ctx, raw(vec![key(false)]), |ctx| {
            jumped = app.handle_fs_key_input(ctx, 1, false).jump_to.is_some();
            consumed = !ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::F16,
                            pressed: true,
                            ..
                        }
                    )
                })
            });
        })
        .drop_without_applying_deltas();
    });
    PeerPress {
        consumed,
        jumped,
        effects,
    }
}

/// Every existing key of `scopes` keeps a press it shares with each of `new`.
/// Building an App costs about 50 times one press, so the rows share one App. Two checks keep
/// state left by an earlier row from hiding a failure: a key the shared App rejects must also be
/// rejected by a fresh App, and each new key must still be admitted alone after every row.
/// Returns the accepted keys.
pub(super) fn assert_peers_keep_shared_press(
    scopes: &[crate::keymap::KeyContext],
    excluded: &[KeyAction],
    new: &[KeyAction],
    fresh: impl Fn(&egui::Context, KeyAction) -> crate::app::AppTestEnvForTest,
    after_press: impl Fn(&App),
) -> std::collections::BTreeSet<&'static str> {
    let shared_ctx = egui::Context::default();
    // The App owns the process-wide test locks: drop it before building a fresh one.
    let mut shared = Some(fresh(&shared_ctx, new[0]));
    let mut accepted = std::collections::BTreeSet::new();
    let mut rejected = Vec::new();
    for old in root_key_effect_probe::press_peers(scopes, excluded) {
        let app = shared.as_mut().unwrap();
        let admitted = format!("admit:{old:?}");
        let baseline = press_peer_keys(app, &[old]);
        if !baseline.consumed {
            rejected.push(old);
            continue;
        }
        accepted.insert(old.ini_name());
        assert!(
            baseline.effects.contains(&admitted),
            "missing admission trap for {old:?}: {:?}",
            baseline.effects
        );
        after_press(app);
        for added in new {
            let new_admitted = format!("admit:{added:?}");
            let both = press_peer_keys(app, &[old, *added]);
            assert!(both.consumed, "lost peer {old:?} with {added:?}");
            assert!(!both.jumped, "{added:?} moved the page with {old:?}");
            assert!(
                both.effects.contains(&admitted),
                "{added:?} hid {old:?}: {:?}",
                both.effects
            );
            assert!(
                !both.effects.contains(&new_admitted),
                "{added:?} stole {old:?}: {:?}",
                both.effects
            );
            let alone = press_peer_keys(app, &[*added]);
            assert!(
                alone.consumed && alone.effects.contains(&new_admitted),
                "state left by {old:?} blocks {added:?}: {:?}",
                alone.effects
            );
            after_press(app);
        }
    }
    drop(shared.take());
    for old in rejected {
        let ctx = egui::Context::default();
        let mut app = fresh(&ctx, old);
        assert!(
            !press_peer_keys(&mut app, &[old]).consumed,
            "state left by an earlier row hid {old:?}"
        );
    }
    accepted
}

crate::test_parts::in_parts!(page_jump_all_image_peers => page_jump_peer_part [small_back small_forward medium_back medium_forward large_back large_forward]);
fn page_jump_peer_part(part: usize, _: usize) {
    let _serial = crate::key_input::lock_test_input();
    let new: Vec<_> = KeyAction::all()
        .iter()
        .copied()
        .filter(|a| a.page_jump().is_some())
        .collect();
    assert_eq!(new.len(), 6);
    // The view reset was added later, so it yields to these keys instead.
    let excluded = [&new[..], &[KeyAction::FsResetView]].concat();
    let accepted = assert_peers_keep_shared_press(
        FS_IMAGE_ACTIVE_SCOPES,
        &excluded,
        &new[part..=part],
        ready,
        |_| {},
    );
    for required in [KeyAction::FsJumpFirst, KeyAction::FsJumpLast] {
        assert!(accepted.contains(required.ini_name()));
    }
}
