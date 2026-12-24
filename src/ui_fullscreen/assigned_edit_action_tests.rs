//! C2b comparison through physical keys and the public resolved-input entrances (unrun).
use super::*;
use crate::app::assigned_action::{AssignedOutcome, RingScriptPhase};
use crate::assigned_route::{
    AssignmentInput, ScreenAssignments, action_screens, assigned_route, canonical,
};
use crate::keymap::{KeyTrigger, OperationScreenId as Screen};
use crate::ring_shortcut::{
    MouseButtonSlot, MouseGestureBinding, MouseGestureDirection, RightDragContext, RingActionId,
};

fn cases() -> Vec<(Screen, KeyAction)> {
    Screen::all()
        .filter(|s| s.is_edit())
        .flat_map(|screen| {
            KeyAction::all()
                .iter()
                .copied()
                .filter(move |key| {
                    key.is_user_facing()
                        && key.trigger() == KeyTrigger::Press
                        && action_screens(*key).contains(&screen)
                        && assigned_route(
                            &canonical(RingActionId::Key(*key), screen, AssignmentInput::Gesture),
                            screen,
                            AssignmentInput::Gesture,
                            &[screen],
                        )
                        .selectable
                        .is_ok()
                })
                .map(move |key| (screen, key))
        })
        .collect()
}

fn select_screen(app: &mut App, screen: Screen) {
    app.erase_mode = screen == Screen::Erase;
    app.conceal_mode = screen == Screen::Conceal;
    app.text_mode = screen == Screen::Text;
    app.local_adjust_mode = screen == Screen::LocalAdjust;
    app.export_crop_mode = screen == Screen::Crop;
    app.sns_split = (screen == Screen::SnsSplit).then_some(crate::sns_split::SnsSplitLayout {
        target: crate::sns_split::SnsTarget::X,
        count: 2,
        seam_permille: 17,
        group: crate::export_crop::CropRect {
            min_x: 0.1,
            min_y: 0.1,
            max_x: 0.9,
            max_y: 0.9,
        },
    });
}

