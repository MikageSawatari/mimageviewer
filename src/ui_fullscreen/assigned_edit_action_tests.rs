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
            min_x: 1.0,
            min_y: 1.0,
            max_x: 7.0,
            max_y: 7.0,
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
    app.settings.video_in_window_mode = true;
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
            preview: None,
            pdf_rerender_failures: Vec::new(),
            tex,
            pixels,
            source_dims: Some([8, 8]),
            load_seq,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    app.page_identity_index = Arc::new(
        crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
            &app.items,
            None,
            app.settings.file_type_visibility.clone(),
        ),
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
        Arc::new(vec![local_adjust_core::LocalAdjustmentLayer::new(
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
        )]),
    );
    // Export must not wait for an unrelated local-adjustment worker in this fixture.
    if matches!(screen, Screen::Crop | Screen::SnsSplit) {
        app.local_adjust_page_layers.clear();
    }
    if key == KeyAction::UndoLastAction {
        let before = app.local_adjust_page_layers[&0].clone();
        Arc::make_mut(app.local_adjust_page_layers.get_mut(&0).unwrap())[0].opacity = 0.5;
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
    let redo_objects = vec![comic_core::AnnotationObject::new_text(
        2,
        (6.0, 6.0),
        Default::default(),
    )];
    app.comic_docs.insert(page_key.clone(), objects.clone());
    app.comic_undo_key = Some(page_key);
    app.comic_undo_baseline = objects.clone();
    app.comic_undo_stack = vec![Vec::new()];
    app.comic_redo_stack = vec![redo_objects];
    for slot in 0..4 {
        app.settings.conceal_presets[slot] = Some(crate::conceal::ConcealPreset {
            fill_opacity_percent: 10 + slot as u8,
            ..Default::default()
        });
    }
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
            app.settings.conceal_type,
            app.settings.conceal_fill_opacity_percent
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
            app.comic_docs.values().collect::<Vec<_>>(),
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
            app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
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
            crate::test_ui::run_1212_pass(
                &ctx,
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
            // Retire the submitted worker before its disposable source and database disappear.
            for pending in app.erase_inpaint_pending.values() {
                pending
                    .cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            app.erase_inpaint_pending.clear();
            // The physical SNS FsExport intentionally refuses the generic export entrance.
            // Its unchanged document/dialog state is a refusal, never a positive editing effect.
            let expected_refusal = screen == Screen::SnsSplit && key == KeyAction::FsExport;
            if expected_refusal {
                if app.export_dialog.is_some() || before != after {
                    failures.push(format!("generic export escaped SNS refusal: entry={entry}"));
                }
            } else if before == after {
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
    let table_cases = cases();
    assert_eq!(rows.len(), table_cases.len());
    assert_eq!(
        table_cases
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
    for (screen, key) in table_cases {
        assert!(
            rows.iter()
                .any(|line| line.starts_with(&format!("| `{screen:?}` | `{}` |", key.ini_name())))
        );
    }
}

crate::test_parts::in_parts!(assigned_c2b_stale_surface_text_ime_and_modal_are_rejected_parts => assigned_c2b_stale_surface_text_ime_and_modal_are_rejected [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
fn assigned_c2b_stale_surface_text_ime_and_modal_are_rejected(part: usize, parts: usize) {
    let _guard = crate::key_input::lock_test_input();
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase, cache_keyboard_owner};
    for (screen, key) in crate::test_parts::rows_of(cases(), part, parts) {
        for state in 0..4 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, screen, key);
            crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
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
        settings.mouse_buttons_image.middle = RingActionId::ImagePixelGrid;
        settings.mouse_gestures_edit.bindings = vec![
            MouseGestureBinding::new(
                vec![MouseGestureDirection::Up],
                RingActionId::ImageToggleMetadata,
            ),
            MouseGestureBinding::new(
                vec![MouseGestureDirection::Down],
                RingActionId::ImagePixelGrid,
            ),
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
                        RingActionId::ImagePixelGrid,
                    ),
                    (
                        AssignmentSlot::Gesture(&[MouseGestureDirection::Up]),
                        RingActionId::ImageToggleMetadata,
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
                    RingActionId::ImagePixelGrid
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
                crate::test_ui::run_1212_pass(
                    &ctx,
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

fn canvas_rect() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0))
}
fn canvas_transform() -> DisplayedImageTransform {
    use crate::displayed_image_transform::*;
    DisplayedImageTransform::from_resolved_rect(
        DisplayedImageTransformInput {
            mirror_x: false,
            page_idx: 0,
            viewport_rect: canvas_rect(),
            source_size: egui::vec2(8.0, 8.0),
            texture_size: egui::vec2(8.0, 8.0),
            rotation: crate::rotation_db::Rotation::None,
            free_rotation_rad: 0.0,
            content_bbox: None,
            fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
            fit_scale_limits: FullscreenFitScaleLimits::default(),
            pixels_per_point: 1.0,
            placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            pixel_fit: RectPixelFit::Texels,
        },
        egui::Rect::from_min_size(egui::pos2(380.0, 100.0), egui::vec2(400.0, 400.0)),
    )
    .unwrap()
}
fn pointer(button: egui::PointerButton, pressed: bool, pos: egui::Pos2) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Default::default(),
    }
}
fn pointer_frame(ctx: &egui::Context, events: Vec<egui::Event>, run: impl FnMut(&egui::Context)) {
    pointer_frame_in_viewport(ctx, egui::ViewportId::ROOT, events, run);
}
fn pointer_frame_in_viewport(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    events: Vec<egui::Event>,
    run: impl FnMut(&egui::Context),
) {
    let mut input = egui::RawInput {
        viewport_id: viewport,
        screen_rect: Some(canvas_rect()),
        events,
        focused: true,
        ..Default::default()
    };
    input.viewports.insert(
        viewport,
        egui::ViewportInfo {
            parent: (viewport != egui::ViewportId::ROOT).then_some(egui::ViewportId::ROOT),
            focused: Some(true),
            ..Default::default()
        },
    );
    crate::test_ui::run_1212_pass(&ctx, input, run).drop_without_applying_deltas();
}

#[test]
fn assigned_c2b_local_polygon_press_before_own_gesture_in_same_or_separate_pass() {
    let _guard = crate::key_input::lock_test_input();
    for separate in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::LocalAdjust, KeyAction::LaConfirmPolygon);
        install(
            &mut app,
            Screen::LocalAdjust,
            RingActionId::Key(KeyAction::LaToolBrush),
        );
        app.settings.ring_shortcuts.set_right_drag_mode(
            RightDragContext::EditMode,
            crate::ring_shortcut::RightDragMode::MouseGesture,
        );
        let transform = canvas_transform();
        let start = egui::pos2(600.0, 350.0);
        let end = start + egui::vec2(0.0, -100.0);
        let before_layers = app.local_adjust_page_layers[&0].clone();
        let before_history = app.meta_undo.undo_len();
        let mut passes = vec![vec![
            egui::Event::PointerMoved(start),
            pointer(egui::PointerButton::Secondary, true, start),
        ]];
        let release = vec![
            egui::Event::PointerMoved(end),
            pointer(egui::PointerButton::Secondary, false, end),
        ];
        if separate {
            passes.push(release);
        } else {
            passes[0].extend(release);
        }
        let mut recognized = false;
        for events in passes {
            pointer_frame(&ctx, events, |ctx| {
                // Use the actual pointer edge/origin and production recognizer, opening only the test screen.
                let events = ctx.input(|i| i.events.clone());
                let mut command = None;
                for event in events {
                    match event {
                        egui::Event::PointerButton {
                            button: egui::PointerButton::Secondary,
                            pressed: true,
                            pos,
                            ..
                        } => app.start_mouse_gesture(
                            ctx,
                            crate::ring_shortcut::RightDragOwner::Root,
                            RightDragContext::EditMode,
                            pos,
                            None,
                        ),
                        egui::Event::PointerButton {
                            button: egui::PointerButton::Secondary,
                            pressed: false,
                            pos,
                            ..
                        } => {
                            command = app
                                .recognize_mouse_gesture_with_pos_and_screens(
                                    ctx,
                                    crate::ring_shortcut::RightDragOwner::Root,
                                    RightDragContext::EditMode,
                                    pos,
                                    false,
                                    true,
                                    &[Screen::LocalAdjust],
                                )
                                .command;
                        }
                        _ => {}
                    }
                }
                let action = if let Some(command) = command {
                    recognized = true;
                    FsSecondaryAction::Recognized {
                        context: RightDragContext::EditMode,
                        pos: end,
                        egui_click: false,
                        recognition: crate::ring_shortcut::RightDragRecognition::command(command),
                    }
                } else {
                    FsSecondaryAction::None
                };
                let (_, deferred) =
                    app.apply_fs_secondary_before_canvas(ctx, action, Default::default(), true);
                if deferred.is_some() {
                    assert_eq!(
                        app.local_adjust_mask_tool,
                        crate::app::LocalAdjustMaskTool::Polygon
                    );
                }
                app.handle_local_adjust_canvas_input(
                    ctx,
                    canvas_rect(),
                    &transform,
                    Default::default(),
                );
                if let Some((action, chrome)) = deferred {
                    app.apply_fs_secondary_input(ctx, action, chrome);
                }
            });
        }
        assert!(recognized);
        assert!(app.local_adjust_mask_lasso_points.is_empty());
        assert_eq!(
            app.local_adjust_mask_tool,
            crate::app::LocalAdjustMaskTool::Brush
        );
        assert_ne!(app.local_adjust_page_layers[&0], before_layers);
        assert_eq!(app.meta_undo.undo_len(), before_history + 1);
        let local_adjust_core::LocalMask::RasterVector(mask) =
            &app.local_adjust_page_layers[&0][0].mask
        else {
            panic!("raster vector mask");
        };
        assert!(
            mask.alpha.iter().any(|alpha| *alpha > 0.0),
            "filled polygon survived the subsequent tool switch"
        );
        assert_eq!(
            mask.shapes.len(),
            1,
            "existing editable ellipse is retained"
        );
    }
}

fn source_pixels(app: &App) -> Arc<egui::ColorImage> {
    let Some(FsCacheEntry::Static { pixels, .. }) = app.fs_cache.get(&0) else {
        panic!("static source");
    };
    pixels.clone()
}

#[cfg(windows)]
#[test]
fn assigned_c2b_detached_editor_only_changes_the_foreground_mask_and_history() {
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, Screen::Image, KeyAction::EraseUndo);
    let main = app.edit_request_owner_context();
    let main_before = (
        app.fullscreen_idx,
        app.page_path_key(0),
        source_pixels(&app),
    );
    let child_path = app.tmp.path().join("detached-editor.png");
    image::RgbImage::new(8, 8).save(&child_path).unwrap();
    let target =
        app.build_active_context_for_test(Some(1212), crate::app::DetachedSource::Image, |owner| {
            owner.items = vec![GridItem::Image(child_path)];
            owner.items_generation = owner.items_generation.wrapping_add(1);
            owner.rebuild_page_identities_for_test();
            owner.visible_indices = vec![0];
            owner.fullscreen_idx = Some(0);
            owner.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
            owner.native_video_in_window_active = false;
        });
    app.mount_foreground_context_for_test(target);
    app.with_window_context_for_test(target, |owner| {
        select_screen(owner, Screen::Erase);
        owner.erase_shapes.clear();
        owner.erase_undo_stack.clear();
        owner.erase_mask = Some(vec![false; 64]);
        owner.push_undo_snapshot();
        owner.erase_mask.as_mut().unwrap()[7] = true;
        install(
            owner,
            Screen::Erase,
            RingActionId::Key(KeyAction::EraseUndo),
        );
        assert!(owner.page_edit_tools_owned_by_projected_context());
        // A service projection of main must not borrow the foreground draft, even with the same index.
        owner.with_window_context_for_test(main, |other| {
            assert!(other.assigned_edit_screen().is_none());
            crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
                let press = other.assigned_press(
                    ctx,
                    Screen::Erase,
                    KeyAction::EraseUndo,
                    None,
                    false,
                    "c2b-owner",
                );
                assert!(matches!(
                    other.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                    AssignedOutcome::Rejected(_)
                ));
            })
            .drop_without_applying_deltas();
        });
        assert!(owner.erase_mask.as_ref().unwrap()[7]);
        pointer_frame_in_viewport(&ctx, owner.fullscreen_viewport_id(), vec![], |ctx| {
            deliver(owner, ctx, Screen::Erase, 1, &[Screen::Erase])
        });
        assert!(!owner.erase_mask.as_ref().unwrap().iter().any(|v| *v));
        assert!(owner.erase_undo_stack.is_empty());
        assert_eq!(owner.erase_redo_stack.len(), 1);
    });
    app.mount_foreground_context_for_test(main);
    select_screen(&mut app, Screen::Image);
    assert_eq!(
        (
            app.fullscreen_idx,
            app.page_path_key(0),
            source_pixels(&app)
        ),
        main_before
    );
}

