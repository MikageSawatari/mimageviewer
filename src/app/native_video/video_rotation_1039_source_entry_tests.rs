use super::*;
use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
use crate::rotation_db::Rotation;
use crate::video::VideoPlayer;

fn fixture() -> AppTestEnv {
    let mut app = setup_app();
    app.items = ["first.mp4", "second.mp4", "third.mp4"]
        .into_iter()
        .map(|name| GridItem::Video(app.tmp.path().join(name)))
        .collect();
    app.thumbnails = vec![ThumbnailState::Pending; 3];
    app.image_metas = vec![None; 3];
    app.rebuild_visible_indices();
    app.settings.audio_normalize_enabled = false;
    app.settings.video_hw_decode = false;
    app.settings.video_in_window_mode = false;
    app.settings.detached_viewer_enabled = false;
    app.main_hwnd = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.display_mirror.0 = true;
    app
}

fn path(app: &App, idx: usize) -> PathBuf {
    let GridItem::Video(path) = &app.items[idx] else {
        panic!("video")
    };
    path.clone()
}

fn set_rotation(app: &mut App, idx: usize, rotation: Rotation) {
    app.set_image_rotation(idx, rotation).unwrap();
}

fn install_source(app: &mut App) -> crate::video::NativeUiProbeForTest {
    app.fullscreen_idx = Some(0);
    let mut player = VideoPlayer::stream_ready_disconnected_for_test(path(app, 0));
    let probe = player.install_native_ui_probe_for_test();
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    probe
}

#[test]
fn video_rotation_1039_normal_open_builds_latest_source_config_and_initial_epoch() {
    let mut app = fixture();
    for (idx, rotation) in [(0, Rotation::Cw90), (1, Rotation::Cw270)] {
        set_rotation(&mut app, idx, rotation);
        app.fullscreen_idx = Some(idx);
        let (_, opens) =
            VideoPlayer::with_disconnected_open_snapshots_for_test(|| app.start_fs_load(idx));
        assert_eq!(opens.len(), 1);
        assert_eq!(opens[0].path, path(&app, idx));
        let config = opens[0]
            .native_output
            .as_ref()
            .expect("fresh presenter config");
        assert_eq!(config.user_rotation, rotation);
        assert!(config.display_mirror);
        let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) else {
            panic!("adopted player")
        };
        let output = player.take_native_output().expect("new output");
        assert_eq!(
            output.source_epoch(),
            0,
            "normal open starts a new output source"
        );
        player.attach_native_output(output);
    }
}

#[test]
fn video_rotation_1039_direct_fast_swap_builds_payload_from_latest_rotation_and_epoch() {
    let mut app = fixture();
    let probe = install_source(&mut app);
    set_rotation(&mut app, 1, Rotation::Cw90);
    set_rotation(&mut app, 1, Rotation::Cw270);
    app.native_video_source_epoch_next = 41;
    let ctx = egui::Context::default();
    let (started, opens) = VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        app.start_native_video_source_swap(
            &ctx,
            1,
            None,
            false,
            true,
            "tile",
            HistoryTrigger::UserChosen,
        )
    });
    assert_eq!(started.unwrap().source_epoch, 41);
    assert_eq!(app.native_video_source_epoch_next, 42);
    assert_eq!(opens.len(), 1);
    assert_eq!(opens[0].path, path(&app, 1));
    assert!(
        opens[0].native_output.is_none(),
        "the current output is transferred"
    );
    let payloads = probe.drain_switch_sources();
    assert_eq!(payloads.len(), 1);
    assert_eq!(payloads[0].source_epoch, 41);
    assert_eq!(payloads[0].user_rotation, Rotation::Cw270);
    assert_eq!(payloads[0].fallback_file_name, "second.mp4");
    assert!(payloads[0].show_preparing_overlay);
}

#[test]
fn video_rotation_1039_deferred_switch_reads_rotation_when_pending_source_is_adopted() {
    let mut app = fixture();
    let probe = install_source(&mut app);
    set_rotation(&mut app, 1, Rotation::Cw90);
    app.native_video_source_epoch_next = 52;
    let ctx = egui::Context::default();
    assert!(app.defer_native_video_source_swap_until_decoder_free(
        &ctx,
        1,
        None,
        false,
        false,
        "navigation",
        HistoryTrigger::UserChosen
    ));
    app.native_video_source_swap_pending
        .as_mut()
        .unwrap()
        .requested_at -= std::time::Duration::from_secs(1);
    let (_, waiting_opens) = VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        app.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(&ctx, || {
            usize::MAX
        });
    });
    assert!(waiting_opens.is_empty());
    assert!(probe.drain_switch_sources().is_empty());
    assert_eq!(app.native_video_source_epoch_next, 52);
    set_rotation(&mut app, 1, Rotation::Cw270);
    let (_, opens) = VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        app.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(&ctx, || 0);
    });
    assert!(app.native_video_source_swap_pending.is_none());
    assert_eq!(opens.len(), 1);
    assert_eq!(opens[0].path, path(&app, 1));
    assert!(opens[0].native_output.is_none());
    let payloads = probe.drain_switch_sources();
    assert_eq!(payloads.len(), 1);
    assert_eq!(payloads[0].source_epoch, 52);
    assert_eq!(payloads[0].user_rotation, Rotation::Cw270);
    assert_eq!(app.native_video_source_epoch_next, 53);
}

#[test]
fn video_rotation_1039_superseded_pending_source_does_not_generate_old_payload() {
    let mut app = fixture();
    let probe = install_source(&mut app);
    let ctx = egui::Context::default();
    set_rotation(&mut app, 1, Rotation::Cw90);
    set_rotation(&mut app, 2, Rotation::Cw180);
    app.native_video_source_epoch_next = 63;
    assert!(app.defer_native_video_source_swap_until_decoder_free(
        &ctx,
        1,
        None,
        false,
        false,
        "navigation",
        HistoryTrigger::UserChosen
    ));
    assert!(app.defer_native_video_source_swap_until_decoder_free(
        &ctx,
        2,
        None,
        false,
        false,
        "navigation",
        HistoryTrigger::UserChosen
    ));
    set_rotation(&mut app, 1, Rotation::Cw270);
    app.native_video_source_swap_pending
        .as_mut()
        .unwrap()
        .requested_at -= std::time::Duration::from_secs(1);
    let (_, opens) = VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        app.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(&ctx, || 0);
    });
    assert_eq!(opens.len(), 1);
    assert_eq!(opens[0].path, path(&app, 2));
    let payloads = probe.drain_switch_sources();
    assert_eq!(payloads.len(), 1);
    assert_eq!(payloads[0].fallback_file_name, "third.mp4");
    assert_eq!(payloads[0].user_rotation, Rotation::Cw180);
    assert_eq!(payloads[0].source_epoch, 63);
    assert_eq!(app.native_video_source_epoch_next, 64);
}