fn ready(ctx: &egui::Context, screen: Screen, key: KeyAction) -> crate::app::AppTestEnvForTest {
    use crate::app::EraseTool;
    use crate::mask_db::{Shape, ShapeOp};
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("editor.png");
    image::RgbImage::new(8, 8).save(&path).unwrap();
    app.items = vec![GridItem::Image(path.clone())];
    app.visible_indices = vec![0];
    app.image_metas = vec![Some((8, 8))];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    app.native_video_in_window_active = true;
    app.video_in_window_mode = true;
    app.items_generation = app.items_generation.wrapping_add(1);
    app.rotation_cache
        .insert(0, crate::rotation_db::Rotation::None);
    let pixels = Arc::new(egui::ColorImage::filled([8, 8], egui::Color32::WHITE));
    let tex = ctx.load_texture("c2b", (*pixels).clone(), Default::default());
    let load_seq = app.input_seq;
    app.fs_cache.insert(
        0,
        crate::fs_animation::FsCacheEntry::Static {
            pdf_metadata: None,
            pdf_rerender_failures: Vec::new(),
            tex,
            pixels,
            source_dims: Some([8, 8]),
            load_seq,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    select_screen(&mut app, screen);
    app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
        "[{}]\n{} = F16\n",
        key.context().ini_name(),
        key.ini_name()
    ));
    app.erase_mask_size = [8, 8];
    app.erase_mask = Some(vec![false; 64]);
    app.conceal_mask_size = [8, 8];
    app.conceal_mask = Some(vec![false; 64]);
    app.push_undo_snapshot();
    app.erase_mask.as_mut().unwrap()[0] = true;
    app.push_conceal_undo();
    app.conceal_mask.as_mut().unwrap()[0] = true;
    if key == KeyAction::EraseRedo {
        assert!(app.undo_erase());
    }
    if key == KeyAction::ConcealRedo {
        assert!(app.undo_conceal());
    }
    app.erase_tool = if key == KeyAction::EraseToolSelect {
        EraseTool::Brush
    } else {
        EraseTool::Select
    };
    app.conceal_tool = if key == KeyAction::ConcealToolSelect {
        crate::conceal::ConcealTool::Brush
    } else {
        crate::conceal::ConcealTool::Select
    };
    let shape = Shape::Rect {
        op: ShapeOp::Add,
        center: (3.0, 3.0),
        half_w: 1.0,
        half_h: 1.0,
        rotation_rad: 0.0,
    };
    app.erase_shapes = vec![shape.clone()];
    app.conceal_shapes = vec![shape];
    app.erase_selected_shape = Some(0);
    app.conceal_selected_shape = Some(0);
    app.erase_paint_mode = key != KeyAction::ErasePaintMode;
    app.conceal_paint_mode = key != KeyAction::ConcealPaintMode;
    if key == KeyAction::EraseConfirmPolygon {
        app.erase_tool = EraseTool::Polygon;
        app.erase_lasso_points = vec![(1.0, 1.0), (5.0, 1.0), (5.0, 5.0)];
    }
    if key == KeyAction::ConcealConfirmPolygon {
        app.conceal_tool = crate::conceal::ConcealTool::Polygon;
        app.conceal_lasso_points = vec![(1.0, 1.0), (5.0, 1.0), (5.0, 5.0)];
    }
    app.local_adjust_mask_paint_add = key != KeyAction::LaPaintAdd;
    app.local_adjust_mask_tool = if key == KeyAction::LaToolSelect {
        crate::app::LocalAdjustMaskTool::Brush
    } else {
        crate::app::LocalAdjustMaskTool::Select
    };
    app.local_adjust_page_layers.insert(
        0,
        vec![local_adjust_core::LocalAdjustmentLayer::new(
            "test",
            local_adjust_core::LocalMask::RasterVector(local_adjust_core::RasterVectorMask {
                width: 8,
                height: 8,
                alpha: local_adjust_core::MaskAlpha::new(vec![0.0; 64]),
                shapes: vec![local_adjust_core::MaskShape::Ellipse {
                    op: local_adjust_core::ShapeOp::Add,
                    center: [3.0, 3.0],
                    rx: 1.0,
                    ry: 1.0,
                    rotation_rad: 0.0,
                }],
            }),
            local_adjust_core::LocalEffect::None,
        )],
    );
    if key == KeyAction::UndoLastAction {
        let before = app.local_adjust_page_layers[&0].clone();
        app.local_adjust_page_layers.get_mut(&0).unwrap()[0].opacity = 0.5;
        let after = app.local_adjust_page_layers[&0].clone();
        app.capture_local_adjustment_undo(0, before, after, "c2b".into());
    }
    app.settings
        .ring_shortcuts
        .mouse_gesture_result_toast_visible = false;
    app.local_adjust_mask_edit_target = crate::app::LocalAdjustMaskEditTarget::Base;
    app.export_crop_page_settings.insert(
        0,
        crate::export_crop::CropSettings::authored(
            crate::export_crop::CropRect::full(8, 8),
            crate::export_crop::CropAspectMode::Free,
            [8, 8],
        ),
    );
    app.local_adjust_selected_layers.insert(0, 0);
    app.local_adjust_selected_shape = Some(0);
    if key == KeyAction::LaConfirmPolygon {
        app.local_adjust_mask_tool = crate::app::LocalAdjustMaskTool::Polygon;
        app.local_adjust_mask_lasso_points = vec![[1.0, 1.0], [5.0, 1.0], [5.0, 5.0]];
    }
    let page_key = app.page_path_key(0).unwrap();
    let objects = vec![comic_core::AnnotationObject::new_text(
        1,
        (2.0, 2.0),
        Default::default(),
    )];
    app.comic_docs.insert(page_key.clone(), objects.clone());
    app.comic_undo_key = Some(page_key);
    app.comic_undo_baseline = objects.clone();
    app.comic_undo_stack = vec![Vec::new()];
    app.comic_redo_stack = vec![objects];
    app
}

