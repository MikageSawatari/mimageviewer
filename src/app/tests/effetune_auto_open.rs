//! Handler checks use disposable AppTestEnv and disconnected playback, never a native UI.
use super::*;
use crate::effetune::gui_gate::{AutoSuppression, GuiGate};
use crate::effetune::{EffetuneRuntime, LoadOrigin, ShowIntent};
use crate::video::PlaybackStartOrigin;

fn prepare(app: &mut App) -> std::sync::Arc<GuiGate> {
    app.settings.effetune_auto_open_on_video = true;
    app.publish_effetune_auto_setting();
    app.effetune.runtime = EffetuneRuntime::Loading {
        origin: LoadOrigin::Startup,
        open_gui_when_ready: None,
    };
    let gate = app.effetune.gui_gate().unwrap();
    gate.set_auto_factor(AutoSuppression::RootHidden, false);
    gate.set_auto_factor(AutoSuppression::Minimized, false);
    gate.set_auto_factor(AutoSuppression::RemoteBlocked, false);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    gate
}

fn successful_player(app: &mut App, path: PathBuf) -> crate::video::PlaybackSuccess {
    app.items.push(GridItem::Video(path.clone()));
    app.fullscreen_idx = Some(app.items.len() - 1);
    app.publish_effetune_auto_fullscreen();
    let player = crate::video::VideoPlayer::disconnected_for_test(path, 20.0);
    player.bind_playback_viewer_context(app.projected_viewer_context_id().serial());
    player.set_auto_presentation_reader(app.effetune.auto_reader().unwrap());
    player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
    let success = player.pending_playback_success_for_test().unwrap();
    app.fs_cache.insert(
        app.items.len() - 1,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    success
}

fn requested(app: &App) -> bool {
    matches!(
        app.effetune.runtime,
        EffetuneRuntime::Loading {
            open_gui_when_ready: Some(ShowIntent::AutoVideo(_)),
            ..
        }
    )
}

#[test]
fn effetune_auto_open_same_source_eof_loop_does_not_reconsider_armed_session() {
    let mut app = setup_app_for_test();
    let gate = prepare(&mut app);
    app.settings.effetune_auto_open_on_video = false;
    app.publish_effetune_auto_setting();
    let path = app.tmp.path().join("continuous-single.mp4");
    successful_player(&mut app, path);
    app.poll_video(&egui::Context::default());
    assert!(!requested(&app));
    app.settings.effetune_auto_open_on_video = true;
    app.publish_effetune_auto_setting();
    assert!(gate.auto_snapshot().allowed);
    app.video_continuous_mode = crate::video::VideoContinuousMode::ContinuousLoop;
    let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
        panic!()
    };
    player.set_loop_enabled(false);
    player.mark_eof_for_test(30.0);
    let serial = player.current_seek_serial();
    app.video_continuous_last_eof = Some((0, serial));
    app.apply_video_continuous_eof_target(
        &egui::Context::default(),
        0,
        serial,
        Some(0),
        HistoryTrigger::AutoAdvance,
    );
    let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
        panic!()
    };
    player.complete_seek_for_test(0.0);
    assert!(player.pending_playback_success_for_test().is_none());
    app.poll_video(&egui::Context::default());
    assert!(!requested(&app));
    // Armed was not consumed: the next explicit user start can still open the GUI.
    let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
        panic!()
    };
    player.mark_eof_for_test(30.0);
    player.seek(
        0.0,
        crate::video::SeekPlayback::PreserveIntent,
        crate::video::SeekOrigin::User,
    );
    player.complete_seek_for_test(0.0);
    app.poll_video(&egui::Context::default());
    assert!(requested(&app));
}

