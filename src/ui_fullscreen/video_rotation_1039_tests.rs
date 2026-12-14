use super::*;
use crate::rotation_db::Rotation;
use crate::video::display_metadata::VideoOrientation;

fn video_entry(path: PathBuf, orientation: VideoOrientation) -> FsCacheEntry {
    let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
    player.set_panorama_metadata_for_test(
        720,
        480,
        97,
        80,
        orientation,
        None,
        crate::video::spherical_metadata::VideoStereoLayout::Mono,
    );
    FsCacheEntry::Video {
        player: Box::new(player),
        load_seq: 1,
    }
}

#[test]
fn video_rotation_1039_page_dimensions_compose_sar_stream_user_rotation_and_mirror() {
    for reflected in [false, true] {
        for (stream_degrees, stream_quarter) in [(0, false), (90, true), (180, false), (270, true)]
        {
            let entry = video_entry(
                PathBuf::from("geometry.mp4"),
                VideoOrientation::new(stream_degrees, reflected),
            );
            for (rotation, user_quarter) in [
                (Rotation::None, false),
                (Rotation::Cw90, true),
                (Rotation::Cw180, false),
                (Rotation::Cw270, true),
            ] {
                // SAR expands 720 to exactly 873 before any display rotation.
                let expected = if stream_quarter != user_quarter {
                    (480, 873)
                } else {
                    (873, 480)
                };
                for mirror in [false, true] {
                    assert_eq!(
                        fs_cache_entry_page_dims(&entry, mirror, rotation),
                        Some(expected),
                        "stream={stream_degrees} reflected={reflected} user={rotation:?} mirror={mirror}"
                    );
                }
            }
        }
    }
}

#[test]
fn video_rotation_1039_dimension_owners_read_each_source_rotation_without_hydrating_slots() {
    let mut app = crate::app::setup_app_for_test();
    app.items.clear();
    for (idx, rotation) in [
        (0, Rotation::Cw90),
        (1, Rotation::Cw270),
        (2, Rotation::None),
    ] {
        let path = app.tmp.path().join(format!("source-{idx}.mp4"));
        app.items.push(GridItem::Video(path.clone()));
        app.fs_cache
            .insert(idx, video_entry(path, VideoOrientation::IDENTITY));
        let key = app.rotation_key_for_idx(idx).unwrap();
        if !rotation.is_none() {
            app.rotation_page_keys.insert(key, rotation);
        }
    }
    app.fullscreen_idx = Some(0);
    for mirrored in [false, true] {
        app.display_mirror.0 = mirrored;
        for (idx, expected) in [(0, (480, 873)), (1, (480, 873)), (2, (873, 480))] {
            assert_eq!(app.known_page_dims_for_idx(idx), Some(expected));
            app.record_fs_cache_page_dims_for_spread(idx);
            assert_eq!(
                app.page_dims_cache.get(app.items_generation, idx),
                Some(expected)
            );
        }
        app.harvest_page_dims();
        for (idx, expected) in [(0, (480, 873)), (1, (480, 873)), (2, (873, 480))] {
            assert_eq!(
                app.page_dims_cache.get(app.items_generation, idx),
                Some(expected)
            );
        }
    }
    assert!(
        app.rotation_cache.is_empty(),
        "geometry reads the source-key snapshot without loading the DB or filling numeric slots"
    );
}

#[cfg(windows)]
fn video_key_fixture() -> (crate::app::AppTestEnvForTest, egui::Context) {
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("video-key.mp4");
    app.items = vec![GridItem::Video(path.clone())];
    app.visible_indices = vec![0];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.fs_cache
        .insert(0, video_entry(path, VideoOrientation::IDENTITY));
    let ctx = egui::Context::default();
    install_fs_navigator_input_tracking(&ctx);
    (app, ctx)
}

#[cfg(windows)]
fn key_frame(
    ctx: &egui::Context,
    key: egui::Key,
    modifiers: egui::Modifiers,
    run: impl FnMut(&egui::Context),
) {
    key_event_frame(ctx, key, modifiers, &[true, false], run);
}

#[cfg(windows)]
fn key_event_frame(
    ctx: &egui::Context,
    key: egui::Key,
    modifiers: egui::Modifiers,
    pressed_edges: &[bool],
    mut run: impl FnMut(&egui::Context),
) {
    crate::key_input::clear_test_frame();
    crate::test_ui::headless_paint_output(
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                    .chain(
                        pressed_edges
                            .iter()
                            .copied()
                            .map(|pressed| egui::Event::Key {
                                key,
                                physical_key: Some(key),
                                pressed,
                                repeat: false,
                                modifiers,
                            }),
                    )
                    .collect(),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|_| run(ctx));
            },
        ),
    );
    crate::key_input::clear_test_frame();
}

