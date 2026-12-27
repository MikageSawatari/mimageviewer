use super::*;

#[cfg(windows)]
#[test]
fn shared_media_native_forwarding_follows_yielding_default() {
    let _input = crate::key_input::lock_test_input();
    let event = crate::video::native_window::NativeVideoKeyEvent {
        receipt: crate::mouse_seek_debug::test_receipt(1),
        virtual_key: 0x20,
        scan_code: 0,
        extended: false,
        ctrl: false,
        shift: true,
        alt: false,
        repeat: false,
    };
    for (keymap, expected) in [
        (Keymap::default(), true),
        (
            Keymap::from_ini_str("[Grid]\nGridToggleCheck = Shift+Space\n"),
            false,
        ),
    ] {
        keymap.install_global_native_video_shortcuts();
        assert_eq!(
            keymap.matches_vk_action(KeyAction::ToggleOtherMediaPlayback, &event),
            expected
        );
        assert_eq!(native_video_fullscreen_shortcut_key(&event), expected);
    }
    Keymap::default().install_global_native_video_shortcuts();
}

#[test]
fn shared_media_yielding_default_roundtrips_without_customizing() {
    let media = KeyAction::ToggleOtherMediaPlayback;
    for other in [
        KeyAction::GridToggleCheck,
        KeyAction::FsPagePrev,
        KeyAction::EraseToolBrush,
    ] {
        let ini = format!(
            "[{}]\n{} = Shift+Space\n",
            other.context().ini_name(),
            other.ini_name()
        );
        let parsed = Keymap::from_ini_str(&ini);
        let saved = KeymapSettings::from_keymap(&parsed);
        assert_eq!(saved.overrides.len(), 1);
        let json = serde_json::to_string(&saved).unwrap();
        let restored = Keymap::from_settings(&serde_json::from_str(&json).unwrap());
        for keymap in [&parsed, &restored] {
            assert!(keymap.effective_chords(media).is_empty());
            assert_eq!(keymap.override_chords(media), None);
            assert!(!keymap.matches_vk_action_parts(media, 0x20, false, true, false));
            assert!(keymap.matches_vk_action_parts(other, 0x20, false, true, false));
            let row = keymap
                .command_display_rows_for_active_scopes(GRID_ACTIVE_SCOPES, true)
                .into_iter()
                .find(|r| r.spec.action == media)
                .unwrap();
            assert!(row.shortcut_labels.is_empty());
            assert!(!keymap.binding_conflicts().iter().any(|conflict| {
                conflict.action == media || conflict.other_action == Some(media)
            }));
            // Persistence must not grow an explicit empty binding for the yielded default.
            assert_eq!(KeymapSettings::from_keymap(keymap).overrides.len(), 1);
        }
        assert_eq!(
            serde_json::to_value(KeymapSettings::from_keymap(&restored)).unwrap(),
            serde_json::to_value(&saved).unwrap()
        );
        let mut cleared = saved.clone();
        cleared.overrides.clear();
        assert_eq!(
            Keymap::from_settings(&cleared).effective_chords(media),
            vec![Chord::shift(KeyName::Space)]
        );
    }
    let explicit = Keymap::from_ini_str(
        "[Global]\nToggleOtherMediaPlayback = Shift+Space\n[Grid]\nGridToggleCheck = Shift+Space\n",
    );
    assert_eq!(
        explicit.effective_chords(media),
        vec![Chord::shift(KeyName::Space)]
    );
    assert!(!explicit.binding_conflicts().is_empty());
    let disabled = Keymap::from_ini_str("[Global]\nToggleOtherMediaPlayback = none\n");
    assert!(disabled.effective_chords(media).is_empty());
    assert_eq!(disabled.override_chords(media), Some(&[][..]));
}

#[test]
fn shared_media_shift_space_yields_before_consumption_and_plain_space_stays_separate() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    for other in [KeyAction::GridToggleCheck, KeyAction::FsPagePrev] {
        let keymap = Keymap::from_ini_str(&format!(
            "[{}]\n{} = Shift+Space\n",
            other.context().ini_name(),
            other.ini_name()
        ));
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
                egui::Event::Key {
                    key: egui::Key::Space,
                    physical_key: Some(egui::Key::Space),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                },
            ],
            ..Default::default()
        });
        // Without an owner every action is refused, so the yield checks below would pass for free.
        super::tests::cache_test_keyboard_owner(&ctx);
        assert!(!crate::keyboard_input::keymap_owner_blocks_shortcuts(&ctx));
        assert!(!keymap.pressed_action(&ctx, KeyAction::ToggleOtherMediaPlayback));
        assert!(!keymap.consume_action_no_repeat(&ctx, KeyAction::ToggleOtherMediaPlayback));
        assert!(keymap.consume_action_no_repeat(&ctx, other));
        assert!(!keymap.consume_action_no_repeat(&ctx, other));
        ctx.end_pass().drop_without_applying_deltas();
    }
    let keymap = Keymap::default();
    for action in [
        KeyAction::GridToggleCheck,
        KeyAction::FsSpaceCheck,
        KeyAction::VideoPlayPause,
    ] {
        assert!(keymap.matches_vk_action_parts(action, 0x20, false, false, false));
        assert!(!keymap.matches_vk_action_parts(action, 0x20, false, true, false));
    }
}