#[test]
fn effetune_auto_open_internal_pause_user_seek_or_play_keeps_armed() {
    for route in ["w", "bar", "space"] {
        let mut app = setup_app_for_test();
        prepare(&mut app);
        app.settings.effetune_auto_open_on_video = false;
        app.publish_effetune_auto_setting();
        let path = app.tmp.path().join("internal-pause.mp4");
        successful_player(&mut app, path);
        let ctx = egui::Context::default();
        app.poll_video(&ctx);
        assert!(!requested(&app));
        app.settings.effetune_auto_open_on_video = true;
        app.publish_effetune_auto_setting();
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&0) {
            player.set_playing_internal(false, crate::video::InternalContinuation::Normalize);
        }
        match route {
            "w" => app.handle_native_video_seek_to_start_command(&ctx, 0),
            "bar" => app.handle_native_video_seek_command(&ctx, 0, 5.0),
            "space" => app.handle_native_video_toggle_play_command(&ctx, 0),
            _ => unreachable!(),
        }
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&0) {
            player.complete_seek_for_test(5.0);
            player.set_playing_internal(true, crate::video::InternalContinuation::Normalize);
            assert!(
                player.pending_playback_success_for_test().is_none(),
                "{route}"
            );
        }
        app.poll_video(&ctx);
        assert!(!requested(&app), "{route}");
        // A genuine user pause discards the old start; the next user start can still open.
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&0) {
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            player.confirm_playback_start_for_test(PlaybackStartOrigin::UserPlay);
        }
        app.poll_video(&ctx);
        assert!(
            requested(&app),
            "internal continuation must leave Armed: {route}"
        );
    }
}

#[test]
fn effetune_auto_open_poll_accepts_adopted_success_once() {
    let mut app = setup_app_for_test();
    let gate = prepare(&mut app);
    let path = app.tmp.path().join("eligible.mp4");
    successful_player(&mut app, path);
    assert!(gate.auto_snapshot().allowed);
    app.poll_video(&egui::Context::default());
    assert!(requested(&app));
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&0) {
        assert!(player.take_playback_success().is_none());
    }
}

#[test]
fn effetune_auto_open_poll_rejects_suppression_round_trips_without_spending() {
    for factor in [
        AutoSuppression::SettingOff,
        AutoSuppression::RootHidden,
        AutoSuppression::Fullscreen,
        AutoSuppression::Minimized,
        AutoSuppression::RemoteBlocked,
    ] {
        let mut app = setup_app_for_test();
        let gate = prepare(&mut app);
        let path = app.tmp.path().join("roundtrip.mp4");
        successful_player(&mut app, path.clone());
        gate.set_auto_factor(factor, true);
        gate.set_auto_factor(factor, false);
        app.poll_video(&egui::Context::default());
        assert!(!requested(&app), "{factor:?}");
        let player = match app.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => player,
            _ => unreachable!(),
        };
        assert!(player.take_playback_success().is_none());
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        player.confirm_playback_start_for_test(PlaybackStartOrigin::UserPlay);
        app.poll_video(&egui::Context::default());
        assert!(
            requested(&app),
            "a discarded stale success must leave Armed"
        );
    }
}

#[test]
fn effetune_auto_open_poll_off_drains_and_on_normalize_is_internal() {
    let mut app = setup_app_for_test();
    prepare(&mut app);
    app.settings.effetune_auto_open_on_video = false;
    app.publish_effetune_auto_setting();
    let path = app.tmp.path().join("normalize.mp4");
    successful_player(&mut app, path);
    app.poll_video(&egui::Context::default());
    assert!(!requested(&app));
    app.settings.effetune_auto_open_on_video = true;
    app.publish_effetune_auto_setting();
    let player = match app.fs_cache.get(&0).unwrap() {
        FsCacheEntry::Video { player, .. } => player,
        _ => unreachable!(),
    };
    player.set_playing_internal(false, crate::video::InternalContinuation::Normalize);
    player.set_playing_internal(true, crate::video::InternalContinuation::Normalize);
    app.poll_video(&egui::Context::default());
    assert!(!requested(&app));
}

#[test]
fn effetune_auto_open_poll_audio_mode_and_unadopted_cache_are_drained() {
    let mut app = setup_app_for_test();
    prepare(&mut app);
    let path = app.tmp.path().join("excluded.mp4");
    successful_player(&mut app, path);
    app.video_audio_mode = Some(0);
    app.poll_video(&egui::Context::default());
    assert!(!requested(&app));
    app.video_audio_mode = None;
    app.poll_video(&egui::Context::default());
    assert!(!requested(&app));
}