#[test]
fn assigned_c2b_three_strokes_undo_once_per_mouse_press_without_page_navigation() {
    let _guard = crate::key_input::lock_test_input();
    for entry in 0..=6 {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::Erase, KeyAction::EraseUndo);
        app.erase_undo_stack.clear();
        app.erase_mask = Some(vec![false; 64]);
        app.erase_shapes.clear();
        app.erase_tool = crate::app::EraseTool::Brush;
        app.erase_brush_radius = 0.8;
        app.erase_paint_mode = true;
        let transform = canvas_transform();
        let mut masks = vec![app.erase_mask.clone()];
        for pixel in 0..3 {
            let pos = egui::pos2(455.0 + 100.0 * pixel as f32, 275.0);
            pointer_frame(
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer(egui::PointerButton::Primary, true, pos),
                ],
                |ctx| {
                    app.handle_erase_paint(ctx, &transform, Default::default());
                },
            );
            assert!(app.erase_last_paint_pos.is_some());
            pointer_frame(
                &ctx,
                vec![pointer(egui::PointerButton::Primary, false, pos)],
                |ctx| {
                    app.handle_erase_paint(ctx, &transform, Default::default());
                },
            );
            assert!(app.erase_last_paint_pos.is_none());
            assert_ne!(
                app.erase_mask,
                *masks.last().unwrap(),
                "actual brush press painted a new stroke"
            );
            masks.push(app.erase_mask.clone());
        }
        assert_eq!(app.erase_undo_stack.len(), 3);
        install(
            &mut app,
            Screen::Erase,
            RingActionId::Key(KeyAction::EraseUndo),
        );
        for remaining in (0..3).rev() {
            crate::test_ui::run_1212_pass(
                &ctx,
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
            assert_eq!(app.erase_mask, masks[remaining]);
            assert_eq!(app.erase_undo_stack.len(), remaining);
            assert_eq!(app.fullscreen_idx, Some(0));
        }
    }
}

