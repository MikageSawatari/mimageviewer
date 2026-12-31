// Reuse the music HUD fixture and its actual draw; add the production input owner
// before paint so widget ownership spans the same passes as the application.
use crate::settings::FullscreenPrimaryClickMode;

#[test]
fn timeline_marker_1360_actual_music_view_sources() {
    use crate::ui_music_timeline::TimelineMarkerKind;
    let _input = crate::key_input::lock_test_input();
    for video_audio in [false,true] {
        let (mut app,ctx) = music_click_1211_fixture(video_audio,false);
        let path = app.fs_video_player(0).unwrap().path().clone();
        app.music_bookmarks_loaded_for = Some(path.clone());
        app.music_bookmarks = vec![crate::video_bookmarks::VideoBookmarkMeta {
            id:1,pts_secs:40.0,title:Some("current bookmark".into()),
        }];
        if let Some(FsCacheEntry::Video { player,.. }) = app.fs_cache.get_mut(&0) {
            player.set_chapters_for_test(&[60.0]);
        }
        let read = || ctx.data(|d| d.get_temp::<Vec<(f64,TimelineMarkerKind,Option<String>)>>(
            egui::Id::unique("timeline_marker_1360_input"))).unwrap();
        music_click_1211_frame(&mut app,&ctx,egui::vec2(820.0,600.0),vec![]);
        let markers = read();
        assert!(markers.contains(&(40.0,TimelineMarkerKind::Bookmark,Some("current bookmark".into()))));
        assert!(markers.contains(&(60.0,TimelineMarkerKind::Chapter,None)));
        // Directly exercise the production source gate: the actual draw would
        // reload bookmarks before reaching it and could hide a missing check.
        app.music_bookmarks_loaded_for = Some(path.with_extension("old"));
        let player = app.fs_video_player(0).unwrap();
        let stale: Vec<_> = crate::ui_music_timeline::music_timeline_markers_for_source(
            Some(player.path().as_path()), app.music_bookmarks_loaded_for.as_deref(),
            &app.music_bookmarks, &player.info().unwrap().chapters,
        ).collect();
        assert!(!stale.iter().any(|m| m.kind == TimelineMarkerKind::Bookmark));
        assert!(stale.iter().any(|m| m.kind == TimelineMarkerKind::Chapter));
    }
}

fn music_click_1211_button(pos: egui::Pos2, down: bool, touch: bool) -> Vec<egui::Event> {
    if !touch {
        return button(pos, down, false);
    }
    thread_local! {
        static CONTACT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    let id = CONTACT.with(|contact| {
        if down {
            contact.set(contact.get() + 1);
        }
        contact.get()
    });
    let mut events = vec![egui::Event::Touch {
        device_id: egui::TouchDeviceId(1352),
        id: egui::TouchId(id),
        phase: if down {
            egui::TouchPhase::Start
        } else {
            egui::TouchPhase::End
        },
        pos,
        force: None,
    }];
    if down {
        events.push(egui::Event::PointerMoved(pos));
    }
    events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: down,
        modifiers: egui::Modifiers::NONE,
    });
    if !down {
        events.push(egui::Event::PointerGone);
    }
    events
}

pub(super) fn music_click_1211_fixture(
    video_audio: bool,
    locked: bool,
) -> (crate::app::AppTestEnvForTest, egui::Context) {
    let (mut app, ctx) = fixture();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    let path = app.tmp.path().join(if video_audio {
        "click.mp4"
    } else {
        "click.flac"
    });
    super::music_overflow_tests::install_fixture_media(&mut app, path);
    app.video_audio_mode = video_audio.then_some(0);
    app.fs_info_panel.locked = locked;
    app.settings.fullscreen_navigator_visible = false;
    app.settings.ring_shortcuts.short_right_click_video =
        crate::ring_shortcut::ViewerShortRightClickAction::None;
    app.settings.ring_shortcuts.mouse_buttons_video.middle =
        crate::ring_shortcut::RingActionId::None;
    app.fs_focus_regained_at = None;
    page_turn::install(&ctx);
    install_fs_navigator_input_tracking(&ctx);
    assert!(app.fs_music_view_active(0));
    (app, ctx)
}

