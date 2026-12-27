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
                        Some(((id, idx), player.media_identity(), player.is_playing()))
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
                let cursor = (id != self.projected_viewer_context_id())
                    .then(|| self.fullscreen_cursor_state());
                // The registry rejects retiring/missing contexts. No activation or open.
                let _ = self.with_viewer_context(id, |app| {
                    if !app
                        .video_presentation_transition
                        .has_pending_terminal_close()
                    {
                        app.handle_native_video_toggle_play_command(ctx, idx);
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
    #[test]
    fn shared_media_grid_toggles_only_owner_and_restores_context() {
        let _input = crate::key_input::lock_test_input();
        for audio in [false, true] {
            let mut app = setup_app_for_test();
            let main = app.projected_viewer_context_id();
            let first = app.build_window_context_for_test(13361, |app| install(app, audio));
            let second = app.build_window_context_for_test(13362, |app| install(app, !audio));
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
                assert!(
                    app.with_viewer_context(first, |app| player(app).intent_playing())
                        .unwrap()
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
        app.toggle_other_media_playback(&ctx);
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
    fn shared_media_action_is_unassigned_global_and_assignable() {
        use crate::keymap::{
            KeyAction, KeyContext, KeyTrigger, Keymap, KeymapSettings, OperationScreenId as Screen,
        };
        let action = KeyAction::ToggleOtherMediaPlayback;
        assert!(KeyAction::all().contains(&action));
        assert_eq!(action.context(), KeyContext::Global);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert!(action.default_chords().is_empty());
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert!(Keymap::default_reference_ini().contains("# ToggleOtherMediaPlayback = none"));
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
                ctx.begin_pass(egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: Some(egui::Key::F16),
                        pressed: true,
                        repeat: blocked == "repeat",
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