#[test]
fn assigned_c2b_recognized_gesture_does_not_follow_a_different_editor() {
    let _guard = crate::key_input::lock_test_input();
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
    crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
        app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
    })
    .drop_without_applying_deltas();
    assert_eq!(snapshot(&app), before);
}

fn key_event(repeat: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::F16,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: Default::default(),
    }
}

#[test]
fn assigned_c2b_focused_button_undo_matches_keys_through_browser_and_xbutton() {
    use crate::keyboard_input::{KeyboardOwner, cache_keyboard_owner};
    let _guard = crate::key_input::lock_test_input();
    for screen in [Screen::Erase, Screen::Conceal, Screen::Text] {
        let key = match screen {
            Screen::Erase => KeyAction::EraseUndo,
            Screen::Conceal => KeyAction::ConcealUndo,
            _ => KeyAction::TextUndo,
        };
        let mut expected = None;
        for entry in 0..=6 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, screen, key);
            install(&mut app, screen, RingActionId::Key(key));
            let before = snapshot(&app);
            pointer_frame(&ctx, vec![key_event(false)], |ctx| {
                cache_keyboard_owner(
                    ctx,
                    KeyboardOwner::FocusedUi {
                        viewport: ctx.viewport_id(),
                        widget_id: egui::Id::unique("edit-slider"),
                    },
                );
                deliver(&mut app, ctx, screen, entry, &[screen]);
            });
            let after = snapshot(&app);
            assert_ne!(
                before, after,
                "history must work with focused non-text UI: {screen:?} entry={entry}"
            );
            if entry == 0 {
                expected = Some(after);
            } else {
                assert_eq!(Some(after), expected);
            }
        }
    }
}

