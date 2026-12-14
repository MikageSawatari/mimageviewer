use super::*;

#[test]
fn rating_membership_move_keeps_real_seek_strip_and_page_number_painted() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for bar in [
        crate::settings::StillSeekBarWithStrip::Show,
        crate::settings::StillSeekBarWithStrip::Hide,
    ] {
        let mut app = still_seek_edge_test_app();
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        app.selected = Some(3);
        app.settings.rating_filter = [false, false, false, true, false, false];
        app.settings.still_seek_bar_with_strip = bar;
        for idx in 0..app.items.len() {
            let key = app.rating_path_key(idx).unwrap();
            app.rating_db.as_ref().unwrap().set(&key, 3).unwrap();
            app.rating_cache.insert(idx, 3);
        }
        assert_eq!(
            app.fullscreen_page_number_label(3).as_deref(),
            Some("4 / 10")
        );
        assert!(app.set_rating(3, 4));
        assert_eq!(app.fullscreen_idx, Some(4));
        assert!(!app.visible_indices.contains(&3));
        let info = app
            .fullscreen_seek_info(4)
            .expect("new reader belongs to the adopted set");
        assert_eq!(info.image_indices.len(), 9);
        assert_eq!(
            app.fullscreen_page_number_label(4).as_deref(),
            Some("4 / 9")
        );

        let ctx = egui::Context::default();
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0));
        let mut strip = None;
        let mut track = None;
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(full),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        app.draw_fullscreen_seek_overlay(ui, ctx, full, 4, false, false);
                        strip = ctx.read_response(
                            ui.make_persistent_id("fullscreen_still_seek_strip_row"),
                        );
                        track = ctx.read_response(ui.make_persistent_id("fullscreen_seek_track"));
                        app.draw_fullscreen_page_number_overlay(ui, full, 4, false);
                    })
                });
            },
        ));
        assert!(
            strip.is_some(),
            "rating move must keep the real thumbnail strip"
        );
        assert_eq!(
            track.is_some(),
            bar == crate::settings::StillSeekBarWithStrip::Show
        );
        assert!(
            output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "4 / 9"
            )),
            "the seek bar or standalone page-number overlay must paint the updated count"
        );

        output.drop_without_applying_deltas();
    }
}

struct MenuFrame {
    toggle: egui::Response,
    shapes: Vec<egui::epaint::ClippedShape>,
    wheel_remaining: bool,
}

fn menu_frame(
    app: &mut crate::app::App,
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> MenuFrame {
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut toggle = None;
    let output = crate::test_ui::headless_paint_output(ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(full),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        app.draw_fullscreen_seek_overlay(ui, ctx, full, 3, false, false);
                        toggle = ctx
                            .read_response(egui::Id::unique(FULLSCREEN_STILL_SEEK_STRIP_BUTTON_ID));
                    })
            });
        },
    ));
    let frame = MenuFrame {
        toggle: toggle.expect("still seek strip menu button response"),
        shapes: output.shapes.clone(),
        wheel_remaining: {
            let wheel_options = ctx.options(|o| o.input_options);
            ctx.input(|input| {
                crate::wheel_input::remaining_wheel_delta(input, wheel_options) != egui::Vec2::ZERO
                    || input.smooth_scroll_delta != egui::Vec2::ZERO
                    || input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
            })
        },
    };
    output.drop_without_applying_deltas();
    frame
}

fn touch_toggle_frame(
    app: &mut crate::app::App,
    ctx: &egui::Context,
    size: egui::Vec2,
) -> MenuFrame {
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut toggle = None;
    let output = crate::test_ui::headless_paint_output(ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(full),
            ..Default::default()
        },
        |ctx| {
            test_arm_bar_button_touch_click(ctx, FULLSCREEN_STILL_SEEK_STRIP_BUTTON_ID, full);
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        app.draw_fullscreen_seek_overlay(ui, ctx, full, 3, false, false);
                        toggle = ctx
                            .read_response(egui::Id::unique(FULLSCREEN_STILL_SEEK_STRIP_BUTTON_ID));
                    })
            });
        },
    ));
    let frame = MenuFrame {
        toggle: toggle.expect("touch-only still seek menu button response"),
        shapes: output.shapes.clone(),
        wheel_remaining: false,
    };
    output.drop_without_applying_deltas();
    frame
}