fn music_click_1211_frame(
    app: &mut App,
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> Probe {
    let probe = frame_impl(app, ctx, size, events, true);
    assert_eq!(app.fullscreen_idx, Some(0));
    probe
}

fn music_click_1211_click(
    app: &mut App,
    ctx: &egui::Context,
    size: egui::Vec2,
    pos: egui::Pos2,
    touch: bool,
) {
    for down in [true, false] {
        music_click_1211_frame(app, ctx, size, music_click_1211_button(pos, down, touch));
    }
}

fn music_click_1211_state(app: &App) -> (bool, f64) {
    let player = app.fs_video_player(0).unwrap();
    // The disconnected decoder cannot complete a seek. Inspect the real player's
    // accepted seek position, including a coalesced request, rather than faking
    // decoder completion or changing the clock in response to the click.
    (
        player.intent_playing(),
        player.user_seek_base_secs_for_test(),
    )
}

fn music_click_1211_geometry(
    ctx: &egui::Context,
) -> (egui::Rect, egui::Rect, egui::Rect, f32, f32) {
    ctx.data(|data| data.get_temp(egui::Id::unique("music_click_1211_timeline_geometry")))
        .unwrap()
}

#[test]
fn stem_1406_music_volume_popup_right_click_only_opens_menu() {
    use crate::ring_shortcut::{RightDragContext, RightDragMode, ViewerShortRightClickAction};
    use crate::video::playback_controls::{PlaybackChildKind, PlaybackControlPlace, PlaybackPopup};
    let _input = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for video_audio in [false, true] {
        for part in [false, true] {
            for (width, place) in [(1200.0, PlaybackControlPlace::Bar), (360.0, PlaybackControlPlace::Panel)] {
                for (slider, enabled) in [(false, false), (false, true), (true, true)] {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let (mut app, ctx) = music_click_1211_fixture(video_audio, false);
                        app.settings.ring_shortcuts.set_right_drag_mode(RightDragContext::VideoFullscreen, RightDragMode::Disabled);
                        app.settings.ring_shortcuts.set_viewer_short_right_click_action(RightDragContext::VideoFullscreen, ViewerShortRightClickAction::ContextMenu);
                        app.settings.audio_normalize_enabled = enabled;
                        app.settings.audio_normalize_boost_level = 60;
                        app.stem_setup.part_model_for_test(true);
                        app.settings.audio_stem_enabled = enabled;
                        app.settings.audio_stem_vocal_levels = [60, 80];
                        app.sync_part_configuration();
                        app.fs_video_player(0).unwrap().set_playing(false);
                        let size = egui::vec2(width, 614.0);
                        let mut probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
                        for _ in 0..4 {
                            probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
                        }
                        if place == PlaybackControlPlace::Panel {
                            music_click_1211_click(&mut app, &ctx, size, probe.more.center(), false);
                            for _ in 0..4 {
                                probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
                            }
                        }
                        let id = probe.scope.with((if part { "music_hud_part" } else { "music_hud_normalize" }, 0usize));
                        let id = if place == PlaybackControlPlace::Panel { id.with("overflow_panel") } else { id };
                        let mut pos = ctx.read_response(id).unwrap().rect.center();
                        if slider {
                            music_click_1211_click(&mut app, &ctx, size, pos, false);
                            for _ in 0..4 { music_click_1211_frame(&mut app, &ctx, size, vec![]); }
                            let kind = if part { PlaybackChildKind::Part } else { PlaybackChildKind::Norm };
                            assert_eq!(app.music_playback_popup, PlaybackPopup::child(kind, place));
                            let popup_id = id.with("popup");
                            let level = if part { popup_id.with(("level", crate::stem::StemMode::Vocals.index(), 0usize)) } else { popup_id.with("level") };
                            pos = ctx.read_response(level).unwrap().rect.center();
                        }
                        let mut menu_edges = Vec::new();
                        for pressed in [true, false] {
                            music_click_1211_frame(&mut app, &ctx, size, vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Secondary, modifiers: egui::Modifiers::NONE }
                            ]);
                            menu_edges.push(app.fs_context_menu_idx);
                        }
                        assert_eq!(menu_edges, vec![None, Some(0)]);
                        assert_eq!(app.settings.audio_normalize_enabled, enabled);
                        assert_eq!(app.settings.audio_stem_enabled, enabled);
                        assert_eq!(app.settings.audio_normalize_boost_level, 60);
                        assert_eq!(app.settings.audio_stem_vocal_levels, [60, 80]);
                    }));
                    if let Err(error) = result {
                        failures.push(format!("video_audio={video_audio} part={part} place={place:?} slider={slider} enabled={enabled}: {}", error.downcast_ref::<String>().map(String::as_str).or_else(|| error.downcast_ref::<&str>().copied()).unwrap_or("panic")));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn stem_1406_music_volume_popup_primary_controls_remain() {
    use crate::video::normalize_types::{NormalizeMeasurement, NormalizeResult};
    use crate::video::playback_controls::{PlaybackChildKind, PlaybackControlPlace, PlaybackPopup};
    let _input = crate::key_input::lock_test_input();
    let mut failures = Vec::new();
    for part in [false, true] {
        for (width, place) in [(1200.0, PlaybackControlPlace::Bar), (360.0, PlaybackControlPlace::Panel)] {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (mut app, ctx) = music_click_1211_fixture(false, false);
                app.stem_setup.part_model_for_test(true);
                app.settings.audio_normalize_enabled = false;
                app.settings.audio_stem_enabled = false;
                app.settings.audio_stem_vocal_levels = [60, 80];
                app.sync_part_configuration();
                app.fs_video_player(0).unwrap().set_playing(false);
                // Use a cached measurement so enabling Norm exercises its real
                // checkbox handler without starting a decoder/measurement worker.
                if !part {
                    let player = app.fs_video_player(0).unwrap();
                    let path = player.path().to_path_buf();
                    let stream = player.applied_audio_stream_index().unwrap();
                    std::fs::write(&path, b"cached normalization fixture").unwrap();
                    let result = NormalizeMeasurement::without_range(NormalizeResult {
                        gain_db: -1.9, integrated_lufs: -12.1, true_peak_db: -4.0,
                        target_lufs_milli: app.settings.clamped_audio_normalize_target_lufs_milli(),
                    });
                    app.audio_normalize_db.as_ref().unwrap().upsert(&path, stream, &result).unwrap().unwrap();
                }
                let size = egui::vec2(width, 614.0);
                let mut probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
                for _ in 0..4 { probe = music_click_1211_frame(&mut app, &ctx, size, vec![]); }
                if place == PlaybackControlPlace::Panel {
                    music_click_1211_click(&mut app, &ctx, size, probe.more.center(), false);
                    for _ in 0..4 { probe = music_click_1211_frame(&mut app, &ctx, size, vec![]); }
                }
                let id = probe.scope.with((if part { "music_hud_part" } else { "music_hud_normalize" }, 0usize));
                let id = if place == PlaybackControlPlace::Panel { id.with("overflow_panel") } else { id };
                let pos = ctx.read_response(id).unwrap().rect.center();
                music_click_1211_click(&mut app, &ctx, size, pos, false);
                for _ in 0..4 { music_click_1211_frame(&mut app, &ctx, size, vec![]); }
                let kind = if part { PlaybackChildKind::Part } else { PlaybackChildKind::Norm };
                assert_eq!(app.music_playback_popup, PlaybackPopup::child(kind, place));
                let enabled = |app: &App| if part { app.settings.audio_stem_enabled } else { app.settings.audio_normalize_enabled };
                assert!(enabled(&app));
                let check = ctx.read_response(id.with("popup").with("enable")).unwrap().rect.center();
                music_click_1211_click(&mut app, &ctx, size, check, false);
                assert!(!enabled(&app));
                for _ in 0..4 { music_click_1211_frame(&mut app, &ctx, size, vec![]); }
                let check = ctx.read_response(id.with("popup").with("enable")).unwrap().rect.center();
                music_click_1211_click(&mut app, &ctx, size, check, false);
                assert!(enabled(&app));
                assert!(app.fs_context_menu_idx.is_none());
            }));
            if let Err(error) = result {
                failures.push(format!("part={part} place={place:?}: {}", error.downcast_ref::<String>().map(String::as_str).or_else(|| error.downcast_ref::<&str>().copied()).unwrap_or("panic")));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn music_click_1211_background_matrix() {
    let _input = crate::key_input::lock_test_input();
    for video_audio in [false, true] {
        for enabled in [false, true] {
            for playing in [false, true] {
                for mode in [
                    FullscreenPrimaryClickMode::PageTurn,
                    FullscreenPrimaryClickMode::DoubleClickClose,
                ] {
                    for width in [360.0, 640.0] {
                        let (mut app, ctx) = music_click_1211_fixture(video_audio, false);
                        let size = egui::vec2(width, 600.0);
                        app.settings.video_click_toggles_playback = enabled;
                        app.settings.fullscreen_primary_click = mode;
                        // Music ignores residual image transforms, even on double clicks.
                        app.fs_zoom = 2.0;
                        app.fs_pan = egui::vec2(40.0, 20.0);
                        let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
                        for fraction in [0.1, 0.5, 0.9] {
                            app.fs_video_player(0).unwrap().set_playing(playing);
                            let before = music_click_1211_state(&app);
                            let pos = egui::pos2(width * fraction, probe.painted_hud.top() - 35.0);
                            music_click_1211_click(&mut app, &ctx, size, pos, false);
                            assert_eq!(music_click_1211_state(&app), (playing ^ enabled, before.1));
                            assert_eq!(app.fs_zoom, 2.0);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn music_click_1211_waveform_seek_drag_and_margins() {
    let _input = crate::key_input::lock_test_input();
    for locked in [false, true] {
        for enabled in [false, true] {
            let (mut app, ctx) = music_click_1211_fixture(false, locked);
            let size = egui::vec2(820.0, 600.0);
            app.settings.video_click_toggles_playback = enabled;
            music_click_1211_frame(&mut app, &ctx, size, vec![]);
            let (_, graph, _, row_h, gap) = music_click_1211_geometry(&ctx);
            let pos = graph.min + egui::vec2(graph.width() * 0.7, 20.0);
            let playing = music_click_1211_state(&app).0;
            music_click_1211_click(&mut app, &ctx, size, pos, false);
            assert_ne!(music_click_1211_state(&app).1, 30.0);
            assert_eq!(music_click_1211_state(&app).0, playing);
            let before = music_click_1211_state(&app).1;
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                music_click_1211_button(pos, true, false),
            );
            let target = pos - egui::vec2(45.0, 0.0);
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                vec![egui::Event::PointerMoved(target)],
            );
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                music_click_1211_button(target, false, false),
            );
            assert_ne!(music_click_1211_state(&app).1, before);
            assert_eq!(music_click_1211_state(&app).0, playing);
            // Pausing drops a seek still being coalesced (shared toggle_play behaviour), and
            // the disconnected decoder never completes one. Start the margins without one.
            app.fs_video_player(0).unwrap().seek_with_play_state(
                12.0,
                false,
                crate::video::SeekOrigin::User,
            );
            // Time column and inter-row gap belong to the timeline widget.
            for pos in [
                egui::pos2(graph.left() - 8.0, graph.top() + 20.0),
                graph.min + egui::vec2(40.0, row_h + gap * 0.5),
            ] {
                let before = music_click_1211_state(&app);
                music_click_1211_click(&mut app, &ctx, size, pos, false);
                assert_eq!(music_click_1211_state(&app), (before.0 ^ enabled, before.1));
            }
        }
    }
}

#[test]
fn music_click_1211_short_track_margins_and_touch() {
    let _input = crate::key_input::lock_test_input();
    for enabled in [false, true] {
        for touch in [false, true] {
            let (mut app, ctx) = music_click_1211_fixture(false, false);
            app.settings.video_click_toggles_playback = enabled;
            if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
                player.set_duration_for_test(5.0);
                player.set_position_for_test(2.0);
            }
            let size = egui::vec2(820.0, 600.0);
            music_click_1211_frame(&mut app, &ctx, size, vec![]);
            let (_, graph, clip, row_h, _) = music_click_1211_geometry(&ctx);
            for pos in [
                egui::pos2(graph.right() - 50.0, graph.top() + 20.0),
                egui::pos2(
                    graph.center().x,
                    (graph.top() + row_h + 10.0).min(clip.bottom() - 3.0),
                ),
            ] {
                let before = music_click_1211_state(&app);
                music_click_1211_click(&mut app, &ctx, size, pos, touch);
                assert_eq!(music_click_1211_state(&app), (before.0 ^ enabled, before.1));
            }
        }
    }
}

#[test]
fn music_click_1211_hud_button_and_bar_gaps() {
    let _input = crate::key_input::lock_test_input();
    for width in [360.0, 640.0, 1400.0] {
        let (mut app, ctx) = music_click_1211_fixture(true, false);
        let size = egui::vec2(width, 600.0);
        let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let before = music_click_1211_state(&app);
        music_click_1211_click(&mut app, &ctx, size, probe.play.center(), false);
        assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
        for pos in [
            egui::pos2(width * 0.5, 2.0),
            egui::pos2(width * 0.5, size.y - 2.0),
        ] {
            let before = music_click_1211_state(&app);
            music_click_1211_click(&mut app, &ctx, size, pos, false);
            assert_eq!(music_click_1211_state(&app), before);
        }
    }
}

#[test]
fn music_click_1211_popup_open_next_press_dismiss_and_next_click() {
    let _input = crate::key_input::lock_test_input();
    for locked in [false, true] {
        for touch in [false, true] {
            for waveform in [false, true] {
                for speed in [false, true] {
                    let (mut app, ctx) = music_click_1211_fixture(false, locked);
                    let size = egui::vec2(if speed { 1400.0 } else { 640.0 }, 600.0);
                    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
                    let opener = if speed { probe.speed } else { probe.more };
                    assert!(opener.is_positive());
                    music_click_1211_click(&mut app, &ctx, size, opener.center(), touch);
                    assert!(app.music_playback_popup.is_open());
                    let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
                    let pos = if waveform {
                        graph.min + egui::vec2(80.0, 20.0)
                    } else {
                        egui::pos2(100.0, probe.painted_hud.top() - 35.0)
                    };
                    let before = music_click_1211_state(&app);
                    // No empty paint between opening the popup and pressing outside it.
                    music_click_1211_click(&mut app, &ctx, size, pos, touch);
                    assert!(!app.music_playback_popup.is_open());
                    assert_eq!(music_click_1211_state(&app), before);
                    music_click_1211_click(&mut app, &ctx, size, pos, touch);
                    let after = music_click_1211_state(&app);
                    if waveform {
                        assert_ne!(after.1, before.1);
                        assert_eq!(after.0, before.0);
                    } else {
                        assert_eq!(after, (!before.0, before.1));
                    }
                }
            }
        }
    }
}

#[test]
fn music_click_1211_repeated_and_batched_clicks_and_eof() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, false);
    let size = egui::vec2(820.0, 600.0);
    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
    let pos = egui::pos2(410.0, probe.painted_hud.top() - 35.0);
    let before = music_click_1211_state(&app);
    music_click_1211_click(&mut app, &ctx, size, pos, false);
    assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
    music_click_1211_click(&mut app, &ctx, size, pos, false);
    assert_eq!(music_click_1211_state(&app), before);
    let events = (0..2)
        .flat_map(|_| {
            music_click_1211_button(pos, true, false)
                .into_iter()
                .chain(music_click_1211_button(pos, false, false))
        })
        .collect();
    music_click_1211_frame(&mut app, &ctx, size, events);
    assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
    app.fs_video_player(0).unwrap().mark_eof_for_test(3600.0);
    music_click_1211_click(&mut app, &ctx, size, pos, false);
    assert!(music_click_1211_state(&app).0);
    assert_eq!(music_click_1211_state(&app).1, 0.0);
}

#[test]
fn music_click_1211_audio_track_popup_dismisses_without_play_or_seek() {
    let _input = crate::key_input::lock_test_input();
    for touch in [false, true] {
        for locked in [false, true] {
            for waveform in [false, true] {
                let (mut app, ctx) = music_click_1211_fixture(false, locked);
                let path = match app.fs_cache.get_mut(&0).unwrap() {
                    FsCacheEntry::Video { player, .. } => {
                        player.set_opened_audio_stream_for_test(2, 1);
                        player.set_opened_audio_stream_for_test(1, 1);
                        player.path().clone()
                    }
                    _ => unreachable!(),
                };
                let size = egui::vec2(1400.0, 600.0);
                let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
                let id =
                    crate::ui_music_panels::music_audio_track_selector_id(probe.scope, 0, &path);
                let opener = ctx.read_response(id.with("button")).unwrap().rect;
                music_click_1211_click(&mut app, &ctx, size, opener.center(), touch);
                assert!(crate::ui_music_panels::music_audio_track_popup_open(
                    &ctx,
                    probe.scope,
                    0,
                    &path
                ));
                let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
                let pos = if waveform {
                    graph.min + egui::vec2(80.0, 20.0)
                } else {
                    egui::pos2(100.0, probe.painted_hud.top() - 35.0)
                };
                let before = music_click_1211_state(&app);
                music_click_1211_click(&mut app, &ctx, size, pos, touch);
                assert!(!crate::ui_music_panels::music_audio_track_popup_open(
                    &ctx,
                    probe.scope,
                    0,
                    &path
                ));
                assert_eq!(music_click_1211_state(&app), before);
                music_click_1211_click(&mut app, &ctx, size, pos, touch);
                assert_ne!(music_click_1211_state(&app), before);
            }
        }
    }
}

#[test]
fn music_click_1211_focus_restore_tap_and_cancel_do_not_toggle() {
    let _input = crate::key_input::lock_test_input();
    for (margin, touch) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        let size = egui::vec2(820.0, 600.0);
        let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
        let pos = if margin {
            egui::pos2(graph.left() - 8.0, graph.top() + 20.0)
        } else {
            egui::pos2(410.0, probe.painted_hud.top() - 35.0)
        };
        let before = music_click_1211_state(&app);
        app.fs_focus_regained_at = Some(std::time::Instant::now());
        music_click_1211_click(&mut app, &ctx, size, pos, touch);
        assert_eq!(music_click_1211_state(&app), before);
        app.fs_focus_regained_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        music_click_1211_click(&mut app, &ctx, size, pos, touch);
        assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
        let before = music_click_1211_state(&app);
        let start = music_click_1211_button(pos, true, true);
        let id = match &start[0] {
            egui::Event::Touch { id, .. } => *id,
            _ => unreachable!(),
        };
        music_click_1211_frame(&mut app, &ctx, size, start);
        let events = vec![
            egui::Event::Touch {
                device_id: egui::TouchDeviceId(1352),
                id,
                phase: egui::TouchPhase::Cancel,
                pos,
                force: None,
            },
            egui::Event::PointerGone,
        ];
        music_click_1211_frame(&mut app, &ctx, size, events);
        assert_eq!(music_click_1211_state(&app), before);
        music_click_1211_click(&mut app, &ctx, size, pos, true);
        assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
    }
}

#[test]
fn music_click_1211_nonprimary_drag_panels_and_scroll_buttons() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, true);
    let size = egui::vec2(820.0, 600.0);
    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
    let pos = egui::pos2(200.0, probe.painted_hud.top() - 35.0);
    let before = music_click_1211_state(&app);
    for mouse_button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        // The fixture disables short-button commands for this primary-only check.
        for down in [true, false] {
            let events = music_click_1211_button(pos, down, false)
                .into_iter()
                .map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        pressed,
                        modifiers,
                        ..
                    } => egui::Event::PointerButton {
                        pos,
                        pressed,
                        modifiers,
                        button: mouse_button,
                    },
                    event => event,
                })
                .collect();
            music_click_1211_frame(&mut app, &ctx, size, events);
        }
        assert_eq!(music_click_1211_state(&app), before);
    }
    music_click_1211_frame(
        &mut app,
        &ctx,
        size,
        music_click_1211_button(pos, true, false),
    );
    let target = pos + egui::vec2(50.0, 0.0);
    music_click_1211_frame(
        &mut app,
        &ctx,
        size,
        vec![egui::Event::PointerMoved(target)],
    );
    music_click_1211_frame(
        &mut app,
        &ctx,
        size,
        music_click_1211_button(target, false, false),
    );
    assert_eq!(music_click_1211_state(&app), before);
    let panel = probe.panel.expect("locked right panel");
    music_click_1211_click(
        &mut app,
        &ctx,
        size,
        panel.min + egui::vec2(10.0, 10.0),
        false,
    );
    assert_eq!(music_click_1211_state(&app), before);
    let (_, graph, clip, _, _) = music_click_1211_geometry(&ctx);
    // Actual scroll button geometry shares the timeline right edge.
    let down = egui::pos2(graph.right() - 21.0, clip.bottom() - 23.0);
    music_click_1211_click(&mut app, &ctx, size, down, false);
    assert_eq!(music_click_1211_state(&app), before);
}