#[test]
fn assigned_c2b_none_and_rejected_navigation_keep_physical_key_processing() {
    use crate::keyboard_input::{KeyboardOwner, cache_keyboard_owner};
    let _guard = crate::key_input::lock_test_input();
    for rejected in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::Erase, KeyAction::EraseUndo);
        install(
            &mut app,
            Screen::Erase,
            if rejected {
                RingActionId::Key(KeyAction::EraseToolBrush)
            } else {
                RingActionId::None
            },
        );
        pointer_frame(
            &ctx,
            vec![
                pointer(egui::PointerButton::Extra1, true, egui::pos2(600.0, 300.0)),
                key_event(false),
            ],
            |ctx| {
                if rejected {
                    cache_keyboard_owner(
                        ctx,
                        KeyboardOwner::FocusedUi {
                            viewport: ctx.viewport_id(),
                            widget_id: egui::Id::unique("reject-tool-allow-undo"),
                        },
                    );
                }
                let action = app.handle_fs_key_input_with_operation_and_screens(
                    ctx,
                    0,
                    false,
                    &mut None,
                    &[Screen::Erase],
                );
                assert!(!action.navigation_already_accepted());
            },
        );
        assert!(!app.erase_mask.as_ref().unwrap().iter().any(|value| *value));
        assert!(app.erase_undo_stack.is_empty());
        assert_eq!(app.erase_redo_stack.len(), 1);
    }
}

#[test]
fn assigned_c2b_navigation_returns_location_and_ends_old_frame() {
    let _guard = crate::key_input::lock_test_input();
    for overview in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::Erase, KeyAction::ErasePaintMode);
        let screen = if overview {
            select_screen(&mut app, Screen::Image);
            assert!(app.open_page_overview_for_viewer(&ctx));
            Screen::PageOverview
        } else {
            Screen::Erase
        };
        install(
            &mut app,
            screen,
            if overview {
                RingActionId::ImagePageOverview
            } else {
                RingActionId::GridHistoryBack
            },
        );
        pointer_frame(
            &ctx,
            vec![pointer(
                egui::PointerButton::Extra1,
                true,
                egui::pos2(600.0, 300.0),
            )],
            |ctx| {
                let action = app.handle_fs_key_input_with_operation_and_screens(
                    ctx,
                    0,
                    false,
                    &mut None,
                    &[screen],
                );
                if overview {
                    assert!(app.page_overview.session().is_none());
                    assert!(action.mouse_nav.is_none());
                } else {
                    assert!(matches!(
                        action.mouse_nav,
                        Some(crate::ui_main::AddressBarNav::HistoryBack)
                    ));
                }
                assert!(action.navigation_already_accepted());
            },
        );
    }
}

#[test]
fn assigned_c2b_front_surfaces_reject_background_editor_key() {
    let _guard = crate::key_input::lock_test_input();
    for front in 0..3 {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::Erase, KeyAction::EraseUndo);
        let before = app.erase_mask.clone();
        pointer_frame(&ctx, vec![], |ctx| {
            let press = app.assigned_press(
                ctx,
                Screen::Erase,
                KeyAction::EraseUndo,
                None,
                false,
                "c2b-front",
            );
            match front {
                0 => {
                    assert!(
                        !app.open_page_overview_for_viewer(ctx),
                        "overview entry refuses an active editor"
                    );
                    return;
                }
                1 => egui::Popup::open_id(
                    ctx,
                    egui::Id::unique(FULLSCREEN_STILL_SEEK_STRIP_BUTTON_ID).with("popup"),
                ),
                _ => app.capture_region_selection = Some(CaptureRegionSelection::new(0, false)),
            }
            assert!(matches!(
                app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                AssignedOutcome::Rejected(_)
            ));
        });
        assert_eq!(app.erase_mask, before);
    }
}

