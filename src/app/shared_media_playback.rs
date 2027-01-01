//! One existing media owner, resolved afresh for every command. No focus changes.
use super::*;

/// Candidates are already in viewer_context_ids order and contain only live players.
fn select_media_target<T: Copy>(owner: Option<u64>, candidates: &[(T, u64, bool)]) -> Option<T> {
    owner
        .and_then(|owner| {
            candidates
                .iter()
                .find(|(_, identity, _)| *identity == owner)
        })
        .or_else(|| candidates.iter().find(|(_, _, playing)| *playing))
        .or_else(|| candidates.first())
        .map(|(target, _, _)| *target)
}

impl App {
    pub(crate) fn toggle_other_media_playback(&mut self, ctx: &egui::Context) {
        // Shared by physical keys and every assigned input, including native ingress.
        if !self.saved_position_clear_shortcuts_allowed() {
            return;
        }
        #[cfg(windows)]
        {
            let candidates: Vec<_> = self
                .viewer_context_ids()
                .into_iter()
                .filter_map(|id| {
                    if self.viewer_context_window(id).is_some_and(|window| {
                        self.detached_window_state(window) == Some(DetachedWindowState::Closing)
                    }) {
                        return None;
                    }
                    self.with_viewer_context_ref(id, |context| {
                        if context.media_playback_closing() {
                            return None;
                        }
                        let idx = context.fullscreen_idx()?;
                        let FsCacheEntry::Video { player, .. } = context.fs_cache().get(&idx)?
                        else {
                            return None;
                        };
                        if player.local_now_playing_finished() {
                            return None;
                        }
                        Some(((id, idx), player.media_identity(), player.intent_playing()))
                    })
                    .flatten()
                })
                .collect();
            let owner = match self.effetune.now_playing_owner() {
                Some(crate::effetune::NowPlayingOwner::Local(identity)) => Some(identity),
                _ => None,
            };
            if let Some((id, idx)) = select_media_target(owner, &candidates) {
                // Cursor visibility belongs to the foreground fullscreen, not the bundle.
                // Preserve it across background transport just as internal navigation does.
                let same_context = id == self.projected_viewer_context_id();
                let cursor = (!same_context).then(|| self.fullscreen_cursor_state());
                // The registry rejects retiring/missing contexts. No activation or open.
                let _ = self.with_viewer_context(id, |app| {
                    if !app
                        .video_presentation_transition
                        .has_pending_terminal_close()
                        && app.saved_position_clear_shortcuts_allowed()
                    {
                        // Egui music's VideoPlayPause does not update the cursor timer.
                        let music_cursor = (same_context
                            && app.fs_music_view_active(idx)
                            && !app.native_video_assigned_surface(idx))
                        .then(|| app.fullscreen_cursor_state());
                        app.handle_native_video_toggle_play_command(ctx, idx);
                        if let Some(cursor) = music_cursor {
                            app.restore_fullscreen_cursor_state(ctx, cursor);
                        }
                    }
                });
                if let Some(cursor) = cursor {
                    self.restore_fullscreen_cursor_state(ctx, cursor);
                }
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_media_target_priority_table() {
        let mixed = [(1, 11, false), (2, 22, true), (3, 33, true)];
        for (owner, expected) in [
            (Some(11), Some(1)),
            (Some(33), Some(3)),
            (Some(99), Some(2)),
            (None, Some(2)),
        ] {
            assert_eq!(select_media_target(owner, &mixed), expected);
        }
        assert_eq!(
            select_media_target(None, &[(1, 11, false), (2, 22, false)]),
            Some(1)
        );
        assert_eq!(
            select_media_target(Some(11), &[] as &[(u8, u64, bool)]),
            None
        );
        assert_eq!(select_media_target(None, &[] as &[(u8, u64, bool)]), None);
    }

    #[cfg(windows)]
    fn install(app: &mut App, audio: bool) {
        let path = PathBuf::from(if audio { "shared.mp3" } else { "shared.mp4" });
        let player = crate::video::VideoPlayer::local_ready_disconnected_for_test(path.clone());
        player.bind_playback_viewer_context(app.projected_viewer_context_id().serial());
        app.items = vec![if audio {
            GridItem::Audio(path)
        } else {
            GridItem::Video(path)
        }];
        app.fullscreen_idx = Some(0);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
    }

    #[cfg(windows)]
    fn player(app: &App) -> &crate::video::VideoPlayer {
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            panic!()
        };
        player
    }

    #[cfg(windows)]
    fn adopt_target(app: &mut App) -> super::ViewerContextId {
        app.build_window_context_for_test(13380, |app| {
            install(app, true);
            player(app)
                .confirm_playback_start_for_test(crate::video::PlaybackStartOrigin::NewSource);
            let identity = player(app).media_identity();
            let success = player(app).take_playback_success().unwrap();
            app.publish_mounted_local_now_playing(&[(0, identity, success)]);
        })
    }

    #[cfg(windows)]
    fn begin_space(ctx: &egui::Context, shift: bool) {
        ctx.begin_pass(egui::RawInput {
            focused: true,
            events: vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: Some(egui::Key::Space),
                pressed: true,
                repeat: false,
                modifiers: if shift {
                    egui::Modifiers::SHIFT
                } else {
                    egui::Modifiers::NONE
                },
            }],
            ..Default::default()
        });
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_default_shift_space_and_plain_space_have_separate_effects() {
        for surface in ["grid", "image", "music", "native"] {
            for shift in [false, true] {
                let mut app = setup_app_for_test();
                let target = adopt_target(&mut app);
                app.keymap = crate::keymap::Keymap::default();
                app.checked.clear();
                if matches!(surface, "music" | "native") {
                    install(&mut app, surface == "music");
                } else {
                    app.items = vec![GridItem::Image(PathBuf::from("space.png"))];
                    app.selected = Some(0);
                    app.fullscreen_idx = (surface == "image").then_some(0);
                    app.visible_indices = vec![0];
                    app.thumbnails = vec![ThumbnailState::Pending];
                }
                let source_playing =
                    matches!(surface, "music" | "native").then(|| player(&app).intent_playing());
                let ctx = egui::Context::default();
                begin_space(&ctx, shift);
                match surface {
                    "grid" => {
                        app.input_main_grid_shortcuts(&ctx, false);
                        app.handle_keyboard(&ctx);
                    }
                    "native" => {
                        app.handle_native_video_key_event(
                            &ctx,
                            0,
                            crate::video::native_window::NativeVideoKeyEvent {
                                receipt: crate::mouse_seek_debug::test_receipt(1),
                                virtual_key: 0x20,
                                scan_code: 0,
                                extended: false,
                                shift,
                                ctrl: false,
                                alt: false,
                                repeat: false,
                            },
                        );
                    }
                    _ => {
                        app.handle_fs_key_input(&ctx, 0, false);
                    }
                }
                assert_eq!(
                    app.with_viewer_context(target, |app| player(app).intent_playing())
                        .unwrap(),
                    !shift,
                    "{surface}: shift={shift}"
                );
                if let Some(before) = source_playing {
                    assert_eq!(
                        player(&app).intent_playing(),
                        if shift { before } else { !before },
                        "{surface}"
                    );
                } else {
                    assert_eq!(app.checked.contains(&0), !shift, "{surface}");
                }
                ctx.end_pass().drop_without_applying_deltas();
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_default_yields_to_user_grid_check_and_image_previous_page() {
        for image in [false, true] {
            let mut app = setup_app_for_test();
            let target = adopt_target(&mut app);
            app.items = vec![
                GridItem::Image(PathBuf::from("one.png")),
                GridItem::Image(PathBuf::from("two.png")),
            ];
            app.selected = Some(1);
            app.visible_indices = vec![0, 1];
            app.thumbnails = vec![ThumbnailState::Pending, ThumbnailState::Pending];
            app.checked.clear();
            app.fullscreen_idx = image.then_some(1);
            app.keymap = crate::keymap::Keymap::from_ini_str(if image {
                "[FsImage]\nFsPagePrev = Shift+Space\n"
            } else {
                "[Grid]\nGridToggleCheck = Shift+Space\n"
            });
            let ctx = egui::Context::default();
            begin_space(&ctx, true);
            if image {
                let action = app.handle_fs_key_input(&ctx, 1, false);
                assert_eq!(action.page_nav, crate::ui_fullscreen::FsPageNav::Delta(-1));
            } else {
                app.input_main_grid_shortcuts(&ctx, false);
                app.handle_keyboard(&ctx);
                assert!(app.checked.contains(&1));
            }
            assert!(
                app.with_viewer_context(target, |app| player(app).intent_playing())
                    .unwrap()
            );
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_grid_toggles_only_owner_and_restores_context() {
        let _input = crate::key_input::lock_test_input();
        for audio in [false, true] {
            let mut app = setup_app_for_test();
            let main = app.projected_viewer_context_id();
            let first = app.build_window_context_for_test(13361, |app| install(app, audio));
            let second = app.build_window_context_for_test(13362, |app| install(app, !audio));
            let first_before = app
                .with_viewer_context(first, |app| player(app).intent_playing())
                .unwrap();
            app.with_viewer_context(second, |app| {
                player(app)
                    .confirm_playback_start_for_test(crate::video::PlaybackStartOrigin::NewSource);
                let identity = player(app).media_identity();
                let success = player(app).take_playback_success().unwrap();
                app.publish_mounted_local_now_playing(&[(0, identity, success)]);
            })
            .unwrap();
            let owner = app.effetune.now_playing_owner();
            assert!(owner.is_some());
            app.items = vec![GridItem::Image(PathBuf::from("list.png"))];
            app.selected = Some(0);
            let foreground = app.last_active_detached_window_id;
            let selection = app.selected;
            let items = app.items.clone();
            let scroll = app.grid_scroll.offset();
            let cursor_activity = app.cursor_last_activity;
            app.keymap =
                crate::keymap::Keymap::from_ini_str("[Global]\nToggleOtherMediaPlayback = F16\n");
            let ctx = egui::Context::default();
            for expected in [false, true] {
                ctx.begin_pass(egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: Some(egui::Key::F16),
                        pressed: false,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                });
                ctx.end_pass().drop_without_applying_deltas();
                ctx.begin_pass(egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: Some(egui::Key::F16),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                });
                app.input_main_grid_shortcuts(&ctx, false);
                ctx.end_pass().drop_without_applying_deltas();
                assert_eq!(app.projected_viewer_context_id(), main);
                assert_eq!(app.last_active_detached_window_id, foreground);
                assert_eq!(app.selected, selection);
                assert_eq!(app.items, items);
                assert!(app.fullscreen_idx.is_none());
                assert_eq!(app.grid_scroll.offset(), scroll);
                assert_eq!(app.cursor_last_activity, cursor_activity);
                assert_eq!(app.effetune.now_playing_owner(), owner);
                assert_eq!(
                    app.with_viewer_context(second, |app| player(app).intent_playing())
                        .unwrap(),
                    expected
                );
                assert_eq!(
                    app.with_viewer_context(first, |app| player(app).intent_playing())
                        .unwrap(),
                    first_before
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_missing_and_finished_targets_do_not_open_selected_file() {
        let mut app = setup_app_for_test();
        let target = app.build_window_context_for_test(13364, |app| install(app, true));
        app.items = vec![GridItem::Audio(PathBuf::from("selected.mp3"))];
        app.selected = Some(0);
        app.with_viewer_context(target, |app| {
            let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() else {
                panic!()
            };
            player.shutdown();
        })
        .unwrap();
        let ctx = egui::Context::default();
        let before = app
            .with_viewer_context(target, |app| {
                (
                    player(app).media_identity(),
                    player(app).intent_playing(),
                    player(app).current_seek_serial(),
                )
            })
            .unwrap();
        app.toggle_other_media_playback(&ctx);
        assert_eq!(
            app.with_viewer_context(target, |app| (
                player(app).media_identity(),
                player(app).intent_playing(),
                player(app).current_seek_serial()
            ))
            .unwrap(),
            before
        );
        assert!(app.fullscreen_idx.is_none());
        assert!(app.fs_cache.is_empty());
        app.retire_context(target, "shared_media_test", |_| ())
            .unwrap();
        app.toggle_other_media_playback(&ctx);
        assert!(app.fullscreen_idx.is_none());
        assert!(app.fs_cache.is_empty());
        assert_eq!(app.selected, Some(0));
    }

    #[test]
    fn shared_media_action_defaults_to_shift_space_and_is_assignable() {
        use crate::keymap::{
            KeyAction, KeyContext, KeyTrigger, Keymap, KeymapSettings, OperationScreenId as Screen,
        };
        let action = KeyAction::ToggleOtherMediaPlayback;
        assert!(KeyAction::all().contains(&action));
        assert_eq!(action.context(), KeyContext::Global);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(
            Keymap::default().ui_chord_label(action).as_deref(),
            Some("Shift+Space")
        );
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert!(
            Keymap::default_reference_ini().contains("# ToggleOtherMediaPlayback = Shift+Space")
        );
        let bound = Keymap::from_ini_str("[Global]\nToggleOtherMediaPlayback = F16\n");
        let restored = Keymap::from_settings(&KeymapSettings::from_keymap(&bound));
        assert_eq!(
            restored.effective_chords(action),
            bound.effective_chords(action)
        );
        for screen in [
            Screen::Grid,
            Screen::Image,
            Screen::Video,
            Screen::PageOverview,
        ] {
            for input in crate::assigned_route::AssignmentInput::all() {
                let route = crate::assigned_route::assigned_route(
                    &crate::ring_shortcut::RingActionId::Key(action),
                    screen,
                    input,
                    &Screen::all().collect::<Vec<_>>(),
                );
                assert!(route.selectable.is_ok(), "{screen:?} {input:?}");
                assert!(route.execution.is_ok(), "{screen:?} {input:?}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_closing_target_keeps_transport() {
        let mut app = setup_app_for_test();
        let target = app.build_window_context_for_test(13365, |app| install(app, true));
        app.update_detached_window_runtime_flags(13365, false, "shared_media_test");
        app.transition_detached_window_state(
            13365,
            DetachedWindowState::Closing,
            "shared_media_test",
        );
        assert_eq!(
            app.detached_window_state(13365),
            Some(DetachedWindowState::Closing)
        );
        let before = app
            .with_viewer_context(target, |app| {
                (
                    player(app).intent_playing(),
                    player(app).current_seek_serial(),
                )
            })
            .unwrap();
        app.toggle_other_media_playback(&egui::Context::default());
        assert_eq!(
            app.with_viewer_context(target, |app| (
                player(app).intent_playing(),
                player(app).current_seek_serial()
            ))
            .unwrap(),
            before
        );
        assert!(app.fullscreen_idx.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_ring_grid_toggles_once() {
        let mut app = setup_app_for_test();
        let target = app.build_window_context_for_test(13366, |app| install(app, true));
        let before = app
            .with_viewer_context(target, |app| player(app).intent_playing())
            .unwrap();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        for expected in [!before, before] {
            app.apply_ring_action(
                &ctx,
                crate::ring_shortcut::RingShortcutContext::Grid,
                crate::ring_shortcut::RingActionId::Key(KeyAction::ToggleOtherMediaPlayback),
                "shared-media-ring",
            );
            assert_eq!(
                app.with_viewer_context(target, |app| player(app).intent_playing())
                    .unwrap(),
                expected
            );
        }
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_prefers_play_intent_while_buffering() {
        let mut app = setup_app_for_test();
        let first = app.build_window_context_for_test(13368, |app| install(app, true));
        let second = app.build_window_context_for_test(13369, |app| {
            install(app, true);
            player(app).set_playing_with_origin(true, crate::video::PlaybackStartOrigin::UserPlay);
            assert!(player(app).intent_playing());
            assert!(!player(app).is_playing());
        });
        assert!(app.effetune.now_playing_owner().is_none());
        let first_before = app
            .with_viewer_context(first, |app| player(app).intent_playing())
            .unwrap();
        app.toggle_other_media_playback(&egui::Context::default());
        assert!(
            !app.with_viewer_context(second, |app| player(app).intent_playing())
                .unwrap()
        );
        assert_eq!(
            app.with_viewer_context(first, |app| player(app).intent_playing())
                .unwrap(),
            first_before
        );
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_remote_assignment_ignores_main_text_focus() {
        use super::super::assigned_action::{
            AssignedOutcome, AssignedPress, AssignedSurface, RingScriptPhase,
        };
        let mut app = setup_app_for_test();
        let target = app.build_window_context_for_test(13367, |app| {
            install(app, true);
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
        });
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        let text = egui::Id::unique("main-text");
        egui::text_edit::TextEditState::default().store(&ctx, text);
        ctx.memory_mut(|m| m.request_focus(text));
        let press = AssignedPress {
            surface: AssignedSurface::Music,
            screen: crate::keymap::OperationScreenId::Video,
            action: KeyAction::ToggleOtherMediaPlayback,
            operation_id: None,
            repeat: false,
            source: "shared-media-ring-remote",
        };
        app.with_viewer_context(target, |app| {
            assert!(app.assigned_remote_target(&ctx, press).is_some());
            assert!(ctx.text_edit_focused());
            let before = player(app).intent_playing();
            assert!(matches!(
                app.run_assigned_action(&ctx, press, RingScriptPhase::BeforeRender),
                AssignedOutcome::Executed { .. }
            ));
            assert_eq!(player(app).intent_playing(), !before);
        })
        .unwrap();
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_eof_replays_like_local_play_key() {
        let mut app = setup_app_for_test();
        install(&mut app, true);
        let ctx = egui::Context::default();
        for shared in [false, true] {
            install(&mut app, true);
            player(&app)
                .confirm_playback_start_for_test(crate::video::PlaybackStartOrigin::NewSource);
            let FsCacheEntry::Video {
                player: eof_player, ..
            } = app.fs_cache.get_mut(&0).unwrap()
            else {
                panic!()
            };
            eof_player.set_duration_for_test(30.0);
            eof_player.set_position_for_test(30.0);
            player(&app).set_loop_enabled(false);
            player(&app).mark_eof_for_test(30.0);
            assert!(player(&app).is_at_eof());
            let serial = player(&app).current_seek_serial();
            if shared {
                app.toggle_other_media_playback(&ctx);
            } else {
                app.handle_native_video_toggle_play_command(&ctx, 0);
            }
            assert!(player(&app).intent_playing());
            assert!(player(&app).current_seek_serial() > serial);
            assert_eq!(player(&app).position_secs(), 0.0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_cursor_matches_local_play_key() {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        for audio in [false, true] {
            let mut expected = None;
            for shared in [false, true] {
                install(&mut app, audio);
                app.cursor_last_activity = None;
                app.cursor_hide_reason = Some(crate::ui_fullscreen::FsCursorHide::Idle);
                if shared {
                    app.toggle_other_media_playback(&ctx);
                } else {
                    let surface = if audio {
                        VideoKeyActionSurface::EguiMusic
                    } else {
                        VideoKeyActionSurface::Native
                    };
                    assert!(matches!(
                        app.execute_video_key_action(&ctx, 0, KeyAction::VideoPlayPause, surface),
                        VideoKeyActionResult::Accepted(_)
                    ));
                }
                let cursor = (app.cursor_last_activity.is_some(), app.cursor_hide_reason);
                if shared {
                    assert_eq!(Some(cursor), expected);
                } else {
                    expected = Some(cursor);
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_background_music_does_not_receive_foreground_cursor_hide() {
        let mut app = setup_app_for_test();
        let music = app.build_window_context_for_test(13370, |app| {
            install(app, true);
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
        });
        let music_viewport = app
            .with_viewer_context(music, |app| {
                assert!(app.fs_music_view_active(0));
                assert!(!app.native_video_assigned_surface(0));
                app.fullscreen_viewport_id()
            })
            .unwrap();
        let image = app.build_window_context_for_test(13371, |app| {
            app.items = vec![GridItem::Image(PathBuf::from("foreground.png"))];
            app.fullscreen_idx = Some(0);
            app.selected = Some(0);
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
        });
        app.mount_foreground_context_for_test(image);
        let image_viewport = app.fullscreen_viewport_id();
        assert_ne!(image_viewport, music_viewport);
        app.cursor_last_activity = Some(std::time::Instant::now());
        app.cursor_hide_reason = Some(crate::ui_fullscreen::FsCursorHide::Idle);
        let cursor_before = (app.cursor_last_activity, app.cursor_hide_reason);
        let items_before = app.items.clone();
        let selected_before = app.selected;
        let scroll_before = app.grid_scroll.offset();
        let foreground_before = app.last_active_detached_window_id;
        let playing_before = app
            .with_viewer_context(music, |app| player(app).intent_playing())
            .unwrap();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.begin_pass(Default::default());
        for viewport in [image_viewport, music_viewport] {
            ctx.show_viewport_deferred(viewport, Default::default(), |_, _| {});
        }
        app.toggle_other_media_playback(&ctx);
        let output = ctx.end_pass();
        assert!(
            !output.viewport_output[&music_viewport]
                .commands
                .iter()
                .any(|command| { matches!(command, egui::ViewportCommand::CursorVisible(false)) }),
            "the foreground image's hidden cursor must never be published to the music viewport"
        );
        assert!(
            output.viewport_output[&image_viewport]
                .commands
                .iter()
                .any(|command| { matches!(command, egui::ViewportCommand::CursorVisible(false)) })
        );
        assert_eq!(app.projected_viewer_context_id(), image);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(
            (app.cursor_last_activity, app.cursor_hide_reason),
            cursor_before
        );
        assert_eq!(app.items, items_before);
        assert_eq!(app.selected, selected_before);
        assert_eq!(app.grid_scroll.offset(), scroll_before);
        assert_eq!(app.last_active_detached_window_id, foreground_before);
        assert_eq!(
            app.with_viewer_context(music, |app| player(app).intent_playing())
                .unwrap(),
            !playing_before
        );
        output.drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_music_modals_block_key_ring_assignment_and_native() {
        use super::super::assigned_action::{AssignedPress, AssignedSurface, RingScriptPhase};
        for modal in ["normalize", "rename", "bulk"] {
            let mut app = setup_app_for_test();
            install(&mut app, true);
            let path = player(&app).path().clone();
            match modal {
                "rename" => {
                    app.music_bookmark_title_edit =
                        Some(crate::video::native_presenter::NativeBookmarkTitleEdit {
                            id: 1,
                            title: "bookmark".into(),
                            request_focus: true,
                        })
                }
                "bulk" => app.music_bulk_bookmark_dialog = Some(Default::default()),
                _ => {
                    let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap()
                    else {
                        panic!()
                    };
                    player.set_opened_audio_stream_for_test(1, 1);
                    app.playback_preparation = Some(prep::PlaybackPreparation {
                        owner_context_id: app.projected_viewer_context_id(),
                        fs_idx: 0,
                        file_path: path,
                        stream_index: 1,
                        resume_owed: false,
                        step: prep::PreparationStep::Normalize(prep::NormalizeScan {
                            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                            progress: Arc::new(
                                crate::video::normalize_scanner::NormalizeScanProgress::default(),
                            ),
                            rx: mpsc::channel().1,
                            target_lufs_milli: -14_000,
                            provisional_result: None,
                            _join: Some(std::thread::spawn(|| {})),
                        }),
                    });
                }
            }
            assert!(!app.saved_position_clear_shortcuts_allowed(), "{modal}");
            let ctx = egui::Context::default();
            app.keymap =
                crate::keymap::Keymap::from_ini_str("[Global]\nToggleOtherMediaPlayback = F16\n");
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F16,
                    physical_key: Some(egui::Key::F16),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            });
            let before = (
                player(&app).intent_playing(),
                player(&app).current_seek_serial(),
            );
            let assert_scan_still_paused = |app: &App| {
                if modal == "normalize" {
                    assert!(
                        !app.playback_preparation
                            .as_ref()
                            .expect("scan must remain active")
                            .resume_owed
                    );
                }
            };
            assert!(!player(&app).local_now_playing_finished());
            assert!(!app.consume_global_view_shortcuts(&ctx));
            assert_scan_still_paused(&app);
            app.run_assigned_action(
                &ctx,
                AssignedPress {
                    surface: AssignedSurface::Music,
                    screen: crate::keymap::OperationScreenId::Video,
                    action: KeyAction::ToggleOtherMediaPlayback,
                    operation_id: None,
                    repeat: false,
                    source: "shared-media-modal",
                },
                RingScriptPhase::DrawOwned,
            );
            assert_eq!(
                (
                    player(&app).intent_playing(),
                    player(&app).current_seek_serial()
                ),
                before,
                "{modal}: assignment"
            );
            assert_scan_still_paused(&app);
            app.apply_ring_action(
                &ctx,
                crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
                crate::ring_shortcut::RingActionId::Key(KeyAction::ToggleOtherMediaPlayback),
                "shared-media-modal",
            );
            assert_eq!(
                (
                    player(&app).intent_playing(),
                    player(&app).current_seek_serial()
                ),
                before,
                "{modal}: ring"
            );
            assert_scan_still_paused(&app);
            app.handle_native_video_key_event(
                &ctx,
                0,
                crate::video::native_window::NativeVideoKeyEvent {
                    receipt: crate::mouse_seek_debug::test_receipt(1),
                    virtual_key: 0x7f,
                    scan_code: 0,
                    extended: false,
                    shift: false,
                    ctrl: false,
                    alt: false,
                    repeat: false,
                },
            );
            assert_eq!(
                (
                    player(&app).intent_playing(),
                    player(&app).current_seek_serial()
                ),
                before,
                "{modal}: native"
            );
            assert_scan_still_paused(&app);
            app.toggle_other_media_playback(&ctx);
            assert_eq!(
                (
                    player(&app).intent_playing(),
                    player(&app).current_seek_serial()
                ),
                before,
                "{modal}"
            );
            assert_scan_still_paused(&app);
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[cfg(windows)]
    #[test]
    fn shared_media_global_input_blocks_text_modal_and_repeat() {
        use crate::keyboard_input::{KeyboardOwner, TextInputPhase};
        let _input = crate::key_input::lock_test_input();
        for surface in ["grid", "image", "music"] {
            for blocked in ["text", "ime", "modal", "repeat", "none"] {
                let mut app = setup_app_for_test();
                let target = app.build_window_context_for_test(13363, |app| {
                    install(app, true);
                    player(app).confirm_playback_start_for_test(
                        crate::video::PlaybackStartOrigin::NewSource,
                    );
                    let identity = player(app).media_identity();
                    let success = player(app).take_playback_success().unwrap();
                    app.publish_mounted_local_now_playing(&[(0, identity, success)]);
                });
                if surface == "music" {
                    install(&mut app, true);
                }
                if surface == "image" {
                    app.items = vec![GridItem::Image(PathBuf::from("image.png"))];
                    app.fullscreen_idx = Some(0);
                    app.cursor_hide_reason = Some(crate::ui_fullscreen::FsCursorHide::Idle);
                }
                let source_cursor = (app.cursor_last_activity, app.cursor_hide_reason);
                let source_index = app.fullscreen_idx;
                app.keymap = crate::keymap::Keymap::from_ini_str(
                    "[Global]\nToggleOtherMediaPlayback = F16\n",
                );
                let ctx = egui::Context::default();
                if blocked == "repeat" {
                    ctx.begin_pass(egui::RawInput {
                        focused: true,
                        events: vec![egui::Event::Key {
                            key: egui::Key::F16,
                            physical_key: Some(egui::Key::F16),
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    });
                    ctx.end_pass().drop_without_applying_deltas();
                }
                ctx.begin_pass(egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: Some(egui::Key::F16),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                });
                if blocked == "modal" {
                    app.show_preferences = true;
                }
                if matches!(blocked, "text" | "ime") {
                    crate::keyboard_input::cache_keyboard_owner(
                        &ctx,
                        KeyboardOwner::TextInput {
                            viewport: ctx.viewport_id(),
                            widget_id: egui::Id::unique("shared-media-text"),
                            phase: if blocked == "ime" {
                                TextInputPhase::ImeComposing
                            } else {
                                TextInputPhase::Focused
                            },
                        },
                    );
                }
                if surface == "grid" {
                    app.input_main_grid_shortcuts(&ctx, false);
                } else {
                    app.handle_fs_key_input(&ctx, 0, false);
                }
                assert_eq!(app.fullscreen_idx, source_index);
                assert_eq!(
                    (app.cursor_last_activity, app.cursor_hide_reason),
                    source_cursor
                );
                assert_eq!(
                    app.with_viewer_context(target, |app| player(app).intent_playing())
                        .unwrap(),
                    blocked != "none",
                    "{surface} {blocked}"
                );
                ctx.end_pass().drop_without_applying_deltas();
            }
        }
    }
}

#[cfg(all(test, windows))]
use crate::app::playback_preparation as prep;
