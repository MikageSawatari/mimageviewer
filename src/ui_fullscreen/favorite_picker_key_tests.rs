use super::*;

#[test]
fn d3_native_backdrop_picker_claims_keys_before_forwarding_and_fixed_escape() {
    let _serial = crate::key_input::lock_test_input();
    for key in [
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
        egui::Key::Enter,
        egui::Key::Escape,
    ] {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("video.mp4");
        app.items = vec![GridItem::Video(path.clone())];
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                ),
                load_seq: 0,
            },
        );
        let target = app.tmp.path().join("favorite");
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(
                "favorite".into(),
                target.clone(),
            ));
        app.settings
            .smart_folders
            .push(crate::settings::SmartFolderDefinition::new("smart".into()));
        crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
            app.execute_ring_command_key_action(ctx, KeyAction::FsOpenFavoritePicker);
        })
        .drop_without_applying_deltas();
        assert!(
            app.is_native_video_script_surface(),
            "fixture must retain native output"
        );
        let input = egui::RawInput {
            focused: true,
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
            // Same order as the native backdrop: picker, native forwarding, fixed Escape.
            let nav = app.handle_favorite_picker_keys(ctx).expect("picker claimed the key");
            if let Some(nav) = nav { app.mouse_ring_nav = Some(Box::new(nav)); }
            assert!(native_video_key_events_from_ctx(ctx).is_empty(), "same press forwarded twice");
            assert!(!crate::keyboard_input::consume_fixed_escape(ctx, ctx.viewport_id()));
            if key == egui::Key::Enter {
                assert!(matches!(app.mouse_ring_nav.as_deref(), Some(crate::ui_main::AddressBarNav::WorkerFavorite(path)) if path == &target));
            } else {
                assert_eq!(app.fullscreen_idx, Some(0), "background close must not run");
            }
        }).drop_without_applying_deltas();
    }
}