#[test]
fn assigned_c2b_closed_editor_origin_never_falls_back_to_erase_common_route() {
    let _guard = crate::key_input::lock_test_input();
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
    select_screen(&mut app, Screen::Image);
    let before = snapshot(&app);
    pointer_frame(&ctx, vec![], |ctx| {
        app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
    });
    assert_eq!(snapshot(&app), before);
}

crate::test_parts::in_parts!(assigned_c2b_brush_preview_repeat_parts => assigned_c2b_brush_in_progress_preview_and_repeat_match_physical_keys [p0 p1 p2 p3 p4 p5 p6 p7]);
fn assigned_c2b_brush_in_progress_preview_and_repeat_match_physical_keys(
    part: usize,
    parts: usize,
) {
    let _guard = crate::key_input::lock_test_input();
    let scenarios = [Screen::Erase, Screen::Conceal]
        .into_iter()
        .flat_map(|screen| {
            [false, true].into_iter().flat_map(move |preview| {
                [false, true]
                    .into_iter()
                    .map(move |repeat| (screen, preview, repeat))
            })
        })
        .collect::<Vec<_>>();
    for (screen, preview, repeat) in crate::test_parts::rows_of(scenarios, part, parts) {
        let key = if screen == Screen::Erase {
            KeyAction::EraseUndo
        } else {
            KeyAction::ConcealUndo
        };
        let mut expected = None;
        for entry in 0..=6 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, screen, key);
            app.erase_tool = crate::app::EraseTool::Brush;
            app.conceal_tool = crate::conceal::ConcealTool::Brush;
            app.erase_shapes.clear();
            app.conceal_shapes.clear();
            app.erase_brush_radius = 0.8;
            app.settings.conceal_brush_radius = 0.8;
            let transform = canvas_transform();
            let start = egui::pos2(600.0, 300.0);
            pointer_frame(
                &ctx,
                vec![
                    egui::Event::PointerMoved(start),
                    pointer(egui::PointerButton::Primary, true, start),
                ],
                |ctx| {
                    if screen == Screen::Erase {
                        app.handle_erase_paint(ctx, &transform, Default::default());
                    } else {
                        app.handle_conceal_paint(ctx, &transform, Default::default());
                    }
                },
            );
            assert!(if screen == Screen::Erase {
                app.erase_last_paint_pos.is_some()
            } else {
                app.conceal_last_paint_pos.is_some()
            });
            if preview {
                crate::key_input::install_synthetic_input_plugin(&ctx);
                crate::key_input::arm_test_synthetic_input(0xC2B, egui::ViewportId::ROOT);
                crate::key_input::enqueue_test_synthetic_command(
                    crate::key_input::SyntheticKeyCommand::down(
                        std::time::Instant::now(),
                        crate::key_input::SyntheticNavigationKey::Tab,
                        Default::default(),
                    ),
                );
                let hold = if screen == Screen::Erase {
                    "ErasePreviewHold"
                } else {
                    "ConcealPreviewHold"
                };
                app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                    "[{}]\n{} = F16\n{} = Tab\n",
                    key.context().ini_name(),
                    key.ini_name(),
                    hold
                ));
                pointer_frame(&ctx, vec![], |ctx| {
                    assert!(
                        ctx.input(|input| input.key_pressed(egui::Key::Tab)
                            && input.key_down(egui::Key::Tab))
                    );
                    app.keyboard_owner_for_pass(ctx);
                    app.prepare_edit_key_pass(ctx);
                    if screen == Screen::Erase {
                        app.handle_erase_paint(ctx, &transform, Default::default());
                    } else {
                        app.handle_conceal_paint(ctx, &transform, Default::default());
                    }
                });
                assert_eq!(
                    if screen == Screen::Erase {
                        app.erase_preview_hold
                    } else {
                        app.conceal_preview_hold
                    },
                    crate::edit_preview::EditPreviewHoldState::BlockedUntilRelease
                );
            }
            install(&mut app, screen, RingActionId::Key(key));
            pointer_frame(&ctx, vec![key_event(repeat)], |ctx| {
                if entry == 0 {
                    deliver(&mut app, ctx, screen, 0, &[screen]);
                } else if entry <= 3 {
                    app.dispatch_mouse_button_with_repeat_and_screens(
                        ctx,
                        [
                            MouseButtonSlot::Back,
                            MouseButtonSlot::Forward,
                            MouseButtonSlot::Middle,
                        ][entry - 1],
                        crate::app::ActionSurface::Viewer,
                        "c2b-drawing-repeat",
                        repeat,
                        &[screen],
                    );
                } else if entry <= 5 {
                    let presses = crate::MouseNavPresses {
                        count: 1,
                        has_non_repeat: !repeat,
                    };
                    app.dispatch_added_screen_mouse_navigation_with_screens(
                        ctx,
                        if entry == 4 {
                            presses
                        } else {
                            Default::default()
                        },
                        if entry == 5 {
                            presses
                        } else {
                            Default::default()
                        },
                        &[screen],
                    );
                } else {
                    deliver(&mut app, ctx, screen, 6, &[screen]);
                }
                if screen == Screen::Erase {
                    app.handle_erase_paint(ctx, &transform, Default::default());
                } else {
                    app.handle_conceal_paint(ctx, &transform, Default::default());
                }
            });
            let observed = (
                snapshot(&app),
                app.erase_undo_stack.len(),
                app.conceal_undo_stack.len(),
                app.erase_preview_hold,
                app.conceal_preview_hold,
            );
            if entry == 0 {
                expected = Some(observed);
            } else {
                assert_eq!(
                    Some(observed),
                    expected,
                    "{screen:?} preview={preview} repeat={repeat} entry={entry}"
                );
            }
            if preview {
                pointer_frame(&ctx, vec![], |ctx| {
                    app.keyboard_owner_for_pass(ctx);
                    app.prepare_edit_key_pass(ctx);
                    if screen == Screen::Erase {
                        app.handle_erase_paint(ctx, &transform, Default::default());
                    } else {
                        app.handle_conceal_paint(ctx, &transform, Default::default());
                    }
                });
                assert_eq!(
                    if screen == Screen::Erase {
                        app.erase_preview_hold
                    } else {
                        app.conceal_preview_hold
                    },
                    crate::edit_preview::EditPreviewHoldState::BlockedUntilRelease
                );
                assert!(!app.erase_preview_active && !app.conceal_preview_active);
                crate::key_input::enqueue_test_synthetic_command(
                    crate::key_input::SyntheticKeyCommand::up(
                        std::time::Instant::now(),
                        crate::key_input::SyntheticNavigationKey::Tab,
                    ),
                );
                pointer_frame(&ctx, vec![], |ctx| {
                    assert!(!ctx.input(|input| input.key_down(egui::Key::Tab)));
                    app.keyboard_owner_for_pass(ctx);
                    app.prepare_edit_key_pass(ctx);
                    if screen == Screen::Erase {
                        app.handle_erase_paint(ctx, &transform, Default::default());
                    } else {
                        app.handle_conceal_paint(ctx, &transform, Default::default());
                    }
                });
                assert_eq!(
                    if screen == Screen::Erase {
                        app.erase_preview_hold
                    } else {
                        app.conceal_preview_hold
                    },
                    crate::edit_preview::EditPreviewHoldState::Released
                );
            }
            pointer_frame(
                &ctx,
                vec![pointer(egui::PointerButton::Primary, false, start)],
                |ctx| {
                    if screen == Screen::Erase {
                        app.handle_erase_paint(ctx, &transform, Default::default());
                    } else {
                        app.handle_conceal_paint(ctx, &transform, Default::default());
                    }
                },
            );
            crate::key_input::clear_test_synthetic_input();
        }
    }
}