#[test]
fn effetune_auto_fullscreen_projection_retains_sibling_across_context_mounts() {
    let mut app = setup_app_for_test();
    let gate = prepare(&mut app);
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.publish_effetune_auto_fullscreen();
    assert!(!gate.auto_snapshot().allowed);
    let fullscreen_revision = gate.auto_snapshot().revision;
    app.build_active_context_for_test(Some(778), DetachedSource::Image, |viewer| {
        viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
        viewer.fullscreen_idx = Some(0);
    });
    app.publish_effetune_auto_fullscreen();
    assert_eq!(gate.auto_snapshot().revision, fullscreen_revision);
    assert!(
        !gate.auto_snapshot().allowed,
        "main sibling is still fullscreen"
    );
}

// These regressions enter through App's real success/load polling and the real
// host-control worker, DspBridge attach and checked visibility ACK methods.
fn cancellation_delivery(stage: crate::effetune::delivery_tests::DeliveryStage) {
    use crate::effetune::delivery_tests::{DeliveryStage, FakeHost};
    use crate::video::dsp::bridge::GuiVisibilityOutcome;
    for factor in [
        AutoSuppression::SettingOff,
        AutoSuppression::RootHidden,
        AutoSuppression::Fullscreen,
        AutoSuppression::Minimized,
        AutoSuppression::RemoteBlocked,
    ] {
        for round_trip_before_delivery in [false, true] {
            let mut app = setup_app_for_test();
            let gate = prepare(&mut app);
            let host = FakeHost::new(&app.effetune, stage);
            let ctx = egui::Context::default();
            let path = app.tmp.path().join("delivery.mp4");
            let first_start = successful_player(&mut app, path);
            let success = gate.auto_snapshot();
            app.poll_video(&ctx);
            assert!(requested(&app));
            let label = format!("{factor:?}/{stage:?}/round_trip={round_trip_before_delivery}");
            if stage != DeliveryStage::Loading {
                app.effetune
                    .set_test_load_bridge_completion(Arc::clone(&host.bridge));
                app.poll_effetune(&ctx);
                host.wait_stage(stage);
            }
            gate.set_auto_factor(factor, true);
            if round_trip_before_delivery {
                gate.set_auto_factor(factor, false);
            }
            if stage == DeliveryStage::Loading {
                app.effetune
                    .set_test_load_bridge_completion(Arc::clone(&host.bridge));
                app.poll_effetune(&ctx);
            } else {
                host.release_stage();
            }
            let cancelled = host.fence(&app.effetune);
            assert!(
                !cancelled.requested && !cancelled.visible,
                "{label}: {cancelled:?}"
            );
            assert_eq!(cancelled.shows, 0, "{label}");
            assert_eq!(
                (cancelled.activate, cancelled.auto_activate),
                (0, 0),
                "{label}"
            );
            assert_eq!(
                cancelled.attached,
                usize::from(stage != DeliveryStage::Loading),
                "{label}"
            );
            assert_eq!(
                cancelled.delivered,
                usize::from(stage == DeliveryStage::HostDelivery),
                "{label}"
            );
            if stage == DeliveryStage::HostDelivery {
                assert_eq!(cancelled.auto_revision, Some(success.revision), "{label}");
                assert_eq!(
                    cancelled.outcome,
                    Some(GuiVisibilityOutcome::Cancelled),
                    "{label}"
                );
            }
            gate.set_auto_factor(factor, false);
            let recovered = host.reconcile(&app.effetune);
            app.poll_effetune(&ctx); // Drain the real ordered host visibility signal stream.
            assert!(
                !recovered.requested && !recovered.visible,
                "{label}: {recovered:?}"
            );
            assert_eq!(
                (recovered.shows, recovered.activate, recovered.auto_activate),
                (0, 0, 0),
                "{label}"
            );
            assert!(!host.bridge.slots()[0].gui_visible, "{label}");
            // A later eligible user start must not resurrect the spent Auto request.
            let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
                unreachable!()
            };
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            player.confirm_playback_start_for_test(PlaybackStartOrigin::UserPlay);
            let next_start = player
                .pending_playback_success_for_test()
                .expect("pause -> play must generate a real unconsumed success");
            assert_ne!(next_start.id, first_start.id, "{label}");
            assert_eq!(next_start.origin, PlaybackStartOrigin::UserPlay, "{label}");
            assert!(next_start.projection.allowed, "{label}");
            assert_eq!(
                next_start.viewer_context, first_start.viewer_context,
                "{label}"
            );
            app.poll_video(&ctx);
            let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
                unreachable!()
            };
            assert!(player.playback_success_is_current(next_start.id), "{label}");
            assert!(
                player.pending_playback_success_for_test().is_none(),
                "{label}"
            );
            app.poll_effetune(&ctx);
            let later = host.reconcile(&app.effetune);
            assert_eq!(later.delivered, cancelled.delivered, "{label}");
            assert!(!later.requested && !later.visible, "{label}: {later:?}");
            assert_eq!(
                (later.shows, later.activate, later.auto_activate),
                (0, 0, 0),
                "{label}"
            );
            assert!(
                matches!(app.effetune.runtime, EffetuneRuntime::Running { .. }),
                "{label}"
            );
        }
    }
}