fn click_events(pos: egui::Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn text_center(frame: &MenuFrame, expected: &str) -> egui::Pos2 {
    frame
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == expected => {
                Some(clipped.shape.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing popup row: {expected}"))
}

fn open_menu(app: &mut crate::app::App, ctx: &egui::Context, size: egui::Vec2) -> MenuFrame {
    let frame = menu_frame(app, ctx, size, Vec::new());
    let _ = menu_frame(app, ctx, size, click_events(frame.toggle.rect.center()));
    assert!(fs_still_seek_strip_popup_open(ctx));
    menu_frame(app, ctx, size, Vec::new())
}

fn menu_key_frame(key: egui::Key) -> (FsKeyAction, bool) {
    let mut app = still_seek_edge_test_app();
    let ctx = egui::Context::default();
    crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Dark);
    crate::ui_fonts::configure_fonts(&ctx);
    let size = egui::vec2(640.0, 360.0);
    egui::Popup::open_id(
        &ctx,
        egui::Id::unique(FULLSCREEN_STILL_SEEK_STRIP_BUTTON_ID).with("popup"),
    );
    let mut action = FsKeyAction {
        #[cfg(windows)]
        detached_close_owner: None,
        script_slot: None,
        page_transition: Default::default(),
        close: false,
        close_to_page_list: false,
        page_nav: FsPageNavRequest::default(),
        ctrl_nav: None,
        book_nav: None,
        mouse_nav: None,
        jump_to: None,
        music_ctrl_wheel_gate_reached: false,
    };
    let _ = ctx
        .run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: vec![plain_key_press(key)],
                ..Default::default()
            },
            |ctx| {
                cache_fullscreen_keyboard_owner_for_test(ctx);
                action = app.handle_fs_key_input(ctx, 3, false);
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            app.draw_fullscreen_seek_overlay(
                                ui,
                                ctx,
                                egui::Rect::from_min_size(egui::Pos2::ZERO, size),
                                3,
                                false,
                                false,
                            );
                        })
                });
            },
        )
        .drop_without_applying_deltas();
    (action, fs_still_seek_strip_popup_open(&ctx))
}

#[test]
fn real_still_seek_popup_selects_visibility_and_all_five_configured_heights() {
    use crate::settings::{BottomBarLock, StillSeekStripHeight};

    let mut app = still_seek_edge_test_app();
    let ctx = egui::Context::default();
    crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Dark);
    crate::ui_fonts::configure_fonts(&ctx);
    let size = egui::vec2(640.0, 360.0);
    app.settings.still_seek_strip_height_values.maximum = 311;
    app.settings.still_seek_strip_height_values.large = 223;
    app.settings.still_seek_strip_height_values.medium = 137;
    app.settings.still_seek_strip_height_values.small = 67;
    app.settings.still_seek_strip_height_values.smallest = 39;

    for preset in StillSeekStripHeight::ALL {
        let open = open_menu(&mut app, &ctx, size);
        assert!(text_center(&open, "非表示").is_finite());
        assert!(text_center(&open, "表示").is_finite());
        for listed in StillSeekStripHeight::ALL {
            let points = app.settings.still_seek_strip_height_values.points(listed);
            assert!(
                text_center(&open, &format!("{} ({points:.0} px)", listed.label())).is_finite(),
                "all configured presets must remain reachable"
            );
        }
        let points = app.settings.still_seek_strip_height_values.points(preset);
        let row = text_center(&open, &format!("{} ({points:.0} px)", preset.label()));
        let _ = menu_frame(&mut app, &ctx, size, click_events(row));
        assert_eq!(app.settings.still_seek_strip_height, preset);
        assert!(!fs_still_seek_strip_popup_open(&ctx));
    }

    let open = open_menu(&mut app, &ctx, size);
    let _ = menu_frame(
        &mut app,
        &ctx,
        size,
        click_events(text_center(&open, "非表示")),
    );
    assert!(!app.settings.still_seek_strip_visible);
    assert_eq!(app.settings.still_bottom_lock(), BottomBarLock::BarOnly);

    let open = open_menu(&mut app, &ctx, size);
    let _ = menu_frame(
        &mut app,
        &ctx,
        size,
        click_events(text_center(&open, "表示")),
    );
    assert!(app.settings.still_seek_strip_visible);
    assert_eq!(
        app.settings.still_bottom_lock(),
        BottomBarLock::BarOnly,
        "menu visibility must not silently acquire the strip lock"
    );
}