#[test]
fn assigned_c2b_crop_and_sns_execute_during_real_handle_drag_match_keys() {
    let _guard = crate::key_input::lock_test_input();
    for screen in [Screen::Crop, Screen::SnsSplit] {
        let key = if screen == Screen::Crop {
            KeyAction::CropExecute
        } else {
            KeyAction::SnsSplitExecute
        };
        let mut expected = None;
        for entry in 0..=6 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, screen, key);
            let transform = canvas_transform();
            let start = if screen == Screen::Crop {
                egui::pos2(380.0, 100.0)
            } else {
                egui::pos2(430.0, 150.0)
            };
            let end = start + egui::vec2(50.0, 50.0);
            for events in [
                vec![
                    egui::Event::PointerMoved(start),
                    pointer(egui::PointerButton::Primary, true, start),
                ],
                vec![egui::Event::PointerMoved(end)],
            ] {
                pointer_frame(&ctx, events, |ctx| {
                    ctx.root_ui(|root| {
                        egui::CentralPanel::default().show(root, |ui| {
                            if screen == Screen::Crop {
                                app.draw_export_crop_overlay(
                                    ui,
                                    &transform,
                                    0,
                                    [8, 8],
                                    true,
                                    Default::default(),
                                );
                            } else {
                                app.draw_sns_split_overlay(
                                    ui,
                                    &transform,
                                    [8, 8],
                                    true,
                                    Default::default(),
                                );
                            }
                        });
                    })
                });
            }
            assert!(
                if screen == Screen::Crop {
                    app.export_crop_drag.is_some()
                } else {
                    app.sns_split_drag.is_some()
                },
                "real handle owned by {screen:?}"
            );
            let crop_draft = app.export_crop_page_settings.get(&0).copied();
            let split_draft = app.sns_split.clone();
            install(&mut app, screen, RingActionId::Key(key));
            pointer_frame(&ctx, vec![key_event(false)], |ctx| {
                deliver(&mut app, ctx, screen, entry, &[screen])
            });
            assert!(
                app.export_dialog.is_some(),
                "execute opened export: {screen:?} entry={entry}"
            );
            assert!(app.export_crop_drag.is_none() && app.sns_split_drag.is_none());
            if screen == Screen::Crop {
                assert_eq!(app.export_crop_page_settings.get(&0).copied(), crop_draft);
                assert!(!app.export_crop_mode);
            } else {
                assert!(
                    app.sns_split.is_none(),
                    "successful export completes SNS mode"
                );
                assert_eq!(
                    app.export_dialog.as_ref().unwrap().sns_split_frames,
                    split_draft.unwrap().frames()
                );
                assert_eq!(
                    app.export_dialog.as_ref().unwrap().sns_split_source_size,
                    Some([8, 8])
                );
            }
            let observed = (
                app.export_crop_page_settings.get(&0).copied(),
                app.sns_split.clone(),
                app.meta_undo.undo_len(),
                app.export_crop_mode,
            );
            if entry == 0 {
                expected = Some(observed);
            } else {
                assert_eq!(Some(observed), expected);
            }
        }
    }
}

