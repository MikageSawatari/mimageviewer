const FAVORITE_PICKER_HELP: &str = "左右:タブ切替  上下:選択  A/Enter:移動  B/Start/Esc:閉じる";

#[cfg(all(test, windows))]
mod d3_tests;
#[cfg(all(test, windows))]
mod favorite_picker_owner_tests;
mod physical;

#[cfg(test)]
mod standard_sort_entry_tests {
    use super::*;

    #[test]
    fn folder_standard_sort_1206_gamepad_sort_entry_retains_color_after_scan_adoption() {
        crate::app::folder_manual_filter_tests::assert_standard_sort_entry_retains_color(|app| {
            app.apply_grid_picker_sort_choice(FolderSortChoice::Standard(
                crate::settings::SortOrder::FileNameDesc,
            ));
        });
    }
}

#[cfg(all(test, windows))]
mod page_edit_920_tests {
    use super::*;

    fn linked_editing_app() -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().to_owned();
        app.items = vec![
            GridItem::Image(root.join("old.png")),
            GridItem::Image(root.join("new.png")),
        ];
        app.visible_indices = vec![0, 1];
        app.details_order = vec![0, 1];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = super::super::ViewerPresentation::DetachedWindow;
        app.detached_viewer_independent_active = false;
        app.main_hwnd = Some(1);
        app.settings.gamepad_enabled = true;
        app.conceal_mode = true;
        app
    }

    fn poll(app: &mut App, ctx: &egui::Context) -> GamepadDispatchOutcome {
        let mut outcome = None;
        ctx.run_pass(Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            outcome = Some(app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true));
        })
        .drop_without_applying_deltas();
        outcome.unwrap()
    }

    #[test]
    fn page_edit_920_gamepad_rejected_holds_never_fire_after_editing_ends() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        for button in [
            PadButton::South,
            PadButton::West,
            PadButton::North,
            PadButton::DPadRight,
        ] {
            let mut app = linked_editing_app();
            let ctx = egui::Context::default();
            assert!(!app.gamepad_targets_viewer());
            app.gamepad.push_for_test(PadEvent::ButtonPressed(button));
            let rejected = poll(&mut app, &ctx);
            assert!(!rejected.dispatch_allowed, "{button:?}");
            assert_eq!(app.selected, Some(0));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.feedback_toasts_for_test.len(), 1);
            poll(&mut app, &ctx);
            assert_eq!(
                app.feedback_toasts_for_test.len(),
                1,
                "a held poll is not a new refusal"
            );
            app.conceal_mode = false;
            assert!(!app.gamepad.state.due_button_repeat(
                button,
                Instant::now() + Duration::from_secs(2),
                BUTTON_REPEAT_INTERVAL
            ));
            poll(&mut app, &ctx);
            app.gamepad.push_for_test(PadEvent::ButtonReleased(button));
            poll(&mut app, &ctx);
            assert_eq!(app.selected, Some(0));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(app.ring_picker.is_none());
            assert!(!app.settings.folder_tree_pane_visible);
            app.gamepad
                .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
            poll(&mut app, &ctx);
            assert_eq!(
                app.selected,
                Some(1),
                "fresh input works after neutral/release: {button:?}"
            );
        }
    }

    #[test]
    fn page_edit_920_gamepad_blocked_trigger_waits_for_neutral_and_grid_ring_has_no_exception() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let mut app = linked_editing_app();
        let ctx = egui::Context::default();
        app.last_cell_h = 100.;
        app.gamepad
            .push_for_test(PadEvent::AxisChanged(PadAxis::RightTrigger, 0.9));
        assert!(!poll(&mut app, &ctx).dispatch_allowed);
        let offset = app.grid_scroll.offset();
        app.conceal_mode = false;
        poll(&mut app, &ctx);
        assert_eq!(app.grid_scroll.offset(), offset);
        assert!(app.gamepad.state.directional_neutral_required());
        app.gamepad
            .push_for_test(PadEvent::AxisChanged(PadAxis::RightTrigger, 0.));
        poll(&mut app, &ctx);
        assert!(!app.gamepad.state.directional_neutral_required());
        app.conceal_mode = true;
        for action in [
            RingActionId::OpenPreferences,
            RingActionId::OpenBook1,
            RingActionId::ScriptSlot1,
        ] {
            assert!(
                app.apply_ring_action(&ctx, RingShortcutContext::Grid, action, "page-edit-920")
                    .navigation
                    .is_none()
            );
        }
        assert!(!app.show_preferences);
        assert!(app.saved_group_open_request_id_for_test().is_none());
        assert_eq!(app.fullscreen_idx, Some(0));
    }
}

#[cfg(test)]
mod positionless_release_tests {
    use super::*;

    fn pointer_frame(ctx: &egui::Context, events: Vec<egui::Event>, f: impl FnMut()) {
        let mut f = f;
        ctx.run_pass(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |_| f(),
        )
        .drop_without_applying_deltas();
    }

    fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn realmachine55_positionless_release_never_finishes_middle_short_click() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let pos = egui::pos2(40.0, 50.0);
        let middle = egui::PointerButton::Middle;
        pointer_frame(&ctx, vec![button(pos, middle, true)], || {
            assert!(!app.update_mouse_middle_short_click(
                &ctx,
                true,
                super::super::ActionSurface::MainWindow
            ));
        });
        pointer_frame(
            &ctx,
            vec![egui::Event::PointerButtonReleased {
                button: middle,
                modifiers: egui::Modifiers::NONE,
            }],
            || {
                assert!(!app.update_mouse_middle_short_click(
                    &ctx,
                    true,
                    super::super::ActionSurface::MainWindow
                ));
                assert!(app.mouse_middle_click_start.is_none());
            },
        );
        pointer_frame(&ctx, vec![button(pos, middle, true)], || {
            assert!(!app.update_mouse_middle_short_click(
                &ctx,
                true,
                super::super::ActionSurface::MainWindow
            ));
        });
        pointer_frame(&ctx, vec![button(pos, middle, false)], || {
            assert!(app.update_mouse_middle_short_click(
                &ctx,
                true,
                super::super::ActionSurface::MainWindow
            ));
        });
    }

    #[test]
    fn middle_short_click_same_pass_keeps_legacy_admission_without_exclusion() {
        for allow_start in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let pos = egui::pos2(40., 50.);
            pointer_frame(
                &ctx,
                vec![
                    button(pos, egui::PointerButton::Middle, true),
                    button(pos, egui::PointerButton::Middle, false),
                ],
                || {
                    assert_eq!(
                        app.update_mouse_middle_short_click(
                            &ctx,
                            allow_start,
                            super::super::ActionSurface::MainWindow,
                        ),
                        allow_start
                    );
                    assert!(app.mouse_middle_click_start.is_none());
                },
            );
        }
    }

    #[test]
    fn depth_middle_short_click_mixed_same_pass_filters_each_pressed_position() {
        let excluded = egui::Rect::from_min_max(egui::pos2(20., 20.), egui::pos2(80., 80.));
        let panel = egui::pos2(40., 50.);
        let canvas = egui::pos2(240., 50.);
        for first_on_panel in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let first = if first_on_panel { panel } else { canvas };
            let second = if first_on_panel { canvas } else { panel };
            pointer_frame(
                &ctx,
                vec![
                    button(first, egui::PointerButton::Middle, true),
                    button(first, egui::PointerButton::Middle, false),
                    button(second, egui::PointerButton::Middle, true),
                ],
                || {
                    assert_eq!(
                        app.update_mouse_middle_short_click_with_release(
                            &ctx,
                            true,
                            super::super::ActionSurface::Viewer,
                            true,
                            Some(excluded),
                        ),
                        !first_on_panel
                    );
                    assert_eq!(
                        app.mouse_middle_click_start
                            .as_ref()
                            .map(|click| click.start),
                        first_on_panel.then_some(second)
                    );
                },
            );
            pointer_frame(
                &ctx,
                vec![button(second, egui::PointerButton::Middle, false)],
                || {
                    assert_eq!(
                        app.update_mouse_middle_short_click_with_release(
                            &ctx,
                            true,
                            super::super::ActionSurface::Viewer,
                            true,
                            Some(excluded),
                        ),
                        first_on_panel
                    );
                    assert!(app.mouse_middle_click_start.is_none());
                },
            );
        }
    }

    #[test]
    fn realmachine55_positionless_release_preserves_fresh_middle_down_same_frame() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let first = egui::pos2(40.0, 50.0);
        let next = egui::pos2(240.0, 50.0);
        let middle = egui::PointerButton::Middle;
        pointer_frame(&ctx, vec![button(first, middle, true)], || {
            assert!(!app.update_mouse_middle_short_click(
                &ctx,
                true,
                super::super::ActionSurface::MainWindow
            ));
        });
        pointer_frame(
            &ctx,
            vec![
                egui::Event::PointerButtonReleased {
                    button: middle,
                    modifiers: egui::Modifiers::NONE,
                },
                button(next, middle, true),
            ],
            || {
                assert!(!app.update_mouse_middle_short_click(
                    &ctx,
                    true,
                    super::super::ActionSurface::MainWindow
                ));
                assert_eq!(
                    app.mouse_middle_click_start
                        .as_ref()
                        .map(|state| state.start),
                    Some(next)
                );
            },
        );
        pointer_frame(&ctx, vec![button(next, middle, false)], || {
            assert!(app.update_mouse_middle_short_click(
                &ctx,
                true,
                super::super::ActionSurface::MainWindow
            ));
        });
    }

    #[test]
    fn realmachine55_positionless_release_cancels_right_flick_and_gesture_without_short_tap() {
        for gesture in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let pos = egui::pos2(40.0, 50.0);
            let secondary = egui::PointerButton::Secondary;
            let owner = RightDragOwner::Root;
            pointer_frame(&ctx, vec![button(pos, secondary, true)], || {});
            if gesture {
                app.mouse_gesture = Some(MouseGestureState::new(
                    owner,
                    RightDragContext::Grid,
                    Instant::now(),
                    pos,
                ));
            } else {
                app.mouse_ring_flick = Some(MouseFlickState::new(
                    owner,
                    RingShortcutContext::Grid,
                    Instant::now(),
                    pos,
                ));
            }
            pointer_frame(
                &ctx,
                vec![egui::Event::PointerButtonReleased {
                    button: secondary,
                    modifiers: egui::Modifiers::NONE,
                }],
                || {
                    let outcome = if gesture {
                        app.update_mouse_gesture(&ctx, owner, RightDragContext::Grid)
                    } else {
                        app.update_mouse_ring_flick(&ctx, owner, RingShortcutContext::Grid)
                    };
                    assert!(!matches!(
                        outcome,
                        MouseFlickOutcome::ShortTap | MouseFlickOutcome::Fired
                    ));
                    assert!(app.mouse_gesture.is_none());
                    assert!(app.mouse_ring_flick.is_none());
                },
            );
        }
    }
}

pub(crate) use physical::GamepadPhysicalInput;
use physical::{PadPhysicalEvent, PadPhysicalHandoff};

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;

#[cfg(windows)]
use super::ViewerPresentation;
use super::{
    App, ContainerRatingTarget, CurrentViewOrderRefreshColorPolicy, FolderNavMode,
    FolderSortChoice, GridContainerOpenMode, GridCursorDirection, GridCursorMove, GridScrollIntent,
    grid_cursor_nav_target_pos,
};
use crate::adjustment::{POST_FILTER_GROUPS, PostFilter};
use crate::folder_pane::{FolderPaneCommand, FolderPaneTreeKey};
#[cfg(test)]
use crate::gamepad::PadEvent;
use crate::gamepad::{
    GamepadInputState, PadAxis, PadButton, WestReleaseOutcome, foreground_app_hwnd,
};
use crate::grid_item::GridItem;
use crate::keymap::KeyAction;
use crate::ring_shortcut::{
    FavoritePickerOwner, GamepadFavoritePickerState, GamepadFavoritePickerTab, GamepadListCursor,
    GamepadLocationEntry, GamepadLocationNav, GamepadLocationPickerState,
    GamepadVideoMarkerPickerState, MOUSE_FLICK_MOVE_THRESHOLD_PX, MOUSE_FLICK_NEUTRAL_RADIUS_PX,
    MOUSE_GESTURE_STEP_THRESHOLD_PX, MouseButtonSlot, MouseFlickOutcome, MouseFlickState,
    MouseGestureDirection, MouseGestureState, PickerListMode, PickerListState, RightDragCommand,
    RightDragContext, RightDragMode, RightDragOwner, RightDragRecognition, RingActionId,
    RingDirection, RingPickerAnchor, RingPickerGridSortTarget, RingPickerOriginalState,
    RingPickerRatingTarget, RingPickerRowId, RingPickerState, RingShortcutContext,
    format_mouse_gesture_pattern, mouse_flick_guide_delay, mouse_flick_menu_delay,
    mouse_gesture_direction_from_delta,
};
use crate::ui_main::LocationJumpTarget;

#[cfg(test)]
mod overview_guide_snapshots;

#[cfg(all(test, windows))]
mod overview_viewer_chrome_tests {
    mod assigned_c1;
    use super::*;
    use std::sync::Arc;

    #[derive(Clone, Copy, Debug)]
    enum Mode {
        Fullscreen,
        MainWindow,
        Detached,
    }

    fn configure(app: &mut App, ctx: &egui::Context, root: &std::path::Path, mode: Mode) {
        configure_page_count(app, ctx, root, mode, 4);
    }

    fn configure_page_count(
        app: &mut App,
        ctx: &egui::Context,
        root: &std::path::Path,
        mode: Mode,
        page_count: usize,
    ) {
        use crate::fs_animation::{FsCacheEntry, StaticAnimationState};
        app.items = (0..page_count)
            .map(|idx| GridItem::Image(root.join(format!("page-{idx}.png"))))
            .collect();
        app.image_metas = vec![Some((1, 1)); page_count];
        app.visible_indices = (0..page_count).collect();
        app.current_folder = Some(root.to_path_buf());
        app.fullscreen_idx = Some(0);
        app.selected = Some(0);
        app.viewer_presentation = match mode {
            Mode::Fullscreen => ViewerPresentation::Fullscreen,
            Mode::MainWindow => ViewerPresentation::MainWindow,
            Mode::Detached => ViewerPresentation::DetachedWindow,
        };
        app.native_video_in_window_active = matches!(mode, Mode::MainWindow);
        let pixels = Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
        let tex = ctx.load_texture(
            "overview-real-viewer",
            (*pixels).clone(),
            egui::TextureOptions::LINEAR,
        );
        app.thumbnails = (0..page_count)
            .map(|idx| {
                crate::grid_item::ThumbnailState::loaded_raster(
                    if idx == 0 {
                        tex.clone()
                    } else {
                        ctx.load_texture(
                            format!("overview-real-page-{idx}"),
                            (*pixels).clone(),
                            egui::TextureOptions::LINEAR,
                        )
                    },
                    crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                        evaluated_display_px: 2,
                    },
                    false,
                    2,
                    crate::source_coverage::SourceCoverage::FullSource,
                    Some((2, 2)),
                    None,
                )
            })
            .collect();
        app.fs_cache.insert(
            0,
            FsCacheEntry::Static {
                pdf_metadata: None,
                pdf_rerender_failures: Vec::new(),
                tex,
                pixels,
                source_dims: Some([2, 2]),
                load_seq: app.input_seq,
                animation: StaticAnimationState::Still,
            },
        );
        for idx in 0..page_count {
            app.rotation_cache
                .insert(idx, crate::rotation_db::Rotation::None);
        }
        app.page_identity_index = Arc::new(
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                &app.items,
                None,
                app.settings.file_type_visibility.clone(),
            ),
        );
    }

    fn fixture(mode: Mode, test: impl FnOnce(&mut App, &egui::Context)) {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
        // Headless child viewports are embedded egui Windows. Their Area fade-in
        // multiplies every paint alpha; this fixture checks the viewer's actual
        // canvas and input transitions, independently of that backend animation.
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut env = crate::app::setup_app_for_test();
        let root = env.tmp.path().to_path_buf();
        if matches!(mode, Mode::Detached) {
            let id = env.build_active_context_for_test(
                Some(134011),
                crate::app::DetachedSource::Image,
                |app| configure(app, &ctx, &root, mode),
            );
            env.with_window_context_for_test(id, |app| {
                assert!(app.open_page_overview(surface(), Default::default()));
                test(app, &ctx);
            });
        } else {
            configure(&mut env, &ctx, &root, mode);
            assert!(env.open_page_overview(surface(), Default::default()));
            test(&mut env, &ctx);
        }
    }

    fn surface() -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960., 720.))
    }

    fn viewer_input(app: &App, events: Vec<egui::Event>) -> egui::RawInput {
        let id = if matches!(app.viewer_presentation, ViewerPresentation::MainWindow) {
            egui::ViewportId::ROOT
        } else {
            app.fullscreen_viewport_id()
        };
        let mut input = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(surface()),
            events,
            ..Default::default()
        };
        input.viewports.insert(
            id,
            egui::ViewportInfo {
                parent: (id != egui::ViewportId::ROOT).then_some(egui::ViewportId::ROOT),
                focused: Some(true),
                ..Default::default()
            },
        );
        input
    }

    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
        frame_with_viewer_area(app, ctx, events).0
    }

    fn frame_with_viewer_area(
        app: &mut App,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<egui::Rect>) {
        let viewer_id = app.fullscreen_viewport_id();
        let mut area = None;
        // egui's embedded headless callback still runs the production fullscreen renderer.
        let output = crate::test_ui::headless_paint_output(crate::test_ui::run_1212_ui(
            &ctx,
            viewer_input(app, events),
            |root_ui| {
                app.render_fullscreen_viewport(root_ui);
                // Area memory is viewport-scoped. Read before end_pass restores ROOT,
                // using the actual child Window id rather than the ambient viewport id.
                area = root_ui.memory(|memory| memory.area_rect(egui::Id::unique(viewer_id)));
            },
        ));
        (output, area)
    }

    #[test]
    fn saved_group_ring_actions_do_not_execute_in_page_overview() {
        fixture(Mode::Fullscreen, |app, ctx| {
            let original_idx = app.fullscreen_idx;
            assert!(app.page_overview.session().is_some());
            let actions: Vec<_> =
                RingActionId::available_for_context(RingShortcutContext::ImageFullscreen)
                    .into_iter()
                    .filter(|action| action.saved_group_key_action().is_some())
                    .collect();
            assert_eq!(actions.len(), 44);
            for action in actions {
                assert!(
                    app.apply_ring_action(
                        ctx,
                        RingShortcutContext::ImageFullscreen,
                        action.clone(),
                        "saved-group-overview-test"
                    )
                    .navigation
                    .is_none(),
                    "{action:?}"
                );
                assert_eq!(app.fullscreen_idx, original_idx, "{action:?}");
                assert!(app.page_overview.session().is_some(), "{action:?}");
                assert!(
                    app.saved_group_open_request_id_for_test().is_none(),
                    "{action:?}"
                );
            }
        });
    }

    fn gamepad_frame(app: &mut App, ctx: &egui::Context, events: &[PadEvent]) -> egui::FullOutput {
        for event in events {
            app.gamepad.push_for_test(*event);
        }
        crate::test_ui::headless_paint_output(crate::test_ui::run_1212_ui(
            &ctx,
            viewer_input(app, vec![]),
            |root_ui| {
                let ctx = root_ui.ctx();
                let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
                let outcome = app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true);
                assert!(outcome.dispatch_allowed);
                app.render_fullscreen_viewport(root_ui);
            },
        ))
    }

    fn pointer(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn key_press(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn white_canvas_rect(output: &egui::FullOutput) -> egui::Rect {
        fn collect(shape: &egui::epaint::Shape, rects: &mut Vec<egui::Rect>) {
            match shape {
                egui::epaint::Shape::Rect(rect) if rect.fill == egui::Color32::WHITE => {
                    rects.push(rect.rect);
                }
                egui::epaint::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, rects);
                    }
                }
                _ => {}
            }
        }
        let mut rects = Vec::new();
        for shape in &output.shapes {
            collect(&shape.shape, &mut rects);
        }
        rects
            .into_iter()
            .max_by(|left, right| left.area().total_cmp(&right.area()))
            .expect("the configured WHITE CentralPanel must identify the actual viewer canvas")
    }

    fn has_text(output: &egui::FullOutput, expected: &str) -> bool {
        fn contains(shape: &egui::epaint::Shape, expected: &str) -> bool {
            match shape {
                egui::epaint::Shape::Text(text) => text.galley.job.text.contains(expected),
                egui::epaint::Shape::Vec(shapes) => {
                    shapes.iter().any(|shape| contains(shape, expected))
                }
                _ => false,
            }
        }
        output
            .shapes
            .iter()
            .any(|shape| contains(&shape.shape, expected))
    }

    fn assert_black_canvas(output: &egui::FullOutput, viewer_area: Option<egui::Rect>) {
        fn collect_rects(
            shape: &egui::Shape,
            clip: egui::Rect,
            rects: &mut Vec<(egui::Rect, egui::Rect, egui::Color32)>,
        ) {
            match shape {
                egui::Shape::Rect(rect) => rects.push((rect.rect, clip, rect.fill)),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect_rects(shape, clip, rects);
                    }
                }
                _ => {}
            }
        }
        let viewer_area =
            viewer_area.expect("the fixture must observe its actual embedded viewer Area");
        let mut rects = Vec::new();
        for shape in &output.shapes {
            collect_rects(&shape.shape, shape.clip_rect, &mut rects);
        }
        // The deliberately WHITE CentralPanel independently identifies the real
        // child canvas. Embedded Windows can resize after native placement;
        // an arbitrary small black tile must never satisfy this assertion.
        let (background, &(canvas, _, _)) = rects
            .iter()
            .enumerate()
            .filter(|(_, (rect, clip, fill))| {
                *fill == egui::Color32::WHITE
                    && viewer_area.contains_rect(*rect)
                    && rect.contains(viewer_area.center())
                    && rect.area() > viewer_area.area() * 0.5
                    && clip.contains_rect(*rect)
            })
            .max_by(|(_, (left, _, _)), (_, (right, _, _))| left.area().total_cmp(&right.area()))
            .unwrap_or_else(|| {
                panic!("missing full WHITE canvas in viewer Area {viewer_area:?}: {rects:?}")
            });
        let fills = rects[background + 1..]
            .iter()
            .filter_map(|(rect, clip, fill)| {
                (rect.contains_rect(canvas) && clip.contains_rect(canvas)).then_some(*fill)
            })
            .collect::<Vec<_>>();
        let opaque = fills
            .iter()
            .rposition(|fill| fill.a() == 255)
            .unwrap_or_else(|| {
                panic!("canvas {canvas:?} must have a later opaque fill: {fills:?}")
            });
        assert_eq!(
            fills[opaque],
            egui::Color32::BLACK,
            "overview must cover the whole WHITE canvas {canvas:?} with opaque black"
        );
        assert!(
            fills[opaque + 1..]
                .iter()
                .all(|fill| fill.r() == 0 && fill.g() == 0 && fill.b() == 0),
            "later full-canvas shades must composite to black: canvas={canvas:?} fills={fills:?}"
        );
    }

    #[test]
    fn overview_real_viewer_o_dismisses_overflow_before_tile_input_or_cancel() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for cancel in [false, true] {
                fixture(mode, |app, ctx| {
                    app.close_page_overview_with_ctx(ctx);
                    // Fill the default columns so a real tile reaches the right-side
                    // menu even in the widest fixture. Other tests keep four pages.
                    let root = app.current_folder.clone().unwrap();
                    configure_page_count(app, ctx, &root, mode, 8);
                    app.viewer_navigation_caches.invalidate();
                    app.settings.fullscreen_image_margin_color = [255; 3];
                    frame(app, ctx, vec![]);
                    app.apply_fs_overflow_open_request_for_test();
                    let output = frame(app, ctx, vec![]);
                    let old_menu = app
                        .fullscreen_overflow_panel_rect_for_test(white_canvas_rect(&output))
                        .unwrap();
                    frame(app, ctx, vec![key_press(egui::Key::O)]);
                    assert!(app.page_overview.session().is_some(), "{mode:?}");
                    assert_eq!(
                        app.fs_overflow_panel_state,
                        crate::app::FsOverflowPanelState::Closed,
                        "{mode:?}: O must finish the previous chrome before returning"
                    );
                    // Service the accepted action's existing repaint before measuring
                    // the click target in the displayed overview.
                    frame(app, ctx, vec![]);
                    if cancel {
                        frame(app, ctx, vec![key_press(egui::Key::Escape)]);
                        assert!(app.page_overview.session().is_none());
                        frame(app, ctx, vec![]);
                        assert_eq!(
                            app.fs_overflow_panel_state,
                            crate::app::FsOverflowPanelState::Closed,
                            "{mode:?}: cancelling overview must not resurrect the old menu"
                        );
                        assert_eq!(app.fullscreen_idx, Some(0));
                    } else {
                        let view = app.page_overview_view().unwrap();
                        let layout = App::page_overview_cached_layout(ctx, &view).unwrap();
                        let (ordinal, pos) = (1..view.projection.len())
                            .find_map(|ordinal| {
                                let overlap = layout
                                    .cell_rect(ordinal, view.scroll_anchor)?
                                    .intersect(old_menu)
                                    .shrink(2.0);
                                overlap.is_positive().then_some((ordinal, overlap.center()))
                            })
                            .expect("a non-current tile must overlap the old menu rectangle");
                        assert!(old_menu.contains(pos));
                        assert!(app.fs_prev_focused);
                        // This is an already-focused viewer, not the first click used
                        // to restore focus. Let the existing 300ms guard expire itself.
                        app.fs_focus_regained_at = Some(Instant::now() - Duration::from_secs(1));
                        frame(
                            app,
                            ctx,
                            vec![
                                egui::Event::PointerMoved(pos),
                                pointer(pos, egui::PointerButton::Primary, true),
                            ],
                        );
                        assert!(app.fs_focus_regained_at.is_none());
                        assert!(!app.fs_primary_suppression.is_active());
                        frame(
                            app,
                            ctx,
                            vec![pointer(pos, egui::PointerButton::Primary, false)],
                        );
                        assert!(
                            app.page_overview.session().is_none(),
                            "{mode:?} ordinal={ordinal} pos={pos:?} old_menu={old_menu:?} layout={:?}",
                            layout.viewport()
                        );
                        assert_eq!(app.fullscreen_idx, Some(ordinal), "{mode:?}");
                        assert_eq!(
                            app.fs_overflow_panel_state,
                            crate::app::FsOverflowPanelState::Closed
                        );
                    }
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_o_finishes_nonfocused_top_menu_and_retains_info_lock() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for spread in [false, true] {
                fixture(mode, |app, ctx| {
                    app.close_page_overview_with_ctx(ctx);
                    app.fs_info_panel.locked = true;
                    frame(app, ctx, vec![]);
                    app.spread_popup_open = spread;
                    app.fit_popup_open = !spread;
                    frame(app, ctx, vec![]);
                    frame(app, ctx, vec![key_press(egui::Key::O)]);
                    assert!(
                        app.page_overview.session().is_some(),
                        "{mode:?} spread={spread}"
                    );
                    assert!(!app.spread_popup_open && !app.fit_popup_open);
                    assert!(app.fs_info_panel.locked);
                    frame(app, ctx, vec![key_press(egui::Key::Escape)]);
                    frame(app, ctx, vec![]);
                    assert!(app.page_overview.session().is_none());
                    assert!(!app.spread_popup_open && !app.fit_popup_open);
                    assert!(
                        app.fs_info_panel.locked,
                        "{mode:?}: saved info lock must survive"
                    );
                    assert_eq!(app.fullscreen_idx, Some(0));
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_popup_lifecycle_keeps_seek_keys_then_retires_in_own_pass() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for seek in [false, true] {
                for cancel in [false, true] {
                    fixture(mode, |app, ctx| {
                        app.close_page_overview_with_ctx(ctx);
                        app.settings.fullscreen_top_bar_locked = true;
                        app.settings.fullscreen_seek_bar_locked = true;
                        frame(app, ctx, vec![]);
                        let popup = egui::Id::unique(if seek {
                            "fullscreen_still_seek_strip"
                        } else {
                            "fs_rotation_btn"
                        })
                        .with("popup");
                        let input = viewer_input(app, vec![]);
                        let _ = crate::test_ui::headless_paint_output(crate::test_ui::run_1212_ui(
                            &ctx,
                            input,
                            |ui| {
                                egui::Popup::open_id(ui.ctx(), popup);
                                app.render_fullscreen_viewport(ui);
                            },
                        ));
                        // A second ordinary frame must keep the real popup alive;
                        // merely seeding popup memory is not presentation evidence.
                        let input = viewer_input(app, vec![]);
                        let _ = crate::test_ui::headless_paint_output(crate::test_ui::run_1212_ui(
                            &ctx,
                            input,
                            |ui| {
                                app.render_fullscreen_viewport(ui);
                                assert!(
                                    egui::Popup::is_id_open(ui.ctx(), popup),
                                    "{mode:?} seek={seek}"
                                );
                            },
                        ));
                        let input = viewer_input(app, vec![key_press(egui::Key::O)]);
                        let _ = crate::test_ui::headless_paint_output(crate::test_ui::run_1212_ui(
                            &ctx,
                            input,
                            |ui| {
                                assert!(egui::Popup::is_id_open(ui.ctx(), popup));
                                app.render_fullscreen_viewport(ui);
                            },
                        ));
                        if seek {
                            assert!(app.page_overview.session().is_none(), "seek popup owns O");
                            // Non-key saved commands still use the common accepted
                            // transition; popup retirement belongs to its renderer pass.
                            let input = viewer_input(app, vec![]);
                            let _ = crate::test_ui::headless_paint_output(
                                crate::test_ui::run_1212_ui(&ctx, input, |ui| {
                                    let _ = app
                                        .apply_ring_action(
                                            ui.ctx(),
                                            RingShortcutContext::ImageFullscreen,
                                            RingActionId::ImagePageOverview,
                                            "overview-popup-fixture",
                                        )
                                        .navigation;
                                    app.render_fullscreen_viewport(ui);
                                }),
                            );
                        }
                        assert!(
                            app.page_overview.session().is_some(),
                            "{mode:?} seek={seek}"
                        );
                        let input = viewer_input(app, vec![]);
                        let _ = crate::test_ui::headless_paint_output(crate::test_ui::run_1212_ui(
                            &ctx,
                            input,
                            |ui| {
                                // Service the action's requested repaint while inspecting:
                                // a no-render pass would abandon the embedded viewer Area.
                                app.render_fullscreen_viewport(ui);
                                assert!(
                                    !egui::Popup::is_id_open(ui.ctx(), popup),
                                    "{mode:?} seek={seek}: the abandoned owner popup must retire at end_pass"
                                );
                            },
                        ));
                        if cancel {
                            frame(app, ctx, vec![key_press(egui::Key::Escape)]);
                            frame(app, ctx, vec![]);
                            let input = viewer_input(app, vec![]);
                            let _ = crate::test_ui::headless_paint_output(
                                crate::test_ui::run_1212_ui(&ctx, input, |ui| {
                                    app.render_fullscreen_viewport(ui);
                                    assert!(!egui::Popup::is_id_open(ui.ctx(), popup));
                                }),
                            );
                            assert!(app.page_overview.session().is_none());
                            assert_eq!(app.fullscreen_idx, Some(0));
                        } else {
                            let view = app.page_overview_view().unwrap();
                            let pos = App::page_overview_cached_layout(ctx, &view)
                                .unwrap()
                                .cell_rect(1, view.scroll_anchor)
                                .unwrap()
                                .center();
                            assert!(app.fs_prev_focused);
                            // Age the existing focus-restoration observation rather
                            // than disabling its physical pointer-stream guard.
                            app.fs_focus_regained_at =
                                Some(Instant::now() - Duration::from_secs(1));
                            frame(
                                app,
                                ctx,
                                vec![
                                    egui::Event::PointerMoved(pos),
                                    pointer(pos, egui::PointerButton::Primary, true),
                                ],
                            );
                            assert!(app.fs_focus_regained_at.is_none());
                            assert!(!app.fs_primary_suppression.is_active());
                            frame(
                                app,
                                ctx,
                                vec![pointer(pos, egui::PointerButton::Primary, false)],
                            );
                            assert!(
                                app.page_overview.session().is_none(),
                                "{mode:?} seek={seek} pos={pos:?}"
                            );
                            assert_eq!(app.fullscreen_idx, Some(1));
                        }
                    });
                }
            }
        }
    }

    #[test]
    fn overview_real_viewer_gamepad_ring_entry_finishes_only_accepted_chrome_transition() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for accepted in [false, true] {
                fixture(mode, |app, ctx| {
                    app.close_page_overview_with_ctx(ctx);
                    app.settings.gamepad_enabled = true;
                    app.note_input_surface(crate::app::ActionSurface::Viewer);
                    app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
                        RingActionId::ImagePageOverview;
                    frame(app, ctx, vec![]);
                    app.apply_fs_overflow_open_request_for_test();
                    frame(app, ctx, vec![]);
                    // An actual saved command is refused by the common availability
                    // gate without dismissing the previous menu on that path.
                    app.show_preferences = !accepted;
                    if !accepted {
                        let input = viewer_input(app, vec![]);
                        let _ = crate::test_ui::headless_paint_output(
                            crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
                                assert!(
                                    app.apply_ring_action(
                                        ctx,
                                        RingShortcutContext::ImageFullscreen,
                                        RingActionId::ImagePageOverview,
                                        "overview-overflow-fixture",
                                    )
                                    .navigation
                                    .is_none()
                                );
                            }),
                        );
                        assert!(app.page_overview.session().is_none());
                        assert_eq!(
                            app.fs_overflow_panel_state,
                            crate::app::FsOverflowPanelState::Root
                        );
                    }
                    gamepad_frame(
                        app,
                        ctx,
                        &[
                            PadEvent::ButtonPressed(PadButton::West),
                            PadEvent::ButtonPressed(PadButton::DPadUp),
                        ],
                    );
                    gamepad_frame(app, ctx, &[PadEvent::ButtonReleased(PadButton::West)]);
                    assert_eq!(app.page_overview.session().is_some(), accepted, "{mode:?}");
                    assert_eq!(
                        app.fs_overflow_panel_state,
                        if accepted {
                            crate::app::FsOverflowPanelState::Closed
                        } else {
                            crate::app::FsOverflowPanelState::Root
                        },
                        "{mode:?} accepted={accepted}"
                    );
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_right_ring_and_gesture_release_use_allowed_actions() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for drag in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
                for (action, cancels) in [
                    (RingActionId::ImagePageOverview, true),
                    (RingActionId::ImageSlideshow, false),
                ] {
                    fixture(mode, |app, ctx| {
                        app.settings
                            .ring_shortcuts
                            .set_right_drag_mode(RightDragContext::ImageFullscreen, drag.clone());
                        app.settings.ring_shortcuts.image.slots
                            [RingDirection::Right.slot_index()] = action.clone();
                        app.settings.ring_shortcuts.mouse_gestures_image.bindings =
                            vec![crate::ring_shortcut::MouseGestureBinding::new(
                                vec![MouseGestureDirection::Right],
                                action.clone(),
                            )];
                        frame(app, ctx, vec![]);
                        let start = egui::pos2(300., 250.);
                        let end = start + egui::vec2(100., 0.);
                        frame(
                            app,
                            ctx,
                            vec![
                                egui::Event::PointerMoved(start),
                                pointer(start, egui::PointerButton::Secondary, true),
                            ],
                        );
                        assert!(
                            app.mouse_ring_flick.is_some() || app.mouse_gesture.is_some(),
                            "{mode:?} {drag:?}: recognition must run"
                        );
                        // Advance the existing guide clock without sleeping or modifying production delays.
                        if let Some(flick) = &mut app.mouse_ring_flick {
                            flick.start_time = Instant::now() - Duration::from_secs(1);
                        }
                        if let Some(gesture) = &mut app.mouse_gesture {
                            gesture.start_time = Instant::now() - Duration::from_secs(1);
                        }
                        let output = frame(app, ctx, vec![egui::Event::PointerMoved(end)]);
                        let label = if cancels {
                            "ページ一覧の表示切替"
                        } else {
                            "無効: スライドショー"
                        };
                        assert!(
                            has_text(&output, label),
                            "{mode:?} {drag:?}: guide must paint {label}"
                        );
                        frame(
                            app,
                            ctx,
                            vec![pointer(end, egui::PointerButton::Secondary, false)],
                        );
                        assert_eq!(
                            app.page_overview.session().is_none(),
                            cancels,
                            "{mode:?} {drag:?}: release uses overview gate"
                        );
                        assert!(!app.slideshow_playing);
                        assert_eq!(app.fullscreen_idx, Some(0));
                        assert_eq!(app.selected, Some(0));
                    });
                }
            }
        }
    }

    #[test]
    fn overview_real_viewer_middle_short_click_uses_allowed_actions() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for (action, cancels) in [
                (RingActionId::ImagePageOverview, true),
                (RingActionId::ImageSlideshow, false),
            ] {
                fixture(mode, |app, ctx| {
                    app.settings.ring_shortcuts.mouse_buttons_image.middle = action;
                    frame(app, ctx, vec![]);
                    let pos = egui::pos2(300., 250.);
                    frame(
                        app,
                        ctx,
                        vec![
                            egui::Event::PointerMoved(pos),
                            pointer(pos, egui::PointerButton::Middle, true),
                        ],
                    );
                    frame(
                        app,
                        ctx,
                        vec![pointer(pos, egui::PointerButton::Middle, false)],
                    );
                    assert_eq!(
                        app.page_overview.session().is_none(),
                        cancels,
                        "{mode:?}: middle release uses overview gate"
                    );
                    assert!(!app.slideshow_playing);
                    assert_eq!(app.fullscreen_idx, Some(0));
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_detached_f11_consumes_existing_transition() {
        fixture(Mode::Detached, |app, ctx| {
            use crate::app::DetachedViewerBorderlessTransitionPhase as Phase;
            let window_id = app.active_detached_window_id().unwrap();
            let placement = app.default_detached_viewer_window_placement();
            app.window_visible = true;
            app.set_detached_window_runtime_placement(window_id, placement, "overview-f11-fixture");
            crate::app::detached_placement::with_host_geometry_for_test(
                window_id,
                placement.outer,
                false,
                || {
                    app.settings.fullscreen_image_margin_color = [255; 3];
                    frame(app, ctx, vec![]);
                    app.toggle_detached_viewer_borderless_fullscreen(ctx);
                    assert!(matches!(
                        app.detached_viewer_borderless_transition
                            .as_ref()
                            .unwrap()
                            .phase,
                        Phase::PrimeBlackFrame
                    ));
                    let (output, area) = frame_with_viewer_area(app, ctx, vec![]);
                    assert!(matches!(
                        app.detached_viewer_borderless_transition
                            .as_ref()
                            .unwrap()
                            .phase,
                        Phase::ApplyWindowMode
                    ));
                    assert!(
                        !has_text(&output, "現在"),
                        "prime frame must not paint overview body"
                    );
                    assert_black_canvas(&output, area);
                    let target_outer = app
                        .detached_viewer_borderless_transition
                        .as_ref()
                        .unwrap()
                        .target_outer;
                    // The headless viewport has no native HWND. The full renderer's
                    // real IsWindow check must reject a fake one, so exercise Apply
                    // at the existing native placement observation boundary instead.
                    // Prime and Settle still paint through the complete renderer.
                    let input = viewer_input(app, vec![]);
                    let _ = crate::test_ui::headless_paint_output(crate::test_ui::run_1212_pass(
                        &ctx,
                        input,
                        |ctx| {
                            assert_eq!(app.active_detached_hwnd_window_id(), Some(window_id));
                            app.set_detached_window_host_for_test(window_id, 0x134011);
                            assert!(
                                app.detached_window_manager
                                    .host_claim_alive(window_id)
                                    .is_some()
                            );
                            assert!(app.step_detached_viewer_borderless_transition(ctx));
                        },
                    ));
                    assert_eq!(
                        crate::app::detached_placement::host_geometry_for_test(window_id),
                        Some((target_outer, false))
                    );
                    assert!(app.detached_window_host_is_placed(window_id));
                    assert!(app.detached_viewer_borderless_fullscreen);
                    let transition = app.detached_viewer_borderless_transition.as_mut().unwrap();
                    assert!(
                        matches!(transition.phase, Phase::Settle { .. }),
                        "{:?}",
                        transition.phase
                    );
                    // Keep the genuine Settle phase active independently of CPU
                    // scheduling, then expire its existing deadline below.
                    if let Phase::Settle { until } = &mut transition.phase {
                        *until = Instant::now() + Duration::from_secs(60);
                    }
                    let (output, area) = frame_with_viewer_area(app, ctx, vec![]);
                    assert_black_canvas(&output, area);
                    assert!(!has_text(&output, "現在"));
                    let transition = app.detached_viewer_borderless_transition.as_mut().unwrap();
                    assert!(matches!(transition.phase, Phase::Settle { .. }));
                    if let Phase::Settle { until } = &mut transition.phase {
                        *until = Instant::now() - Duration::from_secs(1);
                    }
                    let output = frame(app, ctx, vec![]);
                    assert!(app.detached_viewer_borderless_transition.is_none());
                    assert!(app.page_overview.session().is_some());
                    assert!(has_text(&output, "現在"));
                },
            );
        });
    }

    #[test]
    fn overview_real_viewer_middle_f11_consumes_prime_before_same_frame_tile_selection() {
        fixture(Mode::Detached, |app, ctx| {
            use crate::app::DetachedViewerBorderlessTransitionPhase as Phase;
            app.settings.fullscreen_image_margin_color = [255; 3];
            app.settings.ring_shortcuts.mouse_buttons_image.middle = RingActionId::ToggleWindowMode;
            frame(app, ctx, vec![]);
            let view = app.page_overview_view().unwrap();
            let pos = App::page_overview_cached_layout(ctx, &view)
                .unwrap()
                .cell_rect(1, view.scroll_anchor)
                .unwrap()
                .center();
            frame(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer(pos, egui::PointerButton::Middle, true),
                    pointer(pos, egui::PointerButton::Primary, true),
                ],
            );
            let (output, area) = frame_with_viewer_area(
                app,
                ctx,
                vec![
                    pointer(pos, egui::PointerButton::Middle, false),
                    pointer(pos, egui::PointerButton::Primary, false),
                ],
            );
            assert!(app.page_overview.session().is_some());
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.selected, Some(0));
            assert!(matches!(
                app.detached_viewer_borderless_transition
                    .as_ref()
                    .unwrap()
                    .phase,
                Phase::ApplyWindowMode
            ));
            assert_black_canvas(&output, area);
            assert!(!has_text(&output, "現在"));
        });
    }

    #[test]
    fn overview_real_viewer_x_guide_and_release_agree_for_allowed_and_disabled_slots() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for (action, label, cancels) in [
                (RingActionId::ImageSlideshow, "無効: スライドショー", false),
                (
                    RingActionId::ImagePageOverview,
                    "ページ一覧の表示切替",
                    true,
                ),
            ] {
                fixture(mode, |app, ctx| {
                    app.settings.gamepad_enabled = true;
                    app.note_input_surface(crate::app::ActionSurface::Viewer);
                    app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
                        action.clone();
                    frame(app, ctx, vec![]).drop_without_applying_deltas();
                    let output = gamepad_frame(
                        app,
                        ctx,
                        &[
                            PadEvent::ButtonPressed(PadButton::West),
                            PadEvent::ButtonPressed(PadButton::DPadUp),
                        ],
                    );
                    assert!(app.gamepad.state.west_ring_active());
                    assert!(app.gamepad.state.button_down(PadButton::West));
                    assert!(app.gamepad.state.delivered_button_down(PadButton::West));
                    assert_eq!(
                        app.dispatched_input_surface(),
                        crate::app::ActionSurface::Viewer
                    );
                    assert_eq!(
                        app.gamepad.state.west_ring_direction(),
                        Some(RingDirection::Up)
                    );
                    assert!(
                        has_text(&output, label),
                        "{mode:?}: X guide must paint {label}"
                    );
                    assert!(app.page_overview.session().is_some());
                    gamepad_frame(app, ctx, &[PadEvent::ButtonReleased(PadButton::West)])
                        .drop_without_applying_deltas();
                    assert_eq!(app.page_overview.session().is_none(), cancels);
                    assert!(!app.slideshow_playing);
                    assert!(!app.gamepad.state.west_ring_active());
                });
            }
        }
    }

    #[test]
    fn overview_gamepad_batch_retains_routing_after_confirm_or_cancel_and_delivers_terminals() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for tracking in [false, true] {
                for confirm in [false, true] {
                    fixture(mode, |app, ctx| {
                        app.settings.page_turn_animation_enabled = tracking;
                        app.note_input_surface(crate::app::ActionSurface::Viewer);
                        frame(app, ctx, vec![]).drop_without_applying_deltas();
                        assert!(app.move_page_overview_cursor(
                            crate::page_overview::PageOverviewCursorMove::Last,
                            surface(),
                            app.page_overview_direction(),
                        ));
                        let expected_idx = if confirm { 3 } else { 0 };
                        let zoom = app.fs_zoom;
                        app.gamepad.state.set_axis(PadAxis::RightY, 0.9);
                        let axes = app.gamepad.state.physical_axes();
                        app.gamepad.state.deliver_axes([0.0; 6]);
                        let mut batch = GamepadFrameBatch::empty_for_test();
                        batch.analog_operation = true;
                        batch.saw_input_event = true;
                        let accept = if confirm {
                            PadButton::South
                        } else {
                            PadButton::East
                        };
                        batch.events = [
                            (accept, PadActionKind::Press),
                            (accept, PadActionKind::Release),
                            (PadButton::DPadLeft, PadActionKind::Press),
                            (PadButton::DPadLeft, PadActionKind::SuppressedRelease),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(ordinal, (button, kind))| {
                            PadBatchEvent::Action(PadAction {
                                operation_id: PadOperationId {
                                    batch: batch.operation_batch,
                                    ordinal: ordinal as u32,
                                },
                                button,
                                kind,
                            })
                        })
                        .collect();
                        batch.events.push(PadBatchEvent::AxesChanged(axes));
                        let mut replay = batch.clone();
                        replay.delivery = PadBatchDelivery::Replay;
                        ctx.begin_pass(viewer_input(app, vec![]));
                        let outcome =
                            app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true);
                        assert!(outcome.dispatch_allowed && outcome.dispatched);
                        assert!(outcome.nav.is_none());
                        assert!(
                            app.page_overview.session().is_none(),
                            "{mode:?} confirm={confirm}"
                        );
                        assert_eq!(app.fullscreen_idx, Some(expected_idx));
                        assert_eq!(app.fs_zoom, zoom, "the same batch must not zoom the reader");
                        assert!(!app.gamepad.state.delivered_button_down(accept));
                        assert!(!app.gamepad.state.delivered_button_down(PadButton::DPadLeft));
                        assert_eq!(app.gamepad.state.delivered_axis(PadAxis::RightY), 0.9);
                        assert_eq!(app.gamepad_operation_for_navigation(ctx), None);
                        app.dispatch_gamepad_batch_with_admission(ctx, replay, |_, _| true);
                        assert_eq!(app.fullscreen_idx, Some(expected_idx));
                        assert_eq!(app.fs_zoom, zoom);
                        let mut terminal = GamepadFrameBatch::empty_for_test();
                        terminal.events.push(PadBatchEvent::SessionEnded);
                        app.dispatch_gamepad_batch_with_admission(ctx, terminal, |_, _| true);
                        assert_eq!(app.gamepad.state.delivered_axis(PadAxis::RightY), 0.0);
                        ctx.end_pass().drop_without_applying_deltas();
                    });
                }
            }
        }
    }

    #[test]
    fn overview_real_viewer_cancel_does_not_redispatch_same_frame_middle_release() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            fixture(mode, |app, ctx| {
                app.settings.ring_shortcuts.set_right_drag_mode(
                    RightDragContext::ImageFullscreen,
                    RightDragMode::RingShortcut,
                );
                app.settings.ring_shortcuts.image.slots[RingDirection::Right.slot_index()] =
                    RingActionId::ImagePageOverview;
                app.settings.ring_shortcuts.mouse_buttons_image.middle =
                    RingActionId::ImageSlideshow;
                frame(app, ctx, vec![]);
                let start = egui::pos2(300., 250.);
                let end = start + egui::vec2(100., 0.);
                frame(
                    app,
                    ctx,
                    vec![
                        egui::Event::PointerMoved(start),
                        pointer(start, egui::PointerButton::Secondary, true),
                    ],
                );
                frame(
                    app,
                    ctx,
                    vec![
                        egui::Event::PointerMoved(end),
                        pointer(end, egui::PointerButton::Middle, true),
                    ],
                );
                frame(
                    app,
                    ctx,
                    vec![
                        pointer(end, egui::PointerButton::Secondary, false),
                        pointer(end, egui::PointerButton::Middle, false),
                    ],
                );
                assert!(app.page_overview.session().is_none());
                assert!(
                    !app.slideshow_playing,
                    "{mode:?}: middle must not acquire ordinary image permissions after cancel"
                );
                assert!(
                    app.mouse_middle_click_start.is_none(),
                    "terminal edge must be consumed"
                );
                frame(app, ctx, vec![]);
                assert!(!app.slideshow_playing);
            });
        }
    }

    #[test]
    fn overview_real_viewer_middle_entry_does_not_reuse_normal_wheel_or_tile_release() {
        fixture(Mode::MainWindow, |app, ctx| {
            frame(app, ctx, vec![]);
            let view = app.page_overview_view().unwrap();
            let pos = App::page_overview_cached_layout(ctx, &view)
                .unwrap()
                .cell_rect(1, view.scroll_anchor)
                .unwrap()
                .center();
            app.close_page_overview_with_ctx(ctx);
            app.settings.ring_shortcuts.mouse_buttons_image.middle =
                RingActionId::ImagePageOverview;
            frame(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer(pos, egui::PointerButton::Middle, true),
                ],
            );
            let output = frame(
                app,
                ctx,
                vec![
                    pointer(pos, egui::PointerButton::Middle, false),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::vec2(0., -3.),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    },
                ],
            );
            assert!(app.page_overview.session().is_some());
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(
                has_text(&output, "現在"),
                "new mode must paint in the entry pass"
            );
        });
    }

    #[test]
    fn overview_real_viewer_right_entry_discards_old_wheel_and_key_navigation() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for key_navigation in [false, true] {
                fixture(mode, |app, ctx| {
                    app.close_page_overview_with_ctx(ctx);
                    app.settings.ring_shortcuts.set_right_drag_mode(
                        RightDragContext::ImageFullscreen,
                        RightDragMode::RingShortcut,
                    );
                    app.settings.ring_shortcuts.image.slots[RingDirection::Right.slot_index()] =
                        RingActionId::ImagePageOverview;
                    frame(app, ctx, vec![]);
                    let start = egui::pos2(300., 250.);
                    let end = start + egui::vec2(100., 0.);
                    frame(
                        app,
                        ctx,
                        vec![
                            egui::Event::PointerMoved(start),
                            pointer(start, egui::PointerButton::Secondary, true),
                        ],
                    );
                    frame(app, ctx, vec![egui::Event::PointerMoved(end)]);
                    let mut events = vec![pointer(end, egui::PointerButton::Secondary, false)];
                    if key_navigation {
                        events.push(egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: Some(egui::Key::ArrowRight),
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        });
                    } else {
                        events.push(egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Line,
                            delta: egui::vec2(0., -3.),
                            modifiers: egui::Modifiers::NONE,
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Unknown,
                        });
                    }
                    let output = frame(app, ctx, events);
                    assert!(
                        app.page_overview.session().is_some(),
                        "{mode:?}: right action must open overview"
                    );
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(0),
                        "{mode:?}: old navigation phase must not land"
                    );
                    assert_eq!(app.selected, Some(0));
                    assert!(has_text(&output, "現在"));
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_deferred_right_entry_discards_mixed_wheel_and_key_navigation() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for drag in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
                fixture(mode, |app, ctx| {
                    app.close_page_overview_with_ctx(ctx);
                    app.settings
                        .ring_shortcuts
                        .set_right_drag_mode(RightDragContext::ImageFullscreen, drag.clone());
                    app.settings.ring_shortcuts.image.slots[RingDirection::Right.slot_index()] =
                        RingActionId::ImagePageOverview;
                    app.settings.ring_shortcuts.mouse_gestures_image.bindings =
                        vec![crate::ring_shortcut::MouseGestureBinding::new(
                            vec![MouseGestureDirection::Right],
                            RingActionId::ImagePageOverview,
                        )];
                    frame(app, ctx, vec![]).drop_without_applying_deltas();
                    let start = egui::pos2(300., 250.);
                    let end = start + egui::vec2(100., 0.);
                    frame(
                        app,
                        ctx,
                        vec![
                            egui::Event::PointerMoved(start),
                            pointer(start, egui::PointerButton::Secondary, true),
                        ],
                    )
                    .drop_without_applying_deltas();
                    frame(app, ctx, vec![egui::Event::PointerMoved(end)])
                        .drop_without_applying_deltas();
                    assert!(app.mouse_ring_flick.is_some() || app.mouse_gesture.is_some());
                    let input = viewer_input(
                        app,
                        vec![
                            pointer(end, egui::PointerButton::Secondary, false),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Line,
                                delta: egui::vec2(0., -3.),
                                modifiers: egui::Modifiers::NONE,
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Unknown,
                            },
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Line,
                                delta: egui::vec2(0., 3.),
                                modifiers: egui::Modifiers::CTRL,
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Unknown,
                            },
                            egui::Event::Key {
                                key: egui::Key::ArrowRight,
                                physical_key: Some(egui::Key::ArrowRight),
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                    crate::test_ui::run_1212_ui(&ctx, input, |root_ui| {
                        let options = root_ui.options(|options| options.input_options);
                        let segments = root_ui.input(|input| {
                            crate::wheel_input::remaining_wheel_segments(input, options)
                        });
                        assert_eq!(
                            segments.len(),
                            2,
                            "the mixed tail route requires two segments"
                        );
                        assert!(!segments[0].input.modifiers.ctrl);
                        assert!(segments[1].input.modifiers.ctrl);
                        app.render_fullscreen_viewport(root_ui);
                    })
                    .drop_without_applying_deltas();
                    assert!(app.page_overview.session().is_some(), "{mode:?} {drag:?}");
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(0),
                        "{mode:?} {drag:?}: deferred overview entry must retire the old key candidate"
                    );
                    assert_eq!(app.selected, Some(0));
                    frame(
                        app,
                        ctx,
                        vec![egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: Some(egui::Key::ArrowRight),
                            pressed: false,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    )
                    .drop_without_applying_deltas();
                    assert!(app.page_overview.session().is_some());
                    assert_eq!(app.fullscreen_idx, Some(0));
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_o_entry_pointer_landing_rebases_frame_consumers() {
        fixture(Mode::MainWindow, |app, ctx| {
            frame(app, ctx, vec![]);
            let view = app.page_overview_view().unwrap();
            let pos = App::page_overview_cached_layout(ctx, &view)
                .unwrap()
                .cell_rect(1, view.scroll_anchor)
                .unwrap()
                .center();
            // Release lands page 2 during the first renderer pass in which O opens overview.
            app.close_page_overview_with_ctx(ctx);
            frame(
                app,
                ctx,
                vec![
                    egui::Event::Key {
                        key: egui::Key::O,
                        physical_key: Some(egui::Key::O),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerMoved(pos),
                    pointer(pos, egui::PointerButton::Primary, true),
                    pointer(pos, egui::PointerButton::Primary, false),
                ],
            );
            assert!(app.page_overview.session().is_none());
            assert_eq!(app.fullscreen_idx, Some(1));
            assert_eq!(app.selected, Some(1));
            // Read the pre-existing frame memo; no test state or production observer is added.
            crate::ui_fullscreen::assert_prepared_viewer_frame_idx(ctx, 1);
        });
    }

    #[test]
    fn overview_real_viewer_o_entry_preserves_front_owned_release_until_fresh_tile_click() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            fixture(mode, |app, ctx| {
                app.spread_mode = SpreadMode::Single;
                app.fs_prev_focused = true;
                frame(app, ctx, vec![]);
                let view = app.page_overview_view().unwrap();
                let pos = App::page_overview_cached_layout(ctx, &view)
                    .unwrap()
                    .cell_rect(1, view.scroll_anchor)
                    .unwrap()
                    .center();
                app.close_page_overview_with_ctx(ctx);
                frame(
                    app,
                    ctx,
                    vec![
                        egui::Event::PointerMoved(pos),
                        pointer(pos, egui::PointerButton::Primary, true),
                    ],
                );
                // Model a front panel's already-admitted physical press. The real
                // renderer must bind and retire this App-owned stream across O;
                // no new press arrives in the release frame to reclassify it.
                app.fs_front_pointer =
                    crate::ui_fullscreen::FsFrontPointerOwnership::primary_for_test();
                assert!(app.fs_front_pointer.is_active());
                frame(
                    app,
                    ctx,
                    vec![
                        egui::Event::Key {
                            key: egui::Key::O,
                            physical_key: Some(egui::Key::O),
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                        pointer(pos, egui::PointerButton::Primary, false),
                    ],
                );
                assert!(
                    app.page_overview.session().is_some(),
                    "{mode:?}: the old front-owned release must not select the tile"
                );
                assert_eq!(app.fullscreen_idx, Some(0), "{mode:?}");
                assert_eq!(app.selected, Some(0), "{mode:?}");
                assert!(
                    !app.fs_front_pointer.is_active(),
                    "{mode:?}: stream terminal"
                );
                assert!(app.mouse_ring_flick.is_none());
                assert!(!app.slideshow_playing);

                frame(
                    app,
                    ctx,
                    vec![egui::Event::Key {
                        key: egui::Key::O,
                        physical_key: Some(egui::Key::O),
                        pressed: false,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                frame(
                    app,
                    ctx,
                    vec![pointer(pos, egui::PointerButton::Primary, true)],
                );
                frame(
                    app,
                    ctx,
                    vec![pointer(pos, egui::PointerButton::Primary, false)],
                );
                assert!(app.page_overview.session().is_none(), "{mode:?}");
                assert_eq!(
                    app.fullscreen_idx,
                    Some(1),
                    "{mode:?}: a fresh click must select the same noncurrent tile"
                );
            });
        }
    }

    #[test]
    fn overview_passive_guide_uses_its_snapshot_actions_independent_of_active_mode() {
        for overview_a in [true, false] {
            for drag in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
                let ctx = egui::Context::default();
                let mut env = crate::app::setup_app_for_test();
                let root = env.tmp.path().to_path_buf();
                let a = env.build_active_context_for_test(
                    Some(134012),
                    crate::app::DetachedSource::Image,
                    |app| {
                        configure(app, &ctx, &root, Mode::Detached);
                    },
                );
                let snapshot = env.with_window_context_for_test(a, |app| {
                    if overview_a {
                        assert!(app.open_page_overview(surface(), Default::default()));
                    }
                    app.build_active_detached_image_window_snapshot(Some(&ctx))
                        .unwrap()
                });
                let b = env.build_active_context_for_test(
                    Some(134013),
                    crate::app::DetachedSource::Image,
                    |app| {
                        configure(app, &ctx, &root, Mode::Detached);
                    },
                );
                env.with_window_context_for_test(b, |app| {
                    app.settings
                        .ring_shortcuts
                        .set_right_drag_mode(RightDragContext::ImageFullscreen, drag.clone());
                    app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
                        RingActionId::ImageSlideshow;
                    app.settings.ring_shortcuts.mouse_gestures_image.bindings =
                        vec![crate::ring_shortcut::MouseGestureBinding::new(
                            vec![MouseGestureDirection::Up],
                            RingActionId::ImageSlideshow,
                        )];
                    let owner = RightDragOwner::DetachedWindow(snapshot.id);
                    let now = Instant::now() - Duration::from_secs(1);
                    match drag {
                        RightDragMode::RingShortcut => {
                            app.mouse_ring_flick = Some(MouseFlickState::new(
                                owner,
                                RingShortcutContext::ImageFullscreen,
                                now,
                                egui::pos2(200., 200.),
                            ))
                        }
                        RightDragMode::MouseGesture => {
                            app.mouse_gesture = Some(MouseGestureState::new(
                                owner,
                                RightDragContext::ImageFullscreen,
                                now,
                                egui::pos2(200., 200.),
                            ))
                        }
                        _ => unreachable!(),
                    }
                    let placement = app.active_detached_viewer_current_placement();
                    let projected =
                        app.deferred_detached_image_window_view(&snapshot, placement, false);
                    let expected = if overview_a {
                        "無効: スライドショー"
                    } else {
                        "スライドショー"
                    };
                    match projected.right_drag_guide.unwrap() {
                        RightDragGuide::Ring { slot_labels, .. } => {
                            assert_eq!(slot_labels[RingDirection::Up.slot_index()], expected)
                        }
                        RightDragGuide::Gesture {
                            rows,
                            short_click_hint,
                            ..
                        } => {
                            assert_eq!(rows[0].value, expected);
                            assert_eq!(short_click_hint == "短押し操作なし", overview_a);
                        }
                    }
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_key_cancel_and_primary_release_end_suppression_before_next_click() {
        for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
            for key in [egui::Key::Escape, egui::Key::O] {
                fixture(mode, |app, ctx| {
                    app.spread_mode = SpreadMode::Single;
                    // Start from an already focused reader, matching the reported use.
                    // A headless fixture's first focus observation otherwise starts the
                    // separate 300ms focus-restoration click suppression contract.
                    app.fs_prev_focused = true;
                    app.settings.ring_shortcuts.set_right_drag_mode(
                        RightDragContext::ImageFullscreen,
                        RightDragMode::RingShortcut,
                    );
                    frame(app, ctx, vec![]);
                    let view = app.page_overview_view().unwrap();
                    let layout = App::page_overview_cached_layout(ctx, &view).unwrap();
                    let pos = layout.cell_rect(1, view.scroll_anchor).unwrap().center();
                    frame(
                        app,
                        ctx,
                        vec![
                            egui::Event::PointerMoved(pos),
                            pointer(pos, egui::PointerButton::Secondary, true),
                        ],
                    );
                    assert!(app.mouse_ring_flick.is_some());
                    frame(
                        app,
                        ctx,
                        vec![
                            pointer(pos, egui::PointerButton::Primary, true),
                            pointer(pos, egui::PointerButton::Secondary, false),
                        ],
                    );
                    assert!(app.mouse_ring_flick.is_none());
                    assert!(app.fs_primary_suppression.is_active());
                    frame(
                        app,
                        ctx,
                        vec![
                            egui::Event::Key {
                                key,
                                physical_key: Some(key),
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                            pointer(pos, egui::PointerButton::Primary, false),
                        ],
                    );
                    assert!(app.page_overview.session().is_none(), "{mode:?} {key:?}");
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(0),
                        "cancel must not dispatch behind overview"
                    );
                    assert!(
                        !app.fs_primary_suppression.is_active(),
                        "{mode:?} {key:?}: release must end the owner in the cancel frame"
                    );
                    let next = egui::pos2(600., 360.);
                    // Give the ordinary surface a pass to install its backing click response.
                    frame(
                        app,
                        ctx,
                        vec![
                            egui::Event::Key {
                                key,
                                physical_key: Some(key),
                                pressed: false,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                            egui::Event::PointerMoved(next),
                        ],
                    );
                    frame(
                        app,
                        ctx,
                        vec![pointer(next, egui::PointerButton::Primary, true)],
                    );
                    frame(
                        app,
                        ctx,
                        vec![pointer(next, egui::PointerButton::Primary, false)],
                    );
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(1),
                        "{mode:?} {key:?}: the next ordinary click must turn the page"
                    );
                });
            }
        }
    }

    #[test]
    fn overview_real_viewer_primary_cancels_drag_without_selecting_tile() {
        fixture(Mode::MainWindow, |app, ctx| {
            app.settings.ring_shortcuts.set_right_drag_mode(
                RightDragContext::ImageFullscreen,
                RightDragMode::RingShortcut,
            );
            frame(app, ctx, vec![]);
            let view = app.page_overview_view().unwrap();
            let layout = App::page_overview_cached_layout(ctx, &view).unwrap();
            let pos = layout.cell_rect(1, view.scroll_anchor).unwrap().center();
            frame(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer(pos, egui::PointerButton::Secondary, true),
                ],
            );
            assert!(app.mouse_ring_flick.is_some());
            frame(
                app,
                ctx,
                vec![pointer(pos, egui::PointerButton::Primary, true)],
            );
            assert!(app.mouse_ring_flick.is_none());
            frame(
                app,
                ctx,
                vec![pointer(pos, egui::PointerButton::Primary, false)],
            );
            assert!(app.page_overview.session().is_some());
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(!app.fs_primary_suppression.is_active());
        });
    }
}
use crate::settings::{
    FullscreenFitMode, GridViewMode, ReadingDirection, ReadingFlow, SortOrder, SpreadMode,
    ThumbAspect, format_video_volume_db, step_video_volume_by_fader_key_step,
};
use crate::ui_fullscreen::{OperationPhase, PresentationDestination, ViewerOperationId};
use crate::ui_main::AddressBarNav;

fn next_pad_operation_batch() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy)]
struct PadNavigationDispatch {
    frame: u64,
    destination: PresentationDestination,
    operation_id: ViewerOperationId,
}

/// A synchronous dispatch witness, removed on return/unwind. It carries the
/// consumed producer identity through existing ring/stick helpers, not a queue.
struct PadNavigationDispatchScope {
    ctx: egui::Context,
    previous: Option<PadNavigationDispatch>,
}

impl Drop for PadNavigationDispatchScope {
    fn drop(&mut self) {
        self.ctx.data_mut(|data| {
            let id = egui::Id::unique("page_turn_pad_dispatch");
            data.remove::<PadNavigationDispatch>(id);
            if let Some(previous) = self.previous {
                data.insert_temp(id, previous);
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PadBatchDelivery {
    Fresh,
    Replay,
}

#[derive(Clone)]
struct SampledPadTransaction {
    frame: u64,
    batch: GamepadFrameBatch,
}

enum RatingPickerTermination {
    Release(crate::rating_membership::RatingAdoptionIntent),
    /// A request owner is already preparing the replacement set. Ending the
    /// recipe invalidates that Ready; only its latest request adopts afterward.
    SourceAdoption,
}

/// この frame に発生した gamepad の操作。**配り先はまだ決まっていない。**
///
/// 値として持ち回るのは、配り先が「root か、前面の別ウィンドウか」で変わるため。
/// App へ pending フラグを足すと、どの frame のどの context 向けだったかが状態から
/// 読めなくなる (リワーク憲法 規則 3)。
#[derive(Clone)]
pub(crate) struct GamepadFrameBatch {
    operation_batch: u64,
    delivery: PadBatchDelivery,
    /// Continuous input observed anywhere in this poll, including a neutral
    /// final level. Replay must still invalidate presentation without moving.
    analog_operation: bool,
    now: Instant,
    events: Vec<PadBatchEvent>,
    saw_input_event: bool,
}

impl GamepadFrameBatch {
    #[cfg(test)]
    pub(crate) fn session_ended_for_test(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, PadBatchEvent::SessionEnded))
    }

    #[cfg(test)]
    fn actions_for_test(&self) -> Vec<PadAction> {
        self.events
            .iter()
            .filter_map(|event| match event {
                PadBatchEvent::Action(action) => Some(*action),
                PadBatchEvent::AxesChanged(_) | PadBatchEvent::SessionEnded => None,
            })
            .collect()
    }

    /// 配り先の決定だけを見るテスト用。デバイスを読まずに空の batch を作る。
    #[cfg(test)]
    pub(crate) fn empty_for_test() -> Self {
        Self {
            operation_batch: next_pad_operation_batch(),
            delivery: PadBatchDelivery::Fresh,
            analog_operation: false,
            now: Instant::now(),
            events: Vec::new(),
            saw_input_event: false,
        }
    }
}

/// [`crate::app::App::update_active_viewer_context`] の結果。
///
/// **置き場所は registry ではない。**registry の公開 API はリワークの監査対象で、
/// この型はそこの概念ではない (中身は gamepad の batch と結果で、`updated` だけが
/// context の話)。監査を allowlist で黙らせず、持ち主のいる側へ置く。
///
/// batch を値で持ち回るのは、配り先が「前面の別ウィンドウか root か」で変わり、その判定が
/// mount できたかどうかと同じだから。App へ pending フラグを足すと、どの frame のどの
/// context 向けだったかが状態から読めなくなる (リワーク憲法 規則 3)。
#[cfg(windows)]
pub(crate) struct ActiveContextUpdate {
    pub(crate) updated: bool,
    /// Cleanup evaluated at the end of the owner's mount interval for this output.
    pub(crate) cleanup_output: Option<(super::ShownViewportOutput, bool)>,
    /// mount できなかったので配らなかった batch。呼び出し側が root へ配る。
    pub(crate) gamepad_batch: Option<GamepadFrameBatch>,
    /// この context が配った結果。frame 全体の後始末と、root が受け取るナビに使う。
    pub(crate) gamepad_outcome: Option<GamepadDispatchOutcome>,
}

/// 配った結果。frame 全体の後始末に使う。
pub(crate) struct GamepadDispatchOutcome {
    /// 配った先の context で解決すべきナビゲーション。**root の合流点へ流さないこと** —
    /// 流すと、別ウィンドウ向けの操作でメインウィンドウが動く (R-02 そのもの)。
    pub(crate) nav: Option<AddressBarNav>,
    pub(crate) close_results: super::ViewerCloseResults,
    dispatched: bool,
    dispatch_allowed: bool,
    saw_input_event: bool,
}

#[cfg(test)]
impl GamepadDispatchOutcome {
    pub(super) fn dispatch_allowed_for_test(&self) -> bool {
        self.dispatch_allowed
    }
}
use crate::undo_stack::RatingChange;
use crate::video::VideoContinuousMode;

const BUTTON_REPEAT_INTERVAL: Duration = Duration::from_millis(95);
const SHOULDER_REPEAT_INTERVAL: Duration = Duration::from_millis(260);
const STICK_STEP_INTERVAL: Duration = Duration::from_millis(110);
const TRIGGER_STEP_INTERVAL: Duration = Duration::from_millis(150);

pub(super) fn video_seek_ring_action(
    action: &RingActionId,
) -> Option<(crate::settings::VideoSeekStep, bool)> {
    use crate::settings::VideoSeekStep;
    match action {
        RingActionId::VideoSeekBackSmall => Some((VideoSeekStep::Small, false)),
        RingActionId::VideoSeekForwardSmall => Some((VideoSeekStep::Small, true)),
        RingActionId::VideoSeekBackMedium => Some((VideoSeekStep::Medium, false)),
        RingActionId::VideoSeekForwardMedium => Some((VideoSeekStep::Medium, true)),
        RingActionId::VideoSeekBackLarge => Some((VideoSeekStep::Large, false)),
        RingActionId::VideoSeekForwardLarge => Some((VideoSeekStep::Large, true)),
        _ => None,
    }
}
const DEADZONE: f32 = 0.25;
const TRIGGER_THRESHOLD: f32 = 0.35;
const PAN_SPEED_PX_PER_SEC: f32 = 720.0;
const RIGHT_STICK_ZOOM_MULTIPLIER: f32 = 2.0;
const GAMEPAD_REPAINT_INTERVAL: Duration = Duration::from_millis(16);
const X_PICKER_HINT_TOAST_SECS: f32 = 4.0;
const GAMEPAD_LIST_VISIBLE_ROWS: usize = 12;
const RING_STICK_COMMIT_THRESHOLD: f32 = 0.50;
const RING_STICK_HYSTERESIS_DEGREES: f32 = 8.0;

// Grid ring, gesture, and mouse-button commands share the same item-input gate.
// Keep commands that leave the view or control the window available during a
// stale aggregate refresh. An unrecognized/new action is item-owned by default.
pub(super) fn grid_ring_action_allowed_during_refresh(action: &RingActionId) -> bool {
    if let RingActionId::Key(key) = action {
        return super::assigned_action::grid_key_action_allowed_during_refresh(
            *key,
            crate::filename_stack_ui::GridItemInputBlock::StackRefresh,
        );
    }
    action.saved_group_key_action().is_some()
        || action.favorite_slot_number().is_some()
        || action.drive_letter().is_some()
        || action.location_rating_stars().is_some()
        || matches!(
            action,
            RingActionId::None
                | RingActionId::ToggleDetachedViewer
                | RingActionId::ToggleWindowMode
                | RingActionId::ToggleMaximize
                | RingActionId::MinimizeWindow
                | RingActionId::CloseMainWindow
                | RingActionId::QuitApplication
                | RingActionId::OpenPreferences
                | RingActionId::OpenOperationCustomize
                | RingActionId::ClearRecentFolders
                | RingActionId::ClearSearchInputHistory
                | RingActionId::ClearReadingHistory
                | RingActionId::ClearQuickFolderSlots
                | RingActionId::CycleFavorite
                | RingActionId::OpenLocationDriveList
                | RingActionId::OpenLocationReadingHistory
                | RingActionId::OpenLocationBooksRoot
                | RingActionId::OpenLocationDesktop
                | RingActionId::OpenLocationPictures
                | RingActionId::OpenLocationDownloads
                | RingActionId::GridToggleDetails
                | RingActionId::GridColumnCount1
                | RingActionId::GridColumnCount2
                | RingActionId::GridColumnCount3
                | RingActionId::GridColumnCount4
                | RingActionId::GridColumnCount5
                | RingActionId::GridColumnCount6
                | RingActionId::GridColumnCount7
                | RingActionId::GridColumnCount8
                | RingActionId::GridColumnCount9
                | RingActionId::GridColumnCount10
                | RingActionId::GridColumnCount11
                | RingActionId::GridColumnCount12
                | RingActionId::GridColumnCount13
                | RingActionId::GridColumnCount14
                | RingActionId::GridColumnCount15
                | RingActionId::GridColumnCount16
                | RingActionId::GridColumnCount17
                | RingActionId::GridColumnCount18
                | RingActionId::GridColumnCount19
                | RingActionId::GridColumnCount20
                | RingActionId::GridHistoryBack
                | RingActionId::GridHistoryForward
                | RingActionId::GridParentFolder
                | RingActionId::GridPhysicalParentFolder
                | RingActionId::TreeFolderPrev
                | RingActionId::TreeFolderNext
                | RingActionId::SiblingFolderPrev
                | RingActionId::SiblingFolderNext
        )
}

#[derive(Clone, Copy)]
pub(crate) enum GridSelectionEdge {
    First,
    Last,
}

fn request_ring_overlay_repaint(ctx: &egui::Context) {
    ctx.request_repaint();
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

fn request_ring_overlay_repaint_after(ctx: &egui::Context, duration: Duration) {
    ctx.request_repaint_after(duration);
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        ctx.request_repaint_after_for(duration, egui::ViewportId::ROOT);
    }
}

#[cfg(windows)]
fn gamepad_text_input_active(
    ctx: &egui::Context,
    viewer_viewport: Option<egui::ViewportId>,
    presenter: crate::video::native_presenter::NativeOverlayInputRouting,
) -> bool {
    let root_active = if ctx.viewport_id() == egui::ViewportId::ROOT {
        crate::ime_focus::ime_input_active(ctx)
    } else {
        crate::ime_focus::ime_input_active_in_viewport(ctx, egui::ViewportId::ROOT)
    };
    let viewer_active = viewer_viewport.is_some_and(|viewport_id| {
        crate::ime_focus::ime_input_active_in_viewport(ctx, viewport_id)
    });
    (viewer_viewport.is_none_or(|viewport| viewport == egui::ViewportId::ROOT) && root_active)
        || viewer_active
        || presenter.wants_keyboard_input
}

#[cfg(not(windows))]
fn gamepad_text_input_active(
    ctx: &egui::Context,
    viewer_viewport: Option<egui::ViewportId>,
    _presenter: (),
) -> bool {
    let root_active = if ctx.viewport_id() == egui::ViewportId::ROOT {
        crate::ime_focus::ime_input_active(ctx)
    } else {
        crate::ime_focus::ime_input_active_in_viewport(ctx, egui::ViewportId::ROOT)
    };
    let viewer_active = viewer_viewport.is_some_and(|viewport_id| {
        crate::ime_focus::ime_input_active_in_viewport(ctx, viewport_id)
    });
    (viewer_viewport.is_none_or(|viewport| viewport == egui::ViewportId::ROOT) && root_active)
        || viewer_active
}

fn ring_location_action_for_key_action(action: KeyAction) -> Option<RingActionId> {
    if let Some(slot) = action.favorite_slot_number() {
        return RingActionId::favorite_slot_action(slot);
    }
    if let Some(letter) = action.drive_letter() {
        return RingActionId::drive_action(letter);
    }
    Some(match action {
        KeyAction::GridOpenLocationDriveList => RingActionId::OpenLocationDriveList,
        KeyAction::GridOpenLocationReadingHistory => RingActionId::OpenLocationReadingHistory,
        KeyAction::GridOpenLocationRating1 => RingActionId::OpenLocationRating1,
        KeyAction::GridOpenLocationRating2 => RingActionId::OpenLocationRating2,
        KeyAction::GridOpenLocationRating3 => RingActionId::OpenLocationRating3,
        KeyAction::GridOpenLocationRating4 => RingActionId::OpenLocationRating4,
        KeyAction::GridOpenLocationRating5 => RingActionId::OpenLocationRating5,
        KeyAction::GridOpenLocationBooksRoot => RingActionId::OpenLocationBooksRoot,
        KeyAction::GridOpenLocationDesktop => RingActionId::OpenLocationDesktop,
        KeyAction::GridOpenLocationPictures => RingActionId::OpenLocationPictures,
        KeyAction::GridOpenLocationDownloads => RingActionId::OpenLocationDownloads,
        _ => return None,
    })
}

fn ring_history_clear_action_for_key_action(action: KeyAction) -> Option<RingActionId> {
    Some(match action {
        KeyAction::GridClearRecentFolders => RingActionId::ClearRecentFolders,
        KeyAction::GridClearSearchInputHistory => RingActionId::ClearSearchInputHistory,
        KeyAction::GridClearReadingHistory => RingActionId::ClearReadingHistory,
        KeyAction::GridClearQuickFolderSlots => RingActionId::ClearQuickFolderSlots,
        _ => return None,
    })
}

const GRID_PICKER_ROWS: &[RingPickerRowId] = &[
    RingPickerRowId::GridColumns,
    RingPickerRowId::GridSortOrder,
    RingPickerRowId::GridThumbAspect,
    RingPickerRowId::ItemRating,
    RingPickerRowId::ContainerRating,
];

const IMAGE_PICKER_ROWS: &[RingPickerRowId] = &[
    RingPickerRowId::SpreadMode,
    RingPickerRowId::ReadingFlow,
    RingPickerRowId::ReadingDirection,
    RingPickerRowId::FitMode,
    RingPickerRowId::ItemRating,
    RingPickerRowId::ContainerRating,
    RingPickerRowId::PostFilter,
    RingPickerRowId::UpscaleModel,
];

const VIDEO_PICKER_ROWS: &[RingPickerRowId] = &[
    RingPickerRowId::VideoVolume,
    RingPickerRowId::VideoPlaybackSpeed,
    RingPickerRowId::VideoContinuousMode,
    RingPickerRowId::ItemRating,
    RingPickerRowId::ContainerRating,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PadActionKind {
    Press,
    Repeat,
    Release,
    SuppressedRelease,
}

#[derive(Clone, Copy, Debug)]
enum PadBatchEvent {
    Action(PadAction),
    AxesChanged([f32; 6]),
    SessionEnded,
}

#[derive(Clone, Copy, Debug)]
struct PadAction {
    operation_id: PadOperationId,
    button: PadButton,
    kind: PadActionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PadOperationId {
    batch: u64,
    ordinal: u32,
}

#[cfg(test)]
impl PadOperationId {
    const fn unassigned() -> Self {
        Self {
            batch: 0,
            ordinal: 0,
        }
    }
}

impl GamepadFrameBatch {
    fn presentation_operations(&self) -> Vec<(ViewerOperationId, OperationPhase, &'static str)> {
        let mut operations = self
            .events
            .iter()
            .filter_map(|event| {
                let PadBatchEvent::Action(action) = event else {
                    return None;
                };
                let phase = match action.kind {
                    PadActionKind::Press => OperationPhase::Press,
                    PadActionKind::Repeat => OperationPhase::Repeat,
                    PadActionKind::Release | PadActionKind::SuppressedRelease => return None,
                };
                Some((
                    ViewerOperationId::Pad {
                        batch: action.operation_id.batch,
                        ordinal: action.operation_id.ordinal,
                    },
                    phase,
                    "gamepad",
                ))
            })
            .collect::<Vec<_>>();
        if self.analog_operation {
            operations.push((
                ViewerOperationId::Pad {
                    batch: self.operation_batch,
                    ordinal: self.events.len() as u32,
                },
                OperationPhase::Continuous,
                "gamepad_analog",
            ));
        }
        operations
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PadDir {
    Up,
    Down,
    Left,
    Right,
}

fn overview_cursor_direction(direction: PadDir) -> crate::page_overview::PageOverviewCursorMove {
    use crate::page_overview::PageOverviewCursorMove;
    match direction {
        PadDir::Up => PageOverviewCursorMove::Up,
        PadDir::Down => PageOverviewCursorMove::Down,
        PadDir::Left => PageOverviewCursorMove::Left,
        PadDir::Right => PageOverviewCursorMove::Right,
    }
}

fn overview_pad_key_action(action: PadAction) -> Option<KeyAction> {
    if action.kind != PadActionKind::Press {
        return None;
    }
    match action.button {
        PadButton::South => Some(KeyAction::FsPageOverviewConfirm),
        PadButton::East => Some(KeyAction::FsPageOverviewToggle),
        PadButton::LeftShoulder => Some(KeyAction::FsCtrlNavPrev),
        PadButton::RightShoulder => Some(KeyAction::FsCtrlNavNext),
        _ => None,
    }
}

#[cfg(test)]
mod page_overview_pad_tests {
    use super::*;

    #[test]
    fn overview_gamepad_confirm_cancel_are_direct_actions_and_never_repeat() {
        for (button, expected) in [
            (PadButton::South, KeyAction::FsPageOverviewConfirm),
            (PadButton::East, KeyAction::FsPageOverviewToggle),
        ] {
            assert_eq!(
                overview_pad_key_action(PadAction {
                    operation_id: PadOperationId::unassigned(),
                    button,
                    kind: PadActionKind::Press
                }),
                Some(expected)
            );
            for kind in [PadActionKind::Repeat, PadActionKind::Release] {
                assert_eq!(
                    overview_pad_key_action(PadAction {
                        operation_id: PadOperationId::unassigned(),
                        button,
                        kind
                    }),
                    None
                );
            }
        }
        assert_eq!(
            overview_pad_key_action(PadAction {
                operation_id: PadOperationId::unassigned(),
                button: PadButton::Select,
                kind: PadActionKind::Press
            }),
            None
        );
    }

    #[test]
    fn overview_gamepad_arrows_preserve_screen_geometry_instead_of_reader_next() {
        use crate::page_overview::PageOverviewCursorMove;
        assert_eq!(
            overview_cursor_direction(PadDir::Left),
            PageOverviewCursorMove::Left
        );
        assert_eq!(
            overview_cursor_direction(PadDir::Right),
            PageOverviewCursorMove::Right
        );
        assert_eq!(
            overview_cursor_direction(PadDir::Up),
            PageOverviewCursorMove::Up
        );
        assert_eq!(
            overview_cursor_direction(PadDir::Down),
            PageOverviewCursorMove::Down
        );
    }

    #[test]
    fn overview_saved_ring_action_is_blocked_then_restored_after_cancel() {
        use crate::book_resume_db::PageIdentity;
        use crate::page_overview::{
            PageOverviewEntry, PageOverviewMetadata, PageOverviewPage, PageOverviewProjection,
            PageOverviewStamp, PageOverviewState,
        };
        use std::sync::Arc;
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![GridItem::Image(app.tmp.path().join("overview.png"))];
        app.fullscreen_idx = Some(0);
        let metadata = PageOverviewMetadata::new([PageOverviewEntry {
            items_idx: 0,
            page: Arc::new(PageOverviewPage {
                identity: PageIdentity::Image {
                    path: "g:/test/overview.png".to_owned(),
                },
                label: Arc::from("overview.png"),
                white_companion: None,
            }),
        }])
        .unwrap();
        app.page_overview = PageOverviewState::open(
            Arc::new(PageOverviewProjection::new(Arc::new(metadata), Arc::new(vec![0])).unwrap()),
            PageOverviewStamp {
                context_serial: 1,
                items_generation: 2,
                reader_order_revision: 3,
                incarnation: 4,
            },
            0,
            4,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0)),
            Default::default(),
        )
        .unwrap();
        let ctx = egui::Context::default();
        assert!(!app.slideshow_playing);
        app.apply_ring_action(
            &ctx,
            RingShortcutContext::ImageFullscreen,
            RingActionId::ImageSlideshow,
            "overview-test",
        )
        .navigation;
        assert!(!app.slideshow_playing);
        assert!(app.page_overview.session().is_some());
        assert_eq!(
            app.ring_runtime_label(
                RingShortcutContext::ImageFullscreen,
                &RingActionId::ImageSlideshow
            ),
            "無効: スライドショー"
        );
        app.page_overview.close();
        assert_eq!(
            app.ring_runtime_label(
                RingShortcutContext::ImageFullscreen,
                &RingActionId::ImageSlideshow
            ),
            "スライドショー"
        );
        app.apply_ring_action(
            &ctx,
            RingShortcutContext::ImageFullscreen,
            RingActionId::ImageSlideshow,
            "overview-test",
        )
        .navigation;
        assert!(app.slideshow_playing);
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct MouseMiddleClickState {
    start: egui::Pos2,
    started_at: Instant,
    cancelled: bool,
    surface: crate::app::ActionSurface,
}

#[derive(Debug, Clone, Copy)]
struct MouseMiddleInputSample {
    is_down: bool,
    is_pressed: bool,
    is_released: bool,
    current_pos: Option<egui::Pos2>,
}

fn update_mouse_middle_click_state(
    state: &mut Option<MouseMiddleClickState>,
    sample: MouseMiddleInputSample,
    surface: crate::app::ActionSurface,
    allow_start: bool,
    now: Instant,
) -> bool {
    if sample.is_pressed {
        *state = if allow_start {
            sample.current_pos.map(|start| MouseMiddleClickState {
                start,
                started_at: now,
                cancelled: false,
                surface,
            })
        } else {
            None
        };
    }

    let owned_by_surface = state.as_ref().is_some_and(|click| click.surface == surface);
    if !owned_by_surface {
        return false;
    }

    if sample.is_down || sample.is_released {
        if let Some(click) = state.as_mut()
            && let Some(pos) = sample.current_pos
            && pos.distance(click.start) > crate::ui_fullscreen::MIDDLE_DRAG_THRESHOLD_PX
        {
            click.cancelled = true;
        }
    }
    if sample.is_released {
        return matches!(
            state.take(),
            Some(MouseMiddleClickState {
                started_at,
                cancelled: false,
                ..
            }) if now.duration_since(started_at) <= Duration::from_millis(500)
        );
    }
    if !sample.is_down && !sample.is_pressed {
        *state = None;
    }
    false
}

fn mouse_button_action_blocked_by_edit_mode(edit_mode_active: bool, action: &RingActionId) -> bool {
    edit_mode_active
        && matches!(
            action,
            RingActionId::CloseMainWindow
                | RingActionId::QuitApplication
                | RingActionId::ImageFitModeCycle
        )
}

/// mIV のいずれかのウィンドウが OS の前面なら、その HWND を返す。
/// gilrs はフォーカス非依存でグローバル入力を拾うため、別アプリ前面時の入力を
/// ブロックすると同時に、detached viewer とメイングリッドのどちらが入力面かを決める。
fn ring_shortcut_context_for_surface_state(
    surface: crate::app::ActionSurface,
    detached_dual_surface: bool,
    viewer_context: Option<RingShortcutContext>,
) -> RingShortcutContext {
    if surface == crate::app::ActionSurface::MainWindow && detached_dual_surface {
        RingShortcutContext::Grid
    } else {
        viewer_context.unwrap_or(RingShortcutContext::Grid)
    }
}

/// A right press belongs to the ring/gesture interaction once its guide delay elapsed,
/// even if the pointer never moved. `secondary_clicked()` is reported by egui before the
/// surface-specific release handler classifies that stationary long press as cancelled, so the
/// context-menu owner must use the same timing boundary independently of update order.
fn right_drag_press_suppresses_context_menu(
    start_pos: egui::Pos2,
    guide_visible: bool,
    pointer_pos: Option<egui::Pos2>,
) -> bool {
    guide_visible
        || pointer_pos.is_some_and(|pos| pos.distance(start_pos) >= MOUSE_FLICK_MOVE_THRESHOLD_PX)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RightDragGuideRow {
    pub(crate) label: String,
    pub(crate) value: String,
}

/// The complete, owner-independent content of a visible right-drag guide.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RightDragGuide {
    Gesture {
        current_pattern: String,
        rows: Vec<RightDragGuideRow>,
        selected_row: Option<usize>,
        short_click_hint: String,
    },
    Ring {
        center: egui::Pos2,
        selected: Option<RingDirection>,
        slot_labels: Vec<String>,
    },
}

#[derive(Clone, Copy)]
enum RightDragGuideKind {
    Gesture,
    Ring,
}

pub(crate) fn draw_right_drag_guide(
    painter: &egui::Painter,
    full_rect: egui::Rect,
    guide: &RightDragGuide,
) {
    match guide {
        RightDragGuide::Gesture { .. } => draw_mouse_gesture_guide(painter, full_rect, guide),
        RightDragGuide::Ring {
            center,
            selected,
            slot_labels,
        } => {
            let radius = ring_guide_radius_for_rect(full_rect);
            draw_ring_guide_donut(painter, *center, radius, *selected, |direction| {
                slot_labels
                    .get(direction.slot_index())
                    .map(String::as_str)
                    .unwrap_or_default()
            });
        }
    }
}

fn draw_mouse_gesture_guide(
    painter: &egui::Painter,
    full_rect: egui::Rect,
    guide: &RightDragGuide,
) {
    let RightDragGuide::Gesture {
        current_pattern,
        rows,
        selected_row,
        short_click_hint,
    } = guide
    else {
        return;
    };
    let margin = 16.0;
    let usable_w = (full_rect.width() - margin * 2.0).max(120.0);
    let usable_h = (full_rect.height() - margin * 2.0).max(120.0);
    let row_h = 32.0;
    let panel_w = (full_rect.width() * 0.60).clamp(340.0, 560.0).min(usable_w);
    let panel_h = (96.0 + row_h * rows.len().max(1) as f32).min(usable_h);
    let rect = egui::Rect::from_center_size(full_rect.center(), egui::vec2(panel_w, panel_h));
    draw_mouse_gesture_guide_frame(painter, rect, current_pattern, short_click_hint);
    draw_mouse_gesture_guide_rows(painter, rect, panel_h, row_h, rows, *selected_row);
}

fn draw_mouse_gesture_guide_frame(
    painter: &egui::Painter,
    rect: egui::Rect,
    current_pattern: &str,
    short_click_hint: &str,
) {
    painter.rect_filled(rect, 8.0, egui::Color32::from_black_alpha(220));
    painter.rect_stroke(
        rect,
        8.0,
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(90)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.min + egui::vec2(14.0, 14.0),
        egui::Align2::LEFT_TOP,
        format!("マウスジェスチャ / 入力中: {current_pattern}"),
        egui::FontId::proportional(17.0),
        egui::Color32::WHITE,
    );
    painter.text(
        egui::pos2(rect.min.x + 14.0, rect.max.y - 20.0),
        egui::Align2::LEFT_CENTER,
        format!("右ドラッグで軌跡を入力、離すと実行 / {short_click_hint}"),
        egui::FontId::proportional(12.0),
        egui::Color32::from_gray(190),
    );
}

fn draw_mouse_gesture_guide_rows(
    painter: &egui::Painter,
    rect: egui::Rect,
    panel_h: f32,
    row_h: f32,
    rows: &[RightDragGuideRow],
    selected_row: Option<usize>,
) {
    let row_left = rect.min.x + 14.0;
    let row_right = rect.max.x - 14.0;
    let mut y = rect.min.y + 46.0;
    if rows.is_empty() {
        painter.text(
            egui::pos2(row_left + 10.0, y + row_h * 0.5),
            egui::Align2::LEFT_CENTER,
            "未登録",
            egui::FontId::proportional(14.5),
            egui::Color32::from_gray(205),
        );
        painter.text(
            egui::pos2(row_right - 10.0, y + row_h * 0.5),
            egui::Align2::RIGHT_CENTER,
            "操作カスタマイズで追加",
            egui::FontId::proportional(14.5),
            egui::Color32::from_gray(230),
        );
        return;
    }
    let visible_rows = (((panel_h - 96.0).max(row_h) / row_h).floor() as usize)
        .max(1)
        .min(rows.len().max(1));
    let focus_row = selected_row.unwrap_or(0);
    let start = focus_row
        .saturating_sub(visible_rows / 2)
        .min(rows.len().saturating_sub(visible_rows));
    let end = (start + visible_rows).min(rows.len());
    for (idx, row) in rows.iter().enumerate().take(end).skip(start) {
        draw_mouse_gesture_guide_row(
            painter,
            row_left,
            row_right,
            y,
            row_h,
            row,
            selected_row == Some(idx),
        );
        y += row_h;
    }
}

fn draw_mouse_gesture_guide_row(
    painter: &egui::Painter,
    row_left: f32,
    row_right: f32,
    y: f32,
    row_h: f32,
    row: &RightDragGuideRow,
    selected: bool,
) {
    let row_rect = egui::Rect::from_min_size(
        egui::pos2(row_left, y),
        egui::vec2((row_right - row_left).max(1.0), row_h),
    );
    painter.rect_filled(
        row_rect,
        5.0,
        if selected {
            egui::Color32::from_rgb(56, 94, 138)
        } else {
            egui::Color32::TRANSPARENT
        },
    );
    crate::ui_helpers::gesture_guide_row_text(painter, row_rect, &row.label, &row.value, selected);
}

#[derive(Debug, Default)]
pub(crate) struct MouseButtonDispatchResult {
    pub(crate) navigation: Option<AddressBarNav>,
    pub(crate) close_results: super::ViewerCloseResults,
    pub(crate) dispatched_action: Option<RingActionId>,
    /// Draw-owned fullscreen input returns the request to its key/render owner.
    pub(crate) script_slot: Option<crate::ui_fullscreen::FsScriptRequest>,
}

#[derive(Debug, Default)]
pub(crate) struct RingActionOutcome {
    pub(crate) navigation: Option<AddressBarNav>,
    pub(crate) close_results: super::ViewerCloseResults,
}

pub(crate) struct MouseFlickDispatchOutcome {
    pub(crate) outcome: MouseFlickOutcome,
    pub(crate) close_results: super::ViewerCloseResults,
}

/// Whether the caller can finish a fullscreen key result before drawing starts.
/// Draw-owned requests are connected separately in stage 2b.
#[derive(Clone, Copy)]
pub(crate) enum RingScriptPhase {
    DrawOwned,
    BeforeRender,
}

impl App {
    /// Resolve the mounted viewer surface once at recognition.
    fn assignment_screen(&self, context: RingShortcutContext) -> crate::keymap::OperationScreenId {
        if context == RingShortcutContext::ImageFullscreen && self.page_overview.session().is_some()
        {
            crate::keymap::OperationScreenId::PageOverview
        } else if context == RingShortcutContext::ImageFullscreen
            && let Some(screen) = self.assigned_edit_screen()
        {
            screen
        } else {
            crate::assigned_route::screen_for_context(context)
        }
    }

    fn resolved_input_assignment(
        &self,
        screen: crate::keymap::OperationScreenId,
        slot: crate::assigned_route::AssignmentSlot<'_>,
        opened: &[crate::keymap::OperationScreenId],
    ) -> crate::assigned_route::ResolvedAssignment {
        crate::assigned_route::resolve(&self.settings.ring_shortcuts, screen, slot, opened)
    }

    fn resolve_input_origin(
        &self,
        screen: crate::keymap::OperationScreenId,
        slot: crate::assigned_route::AssignmentSlot<'_>,
        legacy: crate::keymap::OperationScreenId,
        opened: &[crate::keymap::OperationScreenId],
    ) -> (crate::assigned_route::AssignmentOrigin, RingActionId) {
        use crate::assigned_route::{AssignmentOrigin, AssignmentSource};
        let resolved = self.resolved_input_assignment(screen, slot, opened);
        if resolved.source == AssignmentSource::Screen {
            (AssignmentOrigin::Own(screen), resolved.action)
        } else {
            // A missing field preserves the original ingress, including direct button callers.
            (
                AssignmentOrigin::Legacy(legacy),
                match slot {
                    crate::assigned_route::AssignmentSlot::Button(button) => self
                        .settings
                        .ring_shortcuts
                        .mouse_button_profile(crate::assigned_route::legacy_context(legacy))
                        .action(button),
                    crate::assigned_route::AssignmentSlot::Ring(direction) => self
                        .settings
                        .ring_shortcuts
                        .profile(crate::assigned_route::legacy_context(legacy))
                        .slots
                        .get(direction.slot_index())
                        .cloned()
                        .unwrap_or_default(),
                    crate::assigned_route::AssignmentSlot::Gesture(pattern) => self
                        .settings
                        .ring_shortcuts
                        .mouse_gesture_profile(if legacy.is_edit() {
                            RightDragContext::EditMode
                        } else {
                            match legacy {
                                crate::keymap::OperationScreenId::Grid => RightDragContext::Grid,
                                crate::keymap::OperationScreenId::Video => {
                                    RightDragContext::VideoFullscreen
                                }
                                _ => RightDragContext::ImageFullscreen,
                            }
                        })
                        .action_for_pattern(pattern),
                },
            )
        }
    }

    fn assignment_screen_for_owner(
        &self,
        owner: RightDragOwner,
        legacy: crate::keymap::OperationScreenId,
    ) -> Option<crate::keymap::OperationScreenId> {
        if matches!(
            legacy,
            crate::keymap::OperationScreenId::Grid | crate::keymap::OperationScreenId::Video
        ) {
            return Some(legacy);
        }
        match owner {
            RightDragOwner::Root => {
                Some(self.assignment_screen(crate::assigned_route::legacy_context(legacy)))
            }
            RightDragOwner::DetachedWindow(window) => {
                #[cfg(windows)]
                {
                    let (id, _) = self.locate_window_context(window)?;
                    let context_screen =
                        self.with_viewer_context_ref(id, |context| context.assignment_screen())?;
                    if context_screen == crate::keymap::OperationScreenId::PageOverview {
                        return Some(context_screen);
                    }
                    if self.foreground_viewer_context_id() == Some(id) {
                        let draft = Self::edit_screen_from_flags([
                            self.erase_mode,
                            self.text_mode,
                            self.conceal_mode,
                            context_screen == crate::keymap::OperationScreenId::LocalAdjust,
                            self.export_crop_mode,
                            self.sns_split.is_some(),
                        ]);
                        if draft.is_some() {
                            return draft;
                        }
                    }
                    Some(context_screen)
                }
                #[cfg(not(windows))]
                {
                    let _ = window;
                    None
                }
            }
        }
    }

    fn origin_action_allowed(
        origin: crate::assigned_route::AssignmentOrigin,
        action: &RingActionId,
        input: crate::assigned_route::AssignmentInput,
    ) -> bool {
        match origin {
            crate::assigned_route::AssignmentOrigin::Own(screen) => {
                crate::assigned_route::assigned_route(action, screen, input, &[screen])
                    .execution
                    .is_ok_and(|r| r.connection == crate::assigned_route::Connection::Connected)
            }
            crate::assigned_route::AssignmentOrigin::Legacy(screen) => {
                crate::assigned_route::runtime_action_allowed(action, screen, input)
            }
        }
    }

    fn own_assignment_is_current(&self, origin: crate::assigned_route::AssignmentOrigin) -> bool {
        match origin {
            crate::assigned_route::AssignmentOrigin::Legacy(_) => true,
            crate::assigned_route::AssignmentOrigin::Own(screen) => {
                self.assignment_screen(crate::assigned_route::legacy_context(screen)) == screen
            }
        }
    }

    fn assignment_action_label(
        &self,
        origin: crate::assigned_route::AssignmentOrigin,
        action: &RingActionId,
        context: RingShortcutContext,
        actions: Option<&[KeyAction]>,
        input: crate::assigned_route::AssignmentInput,
    ) -> String {
        if matches!(origin, crate::assigned_route::AssignmentOrigin::Legacy(_)) {
            return Self::ring_runtime_label_for_actions(context, action, actions);
        }
        let key = action
            .page_overview_key_action()
            .or_else(|| crate::assigned_route::row_key(action, origin.screen()));
        let executable = matches!(action, RingActionId::None)
            || actions.is_none_or(|a| key.is_some_and(|k| a.contains(&k)));
        let label = action.label_for_context(context);
        if let Err(reason) = crate::assigned_route::assigned_route(
            action,
            origin.screen(),
            input,
            &[origin.screen()],
        )
        .execution
        {
            return format!("無効: {label} ({})", reason.message());
        }
        if executable {
            label.to_owned()
        } else {
            format!("無効: {label}")
        }
    }
    fn assignment_guide_label(
        &self,
        screen: crate::keymap::OperationScreenId,
        slot: crate::assigned_route::AssignmentSlot<'_>,
        context: RingShortcutContext,
        actions: Option<&[KeyAction]>,
        opened: &[crate::keymap::OperationScreenId],
    ) -> String {
        let (origin, action) = self.resolve_input_origin(
            screen,
            slot,
            crate::assigned_route::screen_for_context(context),
            opened,
        );
        let input = match slot {
            crate::assigned_route::AssignmentSlot::Gesture(_) => {
                crate::assigned_route::AssignmentInput::Gesture
            }
            crate::assigned_route::AssignmentSlot::Ring(_) => {
                crate::assigned_route::AssignmentInput::Ring
            }
            crate::assigned_route::AssignmentSlot::Button(_) => {
                crate::assigned_route::AssignmentInput::MouseButton
            }
        };
        self.assignment_action_label(origin, &action, context, actions, input)
    }

    fn assignment_gesture_bindings(
        &self,
        screen: crate::keymap::OperationScreenId,
        context: RightDragContext,
        opened: &[crate::keymap::OperationScreenId],
    ) -> Vec<(
        crate::assigned_route::AssignmentOrigin,
        crate::ring_shortcut::MouseGestureBinding,
    )> {
        let mut bindings = Vec::new();
        if screen.is_added()
            && opened.contains(&screen)
            && let Some(assignments) = self.settings.ring_shortcuts.screens.get(screen.name())
        {
            bindings.extend(assignments.gestures.iter().cloned().map(|binding| {
                (
                    crate::assigned_route::AssignmentOrigin::Own(screen),
                    binding,
                )
            }));
        }
        let own_patterns: Vec<_> = bindings.iter().map(|(_, b)| b.pattern.clone()).collect();
        for binding in &self
            .settings
            .ring_shortcuts
            .mouse_gesture_profile(context)
            .bindings
        {
            if !own_patterns.contains(&binding.pattern) {
                bindings.push((
                    crate::assigned_route::AssignmentOrigin::Legacy(
                        crate::assigned_route::screen_for_right_drag(context),
                    ),
                    binding.clone(),
                ));
            }
        }
        bindings.sort_by(|(_, a), (_, b)| {
            crate::ring_shortcut::compare_mouse_gesture_patterns(&a.pattern, &b.pattern)
        });
        bindings
    }

    /// Shared gate for saved ring, gesture, mouse-button execution and runtime guide labels.
    pub(crate) fn page_overview_ring_action_executable(
        &self,
        context: RingShortcutContext,
        action: &RingActionId,
    ) -> bool {
        if context != RingShortcutContext::ImageFullscreen || self.page_overview.session().is_none()
        {
            return true;
        }
        action.is_executable_in_page_overview(&self.page_overview_executable_actions())
    }

    #[cfg(test)]
    fn ring_runtime_label(&self, context: RingShortcutContext, action: &RingActionId) -> String {
        let overview_actions = (context == RingShortcutContext::ImageFullscreen
            && self.page_overview.session().is_some())
        .then(|| self.page_overview_executable_actions());
        Self::ring_runtime_label_for_actions(context, action, overview_actions.as_deref())
    }

    fn ring_runtime_label_for_actions(
        context: RingShortcutContext,
        action: &RingActionId,
        overview_actions: Option<&[KeyAction]>,
    ) -> String {
        let label = action.label_for_context(context);
        if context != RingShortcutContext::ImageFullscreen
            || overview_actions.is_none_or(|actions| action.is_executable_in_page_overview(actions))
        {
            label.to_owned()
        } else {
            format!("無効: {label}")
        }
    }

    pub(crate) fn draw_gamepad_ring_overlay(
        &self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        surface: crate::app::ActionSurface,
    ) {
        if self.ring_picker.is_some() || !self.gamepad.state.west_ring_active() {
            return;
        }
        if self.dispatched_input_surface() != surface {
            return;
        }
        let context = self.ring_shortcut_context_for_surface(surface);
        let selected = self.gamepad.state.west_ring_direction();
        let painter = ui.painter();
        let center = full_rect.center();
        let radius = ring_guide_radius_for_rect(full_rect);
        let screen = self.assignment_screen(context);
        let actions = (screen == crate::keymap::OperationScreenId::PageOverview)
            .then(|| self.page_overview_executable_actions());
        let labels = RingDirection::all()
            .iter()
            .map(|&direction| {
                self.assignment_guide_label(
                    screen,
                    crate::assigned_route::AssignmentSlot::Ring(direction),
                    context,
                    actions.as_deref(),
                    crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
                )
            })
            .collect::<Vec<_>>();
        draw_ring_guide_donut(painter, center, radius, selected, |direction| {
            labels
                .get(direction.slot_index())
                .map(String::as_str)
                .unwrap_or("なし")
        });
    }

    /// いま入力を受け取るべき面。**配り先の判定もこれを使う** (`App::update` の
    /// gamepad routing)。
    ///
    /// AtRest の active context は root projection の `fullscreen_idx` にも
    /// `viewer_session_*` にも現れない。「ビューアが別ウィンドウで開いている」という
    /// 事実をここに含めないと、root pass では**常に** `MainWindow` と答える。
    /// 配り先だけが別の情報源 (`active_detached_context_is_at_rest`) を見ていたため、
    /// **前面がメインでも batch が別ウィンドウの context へ入り**、
    /// `handle_gamepad_direction_for_grid` が mount 中の bundle の `selected` を動かして
    /// いた (2026-08-29 レビュー R-02。`handle_gamepad_y_tap` のコメントは当時から
    /// 「前面 / last-touched がメインならメインを操作する」と書いてあった)。
    fn current_input_surface(&self) -> crate::app::ActionSurface {
        #[cfg(windows)]
        {
            // 第 1 引数は `viewer_session_is_detached_or_switching` が既に AtRest の
            // active context を含んでいる。足りないのは第 4 引数のほうで、root projection の
            // `fullscreen_idx` には別ウィンドウのビューアが現れない。
            return self.detached_window_manager.resolve_input_surface(
                self.viewer_session_is_detached_or_switching(),
                self.main_hwnd.and_then(|hwnd| u64::try_from(hwnd).ok()),
                foreground_app_hwnd(),
                self.fullscreen_idx.is_some() || self.active_detached_context_is_at_rest(),
            );
        }
        #[cfg(not(windows))]
        {
            if self.fullscreen_idx.is_some() {
                crate::app::ActionSurface::Viewer
            } else {
                crate::app::ActionSurface::MainWindow
            }
        }
    }

    /// gamepad の batch をどこへ配るか。**mount する前に一度だけ決める。**
    ///
    /// 決め手は [`Self::current_input_surface`] 1 つ。ここが別の事実を見ると、
    /// 「メイン宛と解決した操作が別ウィンドウの bundle を書き換える」という R-02 の
    /// 所有権割れが戻る。
    #[cfg(all(test, windows))]
    pub(crate) fn current_input_surface_for_test(&self) -> crate::app::ActionSurface {
        self.current_input_surface()
    }

    #[cfg(test)]
    pub(crate) fn note_viewer_input_surface_for_test(&mut self) {
        self.note_input_surface(crate::app::ActionSurface::Viewer);
    }

    #[cfg(windows)]
    pub(crate) fn gamepad_batch_goes_to_active_context(&self) -> bool {
        self.active_detached_context_is_at_rest()
            && self.current_input_surface() == crate::app::ActionSurface::Viewer
    }

    /// 直近に配った面。overlay の表示先はこれで決める。
    ///
    /// `current_input_surface` は呼んだ時点の projection で答えが変わるので、描画時に
    /// 呼び直すと窓ごとに違う結論になる。
    fn dispatched_input_surface(&self) -> crate::app::ActionSurface {
        #[cfg(windows)]
        {
            self.detached_window_manager.dispatched_input_surface()
        }
        #[cfg(not(windows))]
        {
            self.current_input_surface()
        }
    }

    fn note_input_surface(&mut self, surface: crate::app::ActionSurface) {
        #[cfg(windows)]
        self.detached_window_manager.note_input_surface(surface);
        #[cfg(not(windows))]
        let _ = surface;
    }

    fn gamepad_targets_viewer(&self) -> bool {
        self.fullscreen_idx.is_some()
            && self.current_input_surface() == crate::app::ActionSurface::Viewer
    }

    /// 十字キーの配り先。**決めるのはここだけ。** Y 修飾の有無で入口は 2 つあるが、
    /// どちらも同じ答えを使う。
    ///
    /// 呼ぶ側が mount 済みの context であることが前提 (`dispatch_gamepad_batch` の doc)。
    /// root projection のまま呼ぶと、別ウィンドウのビューアは `fullscreen_idx` に現れず
    /// `Grid` に落ちる。
    fn dpad_route(&self) -> DpadRoute {
        if !self.gamepad_targets_viewer() {
            return DpadRoute::Grid;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return DpadRoute::Grid;
        };
        if self.current_fullscreen_is_video(fs_idx) {
            DpadRoute::Video(fs_idx)
        } else {
            DpadRoute::Still(fs_idx)
        }
    }

    #[cfg(test)]
    pub(crate) fn dpad_route_for_test(&self) -> DpadRoute {
        self.dpad_route()
    }

    /// 十字キーの配り先を、**変わったときだけ** 1 行残す。
    ///
    /// この分岐は 4 つの述語の積で決まるのに、どれが外れても外から見える結果は
    /// 「何も起きない」か「別の面が動く」で、区別が付かない (§1.0f(b): 別ウィンドウで
    /// 動画を開いているとき十字キーでシークできない。静止画では動くので、配り先そのものは
    /// 届いている)。
    ///
    /// repeat が毎フレーム来るので同じ状況の連投は捨てるが、**捨てる条件は記録する値
    /// そのものの一致だけ**にしてある。調べたい信号 (面はどれか / 動画と見えているか) を
    /// 抑制条件に混ぜると、肝心のときだけ出力が消える。
    fn log_dpad_route_if_changed(&self, route: DpadRoute) {
        let surface = self.current_input_surface();
        let fs_idx = self.fullscreen_idx;
        let is_music = fs_idx.is_some_and(|idx| self.fs_music_view_active(idx));
        #[cfg(windows)]
        let at_rest = self.active_detached_context_is_at_rest();
        #[cfg(not(windows))]
        let at_rest = false;
        let detached = self.viewer_session_is_detached_or_switching();

        // 記録する値だけを畳んだ鍵。fs_idx は項目ごとに変わって連投になるので鍵に入れない
        // (値としては下の行に出す)。最上位ビットは「未記録 (0)」と「全部 false」の区別。
        let key = (matches!(route, DpadRoute::Grid) as u64)
            | ((fs_idx.is_some() as u64) << 1)
            | ((matches!(route, DpadRoute::Video(_)) as u64) << 2)
            | ((is_music as u64) << 3)
            | ((at_rest as u64) << 4)
            | ((detached as u64) << 5)
            | (((surface == crate::app::ActionSurface::Viewer) as u64) << 6)
            | (1 << 7);
        if LAST_LOGGED_DPAD_ROUTE.swap(key, std::sync::atomic::Ordering::Relaxed) == key {
            return;
        }
        crate::logger::log(format!(
            "[gamepad] dpad route: {route:?} surface={surface:?} fs_idx={fs_idx:?} \
             is_music={is_music} detached_context_at_rest={at_rest} \
             session_detached_or_switching={detached}"
        ));
    }

    pub(crate) fn ring_shortcut_context_for_surface(
        &self,
        surface: crate::app::ActionSurface,
    ) -> RingShortcutContext {
        let detached_dual_surface = self.viewer_session_is_detached_or_switching();
        let viewer_context = self.fullscreen_idx.map(|fs_idx| {
            if self.fullscreen_uses_video_ring_context(fs_idx) {
                RingShortcutContext::VideoFullscreen
            } else {
                RingShortcutContext::ImageFullscreen
            }
        });
        ring_shortcut_context_for_surface_state(surface, detached_dual_surface, viewer_context)
    }

    /// `surface_context` identifies which window is drawing: `Grid` for the main
    /// window's grid, or the active fullscreen context for the viewer window. With a
    /// detached viewer open, the main window and the viewer are two separate, live
    /// windows that share the single `mouse_ring_flick` state; only the window the
    /// ring belongs to should render it, otherwise the ring appears in both windows.
    pub(crate) fn draw_mouse_ring_flick_overlay(
        &self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        surface_context: RingShortcutContext,
    ) {
        let right_drag_context = match surface_context {
            RingShortcutContext::Grid => RightDragContext::Grid,
            RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
        };
        self.draw_right_drag_guide_overlay(
            ui,
            full_rect,
            RightDragOwner::Root,
            right_drag_context,
            RightDragGuideKind::Ring,
        );
    }

    pub(crate) fn current_right_drag_context(&self) -> RightDragContext {
        if self.is_overlay_edit_mode_active() {
            RightDragContext::EditMode
        } else if let Some(fs_idx) = self.fullscreen_idx {
            if self.fullscreen_uses_video_ring_context(fs_idx) {
                RightDragContext::VideoFullscreen
            } else {
                RightDragContext::ImageFullscreen
            }
        } else {
            RightDragContext::Grid
        }
    }

    pub(crate) fn draw_mouse_gesture_overlay(
        &self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        surface_context: RightDragContext,
    ) {
        self.draw_right_drag_guide_overlay(
            ui,
            full_rect,
            RightDragOwner::Root,
            surface_context,
            RightDragGuideKind::Gesture,
        );
    }

    fn draw_right_drag_guide_overlay(
        &self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        owner: RightDragOwner,
        surface_context: RightDragContext,
        kind: RightDragGuideKind,
    ) {
        let Some(guide) = self.right_drag_guide_for_owner(owner, surface_context) else {
            return;
        };
        if !matches!(
            (&guide, kind),
            (RightDragGuide::Gesture { .. }, RightDragGuideKind::Gesture)
                | (RightDragGuide::Ring { .. }, RightDragGuideKind::Ring)
        ) {
            return;
        }
        draw_right_drag_guide(ui.painter(), full_rect, &guide);
    }

    pub(crate) fn right_drag_guide_for_owner(
        &self,
        owner: RightDragOwner,
        surface_context: RightDragContext,
    ) -> Option<RightDragGuide> {
        let overview_actions = (surface_context == RightDragContext::ImageFullscreen
            && self.page_overview.session().is_some())
        .then(|| self.page_overview_executable_actions());
        self.right_drag_guide_for_owner_with_actions(
            owner,
            surface_context,
            overview_actions.as_deref(),
        )
    }

    pub(crate) fn right_drag_guide_for_owner_with_actions(
        &self,
        owner: RightDragOwner,
        surface_context: RightDragContext,
        overview_actions: Option<&[KeyAction]>,
    ) -> Option<RightDragGuide> {
        self.right_drag_guide_for_owner_with_actions_and_screens(
            owner,
            surface_context,
            overview_actions,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        )
    }

    pub(crate) fn right_drag_guide_for_owner_with_actions_and_screens(
        &self,
        owner: RightDragOwner,
        surface_context: RightDragContext,
        overview_actions: Option<&[KeyAction]>,
        opened: &[crate::keymap::OperationScreenId],
    ) -> Option<RightDragGuide> {
        if self.ring_picker.is_some() {
            return None;
        }
        let screen = if overview_actions.is_some() {
            crate::keymap::OperationScreenId::PageOverview
        } else {
            if surface_context == RightDragContext::EditMode {
                self.assignment_screen_for_owner(
                    owner,
                    crate::assigned_route::screen_for_right_drag(surface_context),
                )
                .unwrap_or(crate::assigned_route::screen_for_right_drag(
                    surface_context,
                ))
            } else {
                crate::assigned_route::screen_for_right_drag(surface_context)
            }
        };
        match self
            .settings
            .ring_shortcuts
            .right_drag_mode(surface_context)
        {
            RightDragMode::MouseGesture => {
                if !self.settings.ring_shortcuts.mouse_gesture_help_visible {
                    return None;
                }
                let gesture = self.mouse_gesture.as_ref()?;
                if gesture.owner != owner
                    || gesture.context != surface_context
                    || !gesture.guide_visible()
                {
                    return None;
                }
                let bindings = self.assignment_gesture_bindings(screen, surface_context, opened);
                let action_context = surface_context.gesture_action_context();
                Some(RightDragGuide::Gesture {
                    current_pattern: if gesture.pattern.is_empty() {
                        "-".to_string()
                    } else {
                        format_mouse_gesture_pattern(&gesture.pattern)
                    },
                    rows: bindings
                        .iter()
                        .map(|(origin, binding)| RightDragGuideRow {
                            label: format_mouse_gesture_pattern(&binding.pattern),
                            value: self.assignment_action_label(
                                *origin,
                                &binding.action,
                                action_context,
                                overview_actions,
                                crate::assigned_route::AssignmentInput::Gesture,
                            ),
                        })
                        .collect(),
                    selected_row: bindings
                        .iter()
                        .position(|(_, b)| b.pattern == gesture.pattern),
                    short_click_hint: if overview_actions.is_some() {
                        "短押し操作なし".to_string()
                    } else {
                        self.settings
                            .ring_shortcuts
                            .viewer_short_right_click_action(surface_context)
                            .map(|action| action.guide_hint())
                            .unwrap_or("短押しは従来操作")
                            .to_string()
                    },
                })
            }
            RightDragMode::RingShortcut => {
                let ring_context = surface_context.ring_context()?;
                if !self
                    .settings
                    .ring_shortcuts
                    .mouse_ring_enabled(ring_context)
                    || !self.settings.ring_shortcuts.mouse_ring_help_visible
                {
                    return None;
                }
                let flick = self.mouse_ring_flick.as_ref()?;
                if flick.owner != owner || flick.context != ring_context || !flick.guide_visible() {
                    return None;
                }
                Some(RightDragGuide::Ring {
                    center: flick.start_pos,
                    selected: mouse_flick_direction(flick),
                    slot_labels: (0..crate::ring_shortcut::RING_SHORTCUT_SLOT_COUNT)
                        .map(|slot_index| {
                            self.assignment_guide_label(
                                screen,
                                crate::assigned_route::AssignmentSlot::Ring(
                                    RingDirection::all()[slot_index],
                                ),
                                ring_context,
                                overview_actions,
                                opened,
                            )
                        })
                        .collect(),
                })
            }
            RightDragMode::Disabled | RightDragMode::Unknown(_) => None,
        }
    }
    pub(crate) fn start_mouse_ring_flick(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RingShortcutContext,
        pos: egui::Pos2,
        grid_target_idx: Option<usize>,
    ) {
        if !self.settings.ring_shortcuts.mouse_ring_enabled(context) || self.ring_picker.is_some() {
            return;
        }
        if self.mouse_ring_flick.is_some() || self.mouse_gesture.is_some() {
            return;
        }
        self.mouse_ring_flick = Some(MouseFlickState::new(owner, context, Instant::now(), pos));
        self.mouse_ring_grid_target_idx = grid_target_idx;
        self.mouse_ring_suppress_context_menu_once = false;
        self.sync_native_video_ring_guide_overlay_for_context(ctx, context);
        request_ring_overlay_repaint_after(ctx, mouse_flick_guide_delay());
    }

    #[cfg(test)]
    pub(crate) fn update_mouse_ring_flick(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RingShortcutContext,
    ) -> MouseFlickOutcome {
        let Some(existing) = self.mouse_ring_flick.as_ref() else {
            return MouseFlickOutcome::None;
        };
        if existing.owner != owner || existing.context != context {
            // A per-surface updater must not cancel another surface's live flick. In ON
            // detached mode the root grid pass runs every frame with `context=Grid` while
            // the active detached viewer owns an ImageFullscreen flick. The root App state
            // has the viewer bundle swapped out during that pass, so deriving "current"
            // context here misclassifies the detached flick as stale and destroys it
            // before release. Ownership cleanup happens at surface close/park boundaries.
            return MouseFlickOutcome::None;
        }

        let events = ctx.input(|input| input.pointer.button_events().collect::<Vec<_>>());
        let mut outcome = MouseFlickOutcome::None;
        for event in events {
            match event {
                egui::PointerButtonEvent::Pressed {
                    button: egui::PointerButton::Primary,
                    ..
                }
                | egui::PointerButtonEvent::Released {
                    button: egui::PointerButton::Secondary,
                    pos: None,
                } => {
                    self.cancel_right_drag_for_owner(owner);
                    self.clear_native_video_ring_guide_overlay(ctx);
                }
                egui::PointerButtonEvent::Pressed {
                    button: egui::PointerButton::Secondary,
                    pos,
                } => {
                    self.start_mouse_ring_flick(ctx, owner, context, pos, None);
                }
                egui::PointerButtonEvent::Released {
                    button: egui::PointerButton::Secondary,
                    pos: Some(pos),
                } => {
                    let recognition =
                        self.update_mouse_ring_flick_at(ctx, owner, context, pos, false, true);
                    let next = self
                        .dispatch_right_drag_recognition(ctx, owner, recognition)
                        .outcome;
                    if next != MouseFlickOutcome::None {
                        outcome = next;
                    }
                }
                _ => {}
            }
        }
        let Some(flick) = self
            .mouse_ring_flick
            .as_ref()
            .filter(|flick| flick.owner == owner && flick.context == context)
        else {
            return outcome;
        };
        let (secondary_down, pointer_pos) = ctx.input(|input| {
            (
                input.pointer.secondary_down(),
                input.pointer.interact_pos().unwrap_or(flick.current_pos),
            )
        });
        let recognition = self.update_mouse_ring_flick_at(
            ctx,
            owner,
            context,
            pointer_pos,
            secondary_down,
            false,
        );
        let next = self
            .dispatch_right_drag_recognition(ctx, owner, recognition)
            .outcome;
        if next == MouseFlickOutcome::None {
            outcome
        } else {
            next
        }
    }

    pub(crate) fn update_native_mouse_ring_flick(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RingShortcutContext,
        pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
    ) -> MouseFlickDispatchOutcome {
        let recognition = self.update_mouse_ring_flick_at(
            ctx,
            owner,
            context,
            pos,
            secondary_down,
            secondary_released,
        );
        self.dispatch_right_drag_recognition(ctx, owner, recognition)
    }

    pub(crate) fn update_mouse_ring_flick_with_pos(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RingShortcutContext,
        pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
    ) -> MouseFlickDispatchOutcome {
        let recognition = self.update_mouse_ring_flick_at(
            ctx,
            owner,
            context,
            pos,
            secondary_down,
            secondary_released,
        );
        self.dispatch_right_drag_recognition(ctx, owner, recognition)
    }

    pub(crate) fn recognize_mouse_ring_flick_with_pos(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RingShortcutContext,
        pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
    ) -> RightDragRecognition {
        self.update_mouse_ring_flick_at(
            ctx,
            owner,
            context,
            pos,
            secondary_down,
            secondary_released,
        )
    }

    fn update_mouse_ring_flick_at(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RingShortcutContext,
        pointer_pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
    ) -> RightDragRecognition {
        let (moved, elapsed, armed, direction) = {
            let Some(flick) = self.mouse_ring_flick.as_mut() else {
                return RightDragRecognition::outcome(MouseFlickOutcome::None);
            };
            // The flick belongs to another surface (e.g. the detached viewer's per-frame
            // update runs with `secondary_down=false` while the user is right-dragging the
            // main window's grid). Leave it alone — otherwise the `!secondary_down` branch
            // below would cancel the other window's live flick.
            if flick.owner != owner || flick.context != context {
                return RightDragRecognition::outcome(MouseFlickOutcome::None);
            }
            flick.current_pos = pointer_pos;
            if flick.moved() >= MOUSE_FLICK_MOVE_THRESHOLD_PX {
                flick.armed = true;
            }
            (
                flick.moved(),
                flick.elapsed(),
                flick.armed,
                mouse_flick_direction(flick),
            )
        };

        if secondary_released {
            let long_press = elapsed >= mouse_flick_menu_delay();
            let ring_visible = armed || long_press;
            self.mouse_ring_flick = None;
            self.clear_native_video_ring_guide_overlay(ctx);
            if let Some(direction) = direction {
                self.mouse_ring_grid_target_idx = None;
                self.mouse_ring_suppress_context_menu_once = true;
                request_ring_overlay_repaint(ctx);
                return RightDragRecognition::command(
                    self.right_drag_ring_command_for_owner_with_screens(
                        owner,
                        context,
                        direction,
                        "mouse-flick",
                        crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
                    ),
                );
            }
            if moved < MOUSE_FLICK_MOVE_THRESHOLD_PX {
                self.mouse_ring_suppress_context_menu_once = true;
                request_ring_overlay_repaint(ctx);
                return RightDragRecognition::outcome(if long_press {
                    self.mouse_ring_grid_target_idx = None;
                    MouseFlickOutcome::Cancelled
                } else {
                    MouseFlickOutcome::ShortTap
                });
            }
            if ring_visible {
                self.mouse_ring_grid_target_idx = None;
                self.mouse_ring_suppress_context_menu_once = true;
                request_ring_overlay_repaint(ctx);
                return RightDragRecognition::outcome(MouseFlickOutcome::Cancelled);
            }
            self.mouse_ring_grid_target_idx = None;
            request_ring_overlay_repaint(ctx);
            return RightDragRecognition::outcome(MouseFlickOutcome::None);
        }

        if !secondary_down {
            self.cancel_mouse_ring_flick();
            self.clear_native_video_ring_guide_overlay(ctx);
            return RightDragRecognition::outcome(MouseFlickOutcome::None);
        }

        if !armed && moved < MOUSE_FLICK_NEUTRAL_RADIUS_PX && elapsed >= mouse_flick_menu_delay() {
            self.sync_native_video_ring_guide_overlay_for_context(ctx, context);
            self.request_mouse_ring_flick_repaint(ctx);
            return RightDragRecognition::outcome(MouseFlickOutcome::None);
        }

        self.sync_native_video_ring_guide_overlay_for_context(ctx, context);
        self.request_mouse_ring_flick_repaint(ctx);
        RightDragRecognition::outcome(MouseFlickOutcome::None)
    }

    pub(crate) fn start_mouse_gesture(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RightDragContext,
        pos: egui::Pos2,
        grid_target_idx: Option<usize>,
    ) {
        if self.settings.ring_shortcuts.right_drag_mode(context) != RightDragMode::MouseGesture
            || self.ring_picker.is_some()
            || self.mouse_gesture.is_some()
            || self.mouse_ring_flick.is_some()
        {
            return;
        }
        self.mouse_gesture = Some(MouseGestureState::new(owner, context, Instant::now(), pos));
        self.mouse_gesture_grid_target_idx = grid_target_idx;
        self.mouse_ring_suppress_context_menu_once = false;
        if context == RightDragContext::VideoFullscreen {
            self.sync_native_video_mouse_gesture_overlay(ctx);
        }
        request_ring_overlay_repaint_after(ctx, mouse_flick_guide_delay());
    }

    #[cfg(test)]
    pub(crate) fn update_mouse_gesture(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RightDragContext,
    ) -> MouseFlickOutcome {
        let Some(existing) = self.mouse_gesture.as_ref() else {
            return MouseFlickOutcome::None;
        };
        if existing.owner != owner || existing.context != context {
            // See `update_mouse_ring_flick`: a root/grid pass is not the owner of a
            // fullscreen or detached gesture, so it must leave the other surface's gesture
            // alive until that surface updates or closes.
            return MouseFlickOutcome::None;
        }
        let events = ctx.input(|input| input.pointer.button_events().collect::<Vec<_>>());
        let mut outcome = MouseFlickOutcome::None;
        for event in events {
            match event {
                egui::PointerButtonEvent::Pressed {
                    button: egui::PointerButton::Primary,
                    ..
                }
                | egui::PointerButtonEvent::Released {
                    button: egui::PointerButton::Secondary,
                    pos: None,
                } => {
                    self.cancel_right_drag_for_owner(owner);
                    self.clear_native_video_mouse_gesture_overlay(ctx);
                }
                egui::PointerButtonEvent::Pressed {
                    button: egui::PointerButton::Secondary,
                    pos,
                } => {
                    self.start_mouse_gesture(ctx, owner, context, pos, None);
                }
                egui::PointerButtonEvent::Released {
                    button: egui::PointerButton::Secondary,
                    pos: Some(pos),
                } => {
                    let next = self
                        .update_mouse_gesture_with_pos(ctx, owner, context, pos, false, true)
                        .outcome;
                    if next != MouseFlickOutcome::None {
                        outcome = next;
                    }
                }
                _ => {}
            }
        }
        let Some(gesture) = self
            .mouse_gesture
            .as_ref()
            .filter(|gesture| gesture.owner == owner && gesture.context == context)
        else {
            return outcome;
        };
        let (secondary_down, pointer_pos) = ctx.input(|input| {
            (
                input.pointer.secondary_down(),
                input.pointer.interact_pos().unwrap_or(gesture.current_pos),
            )
        });
        let next = self
            .update_mouse_gesture_with_pos(ctx, owner, context, pointer_pos, secondary_down, false)
            .outcome;
        if next == MouseFlickOutcome::None {
            outcome
        } else {
            next
        }
    }

    pub(crate) fn update_native_mouse_gesture(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RightDragContext,
        pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
    ) -> MouseFlickDispatchOutcome {
        let recognition = self.recognize_mouse_gesture_with_pos(
            ctx,
            owner,
            context,
            pos,
            secondary_down,
            secondary_released,
        );
        self.dispatch_right_drag_recognition(ctx, owner, recognition)
    }

    pub(crate) fn update_mouse_gesture_with_pos(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RightDragContext,
        pointer_pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
    ) -> MouseFlickDispatchOutcome {
        let recognition = self.recognize_mouse_gesture_with_pos(
            ctx,
            owner,
            context,
            pointer_pos,
            secondary_down,
            secondary_released,
        );
        self.dispatch_right_drag_recognition(ctx, owner, recognition)
    }

    pub(crate) fn recognize_mouse_gesture_with_pos(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RightDragContext,
        pointer_pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
    ) -> RightDragRecognition {
        self.recognize_mouse_gesture_with_pos_and_screens(
            ctx,
            owner,
            context,
            pointer_pos,
            secondary_down,
            secondary_released,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        )
    }

    pub(crate) fn recognize_mouse_gesture_with_pos_and_screens(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        context: RightDragContext,
        pointer_pos: egui::Pos2,
        secondary_down: bool,
        secondary_released: bool,
        opened: &[crate::keymap::OperationScreenId],
    ) -> RightDragRecognition {
        let (moved, elapsed, pattern, armed) = {
            let Some(gesture) = self.mouse_gesture.as_mut() else {
                return RightDragRecognition::outcome(MouseFlickOutcome::None);
            };
            if gesture.owner != owner || gesture.context != context {
                return RightDragRecognition::outcome(MouseFlickOutcome::None);
            }
            gesture.current_pos = pointer_pos;
            let step_delta = pointer_pos - gesture.last_step_pos;
            if step_delta.length() >= MOUSE_GESTURE_STEP_THRESHOLD_PX {
                if let Some(direction) = mouse_gesture_direction_from_delta(step_delta) {
                    if gesture.pattern.last().copied() != Some(direction)
                        && gesture.pattern.len() < crate::ring_shortcut::MOUSE_GESTURE_MAX_STROKES
                    {
                        gesture.pattern.push(direction);
                        gesture.armed = true;
                    }
                    gesture.last_step_pos = pointer_pos;
                }
            }
            (
                gesture.moved(),
                gesture.elapsed(),
                gesture.pattern.clone(),
                gesture.armed,
            )
        };

        if secondary_released {
            self.mouse_gesture = None;
            if context == RightDragContext::VideoFullscreen {
                self.clear_native_video_mouse_gesture_overlay(ctx);
            }
            if !pattern.is_empty() {
                self.mouse_gesture_grid_target_idx = None;
                self.mouse_ring_suppress_context_menu_once = true;
                request_ring_overlay_repaint(ctx);
                return RightDragRecognition::command(
                    self.right_drag_mouse_gesture_command_for_owner_with_screens(
                        owner, context, &pattern, opened,
                    ),
                );
            }
            if moved < MOUSE_FLICK_MOVE_THRESHOLD_PX {
                self.mouse_ring_suppress_context_menu_once = true;
                request_ring_overlay_repaint(ctx);
                return RightDragRecognition::outcome(if elapsed >= mouse_flick_menu_delay() {
                    self.mouse_gesture_grid_target_idx = None;
                    MouseFlickOutcome::Cancelled
                } else {
                    MouseFlickOutcome::ShortTap
                });
            }
            if armed || elapsed >= mouse_flick_menu_delay() {
                self.mouse_gesture_grid_target_idx = None;
                self.mouse_ring_suppress_context_menu_once = true;
                request_ring_overlay_repaint(ctx);
                return RightDragRecognition::outcome(MouseFlickOutcome::Cancelled);
            }
            self.mouse_gesture_grid_target_idx = None;
            request_ring_overlay_repaint(ctx);
            return RightDragRecognition::outcome(MouseFlickOutcome::None);
        }

        if !secondary_down {
            self.cancel_mouse_gesture();
            if context == RightDragContext::VideoFullscreen {
                self.clear_native_video_mouse_gesture_overlay(ctx);
            }
            return RightDragRecognition::outcome(MouseFlickOutcome::None);
        }
        if context == RightDragContext::VideoFullscreen {
            self.sync_native_video_mouse_gesture_overlay(ctx);
        }
        self.request_mouse_gesture_repaint(ctx);
        RightDragRecognition::outcome(MouseFlickOutcome::None)
    }

    pub(crate) fn cancel_mouse_gesture(&mut self) {
        self.mouse_gesture = None;
        self.mouse_gesture_grid_target_idx = None;
    }

    /// Cancels the right-drag reducer owned by `owner` on a primary-button press.
    ///
    /// This is only the fixed input trigger. The existing ring/gesture cancel
    /// methods remain the cancellation mechanism and continue to own cleanup.
    pub(crate) fn cancel_mouse_right_drag_on_primary_press(
        &mut self,
        owner: RightDragOwner,
        primary_pressed: bool,
    ) -> bool {
        if !primary_pressed
            || (!self
                .mouse_ring_flick
                .as_ref()
                .is_some_and(|flick| flick.owner == owner)
                && !self
                    .mouse_gesture
                    .as_ref()
                    .is_some_and(|gesture| gesture.owner == owner))
        {
            return false;
        }

        // The still-held secondary button will release after this cancellation.
        // Keep that release from becoming the ordinary short right-click path.
        self.mouse_ring_suppress_context_menu_once = true;
        self.cancel_mouse_ring_flick();
        self.cancel_mouse_gesture();
        true
    }

    pub(crate) fn cancel_right_drag_for_owner(&mut self, owner: RightDragOwner) -> bool {
        let mut cancelled = false;
        if self
            .mouse_ring_flick
            .as_ref()
            .is_some_and(|flick| flick.owner == owner)
        {
            self.mouse_ring_flick = None;
            self.mouse_ring_grid_target_idx = None;
            cancelled = true;
        }
        if self
            .mouse_gesture
            .as_ref()
            .is_some_and(|gesture| gesture.owner == owner)
        {
            self.mouse_gesture = None;
            self.mouse_gesture_grid_target_idx = None;
            cancelled = true;
        }
        cancelled
    }

    pub(crate) fn right_drag_pointer_pos(&self, owner: RightDragOwner) -> Option<egui::Pos2> {
        self.mouse_ring_flick
            .as_ref()
            .filter(|flick| flick.owner == owner)
            .map(|flick| flick.current_pos)
            .or_else(|| {
                self.mouse_gesture
                    .as_ref()
                    .filter(|gesture| gesture.owner == owner)
                    .map(|gesture| gesture.current_pos)
            })
    }

    /// Whether an owner currently has a right-drag reducer for this surface.
    ///
    /// This is intentionally derived only from the typed gesture/ring state. In particular,
    /// parked native-video input never uses an elapsed-time grace window to keep mouse moves
    /// alive after the owning reducer has ended.
    pub(crate) fn right_drag_in_progress_for_owner(
        &self,
        owner: RightDragOwner,
        surface_context: RightDragContext,
    ) -> bool {
        self.mouse_gesture
            .as_ref()
            .is_some_and(|gesture| gesture.owner == owner && gesture.context == surface_context)
            || surface_context.ring_context().is_some_and(|ring_context| {
                self.mouse_ring_flick
                    .as_ref()
                    .is_some_and(|flick| flick.owner == owner && flick.context == ring_context)
            })
    }

    #[cfg(windows)]
    pub(crate) fn request_detached_right_drag_guide_repaint(
        &self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        viewport_id: egui::ViewportId,
    ) -> bool {
        let next_repaint = if let Some(flick) = self
            .mouse_ring_flick
            .as_ref()
            .filter(|flick| flick.owner == owner)
        {
            let elapsed = flick.elapsed();
            if elapsed < mouse_flick_guide_delay() {
                Some(mouse_flick_guide_delay() - elapsed)
            } else if !flick.armed && elapsed < mouse_flick_menu_delay() {
                Some(mouse_flick_menu_delay() - elapsed)
            } else if flick.armed {
                Some(GAMEPAD_REPAINT_INTERVAL)
            } else {
                None
            }
        } else if let Some(gesture) = self
            .mouse_gesture
            .as_ref()
            .filter(|gesture| gesture.owner == owner)
        {
            let elapsed = gesture.elapsed();
            if elapsed < mouse_flick_guide_delay() {
                Some(mouse_flick_guide_delay() - elapsed)
            } else if !gesture.armed && elapsed < mouse_flick_menu_delay() {
                Some(mouse_flick_menu_delay() - elapsed)
            } else {
                Some(GAMEPAD_REPAINT_INTERVAL)
            }
        } else {
            return false;
        };
        ctx.request_repaint_of(viewport_id);
        if let Some(duration) = next_repaint {
            ctx.request_repaint_after_for(duration, viewport_id);
        }
        true
    }

    fn request_mouse_gesture_repaint(&self, ctx: &egui::Context) {
        let Some(gesture) = self.mouse_gesture.as_ref() else {
            return;
        };
        let elapsed = gesture.elapsed();
        if elapsed < mouse_flick_guide_delay() {
            request_ring_overlay_repaint_after(ctx, mouse_flick_guide_delay() - elapsed);
        } else if !gesture.armed && elapsed < mouse_flick_menu_delay() {
            request_ring_overlay_repaint_after(ctx, mouse_flick_menu_delay() - elapsed);
        } else {
            request_ring_overlay_repaint_after(ctx, GAMEPAD_REPAINT_INTERVAL);
        }
    }

    #[cfg(test)]
    pub(crate) fn trigger_mouse_gesture_action(
        &mut self,
        ctx: &egui::Context,
        context: RightDragContext,
        pattern: &[MouseGestureDirection],
    ) -> Option<AddressBarNav> {
        let command = self.right_drag_mouse_gesture_command(context, pattern);
        self.execute_right_drag_command(ctx, command).navigation
    }

    #[cfg(test)]
    fn right_drag_mouse_gesture_command(
        &self,
        context: RightDragContext,
        pattern: &[MouseGestureDirection],
    ) -> RightDragCommand {
        self.right_drag_mouse_gesture_command_with_screens(
            context,
            pattern,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        )
    }
    #[cfg(test)]
    pub(crate) fn right_drag_mouse_gesture_command_with_screens(
        &self,
        context: RightDragContext,
        pattern: &[MouseGestureDirection],
        opened: &[crate::keymap::OperationScreenId],
    ) -> RightDragCommand {
        self.right_drag_mouse_gesture_command_for_owner_with_screens(
            RightDragOwner::Root,
            context,
            pattern,
            opened,
        )
    }
    pub(crate) fn right_drag_mouse_gesture_command_for_owner_with_screens(
        &self,
        owner: RightDragOwner,
        context: RightDragContext,
        pattern: &[MouseGestureDirection],
        opened: &[crate::keymap::OperationScreenId],
    ) -> RightDragCommand {
        let legacy = crate::assigned_route::screen_for_right_drag(context);
        let screen = self
            .assignment_screen_for_owner(owner, legacy)
            .unwrap_or(legacy);
        let (origin, action) = self.resolve_input_origin(
            screen,
            crate::assigned_route::AssignmentSlot::Gesture(pattern),
            legacy,
            opened,
        );
        RightDragCommand::MouseGesture {
            context,
            origin,
            action,
            pattern_label: format_mouse_gesture_pattern(pattern),
            show_result_toast: self
                .settings
                .ring_shortcuts
                .mouse_gesture_result_toast_visible,
        }
    }

    fn dispatch_right_drag_recognition(
        &mut self,
        ctx: &egui::Context,
        owner: RightDragOwner,
        recognition: RightDragRecognition,
    ) -> MouseFlickDispatchOutcome {
        let outcome = recognition.outcome;
        let mut close_results = super::ViewerCloseResults::default();
        if let Some(command) = recognition.command {
            match owner {
                RightDragOwner::Root => {
                    let result = self.execute_right_drag_command(ctx, command);
                    close_results.merge(result.close_results);
                    if let Some(nav) = result.navigation {
                        self.mouse_ring_nav = Some(Box::new(nav));
                    }
                }
                RightDragOwner::DetachedWindow(window_id) => {
                    #[cfg(windows)]
                    self.queue_recognized_detached_right_drag_command(
                        window_id,
                        command,
                        "passive_right_drag_recognized",
                    );
                    #[cfg(not(windows))]
                    let _ = (window_id, command);
                }
            }
        }
        MouseFlickDispatchOutcome {
            outcome,
            close_results,
        }
    }

    pub(crate) fn execute_right_drag_command(
        &mut self,
        ctx: &egui::Context,
        command: RightDragCommand,
    ) -> RingActionOutcome {
        // This entry cannot return a drawing request; resolved Key inputs finish here.
        let phase = if matches!(
            &command,
            RightDragCommand::RingShortcut {
                action: RingActionId::Key(_),
                ..
            } | RightDragCommand::MouseGesture {
                action: RingActionId::Key(_),
                ..
            }
        ) {
            RingScriptPhase::BeforeRender
        } else {
            RingScriptPhase::DrawOwned
        };
        let mut result = RingActionOutcome::default();
        result.navigation = self.execute_right_drag_command_in_phase(
            ctx,
            command,
            phase,
            &mut None,
            &mut result.close_results,
        );
        result
    }

    /// The render owner executes viewer scripts only after its final UI has closed.
    pub(crate) fn execute_right_drag_command_for_fullscreen_render(
        &mut self,
        ctx: &egui::Context,
        command: RightDragCommand,
    ) -> (
        RingActionOutcome,
        Option<crate::ui_fullscreen::FsScriptRequest>,
    ) {
        let mut slot = None;
        let mut result = RingActionOutcome::default();
        result.navigation = self.execute_right_drag_command_in_phase(
            ctx,
            command,
            RingScriptPhase::DrawOwned,
            &mut slot,
            &mut result.close_results,
        );
        (result, slot)
    }

    pub(crate) fn execute_right_drag_command_before_fullscreen_render(
        &mut self,
        ctx: &egui::Context,
        command: RightDragCommand,
    ) -> RingActionOutcome {
        let mut result = RingActionOutcome::default();
        result.navigation = self.execute_right_drag_command_in_phase(
            ctx,
            command,
            RingScriptPhase::BeforeRender,
            &mut None,
            &mut result.close_results,
        );
        result
    }

    fn apply_own_assigned_input(
        &mut self,
        ctx: &egui::Context,
        screen: crate::keymap::OperationScreenId,
        action: RingActionId,
        source: &'static str,
        repeat: bool,
        phase: RingScriptPhase,
        close_results: &mut super::ViewerCloseResults,
    ) -> (Option<AddressBarNav>, bool) {
        if matches!(action, RingActionId::None) {
            return (None, false);
        }
        let key = if screen == crate::keymap::OperationScreenId::PageOverview {
            action
                .page_overview_key_action()
                .or_else(|| crate::assigned_route::row_key(&action, screen))
        } else {
            crate::assigned_route::row_key(&action, screen)
        };
        if let Some(key) = key {
            let press = self.assigned_press(
                ctx,
                screen,
                key,
                self.gamepad_operation_for_navigation(ctx),
                repeat,
                source,
            );
            match self.run_assigned_action(ctx, press, phase) {
                super::assigned_action::AssignedOutcome::Executed {
                    navigation,
                    close_results: closed,
                } => {
                    close_results.merge(closed);
                    return (navigation, true);
                }
                super::assigned_action::AssignedOutcome::Rejected(reason) => crate::logger::log(
                    format!("Assigned action rejected: {}: {reason}", key.ini_name()),
                ),
                super::assigned_action::AssignedOutcome::Fullscreen { .. } => {}
            }
            return (None, false);
        }
        (
            self.apply_ring_action_in_phase(
                ctx,
                crate::assigned_route::legacy_context(screen),
                action,
                source,
                phase,
                close_results,
                repeat,
            ),
            true,
        )
    }

    fn execute_right_drag_command_in_phase(
        &mut self,
        ctx: &egui::Context,
        command: RightDragCommand,
        phase: RingScriptPhase,
        script_slot: &mut Option<crate::ui_fullscreen::FsScriptRequest>,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        match command {
            RightDragCommand::RingShortcut {
                context,
                origin,
                action,
                direction,
                source,
            } => {
                if !self.own_assignment_is_current(origin) {
                    return None;
                }
                if !Self::origin_action_allowed(
                    origin,
                    &action,
                    crate::assigned_route::AssignmentInput::Ring,
                ) {
                    crate::logger::log(format!(
                        "ring shortcut ignored invalid action={} context={context:?}",
                        action.as_str()
                    ));
                    return None;
                }
                if matches!(action, RingActionId::None) {
                    self.show_feedback_toast(format!("[{}: なし]", direction.label()));
                    return None;
                }
                if let crate::assigned_route::AssignmentOrigin::Own(screen) = origin {
                    return self
                        .apply_own_assigned_input(
                            ctx,
                            screen,
                            action,
                            source,
                            false,
                            phase,
                            close_results,
                        )
                        .0;
                }
                self.apply_right_drag_action_in_phase(
                    ctx,
                    context,
                    action,
                    source,
                    phase,
                    script_slot,
                    close_results,
                )
            }
            RightDragCommand::MouseGesture {
                context,
                origin,
                action,
                pattern_label,
                show_result_toast,
            } => {
                if !self.own_assignment_is_current(origin) {
                    return None;
                }
                let action_context = context.gesture_action_context();
                if !Self::origin_action_allowed(
                    origin,
                    &action,
                    crate::assigned_route::AssignmentInput::Gesture,
                ) {
                    if show_result_toast
                        && matches!(origin, crate::assigned_route::AssignmentOrigin::Own(_))
                    {
                        self.show_feedback_toast(format!(
                            "[Gesture: {pattern_label} {}]",
                            self.assignment_action_label(
                                origin,
                                &action,
                                action_context,
                                None,
                                crate::assigned_route::AssignmentInput::Gesture
                            )
                        ));
                    }
                    crate::logger::log(format!(
                        "mouse gesture ignored invalid action={} context={context:?}",
                        action.as_str()
                    ));
                    return None;
                }
                if matches!(action, RingActionId::None) {
                    if show_result_toast {
                        self.show_feedback_toast(format!("[Gesture: {pattern_label} なし]"));
                    }
                    return None;
                }
                if show_result_toast {
                    self.show_feedback_toast(format!(
                        "[Gesture: {pattern_label} {}]",
                        self.assignment_action_label(
                            origin,
                            &action,
                            action_context,
                            (self.page_overview.session().is_some())
                                .then(|| self.page_overview_executable_actions())
                                .as_deref(),
                            crate::assigned_route::AssignmentInput::Gesture
                        )
                    ));
                }
                if let crate::assigned_route::AssignmentOrigin::Own(screen) = origin {
                    return self
                        .apply_own_assigned_input(
                            ctx,
                            screen,
                            action,
                            "mouse-gesture",
                            false,
                            phase,
                            close_results,
                        )
                        .0;
                }
                self.apply_right_drag_action_in_phase(
                    ctx,
                    action_context,
                    action,
                    "mouse-gesture",
                    phase,
                    script_slot,
                    close_results,
                )
            }
            RightDragCommand::ViewerShortRightClick { context, pos } => {
                if self.page_overview.session().is_some() {
                    return None;
                }
                let Some(fs_idx) = self.fullscreen_idx else {
                    crate::logger::log(
                        "passive right-drag short click dropped: fullscreen_idx_missing",
                    );
                    return None;
                };
                // Enabled ring/gesture modes preserve the existing configurable short-click
                // action, but only after the passive window has become active and is mounted.
                if self.apply_viewer_short_right_click_action(context, Some(fs_idx), pos) {
                    close_results.merge(self.handle_fs_navigation(
                        ctx,
                        true,
                        false,
                        None,
                        None,
                        None,
                        crate::ui_fullscreen::FsPageNav::None,
                        None,
                        fs_idx,
                    ));
                }
                None
            }
        }
    }
    pub(crate) fn mouse_ring_context_menu_suppressed(&self, ctx: &egui::Context) -> bool {
        if self.mouse_ring_suppress_context_menu_once {
            return true;
        }
        if let Some(flick) = self.mouse_ring_flick.as_ref() {
            if flick.owner != RightDragOwner::Root
                || !self
                    .settings
                    .ring_shortcuts
                    .mouse_ring_enabled(flick.context)
            {
                return false;
            }
            // A stationary long press reaches `secondary_clicked()` on release before the
            // per-surface updater classifies it as Cancelled.  Once the guide delay elapsed,
            // the right press belongs to the ring even when it never crossed the move threshold.
            return ctx.input(|i| {
                right_drag_press_suppresses_context_menu(
                    flick.start_pos,
                    flick.guide_visible(),
                    i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
                )
            });
        }
        if let Some(gesture) = self.mouse_gesture.as_ref() {
            if gesture.owner != RightDragOwner::Root
                || self
                    .settings
                    .ring_shortcuts
                    .right_drag_mode(gesture.context)
                    != RightDragMode::MouseGesture
            {
                return false;
            }
            // Keep the same ownership rule as the ring path: a gesture long press must not
            // fall through to the grid context menu merely because no direction was entered.
            return ctx.input(|i| {
                right_drag_press_suppresses_context_menu(
                    gesture.start_pos,
                    gesture.guide_visible(),
                    i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
                )
            });
        }
        false
    }

    pub(crate) fn clear_mouse_ring_context_menu_suppression_if_idle(
        &mut self,
        ctx: &egui::Context,
    ) {
        let idle = ctx.input(|i| !i.pointer.secondary_down() && !i.pointer.secondary_released());
        if idle {
            self.mouse_ring_suppress_context_menu_once = false;
        }
    }

    pub(crate) fn cancel_mouse_ring_flick(&mut self) {
        self.mouse_ring_flick = None;
        self.mouse_ring_grid_target_idx = None;
        self.cancel_mouse_gesture();
    }

    pub(crate) fn request_mouse_ring_flick_repaint(&self, ctx: &egui::Context) {
        let Some(flick) = self.mouse_ring_flick.as_ref() else {
            return;
        };
        let elapsed = flick.elapsed();
        if elapsed < mouse_flick_guide_delay() {
            request_ring_overlay_repaint_after(ctx, mouse_flick_guide_delay() - elapsed);
        } else if !flick.armed && elapsed < mouse_flick_menu_delay() {
            request_ring_overlay_repaint_after(ctx, mouse_flick_menu_delay() - elapsed);
        } else if flick.armed {
            request_ring_overlay_repaint_after(ctx, GAMEPAD_REPAINT_INTERVAL);
        }
    }

    pub(crate) fn draw_gamepad_picker_overlay(
        &self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        surface: crate::app::ActionSurface,
    ) {
        let Some(picker) = self.ring_picker.as_ref() else {
            return;
        };
        if self.ring_shortcut_context_for_surface(surface) != picker.context {
            return;
        }
        let painter = ui.painter();
        painter.rect_filled(full_rect, 0.0, egui::Color32::from_black_alpha(120));

        let rows = picker_rows_for_context(picker.context)
            .iter()
            .map(|&row| (row.label().to_string(), self.picker_value_text(picker, row)))
            .collect::<Vec<_>>();
        let drill_items = picker
            .drill
            .map(|list| self.picker_list_items(picker, list));
        let drill = picker
            .drill
            .zip(drill_items.as_deref())
            .map(|(list, items)| (self.picker_list_title(list), items, list.selected));
        draw_gamepad_ring_picker_overlay_layout(
            ui.ctx(),
            full_rect,
            &format!("ピッカー / {}", picker.context.label()),
            &rows,
            picker.current_row(),
            drill,
            picker_restricted_upscale_index(picker, self.settings.ai_feature_mode),
        );
    }

    pub(crate) fn draw_gamepad_favorite_picker_overlay(
        &self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        surface: crate::app::ActionSurface,
    ) {
        let Some(picker) = self.gamepad_favorite_picker.as_ref() else {
            return;
        };
        if !self.favorite_picker_valid(surface, ui.ctx().viewport_id()) {
            return;
        }
        ui.painter()
            .rect_filled(full_rect, 0.0, egui::Color32::from_black_alpha(120));
        let tab = picker.tab;
        let len = match tab {
            GamepadFavoritePickerTab::Favorites => self.settings.favorites.len(),
            GamepadFavoritePickerTab::SmartFolders => self.settings.smart_folders.len(),
        };
        draw_gamepad_list_picker_overlay_layout(
            ui.ctx(),
            full_rect,
            egui::Id::unique("gamepad_favorite_picker_overlay"),
            GamepadListPickerHeading::FavoriteTabs(tab),
            FAVORITE_PICKER_HELP,
            len,
            picker.active_cursor().clone(),
            Some("登録されていません"),
            |idx| {
                let (label, value) = match tab {
                    GamepadFavoritePickerTab::Favorites => {
                        let favorite = &self.settings.favorites[idx];
                        (favorite.name.clone(), favorite.path.display().to_string())
                    }
                    GamepadFavoritePickerTab::SmartFolders => {
                        let definition = &self.settings.smart_folders[idx];
                        (
                            definition.name.clone(),
                            smart_folder_picker_value(definition),
                        )
                    }
                };
                (
                    truncate_ring_overlay_label(&label, 22),
                    truncate_ring_overlay_label(&value, 34),
                )
            },
        );
    }

    pub(crate) fn draw_gamepad_video_marker_picker_overlay(
        &mut self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        surface: crate::app::ActionSurface,
    ) {
        let Some(picker) = self.gamepad_video_marker_picker.clone() else {
            return;
        };
        if self.dispatched_input_surface() != surface {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        if !self.current_fullscreen_is_video(fs_idx) {
            return;
        }
        let markers = self.collect_video_nav_markers(fs_idx);
        if markers.is_empty() {
            return;
        }
        ui.painter()
            .rect_filled(full_rect, 0.0, egui::Color32::from_black_alpha(120));
        draw_gamepad_list_picker_overlay_layout(
            ui.ctx(),
            full_rect,
            egui::Id::unique("gamepad_video_marker_picker_overlay"),
            GamepadListPickerHeading::Title("ブックマーク / チャプター"),
            "上下:選択  A:移動  B/Select:閉じる",
            markers.len(),
            GamepadListCursor {
                selected: picker.selected,
                scroll_top: picker.scroll_top,
            },
            None,
            |idx| {
                let marker = &markers[idx];
                (
                    video_marker_primary_label(marker),
                    truncate_ring_overlay_label(&video_marker_secondary_label(marker), 34),
                )
            },
        );
    }

    pub(crate) fn draw_gamepad_location_picker_overlay(
        &self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        surface: crate::app::ActionSurface,
    ) {
        let Some(picker) = self.gamepad_location_picker.as_ref() else {
            return;
        };
        if surface != crate::app::ActionSurface::MainWindow {
            return;
        }
        ui.painter()
            .rect_filled(full_rect, 0.0, egui::Color32::from_black_alpha(120));
        draw_gamepad_list_picker_overlay_layout(
            ui.ctx(),
            full_rect,
            egui::Id::unique("gamepad_location_picker_overlay"),
            GamepadListPickerHeading::Title("場所"),
            "上下:選択  A:移動  B/Select:閉じる",
            picker.entries.len(),
            GamepadListCursor {
                selected: picker.selected,
                scroll_top: picker.scroll_top,
            },
            None,
            |idx| {
                let entry = &picker.entries[idx];
                (
                    truncate_ring_overlay_label(&entry.label, 22),
                    truncate_ring_overlay_label(&entry.value, 34),
                )
            },
        );
    }

    fn picker_list_title(&self, list: PickerListState) -> &'static str {
        match list.mode {
            PickerListMode::PostFilterGroup => "ポストフィルタ: グループ",
            PickerListMode::PostFilterItem { .. } => "ポストフィルタ: 項目",
            PickerListMode::RowValues(row) => row.label(),
        }
    }

    fn picker_list_items(&self, picker: &RingPickerState, list: PickerListState) -> Vec<String> {
        match list.mode {
            PickerListMode::PostFilterGroup => POST_FILTER_GROUPS
                .iter()
                .map(|group| group.label.to_string())
                .collect(),
            PickerListMode::PostFilterItem { group } => POST_FILTER_GROUPS
                .get(group)
                .map(|group| {
                    group
                        .filters
                        .iter()
                        .map(|filter| filter.display_label().to_string())
                        .collect()
                })
                .unwrap_or_default(),
            PickerListMode::RowValues(row) => {
                picker_row_value_labels(picker, row, self.settings.ai_feature_mode)
            }
        }
    }

    fn picker_value_text(&self, picker: &RingPickerState, row: RingPickerRowId) -> String {
        match row {
            RingPickerRowId::GridColumns => format!("{} 列", picker.grid_cols),
            RingPickerRowId::GridSortOrder => match picker.grid_sort_target {
                RingPickerGridSortTarget::Locked(reason) => reason.short_label().to_string(),
                RingPickerGridSortTarget::Global | RingPickerGridSortTarget::Collection(_) => {
                    match picker.grid_sort_choice {
                        FolderSortChoice::Manual => "手動順 (このフォルダ)".to_string(),
                        FolderSortChoice::Standard(order) => self
                            .listing_sort_capabilities()
                            .sort_locked_reason
                            .map(|reason| reason.short_label())
                            .unwrap_or_else(|| order.label())
                            .to_string(),
                    }
                }
            },
            RingPickerRowId::GridThumbAspect => {
                if picker.thumb_aspect_auto {
                    if let Some(current) = self.auto_aspect.current {
                        format!("自動 ({})", current.label())
                    } else {
                        "自動".to_string()
                    }
                } else {
                    picker.thumb_aspect.label().to_string()
                }
            }
            RingPickerRowId::ItemRating => rating_label(picker.item_rating),
            RingPickerRowId::ContainerRating => rating_label(picker.container_rating),
            RingPickerRowId::SpreadMode => picker.spread_mode.label().to_string(),
            RingPickerRowId::ReadingFlow => picker.reading_flow.label().to_string(),
            RingPickerRowId::ReadingDirection => picker.reading_direction.label().to_string(),
            RingPickerRowId::FitMode => picker.fit_mode.label().to_string(),
            RingPickerRowId::PostFilter => picker.post_filter.display_label().to_string(),
            RingPickerRowId::UpscaleModel => crate::adjustment::upscale_selection_label_with_users(
                picker.upscale_model_key.as_deref(),
                &picker.upscale_select_slots,
                &picker.upscale_user_models,
            )
            .to_string(),
            RingPickerRowId::VideoVolume => format_video_volume_db(picker.video_volume),
            RingPickerRowId::VideoPlaybackSpeed => {
                crate::video::clock::format_playback_speed(picker.video_playback_speed)
            }
            RingPickerRowId::VideoContinuousMode => {
                picker.video_continuous_mode.label().to_string()
            }
        }
    }

    /// デバイスを読んで、この frame の操作を作る。**配り先はまだ決めない。**
    ///
    /// 物理デバイスは 1 つなので、drain・保持状態は App-global の物理 owner に置く。
    /// リピート生成・frame 内配送/replay はこの UI batch 側に残す。
    /// context と一緒に入れ替えると、別ウィンドウへ切り替えた瞬間にリピートや軸の保持が
    /// 飛ぶ。配り先 (= 前面の viewer) を決めて消費するのは
    /// [`Self::dispatch_gamepad_batch`] の仕事で、そちらは context を mount した状態で
    /// 呼ぶ (2026-08-29 レビュー R-02)。
    pub(crate) fn sample_gamepad_input(&mut self, ctx: &egui::Context) -> GamepadFrameBatch {
        let track_presentation = self.page_turn_operation_tracking_needed();
        let transaction_id = if track_presentation {
            egui::Id::unique("gamepad_operation_ingress")
        } else {
            egui::Id::NULL
        };
        let frame = if track_presentation {
            ctx.cumulative_frame_nr()
        } else {
            0
        };
        if track_presentation
            && ctx.current_pass_index() > 0
            && let Some(mut transaction) =
                ctx.data(|data| data.get_temp::<SampledPadTransaction>(transaction_id))
            && transaction.frame == frame
        {
            transaction.batch.delivery = PadBatchDelivery::Replay;
            return transaction.batch;
        }
        let operation_batch = if track_presentation {
            next_pad_operation_batch()
        } else {
            0
        };
        let now = Instant::now();
        let enabled = self.settings.gamepad_enabled;
        let physical = self.gamepad.take_pending();
        let batch = self.gamepad_batch_from_physical_input(
            ctx,
            physical,
            enabled,
            now,
            operation_batch,
            track_presentation,
        );
        if !enabled {
            return batch;
        }
        if track_presentation {
            // The sampled immutable batch is the application ingress owner;
            // dispatch/replay must not replace arrival with acceptance time.
            for event in &batch.events {
                let PadBatchEvent::Action(action) = event else {
                    continue;
                };
                let operation_id = ViewerOperationId::Pad {
                    batch: action.operation_id.batch,
                    ordinal: action.operation_id.ordinal,
                };
                crate::key_input::trace_page_turn_operation_ingress(
                    || format!("{operation_id:?}"),
                    ctx.viewport_id(),
                    None,
                    match action.kind {
                        PadActionKind::Press => "Press",
                        PadActionKind::Repeat => "Repeat",
                        PadActionKind::Release | PadActionKind::SuppressedRelease => "release",
                    },
                    "gamepad_sample",
                );
            }
            if batch.analog_operation {
                let operation_id = ViewerOperationId::Pad {
                    batch: batch.operation_batch,
                    ordinal: batch.events.len() as u32,
                };
                crate::key_input::trace_page_turn_operation_ingress(
                    || format!("{operation_id:?}"),
                    ctx.viewport_id(),
                    None,
                    "Continuous",
                    "gamepad_sample",
                );
            }
            ctx.data_mut(|data| {
                data.insert_temp(
                    transaction_id,
                    SampledPadTransaction {
                        frame,
                        batch: batch.clone(),
                    },
                )
            });
        }
        batch
    }

    #[cfg(test)]
    pub(crate) fn sample_gamepad_input_with_logic_for_test(
        &mut self,
        ctx: &egui::Context,
    ) -> GamepadFrameBatch {
        self.drain_gamepad_physical_input(ctx, Instant::now());
        self.sample_gamepad_input(ctx)
    }

    /// Physical ingress only: no egui input/pass/frame reads and no mounted-context work.
    /// App::logic owns the single physical poll; UI sampling only takes pending facts.
    pub(crate) fn drain_gamepad_physical_input(&mut self, ctx: &egui::Context, now: Instant) {
        self.gamepad.drain(ctx, self.settings.gamepad_enabled, now);
    }

    /// Take physical facts into one UI batch. Repeat, operation identity and modal
    /// delivery stay on the UI side; the physical owner retains facts until taken.
    fn gamepad_batch_from_physical_input(
        &mut self,
        _ctx: &egui::Context,
        physical: PadPhysicalHandoff,
        enabled: bool,
        now: Instant,
        operation_batch: u64,
        track_presentation: bool,
    ) -> GamepadFrameBatch {
        if !enabled {
            return GamepadFrameBatch {
                operation_batch,
                delivery: PadBatchDelivery::Fresh,
                analog_operation: false,
                now,
                events: vec![PadBatchEvent::SessionEnded],
                saw_input_event: false,
            };
        }
        let saw_input_event = physical.saw_input_event;
        let analog_operation = track_presentation && physical.analog_operation;
        let mut events = Vec::new();
        for event in physical.events {
            let (button, kind) = match event {
                PadPhysicalEvent::ButtonPressed(button) => (button, PadActionKind::Press),
                PadPhysicalEvent::ButtonReleased(button) => (button, PadActionKind::Release),
                PadPhysicalEvent::SuppressedRelease(button) => {
                    (button, PadActionKind::SuppressedRelease)
                }
                PadPhysicalEvent::AxesChanged(values) => {
                    events.push(PadBatchEvent::AxesChanged(values));
                    continue;
                }
                PadPhysicalEvent::SessionEnded => {
                    events.push(PadBatchEvent::SessionEnded);
                    continue;
                }
            };
            events.push(PadBatchEvent::Action(PadAction {
                operation_id: PadOperationId {
                    batch: operation_batch,
                    ordinal: events.len() as u32,
                },
                button,
                kind,
            }));
        }

        for button in REPEAT_BUTTONS {
            let interval = repeat_interval_for_button(button);
            if self.gamepad.state.due_button_repeat(button, now, interval) {
                events.push(PadBatchEvent::Action(PadAction {
                    operation_id: PadOperationId {
                        batch: operation_batch,
                        ordinal: events.len() as u32,
                    },
                    button,
                    kind: PadActionKind::Repeat,
                }));
            }
        }

        GamepadFrameBatch {
            operation_batch,
            delivery: PadBatchDelivery::Fresh,
            analog_operation,
            now,
            events,
            saw_input_event,
        }
    }

    /// 前面の context へ操作を配る。**その context を mount した状態で呼ぶこと。**
    ///
    /// `gamepad_dispatch_allowed` もここに含める。mount 中の fullscreen / overlay /
    /// modal 状態を読むので、root projection で判定すると別ウィンドウの状況を無視する。
    pub(crate) fn dispatch_gamepad_batch(
        &mut self,
        ctx: &egui::Context,
        batch: GamepadFrameBatch,
    ) -> GamepadDispatchOutcome {
        self.dispatch_gamepad_batch_with_admission(ctx, batch, Self::gamepad_dispatch_allowed)
    }

    #[cfg(test)]
    pub(crate) fn dispatch_neutral_gamepad_poll_for_test(
        &mut self,
        ctx: &egui::Context,
    ) -> GamepadDispatchOutcome {
        self.dispatch_gamepad_poll_for_test(ctx, false)
    }

    #[cfg(test)]
    fn dispatch_gamepad_poll_for_test(
        &mut self,
        ctx: &egui::Context,
        analog_operation: bool,
    ) -> GamepadDispatchOutcome {
        let mut batch = GamepadFrameBatch::empty_for_test();
        batch.analog_operation = analog_operation;
        // Headless fixtures supply the input owner's admission proof, without
        // consulting or changing the desktop's foreground window.
        self.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true)
    }

    fn dispatch_gamepad_batch_with_admission(
        &mut self,
        ctx: &egui::Context,
        batch: GamepadFrameBatch,
        admission: impl Fn(&Self, &egui::Context) -> bool,
    ) -> GamepadDispatchOutcome {
        let mut close_results = super::ViewerCloseResults::default();
        // The grid barrier is semantic admission, including headless/fake input.
        // Keep receipt delivery below so rejected holds are retired before editing ends.
        let base_admission = admission;
        let admission = |app: &Self, ctx: &egui::Context| {
            base_admission(app, ctx)
                && (app.gamepad_targets_viewer()
                    || !app.detached_viewer_editing_blocks_grid_input())
                && {
                    #[cfg(windows)]
                    {
                        !app.video_presentation_transition
                            .has_pending_terminal_close()
                    }
                    #[cfg(not(windows))]
                    {
                        true
                    }
                }
        };
        let editing_blocks_grid =
            !self.gamepad_targets_viewer() && self.detached_viewer_editing_blocks_grid_input();
        if editing_blocks_grid
            && batch.delivery == PadBatchDelivery::Fresh
            && batch.events.iter().any(|event| match event {
                PadBatchEvent::Action(action) => action.kind == PadActionKind::Press,
                PadBatchEvent::AxesChanged(_) => batch.analog_operation,
                PadBatchEvent::SessionEnded => false,
            })
        {
            self.notify_detached_viewer_editing_grid_input_blocked(ctx);
        }
        let operations = if self.page_turn_operation_tracking_needed() {
            batch.presentation_operations()
        } else {
            Vec::new()
        };
        let GamepadFrameBatch {
            operation_batch,
            delivery,
            analog_operation,
            now,
            events,
            saw_input_event,
            ..
        } = batch;
        // Sidecar restore is an App-global semantic-input barrier. End the physical session and
        // resolve any live picker without replaying its current row: a picker preview may already
        // have published a rating write, but calling the ordinary commit path here would submit
        // that value again (and would apply commit-only rows after the modal began).
        if self.sidecar_restore_active() {
            self.finish_gamepad_input_for_sidecar_restore(ctx);
            self.reset_gamepad_continuous_steps(now);
            self.gamepad.state.suppress_pending_actions();
            return GamepadDispatchOutcome {
                nav: None,
                close_results,
                dispatched: false,
                dispatch_allowed: false,
                saw_input_event,
            };
        }
        if foreground_app_hwnd().is_some() {
            let surface = if self.gamepad_targets_viewer() {
                crate::app::ActionSurface::Viewer
            } else {
                crate::app::ActionSurface::MainWindow
            };
            if !self.favorite_picker_valid(surface, self.favorite_picker_viewport(surface)) {
                self.close_favorite_picker(ctx);
            }
        }
        // Meaningful terminals are dispatched in receipt order in the mounted
        // context. They must also commit previews when operation admission is denied.
        let dispatch_allowed = admission(self, ctx);
        let mut nav = None;
        let mut dispatched = false;
        if dispatch_allowed {
            let surface = self.current_input_surface();
            self.note_input_surface(surface);
            if self.gamepad_targets_viewer() && !operations.is_empty() {
                // The existing router has already mounted the delivery owner.
                // Observe every edge before the first navigation, so a later
                // edge also disqualifies an offer made by the first one.
                self.page_turn_external_operations(ctx, &operations);
            }
            if delivery == PadBatchDelivery::Replay {
                return GamepadDispatchOutcome {
                    nav,
                    close_results,
                    dispatched,
                    dispatch_allowed,
                    saw_input_event,
                };
            }
            self.consume_gamepad_directional_neutral_gate(now);
            // Capture the mode for this batch. Cancel/Confirm cannot release later edges in
            // the same physical batch into ordinary viewer navigation or analog zoom/pan.
            let overview_batch =
                self.page_overview.session().is_some() && self.gamepad_targets_viewer();
            let analog_ordinal = events.len() as u32;
            for event in events {
                // A preceding action can open a modal in this same batch. Keep
                // delivering physical facts, but recheck ownership for every semantic action.
                let event_allowed = admission(self, ctx);
                if event_allowed && self.gamepad_targets_viewer() {
                    self.service_final_prepare_before_lookup(ctx);
                }
                match event {
                    PadBatchEvent::SessionEnded => {
                        self.clear_gamepad_session_overlays(ctx);
                        self.commit_ring_picker_in_owner(ctx);
                        self.gamepad.state.end_delivered_session();
                    }
                    PadBatchEvent::AxesChanged(values) => self.gamepad.state.deliver_axes(values),
                    PadBatchEvent::Action(action) => {
                        if action.kind == PadActionKind::Press {
                            self.gamepad.state.deliver_button_edge(action.button, true);
                        }
                        if event_allowed && nav.is_none() {
                            if let Some(next_nav) = self
                                .dispatch_gamepad_batch_button_with_operation_owned(
                                    ctx,
                                    action,
                                    overview_batch,
                                    &mut close_results,
                                )
                            {
                                nav = Some(next_nav);
                            }
                            dispatched = true;
                        }
                        if matches!(
                            action.kind,
                            PadActionKind::Release | PadActionKind::SuppressedRelease
                        ) {
                            self.gamepad.state.deliver_button_edge(action.button, false);
                        }
                    }
                }
            }
            if !admission(self, ctx) {
                self.reset_gamepad_continuous_steps(now);
                self.gamepad.state.suppress_pending_actions();
                return GamepadDispatchOutcome {
                    nav,
                    close_results,
                    dispatched,
                    dispatch_allowed: false,
                    saw_input_event,
                };
            }
            // A neutral poll is not input. Preserve the sampled analog fact;
            // merely entering the analog handler must not cancel a page turn.
            let _operation_scope = analog_operation
                .then(|| {
                    self.gamepad_navigation_dispatch_scope(
                        ctx,
                        ViewerOperationId::Pad {
                            batch: operation_batch,
                            ordinal: analog_ordinal,
                        },
                        OperationPhase::Continuous,
                    )
                })
                .flatten();
            if if overview_batch {
                self.dispatch_page_overview_gamepad_analog(ctx, now)
            } else {
                self.dispatch_gamepad_analog(ctx, now, &mut close_results)
            } {
                dispatched = true;
            }
        } else {
            if delivery == PadBatchDelivery::Fresh {
                for event in events {
                    match event {
                        PadBatchEvent::SessionEnded => {
                            self.clear_gamepad_session_overlays(ctx);
                            self.commit_ring_picker_in_owner(ctx);
                            self.gamepad.state.end_delivered_session();
                        }
                        PadBatchEvent::AxesChanged(values) => {
                            self.gamepad.state.deliver_axes(values)
                        }
                        PadBatchEvent::Action(action) => match action.kind {
                            PadActionKind::Press => {
                                self.gamepad.state.deliver_button_edge(action.button, true)
                            }
                            PadActionKind::Release | PadActionKind::SuppressedRelease => {
                                self.gamepad.state.deliver_button_edge(action.button, false)
                            }
                            PadActionKind::Repeat => {}
                        },
                    }
                }
            }
            self.reset_gamepad_continuous_steps(now);
            // ブロック中に押されたボタンが解除後に遅れて発火しないよう抑止する。
            self.gamepad.state.suppress_pending_actions();
            if editing_blocks_grid {
                self.gamepad.state.require_grid_navigation_neutral();
            }
        }

        GamepadDispatchOutcome {
            nav,
            close_results,
            dispatched,
            dispatch_allowed,
            saw_input_event,
        }
    }

    #[cfg(test)]
    fn dispatch_gamepad_button_with_operation(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
    ) -> Option<AddressBarNav> {
        self.dispatch_gamepad_batch_button_with_operation(ctx, action, false)
    }

    #[cfg(test)]
    fn dispatch_gamepad_batch_button_with_operation(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
        overview_batch: bool,
    ) -> Option<AddressBarNav> {
        self.dispatch_gamepad_batch_button_with_operation_owned(
            ctx,
            action,
            overview_batch,
            &mut super::ViewerCloseResults::default(),
        )
    }

    fn dispatch_gamepad_batch_button_with_operation_owned(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
        overview_batch: bool,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        let _operation_scope = (!matches!(
            action.kind,
            PadActionKind::Release | PadActionKind::SuppressedRelease
        ))
        .then(|| {
            self.gamepad_navigation_dispatch_scope(
                ctx,
                ViewerOperationId::Pad {
                    batch: action.operation_id.batch,
                    ordinal: action.operation_id.ordinal,
                },
                match action.kind {
                    PadActionKind::Press
                    | PadActionKind::Release
                    | PadActionKind::SuppressedRelease => OperationPhase::Press,
                    PadActionKind::Repeat => OperationPhase::Repeat,
                },
            )
        })
        .flatten();
        if overview_batch && action.kind != PadActionKind::SuppressedRelease {
            self.dispatch_page_overview_gamepad_button(ctx, action, close_results);
            None
        } else {
            self.dispatch_gamepad_button_owned(ctx, action, close_results)
        }
    }

    fn gamepad_navigation_dispatch_scope(
        &mut self,
        ctx: &egui::Context,
        operation_id: ViewerOperationId,
        phase: OperationPhase,
    ) -> Option<PadNavigationDispatchScope> {
        if !self.settings.page_turn_animation_enabled && !self.page_turn_barrier_active() {
            return None;
        }
        self.page_turn_external_operation(ctx, operation_id, phase, "gamepad_dispatch");
        let id = egui::Id::unique("page_turn_pad_dispatch");
        let dispatch = PadNavigationDispatch {
            frame: ctx.cumulative_frame_nr(),
            destination: self.page_turn_destination(),
            operation_id,
        };
        let previous = ctx.data_mut(|data| {
            let previous = data.get_temp::<PadNavigationDispatch>(id);
            data.insert_temp(id, dispatch);
            previous
        });
        Some(PadNavigationDispatchScope {
            ctx: ctx.clone(),
            previous,
        })
    }

    pub(crate) fn gamepad_operation_for_navigation(
        &self,
        ctx: &egui::Context,
    ) -> Option<ViewerOperationId> {
        if !self.settings.page_turn_animation_enabled && !self.page_turn_barrier_active() {
            return None;
        }
        ctx.data(|data| {
            data.get_temp::<PadNavigationDispatch>(egui::Id::unique("page_turn_pad_dispatch"))
        })
        .filter(|dispatch| {
            dispatch.frame == ctx.cumulative_frame_nr()
                && dispatch.destination == self.page_turn_destination()
        })
        .map(|dispatch| dispatch.operation_id)
    }

    /// End App-owned gamepad semantics at the sidecar-restore modal boundary.
    ///
    /// Rating rows are live previews: successful writes before the modal are authoritative and
    /// need an Undo record, but must not be written again. Other picker rows are either already
    /// previewed or commit-only; PostFilter alone restores its exact pre-preview layer. Other
    /// previews stay applied and commit-only rows are not synthesized. All physical holds and
    /// overlays become terminal, so nothing can replay on resume.
    pub(crate) fn finish_gamepad_input_for_sidecar_restore(&mut self, ctx: &egui::Context) {
        self.finish_rating_picker_without_commit(
            crate::rating_membership::RatingAdoptionIntent::Reconcile,
            Some(ctx),
        );
        self.release_gamepad_input_holds(ctx);
        self.gamepad.state.clear();
        self.gamepad.state.require_directional_neutral();
    }

    /// frame 全体の後始末。activity gate と repaint は App-global なので、配り先に
    /// かかわらずここで 1 回だけ行う。
    pub(crate) fn finish_gamepad_frame(
        &mut self,
        ctx: &egui::Context,
        outcome: &GamepadDispatchOutcome,
    ) {
        if outcome.saw_input_event || outcome.dispatched {
            self.activity_gate.bump();
        }
        if outcome.dispatch_allowed && self.gamepad_needs_repaint() {
            ctx.request_repaint_after(GAMEPAD_REPAINT_INTERVAL);
        }
    }

    fn gamepad_dispatch_allowed(&self, ctx: &egui::Context) -> bool {
        // Keyboard ownership is cached for the pass. A modal opened by an
        // earlier action in this batch must be observed from current App state.
        if self.sidecar_restore_active()
            || self.common_modal_dialog_open()
            || self.remote_session_blocks_local_control()
        {
            return false;
        }
        // gilrs はグローバル入力 (ウィンドウフォーカス非依存) なので、mIV が前面に
        // 無いときにバックグラウンドのコントローラ入力で操作されないよう OS の前面
        // プロセスでゲートする。フルスクリーンは別ウィンドウ (別ビューポート) なので
        // egui の viewport().focused (= メインビューポート) では正しく判定できない。
        if foreground_app_hwnd().is_none() {
            return false;
        }
        let targets_viewer = self.gamepad_targets_viewer();
        let viewer_ime_viewport = targets_viewer.then(|| {
            if matches!(
                self.viewer_chrome_surface(),
                crate::ui_helpers::ViewerChromeSurface::MainEmbedded
            ) {
                egui::ViewportId::ROOT
            } else {
                self.fullscreen_viewport_id()
            }
        });
        #[cfg(windows)]
        let presenter_input = self.gamepad_native_overlay_input_routing();
        #[cfg(not(windows))]
        let presenter_input = ();
        if gamepad_text_input_active(ctx, viewer_ime_viewport, presenter_input) {
            return false;
        }
        if targets_viewer {
            return !self.any_modal_dialog_open_for_fullscreen_keys()
                && self.fs_context_menu_idx.is_none()
                && !self.is_overlay_edit_mode_active();
        }
        !self.shortcuts_blocked_by_text_input(ctx) && !ctx.any_popup_open()
    }

    #[cfg(windows)]
    fn gamepad_native_overlay_input_routing(
        &self,
    ) -> crate::video::native_presenter::NativeOverlayInputRouting {
        if let Some(pending) = self.native_video_source_swap_pending.as_ref() {
            return pending.native_output.overlay_input_routing_snapshot();
        }
        self.fullscreen_idx
            .and_then(|idx| match self.fs_cache.get(&idx) {
                Some(crate::fs_animation::FsCacheEntry::Video { player, .. }) => {
                    Some(player.native_overlay_input_routing_snapshot())
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    fn reset_gamepad_continuous_steps(&mut self, now: Instant) {
        let _ = self.gamepad.state.analog_dt(false, now);
        let _ = self
            .gamepad
            .state
            .left_stick_step_due(false, now, STICK_STEP_INTERVAL);
        let _ = self
            .gamepad
            .state
            .trigger_step_due(false, now, TRIGGER_STEP_INTERVAL);
    }

    fn gamepad_needs_repaint(&self) -> bool {
        self.gamepad.state.repeat_active()
            || self.gamepad_analog_active()
            || self.gamepad.state.button_down(PadButton::North)
            || self.gamepad.state.button_down(PadButton::West)
            || self.ring_picker.is_some()
            || self.gamepad_favorite_picker.is_some()
            || self.gamepad_location_picker.is_some()
            || self.gamepad_video_marker_picker.is_some()
    }

    fn gamepad_analog_active(&self) -> bool {
        self.gamepad.analog_active()
    }

    #[cfg(test)]
    fn dispatch_gamepad_button(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
    ) -> Option<AddressBarNav> {
        self.dispatch_gamepad_button_owned(ctx, action, &mut super::ViewerCloseResults::default())
    }

    fn dispatch_gamepad_button_owned(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        if action.kind == PadActionKind::SuppressedRelease {
            if action.button == PadButton::West
                && self
                    .ring_picker
                    .as_ref()
                    .is_some_and(|picker| picker.x_close_armed)
            {
                self.commit_ring_picker_in_owner(ctx);
            }
            return None;
        }
        if self.page_overview.session().is_some() && self.gamepad_targets_viewer() {
            self.dispatch_page_overview_gamepad_button(ctx, action, close_results);
            return None;
        }
        if self.gamepad_video_marker_picker.is_some() {
            self.dispatch_gamepad_video_marker_picker_button(ctx, action);
            return None;
        }
        if self.gamepad_favorite_picker.is_some() {
            return self.dispatch_gamepad_favorite_picker_button(ctx, action);
        }
        if self.gamepad_location_picker.is_some() {
            return self.dispatch_gamepad_location_picker_button(ctx, action);
        }
        if self.ring_picker.is_some() {
            self.dispatch_gamepad_picker_button(ctx, action);
            return None;
        }
        if self.gamepad.state.directional_neutral_required()
            && (button_dir(action.button).is_some() || action.button == PadButton::West)
        {
            return None;
        }
        match action.kind {
            PadActionKind::Release if action.button == PadButton::West => {
                if let Some(direction) = self.current_ring_gamepad_direction() {
                    self.gamepad.state.mark_west_ring_direction(direction);
                }
                self.finish_gamepad_west_release_owned(ctx, close_results)
            }
            PadActionKind::Release if action.button == PadButton::North => {
                if !self.gamepad.state.y_modifier_used() {
                    self.handle_gamepad_y_tap(ctx, close_results);
                }
                None
            }
            PadActionKind::Release | PadActionKind::SuppressedRelease => None,
            PadActionKind::Press | PadActionKind::Repeat => {
                if self.gamepad.state.west_ring_active() {
                    if let Some(dir) = button_dir(action.button) {
                        let direction = self
                            .current_ring_gamepad_direction()
                            .unwrap_or_else(|| ring_direction_from_pad_dir(dir));
                        self.gamepad.state.mark_west_ring_direction(direction);
                        self.sync_native_video_ring_guide_overlay(ctx);
                        ctx.request_repaint();
                    } else if action.button == PadButton::East
                        && action.kind == PadActionKind::Press
                    {
                        self.gamepad.state.cancel_west_ring();
                        self.clear_native_video_ring_guide_overlay(ctx);
                        ctx.request_repaint();
                    }
                    return None;
                }
                if let Some(dir) = button_dir(action.button) {
                    if !self.gamepad_targets_viewer()
                        && self.handle_gamepad_folder_tree_direction(dir)
                    {
                        return None;
                    }
                    self.handle_gamepad_direction_owned(
                        ctx,
                        dir,
                        action.kind == PadActionKind::Repeat,
                        close_results,
                    );
                    return None;
                }
                match action.button {
                    PadButton::South if action.kind == PadActionKind::Press => {
                        self.handle_gamepad_accept(ctx, close_results)
                    }
                    PadButton::East if action.kind == PadActionKind::Press => {
                        self.handle_gamepad_back_owned(ctx, close_results)
                    }
                    PadButton::West if action.kind == PadActionKind::Press => {
                        self.sync_native_video_ring_guide_overlay(ctx);
                        None
                    }
                    PadButton::Select if action.kind == PadActionKind::Press => {
                        self.handle_gamepad_select(ctx)
                    }
                    PadButton::Start if action.kind == PadActionKind::Press => self
                        .handle_gamepad_start(
                            ctx,
                            if self.gamepad_targets_viewer() {
                                crate::app::ActionSurface::Viewer
                            } else {
                                crate::app::ActionSurface::MainWindow
                            },
                        ),
                    PadButton::LeftShoulder => {
                        self.handle_gamepad_folder_nav(ctx, false);
                        None
                    }
                    PadButton::RightShoulder => {
                        self.handle_gamepad_folder_nav(ctx, true);
                        None
                    }
                    PadButton::North
                    | PadButton::Start
                    | PadButton::LeftTrigger
                    | PadButton::RightTrigger
                    | PadButton::South
                    | PadButton::East
                    | PadButton::West
                    | PadButton::Select => None,
                    PadButton::DPadUp
                    | PadButton::DPadDown
                    | PadButton::DPadLeft
                    | PadButton::DPadRight => None,
                }
            }
        }
    }

    fn dispatch_page_overview_gamepad_button(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
        close_results: &mut super::ViewerCloseResults,
    ) {
        if self.page_overview.session().is_none() {
            if action.kind == PadActionKind::Release && action.button == PadButton::West {
                let _ = self.gamepad.state.finish_west_release();
            }
            return;
        }
        if self.gamepad.state.directional_neutral_required()
            && (button_dir(action.button).is_some() || action.button == PadButton::West)
        {
            return;
        }
        if action.kind == PadActionKind::Release {
            if action.button == PadButton::West {
                self.finish_gamepad_west_release_owned(ctx, close_results);
            }
            return;
        }
        if let Some(dir) = button_dir(action.button) {
            if self.gamepad.state.west_ring_active() {
                if let Some(direction) = self.current_ring_gamepad_direction() {
                    self.gamepad.state.mark_west_ring_direction(direction);
                    ctx.request_repaint();
                }
            } else {
                self.page_overview_cursor_input(ctx, overview_cursor_direction(dir));
            }
            return;
        }
        if action.kind != PadActionKind::Press {
            return;
        }
        if let Some(key_action) = overview_pad_key_action(action) {
            self.execute_page_overview_key_action(ctx, &key_action);
        } else if action.button == PadButton::West {
            ctx.request_repaint();
        }
        if self.page_overview.session().is_none() {
            self.gamepad.state.require_directional_neutral();
        }
    }

    fn dispatch_page_overview_gamepad_analog(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        if self.page_overview.session().is_none() {
            self.reset_gamepad_continuous_steps(now);
            return false;
        }
        if self.consume_gamepad_directional_neutral_gate(now) {
            return false;
        }
        if self.gamepad.state.west_ring_active() {
            if let Some(direction) = self.current_ring_gamepad_direction() {
                self.gamepad.state.mark_west_ring_direction(direction);
            }
            return true;
        }
        let direction = dominant_stick_dir(stick_pair(
            &self.gamepad.state,
            PadAxis::LeftX,
            PadAxis::LeftY,
        ));
        if self
            .gamepad
            .state
            .left_stick_step_due(direction.is_some(), now, STICK_STEP_INTERVAL)
            && let Some(direction) = direction
        {
            return self.page_overview_cursor_input(ctx, overview_cursor_direction(direction));
        }
        false
    }

    fn dispatch_gamepad_analog(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        close_results: &mut super::ViewerCloseResults,
    ) -> bool {
        if self.page_overview.session().is_some() && self.gamepad_targets_viewer() {
            return self.dispatch_page_overview_gamepad_analog(ctx, now);
        }
        if self.gamepad_video_marker_picker.is_some() {
            return self.dispatch_gamepad_video_marker_picker_analog(ctx, now);
        }
        if self.gamepad_favorite_picker.is_some() {
            return self.dispatch_gamepad_favorite_picker_analog(ctx, now);
        }
        if self.gamepad_location_picker.is_some() {
            return self.dispatch_gamepad_location_picker_analog(ctx, now);
        }
        if self.ring_picker.is_some() {
            return self.dispatch_gamepad_picker_analog(ctx, now);
        }
        if self.consume_gamepad_directional_neutral_gate(now) {
            return false;
        }
        if self.gamepad.state.west_ring_active() {
            if let Some(direction) = self.current_ring_gamepad_direction() {
                self.gamepad.state.mark_west_ring_direction(direction);
            }
            self.sync_native_video_ring_guide_overlay(ctx);
            return true;
        }
        if !self.gamepad_targets_viewer() {
            return self.dispatch_gamepad_grid_analog(now);
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return false;
        };
        if self.current_fullscreen_is_video(fs_idx) {
            return self.dispatch_gamepad_video_analog(ctx, fs_idx, now, close_results);
        }
        self.dispatch_gamepad_still_analog(ctx, now)
    }

    fn gamepad_directional_neutral(&self) -> bool {
        !self.gamepad.state.dpad_direction_down()
            && stick_pair(&self.gamepad.state, PadAxis::LeftX, PadAxis::LeftY).length_sq() == 0.0
            && (!self.gamepad.state.grid_navigation_neutral_required()
                || (self.gamepad.state.trigger_value(true) <= TRIGGER_THRESHOLD
                    && self.gamepad.state.trigger_value(false) <= TRIGGER_THRESHOLD))
    }

    fn consume_gamepad_directional_neutral_gate(&mut self, now: Instant) -> bool {
        if !self.gamepad.state.directional_neutral_required() {
            return false;
        }
        let _ = self.gamepad.state.analog_dt(false, now);
        let _ = self
            .gamepad
            .state
            .left_stick_step_due(false, now, STICK_STEP_INTERVAL);
        if self.gamepad_directional_neutral() {
            self.gamepad.state.clear_directional_neutral_required();
            false
        } else {
            true
        }
    }

    fn current_ring_gamepad_direction(&self) -> Option<RingDirection> {
        ring_direction_from_dpad_buttons(&self.gamepad.state).or_else(|| {
            let stick = egui::vec2(
                deadzone(self.gamepad.state.delivered_axis(PadAxis::LeftX)),
                deadzone(self.gamepad.state.delivered_axis(PadAxis::LeftY)),
            );
            ring_direction_from_stick_with_hysteresis(
                stick,
                self.gamepad.state.west_ring_direction(),
            )
        })
    }

    fn dispatch_gamepad_grid_analog(&mut self, now: Instant) -> bool {
        let block = self.grid_item_input_block();
        if block.is_some_and(|block| !block.item_independent_controls_allowed()) {
            self.reset_gamepad_continuous_steps(now);
            return false;
        }
        let mut changed = false;
        let stick = stick_pair(&self.gamepad.state, PadAxis::LeftX, PadAxis::LeftY);
        let stick_dir = dominant_stick_dir(stick);
        let stick_active = stick_dir.is_some();
        if self.folder_pane_blocks_grid_keyboard() {
            if self
                .gamepad
                .state
                .left_stick_step_due(stick_active, now, STICK_STEP_INTERVAL)
                && let Some(dir) = stick_dir
            {
                changed = self.handle_gamepad_folder_tree_direction(dir);
            }
            let _ = self
                .gamepad
                .state
                .trigger_step_due(false, now, Duration::from_millis(70));
            let _ = self.gamepad.state.analog_dt(stick_active, now);
            return changed;
        }
        if block.is_some() {
            self.reset_gamepad_continuous_steps(now);
            return false;
        }
        if self
            .gamepad
            .state
            .left_stick_step_due(stick_active, now, STICK_STEP_INTERVAL)
            && let Some(dir) = stick_dir
        {
            self.handle_gamepad_direction_for_grid(dir);
            changed = true;
        }

        let lt = self.gamepad.state.trigger_value(true);
        let rt = self.gamepad.state.trigger_value(false);
        let trigger_delta = rt - lt;
        let trigger_active = trigger_delta.abs() > TRIGGER_THRESHOLD;
        if self
            .gamepad
            .state
            .trigger_step_due(trigger_active, now, Duration::from_millis(70))
        {
            self.scroll_gamepad_grid(trigger_delta.signum());
            changed = true;
        }

        let _ = self
            .gamepad
            .state
            .analog_dt(stick_active || trigger_active, now);
        changed
    }

    fn dispatch_gamepad_still_analog(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        let left = stick_pair(&self.gamepad.state, PadAxis::LeftX, PadAxis::LeftY);
        let right = stick_pair(&self.gamepad.state, PadAxis::RightX, PadAxis::RightY);
        let lt = self.gamepad.state.trigger_value(true);
        let rt = self.gamepad.state.trigger_value(false);
        let pan_active = left.length_sq() > 0.0;
        let zoom_axis = (right.y * RIGHT_STICK_ZOOM_MULTIPLIER + rt - lt)
            .clamp(-RIGHT_STICK_ZOOM_MULTIPLIER, RIGHT_STICK_ZOOM_MULTIPLIER);
        let zoom_active = zoom_axis.abs() > 0.05;
        let active = pan_active || zoom_active;
        let dt = self.gamepad.state.analog_dt(active, now);
        if !active || dt <= 0.0 {
            return false;
        }

        let mut changed = false;
        if pan_active {
            // 連続読みのスクロールは、レンダラが実際に連続描画しているとき (continuous_active)
            // だけ。reading_flow だけで判定すると、解析(Z)/比較(X/C)/オーバーレイ編集で単ページに
            // フォールバックしているのにスティックがスクロールへ吸われ、ページ送りできなくなる。
            let continuous_active = self
                .fullscreen_idx
                .is_some_and(|idx| self.continuous_reading_active_for_idx(idx));
            if continuous_active
                && let Some(axis) =
                    continuous_reading_stick_axis(self.reading_flow, self.reading_direction, left)
            {
                let delta = axis * self.continuous_reading_gamepad_speed_px_per_sec(ctx) * dt;
                if delta.abs() > 0.5 {
                    self.scroll_vertical_reading_by(
                        ctx,
                        delta,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    changed = true;
                }
            } else if continuous_active
                && (self.reading_flow.is_vertical() || self.reading_flow.is_horizontal())
            {
                if self.dispatch_gamepad_still_stick_step(ctx, now, left) {
                    changed = true;
                }
            } else if self.fs_zoom > 1.0 {
                let pan = egui::vec2(left.x, -left.y) * (PAN_SPEED_PX_PER_SEC * dt);
                if self.apply_gamepad_fullscreen_pan(pan) {
                    changed = true;
                }
            } else if self.dispatch_gamepad_still_stick_step(ctx, now, left) {
                changed = true;
            }
        }
        if zoom_active && self.apply_gamepad_fullscreen_zoom(zoom_axis, dt) {
            changed = true;
        }
        if changed {
            ctx.request_repaint();
        }
        changed
    }

    fn dispatch_gamepad_still_stick_step(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        stick: egui::Vec2,
    ) -> bool {
        let stick_dir = dominant_stick_dir(stick);
        let stick_active = stick_dir.is_some();
        if self
            .gamepad
            .state
            .left_stick_step_due(stick_active, now, STICK_STEP_INTERVAL)
            && let Some(fs_idx) = self.fullscreen_idx
            && let Some(dir) = stick_dir
        {
            self.handle_gamepad_still_direction(ctx, fs_idx, dir);
            true
        } else {
            false
        }
    }

    fn dispatch_gamepad_video_analog(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        now: Instant,
        close_results: &mut super::ViewerCloseResults,
    ) -> bool {
        let lt = self.gamepad.state.trigger_value(true);
        let rt = self.gamepad.state.trigger_value(false);
        let trigger_delta = rt - lt;
        let trigger_active = trigger_delta.abs() > TRIGGER_THRESHOLD;
        let due = self
            .gamepad
            .state
            .trigger_step_due(trigger_active, now, TRIGGER_STEP_INTERVAL);
        let _ = self.gamepad.state.analog_dt(trigger_active, now);
        if !due {
            return false;
        }
        let vk = if trigger_delta > 0.0 { 0x27 } else { 0x25 };
        self.dispatch_native_video_key(ctx, fs_idx, vk, false, false, true, close_results);
        true
    }

    fn handle_gamepad_accept(
        &mut self,
        ctx: &egui::Context,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        if self.gamepad_targets_viewer()
            && let Some(fs_idx) = self.fullscreen_idx
        {
            if self.current_fullscreen_is_video(fs_idx) {
                self.dispatch_native_video_key(
                    ctx,
                    fs_idx,
                    0x0D,
                    false,
                    false,
                    false,
                    close_results,
                );
            } else {
                self.navigate_gamepad_still(ctx, fs_idx, 1);
            }
            return None;
        }
        self.handle_gamepad_grid_accept(ctx)
    }

    #[cfg(test)]
    fn handle_gamepad_back(&mut self, ctx: &egui::Context) -> Option<AddressBarNav> {
        self.handle_gamepad_back_owned(ctx, &mut super::ViewerCloseResults::default())
    }

    fn handle_gamepad_back_owned(
        &mut self,
        ctx: &egui::Context,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        if self.gamepad_targets_viewer()
            && let Some(fs_idx) = self.fullscreen_idx
        {
            if self.current_fullscreen_is_video(fs_idx) {
                self.dispatch_native_video_key(
                    ctx,
                    fs_idx,
                    0x1B,
                    false,
                    false,
                    false,
                    close_results,
                );
            } else {
                self.bump_input_seq("gamepad_fs_close", None);
                close_results.merge(self.handle_fs_navigation(
                    ctx,
                    true,
                    false,
                    None,
                    None,
                    None,
                    crate::ui_fullscreen::FsPageNav::None,
                    None,
                    fs_idx,
                ));
            }
            return None;
        }
        self.handle_gamepad_grid_back()
    }

    #[cfg(test)]
    fn finish_gamepad_west_release(&mut self, ctx: &egui::Context) -> Option<AddressBarNav> {
        self.finish_gamepad_west_release_owned(ctx, &mut super::ViewerCloseResults::default())
    }

    fn finish_gamepad_west_release_owned(
        &mut self,
        ctx: &egui::Context,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        self.clear_native_video_ring_guide_overlay(ctx);
        match self.gamepad.state.finish_west_release() {
            WestReleaseOutcome::Picker => {
                if self.page_overview.session().is_some() {
                    self.show_feedback_toast(
                        "ページ一覧中は画像の設定ピッカーを使用できません".to_owned(),
                    );
                    return None;
                }
                self.open_gamepad_ring_picker(ctx);
                None
            }
            WestReleaseOutcome::Ring(direction) => {
                self.gamepad.state.require_directional_neutral();
                let result = self.trigger_gamepad_ring_action(ctx, direction);
                close_results.merge(result.close_results);
                result.navigation
            }
            WestReleaseOutcome::Suppressed => {
                // 抑止されたリング操作 (ブロック中に suppress された等) でも、リング用に
                // 倒したままのスティックが通常アナログ操作へ漏れないようニュートラル通過を
                // 要求する (review-v2.3.0 hunt P2。Ring 側と対称)。
                self.gamepad.state.require_directional_neutral();
                None
            }
        }
    }

    fn open_gamepad_ring_picker(&mut self, ctx: &egui::Context) {
        let context = self.current_ring_shortcut_context();
        if context == RingShortcutContext::Grid
            && self
                .grid_item_input_block()
                .is_some_and(|block| !block.item_independent_controls_allowed())
        {
            return;
        }
        let mut picker = self.build_ring_picker_state(context);
        picker.clamp_row(picker_rows_for_context(context).len());
        self.close_favorite_picker(ctx);
        self.gamepad_location_picker = None;
        self.gamepad_video_marker_picker = None;
        self.ring_picker = Some(Box::new(picker));
        self.clear_native_video_ring_guide_overlay(ctx);
        ctx.request_repaint();
        self.sync_native_video_picker_overlay(ctx);
        self.maybe_show_x_picker_hint(ctx, context);
    }

    fn ring_picker_playback_speed(&self, fs_idx: Option<usize>) -> f64 {
        fs_idx
            .and_then(|idx| self.fs_video_player(idx))
            .map(|player| player.playback_speed())
            .unwrap_or(self.video_playback_speed)
    }

    pub(crate) fn build_ring_picker_state(
        &mut self,
        context: RingShortcutContext,
    ) -> RingPickerState {
        self.prepare_page_edit_history_boundary();
        let fs_idx = self.fullscreen_idx;
        let params = fs_idx.map(|idx| self.effective_params(idx).clone());
        let item_rating_records = self.current_picker_item_rating_records(context);
        let item_rating = if item_rating_records.len() == 1 {
            item_rating_records[0].before
        } else {
            0
        };
        let container_rating = self.current_folder_rating();
        let grid_cols = self.settings.grid_cols.clamp(
            crate::settings::MIN_GRID_COLS,
            crate::settings::MAX_GRID_COLS,
        );
        let grid_sort_target = if context == RingShortcutContext::Grid && self.items_are_tag_view {
            // このピッカーは通常ソートだけを持つ。タグ専用の3択はツールバーが所有する。
            RingPickerGridSortTarget::Locked(
                self.grid_sort_lock_reason()
                    .unwrap_or(super::GridSortLockReason::TagViewOrder),
            )
        } else if context == RingShortcutContext::Grid {
            match self.collection_grid_root_order() {
                Some(Ok(target)) => self
                    .grid_sort_lock_reason()
                    .map(RingPickerGridSortTarget::Locked)
                    .unwrap_or(RingPickerGridSortTarget::Collection(target)),
                Some(Err(reason)) => RingPickerGridSortTarget::Locked(reason),
                None if self
                    .listing_sort_capabilities()
                    .manual_order_disabled_reason
                    .is_none() =>
                {
                    RingPickerGridSortTarget::Global
                }
                None => self
                    .grid_sort_lock_reason()
                    .map(RingPickerGridSortTarget::Locked)
                    .unwrap_or(RingPickerGridSortTarget::Global),
            }
        } else {
            RingPickerGridSortTarget::Global
        };
        let sort_order = match grid_sort_target {
            RingPickerGridSortTarget::Collection(target) => target.standard_sort,
            RingPickerGridSortTarget::Global if self.items_are_bookmark_view => {
                match self.bookmark_view_sort {
                    crate::bookmark_browser::BookmarkViewSort::Normal(sort)
                        if !sort.is_rating() =>
                    {
                        sort
                    }
                    _ => crate::settings::SortOrder::FileName,
                }
            }
            RingPickerGridSortTarget::Global if self.items_are_rating_view => {
                match self.rating_view_sort.normalized_for_rating_view() {
                    crate::rating_view::RatingViewSort::Normal(sort) => sort,
                    _ => crate::settings::SortOrder::FileName,
                }
            }
            RingPickerGridSortTarget::Global | RingPickerGridSortTarget::Locked(_) => {
                self.settings.sort_order
            }
        };
        let sort_order = self.effective_listing_sort_order(sort_order);
        let grid_sort_choice = if context == RingShortcutContext::Grid
            && matches!(grid_sort_target, RingPickerGridSortTarget::Global)
            && self.folder_manual_order_applied()
        {
            FolderSortChoice::Manual
        } else {
            FolderSortChoice::Standard(sort_order)
        };
        let thumb_aspect_auto = self.settings.thumb_aspect_auto;
        let thumb_aspect = self.settings.thumb_aspect;
        let spread_mode = self.spread_mode;
        let reading_flow = self.reading_flow;
        let reading_direction = self.reading_direction;
        let fit_mode = self
            .settings
            .fullscreen_fit_mode
            .effective_for_flow(self.reading_flow);
        let actual_post_filter = params
            .as_ref()
            .map(|p| p.post_filter)
            .unwrap_or(PostFilter::None);
        let colorize = params
            .as_ref()
            .map(|p| p.colorize.clone())
            .unwrap_or_default();
        let post_filter = Self::picker_shown_post_filter(actual_post_filter, &colorize);
        let upscale_model_key = params.and_then(|p| p.upscale_model);
        let video_volume = self.settings.video_volume;
        let video_playback_speed = self.ring_picker_playback_speed(fs_idx);
        let video_continuous_mode = self.video_continuous_mode;
        // **保存先も開いた時点で固定する。** 確定時に「いまのフォルダ」を引き直すと、
        // リングを開いたまま前面の窓が変わったときに別のフォルダへ書く (レビュー Q01)。
        let container_rating_target = self.current_container_rating_target().map(
            |ContainerRatingTarget {
                 key: path_key,
                 source: source_path,
                 meta,
             }| {
                crate::ring_shortcut::RingPickerContainerTarget {
                    path_key,
                    source_path,
                    meta,
                }
            },
        );
        let original = RingPickerOriginalState {
            grid_cols,
            grid_sort_choice,
            thumb_aspect_auto,
            thumb_aspect,
            item_rating_records,
            container_rating,
            container_rating_target,
            spread_mode,
            reading_flow,
            reading_direction,
            fit_mode,
            post_filter: actual_post_filter,
            colorize,
            upscale_model_key: upscale_model_key.clone(),
            video_volume,
            video_playback_speed,
            video_continuous_mode,
        };
        RingPickerState {
            upscale_select_slots: self.settings.upscale_select_slots.clone(),
            upscale_user_models: self.upscale_user_options(),
            context,
            // **所有 context も開いた時点で固定する。** 確定時に引き直すと、リングを
            // 開いたまま前面の窓が変わったときに別ウィンドウのページへ書く (レビュー S01)。
            owner: self.edit_request_owner_context(),
            anchor: self.current_ring_picker_anchor(context),
            grid_sort_target,
            original,
            preview_recipe: Default::default(),
            rating_origin: self.capture_rating_origin(),
            post_filter_preview_base: None,
            row: 0,
            dirty_rows: Vec::new(),
            x_close_armed: false,
            drill: None,
            grid_cols,
            grid_sort_choice,
            thumb_aspect_auto,
            thumb_aspect,
            item_rating,
            container_rating,
            spread_mode,
            reading_flow,
            reading_direction,
            fit_mode,
            post_filter,
            upscale_model_key,
            video_volume,
            video_playback_speed,
            video_continuous_mode,
        }
    }

    fn picker_shown_post_filter(
        actual: PostFilter,
        colorize: &crate::colorize::ColorizeParams,
    ) -> PostFilter {
        if actual != PostFilter::None || !colorize.is_enabled() {
            return actual;
        }
        match colorize.palette {
            crate::colorize::ColorizePalette::Legacy4Color => PostFilter::PseudoColor4,
            crate::colorize::ColorizePalette::LegacySkin => PostFilter::PseudoColorSkin,
            crate::colorize::ColorizePalette::Custom => actual,
        }
    }

    /// The rows whose starting value comes from the page's saved edits (§1.1367).
    fn admit_picker_adjustment_row(&mut self, row: RingPickerRowId) -> bool {
        if !matches!(
            row,
            RingPickerRowId::PostFilter | RingPickerRowId::UpscaleModel
        ) {
            return true;
        }
        let Some(owner) = self.ring_picker.as_ref().map(|picker| picker.owner) else {
            return true;
        };
        // A closed owner is handled by the existing preview and commit checks.
        self.with_owner_viewer_context(owner, |app| app.admit_saved_page_edits())
            .unwrap_or(true)
    }

    /// The picker can open before the page's saved edits arrive. Rows the user has not
    /// changed take the values that were just accepted.
    pub(crate) fn refresh_open_picker_adjustment_values(&mut self) {
        let Some(fs_idx) = self.ring_picker.as_ref().and_then(|picker| {
            (picker.context == RingShortcutContext::ImageFullscreen
                && picker.owner == self.projected_viewer_context_id())
            .then(|| self.picker_owner_fullscreen_idx(picker))
            .flatten()
        }) else {
            return;
        };
        let params = self.effective_params(fs_idx).clone();
        let Some(picker) = self.ring_picker.as_mut() else {
            return;
        };
        if !picker.dirty_rows.contains(&RingPickerRowId::PostFilter) {
            picker.post_filter =
                Self::picker_shown_post_filter(params.post_filter, &params.colorize);
            picker.original.post_filter = params.post_filter;
            picker.original.colorize = params.colorize;
        }
        if !picker.dirty_rows.contains(&RingPickerRowId::UpscaleModel) {
            picker.upscale_model_key = params.upscale_model.clone();
            picker.original.upscale_model_key = params.upscale_model;
        }
    }

    fn current_ring_picker_anchor(&self, context: RingShortcutContext) -> RingPickerAnchor {
        let folder = self.effective_folder();
        let item_key = match context {
            RingShortcutContext::Grid => None,
            RingShortcutContext::ImageFullscreen | RingShortcutContext::VideoFullscreen => self
                .fullscreen_idx
                .and_then(|idx| self.items.get(idx))
                .map(GridItem::perf_key),
        };
        RingPickerAnchor { folder, item_key }
    }

    fn maybe_show_x_picker_hint(&mut self, ctx: &egui::Context, context: RingShortcutContext) {
        if context != RingShortcutContext::ImageFullscreen
            || self.settings.ring_shortcuts.x_picker_hint_shown
        {
            return;
        }
        self.settings.ring_shortcuts.x_picker_hint_shown = true;
        self.settings.save();
        self.show_feedback_warning_with_duration(
            "ピッカーを開きました。メタデータ表示は画像リングの右上スロットから使えます。"
                .to_string(),
            X_PICKER_HINT_TOAST_SECS,
        );
        ctx.request_repaint();
    }

    fn current_picker_item_rating_records(
        &mut self,
        context: RingShortcutContext,
    ) -> Vec<RingPickerRatingTarget> {
        let indices = match context {
            RingShortcutContext::Grid => self.ratable_targets(),
            RingShortcutContext::ImageFullscreen | RingShortcutContext::VideoFullscreen => {
                self.fullscreen_idx.map(|idx| vec![idx]).unwrap_or_default()
            }
        };
        indices
            .into_iter()
            .filter_map(|idx| {
                let path_key = self.rating_path_key(idx)?;
                let source_path = self.rating_source_path(idx)?;
                let meta = self.rating_meta_for_idx(idx);
                let xmp_target = self.rating_xmp_target_for_idx(idx);
                let session_generation = self.rating_session_generation_for_key(&path_key);
                let before = self.get_rating(idx);
                Some(RingPickerRatingTarget {
                    path_key,
                    source_path,
                    meta,
                    xmp_target,
                    before,
                    session_generation,
                })
            })
            .collect()
    }

    fn dispatch_gamepad_picker_button(&mut self, ctx: &egui::Context, action: PadAction) {
        if self.ring_picker_is_stale() {
            self.close_stale_ring_picker(ctx);
            return;
        }
        match action.kind {
            PadActionKind::Release if action.button == PadButton::West => {
                let close = self
                    .ring_picker
                    .as_ref()
                    .is_some_and(|picker| picker.x_close_armed);
                if close {
                    self.commit_ring_picker(ctx);
                }
            }
            PadActionKind::Release | PadActionKind::SuppressedRelease => {}
            PadActionKind::Press | PadActionKind::Repeat => {
                if let Some(dir) = button_dir(action.button) {
                    self.handle_ring_picker_direction(ctx, dir);
                    return;
                }
                match action.button {
                    PadButton::South if action.kind == PadActionKind::Press => {
                        if self.ring_picker_drill_active() {
                            self.confirm_ring_picker_list(ctx);
                        } else if self.enter_ring_picker_list_for_current_row(ctx) {
                        } else {
                            ctx.request_repaint();
                        }
                    }
                    PadButton::East if action.kind == PadActionKind::Press => {
                        self.commit_ring_picker(ctx);
                    }
                    PadButton::West if action.kind == PadActionKind::Press => {
                        if let Some(picker) = self.ring_picker.as_mut() {
                            picker.x_close_armed = true;
                        }
                        ctx.request_repaint();
                    }
                    PadButton::North
                    | PadButton::Start
                    | PadButton::LeftShoulder
                    | PadButton::RightShoulder
                    | PadButton::LeftTrigger
                    | PadButton::RightTrigger
                    | PadButton::Select
                    | PadButton::South
                    | PadButton::East
                    | PadButton::West
                    | PadButton::DPadUp
                    | PadButton::DPadDown
                    | PadButton::DPadLeft
                    | PadButton::DPadRight => {}
                }
            }
        }
    }

    fn dispatch_gamepad_picker_analog(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        if self.ring_picker_is_stale() {
            self.close_stale_ring_picker(ctx);
            return false;
        }
        let stick = stick_pair(&self.gamepad.state, PadAxis::LeftX, PadAxis::LeftY);
        let stick_dir = dominant_stick_dir(stick);
        let active = stick_dir.is_some();
        let due = self
            .gamepad
            .state
            .left_stick_step_due(active, now, STICK_STEP_INTERVAL);
        if due && let Some(dir) = stick_dir {
            self.handle_ring_picker_direction(ctx, dir);
        }
        active
    }

    fn dispatch_gamepad_video_marker_picker_button(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
    ) {
        match action.kind {
            PadActionKind::Release | PadActionKind::SuppressedRelease => {}
            PadActionKind::Press | PadActionKind::Repeat => {
                if let Some(dir) = button_dir(action.button) {
                    if matches!(dir, PadDir::Up | PadDir::Down) {
                        self.move_gamepad_video_marker_picker(ctx, dir);
                    }
                    return;
                }
                match action.button {
                    PadButton::South if action.kind == PadActionKind::Press => {
                        self.confirm_gamepad_video_marker_picker(ctx);
                    }
                    PadButton::East | PadButton::Select if action.kind == PadActionKind::Press => {
                        self.gamepad_video_marker_picker = None;
                        self.clear_native_video_picker_overlay(ctx);
                        self.gamepad.state.require_directional_neutral();
                        ctx.request_repaint();
                    }
                    _ => {}
                }
            }
        }
    }

    fn dispatch_gamepad_video_marker_picker_analog(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
    ) -> bool {
        let stick = stick_pair(&self.gamepad.state, PadAxis::LeftX, PadAxis::LeftY);
        let stick_dir = dominant_stick_dir(stick);
        let active = stick_dir.is_some();
        let due = self
            .gamepad
            .state
            .left_stick_step_due(active, now, STICK_STEP_INTERVAL);
        if due && let Some(dir @ (PadDir::Up | PadDir::Down)) = stick_dir {
            self.move_gamepad_video_marker_picker(ctx, dir);
        }
        active
    }

    fn move_gamepad_video_marker_picker(&mut self, ctx: &egui::Context, dir: PadDir) {
        let Some(fs_idx) = self.fullscreen_idx else {
            self.gamepad_video_marker_picker = None;
            self.clear_native_video_picker_overlay(ctx);
            self.gamepad.state.require_directional_neutral();
            ctx.request_repaint();
            return;
        };
        let len = self.collect_video_nav_markers(fs_idx).len();
        if len == 0 {
            self.gamepad_video_marker_picker = None;
            self.clear_native_video_picker_overlay(ctx);
            self.gamepad.state.require_directional_neutral();
            ctx.request_repaint();
            return;
        }
        if let Some(picker) = self.gamepad_video_marker_picker.as_mut() {
            let delta = if dir == PadDir::Down { 1 } else { -1 };
            picker.selected = cycle_index(len, picker.selected, delta);
            update_video_marker_picker_scroll(picker, len);
            ctx.request_repaint();
            self.sync_native_video_marker_picker_overlay(ctx);
        }
    }

    fn confirm_gamepad_video_marker_picker(&mut self, ctx: &egui::Context) {
        let Some(fs_idx) = self.fullscreen_idx else {
            self.gamepad_video_marker_picker = None;
            self.clear_native_video_picker_overlay(ctx);
            self.gamepad.state.require_directional_neutral();
            ctx.request_repaint();
            return;
        };
        let markers = self.collect_video_nav_markers(fs_idx);
        let selected = self
            .gamepad_video_marker_picker
            .as_ref()
            .map(|picker| picker.selected)
            .unwrap_or(0)
            .min(markers.len().saturating_sub(1));
        let Some(marker) = markers.get(selected).cloned() else {
            self.gamepad_video_marker_picker = None;
            self.clear_native_video_picker_overlay(ctx);
            self.gamepad.state.require_directional_neutral();
            ctx.request_repaint();
            return;
        };
        self.gamepad_video_marker_picker = None;
        self.clear_native_video_picker_overlay(ctx);
        self.gamepad.state.require_directional_neutral();
        if let Some(player) = self.fs_video_player(fs_idx) {
            player.seek(
                marker.pts,
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User,
            );
        }
        #[cfg(windows)]
        {
            self.apply_loop_mode_to_player(fs_idx);
            self.maybe_start_normalize_scan_for_play_intent(fs_idx);
        }
        self.show_feedback_toast(video_marker_seek_toast(&marker));
        ctx.request_repaint();
    }

    pub(crate) fn favorite_picker_owner_for_surface(
        &self,
        surface: crate::app::ActionSurface,
    ) -> FavoritePickerOwner {
        match surface {
            crate::app::ActionSurface::MainWindow => FavoritePickerOwner::MainWindow,
            crate::app::ActionSurface::Viewer => FavoritePickerOwner::Viewer {
                context: self.projected_viewer_context_id(),
            },
        }
    }

    pub(crate) fn favorite_picker_viewport(
        &self,
        surface: crate::app::ActionSurface,
    ) -> egui::ViewportId {
        if surface == crate::app::ActionSurface::MainWindow
            || matches!(
                self.viewer_chrome_surface(),
                crate::ui_helpers::ViewerChromeSurface::MainEmbedded
            )
        {
            egui::ViewportId::ROOT
        } else {
            self.fullscreen_viewport_id()
        }
    }

    /// A menu keeps its own keys but leaves the selector open. Only a dialog ends it.
    pub(crate) fn favorite_picker_modal_open(&self, surface: crate::app::ActionSurface) -> bool {
        self.main_chrome_pointer_blocked()
            || (surface == crate::app::ActionSurface::MainWindow && self.show_vst3_manager)
    }

    pub(crate) fn favorite_picker_valid(
        &self,
        surface: crate::app::ActionSurface,
        viewport: egui::ViewportId,
    ) -> bool {
        let receiver = self.favorite_picker_owner_for_surface(surface);
        let target = self.favorite_picker_viewport(surface);
        !self.favorite_picker_modal_open(surface)
            && viewport == target
            && self
                .gamepad_favorite_picker
                .as_ref()
                .is_some_and(|picker| picker.owner == receiver)
    }

    fn close_favorite_picker(&mut self, ctx: &egui::Context) {
        let owner = self
            .gamepad_favorite_picker
            .take()
            .map(|picker| picker.owner);
        if let Some(FavoritePickerOwner::Viewer { context, .. }) = owner {
            let _ = self.with_viewer_context_state(context, |app| {
                app.clear_native_video_picker_overlay(ctx);
            });
        }
    }

    // The picker owns these keys only in the viewport which paints it. Consume
    // the complete batch before dispatch, including repeat and release events.
    pub(crate) fn handle_favorite_picker_keys(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<Option<AddressBarNav>> {
        if self.gamepad_favorite_picker.is_none() {
            return None;
        }
        let viewer_viewport = self.favorite_picker_viewport(crate::app::ActionSurface::Viewer);
        let surface = if self.fullscreen_idx.is_some() && ctx.viewport_id() == viewer_viewport {
            crate::app::ActionSurface::Viewer
        } else {
            crate::app::ActionSurface::MainWindow
        };
        if !self.favorite_picker_valid(surface, ctx.viewport_id())
            || self.any_modal_dialog_open_for_fullscreen_keys()
            || crate::ime_focus::ime_input_active_in_viewport(ctx, ctx.viewport_id())
            || crate::keyboard_input::text_input_at_pass_start(ctx).is_some()
            || crate::keyboard_input::popup_at_pass_start(ctx).is_some()
            || crate::keyboard_input::keyboard_input_permits(ctx)
                .current_level
                .is_none()
        {
            return None;
        }
        let events = Self::take_favorite_picker_keys(ctx);
        if events.is_empty() {
            return None;
        }
        let mut nav = None;
        for (key, repeat) in events {
            if self.gamepad_favorite_picker.is_none() {
                break;
            }
            nav = self
                .dispatch_favorite_picker_key(ctx, key, repeat)
                .flatten()
                .or(nav);
        }
        Some(nav)
    }

    /// Both physical key routes use the pad picker consumer and its repeat policy.
    pub(crate) fn dispatch_favorite_picker_key(
        &mut self,
        ctx: &egui::Context,
        key: egui::Key,
        repeat: bool,
    ) -> Option<Option<AddressBarNav>> {
        if self.gamepad_favorite_picker.is_none() {
            return None;
        }
        let button = match key {
            egui::Key::ArrowUp => PadButton::DPadUp,
            egui::Key::ArrowDown => PadButton::DPadDown,
            egui::Key::ArrowLeft => PadButton::DPadLeft,
            egui::Key::ArrowRight => PadButton::DPadRight,
            egui::Key::Enter => PadButton::South,
            egui::Key::Escape => PadButton::East,
            _ => return None,
        };
        Some(self.dispatch_gamepad_favorite_picker_button(
            ctx,
            PadAction {
                operation_id: PadOperationId {
                    batch: 0,
                    ordinal: 0,
                },
                button,
                kind: if repeat {
                    PadActionKind::Repeat
                } else {
                    PadActionKind::Press
                },
            },
        ))
    }

    fn take_favorite_picker_keys(ctx: &egui::Context) -> Vec<(egui::Key, bool)> {
        let mut keys = Vec::new();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                if let egui::Event::Key {
                    key,
                    modifiers,
                    pressed,
                    repeat,
                    ..
                } = event
                {
                    if modifiers.is_none()
                        && matches!(
                            key,
                            egui::Key::ArrowUp
                                | egui::Key::ArrowDown
                                | egui::Key::ArrowLeft
                                | egui::Key::ArrowRight
                                | egui::Key::Enter
                                | egui::Key::Escape
                        )
                    {
                        if *pressed {
                            keys.push((*key, *repeat));
                        }
                        return false;
                    }
                }
                true
            })
        });
        for key in [
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::Enter,
            egui::Key::Escape,
        ] {
            crate::keyboard_input::claim_local_key(ctx, key, true);
        }
        keys
    }

    fn dispatch_gamepad_favorite_picker_button(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
    ) -> Option<AddressBarNav> {
        match action.kind {
            PadActionKind::Release | PadActionKind::SuppressedRelease => None,
            PadActionKind::Press | PadActionKind::Repeat => {
                if let Some(dir) = button_dir(action.button) {
                    match dir {
                        PadDir::Up | PadDir::Down => {
                            self.move_gamepad_favorite_picker(ctx, dir);
                        }
                        PadDir::Left if action.kind == PadActionKind::Press => {
                            self.switch_gamepad_favorite_picker_tab(
                                ctx,
                                GamepadFavoritePickerTab::Favorites,
                            );
                        }
                        PadDir::Right if action.kind == PadActionKind::Press => {
                            self.switch_gamepad_favorite_picker_tab(
                                ctx,
                                GamepadFavoritePickerTab::SmartFolders,
                            );
                        }
                        PadDir::Left | PadDir::Right => {}
                    }
                    return None;
                }
                match action.button {
                    PadButton::South if action.kind == PadActionKind::Press => {
                        self.confirm_gamepad_favorite_picker(ctx)
                    }
                    PadButton::East | PadButton::Start if action.kind == PadActionKind::Press => {
                        self.close_favorite_picker(ctx);
                        self.clear_native_video_picker_overlay(ctx);
                        self.gamepad.state.require_directional_neutral();
                        ctx.request_repaint();
                        None
                    }
                    _ => None,
                }
            }
        }
    }

    fn dispatch_gamepad_favorite_picker_analog(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
    ) -> bool {
        let stick = stick_pair(&self.gamepad.state, PadAxis::LeftX, PadAxis::LeftY);
        let stick_dir = dominant_stick_dir(stick);
        let active = stick_dir.is_some();
        let due = self
            .gamepad
            .state
            .left_stick_step_due(active, now, STICK_STEP_INTERVAL);
        if due && let Some(dir) = stick_dir {
            match dir {
                PadDir::Up | PadDir::Down => self.move_gamepad_favorite_picker(ctx, dir),
                PadDir::Left => self
                    .switch_gamepad_favorite_picker_tab(ctx, GamepadFavoritePickerTab::Favorites),
                PadDir::Right => self.switch_gamepad_favorite_picker_tab(
                    ctx,
                    GamepadFavoritePickerTab::SmartFolders,
                ),
            }
        }
        active
    }

    fn move_gamepad_favorite_picker(&mut self, ctx: &egui::Context, dir: PadDir) {
        let Some(tab) = self
            .gamepad_favorite_picker
            .as_ref()
            .map(|picker| picker.tab)
        else {
            return;
        };
        let len = match tab {
            GamepadFavoritePickerTab::Favorites => self.settings.favorites.len(),
            GamepadFavoritePickerTab::SmartFolders => self.settings.smart_folders.len(),
        };
        if len == 0 {
            return;
        }
        if let Some(picker) = self.gamepad_favorite_picker.as_mut() {
            let delta = if dir == PadDir::Down { 1 } else { -1 };
            let cursor = picker.active_cursor_mut();
            cursor.selected = cycle_index(len, cursor.selected, delta);
            update_gamepad_list_cursor(cursor, len);
            ctx.request_repaint();
            self.sync_native_video_favorite_picker_overlay(ctx);
        }
    }

    fn switch_gamepad_favorite_picker_tab(
        &mut self,
        ctx: &egui::Context,
        tab: GamepadFavoritePickerTab,
    ) {
        let len = match tab {
            GamepadFavoritePickerTab::Favorites => self.settings.favorites.len(),
            GamepadFavoritePickerTab::SmartFolders => self.settings.smart_folders.len(),
        };
        let Some(picker) = self.gamepad_favorite_picker.as_mut() else {
            return;
        };
        if !set_gamepad_favorite_picker_tab(picker, tab, len) {
            return;
        }
        ctx.request_repaint();
        self.sync_native_video_favorite_picker_overlay(ctx);
    }

    pub(super) fn confirm_gamepad_favorite_picker(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<AddressBarNav> {
        let picker = self.gamepad_favorite_picker.as_ref()?;
        let tab = picker.tab;
        let selected = picker.active_cursor().selected;
        let favorite_target = (tab == GamepadFavoritePickerTab::Favorites)
            .then(|| {
                self.settings
                    .favorites
                    .get(selected)
                    .map(|favorite| favorite.path.clone())
            })
            .flatten();
        let smart_folder_target = (tab == GamepadFavoritePickerTab::SmartFolders)
            .then(|| {
                self.settings
                    .smart_folders
                    .get(selected)
                    .map(|definition| definition.id)
            })
            .flatten();
        if favorite_target.is_none() && smart_folder_target.is_none() {
            return None;
        }
        self.close_favorite_picker(ctx);
        self.clear_native_video_picker_overlay(ctx);
        self.gamepad.state.require_directional_neutral();
        if self.projected_viewer_session_open() {
            if self.try_close_fullscreen() {
                self.reveal_minimized_main_for_root_dialog(ctx);
            }
        }
        if let Some(target) = favorite_target {
            self.bump_input_seq(
                "gamepad_favorite_nav",
                Some(&format!("path={}", target.display())),
            );
            ctx.request_repaint();
            return Some(AddressBarNav::WorkerFavorite(target));
        }
        if let Some(definition_id) = smart_folder_target {
            self.bump_input_seq(
                "gamepad_smart_folder_nav",
                Some(&format!("definition_id={definition_id}")),
            );
            let cause = self.smart_folder_selection_auto_aspect_reset_cause(definition_id);
            self.open_smart_folder_staged_with_cause(definition_id, false, cause);
            ctx.request_repaint();
        }
        None
    }

    fn dispatch_gamepad_location_picker_button(
        &mut self,
        ctx: &egui::Context,
        action: PadAction,
    ) -> Option<AddressBarNav> {
        match action.kind {
            PadActionKind::Release | PadActionKind::SuppressedRelease => None,
            PadActionKind::Press | PadActionKind::Repeat => {
                if let Some(dir) = button_dir(action.button) {
                    if matches!(dir, PadDir::Up | PadDir::Down) {
                        self.move_gamepad_location_picker(ctx, dir);
                    }
                    return None;
                }
                match action.button {
                    PadButton::South if action.kind == PadActionKind::Press => {
                        self.confirm_gamepad_location_picker(ctx)
                    }
                    PadButton::East | PadButton::Select if action.kind == PadActionKind::Press => {
                        self.gamepad_location_picker = None;
                        self.gamepad.state.require_directional_neutral();
                        ctx.request_repaint();
                        None
                    }
                    _ => None,
                }
            }
        }
    }

    fn dispatch_gamepad_location_picker_analog(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
    ) -> bool {
        let stick = stick_pair(&self.gamepad.state, PadAxis::LeftX, PadAxis::LeftY);
        let stick_dir = dominant_stick_dir(stick);
        let active = stick_dir.is_some();
        let due = self
            .gamepad
            .state
            .left_stick_step_due(active, now, STICK_STEP_INTERVAL);
        if due && let Some(dir @ (PadDir::Up | PadDir::Down)) = stick_dir {
            self.move_gamepad_location_picker(ctx, dir);
        }
        active
    }

    fn move_gamepad_location_picker(&mut self, ctx: &egui::Context, dir: PadDir) {
        let Some(picker) = self.gamepad_location_picker.as_mut() else {
            return;
        };
        let len = picker.entries.len();
        if len == 0 {
            self.gamepad_location_picker = None;
            self.gamepad.state.require_directional_neutral();
            ctx.request_repaint();
            return;
        }
        let delta = if dir == PadDir::Down { 1 } else { -1 };
        picker.selected = cycle_index(len, picker.selected, delta);
        update_location_picker_scroll(picker);
        ctx.request_repaint();
    }

    pub(super) fn confirm_gamepad_location_picker(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<AddressBarNav> {
        let selected = self
            .gamepad_location_picker
            .as_ref()
            .map(|picker| picker.selected)
            .unwrap_or(0);
        let nav = self
            .gamepad_location_picker
            .as_ref()
            .and_then(|picker| picker.entries.get(selected))
            .map(|entry| entry.nav.clone());
        self.gamepad_location_picker = None;
        self.gamepad.state.require_directional_neutral();
        ctx.request_repaint();

        let Some(nav) = nav else {
            return None;
        };
        let nav = match nav {
            GamepadLocationNav::DriveList => LocationJumpTarget::DriveList,
            GamepadLocationNav::ReadingHistory => LocationJumpTarget::ReadingHistory,
            GamepadLocationNav::Bookmarks => {
                self.open_bookmark_browser();
                return None;
            }
            GamepadLocationNav::RatingView(stars) => LocationJumpTarget::Rating(stars),
            GamepadLocationNav::BooksRoot => LocationJumpTarget::BooksRoot,
            GamepadLocationNav::Direct(path) => {
                let Some(resolved) = crate::folder_tree::resolve_openable_path(&path) else {
                    self.show_feedback_warning(format!("場所が見つかりません: {}", path.display()));
                    return None;
                };
                LocationJumpTarget::Physical(resolved)
            }
        };
        self.location_jump_nav(ctx, nav, "gamepad_location_nav")
    }

    fn ring_picker_is_stale(&self) -> bool {
        self.ring_picker.as_ref().is_some_and(|picker| {
            picker.context != self.current_ring_shortcut_context()
                || picker.anchor != self.current_ring_picker_anchor(picker.context)
        })
    }

    /// sidecar restoreから保持とoverlayを一緒に終わらせる既存入口。
    /// 無効化/切断の保持解除は物理owner、overlay終了はUI batch作成側で行う。
    ///
    /// **リングの確定はここでやらない。** 通常終端は所有contextの保存先/Undoへ書く
    /// [`Self::dispatch_gamepad_batch`] が担う。sidecar restoreはその前に既存の
    /// commitしない終端を通す。root投影で別contextの編集を確定しない。
    fn release_gamepad_input_holds(&mut self, ctx: &egui::Context) {
        let had_overlay = self.gamepad_favorite_picker.is_some()
            || self.gamepad_location_picker.is_some()
            || self.gamepad_video_marker_picker.is_some();
        if !had_overlay && self.ring_picker.is_none() && self.gamepad.state.is_idle() {
            return;
        }
        self.gamepad.state.clear();
        self.clear_gamepad_input_overlays(ctx);
    }

    fn clear_gamepad_session_overlays(&mut self, ctx: &egui::Context) {
        if self.settings.gamepad_enabled {
            self.clear_gamepad_input_overlays(ctx);
        } else {
            self.clear_pad_only_input_overlays(ctx);
        }
    }

    fn clear_pad_only_input_overlays(&mut self, ctx: &egui::Context) {
        let had_overlay = self.gamepad_location_picker.take().is_some()
            | self.gamepad_video_marker_picker.take().is_some();
        if had_overlay {
            self.clear_native_video_picker_overlay(ctx);
            self.sync_native_video_favorite_picker_overlay(ctx);
            ctx.request_repaint();
        }
    }

    fn clear_gamepad_input_overlays(&mut self, ctx: &egui::Context) {
        let had_overlay = self.gamepad_favorite_picker.is_some()
            || self.gamepad_location_picker.is_some()
            || self.gamepad_video_marker_picker.is_some();
        if had_overlay {
            self.close_favorite_picker(ctx);
            self.gamepad_location_picker = None;
            self.gamepad_video_marker_picker = None;
            self.clear_native_video_picker_overlay(ctx);
            ctx.request_repaint();
        }
    }

    fn close_stale_ring_picker(&mut self, ctx: &egui::Context) {
        if self.ring_picker.is_some() {
            self.finish_rating_picker_without_commit(
                crate::rating_membership::RatingAdoptionIntent::Reconcile,
                Some(ctx),
            );
            self.gamepad.state.cancel_west_ring();
            self.gamepad.state.require_directional_neutral();
            ctx.request_repaint();
        }
    }

    fn ring_picker_drill_active(&self) -> bool {
        self.ring_picker
            .as_ref()
            .is_some_and(|picker| picker.drill.is_some())
    }

    fn current_ring_picker_row_kind(&self) -> Option<RingPickerRowId> {
        let picker = self.ring_picker.as_ref()?;
        picker_rows_for_context(picker.context)
            .get(picker.current_row())
            .copied()
    }

    fn handle_ring_picker_direction(&mut self, ctx: &egui::Context, dir: PadDir) {
        if self.ring_picker_drill_active() {
            self.handle_picker_list_direction(ctx, dir);
            return;
        }
        match dir {
            PadDir::Up | PadDir::Down => {
                let Some(picker) = self.ring_picker.as_mut() else {
                    return;
                };
                let rows = picker_rows_for_context(picker.context);
                let delta = if dir == PadDir::Down { 1 } else { -1 };
                picker.row = cycle_index(rows.len(), picker.row, delta);
                picker.x_close_armed = false;
                ctx.request_repaint();
                self.sync_native_video_picker_overlay(ctx);
            }
            PadDir::Left | PadDir::Right => {
                if let Some(row) = self.current_ring_picker_row_kind() {
                    let delta = if dir == PadDir::Right { 1 } else { -1 };
                    self.change_ring_picker_value(ctx, row, delta);
                    if let Some(picker) = self.ring_picker.as_mut() {
                        picker.x_close_armed = false;
                    }
                    ctx.request_repaint();
                    self.sync_native_video_picker_overlay(ctx);
                }
            }
        }
    }

    fn picker_item_rating_input_allowed(&self, context: RingShortcutContext) -> bool {
        match context {
            RingShortcutContext::Grid => self.grid_item_input_allowed(),
            RingShortcutContext::ImageFullscreen | RingShortcutContext::VideoFullscreen => {
                !self.view_order_refresh_scan_pending()
            }
        }
    }

    fn change_ring_picker_value(&mut self, ctx: &egui::Context, row: RingPickerRowId, delta: i32) {
        if row == RingPickerRowId::FitMode && self.fs_exclusive_view.is_depth() {
            return;
        }
        if row == RingPickerRowId::ItemRating
            && self
                .ring_picker
                .as_ref()
                .is_some_and(|picker| !self.picker_item_rating_input_allowed(picker.context))
        {
            return;
        }
        if !self.admit_picker_adjustment_row(row) {
            return;
        }
        let ai_mode = self.settings.ai_feature_mode;
        let sort_capabilities = self.listing_sort_capabilities();
        let Some(picker) = self.ring_picker.as_mut() else {
            return;
        };
        match row {
            RingPickerRowId::GridColumns => {
                let next = (picker.grid_cols as i32 + delta).clamp(
                    crate::settings::MIN_GRID_COLS as i32,
                    crate::settings::MAX_GRID_COLS as i32,
                );
                picker.grid_cols = next as usize;
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::GridSortOrder => {
                if matches!(picker.grid_sort_target, RingPickerGridSortTarget::Locked(_)) {
                    return;
                }
                let options = if matches!(
                    picker.grid_sort_target,
                    RingPickerGridSortTarget::Collection(_)
                ) {
                    SortOrder::collection_options()
                } else {
                    SortOrder::all()
                };
                let mut options = options
                    .iter()
                    .copied()
                    .filter(|order| sort_capabilities.disabled_reason(*order).is_none())
                    .map(FolderSortChoice::Standard)
                    .collect::<Vec<_>>();
                if matches!(picker.grid_sort_target, RingPickerGridSortTarget::Global)
                    && sort_capabilities.manual_order_disabled_reason.is_none()
                {
                    options.push(FolderSortChoice::Manual);
                }
                picker.grid_sort_choice = cycle_value(&options, picker.grid_sort_choice, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::GridThumbAspect => {
                let aspects = ThumbAspect::all();
                let current = if picker.thumb_aspect_auto {
                    0
                } else {
                    1 + aspects
                        .iter()
                        .position(|&a| a == picker.thumb_aspect)
                        .unwrap_or(0)
                };
                let next = cycle_index(1 + aspects.len(), current, delta);
                if next == 0 {
                    picker.thumb_aspect_auto = true;
                } else {
                    picker.thumb_aspect_auto = false;
                    picker.thumb_aspect = aspects[next - 1];
                }
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::ItemRating => {
                picker.item_rating = cycle_rating(picker.item_rating, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::ContainerRating => {
                picker.container_rating = cycle_rating(picker.container_rating, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::SpreadMode => {
                picker.spread_mode = cycle_value(SpreadMode::all(), picker.spread_mode, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::ReadingFlow => {
                picker.reading_flow = cycle_value(ReadingFlow::all(), picker.reading_flow, delta);
                picker.fit_mode = picker.fit_mode.effective_for_flow(picker.reading_flow);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::ReadingDirection => {
                const VALUES: &[ReadingDirection] = &[ReadingDirection::Ltr, ReadingDirection::Rtl];
                picker.reading_direction = cycle_value(VALUES, picker.reading_direction, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::FitMode => {
                picker.fit_mode = cycle_value(
                    FullscreenFitMode::selectable_for_flow(picker.reading_flow),
                    picker.fit_mode.effective_for_flow(picker.reading_flow),
                    delta,
                );
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::PostFilter => {
                picker.post_filter = cycle_value(PostFilter::ALL, picker.post_filter, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::UpscaleModel => {
                let items = crate::adjustment::upscale_menu_items_with_users(
                    ai_mode,
                    &picker.upscale_select_slots,
                    &picker.upscale_user_models,
                );
                if items.len() <= 1 {
                    return;
                }
                let current = items
                    .iter()
                    .position(|(_, key)| key.as_deref() == picker.upscale_model_key.as_deref());
                let Some(current) = current else {
                    return;
                };
                let next = cycle_index(items.len(), current, delta);
                picker.upscale_model_key = items[next].1.clone();
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::VideoVolume => {
                picker.video_volume =
                    step_video_volume_by_fader_key_step(picker.video_volume, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::VideoPlaybackSpeed => {
                picker.video_playback_speed =
                    cycle_video_playback_speed(picker.video_playback_speed, delta);
                mark_picker_dirty(picker, row);
            }
            RingPickerRowId::VideoContinuousMode => {
                const MODES: &[VideoContinuousMode] = &[
                    VideoContinuousMode::Off,
                    VideoContinuousMode::Continuous,
                    VideoContinuousMode::ContinuousLoop,
                ];
                picker.video_continuous_mode =
                    cycle_value(MODES, picker.video_continuous_mode, delta);
                mark_picker_dirty(picker, row);
            }
        }
        self.preview_ring_picker_row(ctx, row);
    }

    fn preview_ring_picker_row(&mut self, ctx: &egui::Context, row: RingPickerRowId) {
        let Some(mut picker) = self.ring_picker.as_deref().cloned() else {
            return;
        };
        match picker.context {
            RingShortcutContext::Grid => self.preview_grid_picker_row(&picker, row),
            RingShortcutContext::ImageFullscreen if row == RingPickerRowId::PostFilter => {
                self.with_owner_viewer_context(picker.owner, |app| {
                    if let Some(fs_idx) = app.picker_owner_fullscreen_idx(&picker) {
                        app.preview_image_picker_row(ctx, fs_idx, &mut picker, row);
                    }
                });
            }
            RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.preview_image_picker_row(ctx, fs_idx, &mut picker, row);
                }
            }
            RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.preview_video_picker_row(ctx, fs_idx, &picker, row);
                }
            }
        }
        if let Some(live) = self.ring_picker.as_mut() {
            live.post_filter_preview_base = picker.post_filter_preview_base;
        }
    }

    fn preview_grid_picker_row(&mut self, picker: &RingPickerState, row: RingPickerRowId) {
        if self.grid_item_input_block().is_some_and(|block| {
            !block.item_independent_controls_allowed() || row == RingPickerRowId::ItemRating
        }) {
            return;
        }
        match row {
            RingPickerRowId::GridColumns if self.settings.grid_cols != picker.grid_cols => {
                self.set_grid_view_mode(GridViewMode::Thumbnail);
                self.settings.grid_cols = picker.grid_cols;
                self.grid_scroll.set_reveal_requested(true);
                self.settings.save();
            }
            RingPickerRowId::GridSortOrder
                if matches!(picker.grid_sort_target, RingPickerGridSortTarget::Global)
                    && self.grid_picker_sort_choice_changed(picker.grid_sort_choice) =>
            {
                self.apply_grid_picker_sort_choice(picker.grid_sort_choice);
            }
            RingPickerRowId::GridThumbAspect
                if self.settings.thumb_aspect_auto != picker.thumb_aspect_auto
                    || self.settings.thumb_aspect != picker.thumb_aspect =>
            {
                self.apply_picker_thumb_aspect(picker.thumb_aspect_auto, picker.thumb_aspect);
            }
            RingPickerRowId::ItemRating => {
                self.preview_picker_item_rating(picker, picker.item_rating);
            }
            RingPickerRowId::ContainerRating
                if self.current_folder_rating() != picker.container_rating =>
            {
                if let Err(error) = self.preview_ring_container_rating(picker) {
                    self.report_rating_write_error(&error);
                }
            }
            _ => {}
        }
    }

    fn preview_image_picker_row(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        picker: &mut RingPickerState,
        row: RingPickerRowId,
    ) {
        let layout_supported = self.vertical_reading_supported_idx(fs_idx);
        match row {
            RingPickerRowId::SpreadMode
                if layout_supported && self.spread_mode != picker.spread_mode =>
            {
                self.apply_fullscreen_spread_mode(ctx, fs_idx, picker.spread_mode);
            }
            RingPickerRowId::ReadingFlow
                if layout_supported && self.reading_flow != picker.reading_flow =>
            {
                self.set_reading_flow_for_fullscreen(ctx, fs_idx, picker.reading_flow);
            }
            RingPickerRowId::ReadingDirection
                if layout_supported && self.reading_direction != picker.reading_direction =>
            {
                self.set_reading_direction_for_fullscreen(ctx, fs_idx, picker.reading_direction);
            }
            RingPickerRowId::FitMode if layout_supported && !self.fs_exclusive_view.is_depth() => {
                let fit = picker.fit_mode.effective_for_flow(self.reading_flow);
                if self
                    .settings
                    .fullscreen_fit_mode
                    .effective_for_flow(self.reading_flow)
                    != fit
                {
                    self.set_fullscreen_fit_mode_for_current(ctx, fs_idx, fit);
                }
            }
            RingPickerRowId::ItemRating => {
                self.preview_picker_item_rating(picker, picker.item_rating);
            }
            RingPickerRowId::ContainerRating
                if self.current_folder_rating() != picker.container_rating =>
            {
                if let Err(error) = self.preview_ring_container_rating(picker) {
                    self.report_rating_write_error(&error);
                }
            }
            RingPickerRowId::PostFilter => {
                self.preview_picker_post_filter(fs_idx, picker);
            }
            // UpscaleModel remains commit-only to avoid expensive redraws per repeat.
            _ => {}
        }
    }

    fn preview_video_picker_row(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        picker: &RingPickerState,
        row: RingPickerRowId,
    ) {
        match row {
            RingPickerRowId::VideoVolume
                if (self.settings.video_volume - picker.video_volume).abs() > 1.0e-9 =>
            {
                #[cfg(windows)]
                self.handle_native_video_set_volume_command(ctx, fs_idx, picker.video_volume, true);
                #[cfg(not(windows))]
                {
                    self.settings.video_volume =
                        crate::settings::clamp_video_volume(picker.video_volume);
                    self.settings.save();
                }
            }
            RingPickerRowId::VideoPlaybackSpeed
                if (self.ring_picker_playback_speed(Some(fs_idx))
                    - picker.video_playback_speed)
                    .abs()
                    > 1.0e-9 =>
            {
                #[cfg(windows)]
                self.handle_video_playback_speed_command(ctx, fs_idx, picker.video_playback_speed);
                #[cfg(not(windows))]
                {
                    let speed =
                        crate::video::clock::clamp_playback_speed(picker.video_playback_speed);
                    self.video_playback_speed = speed;
                    self.settings.video_playback_speed = speed;
                    self.settings.save();
                }
            }
            RingPickerRowId::VideoContinuousMode
                if self.video_continuous_mode != picker.video_continuous_mode =>
            {
                self.set_video_continuous_mode_common(ctx, fs_idx, picker.video_continuous_mode);
            }
            RingPickerRowId::ItemRating => {
                self.preview_picker_item_rating(picker, picker.item_rating);
            }
            RingPickerRowId::ContainerRating
                if self.current_folder_rating() != picker.container_rating =>
            {
                if let Err(error) = self.preview_ring_container_rating(picker) {
                    self.report_rating_write_error(&error);
                }
            }
            _ => {}
        }
    }

    fn apply_picker_item_rating_targets(
        &mut self,
        picker: &RingPickerState,
        stars: u8,
    ) -> (Vec<usize>, Option<String>) {
        self.sync_current_context_rating_session_writes();
        let target_keys = picker
            .original
            .item_rating_records
            .iter()
            .map(|target| target.path_key.as_str())
            .collect::<std::collections::HashSet<_>>();
        let current_indices = (0..self.items.len())
            .filter_map(|idx| {
                let key = self.rating_path_key(idx)?;
                target_keys.contains(key.as_str()).then_some((key, idx))
            })
            .collect::<std::collections::HashMap<_, _>>();
        let mut touched = Vec::with_capacity(picker.original.item_rating_records.len());
        let mut first_error = None;
        for target in &picker.original.item_rating_records {
            let Some(&idx) = current_indices.get(&target.path_key) else {
                first_error.get_or_insert_with(|| {
                    format!(
                        "リングの評価対象が現在の一覧に見つかりません: {}",
                        target.source_path.display()
                    )
                });
                continue;
            };
            // A bound/no-op and final confirmation of an already saved preview
            // must not submit another DB/XMP write or invent a successful receipt.
            if self.get_rating(idx) == stars.min(5) {
                continue;
            }
            let item = self.items[idx].clone();
            match self.set_rating_result_deferred(idx, stars) {
                Ok(true) => {
                    touched.push(idx);
                    self.record_picker_rating_preview(
                        picker,
                        &target.path_key,
                        item,
                        target.before,
                        stars.min(5),
                    );
                }
                Ok(false) => {
                    first_error.get_or_insert_with(|| {
                        format!(
                            "リングの評価対象を更新できません: {}",
                            target.source_path.display()
                        )
                    });
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        if !touched.is_empty() {
            self.publish_current_context_rating_writes();
        }
        (touched, first_error)
    }

    fn record_picker_rating_preview(
        &mut self,
        operation: &RingPickerState,
        key: &str,
        item: GridItem,
        before: u8,
        after: u8,
    ) {
        let generation = self.rating_session_generation_for_key(key);
        let Some(picker) = self
            .ring_picker
            .as_mut()
            .filter(|picker| picker.owner == operation.owner && picker.anchor == operation.anchor)
        else {
            return;
        };
        if let Some(entry) = picker
            .preview_recipe
            .entries
            .iter_mut()
            .find(|entry| entry.key == key)
        {
            entry.after = after;
            entry.write_generation = generation;
        } else {
            picker
                .preview_recipe
                .entries
                .push(crate::rating_membership::RatingPreviewLeave {
                    key: key.to_owned(),
                    item,
                    before,
                    after,
                    write_generation: generation,
                });
        }
    }

    pub(crate) fn preview_picker_item_rating(&mut self, picker: &RingPickerState, stars: u8) {
        if picker.original.item_rating_records.is_empty() {
            return;
        }
        let (_, error) = self.apply_picker_item_rating_targets(picker, stars);
        if let Some(error) = error {
            self.report_rating_write_error(&error);
        }
    }

    fn enter_ring_picker_list_for_current_row(&mut self, ctx: &egui::Context) -> bool {
        let ai_mode = self.settings.ai_feature_mode;
        let depth_active = self.fs_exclusive_view.is_depth();
        let Some(picker) = self.ring_picker.as_mut() else {
            return false;
        };
        let Some(&row) = picker_rows_for_context(picker.context).get(picker.current_row()) else {
            return false;
        };
        if row == RingPickerRowId::FitMode && depth_active {
            return false;
        }
        let list = if row == RingPickerRowId::PostFilter {
            PickerListState {
                mode: PickerListMode::PostFilterGroup,
                selected: post_filter_group_index(picker.post_filter),
            }
        } else if picker_row_supports_value_list(row) {
            PickerListState {
                mode: PickerListMode::RowValues(row),
                selected: picker_row_value_index(picker, row, ai_mode),
            }
        } else {
            return false;
        };
        picker.drill = Some(list);
        picker.x_close_armed = false;
        ctx.request_repaint();
        self.sync_native_video_picker_overlay(ctx);
        true
    }

    fn confirm_ring_picker_list(&mut self, ctx: &egui::Context) {
        let mut post_filter = None;
        let mut row_selection = None;
        let mut needs_sync = false;
        if let Some(picker) = self.ring_picker.as_mut()
            && let Some(list) = picker.drill
        {
            match list.mode {
                PickerListMode::PostFilterGroup => {
                    let group = list
                        .selected
                        .min(POST_FILTER_GROUPS.len().saturating_sub(1));
                    let item = post_filter_item_index_in_group(picker.post_filter, group);
                    picker.drill = Some(PickerListState {
                        mode: PickerListMode::PostFilterItem { group },
                        selected: item,
                    });
                    needs_sync = true;
                }
                PickerListMode::PostFilterItem { group } => {
                    post_filter = POST_FILTER_GROUPS
                        .get(group)
                        .and_then(|g| g.filters.get(list.selected))
                        .copied();
                    picker.drill = None;
                    needs_sync = true;
                }
                PickerListMode::RowValues(row) => {
                    row_selection = Some((row, list.selected));
                    picker.drill = None;
                    needs_sync = true;
                }
            }
            picker.x_close_armed = false;
        }
        if let Some(filter) = post_filter {
            self.set_ring_picker_post_filter_selection(ctx, filter);
        }
        if let Some((row, index)) = row_selection {
            self.set_ring_picker_row_value_selection(ctx, row, index);
        } else if needs_sync {
            ctx.request_repaint();
            self.sync_native_video_picker_overlay(ctx);
        }
    }

    fn handle_picker_list_direction(&mut self, ctx: &egui::Context, dir: PadDir) {
        if !matches!(dir, PadDir::Up | PadDir::Down) {
            return;
        }
        let ai_mode = self.settings.ai_feature_mode;
        let mut needs_sync = false;
        if let Some(picker) = self.ring_picker.as_mut()
            && let Some(mut list) = picker.drill
        {
            let len = picker_list_len_for_state(picker, list, ai_mode);
            if len > 0 {
                let delta = if dir == PadDir::Down { 1 } else { -1 };
                list.selected = cycle_index(len, list.selected, delta);
                picker.drill = Some(list);
                picker.x_close_armed = false;
                needs_sync = true;
            }
        }
        if needs_sync {
            ctx.request_repaint();
            self.sync_native_video_picker_overlay(ctx);
        }
    }

    fn set_ring_picker_post_filter_selection(&mut self, ctx: &egui::Context, filter: PostFilter) {
        if !self.admit_picker_adjustment_row(RingPickerRowId::PostFilter) {
            return;
        }
        let mut changed = false;
        if let Some(picker) = self.ring_picker.as_mut() {
            if picker.post_filter != filter {
                picker.post_filter = filter;
                mark_picker_dirty(picker, RingPickerRowId::PostFilter);
                changed = true;
            }
            picker.x_close_armed = false;
        }
        if changed {
            self.preview_ring_picker_row(ctx, RingPickerRowId::PostFilter);
        }
        ctx.request_repaint();
        self.sync_native_video_picker_overlay(ctx);
    }

    #[cfg(test)]
    pub(super) fn set_ring_picker_post_filter_selection_for_test(
        &mut self,
        ctx: &egui::Context,
        filter: PostFilter,
    ) {
        self.set_ring_picker_post_filter_selection(ctx, filter);
    }

    fn set_ring_picker_row_value_selection(
        &mut self,
        ctx: &egui::Context,
        row: RingPickerRowId,
        index: usize,
    ) {
        if row == RingPickerRowId::FitMode && self.fs_exclusive_view.is_depth() {
            return;
        }
        if row == RingPickerRowId::ItemRating
            && self
                .ring_picker
                .as_ref()
                .is_some_and(|picker| !self.picker_item_rating_input_allowed(picker.context))
        {
            return;
        }
        if !self.admit_picker_adjustment_row(row) {
            return;
        }
        let ai_mode = self.settings.ai_feature_mode;
        let mut changed = false;
        if let Some(picker) = self.ring_picker.as_mut() {
            match row {
                RingPickerRowId::ItemRating => {
                    let value = index.min(5) as u8;
                    if picker.item_rating != value {
                        picker.item_rating = value;
                        changed = true;
                    }
                }
                RingPickerRowId::ContainerRating => {
                    let value = index.min(5) as u8;
                    if picker.container_rating != value {
                        picker.container_rating = value;
                        changed = true;
                    }
                }
                RingPickerRowId::SpreadMode => {
                    if let Some(&value) = SpreadMode::all().get(index)
                        && picker.spread_mode != value
                    {
                        picker.spread_mode = value;
                        changed = true;
                    }
                }
                RingPickerRowId::ReadingFlow => {
                    if let Some(&value) = ReadingFlow::all().get(index)
                        && picker.reading_flow != value
                    {
                        picker.reading_flow = value;
                        picker.fit_mode = picker.fit_mode.effective_for_flow(picker.reading_flow);
                        changed = true;
                    }
                }
                RingPickerRowId::ReadingDirection => {
                    const VALUES: &[ReadingDirection] =
                        &[ReadingDirection::Ltr, ReadingDirection::Rtl];
                    if let Some(&value) = VALUES.get(index)
                        && picker.reading_direction != value
                    {
                        picker.reading_direction = value;
                        changed = true;
                    }
                }
                RingPickerRowId::FitMode => {
                    if let Some(&value) =
                        FullscreenFitMode::selectable_for_flow(picker.reading_flow).get(index)
                    {
                        let value = value.effective_for_flow(picker.reading_flow);
                        if picker.fit_mode.effective_for_flow(picker.reading_flow) != value {
                            picker.fit_mode = value;
                            changed = true;
                        }
                    }
                }
                RingPickerRowId::UpscaleModel => {
                    let items = crate::adjustment::upscale_menu_items_with_users(
                        ai_mode,
                        &picker.upscale_select_slots,
                        &picker.upscale_user_models,
                    );
                    if let Some((_, key)) = items.get(index)
                        && picker.upscale_model_key.as_deref() != key.as_deref()
                    {
                        picker.upscale_model_key = key.clone();
                        changed = true;
                    }
                }
                RingPickerRowId::VideoPlaybackSpeed => {
                    if let Some(&value) = crate::video::clock::PLAYBACK_SPEED_CHOICES.get(index)
                        && (picker.video_playback_speed - value).abs() > 1.0e-9
                    {
                        picker.video_playback_speed = value;
                        changed = true;
                    }
                }
                RingPickerRowId::VideoContinuousMode => {
                    if let Some(&value) = video_continuous_mode_values().get(index)
                        && picker.video_continuous_mode != value
                    {
                        picker.video_continuous_mode = value;
                        changed = true;
                    }
                }
                _ => {}
            }
            if changed {
                mark_picker_dirty(picker, row);
            }
            picker.x_close_armed = false;
        }
        if changed {
            self.preview_ring_picker_row(ctx, row);
        }
        ctx.request_repaint();
        self.sync_native_video_picker_overlay(ctx);
    }

    fn sync_native_video_picker_overlay(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            let overlay = self
                .ring_picker
                .as_ref()
                .filter(|picker| picker.context == RingShortcutContext::VideoFullscreen)
                .map(|picker| self.native_video_picker_overlay(picker));
            if self
                .set_native_video_ring_picker_overlay(overlay)
                .is_some_and(|(_, changed)| changed)
            {
                self.request_native_video_hud_repaint(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    fn sync_native_video_favorite_picker_overlay(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            let viewport = self.favorite_picker_viewport(crate::app::ActionSurface::Viewer);
            if !self.favorite_picker_valid(crate::app::ActionSurface::Viewer, viewport) {
                return;
            }
            let overlay = self
                .gamepad_favorite_picker
                .as_ref()
                .map(|picker| self.native_video_favorite_picker_overlay(picker));
            if self
                .set_native_video_ring_picker_overlay(overlay)
                .is_some_and(|(_, changed)| changed)
            {
                self.request_native_video_hud_repaint(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    fn sync_native_video_marker_picker_overlay(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            let picker = self.gamepad_video_marker_picker.clone();
            let overlay = (self.current_ring_shortcut_context()
                == RingShortcutContext::VideoFullscreen)
                .then(|| picker.map(|picker| self.native_video_marker_picker_overlay(&picker)))
                .flatten();
            if self
                .set_native_video_ring_picker_overlay(overlay)
                .is_some_and(|(_, changed)| changed)
            {
                self.request_native_video_hud_repaint(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    /// リングの native HUD を消し、**消せた player の idx** を返す。
    ///
    /// 届く相手は mount 中の context のフルスクリーン動画だけ。返り値で「どこにも届かな
    /// かった」を観測できるようにしてある (v3.5.0 レビュー T02)。
    pub(crate) fn clear_native_video_picker_overlay(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<usize> {
        #[cfg(windows)]
        {
            let (idx, changed) = self.set_native_video_ring_picker_overlay(None)?;
            if changed {
                self.request_native_video_hud_repaint(ctx);
            }
            Some(idx)
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            None
        }
    }

    pub(crate) fn sync_native_video_ring_guide_overlay(&mut self, ctx: &egui::Context) {
        let context = self.current_ring_shortcut_context();
        self.sync_native_video_ring_guide_overlay_for_context(ctx, context);
    }

    pub(crate) fn sync_native_video_ring_guide_overlay_for_context(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
    ) {
        #[cfg(windows)]
        {
            // 音楽ビュー (音声ファイル or Inc 7 動画→音声モード) は VideoFullscreen context だが
            // native video presenter/HUD が無い / hidden なので、native ガイドは出さず egui
            // オーバーレイ (draw_mouse_ring_flick_overlay) が音楽ビュー上に直接リングを描く。
            // ここでは何も出さない (None で既存ガイドもクリア)。実 native 動画のときだけ HUD に描く。
            let music_view = self
                .fullscreen_idx
                .is_some_and(|idx| self.fs_music_view_active(idx));
            let overlay = (!music_view)
                .then(|| self.native_video_ring_guide_overlay(RightDragOwner::Root, context))
                .flatten();
            if self.set_native_video_ring_guide_overlay(overlay) {
                self.request_native_video_hud_repaint(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    pub(crate) fn clear_native_video_ring_guide_overlay(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            if self.set_native_video_ring_guide_overlay(None) {
                self.request_native_video_hud_repaint(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    fn sync_native_video_mouse_gesture_overlay(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            // 音楽ビュー (音声ファイル or 動画→音声モード) は native HUD が無い / hidden なので
            // native ジェスチャガイドは出さず、egui オーバーレイ (draw_mouse_gesture_overlay) に
            // 任せる (ring guide と同じ)。
            let music_view = self
                .fullscreen_idx
                .is_some_and(|idx| self.fs_music_view_active(idx));
            if music_view {
                if self
                    .set_native_video_ring_picker_overlay(None)
                    .is_some_and(|(_, changed)| changed)
                {
                    self.request_native_video_hud_repaint(ctx);
                }
                return;
            }
            let overlay = self.native_video_mouse_gesture_overlay(RightDragOwner::Root);
            if self
                .set_native_video_ring_picker_overlay(overlay)
                .is_some_and(|(_, changed)| changed)
            {
                self.request_native_video_hud_repaint(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    pub(crate) fn clear_native_video_mouse_gesture_overlay(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            if self
                .set_native_video_ring_picker_overlay(None)
                .is_some_and(|(_, changed)| changed)
            {
                self.request_native_video_hud_repaint(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    #[cfg(windows)]
    pub(crate) fn native_video_mouse_gesture_overlay(
        &self,
        owner: RightDragOwner,
    ) -> Option<crate::video::native_presenter::NativeOverlayRingPicker> {
        let Some(RightDragGuide::Gesture {
            current_pattern,
            rows,
            selected_row,
            short_click_hint,
        }) = self.right_drag_guide_for_owner(owner, RightDragContext::VideoFullscreen)
        else {
            return None;
        };
        let mut rows: Vec<_> = rows
            .into_iter()
            .map(
                |row| crate::video::native_presenter::NativeOverlayRingPickerRow {
                    label: row.label,
                    value: row.value,
                },
            )
            .collect();
        if rows.is_empty() {
            rows.push(crate::video::native_presenter::NativeOverlayRingPickerRow {
                label: "未登録".to_string(),
                value: "環境設定で追加".to_string(),
            });
        }
        Some(crate::video::native_presenter::NativeOverlayRingPicker {
            style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Gesture,
            title: format!("マウスジェスチャ / 入力中: {current_pattern}"),
            rows,
            selected_row,
            footer: format!("右ドラッグで軌跡を入力、離すと実行 / {short_click_hint}"),
            drill: None,
        })
    }

    #[cfg(windows)]
    fn native_video_picker_overlay(
        &self,
        picker: &RingPickerState,
    ) -> crate::video::native_presenter::NativeOverlayRingPicker {
        let rows = picker_rows_for_context(picker.context)
            .iter()
            .map(
                |&row| crate::video::native_presenter::NativeOverlayRingPickerRow {
                    label: row.label().to_string(),
                    value: self.picker_value_text(picker, row),
                },
            )
            .collect();
        let drill = picker.drill.map(|drill| {
            crate::video::native_presenter::NativeOverlayRingPickerDrill {
                title: self.picker_list_title(drill).to_string(),
                items: self.picker_list_items(picker, drill),
                selected: drill.selected,
                footer: "上下:選択  A:選択  B/X:確定して閉じる".to_string(),
            }
        });
        crate::video::native_presenter::NativeOverlayRingPicker {
            style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Picker,
            title: format!("ピッカー / {}", picker.context.label()),
            rows,
            selected_row: Some(picker.current_row()),
            footer: "上下:選択  左右:変更  A:一覧  B/X:確定".to_string(),
            drill,
        }
    }

    #[cfg(windows)]
    fn native_video_favorite_picker_overlay(
        &self,
        picker: &GamepadFavoritePickerState,
    ) -> crate::video::native_presenter::NativeOverlayRingPicker {
        let (mut rows, selected_row) = match picker.tab {
            GamepadFavoritePickerTab::Favorites => {
                let rows: Vec<_> = self
                    .settings
                    .favorites
                    .iter()
                    .map(
                        |favorite| crate::video::native_presenter::NativeOverlayRingPickerRow {
                            label: favorite.name.clone(),
                            value: favorite.path.display().to_string(),
                        },
                    )
                    .collect();
                let selected = (!rows.is_empty()).then_some(picker.favorites.selected);
                (rows, selected)
            }
            GamepadFavoritePickerTab::SmartFolders => {
                let rows: Vec<_> = self
                    .settings
                    .smart_folders
                    .iter()
                    .map(
                        |definition| crate::video::native_presenter::NativeOverlayRingPickerRow {
                            label: definition.name.clone(),
                            value: smart_folder_picker_value(definition),
                        },
                    )
                    .collect();
                let selected = (!rows.is_empty()).then_some(picker.smart_folders.selected);
                (rows, selected)
            }
        };
        if rows.is_empty() {
            rows.push(crate::video::native_presenter::NativeOverlayRingPickerRow {
                label: "登録されていません".to_string(),
                value: String::new(),
            });
        }
        let title = match picker.tab {
            GamepadFavoritePickerTab::Favorites => "[お気に入り]  ◀ / ▶  スマートフォルダ",
            GamepadFavoritePickerTab::SmartFolders => "お気に入り  ◀ / ▶  [スマートフォルダ]",
        };
        crate::video::native_presenter::NativeOverlayRingPicker {
            style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Picker,
            title: title.to_string(),
            rows,
            selected_row,
            footer: FAVORITE_PICKER_HELP.to_string(),
            drill: None,
        }
    }

    #[cfg(windows)]
    fn native_video_marker_picker_overlay(
        &mut self,
        picker: &GamepadVideoMarkerPickerState,
    ) -> crate::video::native_presenter::NativeOverlayRingPicker {
        let markers = self
            .fullscreen_idx
            .map(|fs_idx| self.collect_video_nav_markers(fs_idx))
            .unwrap_or_default();
        let rows = markers
            .iter()
            .map(
                |marker| crate::video::native_presenter::NativeOverlayRingPickerRow {
                    label: video_marker_primary_label(marker),
                    value: video_marker_secondary_label(marker),
                },
            )
            .collect();
        crate::video::native_presenter::NativeOverlayRingPicker {
            style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Picker,
            title: "ブックマーク / チャプター".to_string(),
            rows,
            selected_row: Some(picker.selected),
            footer: "上下:選択  A:移動  B/Select:閉じる".to_string(),
            drill: None,
        }
    }

    #[cfg(windows)]
    pub(crate) fn native_video_ring_guide_overlay(
        &self,
        owner: RightDragOwner,
        context: RingShortcutContext,
    ) -> Option<crate::video::native_presenter::NativeOverlayRingGuide> {
        if context != RingShortcutContext::VideoFullscreen {
            return None;
        }
        let (selected, heading, detail, center_client_px, slot_labels) =
            if owner == RightDragOwner::Root && self.gamepad.state.west_ring_active() {
                if self.ring_picker.is_some() {
                    return None;
                }
                let selected = self.gamepad.state.west_ring_direction();
                let (heading, detail) = ring_guide_heading_detail(
                    &self.settings.ring_shortcuts.profile(context).slots,
                    context,
                    selected,
                    "X",
                    "方向なしで離すとピッカー",
                );
                let slot_labels = self
                    .settings
                    .ring_shortcuts
                    .profile(context)
                    .slots
                    .iter()
                    .map(|action| action.label_for_context(context).to_string())
                    .collect();
                (selected, heading, detail, None, slot_labels)
            } else {
                let Some(RightDragGuide::Ring {
                    center,
                    selected,
                    slot_labels,
                }) = self.right_drag_guide_for_owner(owner, RightDragContext::VideoFullscreen)
                else {
                    return None;
                };
                let (heading, detail) = selected.map_or_else(
                    || ("右ドラッグ".to_string(), "中央で離すと取消".to_string()),
                    |direction| {
                        (
                            ring_direction_short_label(direction).to_string(),
                            slot_labels
                                .get(direction.slot_index())
                                .cloned()
                                .unwrap_or_default(),
                        )
                    },
                );
                (selected, heading, detail, Some(center), slot_labels)
            };
        Some(crate::video::native_presenter::NativeOverlayRingGuide {
            heading,
            detail,
            selected_slot: selected.map(RingDirection::slot_index),
            center_client_px,
            slots: RingDirection::all()
                .iter()
                .map(
                    |&direction| crate::video::native_presenter::NativeOverlayRingGuideSlot {
                        short_label: ring_direction_short_label(direction).to_string(),
                        action_label: slot_labels
                            .get(direction.slot_index())
                            .cloned()
                            .unwrap_or_default(),
                    },
                )
                .collect(),
        })
    }

    #[cfg(windows)]
    pub(crate) fn native_video_right_drag_overlays_for_owner(
        &self,
        owner: RightDragOwner,
    ) -> (
        Option<crate::video::native_presenter::NativeOverlayRingPicker>,
        Option<crate::video::native_presenter::NativeOverlayRingGuide>,
    ) {
        (
            self.native_video_mouse_gesture_overlay(owner),
            self.native_video_ring_guide_overlay(owner, RingShortcutContext::VideoFullscreen),
        )
    }

    /// Refresh ParkedLive right-drag overlays while the owning viewer bundle is mounted.
    #[cfg(windows)]
    pub(crate) fn sync_parked_live_native_video_right_drag_overlays(
        &mut self,
        ctx: &egui::Context,
        window_id: u64,
    ) {
        let music_view = self
            .fullscreen_idx
            .is_some_and(|idx| self.fs_music_view_active(idx));
        let (gesture_overlay, ring_overlay) = if music_view {
            // The presenter is hidden for the egui music view, which owns the guide instead.
            (None, None)
        } else {
            self.native_video_right_drag_overlays_for_owner(RightDragOwner::DetachedWindow(
                window_id,
            ))
        };
        // Push None as well as Some so a completed/cancelled drag cannot leave a stale guide.
        let picker_changed = self
            .set_native_video_ring_picker_overlay(gesture_overlay)
            .is_some_and(|(_, changed)| changed);
        let guide_changed = self.set_native_video_ring_guide_overlay(ring_overlay);
        if picker_changed || guide_changed {
            self.request_native_video_hud_repaint(ctx);
        }
    }

    pub(crate) fn commit_ring_picker(&mut self, ctx: &egui::Context) {
        if self.ring_picker.is_none() {
            return;
        }
        self.gamepad.state.cancel_west_ring();
        self.gamepad.state.require_directional_neutral();
        self.commit_ring_picker_in_owner(ctx);
    }

    /// End a preview belonging to an earlier physical session without changing
    /// the current physical owner: a new press or axis may follow its terminal.
    fn commit_ring_picker_in_owner(&mut self, ctx: &egui::Context) {
        let Some(picker) = self.ring_picker.as_deref().cloned() else {
            return;
        };
        let owner = picker.owner;
        let applied = self.with_owner_viewer_context(owner, |app| {
            let (item_rating_changes, container_rating_record) =
                app.finalize_live_picker_ratings(&picker);
            app.commit_live_picker_undo_with_origin(
                item_rating_changes,
                container_rating_record,
                picker.rating_origin.clone(),
            );
            // Keep the successful preview policy installed for every final row.
            // Removing it is one explicit adoption after non-rating rows finish.
            let finalized = app
                .ring_picker
                .as_deref()
                .cloned()
                .unwrap_or_else(|| picker.clone());
            if let Some(live) = app.ring_picker.as_mut() {
                // The finalized state now owns rollback; other row handlers may end the live ring.
                live.post_filter_preview_base = None;
            }
            let toast = Self::picker_success_rating_toast(&finalized);
            app.apply_ring_picker_state_in_owner(ctx, finalized);
            app.ring_picker.take();
            app.release_rating_preview_membership(
                crate::rating_membership::RatingAdoptionIntent::Reconcile,
            );
            if let Some(toast) = toast {
                app.show_feedback_toast(toast);
            }
        });
        if applied.is_none() {
            self.terminate_rating_picker_in_owner(
                RatingPickerTermination::Release(
                    crate::rating_membership::RatingAdoptionIntent::Manual,
                ),
                Some(ctx),
            );
        }
        ctx.request_repaint();
    }

    /// End only the mounted owner's operation before explicit navigation. A
    /// temporary sibling mount/focus change does not end the opening picker.
    pub(crate) fn finish_rating_picker_for_manual_navigation(&mut self) {
        if self
            .ring_picker
            .as_ref()
            .is_some_and(|picker| picker.owner == self.projected_viewer_context_id())
        {
            self.finish_rating_picker_without_commit(
                crate::rating_membership::RatingAdoptionIntent::Manual,
                None,
            );
        }
    }

    fn finish_rating_picker_without_commit(
        &mut self,
        intent: crate::rating_membership::RatingAdoptionIntent,
        ctx: Option<&egui::Context>,
    ) {
        self.terminate_rating_picker(RatingPickerTermination::Release(intent), ctx);
    }

    pub(crate) fn finish_rating_picker_before_source_adoption(&mut self) {
        if self
            .ring_picker
            .as_ref()
            .is_some_and(|picker| picker.owner == self.projected_viewer_context_id())
        {
            self.terminate_rating_picker(RatingPickerTermination::SourceAdoption, None);
        }
    }

    /// Exit/tray persistence is App-wide: end the picker in its owner even when
    /// a different viewer context is currently mounted.
    pub(crate) fn finish_ring_picker_before_persistence(&mut self) {
        self.finish_rating_picker_without_commit(
            crate::rating_membership::RatingAdoptionIntent::Manual,
            None,
        );
    }

    fn terminate_rating_picker(
        &mut self,
        terminal: RatingPickerTermination,
        ctx: Option<&egui::Context>,
    ) {
        if self.ring_picker.is_none() {
            return;
        }
        self.terminate_rating_picker_in_owner(terminal, ctx);
        self.gamepad.state.cancel_west_ring();
        self.gamepad.state.require_directional_neutral();
    }

    /// Complete only the recipe/Undo lifetime, including a retired owner. The
    /// physical session may already contain a newer hold after this terminal.
    fn terminate_rating_picker_in_owner(
        &mut self,
        terminal: RatingPickerTermination,
        ctx: Option<&egui::Context>,
    ) {
        let Some(mut picker) = self.ring_picker.take() else {
            return;
        };
        let (items, container) = self.published_live_picker_rating_changes(&picker);
        let RatingPickerTermination::Release(intent) = terminal else {
            // This boundary is already mounted and its request owner may be
            // temporarily local to poll. Do not mount, rebuild, or navigate here.
            self.restore_picker_post_filter_preview(&mut picker, true, true);
            self.commit_live_picker_undo_with_origin(
                items,
                container,
                picker.rating_origin.clone(),
            );
            if let Some(toast) = Self::picker_success_rating_toast(&picker) {
                self.show_feedback_toast(toast);
            }
            #[cfg(windows)]
            self.set_native_video_ring_picker_overlay(None);
            return;
        };
        let owner = picker.owner;
        let toast = (!matches!(
            intent,
            crate::rating_membership::RatingAdoptionIntent::Manual
        ))
        .then(|| Self::picker_success_rating_toast(&picker))
        .flatten();
        let mut records = Some((items, container));
        let applied = self.with_owner_viewer_context(owner, |app| {
            app.restore_picker_post_filter_preview(&mut picker, true, true);
            let (items, container) = records.take().unwrap();
            app.commit_live_picker_undo_with_origin(items, container, picker.rating_origin.clone());
            if let Some(ctx) = ctx {
                app.clear_native_video_picker_overlay(ctx);
            } else {
                #[cfg(windows)]
                app.set_native_video_ring_picker_overlay(None);
            }
            app.release_rating_preview_membership(intent);
            if let Some(toast) = toast {
                app.show_feedback_toast(toast);
            }
        });
        if applied.is_none() {
            self.restore_picker_post_filter_preview(&mut picker, false, true);
            let (items, container) = records.take().unwrap();
            // A retired owner still has durable stable-key writes. Keep their
            // Undo record without dispatching any reader work to a sibling.
            self.commit_live_picker_undo_with_origin(
                items,
                container,
                picker.rating_origin.clone(),
            );
        }
    }

    fn picker_success_rating_toast(picker: &RingPickerState) -> Option<String> {
        let receipt = picker
            .preview_recipe
            .entries
            .iter()
            .max_by_key(|entry| entry.write_generation)?;
        let container = picker
            .original
            .container_rating_target
            .as_ref()
            .is_some_and(|target| target.path_key == receipt.key)
            && !picker
                .original
                .item_rating_records
                .iter()
                .any(|target| target.path_key == receipt.key);
        Some(match (container, receipt.after) {
            (true, 0) => "[フォルダ★解除]".to_owned(),
            (true, stars) => format!("[フォルダ{}]", "★".repeat(stars as usize)),
            (false, 0) => "[★解除]".to_owned(),
            (false, stars) => format!("[{}]", "★".repeat(stars as usize)),
        })
    }

    /// Re-apply the selected final value, then return only durable changes from
    /// the picker-open snapshot. App-global rating generations are published
    /// strictly after DB success, so they are the stable per-target record for
    /// both earlier live previews and this final write; dirty state and display
    /// indices alone prove nothing.
    /// リングのコンテナ評価を、**開いた時点の保存先へ**書く。
    ///
    /// 「いまのフォルダ」を引き直すと、リングを開いたまま前面の窓が変わったときに別の窓の
    /// フォルダへ書く (v3.5.0 レビュー Q01)。書ける対象が無ければ何もしない。
    fn preview_ring_container_rating(&mut self, picker: &RingPickerState) -> Result<bool, String> {
        let Some(target) = picker.original.container_rating_target.clone() else {
            return Ok(false);
        };
        let item = (0..self.items.len())
            .find_map(|idx| {
                (self.rating_path_key(idx).as_deref() == Some(target.path_key.as_str()))
                    .then(|| self.items[idx].clone())
            })
            .unwrap_or_else(|| GridItem::Folder(target.source_path.clone()));
        let written = self.write_container_rating_for_target_with_publication(
            &target.path_key,
            &target.source_path,
            &target.meta,
            picker.container_rating,
            false,
            false,
        )?;
        if written {
            self.record_picker_rating_preview(
                picker,
                &target.path_key,
                item,
                picker.original.container_rating,
                picker.container_rating,
            );
            self.publish_current_context_rating_writes();
        }
        Ok(written)
    }

    pub(crate) fn finalize_live_picker_ratings(
        &mut self,
        picker: &RingPickerState,
    ) -> (
        Vec<RatingChange>,
        Option<(crate::ring_shortcut::RingPickerContainerTarget, u8, u8)>,
    ) {
        let item_rating_dirty = picker.dirty_rows.contains(&RingPickerRowId::ItemRating);
        // A pre-wait preview may already have durable receipts. Preserve its dirty
        // row and Undo bookkeeping below, but never submit a new Grid item write
        // while the shared gate blocks it (including a physical session's terminal).
        if item_rating_dirty && self.picker_item_rating_input_allowed(picker.context) {
            let (_, error) = self.apply_picker_item_rating_targets(picker, picker.item_rating);
            if let Some(error) = error {
                self.report_rating_write_error(&error);
            }
        }

        if picker
            .dirty_rows
            .contains(&RingPickerRowId::ContainerRating)
        {
            if let Err(error) = self.preview_ring_container_rating(picker) {
                self.report_rating_write_error(&error);
            }
        }
        let (item_changes, container_record) = self.published_live_picker_rating_changes(picker);
        if item_rating_dirty {
            if item_changes.len() > 1 {
                self.checked.clear();
            }
        }
        (item_changes, container_record)
    }

    /// Describe only rating writes already published by live picker previews.
    ///
    /// The App-global publication ledger advances strictly after SQLite success. Reading it is
    /// sufficient both when ordinary commit has just re-applied the final value and when a modal
    /// preempts the picker and must avoid every new DB/sidecar/XMP submission.
    fn published_live_picker_rating_changes(
        &self,
        picker: &RingPickerState,
    ) -> (
        Vec<RatingChange>,
        Option<(crate::ring_shortcut::RingPickerContainerTarget, u8, u8)>,
    ) {
        let operation = self
            .ring_picker
            .as_deref()
            .filter(|live| live.owner == picker.owner && live.anchor == picker.anchor)
            .unwrap_or(picker);
        let item_changes = if picker.dirty_rows.contains(&RingPickerRowId::ItemRating) {
            picker
                .original
                .item_rating_records
                .iter()
                .filter_map(|target| {
                    let actual = self
                        .receipt_for_picker_key(operation, &target.path_key)
                        .map(|receipt| receipt.after)
                        .unwrap_or(target.before);
                    (target.before != actual).then(|| RatingChange {
                        path_key: target.path_key.clone(),
                        source_path: target.source_path.clone(),
                        meta: target.meta.clone(),
                        xmp_target: target.xmp_target.clone(),
                        before: target.before,
                        after: actual,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let container_record = if picker
            .dirty_rows
            .contains(&RingPickerRowId::ContainerRating)
        {
            picker
                .original
                .container_rating_target
                .as_ref()
                .and_then(|target| {
                    let actual = self
                        .receipt_for_picker_key(operation, &target.path_key)
                        .map(|receipt| receipt.after)
                        .unwrap_or(picker.original.container_rating);
                    (picker.original.container_rating != actual)
                        .then(|| (target.clone(), picker.original.container_rating, actual))
                })
        } else {
            None
        };
        (item_changes, container_record)
    }

    fn receipt_for_picker_key<'a>(
        &self,
        picker: &'a RingPickerState,
        key: &str,
    ) -> Option<&'a crate::rating_membership::RatingPreviewLeave> {
        picker
            .preview_recipe
            .entries
            .iter()
            .find(|receipt| receipt.key == key)
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retain the picker undo commit lifecycle entry; production commits through commit_live_picker_undo_with_origin using its captured origin"
        )
    )]
    pub(crate) fn commit_live_picker_undo(
        &mut self,
        item_changes: Vec<RatingChange>,
        container_record: Option<(crate::ring_shortcut::RingPickerContainerTarget, u8, u8)>,
    ) {
        let origin = self.capture_rating_origin();
        self.commit_live_picker_undo_with_origin(item_changes, container_record, origin);
    }

    fn commit_live_picker_undo_with_origin(
        &mut self,
        item_changes: Vec<RatingChange>,
        container_record: Option<(crate::ring_shortcut::RingPickerContainerTarget, u8, u8)>,
        origin: Option<crate::rating_membership::RatingOrigin>,
    ) {
        if !item_changes.is_empty() {
            let common_after = item_changes
                .first()
                .map(|first| first.after)
                .filter(|after| item_changes.iter().all(|change| change.after == *after));
            let summary = if item_changes.len() > 1 {
                if common_after == Some(0) {
                    format!("★解除を {} 件に適用", item_changes.len())
                } else if let Some(after) = common_after {
                    format!("★{after} を {} 件に付与", item_changes.len())
                } else {
                    format!("評価を {} 件に適用", item_changes.len())
                }
            } else if common_after == Some(0) {
                "★解除".to_string()
            } else {
                format!("★{}", common_after.unwrap_or_default())
            };
            self.push_rating_undo_entry_with_origin(item_changes, summary, origin);
        }
        if let Some((target, before, after)) = container_record {
            // **Undo も開いた時点の保存先へ。** ここで引き直すと、別の窓のフォルダ宛てに
            // 操作した窓の変更前値を積む (レビュー Q01)。
            self.capture_container_rating_undo_for_target(
                &target.path_key,
                &target.source_path,
                &target.meta,
                before,
                after,
            );
            self.show_container_rating_toast(after);
        }
    }

    /// リングの確定を、**開いた viewer context を mount した状態で**行う。
    ///
    /// 評価行は保存先を識別子で持つが (レビュー Q01)、画像・動画の行は
    /// 「いまフルスクリーンの何番目か」を触る。ここで引き直すと、リングを開いたまま前面の
    /// 窓が変わったときに **操作していない別ウィンドウのページ**へ保存する。表示エフェクトは
    /// 確定前に「開いたときの値」へ戻してから Undo を採るので、そのページの変更前値まで
    /// 失う。配送先がメイン一覧なら `fullscreen_idx` が `None` で確定ごと落ちる
    /// (v3.5.0 レビュー S01)。
    ///
    /// 所有 context が既に無ければ (窓を閉じた等)、プレビューの共有標準だけを戻し、確定しない。
    /// 戻り値はリング HUD を消せた player の idx (動画以外・届かなかった場合は `None`)。
    pub(crate) fn apply_ring_picker_state(
        &mut self,
        ctx: &egui::Context,
        picker: RingPickerState,
    ) -> Option<usize> {
        let owner = picker.owner;
        let mut pending = Some(picker);
        let applied = self.with_owner_viewer_context(owner, |app| {
            app.apply_ring_picker_state_in_owner(ctx, pending.take().unwrap())
        });
        if let Some(mut picker) = pending {
            self.restore_picker_post_filter_preview(&mut picker, false, true);
        }
        applied.flatten()
    }

    fn apply_ring_picker_state_in_owner(
        &mut self,
        ctx: &egui::Context,
        mut picker: RingPickerState,
    ) -> Option<usize> {
        // **native HUD の後始末も開いた窓の上で。** setter は mount 中の `fullscreen_idx` と
        // `fs_cache` から player を引くので、前面の窓で呼んでも開いた窓の presenter には
        // 届かず、パッドを失った後もリングが描かれたまま残る (v3.5.0 レビュー T02)。
        // ページが動いていても表示は片付けるので、下の anchor 判定より前に置く。
        let hud_cleared = (picker.context == RingShortcutContext::VideoFullscreen)
            .then(|| self.clear_native_video_picker_overlay(ctx))
            .flatten();
        let finish_post_filter = picker
            .post_filter_preview_base
            .as_ref()
            .is_some_and(|base| {
                self.items
                    .get(base.fs_idx)
                    .is_some_and(|item| item.perf_key() == base.item_key)
            });
        self.restore_picker_post_filter_preview(&mut picker, true, false);
        match picker.context {
            RingShortcutContext::Grid
                if self.grid_item_input_allowed()
                    && self.current_ring_picker_anchor(RingShortcutContext::Grid)
                        == picker.anchor =>
            {
                self.apply_grid_picker_state(picker)
            }
            RingShortcutContext::Grid => {}
            RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.picker_owner_fullscreen_idx(&picker) {
                    self.apply_image_picker_state(ctx, fs_idx, picker);
                }
            }
            RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.picker_owner_fullscreen_idx(&picker) {
                    self.apply_video_picker_state(ctx, fs_idx, picker);
                }
            }
        }
        if finish_post_filter {
            self.finish_standard_adjustment_composites();
        }
        hud_cleared
    }

    /// 所有 context を mount した状態で、**リングを開いたページがまだそこにあるか**を見る。
    ///
    /// 開いている間にその窓自身が別ページへ進んだ場合 (スライドショー等)、index は同じでも
    /// 別の項目を指す。`ring_picker_is_stale` と同じ anchor で確かめ、違っていれば触らない。
    fn picker_owner_fullscreen_idx(&self, picker: &RingPickerState) -> Option<usize> {
        let fs_idx = self.fullscreen_idx?;
        (self.current_ring_picker_anchor(picker.context) == picker.anchor).then_some(fs_idx)
    }

    fn apply_grid_picker_state(&mut self, picker: RingPickerState) {
        let mut settings_changed = false;
        if picker.dirty_rows.contains(&RingPickerRowId::GridColumns)
            && self.settings.grid_cols != picker.grid_cols
        {
            self.set_grid_view_mode(GridViewMode::Thumbnail);
            self.settings.grid_cols = picker.grid_cols;
            self.grid_scroll.set_reveal_requested(true);
            self.bump_input_seq(
                "ring_picker_grid_cols",
                Some(&format!("cols={}", picker.grid_cols)),
            );
            settings_changed = true;
        }
        if picker.dirty_rows.contains(&RingPickerRowId::GridSortOrder) {
            match picker.grid_sort_target {
                RingPickerGridSortTarget::Global
                    if self.grid_picker_sort_choice_changed(picker.grid_sort_choice) =>
                {
                    self.apply_grid_picker_sort_choice(picker.grid_sort_choice);
                }
                RingPickerGridSortTarget::Collection(target) => {
                    if let FolderSortChoice::Standard(sort_order) = picker.grid_sort_choice {
                        self.request_collection_grid_set_order(
                            target,
                            crate::collection_store::CollectionOrderMode::Standard,
                            sort_order,
                            crate::app::collection_grid::CollectionGridSetOrderRoute::StandardControl,
                        );
                    }
                }
                RingPickerGridSortTarget::Global | RingPickerGridSortTarget::Locked(_) => {}
            }
        }
        if picker
            .dirty_rows
            .contains(&RingPickerRowId::GridThumbAspect)
            && (self.settings.thumb_aspect_auto != picker.thumb_aspect_auto
                || self.settings.thumb_aspect != picker.thumb_aspect)
        {
            self.apply_picker_thumb_aspect(picker.thumb_aspect_auto, picker.thumb_aspect);
            settings_changed = false;
        }
        if settings_changed {
            self.settings.save();
        }
    }

    fn grid_picker_sort_choice_changed(&self, choice: FolderSortChoice) -> bool {
        match choice {
            FolderSortChoice::Manual => !self.folder_manual_order_applied(),
            FolderSortChoice::Standard(order) if self.items_are_bookmark_view => {
                self.bookmark_view_sort != crate::bookmark_browser::BookmarkViewSort::Normal(order)
            }
            FolderSortChoice::Standard(order) if self.items_are_rating_view => {
                self.rating_view_sort != crate::rating_view::RatingViewSort::Normal(order)
            }
            FolderSortChoice::Standard(order) => {
                self.settings.sort_order != order || self.folder_order.manual_active()
            }
        }
    }

    fn apply_grid_picker_sort_choice(&mut self, choice: FolderSortChoice) {
        let capabilities = self.listing_sort_capabilities();
        let disabled = match choice {
            FolderSortChoice::Standard(order) => capabilities.disabled_reason(order),
            FolderSortChoice::Manual => capabilities.manual_order_disabled_reason,
        };
        if disabled.is_some() {
            return;
        }
        let retry_lazy = matches!(choice, FolderSortChoice::Standard(order)
            if order.lazy_metric().is_some());
        if !self.grid_picker_sort_choice_changed(choice) && !retry_lazy {
            return;
        }
        if let FolderSortChoice::Standard(order) = choice {
            if self.items_are_bookmark_view {
                self.choose_bookmark_view_sort(order);
                self.grid_scroll.set_reveal_requested(true);
                return;
            }
            if self.items_are_rating_view {
                self.set_rating_view_sort(crate::rating_view::RatingViewSort::Normal(order));
                self.grid_scroll.set_reveal_requested(true);
                return;
            }
        }
        let before_order = crate::rating_sort::ListingOrderRequest::from_settings(&self.settings);
        let changed = self.select_folder_sort(choice);
        if matches!(choice, FolderSortChoice::Standard(_)) && (changed || retry_lazy) {
            if crate::rating_sort::ListingOrderRequest::from_settings(&self.settings)
                != before_order
            {
                self.settings.save();
            }
            self.apply_sort_change_reload_with_color_policy(
                CurrentViewOrderRefreshColorPolicy::RetainForSort,
            );
            self.grid_scroll.set_reveal_requested(true);
        }
    }

    fn apply_picker_thumb_aspect(&mut self, auto: bool, aspect: ThumbAspect) {
        if auto {
            let was_off = !self.settings.thumb_aspect_auto;
            let prev_effective = self.effective_thumb_aspect();
            self.settings.thumb_aspect_auto = true;
            self.auto_aspect.reset_decision_only();
            if was_off {
                self.rebuild_auto_aspect_samples_from_loaded();
            }
            self.maybe_apply_auto_aspect(true);
            let new_effective = self.effective_thumb_aspect();
            if prev_effective != new_effective {
                self.fixup_scroll_for_aspect_change(new_effective);
            }
        } else {
            if self.settings.thumb_aspect_auto || self.settings.thumb_aspect != aspect {
                self.fixup_scroll_for_aspect_change(aspect);
            }
            self.settings.thumb_aspect_auto = false;
            self.settings.thumb_aspect = aspect;
        }
        self.settings.save();
    }

    fn apply_image_picker_state(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        picker: RingPickerState,
    ) {
        if self.vertical_reading_supported_idx(fs_idx) {
            if picker.dirty_rows.contains(&RingPickerRowId::SpreadMode)
                && self.spread_mode != picker.spread_mode
            {
                self.apply_fullscreen_spread_mode(ctx, fs_idx, picker.spread_mode);
            }
            if picker.dirty_rows.contains(&RingPickerRowId::ReadingFlow)
                && self.reading_flow != picker.reading_flow
            {
                self.set_reading_flow_for_fullscreen(ctx, fs_idx, picker.reading_flow);
            }
            if picker
                .dirty_rows
                .contains(&RingPickerRowId::ReadingDirection)
                && self.reading_direction != picker.reading_direction
            {
                self.set_reading_direction_for_fullscreen(ctx, fs_idx, picker.reading_direction);
            }
            let fit = picker.fit_mode.effective_for_flow(self.reading_flow);
            if picker.dirty_rows.contains(&RingPickerRowId::FitMode)
                && !self.fs_exclusive_view.is_depth()
                && self
                    .settings
                    .fullscreen_fit_mode
                    .effective_for_flow(self.reading_flow)
                    != fit
            {
                self.set_fullscreen_fit_mode_for_current(ctx, fs_idx, fit);
            }
        }
        if picker.dirty_rows.contains(&RingPickerRowId::PostFilter) {
            self.apply_picker_post_filter(fs_idx, picker.post_filter, &picker.original.colorize);
        }
        if picker.dirty_rows.contains(&RingPickerRowId::UpscaleModel) {
            self.apply_picker_upscale_model(fs_idx, picker.upscale_model_key);
        }
    }

    fn apply_video_picker_state(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        picker: RingPickerState,
    ) {
        if picker.dirty_rows.contains(&RingPickerRowId::VideoVolume)
            && (self.settings.video_volume - picker.video_volume).abs() > 1.0e-9
        {
            #[cfg(windows)]
            self.handle_native_video_set_volume_command(ctx, fs_idx, picker.video_volume, true);
            #[cfg(not(windows))]
            {
                self.settings.video_volume =
                    crate::settings::clamp_video_volume(picker.video_volume);
                self.settings.save();
            }
        }
        if picker
            .dirty_rows
            .contains(&RingPickerRowId::VideoPlaybackSpeed)
            && (self.ring_picker_playback_speed(Some(fs_idx)) - picker.video_playback_speed).abs()
                > 1.0e-9
        {
            #[cfg(windows)]
            self.handle_video_playback_speed_command(ctx, fs_idx, picker.video_playback_speed);
            #[cfg(not(windows))]
            {
                let speed = crate::video::clock::clamp_playback_speed(picker.video_playback_speed);
                self.video_playback_speed = speed;
                self.settings.video_playback_speed = speed;
                self.settings.save();
            }
        }
        if picker
            .dirty_rows
            .contains(&RingPickerRowId::VideoContinuousMode)
            && self.video_continuous_mode != picker.video_continuous_mode
        {
            self.set_video_continuous_mode_common(ctx, fs_idx, picker.video_continuous_mode);
        }
    }

    fn picker_post_filter_params(
        mut params: crate::adjustment::AdjustParams,
        next: PostFilter,
        original_colorize: &crate::colorize::ColorizeParams,
    ) -> crate::adjustment::AdjustParams {
        params.colorize = original_colorize.clone();
        match next {
            PostFilter::PseudoColor4 => {
                params.post_filter = PostFilter::None;
                params
                    .colorize
                    .enable_with_palette(crate::colorize::ColorizePalette::Legacy4Color);
            }
            PostFilter::PseudoColorSkin => {
                params.post_filter = PostFilter::None;
                params
                    .colorize
                    .enable_with_palette(crate::colorize::ColorizePalette::LegacySkin);
            }
            other => params.post_filter = other,
        }
        params
    }

    fn preview_picker_post_filter(&mut self, fs_idx: usize, picker: &mut RingPickerState) {
        if !self.admit_saved_page_edits() {
            return;
        }
        use crate::ring_shortcut::{
            RingPickerPostFilterLayer as Layer, RingPickerPostFilterPreviewBase,
        };
        let scope = self.resolve_adjust_scope(fs_idx);
        let old_params = self.effective_params(fs_idx).clone();
        let params = Self::picker_post_filter_params(
            old_params.clone(),
            picker.post_filter,
            &picker.original.colorize,
        );
        if old_params == params {
            return;
        }
        if picker.post_filter_preview_base.is_none() {
            picker.post_filter_preview_base = Some(Box::new(RingPickerPostFilterPreviewBase {
                fs_idx,
                item_key: self.items[fs_idx].perf_key(),
                layer: match scope {
                    crate::ui_fullscreen::AdjustScope::PageOverride => {
                        Layer::Page(self.adjustment_page_params.get(&fs_idx).cloned())
                    }
                    crate::ui_fullscreen::AdjustScope::FavoriteDefault(id) => {
                        Layer::Favorite(id, self.adjustment_favorite_params.get(&id).cloned())
                    }
                    crate::ui_fullscreen::AdjustScope::Global => {
                        Layer::Global(self.settings.global_preset.clone())
                    }
                },
            }));
        }
        match scope {
            crate::ui_fullscreen::AdjustScope::PageOverride => {
                self.adjustment_page_params.insert(fs_idx, params.clone());
            }
            crate::ui_fullscreen::AdjustScope::FavoriteDefault(id) => {
                self.adjustment_favorite_params.insert(id, params.clone());
            }
            crate::ui_fullscreen::AdjustScope::Global => {
                self.settings.global_preset = params.clone();
            }
        }
        self.clear_caches_for_param_change(fs_idx, &old_params, &params);
    }

    /// Page maps belong to the mounted context; shared defaults survive retirement.
    /// An index may have been rehydrated for a different item before stale cleanup.
    fn restore_picker_post_filter_preview(
        &mut self,
        picker: &mut RingPickerState,
        owner_available: bool,
        finish: bool,
    ) {
        use crate::ring_shortcut::RingPickerPostFilterLayer as Layer;
        let Some(base) = picker.post_filter_preview_base.take() else {
            return;
        };
        let base = *base;
        let same_page = owner_available
            && self
                .items
                .get(base.fs_idx)
                .is_some_and(|item| item.perf_key() == base.item_key);
        let old = same_page.then(|| self.effective_params(base.fs_idx).clone());
        match base.layer {
            Layer::Page(before) if same_page => match before {
                Some(params) => {
                    self.adjustment_page_params.insert(base.fs_idx, params);
                }
                None => {
                    self.adjustment_page_params.remove(&base.fs_idx);
                }
            },
            Layer::Favorite(id, before)
                if self
                    .settings
                    .favorites
                    .iter()
                    .any(|favorite| favorite.id == id) =>
            {
                match before {
                    Some(params) => {
                        self.adjustment_favorite_params.insert(id, params);
                    }
                    None => {
                        self.adjustment_favorite_params.remove(&id);
                    }
                }
            }
            Layer::Global(before) => {
                self.settings.global_preset = before;
                // Another picker row/settings action may already have saved the preview,
                // so an unchanged value still has to be written back.
                self.settings.save();
            }
            Layer::Page(_) | Layer::Favorite(_, _) => {}
        }
        if let Some(old) = old {
            let restored = self.effective_params(base.fs_idx).clone();
            if old != restored {
                self.clear_caches_for_param_change(base.fs_idx, &old, &restored);
            }
            if finish {
                self.finish_standard_adjustment_composites();
            }
        }
    }

    fn apply_picker_post_filter(
        &mut self,
        fs_idx: usize,
        next: PostFilter,
        original_colorize: &crate::colorize::ColorizeParams,
    ) {
        if !self.admit_saved_page_edits() {
            return;
        }
        let scope = self.resolve_adjust_scope(fs_idx);
        let old_params = self.effective_params(fs_idx).clone();
        let params = Self::picker_post_filter_params(old_params.clone(), next, original_colorize);
        if old_params == params {
            return;
        }
        let label = match next {
            PostFilter::PseudoColor4 => "カラー化 4色刷り（従来互換）",
            PostFilter::PseudoColorSkin => "カラー化 肌色（従来互換）",
            _ => next.display_label(),
        };
        self.show_feedback_toast(format!("[Picker: {} / {}]", scope.label(), label));
        self.capture_adjust_full(format!("表示エフェクト: {label}"), |app| {
            app.write_params_for_scope(fs_idx, scope, params.clone());
            app.clear_caches_for_param_change(fs_idx, &old_params, &params);
        });
    }

    fn apply_picker_upscale_model(&mut self, fs_idx: usize, next: Option<String>) {
        if !self.admit_saved_page_edits() {
            return;
        }
        let guidance = self.upscale_model_selection_guidance(
            crate::ai::upscale_selection::UpscaleRequest::from_saved(next.as_deref()),
        );
        let old_params = self.effective_params(fs_idx).clone();
        if old_params.upscale_model == next {
            if let Some(guidance) = guidance {
                self.show_feedback_warning(guidance.into());
            }
            return;
        }
        let scope = self.resolve_adjust_scope(fs_idx);
        let label = self.upscale_saved_label(next.as_deref());
        let mut params = old_params;
        params.upscale_model = next;
        let message = format!("[Picker: {}アップスケール {}]", scope.label(), label);
        if let Some(guidance) = guidance {
            self.show_feedback_warning(format!("{message}\n{guidance}"));
        } else {
            self.show_feedback_toast(message);
        }
        self.capture_adjust_full(format!("AI アップスケール: {label}"), |app| {
            app.write_params_for_scope(fs_idx, scope, params);
            app.clear_all_adjustment_and_ai_caches(fs_idx);
        });
    }

    fn trigger_gamepad_ring_action(
        &mut self,
        ctx: &egui::Context,
        direction: RingDirection,
    ) -> RingActionOutcome {
        self.trigger_gamepad_ring_action_with_screens(
            ctx,
            direction,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        )
    }

    pub(crate) fn trigger_gamepad_ring_action_with_screens(
        &mut self,
        ctx: &egui::Context,
        direction: RingDirection,
        opened: &[crate::keymap::OperationScreenId],
    ) -> RingActionOutcome {
        let context = self.current_ring_shortcut_context();
        let command =
            self.right_drag_ring_command_with_screens(context, direction, "gamepad-ring", opened);
        self.execute_right_drag_command_before_fullscreen_render(ctx, command)
    }

    #[cfg(test)]
    pub(super) fn trigger_gamepad_ring_action_for_test(
        &mut self,
        ctx: &egui::Context,
        direction: RingDirection,
    ) -> Option<AddressBarNav> {
        self.trigger_gamepad_ring_action(ctx, direction).navigation
    }

    #[cfg(test)]
    pub(crate) fn trigger_ring_shortcut_action(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
        direction: RingDirection,
        source: &'static str,
    ) -> Option<AddressBarNav> {
        let command = self.right_drag_ring_command(context, direction, source);
        self.execute_right_drag_command(ctx, command).navigation
    }

    #[cfg(test)]
    fn right_drag_ring_command(
        &self,
        context: RingShortcutContext,
        direction: RingDirection,
        source: &'static str,
    ) -> RightDragCommand {
        self.right_drag_ring_command_with_screens(
            context,
            direction,
            source,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        )
    }
    pub(crate) fn right_drag_ring_command_with_screens(
        &self,
        context: RingShortcutContext,
        direction: RingDirection,
        source: &'static str,
        opened: &[crate::keymap::OperationScreenId],
    ) -> RightDragCommand {
        self.right_drag_ring_command_for_owner_with_screens(
            RightDragOwner::Root,
            context,
            direction,
            source,
            opened,
        )
    }
    pub(crate) fn right_drag_ring_command_for_owner_with_screens(
        &self,
        owner: RightDragOwner,
        context: RingShortcutContext,
        direction: RingDirection,
        source: &'static str,
        opened: &[crate::keymap::OperationScreenId],
    ) -> RightDragCommand {
        let legacy = crate::assigned_route::screen_for_context(context);
        let screen = self
            .assignment_screen_for_owner(owner, legacy)
            .unwrap_or(legacy);
        let (origin, action) = self.resolve_input_origin(
            screen,
            crate::assigned_route::AssignmentSlot::Ring(direction),
            legacy,
            opened,
        );
        RightDragCommand::RingShortcut {
            context,
            origin,
            action,
            direction,
            source,
        }
    }

    pub(crate) fn current_ring_shortcut_context(&self) -> RingShortcutContext {
        self.ring_shortcut_context_for_surface(self.current_input_surface())
    }

    pub(crate) fn apply_mouse_back_forward_button_with_repeat(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
        surface: crate::app::ActionSurface,
        source: &'static str,
        repeat: bool,
    ) -> Option<AddressBarNav> {
        self.dispatch_mouse_button_with_repeat(
            ctx,
            if forward {
                MouseButtonSlot::Forward
            } else {
                MouseButtonSlot::Back
            },
            surface,
            source,
            repeat,
        )
        .navigation
    }

    pub(crate) fn update_mouse_middle_short_click(
        &mut self,
        ctx: &egui::Context,
        allow_start: bool,
        surface: crate::app::ActionSurface,
    ) -> bool {
        self.update_mouse_middle_short_click_with_release(ctx, allow_start, surface, true, None)
    }

    pub(crate) fn cancel_mouse_middle_short_click(&mut self) {
        self.mouse_middle_click_start = None;
    }

    pub(crate) fn update_mouse_middle_short_click_with_release(
        &mut self,
        ctx: &egui::Context,
        allow_start: bool,
        surface: crate::app::ActionSurface,
        allow_release: bool,
        excluded_start_rect: Option<egui::Rect>,
    ) -> bool {
        let events = ctx.input(|input| input.pointer.button_events().collect::<Vec<_>>());
        let now = Instant::now();
        let mut clicked = false;
        for event in events {
            let sample = match event {
                egui::PointerButtonEvent::Pressed {
                    button: egui::PointerButton::Middle,
                    pos,
                } => MouseMiddleInputSample {
                    is_down: true,
                    is_pressed: true,
                    is_released: false,
                    current_pos: Some(pos),
                },
                egui::PointerButtonEvent::Released {
                    button: egui::PointerButton::Middle,
                    pos,
                } => MouseMiddleInputSample {
                    is_down: false,
                    is_pressed: false,
                    is_released: allow_release && pos.is_some(),
                    current_pos: pos,
                },
                _ => continue,
            };
            clicked |= update_mouse_middle_click_state(
                &mut self.mouse_middle_click_start,
                sample,
                surface,
                // A terminal release clears PointerState::press_origin. Keep
                // admission attached to each physical press in this sequence.
                allow_start
                    && !(sample.is_pressed
                        && sample.current_pos.is_some_and(|pos| {
                            excluded_start_rect.is_some_and(|rect| rect.contains(pos))
                        })),
                now,
            );
        }
        let sample = ctx.input(|input| MouseMiddleInputSample {
            is_down: input.pointer.button_down(egui::PointerButton::Middle),
            is_pressed: false,
            is_released: false,
            current_pos: input.pointer.interact_pos(),
        });
        clicked
            | update_mouse_middle_click_state(
                &mut self.mouse_middle_click_start,
                sample,
                surface,
                allow_start,
                now,
            )
    }

    pub(crate) fn apply_mouse_button(
        &mut self,
        ctx: &egui::Context,
        slot: MouseButtonSlot,
        surface: crate::app::ActionSurface,
        source: &'static str,
    ) -> Option<AddressBarNav> {
        self.dispatch_mouse_button(ctx, slot, surface, source)
            .navigation
    }

    /// Resolves and executes one mouse-slot press, returning the exact action that
    /// passed all shared validity/edit-mode gates. Native XButton hold state may
    /// arm only from this result, never from the configured slot alone.
    pub(crate) fn dispatch_mouse_button(
        &mut self,
        ctx: &egui::Context,
        slot: MouseButtonSlot,
        surface: crate::app::ActionSurface,
        source: &'static str,
    ) -> MouseButtonDispatchResult {
        self.dispatch_mouse_button_with_repeat(ctx, slot, surface, source, false)
    }

    /// Browser-key repeats keep their normal assignment behavior, but may not
    /// start a script. Resolve the assignment before applying that distinction.
    pub(crate) fn dispatch_mouse_button_with_repeat(
        &mut self,
        ctx: &egui::Context,
        slot: MouseButtonSlot,
        surface: crate::app::ActionSurface,
        source: &'static str,
        repeat: bool,
    ) -> MouseButtonDispatchResult {
        self.dispatch_mouse_button_with_repeat_and_screens(
            ctx,
            slot,
            surface,
            source,
            repeat,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        )
    }
    #[cfg(test)]
    pub(crate) fn dispatch_mouse_button_with_screens_for_test(
        &mut self,
        ctx: &egui::Context,
        slot: MouseButtonSlot,
        surface: crate::app::ActionSurface,
        source: &'static str,
        opened: &[crate::keymap::OperationScreenId],
    ) -> MouseButtonDispatchResult {
        self.dispatch_mouse_button_with_repeat_and_screens(
            ctx, slot, surface, source, false, opened,
        )
    }
    /// Resolve the same screen-owned or legacy binding used by button delivery.
    fn resolve_mouse_button_action(
        &self,
        context: RingShortcutContext,
        slot: MouseButtonSlot,
        opened: &[crate::keymap::OperationScreenId],
    ) -> (crate::assigned_route::AssignmentOrigin, RingActionId) {
        let screen = self.assignment_screen(context);
        self.resolve_input_origin(
            screen,
            crate::assigned_route::AssignmentSlot::Button(slot),
            crate::assigned_route::screen_for_context(context),
            opened,
        )
    }

    #[cfg(windows)]
    pub(super) fn native_mouse_button_allows_norm_off(&self, slot: MouseButtonSlot) -> bool {
        let context = self.ring_shortcut_context_for_surface(crate::app::ActionSurface::Viewer);
        let (_, action) = self.resolve_mouse_button_action(
            context,
            slot,
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        );
        matches!(action, RingActionId::Key(key) if self.preparation_allows_norm_off(key))
    }

    pub(crate) fn dispatch_mouse_button_with_repeat_and_screens(
        &mut self,
        ctx: &egui::Context,
        slot: MouseButtonSlot,
        surface: crate::app::ActionSurface,
        source: &'static str,
        repeat: bool,
        opened: &[crate::keymap::OperationScreenId],
    ) -> MouseButtonDispatchResult {
        self.note_input_surface(surface);
        let context = self.ring_shortcut_context_for_surface(surface);
        let (origin, action) = self.resolve_mouse_button_action(context, slot, opened);
        if repeat && action.script_slot_key_action().is_some() {
            return MouseButtonDispatchResult::default();
        }
        if !crate::assigned_route::runtime_action_allowed_with_screens(
            &action,
            origin.screen(),
            crate::assigned_route::AssignmentInput::MouseButton,
            opened,
        ) {
            crate::logger::log(format!(
                "[input-nav] source={source} ignored invalid mouse button action={} context={context:?}",
                action.as_str()
            ));
            return MouseButtonDispatchResult::default();
        }
        if let crate::assigned_route::AssignmentOrigin::Own(screen) = origin {
            if !Self::origin_action_allowed(
                origin,
                &action,
                crate::assigned_route::AssignmentInput::MouseButton,
            ) {
                return MouseButtonDispatchResult::default();
            }
            let mut result = MouseButtonDispatchResult::default();
            let dispatched = action.clone();
            let (navigation, executed) = self.apply_own_assigned_input(
                ctx,
                screen,
                action,
                source,
                repeat,
                RingScriptPhase::BeforeRender,
                &mut result.close_results,
            );
            result.navigation = navigation;
            result.dispatched_action = executed.then_some(dispatched);
            return result;
        }
        if !self.page_overview_ring_action_executable(context, &action) {
            return MouseButtonDispatchResult::default();
        }
        if mouse_button_action_blocked_by_edit_mode(self.is_overlay_edit_mode_active(), &action) {
            crate::logger::log(format!(
                "[input-nav] source={source} ignored mouse button action={} during edit mode",
                action.as_str()
            ));
            return MouseButtonDispatchResult::default();
        }
        if matches!(action, RingActionId::None | RingActionId::Unknown(_)) {
            return MouseButtonDispatchResult::default();
        }
        crate::logger::log(format!(
            "[input-nav] source={source} mouse_button={} action={} context={context:?}",
            slot.log_name(),
            action.as_str()
        ));
        let dispatched_action = action.clone();
        if let RingActionId::Key(key) = &action {
            let press = self.assigned_press(
                ctx,
                crate::assigned_route::screen_for_context(context),
                *key,
                self.gamepad_operation_for_navigation(ctx),
                repeat,
                source,
            );
            if !self.assigned_press_repeat_allowed(press) {
                return MouseButtonDispatchResult::default();
            }
            if press.surface.is_drawn() {
                return MouseButtonDispatchResult {
                    dispatched_action: Some(dispatched_action),
                    script_slot: Some(self.assigned_draw_input(press)),
                    ..Default::default()
                };
            }
            let mut result = MouseButtonDispatchResult {
                dispatched_action: Some(dispatched_action),
                ..Default::default()
            };
            match self.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender) {
                super::assigned_action::AssignedOutcome::Executed {
                    navigation,
                    close_results,
                } => {
                    result.navigation = navigation;
                    result.close_results = close_results;
                }
                super::assigned_action::AssignedOutcome::Rejected(reason) => crate::logger::log(
                    format!("Assigned action rejected: {}: {reason}", key.ini_name()),
                ),
                super::assigned_action::AssignedOutcome::Fullscreen { .. } => {
                    crate::logger::log("Immediate assigned input returned a draw result".to_owned())
                }
            }
            return result;
        }
        let script_slot = (context != RingShortcutContext::Grid
            && !self.operation_script_uses_native_video())
        .then(|| action.script_slot_key_action())
        .flatten()
        .and_then(super::operation_script_runtime::script_slot_number)
        .map(|slot| self.fullscreen_script_input(slot));
        let mut result = RingActionOutcome::default();
        result.navigation = self.apply_ring_action_in_phase(
            ctx,
            context,
            action,
            source,
            RingScriptPhase::DrawOwned,
            &mut result.close_results,
            repeat,
        );

        MouseButtonDispatchResult {
            navigation: result.navigation,
            close_results: result.close_results,
            dispatched_action: Some(dispatched_action),
            script_slot,
        }
    }

    fn apply_folder_history_nav(
        &mut self,
        forward: bool,
        source: &'static str,
    ) -> Option<AddressBarNav> {
        if self.block_gamepad_grid_folder_nav_for_detached_foreground(
            source,
            if forward {
                "history_forward"
            } else {
                "history_back"
            },
        ) {
            return None;
        }
        let nav = if forward {
            AddressBarNav::HistoryForward
        } else {
            AddressBarNav::HistoryBack
        };
        crate::logger::log(format!(
            "[input-nav] source={source} action=folder_history_{}",
            if forward { "forward" } else { "back" }
        ));
        Some(nav)
    }

    fn apply_ring_favorite_slot(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        source: &'static str,
    ) -> Option<AddressBarNav> {
        if self.is_snapshot_active() {
            self.show_feedback_warning(
                "スナップショット中は他のフォルダに移動できません".to_string(),
            );
            return None;
        }
        let Some(target) = self
            .settings
            .favorites
            .get(slot.saturating_sub(1))
            .map(|favorite| favorite.path.clone())
        else {
            self.show_feedback_warning(format!("お気に入り {slot} は未登録です"));
            return None;
        };
        if self.projected_viewer_session_open() {
            if self.try_close_fullscreen() {
                self.reveal_minimized_main_for_root_dialog(ctx);
            }
        }
        self.bump_input_seq(source, Some(&format!("favorite_slot={slot}")));
        ctx.request_repaint();
        Some(AddressBarNav::WorkerFavorite(target))
    }

    fn apply_ring_location_action(
        &mut self,
        ctx: &egui::Context,
        action: &RingActionId,
        source: &'static str,
    ) -> Option<AddressBarNav> {
        if self.location_jump_snapshot_blocked() {
            return None;
        }
        let target = if let Some(stars) = action.location_rating_stars() {
            LocationJumpTarget::Rating(stars)
        } else {
            match action {
                RingActionId::OpenLocationDriveList => LocationJumpTarget::DriveList,
                RingActionId::OpenLocationReadingHistory => LocationJumpTarget::ReadingHistory,
                RingActionId::OpenLocationBooksRoot => LocationJumpTarget::BooksRoot,
                RingActionId::OpenLocationDesktop => {
                    self.quick_location_target(crate::known_folders::desktop_dir(), "デスクトップ")?
                }
                RingActionId::OpenLocationPictures => {
                    self.quick_location_target(crate::known_folders::pictures_dir(), "ピクチャ")?
                }
                RingActionId::OpenLocationDownloads => self
                    .quick_location_target(crate::known_folders::downloads_dir(), "ダウンロード")?,
                _ => return None,
            }
        };
        self.location_jump_nav(ctx, target, source)
    }

    pub(crate) fn apply_location_navigation_key_action(
        &mut self,
        ctx: &egui::Context,
        action: KeyAction,
        source: &'static str,
    ) -> Option<AddressBarNav> {
        if let Some(slot) = action.favorite_slot_number() {
            return self.apply_ring_favorite_slot(ctx, slot, source);
        }
        if let Some(letter) = action.drive_letter() {
            return self.apply_ring_drive_letter(ctx, letter, source);
        }
        if action == KeyAction::GridOpenCurrentDriveRoot {
            return self.apply_current_drive_root(ctx, source);
        }
        if let Some(letter) = action.switch_drive_letter() {
            return self.apply_switch_drive_letter(ctx, letter, source);
        }
        if let Some(ring_action) = ring_location_action_for_key_action(action) {
            return self.apply_ring_location_action(ctx, &ring_action, source);
        }
        match action {
            KeyAction::GridFavoritePrev => self.apply_favorite_cycle_nav(ctx, false, source),
            KeyAction::GridFavoriteNext => self.apply_favorite_cycle_nav(ctx, true, source),
            _ => None,
        }
    }

    pub(crate) fn apply_pinned_tag_key_action(
        &mut self,
        action: KeyAction,
        source: &'static str,
    ) -> bool {
        let Some(slot) = action.pinned_tag_slot_number() else {
            return false;
        };
        let Some(name) = self
            .settings
            .tags
            .iter()
            .filter(|tag| tag.show_shortcut)
            .nth(slot.saturating_sub(1))
            .map(|tag| tag.name.clone())
        else {
            self.show_feedback_warning(format!("ピン留めタグ {slot} は未登録です"));
            return false;
        };
        self.bump_input_seq(source, Some(&format!("pinned_tag_slot={slot}")));
        // ピン留めタグ KeyAction は Grid コンテキスト専用 (keymap テストで固定) なので
        // 発火面はメイングリッド。
        //
        // 対象 0 件のときは `request_tag_toggle_for_selection` が黙って return するため、
        // ZIP / PDF のページやスタックを選んだ状態では何も起きず何も出なかった。
        // `T` (タグ付与ダイアログ) は同じ状況で「[タグ対象なし]」を出すので、答えを揃える
        // (docs/item-kind-capability-matrix.md §6-4)。
        if self
            .tag_target_paths(crate::app::ActionSurface::MainWindow)
            .is_empty()
        {
            self.show_feedback_warning("[タグ対象なし]".to_string());
            return false;
        }
        self.request_tag_toggle_for_selection(&name, crate::app::ActionSurface::MainWindow);
        true
    }

    pub(crate) fn apply_history_clear_key_action(
        &mut self,
        ctx: &egui::Context,
        action: KeyAction,
        source: &'static str,
    ) {
        let Some(ring_action) = ring_history_clear_action_for_key_action(action) else {
            return;
        };
        let _ = self.apply_ring_action(ctx, RingShortcutContext::Grid, ring_action, source);
    }

    fn apply_favorite_cycle_nav(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
        source: &'static str,
    ) -> Option<AddressBarNav> {
        if self.is_snapshot_active() {
            self.show_feedback_warning(
                "スナップショット中は他のフォルダに移動できません".to_string(),
            );
            return None;
        }
        let len = self.settings.favorites.len();
        if len == 0 {
            self.show_feedback_warning("お気に入りが登録されていません".to_string());
            return None;
        }
        let current = self.current_gamepad_favorite_index();
        let next = match (current, forward) {
            (Some(idx), true) => (idx + 1) % len,
            (Some(idx), false) => (idx + len - 1) % len,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        self.apply_ring_favorite_slot(ctx, next + 1, source)
    }

    fn quick_location_target(
        &mut self,
        path: Option<std::path::PathBuf>,
        label: &'static str,
    ) -> Option<LocationJumpTarget> {
        let Some(path) = path else {
            self.show_feedback_warning(format!("{label} が見つかりません"));
            return None;
        };
        let Some(resolved) = crate::folder_tree::resolve_openable_path(&path) else {
            self.show_feedback_warning(format!("場所が見つかりません: {}", path.display()));
            return None;
        };
        Some(LocationJumpTarget::Physical(resolved))
    }

    fn apply_tree_folder_nav(&mut self, ctx: &egui::Context, forward: bool, source: &'static str) {
        if let Some(fs_idx) = self.fullscreen_idx {
            let native_toast = self.current_fullscreen_is_video(fs_idx);
            self.bump_input_seq(
                source,
                Some(if forward { "tree_forward" } else { "tree_back" }),
            );
            self.handle_fullscreen_ctrl_nav_context(ctx, fs_idx, forward, native_toast);
        } else {
            if self.block_gamepad_grid_folder_nav_for_detached_foreground(
                source,
                if forward { "tree_forward" } else { "tree_back" },
            ) {
                return;
            }
            self.handle_grid_tree_folder_nav(ctx, forward, source);
        }
    }

    fn handle_grid_tree_folder_nav(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
        source: &'static str,
    ) {
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("grid_tree_folder_navigation");
            return;
        }
        self.bump_input_seq(
            source,
            Some(if forward { "tree_forward" } else { "tree_back" }),
        );
        let in_local_search = self.show_search_bar;
        let in_favsearch = self.favsearch.active;
        let in_global_search = self.global_search.active;
        let in_global_search_drilled = in_global_search && self.global_search.drill.is_some();

        if self.is_snapshot_active() {
            let _ = self.snapshot_navigate_grid(forward);
        } else if in_global_search_drilled {
            self.global_search_ctrl_nav(forward);
        } else if in_global_search {
        } else if in_local_search {
            self.cancel_pending_folder_nav();
        } else if in_favsearch {
            self.favsearch_ctrl_nav(forward);
        } else if self.route_tag_view_grid_book_navigation(ctx, forward) {
        } else if self.items_are_subfolder_expansion_view {
            self.cancel_pending_folder_nav();
        } else if self.zip_nav_handle_ctrl_updown(forward) {
        } else if self.start_list_origin_grid_navigation(ctx, forward, false) {
        } else if let Some(cur) = self.effective_folder() {
            self.start_folder_nav(cur, forward, FolderNavMode::Grid);
        }
    }

    fn apply_sibling_folder_nav(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
        source: &'static str,
    ) {
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("sibling_folder_navigation");
            return;
        }
        if let Some(fs_idx) = self.fullscreen_idx {
            self.bump_input_seq(
                source,
                Some(if forward {
                    "sibling_forward"
                } else {
                    "sibling_back"
                }),
            );
            let native_toast = self.current_fullscreen_is_video(fs_idx);
            self.handle_fullscreen_sibling_nav_context(ctx, fs_idx, forward, native_toast);
        } else {
            if self.block_gamepad_grid_folder_nav_for_detached_foreground(
                source,
                if forward {
                    "sibling_forward"
                } else {
                    "sibling_back"
                },
            ) {
                return;
            }
            self.bump_input_seq(
                source,
                Some(if forward {
                    "sibling_forward"
                } else {
                    "sibling_back"
                }),
            );
            if self.is_snapshot_active() {
                let _ = self.snapshot_navigate_grid_page(forward);
            } else if self.global_search.active || self.favsearch.active {
            } else if self.show_search_bar {
                self.cancel_pending_folder_nav();
            } else if self.route_tag_view_grid_book_navigation(ctx, forward) {
            } else if self.items_are_subfolder_expansion_view || self.items_are_smart_folder_view {
                self.cancel_pending_folder_nav();
            } else if self.start_list_origin_grid_navigation(ctx, forward, true) {
            } else if let Some(cur) = self.effective_folder() {
                self.start_folder_nav(cur, forward, FolderNavMode::SiblingGrid);
            }
        }
    }

    fn block_gamepad_grid_folder_nav_for_detached_foreground(
        &mut self,
        source: &'static str,
        detail: &'static str,
    ) -> bool {
        #[cfg(windows)]
        if self.active_detached_viewer_has_foreground() {
            self.bump_input_seq(source, Some(detail));
            self.cancel_pending_folder_nav();
            self.show_feedback_warning(
                Self::nav_noop_title(
                    &self.keymap,
                    crate::ui_fullscreen::FsNavNoOpReason::DetachedIndependent,
                )
                .to_string(),
            );
            return true;
        }

        let _ = (source, detail);
        false
    }

    pub(crate) fn apply_ring_action(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
        action: RingActionId,
        source: &'static str,
    ) -> RingActionOutcome {
        let mut result = RingActionOutcome::default();
        let phase =
            if context != RingShortcutContext::Grid && matches!(action, RingActionId::Key(_)) {
                RingScriptPhase::BeforeRender
            } else {
                RingScriptPhase::DrawOwned
            };
        result.navigation = self.apply_ring_action_in_phase(
            ctx,
            context,
            action,
            source,
            phase,
            &mut result.close_results,
            false,
        );
        result
    }

    #[cfg(test)]
    pub(crate) fn apply_ring_action_before_fullscreen_render(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
        action: RingActionId,
        source: &'static str,
    ) -> RingActionOutcome {
        let mut result = RingActionOutcome::default();
        result.navigation = self.apply_ring_action_in_phase(
            ctx,
            context,
            action,
            source,
            RingScriptPhase::BeforeRender,
            &mut result.close_results,
            false,
        );
        result
    }

    fn apply_ring_action_in_phase(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
        action: RingActionId,
        source: &'static str,
        phase: RingScriptPhase,
        close_results: &mut super::ViewerCloseResults,
        repeat: bool,
    ) -> Option<AddressBarNav> {
        if context == RingShortcutContext::Grid && self.detached_viewer_editing_blocks_grid_input()
        {
            self.notify_detached_viewer_editing_grid_input_blocked(ctx);
            return None;
        }
        if let Some(key) = action.script_slot_key_action() {
            let slot = super::operation_script_runtime::script_slot_number(key)?;
            return self.apply_ring_script_slot(ctx, context, slot, phase, close_results);
        }
        // These alternate input routes share Depth's fullscreen restrictions.
        // Panorama keeps its released ring behavior; its key restrictions remain separate.
        if context == RingShortcutContext::ImageFullscreen
            && self.fullscreen_idx.is_some_and(|idx| {
                self.fs_exclusive_view_active(idx)
                    == Some(crate::fs_exclusive_view::ExclusiveViewKind::Depth)
            })
        {
            match &action {
                RingActionId::ImageToggleMetadata => {
                    self.toggle_depth_panel(ctx);
                    ctx.request_repaint();
                    return None;
                }
                RingActionId::ImageZoomMode
                | RingActionId::ImagePixelGrid
                | RingActionId::ImageComparePin => return None,
                _ => {}
            }
        }
        if self.page_overview.session().is_some() && context == RingShortcutContext::ImageFullscreen
        {
            if self.page_overview_ring_action_executable(context, &action)
                && let Some(key_action) = action.page_overview_key_action()
            {
                self.execute_page_overview_key_action(ctx, &key_action);
            }
            return None;
        }
        if context == RingShortcutContext::Grid
            && !self.grid_item_input_allowed()
            && !grid_ring_action_allowed_during_refresh(&action)
        {
            return None;
        }
        if let Some(key_action) = action.saved_group_key_action() {
            // Admission must precede close. The lease is only a check here;
            // apply_saved_group_key_action reacquires the post-close grid source.
            self.saved_group_open_source_if_allowed(key_action)?;
            if self.projected_viewer_session_open() {
                #[cfg(windows)]
                let close_failed = match self.close_fullscreen_to_completion(ctx) {
                    Ok(()) => false,
                    Err(error) => {
                        crate::logger::log(format!(
                            "[saved-group] fullscreen close failed: {error:?}"
                        ));
                        true
                    }
                };
                #[cfg(not(windows))]
                let close_failed = {
                    self.close_fullscreen();
                    false
                };
                if close_failed || self.projected_viewer_session_open() {
                    crate::logger::log("[saved-group] fullscreen remained open; request rejected");
                    self.show_feedback_warning(
                        "全画面を閉じられなかったため開けませんでした".into(),
                    );
                    return None;
                }
                self.reveal_minimized_main_for_root_dialog(ctx);
            }
            return self.apply_saved_group_key_action(ctx, key_action);
        }
        if let Some(slot) = action.favorite_slot_number() {
            return self.apply_ring_favorite_slot(ctx, slot, source);
        }
        if let Some(letter) = action.drive_letter() {
            return self.apply_ring_drive_letter(ctx, letter, source);
        }
        if action.location_rating_stars().is_some()
            || matches!(
                action,
                RingActionId::OpenLocationDriveList
                    | RingActionId::OpenLocationReadingHistory
                    | RingActionId::OpenLocationBooksRoot
                    | RingActionId::OpenLocationDesktop
                    | RingActionId::OpenLocationPictures
                    | RingActionId::OpenLocationDownloads
            )
        {
            return self.apply_ring_location_action(ctx, &action, source);
        }

        match action {
            RingActionId::Key(action) => {
                if context == RingShortcutContext::Grid
                    || context == RingShortcutContext::ImageFullscreen
                    || context == RingShortcutContext::VideoFullscreen
                {
                    let outcome = self.run_assigned_action(
                        ctx,
                        self.assigned_press(
                            ctx,
                            crate::assigned_route::screen_for_context(context),
                            action,
                            self.gamepad_operation_for_navigation(ctx),
                            repeat,
                            source,
                        ),
                        RingScriptPhase::BeforeRender,
                    );
                    return match outcome {
                        super::assigned_action::AssignedOutcome::Executed {
                            navigation,
                            close_results: closed,
                        } => {
                            close_results.merge(closed);
                            navigation
                        }
                        super::assigned_action::AssignedOutcome::Rejected(reason) => {
                            crate::logger::log(format!(
                                "Assigned action rejected: {}: {reason}",
                                action.ini_name()
                            ));
                            None
                        }
                        super::assigned_action::AssignedOutcome::Fullscreen { .. } => {
                            crate::logger::log(
                                "Immediate assigned input returned a draw result".to_owned(),
                            );
                            None
                        }
                    };
                }
                crate::logger::log(format!(
                    "Unconnected assigned action: {}",
                    action.ini_name()
                ));
                None
            }
            RingActionId::None | RingActionId::Unknown(_) => None,
            // Script slots are routed above, before ordinary ring action dispatch.
            RingActionId::ScriptSlot1
            | RingActionId::ScriptSlot2
            | RingActionId::ScriptSlot3
            | RingActionId::ScriptSlot4
            | RingActionId::ScriptSlot5
            | RingActionId::ScriptSlot6
            | RingActionId::ScriptSlot7
            | RingActionId::ScriptSlot8
            | RingActionId::ScriptSlot9
            | RingActionId::ScriptSlot10
            | RingActionId::ScriptSlot11
            | RingActionId::ScriptSlot12
            | RingActionId::ScriptSlot13
            | RingActionId::ScriptSlot14
            | RingActionId::ScriptSlot15
            | RingActionId::ScriptSlot16
            | RingActionId::ScriptSlot17
            | RingActionId::ScriptSlot18
            | RingActionId::ScriptSlot19
            | RingActionId::ScriptSlot20 => None,
            action @ (RingActionId::CopyFiles
            | RingActionId::ImageCopyPath
            | RingActionId::ImageCopyFileName
            | RingActionId::ImageCopyToClipboard
            | RingActionId::CopyEditedImage) => {
                let key = match (context, action) {
                    (RingShortcutContext::Grid, RingActionId::CopyFiles) => {
                        KeyAction::GridCopyFiles
                    }
                    (RingShortcutContext::Grid, RingActionId::ImageCopyPath) => {
                        KeyAction::GridCopyPath
                    }
                    (RingShortcutContext::Grid, RingActionId::ImageCopyFileName) => {
                        KeyAction::GridCopyFileName
                    }
                    (RingShortcutContext::Grid, RingActionId::ImageCopyToClipboard) => {
                        KeyAction::GridCopyImage
                    }
                    (RingShortcutContext::Grid, RingActionId::CopyEditedImage) => {
                        KeyAction::GridCopyEditedImage
                    }
                    (RingShortcutContext::ImageFullscreen, RingActionId::CopyFiles) => {
                        KeyAction::FsCopyFiles
                    }
                    (RingShortcutContext::ImageFullscreen, RingActionId::ImageCopyPath) => {
                        KeyAction::FsCopyPath
                    }
                    (RingShortcutContext::ImageFullscreen, RingActionId::ImageCopyFileName) => {
                        KeyAction::FsCopyFileName
                    }
                    (RingShortcutContext::ImageFullscreen, RingActionId::ImageCopyToClipboard) => {
                        KeyAction::FsCopyImage
                    }
                    (RingShortcutContext::ImageFullscreen, RingActionId::CopyEditedImage) => {
                        KeyAction::FsCopyEditedImage
                    }
                    _ => return None,
                };
                self.execute_copy_key_action(ctx, key);
                None
            }
            RingActionId::ImagePageOverview => {
                if context == RingShortcutContext::ImageFullscreen {
                    self.execute_page_overview_key_action(ctx, &KeyAction::FsPageOverviewToggle);
                }
                None
            }
            RingActionId::ToggleDetachedViewer => {
                self.toggle_detached_viewer_mode();
                None
            }
            RingActionId::ToggleWindowMode => {
                self.apply_ring_toggle_window_mode(ctx, context);
                None
            }
            RingActionId::ToggleMaximize => {
                self.toggle_main_window_maximized(ctx);
                None
            }
            RingActionId::MinimizeWindow => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record("d3:MinimizeWindow".into());
                self.apply_ring_minimize_window(ctx, context);
                None
            }
            RingActionId::CloseMainWindow if context == RingShortcutContext::Grid => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record("d3:CloseMainWindow".into());
                self.request_main_window_close(ctx);
                None
            }
            RingActionId::QuitApplication => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record("d3:QuitApplication".into());
                self.request_application_quit(ctx);
                None
            }
            RingActionId::CloseFullscreen
                if matches!(
                    context,
                    RingShortcutContext::ImageFullscreen | RingShortcutContext::VideoFullscreen
                ) =>
            {
                close_results.merge(self.apply_ring_close_fullscreen(ctx, context));
                None
            }
            RingActionId::CycleFavorite => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record("d3:CycleFavorite".into());
                self.handle_gamepad_start(
                    ctx,
                    if context == RingShortcutContext::Grid {
                        crate::app::ActionSurface::MainWindow
                    } else {
                        crate::app::ActionSurface::Viewer
                    },
                )
            }
            RingActionId::AddToBook => {
                self.apply_ring_add_to_book(ctx, context);
                None
            }
            RingActionId::AddToCollection => {
                self.apply_ring_add_to_collection(context);
                None
            }
            RingActionId::PinRepresentativeThumb => {
                self.apply_ring_pin_representative_thumb(ctx, context);
                None
            }
            RingActionId::GridOrganizeFiles if context == RingShortcutContext::Grid => {
                self.request_file_organize_dialog(None);
                None
            }
            RingActionId::OpenPreferences if context == RingShortcutContext::Grid => {
                self.show_preferences = true;
                None
            }
            RingActionId::OpenOperationCustomize if context == RingShortcutContext::Grid => {
                self.show_operation_customize = true;
                None
            }
            RingActionId::ClearSearchInputHistory if context == RingShortcutContext::Grid => {
                self.execute_clear_search_input_history();
                None
            }
            RingActionId::ClearReadingHistory if context == RingShortcutContext::Grid => {
                self.request_clear_reading_history();
                None
            }
            RingActionId::ClearRecentFolders if context == RingShortcutContext::Grid => {
                self.execute_clear_recent_folders();
                None
            }
            RingActionId::ClearQuickFolderSlots if context == RingShortcutContext::Grid => {
                self.execute_clear_quick_folder_slots();
                None
            }
            RingActionId::GridToggleDetails if context == RingShortcutContext::Grid => {
                self.toggle_grid_details_view();
                None
            }
            RingActionId::GridToggleSnapshotLock if context == RingShortcutContext::Grid => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record(
                    "d3:GridToggleSnapshotLock".into(),
                );
                if let Some(reason) = self.snapshot_button_disabled_reason() {
                    self.show_feedback_warning(reason.to_string());
                } else {
                    let label = self.infer_snapshot_source_label();
                    self.toggle_snapshot(label);
                }
                None
            }
            RingActionId::GridToggleCheck if context == RingShortcutContext::Grid => {
                self.toggle_selected_grid_check();
                None
            }
            RingActionId::GridSelectAll if context == RingShortcutContext::Grid => {
                self.execute_grid_select_all();
                None
            }
            RingActionId::GridOpenSelectedAsPage if context == RingShortcutContext::Grid => self
                .open_selected_grid_container_with_mode(
                    ctx,
                    GridContainerOpenMode::PageFullscreen,
                    source,
                ),
            RingActionId::GridOpenSelectedAsList if context == RingShortcutContext::Grid => self
                .open_selected_grid_container_with_mode(
                    ctx,
                    GridContainerOpenMode::PageList,
                    source,
                ),
            RingActionId::GridScrollTop if context == RingShortcutContext::Grid => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record("d3:GridScrollTop".into());
                self.request_grid_scroll(ctx, GridScrollIntent::Top, source);
                None
            }
            RingActionId::GridScrollBottom if context == RingShortcutContext::Grid => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record("d3:GridScrollBottom".into());
                self.request_grid_scroll(ctx, GridScrollIntent::Bottom, source);
                None
            }
            RingActionId::GridMoveFirst if context == RingShortcutContext::Grid => {
                self.move_grid_selection_to_edge(ctx, GridSelectionEdge::First, source);
                None
            }
            RingActionId::GridMoveLast if context == RingShortcutContext::Grid => {
                self.move_grid_selection_to_edge(ctx, GridSelectionEdge::Last, source);
                None
            }
            RingActionId::GridColumnCount1 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(1);
                None
            }
            RingActionId::GridColumnCount2 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(2);
                None
            }
            RingActionId::GridColumnCount3 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(3);
                None
            }
            RingActionId::GridColumnCount4 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(4);
                None
            }
            RingActionId::GridColumnCount5 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(5);
                None
            }
            RingActionId::GridColumnCount6 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(6);
                None
            }
            RingActionId::GridColumnCount7 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(7);
                None
            }
            RingActionId::GridColumnCount8 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(8);
                None
            }
            RingActionId::GridColumnCount9 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(9);
                None
            }
            RingActionId::GridColumnCount10 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(10);
                None
            }
            RingActionId::GridColumnCount11 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(11);
                None
            }
            RingActionId::GridColumnCount12 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(12);
                None
            }
            RingActionId::GridColumnCount13 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(13);
                None
            }
            RingActionId::GridColumnCount14 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(14);
                None
            }
            RingActionId::GridColumnCount15 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(15);
                None
            }
            RingActionId::GridColumnCount16 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(16);
                None
            }
            RingActionId::GridColumnCount17 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(17);
                None
            }
            RingActionId::GridColumnCount18 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(18);
                None
            }
            RingActionId::GridColumnCount19 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(19);
                None
            }
            RingActionId::GridColumnCount20 if context == RingShortcutContext::Grid => {
                self.apply_ring_grid_column_count(20);
                None
            }
            RingActionId::GridHistoryBack => self.apply_folder_history_nav(false, source),
            RingActionId::GridHistoryForward => self.apply_folder_history_nav(true, source),
            RingActionId::GridParentFolder if context == RingShortcutContext::Grid => {
                self.handle_gamepad_grid_back()
            }
            RingActionId::GridPhysicalParentFolder if context == RingShortcutContext::Grid => {
                self.handle_grid_physical_parent_action()
            }
            RingActionId::TreeFolderPrev => {
                self.apply_tree_folder_nav(ctx, false, source);
                None
            }
            RingActionId::TreeFolderNext => {
                self.apply_tree_folder_nav(ctx, true, source);
                None
            }
            RingActionId::SiblingFolderPrev => {
                self.apply_sibling_folder_nav(ctx, false, source);
                None
            }
            RingActionId::SiblingFolderNext => {
                self.apply_sibling_folder_nav(ctx, true, source);
                None
            }
            RingActionId::ImageHome if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.handle_fullscreen_boundary_jump(ctx, fs_idx, false, source);
                }
                None
            }
            RingActionId::ImageEnd if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.handle_fullscreen_boundary_jump(ctx, fs_idx, true, source);
                }
                None
            }
            RingActionId::ImageSpreadShiftLeft
                if context == RingShortcutContext::ImageFullscreen =>
            {
                let dir = self.visual_spread_shift_dir(false);
                self.apply_ring_image_spread_shift(ctx, dir, source);
                None
            }
            RingActionId::ImageSpreadShiftRight
                if context == RingShortcutContext::ImageFullscreen =>
            {
                let dir = self.visual_spread_shift_dir(true);
                self.apply_ring_image_spread_shift(ctx, dir, source);
                None
            }
            RingActionId::ImageSpreadShiftPrev
                if context == RingShortcutContext::ImageFullscreen =>
            {
                self.apply_ring_image_spread_shift(ctx, -1, source);
                None
            }
            RingActionId::ImageSpreadShiftNext
                if context == RingShortcutContext::ImageFullscreen =>
            {
                self.apply_ring_image_spread_shift(ctx, 1, source);
                None
            }
            RingActionId::ImageSpreadStepPrev | RingActionId::ImageSpreadStepNext
                if context == RingShortcutContext::ImageFullscreen =>
            {
                let dir = if action == RingActionId::ImageSpreadStepNext {
                    1
                } else {
                    -1
                };
                self.apply_ring_image_spread_step(ctx, dir, source);
                None
            }
            RingActionId::ImageRotateLeft if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    if self.current_fullscreen_spread_is_double(fs_idx) {
                        self.show_feedback_warning("見開き表示中は回転できません".to_string());
                    } else {
                        self.rotate_image_ccw(fs_idx);
                    }
                }
                None
            }
            RingActionId::ImageRotateRight if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    if self.current_fullscreen_spread_is_double(fs_idx) {
                        self.show_feedback_warning("見開き表示中は回転できません".to_string());
                    } else {
                        self.rotate_image_cw(fs_idx);
                    }
                }
                None
            }
            RingActionId::ImageCapture if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.save_image_capture_to_file(ctx, fs_idx);
                }
                None
            }
            RingActionId::ImageToggleMetadata
                if context == RingShortcutContext::ImageFullscreen =>
            {
                if self.fullscreen_idx.is_some() {
                    self.cycle_fs_side_panel_mode();
                }
                None
            }
            RingActionId::ImageSlideshow if context == RingShortcutContext::ImageFullscreen => {
                self.toggle_ring_slideshow();
                None
            }
            RingActionId::ImageZoomMode if context == RingShortcutContext::ImageFullscreen => {
                #[cfg(test)]
                crate::ui_fullscreen::root_key_effect_probe::record("d3:ImageZoomMode".into());
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.toggle_fs_zoom_mode_action(ctx, fs_idx);
                }
                None
            }
            RingActionId::ImagePixelGrid if context == RingShortcutContext::ImageFullscreen => {
                self.fs_pixel_grid_enabled = !self.fs_pixel_grid_enabled;
                self.show_feedback_toast(if self.fs_pixel_grid_enabled {
                    "[ピクセルグリッド ON]".to_string()
                } else {
                    "[ピクセルグリッド OFF]".to_string()
                });
                None
            }
            RingActionId::ImageFitModeCycle if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.cycle_fullscreen_fit_mode(ctx, fs_idx);
                }
                None
            }
            RingActionId::ImageBackgroundCycle
                if context == RingShortcutContext::ImageFullscreen =>
            {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.cycle_ring_transparent_background(fs_idx);
                }
                None
            }
            RingActionId::ImageComparePin if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.toggle_compare_pin_from_current(ctx, fs_idx);
                }
                None
            }
            RingActionId::ImageOpenFolder if context == RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx
                    && !self.open_context_folder_in_explorer(fs_idx)
                {
                    self.show_feedback_warning("フォルダを開けません".to_string());
                }
                None
            }
            action @ (RingActionId::VideoSeekBackSmall
            | RingActionId::VideoSeekForwardSmall
            | RingActionId::VideoSeekBackMedium
            | RingActionId::VideoSeekForwardMedium
            | RingActionId::VideoSeekBackLarge
            | RingActionId::VideoSeekForwardLarge)
                if context == RingShortcutContext::VideoFullscreen =>
            {
                let (step, forward) =
                    video_seek_ring_action(&action).expect("guarded video seek ring action");
                if let Some(fs_idx) = self.fullscreen_idx {
                    let seconds = self.settings.video_seek_seconds(step);
                    let delta_secs = if forward { seconds } else { -seconds };
                    if self.fs_music_view_active(fs_idx) {
                        self.music_seek_relative(fs_idx, delta_secs);
                    } else {
                        #[cfg(windows)]
                        self.native_video_seek_relative_with_hint(fs_idx, delta_secs);
                        #[cfg(not(windows))]
                        if let Some(crate::fs_animation::FsCacheEntry::Video { player, .. }) =
                            self.fs_cache.get(&fs_idx)
                        {
                            let _ = player.seek_relative(
                                delta_secs,
                                crate::video::SeekPlayback::PreserveIntent,
                                crate::video::SeekOrigin::User,
                            );
                        }
                    }
                }
                None
            }
            RingActionId::VideoCapture if context == RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.save_video_frame_to_file(ctx, fs_idx);
                }
                None
            }
            RingActionId::VideoMute if context == RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx
                    && self.toggle_video_session_mute_for_fs_idx(fs_idx)
                {
                    #[cfg(windows)]
                    self.request_native_video_hud_repaint(ctx);
                }
                None
            }
            RingActionId::VideoLoop if context == RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    // 音楽ビュー (音声ファイル / 動画→音声モード) は loop target 再計算を伴う
                    // 音楽用 helper を通す。native helper だと music_bookmarks / loop_target が
                    // stale になりブックマークループ判定が崩れる (Codex P2)。
                    if self.fs_music_view_active(fs_idx) {
                        self.cycle_music_loop_mode(ctx, fs_idx);
                    } else {
                        // native presenter 経路 (app/native_video.rs) は cfg(windows)。
                        #[cfg(windows)]
                        self.cycle_native_video_loop_common(ctx, fs_idx);
                    }
                }
                None
            }
            RingActionId::VideoBookmark if context == RingShortcutContext::VideoFullscreen => {
                // 音楽ビューは music_bookmarks が正本。native bookmark 経路は音楽パネル /
                // タイムラインへ反映されないので音楽 helper に分岐する (Codex P2)。
                if let Some(fs_idx) = self.fullscreen_idx
                    && self.fs_music_view_active(fs_idx)
                {
                    self.add_music_bookmark_at_current(fs_idx);
                } else {
                    self.add_ring_video_bookmark(ctx);
                }
                None
            }
            RingActionId::VideoMarkerPrev if context == RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    if self.fs_music_view_active(fs_idx) {
                        self.music_marker_jump(fs_idx, false);
                    } else {
                        self.jump_ring_video_marker(fs_idx, false);
                    }
                }
                None
            }
            RingActionId::VideoMarkerNext if context == RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    if self.fs_music_view_active(fs_idx) {
                        self.music_marker_jump(fs_idx, true);
                    } else {
                        self.jump_ring_video_marker(fs_idx, true);
                    }
                }
                None
            }
            RingActionId::VideoTileMode if context == RingShortcutContext::VideoFullscreen => {
                // タイル表示は native presenter 前提。音楽ビュー (音声 / 動画→音声モード) では
                // presenter が無い / hidden なので無効化する (Codex P3)。
                if self
                    .fullscreen_idx
                    .is_some_and(|i| self.fs_music_view_active(i))
                {
                    self.show_music_feedback(
                        self.fullscreen_idx,
                        "タイル表示は動画のみ対応です".to_string(),
                        crate::feedback::FeedbackKind::Warning,
                    );
                } else {
                    self.toggle_ring_video_tile_mode(ctx);
                }
                None
            }
            RingActionId::VideoExternalPlayer
                if context == RingShortcutContext::VideoFullscreen =>
            {
                if let Some(fs_idx) = self.fullscreen_idx
                    && let Some(GridItem::Video(path)) = self.items.get(fs_idx)
                {
                    crate::ui_helpers::open_external_player(path);
                }
                None
            }
            _ => None,
        }
    }

    fn apply_ring_script_slot(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
        slot: u8,
        phase: RingScriptPhase,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        use super::operation_script_runtime::{ScriptInputSurface, ScriptRunResult};
        match context {
            RingShortcutContext::Grid => {
                match self.run_script_slot(ctx, slot, ScriptInputSurface::Grid, false) {
                    ScriptRunResult::Grid { nav, .. } => nav,
                    _ => None,
                }
            }
            RingShortcutContext::ImageFullscreen => {
                if matches!(phase, RingScriptPhase::DrawOwned) {
                    // Stage 2b returns the request to the draw owner. Never run
                    // through the pre-render finisher from inside its render pass.
                    return None;
                }
                let fs_idx = self.fullscreen_idx?;
                let mut action = crate::ui_fullscreen::FsKeyAction::default();
                let feedback =
                    self.run_fullscreen_script_slot_for_action(ctx, slot, &mut action, &mut None);
                close_results.merge(self.finish_fullscreen_key_action(ctx, fs_idx, action));
                self.notify_fullscreen_script_feedback(feedback);
                None
            }
            RingShortcutContext::VideoFullscreen => {
                if self.operation_script_uses_native_video() {
                    // Native operations finish here, including their ordinary
                    // navigation/close handling. Do not also return a draw request.
                    let result = self.run_script_slot(ctx, slot, ScriptInputSurface::Viewer, false);
                    #[cfg(windows)]
                    close_results.detached.extend(result.detached_close_owner());
                    return None;
                }
                if matches!(phase, RingScriptPhase::DrawOwned) {
                    return None;
                }
                let fs_idx = self.fullscreen_idx?;
                let mut action = crate::ui_fullscreen::FsKeyAction::default();
                let feedback =
                    self.run_fullscreen_script_slot_for_action(ctx, slot, &mut action, &mut None);
                close_results.merge(self.finish_fullscreen_key_action(ctx, fs_idx, action));
                self.notify_fullscreen_script_feedback(feedback);
                None
            }
        }
    }

    fn apply_right_drag_action_in_phase(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
        action: RingActionId,
        source: &'static str,
        phase: RingScriptPhase,
        script_slot: &mut Option<crate::ui_fullscreen::FsScriptRequest>,
        close_results: &mut super::ViewerCloseResults,
    ) -> Option<AddressBarNav> {
        if matches!(phase, RingScriptPhase::DrawOwned)
            && context != RingShortcutContext::Grid
            && !self.operation_script_uses_native_video()
            && let Some(slot) = action
                .script_slot_key_action()
                .and_then(super::operation_script_runtime::script_slot_number)
        {
            *script_slot = Some(self.fullscreen_script_input(slot));
            return None;
        }
        if let RingActionId::Key(key) = &action {
            let press = self.assigned_press(
                ctx,
                crate::assigned_route::screen_for_context(context),
                *key,
                self.gamepad_operation_for_navigation(ctx),
                false,
                source,
            );
            if matches!(phase, RingScriptPhase::DrawOwned) && press.surface.is_drawn() {
                *script_slot = Some(self.assigned_draw_input(press));
                return None;
            }
            return match self.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender) {
                super::assigned_action::AssignedOutcome::Executed {
                    navigation,
                    close_results: closed,
                } => {
                    close_results.merge(closed);
                    navigation
                }
                super::assigned_action::AssignedOutcome::Rejected(reason) => {
                    crate::logger::log(format!(
                        "Assigned action rejected: {}: {reason}",
                        key.ini_name()
                    ));
                    None
                }
                super::assigned_action::AssignedOutcome::Fullscreen { .. } => {
                    crate::logger::log(
                        "Immediate assigned input returned a draw result".to_owned(),
                    );
                    None
                }
            };
        }
        self.apply_ring_action_in_phase(ctx, context, action, source, phase, close_results, false)
    }

    fn apply_ring_grid_column_count(&mut self, cols: usize) {
        self.set_grid_view_mode(crate::settings::GridViewMode::Thumbnail);
        if cols != self.settings.grid_cols {
            self.settings.grid_cols = cols;
            self.settings.save();
        }
    }

    fn apply_ring_toggle_window_mode(&mut self, ctx: &egui::Context, context: RingShortcutContext) {
        match context {
            RingShortcutContext::ImageFullscreen => {
                #[cfg(windows)]
                {
                    if self.viewer_session_is_detached() {
                        self.toggle_detached_viewer_borderless_fullscreen(ctx);
                    } else {
                        self.toggle_still_window_mode();
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = ctx;
                    self.show_feedback_warning("この操作は Windows でのみ利用できます".to_string());
                }
            }
            RingShortcutContext::VideoFullscreen => {
                // native presenter 経路 (app/native_video.rs) は cfg(windows)。
                #[cfg(windows)]
                self.toggle_video_window_mode_for_input(ctx);
            }
            RingShortcutContext::Grid => {}
        }
    }

    fn apply_ring_close_fullscreen(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
    ) -> super::ViewerCloseResults {
        let mut close_results = super::ViewerCloseResults::default();
        match context {
            RingShortcutContext::ImageFullscreen => {
                let detached = self.viewer_session_is_detached();
                let result = self.handle_fullscreen_close_request_owned();
                #[cfg(windows)]
                close_results.detached.extend(result.detached_close_owner);
                self.route_fullscreen_close_entry_focus(
                    ctx,
                    result.outcome,
                    !detached,
                    "gamepad::apply_ring_close_fullscreen",
                );
                ctx.request_repaint();
            }
            RingShortcutContext::VideoFullscreen => {
                #[cfg(windows)]
                close_results
                    .detached
                    .extend(self.close_fullscreen_to_page_list_for_user());
                #[cfg(not(windows))]
                self.close_fullscreen_to_page_list();
                ctx.request_repaint();
            }
            RingShortcutContext::Grid => {}
        }
        close_results
    }

    fn request_grid_scroll(
        &mut self,
        ctx: &egui::Context,
        intent: GridScrollIntent,
        source: &'static str,
    ) {
        self.grid_scroll.request_edge(intent);
        self.bump_input_seq(
            source,
            Some(match intent {
                GridScrollIntent::Top => "grid_scroll_top",
                GridScrollIntent::Bottom => "grid_scroll_bottom",
            }),
        );
        request_ring_overlay_repaint(ctx);
    }

    pub(crate) fn move_grid_selection_to_edge(
        &mut self,
        ctx: &egui::Context,
        edge: GridSelectionEdge,
        source: &'static str,
    ) {
        let target = match edge {
            GridSelectionEdge::First => self.current_grid_order().first(),
            GridSelectionEdge::Last => self.current_grid_order().last(),
        }
        .copied();
        self.move_grid_cursor(
            target,
            if target.is_some() {
                crate::app::GridCursorIntent::Explicit(GridCursorMove::Move)
            } else {
                crate::app::GridCursorIntent::ExplicitKeep
            },
        );
        if target.is_none() {
            return;
        }
        self.grid_scroll.set_reveal_requested(true);
        self.update_last_selected_image();
        self.bump_input_seq(
            source,
            Some(match edge {
                GridSelectionEdge::First => "grid_move_first",
                GridSelectionEdge::Last => "grid_move_last",
            }),
        );
        request_ring_overlay_repaint(ctx);
    }

    pub(crate) fn execute_ring_command_key_action(
        &mut self,
        ctx: &egui::Context,
        key: KeyAction,
    ) -> Option<AddressBarNav> {
        use crate::keymap::{KeyContext, OperationScreenId};
        let context = if key.context() == KeyContext::Grid {
            RingShortcutContext::Grid
        } else if key == KeyAction::FsZoomModeToggle {
            RingShortcutContext::ImageFullscreen
        } else if self.fullscreen_idx.is_some_and(|idx| {
            matches!(
                self.items.get(idx),
                Some(GridItem::Video(_) | GridItem::Audio(_))
            )
        }) {
            RingShortcutContext::VideoFullscreen
        } else {
            RingShortcutContext::ImageFullscreen
        };
        let screen = match context {
            RingShortcutContext::Grid => OperationScreenId::Grid,
            RingShortcutContext::ImageFullscreen => OperationScreenId::Image,
            RingShortcutContext::VideoFullscreen => OperationScreenId::Video,
        };
        if matches!(
            key,
            KeyAction::GridOpenFavoritePicker | KeyAction::FsOpenFavoritePicker
        ) {
            self.note_input_surface(if key == KeyAction::GridOpenFavoritePicker {
                crate::app::ActionSurface::MainWindow
            } else {
                crate::app::ActionSurface::Viewer
            });
        }
        let action = crate::assigned_route::canonical(
            RingActionId::Key(key),
            screen,
            crate::assigned_route::AssignmentInput::Ring,
        );
        if matches!(action, RingActionId::Key(_)) {
            return None;
        }
        self.apply_ring_action(ctx, context, action, "d3-key")
            .navigation
    }

    fn apply_ring_minimize_window(&mut self, ctx: &egui::Context, context: RingShortcutContext) {
        #[cfg(all(windows, not(test)))]
        if let Some(hwnd) = self.ring_minimize_target_hwnd(context) {
            crate::logger::log(format!(
                "[input-nav] minimize_window context={context:?} hwnd=0x{hwnd:x}"
            ));
            let _ = crate::video::native_window::minimize_window(hwnd);
            ctx.request_repaint();
            return;
        }

        let target_viewport = match context {
            RingShortcutContext::Grid => egui::ViewportId::ROOT,
            RingShortcutContext::ImageFullscreen => self.fullscreen_ring_action_viewport_id(ctx),
            RingShortcutContext::VideoFullscreen => self.fullscreen_ring_action_viewport_id(ctx),
        };
        ctx.send_viewport_cmd_to(target_viewport, egui::ViewportCommand::Minimized(true));
        ctx.request_repaint();
    }

    #[cfg(all(windows, not(test)))]
    fn ring_minimize_target_hwnd(&self, context: RingShortcutContext) -> Option<u64> {
        let live_main = || {
            self.main_hwnd.and_then(|hwnd| {
                let hwnd = hwnd as u64;
                crate::video::native_window::is_window_alive(hwnd).then_some(hwnd)
            })
        };
        match context {
            RingShortcutContext::Grid => live_main(),
            RingShortcutContext::ImageFullscreen | RingShortcutContext::VideoFullscreen => {
                if self.detached_viewer_host_owns_surface() {
                    if let Some(hwnd) = self.detached_viewer_host_hwnd_alive() {
                        return Some(hwnd);
                    }
                }
                if matches!(self.viewer_presentation, ViewerPresentation::MainWindow)
                    || context == RingShortcutContext::VideoFullscreen
                {
                    return live_main();
                }
                None
            }
        }
    }

    fn fullscreen_ring_action_viewport_id(&self, ctx: &egui::Context) -> egui::ViewportId {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return ctx.viewport_id();
        }
        self.fullscreen_viewport_id()
    }

    fn visual_spread_shift_dir(&self, right: bool) -> i32 {
        let rtl = self.input_advances_right_to_left();
        match (right, rtl) {
            (true, false) | (false, true) => 1,
            (true, true) | (false, false) => -1,
        }
    }

    fn apply_ring_image_spread_step(
        &mut self,
        ctx: &egui::Context,
        dir: i32,
        source: &'static str,
    ) {
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        let mut action = crate::ui_fullscreen::FsKeyAction::default();
        self.queue_spread_step_action_for_frame(
            ctx,
            fs_idx,
            dir,
            &mut action,
            self.gamepad_operation_for_navigation(ctx),
        );
        if !action.page_nav.is_none() || action.jump_to.is_some() {
            self.bump_input_seq(source, Some(&format!("spread_step_dir={dir}")));
            self.handle_fs_navigation(
                ctx,
                false,
                false,
                None,
                None,
                None,
                action.page_nav,
                action.jump_to,
                fs_idx,
            );
        }
    }

    fn apply_ring_image_spread_shift(
        &mut self,
        ctx: &egui::Context,
        dir: i32,
        source: &'static str,
    ) {
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        let mut action = crate::ui_fullscreen::FsKeyAction::default();
        self.queue_spread_shift_action_for_frame(
            ctx,
            fs_idx,
            dir,
            &mut action,
            self.gamepad_operation_for_navigation(ctx),
        );
        if !action.page_nav.is_none() || action.jump_to.is_some() {
            self.bump_input_seq(source, Some(&format!("spread_shift_dir={dir}")));
            self.handle_fs_navigation(
                ctx,
                false,
                false,
                None,
                None,
                None,
                action.page_nav,
                action.jump_to,
                fs_idx,
            );
        }
    }

    fn apply_ring_add_to_book(&mut self, ctx: &egui::Context, context: RingShortcutContext) {
        match context {
            RingShortcutContext::Grid => self.add_grid_selection_to_active_book(ctx),
            RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.add_fullscreen_image_to_active_book(ctx, fs_idx);
                }
            }
            RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.add_current_video_frame_to_active_book(ctx, fs_idx);
                }
            }
        }
    }

    fn apply_ring_add_to_collection(&mut self, context: RingShortcutContext) {
        match context {
            RingShortcutContext::Grid if self.fullscreen_idx.is_none() => {
                self.add_grid_shortcut_to_collection_target();
            }
            RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.add_fs_shortcut_to_collection_target(fs_idx);
                }
            }
            RingShortcutContext::VideoFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.add_media_shortcut_to_collection_target(fs_idx);
                }
            }
            RingShortcutContext::Grid => {
                // A stale/misrouted Grid ring action must never reinterpret the fullscreen
                // item as a grid selection or silently register a different source.
                self.show_feedback_warning(
                    "フルスクリーン表示中はグリッドの項目をコレクションに追加できません"
                        .to_string(),
                );
            }
        }
    }

    fn apply_ring_pin_representative_thumb(
        &mut self,
        ctx: &egui::Context,
        context: RingShortcutContext,
    ) {
        match context {
            RingShortcutContext::Grid => self.toggle_folder_pin_from_selection(),
            RingShortcutContext::ImageFullscreen => {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.toggle_folder_pin_for_idx(fs_idx);
                }
            }
            RingShortcutContext::VideoFullscreen => {
                // 音楽ビュー (音声ファイル / 動画→音声モード) は代表サムネのフレームピン対象外。
                // 音声パスに video pin メタデータを残さない / 音声モード中の held フレームを
                // 誤ってピンしない (Codex P3)。ピンしたいときは動画表示に戻ってから行う。
                if self
                    .fullscreen_idx
                    .is_some_and(|i| self.fs_music_view_active(i))
                {
                    self.show_music_feedback(
                        self.fullscreen_idx,
                        "代表サムネのピン留めは動画のみ対応です".to_string(),
                        crate::feedback::FeedbackKind::Warning,
                    );
                } else {
                    self.pin_ring_video_frame(ctx);
                }
            }
        }
    }

    fn toggle_selected_grid_check(&mut self) {
        let Some(idx) = self.selected else {
            return;
        };
        if self.checked.contains(&idx) {
            self.checked.remove(&idx);
        } else if self.grid_item_can_be_checked(idx) {
            self.checked.insert(idx);
        }
    }

    fn current_fullscreen_spread_is_double(&mut self, fs_idx: usize) -> bool {
        matches!(
            self.resolve_visible_spread_pair(fs_idx),
            crate::ui_fullscreen::SpreadPair::Double { .. }
        )
    }

    fn toggle_ring_slideshow(&mut self) {
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        self.toggle_fullscreen_slideshow(fs_idx);
    }

    fn cycle_ring_transparent_background(&mut self, fs_idx: usize) {
        let idxs: Vec<usize> = match self.resolve_visible_spread_pair(fs_idx) {
            crate::ui_fullscreen::SpreadPair::Double { left, right } => vec![left, right],
            crate::ui_fullscreen::SpreadPair::Single => vec![fs_idx],
        };
        if !idxs.iter().any(|&i| self.fs_image_has_alpha(i)) {
            self.show_feedback_warning("透過画像ではないため背景は切り替えできません".to_string());
            return;
        }
        let modulo: u8 = if self.ai_upscale_enabled { 2 } else { 3 };
        self.fs_transparent_bg_mode = (self.fs_transparent_bg_mode + 1) % modulo;
        self.show_feedback_toast(
            crate::ui_fullscreen::transparent_bg_toast(self.fs_transparent_bg_mode).to_string(),
        );
        if self.ai_upscale_enabled {
            for idx in idxs {
                self.clear_adjustment_caches(idx);
            }
        }
    }

    fn pin_ring_video_frame(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if let Some(fs_idx) = self.fullscreen_idx {
            let _ = self.pin_current_native_video_frame_for_input(ctx, fs_idx);
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    fn add_ring_video_bookmark(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if let Some(fs_idx) = self.fullscreen_idx {
            self.add_native_video_bookmark(fs_idx, None);
            self.request_native_video_hud_repaint(ctx);
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    fn toggle_ring_video_tile_mode(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if let Some(fs_idx) = self.fullscreen_idx {
            let screen = self.video_tile_layout_size(fs_idx, ctx);
            self.toggle_video_tile_mode(fs_idx, screen);
            self.sync_native_video_tile_overlay(ctx, fs_idx);
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    fn handle_gamepad_select(&mut self, ctx: &egui::Context) -> Option<AddressBarNav> {
        if !self.gamepad_targets_viewer() {
            self.open_gamepad_location_picker(ctx);
            return None;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return None;
        };
        if self.current_fullscreen_is_video(fs_idx) {
            self.open_gamepad_video_marker_picker(ctx, fs_idx);
            return None;
        }
        // 見開きモード (キーボードのショートカット 1〜5) を巡回トグルする。
        // Single → Ltr → LtrCover → Rtl → RtlCover → Single … の順。
        // 連結方式 (reading_flow) の切替は key_6 / 別操作の役割であり、Select ではない。
        // 対応アイテム (画像/ZIP画像/PDFページ) のときだけ。動画/非対応アイテム上で
        // 切り替えると、見えないモードがフォルダに永続化されてナビや各モードキーが壊れる。
        if !self.vertical_reading_supported_idx(fs_idx) {
            return None;
        }
        let next = if let Some(expected) = self.composed_spread_mode() {
            if self.spread_mode.is_spread() {
                crate::settings::SpreadMode::Single
            } else {
                expected
            }
        } else if self.extracted_result_surface().is_some() {
            if self.spread_mode.is_spread() {
                crate::settings::SpreadMode::Single
            } else {
                crate::settings::SpreadMode::Ltr.with_reading_direction(self.reading_direction)
            }
        } else {
            self.spread_mode.next_in_spread_cycle()
        };
        let accepted = self.apply_fullscreen_spread_mode(ctx, fs_idx, next);
        // Report only the state actually applied: a rejected write keeps the old mode.
        if accepted && self.spread_mode == next {
            self.show_feedback_toast(format!("[Pad:{}]", next.label()));
        }
        None
    }

    fn handle_gamepad_y_tap(
        &mut self,
        ctx: &egui::Context,
        close_results: &mut super::ViewerCloseResults,
    ) {
        if !self.gamepad_targets_viewer() {
            // グリッド面: Y でツリーをトグル。detached viewer が同時表示中でも
            // foreground / last-touched がメインならこちらを操作する。
            if self.folder_pane_disabled() && !self.settings.folder_tree_pane_visible {
                self.show_feedback_warning(
                    "スナップショット中は他のフォルダに移動できません".to_string(),
                );
                return;
            }
            self.request_folder_tree_pane_toggle(
                crate::ui_folder_pane::FolderPaneToggleKind::CommitCursorOnClose,
            );
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        if self.current_fullscreen_is_video(fs_idx) {
            self.dispatch_native_video_key(ctx, fs_idx, 0x53, false, false, false, close_results);
        }
    }

    #[cfg(test)]
    fn handle_gamepad_direction(&mut self, ctx: &egui::Context, dir: PadDir, repeat: bool) {
        self.handle_gamepad_direction_owned(
            ctx,
            dir,
            repeat,
            &mut super::ViewerCloseResults::default(),
        );
    }

    fn handle_gamepad_direction_owned(
        &mut self,
        ctx: &egui::Context,
        dir: PadDir,
        repeat: bool,
        close_results: &mut super::ViewerCloseResults,
    ) {
        let route = self.dpad_route();
        self.log_dpad_route_if_changed(route);
        let y_modifier = self.gamepad.state.delivered_button_down(PadButton::North);
        if y_modifier {
            self.gamepad.state.mark_y_modifier_used();
        }
        match (route, y_modifier) {
            (DpadRoute::Grid, _) => self.handle_gamepad_direction_for_grid(dir),
            (DpadRoute::Still(fs_idx), false) => {
                self.handle_gamepad_still_direction(ctx, fs_idx, dir)
            }
            (DpadRoute::Still(fs_idx), true) => {
                self.handle_gamepad_still_y_direction(ctx, fs_idx, dir)
            }
            (DpadRoute::Video(fs_idx), false) => {
                self.handle_gamepad_video_direction(ctx, fs_idx, dir, repeat, close_results)
            }
            (DpadRoute::Video(fs_idx), true) => {
                self.handle_gamepad_video_y_direction(ctx, fs_idx, dir, repeat, close_results)
            }
        }
    }

    fn handle_gamepad_direction_for_grid(&mut self, dir: PadDir) {
        if !self.grid_item_input_allowed() {
            return;
        }
        // Accepted manual input wins over a pending Undo landing, including
        // empty sets and edge no-ops. Automatic moves do not pass this boundary.
        self.move_grid_cursor(self.selected, crate::app::GridCursorIntent::ExplicitKeep);
        let display_order = self.current_grid_order().to_vec();
        let vi_len = display_order.len();
        if vi_len == 0 {
            return;
        }
        let cols = self.settings.grid_cols.max(1);
        let details_mode = self.settings.grid_view_mode == crate::settings::GridViewMode::Details;
        let cell_h = self.last_cell_h.max(1.0);
        let visible_rows = (self.last_viewport_h / cell_h).floor() as usize;
        let sel = self
            .selected
            .unwrap_or_else(|| display_order.first().copied().unwrap_or(0));
        let vis_pos = display_order
            .iter()
            .position(|&idx| idx == sel)
            .unwrap_or(0);
        let new_pos = gamepad_grid_nav_target_pos(
            vis_pos,
            vi_len,
            cols,
            visible_rows,
            details_mode,
            self.settings.grid_cursor_wrap,
            dir,
        );
        let Some(new_sel) = display_order.get(new_pos).copied() else {
            return;
        };
        if self.selected != Some(new_sel) {
            self.move_grid_cursor(
                Some(new_sel),
                crate::app::GridCursorIntent::Explicit(GridCursorMove::Move),
            );
            self.grid_scroll.set_reveal_requested(true);
            self.update_last_selected_image();
            self.bump_input_seq("gamepad_grid_nav", Some(&format!("sel={new_sel}")));
        }
    }

    fn handle_gamepad_folder_tree_direction(&mut self, dir: PadDir) -> bool {
        if !self.folder_pane_blocks_grid_keyboard() {
            return false;
        }
        let key = match dir {
            PadDir::Up => FolderPaneTreeKey::Up,
            PadDir::Down => FolderPaneTreeKey::Down,
            PadDir::Left => FolderPaneTreeKey::Left,
            PadDir::Right => FolderPaneTreeKey::Right,
        };
        let _ = self.folder_pane.handle_tree_key(key);
        true
    }

    fn handle_gamepad_still_direction(&mut self, ctx: &egui::Context, fs_idx: usize, dir: PadDir) {
        // 連続読みのスクロールは、レンダラが連続描画しているときだけ。そうでなければ
        // (解析/比較/オーバーレイ編集中など) 下のページ送りへフォールバックさせる。
        let continuous_active = self.continuous_reading_active_for_idx(fs_idx);
        if continuous_active && self.reading_flow.is_vertical() {
            match dir {
                PadDir::Down => {
                    self.scroll_vertical_reading_step(
                        ctx,
                        1.0,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    return;
                }
                PadDir::Up => {
                    self.scroll_vertical_reading_step(
                        ctx,
                        -1.0,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    return;
                }
                PadDir::Left | PadDir::Right => {}
            }
        } else if continuous_active && self.reading_flow.is_horizontal() {
            let axis_rtl = self.reading_direction == ReadingDirection::Rtl;
            match dir {
                PadDir::Right if !axis_rtl => {
                    self.scroll_vertical_reading_step(
                        ctx,
                        1.0,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    return;
                }
                PadDir::Left if axis_rtl => {
                    self.scroll_vertical_reading_step(
                        ctx,
                        1.0,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    return;
                }
                PadDir::Left if !axis_rtl => {
                    self.scroll_vertical_reading_step(
                        ctx,
                        -1.0,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    return;
                }
                PadDir::Right if axis_rtl => {
                    self.scroll_vertical_reading_step(
                        ctx,
                        -1.0,
                        crate::app::HistoryTrigger::UserChosen,
                    );
                    return;
                }
                PadDir::Up | PadDir::Down | PadDir::Left | PadDir::Right => {}
            }
        }
        let rtl = self.input_advances_right_to_left();
        let base_delta = match dir {
            PadDir::Right if !rtl => 1,
            PadDir::Right => -1,
            PadDir::Left if !rtl => -1,
            PadDir::Left => 1,
            PadDir::Down => 1,
            PadDir::Up => -1,
        };
        self.navigate_gamepad_still(ctx, fs_idx, base_delta);
    }

    fn handle_gamepad_still_y_direction(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        dir: PadDir,
    ) {
        match dir {
            PadDir::Up => {
                self.handle_fullscreen_boundary_jump(ctx, fs_idx, false, "gamepad_y_home")
            }
            PadDir::Down => {
                self.handle_fullscreen_boundary_jump(ctx, fs_idx, true, "gamepad_y_end")
            }
            PadDir::Left | PadDir::Right => self.handle_gamepad_spread_nudge(ctx, fs_idx, dir),
        }
    }

    fn navigate_gamepad_still(&mut self, ctx: &egui::Context, fs_idx: usize, base_delta: i32) {
        let page_nav = self.spread_page_nav(base_delta);
        self.bump_input_seq("gamepad_fs_nav", Some(&format!("page_nav={page_nav:?}")));
        self.handle_fs_navigation(ctx, false, false, None, None, None, page_nav, None, fs_idx);
    }

    fn handle_gamepad_spread_nudge(&mut self, ctx: &egui::Context, fs_idx: usize, dir: PadDir) {
        let rtl = self.input_advances_right_to_left();
        let nudge_dir = match dir {
            PadDir::Right if !rtl => Some(1),
            PadDir::Right => Some(-1),
            PadDir::Left if !rtl => Some(-1),
            PadDir::Left => Some(1),
            PadDir::Up | PadDir::Down => None,
        };
        let Some(nudge_dir) = nudge_dir else {
            return;
        };
        let mut action = crate::ui_fullscreen::FsKeyAction::default();
        self.queue_spread_shift_action_for_frame(
            ctx,
            fs_idx,
            nudge_dir,
            &mut action,
            self.gamepad_operation_for_navigation(ctx),
        );
        if !action.page_nav.is_none() || action.jump_to.is_some() {
            self.bump_input_seq(
                "gamepad_fs_nudge",
                Some(&format!("spread_shift_dir={nudge_dir}")),
            );
            self.handle_fs_navigation(
                ctx,
                false,
                false,
                None,
                None,
                None,
                action.page_nav,
                action.jump_to,
                fs_idx,
            );
        }
    }

    fn handle_gamepad_video_y_direction(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        dir: PadDir,
        repeat: bool,
        close_results: &mut super::ViewerCloseResults,
    ) {
        match dir {
            PadDir::Left => self.dispatch_native_video_key(
                ctx,
                fs_idx,
                0x4A,
                false,
                false,
                repeat,
                close_results,
            ),
            PadDir::Right => self.dispatch_native_video_key(
                ctx,
                fs_idx,
                0x4B,
                false,
                false,
                repeat,
                close_results,
            ),
            PadDir::Up | PadDir::Down => {
                self.handle_gamepad_video_direction(ctx, fs_idx, dir, repeat, close_results)
            }
        }
    }

    fn handle_gamepad_video_direction(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        dir: PadDir,
        repeat: bool,
        close_results: &mut super::ViewerCloseResults,
    ) {
        let vk = match dir {
            PadDir::Left => 0x25,
            PadDir::Up => 0x26,
            PadDir::Right => 0x27,
            PadDir::Down => 0x28,
        };
        self.dispatch_native_video_key(ctx, fs_idx, vk, false, false, repeat, close_results);
    }

    fn handle_gamepad_start(
        &mut self,
        ctx: &egui::Context,
        surface: crate::app::ActionSurface,
    ) -> Option<AddressBarNav> {
        if self.is_snapshot_active() {
            self.show_feedback_warning(
                "スナップショット中は他のフォルダに移動できません".to_string(),
            );
            return None;
        }
        if self.settings.favorites.is_empty() && self.settings.smart_folders.is_empty() {
            self.show_feedback_warning(
                "お気に入り／スマートフォルダが登録されていません".to_string(),
            );
            return None;
        }
        let favorite_selected = self.current_gamepad_favorite_index().unwrap_or(0);
        let smart_folder_selected = self
            .current_smart_folder_id
            .and_then(|id| {
                self.settings
                    .smart_folders
                    .iter()
                    .position(|definition| definition.id == id)
            })
            .unwrap_or(0);
        let tab = initial_gamepad_favorite_picker_tab(
            self.items_are_smart_folder_view,
            self.settings.favorites.len(),
            self.settings.smart_folders.len(),
        );
        let mut picker = GamepadFavoritePickerState {
            owner: self.favorite_picker_owner_for_surface(surface),
            tab,
            favorites: GamepadListCursor::new(favorite_selected),
            smart_folders: GamepadListCursor::new(smart_folder_selected),
        };
        update_gamepad_list_cursor(&mut picker.favorites, self.settings.favorites.len());
        update_gamepad_list_cursor(&mut picker.smart_folders, self.settings.smart_folders.len());
        self.ring_picker = None;
        self.gamepad_location_picker = None;
        self.gamepad_video_marker_picker = None;
        // A selector left open in another window loses its native overlay with its state.
        self.close_favorite_picker(ctx);
        self.gamepad_favorite_picker = Some(picker);
        // Discard the opening press and the rest of its batch; never confirm it.
        Self::take_favorite_picker_keys(ctx);
        ctx.request_repaint();
        self.sync_native_video_favorite_picker_overlay(ctx);
        None
    }

    fn open_gamepad_video_marker_picker(&mut self, ctx: &egui::Context, fs_idx: usize) {
        let markers = self.collect_video_nav_markers(fs_idx);
        if markers.is_empty() {
            self.show_feedback_warning("ブックマーク / チャプターがありません".to_string());
            return;
        }
        let current = self
            .fs_video_player(fs_idx)
            .map(|player| player.user_seek_base_secs())
            .unwrap_or(0.0);
        let selected = markers
            .iter()
            .rposition(|marker| marker.pts <= current + 0.5)
            .unwrap_or(0);
        let mut picker = GamepadVideoMarkerPickerState {
            selected,
            scroll_top: selected.saturating_sub(5),
        };
        update_video_marker_picker_scroll(&mut picker, markers.len());
        self.ring_picker = None;
        self.close_favorite_picker(ctx);
        self.gamepad_location_picker = None;
        self.gamepad_video_marker_picker = Some(picker);
        ctx.request_repaint();
        self.sync_native_video_marker_picker_overlay(ctx);
    }

    fn open_gamepad_location_picker(&mut self, ctx: &egui::Context) {
        if self.is_snapshot_active() {
            self.show_feedback_warning(
                "スナップショット中は他のフォルダに移動できません".to_string(),
            );
            return;
        }
        let rating_counts = self.rating_counts();
        let entries = self.build_gamepad_location_entries(rating_counts);
        if entries.is_empty() {
            self.show_feedback_warning("移動できる場所がありません".to_string());
            return;
        }
        let selected = self.current_gamepad_location_index(&entries).unwrap_or(0);
        let mut picker = GamepadLocationPickerState {
            selected,
            scroll_top: selected.saturating_sub(5),
            entries,
        };
        update_location_picker_scroll(&mut picker);
        self.ring_picker = None;
        self.close_favorite_picker(ctx);
        self.gamepad_video_marker_picker = None;
        self.gamepad_location_picker = Some(picker);
        ctx.request_repaint();
    }

    pub(crate) fn build_gamepad_location_entries(
        &self,
        rating_counts: Option<[usize; 6]>,
    ) -> Vec<GamepadLocationEntry> {
        let book_root = self.book_root_path();
        let mut entries = vec![
            GamepadLocationEntry {
                label: "ドライブ一覧".to_string(),
                value: "接続ドライブ".to_string(),
                nav: GamepadLocationNav::DriveList,
            },
            GamepadLocationEntry {
                label: "閲覧履歴".to_string(),
                value: "最近見た本・動画・音声".to_string(),
                nav: GamepadLocationNav::ReadingHistory,
            },
            GamepadLocationEntry {
                label: "ブックマーク".to_string(),
                value: "動画・音声・本".to_string(),
                nav: GamepadLocationNav::Bookmarks,
            },
        ];

        for stars in 1..=5u8 {
            let value = rating_counts
                .map(|counts| format!("{} 件", counts[stars as usize]))
                .unwrap_or_else(|| "レーティング一覧".to_string());
            entries.push(GamepadLocationEntry {
                label: format!("★{stars} レーティング一覧"),
                value,
                nav: GamepadLocationNav::RatingView(stars),
            });
        }

        entries.push(GamepadLocationEntry {
            label: "本棚フォルダ".to_string(),
            value: book_root.display().to_string(),
            nav: GamepadLocationNav::BooksRoot,
        });

        for location in crate::known_folders::quick_locations() {
            let value = location.path.display().to_string();
            entries.push(GamepadLocationEntry {
                label: location.label.to_string(),
                value,
                nav: GamepadLocationNav::Direct(location.path),
            });
        }
        for drive in crate::known_folders::available_drives() {
            let label = drive.display().to_string();
            entries.push(GamepadLocationEntry {
                label: label.clone(),
                value: "ドライブ".to_string(),
                nav: GamepadLocationNav::Direct(drive),
            });
        }
        entries
    }

    pub(crate) fn current_gamepad_location_index(
        &self,
        entries: &[GamepadLocationEntry],
    ) -> Option<usize> {
        let effective_folder = self.effective_folder();
        let book_root = self.book_root_path();
        entries.iter().position(|entry| match &entry.nav {
            GamepadLocationNav::DriveList => self.items_are_drive_list,
            GamepadLocationNav::ReadingHistory => self.items_are_reading_history_view,
            GamepadLocationNav::Bookmarks => self.items_are_bookmark_view,
            GamepadLocationNav::RatingView(stars) => {
                self.items_are_rating_view && self.rating_view_stars == *stars
            }
            GamepadLocationNav::BooksRoot => effective_folder
                .as_ref()
                .is_some_and(|current| crate::folder_tree::path_eq(current, &book_root)),
            GamepadLocationNav::Direct(path) => effective_folder
                .as_ref()
                .is_some_and(|current| crate::folder_tree::path_eq(current, path)),
        })
    }

    fn current_gamepad_favorite_index(&self) -> Option<usize> {
        let current_favorite_id = self.effective_folder().and_then(|path| {
            self.find_nearest_favorite(&path)
                .map(|favorite| favorite.id)
        });
        current_favorite_id.and_then(|id| {
            self.settings
                .favorites
                .iter()
                .position(|favorite| favorite.id == id)
        })
    }

    fn handle_gamepad_folder_nav(&mut self, ctx: &egui::Context, forward: bool) {
        if self.gamepad_targets_viewer()
            && let Some(fs_idx) = self.fullscreen_idx
        {
            let native_toast = self.current_fullscreen_is_video(fs_idx);
            self.bump_input_seq(
                "gamepad_fs_folder_nav",
                Some(if forward { "forward" } else { "backward" }),
            );
            self.handle_fullscreen_ctrl_nav_context(ctx, fs_idx, forward, native_toast);
            return;
        }
        self.handle_gamepad_grid_folder_nav(ctx, forward);
    }

    #[cfg(test)]
    pub(crate) fn handle_gamepad_folder_nav_for_test(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
    ) {
        self.handle_gamepad_folder_nav(ctx, forward);
    }

    fn handle_gamepad_grid_folder_nav(&mut self, ctx: &egui::Context, forward: bool) {
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("gamepad_grid_folder_navigation");
            return;
        }
        if self.block_gamepad_grid_folder_nav_for_detached_foreground(
            "gamepad_grid_folder_nav",
            if forward { "forward" } else { "backward" },
        ) {
            return;
        }
        self.bump_input_seq(
            "gamepad_grid_folder_nav",
            Some(if forward { "forward" } else { "backward" }),
        );
        let in_local_search = self.show_search_bar;
        let in_favsearch = self.favsearch.active;
        let in_global_search = self.global_search.active;
        let in_global_search_drilled = in_global_search && self.global_search.drill.is_some();

        if self.is_snapshot_active() {
            let _ = self.snapshot_navigate_grid(forward);
        } else if in_global_search_drilled {
            self.global_search_ctrl_nav(forward);
        } else if in_global_search {
        } else if in_local_search {
            self.cancel_pending_folder_nav();
        } else if in_favsearch {
            self.favsearch_ctrl_nav(forward);
        } else if self.route_tag_view_grid_book_navigation(ctx, forward) {
        } else if self.items_are_subfolder_expansion_view {
            self.cancel_pending_folder_nav();
        } else if self.zip_nav_handle_ctrl_updown(forward) {
            // ネスト ZIP 内: ツリーを DFS で前後のノードへ (#4 改)。端では false → 下で ZIP を抜ける。
        } else if self.start_list_origin_grid_navigation(ctx, forward, false) {
        } else if let Some(cur) = self.effective_folder() {
            self.start_folder_nav(cur, forward, FolderNavMode::Grid);
        }
    }

    pub(super) fn handle_gamepad_grid_accept(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<AddressBarNav> {
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("gamepad_grid_accept");
            return None;
        }
        if self.folder_pane_blocks_grid_keyboard() {
            if let Some(FolderPaneCommand::Open(path)) =
                self.folder_pane.handle_tree_key(FolderPaneTreeKey::Enter)
            {
                self.request_folder_tree_pane_close();
                // worker scan 経由で開く (UI スレッドの read_dir ブロック回避)。
                self.start_user_folder_pane_open(path);
                return None;
            }
            return None;
        }
        if !self.grid_item_input_allowed() {
            return None;
        }
        let idx = self.selected?;
        if self.items_are_bookmark_view {
            if let Some(row) = self.bookmark_browser_rows.get(idx).cloned() {
                self.open_bookmark_browser_row(ctx, &row);
            }
            return None;
        }
        if !self.guard_reading_history_open(idx) {
            return None;
        }
        if self.activate_main_zipdir(idx, ctx) != crate::app::ZipDirActivationOutcome::NotApplicable
        {
            return None;
        }
        self.capture_main_list_restore_cursor();
        // ファイル名スタックの集約グリッドでメディアセルを開いたら、フラット読書フルスクリーンへ
        // (スタック/単独画像/動画を直接開く)。コンテナは false で通常ナビへ流れる。
        if self.stack_try_open_from_grid(ctx, idx, false) {
            return None;
        }
        #[cfg(windows)]
        if self.open_grid_container_in_detached_book_context(ctx, idx) {
            return None;
        }
        let item = self.items.get(idx).cloned();
        match item {
            Some(GridItem::Folder(p)) | Some(GridItem::ZipFile(p)) | Some(GridItem::PdfFile(p)) => {
                let auto_fullscreen = self.should_auto_fullscreen_grid_container(idx);
                if self.begin_smart_grid_container_navigation(
                    idx,
                    p.clone(),
                    auto_fullscreen,
                    crate::app::StartupListIntent::container_open(auto_fullscreen),
                ) {
                    return None;
                }
                Some(self.grid_physical_navigation(idx, p, auto_fullscreen))
            }
            Some(GridItem::Image(_))
            | Some(GridItem::ZipImage { .. })
            | Some(GridItem::PdfPage { .. })
            | Some(GridItem::Video(_))
            | Some(GridItem::Audio(_)) => {
                // Enter / ダブルクリックと同じく、same-media 前面化を park より先に通す。
                // (review-v2.3.0 追補4: gamepad grid open)
                #[cfg(windows)]
                if !self.prepare_detached_context_for_grid_open(ctx, idx) {
                    return None;
                }
                self.bump_input_seq_for_item("gamepad_grid_open", idx);

                self.fs_open_intent_from_grid = true.into();
                self.open_fullscreen(idx, crate::app::HistoryTrigger::UserChosen);
                None
            }
            Some(GridItem::CollectionPlaceholder { .. }) => None,
            Some(GridItem::ConvertibleArchive { path, .. }) => {
                let auto_fs = self.settings.effective_auto_fullscreen_zip_pdf();
                if self.settings.archive_file_handling_ignores_convertible() {
                    self.show_feedback_warning(
                        "設定により RAR / 7z / LZH アーカイブを無視しています".into(),
                    );
                } else if self.begin_smart_grid_container_navigation(
                    idx,
                    path.clone(),
                    auto_fs,
                    crate::app::StartupListIntent::container_open(auto_fs),
                ) {
                    // The Smart request owns conversion and adopts its logical source once.
                } else {
                    self.capture_main_folder_list_order(idx);
                    let owner = self.main_grid_archive_open_owner(idx, &path);
                    let _outcome = self.load_folder_or_convert_archive_with_auto_fullscreen_owned_with_physical_source_kind(
                        path,
                        auto_fs,
                        owner,
                        crate::app::StartupListIntent::container_open(auto_fs),
                        crate::app::PhysicalSourceKind::ContainerFile,
                    );
                }
                None
            }
            Some(GridItem::SearchContainer { path, kind, .. }) => {
                let is_zip = matches!(kind, crate::grid_item::SearchContainerKind::Zip);
                self.maybe_suppress_rating_filter_for_opened_container_path(&path);
                self.drill_into_container(path, is_zip);
                None
            }
            Some(GridItem::ZipDir {
                zip_path,
                dir_prefix,
                ..
            }) if self.items_are_rating_view => {
                self.open_rating_view_zipdir(zip_path, dir_prefix);
                None
            }
            // ZipDir activation はキーボード・マウスと同じ入口で意図を決める。
            Some(GridItem::ZipDir { .. }) => {
                // Main activation was consumed before the generic detached router.
                None
            }
            // ファイル名スタック (v2.0.0): 集約グリッドのセルは上の stack_try_open_from_grid で
            // 既に処理済み (フラットフルスクリーンへ)。ここに来るのは非スタックモードのみで
            // Stack セルは存在しないが、網羅性のため no-op を置く。
            Some(GridItem::Stack { .. }) => None,
            None => None,
        }
    }

    pub(crate) fn handle_gamepad_grid_back(&mut self) -> Option<AddressBarNav> {
        self.handle_grid_parent_action()
    }

    fn scroll_gamepad_grid(&mut self, direction: f32) {
        if !self.grid_item_input_allowed() {
            return;
        }
        let cell_h = self.last_cell_h.max(1.0);
        let prev_offset = self.grid_scroll.offset();
        self.grid_scroll
            .set_position((self.grid_scroll.offset() + direction * cell_h * 2.0).max(0.0));
        self.grid_scroll
            .set_position((self.grid_scroll.offset() / cell_h).round() * cell_h);
        if (self.grid_scroll.offset() - prev_offset).abs() > 0.5 {
            self.log_rating_grid_scroll(
                &format!("gamepad direction={direction:.1}"),
                prev_offset,
                self.grid_scroll.offset(),
                (
                    self.last_grid_cols,
                    self.last_cell_size,
                    cell_h,
                    self.last_viewport_h,
                ),
            );
            self.bump_input_seq(
                "gamepad_grid_scroll",
                Some(&format!("offset={:.0}", self.grid_scroll.offset())),
            );
        }
    }

    fn current_fullscreen_is_video(&self, fs_idx: usize) -> bool {
        matches!(self.items.get(fs_idx), Some(GridItem::Video(_)))
    }

    /// リング / 右ドラッグの context を `VideoFullscreen` にすべき面か。
    /// 動画そのもの (`current_fullscreen_is_video`) に加えて、**音楽ビュー**
    /// (音声ファイル or 動画→音声モード、`fs_music_view_active`) も動画（メディア）リング
    /// = 再生/一時停止・シーク・マーカー・ミュート・ループ を使う。音楽ビューで画像リング
    /// (回転/コピー/ズーム 等) が出ても意味を成さないため (実機 FB 2026-07)。
    pub(crate) fn fullscreen_uses_video_ring_context(&self, fs_idx: usize) -> bool {
        self.current_fullscreen_is_video(fs_idx) || self.fs_music_view_active(fs_idx)
    }

    fn jump_ring_video_marker(&mut self, fs_idx: usize, next: bool) {
        #[cfg(windows)]
        self.jump_native_video_marker(fs_idx, next);
        #[cfg(not(windows))]
        let _ = (fs_idx, next);
    }

    #[cfg(windows)]
    fn dispatch_native_video_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        virtual_key: u32,
        shift: bool,
        ctrl: bool,
        repeat: bool,
        close_results: &mut super::ViewerCloseResults,
    ) {
        if self
            .video_presentation_transition
            .has_pending_terminal_close()
        {
            return;
        }
        let key = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::gamepad_receipt(),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift,
            ctrl,
            alt: false,
            repeat,
        };
        crate::mouse_seek_debug::log_gamepad_observation(key.receipt, key.virtual_key, key.repeat);
        close_results
            .detached
            .extend(self.handle_native_video_key_event(ctx, fs_idx, key));
    }

    #[cfg(not(windows))]
    fn dispatch_native_video_key(
        &mut self,
        _ctx: &egui::Context,
        _fs_idx: usize,
        _virtual_key: u32,
        _shift: bool,
        _ctrl: bool,
        _repeat: bool,
        _close_results: &mut super::ViewerCloseResults,
    ) {
    }
}

/// 十字キーをどの面へ配るか。`App::dpad_route` だけが作る。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DpadRoute {
    /// 一覧のカーソル移動。ビューアが前面でないか、そもそも開いていない。
    Grid,
    /// 静止画ビューア。ページ送り / 連続読みのスクロール。
    Still(usize),
    /// 動画ビューア。シーク / コマ送り (native presenter へ仮想キーとして渡す)。
    Video(usize),
}

/// [`App::log_dpad_route_if_changed`] の dedupe 鍵。診断専用で、挙動には影響しない。
static LAST_LOGGED_DPAD_ROUTE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn gamepad_grid_nav_target_pos(
    vis_pos: usize,
    vi_len: usize,
    cols: usize,
    visible_rows: usize,
    details_mode: bool,
    wrap: bool,
    dir: PadDir,
) -> usize {
    if vi_len == 0 {
        return 0;
    }
    let last_pos = vi_len - 1;
    if details_mode {
        let page_items = visible_rows.max(1);
        match dir {
            // 詳細表示の左右は 1 アイテム移動ではなくページ移動なので、ループ設定の
            // 対象外として従来どおり端でクランプする。
            PadDir::Right => return vis_pos.saturating_add(page_items).min(last_pos),
            PadDir::Left => return vis_pos.saturating_sub(page_items),
            PadDir::Down | PadDir::Up => {}
        }
    }

    let direction = match dir {
        PadDir::Right => GridCursorDirection::Right,
        PadDir::Left => GridCursorDirection::Left,
        PadDir::Down => GridCursorDirection::Down,
        PadDir::Up => GridCursorDirection::Up,
    };
    grid_cursor_nav_target_pos(
        vis_pos,
        vi_len,
        if details_mode { 1 } else { cols },
        direction,
        wrap,
    )
    .unwrap_or(0)
}

const REPEAT_BUTTONS: [PadButton; 6] = [
    PadButton::DPadUp,
    PadButton::DPadDown,
    PadButton::DPadLeft,
    PadButton::DPadRight,
    PadButton::LeftShoulder,
    PadButton::RightShoulder,
];

fn repeat_interval_for_button(button: PadButton) -> Duration {
    match button {
        PadButton::LeftShoulder | PadButton::RightShoulder => SHOULDER_REPEAT_INTERVAL,
        _ => BUTTON_REPEAT_INTERVAL,
    }
}

fn button_dir(button: PadButton) -> Option<PadDir> {
    match button {
        PadButton::DPadUp => Some(PadDir::Up),
        PadButton::DPadDown => Some(PadDir::Down),
        PadButton::DPadLeft => Some(PadDir::Left),
        PadButton::DPadRight => Some(PadDir::Right),
        _ => None,
    }
}

fn ring_direction_from_pad_dir(dir: PadDir) -> RingDirection {
    match dir {
        PadDir::Up => RingDirection::Up,
        PadDir::Down => RingDirection::Down,
        PadDir::Left => RingDirection::Left,
        PadDir::Right => RingDirection::Right,
    }
}

fn ring_direction_from_dpad_buttons(state: &GamepadInputState) -> Option<RingDirection> {
    let up = state.delivered_button_down(PadButton::DPadUp);
    let down = state.delivered_button_down(PadButton::DPadDown);
    let left = state.delivered_button_down(PadButton::DPadLeft);
    let right = state.delivered_button_down(PadButton::DPadRight);
    let vertical = match (up, down) {
        (true, false) => Some(PadDir::Up),
        (false, true) => Some(PadDir::Down),
        _ => None,
    };
    let horizontal = match (left, right) {
        (true, false) => Some(PadDir::Left),
        (false, true) => Some(PadDir::Right),
        _ => None,
    };
    match (vertical, horizontal) {
        (Some(PadDir::Up), Some(PadDir::Right)) => Some(RingDirection::UpRight),
        (Some(PadDir::Down), Some(PadDir::Right)) => Some(RingDirection::DownRight),
        (Some(PadDir::Down), Some(PadDir::Left)) => Some(RingDirection::DownLeft),
        (Some(PadDir::Up), Some(PadDir::Left)) => Some(RingDirection::UpLeft),
        (Some(dir), None) | (None, Some(dir)) => Some(ring_direction_from_pad_dir(dir)),
        _ => None,
    }
}

fn ring_direction_unit(direction: RingDirection) -> egui::Vec2 {
    const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match direction {
        RingDirection::Up => egui::vec2(0.0, -1.0),
        RingDirection::UpRight => egui::vec2(D, -D),
        RingDirection::Right => egui::vec2(1.0, 0.0),
        RingDirection::DownRight => egui::vec2(D, D),
        RingDirection::Down => egui::vec2(0.0, 1.0),
        RingDirection::DownLeft => egui::vec2(-D, D),
        RingDirection::Left => egui::vec2(-1.0, 0.0),
        RingDirection::UpLeft => egui::vec2(-D, -D),
    }
}

fn ring_guide_radius_for_rect(rect: egui::Rect) -> f32 {
    (rect.width().min(rect.height()) * 0.20).clamp(144.0, 164.0)
}

fn draw_ring_guide_donut<'a>(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    selected: Option<RingDirection>,
    action_label: impl Fn(RingDirection) -> &'a str,
) {
    let inner_radius = MOUSE_FLICK_NEUTRAL_RADIUS_PX.max(62.0);
    let outer_radius = radius + 46.0;
    let label_radius = (inner_radius + outer_radius) * 0.5;

    for &direction in RingDirection::all() {
        let is_selected = selected == Some(direction);
        let fill = if is_selected {
            egui::Color32::from_rgba_unmultiplied(72, 126, 190, 218)
        } else {
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 118)
        };
        let stroke = if is_selected {
            egui::Stroke::new(2.0, egui::Color32::WHITE)
        } else {
            egui::Stroke::new(1.0, egui::Color32::from_white_alpha(120))
        };
        draw_annular_segment(
            painter,
            center,
            inner_radius,
            outer_radius,
            direction,
            fill,
            stroke,
        );

        let label_center = center + ring_direction_unit(direction) * label_radius;
        let text = truncate_ring_overlay_label(action_label(direction), 11);
        draw_ring_segment_label(painter, label_center, &text, is_selected);
    }
}

fn draw_annular_segment(
    painter: &egui::Painter,
    center: egui::Pos2,
    inner_radius: f32,
    outer_radius: f32,
    direction: RingDirection,
    fill: egui::Color32,
    stroke: egui::Stroke,
) {
    let mid = ring_direction_angle_rad(direction);
    let half = std::f32::consts::PI / 8.0;
    let start = mid - half;
    let end = mid + half;
    let steps = 8;
    let mut outer_points = Vec::with_capacity(steps + 1);
    let mut inner_points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = start + (end - start) * i as f32 / steps as f32;
        outer_points.push(ring_point(center, outer_radius, t));
        inner_points.push(ring_point(center, inner_radius, t));
    }
    for i in 0..steps {
        painter.add(egui::Shape::convex_polygon(
            vec![
                outer_points[i],
                outer_points[i + 1],
                inner_points[i + 1],
                inner_points[i],
            ],
            fill,
            egui::Stroke::NONE,
        ));
    }
    painter.add(egui::Shape::line(outer_points.clone(), stroke));
    painter.add(egui::Shape::line(inner_points.clone(), stroke));
    painter.line_segment([outer_points[0], inner_points[0]], stroke);
    painter.line_segment(
        [*outer_points.last().unwrap(), *inner_points.last().unwrap()],
        stroke,
    );
}

fn draw_ring_segment_label(
    painter: &egui::Painter,
    center: egui::Pos2,
    text: &str,
    selected: bool,
) {
    let font = egui::FontId::proportional(if selected { 14.5 } else { 13.5 });
    let text_color = egui::Color32::WHITE;
    let galley = painter.layout_no_wrap(text.to_string(), font, text_color);
    let padding = egui::vec2(8.0, 4.0);
    let size = galley.size() + padding * 2.0;
    let rect = egui::Rect::from_center_size(center, size);
    let fill = if selected {
        egui::Color32::from_rgba_unmultiplied(22, 44, 72, 232)
    } else {
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 214)
    };
    painter.rect_filled(rect, 4.0, fill);
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(
            if selected { 1.4 } else { 1.0 },
            egui::Color32::from_white_alpha(if selected { 210 } else { 150 }),
        ),
        egui::StrokeKind::Outside,
    );
    painter.galley(rect.min + padding, galley, text_color);
}

fn ring_direction_angle_rad(direction: RingDirection) -> f32 {
    match direction {
        RingDirection::Up => -std::f32::consts::FRAC_PI_2,
        RingDirection::UpRight => -std::f32::consts::FRAC_PI_4,
        RingDirection::Right => 0.0,
        RingDirection::DownRight => std::f32::consts::FRAC_PI_4,
        RingDirection::Down => std::f32::consts::FRAC_PI_2,
        RingDirection::DownLeft => std::f32::consts::FRAC_PI_4 * 3.0,
        RingDirection::Left => std::f32::consts::PI,
        RingDirection::UpLeft => -std::f32::consts::FRAC_PI_4 * 3.0,
    }
}

fn ring_point(center: egui::Pos2, radius: f32, angle: f32) -> egui::Pos2 {
    center + egui::vec2(angle.cos() * radius, angle.sin() * radius)
}

fn truncate_ring_overlay_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3).max(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
}

#[allow(dead_code)] // Geometry is inspected by the headless layout regression.
#[derive(Clone, Copy)]
struct GamepadRingPickerDrawnLayout {
    panel: egui::Rect,
    actual_panel: egui::Rect,
    content: egui::Rect,
    selected: Option<egui::Rect>,
    drawn_rows: usize,
}

// Pure drawing shared by the real picker and its headless fixture. Input and
// draft ownership stay in App; pagination only projects the current selection.
fn draw_gamepad_ring_picker_overlay_layout(
    ctx: &egui::Context,
    full_rect: egui::Rect,
    title: &str,
    rows: &[(String, String)],
    selected_row: usize,
    drill: Option<(&str, &[String], usize)>,
    restricted_drill_item: Option<usize>,
) -> GamepadRingPickerDrawnLayout {
    let frame = egui::Frame::new()
        .fill(egui::Color32::from_black_alpha(220))
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(90)))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(14));
    let frame_margin = frame.total_margin().sum();
    let panel_w = (full_rect.width() * 0.60)
        .clamp(340.0, 560.0)
        .min((full_rect.width() - 32.0).max(120.0));
    let inner_w = (panel_w - frame_margin.x).max(1.0);
    let layout_text = |text: &str, size, color| {
        ctx.fonts_mut(|fonts| {
            fonts.layout(
                text.to_string(),
                egui::FontId::proportional(size),
                color,
                inner_w,
            )
        })
    };
    let heading = layout_text(title, 17.0, egui::Color32::WHITE);
    let subtitle =
        drill.map(|(title, _, _)| layout_text(title, 14.0, egui::Color32::from_white_alpha(200)));
    let footer = layout_text(
        if drill.is_some() {
            "上下:選択  A:選択  B/X:確定して閉じる"
        } else {
            "上下:選択  左右:変更  A:一覧  B/X:確定"
        },
        12.0,
        egui::Color32::from_white_alpha(190),
    );
    let row_h = 32.0;
    let count = drill.map_or(rows.len(), |(_, items, _)| items.len());
    // The exact galleys are drawn below, with zero inter-widget spacing.
    let chrome_h = frame_margin.y
        + heading.size().y
        + 6.0
        + footer.size().y
        + 8.0
        + subtitle
            .as_ref()
            .map_or(0.0, |galley| galley.size().y + 8.0);
    let panel_h =
        (chrome_h + row_h * count.max(1) as f32).min((full_rect.height() - 32.0).max(120.0));
    let panel_rect = egui::Rect::from_center_size(full_rect.center(), egui::vec2(panel_w, panel_h));
    let visible_rows = (((panel_h - chrome_h).max(row_h) / row_h).floor() as usize)
        .max(1)
        .min(count.max(1));
    let selected = drill
        .map_or(selected_row, |(_, _, selected)| selected)
        .min(count.saturating_sub(1));
    let start = selected
        .saturating_sub(visible_rows / 2)
        .min(count.saturating_sub(visible_rows));
    let end = (start + visible_rows).min(count);
    let scrollbar_gutter = if count > visible_rows { 18.0 } else { 0.0 };
    let mut content_rect = egui::Rect::NOTHING;
    let mut selected_rect = None;
    let area = egui::Area::new(egui::Id::unique("gamepad_ring_picker_overlay"))
        .order(egui::Order::Foreground)
        .fixed_pos(panel_rect.min)
        .show(ctx, |ui| {
            ui.set_min_size(panel_rect.size());
            frame.show(ui, |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(heading.clone());
                ui.add_space(6.0);
                if let Some(subtitle) = subtitle.as_ref() {
                    ui.label(subtitle.clone());
                    ui.add_space(8.0);
                }
                let mut first_row_rect = None;
                let mut last_row_rect = None;
                for idx in start..end {
                    let is_selected = idx == selected;
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Sense::hover(),
                    );
                    first_row_rect.get_or_insert(rect);
                    last_row_rect = Some(rect);
                    if is_selected {
                        selected_rect = Some(rect);
                    }
                    let row_rect = egui::Rect::from_min_max(
                        rect.min,
                        egui::pos2((rect.max.x - scrollbar_gutter).max(rect.min.x), rect.max.y),
                    );
                    ui.painter().rect_filled(
                        row_rect,
                        5.0,
                        if is_selected {
                            egui::Color32::from_rgb(56, 94, 138)
                        } else {
                            egui::Color32::TRANSPARENT
                        },
                    );
                    if let Some((_, items, _)) = drill {
                        ui.painter().text(
                            egui::pos2(row_rect.min.x + 10.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &items[idx],
                            egui::FontId::proportional(if is_selected { 15.5 } else { 14.5 }),
                            egui::Color32::from_white_alpha(
                                if restricted_drill_item == Some(idx) {
                                    145
                                } else if is_selected {
                                    255
                                } else {
                                    215
                                },
                            ),
                        );
                    } else {
                        ui.painter().text(
                            egui::pos2(row_rect.min.x + 10.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &rows[idx].0,
                            egui::FontId::proportional(14.5),
                            egui::Color32::from_white_alpha(if is_selected { 245 } else { 205 }),
                        );
                        ui.painter().text(
                            egui::pos2(row_rect.max.x - 10.0, row_rect.center().y),
                            egui::Align2::RIGHT_CENTER,
                            &rows[idx].1,
                            egui::FontId::proportional(14.5),
                            egui::Color32::WHITE,
                        );
                    }
                }
                if let (Some(first), Some(last)) = (first_row_rect, last_row_rect) {
                    draw_picker_scrollbar(
                        ui.painter(),
                        egui::Rect::from_min_max(first.min, last.max),
                        count,
                        visible_rows,
                        start,
                    );
                }
                ui.add_space(8.0);
                ui.label(footer.clone());
                content_rect = ui.min_rect();
            });
        });
    GamepadRingPickerDrawnLayout {
        panel: panel_rect,
        actual_panel: area.response.rect,
        content: content_rect,
        selected: selected_rect,
        drawn_rows: end - start,
    }
}

#[derive(Clone, Copy)]
enum GamepadListPickerHeading<'a> {
    Title(&'a str),
    FavoriteTabs(GamepadFavoritePickerTab),
}

#[allow(clippy::too_many_arguments)]
fn draw_gamepad_list_picker_overlay_layout(
    ctx: &egui::Context,
    full_rect: egui::Rect,
    id: egui::Id,
    heading: GamepadListPickerHeading<'_>,
    footer: &str,
    len: usize,
    cursor: GamepadListCursor,
    empty_label: Option<&str>,
    mut row_text: impl FnMut(usize) -> (String, String),
) -> GamepadRingPickerDrawnLayout {
    let frame = egui::Frame::new()
        .fill(egui::Color32::from_black_alpha(224))
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(90)))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(14));
    let frame_margin = frame.total_margin().sum();
    let panel_w = (full_rect.width() * 0.62)
        .clamp(360.0, 640.0)
        .min((full_rect.width() - 32.0).max(120.0));
    let inner_w = (panel_w - frame_margin.x).max(1.0);
    let text_galley = |text: &str, size, color, width| {
        ctx.fonts_mut(|fonts| {
            fonts.layout(
                text.to_string(),
                egui::FontId::proportional(size),
                color,
                width,
            )
        })
    };
    let style = ctx.global_style();
    let headings = match heading {
        GamepadListPickerHeading::Title(title) => {
            vec![text_galley(title, 17.0, egui::Color32::WHITE, inner_w)]
        }
        GamepadListPickerHeading::FavoriteTabs(tab) => {
            let mut remaining_w = inner_w;
            [
                GamepadFavoritePickerTab::Favorites,
                GamepadFavoritePickerTab::SmartFolders,
            ]
            .iter()
            .map(|candidate| {
                let active = *candidate == tab;
                let mut job = egui::text::LayoutJob::simple(
                    candidate.label().to_string(),
                    egui::FontId::proportional(if active { 17.0 } else { 15.0 }),
                    egui::Color32::from_white_alpha(if active { 255 } else { 180 }),
                    remaining_w.max(1.0),
                );
                if active {
                    job.sections[0].format.background = egui::Color32::from_rgb(56, 94, 138);
                }
                let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
                remaining_w -= galley.size().x + style.spacing.item_spacing.x + 10.0;
                galley
            })
            .collect()
        }
    };
    let heading_h = headings
        .iter()
        .map(|galley| galley.size().y)
        .fold(0.0_f32, f32::max)
        .max(
            if matches!(heading, GamepadListPickerHeading::FavoriteTabs(_)) {
                style.spacing.interact_size.y
            } else {
                0.0
            },
        );
    let footer = text_galley(footer, 12.0, egui::Color32::from_white_alpha(190), inner_w);
    let chrome_h = frame_margin.y + heading_h + 6.0 + 8.0 + footer.size().y;
    let row_h = 34.0;
    let desired_rows = len.min(GAMEPAD_LIST_VISIBLE_ROWS).max(1);
    let panel_h =
        (chrome_h + row_h * desired_rows as f32).min((full_rect.height() - 32.0).max(120.0));
    let panel = egui::Rect::from_center_size(full_rect.center(), egui::vec2(panel_w, panel_h));
    let visible_rows = (((panel_h - chrome_h).max(row_h) / row_h).floor() as usize)
        .max(1)
        .min(desired_rows);
    let selected = cursor.selected.min(len.saturating_sub(1));
    // Preserve the existing cursor window where it fits. A smaller viewport
    // changes only its projection, keeping the selected entry reachable.
    let start = cursor
        .scroll_top
        .min(len.saturating_sub(visible_rows))
        .min(selected)
        .max(selected.saturating_sub(visible_rows - 1));
    let end = (start + visible_rows).min(len);
    let scrollbar_gutter = if len > visible_rows { 18.0 } else { 0.0 };
    let mut content = egui::Rect::NOTHING;
    let mut selected_rect = None;
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(panel.min)
        .show(ctx, |ui| {
            ui.set_min_size(panel.size());
            frame.show(ui, |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 0.0;
                if matches!(heading, GamepadListPickerHeading::FavoriteTabs(_)) {
                    ui.horizontal(|ui| {
                        for galley in &headings {
                            ui.label(galley.clone());
                            ui.add_space(10.0);
                        }
                    });
                } else {
                    ui.label(headings[0].clone());
                }
                ui.add_space(6.0);
                let mut first_row_rect = None;
                let mut last_row_rect = None;
                if len == 0 {
                    if let Some(label) = empty_label {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), row_h),
                            egui::Sense::hover(),
                        );
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            label,
                            egui::FontId::proportional(14.5),
                            egui::Color32::from_white_alpha(180),
                        );
                    }
                }
                for idx in start..end {
                    let (label, value) = row_text(idx);
                    let is_selected = idx == selected;
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Sense::hover(),
                    );
                    first_row_rect.get_or_insert(rect);
                    last_row_rect = Some(rect);
                    if is_selected {
                        selected_rect = Some(rect);
                    }
                    let row_rect = egui::Rect::from_min_max(
                        rect.min,
                        egui::pos2((rect.max.x - scrollbar_gutter).max(rect.min.x), rect.max.y),
                    );
                    ui.painter().rect_filled(
                        row_rect,
                        5.0,
                        if is_selected {
                            egui::Color32::from_rgb(56, 94, 138)
                        } else {
                            egui::Color32::TRANSPARENT
                        },
                    );
                    ui.painter().text(
                        egui::pos2(row_rect.min.x + 10.0, row_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::FontId::proportional(if is_selected { 15.5 } else { 14.5 }),
                        egui::Color32::from_white_alpha(if is_selected { 255 } else { 220 }),
                    );
                    ui.painter().text(
                        egui::pos2(row_rect.max.x - 10.0, row_rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        value,
                        egui::FontId::proportional(12.5),
                        egui::Color32::from_white_alpha(if is_selected { 235 } else { 180 }),
                    );
                }
                if let (Some(first), Some(last)) = (first_row_rect, last_row_rect) {
                    draw_picker_scrollbar(
                        ui.painter(),
                        egui::Rect::from_min_max(first.min, last.max),
                        len,
                        visible_rows,
                        start,
                    );
                }
                ui.add_space(8.0);
                ui.label(footer.clone());
                content = ui.min_rect();
            });
        });
    GamepadRingPickerDrawnLayout {
        panel,
        actual_panel: area.response.rect,
        content,
        selected: selected_rect,
        drawn_rows: end - start,
    }
}

fn draw_picker_scrollbar(
    painter: &egui::Painter,
    rows_rect: egui::Rect,
    total_rows: usize,
    visible_rows: usize,
    scroll_top: usize,
) {
    if total_rows <= visible_rows || visible_rows == 0 {
        return;
    }
    let track = egui::Rect::from_min_max(
        egui::pos2(rows_rect.max.x - 8.0, rows_rect.min.y + 4.0),
        egui::pos2(rows_rect.max.x - 3.0, rows_rect.max.y - 4.0),
    );
    if track.height() <= 4.0 {
        return;
    }
    painter.rect_filled(track, 2.5, egui::Color32::from_white_alpha(48));
    let ratio = visible_rows as f32 / total_rows as f32;
    let thumb_h = (track.height() * ratio).clamp(18.0, track.height());
    let max_scroll = total_rows.saturating_sub(visible_rows).max(1) as f32;
    let t = (scroll_top as f32 / max_scroll).clamp(0.0, 1.0);
    let thumb_top = track.min.y + (track.height() - thumb_h) * t;
    let thumb = egui::Rect::from_min_max(
        egui::pos2(track.min.x, thumb_top),
        egui::pos2(track.max.x, thumb_top + thumb_h),
    );
    painter.rect_filled(thumb, 2.5, egui::Color32::from_white_alpha(180));
}

fn video_marker_kind_label(kind: crate::ui_fullscreen::NavMarkerKind) -> &'static str {
    match kind {
        crate::ui_fullscreen::NavMarkerKind::Chapter => "チャプター",
        crate::ui_fullscreen::NavMarkerKind::Bookmark => "ブックマーク",
        crate::ui_fullscreen::NavMarkerKind::Pin => "ピン",
    }
}

fn video_marker_primary_label(marker: &crate::ui_fullscreen::NavMarker) -> String {
    format!(
        "{} {}",
        crate::ui_helpers::format_hms(marker.pts),
        video_marker_kind_label(marker.kind)
    )
}

fn video_marker_secondary_label(marker: &crate::ui_fullscreen::NavMarker) -> String {
    marker
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .unwrap_or("")
        .to_string()
}

fn video_marker_seek_toast(marker: &crate::ui_fullscreen::NavMarker) -> String {
    let title = video_marker_secondary_label(marker);
    if title.is_empty() {
        video_marker_primary_label(marker)
    } else {
        format!("{}: {}", video_marker_primary_label(marker), title)
    }
}

fn ring_direction_short_label(direction: RingDirection) -> &'static str {
    match direction {
        RingDirection::Up => "上",
        RingDirection::UpRight => "右上",
        RingDirection::Right => "右",
        RingDirection::DownRight => "右下",
        RingDirection::Down => "下",
        RingDirection::DownLeft => "左下",
        RingDirection::Left => "左",
        RingDirection::UpLeft => "左上",
    }
}

fn ring_guide_heading_detail(
    slots: &[RingActionId],
    context: RingShortcutContext,
    selected: Option<RingDirection>,
    fallback_heading: &str,
    fallback_detail: &str,
) -> (String, String) {
    if let Some(direction) = selected {
        let action = slots
            .get(direction.slot_index())
            .cloned()
            .unwrap_or_default();
        (
            ring_direction_short_label(direction).to_string(),
            action.label_for_context(context).to_string(),
        )
    } else {
        (fallback_heading.to_string(), fallback_detail.to_string())
    }
}

fn deadzone(value: f32) -> f32 {
    if value.abs() < DEADZONE { 0.0 } else { value }
}

fn stick_pair(state: &GamepadInputState, x_axis: PadAxis, y_axis: PadAxis) -> egui::Vec2 {
    egui::vec2(deadzone(state.axis(x_axis)), deadzone(state.axis(y_axis)))
}

fn dominant_stick_dir(stick: egui::Vec2) -> Option<PadDir> {
    if stick.length_sq() == 0.0 {
        return None;
    }
    if stick.x.abs() >= stick.y.abs() {
        if stick.x > 0.0 {
            Some(PadDir::Right)
        } else {
            Some(PadDir::Left)
        }
    } else if stick.y > 0.0 {
        Some(PadDir::Up)
    } else {
        Some(PadDir::Down)
    }
}

fn ring_direction_from_stick(stick: egui::Vec2) -> Option<RingDirection> {
    if stick.length_sq() < RING_STICK_COMMIT_THRESHOLD * RING_STICK_COMMIT_THRESHOLD {
        return None;
    }
    let degrees = stick.y.atan2(stick.x).to_degrees();
    Some(ring_direction_from_angle_degrees(degrees))
}

fn ring_direction_from_stick_with_hysteresis(
    stick: egui::Vec2,
    previous: Option<RingDirection>,
) -> Option<RingDirection> {
    if stick.length_sq() < RING_STICK_COMMIT_THRESHOLD * RING_STICK_COMMIT_THRESHOLD {
        return None;
    }
    let degrees = stick.y.atan2(stick.x).to_degrees();
    if let Some(previous) = previous {
        let sticky_width = 22.5 + RING_STICK_HYSTERESIS_DEGREES;
        if angular_distance_deg(degrees, ring_direction_input_angle_deg(previous)) <= sticky_width {
            return Some(previous);
        }
    }
    Some(ring_direction_from_angle_degrees(degrees))
}

fn ring_direction_from_angle_degrees(degrees: f32) -> RingDirection {
    if (-22.5..22.5).contains(&degrees) {
        RingDirection::Right
    } else if (22.5..67.5).contains(&degrees) {
        RingDirection::UpRight
    } else if (67.5..112.5).contains(&degrees) {
        RingDirection::Up
    } else if (112.5..157.5).contains(&degrees) {
        RingDirection::UpLeft
    } else if degrees >= 157.5 || degrees < -157.5 {
        RingDirection::Left
    } else if (-157.5..-112.5).contains(&degrees) {
        RingDirection::DownLeft
    } else if (-112.5..-67.5).contains(&degrees) {
        RingDirection::Down
    } else {
        RingDirection::DownRight
    }
}

fn ring_direction_input_angle_deg(direction: RingDirection) -> f32 {
    match direction {
        RingDirection::Right => 0.0,
        RingDirection::UpRight => 45.0,
        RingDirection::Up => 90.0,
        RingDirection::UpLeft => 135.0,
        RingDirection::Left => 180.0,
        RingDirection::DownLeft => -135.0,
        RingDirection::Down => -90.0,
        RingDirection::DownRight => -45.0,
    }
}

fn angular_distance_deg(a: f32, b: f32) -> f32 {
    ((a - b + 180.0).rem_euclid(360.0) - 180.0).abs()
}

fn mouse_flick_direction(flick: &MouseFlickState) -> Option<RingDirection> {
    let delta = flick.current_pos - flick.start_pos;
    if delta.length() < MOUSE_FLICK_NEUTRAL_RADIUS_PX {
        return None;
    }
    ring_direction_from_stick(egui::vec2(delta.x, -delta.y))
}

fn continuous_reading_stick_axis(
    reading_flow: ReadingFlow,
    reading_direction: ReadingDirection,
    stick: egui::Vec2,
) -> Option<f32> {
    let axis = if reading_flow.is_vertical() {
        -stick.y
    } else if reading_flow.is_horizontal() {
        if reading_direction == ReadingDirection::Rtl {
            -stick.x
        } else {
            stick.x
        }
    } else {
        return None;
    };
    (axis.abs() > 0.0).then_some(axis)
}

fn picker_rows_for_context(context: RingShortcutContext) -> &'static [RingPickerRowId] {
    match context {
        RingShortcutContext::Grid => GRID_PICKER_ROWS,
        RingShortcutContext::ImageFullscreen => IMAGE_PICKER_ROWS,
        RingShortcutContext::VideoFullscreen => VIDEO_PICKER_ROWS,
    }
}

fn cycle_index(len: usize, current: usize, delta: i32) -> usize {
    if len == 0 {
        return 0;
    }
    let current = current.min(len - 1) as i32;
    (current + delta).rem_euclid(len as i32) as usize
}

fn cycle_value<T: Copy + PartialEq>(values: &[T], current: T, delta: i32) -> T {
    if values.is_empty() {
        return current;
    }
    let current = values.iter().position(|&v| v == current).unwrap_or(0);
    values[cycle_index(values.len(), current, delta)]
}

fn smart_folder_picker_value(definition: &crate::settings::SmartFolderDefinition) -> String {
    let enabled = definition.rules.iter().filter(|rule| rule.enabled).count();
    if enabled == 0 {
        "表示条件なし".to_string()
    } else {
        format!("有効な条件: {enabled}件")
    }
}

fn initial_gamepad_favorite_picker_tab(
    items_are_smart_folder_view: bool,
    favorite_len: usize,
    smart_folder_len: usize,
) -> GamepadFavoritePickerTab {
    if items_are_smart_folder_view && smart_folder_len > 0 {
        GamepadFavoritePickerTab::SmartFolders
    } else if favorite_len > 0 {
        GamepadFavoritePickerTab::Favorites
    } else {
        GamepadFavoritePickerTab::SmartFolders
    }
}

fn set_gamepad_favorite_picker_tab(
    picker: &mut GamepadFavoritePickerState,
    tab: GamepadFavoritePickerTab,
    len: usize,
) -> bool {
    if picker.tab == tab {
        return false;
    }
    picker.tab = tab;
    update_gamepad_list_cursor(picker.active_cursor_mut(), len);
    true
}

fn update_gamepad_list_cursor(cursor: &mut GamepadListCursor, len: usize) {
    if len == 0 {
        cursor.selected = 0;
        cursor.scroll_top = 0;
        return;
    }
    let visible = len.min(GAMEPAD_LIST_VISIBLE_ROWS).max(1);
    cursor.selected = cursor.selected.min(len - 1);
    if cursor.selected < cursor.scroll_top {
        cursor.scroll_top = cursor.selected;
    } else if cursor.selected >= cursor.scroll_top + visible {
        cursor.scroll_top = cursor.selected + 1 - visible;
    }
    cursor.scroll_top = cursor.scroll_top.min(len.saturating_sub(visible));
}

fn update_video_marker_picker_scroll(picker: &mut GamepadVideoMarkerPickerState, len: usize) {
    if len == 0 {
        picker.selected = 0;
        picker.scroll_top = 0;
        return;
    }
    let visible = len.min(GAMEPAD_LIST_VISIBLE_ROWS).max(1);
    picker.selected = picker.selected.min(len - 1);
    if picker.selected < picker.scroll_top {
        picker.scroll_top = picker.selected;
    } else if picker.selected >= picker.scroll_top + visible {
        picker.scroll_top = picker.selected + 1 - visible;
    }
    picker.scroll_top = picker.scroll_top.min(len.saturating_sub(visible));
}

fn update_location_picker_scroll(picker: &mut GamepadLocationPickerState) {
    let len = picker.entries.len();
    if len == 0 {
        picker.selected = 0;
        picker.scroll_top = 0;
        return;
    }
    let visible = len.min(GAMEPAD_LIST_VISIBLE_ROWS).max(1);
    picker.selected = picker.selected.min(len - 1);
    if picker.selected < picker.scroll_top {
        picker.scroll_top = picker.selected;
    } else if picker.selected >= picker.scroll_top + visible {
        picker.scroll_top = picker.selected + 1 - visible;
    }
    picker.scroll_top = picker.scroll_top.min(len.saturating_sub(visible));
}

fn cycle_rating(current: u8, delta: i32) -> u8 {
    cycle_index(6, current.min(5) as usize, delta) as u8
}

fn video_continuous_mode_values() -> &'static [VideoContinuousMode] {
    &[
        VideoContinuousMode::Off,
        VideoContinuousMode::Continuous,
        VideoContinuousMode::ContinuousLoop,
    ]
}

fn picker_row_supports_value_list(row: RingPickerRowId) -> bool {
    matches!(
        row,
        RingPickerRowId::ItemRating
            | RingPickerRowId::ContainerRating
            | RingPickerRowId::SpreadMode
            | RingPickerRowId::ReadingFlow
            | RingPickerRowId::ReadingDirection
            | RingPickerRowId::FitMode
            | RingPickerRowId::UpscaleModel
            | RingPickerRowId::VideoPlaybackSpeed
            | RingPickerRowId::VideoContinuousMode
    )
}

fn picker_restricted_upscale_index(
    picker: &RingPickerState,
    mode: crate::settings::AiFeatureMode,
) -> Option<usize> {
    if picker.drill?.mode != PickerListMode::RowValues(RingPickerRowId::UpscaleModel) {
        return None;
    }
    crate::adjustment::upscale_menu_items_with_users(
        mode,
        &picker.upscale_select_slots,
        &picker.upscale_user_models,
    )
    .iter()
    .position(|(_, value)| {
        crate::adjustment::upscale_model_mode_guidance(mode, value.as_deref()).is_some()
    })
}

fn picker_list_len_for_state(
    picker: &RingPickerState,
    list: PickerListState,
    ai_mode: crate::settings::AiFeatureMode,
) -> usize {
    match list.mode {
        PickerListMode::PostFilterGroup => POST_FILTER_GROUPS.len(),
        PickerListMode::PostFilterItem { group } => POST_FILTER_GROUPS
            .get(group)
            .map(|g| g.filters.len())
            .unwrap_or(0),
        PickerListMode::RowValues(row) => picker_row_value_len(picker, row, ai_mode),
    }
}

fn picker_row_value_len(
    picker: &RingPickerState,
    row: RingPickerRowId,
    ai_mode: crate::settings::AiFeatureMode,
) -> usize {
    match row {
        RingPickerRowId::ItemRating | RingPickerRowId::ContainerRating => 6,
        RingPickerRowId::SpreadMode => SpreadMode::all().len(),
        RingPickerRowId::ReadingFlow => ReadingFlow::all().len(),
        RingPickerRowId::ReadingDirection => 2,
        RingPickerRowId::FitMode => {
            FullscreenFitMode::selectable_for_flow(picker.reading_flow).len()
        }
        RingPickerRowId::UpscaleModel => crate::adjustment::upscale_menu_items_with_users(
            ai_mode,
            &picker.upscale_select_slots,
            &picker.upscale_user_models,
        )
        .len(),
        RingPickerRowId::VideoPlaybackSpeed => crate::video::clock::PLAYBACK_SPEED_CHOICES.len(),
        RingPickerRowId::VideoContinuousMode => video_continuous_mode_values().len(),
        _ => 0,
    }
}

fn picker_row_value_labels(
    picker: &RingPickerState,
    row: RingPickerRowId,
    ai_mode: crate::settings::AiFeatureMode,
) -> Vec<String> {
    match row {
        RingPickerRowId::ItemRating | RingPickerRowId::ContainerRating => {
            (0..=5).map(rating_label).collect()
        }
        RingPickerRowId::SpreadMode => SpreadMode::all()
            .iter()
            .map(|mode| mode.label().to_string())
            .collect(),
        RingPickerRowId::ReadingFlow => ReadingFlow::all()
            .iter()
            .map(|flow| flow.label().to_string())
            .collect(),
        RingPickerRowId::ReadingDirection => [ReadingDirection::Ltr, ReadingDirection::Rtl]
            .iter()
            .map(|direction| direction.label().to_string())
            .collect(),
        RingPickerRowId::FitMode => FullscreenFitMode::selectable_for_flow(picker.reading_flow)
            .iter()
            .map(|mode| mode.label().to_string())
            .collect(),
        RingPickerRowId::UpscaleModel => crate::adjustment::upscale_menu_items_with_users(
            ai_mode,
            &picker.upscale_select_slots,
            &picker.upscale_user_models,
        )
        .into_iter()
        .map(|(label, _)| label.to_string())
        .collect(),
        RingPickerRowId::VideoPlaybackSpeed => crate::video::clock::PLAYBACK_SPEED_CHOICES
            .iter()
            .map(|&speed| crate::video::clock::format_playback_speed(speed))
            .collect(),
        RingPickerRowId::VideoContinuousMode => video_continuous_mode_values()
            .iter()
            .map(|mode| mode.label().to_string())
            .collect(),
        _ => Vec::new(),
    }
}

fn picker_row_value_index(
    picker: &RingPickerState,
    row: RingPickerRowId,
    ai_mode: crate::settings::AiFeatureMode,
) -> usize {
    match row {
        RingPickerRowId::ItemRating => picker.item_rating.min(5) as usize,
        RingPickerRowId::ContainerRating => picker.container_rating.min(5) as usize,
        RingPickerRowId::SpreadMode => SpreadMode::all()
            .iter()
            .position(|&mode| mode == picker.spread_mode)
            .unwrap_or(0),
        RingPickerRowId::ReadingFlow => ReadingFlow::all()
            .iter()
            .position(|&flow| flow == picker.reading_flow)
            .unwrap_or(0),
        RingPickerRowId::ReadingDirection => [ReadingDirection::Ltr, ReadingDirection::Rtl]
            .iter()
            .position(|&direction| direction == picker.reading_direction)
            .unwrap_or(0),
        RingPickerRowId::FitMode => {
            let values = FullscreenFitMode::selectable_for_flow(picker.reading_flow);
            let current = picker.fit_mode.effective_for_flow(picker.reading_flow);
            values.iter().position(|&mode| mode == current).unwrap_or(0)
        }
        RingPickerRowId::UpscaleModel => crate::adjustment::upscale_menu_items_with_users(
            ai_mode,
            &picker.upscale_select_slots,
            &picker.upscale_user_models,
        )
        .iter()
        .position(|(_, key)| key.as_deref() == picker.upscale_model_key.as_deref())
        .unwrap_or(0),
        RingPickerRowId::VideoPlaybackSpeed => crate::video::clock::PLAYBACK_SPEED_CHOICES
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (*a - picker.video_playback_speed)
                    .abs()
                    .partial_cmp(&(*b - picker.video_playback_speed).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(idx, _)| idx)
            .unwrap_or(0),
        RingPickerRowId::VideoContinuousMode => video_continuous_mode_values()
            .iter()
            .position(|&mode| mode == picker.video_continuous_mode)
            .unwrap_or(0),
        _ => 0,
    }
}

fn post_filter_group_index(filter: PostFilter) -> usize {
    POST_FILTER_GROUPS
        .iter()
        .position(|group| group.filters.contains(&filter))
        .unwrap_or(0)
}

fn post_filter_item_index_in_group(filter: PostFilter, group: usize) -> usize {
    POST_FILTER_GROUPS
        .get(group)
        .and_then(|group| group.filters.iter().position(|&f| f == filter))
        .unwrap_or(0)
}

fn rating_label(stars: u8) -> String {
    let stars = stars.min(5) as usize;
    format!("{}{}", "★".repeat(stars), "☆".repeat(5 - stars))
}

fn mark_picker_dirty(picker: &mut RingPickerState, row: RingPickerRowId) {
    if !picker.dirty_rows.contains(&row) {
        picker.dirty_rows.push(row);
    }
}

fn cycle_video_playback_speed(current: f64, delta: i32) -> f64 {
    use crate::video::clock::{PLAYBACK_SPEED_CHOICES, step_playback_speed};
    if delta == 0 {
        return current;
    }
    let wrap = if delta > 0 {
        PLAYBACK_SPEED_CHOICES[0]
    } else {
        PLAYBACK_SPEED_CHOICES[PLAYBACK_SPEED_CHOICES.len() - 1]
    };
    let mut speed = current;
    let steps = 1 + (delta.unsigned_abs() - 1) % PLAYBACK_SPEED_CHOICES.len() as u32;
    for _ in 0..steps {
        speed = step_playback_speed(speed, delta).unwrap_or(wrap);
    }
    speed
}

#[cfg(test)]
impl App {
    /// Observe the actual media-handler request without spawning a resolver or player.
    pub(crate) fn capture_manual_media_request_for_test(
        &mut self,
        action: impl FnOnce(&mut Self),
    ) -> (Vec<usize>, u32, &'static str) {
        self.capture_manual_media_request_with_result_for_test(None, action)
    }

    /// Exercise same-frame resolver completion through production navigation.
    pub(crate) fn capture_manual_media_request_with_ready_target_for_test(
        &mut self,
        target_idx: usize,
        action: impl FnOnce(&mut Self),
    ) -> (Vec<usize>, u32, &'static str) {
        self.capture_manual_media_request_with_result_for_test(Some(target_idx), action)
    }

    fn capture_manual_media_request_with_result_for_test(
        &mut self,
        target_idx: Option<usize>,
        action: impl FnOnce(&mut Self),
    ) -> (Vec<usize>, u32, &'static str) {
        assert!(self.media_navigation_resolver.is_none());
        assert!(self.media_navigation_pending.is_none());
        let (request_tx, request_rx) = std::sync::mpsc::channel();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        if let Some(target_idx) = target_idx {
            result_tx
                .send(super::MediaNavigationResolverResponse {
                    request_id: 1,
                    result: super::MediaNavigationResolveResult {
                        target_idx: Some(target_idx),
                        missing: vec![],
                    },
                })
                .unwrap();
        }
        self.media_navigation_resolver = Some(super::MediaNavigationResolver {
            request_tx,
            result_rx,
            // Match spawn(): allocate_request_id increments before returning,
            // so the prequeued response above belongs to the first request (1).
            next_request_id: 0,
        });
        action(self);
        let request = request_rx
            .try_recv()
            .expect("the handler sends one media request");
        if target_idx.is_some() {
            assert_eq!(
                request.request_id, 1,
                "the ready response must match the real request"
            );
            assert!(
                self.media_navigation_pending.is_none(),
                "the matching ready response is consumed in this frame"
            );
        }
        assert!(request_rx.try_recv().is_err(), "one request per input");
        self.media_navigation_pending = None;
        self.media_navigation_resolver = None;
        (
            request
                .candidates
                .into_iter()
                .map(|candidate| candidate.idx)
                .collect(),
            request.required_matches,
            request.source,
        )
    }
}

#[cfg(test)]
mod manual_nav_wrap_input_tests {
    use super::*;
    use crate::ui_fullscreen::page_turn_submission_tests::{frame, ready_app};

    fn single_rtl_pad_direction(dir: PadDir, expected: usize) {
        let ctx = egui::Context::default();
        let mut app = ready_app(&ctx, SpreadMode::Single);
        app.settings.page_turn_animation_enabled = false;
        app.reading_direction = crate::settings::ReadingDirection::Rtl;
        app.fullscreen_idx = Some(1);
        app.selected = Some(1);
        assert_eq!(app.dpad_route(), DpadRoute::Still(1));
        frame(&ctx, |_, ctx| {
            app.handle_gamepad_direction(ctx, dir, false);
        });
        assert_eq!(app.fullscreen_idx, Some(expected));
    }

    #[test]
    fn single_rtl_pad_right_goes_to_previous_page() {
        single_rtl_pad_direction(PadDir::Right, 0);
    }

    #[test]
    fn single_rtl_pad_left_goes_to_next_page() {
        single_rtl_pad_direction(PadDir::Left, 2);
    }

    #[test]
    fn manual_nav_wrap_gamepad_and_assigned_mouse_page_steps_land_at_the_same_endpoint() {
        for wrap in [false, true] {
            for forward in [false, true] {
                let current = if forward { 3 } else { 0 };
                let expected = if wrap { 3 - current } else { current };
                for mouse in [false, true] {
                    let ctx = egui::Context::default();
                    let mut app = ready_app(&ctx, SpreadMode::Single);
                    app.settings.page_turn_animation_enabled = false;
                    app.settings.fullscreen_manual_nav_wrap = wrap;
                    app.fullscreen_idx = Some(current);
                    app.selected = Some(current);
                    frame(&ctx, |_, ctx| {
                        if mouse {
                            // The released mouse assignment is a source-page step
                            // in Single/Split mode and a pairing nudge in Spread.
                            let action = if forward {
                                RingActionId::ImageSpreadShiftNext
                            } else {
                                RingActionId::ImageSpreadShiftPrev
                            };
                            let profile = app
                                .settings
                                .ring_shortcuts
                                .mouse_button_profile_mut(RingShortcutContext::ImageFullscreen);
                            profile.back = action.clone();
                            let dispatched = app.dispatch_mouse_button(
                                ctx,
                                MouseButtonSlot::Back,
                                crate::app::ActionSurface::Viewer,
                                "manual-wrap-mouse-test",
                            );
                            assert_eq!(dispatched.dispatched_action, Some(action));
                        } else {
                            app.navigate_gamepad_still(ctx, current, if forward { 1 } else { -1 });
                        }
                    });
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(expected),
                        "wrap={wrap} forward={forward} mouse={mouse}"
                    );
                    if wrap {
                        assert!(app.fs_boundary_hint.is_none());
                    } else {
                        assert!(
                            matches!(app.fs_boundary_hint, Some(crate::ui_fullscreen::FsBoundaryHint::Edge { at_end, .. }) if at_end == forward)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn manual_nav_wrap_does_not_change_assigned_home_end_or_spread_nudge() {
        for wrap in [false, true] {
            for end in [false, true] {
                let ctx = egui::Context::default();
                let mut app = ready_app(&ctx, SpreadMode::Single);
                app.settings.page_turn_animation_enabled = false;
                app.settings.fullscreen_manual_nav_wrap = wrap;
                app.fullscreen_idx = Some(1);
                app.settings
                    .ring_shortcuts
                    .mouse_button_profile_mut(RingShortcutContext::ImageFullscreen)
                    .back = if end {
                    RingActionId::ImageEnd
                } else {
                    RingActionId::ImageHome
                };
                for _ in 0..2 {
                    frame(&ctx, |_, ctx| {
                        app.apply_mouse_button(
                            ctx,
                            MouseButtonSlot::Back,
                            crate::app::ActionSurface::Viewer,
                            "manual-wrap-jump-test",
                        );
                    });
                    assert_eq!(app.fullscreen_idx, Some(if end { 3 } else { 0 }));
                }
                assert!(
                    matches!(app.fs_boundary_hint, Some(crate::ui_fullscreen::FsBoundaryHint::Edge { at_end, .. }) if at_end == end)
                );
            }
            let ctx = egui::Context::default();
            let mut app = ready_app(&ctx, SpreadMode::Ltr);
            app.settings.page_turn_animation_enabled = false;
            app.settings.fullscreen_manual_nav_wrap = wrap;
            app.fullscreen_idx = Some(0);
            let before = app.spread_shift_anchor_idx();
            frame(&ctx, |_, ctx| {
                app.apply_ring_image_spread_shift(ctx, -1, "manual-wrap-nudge-test");
            });
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.spread_shift_anchor_idx(), before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FAVORITE_PICKER_HELP, GAMEPAD_LIST_VISIBLE_ROWS, GamepadListPickerHeading,
        draw_gamepad_list_picker_overlay_layout, draw_gamepad_ring_picker_overlay_layout,
    };

    #[cfg(windows)]
    #[test]
    fn prep_1406_button_resolver_shares_legacy_and_screen_owned_bindings() {
        use crate::assigned_route::{AssignmentOrigin, NEW_ASSIGNMENT_SCREENS, ScreenAssignments};
        use crate::keymap::{KeyAction, OperationScreenId as Screen};
        use crate::ring_shortcut::{MouseButtonSlot, RingActionId, RingShortcutContext};
        let mut app = crate::app::setup_app_for_test();
        let norm = RingActionId::Key(KeyAction::VideoNormalizeToggle);
        app.settings.ring_shortcuts.mouse_buttons_video.back = norm.clone();
        let (origin, action) = app.resolve_mouse_button_action(
            RingShortcutContext::VideoFullscreen,
            MouseButtonSlot::Back,
            NEW_ASSIGNMENT_SCREENS,
        );
        assert_eq!(origin, AssignmentOrigin::Legacy(Screen::Video));
        assert_eq!(action, norm);
        app.settings.audio_normalize_enabled = true;
        app.items = vec![crate::grid_item::GridItem::Image(
            app.tmp.path().join("binding.png"),
        )];
        app.fullscreen_idx = Some(0);
        app.erase_mode = true;
        app.settings.ring_shortcuts.screens.insert(
            Screen::Erase.name().into(),
            ScreenAssignments {
                back: Some(RingActionId::None),
                ..Default::default()
            },
        );
        let (origin, action) = app.resolve_mouse_button_action(
            RingShortcutContext::ImageFullscreen,
            MouseButtonSlot::Back,
            NEW_ASSIGNMENT_SCREENS,
        );
        assert_eq!(origin, AssignmentOrigin::Own(Screen::Erase));
        assert_eq!(action, RingActionId::None);
    }

    #[test]
    fn auto_aspect_gamepad_start_accept_keeps_same_root_guard_and_other_root_navigation() {
        use crate::gamepad::PadButton;
        use crate::ring_shortcut::GamepadFavoritePickerTab;
        use crate::settings::{SmartFolderDefinition, SmartFolderRule, ThumbAspect};
        use std::time::{Duration, Instant};

        fn settle(app: &mut crate::app::App, ctx: &egui::Context, id: uuid::Uuid) {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                app.poll_sidecar_restore(ctx);
                app.poll_smart_folder(ctx);
                if !app.smart_folder_busy() && !app.sidecar_restore_active() {
                    assert!(app.items_are_smart_folder_view);
                    assert_eq!(app.current_smart_folder_id, Some(id));
                    assert_eq!(app.items.len(), 1);
                    return;
                }
                assert!(Instant::now() < deadline, "Smart root did not settle");
                std::thread::yield_now();
            }
        }

        fn press(app: &mut crate::app::App, ctx: &egui::Context, button: PadButton) {
            // Real button dispatch, excluding only the native foreground/device polling gate.
            assert!(
                app.dispatch_gamepad_button(
                    ctx,
                    super::PadAction {
                        operation_id: super::PadOperationId::unassigned(),
                        button,
                        kind: super::PadActionKind::Press,
                    }
                )
                .is_none()
            );
        }

        for other_definition in [false, true] {
            let mut env = crate::app::setup_app_for_test();
            env.settings.thumb_aspect_auto = true;
            env.auto_aspect_cache_db = None;
            let mut definitions = Vec::new();
            for index in 0..2 {
                let source = env.tmp.path().join(format!("smart-pad-{index}"));
                std::fs::create_dir(&source).unwrap();
                image::RgbImage::new(2, 3)
                    .save(source.join("page.png"))
                    .unwrap();
                let mut definition = SmartFolderDefinition::new(format!("Pad {index}"));
                definition
                    .rules
                    .push(SmartFolderRule::new(source, true, Default::default()));
                definitions.push(definition);
            }
            let first = definitions[0].id;
            let target = definitions[usize::from(other_definition)].id;
            env.settings.smart_folders = definitions;
            let ctx = egui::Context::default();
            env.open_smart_folder_from_navigation(first, false);
            settle(&mut env, &ctx, first);
            let started = Instant::now() - Duration::from_secs(2);
            env.auto_aspect.generation_started_at = Some(started);
            env.last_input_at = Some(Instant::now());
            let generation = env.items_generation;

            press(&mut env, &ctx, PadButton::Start);
            let picker = env.gamepad_favorite_picker.as_ref().unwrap();
            assert_eq!(picker.tab, GamepadFavoritePickerTab::SmartFolders);
            assert_eq!(picker.smart_folders.selected, 0);
            if other_definition {
                press(&mut env, &ctx, PadButton::DPadDown);
            }
            let accept_input = Instant::now();
            press(&mut env, &ctx, PadButton::South);
            assert!(env.gamepad_favorite_picker.is_none());
            assert!(env.last_input_at.unwrap() >= accept_input);
            settle(&mut env, &ctx, target);
            assert_ne!(env.items_generation, generation);
            assert_eq!(env.auto_aspect.items_generation, env.items_generation);
            if other_definition {
                assert!(env.auto_aspect.generation_started_at.unwrap() >= accept_input);
            } else {
                assert_eq!(env.auto_aspect.generation_started_at, Some(started));
                // Keep the accepted input young independently of worker duration.
                env.last_input_at = Some(Instant::now());
            }
            env.auto_aspect.reset_decision_only();
            env.auto_aspect.samples.clear();
            env.auto_aspect.samples.insert(0, 1.5);
            env.thumbnails
                .fill(crate::grid_item::ThumbnailState::Failed);
            env.maybe_apply_auto_aspect(false);
            if other_definition {
                assert_eq!(env.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
            } else {
                assert_eq!(env.auto_aspect.current, None);
                assert!(env.auto_aspect.streak.is_none());
                env.last_input_at = Some(Instant::now() - Duration::from_millis(510));
                env.maybe_apply_auto_aspect(false);
                assert_eq!(env.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
            }
        }
    }

    #[test]
    fn location_jump_key_ring_and_gamepad_picker_transport_targets_during_search() {
        use crate::keymap::KeyAction;
        use crate::ring_shortcut::{
            GamepadLocationEntry, GamepadLocationNav, GamepadLocationPickerState, MouseButtonSlot,
            RingActionId, RingDirection, RingShortcutContext,
        };
        use crate::ui_main::{AddressBarNav, LocationJumpTarget};
        let ctx = egui::Context::default();
        for kind in 0..4 {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            match kind {
                0 => {
                    app.global_search.active = true;
                }
                1 => {
                    app.current_folder = Some(app.tmp.path().join("pre-search"));
                    let row = app.tmp.path().join("result.zip");
                    crate::global_search_ui::adopt_everything_for_test(
                        &mut app,
                        &ctx,
                        "location-transport",
                        crate::global_search_ui::everything_dataset_for_test(vec![
                            crate::grid_item::GridItem::ZipFile(row),
                        ]),
                    );
                    assert!(matches!(
                        app.global_search.accepted,
                        crate::global_search_ui::SearchAccepted::Everything { .. }
                    ));
                }
                2 => app.favsearch.active = true,
                _ => app.tag_view.active = true,
            }
            let nav = app.apply_location_navigation_key_action(
                &ctx,
                KeyAction::GridOpenLocationDriveList,
                "test",
            );
            assert!(matches!(
                nav,
                Some(AddressBarNav::LocationJump(LocationJumpTarget::DriveList))
            ));
            let nav = app
                .apply_ring_action(
                    &ctx,
                    RingShortcutContext::Grid,
                    RingActionId::OpenLocationRating3,
                    "test",
                )
                .navigation;
            assert!(matches!(
                nav,
                Some(AddressBarNav::LocationJump(LocationJumpTarget::Rating(3)))
            ));
            assert!(
                app.rating_view_pending.is_none(),
                "input must not start rating before dispatch"
            );
            app.settings.ring_shortcuts.mouse_buttons_grid.back =
                RingActionId::OpenLocationDriveList;
            let mouse = app.dispatch_mouse_button(
                &ctx,
                MouseButtonSlot::Back,
                crate::app::ActionSurface::MainWindow,
                "test-mouse",
            );
            assert!(matches!(
                mouse.navigation,
                Some(AddressBarNav::LocationJump(LocationJumpTarget::DriveList))
            ));
            app.settings
                .ring_shortcuts
                .profile_mut(RingShortcutContext::Grid)
                .slots[RingDirection::Up.slot_index()] = RingActionId::OpenLocationBooksRoot;
            let ring = app
                .trigger_gamepad_ring_action(&ctx, RingDirection::Up)
                .navigation;
            assert!(matches!(
                ring,
                Some(AddressBarNav::LocationJump(LocationJumpTarget::BooksRoot))
            ));
            app.open_gamepad_location_picker(&ctx);
            assert!(app.gamepad_location_picker.is_some());
            app.gamepad_location_picker = Some(GamepadLocationPickerState {
                selected: 0,
                scroll_top: 0,
                entries: vec![GamepadLocationEntry {
                    label: "test".into(),
                    value: String::new(),
                    nav: GamepadLocationNav::ReadingHistory,
                }],
            });
            let nav = app.confirm_gamepad_location_picker(&ctx);
            assert!(matches!(
                nav,
                Some(AddressBarNav::LocationJump(
                    LocationJumpTarget::ReadingHistory
                ))
            ));
            assert!(!app.items_are_reading_history_view);
        }
    }

    #[test]
    fn location_jump_plain_inputs_use_same_transport_and_favorites_defer_search_decision() {
        use crate::ui_main::{AddressBarNav, LocationJumpTarget};
        let ctx = egui::Context::default();
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let nav = app.apply_location_navigation_key_action(
            &ctx,
            crate::keymap::KeyAction::GridOpenLocationDriveList,
            "test",
        );
        assert!(matches!(
            nav,
            Some(AddressBarNav::LocationJump(LocationJumpTarget::DriveList))
        ));
        let target = app.tmp.path().join("favorite");
        std::fs::create_dir(&target).unwrap();
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(
                "test".into(),
                target.clone(),
            ));
        app.global_search.active = true;
        let nav = app.apply_ring_favorite_slot(&ctx, 1, "test");
        assert!(matches!(nav, Some(AddressBarNav::WorkerFavorite(path)) if path == target));
        assert!(app.global_search.active);
    }

    #[test]
    fn saved_group_ring_book_request_is_allowed_during_grid_refresh() {
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        use std::sync::Arc;
        let mut app = crate::app::setup_app_for_test();
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.book_op_pending = Some(crate::books::BookOpPending {
            rx: receiver,
            intent: crate::books::BookOpIntent::List { navigation: None },
            shelf_scope: None,
        });
        let view = Arc::new(crate::filename_stack::StackView::build(
            Default::default(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            app.settings.stack_separator,
            app.settings.sort_order,
        ));
        app.stack_view = Some(Arc::clone(&view));
        app.stack_return_state =
            Some(crate::filename_stack_ui::StackReturnState::Refreshing { view });
        assert!(!app.grid_item_input_allowed());
        for action in RingActionId::available_for_context(RingShortcutContext::Grid)
            .iter()
            .filter(|action| action.saved_group_key_action().is_some())
        {
            assert!(
                super::grid_ring_action_allowed_during_refresh(action),
                "{action:?}"
            );
        }
        let nav = app
            .apply_ring_action(
                &egui::Context::default(),
                RingShortcutContext::Grid,
                RingActionId::OpenBook1,
                "saved-group-ring-test",
            )
            .navigation;
        assert!(nav.is_none());
        assert!(app.saved_group_open_request_id_for_test().is_some());
        assert!(app.saved_group_open_modal_visible());
    }

    #[cfg(windows)]
    #[test]
    fn gamepad_batch_stops_semantics_after_any_modal_but_delivers_releases() {
        use crate::gamepad::{PadButton, PadEvent};
        use crate::ring_shortcut::{RingActionId, RingDirection, RingShortcutContext};
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        for action in [RingActionId::OpenBook1, RingActionId::OpenPreferences] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let folder = app.tmp.path().join("parent").join("child");
            std::fs::create_dir_all(&folder).unwrap();
            app.current_folder = Some(folder.clone());
            app.settings.gamepad_enabled = true;
            app.settings
                .ring_shortcuts
                .profile_mut(RingShortcutContext::Grid)
                .slots[RingDirection::Up.slot_index()] = action.clone();
            let (_sender, receiver) = std::sync::mpsc::channel();
            app.book_op_pending = Some(crate::books::BookOpPending {
                rx: receiver,
                intent: crate::books::BookOpIntent::List { navigation: None },
                shelf_scope: None,
            });
            for event in [
                PadEvent::ButtonPressed(PadButton::West),
                PadEvent::ButtonPressed(PadButton::DPadUp),
                PadEvent::ButtonReleased(PadButton::West),
                PadEvent::ButtonReleased(PadButton::DPadUp),
                PadEvent::ButtonPressed(PadButton::East),
                PadEvent::ButtonReleased(PadButton::East),
            ] {
                app.gamepad.push_for_test(event);
            }
            let mut outcome = None;
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                let owner = app.keyboard_owner_for_pass(ctx);
                assert!(!owner.blocks_legacy_main_shortcuts());
                let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
                outcome = Some(app.dispatch_gamepad_batch(ctx, batch));
                // The owner remains cached even though the real modal opened.
                assert_eq!(app.keyboard_owner_for_pass(ctx), owner);
            })
            .drop_without_applying_deltas();
            let outcome = outcome.unwrap();
            assert!(app.common_modal_dialog_open(), "{action:?}");
            assert!(
                outcome.nav.is_none(),
                "B must not navigate after {action:?}"
            );
            assert!(!outcome.dispatch_allowed);
            assert!(app.folder_nav_pending.is_none());
            assert_eq!(app.current_folder.as_ref(), Some(&folder));
            for button in [PadButton::West, PadButton::East, PadButton::DPadUp] {
                assert!(
                    !app.gamepad.state.delivered_button_down(button),
                    "{button:?}"
                );
            }
            if action == RingActionId::OpenBook1 {
                assert!(app.saved_group_open_modal_visible());
            }
            app.cancel_saved_group_open_for_other_nav();
            app.show_preferences = false;
            assert!(
                app.handle_gamepad_back(&ctx).is_some(),
                "B is otherwise executable"
            );
        }
    }

    fn list_order_gamepad_fixture() -> crate::app::tests::phase_c_support::AppTestEnv {
        use crate::app::top_level_grid_view::TopLevelGridSurface;
        use crate::grid_item::{GridItem, ThumbnailState};
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let folder = app.tmp.path().join("gamepad-list-order");
        app.current_folder = Some(folder.clone());
        app.top_level_grid_view
            .replace_surface(TopLevelGridSurface::Folder);
        app.items = vec![GridItem::Folder(folder.join("old-book"))];
        app.visible_indices = vec![0];
        app.capture_main_folder_list_order(0);
        app.items = vec![
            GridItem::Folder(folder.join("folder-book")),
            GridItem::Image(folder.join("page.png")),
            GridItem::ZipFile(folder.join("zip-book.zip")),
            GridItem::ConvertibleArchive {
                path: folder.join("archive-book.7z"),
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            },
        ];
        app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
        app.image_metas = vec![None; app.items.len()];
        app.visible_indices = vec![3, 1, 0, 2];
        app
    }

    fn assert_list_order_gamepad_replaced_stale_snapshot(
        app: &crate::app::tests::phase_c_support::AppTestEnv,
        stale: &std::sync::Arc<crate::app::ListOrderSnapshot>,
    ) {
        let captured = app.list_order.as_ref().unwrap();
        assert!(
            !std::sync::Arc::ptr_eq(captured, stale),
            "gamepad activation must replace the old list before starting the open"
        );
        let folder = app.tmp.path().join("gamepad-list-order");
        assert_eq!(captured.owner, app.viewer_context_main());
        assert_eq!(
            captured
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            vec![
                folder.join("archive-book.7z"),
                folder.join("folder-book"),
                folder.join("zip-book.zip"),
            ]
        );
    }

    #[test]
    fn list_order_gamepad_folder_accept_replaces_stale_snapshot_before_navigation() {
        let mut app = list_order_gamepad_fixture();
        let stale = app.list_order.as_ref().unwrap().clone();
        let folder = app.tmp.path().join("gamepad-list-order");
        app.selected = Some(0);
        let nav = app.handle_gamepad_grid_accept(&egui::Context::default());
        assert!(matches!(
            nav,
            Some(crate::ui_main::AddressBarNav::GridFolder(intent))
                if intent.path == folder.join("folder-book")
        ));
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        assert_list_order_gamepad_replaced_stale_snapshot(&app, &stale);
    }

    #[test]
    fn list_order_gamepad_convertible_accept_replaces_stale_snapshot_before_loading() {
        let mut app = list_order_gamepad_fixture();
        let stale = app.list_order.as_ref().unwrap().clone();
        app.settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Convert);
        app.selected = Some(3);
        // The missing source keeps this handler test independent of an installed converter.
        assert!(
            app.handle_gamepad_grid_accept(&egui::Context::default())
                .is_none()
        );
        assert_list_order_gamepad_replaced_stale_snapshot(&app, &stale);
    }

    #[test]
    fn book_composition_gamepad_select_cycles_only_matching_spread_and_single() {
        use crate::book_composition::*;
        use crate::settings::{ReadingDirection as ViewDirection, SpreadMode};
        use std::path::{Path, PathBuf};
        for direction in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
            for cover in [false, true] {
                let path = Path::new("c:/pad-composed.pdf");
                let scope = crate::book_scope::BookScopeKey::document(path).unwrap();
                let mut book = fixtures::four_page_book(direction);
                book.cover_enabled = cover;
                let data = tempfile::tempdir().unwrap();
                let (service, owner) =
                    BookCompositionService::spawn_at(data.path().to_path_buf(), None).unwrap();
                service
                    .save(scope.clone(), PageDomain::Document, book.clone())
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .unwrap()
                    .status
                    .unwrap();
                let raw = (0..4)
                    .map(|page| CanonicalRawPage {
                        page: fixtures::document_page(page),
                        raw_index: page as usize,
                    })
                    .collect::<Vec<_>>();
                let projected = project_composition(
                    scope.clone(),
                    &PageDomain::Document,
                    service.snapshot().token_for(&scope),
                    Some(&book),
                    &raw,
                    &fixtures::document_manifest(4),
                    4,
                )
                .unwrap();
                let CompositionProjectionOutcome::Composed(layout) = projected.outcome else {
                    panic!("composed")
                };
                let mut app = crate::app::setup_app_for_test();
                app.current_folder = Some(PathBuf::from(path));
                app.projection_recipe = crate::app::book_materialization::ProjectionRecipe::Book(
                    crate::app::book_materialization::BookScope::Document(path.to_path_buf()),
                );
                app.items = (0..4)
                    .map(|page| crate::app::book_materialization::document_page_item(path, page))
                    .collect();
                app.items_generation = 42;
                app.visible_indices = (0..4).collect();
                app.details_order = app.visible_indices.clone();
                app.thumbnails = vec![crate::app::ThumbnailState::Pending; 4];
                app.image_metas = vec![None; 4];
                app.viewer_navigation_caches.invalidate();
                app.reading_direction = if direction == ReadingDirection::Ltr {
                    ViewDirection::Ltr
                } else {
                    ViewDirection::Rtl
                };
                app.fullscreen_idx = Some(0);
                app.spread_mode = SpreadMode::Single;
                app.install_book_composition_runtime(service);
                app.install_composition_for_test(layout);
                let token = app.composed_layout_token();
                let ctx = egui::Context::default();
                let expected = composition_spread_mode(direction, cover);
                for mode in [expected, SpreadMode::Single, expected] {
                    assert!(app.handle_gamepad_select(&ctx).is_none());
                    assert_eq!(app.spread_mode, mode, "{direction:?}/{cover}");
                    assert_eq!(app.composed_layout_token(), token);
                }
                owner.shutdown_and_join();
            }
        }
    }

    #[test]
    fn calculated_gamepad_list_picker_siblings_fit_and_selected_end_is_reachable() {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
        use std::sync::{Arc, Mutex};
        for kind in 0..4 {
            for len in [0_usize, 6, 20] {
                for ppp in [1.0, 2.0] {
                    for size in [egui::vec2(720.0, 900.0), egui::vec2(360.0, 240.0)] {
                        let captured = Arc::new(Mutex::new(None));
                        let captured_draw = Arc::clone(&captured);
                        let mut fonts_ready = false;
                        let mut harness = crate::test_ui::builder()
                            .with_size(size)
                            .with_pixels_per_point(ppp)
                            .build_ui(move |root_ui| {
                                let ctx = &root_ui.ctx().clone();

                                if !fonts_ready {
                                    crate::ui_fonts::configure_fonts(ctx);
                                    fonts_ready = true;
                                    ctx.request_repaint();
                                    return;
                                }
                                let (heading, footer, empty) = match kind {
                                    0 => (
                                        GamepadListPickerHeading::FavoriteTabs(
                                            GamepadFavoritePickerTab::Favorites,
                                        ),
                                        FAVORITE_PICKER_HELP,
                                        Some("登録されていません"),
                                    ),
                                    1 => (
                                        GamepadListPickerHeading::FavoriteTabs(
                                            GamepadFavoritePickerTab::SmartFolders,
                                        ),
                                        FAVORITE_PICKER_HELP,
                                        Some("登録されていません"),
                                    ),
                                    2 => (
                                        GamepadListPickerHeading::Title(
                                            "ブックマーク / チャプター",
                                        ),
                                        "上下:選択  A:移動  B/Select:閉じる",
                                        None,
                                    ),
                                    _ => (
                                        GamepadListPickerHeading::Title("場所"),
                                        "上下:選択  A:移動  B/Select:閉じる",
                                        None,
                                    ),
                                };
                                *captured_draw.lock().unwrap() =
                                    Some(draw_gamepad_list_picker_overlay_layout(
                                        ctx,
                                        egui::Rect::from_min_size(egui::Pos2::ZERO, size),
                                        egui::Id::unique("list_picker_geometry_fixture"),
                                        heading,
                                        footer,
                                        len,
                                        GamepadListCursor::new(len.saturating_sub(1)),
                                        empty,
                                        |idx| (format!("項目 {idx}"), "値".into()),
                                    ));
                            });
                        harness.run();
                        let layout = captured.lock().unwrap().unwrap();
                        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                        let inner = layout.panel.shrink(15.0);
                        ScrollLayout {
                            inner,
                            content: layout.content.size(),
                            offset: egui::Vec2::ZERO,
                        }
                        .assert_height(
                            HeightExpectation::Fits,
                            bounds,
                            ppp,
                        );
                        assert!(
                            inner.expand(1.0 / ppp).contains_rect(layout.content),
                            "kind {kind}: content escaped calculated panel"
                        );
                        assert!(
                            layout
                                .panel
                                .expand(1.0 / ppp)
                                .contains_rect(layout.actual_panel),
                            "kind {kind}: Area grew beyond calculated height"
                        );
                        if len == 0 {
                            assert!(layout.selected.is_none());
                            assert_eq!(layout.drawn_rows, 0);
                        } else {
                            let selected =
                                layout.selected.expect("selected final entry must be drawn");
                            // Area::fixed_pos snaps its origin to physical pixels.
                            // In particular 720 * .62 yields a 446.4pt panel,
                            // whose planned left edge is 136.8pt at 100%.
                            // Apply the same one-pixel budget as the content and
                            // Area checks; larger errors still indicate clipping.
                            if !inner.contains_rect(selected) {
                                eprintln!(
                                    "picker pixel rounding: kind={kind}, len={len}, size={size:?}, ppp={ppp}, inner={inner:?}, selected={selected:?}, planned={:?}, actual={:?}",
                                    layout.panel, layout.actual_panel
                                );
                            }
                            assert!(
                                inner.expand(1.0 / ppp).contains_rect(selected),
                                "final entry clipped: kind={kind}, len={len}, size={size:?}, ppp={ppp}, inner={inner:?}, selected={selected:?}, planned={:?}, actual={:?}",
                                layout.panel,
                                layout.actual_panel,
                            );
                            if size.y == 900.0 {
                                assert_eq!(
                                    layout.drawn_rows,
                                    len.min(GAMEPAD_LIST_VISIBLE_ROWS),
                                    "ample space must keep the existing row limit"
                                );
                            } else {
                                assert!(
                                    (1..len).contains(&layout.drawn_rows),
                                    "constrained picker must paginate"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn calculated_gamepad_ring_picker_height_fits_and_selected_end_is_reachable() {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
        use std::sync::{Arc, Mutex};
        for ppp in [1.0, 2.0] {
            for size in [egui::vec2(720.0, 900.0), egui::vec2(360.0, 240.0)] {
                for drill in [false, true] {
                    let captured = Arc::new(Mutex::new(None));
                    let captured_draw = Arc::clone(&captured);
                    let rows = (0..14)
                        .map(|idx| (format!("設定 {idx}"), "現在の値".into()))
                        .collect::<Vec<_>>();
                    let items = (0..14).map(|idx| format!("項目 {idx}")).collect::<Vec<_>>();
                    let mut fonts_ready = false;
                    let mut harness = crate::test_ui::builder()
                        .with_size(size)
                        .with_pixels_per_point(ppp)
                        .build_ui(move |root_ui| {
                            let ctx = &root_ui.ctx().clone();

                            if !fonts_ready {
                                crate::ui_fonts::configure_fonts(ctx);
                                fonts_ready = true;
                                ctx.request_repaint();
                                return;
                            }
                            let full_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                            *captured_draw.lock().unwrap() =
                                Some(draw_gamepad_ring_picker_overlay_layout(
                                    ctx,
                                    full_rect,
                                    "ピッカー / 静止画の表示と補正と画質設定を確認する見出し",
                                    &rows,
                                    13,
                                    drill.then_some((
                                        "項目一覧の表示と補正と画質設定を確認する長い見出し",
                                        items.as_slice(),
                                        13,
                                    )),
                                    None,
                                ));
                        });
                    harness.run();
                    let layout = captured.lock().unwrap().unwrap();
                    if size.y == 900.0 {
                        assert_eq!(layout.drawn_rows, 14, "ample space must show every row");
                    } else {
                        assert!(
                            (1..14).contains(&layout.drawn_rows),
                            "constrained picker must paginate"
                        );
                    }
                    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                    let inner = layout.panel.shrink(15.0);
                    ScrollLayout {
                        inner,
                        content: layout.content.size(),
                        offset: egui::Vec2::ZERO,
                    }
                    .assert_height(HeightExpectation::Fits, bounds, ppp);
                    assert!(
                        inner.expand(1.0 / ppp).contains_rect(layout.content),
                        "content escaped calculated panel"
                    );
                    assert!(
                        layout
                            .panel
                            .expand(1.0 / ppp)
                            .contains_rect(layout.actual_panel),
                        "Area grew beyond calculated height"
                    );
                    assert!(
                        inner.contains_rect(
                            layout.selected.expect("selected final item must be drawn")
                        ),
                        "final item clipped"
                    );
                }
            }
        }
    }

    #[test]
    fn rating_grid_undo_and_redo_manual_pad_choice_wins_before_replay_in_both_views() {
        use crate::app::rating_membership_tests::rating_grid_history_manual_input_case;
        use crate::settings::GridViewMode;
        for view in [GridViewMode::Thumbnail, GridViewMode::Details] {
            for redo in [false, true] {
                for dir in [PadDir::Left, PadDir::Right] {
                    rating_grid_history_manual_input_case(view, redo, |app| {
                        app.handle_gamepad_direction_for_grid(dir);
                    });
                }
            }
        }
    }

    #[test]
    fn rating_undo_grid_pad_moves_edges_and_empty_sets_cancel_held_restore() {
        use crate::app::rating_membership_tests::rating_undo_grid_input_case;
        use crate::settings::GridViewMode;
        for view in [GridViewMode::Thumbnail, GridViewMode::Details] {
            for (dir, start, target) in [
                (PadDir::Right, 0, 1),
                (PadDir::Right, 2, 2),
                (PadDir::Left, 1, 0),
                (PadDir::Left, 0, 0),
                (PadDir::Down, 0, 1),
                (PadDir::Down, 2, 2),
                (PadDir::Up, 1, 0),
                (PadDir::Up, 0, 0),
            ] {
                rating_undo_grid_input_case(view, Some(start), Some(target), true, |app| {
                    app.handle_gamepad_direction_for_grid(dir);
                });
            }
            for dir in [PadDir::Right, PadDir::Left, PadDir::Down, PadDir::Up] {
                rating_undo_grid_input_case(view, None, None, true, |app| {
                    app.handle_gamepad_direction_for_grid(dir);
                });
            }
        }
    }

    #[test]
    fn rating_undo_grid_ring_edge_moves_and_noops_cancel_held_restore() {
        use crate::app::rating_membership_tests::rating_undo_grid_input_case;
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        use crate::settings::GridViewMode;
        for view in [GridViewMode::Thumbnail, GridViewMode::Details] {
            for (action, start, target) in [
                (RingActionId::GridMoveFirst, Some(1), Some(0)),
                (RingActionId::GridMoveFirst, Some(0), Some(0)),
                (RingActionId::GridMoveLast, Some(1), Some(2)),
                (RingActionId::GridMoveLast, Some(2), Some(2)),
                (RingActionId::GridMoveFirst, None, None),
                (RingActionId::GridMoveLast, None, None),
            ] {
                rating_undo_grid_input_case(view, start, target, true, |app| {
                    let _ = app
                        .apply_ring_action(
                            &egui::Context::default(),
                            RingShortcutContext::Grid,
                            action,
                            "rating-undo-grid-edge-test",
                        )
                        .navigation;
                });
            }
        }
    }

    #[test]
    fn rating_undo_grid_blocked_pad_and_ring_moves_keep_held_restore() {
        use crate::app::rating_membership_tests::rating_undo_grid_input_case;
        use crate::filename_stack::StackView;
        use crate::filename_stack_ui::StackReturnState;
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        use crate::settings::GridViewMode;
        for ring in [false, true] {
            rating_undo_grid_input_case(GridViewMode::Thumbnail, Some(1), Some(1), false, |app| {
                let view = std::sync::Arc::new(StackView::build(
                    std::path::PathBuf::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    app.settings.stack_separator,
                    app.settings.sort_order,
                ));
                app.stack_view = Some(std::sync::Arc::clone(&view));
                app.stack_return_state = Some(StackReturnState::Refreshing { view });
                if ring {
                    let _ = app
                        .apply_ring_action(
                            &egui::Context::default(),
                            RingShortcutContext::Grid,
                            RingActionId::GridMoveFirst,
                            "rating-undo-blocked-grid-test",
                        )
                        .navigation;
                } else {
                    app.handle_gamepad_direction_for_grid(PadDir::Right);
                }
                app.stack_return_state = None;
                app.stack_view = None;
            });
        }
    }

    #[test]
    fn rating_grid_ring_origin_is_cancelled_by_home_before_picker_commit_in_both_views() {
        use super::*;
        let _input_guard = crate::key_input::lock_test_input();
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for view in [GridViewMode::Thumbnail, GridViewMode::Details] {
            let mut app = crate::app::setup_app_for_test();
            let paths = [app.tmp.path().join("a.png"), app.tmp.path().join("b.png")];
            for path in &paths {
                image::RgbaImage::from_pixel(4, 4, image::Rgba([90, 100, 110, 255]))
                    .save(path)
                    .unwrap();
            }
            app.items = paths.iter().cloned().map(GridItem::Image).collect();
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 2];
            app.visible_indices = vec![0, 1];
            app.details_order = vec![0, 1];
            app.settings.grid_view_mode = view;
            app.settings.details_sort_key = crate::settings::DetailsSortKey::Name;
            app.settings.rating_filter = [false, false, false, true, false, false];
            app.move_grid_cursor(Some(1), crate::app::GridCursorIntent::Automatic);
            for idx in 0..2 {
                let key = app.rating_path_key(idx).unwrap();
                app.rating_db.as_ref().unwrap().set(&key, 3).unwrap();
                app.rating_cache.insert(idx, 3);
            }
            let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
            picker.item_rating = 0;
            mark_picker_dirty(&mut picker, RingPickerRowId::ItemRating);
            app.ring_picker = Some(Box::new(picker.clone()));
            app.preview_picker_item_rating(&picker, 0);
            assert_eq!(app.selected, Some(1));
            assert_eq!(app.visible_indices, vec![0, 1]);
            super::super::rating_membership_tests::press_grid_key(
                &mut app,
                egui::Key::Home,
                egui::Modifiers::NONE,
            );
            assert_eq!(app.selected, Some(0));
            assert!(matches!(
                app.ring_picker
                    .as_ref()
                    .unwrap()
                    .rating_origin
                    .as_ref()
                    .unwrap()
                    .target,
                crate::rating_membership::RatingOriginTarget::ValueOnly
            ));
            app.commit_ring_picker(&egui::Context::default());
            assert_eq!(app.visible_indices, vec![0]);
            app.apply_meta_undo();
            assert_eq!(app.visible_indices, vec![0, 1]);
            assert_eq!(app.selected, Some(0));
            assert_eq!(app.grid_click_selection_anchor.unwrap().index, 0);
            app.apply_meta_redo();
            assert_eq!(app.selected, Some(0));
            assert_eq!(app.grid_click_selection_anchor.unwrap().index, 0);
        }
    }

    #[test]
    fn rating_membership_ring_success_receipt_precedes_publication_and_final_noop() {
        use super::*;
        use crate::grid_item::ThumbnailState;
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let paths = [app.tmp.path().join("a.jpg"), app.tmp.path().join("b.jpg")];
        for path in &paths {
            std::fs::write(path, b"image").unwrap();
        }
        app.items = paths.iter().cloned().map(GridItem::Image).collect();
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.visible_indices = vec![0, 1];
        app.selected = Some(0);
        app.settings.rating_filter = [false, false, false, true, false, false];
        for idx in 0..2 {
            let key = app.rating_path_key(idx).unwrap();
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&key, 3, app.rating_meta_for_idx(idx).as_ref())
                .unwrap();
            app.rating_cache.insert(idx, 3);
        }
        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        picker.item_rating = 0;
        mark_picker_dirty(&mut picker, RingPickerRowId::ItemRating);
        app.ring_picker = Some(Box::new(picker.clone()));
        app.preview_picker_item_rating(&picker, 0);
        assert_eq!(
            app.visible_indices,
            vec![0, 1],
            "own receipt is installed before exclusion publication"
        );
        assert_eq!(app.rating_cache[&0], 0);
        let generation = app.rating_session_write_generation;
        let receipt = &app.ring_picker.as_ref().unwrap().preview_recipe.entries[0];
        assert_eq!(
            (receipt.before, receipt.after, receipt.write_generation),
            (3, 0, generation)
        );
        app.commit_ring_picker(&egui::Context::default());
        assert_eq!(
            app.rating_session_write_generation, generation,
            "confirm does not resave unchanged preview"
        );
        assert!(app.ring_picker.is_none());
        assert_eq!(app.visible_indices, vec![1]);
        assert_eq!(app.meta_undo.undo_len(), 1);
    }

    #[test]
    fn rating_membership_forced_ring_end_records_only_own_success_after_external_write() {
        use super::*;
        use crate::grid_item::ThumbnailState;
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("a.jpg");
        app.items = vec![GridItem::Image(path.clone())];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        let key = crate::adjustment_db::normalize_path(&path);
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&key, 3, None)
            .unwrap();
        app.rating_cache.insert(0, 3);
        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        picker.item_rating = 0;
        mark_picker_dirty(&mut picker, RingPickerRowId::ItemRating);
        app.ring_picker = Some(Box::new(picker.clone()));
        app.preview_picker_item_rating(&picker, 0);
        app.write_user_rating_shared(&key, 2, None).unwrap();
        let generation = app.rating_session_write_generation;
        app.finish_rating_picker_for_manual_navigation();
        assert_eq!(app.rating_session_write_generation, generation);
        assert_eq!(app.rating_db.as_ref().unwrap().get(&key), 2);
        let Some(crate::undo_stack::UndoEntry::Rating { changes, .. }) = app.meta_undo.peek_undo()
        else {
            panic!("own success needs Undo");
        };
        assert_eq!((changes[0].before, changes[0].after), (3, 0));
        assert!(app.ring_picker.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn mixed_path_favorite_picker_direct_navigation_preserves_saved_record() {
        for folder_name in [
            "mixed-input",
            "mixed-input.zip",
            "mixed-input.pdf",
            "mixed-input.epub",
            "mixed-input.7z",
        ] {
            crate::app::tests::assert_mixed_path_favorite_direct_navigation(
                folder_name,
                "gamepad-picker",
                |app, ctx| {
                    use super::{PadAction, PadActionKind};
                    use crate::ring_shortcut::{
                        GamepadFavoritePickerState, GamepadFavoritePickerTab, GamepadListCursor,
                    };
                    app.gamepad_favorite_picker = Some(GamepadFavoritePickerState {
                        owner: app.favorite_picker_owner_for_surface(
                            if app.fullscreen_idx.is_some() {
                                crate::app::ActionSurface::Viewer
                            } else {
                                crate::app::ActionSurface::MainWindow
                            },
                        ),
                        tab: GamepadFavoritePickerTab::Favorites,
                        favorites: GamepadListCursor::new(0),
                        smart_folders: GamepadListCursor::new(0),
                    });
                    // The real South-press handler, without the native foreground-window
                    // gate in dispatch_gamepad_batch (this is a headless regression).
                    let nav = app
                        .dispatch_gamepad_favorite_picker_button(
                            ctx,
                            PadAction {
                                operation_id: super::PadOperationId::unassigned(),
                                button: crate::gamepad::PadButton::South,
                                kind: PadActionKind::Press,
                            },
                        )
                        .unwrap();
                    let crate::ui_main::AddressBarNav::WorkerFavorite(path) = nav else {
                        panic!("favorite confirmation must produce a favorite navigation");
                    };
                    assert!(app.gamepad_favorite_picker.is_none());
                    (path, crate::app::StartupListIntent::ExplicitList)
                },
            );
        }
    }

    #[test]
    fn shuffle_picker_only_reseeds_when_a_changed_choice_is_applied() {
        use crate::settings::SortOrder;
        let mut app = crate::app::setup_app_for_test();
        app.settings.choose_sort_order(SortOrder::Shuffle);
        let seed = app.settings.listing_shuffle_seed;
        app.apply_grid_picker_sort_choice(FolderSortChoice::Standard(SortOrder::Shuffle));
        assert_eq!(app.settings.listing_shuffle_seed, seed);
        app.settings.sort_order = SortOrder::FileName;
        app.apply_grid_picker_sort_choice(FolderSortChoice::Standard(SortOrder::Shuffle));
        assert_ne!(app.settings.listing_shuffle_seed, seed);
    }

    #[test]
    fn opening_rating_ring_uses_the_view_sort_instead_of_global_settings() {
        use crate::rating_view::RatingViewSort;
        use crate::ring_shortcut::RingShortcutContext;
        use crate::settings::SortOrder;
        for view_sort in [
            RatingViewSort::Normal(SortOrder::Shuffle),
            RatingViewSort::Normal(SortOrder::FileNameDesc),
            RatingViewSort::RatedAtDesc,
            RatingViewSort::RatedAtAsc,
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.items_are_rating_view = true;
            app.settings.sort_order = SortOrder::FileName;
            app.rating_view_sort = view_sort;
            let ctx = egui::Context::default();
            app.open_gamepad_ring_picker(&ctx);
            let picker = app
                .ring_picker
                .as_ref()
                .expect("actual ring open must create the picker");
            assert_eq!(picker.context, RingShortcutContext::Grid);
            let expected = match view_sort {
                RatingViewSort::Normal(order) => order,
                _ => SortOrder::FileName,
            };
            assert_eq!(
                picker.grid_sort_choice,
                FolderSortChoice::Standard(expected)
            );
            assert_eq!(
                app.grid_picker_sort_choice_changed(picker.grid_sort_choice),
                !matches!(view_sort, RatingViewSort::Normal(order) if order == expected)
            );
            assert_eq!(app.settings.sort_order, SortOrder::FileName);
            assert_eq!(app.rating_view_sort, view_sort);
        }
    }

    #[test]
    fn bookmark_picker_opens_on_its_supported_active_sort() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.sort_order = crate::settings::SortOrder::RatingDesc;
        app.items_are_bookmark_view = true;
        app.bookmark_view_sort =
            crate::bookmark_browser::BookmarkViewSort::Normal(crate::settings::SortOrder::DateDesc);
        let picker = app.build_ring_picker_state(crate::ring_shortcut::RingShortcutContext::Grid);
        assert_eq!(
            picker.grid_sort_choice,
            FolderSortChoice::Standard(crate::settings::SortOrder::DateDesc)
        );
        app.bookmark_view_sort = crate::bookmark_browser::BookmarkViewSort::CreatedAtDesc;
        let picker = app.build_ring_picker_state(crate::ring_shortcut::RingShortcutContext::Grid);
        assert_eq!(
            picker.grid_sort_choice,
            FolderSortChoice::Standard(crate::settings::SortOrder::FileName)
        );
    }

    #[test]
    fn collection_picker_cycle_never_enters_rating_order() {
        use crate::settings::SortOrder;
        assert_eq!(
            super::cycle_value(SortOrder::collection_options(), SortOrder::SizeDesc, 1),
            SortOrder::FileName
        );
        assert_eq!(
            super::cycle_value(SortOrder::all(), SortOrder::SizeDesc, 1),
            SortOrder::DurationAsc
        );
    }

    #[test]
    fn duration_762_picker_selected_duration_uses_worker_reload() {
        use crate::settings::SortOrder;
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let folder = app.tmp.path().join("picker-duration");
        std::fs::create_dir(&folder).unwrap();
        app.current_folder = Some(folder);
        app.settings.sort_order = SortOrder::DurationAsc;
        app.apply_grid_picker_sort_choice(FolderSortChoice::Standard(SortOrder::DurationAsc));
        let pending = app
            .folder_pane_open_pending
            .as_ref()
            .expect("duration worker reload");
        pending
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn page_count_picker_selected_page_count_uses_worker_reload() {
        use crate::settings::SortOrder;
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let folder = app.tmp.path().join("picker-page-count");
        std::fs::create_dir(&folder).unwrap();
        app.current_folder = Some(folder);
        app.settings.sort_order = SortOrder::PageCountAsc;
        app.apply_grid_picker_sort_choice(FolderSortChoice::Standard(SortOrder::PageCountAsc));
        let pending = app
            .folder_pane_open_pending
            .as_ref()
            .expect("page count worker reload");
        pending
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn aggregate_picker_cycle_skips_duration_in_both_directions() {
        use crate::settings::SortOrder;
        let mut app = crate::app::setup_app_for_test();
        app.top_level_grid_view.replace_surface(
            super::super::top_level_grid_view::TopLevelGridSurface::SubfolderExpansion,
        );
        app.items_are_subfolder_expansion_view = true;
        app.settings.sort_order = SortOrder::SizeDesc;
        app.ring_picker = Some(Box::new(
            app.build_ring_picker_state(crate::ring_shortcut::RingShortcutContext::Grid),
        ));
        let ctx = egui::Context::default();
        app.change_ring_picker_value(&ctx, RingPickerRowId::GridSortOrder, 1);
        assert_eq!(
            app.ring_picker.as_ref().unwrap().grid_sort_choice,
            FolderSortChoice::Standard(SortOrder::RatingAsc)
        );
        app.change_ring_picker_value(&ctx, RingPickerRowId::GridSortOrder, -1);
        assert_eq!(
            app.ring_picker.as_ref().unwrap().grid_sort_choice,
            FolderSortChoice::Standard(SortOrder::SizeDesc)
        );
    }
    use super::{
        GamepadFrameBatch, Instant, MouseMiddleInputSample, POST_FILTER_GROUPS, PadDir,
        RingPickerRowId, continuous_reading_stick_axis, cycle_rating, cycle_video_playback_speed,
        gamepad_grid_nav_target_pos, gamepad_text_input_active,
        initial_gamepad_favorite_picker_tab, mark_picker_dirty,
        mouse_button_action_blocked_by_edit_mode, mouse_flick_direction, picker_rows_for_context,
        post_filter_group_index, post_filter_item_index_in_group, rating_label,
        right_drag_press_suppresses_context_menu, ring_direction_from_dpad_buttons,
        ring_direction_from_stick, ring_direction_from_stick_with_hysteresis,
        ring_shortcut_context_for_surface_state, set_gamepad_favorite_picker_tab,
        update_mouse_middle_click_state, video_seek_ring_action,
    };
    use crate::adjustment::PostFilter;
    use crate::app::FolderSortChoice;

    #[test]
    fn multi_item_ring_rating_publishes_once() {
        use crate::grid_item::GridItem;
        use crate::ring_shortcut::RingShortcutContext;

        let mut app = crate::app::setup_app_for_test();
        let paths = [
            app.tmp.path().join("ring-a.jpg"),
            app.tmp.path().join("ring-b.jpg"),
        ];
        app.items = paths.iter().cloned().map(GridItem::Image).collect();
        app.thumbnails = vec![
            crate::app::ThumbnailState::Pending,
            crate::app::ThumbnailState::Pending,
        ];
        app.image_metas = vec![None, None];
        app.visible_indices = vec![0, 1];
        app.selected = Some(0);
        app.checked.extend([0, 1]);
        let picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        assert_eq!(picker.original.item_rating_records.len(), 2);
        let (touched, error) = app.apply_picker_item_rating_targets(&picker, 4);
        assert_eq!(touched.len(), 2);
        assert!(error.is_none());
        assert_eq!(app.rating_publication_count, 1);
    }

    #[test]
    fn stale_aggregate_gamepad_item_actions_wait_for_acceptance() {
        use crate::filename_stack::StackView;
        use crate::filename_stack_ui::StackReturnState;
        use crate::grid_item::GridItem;
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        use std::path::PathBuf;
        use std::sync::Arc;

        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![
            GridItem::Image(PathBuf::from("a.png")),
            GridItem::Image(PathBuf::from("b.png")),
        ];
        app.visible_indices = vec![0, 1];
        app.selected = Some(0);
        app.settings.grid_cols = 2;
        let view = Arc::new(StackView::build(
            PathBuf::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            app.settings.stack_separator,
            app.settings.sort_order,
        ));
        app.stack_view = Some(Arc::clone(&view));
        app.stack_return_state = Some(StackReturnState::Refreshing { view });
        app.handle_gamepad_direction_for_grid(PadDir::Right);
        let _ = app
            .apply_ring_action(
                &ctx,
                RingShortcutContext::Grid,
                RingActionId::GridToggleCheck,
                "stale-grid-test",
            )
            .navigation;
        assert_eq!(app.selected, Some(0));
        assert!(app.checked.is_empty());

        app.stack_return_state = None;
        app.handle_gamepad_direction_for_grid(PadDir::Right);
        let _ = app
            .apply_ring_action(
                &ctx,
                RingShortcutContext::Grid,
                RingActionId::GridToggleCheck,
                "accepted-grid-test",
            )
            .navigation;
        assert_eq!(app.selected, Some(1));
        assert!(app.checked.contains(&1));
    }

    #[test]
    fn stale_aggregate_ring_actions_distinguish_navigation_from_items() {
        use crate::ring_shortcut::RingActionId;
        assert!(super::grid_ring_action_allowed_during_refresh(
            &RingActionId::GridHistoryBack
        ));
        assert!(super::grid_ring_action_allowed_during_refresh(
            &RingActionId::CloseMainWindow
        ));
        for item_action in [
            RingActionId::GridToggleCheck,
            RingActionId::GridOpenSelectedAsPage,
            RingActionId::GridMoveFirst,
            RingActionId::AddToCollection,
        ] {
            assert!(!super::grid_ring_action_allowed_during_refresh(
                &item_action
            ));
        }
    }

    #[test]
    fn epub_modal_blocks_ring_and_keyboard_history_dispatch() {
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("ring-modal-source");
        std::fs::create_dir(&folder).unwrap();
        app.load_folder_and_finish_for_test(folder.clone());
        app.active_quick_folder_slot = None;
        let back = app.tmp.path().join("ring-modal-back");
        std::fs::create_dir(&back).unwrap();
        app.folder_nav_back_stack
            .push(super::super::FolderNavHistoryTarget::Path(back).into());
        let before = app.folder_nav_back_stack.clone();
        let epub = app.tmp.path().join("ring-modal.epub");
        assert_eq!(
            app.route_pdf_open_failure(
                super::super::OpenRequestOwner::Navigation,
                &epub,
                super::super::PdfOpenFailure::NotConverted,
                crate::app::StartupListIntent::ExplicitList,
            ),
            super::super::PdfOpenFailureRoute::ConversionDialogOpened
        );
        let ctx = egui::Context::default();
        let ring = app
            .apply_ring_action(
                &ctx,
                RingShortcutContext::Grid,
                RingActionId::GridHistoryBack,
                "modal-ring-test",
            )
            .navigation;
        if matches!(ring, Some(crate::ui_main::AddressBarNav::HistoryBack)) {
            assert!(
                app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Back,)
                    .is_none()
            );
        }
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowLeft,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::ALT,
            }],
            ..Default::default()
        });
        let keyboard = app.handle_keyboard(&ctx);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(keyboard.is_none());
        assert_eq!(app.folder_nav_back_stack, before);
        assert_eq!(app.current_folder.as_deref(), Some(folder.as_path()));
        assert!(app.epub_convert.is_some());
    }

    /// 「ゲームパッドの操作を受け付ける」を切ったら、本当に届かない。
    ///
    /// `GamepadRuntime` 側の停止契約とは別に、**App がその設定を渡しているか**を見る。
    /// 設定を無視して常に読む形へ戻すと落ちる。
    #[test]
    fn turning_the_pad_off_keeps_its_input_out_of_the_frame() {
        use crate::gamepad::PadEvent;

        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();

        app.settings.gamepad_enabled = false;
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::South));
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(
            batch.actions_for_test().is_empty(),
            "無効のあいだはボタンを押しても操作にならない"
        );

        app.settings.gamepad_enabled = true;
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::South));
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(!batch.actions_for_test().is_empty(), "有効に戻したら届く");
    }

    #[test]
    fn pad_operation_batch_preserves_multiple_press_release_edges_and_phase() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.settings.page_turn_animation_enabled = true;
        for event in [
            PadEvent::ButtonPressed(PadButton::DPadRight),
            PadEvent::ButtonReleased(PadButton::DPadRight),
            PadEvent::ButtonPressed(PadButton::DPadRight),
            PadEvent::ButtonReleased(PadButton::DPadRight),
        ] {
            app.gamepad.push_for_test(event);
        }
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert_eq!(batch.actions_for_test().len(), 4);
        for (ordinal, action) in batch.actions_for_test().iter().enumerate() {
            assert_eq!(action.operation_id.batch, batch.operation_batch);
            assert_eq!(action.operation_id.ordinal, ordinal as u32);
        }
        assert_eq!(
            batch.actions_for_test()[0].kind,
            super::PadActionKind::Press
        );
        assert_eq!(
            batch.actions_for_test()[1].kind,
            super::PadActionKind::Release
        );
        let facts = batch.presentation_operations();
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].1, super::OperationPhase::Press);
        assert_eq!(facts[1].1, super::OperationPhase::Press);
        assert_ne!(facts[0].0, facts[1].0);
        assert!(!app.gamepad.state.button_down(PadButton::DPadRight));
        let next = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(next.presentation_operations().is_empty());
        assert_ne!(next.operation_batch, batch.operation_batch);
    }

    #[test]
    fn pad_operation_initial_press_is_not_reclassified_from_held_level() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.settings.page_turn_animation_enabled = true;
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
        let initial = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(app.gamepad.state.button_down(PadButton::DPadRight));
        assert_eq!(
            initial.presentation_operations()[0].1,
            super::OperationPhase::Press
        );
        app.gamepad.state.clear();
        app.gamepad.state.set_button_down(
            PadButton::DPadRight,
            true,
            Instant::now() - std::time::Duration::from_secs(1),
        );
        let repeat = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert_eq!(repeat.actions_for_test().len(), 1);
        assert_eq!(
            repeat.actions_for_test()[0].kind,
            super::PadActionKind::Repeat
        );
        assert_eq!(
            repeat.presentation_operations()[0].1,
            super::OperationPhase::Repeat
        );
        assert_ne!(
            initial.presentation_operations()[0].0,
            repeat.presentation_operations()[0].0
        );
    }

    #[test]
    fn pad_operation_replay_preserves_ids_and_continuous_fact_after_neutral() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.settings.page_turn_animation_enabled = true;
        for event in [
            PadEvent::ButtonPressed(PadButton::DPadRight),
            PadEvent::ButtonReleased(PadButton::DPadRight),
            PadEvent::AxisChanged(crate::gamepad::PadAxis::LeftX, 0.9),
            PadEvent::AxisChanged(crate::gamepad::PadAxis::LeftX, 0.0),
        ] {
            app.gamepad.push_for_test(event);
        }
        let mut observed = Vec::new();
        ctx.run_pass(Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            assert_eq!(
                batch.delivery,
                if ctx.current_pass_index() == 0 {
                    super::PadBatchDelivery::Fresh
                } else {
                    super::PadBatchDelivery::Replay
                }
            );
            assert!(!app.gamepad.state.button_down(PadButton::DPadRight));
            assert!(!app.gamepad_analog_active());
            let facts = batch.presentation_operations();
            assert_eq!(facts.len(), 2);
            assert_eq!(facts[0].1, super::OperationPhase::Press);
            assert_eq!(facts[1].1, super::OperationPhase::Continuous);
            assert_ne!(facts[0].0, facts[1].0);
            observed.push(facts);
            if ctx.current_pass_index() == 0 {
                ctx.request_discard("pad operation replay");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(observed.len(), 2);
        assert_eq!(observed[0], observed[1]);
        ctx.run_pass(Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            assert_eq!(batch.delivery, super::PadBatchDelivery::Fresh);
            assert!(batch.presentation_operations().is_empty());
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn pad_operation_off_keeps_existing_polling_on_discarded_passes() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.settings.page_turn_animation_enabled = false;
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
        let mut kinds = Vec::new();
        ctx.run_pass(Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            assert_eq!(batch.delivery, super::PadBatchDelivery::Fresh);
            assert_eq!(batch.operation_batch, 0);
            assert!(!batch.analog_operation);
            assert_eq!(batch.actions_for_test().len(), 1);
            kinds.push(batch.actions_for_test()[0].kind);
            assert!(
                ctx.data(
                    |data| data.get_temp::<super::SampledPadTransaction>(egui::Id::unique(
                        "gamepad_operation_ingress"
                    ))
                )
                .is_none()
            );
            if ctx.current_pass_index() == 0 {
                app.gamepad
                    .push_for_test(PadEvent::ButtonReleased(PadButton::DPadRight));
                ctx.request_discard("pad off retains live polling");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(
            kinds,
            vec![super::PadActionKind::Press, super::PadActionKind::Release]
        );
        assert!(!app.gamepad.state.button_down(PadButton::DPadRight));
    }

    #[test]
    fn grid_collection_ring_action_rejects_a_fullscreen_route_with_a_reason() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.fullscreen_idx = Some(0);

        let navigation = app
            .apply_ring_action(
                &ctx,
                RingShortcutContext::Grid,
                RingActionId::AddToCollection,
                "test-grid-ring",
            )
            .navigation;

        assert!(navigation.is_none());
        assert!(app.fs_feedback_toast.as_ref().is_some_and(|(text, _, _)| {
            text == "フルスクリーン表示中はグリッドの項目をコレクションに追加できません"
        }));
        assert_eq!(app.fullscreen_idx, Some(0));
    }

    /// 保持したまま OFF にしたら、**保持もそこで終わる**。
    ///
    /// 無効化は物理切断と同じ終端。読み捨てるだけだと、握ったボタンと倒した軸が
    /// consumer 側に残り、停止したスレッドから中立イベントが届かないので、リピートと
    /// アナログ操作 (と再描画) が止まらない (v3.5.0 レビュー F06)。
    #[test]
    fn turning_the_pad_off_ends_the_input_it_was_holding() {
        use crate::gamepad::{PadAxis, PadEvent};

        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;

        // 十字を握り、スティックを倒したままにする。
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
        app.gamepad
            .push_for_test(PadEvent::AxisChanged(PadAxis::LeftX, 0.9));
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(!batch.actions_for_test().is_empty(), "押した frame は届く");
        assert!(
            !app.gamepad.state.is_idle(),
            "押しっぱなし / 倒しっぱなしが残っている"
        );

        app.settings.gamepad_enabled = false;
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);

        assert!(
            batch.actions_for_test().is_empty(),
            "OFF の frame は操作を作らない"
        );
        assert!(
            !batch.saw_input_event,
            "OFF の frame は入力があったことにしない (再描画を続けない)"
        );
        assert!(
            app.gamepad.state.is_idle(),
            "OFF は保持中のボタン / 軸 / リピート予約をすべて終わらせる"
        );

        // リピート間隔を跨いでも、OFF のあいだは何も生えない。
        std::thread::sleep(std::time::Duration::from_millis(320));
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(
            batch.actions_for_test().is_empty(),
            "OFF 中にリピートが湧かない"
        );
        assert!(!batch.saw_input_event);
    }

    /// OFF ではキーでも閉じられるお気に入りを保持し、パッド専用の場所・マーカーを閉じる。
    #[test]
    fn turning_the_pad_off_keeps_favorite_and_closes_pad_only_pickers() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.gamepad_favorite_picker = Some(GamepadFavoritePickerState {
            owner: app.favorite_picker_owner_for_surface(if app.fullscreen_idx.is_some() {
                crate::app::ActionSurface::Viewer
            } else {
                crate::app::ActionSurface::MainWindow
            }),
            tab: GamepadFavoritePickerTab::Favorites,
            favorites: GamepadListCursor::new(0),
            smart_folders: GamepadListCursor::new(0),
        });

        app.gamepad_location_picker = Some(crate::ring_shortcut::GamepadLocationPickerState {
            selected: 0,
            scroll_top: 0,
            entries: vec![],
        });
        app.gamepad_video_marker_picker =
            Some(crate::ring_shortcut::GamepadVideoMarkerPickerState {
                selected: 0,
                scroll_top: 0,
            });
        app.settings.gamepad_enabled = false;
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(
            app.gamepad_favorite_picker.is_some(),
            "sampling cannot end a mounted-context overlay"
        );
        app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| false);

        assert!(
            app.gamepad_favorite_picker.is_some(),
            "favorite remains keyboard-dismissible"
        );
        assert!(app.gamepad_location_picker.is_none());
        assert!(app.gamepad_video_marker_picker.is_none());
    }

    #[test]
    fn sidecar_restore_ends_gamepad_picker_without_replaying_its_live_write() {
        use crate::gamepad::{PadAxis, PadEvent};

        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("page.jpg");
        std::fs::write(&path, b"image").unwrap();
        app.items = vec![crate::grid_item::GridItem::Image(path)];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        let key = app.rating_path_key(0).unwrap();
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&key, 1, app.rating_meta_for_idx(0).as_ref())
            .unwrap();
        app.rating_cache.insert(0, 1);
        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        picker.dirty_rows.push(RingPickerRowId::ItemRating);
        picker.item_rating = 4;
        app.ring_picker = Some(Box::new(picker.clone()));
        app.preview_picker_item_rating(&picker, 4);
        let published_generation = app.rating_session_write_generation;
        assert_eq!(app.get_rating(0), 4);
        assert_eq!(
            app.ring_picker
                .as_ref()
                .unwrap()
                .preview_recipe
                .entries
                .len(),
            1,
            "the real successful preview belongs to this picker"
        );
        app.settings.gamepad_enabled = true;
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
        app.gamepad
            .push_for_test(PadEvent::AxisChanged(PadAxis::LeftX, 0.9));
        let _ = app.sample_gamepad_input_with_logic_for_test(&ctx);
        app.activate_sidecar_restore_modal_for_test(std::path::PathBuf::from("sidecar-fixture"));

        let outcome = app.dispatch_gamepad_batch(
            &ctx,
            GamepadFrameBatch {
                operation_batch: super::next_pad_operation_batch(),
                delivery: super::PadBatchDelivery::Fresh,
                analog_operation: false,
                now: Instant::now(),
                events: vec![super::PadBatchEvent::SessionEnded],
                saw_input_event: true,
            },
        );

        assert!(!outcome.dispatch_allowed);
        assert!(!outcome.dispatched);
        assert!(app.ring_picker.is_none(), "picker ownership must terminate");
        assert!(!app.gamepad.state.button_down(PadButton::DPadRight));
        assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.0);
        assert!(!app.gamepad.state.repeat_active());
        assert!(
            app.gamepad.state.directional_neutral_required(),
            "resume must start behind a fresh-neutral re-arm gate"
        );
        assert_eq!(
            app.rating_session_write_generation, published_generation,
            "modal termination must not submit the final rating again"
        );
        assert!(
            app.meta_undo.can_undo(),
            "the already-published live preview remains undoable"
        );
        assert_eq!(app.meta_undo.undo_len(), 1);

        app.sidecar_restore = None;
        let resumed = app.dispatch_gamepad_batch(&ctx, GamepadFrameBatch::empty_for_test());
        assert!(resumed.nav.is_none());
        assert!(!resumed.dispatched, "no pre-modal action may replay");
    }

    #[test]
    fn collection_ring_sort_is_local_until_commit_and_discards_its_captured_target() {
        use crate::collection_store::{
            CollectionOrderMode, CollectionRegistration, CollectionResolvedKind,
            CollectionStoreRuntime,
        };
        use crate::ring_shortcut::RingPickerGridSortTarget;
        use crate::settings::{DetailsSortKey, GridViewMode, SortOrder};

        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("page.png");
        std::fs::write(&source, b"page").unwrap();
        let runtime = CollectionStoreRuntime::start_at(temp.path().join("collection.db")).unwrap();
        let client = runtime.client();
        let mut app = crate::app::setup_app_for_test();
        app.install_collection_runtime(runtime);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !matches!(app.collection_store_client_for_read(), Ok(Some(_))) {
            assert!(
                Instant::now() < deadline,
                "collection runtime did not start"
            );
            app.poll_collection_ui(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let created = client
            .create_collection("Ring target".into())
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        let added = client
            .add_batch(
                created.collection_id(),
                created.revision(),
                vec![
                    CollectionRegistration::from_trusted_path(
                        &source,
                        CollectionResolvedKind::Image,
                    )
                    .unwrap(),
                ],
            )
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap()
            .snapshot;
        app.settings.sort_order = SortOrder::DateDesc;
        app.open_collection_grid(added.collection_id(), None);
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while app
            .collection_grid_root_order()
            .is_none_or(|order| order.is_err())
        {
            assert!(Instant::now() < deadline, "collection grid did not settle");
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        let captured = match picker.grid_sort_target {
            RingPickerGridSortTarget::Collection(target) => target,
            target => panic!("collection target was not captured: {target:?}"),
        };
        assert_eq!(
            picker.grid_sort_choice,
            FolderSortChoice::Standard(captured.standard_sort)
        );
        picker.grid_sort_choice = FolderSortChoice::Standard(SortOrder::SizeDesc);
        mark_picker_dirty(&mut picker, RingPickerRowId::GridSortOrder);
        app.preview_grid_picker_row(&picker, RingPickerRowId::GridSortOrder);
        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);
        let preview_snapshot = client
            .load_collection(added.collection_id())
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(
            preview_snapshot.revision(),
            captured.content.expected_revision
        );

        app.ring_picker = Some(Box::new(picker));
        app.commit_ring_picker(&ctx);
        assert!(app.ring_picker.is_none());
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !matches!(app.collection_grid_root_order(), Some(Ok(order))
            if order.mode == CollectionOrderMode::Standard
                && order.standard_sort == SortOrder::SizeDesc
                && order.content.expected_revision == captured.content.expected_revision + 1)
        {
            assert!(Instant::now() < deadline, "ring sort did not install");
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);

        app.settings.grid_view_mode = GridViewMode::Details;
        app.settings.details_sort_key = DetailsSortKey::Name;
        app.rebuild_details_order();
        let locked = app.build_ring_picker_state(RingShortcutContext::Grid);
        assert_eq!(
            locked.grid_sort_target,
            RingPickerGridSortTarget::Locked(crate::app::GridSortLockReason::DetailsHeaderSort)
        );
        let locked_sort = locked.grid_sort_choice;
        app.ring_picker = Some(Box::new(locked));
        app.change_ring_picker_value(&ctx, RingPickerRowId::GridSortOrder, 1);
        let locked = app.ring_picker.as_ref().unwrap();
        assert_eq!(locked.grid_sort_choice, locked_sort);
        assert!(!locked.dirty_rows.contains(&RingPickerRowId::GridSortOrder));
        app.finish_gamepad_input_for_sidecar_restore(&ctx);
        assert!(app.ring_picker.is_none());

        app.settings.details_sort_key = DetailsSortKey::Toolbar;
        let mut stale = app.build_ring_picker_state(RingShortcutContext::Grid);
        stale.grid_sort_choice = FolderSortChoice::Standard(SortOrder::FileName);
        mark_picker_dirty(&mut stale, RingPickerRowId::GridSortOrder);
        let external = client
            .set_order(
                added.collection_id(),
                captured.content.expected_revision + 1,
                CollectionOrderMode::Standard,
                SortOrder::DateAsc,
            )
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        app.ring_picker = Some(Box::new(stale));
        app.commit_ring_picker(&ctx);
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !app.collection_export_all_available() {
            assert!(
                Instant::now() < deadline,
                "stale ring request did not settle"
            );
            app.poll_collection_ui(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let latest = client
            .load_collection(added.collection_id())
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(latest, external);
        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);

        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !matches!(app.collection_grid_root_order(), Some(Ok(order))
            if order.content.expected_revision == external.revision())
        {
            assert!(Instant::now() < deadline, "external order did not install");
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let mut stale = app.build_ring_picker_state(RingShortcutContext::Grid);
        stale.grid_sort_choice = FolderSortChoice::Standard(SortOrder::FileName);
        mark_picker_dirty(&mut stale, RingPickerRowId::GridSortOrder);
        app.ring_picker = Some(Box::new(stale));
        let session = app.top_level_grid_view.collection_session_mut().unwrap();
        let prepared = session.prepared().unwrap();
        let first = prepared.entries[0].clone();
        session.position =
            crate::app::top_level_grid_view::CollectionGridPosition::PhysicalSource {
                entry_id: first.entry_id,
                source_key: first.source_key,
                path: temp.path().join("physical-child"),
            };
        app.current_folder = Some(temp.path().join("physical-child"));
        app.commit_ring_picker(&ctx);
        assert!(app.ring_picker.is_none());
        assert!(app.collection_export_all_available());
        let unchanged = client
            .load_collection(added.collection_id())
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.revision(), external.revision());
        assert_eq!(unchanged.definition.standard_sort, SortOrder::DateAsc);
        app.shutdown_collection_runtime_for_exit();
    }

    fn folder_manual_picker_fixture() -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.sort_order = crate::settings::SortOrder::FileName;
        app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
        app.active_quick_folder_slot = None;
        let folder = app.tmp.path().join("manual-picker");
        std::fs::create_dir(&folder).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            std::fs::write(folder.join(name), b"fixture").unwrap();
        }
        app.load_folder(folder);
        app.finish_page_identity_preparation_for_test();
        assert!(app.folder_manual_order_eligible());
        app
    }

    #[test]
    fn manual_to_same_shuffle_ring_persists_new_seed_once() {
        use crate::settings::SortOrder;
        let mut app = folder_manual_picker_fixture();
        app.settings.choose_sort_order(SortOrder::Shuffle);
        app.settings.save();
        let original_seed = app.settings.listing_shuffle_seed;
        app.folder_order.enter_manual();
        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        picker.grid_sort_choice = FolderSortChoice::Standard(SortOrder::Shuffle);
        mark_picker_dirty(&mut picker, RingPickerRowId::GridSortOrder);
        let before = crate::settings::save_generation();
        app.preview_grid_picker_row(&picker, RingPickerRowId::GridSortOrder);
        assert!(!app.folder_order.manual_active());
        let seed = app.settings.listing_shuffle_seed;
        assert_ne!(seed, original_seed);
        assert_eq!(crate::settings::save_generation(), before + 1);
        let saved = crate::settings_db::SettingsDb::open(app.tmp.path())
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(saved.sort_order, SortOrder::Shuffle);
        assert_eq!(saved.listing_shuffle_seed, seed);
        app.apply_grid_picker_state(picker);
        assert_eq!(app.settings.listing_shuffle_seed, seed);
        assert_eq!(crate::settings::save_generation(), before + 1);
    }

    #[test]
    fn bookmark_created_at_ring_uses_actual_sort_and_shared_choice_once() {
        use crate::bookmark_browser::BookmarkViewSort;
        use crate::settings::SortOrder;
        for order in [SortOrder::FileName, SortOrder::Shuffle] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.sort_order = order;
            app.settings.listing_shuffle_seed = 17;
            // The first list install hides the plug-in windows and saves that once.
            app.settings.vst3_gui_visible = false;
            app.items_are_bookmark_view = true;
            app.bookmark_view_sort = BookmarkViewSort::CreatedAtDesc;
            let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
            picker.grid_sort_choice = FolderSortChoice::Standard(order);
            mark_picker_dirty(&mut picker, RingPickerRowId::GridSortOrder);
            assert!(app.grid_picker_sort_choice_changed(picker.grid_sort_choice));
            let before = crate::settings::save_generation();
            app.preview_grid_picker_row(&picker, RingPickerRowId::GridSortOrder);
            assert_eq!(app.bookmark_view_sort, BookmarkViewSort::Normal(order));
            assert!(!app.grid_picker_sort_choice_changed(picker.grid_sort_choice));
            assert_eq!(crate::settings::save_generation(), before + 1);
            let seed = app.settings.listing_shuffle_seed;
            if order == SortOrder::Shuffle {
                assert_ne!(seed, 17);
            } else {
                assert_eq!(seed, 17);
            }
            app.apply_grid_picker_state(picker);
            assert_eq!(app.settings.listing_shuffle_seed, seed);
            assert_eq!(crate::settings::save_generation(), before + 1);
            let saved = crate::settings_db::SettingsDb::open(app.tmp.path())
                .unwrap()
                .load_into_settings()
                .unwrap();
            assert_eq!(saved.sort_order, order);
            assert_eq!(saved.listing_shuffle_seed, seed);
        }
    }

    #[test]
    fn rating_time_ring_uses_actual_sort_and_rating_setter_once() {
        use crate::rating_view::RatingViewSort;
        use crate::settings::SortOrder;
        for order in [SortOrder::FileName, SortOrder::Shuffle] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.sort_order = order;
            app.settings.listing_shuffle_seed = 17;
            app.items_are_rating_view = true;
            app.rating_view_sort = RatingViewSort::RatedAtDesc;
            let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
            picker.grid_sort_choice = FolderSortChoice::Standard(order);
            mark_picker_dirty(&mut picker, RingPickerRowId::GridSortOrder);
            assert!(app.grid_picker_sort_choice_changed(picker.grid_sort_choice));
            let before = crate::settings::save_generation();
            app.preview_grid_picker_row(&picker, RingPickerRowId::GridSortOrder);
            assert_eq!(app.rating_view_sort, RatingViewSort::Normal(order));
            assert_eq!(app.settings.rating_view_sort, RatingViewSort::Normal(order));
            assert!(!app.grid_picker_sort_choice_changed(picker.grid_sort_choice));
            assert_eq!(crate::settings::save_generation(), before + 1);
            let seed = app.settings.listing_shuffle_seed;
            if order == SortOrder::Shuffle {
                assert_ne!(seed, 17);
            } else {
                assert_eq!(seed, 17);
            }
            app.apply_grid_picker_state(picker);
            assert_eq!(app.settings.listing_shuffle_seed, seed);
            assert_eq!(crate::settings::save_generation(), before + 1);
        }
    }

    #[test]
    fn folder_manual_ring_cycle_enters_manual_and_commit_does_not_refresh_twice() {
        let mut app = folder_manual_picker_fixture();
        let ctx = egui::Context::default();
        let revision = app.folder_order.order_revision;
        app.ring_picker = Some(Box::new(
            app.build_ring_picker_state(RingShortcutContext::Grid),
        ));
        app.change_ring_picker_value(&ctx, RingPickerRowId::GridSortOrder, -1);
        let picker = app.ring_picker.take().unwrap();
        assert_eq!(picker.grid_sort_choice, FolderSortChoice::Manual);
        assert!(app.folder_manual_order_applied());
        assert_eq!(
            app.settings.sort_order,
            crate::settings::SortOrder::FileName
        );
        assert_eq!(app.folder_order.order_revision, revision + 1);
        assert!(app.folder_order.record.is_none());
        let cancel = app
            .folder_pane_open_pending
            .as_ref()
            .unwrap()
            .cancel
            .clone();
        app.apply_grid_picker_state(*picker);
        assert_eq!(app.folder_order.order_revision, revision + 1);
        assert!(std::sync::Arc::ptr_eq(
            &cancel,
            &app.folder_pane_open_pending.as_ref().unwrap().cancel,
        ));
        assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
        let reopened = app.build_ring_picker_state(RingShortcutContext::Grid);
        assert_eq!(reopened.grid_sort_choice, FolderSortChoice::Manual);
        assert_eq!(
            app.picker_value_text(&reopened, RingPickerRowId::GridSortOrder),
            "手動順 (このフォルダ)",
        );
    }

    #[test]
    fn folder_manual_ring_same_standard_sort_leaves_manual_from_preview_and_commit() {
        for (preview, stack_active) in [(true, false), (false, false), (true, true), (false, true)]
        {
            let mut app = folder_manual_picker_fixture();
            app.folder_order.enter_manual();
            app.stack_mode_requested = stack_active;
            assert_eq!(app.folder_manual_order_applied(), !stack_active);
            let revision = app.folder_order.order_revision;
            let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
            picker.grid_sort_choice = FolderSortChoice::Standard(app.settings.sort_order);
            mark_picker_dirty(&mut picker, RingPickerRowId::GridSortOrder);
            if preview {
                app.preview_grid_picker_row(&picker, RingPickerRowId::GridSortOrder);
            } else {
                app.apply_grid_picker_state(picker);
            }
            assert!(!app.folder_order.manual_active());
            assert_eq!(app.folder_order.order_revision, revision + 1);
            assert_eq!(
                app.settings.sort_order,
                crate::settings::SortOrder::FileName
            );
            assert_eq!(app.stack_mode_requested, stack_active);
            assert!(app.folder_pane_open_pending.is_some());
        }
    }

    #[test]
    fn folder_manual_ring_remains_selectable_beneath_details_header_order() {
        let mut app = folder_manual_picker_fixture();
        app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
        app.settings.details_sort_key = crate::settings::DetailsSortKey::Name;
        let picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        assert_eq!(
            picker.grid_sort_target,
            crate::ring_shortcut::RingPickerGridSortTarget::Global
        );
        app.ring_picker = Some(Box::new(picker));
        app.change_ring_picker_value(&egui::Context::default(), RingPickerRowId::GridSortOrder, 1);
        assert_eq!(
            app.ring_picker.as_ref().unwrap().grid_sort_choice,
            FolderSortChoice::Manual
        );
        assert!(app.folder_manual_order_applied());
        assert_eq!(
            app.settings.details_sort_key,
            crate::settings::DetailsSortKey::Name
        );
    }

    #[test]
    fn folder_manual_ring_rejects_ineligible_manual_choice() {
        let mut app = crate::app::setup_app_for_test();
        assert!(
            app.listing_sort_capabilities()
                .manual_order_disabled_reason
                .is_some()
        );
        let revision = app.folder_order.order_revision;
        let order = app.settings.sort_order;
        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        picker.grid_sort_choice = FolderSortChoice::Manual;
        mark_picker_dirty(&mut picker, RingPickerRowId::GridSortOrder);
        app.preview_grid_picker_row(&picker, RingPickerRowId::GridSortOrder);
        app.apply_grid_picker_state(picker);
        assert!(!app.folder_order.manual_active());
        assert_eq!(app.folder_order.order_revision, revision);
        assert_eq!(app.settings.sort_order, order);
        assert!(app.folder_pane_open_pending.is_none());
    }

    #[test]
    fn global_ring_sort_keeps_live_preview() {
        use crate::ring_shortcut::RingPickerGridSortTarget;
        use crate::settings::SortOrder;

        let mut app = crate::app::setup_app_for_test();
        app.settings.sort_order = SortOrder::FileName;
        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        assert_eq!(picker.grid_sort_target, RingPickerGridSortTarget::Global);
        picker.grid_sort_choice = FolderSortChoice::Standard(SortOrder::DateDesc);
        mark_picker_dirty(&mut picker, RingPickerRowId::GridSortOrder);

        app.preview_grid_picker_row(&picker, RingPickerRowId::GridSortOrder);

        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);
    }

    use crate::app::ActionSurface;
    use crate::gamepad::{GamepadInputState, PadButton, PadEvent};
    use crate::ring_shortcut::{
        GamepadFavoritePickerState, GamepadFavoritePickerTab, GamepadListCursor,
        MOUSE_FLICK_MOVE_THRESHOLD_PX, MOUSE_FLICK_NEUTRAL_RADIUS_PX, MouseFlickState,
        RingDirection,
    };
    use crate::ring_shortcut::{RingActionId, RingShortcutContext};
    use crate::settings::{ReadingDirection, ReadingFlow};
    use eframe::egui;

    fn viewport_raw_input(
        viewport_id: egui::ViewportId,
        events: Vec<egui::Event>,
    ) -> egui::RawInput {
        let mut input = egui::RawInput {
            viewport_id,
            events,
            ..Default::default()
        };
        input.viewports.insert(
            viewport_id,
            egui::ViewportInfo {
                parent: (viewport_id != egui::ViewportId::ROOT).then_some(egui::ViewportId::ROOT),
                ..Default::default()
            },
        );
        input
    }

    #[cfg(windows)]
    #[test]
    #[expect(
        deprecated,
        reason = "Exercise retained IME compatibility notifications and cancellation ordering"
    )]
    fn gamepad_text_input_gate_uses_target_viewport_and_native_presenter() {
        let no_presenter_input =
            crate::video::native_presenter::NativeOverlayInputRouting::default();
        let presenter_input = crate::video::native_presenter::NativeOverlayInputRouting {
            wants_keyboard_input: true,
            ..Default::default()
        };

        let root_ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&root_ctx);
        let viewer_viewport = egui::ViewportId::from_hash_of("gamepad-ime-viewer-root-union");
        root_ctx.begin_pass(viewport_raw_input(
            egui::ViewportId::ROOT,
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "あ".to_owned(),
                    active_range_chars: None,
                }),
            ],
        ));
        assert!(!gamepad_text_input_active(
            &root_ctx,
            Some(viewer_viewport),
            no_presenter_input,
        ));
        assert!(gamepad_text_input_active(
            &root_ctx,
            Some(egui::ViewportId::ROOT),
            no_presenter_input
        ));
        assert!(gamepad_text_input_active(
            &root_ctx,
            None,
            no_presenter_input
        ));
        root_ctx.end_pass().drop_without_applying_deltas();

        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        let fullscreen_viewport = egui::ViewportId::from_hash_of("gamepad-ime-viewer");
        ctx.begin_pass(viewport_raw_input(
            fullscreen_viewport,
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "あ".to_owned(),
                    active_range_chars: None,
                }),
            ],
        ));
        assert!(crate::ime_focus::ime_input_active(&ctx));
        ctx.end_pass().drop_without_applying_deltas();

        // RawInput reports every live viewport, including a sibling whose
        // composition is read by this ROOT pass without consuming its queue.
        let mut root_input = viewport_raw_input(egui::ViewportId::ROOT, Vec::new());
        root_input
            .viewports
            .insert(fullscreen_viewport, Default::default());
        ctx.begin_pass(root_input);
        assert!(gamepad_text_input_active(
            &ctx,
            Some(fullscreen_viewport),
            no_presenter_input,
        ));
        ctx.end_pass().drop_without_applying_deltas();

        // Omitting the viewer now explicitly models its destruction. Its stale
        // composition must no longer block the gamepad on a surviving surface.
        ctx.begin_pass(viewport_raw_input(egui::ViewportId::ROOT, Vec::new()));
        assert!(!gamepad_text_input_active(
            &ctx,
            Some(fullscreen_viewport),
            no_presenter_input,
        ));
        ctx.end_pass().drop_without_applying_deltas();

        let presenter_ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&presenter_ctx);
        presenter_ctx.begin_pass(viewport_raw_input(egui::ViewportId::ROOT, Vec::new()));
        assert!(gamepad_text_input_active(
            &presenter_ctx,
            Some(viewer_viewport),
            presenter_input,
        ));
        assert!(!gamepad_text_input_active(
            &presenter_ctx,
            Some(viewer_viewport),
            no_presenter_input,
        ));
        presenter_ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn detached_ring_context_follows_drawing_surface() {
        assert_eq!(
            ring_shortcut_context_for_surface_state(
                ActionSurface::MainWindow,
                true,
                Some(RingShortcutContext::ImageFullscreen),
            ),
            RingShortcutContext::Grid
        );
        assert_eq!(
            ring_shortcut_context_for_surface_state(
                ActionSurface::Viewer,
                true,
                Some(RingShortcutContext::ImageFullscreen),
            ),
            RingShortcutContext::ImageFullscreen
        );
    }

    #[test]
    fn edit_mode_blocks_mouse_button_exit_actions_only() {
        assert!(mouse_button_action_blocked_by_edit_mode(
            true,
            &RingActionId::QuitApplication,
        ));
        assert!(mouse_button_action_blocked_by_edit_mode(
            true,
            &RingActionId::CloseMainWindow,
        ));
        assert!(!mouse_button_action_blocked_by_edit_mode(
            true,
            &RingActionId::CloseFullscreen,
        ));
        assert!(!mouse_button_action_blocked_by_edit_mode(
            false,
            &RingActionId::QuitApplication,
        ));
    }

    #[test]
    fn stationary_long_right_press_suppresses_context_menu() {
        let start = egui::pos2(40.0, 50.0);
        assert!(right_drag_press_suppresses_context_menu(
            start,
            true,
            Some(start),
        ));
        assert!(!right_drag_press_suppresses_context_menu(
            start,
            false,
            Some(start),
        ));
        assert!(right_drag_press_suppresses_context_menu(
            start,
            false,
            Some(start + egui::vec2(MOUSE_FLICK_MOVE_THRESHOLD_PX, 0.0)),
        ));
    }

    #[test]
    fn other_surface_idle_pass_does_not_cancel_middle_click() {
        let now = std::time::Instant::now();
        let pos = egui::pos2(20.0, 30.0);
        let mut state = None;
        assert!(!update_mouse_middle_click_state(
            &mut state,
            MouseMiddleInputSample {
                is_down: true,
                is_pressed: true,
                is_released: false,
                current_pos: Some(pos),
            },
            ActionSurface::MainWindow,
            true,
            now,
        ));
        assert!(state.is_some());

        assert!(!update_mouse_middle_click_state(
            &mut state,
            MouseMiddleInputSample {
                is_down: false,
                is_pressed: false,
                is_released: false,
                current_pos: None,
            },
            ActionSurface::Viewer,
            true,
            now + std::time::Duration::from_millis(16),
        ));
        assert!(state.is_some());

        assert!(update_mouse_middle_click_state(
            &mut state,
            MouseMiddleInputSample {
                is_down: false,
                is_pressed: false,
                is_released: true,
                current_pos: Some(pos),
            },
            ActionSurface::MainWindow,
            true,
            now + std::time::Duration::from_millis(100),
        ));
        assert!(state.is_none());
    }

    #[test]
    fn details_grid_gamepad_up_down_move_one_row() {
        assert_eq!(
            gamepad_grid_nav_target_pos(10, 30, 5, 12, true, false, PadDir::Down),
            11
        );
        assert_eq!(
            gamepad_grid_nav_target_pos(10, 30, 5, 12, true, false, PadDir::Up),
            9
        );
    }

    #[test]
    fn start_picker_prefers_current_smart_folder_or_first_non_empty_tab() {
        assert_eq!(
            initial_gamepad_favorite_picker_tab(true, 3, 2),
            GamepadFavoritePickerTab::SmartFolders
        );
        assert_eq!(
            initial_gamepad_favorite_picker_tab(false, 3, 2),
            GamepadFavoritePickerTab::Favorites
        );
        assert_eq!(
            initial_gamepad_favorite_picker_tab(false, 0, 2),
            GamepadFavoritePickerTab::SmartFolders
        );
    }

    #[test]
    fn start_picker_tab_switch_preserves_each_tab_cursor() {
        let mut picker = GamepadFavoritePickerState {
            owner: crate::ring_shortcut::FavoritePickerOwner::MainWindow,
            tab: GamepadFavoritePickerTab::Favorites,
            favorites: GamepadListCursor::new(4),
            smart_folders: GamepadListCursor::new(20),
        };

        assert!(set_gamepad_favorite_picker_tab(
            &mut picker,
            GamepadFavoritePickerTab::SmartFolders,
            3,
        ));
        assert_eq!(picker.smart_folders.selected, 2);
        assert_eq!(picker.smart_folders.scroll_top, 0);
        assert_eq!(picker.favorites.selected, 4);

        assert!(set_gamepad_favorite_picker_tab(
            &mut picker,
            GamepadFavoritePickerTab::Favorites,
            10,
        ));
        assert_eq!(picker.favorites.selected, 4);
        assert!(!set_gamepad_favorite_picker_tab(
            &mut picker,
            GamepadFavoritePickerTab::Favorites,
            10,
        ));
    }

    #[test]
    fn details_grid_gamepad_left_right_move_by_visible_rows() {
        assert_eq!(
            gamepad_grid_nav_target_pos(10, 30, 5, 8, true, false, PadDir::Right),
            18
        );
        assert_eq!(
            gamepad_grid_nav_target_pos(10, 30, 5, 8, true, false, PadDir::Left),
            2
        );
    }

    #[test]
    fn thumbnail_grid_gamepad_preserves_grid_geometry() {
        assert_eq!(
            gamepad_grid_nav_target_pos(5, 30, 5, 8, false, false, PadDir::Right),
            6
        );
        assert_eq!(
            gamepad_grid_nav_target_pos(5, 30, 5, 8, false, false, PadDir::Down),
            10
        );
    }

    #[test]
    fn gamepad_grid_wrap_applies_to_steps_but_not_details_pages() {
        assert_eq!(
            gamepad_grid_nav_target_pos(29, 30, 5, 8, false, true, PadDir::Right),
            0
        );
        assert_eq!(
            gamepad_grid_nav_target_pos(29, 30, 5, 8, true, true, PadDir::Down),
            0
        );
        assert_eq!(
            gamepad_grid_nav_target_pos(29, 30, 5, 8, true, true, PadDir::Right),
            29
        );
    }

    #[test]
    fn vertical_reading_stick_down_scrolls_forward() {
        assert_eq!(
            continuous_reading_stick_axis(
                ReadingFlow::Vertical,
                ReadingDirection::Ltr,
                egui::vec2(0.0, -1.0),
            ),
            Some(1.0)
        );
        assert_eq!(
            continuous_reading_stick_axis(
                ReadingFlow::Vertical,
                ReadingDirection::Ltr,
                egui::vec2(0.0, 1.0),
            ),
            Some(-1.0)
        );
    }

    #[test]
    fn horizontal_reading_stick_respects_reading_direction() {
        assert_eq!(
            continuous_reading_stick_axis(
                ReadingFlow::Horizontal,
                ReadingDirection::Ltr,
                egui::vec2(1.0, 0.0),
            ),
            Some(1.0)
        );
        assert_eq!(
            continuous_reading_stick_axis(
                ReadingFlow::Horizontal,
                ReadingDirection::Rtl,
                egui::vec2(1.0, 0.0),
            ),
            Some(-1.0)
        );
    }

    #[test]
    fn paged_reading_has_no_continuous_axis() {
        assert_eq!(
            continuous_reading_stick_axis(
                ReadingFlow::Paged,
                ReadingDirection::Ltr,
                egui::vec2(1.0, 1.0),
            ),
            None
        );
    }

    #[test]
    fn ring_stick_uses_eight_way_sectors() {
        assert_eq!(
            ring_direction_from_stick(egui::vec2(1.0, 0.0)),
            Some(RingDirection::Right)
        );
        assert_eq!(
            ring_direction_from_stick(egui::vec2(1.0, 1.0)),
            Some(RingDirection::UpRight)
        );
        assert_eq!(
            ring_direction_from_stick(egui::vec2(0.0, -1.0)),
            Some(RingDirection::Down)
        );
        assert_eq!(ring_direction_from_stick(egui::vec2(0.0, 0.0)), None);
        assert_eq!(ring_direction_from_stick(egui::vec2(0.49, 0.0)), None);
        assert_eq!(
            ring_direction_from_stick(egui::vec2(0.50, 0.0)),
            Some(RingDirection::Right)
        );
    }

    #[test]
    fn ring_stick_hysteresis_keeps_previous_sector_near_boundary() {
        assert_eq!(
            ring_direction_from_stick_with_hysteresis(
                egui::vec2(25.0_f32.to_radians().cos(), 25.0_f32.to_radians().sin()),
                Some(RingDirection::Right)
            ),
            Some(RingDirection::Right)
        );
        assert_eq!(
            ring_direction_from_stick_with_hysteresis(
                egui::vec2(32.0_f32.to_radians().cos(), 32.0_f32.to_radians().sin()),
                Some(RingDirection::Right)
            ),
            Some(RingDirection::UpRight)
        );
    }

    #[test]
    fn mouse_flick_converts_screen_y_to_ring_direction() {
        let mut flick = MouseFlickState::new(
            crate::ring_shortcut::RightDragOwner::Root,
            RingShortcutContext::Grid,
            std::time::Instant::now(),
            egui::pos2(100.0, 100.0),
        );
        flick.current_pos = egui::pos2(140.0, 60.0);
        assert_eq!(mouse_flick_direction(&flick), Some(RingDirection::UpRight));

        flick.current_pos = egui::pos2(140.0, 140.0);
        assert_eq!(
            mouse_flick_direction(&flick),
            Some(RingDirection::DownRight)
        );

        flick.current_pos = egui::pos2(110.0, 110.0);
        assert_eq!(mouse_flick_direction(&flick), None);
    }

    #[test]
    fn mouse_flick_keeps_center_neutral_after_move_threshold() {
        let mut flick = MouseFlickState::new(
            crate::ring_shortcut::RightDragOwner::Root,
            RingShortcutContext::ImageFullscreen,
            std::time::Instant::now(),
            egui::pos2(100.0, 100.0),
        );
        flick.current_pos = egui::pos2(100.0 + MOUSE_FLICK_MOVE_THRESHOLD_PX + 8.0, 100.0);
        assert_eq!(mouse_flick_direction(&flick), None);

        flick.current_pos = egui::pos2(100.0 + MOUSE_FLICK_NEUTRAL_RADIUS_PX + 1.0, 100.0);
        assert_eq!(mouse_flick_direction(&flick), Some(RingDirection::Right));
    }

    #[test]
    fn picker_rows_are_context_specific() {
        assert_eq!(picker_rows_for_context(RingShortcutContext::Grid).len(), 5);
        assert_eq!(
            picker_rows_for_context(RingShortcutContext::ImageFullscreen).len(),
            8
        );
        assert!(
            picker_rows_for_context(RingShortcutContext::ImageFullscreen)
                .contains(&crate::ring_shortcut::RingPickerRowId::ReadingDirection)
        );
        assert_eq!(
            picker_rows_for_context(RingShortcutContext::VideoFullscreen).len(),
            5
        );
        assert!(
            picker_rows_for_context(RingShortcutContext::VideoFullscreen)
                .contains(&crate::ring_shortcut::RingPickerRowId::ItemRating)
        );
        assert!(
            picker_rows_for_context(RingShortcutContext::VideoFullscreen)
                .contains(&crate::ring_shortcut::RingPickerRowId::ContainerRating)
        );
    }

    #[test]
    fn rating_picker_wraps_clear_and_five_stars() {
        assert_eq!(cycle_rating(0, -1), 5);
        assert_eq!(cycle_rating(5, 1), 0);
        assert_eq!(cycle_rating(2, 1), 3);
    }

    #[test]
    fn rating_label_always_uses_five_stars() {
        assert_eq!(rating_label(0), "☆☆☆☆☆");
        assert_eq!(rating_label(2), "★★☆☆☆");
        assert_eq!(rating_label(7), "★★★★★");
    }

    #[test]
    fn dpad_ring_direction_combines_cardinals() {
        let now = std::time::Instant::now();
        let mut state = GamepadInputState::default();
        state.set_button_down(PadButton::DPadUp, true, now);
        state.set_button_down(PadButton::DPadRight, true, now);
        assert_eq!(
            ring_direction_from_dpad_buttons(&state),
            Some(RingDirection::UpRight)
        );

        state.set_button_down(PadButton::DPadRight, false, now);
        assert_eq!(
            ring_direction_from_dpad_buttons(&state),
            Some(RingDirection::Up)
        );

        state.set_button_down(PadButton::DPadDown, true, now);
        assert_eq!(ring_direction_from_dpad_buttons(&state), None);
    }

    #[test]
    fn video_speed_picker_uses_hud_choices() {
        assert_eq!(cycle_video_playback_speed(1.0, 1), 1.25);
        assert_eq!(cycle_video_playback_speed(0.5, -1), 3.0);
    }

    #[test]
    fn speed_fine_1438_gamepad_picker_uses_adjacent_preset_and_wraps() {
        use crate::video::clock::PLAYBACK_SPEED_CHOICES;
        for (current, delta, expected) in [
            (0.9, 1, 1.0),
            (1.1, -1, 1.0),
            (3.0, 1, 0.5),
            (0.5, -1, 3.0),
            (4.0, 1, 0.5),
            (0.25, -1, 3.0),
            (0.25, 1, 0.5),
            (4.0, -1, 3.0),
            (0.9, 2, 1.25),
            (1.1, -2, 0.75),
        ] {
            assert_eq!(cycle_video_playback_speed(current, delta), expected);
        }
        for (index, &current) in PLAYBACK_SPEED_CHOICES.iter().enumerate() {
            assert_eq!(
                cycle_video_playback_speed(current, 1),
                PLAYBACK_SPEED_CHOICES[(index + 1) % PLAYBACK_SPEED_CHOICES.len()],
            );
            assert_eq!(
                cycle_video_playback_speed(current, -1),
                PLAYBACK_SPEED_CHOICES
                    [(index + PLAYBACK_SPEED_CHOICES.len() - 1) % PLAYBACK_SPEED_CHOICES.len()],
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn speed_fine_1438_gamepad_commit_preserves_latest_value_with_pending_save() {
        use crate::fs_animation::FsCacheEntry;
        use crate::grid_item::GridItem;
        use crate::ring_shortcut::RingShortcutContext;
        use crate::video::clock::PlaybackSpeedChange;
        use std::time::Duration;
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("speed-fine-picker.mp4");
        app.items = vec![GridItem::Video(path.clone())];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.fullscreen_idx = Some(0);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                ),
                load_seq: 0,
            },
        );
        let now = Instant::now();
        app.handle_video_playback_speed_change(&ctx, 0, PlaybackSpeedChange::Slider(0.9), now);
        assert!(app.scheduled_settings_save_deadline_for_test().is_some());
        let mut picker = app.build_ring_picker_state(RingShortcutContext::VideoFullscreen);
        let row = RingPickerRowId::VideoPlaybackSpeed;
        assert_eq!(picker.video_playback_speed, 0.9);
        assert_eq!(
            super::picker_row_value_len(&picker, row, app.settings.ai_feature_mode),
            11
        );
        assert_eq!(
            super::picker_row_value_index(&picker, row, app.settings.ai_feature_mode),
            2
        );
        picker.video_playback_speed = cycle_video_playback_speed(picker.video_playback_speed, 1);
        mark_picker_dirty(&mut picker, row);
        app.apply_video_picker_state(&ctx, 0, picker);
        app.poll_scheduled_settings_save(&ctx, now + Duration::from_secs(2));
        assert_eq!(app.fs_video_player(0).unwrap().playback_speed(), 1.0);
        assert_eq!(app.settings.video_playback_speed, 1.0);
        assert_eq!(crate::settings::Settings::load().video_playback_speed, 1.0);
    }

    #[cfg(windows)]
    fn speed_fine_1438_picker_fixture(audio: bool) -> crate::app::AppTestEnvForTest {
        use crate::fs_animation::FsCacheEntry;
        use crate::grid_item::GridItem;

        let mut app = crate::app::setup_app_for_test();
        let path = app
            .tmp
            .path()
            .join(if audio { "picker.flac" } else { "picker.mp4" });
        let item = if audio {
            GridItem::Audio(path.clone())
        } else {
            GridItem::Video(path.clone())
        };
        app.items = vec![item];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.fullscreen_idx = Some(0);
        app.video_playback_speed = 1.5;
        app.settings.video_playback_speed = 1.5;
        let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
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

    #[test]
    #[cfg(windows)]
    fn speed_fine_1438_gamepad_picker_opens_at_player_speed_and_closes_unchanged() {
        for audio in [false, true] {
            let mut app = speed_fine_1438_picker_fixture(audio);
            let ctx = egui::Context::default();
            let picker = app.build_ring_picker_state(RingShortcutContext::VideoFullscreen);
            assert_eq!(picker.video_playback_speed, 1.0);
            assert_eq!(picker.original.video_playback_speed, 1.0);
            assert_eq!(app.picker_owner_fullscreen_idx(&picker), Some(0));
            let saves = crate::settings::save_attempts_for_test();
            let _ = app.apply_ring_picker_state(&ctx, picker);
            assert_eq!(app.fs_video_player(0).unwrap().playback_speed(), 1.0);
            assert_eq!(app.video_playback_speed, 1.5);
            assert_eq!(app.settings.video_playback_speed, 1.5);
            assert_eq!(crate::settings::save_attempts_for_test(), saves);
        }
    }

    #[test]
    #[cfg(windows)]
    fn speed_fine_1438_gamepad_picker_preview_applies_value_equal_to_global() {
        for audio in [false, true] {
            let mut app = speed_fine_1438_picker_fixture(audio);
            let ctx = egui::Context::default();
            let mut picker = app.build_ring_picker_state(RingShortcutContext::VideoFullscreen);
            picker.video_playback_speed = 1.5;
            let row = RingPickerRowId::VideoPlaybackSpeed;
            mark_picker_dirty(&mut picker, row);
            app.preview_video_picker_row(&ctx, 0, &picker, row);
            assert_eq!(app.fs_video_player(0).unwrap().playback_speed(), 1.5);
            assert_eq!(app.settings.video_playback_speed, 1.5);
        }
    }

    #[test]
    #[cfg(windows)]
    fn speed_fine_1438_gamepad_picker_commit_applies_value_equal_to_global() {
        for audio in [false, true] {
            let mut app = speed_fine_1438_picker_fixture(audio);
            let ctx = egui::Context::default();
            let mut picker = app.build_ring_picker_state(RingShortcutContext::VideoFullscreen);
            picker.video_playback_speed = 1.5;
            mark_picker_dirty(&mut picker, RingPickerRowId::VideoPlaybackSpeed);
            app.apply_video_picker_state(&ctx, 0, picker);
            assert_eq!(app.fs_video_player(0).unwrap().playback_speed(), 1.5);
            assert_eq!(app.settings.video_playback_speed, 1.5);
        }
    }

    #[test]
    fn video_seek_ring_actions_preserve_step_and_direction() {
        use crate::ring_shortcut::RingActionId;
        use crate::settings::VideoSeekStep;

        for (action, expected) in [
            (
                RingActionId::VideoSeekBackSmall,
                (VideoSeekStep::Small, false),
            ),
            (
                RingActionId::VideoSeekForwardSmall,
                (VideoSeekStep::Small, true),
            ),
            (
                RingActionId::VideoSeekBackMedium,
                (VideoSeekStep::Medium, false),
            ),
            (
                RingActionId::VideoSeekForwardMedium,
                (VideoSeekStep::Medium, true),
            ),
            (
                RingActionId::VideoSeekBackLarge,
                (VideoSeekStep::Large, false),
            ),
            (
                RingActionId::VideoSeekForwardLarge,
                (VideoSeekStep::Large, true),
            ),
        ] {
            assert_eq!(video_seek_ring_action(&action), Some(expected));
        }
        assert_eq!(video_seek_ring_action(&RingActionId::VideoMute), None);
    }

    #[test]
    fn post_filter_drill_groups_cover_all_filters_once() {
        let grouped_count: usize = POST_FILTER_GROUPS.iter().map(|g| g.filters.len()).sum();
        // 専用カラー化へ移行した 2 項目は T キーの PostFilter::ALL から外す一方、
        // 既存リング操作の互換入口としてグループ内に残す。
        assert_eq!(grouped_count, PostFilter::ALL.len() + 2);

        for &filter in PostFilter::ALL
            .iter()
            .chain([PostFilter::PseudoColor4, PostFilter::PseudoColorSkin].iter())
        {
            let occurrences = POST_FILTER_GROUPS
                .iter()
                .flat_map(|g| g.filters.iter().copied())
                .filter(|&candidate| candidate == filter)
                .count();
            assert_eq!(occurrences, 1, "{filter:?}");

            let group = post_filter_group_index(filter);
            let item = post_filter_item_index_in_group(filter, group);
            assert_eq!(POST_FILTER_GROUPS[group].filters[item], filter);
        }
    }
}

#[cfg(test)]
mod next_input_tests {
    use super::*;
    use crate::grid_item::GridItem;
    use crate::settings::{FullscreenFitMode, ReadingFlow};
    use crate::ui_dialogs::file_organize::FileOrganizeRequest;

    fn ring_picker_post_filter_app(book: bool) -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let folder = if book {
            let root = app.tmp.path().join("books");
            let folder = crate::books::book_folder(&root, "PreviewBook");
            app.settings.book_root = Some(root);
            folder
        } else {
            app.tmp.path().join("images")
        };
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("01.jpg");
        std::fs::write(&path, b"image").unwrap();
        app.current_folder = Some(folder);
        app.items = vec![GridItem::Image(path)];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.fullscreen_idx = Some(0);
        app.selected = Some(0);
        app.settings.favorites.clear();
        app.adjustment_favorite_params.clear();
        app.adjustment_page_params.clear();
        app.settings.global_preset = crate::adjustment::AdjustParams {
            brightness: 7.0,
            ..Default::default()
        };
        app.meta_undo.clear();
        app.ring_picker = Some(Box::new(
            app.build_ring_picker_state(RingShortcutContext::ImageFullscreen),
        ));
        app
    }

    #[test]
    fn ring_picker_post_filter_manual_navigation_restores_global_without_undo() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = app.settings.global_preset.clone();
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        assert_eq!(app.settings.global_preset.post_filter, PostFilter::Sepia);
        app.finish_rating_picker_for_manual_navigation();
        assert_eq!(app.settings.global_preset, before);
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert!(app.ring_picker.is_none());
    }

    #[test]
    #[cfg(windows)]
    fn ring_picker_post_filter_preview_from_same_image_sibling_routes_to_owner() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = crate::adjustment::AdjustParams {
            brightness: 23.0,
            ..Default::default()
        };
        app.adjustment_page_params.insert(0, before.clone());
        app.ring_picker = Some(Box::new(
            app.build_ring_picker_state(RingShortcutContext::ImageFullscreen),
        ));
        let item = app.items[0].clone();
        let folder = app.current_folder.clone();
        let sibling = crate::adjustment::AdjustParams {
            brightness: 31.0,
            ..Default::default()
        };
        let other = app.build_window_context_for_test(962, |viewer| {
            viewer.items = vec![item];
            viewer.current_folder = folder;
            viewer.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
            viewer.fullscreen_idx = Some(0);
            viewer.adjustment_page_params.insert(0, sibling.clone());
        });
        app.with_owner_viewer_context(other, |viewer| {
            assert!(
                !viewer.ring_picker_is_stale(),
                "same image and folder share the anchor"
            );
            viewer.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
            assert_eq!(viewer.adjustment_page_params.get(&0), Some(&sibling));
        })
        .unwrap();
        let mut preview = before.clone();
        preview.post_filter = PostFilter::Sepia;
        assert_eq!(app.adjustment_page_params.get(&0), Some(&preview));
        app.with_owner_viewer_context(other, |viewer| {
            viewer.finish_rating_picker_without_commit(
                crate::rating_membership::RatingAdoptionIntent::Manual,
                None,
            );
            assert_eq!(viewer.adjustment_page_params.get(&0), Some(&sibling));
        })
        .unwrap();
        assert_eq!(app.adjustment_page_params.get(&0), Some(&before));
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert!(app.ring_picker.is_none());
    }

    #[test]
    #[cfg(windows)]
    fn ring_picker_post_filter_missing_owner_does_not_preview() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = app.settings.global_preset.clone();
        app.ring_picker.as_mut().unwrap().owner = crate::app::ViewerContextId::for_test(9_999);
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        assert_eq!(app.settings.global_preset, before);
        assert!(
            app.ring_picker
                .as_ref()
                .unwrap()
                .post_filter_preview_base
                .is_none()
        );
    }

    #[test]
    fn ring_picker_post_filter_exit_persists_original_global() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = app.settings.global_preset.clone();
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        assert_eq!(app.settings.global_preset.post_filter, PostFilter::Sepia);
        app.on_exit_inner();
        assert_eq!(crate::settings::Settings::load().global_preset, before);
        assert!(app.ring_picker.is_none());
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn ring_picker_post_filter_tray_hide_persists_original_global() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = app.settings.global_preset.clone();
        app.window_visible = true;
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        app.hide_to_tray(&ctx);
        assert_eq!(crate::settings::Settings::load().global_preset, before);
        assert!(app.ring_picker.is_none());
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert!(!app.window_visible);
    }

    #[test]
    fn ring_picker_post_filter_source_adoption_restores_global_without_undo() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = app.settings.global_preset.clone();
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        // Other row commits may persist the live preview before the picker ends.
        app.settings.save();
        app.finish_rating_picker_before_source_adoption();
        assert_eq!(app.settings.global_preset, before);
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert!(app.ring_picker.is_none());
    }

    #[test]
    fn ring_picker_post_filter_cancel_removes_preview_only_page_override() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(true);
        assert!(app.idx_is_compiled_book_page(0));
        assert!(!app.adjustment_page_params.contains_key(&0));
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        assert!(app.adjustment_page_params.contains_key(&0));
        app.finish_rating_picker_for_manual_navigation();
        assert!(!app.adjustment_page_params.contains_key(&0));
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn ring_picker_post_filter_commit_records_one_undo_from_original_layer() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(true);
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        app.commit_ring_picker(&ctx);
        assert_eq!(app.effective_params(0).post_filter, PostFilter::Sepia);
        assert_eq!(app.meta_undo.undo_len(), 1);
        app.apply_meta_undo();
        assert!(!app.adjustment_page_params.contains_key(&0));
    }

    #[test]
    fn ring_picker_post_filter_commit_original_does_not_leave_override_or_undo() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(true);
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::None);
        assert!(app.adjustment_page_params.contains_key(&0));
        app.commit_ring_picker(&ctx);
        assert!(!app.adjustment_page_params.contains_key(&0));
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn ring_picker_post_filter_repeated_preview_restores_first_base() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = app.settings.global_preset.clone();
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        let base = app
            .ring_picker
            .as_ref()
            .unwrap()
            .post_filter_preview_base
            .clone();
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::PseudoColor4);
        assert_eq!(
            app.ring_picker.as_ref().unwrap().post_filter_preview_base,
            base
        );
        app.finish_rating_picker_before_source_adoption();
        assert_eq!(app.settings.global_preset, before);
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn ring_picker_post_filter_stale_page_key_preserves_rehydrated_override() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(true);
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        app.items[0] = GridItem::Image(app.tmp.path().join("replacement.jpg"));
        let replacement = crate::adjustment::AdjustParams {
            brightness: 31.0,
            ..Default::default()
        };
        app.adjustment_page_params.clear();
        app.adjustment_page_params.insert(0, replacement.clone());
        app.close_stale_ring_picker(&ctx);
        assert_eq!(app.adjustment_page_params.get(&0), Some(&replacement));
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn ring_picker_post_filter_sidecar_restore_restores_existing_page_layer() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = crate::adjustment::AdjustParams {
            brightness: 19.0,
            ..Default::default()
        };
        app.adjustment_page_params.insert(0, before.clone());
        app.ring_picker = Some(Box::new(
            app.build_ring_picker_state(RingShortcutContext::ImageFullscreen),
        ));
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        app.finish_gamepad_input_for_sidecar_restore(&ctx);
        assert_eq!(app.adjustment_page_params.get(&0), Some(&before));
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn ring_picker_post_filter_cancel_restores_favorite_layer() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let favorite = crate::settings::FavoriteEntry::new(
            "Preview".into(),
            app.current_folder.clone().unwrap(),
        );
        let id = favorite.id;
        app.settings.favorites.push(favorite);
        let before = crate::adjustment::AdjustParams {
            brightness: 23.0,
            ..Default::default()
        };
        app.adjustment_favorite_params.insert(id, before.clone());
        let global = app.settings.global_preset.clone();
        app.ring_picker = Some(Box::new(
            app.build_ring_picker_state(RingShortcutContext::ImageFullscreen),
        ));
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        assert_eq!(
            app.adjustment_favorite_params[&id].post_filter,
            PostFilter::Sepia
        );
        app.finish_rating_picker_for_manual_navigation();
        assert_eq!(app.adjustment_favorite_params.get(&id), Some(&before));
        assert_eq!(app.settings.global_preset, global);
        assert!(app.adjustment_page_params.is_empty());
        assert_eq!(app.meta_undo.undo_len(), 0);
    }

    #[test]
    fn ring_picker_post_filter_global_commit_records_one_undo() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let before = app.settings.global_preset.clone();
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::PseudoColor4);
        app.commit_ring_picker(&ctx);
        assert!(app.settings.global_preset.colorize.is_enabled());
        assert_eq!(app.meta_undo.undo_len(), 1);
        app.apply_meta_undo();
        assert_eq!(app.settings.global_preset, before);
    }

    #[test]
    #[cfg(windows)]
    fn ring_picker_post_filter_retired_owner_restores_favorite_layer() {
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        let favorite = crate::settings::FavoriteEntry::new(
            "Preview".into(),
            app.current_folder.clone().unwrap(),
        );
        let id = favorite.id;
        app.settings.favorites.push(favorite);
        let before = crate::adjustment::AdjustParams {
            brightness: 23.0,
            ..Default::default()
        };
        app.adjustment_favorite_params.insert(id, before.clone());
        let global = app.settings.global_preset.clone();
        app.ring_picker = Some(Box::new(
            app.build_ring_picker_state(RingShortcutContext::ImageFullscreen),
        ));
        app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
        assert_eq!(
            app.adjustment_favorite_params[&id].post_filter,
            PostFilter::Sepia
        );
        let retired = app.stash_mounted_and_start_fresh("test_post_filter_favorite_park");
        app.retire_context(retired, "test_post_filter_favorite_retire", |_| ())
            .unwrap();
        let sibling = crate::adjustment::AdjustParams {
            brightness: 31.0,
            ..Default::default()
        };
        app.adjustment_page_params.insert(0, sibling.clone());
        app.close_stale_ring_picker(&ctx);
        assert_eq!(app.adjustment_favorite_params.get(&id), Some(&before));
        assert_eq!(app.settings.global_preset, global);
        assert_eq!(app.adjustment_page_params.get(&0), Some(&sibling));
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert!(app.ring_picker.is_none());
    }

    #[test]
    #[cfg(windows)]
    fn ring_picker_post_filter_retired_owner_restores_global_and_keeps_sibling_page() {
        for book in [false, true] {
            let ctx = egui::Context::default();
            let mut app = ring_picker_post_filter_app(book);
            let before = app.settings.global_preset.clone();
            app.set_ring_picker_post_filter_selection(&ctx, PostFilter::Sepia);
            let retired = app.stash_mounted_and_start_fresh("test_post_filter_park");
            app.retire_context(retired, "test_post_filter_retire", |_| ())
                .unwrap();
            let sibling = crate::adjustment::AdjustParams {
                brightness: 31.0,
                ..Default::default()
            };
            app.adjustment_page_params.insert(0, sibling.clone());
            app.close_stale_ring_picker(&ctx);
            assert_eq!(app.settings.global_preset, before);
            assert_eq!(app.adjustment_page_params.get(&0), Some(&sibling));
            assert_eq!(app.meta_undo.undo_len(), 0);
        }
    }

    #[test]
    fn spread_shortcut_12_ring_picker_commit_keeps_partner_override() {
        let ctx = egui::Context::default();
        let mut app = crate::app::shortcut_adjust::tests::spread_app(&ctx);
        for (idx, brightness) in [(0, 12.0), (1, 22.0)] {
            app.set_page_params(
                idx,
                crate::adjustment::AdjustParams {
                    brightness,
                    ..Default::default()
                },
            );
        }
        let partner = app.effective_params(1).clone();
        let mut picker = app.build_ring_picker_state(RingShortcutContext::ImageFullscreen);
        picker.post_filter = PostFilter::Sepia;
        picker.upscale_model_key = Some("auto".into());
        picker.dirty_rows = vec![RingPickerRowId::PostFilter, RingPickerRowId::UpscaleModel];
        app.apply_image_picker_state(&ctx, 0, picker);
        assert_eq!(app.effective_params(0).post_filter, PostFilter::Sepia);
        assert_eq!(
            app.effective_params(0).upscale_model.as_deref(),
            Some("auto")
        );
        assert_eq!(app.effective_params(1), &partner);
    }

    #[test]
    fn nomosuni_gamepad_selection_guidance_above_size_limit() {
        for (mode, downloaded) in [
            (crate::settings::AiFeatureMode::HighQuality, false),
            (crate::settings::AiFeatureMode::HighQuality, true),
            (crate::settings::AiFeatureMode::Light, false),
            (crate::settings::AiFeatureMode::Light, true),
        ] {
            let mut app = ring_picker_post_filter_app(false);
            let ctx = egui::Context::default();
            app.settings.ai_feature_mode = mode;
            app.settings.ai_upscale_size_limit =
                Some(crate::ai::upscale::AiProcessSizeLimit::square(40));
            let model_root = app.tmp.path().join("unused-models");
            app.install_hq_startup(
                &crate::hq_model_addon::StartupCheck::Available(
                    crate::hq_model_addon::InstalledModels {
                        source: if downloaded {
                            crate::hq_model_addon::Source::Downloaded
                        } else {
                            crate::hq_model_addon::Source::Local
                        },
                        root: model_root,
                    },
                ),
                None,
            );
            // Same size-gate case as 6000 x 4000 / 4096, with a small pixel fixture.
            let pixels =
                std::sync::Arc::new(egui::ColorImage::filled([60, 40], egui::Color32::WHITE));
            app.fs_cache.insert(
                0,
                crate::fs_animation::FsCacheEntry::Static {
                    pdf_metadata: None,
                    pdf_rerender_failures: Vec::new(),
                    tex: ctx.load_texture("over-limit", (*pixels).clone(), Default::default()),
                    pixels,
                    source_dims: Some([60, 40]),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            app.settings.upscale_select_slots = std::array::from_fn(|index| {
                Some(crate::ai::upscale_slots::UpscaleSelectSlot {
                    name: format!("guidance-{}", index + 1),
                    rule: crate::ai::upscale_slots::UpscaleSelectRule::Size {
                        metric: crate::ai::upscale_slots::SelectionSizeMetric::LongEdge,
                        threshold: u64::MAX,
                        at_least: (index != 4).then(|| "nomosuni_2x".into()),
                        below: Some("realesr_general_v3".into()),
                    },
                })
            });
            app.upscale_selection
                .publish(app.settings.upscale_select_slots.clone());
            // Even the branch not selected by these dimensions must be announced.
            for saved in [
                "nomosuni_2x",
                "select:1",
                "select:2",
                "select:3",
                "select:4",
                "select:5",
            ] {
                let references_extra = saved != "select:5";
                app.feedback_toasts_for_test.clear();
                let mut picker = app.build_ring_picker_state(RingShortcutContext::ImageFullscreen);
                picker.upscale_model_key = Some(saved.into());
                picker.dirty_rows = vec![RingPickerRowId::UpscaleModel];
                app.apply_image_picker_state(&ctx, 0, picker);
                let params = app.effective_params(0).clone();
                assert_eq!(params.upscale_model.as_deref(), Some(saved));
                assert!(
                    app.final_ai_key_for_pixels(app.current_edit_result_key(0), [60, 40], &params)
                        .is_none(),
                    "the size gate must still skip AI requests"
                );
                assert!(!app.hq_setup.dialog_open_for_test());
                let messages: Vec<_> = app
                    .feedback_toasts_for_test
                    .iter()
                    .map(|(message, _)| message.as_str())
                    .collect();
                assert_eq!(
                    messages
                        .iter()
                        .any(|message| message.contains("環境設定の AI から取得できます")),
                    mode == crate::settings::AiFeatureMode::HighQuality
                        && !downloaded
                        && references_extra
                );
                assert_eq!(
                    messages
                        .iter()
                        .any(|message| message.contains("高画質モードで使えます")),
                    mode == crate::settings::AiFeatureMode::Light && references_extra
                );
            }
        }
    }

    #[test]
    fn nomosuni_gamepad_picker_saves_without_download_and_dims_only_the_restricted_model() {
        for mode in [
            crate::settings::AiFeatureMode::Light,
            crate::settings::AiFeatureMode::HighQuality,
        ] {
            let mut app = ring_picker_post_filter_app(false);
            app.settings.ai_feature_mode = mode;
            app.hq_setup.set_admitted_for_test(true);
            let mut picker = app.build_ring_picker_state(RingShortcutContext::ImageFullscreen);
            let menu = crate::adjustment::upscale_menu_items_with_users(
                mode,
                &picker.upscale_select_slots,
                &picker.upscale_user_models,
            );
            let index = menu
                .iter()
                .position(|(_, value)| value.as_deref() == Some("nomosuni_2x"))
                .unwrap();
            picker.drill = Some(PickerListState {
                mode: PickerListMode::RowValues(RingPickerRowId::UpscaleModel),
                selected: index,
            });
            assert_eq!(
                picker_restricted_upscale_index(&picker, mode),
                (mode == crate::settings::AiFeatureMode::Light).then_some(index)
            );
            picker.drill = None;
            picker.upscale_model_key = Some("nomosuni_2x".into());
            picker.dirty_rows = vec![RingPickerRowId::UpscaleModel];
            app.apply_image_picker_state(&egui::Context::default(), 0, picker);
            assert_eq!(
                app.effective_params(0).upscale_model.as_deref(),
                Some("nomosuni_2x")
            );
            assert!(!app.hq_setup.dialog_open_for_test());
            if mode == crate::settings::AiFeatureMode::Light {
                assert!(
                    app.feedback_toasts_for_test
                        .iter()
                        .any(|(message, _)| message.contains("高画質モードで使えます"))
                );
            }
        }
    }

    #[test]
    fn upscale_slot_ring_menu_cycle_and_commit_share_the_selection_table() {
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        let ctx = egui::Context::default();
        let mut app = ring_picker_post_filter_app(false);
        app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
        app.settings.upscale_select_slots[0] = Some(UpscaleSelectSlot {
            name: "写真".into(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 2048,
                at_least: None,
                below: None,
            },
        });
        app.settings.upscale_select_slots[2] = app.settings.upscale_select_slots[0].clone();
        let mut picker = app.build_ring_picker_state(RingShortcutContext::ImageFullscreen);
        picker.upscale_model_key = Some("auto".into());
        let labels = picker_row_value_labels(
            &picker,
            RingPickerRowId::UpscaleModel,
            app.settings.ai_feature_mode,
        );
        assert!(labels[2].contains("選択 1"));
        assert!(labels[3].contains("選択 3"));
        assert_eq!(
            picker_row_value_len(
                &picker,
                RingPickerRowId::UpscaleModel,
                app.settings.ai_feature_mode
            ),
            labels.len()
        );
        app.ring_picker = Some(Box::new(picker));
        app.change_ring_picker_value(&ctx, RingPickerRowId::UpscaleModel, 1);
        assert_eq!(
            app.ring_picker
                .as_ref()
                .unwrap()
                .upscale_model_key
                .as_deref(),
            Some("select:1")
        );
        app.set_ring_picker_row_value_selection(&ctx, RingPickerRowId::UpscaleModel, 3);
        let picker = *app.ring_picker.take().unwrap();
        app.apply_image_picker_state(&ctx, 0, picker);
        assert_eq!(
            app.effective_params(0).upscale_model.as_deref(),
            Some("select:3")
        );
    }

    #[test]
    fn depth_fit_picker_row_rejects_preview_value_list_and_commit() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![GridItem::Image(app.tmp.path().join("depth-fit.jpg"))];
        app.fullscreen_idx = Some(0);
        app.settings.fullscreen_fit_mode = FullscreenFitMode::Page;
        app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
            crate::depth_parallax::DepthViewState::new(app.edit_request_owner_context()),
        ));
        let mut picker = app.build_ring_picker_state(RingShortcutContext::ImageFullscreen);
        picker.row = picker_rows_for_context(picker.context)
            .iter()
            .position(|row| *row == RingPickerRowId::FitMode)
            .unwrap();
        app.ring_picker = Some(Box::new(picker.clone()));
        app.change_ring_picker_value(&ctx, RingPickerRowId::FitMode, 1);
        app.set_ring_picker_row_value_selection(&ctx, RingPickerRowId::FitMode, 1);
        assert!(!app.enter_ring_picker_list_for_current_row(&ctx));
        assert_eq!(
            app.ring_picker.as_ref().unwrap().fit_mode,
            FullscreenFitMode::Page
        );
        picker.fit_mode = FullscreenFitMode::Width;
        picker.dirty_rows.push(RingPickerRowId::FitMode);
        app.preview_image_picker_row(&ctx, 0, &mut picker, RingPickerRowId::FitMode);
        assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Page);
        app.apply_image_picker_state(&ctx, 0, picker);
        assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Page);
    }

    #[test]
    fn page_turn_first_gamepad_navigation_skip_keeps_the_dispatched_id() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        use crate::ui_fullscreen::page_turn_submission_tests::{frame, ready_app};
        use crate::ui_fullscreen::take_page_turn_test_events as take_test_events;
        take_test_events();
        let ctx = egui::Context::default();
        let mut app = ready_app(&ctx, SpreadMode::Single);
        app.settings.page_turn_animation_enabled = true;
        assert!(!app.page_turn_barrier_active());
        let batch = next_pad_operation_batch();
        let accepted = ViewerOperationId::Pad { batch, ordinal: 0 };
        frame(&ctx, |_, ctx| {
            app.page_turn_external_operations(
                ctx,
                &[
                    (accepted, OperationPhase::Press, "gamepad"),
                    (
                        ViewerOperationId::Pad { batch, ordinal: 1 },
                        OperationPhase::Press,
                        "gamepad",
                    ),
                ],
            );
            app.dispatch_gamepad_button_with_operation(
                ctx,
                PadAction {
                    operation_id: PadOperationId { batch, ordinal: 0 },
                    button: PadButton::DPadRight,
                    kind: PadActionKind::Press,
                },
            );
            assert_eq!(app.fullscreen_idx, Some(1));
            assert_eq!(app.gamepad_operation_for_navigation(ctx), None);
        });
        let events = take_test_events();
        assert_eq!(events.len(), 1, "one accepted navigation: {events:?}");
        assert_eq!(events[0].0.operation_id, accepted);
        assert_eq!((events[0].1, events[0].2), ("skip", "superseded_animation"));
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
    }

    #[test]
    fn page_turn_gamepad_neutral_poll_preserves_curl_and_sampled_analog_cancels() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        use crate::ui_fullscreen::page_turn_submission_tests::{frame, ready_app, seed_leaf};
        let ctx = egui::Context::default();
        let mut app = ready_app(&ctx, SpreadMode::Single);
        seed_leaf(&ctx, &mut app);
        frame(&ctx, |_, ctx| {
            app.page_turn_pre_draw(ctx);
            let outcome = app.dispatch_neutral_gamepad_poll_for_test(ctx);
            assert!(outcome.dispatch_allowed);
            assert!(!outcome.dispatched);
            assert!(app.page_turn_barrier_active());
            assert!(!app.page_turn_completion_active());
        });
        frame(&ctx, |_, ctx| {
            // A directional key-up is not a new press either. The sampled
            // batch excludes Release, so dispatch must keep that same rule.
            app.dispatch_gamepad_button_with_operation(
                ctx,
                PadAction {
                    operation_id: PadOperationId {
                        batch: next_pad_operation_batch(),
                        ordinal: 0,
                    },
                    button: PadButton::DPadRight,
                    kind: PadActionKind::Release,
                },
            );
            assert!(app.page_turn_barrier_active());
            assert!(!app.page_turn_completion_active());
        });
        frame(&ctx, |_, ctx| {
            app.page_turn_pre_draw(ctx);
            // An axis can return to neutral during this poll. Its sampled
            // operation still cancels even though the final level cannot move.
            let outcome = app.dispatch_gamepad_poll_for_test(ctx, true);
            assert!(outcome.dispatch_allowed);
            assert!(!outcome.dispatched);
            assert!(app.page_turn_completion_active());
            assert_eq!(app.fullscreen_idx, Some(1));
        });
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
    }

    #[test]
    fn page_turn_gamepad_dispatch_keeps_the_first_consumed_id_and_removes_its_scope() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        use crate::ui_fullscreen::page_turn_submission_tests::{
            adopt_interrupted_target, frame, ready_app, seed_leaf,
        };
        for enabled in [true, false] {
            let ctx = egui::Context::default();
            let mut app = ready_app(&ctx, SpreadMode::Single);
            seed_leaf(&ctx, &mut app);
            if !enabled {
                let style = app.settings.page_turn_animation_style;
                app.adopt_page_turn_animation_settings(false, 600, style);
            }
            let batch = next_pad_operation_batch();
            let actions = [
                PadAction {
                    operation_id: PadOperationId { batch, ordinal: 0 },
                    button: PadButton::DPadRight,
                    kind: PadActionKind::Press,
                },
                PadAction {
                    operation_id: PadOperationId { batch, ordinal: 1 },
                    button: PadButton::DPadLeft,
                    kind: PadActionKind::Press,
                },
            ];
            let first = ViewerOperationId::Pad { batch, ordinal: 0 };
            frame(&ctx, |_, ctx| {
                app.page_turn_external_operations(
                    ctx,
                    &[
                        (first, OperationPhase::Press, "gamepad"),
                        (
                            ViewerOperationId::Pad { batch, ordinal: 1 },
                            OperationPhase::Press,
                            "gamepad",
                        ),
                    ],
                );
                for action in actions {
                    assert!(
                        app.dispatch_gamepad_button_with_operation(ctx, action)
                            .is_none()
                    );
                }
                assert_eq!(
                    app.page_turn_presentation.continuation_operation_for_test(),
                    Some((first, 2))
                );
                assert_eq!(app.fullscreen_idx, Some(1));
                assert_eq!(app.gamepad_operation_for_navigation(ctx), None);
            });
            adopt_interrupted_target(&ctx, &mut app);
            frame(&ctx, |_, ctx| {
                assert!(app.commit_page_turn_continuation(ctx));
            });
            assert_eq!(app.fullscreen_idx, Some(2));
        }
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
    }

    #[derive(Clone, Copy, Debug)]
    enum Route {
        Ring,
        Gesture,
        Back,
        Forward,
        Middle,
        PadRing,
    }

    const ROUTES: [Route; 6] = [
        Route::Ring,
        Route::Gesture,
        Route::Back,
        Route::Forward,
        Route::Middle,
        Route::PadRing,
    ];

    fn action(id: &str) -> RingActionId {
        serde_json::from_value(serde_json::Value::String(id.to_owned())).unwrap()
    }

    fn dispatch(
        app: &mut App,
        ctx: &egui::Context,
        context: RingShortcutContext,
        route: Route,
        action: RingActionId,
    ) {
        let direction = RingDirection::Up;
        app.settings.ring_shortcuts.profile_mut(context).slots[direction.slot_index()] =
            action.clone();
        match route {
            Route::Ring => {
                app.trigger_ring_shortcut_action(ctx, context, direction, "mouse-ring");
            }
            Route::PadRing => {
                let now = Instant::now();
                app.gamepad
                    .state
                    .set_button_down(PadButton::West, true, now);
                app.gamepad.state.mark_west_ring_direction(direction);
                app.gamepad
                    .state
                    .set_button_down(PadButton::West, false, now);
                app.finish_gamepad_west_release(ctx);
            }
            Route::Gesture => {
                let drag_context = match context {
                    RingShortcutContext::Grid => RightDragContext::Grid,
                    RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
                    RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
                };
                app.settings
                    .ring_shortcuts
                    .mouse_gesture_profile_mut(drag_context)
                    .bindings = vec![crate::ring_shortcut::MouseGestureBinding::new(
                    vec![crate::ring_shortcut::MouseGestureDirection::Up],
                    action,
                )];
                app.trigger_mouse_gesture_action(
                    ctx,
                    drag_context,
                    &[crate::ring_shortcut::MouseGestureDirection::Up],
                );
            }
            Route::Back | Route::Forward | Route::Middle => {
                let slot = match route {
                    Route::Back => MouseButtonSlot::Back,
                    Route::Forward => MouseButtonSlot::Forward,
                    _ => MouseButtonSlot::Middle,
                };
                let profile = app
                    .settings
                    .ring_shortcuts
                    .mouse_button_profile_mut(context);
                match slot {
                    MouseButtonSlot::Back => profile.back = action,
                    MouseButtonSlot::Forward => profile.forward = action,
                    MouseButtonSlot::Middle => profile.middle = action,
                }
                app.apply_mouse_button(
                    ctx,
                    slot,
                    match context {
                        RingShortcutContext::Grid => crate::app::ActionSurface::MainWindow,
                        _ => crate::app::ActionSurface::Viewer,
                    },
                    "test-mouse-button",
                );
            }
        }
    }

    #[test]
    fn next_input_organize_routes_open_only_the_existing_picker() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let paths = [
            app.tmp.path().join("first.jpg"),
            app.tmp.path().join("second.jpg"),
        ];
        app.items = paths.iter().cloned().map(GridItem::Image).collect();
        app.visible_indices = vec![1, 0];
        app.selected = Some(0);
        app.checked.extend([0, 1]);
        for details in [false, true] {
            app.settings.grid_view_mode = if details {
                crate::settings::GridViewMode::Details
            } else {
                crate::settings::GridViewMode::Thumbnail
            };
            for route in ROUTES {
                app.file_organize_request = FileOrganizeRequest::Hidden;
                dispatch(
                    &mut app,
                    &ctx,
                    RingShortcutContext::Grid,
                    route,
                    action("grid_organize_files"),
                );
                let FileOrganizeRequest::Selecting(selection) = &app.file_organize_request else {
                    panic!("{route:?} must open the destination picker");
                };
                assert_eq!(selection.sources, vec![paths[1].clone(), paths[0].clone()]);
                assert_eq!(selection.focus, None, "no move/copy operation is selected");
                assert_eq!(app.selected, Some(0));
                assert_eq!(app.checked.len(), 2);
            }
        }
    }

    fn dispatch_fit_cycle(app: &mut App, ctx: &egui::Context, route: Option<Route>) {
        if let Some(route) = route {
            dispatch(
                app,
                ctx,
                RingShortcutContext::ImageFullscreen,
                route,
                action("image_fit_mode_cycle"),
            );
        } else {
            #[cfg(windows)]
            crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 1,
                source_viewport: egui::ViewportId::ROOT,
                virtual_key: 0x30,
                scan_code: 0x0b,
                extended: false,
                pressed: true,
                repeat: false,
                ctrl: false,
                shift: false,
                alt: false,
            }]);
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Num0,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            });
            let _ = app.handle_fs_key_input(ctx, 0, false);
            ctx.end_pass().drop_without_applying_deltas();
            #[cfg(windows)]
            crate::key_input::set_test_frame(Vec::new());
        }
    }

    #[test]
    fn fit_cycle_subset_all_input_routes_use_the_same_owner() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![GridItem::Image(app.tmp.path().join("page.jpg"))];
        app.fullscreen_idx = Some(0);
        app.note_input_surface(crate::app::ActionSurface::Viewer);
        for flow in [
            ReadingFlow::Paged,
            ReadingFlow::Vertical,
            ReadingFlow::Horizontal,
        ] {
            app.reading_flow = flow;
            for (excluded, start, expected) in [
                (
                    vec!["Width", "Height"],
                    FullscreenFitMode::Page,
                    vec![
                        FullscreenFitMode::Original,
                        FullscreenFitMode::SpecifiedScale,
                        FullscreenFitMode::Page,
                    ],
                ),
                (
                    vec!["Width", "Height"],
                    FullscreenFitMode::Width,
                    vec![
                        FullscreenFitMode::Page,
                        FullscreenFitMode::Original,
                        FullscreenFitMode::SpecifiedScale,
                    ],
                ),
                (
                    vec!["Page", "Width", "Height"],
                    FullscreenFitMode::Page,
                    vec![
                        FullscreenFitMode::Original,
                        FullscreenFitMode::SpecifiedScale,
                        FullscreenFitMode::Original,
                    ],
                ),
                (
                    vec!["Page", "Width", "Height"],
                    FullscreenFitMode::Original,
                    vec![
                        FullscreenFitMode::SpecifiedScale,
                        FullscreenFitMode::Original,
                    ],
                ),
                (
                    vec!["Page", "Width", "Height", "SpecifiedScale"],
                    FullscreenFitMode::Page,
                    vec![FullscreenFitMode::Original, FullscreenFitMode::Original],
                ),
                (
                    vec!["Page", "Width", "Height", "SpecifiedScale"],
                    FullscreenFitMode::Original,
                    vec![FullscreenFitMode::Original, FullscreenFitMode::Original],
                ),
            ] {
                for route in ROUTES.into_iter().map(Some).chain(std::iter::once(None)) {
                    let mut saved = serde_json::to_value(&app.settings).unwrap();
                    saved["fullscreen_fit_cycle_excluded"] = serde_json::json!(excluded);
                    *app.settings = serde_json::from_value(saved).unwrap();
                    app.settings.fullscreen_fit_mode = start;
                    for &mode in &expected {
                        dispatch_fit_cycle(&mut app, &ctx, route);
                        assert_eq!(
                            app.settings.fullscreen_fit_mode, mode,
                            "{route:?}, {flow:?}, {excluded:?}"
                        );
                    }
                    // A direct picker choice must remain available even when excluded from cycling.
                    app.set_fullscreen_fit_mode_for_current(&ctx, 0, FullscreenFitMode::Width);
                    assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Width);
                }
            }
        }
    }

    #[test]
    fn next_input_fit_routes_share_the_key_cycle_for_all_reading_flows() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![GridItem::Image(app.tmp.path().join("page.jpg"))];
        app.fullscreen_idx = Some(0);
        app.note_input_surface(crate::app::ActionSurface::Viewer);
        for flow in [
            ReadingFlow::Paged,
            ReadingFlow::Vertical,
            ReadingFlow::Horizontal,
        ] {
            app.reading_flow = flow;
            for route in ROUTES {
                app.settings.fullscreen_fit_mode = FullscreenFitMode::Page;
                for expected in [
                    FullscreenFitMode::Width,
                    FullscreenFitMode::Height,
                    FullscreenFitMode::Original,
                    FullscreenFitMode::SpecifiedScale,
                    FullscreenFitMode::Page,
                ] {
                    dispatch(
                        &mut app,
                        &ctx,
                        RingShortcutContext::ImageFullscreen,
                        route,
                        action("image_fit_mode_cycle"),
                    );
                    assert_eq!(
                        app.settings.fullscreen_fit_mode, expected,
                        "{route:?}, {flow:?}"
                    );
                    assert!(matches!(
                        app.file_organize_request,
                        FileOrganizeRequest::Hidden
                    ));
                }
            }
        }
    }

    #[test]
    fn next_input_fit_routes_preserve_edit_mode_ownership() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![GridItem::Image(app.tmp.path().join("page.jpg"))];
        app.fullscreen_idx = Some(0);
        for enter in [
            |app: &mut App| app.erase_mode = true,
            |app: &mut App| app.conceal_mode = true,
            |app: &mut App| app.local_adjust_mode = true,
            |app: &mut App| app.export_crop_mode = true,
            |app: &mut App| app.text_mode = true,
            |app: &mut App| {
                app.sns_split = Some(crate::sns_split::SnsSplitLayout::centered_max(
                    crate::sns_split::SnsTarget::X,
                    2,
                    [2400, 1600],
                ))
            },
        ] {
            enter(&mut app);
            app.settings.fullscreen_fit_mode = FullscreenFitMode::Page;
            for route in ROUTES {
                dispatch(
                    &mut app,
                    &ctx,
                    RingShortcutContext::ImageFullscreen,
                    route,
                    action("image_fit_mode_cycle"),
                );
                assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Page);
            }
            app.execute_right_drag_command(
                &ctx,
                RightDragCommand::MouseGesture {
                    origin: crate::assigned_route::AssignmentOrigin::Legacy(
                        crate::assigned_route::screen_for_right_drag(RightDragContext::EditMode),
                    ),
                    context: RightDragContext::EditMode,
                    action: action("image_fit_mode_cycle"),
                    pattern_label: "↑".to_owned(),
                    show_result_toast: false,
                },
            )
            .navigation;
            assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Page);
            app.erase_mode = false;
            app.conceal_mode = false;
            app.local_adjust_mode = false;
            app.export_crop_mode = false;
            app.text_mode = false;
            app.sns_split = None;
        }
    }

    #[test]
    fn next_input_fit_routes_support_zip_and_pdf_pages() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        for item in [
            GridItem::ZipImage {
                zip_path: app.tmp.path().join("book.zip"),
                entry_name: "page.jpg".to_owned(),
            },
            GridItem::PdfPage {
                pdf_path: app.tmp.path().join("book.pdf"),
                page_num: 0,
                content_type: None,
            },
        ] {
            app.items = vec![item];
            app.fullscreen_idx = Some(0);
            for route in ROUTES {
                app.settings.fullscreen_fit_mode = FullscreenFitMode::Page;
                app.fs_zoom = 2.0;
                app.fs_pan = egui::vec2(10.0, 20.0);
                dispatch(
                    &mut app,
                    &ctx,
                    RingShortcutContext::ImageFullscreen,
                    route,
                    action("image_fit_mode_cycle"),
                );
                assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Width);
                assert_eq!(app.fs_zoom, 1.0);
                assert_eq!(app.fs_pan, egui::Vec2::ZERO);
                assert_eq!(app.fullscreen_idx, Some(0));
            }
        }
    }

    #[test]
    fn next_input_routes_reject_wrong_context_and_video_audio_fit() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        for item in [
            GridItem::Video(app.tmp.path().join("video.mp4")),
            GridItem::Image(app.tmp.path().join("page.jpg")),
        ] {
            app.items = vec![item];
            app.fullscreen_idx = Some(0);
            app.note_input_surface(crate::app::ActionSurface::Viewer);
            for route in ROUTES {
                let context = app.current_ring_shortcut_context();
                dispatch(
                    &mut app,
                    &ctx,
                    context,
                    route,
                    action("grid_organize_files"),
                );
                assert!(matches!(
                    app.file_organize_request,
                    FileOrganizeRequest::Hidden
                ));
            }
        }
        app.items = vec![GridItem::Video(app.tmp.path().join("video.mp4"))];
        for audio in [false, true] {
            app.video_audio_mode = audio.then_some(0);
            for route in ROUTES {
                app.settings.fullscreen_fit_mode = FullscreenFitMode::Page;
                dispatch(
                    &mut app,
                    &ctx,
                    RingShortcutContext::VideoFullscreen,
                    route,
                    action("image_fit_mode_cycle"),
                );
                assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Page);
                // Even a stale image-context command must never change video fit.
                app.apply_ring_action(
                    &ctx,
                    RingShortcutContext::ImageFullscreen,
                    action("image_fit_mode_cycle"),
                    "test-stale-context",
                )
                .navigation;
                assert_eq!(app.settings.fullscreen_fit_mode, FullscreenFitMode::Page);
            }
        }
    }
}

#[cfg(test)]
mod physical_boundary_tests {
    use super::*;

    #[test]
    fn egui037_continuation_gamepad_real_logic_keeps_order_without_advancing_a_ui_frame() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut integration = eframe::HeadlessEpiIntegration::new(ctx.clone());
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        for event in [
            PadEvent::ButtonPressed(PadButton::South),
            PadEvent::ButtonReleased(PadButton::South),
            PadEvent::Disconnected,
            PadEvent::ButtonPressed(PadButton::DPadRight),
            PadEvent::AxisChanged(PadAxis::LeftX, 0.9),
        ] {
            app.gamepad.push_for_test(event);
            integration.update_logic_only(&mut app.app, egui::RawInput::default());
            assert_eq!(ctx.cumulative_frame_nr(), 0);
        }
        let batch = app.sample_gamepad_input(&ctx);
        assert!(matches!(
            batch.events.as_slice(),
            [
                PadBatchEvent::Action(PadAction {
                    button: PadButton::South,
                    kind: PadActionKind::Press,
                    ..
                }),
                PadBatchEvent::Action(PadAction {
                    button: PadButton::South,
                    kind: PadActionKind::Release,
                    ..
                }),
                PadBatchEvent::SessionEnded,
                PadBatchEvent::Action(PadAction {
                    button: PadButton::DPadRight,
                    kind: PadActionKind::Press,
                    ..
                }),
                PadBatchEvent::AxesChanged(_),
            ]
        ));
        assert!(app.gamepad.state.button_down(PadButton::DPadRight));
        assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
        assert!(app.gamepad.take_pending().events.is_empty());
    }

    #[test]
    fn gamepad_y_press_release_press_across_logic_keeps_the_old_modifier_use() {
        for tracking in [false, true] {
            let _foreground = crate::test_native_focus::scoped(1, 1, true);
            let ctx = egui::Context::default();
            let mut integration = eframe::HeadlessEpiIntegration::new(ctx.clone());
            let mut app = crate::app::setup_app_for_test();
            app.settings.gamepad_enabled = true;
            app.settings.page_turn_animation_enabled = tracking;
            app.settings.folder_tree_pane_visible = false;
            for event in [
                PadEvent::ButtonPressed(PadButton::North),
                PadEvent::ButtonPressed(PadButton::DPadRight),
                PadEvent::ButtonReleased(PadButton::DPadRight),
            ] {
                app.gamepad.push_for_test(event);
                integration.update_logic_only(&mut app.app, Default::default());
            }
            assert_eq!(ctx.cumulative_frame_nr(), 0);
            let batch = app.sample_gamepad_input(&ctx);
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
            app.finish_folder_pane_presentation(&ctx, true);
            assert!(app.gamepad.state.y_modifier_used());
            for event in [
                PadEvent::ButtonReleased(PadButton::North),
                PadEvent::ButtonPressed(PadButton::North),
            ] {
                app.gamepad.push_for_test(event);
                integration.update_logic_only(&mut app.app, Default::default());
            }
            let batch = app.sample_gamepad_input(&ctx);
            assert_eq!(batch.actions_for_test().len(), 2);
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
            app.finish_folder_pane_presentation(&ctx, true);
            assert!(
                !app.settings.folder_tree_pane_visible,
                "old modifier release cannot become a tap"
            );
            assert!(app.gamepad.state.delivered_button_down(PadButton::North));
            assert!(
                !app.gamepad.state.y_modifier_used(),
                "the new press starts its own semantic hold"
            );
            app.gamepad
                .push_for_test(PadEvent::ButtonReleased(PadButton::North));
            integration.update_logic_only(&mut app.app, Default::default());
            let batch = app.sample_gamepad_input(&ctx);
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
            app.finish_folder_pane_presentation(&ctx, true);
            assert!(
                app.settings.folder_tree_pane_visible,
                "the new hold still has its own tap"
            );
        }
    }

    #[test]
    fn gamepad_west_press_release_press_uses_axis_at_the_release_boundary() {
        for tracking in [false, true] {
            let _foreground = crate::test_native_focus::scoped(1, 1, true);
            let ctx = egui::Context::default();
            let mut integration = eframe::HeadlessEpiIntegration::new(ctx.clone());
            let mut app = crate::app::setup_app_for_test();
            app.settings.gamepad_enabled = true;
            app.settings.page_turn_animation_enabled = tracking;
            app.items = vec![GridItem::Image(app.tmp.path().join("west-boundary.jpg"))];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            for event in [
                PadEvent::ButtonPressed(PadButton::West),
                PadEvent::ButtonReleased(PadButton::West),
                PadEvent::AxisChanged(PadAxis::LeftX, 0.9),
                PadEvent::ButtonPressed(PadButton::West),
            ] {
                app.gamepad.push_for_test(event);
                integration.update_logic_only(&mut app.app, Default::default());
            }
            let batch = app.sample_gamepad_input(&ctx);
            assert!(matches!(
                batch.events.as_slice(),
                [
                    PadBatchEvent::Action(_),
                    PadBatchEvent::Action(_),
                    PadBatchEvent::AxesChanged(_),
                    PadBatchEvent::Action(_)
                ]
            ));
            // Isolate the ordered discrete edges from the next continuous
            // picker step. That step intentionally edits a value and disarms
            // X-close; its timer must not obscure the release-boundary check.
            assert!(
                app.gamepad
                    .state
                    .left_stick_step_due(true, batch.now, STICK_STEP_INTERVAL,)
            );
            let continuous_tick = batch.now + STICK_STEP_INTERVAL;
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
            assert!(
                app.ring_picker
                    .as_ref()
                    .is_some_and(|picker| picker.x_close_armed),
                "the first neutral tap opens the picker; the new press arms its close"
            );
            assert!(app.gamepad.state.button_down(PadButton::West));
            assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
            assert_eq!(app.gamepad.state.delivered_axis(PadAxis::LeftX), 0.9);
            let mut next = GamepadFrameBatch::empty_for_test();
            next.now = continuous_tick;
            next.analog_operation = true;
            let continuous = app.dispatch_gamepad_batch_with_admission(&ctx, next, |_, _| true);
            assert!(continuous.dispatched);
            assert!(
                app.ring_picker
                    .as_ref()
                    .is_some_and(|picker| !picker.x_close_armed),
                "the same held axis edits the picker and disarms X-close at its next scheduled tick"
            );
            assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
        }
    }

    #[test]
    fn gamepad_west_delivered_direction_survives_release_and_new_physical_press() {
        for tracking in [false, true] {
            let _foreground = crate::test_native_focus::scoped(1, 1, true);
            let ctx = egui::Context::default();
            let mut integration = eframe::HeadlessEpiIntegration::new(ctx.clone());
            let mut app = crate::app::setup_app_for_test();
            app.settings.gamepad_enabled = true;
            app.settings.page_turn_animation_enabled = tracking;
            app.settings.ring_shortcuts.grid = crate::ring_shortcut::RingShortcutProfile::default();
            app.items = vec![GridItem::Image(app.tmp.path().join("west-delivered.jpg"))];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            for event in [
                PadEvent::ButtonPressed(PadButton::West),
                PadEvent::ButtonPressed(PadButton::DPadRight),
                PadEvent::ButtonReleased(PadButton::DPadRight),
            ] {
                app.gamepad.push_for_test(event);
                integration.update_logic_only(&mut app.app, Default::default());
            }
            let batch = app.sample_gamepad_input(&ctx);
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
            assert_eq!(
                app.gamepad.state.west_ring_direction(),
                Some(RingDirection::Right)
            );
            for event in [
                PadEvent::ButtonReleased(PadButton::West),
                PadEvent::ButtonPressed(PadButton::West),
            ] {
                app.gamepad.push_for_test(event);
                integration.update_logic_only(&mut app.app, Default::default());
            }
            assert_eq!(
                app.gamepad.state.west_ring_direction(),
                Some(RingDirection::Right),
                "intake cannot reset the delivered old hold"
            );
            let batch = app.sample_gamepad_input(&ctx);
            assert_eq!(batch.actions_for_test().len(), 2);
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
            assert!(
                app.ring_picker.is_none(),
                "the old ring release must not turn into a picker tap"
            );
            assert!(app.gamepad.state.west_ring_active());
            assert_eq!(
                app.gamepad.state.west_ring_direction(),
                None,
                "the new delivered hold has its own direction"
            );
        }
    }

    #[test]
    fn gamepad_logic_ingress_during_replay_waits_for_the_next_fresh_ui_batch() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.settings.page_turn_animation_enabled = true;
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
        let mut first_id = None;
        let mut passes = 0;
        ctx.run_pass(Default::default(), |ctx| {
            // EpiIntegration runs logic before UI on every discarded pass too.
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            passes += 1;
            let actions = batch.actions_for_test();
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0].kind, PadActionKind::Press);
            if ctx.current_pass_index() == 0 {
                first_id = Some(actions[0].operation_id);
                app.gamepad
                    .push_for_test(PadEvent::ButtonReleased(PadButton::DPadRight));
                app.gamepad.push_for_test(PadEvent::Disconnected);
                ctx.request_discard("new physical terminal during gamepad replay");
            } else {
                assert_eq!(batch.delivery, PadBatchDelivery::Replay);
                assert_eq!(Some(actions[0].operation_id), first_id);
                assert!(!app.gamepad.state.button_down(PadButton::DPadRight));
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
        ctx.run_pass(Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            assert_eq!(batch.delivery, PadBatchDelivery::Fresh);
            assert_eq!(batch.actions_for_test().len(), 1);
            assert_eq!(batch.actions_for_test()[0].kind, PadActionKind::Release);
            assert!(matches!(
                batch.events.as_slice(),
                [PadBatchEvent::Action(_), PadBatchEvent::SessionEnded]
            ));
            assert_ne!(Some(batch.actions_for_test()[0].operation_id), first_id);
            app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| false);
        })
        .drop_without_applying_deltas();
        assert!(app.gamepad.take_pending().events.is_empty());
    }

    #[test]
    #[cfg(windows)]
    fn gamepad_retired_picker_terminal_keeps_new_physical_repeat_axis_and_one_undo() {
        for suppressed_release in [false, true] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let _foreground = crate::test_native_focus::scoped(1, 1, true);
            let ctx = egui::Context::default();
            let mut integration = eframe::HeadlessEpiIntegration::new(ctx.clone());
            let mut app = crate::app::setup_app_for_test();
            app.settings.gamepad_enabled = true;
            app.gamepad
                .push_for_test(PadEvent::ButtonPressed(PadButton::West));
            integration.update_logic_only(&mut app.app, Default::default());
            let batch = app.sample_gamepad_input(&ctx);
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);

            let path = app.tmp.path().join("retired-picker.jpg");
            app.items = vec![GridItem::Image(path)];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            let key = app.rating_path_key(0).unwrap();
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&key, 1, None)
                .unwrap();
            app.rating_cache.insert(0, 1);
            let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
            picker.dirty_rows.push(RingPickerRowId::ItemRating);
            picker.item_rating = 4;
            picker.x_close_armed = true;
            app.ring_picker = Some(Box::new(picker.clone()));
            app.preview_picker_item_rating(&picker, 4);
            let generation = app.rating_session_write_generation;
            let retired = app.stash_mounted_and_start_fresh("test_gamepad_picker_park");
            assert_eq!(retired, picker.owner);
            app.retire_context(retired, "test_gamepad_picker_retire", |_| ())
                .unwrap();
            assert!(
                app.ring_picker.is_some(),
                "passive retirement retains the terminal recipe"
            );
            assert_eq!(app.meta_undo.undo_len(), 0);

            if suppressed_release {
                app.gamepad
                    .push_receipt_for_test(PadEvent::ButtonReleased(PadButton::West), None);
            } else {
                app.gamepad.push_for_test(PadEvent::Disconnected);
            }
            integration.update_logic_only(&mut app.app, Default::default());
            for event in [
                PadEvent::ButtonPressed(PadButton::DPadRight),
                PadEvent::AxisChanged(PadAxis::LeftX, 0.9),
            ] {
                app.gamepad.push_for_test(event);
                integration.update_logic_only(&mut app.app, Default::default());
            }
            assert_eq!(ctx.cumulative_frame_nr(), 0);
            let batch = app.sample_gamepad_input(&ctx);
            assert_eq!(batch.delivery, PadBatchDelivery::Fresh);
            assert!(matches!(
                batch.events.last(),
                Some(PadBatchEvent::AxesChanged(_))
            ));
            if suppressed_release {
                assert!(matches!(
                    batch.events.first(),
                    Some(PadBatchEvent::Action(PadAction {
                        kind: PadActionKind::SuppressedRelease,
                        ..
                    }))
                ));
            } else {
                assert!(matches!(
                    batch.events.first(),
                    Some(PadBatchEvent::SessionEnded)
                ));
            }
            app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
            assert!(app.ring_picker.is_none());
            assert!(app.gamepad.state.button_down(PadButton::DPadRight));
            assert!(
                app.gamepad
                    .state
                    .delivered_button_down(PadButton::DPadRight)
            );
            assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
            assert_eq!(app.gamepad.state.delivered_axis(PadAxis::LeftX), 0.9);
            assert!(!app.gamepad.state.directional_neutral_required());
            assert!(
                app.gamepad.state.due_button_repeat(
                    PadButton::DPadRight,
                    Instant::now() + Duration::from_secs(1),
                    Duration::from_millis(70),
                ),
                "the old owner's terminal cannot remove the new physical repeat schedule"
            );
            assert_eq!(app.meta_undo.undo_len(), 1);
            assert_eq!(app.rating_session_write_generation, generation);
            let empty = app.sample_gamepad_input(&ctx);
            app.dispatch_gamepad_batch_with_admission(&ctx, empty, |_, _| false);
            assert_eq!(app.meta_undo.undo_len(), 1);
            assert_eq!(app.rating_session_write_generation, generation);
        }
    }

    #[test]
    fn gamepad_multiple_logic_terminals_commit_preview_once_without_cancelling_new_input() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        let path = app.tmp.path().join("logic-preview.jpg");
        app.items = vec![GridItem::Image(path)];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        let key = app.rating_path_key(0).unwrap();
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&key, 1, None)
            .unwrap();
        app.rating_cache.insert(0, 1);
        let mut picker = app.build_ring_picker_state(RingShortcutContext::Grid);
        picker.dirty_rows.push(RingPickerRowId::ItemRating);
        picker.item_rating = 4;
        app.ring_picker = Some(Box::new(picker.clone()));
        app.preview_picker_item_rating(&picker, 4);
        let generation = app.rating_session_write_generation;
        let now = Instant::now();
        for event in [
            PadEvent::Disconnected,
            PadEvent::Connected,
            PadEvent::ButtonPressed(PadButton::DPadRight),
            PadEvent::AxisChanged(PadAxis::LeftX, 0.9),
        ] {
            app.gamepad.push_for_test(event);
            app.drain_gamepad_physical_input(&ctx, now);
        }
        assert_eq!(ctx.cumulative_frame_nr(), 0);
        assert!(
            app.ring_picker.is_some(),
            "logic cannot commit a mounted owner"
        );
        app.settings.page_turn_animation_enabled = true;
        let mut passes = 0;
        ctx.run_pass(Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            assert!(matches!(
                batch.events.first(),
                Some(PadBatchEvent::SessionEnded)
            ));
            assert_eq!(
                batch.delivery,
                if passes == 0 {
                    PadBatchDelivery::Fresh
                } else {
                    PadBatchDelivery::Replay
                }
            );
            app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true);
            assert_eq!(
                app.meta_undo.undo_len(),
                1,
                "meaningful terminal is delivered once even when UI is discarded"
            );
            passes += 1;
            if ctx.current_pass_index() == 0 {
                ctx.request_discard("terminal preview commit replay");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
        assert!(app.ring_picker.is_none());
        assert_eq!(app.rating_session_write_generation, generation);
        assert_eq!(app.meta_undo.undo_len(), 1);
        assert!(app.gamepad.state.button_down(PadButton::DPadRight));
        assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
        assert!(!app.gamepad.state.directional_neutral_required());
        let empty = app.sample_gamepad_input(&ctx);
        app.dispatch_gamepad_batch_with_admission(&ctx, empty, |_, _| false);
        assert_eq!(app.meta_undo.undo_len(), 1);
        assert_eq!(app.rating_session_write_generation, generation);
        assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
    }

    #[test]
    fn gamepad_ui_take_preserves_split_drain_edges_without_another_poll() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        let now = Instant::now();
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::South));
        app.drain_gamepad_physical_input(&ctx, now);
        app.gamepad
            .push_for_test(PadEvent::ButtonReleased(PadButton::South));
        app.drain_gamepad_physical_input(&ctx, now);
        let physical = app.gamepad.take_pending();
        // Input arriving after take belongs to the next explicit physical drain.
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::East));
        assert!(!app.gamepad.state.button_down(PadButton::East));
        let batch = app.gamepad_batch_from_physical_input(&ctx, physical, true, now, 42, true);
        assert!(
            !app.gamepad.state.button_down(PadButton::East),
            "UI batch construction must leave queued input untouched"
        );
        assert_eq!(batch.actions_for_test().len(), 2);
        assert_eq!(batch.actions_for_test()[0].kind, PadActionKind::Press);
        assert_eq!(batch.actions_for_test()[1].kind, PadActionKind::Release);
        assert_eq!(
            batch.actions_for_test()[0].operation_id,
            PadOperationId {
                batch: 42,
                ordinal: 0
            }
        );
        assert_eq!(
            batch.actions_for_test()[1].operation_id,
            PadOperationId {
                batch: 42,
                ordinal: 1
            }
        );
        assert!(!app.gamepad.state.button_down(PadButton::South));
        assert!(app.gamepad.take_pending().events.is_empty());

        app.drain_gamepad_physical_input(&ctx, now);
        assert!(app.gamepad.state.button_down(PadButton::East));
        let physical = app.gamepad.take_pending();
        assert_eq!(
            physical.events,
            [PadPhysicalEvent::ButtonPressed(PadButton::East)]
        );
        let next = app.gamepad_batch_from_physical_input(&ctx, physical, true, now, 43, true);
        assert_eq!(next.actions_for_test().len(), 1);
        assert_eq!(next.actions_for_test()[0].button, PadButton::East);
        assert_eq!(next.actions_for_test()[0].kind, PadActionKind::Press);
        assert!(next.saw_input_event);
        assert!(app.gamepad.take_pending().events.is_empty());
    }

    #[test]
    fn gamepad_disconnect_overlay_cleanup_keeps_later_press_in_same_drain() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.gamepad_favorite_picker = Some(GamepadFavoritePickerState {
            owner: app.favorite_picker_owner_for_surface(if app.fullscreen_idx.is_some() {
                crate::app::ActionSurface::Viewer
            } else {
                crate::app::ActionSurface::MainWindow
            }),
            tab: GamepadFavoritePickerTab::Favorites,
            favorites: GamepadListCursor::new(0),
            smart_folders: GamepadListCursor::new(0),
        });
        for event in [
            PadEvent::ButtonPressed(PadButton::West),
            PadEvent::Disconnected,
            PadEvent::ButtonPressed(PadButton::DPadRight),
        ] {
            app.gamepad.push_for_test(event);
        }
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(batch.session_ended_for_test());
        assert!(batch.saw_input_event);
        assert_eq!(batch.actions_for_test().len(), 2);
        assert!(app.gamepad_favorite_picker.is_some());
        app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| false);
        assert!(app.gamepad_favorite_picker.is_none());
        assert!(!app.gamepad.state.button_down(PadButton::West));
        assert!(app.gamepad.state.button_down(PadButton::DPadRight));
    }

    #[test]
    fn gamepad_disabled_ui_discards_handoff_actions_without_tracking_cache() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.gamepad_enabled = true;
        app.settings.page_turn_animation_enabled = true;
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::South));
        app.drain_gamepad_physical_input(&ctx, Instant::now());
        app.settings.gamepad_enabled = false;
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(batch.actions_for_test().is_empty());
        assert!(!batch.saw_input_event);
        assert!(!batch.analog_operation);
        assert!(batch.session_ended_for_test());
        assert!(
            ctx.data(|data| data
                .get_temp::<SampledPadTransaction>(egui::Id::unique("gamepad_operation_ingress")))
                .is_none()
        );
        assert!(app.gamepad.take_pending().events.is_empty());
    }

    #[test]
    fn gamepad_blocked_dispatch_keeps_held_axis_for_admitted_resume() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("pad-axis.jpg");
        app.items = vec![GridItem::Image(path)];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.settings.gamepad_enabled = true;
        app.gamepad
            .push_for_test(PadEvent::AxisChanged(PadAxis::LeftX, 0.9));
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        let blocked = app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| false);
        assert!(!blocked.dispatch_allowed);
        assert!(!blocked.dispatched);
        assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
        assert!(!app.gamepad.state.directional_neutral_required());

        // No new axis event or neutral crossing is required after admission resumes.
        let batch = app.sample_gamepad_input_with_logic_for_test(&ctx);
        assert!(!batch.saw_input_event);
        let resumed = app.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
        assert!(resumed.dispatch_allowed);
        assert!(resumed.dispatched);
        assert_eq!(app.gamepad.state.axis(PadAxis::LeftX), 0.9);
    }

    #[cfg(windows)]
    #[test]
    fn d3_forked_mounted_gamepad_adopts_its_own_result_before_first_lookup() {
        let _foreground = crate::test_native_focus::scoped(1, 1, true);
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
            &ctx,
            crate::settings::SpreadMode::Single,
        );
        let main_key = crate::app::final_prepare_tests::queued_final(&mut app, 0);
        let fork = app.fork_materialized_still_context(std::path::Path::new("C:/page-turn"), 0);
        app.with_viewer_context(fork, |owner| {
            assert!(
                owner.final_effect_pending.is_empty(),
                "fork must not share receiver/cancel ownership"
            );
            owner.reading_direction = crate::settings::ReadingDirection::Ltr;
            owner.settings.gamepad_enabled = true;
            let key = crate::app::final_prepare_tests::queued_final(owner, 1);
            owner
                .gamepad
                .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
            let batch = owner.sample_gamepad_input_with_logic_for_test(&ctx);
            crate::app::final_prepare_tests::expect_adopted_before_lookup(key, || {
                let outcome = owner.dispatch_gamepad_batch_with_admission(&ctx, batch, |_, _| true);
                assert!(outcome.dispatched);
            });
            assert_eq!(owner.fullscreen_idx, Some(1));
        })
        .unwrap();
        assert!(app.final_effect_pending.contains_key(&main_key));
        assert!(app.final_composite_cache.get(&main_key).is_none());
    }
}
#[cfg(test)]
#[path = "spread_step_input_tests.rs"]
mod spread_step_input_tests;

#[cfg(test)]
mod script_slot_assignment_stage_tests {
    use super::*;

    fn install_script(app: &mut App, operation: &str) {
        app.settings.operation_script_enabled = true;
        app.operation_script.state = crate::operation_script::OperationScriptState::Ready(Box::new(
            crate::operation_script::CompiledOperationScript::compile(&format!(
                "fn slots() {{ [#{{slot:1,label:\"test\",run:\"run\"}}] }} fn run(s) {{ [\"{operation}\"] }}"
            )).unwrap(),
        ));
    }

    #[cfg(windows)]
    fn media_script_app(music: bool) -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let path = std::path::PathBuf::from(if music {
            r"C:\script-ring\audio.mp3"
        } else {
            r"C:\script-ring\video.mp4"
        });
        app.items = vec![if music {
            crate::grid_item::GridItem::Audio(path.clone())
        } else {
            crate::grid_item::GridItem::Video(path.clone())
        }];
        app.visible_indices = vec![0];
        app.current_folder = Some(r"C:\script-ring".into());
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        app.video_session_muted = false;
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                ),
                load_seq: 0,
            },
        );
        install_script(&mut app, "VideoMute");
        app
    }

    #[cfg(windows)]
    #[test]
    fn script_native_media_mouse_runs_once_and_returns_no_draw_request() {
        let ctx = egui::Context::default();
        for slot in [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ] {
            let mut app = media_script_app(false);
            let profile = &mut app.settings.ring_shortcuts.mouse_buttons_video;
            match slot {
                MouseButtonSlot::Back => profile.back = RingActionId::ScriptSlot1,
                MouseButtonSlot::Forward => profile.forward = RingActionId::ScriptSlot1,
                MouseButtonSlot::Middle => profile.middle = RingActionId::ScriptSlot1,
            }
            for repeat in [false, true] {
                let result = app.dispatch_mouse_button_with_repeat(
                    &ctx,
                    slot,
                    crate::app::ActionSurface::Viewer,
                    "script-native-mouse-test",
                    repeat,
                );
                assert!(result.navigation.is_none());
                assert!(result.script_slot.is_none());
                assert_eq!(
                    result.dispatched_action,
                    (!repeat).then_some(RingActionId::ScriptSlot1)
                );
                assert!(
                    app.video_session_muted,
                    "initial runs once, repeat does not toggle again"
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn script_media_ring_native_completes_and_music_keeps_draw_ownership() {
        let ctx = egui::Context::default();
        for music in [false, true] {
            for gesture in [false, true] {
                let mut app = media_script_app(music);
                let command = if gesture {
                    RightDragCommand::MouseGesture {
                        origin: crate::assigned_route::AssignmentOrigin::Legacy(
                            crate::assigned_route::screen_for_right_drag(
                                RightDragContext::VideoFullscreen,
                            ),
                        ),
                        context: RightDragContext::VideoFullscreen,
                        action: RingActionId::ScriptSlot1,
                        pattern_label: "→".into(),
                        show_result_toast: false,
                    }
                } else {
                    RightDragCommand::RingShortcut {
                        origin: crate::assigned_route::AssignmentOrigin::Legacy(
                            crate::assigned_route::screen_for_context(
                                RingShortcutContext::VideoFullscreen,
                            ),
                        ),
                        context: RingShortcutContext::VideoFullscreen,
                        action: RingActionId::ScriptSlot1,
                        direction: RingDirection::Up,
                        source: "script-media-ring-test",
                    }
                };
                let (nav, slot) =
                    app.execute_right_drag_command_for_fullscreen_render(&ctx, command);
                assert!(nav.navigation.is_none());
                assert_eq!(
                    slot.map(|request| request.slot),
                    music.then_some(crate::ui_fullscreen::FsScriptInput::Script(1))
                );
                assert_eq!(app.video_session_muted, !music);
                if music {
                    app.apply_ring_action_before_fullscreen_render(
                        &ctx,
                        RingShortcutContext::VideoFullscreen,
                        RingActionId::ScriptSlot1,
                        "script-music-pre-render-test",
                    )
                    .navigation;
                    assert!(app.video_session_muted);
                }
            }
        }
    }

    #[test]
    fn browser_mouse_grid_script_assignment_rejects_only_repeat_press() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.items = (0..3)
            .map(|i| crate::grid_item::GridItem::Image(format!("C:/browser-repeat/{i}.png").into()))
            .collect();
        app.visible_indices = vec![0, 1, 2];
        app.current_folder = Some("C:/browser-repeat".into());
        install_script(&mut app, "GridMoveLast");
        app.settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::ScriptSlot1;
        app.settings.ring_shortcuts.mouse_buttons_grid.forward = RingActionId::ScriptSlot1;

        for slot in [MouseButtonSlot::Back, MouseButtonSlot::Forward] {
            for repeat in [true, false, true] {
                app.selected = Some(1);
                let result = app.dispatch_mouse_button_with_repeat(
                    &ctx,
                    slot,
                    crate::app::ActionSurface::MainWindow,
                    "browser-grid-script-repeat-test",
                    repeat,
                );
                assert!(result.navigation.is_none());
                assert_eq!(
                    result.dispatched_action,
                    (!repeat).then_some(RingActionId::ScriptSlot1)
                );
                assert_eq!(app.selected, Some(if repeat { 1 } else { 2 }));
            }
        }
        app.selected = Some(1);
        app.apply_ring_action(
            &ctx,
            RingShortcutContext::Grid,
            RingActionId::ScriptSlot1,
            "browser-grid-script-ring-test",
        )
        .navigation;
        assert_eq!(app.selected, Some(2), "ring input remains an initial press");
    }

    #[test]
    fn browser_mouse_grid_normal_assignment_keeps_repeat_navigation() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::OpenLocationDriveList;
        app.settings.ring_shortcuts.mouse_buttons_grid.forward =
            RingActionId::OpenLocationDriveList;
        for forward in [false, true] {
            for repeat in [false, true] {
                let nav = app.apply_mouse_back_forward_button_with_repeat(
                    &ctx,
                    forward,
                    crate::app::ActionSurface::MainWindow,
                    "browser-grid-normal-repeat-test",
                    repeat,
                );
                assert!(matches!(
                    nav,
                    Some(AddressBarNav::LocationJump(
                        crate::ui_main::LocationJumpTarget::DriveList
                    ))
                ));
            }
        }
    }

    #[test]
    fn browser_mouse_fullscreen_script_repeat_does_not_return_a_request() {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
            &ctx,
            crate::settings::SpreadMode::Single,
        );
        install_script(&mut app, "FsClose");
        app.settings.ring_shortcuts.mouse_buttons_image.back = RingActionId::ScriptSlot1;
        app.settings.ring_shortcuts.mouse_buttons_image.forward = RingActionId::ScriptSlot1;
        for slot in [MouseButtonSlot::Back, MouseButtonSlot::Forward] {
            for repeat in [true, false] {
                let result = app.dispatch_mouse_button_with_repeat(
                    &ctx,
                    slot,
                    crate::app::ActionSurface::Viewer,
                    "browser-image-script-repeat-test",
                    repeat,
                );
                assert_eq!(
                    result.script_slot.as_ref().map(|request| request.slot),
                    (!repeat).then_some(crate::ui_fullscreen::FsScriptInput::Script(1))
                );
                assert_eq!(
                    result.dispatched_action,
                    (!repeat).then_some(RingActionId::ScriptSlot1)
                );
                assert_eq!(app.fullscreen_idx, Some(0));
            }
        }
    }

    #[test]
    fn script_image_ring_draw_owned_path_does_not_execute_but_pre_render_finishes_close() {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
            &ctx,
            crate::settings::SpreadMode::Single,
        );
        install_script(&mut app, "FsClose");
        let original = app.fullscreen_idx;
        assert!(original.is_some());
        assert!(
            app.apply_ring_action(
                &ctx,
                RingShortcutContext::ImageFullscreen,
                RingActionId::ScriptSlot1,
                "script-draw-owned-test"
            )
            .navigation
            .is_none()
        );
        assert_eq!(
            app.fullscreen_idx, original,
            "stage 2b must own the draw request"
        );
        assert!(
            app.apply_ring_action_before_fullscreen_render(
                &ctx,
                RingShortcutContext::ImageFullscreen,
                RingActionId::ScriptSlot1,
                "script-before-render-test"
            )
            .navigation
            .is_none()
        );
        assert_eq!(app.fullscreen_idx, None);
    }

    #[test]
    fn script_image_gamepad_ring_uses_the_pre_render_finisher() {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
            &ctx,
            crate::settings::SpreadMode::Single,
        );
        install_script(&mut app, "FsClose");
        app.note_input_surface(crate::app::ActionSurface::Viewer);
        app.settings
            .ring_shortcuts
            .profile_mut(RingShortcutContext::ImageFullscreen)
            .slots[RingDirection::Up.slot_index()] = RingActionId::ScriptSlot1;
        assert!(
            app.trigger_gamepad_ring_action_for_test(&ctx, RingDirection::Up)
                .is_none()
        );
        assert_eq!(app.fullscreen_idx, None);
    }

    #[cfg(windows)]
    #[test]
    fn script_linked_gamepad_ring_keeps_viewer_and_main_list_destinations_separate() {
        let _serial = crate::key_input::lock_test_input();
        for surface in [
            crate::app::ActionSurface::Viewer,
            crate::app::ActionSurface::MainWindow,
        ] {
            let ctx = egui::Context::default();
            let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
                &ctx,
                crate::settings::SpreadMode::Single,
            );
            app.settings.page_turn_animation_enabled = false;
            app.toggle_detached_viewer_mode();
            app.mark_active_detached_viewport_rendered(&ctx);
            assert_eq!(
                app.script_viewer_placement(),
                crate::app::operation_script_runtime::ScriptViewerPlacement::LinkedDetachedAtRest
            );
            app.settings.operation_script_enabled = true;
            app.operation_script.state = crate::operation_script::OperationScriptState::Ready(Box::new(
                crate::operation_script::CompiledOperationScript::compile(
                    r#"fn slots() { [#{slot:1,label:"pad",run:"entry"}] }
                    fn entry(s) { if s.context == "fs_image" { ["FsPageNext"] } else { ["GridToggleDetailsView"] } }"#
                ).unwrap(),
            ));
            for context in [
                RingShortcutContext::ImageFullscreen,
                RingShortcutContext::Grid,
            ] {
                app.settings.ring_shortcuts.profile_mut(context).slots
                    [RingDirection::Up.slot_index()] = RingActionId::ScriptSlot1;
            }
            app.note_input_surface(surface);
            let grid_mode = app.settings.grid_view_mode;
            let sibling = app.page_turn_destination();
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                assert!(
                    app.trigger_gamepad_ring_action_for_test(ctx, RingDirection::Up)
                        .is_none()
                );
            })
            .drop_without_applying_deltas();
            assert_eq!(
                app.fullscreen_idx,
                Some(if surface == crate::app::ActionSurface::Viewer {
                    1
                } else {
                    0
                })
            );
            assert_eq!(
                app.settings.grid_view_mode != grid_mode,
                surface == crate::app::ActionSurface::MainWindow
            );
            assert_eq!(app.page_turn_destination(), sibling);
            crate::key_input::clear_test_frame();
        }
    }

    #[cfg(windows)]
    #[test]
    fn script_linked_pre_render_close_notice_is_published_on_returned_list() {
        let _serial = crate::key_input::lock_test_input();
        for operation in ["FsClose", "FsBackToList"] {
            let ctx = egui::Context::default();
            let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
                &ctx,
                crate::settings::SpreadMode::Single,
            );
            app.settings.page_turn_animation_enabled = false;
            app.toggle_detached_viewer_mode();
            app.mark_active_detached_viewport_rendered(&ctx);
            app.settings.operation_script_enabled = true;
            app.operation_script.state = crate::operation_script::OperationScriptState::Ready(Box::new(
                crate::operation_script::CompiledOperationScript::compile(&format!(
                    r#"fn slots() {{ [#{{slot:1,label:"pad",run:"entry"}}] }} fn entry(s) {{ #{{run:["{operation}"],notice:"pad returned"}} }}"#
                )).unwrap(),
            ));
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                assert!(
                    app.apply_ring_action_before_fullscreen_render(
                        ctx,
                        RingShortcutContext::ImageFullscreen,
                        RingActionId::ScriptSlot1,
                        "script-linked-close-test"
                    )
                    .navigation
                    .is_none()
                );
            })
            .drop_without_applying_deltas();
            assert_eq!(app.fullscreen_idx, None);
            assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "pad returned");
            assert_eq!(
                app.fs_feedback_toast_surface,
                Some(crate::app::ActionSurface::MainWindow)
            );
            crate::key_input::clear_test_frame();
        }
    }

    #[test]
    fn script_image_mouse_dispatch_returns_slot_without_running_it() {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
            &ctx,
            crate::settings::SpreadMode::Single,
        );
        install_script(&mut app, "FsClose");
        app.settings
            .ring_shortcuts
            .mouse_button_profile_mut(RingShortcutContext::ImageFullscreen)
            .back = RingActionId::ScriptSlot1;
        let result = app.dispatch_mouse_button(
            &ctx,
            MouseButtonSlot::Back,
            crate::app::ActionSurface::Viewer,
            "script-image-mouse-request-test",
        );
        assert!(result.navigation.is_none());
        assert_eq!(
            result.script_slot.as_ref().map(|request| request.slot),
            Some(crate::ui_fullscreen::FsScriptInput::Script(1))
        );
        assert_eq!(result.dispatched_action, Some(RingActionId::ScriptSlot1));
        assert_eq!(app.fullscreen_idx, Some(0));
    }

    #[test]
    fn script_slot_ring_actions_are_noops_while_scripts_are_disabled() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let settings = serde_json::to_value(&app.settings).unwrap();
        let selected = app.selected;
        let fullscreen_idx = app.fullscreen_idx;
        for &context in RingShortcutContext::all() {
            let actions = RingActionId::available_for_context(context)
                .into_iter()
                .filter(|action| action.script_slot_key_action().is_some());
            for action in actions {
                assert!(
                    app.apply_ring_action(&ctx, context, action, "script-slot-assignment-test")
                        .navigation
                        .is_none()
                );
                assert_eq!(app.selected, selected);
                assert_eq!(app.fullscreen_idx, fullscreen_idx);
                assert!(app.saved_group_open_request_id_for_test().is_none());
                assert_eq!(serde_json::to_value(&app.settings).unwrap(), settings);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod section1463_input_close_tests {
    use super::*;
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
    use crate::app::{FsCacheEntry, ThumbnailState};

    const WINDOW: u64 = 1_463_950;

    pub(super) fn fixture(video: bool) -> AppTestEnv {
        let mut app = setup_app();
        let path = app
            .tmp
            .path()
            .join(if video { "source.mp4" } else { "page.png" });
        app.items = vec![if video {
            GridItem::Video(path.clone())
        } else {
            GridItem::Image(path.clone())
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.settings.gamepad_enabled = true;
        app.settings.detached_viewer_enabled = true;
        app.settings.audio_normalize_enabled = false;
        app.viewer_presentation = super::super::ViewerPresentation::DetachedWindow;
        app.fs_viewport_output =
            Some(crate::app::ShownViewportOutput::Detached { window_id: WINDOW });
        app.detached_window_manager
            .create_with_purpose(
                WINDOW,
                true,
                DetachedWindowPurpose::BrowserView,
                MainReturn::Minimize,
                crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
            )
            .unwrap();
        app.begin_mounted_detached_session_for_test(
            WINDOW,
            if video {
                crate::app::DetachedSource::Video
            } else {
                crate::app::DetachedSource::Image
            },
        );
        if video {
            app.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(
                        crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                    ),
                    load_seq: 0,
                },
            );
        } else {
            app.fs_cache.insert(0, FsCacheEntry::Failed);
        }
        app.video_presentation_transition
            .reset_stable(super::super::ViewerPresentation::DetachedWindow);
        app.note_input_surface(crate::app::ActionSurface::Viewer);
        app
    }

    #[test]
    fn section1463_gamepad_back_accept_and_remapped_native_direction_carry_owner_out_of_batch() {
        let _focus = crate::test_native_focus::scoped(1, 2, true);
        for route in [
            "still-back",
            "native-back",
            "native-accept",
            "native-remapped-direction",
        ] {
            let mut app = fixture(route != "still-back");
            let owner = app
                .projected_detached_close_owner(crate::app::ViewerCloseCause::User)
                .unwrap();
            let button = if route == "native-remapped-direction" {
                app.keymap = crate::keymap::Keymap::from_ini_str(
                    "[FsVideo]\nVideoCloseFullscreen = Right\n",
                );
                PadButton::DPadRight
            } else if route == "native-accept" {
                PadButton::South
            } else {
                PadButton::East
            };
            let ctx = egui::Context::default();
            let mut result = None;
            app.gamepad.push_for_test(PadEvent::ButtonPressed(button));
            ctx.run_pass(Default::default(), |ctx| {
                let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
                result = Some(app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true));
            })
            .drop_without_applying_deltas();
            let result = result.unwrap();
            assert!(result.nav.is_none(), "{route}");
            assert_eq!(result.close_results.detached, vec![owner], "{route}");
            assert!(app.fullscreen_idx.is_none(), "{route}");
            assert!(
                app.detached_window_manager.runtime(WINDOW).is_none(),
                "{route}"
            );
        }
    }

    #[test]
    fn section1463_ring_mouse_and_right_drag_close_return_the_captured_owner() {
        for video in [false, true] {
            for route in ["ring", "mouse", "right-drag"] {
                let mut app = fixture(video);
                let ctx = egui::Context::default();
                let owner = app
                    .projected_detached_close_owner(crate::app::ViewerCloseCause::User)
                    .unwrap();
                let context = if video {
                    RingShortcutContext::VideoFullscreen
                } else {
                    RingShortcutContext::ImageFullscreen
                };
                let result = match route {
                    "ring" => app.apply_ring_action(
                        &ctx,
                        context,
                        RingActionId::CloseFullscreen,
                        "section1463",
                    ),
                    "mouse" => {
                        app.settings
                            .ring_shortcuts
                            .mouse_button_profile_mut(context)
                            .back = RingActionId::CloseFullscreen;
                        let result = app.dispatch_mouse_button(
                            &ctx,
                            MouseButtonSlot::Back,
                            crate::app::ActionSurface::Viewer,
                            "section1463",
                        );
                        RingActionOutcome {
                            navigation: result.navigation,
                            close_results: result.close_results,
                        }
                    }
                    _ => app.execute_right_drag_command_before_fullscreen_render(
                        &ctx,
                        RightDragCommand::RingShortcut {
                            origin: crate::assigned_route::AssignmentOrigin::Legacy(
                                crate::assigned_route::screen_for_context(context),
                            ),
                            context,
                            action: RingActionId::CloseFullscreen,
                            direction: RingDirection::Up,
                            source: "section1463",
                        },
                    ),
                };
                assert!(result.navigation.is_none(), "{video}/{route}");
                assert_eq!(
                    result.close_results.detached,
                    vec![owner],
                    "{video}/{route}"
                );
                assert!(app.fullscreen_idx.is_none(), "{video}/{route}");
            }
        }
    }

    #[test]
    fn section1463_deferred_gamepad_close_blocks_later_remapped_actions_in_the_same_batch() {
        let _focus = crate::test_native_focus::scoped(1, 2, true);
        let mut app = fixture(true);
        let owner = app
            .projected_detached_close_owner(crate::app::ViewerCloseCause::User)
            .unwrap();
        let ctx = egui::Context::default();
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nVideoCloseFullscreen = Right\nVideoMute = Left\n",
        );
        app.video_presentation_transition.request_transition(
            ViewerPresentation::MainWindow,
            false,
            false,
            0,
            None,
            None,
        );
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::DPadRight));
        app.gamepad
            .push_for_test(PadEvent::ButtonPressed(PadButton::DPadLeft));
        let mut result = None;
        ctx.run_pass(Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            assert_eq!(batch.actions_for_test().len(), 2);
            result = Some(app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true));
        })
        .drop_without_applying_deltas();
        assert!(result.unwrap().close_results.detached.is_empty());
        assert!(
            app.video_presentation_transition
                .has_pending_terminal_close()
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.detached_window_manager.runtime(WINDOW).is_none());
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            panic!("deferred video must remain until its terminal effect");
        };
        assert!(!player.is_muted(), "the later Left remap must not run");
        let mut later = crate::app::ViewerCloseResults::default();
        app.dispatch_native_video_key(&ctx, 0, 0x25, false, false, false, &mut later);
        assert!(later.detached.is_empty());
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            unreachable!();
        };
        assert!(
            !player.is_muted(),
            "a direct producer also respects terminal admission"
        );
        let completed = app.execute_video_presentation_transition_effects_owned(&ctx);
        assert_eq!(completed.detached_close_owner, Some(owner));
        assert!(app.fullscreen_idx.is_none());
        assert!(
            app.execute_video_presentation_transition_effects_owned(&ctx)
                .detached_close_owner
                .is_none()
        );
    }

    #[test]
    fn d3_native_picker_detached_confirmation_keeps_pad_terminal_close_owner() {
        let _serial = crate::key_input::lock_test_input();
        for deferred in [false, true] {
            let mut outcomes = Vec::new();
            for native in [false, true] {
                let mut app = fixture(true);
                let path = app.tmp.path().to_owned();
                app.settings.favorites =
                    vec![crate::settings::FavoriteEntry::new("target".into(), path)];
                app.gamepad_favorite_picker = Some(GamepadFavoritePickerState {
                    owner: app.favorite_picker_owner_for_surface(if app.fullscreen_idx.is_some() {
                        crate::app::ActionSurface::Viewer
                    } else {
                        crate::app::ActionSurface::MainWindow
                    }),
                    tab: GamepadFavoritePickerTab::Favorites,
                    favorites: GamepadListCursor::new(0),
                    smart_folders: GamepadListCursor::new(0),
                });
                if deferred {
                    app.video_presentation_transition.request_transition(
                        ViewerPresentation::MainWindow,
                        false,
                        false,
                        0,
                        None,
                        None,
                    );
                }
                let ctx = egui::Context::default();
                crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
                    if native {
                        let close_owner = app.handle_native_video_key_event(
                            ctx,
                            0,
                            crate::video::native_window::NativeVideoKeyEvent {
                                receipt: crate::mouse_seek_debug::test_receipt(1212),
                                virtual_key: 0x0D,
                                scan_code: 0,
                                extended: false,
                                shift: false,
                                ctrl: false,
                                alt: false,
                                repeat: false,
                            },
                        );
                        assert!(close_owner.is_none());
                        assert!(app.mouse_ring_nav.is_some());
                    } else {
                        assert!(
                            app.dispatch_gamepad_favorite_picker_button(
                                ctx,
                                PadAction {
                                    operation_id: PadOperationId::unassigned(),
                                    button: PadButton::South,
                                    kind: PadActionKind::Press
                                }
                            )
                            .is_some()
                        );
                    }
                    let pending = app
                        .video_presentation_transition
                        .has_pending_terminal_close();
                    let open = app.fullscreen_idx.is_some();
                    let completed = app.execute_video_presentation_transition_effects_owned(ctx);
                    let first_owner = completed.detached_close_owner;
                    assert!(
                        app.execute_video_presentation_transition_effects_owned(ctx)
                            .detached_close_owner
                            .is_none()
                    );
                    outcomes.push((pending, open, first_owner, app.fullscreen_idx));
                })
                .drop_without_applying_deltas();
            }
            assert_eq!(outcomes[0], outcomes[1], "deferred={deferred}");
        }
    }

    #[test]
    fn section1119_favorite_picker_reveals_only_accepted_minimized_main() {
        use crate::ring_shortcut::{
            GamepadFavoritePickerState, GamepadFavoritePickerTab, GamepadListCursor,
        };
        for video in [false, true] {
            for (minimized, refused) in [(true, false), (false, false), (true, true)] {
                let mut app = fixture(video);
                app.main_hwnd = None;
                app.window_visible = true;
                let target = app.tmp.path().to_owned();
                app.current_folder = Some(target.clone());
                app.settings.favorites = vec![crate::settings::FavoriteEntry::new(
                    "picker target".into(),
                    target.clone(),
                )];
                app.gamepad_favorite_picker = Some(GamepadFavoritePickerState {
                    owner: app.favorite_picker_owner_for_surface(if app.fullscreen_idx.is_some() {
                        crate::app::ActionSurface::Viewer
                    } else {
                        crate::app::ActionSurface::MainWindow
                    }),
                    tab: GamepadFavoritePickerTab::Favorites,
                    favorites: GamepadListCursor::new(0),
                    smart_folders: GamepadListCursor::new(0),
                });
                if refused {
                    crate::app::root_dialog_test_effects::refuse_close(&mut app, &target);
                }
                let effects = crate::app::root_dialog_test_effects::Scope::new();
                let ctx = egui::Context::default();
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .minimized = Some(minimized);
                let mut navigation = None;
                ctx.run_pass(raw, |ctx| {
                    navigation = app.dispatch_gamepad_favorite_picker_button(
                        ctx,
                        PadAction {
                            operation_id: PadOperationId::unassigned(),
                            button: PadButton::South,
                            kind: PadActionKind::Press,
                        },
                    );
                })
                .drop_without_applying_deltas();
                assert!(
                    matches!(navigation, Some(AddressBarNav::WorkerFavorite(path)) if path == target)
                );
                assert!(app.gamepad_favorite_picker.is_none());
                assert_eq!(
                    app.fullscreen_idx.is_some(),
                    refused,
                    "video={video}, refused={refused}"
                );
                assert_eq!(
                    effects.take(),
                    vec![
                        (MainReturn::Minimize, egui::ViewportId::ROOT);
                        usize::from(minimized && !refused)
                    ],
                    "video={video}, minimized={minimized}, refused={refused}"
                );
            }
        }
    }

    #[test]
    fn section1119_navigation_to_main_activation_table() {
        for route in ["favorite", "location", "drive", "saved-group"] {
            for (minimized, refused) in [(false, false), (true, false), (true, true)] {
                let mut app = fixture(false);
                app.main_hwnd = None;
                app.window_visible = true;
                let target = app.tmp.path().to_owned();
                app.current_folder = Some(target.clone());
                app.settings
                    .favorites
                    .push(crate::settings::FavoriteEntry::new(
                        "next".into(),
                        target.clone(),
                    ));
                if refused {
                    crate::app::root_dialog_test_effects::refuse_close(&mut app, &target);
                }
                let effects = crate::app::root_dialog_test_effects::Scope::new();
                let ctx = egui::Context::default();
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .minimized = Some(minimized);
                ctx.run_pass(raw, |ctx| {
                    let action = match route {
                        "favorite" => RingActionId::OpenFavorite1,
                        "location" => RingActionId::OpenLocationDriveList,
                        "drive" => {
                            app.apply_ring_drive_letter(ctx, 'C', "section1119");
                            return;
                        }
                        _ => RingActionId::OpenBook1,
                    };
                    app.apply_ring_action(
                        ctx,
                        RingShortcutContext::ImageFullscreen,
                        action,
                        "section1119",
                    );
                })
                .drop_without_applying_deltas();
                assert_eq!(
                    effects.take().len(),
                    usize::from(minimized && !refused),
                    "{route}"
                );
                assert_eq!(app.fullscreen_idx.is_some(), refused, "{route}");
            }
        }
    }

    #[test]
    fn section1463_ring_favorite_navigation_closes_without_a_return_owner() {
        for video in [false, true] {
            let mut app = fixture(video);
            let ctx = egui::Context::default();
            let target = app.tmp.path().to_owned();
            app.settings
                .favorites
                .push(crate::settings::FavoriteEntry::new(
                    "next".into(),
                    target.clone(),
                ));
            let context = if video {
                RingShortcutContext::VideoFullscreen
            } else {
                RingShortcutContext::ImageFullscreen
            };
            let result =
                app.apply_ring_action(&ctx, context, RingActionId::OpenFavorite1, "section1463");
            assert!(
                matches!(result.navigation, Some(AddressBarNav::WorkerFavorite(path)) if path == target)
            );
            assert!(result.close_results.detached.is_empty());
            assert!(app.fullscreen_idx.is_none());
        }
    }
}

#[cfg(test)]
impl App {
    /// Exercise the real producer/recognizer and dispatcher without desktop input.
    pub(crate) fn assigned_grid_after_delivery_for_test(
        &mut self,
        ctx: &egui::Context,
        action: RingActionId,
        route: usize,
        repeat: bool,
    ) {
        let context = RingShortcutContext::Grid;
        if route < 3 {
            let slot = [
                MouseButtonSlot::Back,
                MouseButtonSlot::Forward,
                MouseButtonSlot::Middle,
            ][route];
            let button_context =
                self.ring_shortcut_context_for_surface(super::ActionSurface::MainWindow);
            let profile = self
                .settings
                .ring_shortcuts
                .mouse_button_profile_mut(button_context);
            match slot {
                MouseButtonSlot::Back => profile.back = action,
                MouseButtonSlot::Forward => profile.forward = action,
                MouseButtonSlot::Middle => profile.middle = action,
            }
            self.dispatch_mouse_button_with_repeat(
                ctx,
                slot,
                super::ActionSurface::MainWindow,
                "assigned-test",
                repeat,
            );
            return;
        }
        let direction = RingDirection::Up;
        self.settings.ring_shortcuts.profile_mut(context).slots[direction.slot_index()] =
            action.clone();
        if route == 4 {
            let now = Instant::now();
            self.gamepad
                .state
                .set_button_down(PadButton::West, true, now);
            self.gamepad.state.mark_west_ring_direction(direction);
            self.gamepad
                .state
                .set_button_down(PadButton::West, false, now);
            self.finish_gamepad_west_release(ctx);
            return;
        }
        let start = egui::pos2(200.0, 200.0);
        let end = egui::pos2(200.0, 80.0);
        if route == 3 {
            self.settings.ring_shortcuts.right_drag_grid = Some(RightDragMode::RingShortcut);
            self.start_mouse_ring_flick(ctx, RightDragOwner::Root, context, start, None);
            self.update_mouse_ring_flick_with_pos(
                ctx,
                RightDragOwner::Root,
                context,
                end,
                true,
                false,
            );
            self.update_mouse_ring_flick_with_pos(
                ctx,
                RightDragOwner::Root,
                context,
                end,
                false,
                true,
            );
        } else {
            self.settings.ring_shortcuts.right_drag_grid = Some(RightDragMode::MouseGesture);
            self.settings.ring_shortcuts.mouse_gestures_grid.bindings =
                vec![crate::ring_shortcut::MouseGestureBinding::new(
                    vec![crate::ring_shortcut::MouseGestureDirection::Up],
                    action,
                )];
            self.start_mouse_gesture(
                ctx,
                RightDragOwner::Root,
                RightDragContext::Grid,
                start,
                None,
            );
            self.update_mouse_gesture_with_pos(
                ctx,
                RightDragOwner::Root,
                RightDragContext::Grid,
                end,
                true,
                false,
            );
            self.update_mouse_gesture_with_pos(
                ctx,
                RightDragOwner::Root,
                RightDragContext::Grid,
                end,
                false,
                true,
            );
        }
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn assigned_grid_pad_entry_for_test(&mut self, ctx: &egui::Context, press: bool) {
        use crate::gamepad::PadEvent;
        self.note_input_surface(super::ActionSurface::MainWindow);
        if press {
            self.gamepad
                .push_for_test(PadEvent::ButtonPressed(PadButton::West));
            self.gamepad
                .push_for_test(PadEvent::ButtonPressed(PadButton::DPadUp));
        } else {
            self.gamepad
                .push_for_test(PadEvent::ButtonReleased(PadButton::DPadUp));
            self.gamepad
                .push_for_test(PadEvent::ButtonReleased(PadButton::West));
        }
        let batch = self.sample_gamepad_input_with_logic_for_test(ctx);
        // Only desktop foreground ownership is supplied by the headless fixture.
        self.dispatch_gamepad_batch(ctx, batch);
    }
}

#[cfg(test)]
mod assigned_image_identity_review_tests {
    use super::*;
    #[test]
    fn assigned_image_inputs_use_only_the_existing_pad_dispatch_identity() {
        let ctx = egui::Context::default();
        let mut app =
            crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, KeyAction::FsZoomIn);
        app.settings.page_turn_animation_enabled = true;
        ctx.run_pass(
            egui::RawInput {
                focused: true,
                ..Default::default()
            },
            |ctx| {
                let pad = ViewerOperationId::Pad {
                    batch: 991,
                    ordinal: 2,
                };
                for scoped in [false, true] {
                    let scope = scoped
                        .then(|| {
                            app.gamepad_navigation_dispatch_scope(ctx, pad, OperationPhase::Press)
                        })
                        .flatten();
                    let expected = scoped.then_some(pad);
                    for (slot, source) in [
                        (MouseButtonSlot::Back, "mouse"),
                        (MouseButtonSlot::Forward, "mouse"),
                        (MouseButtonSlot::Middle, "middle"),
                        (MouseButtonSlot::Back, "browser"),
                    ] {
                        app.settings.ring_shortcuts.mouse_buttons_image.back =
                            RingActionId::Key(KeyAction::FsZoomIn);
                        app.settings.ring_shortcuts.mouse_buttons_image.forward =
                            RingActionId::Key(KeyAction::FsZoomIn);
                        app.settings.ring_shortcuts.mouse_buttons_image.middle =
                            RingActionId::Key(KeyAction::FsZoomIn);
                        let request = app
                            .dispatch_mouse_button(
                                ctx,
                                slot,
                                super::super::ActionSurface::Viewer,
                                source,
                            )
                            .script_slot
                            .unwrap();
                        let crate::ui_fullscreen::FsScriptInput::Assigned(press) = request.slot
                        else {
                            panic!("assigned")
                        };
                        assert_eq!(press.operation_id, expected, "{source} {slot:?}");
                    }
                    for gesture in [false, true] {
                        let command = if gesture {
                            RightDragCommand::MouseGesture {
                                origin: crate::assigned_route::AssignmentOrigin::Legacy(
                                    crate::assigned_route::screen_for_right_drag(
                                        RightDragContext::ImageFullscreen,
                                    ),
                                ),
                                context: RightDragContext::ImageFullscreen,
                                action: RingActionId::Key(KeyAction::FsZoomIn),
                                pattern_label: "R".into(),
                                show_result_toast: false,
                            }
                        } else {
                            RightDragCommand::RingShortcut {
                                origin: crate::assigned_route::AssignmentOrigin::Legacy(
                                    crate::assigned_route::screen_for_context(
                                        RingShortcutContext::ImageFullscreen,
                                    ),
                                ),
                                context: RingShortcutContext::ImageFullscreen,
                                action: RingActionId::Key(KeyAction::FsZoomIn),
                                direction: RingDirection::Up,
                                source: "ring",
                            }
                        };
                        let (_, request) =
                            app.execute_right_drag_command_for_fullscreen_render(ctx, command);
                        let crate::ui_fullscreen::FsScriptInput::Assigned(press) =
                            request.unwrap().slot
                        else {
                            panic!("assigned")
                        };
                        assert_eq!(press.operation_id, expected, "gesture={gesture}");
                    }
                    drop(scope);
                    assert!(app.gamepad_operation_for_navigation(ctx).is_none());
                }
            },
        )
        .drop_without_applying_deltas();
    }
}

#[cfg(test)]
mod eight_motion_recognition_tests {
    use super::*;
    #[test]
    fn real_drag_recognition_dispatches_five_six_eight_and_ignores_the_ninth() {
        use crate::ring_shortcut::{MouseGestureBinding, MouseGestureState};
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let owner = RightDragOwner::Root;
        let context = RightDragContext::Grid;
        for (registered, drawn, expected) in [
            ("ULDRU", "ULDRU", true),
            ("URURUR", "URURUR", true),
            ("URDLURDL", "URDLURDL", true),
            ("URDLURDL", "URDLURDLU", true),
            ("URDL", "URDLU", false),
        ] {
            let pattern = crate::ring_shortcut::parse_mouse_gesture_pattern(registered).unwrap();
            app.settings.ring_shortcuts.mouse_gestures_grid.bindings =
                vec![MouseGestureBinding::new(
                    pattern.clone(),
                    RingActionId::CopyFiles,
                )];
            let mut pos = egui::pos2(400.0, 400.0);
            app.mouse_gesture = Some(MouseGestureState::new(owner, context, Instant::now(), pos));
            for symbol in drawn.chars() {
                pos += match symbol {
                    'U' => egui::vec2(0.0, -80.0),
                    'D' => egui::vec2(0.0, 80.0),
                    'L' => egui::vec2(-80.0, 0.0),
                    _ => egui::vec2(80.0, 0.0),
                };
                let _ =
                    app.recognize_mouse_gesture_with_pos(&ctx, owner, context, pos, true, false);
            }
            assert!(app.mouse_gesture.as_ref().unwrap().pattern.len() <= 8);
            let recognition =
                app.recognize_mouse_gesture_with_pos(&ctx, owner, context, pos, false, true);
            let Some(RightDragCommand::MouseGesture { action, .. }) = &recognition.command else {
                panic!("missing gesture command")
            };
            assert_eq!(
                *action,
                if expected {
                    RingActionId::CopyFiles
                } else {
                    RingActionId::None
                }
            );
            let outcome = app.dispatch_right_drag_recognition(&ctx, owner, recognition);
            assert_eq!(outcome.outcome, MouseFlickOutcome::Fired);
        }
    }
}