#[test]
fn music_click_1211_release_then_move_to_panel_still_seeks() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, true);
    let size = egui::vec2(820.0, 600.0);
    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
    let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
    let pos = graph.min + egui::vec2(graph.width() * 0.7, 20.0);
    let before = music_click_1211_state(&app);
    music_click_1211_frame(
        &mut app,
        &ctx,
        size,
        music_click_1211_button(pos, true, false),
    );
    let mut events = music_click_1211_button(pos, false, false);
    events.push(egui::Event::PointerMoved(probe.panel.unwrap().center()));
    music_click_1211_frame(&mut app, &ctx, size, events);
    assert_ne!(music_click_1211_state(&app).1, before.1);
    assert_eq!(music_click_1211_state(&app).0, before.0);
}

#[test]
fn music_click_1211_popup_batched_dismiss_and_touch_end_start() {
    let _input = crate::key_input::lock_test_input();
    for (touch, margin) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        let size = egui::vec2(640.0, 600.0);
        let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
        music_click_1211_click(&mut app, &ctx, size, probe.more.center(), touch);
        assert!(app.music_playback_popup.is_open());
        let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
        let pos = if margin {
            egui::pos2(graph.left() - 8.0, graph.top() + 20.0)
        } else {
            egui::pos2(200.0, probe.painted_hud.top() - 35.0)
        };
        let before = music_click_1211_state(&app);
        // A complete outside-dismiss click in one paint is spent.
        let events = music_click_1211_button(pos, true, touch)
            .into_iter()
            .chain(music_click_1211_button(pos, false, touch))
            .collect();
        music_click_1211_frame(&mut app, &ctx, size, events);
        assert!(!app.music_playback_popup.is_open());
        assert_eq!(music_click_1211_state(&app), before);
        music_click_1211_click(&mut app, &ctx, size, pos, touch);
        assert_eq!(music_click_1211_state(&app), (!before.0, before.1));

        if touch {
            // Open normally. Only the closing contact's End and the next
            // contact's Start share a paint, each with its own touch ID.
            music_click_1211_click(&mut app, &ctx, size, probe.more.center(), true);
            assert!(app.music_playback_popup.is_open());
            let before = music_click_1211_state(&app);
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                music_click_1211_button(pos, true, true),
            );
            assert!(!app.music_playback_popup.is_open());
            assert_eq!(music_click_1211_state(&app), before);
            let events = music_click_1211_button(pos, false, true)
                .into_iter()
                .chain(music_click_1211_button(pos, true, true))
                .collect();
            music_click_1211_frame(&mut app, &ctx, size, events);
            assert!(!app.music_playback_popup.is_open());
            assert_eq!(music_click_1211_state(&app), before);
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                music_click_1211_button(pos, false, true),
            );
            assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
            music_click_1211_click(&mut app, &ctx, size, pos, true);
            assert_eq!(music_click_1211_state(&app), before);
        }
    }
}