#[cfg(windows)]
#[test]
fn video_rotation_1039_video_handler_preserves_image_rotation_edges() {
    let _serial = crate::key_input::lock_test_input();
    for (action, key_name, key) in [
        (KeyAction::FsRotateCw, KeyName::F23, egui::Key::F23),
        (KeyAction::FsRotateCcw, KeyName::F24, egui::Key::F24),
    ] {
        let (mut app, ctx) = video_key_fixture();
        let mut settings = crate::keymap::KeymapSettings::default();
        settings.set_override_chords(action, vec![Chord::key(key_name)]);
        app.keymap = crate::keymap::Keymap::from_settings(&settings);
        key_frame(&ctx, key, egui::Modifiers::NONE, |ctx| {
            app.handle_fs_key_input(ctx, 0, false);
            assert_eq!(app.get_rotation(0), Rotation::None);
            assert!(
                app.keymap.consume_action(ctx, action),
                "the FsImage edge was left to its own context"
            );
        });
    }
    // The same image action still works in its released image context.
    let ctx = egui::Context::default();
    let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
    let mut settings = crate::keymap::KeymapSettings::default();
    settings.set_override_chords(KeyAction::FsRotateCw, vec![Chord::key(KeyName::F23)]);
    app.keymap = crate::keymap::Keymap::from_settings(&settings);
    key_frame(&ctx, egui::Key::F23, egui::Modifiers::NONE, |ctx| {
        app.handle_fs_key_input(ctx, 0, false);
    });
    assert_eq!(app.get_rotation(0), Rotation::Cw90);
}

#[cfg(windows)]
#[test]
fn video_rotation_1039_egui_video_keys_reach_shared_source_rotation_dispatch_once() {
    let _serial = crate::key_input::lock_test_input();
    for (modifiers, expected) in [
        (egui::Modifiers::NONE, Rotation::Cw90),
        (egui::Modifiers::SHIFT, Rotation::Cw270),
    ] {
        let (mut app, ctx) = video_key_fixture();
        key_frame(&ctx, egui::Key::R, modifiers, |ctx| {
            app.handle_fs_key_input(ctx, 0, false);
        });
        assert_eq!(
            app.get_rotation(0),
            expected,
            "one video action rotates the source once"
        );
        assert_eq!(app.video_user_rotation_for_idx(0), expected);
    }
}

#[cfg(windows)]
#[test]
fn video_rotation_1039_egui_video_handler_ignores_repeat_without_delivery_or_save() {
    let _serial = crate::key_input::lock_test_input();
    for (action, modifiers, expected) in [
        (
            KeyAction::VideoRotateCw,
            egui::Modifiers::NONE,
            Rotation::Cw90,
        ),
        (
            KeyAction::VideoRotateCcw,
            egui::Modifiers::SHIFT,
            Rotation::Cw270,
        ),
    ] {
        let (mut app, ctx) = video_key_fixture();
        let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
            panic!("video fixture");
        };
        let probe = player.install_native_ui_probe_for_test();
        let db_path = app.rotation_db.as_ref().unwrap().file_path().unwrap();
        assert!(
            db_path.starts_with(app.tmp.path()),
            "use only the fixture DB"
        );
        // RotationDb has no write-count test seam. A separate connection observes
        // committed writes through SQLite's data_version without a product counter.
        let observer = rusqlite::Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let data_version = || {
            observer
                .query_row("PRAGMA main.data_version", [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        let before_press = data_version();
        key_event_frame(&ctx, egui::Key::R, modifiers, &[true], |ctx| {
            app.handle_fs_key_input(ctx, 0, false);
        });
        assert_eq!(app.get_rotation(0), expected);
        assert_eq!(app.video_user_rotation_for_idx(0), expected);
        assert_eq!(probe.drain_video_rotation_commands(), vec![(0, expected)]);
        let after_press = data_version();
        assert_ne!(
            after_press, before_press,
            "the initial press saved rotation"
        );
        let path_key = app.rotation_key_for_idx(0).unwrap();
        assert_eq!(
            app.rotation_db.as_ref().unwrap().get_key(&path_key),
            Some(expected)
        );
        app.video_zoom_state = Some(crate::video::zoom_view::VideoZoomState::new());
        for _ in 0..3 {
            // Keep the physical key held across passes: egui derives repeat from
            // its key-down state, regardless of the RawInput repeat field.
            key_event_frame(&ctx, egui::Key::R, modifiers, &[true], |ctx| {
                assert!(ctx.input(|input| input.events.iter().any(|event| matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::R,
                        pressed: true,
                        repeat: true,
                        ..
                    }
                ))));
                app.handle_fs_key_input(ctx, 0, false);
                assert!(
                    !app.keymap.consume_action(ctx, action),
                    "repeat was consumed"
                );
            });
            assert_eq!(app.get_rotation(0), expected);
            assert_eq!(app.video_user_rotation_for_idx(0), expected);
            assert!(probe.drain_video_rotation_commands().is_empty());
            assert_eq!(data_version(), after_press, "repeat must not save rotation");
            assert!(app.video_zoom_state.is_some(), "repeat must not reset zoom");
        }
        key_event_frame(&ctx, egui::Key::R, modifiers, &[false], |_| {});
        key_event_frame(&ctx, egui::Key::R, modifiers, &[true, false], |ctx| {
            app.handle_fs_key_input(ctx, 0, false);
        });
        let next = if action == KeyAction::VideoRotateCw {
            expected.rotate_cw()
        } else {
            expected.rotate_ccw()
        };
        assert_eq!(app.get_rotation(0), next, "a new press still rotates once");
        assert_eq!(probe.drain_video_rotation_commands(), vec![(0, next)]);
        assert_ne!(data_version(), after_press, "a new press saves again");
        assert!(app.video_zoom_state.is_none());
    }
}

