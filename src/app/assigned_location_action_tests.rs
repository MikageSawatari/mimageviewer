//! Opened-screen persistence and actual viewer mouse-slot location delivery.
use super::*;
use crate::assigned_route::{
    AssignmentInput, Connection, assigned_route, runtime_action_allowed_with_screens,
};
use crate::keymap::OperationScreenId as Screen;
use crate::ring_shortcut::{MouseButtonSlot, RingActionId, RingShortcutSettings};

#[test]
fn assigned_opened_viewer_location_buttons_retain_and_produce_navigation_requests() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for surface in 0..4 {
        let screen = if surface == 0 {
            Screen::Image
        } else {
            Screen::Video
        };
        for opened_state in [false, true] {
            let opened = if opened_state { vec![screen] } else { vec![] };
            let action = RingActionId::OpenLocationReadingHistory;
            let mut settings = RingShortcutSettings::default();
            settings.mouse_buttons_image.back = action.clone();
            settings.mouse_buttons_image.forward = action.clone();
            settings.mouse_buttons_image.middle = action.clone();
            settings.mouse_buttons_video = settings.mouse_buttons_image.clone();
            let raw = serde_json::to_value(&settings).unwrap();
            let mut loaded: RingShortcutSettings = serde_json::from_value(raw.clone()).unwrap();
            loaded.sanitize_with_screens(&opened);
            let bundle = serde_json::json!({"format":crate::operation_customize_share::OPERATION_CUSTOMIZE_FORMAT,"format_version":1,"ring_shortcuts":raw});
            let imported = crate::operation_customize_share::parse_json_with_screens(
                &bundle.to_string(),
                &opened,
            )
            .unwrap();
            for (reader, settings) in [
                ("settings", loaded),
                ("share", imported.bundle.ring_shortcuts),
            ] {
                for slot in [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ] {
                    let ctx = egui::Context::default();
                    let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(
                        &ctx,
                        KeyAction::HelpShowContextShortcuts,
                    );
                    if surface != 0 {
                        let path = app.tmp.path().join(if surface == 2 {
                            "location.flac"
                        } else {
                            "location.mp4"
                        });
                        app.items[1] = if surface == 2 {
                            GridItem::Audio(path.clone())
                        } else {
                            GridItem::Video(path.clone())
                        };
                        let mut player =
                            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
                        if surface != 3 {
                            let _ = player.take_native_output();
                        }
                        app.fs_cache.insert(
                            1,
                            FsCacheEntry::Video {
                                player: Box::new(player),
                                load_seq: 0,
                            },
                        );
                    }
                    app.settings.ring_shortcuts = settings.clone();
                    ctx.run_pass(egui::RawInput {focused:true,..Default::default()}, |ctx| {
                        let expected_surface = [AssignedSurface::Image, AssignedSurface::EguiVideo, AssignedSurface::Music, AssignedSurface::NativeVideo][surface];
                        assert_eq!(app.assigned_surface(ctx, screen), expected_surface, "location fixture surface={surface}");
                        let configured = app.settings.ring_shortcuts.mouse_button_profile(crate::assigned_route::legacy_context(screen)).action(slot);
                        if (configured == action) != opened_state {failures.push(format!("{screen:?}/surface={surface}/{reader}/{slot:?}: persistence differs"));}
                        let admitted = runtime_action_allowed_with_screens(&action, screen, AssignmentInput::MouseButton, &opened);
                        if admitted != opened_state {failures.push(format!("{screen:?}/surface={surface}/{reader}/{slot:?}: admission differs"));}
                        if opened_state {
                            let route = assigned_route(&action, screen, AssignmentInput::MouseButton, &opened);
                            if route.selectable.is_err() || !route.execution.is_ok_and(|r|r.connection == Connection::Connected) {failures.push(format!("{screen:?}/{reader}/{slot:?}: selectable/connection mismatch"));}
                        }
                        let result = app.dispatch_mouse_button_with_screens_for_test(ctx, slot, ActionSurface::Viewer, "opened-location-test", &opened);
                        let navigated = matches!(result.navigation, Some(crate::ui_main::AddressBarNav::LocationJump(crate::ui_main::LocationJumpTarget::ReadingHistory)));
                        if navigated != opened_state {failures.push(format!("{screen:?}/surface={surface}/{reader}/{slot:?}: actual location request differs"));}
                    }).drop_without_applying_deltas();
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