#[test]
fn music_click_1211_timeline_small_drag_out_and_back_is_not_margin_click() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, false);
    let size = egui::vec2(820.0, 600.0);
    music_click_1211_frame(&mut app, &ctx, size, vec![]);
    frame_impl(
        &mut app,
        &ctx,
        size,
        vec![
            egui::Event::PointerMoved(egui::pos2(200.0, 100.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -60.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            },
        ],
        false,
    );
    for _ in 0..30 {
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
    }
    assert!(app.music_timeline_last_scroll_offset > 0.0);
    let (_, graph, clip, _, _) = music_click_1211_geometry(&ctx);
    assert!(graph.top() < clip.top());
    let pos = egui::pos2(graph.left() + 1.0, clip.top() + 1.0);
    let before = music_click_1211_state(&app);
    music_click_1211_frame(
        &mut app,
        &ctx,
        size,
        music_click_1211_button(pos, true, false),
    );
    let outside = pos - egui::vec2(0.0, 2.0);
    music_click_1211_frame(
        &mut app,
        &ctx,
        size,
        vec![egui::Event::PointerMoved(outside)],
    );
    let sought = music_click_1211_state(&app);
    assert_ne!(sought.1, before.1);
    assert_eq!(sought.0, before.0);
    let margin = egui::pos2(graph.left() - 1.0, pos.y);
    music_click_1211_frame(
        &mut app,
        &ctx,
        size,
        music_click_1211_button(margin, false, false),
    );
    assert_eq!(music_click_1211_state(&app), sought);
}