#[test]
fn still_seek_popup_keeps_the_bottom_bar_visible_away_from_the_hover_band() {
    let mut app = still_seek_edge_test_app();
    app.settings
        .set_still_bottom_lock(crate::settings::BottomBarLock::None);
    let ctx = egui::Context::default();
    crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Dark);
    crate::ui_fonts::configure_fonts(&ctx);
    let size = egui::vec2(640.0, 360.0);

    let hover = menu_frame(
        &mut app,
        &ctx,
        size,
        vec![egui::Event::PointerMoved(egui::pos2(620.0, 350.0))],
    );
    let _ = menu_frame(
        &mut app,
        &ctx,
        size,
        click_events(hover.toggle.rect.center()),
    );
    assert!(fs_still_seek_strip_popup_open(&ctx));

    let open = menu_frame(&mut app, &ctx, size, Vec::new());
    let popup_row = text_center(&open, "非表示");
    let away = menu_frame(
        &mut app,
        &ctx,
        size,
        vec![egui::Event::PointerMoved(popup_row)],
    );
    assert!(fs_still_seek_strip_popup_open(&ctx));
    assert!(away.toggle.rect.is_positive());
    assert!(app.fs_seek_overlay_visible);
}

#[test]
fn still_seek_popup_toggles_once_for_mouse_and_touch_logical_clicks() {
    let mut app = still_seek_edge_test_app();
    let ctx = egui::Context::default();
    let size = egui::vec2(640.0, 360.0);
    let closed = menu_frame(&mut app, &ctx, size, Vec::new());
    let _ = menu_frame(
        &mut app,
        &ctx,
        size,
        click_events(closed.toggle.rect.center()),
    );
    assert!(fs_still_seek_strip_popup_open(&ctx));
    let _ = menu_frame(
        &mut app,
        &ctx,
        size,
        click_events(closed.toggle.rect.center()),
    );
    assert!(!fs_still_seek_strip_popup_open(&ctx));

    let opened = touch_toggle_frame(&mut app, &ctx, size);
    assert!(
        !opened.toggle.clicked(),
        "fixture must exercise only the correlated touch click"
    );
    assert!(fs_still_seek_strip_popup_open(&ctx));

    let closed = touch_toggle_frame(&mut app, &ctx, size);
    assert!(!closed.toggle.clicked());
    assert!(
        !fs_still_seek_strip_popup_open(&ctx),
        "the second touch tap must toggle the same popup closed exactly once"
    );
}

#[test]
fn still_seek_popup_owns_keyboard_before_fullscreen_shortcuts() {
    let (escape, escape_popup_open) = menu_key_frame(egui::Key::Escape);
    assert!(
        !escape.close,
        "Escape must not close fullscreen behind the popup"
    );
    assert!(escape.page_nav.is_none());
    assert!(
        !escape_popup_open,
        "egui Popup must receive Escape and close itself"
    );

    for key in [
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
        egui::Key::Enter,
    ] {
        let (action, _) = menu_key_frame(key);
        assert!(
            !action.close,
            "{key:?} must not close fullscreen behind the popup"
        );
        assert!(
            action.page_nav.is_none()
                && action.ctrl_nav.is_none()
                && action.sibling_nav().is_none()
                && action.mouse_nav.is_none()
                && action.jump_to.is_none(),
            "{key:?} must stay with the popup instead of triggering background navigation"
        );
    }
}