#[test]
fn assigned_c2b_sns_rotation_refusal_matches_keys_without_export() {
    let _guard = crate::key_input::lock_test_input();
    for entry in 0..=6 {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::SnsSplit, KeyAction::SnsSplitExecute);
        app.fs_free_rotation = 0.25;
        install(
            &mut app,
            Screen::SnsSplit,
            RingActionId::Key(KeyAction::SnsSplitExecute),
        );
        let crop_before = app.export_crop_page_settings.clone();
        pointer_frame(&ctx, vec![key_event(false)], |ctx| {
            deliver(&mut app, ctx, Screen::SnsSplit, entry, &[Screen::SnsSplit])
        });
        assert!(app.sns_split.is_none());
        assert!(app.export_dialog.is_none());
        assert_eq!(app.export_crop_page_settings, crop_before);
    }
}

#[cfg(windows)]
#[test]
fn assigned_c2b_detached_close_result_rejoins_existing_close_dispatch() {
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, Screen::Image, KeyAction::EraseUndo);
    let close_path = app.tmp.path().join("close-only.png");
    image::RgbImage::new(8, 8).save(&close_path).unwrap();
    let target =
        app.build_active_context_for_test(Some(1213), crate::app::DetachedSource::Image, |owner| {
            owner.items = vec![GridItem::Image(close_path)];
            owner.items_generation = owner.items_generation.wrapping_add(1);
            owner.rebuild_page_identities_for_test();
            owner.visible_indices = vec![0];
            owner.fullscreen_idx = Some(0);
            owner.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
            owner.native_video_in_window_active = false;
        });
    let mut closes = crate::app::ViewerCloseResults::default();
    app.mount_foreground_context_for_test(target);
    app.with_window_context_for_test(target, |owner| {
        select_screen(owner, Screen::Text); // no uncommitted text editor dialog
        install(owner, Screen::Text, RingActionId::CloseFullscreen);
        let viewport = owner.fullscreen_viewport_id();
        let mut input = egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(canvas_rect()),
            events: vec![pointer(
                egui::PointerButton::Extra1,
                true,
                egui::pos2(600.0, 300.0),
            )],
            ..Default::default()
        };
        input.viewports.insert(
            viewport,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                focused: Some(true),
                ..Default::default()
            },
        );
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
            let result = owner.handle_fs_key_input_with_operation_and_screens(
                ctx,
                0,
                false,
                &mut None,
                &[Screen::Text],
            );
            assert!(result.navigation_already_accepted());
            assert!(result.detached_close_owner.is_some());
            assert_eq!(result.page_transition, FsKeyPageTransition::Closed);
            assert!(owner.fullscreen_idx.is_none());
            closes.detached.extend(result.detached_close_owner);
        })
        .drop_without_applying_deltas();
    });
    assert_eq!(closes.detached.len(), 1);
    app.apply_detached_close_batch(&ctx, &closes.detached, "c2b-close-test");
}

#[test]
fn assigned_c2b_executed_undo_and_independent_physical_key_both_run() {
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, Screen::Erase, KeyAction::EraseUndo);
    app.erase_mask = Some(vec![false; 64]);
    app.erase_shapes.clear();
    app.erase_undo_stack.clear();
    for pixel in 0..3 {
        app.push_undo_snapshot();
        app.erase_mask.as_mut().unwrap()[pixel] = true;
    }
    install(
        &mut app,
        Screen::Erase,
        RingActionId::Key(KeyAction::EraseUndo),
    );
    pointer_frame(
        &ctx,
        vec![
            pointer(egui::PointerButton::Extra1, true, egui::pos2(600.0, 300.0)),
            key_event(false),
        ],
        |ctx| {
            let action = app.handle_fs_key_input_with_operation_and_screens(
                ctx,
                0,
                false,
                &mut None,
                &[Screen::Erase],
            );
            assert!(!action.navigation_already_accepted());
        },
    );
    assert_eq!(
        app.erase_mask
            .as_ref()
            .unwrap()
            .iter()
            .filter(|value| **value)
            .count(),
        1
    );
    assert_eq!(app.erase_undo_stack.len(), 1);
    assert_eq!(app.erase_redo_stack.len(), 2);
}