fn snapshot(app: &App) -> String {
    format!(
        "{:?}|{:?}|{:?}|{:?}",
        (
            app.assigned_edit_screen(),
            &app.erase_mask,
            &app.erase_shapes,
            app.erase_tool,
            &app.erase_lasso_points,
            app.erase_paint_mode,
            app.fs_pixel_grid_enabled
        ),
        (
            &app.conceal_mask,
            &app.conceal_shapes,
            app.conceal_tool,
            &app.conceal_lasso_points,
            app.conceal_paint_mode,
            app.settings.conceal_type
        ),
        (
            &app.comic_undo_stack,
            &app.comic_redo_stack,
            app.local_adjust_mask_tool,
            &app.local_adjust_page_layers,
            app.local_adjust_show_source,
            app.local_adjust_show_mask,
            app.local_adjust_mask_paint_add,
            app.show_context_shortcuts_help,
            app.fs_feedback_toast.as_ref().map(|toast| &toast.0),
            app.book_append_undo_revision,
            app.fullscreen_idx
        ),
        (
            app.export_dialog.is_some(),
            app.erase_inpaint_pending.len(),
            app.meta_undo.undo_len(),
            app.meta_undo.redo_len()
        )
    )
}

fn install(app: &mut App, screen: Screen, action: RingActionId) {
    app.settings.ring_shortcuts.screens.insert(
        screen.name().into(),
        ScreenAssignments {
            back: Some(action.clone()),
            forward: Some(action.clone()),
            middle: Some(action.clone()),
            gestures: vec![MouseGestureBinding::new(
                vec![MouseGestureDirection::Up],
                action,
            )],
            ..Default::default()
        },
    );
}

fn deliver(app: &mut App, ctx: &egui::Context, screen: Screen, entry: usize, opened: &[Screen]) {
    match entry {
        0 => {
            app.handle_fs_key_input(ctx, 0, false);
            if screen == Screen::LocalAdjust {
                app.handle_local_adjust_bucket_key(ctx);
            }
        }
        1..=3 => {
            app.dispatch_mouse_button_with_repeat_and_screens(
                ctx,
                [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ][entry - 1],
                crate::app::ActionSurface::Viewer,
                "c2b",
                false,
                opened,
            );
        }
        4 | 5 => {
            let press = crate::MouseNavPresses {
                count: 1,
                has_non_repeat: true,
            };
            app.dispatch_added_screen_mouse_navigation_with_screens(
                ctx,
                if entry == 4 {
                    press
                } else {
                    Default::default()
                },
                if entry == 5 {
                    press
                } else {
                    Default::default()
                },
                opened,
            );
        }
        6 => {
            let command = app.right_drag_mouse_gesture_command_with_screens(
                RightDragContext::EditMode,
                &[MouseGestureDirection::Up],
                opened,
            );
            app.execute_right_drag_command_before_fullscreen_render(ctx, command);
        }
        _ => unreachable!(),
    }
}