#[cfg(windows)]
#[test]
fn video_rotation_1039_egui_context_menu_keeps_video_rotation_edges() {
    let _serial = crate::key_input::lock_test_input();
    for (action, modifiers) in [
        (KeyAction::VideoRotateCw, egui::Modifiers::NONE),
        (KeyAction::VideoRotateCcw, egui::Modifiers::SHIFT),
    ] {
        let (mut app, ctx) = video_key_fixture();
        app.fs_context_menu_idx = Some(0);
        key_frame(&ctx, egui::Key::R, modifiers, |ctx| {
            // The ordinary App/FS pass establishes ownership before invoking
            // this consumer. A missing owner makes every keymap call fail closed.
            app.keyboard_owner_for_pass(ctx);
            assert!(ctx.input(|input| input.key_pressed(egui::Key::R)));
            let _ = app.handle_video_input(ctx, 0, None);
            assert_eq!(app.get_rotation(0), Rotation::None);
            assert!(
                app.keymap.consume_action(ctx, action),
                "the open menu owns this edge"
            );
        });
        app.fs_context_menu_idx = None;
        key_frame(&ctx, egui::Key::R, modifiers, |ctx| {
            app.keyboard_owner_for_pass(ctx);
            let _ = app.handle_video_input(ctx, 0, None);
            assert!(!app.keymap.consume_action(ctx, action));
        });
        assert_eq!(
            app.get_rotation(0),
            if action == KeyAction::VideoRotateCw {
                Rotation::Cw90
            } else {
                Rotation::Cw270
            },
            "closing the menu restores the same shortcut"
        );
    }
}

#[cfg(windows)]
#[test]
fn video_rotation_1039_capture_request_snapshots_displayed_path_rotation_without_database_read() {
    let (mut app, _ctx) = video_key_fixture();
    let path = app.fs_video_player(0).unwrap().path().clone();
    let key = crate::adjustment_db::normalize_path(&path);
    app.update_rotation_page_owner([(key.clone(), Rotation::Cw270)]);
    // A navigation target's slot must not supply rotation for the old player.
    let target_path = app.tmp.path().join("next-video.mp4");
    app.items[0] = GridItem::Video(target_path.clone());
    app.update_rotation_page_owner([(
        crate::adjustment_db::normalize_path(&target_path),
        Rotation::Cw180,
    )]);
    let reads = crate::rotation_db::read_operations_for_test();
    let request = app.video_frame_capture_request(0).unwrap();
    assert_eq!(crate::rotation_db::read_operations_for_test(), reads);
    assert_eq!(request.0, path);
    assert_eq!(request.2, Rotation::Cw270);
    app.update_rotation_page_owner([(key, Rotation::Cw90)]);
    assert_eq!(
        request.2,
        Rotation::Cw270,
        "queued work keeps its request-time value"
    );
    assert_eq!(
        app.video_frame_capture_request(0).unwrap().2,
        Rotation::Cw90
    );
}