#[test]
fn effetune_auto_open_delivery_cancel_during_loading_has_no_late_popup() {
    cancellation_delivery(crate::effetune::delivery_tests::DeliveryStage::Loading);
}
#[test]
fn effetune_auto_open_delivery_cancel_during_hidden_attach_has_no_late_popup() {
    cancellation_delivery(crate::effetune::delivery_tests::DeliveryStage::HiddenAttach);
}
#[test]
fn effetune_auto_open_delivery_cancel_at_host_has_no_late_popup() {
    cancellation_delivery(crate::effetune::delivery_tests::DeliveryStage::HostDelivery);
}

#[test]
fn effetune_auto_open_delivery_auto_shows_once_without_activate() {
    use crate::effetune::delivery_tests::{DeliveryStage, FakeHost};
    let mut app = setup_app_for_test();
    let gate = prepare(&mut app);
    let host = FakeHost::new(&app.effetune, DeliveryStage::Loading);
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("positive-auto.mp4");
    successful_player(&mut app, path);
    let success = gate.auto_snapshot();
    app.poll_video(&ctx);
    app.effetune
        .set_test_load_bridge_completion(Arc::clone(&host.bridge));
    app.poll_effetune(&ctx);
    let shown = host.fence(&app.effetune);
    assert!(shown.requested && shown.visible);
    assert_eq!((shown.attached, shown.delivered, shown.shows), (1, 1, 1));
    assert_eq!((shown.activate, shown.auto_activate), (0, 0));
    assert_eq!(shown.auto_revision, Some(success.revision));
    app.poll_effetune(&ctx);
    assert!(host.bridge.slots()[0].gui_visible);
    app.poll_video(&ctx);
    app.poll_effetune(&ctx);
    let later = host.reconcile(&app.effetune);
    assert_eq!(
        (
            later.delivered,
            later.shows,
            later.activate,
            later.auto_activate
        ),
        (1, 1, 0, 0)
    );
}

#[test]
fn effetune_auto_open_delivery_manual_control_activates_and_publishes_visible() {
    use crate::effetune::delivery_tests::{DeliveryStage, FakeHost};
    let mut app = setup_app_for_test();
    prepare(&mut app);
    let host = FakeHost::new(&app.effetune, DeliveryStage::Loading);
    let ctx = egui::Context::default();
    app.effetune.click_idle(None, None);
    app.effetune
        .set_test_load_bridge_completion(Arc::clone(&host.bridge));
    app.poll_effetune(&ctx);
    let shown = host.fence(&app.effetune);
    assert!(shown.requested && shown.visible);
    assert_eq!(
        (shown.attached, shown.delivered, shown.shows, shown.activate),
        (1, 1, 1, 1)
    );
    assert_eq!(shown.auto_activate, 0);
    assert_eq!(shown.auto_revision, None);
    app.poll_effetune(&ctx);
    assert!(host.bridge.slots()[0].gui_visible);
}