#[test]
fn assigned_c2b_text_finish_respects_open_editor_dialog_then_commits_once() {
    let _guard = crate::key_input::lock_test_input();
    for dialog in [false, true] {
        let mut expected = None;
        for entry in 0..=6 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, Screen::Text, KeyAction::TextConfirm);
            app.text_font_dialog = dialog;
            let documents = app.comic_docs.clone();
            install(
                &mut app,
                Screen::Text,
                RingActionId::Key(KeyAction::TextConfirm),
            );
            pointer_frame(&ctx, vec![key_event(false)], |ctx| {
                deliver(&mut app, ctx, Screen::Text, entry, &[Screen::Text])
            });
            assert_eq!(app.text_mode, dialog);
            assert_eq!(app.text_font_dialog, dialog);
            assert_eq!(app.comic_docs, documents);
            let observed = (
                app.text_mode,
                app.comic_undo_stack.len(),
                app.comic_redo_stack.len(),
                app.fullscreen_idx,
            );
            if entry == 0 {
                expected = Some(observed);
            } else {
                assert_eq!(Some(observed), expected);
            }
        }
    }
}

#[test]
fn assigned_c2b_after_canvas_home_end_end_the_old_page() {
    let _guard = crate::key_input::lock_test_input();
    for (action, destination) in [(RingActionId::ImageHome, 0), (RingActionId::ImageEnd, 2)] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, Screen::LocalAdjust, KeyAction::LaShowMask);
        app.settings.page_turn_animation_enabled = false;
        let pixels = source_pixels(&app);
        for idx in 1..3 {
            let path = app.tmp.path().join(format!("page-{idx}.png"));
            image::RgbImage::new(8, 8).save(&path).unwrap();
            app.items.push(GridItem::Image(path));
            app.fs_cache.insert(
                idx,
                FsCacheEntry::Static {
                    pdf_metadata: None,
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    tex: ctx.load_texture(
                        format!("page-{idx}"),
                        pixels.clone(),
                        Default::default(),
                    ),
                    pixels: pixels.clone(),
                    source_dims: Some([8, 8]),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
        }
        app.visible_indices = vec![0, 1, 2];
        app.image_metas = vec![Some((8, 8)); 3];
        app.details_order = app.visible_indices.clone();
        app.items_generation = app.items_generation.wrapping_add(1);
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 3];
        app.rebuild_page_identities_for_test();
        app.fullscreen_idx = Some(1);
        install(&mut app, Screen::LocalAdjust, action);
        pointer_frame(&ctx, vec![], |ctx| {
            let command = app.right_drag_mouse_gesture_command_with_screens(
                RightDragContext::EditMode,
                &[MouseGestureDirection::Up],
                &[Screen::LocalAdjust],
            );
            let result = app.apply_fs_secondary_after_canvas(
                ctx,
                FsSecondaryAction::Recognized {
                    context: RightDragContext::EditMode,
                    pos: egui::pos2(600., 300.),
                    egui_click: false,
                    recognition: crate::ring_shortcut::RightDragRecognition::command(command),
                },
                Default::default(),
            );
            assert!(matches!(result, FsSecondaryInputOutcome::ViewerReplaced));
            assert_eq!(app.fullscreen_idx, Some(destination));
        });
    }
}

crate::test_parts::in_parts!(assigned_edit_rejecting_legacy_parts => assigned_edit_rejecting_legacy_bodies_are_not_offered_or_dispatched [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
fn assigned_edit_rejecting_legacy_bodies_are_not_offered_or_dispatched(part: usize, parts: usize) {
    let _guard = crate::key_input::lock_test_input();
    let mut actions: Vec<_> = RingActionId::available_for_context(
        crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
    )
    .into_iter()
    .filter(|action| {
        action.script_slot_key_action().is_some()
            || matches!(
                action,
                RingActionId::ImagePageOverview
                    | RingActionId::ImageSlideshow
                    | RingActionId::ImageZoomMode
                    | RingActionId::CopyEditedImage
                    | RingActionId::QuitApplication
                    | RingActionId::ImageFitModeCycle
            )
    })
    .collect();
    actions.push(RingActionId::CloseMainWindow);
    assert_eq!(actions.len(), 27);
    let cases = Screen::all()
        .filter(|s| s.is_edit())
        .flat_map(|screen| {
            actions
                .iter()
                .flat_map(move |action| [1, 2, 3, 6].map(|entry| (screen, action, entry)))
        })
        .collect::<Vec<_>>();
    for (screen, action, entry) in crate::test_parts::rows_of(cases, part, parts) {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, screen, KeyAction::HelpShowContextShortcuts);
        install(&mut app, screen, action.clone());
        let input = if entry == 6 {
            AssignmentInput::Gesture
        } else {
            AssignmentInput::MouseButton
        };
        assert!(
            assigned_route(action, screen, input, &[screen])
                .selectable
                .is_err(),
            "{action:?} {screen:?}"
        );
        let before = snapshot(&app);
        crate::test_ui::run_1212_pass(&ctx, egui::RawInput::default(), |ctx| {
            deliver(&mut app, ctx, screen, entry, &[screen]);
        })
        .drop_without_applying_deltas();
        assert_eq!(
            snapshot(&app),
            before,
            "{action:?} {screen:?} entry={entry}"
        );
        assert!(!app.slideshow_playing);
        assert!(!app.fs_zoom_active);
    }
}