#[test]
fn still_seek_popup_tiny_identical_labels_select_only_the_clicked_column_setting() {
    use crate::settings::{StillSeekPreviewSize, StillSeekStripHeight};

    let mut app = still_seek_edge_test_app();
    let ctx = egui::Context::default();
    crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Dark);
    crate::ui_fonts::configure_fonts(&ctx);
    let size = egui::vec2(200.0, 240.0);
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, size);

    for (index, (height, preview)) in StillSeekStripHeight::ALL
        .into_iter()
        .zip(StillSeekPreviewSize::ALL)
        .enumerate()
    {
        assert_eq!(height.label(), preview.label());
        for column in 0..2 {
            // Both start on a different preset so a missed click cannot pass as a no-op.
            app.settings.still_seek_strip_height =
                StillSeekStripHeight::ALL[(index + 1) % StillSeekStripHeight::ALL.len()];
            app.settings.still_seek_preview_size =
                StillSeekPreviewSize::ALL[(index + 1) % StillSeekPreviewSize::ALL.len()];
            let frame = open_menu(&mut app, &ctx, size);
            let mut rows: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == height.label() => {
                        let ink = clipped.shape.visual_bounding_rect();
                        assert!(full.contains_rect(ink));
                        assert!(clipped.clip_rect.contains_rect(ink));
                        Some(ink.center())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                rows.len(),
                2,
                "tiny mode must show the same label in both columns"
            );
            rows.sort_by(|left, right| left.x.total_cmp(&right.x));
            assert!(rows[0].x < rows[1].x);
            assert_eq!(rows[0].y, rows[1].y);

            let mut expected = (*app.settings).clone();
            if column == 0 {
                expected.still_seek_strip_height = height;
            } else {
                expected.still_seek_preview_size = preview;
            }
            let _ = menu_frame(&mut app, &ctx, size, click_events(rows[column]));
            assert!(!fs_still_seek_strip_popup_open(&ctx));
            assert_eq!(
                serde_json::to_value(&app.settings).unwrap(),
                serde_json::to_value(&expected).unwrap(),
                "tiny preset {} in column {column} must change only its own setting",
                height.label(),
            );
        }
    }
}

#[test]
fn still_seek_popup_pairs_height_and_preview_rows_at_normal_and_compact_sizes() {
    for size in [
        egui::vec2(1280.0, 720.0),
        egui::vec2(640.0, 360.0),
        egui::vec2(280.0, 360.0),
    ] {
        let mut app = still_seek_edge_test_app();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let frame = open_menu(&mut app, &ctx, size);
        let labels = crate::seek_strip_menu::SeekStripMenuLabels::for_viewport(
            egui::Rect::from_min_size(egui::Pos2::ZERO, size),
        );
        let heading_left = text_center(&frame, labels.headings()[0]);
        let heading_right = text_center(&frame, labels.headings()[1]);
        assert!(heading_left.x < heading_right.x);
        // Ink bounds can differ by half a pixel between CJK and Latin glyphs.
        assert!((heading_left.y - heading_right.y).abs() <= 1.0);
        let mut previous_y = heading_left.y;
        for (height, preview) in crate::settings::StillSeekStripHeight::ALL
            .into_iter()
            .zip(crate::settings::StillSeekPreviewSize::ALL)
        {
            let left_label = labels.preset(
                height.label(),
                app.settings.still_seek_strip_height_values.points(height),
            );
            let right_label = labels.preset(
                preview.label(),
                app.settings.still_seek_preview_size_values.points(preview),
            );
            let left = text_center(&frame, &left_label);
            let right = text_center(&frame, &right_label);
            assert!(left.x < right.x);
            assert_eq!(left.y, right.y, "height and preview must share a row");
            assert!(left.y > previous_y);
            previous_y = left.y;
            for label in [&left_label, &right_label] {
                let (clipped, text) = frame
                    .shapes
                    .iter()
                    .find_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) if text.galley.text() == *label => {
                            Some((clipped, text))
                        }
                        _ => None,
                    })
                    .unwrap();
                let text_rect = text.galley.rect.translate(text.pos.to_vec2());
                assert!(
                    clipped.clip_rect.contains_rect(text_rect),
                    "{size:?}: {label} must fit without scrolling or clipping"
                );
            }
        }
    }
}