#[test]
fn effetune_taskbar_close_and_all_save_callers_install_normal_screen_payload() {
    use crate::effetune::delivery_tests::{DeliveryStage, FakeHost};
    use crate::video::dsp::bridge::{Event, NormalScreenRect};
    let mut app = setup_app_for_test();
    prepare(&mut app);
    let host = FakeHost::new(&app.effetune, DeliveryStage::Loading);
    let ctx = egui::Context::default();
    app.effetune.click_idle(None, None);
    app.effetune
        .set_test_load_bridge_completion(Arc::clone(&host.bridge));
    app.poll_effetune(&ctx);
    assert!(host.fence(&app.effetune).visible);
    host.bridge.mark_enabled_without_bridge_for_test();
    let rect = NormalScreenRect {
        x: -1400,
        y: 90,
        outer_width: 760,
        outer_height: 570,
    };
    host.publish_event(
        &app.effetune,
        Event::GuiNormalRect {
            slot_id: 0,
            container_hwnd: 1,
            normal_rect: rect,
        },
    );
    // Button and runtime exit call this same helper. No HWND exists to query.
    app.save_effetune_gui_rect();
    assert_eq!(app.settings.effetune_gui_pos, Some((-1400, 90)));
    assert_eq!(app.settings.effetune_gui_size, Some((760, 570)));
    let close = NormalScreenRect {
        x: -1350,
        y: 130,
        outer_width: 780,
        outer_height: 590,
    };
    host.publish_event(
        &app.effetune,
        Event::GuiUserHidden {
            slot_id: 0,
            container_hwnd: 1,
            normal_rect: Some(close),
        },
    );
    // Delay adoption until after a new style target: immutable screen pixels stay unchanged.
    app.effetune.set_show_in_taskbar(false);
    host.fence(&app.effetune);
    app.poll_effetune(&ctx);
    assert_eq!(app.settings.effetune_gui_pos, Some((-1350, 130)));
    assert_eq!(app.settings.effetune_gui_size, Some((780, 590)));
    assert!(!host.bridge.slots()[0].gui_visible);
    app.settings.save();
    let saved = crate::settings::Settings::load();
    assert_eq!(saved.effetune_gui_pos, Some((-1350, 130)));
    assert_eq!(saved.effetune_gui_size, Some((780, 590)));
    // Stale frame cannot overwrite the persisted normal geometry during a later save.
    host.publish_event(
        &app.effetune,
        Event::GuiUserHidden {
            slot_id: 0,
            container_hwnd: 999,
            normal_rect: Some(rect),
        },
    );
    app.save_effetune_gui_rect();
    assert_eq!(app.settings.effetune_gui_pos, saved.effetune_gui_pos);
    app.effetune.request_show_gui();
    assert!(host.fence(&app.effetune).visible);
    app.save_effetune_gui_rect();
    assert_eq!(app.settings.effetune_gui_size, saved.effetune_gui_size);
}

#[test]
fn session_end_1448_sound_window_only_change_saved_even_when_dsp_wait_times_out() {
    use crate::effetune::delivery_tests::{DeliveryStage, FakeHost};
    use crate::video::dsp::bridge::{Event, NormalScreenRect};
    let mut app = setup_app_for_test();
    prepare(&mut app);
    let host = FakeHost::new(&app.effetune, DeliveryStage::Loading);
    let ctx = egui::Context::default();
    app.effetune.click_idle(None, None);
    app.effetune
        .set_test_load_bridge_completion(Arc::clone(&host.bridge));
    app.poll_effetune(&ctx);
    assert!(host.fence(&app.effetune).visible);
    host.bridge.mark_enabled_without_bridge_for_test();
    app.settings.effetune_gui_pos = Some((100, 100));
    app.settings.effetune_gui_size = Some((640, 480));
    app.settings.save();
    host.publish_event(
        &app.effetune,
        Event::GuiNormalRect {
            slot_id: 0,
            container_hwnd: 1,
            normal_rect: NormalScreenRect {
                x: -1400,
                y: 90,
                outer_width: 760,
                outer_height: 570,
            },
        },
    );
    let assert_geometry = || {
        let saved = crate::settings::Settings::load();
        assert_eq!(saved.effetune_gui_pos, Some((-1400, 90)));
        assert_eq!(saved.effetune_gui_size, Some((760, 570)));
    };
    app.on_exit_inner_with_dsp_wait(|_, _| {
        assert_geometry();
        false
    });
    assert_geometry();
}