crate::test_parts::in_parts!(assigned_c2b_all_table_actions_match_initial_key_across_six_inputs_parts => assigned_c2b_all_table_actions_match_initial_key_across_six_inputs [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
fn assigned_c2b_all_table_actions_match_initial_key_across_six_inputs(part: usize, parts: usize) {
    let _guard = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for (screen, key) in crate::test_parts::rows_of(cases(), part, parts) {
        let mut reference = None;
        for entry in 0..=6 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, screen, key);
            let action = canonical(RingActionId::Key(key), screen, AssignmentInput::Gesture);
            install(&mut app, screen, action);
            let before = snapshot(&app);
            ctx.run_pass(
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events: vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    ..Default::default()
                },
                |ctx| {
                    deliver(&mut app, ctx, screen, entry, &[screen]);
                },
            )
            .drop_without_applying_deltas();
            let after = snapshot(&app);
            if before == after {
                failures.push(format!("no effect: {screen:?} {key:?} entry={entry}"));
            }
            if entry == 0 {
                reference = Some(after);
            } else if reference.as_ref() != Some(&after) {
                failures.push(format!(
                    "{screen:?} {key:?} entry={entry}: {after} != {reference:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_c2b_table_covers_63_editor_press_actions() {
    let doc = include_str!("../../docs/input-assignment-1212-c2b-actions.md");
    let rows = doc
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect::<Vec<_>>();
    let cases = cases();
    assert_eq!(rows.len(), cases.len());
    assert_eq!(
        cases
            .iter()
            .filter(|(_, k)| matches!(
                k.context(),
                crate::keymap::KeyContext::Erase
                    | crate::keymap::KeyContext::Conceal
                    | crate::keymap::KeyContext::Crop
                    | crate::keymap::KeyContext::SnsSplit
                    | crate::keymap::KeyContext::Text
                    | crate::keymap::KeyContext::LocalAdjust
            ))
            .count(),
        63
    );
    for (screen, key) in cases {
        assert!(
            rows.iter()
                .any(|line| line.starts_with(&format!("| `{screen:?}` | `{}` |", key.ini_name())))
        );
    }
}

crate::test_parts::in_parts!(assigned_c2b_stale_surface_text_ime_and_modal_are_rejected_parts => assigned_c2b_stale_surface_text_ime_and_modal_are_rejected [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
fn assigned_c2b_stale_surface_text_ime_and_modal_are_rejected(part: usize, parts: usize) {
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase, cache_keyboard_owner};
    for (screen, key) in crate::test_parts::rows_of(cases(), part, parts) {
        for state in 0..4 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, screen, key);
            ctx.run_pass(Default::default(), |ctx| {
                let press = app.assigned_press(ctx, screen, key, None, false, "c2b-stale");
                match state {
                    0 => {
                        select_screen(
                            &mut app,
                            if screen == Screen::Erase {
                                Screen::Text
                            } else {
                                Screen::Erase
                            },
                        );
                    }
                    1 | 2 => cache_keyboard_owner(
                        ctx,
                        KeyboardOwner::TextInput {
                            viewport: ctx.viewport_id(),
                            widget_id: egui::Id::unique("c2b-text"),
                            phase: if state == 1 {
                                TextInputPhase::Focused
                            } else {
                                TextInputPhase::ImeComposing
                            },
                        },
                    ),
                    _ => app.show_preferences = true,
                }
                let before = snapshot(&app);
                assert!(matches!(
                    app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                    AssignedOutcome::Rejected(_)
                ));
                assert_eq!(snapshot(&app), before);
            })
            .drop_without_applying_deltas();
        }
    }
}

#[test]
fn assigned_c2b_absent_none_explicit_gesture_two_levels_and_closed_gate() {
    use crate::assigned_route::{AssignmentSlot, AssignmentSource, resolve};
    for screen in Screen::all().filter(|s| s.is_edit()) {
        let mut settings = crate::ring_shortcut::RingShortcutSettings::default();
        settings.mouse_buttons_image.middle = RingActionId::ImageZoomIn;
        settings.mouse_gestures_edit.bindings = vec![
            MouseGestureBinding::new(vec![MouseGestureDirection::Up], RingActionId::ImageZoomOut),
            MouseGestureBinding::new(vec![MouseGestureDirection::Down], RingActionId::ImageZoomIn),
        ];
        for state in 0..3 {
            let key = cases()
                .into_iter()
                .find(|(s, k)| *s == screen && k.context() != crate::keymap::KeyContext::Global)
                .unwrap()
                .1;
            let value = if state == 1 {
                RingActionId::None
            } else {
                RingActionId::Key(key)
            };
            if state > 0 {
                settings.screens.insert(
                    screen.name().into(),
                    ScreenAssignments {
                        back: Some(value.clone()),
                        middle: Some(value.clone()),
                        gestures: vec![MouseGestureBinding::new(
                            vec![MouseGestureDirection::Up],
                            value.clone(),
                        )],
                        ..Default::default()
                    },
                );
            }
            for opened in [&[][..], &[screen][..]] {
                let own = state > 0 && !opened.is_empty();
                for (slot, legacy) in [
                    (
                        AssignmentSlot::Button(MouseButtonSlot::Back),
                        RingActionId::None,
                    ),
                    (
                        AssignmentSlot::Button(MouseButtonSlot::Middle),
                        RingActionId::ImageZoomIn,
                    ),
                    (
                        AssignmentSlot::Gesture(&[MouseGestureDirection::Up]),
                        RingActionId::ImageZoomOut,
                    ),
                ] {
                    let result = resolve(&settings, screen, slot, opened);
                    assert_eq!(result.action, if own { value.clone() } else { legacy });
                    assert_eq!(result.source == AssignmentSource::Screen, own);
                }
                assert_eq!(
                    resolve(
                        &settings,
                        screen,
                        AssignmentSlot::Gesture(&[MouseGestureDirection::Down]),
                        opened
                    )
                    .action,
                    RingActionId::ImageZoomIn
                );
            }
        }
        for input in [AssignmentInput::Ring] {
            assert_eq!(
                assigned_route(
                    &RingActionId::Key(KeyAction::HelpShowContextShortcuts),
                    screen,
                    input,
                    &[screen]
                )
                .execution,
                Err(crate::assigned_route::Unavailable::EditRing)
            );
        }
    }
}

#[test]
fn assigned_c2b_polygon_vertex_undo_and_drawing_keep_keyboard_history_boundaries() {
    use crate::app::EraseTool;
    let _guard = crate::key_input::lock_test_input();
    for (screen, key) in [
        (Screen::Erase, KeyAction::EraseUndo),
        (Screen::Conceal, KeyAction::ConcealUndo),
    ] {
        for drawing in [false, true] {
            let mut expected = None;
            for entry in 0..=6 {
                let ctx = egui::Context::default();
                let mut app = ready(&ctx, screen, key);
                app.erase_tool = EraseTool::Polygon;
                app.conceal_tool = crate::conceal::ConcealTool::Polygon;
                app.erase_lasso_points = vec![(1.0, 1.0), (3.0, 1.0), (3.0, 3.0)];
                app.conceal_lasso_points = app.erase_lasso_points.clone();
                if drawing {
                    app.erase_last_paint_pos = Some(egui::pos2(2.0, 2.0));
                    app.conceal_last_paint_pos = Some(egui::pos2(2.0, 2.0));
                }
                install(&mut app, screen, RingActionId::Key(key));
                ctx.run_pass(
                    egui::RawInput {
                        events: vec![egui::Event::Key {
                            key: egui::Key::F16,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Default::default(),
                        }],
                        ..Default::default()
                    },
                    |ctx| {
                        deliver(&mut app, ctx, screen, entry, &[screen]);
                    },
                )
                .drop_without_applying_deltas();
                assert_eq!(
                    if screen == Screen::Erase {
                        app.erase_lasso_points.len()
                    } else {
                        app.conceal_lasso_points.len()
                    },
                    2
                );
                let result = snapshot(&app);
                if entry == 0 {
                    expected = Some(result);
                } else {
                    assert_eq!(Some(result), expected);
                }
            }
        }
    }
}

#[test]
fn assigned_c2b_local_polygon_confirm_then_gesture_keeps_the_completed_mask() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, Screen::LocalAdjust, KeyAction::LaConfirmPolygon);
    install(
        &mut app,
        Screen::LocalAdjust,
        RingActionId::Key(KeyAction::LaShowMask),
    );
    ctx.run_pass(Default::default(), |ctx| {
        // The unmodified local canvas right-click path commits before release recognition.
        assert!(app.commit_local_adjust_polygon_from_shortcut(0));
        let layers = app.local_adjust_page_layers[&0].clone();
        let mask_visible = app.local_adjust_show_mask;
        deliver(
            &mut app,
            ctx,
            Screen::LocalAdjust,
            6,
            &[Screen::LocalAdjust],
        );
        assert!(app.local_adjust_mask_lasso_points.is_empty());
        assert_eq!(app.local_adjust_page_layers[&0], layers);
        assert_ne!(app.local_adjust_show_mask, mask_visible);
    })
    .drop_without_applying_deltas();
}

#[test]
fn assigned_c2b_detached_editor_only_changes_the_mounted_window() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, Screen::Erase, KeyAction::ErasePaintMode);
    select_screen(&mut app, Screen::Image);
    let main_before = (app.fullscreen_idx, app.fs_zoom);
    let target =
        app.build_active_context_for_test(Some(1212), crate::app::DetachedSource::Image, |owner| {
            owner.items = vec![GridItem::Image(std::path::PathBuf::from(
                "c2b-disposable.png",
            ))];
            owner.visible_indices = vec![0];
            owner.fullscreen_idx = Some(0);
            owner.erase_mode = true;
            owner.erase_paint_mode = false;
            install(
                owner,
                Screen::Erase,
                RingActionId::Key(KeyAction::ErasePaintMode),
            );
        });
    app.with_window_context_for_test(target, |owner| {
        ctx.run_pass(Default::default(), |ctx| {
            deliver(owner, ctx, Screen::Erase, 1, &[Screen::Erase])
        })
        .drop_without_applying_deltas();
        assert!(owner.erase_paint_mode);
        assert_eq!(owner.fullscreen_idx, Some(0));
    });
    assert_eq!((app.fullscreen_idx, app.fs_zoom), main_before);
}

