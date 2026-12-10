use super::*;
use crate::rotation_db::Rotation;

fn zoom() -> crate::video::zoom_view::VideoZoomState {
    let mut zoom = crate::video::zoom_view::VideoZoomState::new();
    assert!(zoom.apply_wheel(
        120.0,
        [240.0, 180.0],
        [960.0, 540.0],
        crate::video::zoom_view::VideoZoomSourceGeometry::new(
            640,
            360,
            1,
            1,
            crate::video::display_metadata::VideoOrientation::IDENTITY
        )
    ));
    zoom
}

fn install(app: &mut App, path: PathBuf) -> crate::video::NativeUiProbeForTest {
    app.items = vec![GridItem::Video(path.clone())];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.fullscreen_idx = Some(0);
    let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
    let probe = player.install_native_ui_probe_for_test();
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    app.record_fs_cache_page_dims_for_spread(0);
    app.video_zoom_state = Some(zoom());
    probe
}

#[test]
fn video_rotation_1039_rotation_db_update_reaches_same_path_contexts_and_resets_zoom() {
    let mut env = setup_app_for_test();
    let path = env.tmp.path().join("shared.mp4");
    let other_path = env.tmp.path().join("other.mp4");
    let app = &mut env.app;
    let main_probe = install(app, path.clone());
    let mut same_probe = None;
    let same = app.build_window_context_for_test(103920, |owner| {
        same_probe = Some(install(owner, path.clone()));
    });
    let mut other_probe = None;
    let other = app.build_window_context_for_test(103921, |owner| {
        other_probe = Some(install(owner, other_path.clone()));
    });
    app.rotate_image_cw(0);
    let key = app.rotation_key_for_idx(0).unwrap();
    assert_eq!(
        app.rotation_db.as_ref().unwrap().get_key(&key),
        Some(Rotation::Cw90)
    );
    assert_eq!(app.video_user_rotation_for_idx(0), Rotation::Cw90);
    assert!(app.video_zoom_state.is_none());
    assert_eq!(
        main_probe.drain_video_rotation_commands(),
        vec![(0, Rotation::Cw90)]
    );
    assert_eq!(
        same_probe.as_ref().unwrap().drain_video_rotation_commands(),
        vec![(0, Rotation::Cw90)]
    );
    assert!(
        other_probe
            .as_ref()
            .unwrap()
            .drain_video_rotation_commands()
            .is_empty()
    );
    app.with_viewer_context(same, |owner| {
        assert_eq!(owner.get_rotation(0), Rotation::Cw90);
        assert!(owner.video_zoom_state.is_none());
        assert_eq!(
            owner.page_dims_cache.get(owner.items_generation, 0),
            Some((360, 640))
        );
    })
    .unwrap();
    app.with_viewer_context(other, |owner| {
        assert_eq!(owner.video_user_rotation_for_idx(0), Rotation::None);
        assert_eq!(owner.video_zoom_state, Some(zoom()));
        assert_eq!(
            owner.page_dims_cache.get(owner.items_generation, 0),
            Some((640, 360))
        );
    })
    .unwrap();
    // A no-op absolute edit must not reset zoom or publish a redundant rotation.
    app.video_zoom_state = Some(zoom());
    app.set_image_rotation(0, Rotation::Cw90).unwrap();
    assert!(main_probe.drain_video_rotation_commands().is_empty());
    assert_eq!(app.video_zoom_state, Some(zoom()));
}

#[test]
fn video_rotation_1039_keyed_owner_clear_updates_live_rotation_without_changing_schema() {
    let mut env = setup_app_for_test();
    let path = env.tmp.path().join("clear.mp4");
    let app = &mut env.app;
    let probe = install(app, path.clone());
    let key = crate::adjustment_db::normalize_path(&path);
    app.update_rotation_page_owner([(key, Rotation::Cw270)]);
    assert_eq!(
        probe.drain_video_rotation_commands(),
        vec![(0, Rotation::Cw270)]
    );
    app.replace_rotation_page_owner(Default::default());
    assert_eq!(
        probe.drain_video_rotation_commands(),
        vec![(0, Rotation::None)]
    );
    assert_eq!(app.get_rotation(0), Rotation::None);
}

#[test]
fn video_rotation_1039_deferred_output_uses_displayed_source_path_not_target_index() {
    let mut env = setup_app_for_test();
    let old_path = env.tmp.path().join("old.mp4");
    let next_path = env.tmp.path().join("next.mp4");
    let app = &mut env.app;
    let probe = install(app, old_path.clone());
    app.items.push(GridItem::Video(next_path.clone()));
    app.thumbnails.push(ThumbnailState::Pending);
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        panic!("video");
    };
    let output = player.take_native_output().unwrap();
    app.fullscreen_idx = Some(1);
    let now = Instant::now();
    app.native_video_source_swap_pending =
        Some(Box::new(native_video::NativeVideoSourceSwapPending {
            from_idx: 0,
            from_path: old_path.clone(),
            target_idx: 1,
            target_path: next_path.clone(),
            native_output: output,
            autoplay_override: None,
            ignore_resume: false,
            show_preparing_overlay: false,
            reason: "test",
            requested_at: now,
            deadline: now,
            input_seq: 0,
            history_trigger: HistoryTrigger::UserChosen,
            cursor_state: app.fullscreen_cursor_state(),
            parked_live_window_id: None,
            audio_mode_after_swap: false,
        }));
    app.set_image_rotation(1, Rotation::Cw270).unwrap();
    assert!(probe.drain_video_rotation_commands().is_empty());
    assert_eq!(
        app.video_user_rotation_for_path(&next_path),
        Rotation::Cw270
    );
    app.set_image_rotation(0, Rotation::Cw90).unwrap();
    assert_eq!(
        probe.drain_video_rotation_commands(),
        vec![(0, Rotation::Cw90)]
    );
    assert!(app.video_zoom_state.is_none());
}