#[test]
fn music_click_1211_no_waveform_error_and_disabled_hud() {
    let _input = crate::key_input::lock_test_input();
    for error in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        app.music_analysis = None;
        if error {
            if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
                player.set_error_for_test("fixture decode failure".into());
            }
        }
        let size = egui::vec2(640.0, 600.0);
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let before = music_click_1211_state(&app);
        music_click_1211_click(&mut app, &ctx, size, egui::pos2(320.0, 2.0), false);
        assert_eq!(music_click_1211_state(&app), before);
        if !error {
            let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
            music_click_1211_click(&mut app, &ctx, size, probe.more.center(), false);
            music_click_1211_click(&mut app, &ctx, size, egui::pos2(320.0, 200.0), false);
            assert_eq!(music_click_1211_state(&app), before);
        }
    }
}

#[test]
fn music_click_1211_wheel_navigation_blocks_background_and_margin() {
    let _input = crate::key_input::lock_test_input();
    // Use the same paint tree for the no-wheel control, immediate navigation,
    // and deferred navigation. The priming fixture also uses this CentralPanel.
    for wheel_case in 0..3 {
        let has_wheel = wheel_case != 0;
        let mixed = wheel_case == 2;
        for margin in [false, true] {
            let (mut app, ctx) = music_click_1211_fixture(false, false);
            app.settings.ring_shortcuts.video_normal_wheel_action =
                crate::ring_shortcut::VideoNormalWheelActionId::NavigateItems;
            let next_path = app.tmp.path().join("next.flac");
            app.items.push(GridItem::Audio(next_path));
            app.thumbnails.push(ThumbnailState::Pending);
            app.visible_indices.push(1);
            let size = egui::vec2(820.0, 600.0);
            let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
            let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
            let pos = if margin {
                egui::pos2(graph.left() - 8.0, graph.top() + 20.0)
            } else {
                egui::pos2(410.0, probe.painted_hud.top() - 35.0)
            };
            let before = music_click_1211_state(&app);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            let intervals = match wheel_case {
                0 => vec![],
                1 => vec![(-120.0, egui::Modifiers::NONE)],
                _ => vec![
                    (-120.0, egui::Modifiers::NONE),
                    (120.0, egui::Modifiers::CTRL),
                    (-120.0, egui::Modifiers::NONE),
                ],
            };
            for (delta, modifiers) in intervals {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, delta),
                    modifiers,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                });
            }
            events.extend(music_click_1211_button(pos, true, false));
            events.extend(music_click_1211_button(pos, false, false));
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                            root_ui,
                            |ui| {
                                let (mut result, mut operation) =
                                    super::wheel_frame_tests::collect_actual_merge(
                                        &mut app, ui, false,
                                    );
                                assert_eq!(result.deferred.is_some(), mixed);
                                assert_eq!(result.music_background_click_allowed, !has_wheel);
                                assert_eq!(
                                    result.wheel_navigation_produced || !result.page_nav.is_none(),
                                    has_wheel,
                                );
                                assert!(!result.close);
                                let full = ui.max_rect();
                                app.draw_fs_music_view(
                                    ui,
                                    ctx,
                                    full,
                                    0,
                                    false,
                                    MusicOverflowFrameInput::default(),
                                    result.music_background_click_allowed,
                                );
                                if !has_wheel && margin {
                                    let (rect, graph, clip, _, _) = music_click_1211_geometry(ctx);
                                    assert!(rect.contains(pos) && clip.contains(pos));
                                    assert!(pos.x < graph.left());
                                    // Playback below changes despite no backing click: the
                                    // timeline widget, not fs_click, handled this margin.
                                    assert!(
                                        !ctx.read_response(egui::Id::unique("fs_click"))
                                            .expect("actual backing widget")
                                            .clicked()
                                    );
                                }
                                if let Some(mut proposal) = result.deferred.take() {
                                    app.claim_fs_wheel_frame_after_ui(&mut proposal);
                                    let applied = app.apply_fs_wheel_frame_proposal(
                                        proposal,
                                        false,
                                        &mut operation,
                                    );
                                    assert!(applied.wheel_navigation_produced);
                                }
                            },
                        );
                    });
                },
            )
            .drop_without_applying_deltas();
            assert_eq!(
                music_click_1211_state(&app),
                (before.0 ^ !has_wheel, before.1)
            );
            if !has_wheel {
                assert_eq!(app.fullscreen_idx, Some(0));
            }
        }
    }
}

