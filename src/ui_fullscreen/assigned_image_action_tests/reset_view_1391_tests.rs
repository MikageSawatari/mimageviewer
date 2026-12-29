use super::*;

#[test]
fn reset_view_1391_image_key_mouse_ring_gesture_gamepad_and_surface_gates() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsResetView);
    let action = KeyAction::FsResetView;
    let pan = egui::vec2(30., 40.);
    for route in 0..6 {
        app.fs_zoom = 2.0;
        app.fs_pan = pan;
        app.fs_free_rotation = 0.2;
        crate::test_ui::run_1212_pass(
            &ctx,
            raw(if route == 0 { vec![key(false)] } else { vec![] }),
            |ctx| {
                if route == 0 {
                    app.handle_fs_key_input(ctx, 1, false);
                } else {
                    delivered(&mut app, ctx, action, route - 1, false);
                }
            },
        )
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
        assert_eq!(
            (app.fs_zoom, app.fs_pan, app.fs_free_rotation),
            (1., egui::Vec2::ZERO, 0.),
            "route {route}"
        );
    }
    app.settings.gamepad_enabled = true;
    app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
        RingActionId::Key(action);
    app.note_viewer_input_surface_for_test();
    app.fs_zoom = 2.;
    app.fs_pan = pan;
    for events in [
        vec![
            crate::gamepad::PadEvent::ButtonPressed(crate::gamepad::PadButton::West),
            crate::gamepad::PadEvent::ButtonPressed(crate::gamepad::PadButton::DPadUp),
        ],
        vec![crate::gamepad::PadEvent::ButtonReleased(
            crate::gamepad::PadButton::West,
        )],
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
    assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));

    app.fs_zoom = 2.;
    app.fs_pan = pan;
    app.erase_mode = true;
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    app.erase_mode = false;
    app.fs_zoom_active = true;
    assert!(app.fs_zoom_mode_effective());
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    app.fs_zoom_active = false;

    use crate::book_resume_db::PageIdentity;
    use crate::page_overview::{
        PageOverviewEntry, PageOverviewMetadata, PageOverviewPage, PageOverviewProjection,
        PageOverviewStamp, PageOverviewState,
    };
    let metadata = PageOverviewMetadata::new([PageOverviewEntry {
        items_idx: 1,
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
        Arc::new(PageOverviewProjection::new(Arc::new(metadata), Arc::new(vec![1])).unwrap()),
        PageOverviewStamp {
            context_serial: 1,
            items_generation: app.items_generation,
            reader_order_revision: 1,
            incarnation: 1,
        },
        1,
        4,
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 400.)),
        Default::default(),
    )
    .unwrap();
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    app.page_overview = PageOverviewState::Closed;
    assert_eq!((app.fs_zoom, app.fs_pan), (2., pan));
    assert!(app.reset_fs_view_for_input(&ctx, 1, false));
    assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));
}