#[test]
fn still_seek_popup_short_window_scrolls_both_columns_and_consumes_wheel() {
    let mut app = still_seek_edge_test_app();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let size = egui::vec2(320.0, 120.0);
    let mut frame = open_menu(&mut app, &ctx, size);
    let label = format!(
        "最小 {:.0}",
        app.settings
            .still_seek_preview_size_values
            .points(crate::settings::StillSeekPreviewSize::Smallest)
    );
    let initial_bottom = text_center(&frame, &label);
    assert!(
        initial_bottom.y > size.y,
        "short windows must scroll instead of losing choices"
    );
    let pointer = text_center(&frame, "表示");
    for _ in 0..12 {
        frame = menu_frame(
            &mut app,
            &ctx,
            size,
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, -5.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                },
            ],
        );
        assert!(
            !frame.wheel_remaining,
            "popup wheel must never reach background navigation, including at its scroll limit"
        );
    }
    let mut bottom = None;
    for (clipped, text) in frame
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some((clipped, text)),
            _ => None,
        })
    {
        let text_rect = text.galley.rect.translate(text.pos.to_vec2());
        assert!(
            text_rect.min.x >= clipped.clip_rect.min.x
                && text_rect.max.x <= clipped.clip_rect.max.x,
            "the entire right-column label must fit before the scrollbar"
        );
        let ink = clipped.shape.visual_bounding_rect();
        assert!(
            clipped.clip_rect.contains_rect(ink),
            "the last preview's painted glyphs must be fully visible after scrolling"
        );
        bottom = Some(ink.center());
    }
    let bottom = bottom.expect("last preview preset");
    assert!(bottom.y < initial_bottom.y);
    assert_eq!(text_center(&frame, "最小 36").y, bottom.y);
    let _ = menu_frame(&mut app, &ctx, size, click_events(bottom));
    assert_eq!(
        app.settings.still_seek_preview_size,
        crate::settings::StillSeekPreviewSize::Smallest
    );
    assert_eq!(
        app.settings.still_seek_strip_height,
        crate::settings::StillSeekStripHeight::Large
    );
}

#[test]
fn still_seek_popup_regular_and_narrow_snapshots() {
    let mut snapshots = egui_kittest::SnapshotResults::new();
    for (name, size) in [
        ("still_seek_strip_menu_regular", egui::vec2(640.0, 360.0)),
        ("still_seek_strip_menu_narrow", egui::vec2(280.0, 360.0)),
        ("still_seek_strip_menu_normal", egui::vec2(1280.0, 720.0)),
        ("still_seek_strip_menu_short", egui::vec2(320.0, 120.0)),
        ("still_seek_strip_menu_tiny", egui::vec2(200.0, 240.0)),
    ] {
        let mut app = still_seek_edge_test_app();
        app.settings.still_seek_strip_height_values.maximum = 288;
        app.settings.still_seek_strip_height_values.large = 192;
        app.settings.still_seek_strip_height_values.medium = 120;
        app.settings.still_seek_strip_height_values.small = 64;
        app.settings.still_seek_strip_height_values.smallest = 36;
        app.settings.still_seek_strip_height = crate::settings::StillSeekStripHeight::Medium;
        let mut initialized = false;
        let mut harness = crate::test_ui::builder()
            .with_size(size)
            .build_ui(|root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !initialized {
                        crate::ui_fonts::configure_fonts(ctx);
                        egui::Popup::open_id(
                            ctx,
                            egui::Id::unique(FULLSCREEN_STILL_SEEK_STRIP_BUTTON_ID).with("popup"),
                        );
                        initialized = true;
                        ctx.request_repaint();
                    }
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            let full = ctx.content_rect();
                            app.draw_fullscreen_seek_overlay(ui, ctx, full, 3, false, false);
                        });
                });
            });
        harness.run();
        harness.snapshot(name);
        snapshots.extend_harness(&mut harness);
    }
    snapshots.unwrap();
}