#[test]
fn music_click_1211_draw_remaining_wheel_uses_pointer_position() {
    for over_panel in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, true);
        app.music_probe = Some(crate::audio_decode::AudioProbe {
            tags: (0..30)
                .map(|n| (format!("tag {n}"), "value".into()))
                .collect(),
            ..Default::default()
        });
        let size = egui::vec2(820.0, 600.0);
        let probe = frame_impl(&mut app, &ctx, size, vec![], false);
        let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
        let pos = if over_panel {
            probe.panel.unwrap().center()
        } else {
            graph.min + egui::vec2(80.0, 20.0)
        };
        let before = app.music_timeline_last_scroll_offset;
        let panel_y = probe
            .panel_filename_y
            .expect("actual file label inside panel");
        frame_impl(
            &mut app,
            &ctx,
            size,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -20.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
            false,
        );
        let mut after = frame_impl(&mut app, &ctx, size, vec![], false);
        for _ in 0..30 {
            after = frame_impl(&mut app, &ctx, size, vec![], false);
        }
        let after_y = after.panel_filename_y.expect("file label remains visible");
        assert_eq!(after_y < panel_y, over_panel);
        assert_eq!(app.music_timeline_last_scroll_offset > before, !over_panel);
    }
}

#[test]
fn music_click_1211_visible_left_panel_and_scan_modal_own_clicks() {
    let _input = crate::key_input::lock_test_input();
    for modal in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        if modal {
            super::music_overflow_tests::install_fixture_media(
                &mut app,
                PathBuf::from("music-hud-layout.flac"),
            );
            scan(&mut app);
        } else {
            app.music_left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
        }
        let size = egui::vec2(820.0, 600.0);
        let mut probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
        if !modal {
            // A new egui Area owns no hit rect until the frame after its first layout.
            probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
        }
        let before = music_click_1211_state(&app);
        let pos = if modal {
            egui::pos2(410.0, 200.0)
        } else {
            egui::pos2(10.0, 200.0)
        };
        music_click_1211_click(&mut app, &ctx, size, pos, false);
        assert_eq!(music_click_1211_state(&app), before, "modal={modal}");
        if modal {
            music_click_1211_click(&mut app, &ctx, size, probe.play.center(), false);
            assert_eq!(music_click_1211_state(&app), before);
            let seq = app.input_seq;
            music_click_1211_click(&mut app, &ctx, size, probe.nav[0].center(), false);
            assert_eq!(app.input_seq, seq.wrapping_add(1));
            assert!(app.music_normalize_modal_active(0));
        }
    }
}