#[test]
fn assigned_c2b_three_strokes_undo_once_per_mouse_press_without_page_navigation() {
    for entry in 0..=6 {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::Erase, KeyAction::EraseUndo);
        app.erase_undo_stack.clear();
        app.erase_mask = Some(vec![false; 64]);
        for pixel in 0..3 {
            app.push_undo_snapshot();
            app.erase_mask.as_mut().unwrap()[pixel] = true;
        }
        install(
            &mut app,
            Screen::Erase,
            RingActionId::Key(KeyAction::EraseUndo),
        );
        for remaining in (0..3).rev() {
            ctx.run_pass(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    ..Default::default()
                },
                |ctx| {
                    deliver(&mut app, ctx, Screen::Erase, entry, &[Screen::Erase]);
                },
            )
            .drop_without_applying_deltas();
            assert_eq!(
                app.erase_mask
                    .as_ref()
                    .unwrap()
                    .iter()
                    .filter(|&&v| v)
                    .count(),
                remaining
            );
            assert_eq!(app.fullscreen_idx, Some(0));
        }
    }
}

#[test]
fn assigned_c2b_recognized_gesture_does_not_follow_a_different_editor() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, Screen::Text, KeyAction::TextConfirm);
    install(
        &mut app,
        Screen::Text,
        RingActionId::Key(KeyAction::TextConfirm),
    );
    let command = app.right_drag_mouse_gesture_command_with_screens(
        RightDragContext::EditMode,
        &[MouseGestureDirection::Up],
        &[Screen::Text],
    );
    assert!(matches!(
        &command,
        crate::ring_shortcut::RightDragCommand::MouseGesture {
            origin: crate::assigned_route::AssignmentOrigin::Own(Screen::Text),
            ..
        }
    ));
    select_screen(&mut app, Screen::Erase);
    let before = snapshot(&app);
    ctx.run_pass(Default::default(), |ctx| {
        app.execute_right_drag_command_before_fullscreen_render(ctx, command);
    })
    .drop_without_applying_deltas();
    assert_eq!(snapshot(&app), before);
}