#[test]
fn music_click_1211_normal_wheel_keeps_assigned_volume_action() {
    let _input = crate::key_input::lock_test_input();
    for locked in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, locked);
        let size = egui::vec2(820.0, 600.0);
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let before = music_click_1211_state(&app);
        let volume = app.settings.video_volume;
        music_click_1211_frame(
            &mut app,
            &ctx,
            size,
            vec![
                egui::Event::PointerMoved(egui::pos2(150.0, 100.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -120.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert!(app.settings.video_volume < volume);
        assert_eq!(music_click_1211_state(&app), before);
    }
}

#[test]
fn music_click_1211_bar_primary_press_cancels_right_drag() {
    let _input = crate::key_input::lock_test_input();
    for top in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        app.settings.ring_shortcuts.set_right_drag_mode(
            crate::ring_shortcut::RightDragContext::VideoFullscreen,
            crate::ring_shortcut::RightDragMode::RingShortcut,
        );
        let size = egui::vec2(820.0, 600.0);
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let pos = egui::pos2(410.0, 430.0);
        music_click_1211_frame(
            &mut app,
            &ctx,
            size,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(app.mouse_ring_flick.is_some());
        let before = music_click_1211_state(&app);
        let bar = egui::pos2(410.0, if top { 2.0 } else { 598.0 });
        music_click_1211_frame(
            &mut app,
            &ctx,
            size,
            music_click_1211_button(bar, true, false),
        );
        assert!(app.mouse_ring_flick.is_none());
        music_click_1211_frame(
            &mut app,
            &ctx,
            size,
            music_click_1211_button(bar, false, false),
        );
        assert_eq!(music_click_1211_state(&app), before);
    }
}

#[test]
fn music_click_1211_native_focus_reclaim_mouse_and_touch() {
    let _input = crate::key_input::lock_test_input();
    for touch in [false, true] {
        for margin in [false, true] {
            let (mut app, ctx) = music_click_1211_fixture(false, false);
            let size = egui::vec2(820.0, 600.0);
            let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
            let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
            let pos = if margin {
                egui::pos2(graph.left() - 8.0, graph.top() + 20.0)
            } else {
                egui::pos2(410.0, probe.painted_hud.top() - 35.0)
            };
            let before = music_click_1211_state(&app);
            {
                let _focus = crate::test_native_focus::scoped(11, 22, false);
                frame_impl_with_foreground(
                    &mut app,
                    &ctx,
                    size,
                    music_click_1211_button(pos, true, touch),
                    true,
                    11,
                );
                assert_eq!(crate::test_native_focus::requests(), [22]);
                assert!(app.fs_focus_regained_at.is_some());
            }
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                music_click_1211_button(pos, false, touch),
            );
            assert_eq!(music_click_1211_state(&app), before);
            app.fs_focus_regained_at =
                Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
            music_click_1211_click(&mut app, &ctx, size, pos, touch);
            assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
        }
    }
}

#[test]
fn music_click_1211_video_audio_locked_panel_owns_its_clicks() {
    let _input = crate::key_input::lock_test_input();
    for width in [360.0, 640.0] {
        let (mut app, ctx) = music_click_1211_fixture(true, true);
        let size = egui::vec2(width, 600.0);
        let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
        assert!(probe.panel.is_some());
        let before = music_click_1211_state(&app);
        let pos = egui::pos2(width * 0.9, probe.painted_hud.top() - 35.0);
        music_click_1211_click(&mut app, &ctx, size, pos, false);
        assert_eq!(music_click_1211_state(&app), before);
    }
}

#[test]
fn music_click_1211_spectrum_and_both_scroll_buttons() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, false);
    let size = egui::vec2(820.0, 600.0);
    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
    let before = music_click_1211_state(&app);
    let spectrum = egui::pos2(410.0, probe.painted_hud.top() - 130.0);
    music_click_1211_click(&mut app, &ctx, size, spectrum, false);
    assert_eq!(music_click_1211_state(&app), (!before.0, before.1));
    let before = music_click_1211_state(&app);
    for up in [false, true] {
        let response = ctx
            .read_response(probe.scope.with(("music_tl_scroll", up)))
            .unwrap();
        let offset = app.music_timeline_last_scroll_offset;
        music_click_1211_click(&mut app, &ctx, size, response.rect.center(), false);
        for _ in 0..10 {
            music_click_1211_frame(&mut app, &ctx, size, vec![]);
        }
        let after = app.music_timeline_last_scroll_offset;
        assert!(if up { after < offset } else { after > offset });
        assert_eq!(music_click_1211_state(&app), before);
    }
}

#[test]
fn music_click_1211_explicit_panels_do_not_block_outside_seek() {
    let _input = crate::key_input::lock_test_input();
    for left in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        if left {
            app.music_left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
        } else {
            app.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
        }
        let size = egui::vec2(1400.0, 600.0);
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
        let pos = egui::pos2(700.0, graph.top() + 20.0);
        let before = music_click_1211_state(&app);
        music_click_1211_click(&mut app, &ctx, size, pos, false);
        let after = music_click_1211_state(&app);
        assert_eq!(after.0, before.0);
        assert_ne!(after.1, before.1);
        assert!(if left {
            app.music_left_panel_open.is_open()
        } else {
            app.fs_info_panel.open.is_open()
        });
    }
}

#[test]
fn music_click_1211_bookmark_rename_disables_top_and_bottom_buttons() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, false);
    let path = app.fs_music_source_for_idx(0).unwrap();
    let id = app
        .video_bookmark_db
        .as_ref()
        .unwrap()
        .add(&path, 30.0, Some("fixture"), &[])
        .unwrap();
    app.ensure_music_bookmarks_loaded(&path);
    assert!(app.music_bookmarks.iter().any(|bookmark| bookmark.id == id));
    app.music_bookmark_title_edit = Some(crate::video::native_presenter::NativeBookmarkTitleEdit {
        id,
        title: "fixture".into(),
        request_focus: false,
    });
    let size = egui::vec2(820.0, 600.0);
    music_click_1211_frame(&mut app, &ctx, size, vec![]);
    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
    assert_eq!(
        app.music_bookmark_title_edit.as_ref().map(|edit| edit.id),
        Some(id)
    );
    assert!(app.music_bookmark_modal_open());
    let before = music_click_1211_state(&app);
    let panel_mode = app.settings.fullscreen_side_panel_mode;
    for name in ["music_top_side_panel_mode", "music_hud_play"] {
        // The top button retains its click sense; the modal backdrop owns input.
        // The bottom HUD instead uses its Disabled presentation.
        let response = ctx.read_response(probe.scope.with((name, 0usize))).unwrap();
        music_click_1211_click(&mut app, &ctx, size, response.rect.center(), false);
        assert_eq!(music_click_1211_state(&app), before);
        assert_eq!(app.settings.fullscreen_side_panel_mode, panel_mode);
        assert!(app.music_bookmark_modal_open());
        let edit = app.music_bookmark_title_edit.as_ref().unwrap();
        assert_eq!(edit.id, id);
        assert_eq!(edit.title, "fixture");
    }
}
