//! Headless tests of the real open, navigation, activation and close handlers.
use super::presentation_transition::{DetachedTargetLease, PresentationRequest};
use super::*;
use crate::detached_window_geometry::{PhysicalRect, PhysicalWindowPlacement};

pub(crate) fn install_still(app: &mut App, ctx: &egui::Context, idx: usize) {
    let pixels = Arc::new(egui::ColorImage::filled([8, 12], egui::Color32::WHITE));
    app.fs_cache.insert(
        idx,
        FsCacheEntry::Static {
            tex: ctx.load_texture(
                format!("exchange_{idx}"),
                (*pixels).clone(),
                Default::default(),
            ),
            pixels,
            source_dims: Some([8, 12]),
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
            pdf_metadata: None,
            preview: None,
            pdf_rerender_failures: Vec::new(),
        },
    );
}

pub(crate) fn install_media(app: &mut App, idx: usize) {
    let path = grid_item_media_path(&app.items[idx]).unwrap().to_path_buf();
    let player = crate::video::VideoPlayer::disconnected_for_test(path, 3.0);
    player.set_playing(true);
    app.fs_cache.insert(
        idx,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
}

pub(crate) fn install_items(app: &mut App, ctx: &egui::Context, root: &Path, audio: bool) {
    let media = |name: &str| {
        if audio {
            GridItem::Audio(root.join(name).with_extension("mp3"))
        } else {
            GridItem::Video(root.join(name))
        }
    };
    app.items = vec![
        media("a.mp4"),
        media("b.mp4"),
        GridItem::Image(root.join("1.png")),
        GridItem::Image(root.join("2.png")),
    ];
    for idx in 0..2 {
        std::fs::write(grid_item_media_path(&app.items[idx]).unwrap(), b"fake").unwrap();
    }
    for name in ["1.png", "2.png"] {
        image::RgbaImage::from_pixel(8, 12, image::Rgba([20, 40, 60, 255]))
            .save(root.join(name))
            .unwrap();
    }
    app.image_metas = vec![None; 4];
    app.thumbnails = (0..4).map(|_| ThumbnailState::Pending).collect();
    app.rebuild_visible_indices();
    app.selected = Some(0);
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.settings.detached_viewer_enabled = false;
    app.settings.fullfeature_media_window = true;
    install_media(app, 0);
    install_still(app, ctx, 2);
    install_still(app, ctx, 3);
}

pub(crate) fn open_grid(app: &mut App, ctx: &egui::Context, idx: usize) {
    assert!(app.prepare_detached_context_for_grid_open(ctx, idx));
    app.fs_open_intent_from_grid = true.into();
    app.open_fullscreen(idx, HistoryTrigger::UserChosen);
}

// §1.1407: use the real admission/open paths and hold the media startup gate so
// the tests never need a decoder or audio device for the destination item.
fn hold_media_startup(app: &mut App) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel();
    app.vst3_startup_load = Some(Vst3StartupLoadPending {
        rx,
        progress: Arc::new(Mutex::new(String::new())),
        started_at: std::time::Instant::now(),
    });
    tx
}

#[derive(Clone, Copy, Debug)]
enum GridMediaOpenRoute {
    Enter,
    DoubleClick,
    Gamepad,
    Script,
    LoadedFile,
}

fn select_and_open_media(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
    route: GridMediaOpenRoute,
) {
    app.selected = Some(idx);
    match route {
        GridMediaOpenRoute::Enter => {
            assert_eq!(
                app.execute_grid_open_selected(ctx, false).admission,
                ActionAdmission::Accepted
            );
        }
        GridMediaOpenRoute::DoubleClick => {
            let _ = crate::ui_main::ratingnav649_pointer_open_for_test(app, idx, false);
        }
        GridMediaOpenRoute::Gamepad => {
            let _ = app.handle_gamepad_grid_accept(ctx);
        }
        GridMediaOpenRoute::Script => {
            use super::operation_script_runtime::{ScriptInputSurface, ScriptRunResult};
            use crate::operation_script::{CompiledOperationScript, OperationScriptState};
            app.settings.operation_script_enabled = true;
            let source = r#"fn slots() { [#{slot:1,label:"open",run:"entry"}] }
                             fn entry(s) { ["GridOpenSelected"] }"#;
            app.operation_script.state = OperationScriptState::Ready(Box::new(
                CompiledOperationScript::compile(source).unwrap(),
            ));
            assert!(matches!(
                app.run_script_slot(ctx, 1, ScriptInputSurface::Grid, false),
                ScriptRunResult::Grid {
                    rejected: false,
                    ..
                }
            ));
        }
        GridMediaOpenRoute::LoadedFile => {
            let path = grid_item_media_path(&app.items[idx]).unwrap().to_path_buf();
            assert_eq!(
                app.open_loaded_file_fullscreen(&path, "test_1407").unwrap(),
                idx
            );
        }
    }
}

#[test]
fn linked_media_grid_open_keeps_host_across_routes_and_media_kinds() {
    use super::detached_window_manager::DetachedWindowTestEvent;
    for (audio_a, audio_b) in [(false, false), (false, true), (true, false), (true, true)] {
        for route in [
            GridMediaOpenRoute::Enter,
            GridMediaOpenRoute::DoubleClick,
            GridMediaOpenRoute::Gamepad,
            GridMediaOpenRoute::Script,
            GridMediaOpenRoute::LoadedFile,
        ] {
            let mut app = setup_app_for_test();
            let ctx = egui::Context::default();
            let root = app.tmp.path().to_path_buf();
            install_items(&mut app, &ctx, &root, audio_a);
            app.items[1] = if audio_b {
                GridItem::Audio(root.join("next.mp3"))
            } else {
                GridItem::Video(root.join("next.mp4"))
            };
            std::fs::write(grid_item_media_path(&app.items[1]).unwrap(), b"fake").unwrap();
            app.current_folder = Some(root);
            open_grid(&mut app, &ctx, 0);
            let id = app.detached_viewer_window_id().unwrap();
            let context = app.projected_viewer_context_id();
            app.set_detached_window_live_hwnds_for_test([0x1407]);
            let _backend = super::tests::backend_window_for_test(&ctx, id, 0x1407);
            app.register_detached_window_hwnd_after_show(
                &ctx,
                id,
                "active",
                App::detached_image_window_viewport_id(id),
            );
            let claim = app.detached_window_manager.host_claim_alive(id).unwrap();
            let generation = app.detached_viewer_host_generation;
            let placement = placement(false);
            app.set_detached_window_runtime_placement(id, placement, "test_1407");
            let _startup = hold_media_startup(&mut app);
            app.detached_window_manager
                .lifecycle_history_for_test
                .clear();
            select_and_open_media(&mut app, &ctx, 1, route);
            assert_eq!(app.fullscreen_idx, Some(1), "{route:?}");
            assert_eq!(app.detached_viewer_window_id(), Some(id));
            assert_eq!(app.active_detached_window_id(), Some(id));
            assert_eq!(
                app.locate_window_context(id),
                Some((context, ContextResidence::Mounted))
            );
            assert_eq!(
                app.detached_window_manager.host_claim_alive(id),
                Some(claim)
            );
            assert_eq!(app.detached_viewer_host_generation, generation);
            assert_eq!(app.detached_window_runtime_placement(id), Some(placement));
            assert!(!app.fs_cache.contains_key(&0));
            assert_eq!(
                app.vst3_deferred_media_open.map(|request| request.idx),
                Some(1)
            );
            assert!(app.detached_image_windows.is_empty());
            assert!(
                app.detached_window_manager
                    .lifecycle_history_for_test
                    .iter()
                    .all(|event| match event {
                        DetachedWindowTestEvent::Transition(transition) =>
                            transition.window_id == id
                                && !matches!(
                                    transition.to,
                                    DetachedWindowState::ParkedLive | DetachedWindowState::Closing
                                ),
                        DetachedWindowTestEvent::ShowRequested { window_id, .. } =>
                            *window_id == id,
                        DetachedWindowTestEvent::HostRegistered { .. }
                        | DetachedWindowTestEvent::HostRetired { .. } => false,
                    }),
                "{route:?}: {:?}",
                app.detached_window_manager.lifecycle_history_for_test
            );
            let focus_requests = app
                .detached_window_manager
                .lifecycle_history_for_test
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        DetachedWindowTestEvent::ShowRequested { focus: true, .. }
                    )
                })
                .count();
            assert_eq!(focus_requests, usize::from(!audio_b));
            assert_eq!(app.detached_viewer_focus_requested, audio_b);
        }
    }
}

#[test]
fn linked_media_grid_image_open_keeps_playing_or_deferred_media() {
    for pending_b in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        app.settings.video_hw_decode = false;
        app.settings.audio_normalize_enabled = false;
        open_grid(&mut app, &ctx, 0);
        let id = app.detached_viewer_window_id().unwrap();
        let original_player = match app.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => player.media_identity(),
            _ => unreachable!(),
        };
        app.set_detached_window_host_for_test(id, 0x1407);
        let _startup = hold_media_startup(&mut app);
        if pending_b {
            select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
            assert_eq!(
                app.vst3_deferred_media_open.map(|request| request.idx),
                Some(1)
            );
        }
        select_and_open_media(&mut app, &ctx, 2, GridMediaOpenRoute::Enter);
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(app.selected, Some(2));
        assert_eq!(
            app.detached_window_state(id),
            Some(DetachedWindowState::ParkedLive)
        );
        let undo = (app.meta_undo.undo_len(), app.meta_undo.redo_len());
        if pending_b {
            app.vst3_startup_load = None;
            let (_, opens) = super::detached_placement::with_host_geometry_for_test(
                id,
                placement(false).outer,
                false,
                || {
                    crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                        app.resume_deferred_vst3_media_open(&ctx);
                    })
                },
            );
            assert_eq!(opens.len(), 1);
            assert_eq!(
                opens[0].path.as_path(),
                grid_item_media_path(&app.items[1]).unwrap()
            );
            assert!(opens[0].autoplay);
        }
        app.with_window_viewer_context(id, |owner| {
            let idx = usize::from(pending_b);
            assert_eq!(owner.fullscreen_idx, Some(idx));
            assert!(matches!(owner.fs_cache.get(&idx), Some(FsCacheEntry::Video { player, .. })
                if pending_b || (player.media_identity() == original_player && player.intent_playing())));
        }).unwrap();
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(app.selected, Some(2));
        assert_eq!((app.meta_undo.undo_len(), app.meta_undo.redo_len()), undo);
    }
}

#[test]
fn linked_media_grid_open_supersedes_decoder_wait_and_first_frame_wait() {
    for decoder_wait in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        app.settings.video_hw_decode = false;
        app.settings.audio_normalize_enabled = false;
        app.items[3] = GridItem::Video(root.join("c.mp4"));
        std::fs::write(root.join("c.mp4"), b"fake").unwrap();
        app.fs_cache.remove(&3);
        open_grid(&mut app, &ctx, 0);
        let id = app.detached_viewer_window_id().unwrap();
        let _startup = hold_media_startup(&mut app);
        select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
        app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, intent| {
            assert_eq!(idx, 1);
            let path = grid_item_media_path(&owner.items[idx])
                .unwrap()
                .to_path_buf();
            if decoder_wait {
                owner.defer_native_video_open_until_detached_host(idx, &path, intent, None, false);
                owner
                    .native_video_open_pending
                    .as_mut()
                    .unwrap()
                    .wait_for_detached_host = false;
            } else {
                let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
                player.set_last_displayed_pts_for_test(f64::NAN);
                owner.fs_cache.insert(
                    idx,
                    FsCacheEntry::Video {
                        player: Box::new(player),
                        load_seq: 0,
                    },
                );
            }
        });
        select_and_open_media(&mut app, &ctx, 3, GridMediaOpenRoute::Enter);
        app.poll_native_video_open_pending_with_readiness(
            &ctx,
            |_| true,
            || 0,
            |_, _, _| panic!("B must be retired"),
        );
        assert_eq!(app.fullscreen_idx, Some(3));
        assert_eq!(app.detached_viewer_window_id(), Some(id));
        assert!(!app.fs_cache.contains_key(&1));
        assert!(app.native_video_open_pending.is_none());
        app.set_detached_window_host_for_test(id, 0x1407);
        app.vst3_startup_load = None;
        let (_, opens) = super::detached_placement::with_host_geometry_for_test(
            id,
            placement(false).outer,
            false,
            || {
                crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                    app.resume_deferred_vst3_media_open(&ctx);
                })
            },
        );
        assert_eq!(opens.len(), 1);
        assert_eq!(
            opens[0].path.as_path(),
            grid_item_media_path(&app.items[3]).unwrap()
        );
        assert!(app.fs_cache.contains_key(&3));
    }
}

#[test]
fn linked_media_grid_same_target_and_vst_wait_open_once() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    app.settings.video_hw_decode = false;
    app.settings.audio_normalize_enabled = false;
    app.fs_cache.remove(&0);
    let _startup = hold_media_startup(&mut app);
    open_grid(&mut app, &ctx, 0);
    let id = app.detached_viewer_window_id().unwrap();
    assert_eq!(
        app.vst3_deferred_media_open.map(|request| request.idx),
        Some(0)
    );
    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
    let accepted_count = app.fullscreen_open_events_for_test.len();
    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
    assert_eq!(app.fullscreen_open_events_for_test.len(), accepted_count);
    app.set_detached_window_host_for_test(id, 0x1407);
    app.vst3_startup_load = None;
    let (_, opens) = super::detached_placement::with_host_geometry_for_test(
        id,
        placement(false).outer,
        false,
        || {
            crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                app.resume_deferred_vst3_media_open(&ctx);
                app.resume_deferred_vst3_media_open(&ctx);
                select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
            })
        },
    );
    assert_eq!(opens.len(), 1);
    assert_eq!(opens[0].path, grid_item_media_path(&app.items[1]).unwrap());
    assert_eq!(app.fullscreen_open_events_for_test.len(), accepted_count);
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(app.detached_viewer_window_id(), Some(id));
}

#[test]
fn linked_media_grid_open_saves_audio_clock_before_clearing_mode() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    app.items[1] = GridItem::Audio(root.join("b.mp3"));
    std::fs::write(root.join("b.mp3"), b"fake").unwrap();
    open_grid(&mut app, &ctx, 0);
    let path = grid_item_media_path(&app.items[0]).unwrap().to_path_buf();
    let player = crate::video::VideoPlayer::disconnected_for_test(path.clone(), 40.0);
    player.set_last_displayed_pts_for_test(10.0);
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    app.video_audio_mode = Some(0);
    let _startup = hold_media_startup(&mut app);
    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
    let key = crate::adjustment_db::normalize_path(&path);
    let saved = app
        .settings
        .video_resume_positions
        .get(&key)
        .expect("previous audio clock saved");
    assert_eq!(*saved.stored_secs(), 40.0);
    assert!(app.video_audio_mode.is_none());
}

#[test]
fn linked_media_grid_open_discards_previous_fast_or_tile_navigation() {
    for tile in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        app.settings.video_hw_decode = false;
        app.settings.audio_normalize_enabled = false;
        app.items[3] = GridItem::Video(root.join("c.mp4"));
        std::fs::write(root.join("c.mp4"), b"fake").unwrap();
        app.fs_cache.remove(&3);
        open_grid(&mut app, &ctx, 0);
        let target_path = grid_item_media_path(&app.items[1]).unwrap().to_path_buf();
        let now = std::time::Instant::now();
        if tile {
            app.video_tile_mode_active = true;
            app.video_tile_swap_pending = Some(VideoTileSwapPending {
                target_idx: 1,
                target_path,
                source_epoch: 1,
                started_at: now,
                deadline: now + std::time::Duration::from_secs(5),
                parked_live_window_id: None,
            });
        } else {
            app.native_video_fast_swap_pending = Some(NativeVideoFastSwapPending {
                target_idx: 1,
                target_path,
                source_epoch: 1,
                started_at: now,
                deadline: now + std::time::Duration::from_secs(5),
                parked_live_window_id: None,
            });
            app.video_audio_mode = Some(0);
        }
        app.native_video_deferred_nav_delta = Some(1);
        let _startup = hold_media_startup(&mut app);
        select_and_open_media(&mut app, &ctx, 3, GridMediaOpenRoute::Enter);
        app.poll_native_video_fast_swap(&ctx);
        app.poll_video_tile_swap(&ctx);
        assert_eq!(app.fullscreen_idx, Some(3));
        assert!(app.native_video_deferred_nav_delta.is_none());
        assert!(app.native_video_fast_swap_pending.is_none());
        assert!(app.video_tile_swap_pending.is_none());
        assert!(!app.video_tile_mode_active);
        assert!(app.video_audio_mode.is_none());
        let id = app.detached_viewer_window_id().unwrap();
        app.set_detached_window_host_for_test(id, 0x1407);
        app.vst3_startup_load = None;
        let (_, opens) = super::detached_placement::with_host_geometry_for_test(
            id,
            placement(false).outer,
            false,
            || {
                crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                    app.resume_deferred_vst3_media_open(&ctx);
                })
            },
        );
        assert_eq!(opens.len(), 1);
        assert_eq!(
            opens[0].path.as_path(),
            grid_item_media_path(&app.items[3]).unwrap()
        );
        assert!(
            !opens[0]
                .native_output
                .as_ref()
                .expect("ordinary video output")
                .initial_tile_overlay
        );
        assert!(opens[0].autoplay);
    }
}

#[test]
fn linked_media_grid_open_uses_viewer_entry_mirror_notice() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    open_grid(&mut app, &ctx, 0);
    app.display_mirror.0 = true;
    app.fs_feedback_toast = None;
    install_media(&mut app, 1);
    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .is_some_and(|toast| toast.0 == "左右反転で表示しています")
    );
}

#[test]
fn linked_media_grid_open_uses_grid_resume_settings_for_video_and_audio() {
    use crate::settings::{ResumeMode, VideoResumePosition};
    for audio in [false, true] {
        for from_start in [false, true] {
            let mut app = setup_app_for_test();
            let ctx = egui::Context::default();
            let root = app.tmp.path().to_path_buf();
            install_items(&mut app, &ctx, &root, audio);
            app.settings.video_hw_decode = false;
            app.settings.audio_normalize_enabled = false;
            open_grid(&mut app, &ctx, 0);
            let id = app.detached_viewer_window_id().unwrap();
            app.set_detached_window_host_for_test(id, 0x1407);
            app.settings.video_grid_open_starts_from_beginning = from_start;
            app.settings.video_nav_resume = if from_start {
                ResumeMode::Resume
            } else {
                ResumeMode::FromStart
            };
            app.settings.music_open_resume = if from_start {
                ResumeMode::FromStart
            } else {
                ResumeMode::Resume
            };
            app.settings.music_nav_resume = app.settings.video_nav_resume;
            let path = grid_item_media_path(&app.items[1]).unwrap().to_path_buf();
            let saved = VideoResumePosition::Media(12.0);
            app.settings
                .video_resume_positions
                .insert(crate::adjustment_db::normalize_path(&path), saved);
            app.display_mirror.0 = true;
            app.feedback_toasts_for_test.clear();
            let (_, opens) = super::detached_placement::with_host_geometry_for_test(
                id,
                placement(false).outer,
                false,
                || {
                    crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                        select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
                    })
                },
            );
            assert_eq!(opens.len(), 1);
            assert_eq!(opens[0].path, path);
            assert_eq!(opens[0].resume, (!from_start).then_some(saved));
            assert!(opens[0].autoplay);
            if !audio {
                let probe = opens[0].native_probe.as_ref().expect("native output");
                assert_eq!(
                    probe
                        .drain_toasts()
                        .iter()
                        .filter(|(text, _)| text == "左右反転で表示しています")
                        .count(),
                    1
                );
            }
            assert_eq!(app.detached_viewer_window_id(), Some(id));
        }
    }
}

#[test]
fn linked_media_grid_reopen_discards_late_manual_navigation_after_parking() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, true);
    app.current_folder = Some(root);
    app.settings.audio_normalize_enabled = false;
    open_grid(&mut app, &ctx, 0);
    let window_id = app.detached_viewer_window_id().unwrap();

    let (request_tx, request_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    app.media_navigation_resolver = Some(MediaNavigationResolver {
        request_tx,
        result_rx,
        next_request_id: 0,
    });
    let order = app.get_nav_indices();
    app.start_manual_media_navigation(
        &ctx,
        &order,
        0,
        1,
        false,
        "late_linked_audio",
        ManualMediaNavigationLanding::Fullscreen,
    );
    let request = request_rx
        .try_recv()
        .expect("manual next submitted a request");
    assert_eq!(
        app.media_navigation_pending
            .as_ref()
            .map(|pending| pending.request_id),
        Some(request.request_id)
    );

    let (_, opens) = crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.detached_viewer_window_id(), Some(window_id));
        select_and_open_media(&mut app, &ctx, 0, GridMediaOpenRoute::Enter);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.detached_viewer_window_id(), Some(window_id));
    });
    assert_eq!(opens.len(), 2);
    assert_eq!(
        opens[0].path.as_path(),
        grid_item_media_path(&app.items[1]).unwrap()
    );
    assert_eq!(
        opens[1].path.as_path(),
        grid_item_media_path(&app.items[0]).unwrap()
    );
    let player_identity = match app.fs_cache.get(&0).unwrap() {
        FsCacheEntry::Video { player, .. } => player.media_identity(),
        _ => unreachable!(),
    };

    select_and_open_media(&mut app, &ctx, 2, GridMediaOpenRoute::Enter);
    assert_eq!(app.fullscreen_idx, Some(2));
    assert_eq!(
        app.detached_window_state(window_id),
        Some(DetachedWindowState::ParkedLive)
    );
    // The old request could otherwise become current again in ParkedLive: A has
    // the same index, and the parked owner deliberately ignores main-grid input_seq.
    let request_retired = app.media_navigation_pending.is_none();
    result_tx
        .send(MediaNavigationResolverResponse {
            request_id: request.request_id,
            result: MediaNavigationResolveResult {
                target_idx: Some(1),
                missing: Vec::new(),
            },
        })
        .unwrap();
    let (_, late_opens) =
        crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
            app.poll_parked_live_detached_windows(&ctx);
        });
    app.with_window_viewer_context(window_id, |owner| {
        assert_eq!(owner.fullscreen_idx, Some(0));
        assert!(
            matches!(owner.fs_cache.get(&0), Some(FsCacheEntry::Video { player, .. })
            if player.media_identity() == player_identity)
        );
        assert!(!owner.fs_cache.contains_key(&1));
    })
    .unwrap();
    assert!(late_opens.is_empty());
    assert!(
        request_retired,
        "item departure must cancel the unresolved request"
    );
    assert_eq!(app.fullscreen_idx, Some(2));
    assert_eq!(app.selected, Some(2));
}

#[test]
fn linked_media_grid_open_resumes_sidecar_restore_once_in_same_window() {
    for audio in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, audio);
        app.current_folder = Some(root.clone());
        app.settings.video_hw_decode = false;
        app.settings.audio_normalize_enabled = false;
        open_grid(&mut app, &ctx, 0);
        let window_id = app.detached_viewer_window_id().unwrap();
        app.set_detached_window_host_for_test(window_id, 0x1407);
        let host = app
            .detached_window_manager
            .host_claim_alive(window_id)
            .unwrap();
        let original_player = match app.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => player.media_identity(),
            _ => unreachable!(),
        };
        let _thumb_rx = app.activate_live_main_sidecar_restore_for_test(root);
        app.fullscreen_open_events_for_test.clear();

        let (_, opens) = super::detached_placement::with_host_geometry_for_test(
            window_id,
            placement(false).outer,
            false,
            || {
                crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
                    assert!(app.sidecar_restore_deferred_fullscreen_wait_active());
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert_eq!(app.detached_viewer_window_id(), Some(window_id));
                    assert!(
                        matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Video { player, .. })
                        if player.media_identity() == original_player)
                    );
                    assert!(app.fullscreen_open_events_for_test.is_empty());

                    // Resume through the live restore's real terminal and deferred open.
                    app.poll_sidecar_restore(&ctx);
                    app.poll_sidecar_restore(&ctx);
                })
            },
        );
        assert!(app.sidecar_restore.is_none());
        assert_eq!(opens.len(), 1);
        assert_eq!(
            opens[0].path.as_path(),
            grid_item_media_path(&app.items[1]).unwrap()
        );
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.detached_viewer_window_id(), Some(window_id));
        assert_eq!(
            app.detached_window_manager.host_claim_alive(window_id),
            Some(host)
        );
        assert!(app.detached_image_windows.is_empty());
        assert!(!app.fs_cache.contains_key(&0));
        assert!(
            matches!(app.fs_cache.get(&1), Some(FsCacheEntry::Video { player, .. })
            if player.media_identity() != original_player)
        );
        assert_eq!(
            app.fullscreen_open_events_for_test
                .iter()
                .filter(|event| matches!(event, FullscreenOpenTestEvent::Accepted { index: 1, .. }))
                .count(),
            1
        );
    }
}

#[test]
fn linked_media_grid_open_refusals_keep_previous_player() {
    for barrier in ["f12", "modal", "restore", "remote"] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        open_grid(&mut app, &ctx, 0);
        let id = app.detached_viewer_window_id().unwrap();
        let player_identity = match app.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, .. } => player.media_identity(),
            _ => unreachable!(),
        };
        let _modal;
        match barrier {
            "f12" => {
                app.video_presentation_transition
                    .reset_stable(ViewerPresentation::DetachedWindow);
                app.video_presentation_transition.request_transition(
                    ViewerPresentation::MainWindow,
                    false,
                    false,
                    0,
                    None,
                    None,
                );
            }
            "modal" => {
                _modal = app.hold_book_structure_for_test();
                // The common prepare seam itself must refuse, including callers that
                // do not route through the main keyboard admission first.
                assert!(matches!(
                    app.prepare_detached_context_for_grid_open_with_admission(
                        &ctx,
                        1,
                        GridOpenListChange::Preserve
                    ),
                    std::ops::ControlFlow::Break(ActionAdmission::Rejected)
                ));
            }
            "restore" => app.activate_sidecar_restore_modal_for_test(root),
            "remote" => {
                let handle = crate::remote_ipc::session::SessionHandle::new();
                app.set_remote_session_handle(handle.clone());
                handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
                    client_id: "test".into(),
                    peer: mimageviewer_ipc::SessionPeerInfo {
                        connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                        device_name: None,
                    },
                });
            }
            _ => unreachable!(),
        }
        app.selected = Some(1);
        let expected = if barrier == "restore" {
            ActionAdmission::Accepted
        } else {
            ActionAdmission::Rejected
        };
        assert_eq!(
            app.execute_grid_open_selected(&ctx, false).admission,
            expected,
            "{barrier}"
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.detached_viewer_window_id(), Some(id));
        assert!(
            matches!(app.fs_cache.get(&0), Some(FsCacheEntry::Video { player, .. })
            if player.media_identity() == player_identity && player.intent_playing())
        );
        assert!(app.detached_image_windows.is_empty());
    }
}

#[test]
fn linked_media_grid_closing_window_uses_existing_handoff() {
    let mut results = Vec::new();
    for list_change in [GridOpenListChange::Preserve, GridOpenListChange::Replace] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        open_grid(&mut app, &ctx, 0);
        let id = app.detached_viewer_window_id().unwrap();
        app.transition_detached_window_state(id, DetachedWindowState::Closing, "test_1407");
        let admission =
            app.prepare_detached_context_for_grid_open_with_admission(&ctx, 1, list_change);
        results.push((
            admission,
            app.fullscreen_idx,
            app.detached_viewer_window_id(),
            app.detached_window_state(id),
            app.detached_image_windows.len(),
        ));
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn linked_media_grid_open_does_not_inherit_browser_window_purpose() {
    use super::detached_window_manager::DetachedWindowPurpose;
    use super::external_open::MainReturn;
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, true);
    let request = ViewerOpenRequest::new(ViewerOpenIntent::ExternalView {
        placement: None,
        main_return: MainReturn::Tray,
    });
    app.open_fullscreen_with_adoption(
        0,
        HistoryTrigger::UserChosen,
        None,
        ViewerOpenAdoption::requested(request),
    );
    let old = app.detached_viewer_window_id().unwrap();
    assert_eq!(
        app.detached_window_manager.runtime(old).unwrap().purpose(),
        DetachedWindowPurpose::BrowserView
    );
    assert!(app.browser_view_blocks_detached_toggle());
    let _startup = hold_media_startup(&mut app);
    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
    let new = app.detached_viewer_window_id().unwrap();
    assert_ne!(old, new);
    assert!(app.detached_window_manager.runtime(old).is_none());
    let runtime = app.detached_window_manager.runtime(new).unwrap();
    assert_eq!(runtime.purpose(), DetachedWindowPurpose::Normal);
    assert_eq!(runtime.main_return(), MainReturn::Keep);
    assert!(!app.browser_view_blocks_detached_toggle());
    let effects = super::detached_close::MainReturnEffectsGuard::install();
    app.close_fullscreen();
    assert!(effects.actions().is_empty());
}

#[test]
fn linked_media_grid_replacing_list_keeps_media_park_behavior() {
    use crate::filename_stack::{StackMember, StackView};
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    let members = app.items[..2]
        .iter()
        .map(|item| StackMember {
            path: grid_item_media_path(item).unwrap().to_path_buf(),
            mtime: 0,
            size: Some(1),
            sort_meta: crate::settings::ListingSortMetadata::new(0, Some(1)),
            is_video: true,
        })
        .collect();
    let view = StackView::build(
        root.clone(),
        Vec::new(),
        Vec::new(),
        members,
        '_',
        crate::settings::SortOrder::FileName,
    );
    let (items, metas) = view.materialize_aggregated();
    app.items = items;
    app.image_metas = metas;
    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
    app.fs_cache.clear();
    app.current_folder = Some(root);
    app.rebuild_visible_indices();
    install_media(&mut app, 0);
    open_grid(&mut app, &ctx, 0);
    let id = app.detached_viewer_window_id().unwrap();
    app.stack_view = Some(Arc::new(view));
    app.stack_mode_requested = true;
    let route = app.stack_try_open_from_grid_with_admission(&ctx, 1, false);
    assert!(route.handled);
    assert_eq!(route.admission, ActionAdmission::Accepted);
    assert_eq!(
        app.detached_window_state(id),
        Some(DetachedWindowState::ParkedLive)
    );
    assert_eq!(app.fullscreen_idx, None);
}

#[test]
fn linked_media_grid_open_preserves_borderless_restore_placement() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    open_grid(&mut app, &ctx, 0);
    let id = app.detached_viewer_window_id().unwrap();
    let normal = placement(false);
    app.set_detached_window_runtime_placement(id, normal, "test_1407");
    app.write_detached_viewer_borderless_state(
        true,
        Some(normal),
        "test_1407",
        "f11_committed_fixture",
    );
    let _startup = hold_media_startup(&mut app);
    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
    assert_eq!(app.detached_viewer_window_id(), Some(id));
    assert!(app.detached_viewer_borderless_fullscreen);
    assert_eq!(app.detached_viewer_restore_placement, Some(normal));
    assert_eq!(app.detached_window_runtime_placement(id), Some(normal));
}

#[test]
fn linked_media_grid_container_open_parks_current_media() {
    for pdf in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        let path = root.join(if pdf { "book.pdf" } else { "book.zip" });
        std::fs::write(&path, b"fixture").unwrap();
        app.items[2] = if pdf {
            GridItem::PdfFile(path)
        } else {
            GridItem::ZipFile(path)
        };
        app.fs_cache.remove(&2);
        app.settings.auto_fullscreen_zip_pdf = true;
        open_grid(&mut app, &ctx, 0);
        let id = app.detached_viewer_window_id().unwrap();
        let _ = app.accept_grid_container_open_with_admission(&ctx, 2);
        assert_eq!(
            app.detached_window_state(id),
            Some(DetachedWindowState::ParkedLive)
        );
        assert_eq!(app.fullscreen_idx, None);
    }
}

#[test]
fn linked_media_grid_open_preserves_parked_still_window() {
    use super::detached_window_manager::DetachedWindowTestEvent;
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    app.fs_cache.remove(&0);
    app.settings.detached_viewer_enabled = true;
    open_grid(&mut app, &ctx, 2);
    let still = app.detached_viewer_window_id().unwrap();
    let _startup = hold_media_startup(&mut app);
    open_grid(&mut app, &ctx, 0);
    let media = app.detached_viewer_window_id().unwrap();
    assert_ne!(still, media);
    assert_eq!(
        app.detached_window_state(still),
        Some(DetachedWindowState::Parked)
    );
    app.detached_window_manager
        .lifecycle_history_for_test
        .clear();
    select_and_open_media(&mut app, &ctx, 1, GridMediaOpenRoute::Enter);
    assert_eq!(app.detached_viewer_window_id(), Some(media));
    assert_eq!(
        app.detached_window_state(still),
        Some(DetachedWindowState::Parked)
    );
    assert!(
        app.detached_image_windows
            .iter()
            .any(|window| window.id == still)
    );
    assert!(
        app.detached_window_manager
            .lifecycle_history_for_test
            .iter()
            .all(|event| match event {
                DetachedWindowTestEvent::Transition(transition) => transition.window_id != still,
                DetachedWindowTestEvent::HostRegistered { window_id, .. }
                | DetachedWindowTestEvent::HostRetired { window_id, .. }
                | DetachedWindowTestEvent::ShowRequested { window_id, .. } => *window_id != still,
            })
    );
}

#[test]
fn linked_media_loaded_file_open_after_list_reload_replaces_window() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    app.current_folder = Some(root.clone());
    open_grid(&mut app, &ctx, 0);
    let old = app.detached_viewer_window_id().unwrap();
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    let next = other.join("next.mp4");
    std::fs::write(&next, b"fixture").unwrap();
    app.load_folder_and_finish_for_test(other);
    assert_ne!(app.detached_viewer_window_id(), Some(old));
    let _startup = hold_media_startup(&mut app);
    let opened = app
        .open_loaded_file_fullscreen(&next, "test_1407_reload")
        .unwrap();
    assert_eq!(app.fullscreen_idx, Some(opened));
    assert_ne!(app.detached_viewer_window_id(), Some(old));
    assert!(app.detached_window_manager.runtime(old).is_none());
}

/// A normal list open, followed by a different main open and actual media activation.
/// No test writes the independence flag.
pub(crate) fn activate_independent_media(
    app: &mut App,
    ctx: &egui::Context,
) -> (u64, ViewerContextId) {
    open_grid(app, ctx, 0);
    let a = app.detached_viewer_window_id().unwrap();
    assert!(!app.detached_viewer_independent_active);
    open_grid(app, ctx, 3);
    assert_eq!(
        app.detached_window_state(a),
        Some(DetachedWindowState::ParkedLive)
    );
    assert!(app.activate_detached_image_window_snapshot(ctx, a));
    let c = app.active_viewer_context_id().unwrap();
    app.with_viewer_context(c, |owner| {
        assert!(owner.detached_viewer_independent_active);
        assert_eq!(owner.fullscreen_idx, Some(0));
    })
    .unwrap();
    (a, c)
}

pub(crate) fn placement(maximized: bool) -> PhysicalWindowPlacement {
    PhysicalWindowPlacement {
        outer: PhysicalRect {
            left: 210,
            top: 130,
            right: 1010,
            bottom: 730,
        },
        maximized,
    }
}

/// Feed the actual async navigation handler a deterministic worker response.
pub(crate) fn resolve_navigation(
    app: &mut App,
    ctx: &egui::Context,
    target: Option<usize>,
    native: bool,
) {
    let (request_tx, request_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    app.media_navigation_resolver = Some(MediaNavigationResolver {
        request_tx,
        result_rx,
        next_request_id: 0,
    });
    let current = app.fullscreen_idx.unwrap();
    if native {
        app.navigate_native_video_fullscreen(ctx, current, 1);
    } else {
        let order = app.get_nav_indices();
        app.start_manual_media_navigation(
            ctx,
            &order,
            current,
            1,
            false,
            "exchange_test",
            ManualMediaNavigationLanding::Fullscreen,
        );
    }
    let request = request_rx
        .try_recv()
        .expect("real handler submitted resolver request");
    result_tx
        .send(MediaNavigationResolverResponse {
            request_id: request.request_id,
            result: MediaNavigationResolveResult {
                target_idx: target,
                missing: Vec::new(),
            },
        })
        .unwrap();
    app.poll_media_navigation_pending(ctx);
    assert!(app.media_navigation_pending.is_none());
}

#[test]
fn independent_media_exchange_navigation_retires_a_preserves_c_and_depth_on_b() {
    for audio in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, audio);
        let (a, c) = activate_independent_media(&mut app, &ctx);
        let main = (
            app.items.clone(),
            app.selected,
            app.fullscreen_idx,
            app.items_generation,
        );
        app.with_viewer_context(c, |owner| {
            let items = owner.items.clone();
            let order = owner.visible_indices.clone();
            owner.set_detached_window_runtime_placement(a, placement(false), "test");
            install_still(owner, &ctx, 2);
            install_still(owner, &ctx, 3);
            resolve_navigation(owner, &ctx, None, !audio);
            assert_eq!(
                owner.detached_viewer_window_id(),
                Some(a),
                "no candidate keeps A"
            );
            assert!(owner.fs_cache.contains_key(&0));
            resolve_navigation(owner, &ctx, Some(2), !audio);
            let b = owner.detached_viewer_window_id().unwrap();
            assert_ne!(a, b);
            assert_eq!(owner.locate_window_context(a), None);
            assert_eq!(owner.detached_window_state(a), None);
            assert!(!owner.detached_image_windows.iter().any(|w| w.id == a));
            assert!(!owner.deferred_detached_image_window_views.contains_key(&a));
            assert_eq!(owner.viewer_context_window(c), Some(b));
            assert_eq!(
                owner.detached_window_runtime_placement(b),
                Some(placement(false))
            );
            assert!(
                !owner.fs_cache.contains_key(&0),
                "old player is retired before prefetch"
            );
            assert!(
                owner.fs_cache.contains_key(&3),
                "still prefetch cache survives exchange"
            );
            assert!(owner.detached_viewer_independent_active);
            assert_eq!(owner.items, items);
            assert_eq!(owner.visible_indices, order);
            assert!(!owner.pending_main_foreground_reclaim);
            owner.set_fs_exclusive_view(
                crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
                    crate::depth_parallax::DepthViewState::new(owner.edit_request_owner_context()),
                )),
                "test_depth",
            );
            owner.open_fullscreen_from_fs_navigation(&ctx, 3, HistoryTrigger::UserChosen);
            assert_eq!(owner.detached_viewer_window_id(), Some(b));
            assert!(owner.detached_viewer_independent_active);
            assert!(owner.fs_exclusive_view.is_depth());
            assert!(owner.should_block_detached_independent_still_navigation_to_video(0));
        })
        .unwrap();
        assert_eq!(
            (
                app.items.clone(),
                app.selected,
                app.fullscreen_idx,
                app.items_generation
            ),
            main
        );
    }
}

#[test]
fn independent_media_exchange_same_kind_and_audio_mode_keep_independence() {
    for (audio, audio_mode) in [(false, false), (true, false), (false, true)] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, audio);
        let (a, c) = activate_independent_media(&mut app, &ctx);
        app.with_viewer_context(c, |owner| {
            resolve_navigation(owner, &ctx, Some(1), !audio);
            install_media(owner, 1);
            assert_eq!(owner.detached_viewer_window_id(), Some(a));
            assert!(owner.detached_viewer_independent_active);
            if audio_mode {
                owner.video_audio_mode = Some(1);
            }
            resolve_navigation(owner, &ctx, Some(2), !audio && !audio_mode);
            assert_ne!(owner.detached_viewer_window_id(), Some(a));
            assert!(owner.detached_viewer_independent_active);
            assert!(owner.video_audio_mode.is_none());
            assert!(owner.video_audio_vst.is_none());
            assert!(owner.video_audio_mode_runtime.is_none());
            assert!(
                !owner
                    .fs_cache
                    .values()
                    .any(|entry| matches!(entry, FsCacheEntry::Video { .. }))
            );
        })
        .unwrap();
    }
}

#[test]
fn independent_media_exchange_multiwindow_new_media_is_independent_at_binding() {
    for audio in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, audio);
        app.settings.detached_viewer_open_images_in_window = true;
        open_grid(&mut app, &ctx, 0);
        let a = app.detached_viewer_window_id().unwrap();
        assert!(app.detached_viewer_independent_active);
        resolve_navigation(&mut app, &ctx, Some(2), !audio);
        assert_eq!(app.detached_viewer_window_id(), Some(a));
        assert_eq!(
            app.selected,
            Some(2),
            "media departure keeps existing list selection follow"
        );
        assert!(app.detached_viewer_independent_active);
        app.open_fullscreen_from_fs_navigation(&ctx, 3, HistoryTrigger::UserChosen);
        assert_eq!(app.detached_viewer_window_id(), Some(a));
        assert_eq!(
            app.selected,
            Some(2),
            "independent still navigation no longer follows list"
        );
        assert!(app.detached_viewer_independent_active);
        assert!(app.should_block_detached_independent_still_navigation_to_video(0));
    }
}

#[test]
fn independent_media_exchange_linked_media_controls_keep_existing_destination() {
    for f12 in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        app.settings.detached_viewer_enabled = f12;
        open_grid(&mut app, &ctx, 0);
        let a = app.detached_viewer_window_id().unwrap();
        resolve_navigation(&mut app, &ctx, Some(2), true);
        assert!(!app.detached_viewer_independent_active);
        if f12 {
            assert_eq!(app.detached_viewer_window_id(), Some(a));
            assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
        } else {
            assert_eq!(app.detached_viewer_window_id(), None);
            assert_eq!(
                app.viewer_presentation,
                app.non_detached_viewer_presentation()
            );
        }
    }
}

#[test]
fn independent_media_exchange_f12_commits_independence_even_on_same_host() {
    for audio in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, audio);
        let (a, c) = activate_independent_media(&mut app, &ctx);
        app.with_viewer_context(c, |owner| {
            if !audio {
                // A maintenance commit has no explicit F12 independence. Exercise
                // the production effect's fallback to the owning session instead
                // of inferring independence again from the current preferences.
                let request = PresentationRequest {
                    id: 1,
                    current: ViewerPresentation::DetachedWindow,
                    target: ViewerPresentation::DetachedWindow,
                    target_independent: None,
                    activate: false,
                    announce_main_hint: false,
                    outgoing_presenter_hwnd: 0,
                    outgoing_detached: None,
                    target_detached: DetachedTargetLease::KeepLive(
                        owner.detached_host_lease_for_window_id(a),
                    ),
                };
                let result = owner.execute_video_presentation_host_effect_owned(
                    &ctx,
                    PresentationTransitionEffect::ApplyPresentation {
                        request,
                        candidate_generation: 0,
                    },
                );
                assert_eq!(result.outcome, PresentationEffectsOutcome::DidNotClose);
                assert!(result.detached_close_owner.is_none());
            }
            assert!(
                owner.detached_viewer_independent_active,
                "native same-host synchronization preserves session"
            );
            // fullfeature media F12 normally leaves detached. Exercise its explicit same-host
            // commit too, without fabricating a player or independent flag.
            if !audio {
                owner.request_native_video_f12_presentation(ViewerPresentation::DetachedWindow);
                assert!(!owner.detached_viewer_independent_active);
                owner.activate_mounted_as_independent_detached(a);
            }
            owner.open_fullscreen_from_fs_navigation(&ctx, 2, HistoryTrigger::UserChosen);
            let b = owner.detached_viewer_window_id().unwrap();
            owner.settings.detached_viewer_enabled = false;
            owner.toggle_detached_viewer_mode();
            assert_eq!(
                owner.viewer_presentation,
                ViewerPresentation::DetachedWindow
            );
            assert!(
                !owner.detached_viewer_independent_active,
                "F12 ON links the existing still host"
            );
            assert_eq!(owner.detached_viewer_window_id(), Some(b));
            owner.toggle_detached_viewer_mode();
            assert_eq!(
                owner.viewer_presentation,
                owner.non_detached_viewer_presentation()
            );
            assert!(!owner.detached_viewer_independent_active);
        })
        .unwrap();
    }
}

#[test]
fn independent_media_exchange_native_f12_reversal_commits_linked_session() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    let (a, c) = activate_independent_media(&mut app, &ctx);
    app.with_viewer_context(c, |owner| {
        owner.toggle_detached_viewer_mode();
        assert!(owner.video_presentation_transition.is_transitioning());
        assert_eq!(
            owner.viewer_presentation,
            ViewerPresentation::DetachedWindow
        );
        owner.toggle_detached_viewer_mode();
        assert_eq!(owner.detached_viewer_window_id(), Some(a));
        assert_eq!(
            owner.viewer_presentation,
            ViewerPresentation::DetachedWindow
        );
        assert!(!owner.detached_viewer_independent_active);
    })
    .unwrap();
}

/// Supply native acknowledgements, then execute the real App commit effects.
fn complete_native_request(app: &mut App, ctx: &egui::Context, request: u64, host: u64) {
    assert_eq!(
        app.video_presentation_transition.request_id(),
        Some(request)
    );
    assert!(matches!(
        app.video_presentation_transition.state(),
        PresentationTransitionState::Preparing {
            progress: PreparingProgress::AwaitingNative { .. },
            ..
        }
    ));
    app.video_presentation_transition
        .dispatch(PresentationTransitionEvent::NativeReady {
            request_id: request,
            candidate: PresentationCandidate {
                presenter_hwnd: 0xA,
                native_generation: 1,
                host_hwnd: host,
                requires_retire: false,
            },
        });
    app.video_presentation_transition.drive();
    let effects = app.video_presentation_transition.take_effects();
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, PresentationTransitionEffect::PublishNative { .. }))
    );
    app.video_presentation_transition
        .dispatch(PresentationTransitionEvent::NativeCommitted {
            request_id: request,
            candidate_generation: 1,
        });
    app.execute_video_presentation_transition_effects(ctx);
    assert!(!app.video_presentation_transition.is_transitioning());
    assert!(!app.video_presentation_transition.has_pending_effects());
}

fn run_maintenance_independence_after_live_fork(reactivate: bool) {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    let d = 76_795;
    let d_context = app.push_window_context_for_test(&ctx, d, |owner| {
        owner.items = vec![GridItem::Image(root.join("2.png"))];
        owner.image_metas = vec![None];
        owner.thumbnails = vec![ThumbnailState::Pending];
        owner.rebuild_visible_indices();
        owner.fullscreen_idx = Some(0);
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        install_still(owner, &ctx, 0);
    });
    open_grid(&mut app, &ctx, 0);
    let a = app.detached_viewer_window_id().unwrap();
    let initial_owner = app.projected_viewer_context_id();
    assert!(
        !app.detached_viewer_independent_active,
        "A starts linked through the real list open"
    );
    assert!(app.detached_window_manager.runtime(a).unwrap().linked);
    let request = app
        .request_native_video_viewer_presentation(ViewerPresentation::DetachedWindow, false)
        .unwrap();
    let host = 0x7678;
    app.set_detached_window_host_for_test(a, host);
    app.set_detached_window_live_hwnds_for_test([host]);
    detached_placement::with_host_geometry_for_test(a, placement(false).outer, false, || {
        app.poll_video_presentation_transition(&ctx);
    });
    assert!(matches!(
        app.video_presentation_transition.state(),
        PresentationTransitionState::Preparing {
            progress: PreparingProgress::AwaitingNative { .. },
            ..
        }
    ));
    assert!(app.activate_detached_image_window_snapshot(&ctx, d));
    let (c, residence) = app.locate_window_context(a).unwrap();
    assert_ne!(
        c, initial_owner,
        "D activation forks the linked media owner"
    );
    assert_eq!(residence, ContextResidence::AtRest);
    assert_eq!(
        app.detached_window_state(a),
        Some(DetachedWindowState::ParkedLive)
    );
    assert!(!app.detached_window_manager.runtime(a).unwrap().linked);
    app.with_viewer_context(c, |owner| {
        assert!(owner.detached_viewer_independent_active);
        assert_eq!(
            owner.video_presentation_transition.request_id(),
            Some(request),
            "request ownership transfers with C"
        );
    })
    .unwrap();
    let main = (
        app.items.clone(),
        app.selected,
        app.fullscreen_idx,
        app.items_generation,
    );
    if reactivate {
        assert!(app.activate_detached_image_window_snapshot(&ctx, a));
    }
    let active_before = format!("{:?}", app.active_detached_session);
    let d_binding = app.locate_window_context(d);
    let d_runtime = app.detached_window_manager.runtime(d).unwrap().clone();
    let d_content = app
        .with_viewer_context(d_context, |owner| {
            (
                owner.items.clone(),
                owner.fullscreen_idx,
                owner.items_generation,
                owner.viewer_presentation,
                owner.detached_viewer_independent_active,
            )
        })
        .unwrap();
    let globals = (
        app.fs_viewport_output.is_some(),
        app.fs_viewport_output.map(|output| output.presentation()),
        app.fs_viewport_generation,
        app.detached_viewer_borderless_fullscreen,
        app.detached_viewer_restore_placement,
        format!("{:?}", app.detached_viewer_borderless_transition),
        app.detached_viewer_focus_requested,
    );
    app.with_viewer_context(c, |owner| {
        assert!(
            owner.detached_viewer_independent_active,
            "fork/reactivation has settled independence before completion"
        );
        complete_native_request(owner, &ctx, request, host);
        assert!(
            owner.detached_viewer_independent_active,
            "maintenance inherits current independence"
        );
        assert!(!owner.detached_window_manager.runtime(a).unwrap().linked);
        assert_eq!(owner.detached_viewer_window_id(), Some(a));
        assert_eq!(owner.fullscreen_idx, Some(0));
        if reactivate {
            let items = owner.items.clone();
            let order = owner.visible_indices.clone();
            install_still(owner, &ctx, 2);
            resolve_navigation(owner, &ctx, Some(2), true);
            let b = owner.detached_viewer_window_id().unwrap();
            assert_ne!(
                a, b,
                "the real image navigation still exchanges independent A for B"
            );
            assert_eq!(owner.viewer_context_window(c), Some(b));
            assert_eq!(owner.locate_window_context(a), None);
            assert_eq!(owner.detached_window_state(a), None);
            assert!(owner.detached_viewer_independent_active);
            assert!(!owner.detached_window_manager.runtime(b).unwrap().linked);
            assert_eq!(owner.items, items);
            assert_eq!(owner.visible_indices, order);
            assert_eq!(owner.fullscreen_idx, Some(2));
        }
    })
    .unwrap();
    assert_eq!(
        (
            app.items.clone(),
            app.selected,
            app.fullscreen_idx,
            app.items_generation
        ),
        main
    );
    assert_eq!(app.locate_window_context(d), d_binding);
    assert_eq!(app.viewer_context_window(d_context), Some(d));
    let current_d = app.detached_window_manager.runtime(d).unwrap();
    assert_eq!(
        (
            current_d.state,
            current_d.hwnd(),
            current_d.host_incarnation,
            current_d.linked,
            current_d.placement
        ),
        (
            d_runtime.state,
            d_runtime.hwnd(),
            d_runtime.host_incarnation,
            d_runtime.linked,
            d_runtime.placement
        )
    );
    assert_eq!(
        app.with_viewer_context(d_context, |owner| {
            (
                owner.items.clone(),
                owner.fullscreen_idx,
                owner.items_generation,
                owner.viewer_presentation,
                owner.detached_viewer_independent_active,
            )
        })
        .unwrap(),
        d_content
    );
    if !reactivate {
        assert_eq!(format!("{:?}", app.active_detached_session), active_before);
        assert_eq!(app.active_detached_window_id(), Some(d));
        assert_eq!(
            app.detached_window_state(a),
            Some(DetachedWindowState::ParkedLive)
        );
        assert_eq!(
            (
                app.fs_viewport_output.is_some(),
                app.fs_viewport_output.map(|output| output.presentation()),
                app.fs_viewport_generation,
                app.detached_viewer_borderless_fullscreen,
                app.detached_viewer_restore_placement,
                format!("{:?}", app.detached_viewer_borderless_transition),
                app.detached_viewer_focus_requested
            ),
            globals
        );
    }
}

#[test]
fn independent_media_exchange_request_independence_maintenance_after_reactivation() {
    run_maintenance_independence_after_live_fork(true);
}

#[test]
fn independent_media_exchange_request_independence_maintenance_while_parked() {
    run_maintenance_independence_after_live_fork(false);
}

#[test]
fn independent_media_exchange_request_independence_explicit_f12_completion() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    app.settings.fullfeature_media_window = false;
    app.settings.video_in_window_mode = false;
    open_grid(&mut app, &ctx, 0);
    assert_eq!(app.viewer_presentation, ViewerPresentation::Fullscreen);
    app.toggle_detached_viewer_mode();
    assert!(app.settings.detached_viewer_enabled);
    let request = app.video_presentation_transition.request_id().unwrap();
    let PresentationTransitionState::Preparing {
        request: pending, ..
    } = app.video_presentation_transition.state()
    else {
        panic!("F12 created an asynchronous request")
    };
    assert_eq!(pending.target, ViewerPresentation::DetachedWindow);
    assert_eq!(pending.target_independent, Some(false));
    let a = app.detached_viewer_window_id().unwrap();
    // Use the existing ownership transition, rather than setting the bool by hand.
    app.activate_mounted_as_independent_detached(a);
    assert!(app.detached_viewer_independent_active);
    let host = 0x7679;
    app.set_detached_window_host_for_test(a, host);
    app.set_detached_window_live_hwnds_for_test([host]);
    detached_placement::with_host_geometry_for_test(a, placement(false).outer, false, || {
        app.poll_video_presentation_transition(&ctx);
    });
    complete_native_request(&mut app, &ctx, request, host);
    assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
    assert!(
        !app.detached_viewer_independent_active,
        "explicit F12 applies its stored decision at completion"
    );
    assert!(app.detached_window_manager.runtime(a).unwrap().linked);
    assert_eq!(app.active_detached_window_id(), Some(a));
}

#[test]
fn independent_media_exchange_descriptor_activation_and_scan_keep_resolved_session() {
    for toggle_f12 in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        install_items(&mut app, &ctx, &root, false);
        let (_, c) = activate_independent_media(&mut app, &ctx);
        app.with_viewer_context(c, |owner| {
            owner.open_fullscreen_from_fs_navigation(&ctx, 2, HistoryTrigger::UserChosen);
        })
        .unwrap();
        let b = app.active_detached_window_id().unwrap();
        assert!(app.park_and_close_current_active_detached_viewer(&ctx));
        app.retire_context(c, "descriptor_test", |_| ()).unwrap();
        // The main list no longer resolves the parked stamp. Actual activation must
        // reconstruct the snapshot descriptor rather than a retained context/stamp.
        app.items.clear();
        app.fullscreen_idx = None;
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        assert!(app.activate_detached_image_window_snapshot(&ctx, b));
        let rebuilt = app.active_viewer_context_id().unwrap();
        assert_ne!(rebuilt, c);
        app.with_viewer_context(rebuilt, |owner| {
            assert!(owner.detached_viewer_independent_active);
            assert!(owner.folder_pane_open_pending.is_some());
            assert!(owner.fullscreen_idx.is_none());
            if toggle_f12 {
                owner.toggle_detached_viewer_mode();
                assert!(!owner.detached_viewer_independent_active);
            }
        })
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let ready = app
                .with_viewer_context(rebuilt, |owner| {
                    owner.poll_mounted_document_open_owners(&ctx);
                    owner.poll_sidecar_restore(&ctx);
                    owner.fullscreen_idx.is_some() && owner.sidecar_restore.is_none()
                })
                .unwrap();
            if ready {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "descriptor scan/open did not complete"
            );
            std::thread::yield_now();
        }
        app.with_viewer_context(rebuilt, |owner| {
            assert_eq!(owner.detached_viewer_window_id(), Some(b));
            assert_eq!(
                owner.viewer_presentation,
                ViewerPresentation::DetachedWindow
            );
            assert_eq!(owner.detached_viewer_independent_active, !toggle_f12);
            let next = owner
                .items
                .iter()
                .position(|item| matches!(item, GridItem::Image(path) if path.ends_with("2.png")))
                .unwrap();
            owner.open_fullscreen_from_fs_navigation(&ctx, next, HistoryTrigger::UserChosen);
            assert_eq!(owner.detached_viewer_window_id(), Some(b));
            assert_eq!(owner.detached_viewer_independent_active, !toggle_f12);
        })
        .unwrap();
    }
}

#[test]
fn independent_media_exchange_deferred_reopen_keeps_session_and_explicit_f12() {
    for kind in 0..3 {
        for f12_steps in 0..3 {
            let mut app = setup_app_for_test();
            let ctx = egui::Context::default();
            let root = app.tmp.path().to_path_buf();
            install_items(&mut app, &ctx, &root, false);
            let (_, c) = activate_independent_media(&mut app, &ctx);
            app.with_viewer_context(c, |owner| {
                owner.open_fullscreen_from_fs_navigation(&ctx, 2, HistoryTrigger::UserChosen);
                let b = owner.detached_viewer_window_id().unwrap();
                owner.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
                    window_id: owner
                        .detached_viewer_window_id()
                        .or_else(|| owner.active_detached_window_id())
                        .expect("fixture owns detached output"),
                });
                owner.close_fullscreen_for_folder_nav_reopen();
                assert_eq!(owner.detached_viewer_window_id(), Some(b));
                assert!(owner.fullscreen_idx.is_none());
                for _ in 0..f12_steps {
                    owner.toggle_detached_viewer_mode();
                }
                owner.items[2] = match kind {
                    1 => GridItem::ZipImage {
                        zip_path: root.join("pages.zip"),
                        entry_name: "1.png".into(),
                    },
                    2 => GridItem::PdfPage {
                        pdf_path: root.join("pages.pdf"),
                        page_num: 0,
                        content_type: None,
                    },
                    _ => GridItem::Image(root.join("1.png")),
                };
                install_still(owner, &ctx, 2);
                // An explicit-open bit can survive enumeration. It does not own independence.
                owner.fs_open_intent_from_grid = true.into();
                owner.open_fullscreen(2, HistoryTrigger::UserChosen);
                assert_eq!(owner.detached_viewer_window_id(), Some(b));
                let target = if f12_steps == 2 {
                    owner.non_detached_viewer_presentation()
                } else {
                    ViewerPresentation::DetachedWindow
                };
                assert_eq!(owner.viewer_presentation, target);
                assert_eq!(owner.detached_viewer_independent_active, f12_steps == 0);
                owner.open_fullscreen_from_fs_navigation(&ctx, 3, HistoryTrigger::UserChosen);
                assert_eq!(owner.detached_viewer_window_id(), Some(b));
                assert_eq!(owner.viewer_presentation, target);
                assert_eq!(owner.detached_viewer_independent_active, f12_steps == 0);
            })
            .unwrap();
        }
    }
}

#[test]
fn independent_media_exchange_retires_inflight_native_request_and_ignores_late_events() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    let (a, c) = activate_independent_media(&mut app, &ctx);
    app.with_viewer_context(c, |owner| {
        let p = placement(false);
        owner.window_visible = true;
        owner.set_detached_window_host_for_test(a, 0x7672);
        owner.set_detached_window_live_hwnds_for_test([0x7672]);
        detached_placement::with_host_geometry_for_test(a, p.outer, false, || {
            let request = owner
                .request_native_video_viewer_presentation(ViewerPresentation::DetachedWindow, false)
                .unwrap();
            owner.poll_video_presentation_transition(&ctx);
            assert!(matches!(
                owner.video_presentation_transition.state(),
                PresentationTransitionState::Preparing {
                    progress: PreparingProgress::AwaitingNative { .. },
                    ..
                }
            ));
            resolve_navigation(owner, &ctx, Some(2), true);
            let b = owner.detached_viewer_window_id().unwrap();
            assert_ne!(a, b);
            assert!(!owner.video_presentation_transition.is_transitioning());
            assert!(!owner.video_presentation_transition.has_pending_effects());
            owner.video_presentation_transition.dispatch(
                PresentationTransitionEvent::NativeReady {
                    request_id: request,
                    candidate: PresentationCandidate {
                        presenter_hwnd: 0xA,
                        native_generation: 1,
                        host_hwnd: 0x7672,
                        requires_retire: true,
                    },
                },
            );
            owner.video_presentation_transition.dispatch(
                PresentationTransitionEvent::NativeCommitted {
                    request_id: request,
                    candidate_generation: 1,
                },
            );
            assert!(!owner.video_presentation_transition.is_transitioning());
            assert!(!owner.video_presentation_transition.has_pending_effects());
            assert_eq!(owner.detached_viewer_window_id(), Some(b));
            let successor = owner.video_presentation_transition.request_transition(
                ViewerPresentation::MainWindow,
                false,
                false,
                0,
                None,
                None,
            );
            assert!(successor > request);
            owner.video_presentation_transition.dispatch(
                PresentationTransitionEvent::NativeFailed {
                    request_id: request,
                },
            );
            assert_eq!(
                owner.video_presentation_transition.request_id(),
                Some(successor)
            );
        });
    })
    .unwrap();
}

fn wait_for_late_case(label: &str, mut ready: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "{label} did not finish"
        );
        std::thread::yield_now();
    }
}

fn install_late_collection(app: &mut App, ctx: &egui::Context, root: &Path) {
    use crate::collection_store::{
        CollectionRegistration, CollectionResolvedKind, CollectionStoreRuntime,
    };
    let items = app.items.clone();
    let runtime = CollectionStoreRuntime::start_at(root.join("late-collection.db")).unwrap();
    let client = runtime.client();
    app.install_collection_runtime(runtime);
    wait_for_late_case("collection actor", || {
        app.poll_collection_ui(ctx);
        matches!(app.collection_store_client_for_read(), Ok(Some(_)))
    });
    let created = client
        .create_collection("Late Manual".into())
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap()
        .unwrap();
    let registrations = items
        .iter()
        .map(|item| {
            let (path, kind) = match item {
                GridItem::Video(path) => (path, CollectionResolvedKind::Video),
                GridItem::Audio(path) => (path, CollectionResolvedKind::Audio),
                GridItem::Image(path) => (path, CollectionResolvedKind::Image),
                _ => unreachable!(),
            };
            CollectionRegistration::from_trusted_path(path, kind).unwrap()
        })
        .collect();
    client
        .add_batch(created.collection_id(), created.revision(), registrations)
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap()
        .unwrap();
    app.open_collection_grid_from_navigation(created.collection_id());
    wait_for_late_case("collection root", || {
        app.poll_collection_ui(ctx);
        app.poll_collection_grid(ctx);
        app.poll_sidecar_restore(ctx);
        app.items == items && app.sidecar_restore.is_none()
    });
    install_media(app, 0);
    install_still(app, ctx, 2);
    install_still(app, ctx, 3);
}

fn run_late_manual_case(
    audio: bool,
    target_media: bool,
    native_pending: bool,
    collection: bool,
    still_kind: usize,
    cross_kind: bool,
) {
    let case = format!(
        "audio={audio} media={target_media} native_pending={native_pending} collection={collection} kind={still_kind} cross={cross_kind}"
    );
    eprintln!("late Manual case: {case}");
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, audio);
    if cross_kind {
        app.items[1] = if audio {
            GridItem::Video(root.join("b.mp4"))
        } else {
            GridItem::Audio(root.join("b.mp3"))
        };
        std::fs::write(grid_item_media_path(&app.items[1]).unwrap(), b"fake").unwrap();
    }
    if collection {
        install_late_collection(&mut app, &ctx, &root);
    }
    let (a, c) = activate_independent_media(&mut app, &ctx);
    let d = 76_799;
    let image = root.join("2.png");
    let d_context = app.push_window_context_for_test(&ctx, d, |owner| {
        owner.items = vec![GridItem::Image(image)];
        owner.image_metas = vec![None];
        owner.thumbnails = vec![ThumbnailState::Pending];
        owner.rebuild_visible_indices();
        owner.fullscreen_idx = Some(0);
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        install_still(owner, &ctx, 0);
    });
    let (request_tx, request_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    app.media_navigation_resolver = Some(MediaNavigationResolver {
        request_tx,
        result_rx,
        next_request_id: 0,
    });
    let (player_identity, old_items, old_generation, old_request) = app
        .with_viewer_context(c, |owner| {
            owner.window_visible = true;
            owner.set_detached_window_host_for_test(a, 0x7673);
            owner.set_detached_window_live_hwnds_for_test([0x7673]);
            if !collection {
                owner.items[2] = match still_kind {
                    1 => GridItem::ZipImage {
                        zip_path: root.join("late.zip"),
                        entry_name: "1.png".into(),
                    },
                    2 => GridItem::PdfPage {
                        pdf_path: root.join("late.pdf"),
                        page_num: 0,
                        content_type: None,
                    },
                    _ => GridItem::Image(root.join("1.png")),
                };
            }
            let identity = match owner.fs_cache.get(&0).unwrap() {
                FsCacheEntry::Video { player, .. } => player.media_identity(),
                _ => unreachable!(),
            };
            let request = if native_pending {
                Some(detached_placement::with_host_geometry_for_test(
                    a,
                    placement(false).outer,
                    false,
                    || {
                        let request = owner
                            .request_native_video_viewer_presentation(
                                ViewerPresentation::DetachedWindow,
                                false,
                            )
                            .unwrap();
                        owner.poll_video_presentation_transition(&ctx);
                        assert!(matches!(
                            owner.video_presentation_transition.state(),
                            PresentationTransitionState::Preparing {
                                progress: PreparingProgress::AwaitingNative { .. },
                                ..
                            }
                        ));
                        request
                    },
                ))
            } else {
                None
            };
            let delta = if target_media { 1 } else { 2 };
            if audio {
                let order = owner.get_nav_indices();
                owner.start_manual_media_navigation(
                    &ctx,
                    &order,
                    0,
                    delta,
                    false,
                    "late_audio",
                    ManualMediaNavigationLanding::Fullscreen,
                );
            } else {
                owner.navigate_native_video_fullscreen(&ctx, 0, delta);
            }
            if collection {
                assert!(owner.top_level_grid_view.collection_navigation_pending());
            }
            (
                identity,
                owner.items.clone(),
                owner.items_generation,
                request,
            )
        })
        .unwrap();
    let request = if collection {
        assert!(
            request_rx.try_recv().is_err(),
            "Collection has its own request owner"
        );
        None
    } else {
        Some(request_rx.try_recv().unwrap())
    };
    let input_seq = app.input_seq;
    assert!(app.activate_detached_image_window_snapshot(&ctx, d));
    assert_eq!(app.input_seq, input_seq);
    assert_eq!(app.active_detached_window_id(), Some(d));
    if !collection {
        assert_eq!(
            app.media_navigation_pending
                .as_ref()
                .unwrap()
                .owner_window_id,
            Some(a)
        );
    }
    app.with_viewer_context(d_context, |owner| {
        owner.toggle_detached_viewer_borderless_fullscreen(&ctx);
    })
    .unwrap();
    let d_session = format!("{:?}", app.active_detached_session);
    let d_runtime = app.detached_window_manager.runtime(d).unwrap().clone();
    let d_globals = (
        app.fs_viewport_output.is_some(),
        app.fs_viewport_output.map(|output| output.presentation()),
        app.fs_viewport_generation,
        app.detached_viewer_borderless_fullscreen,
        app.detached_viewer_restore_placement,
        format!("{:?}", app.detached_viewer_borderless_transition),
        app.detached_viewer_focus_requested,
        app.fs_video_open_autoplay_override,
        app.fs_video_open_ignore_resume_once,
    );
    let main = (
        app.items.clone(),
        app.selected,
        app.fullscreen_idx,
        app.items_generation,
    );
    let target = if target_media { 1 } else { 2 };
    if let Some(request) = request {
        result_tx
            .send(MediaNavigationResolverResponse {
                request_id: request.request_id,
                result: MediaNavigationResolveResult {
                    target_idx: Some(target),
                    missing: Vec::new(),
                },
            })
            .unwrap();
    }
    // Real ParkedLive polling mounts A and drains its regular or Collection result.
    // New media opens use the established disconnected-output seam, never a native HWND.
    detached_placement::with_host_geometry_for_test(a, placement(false).outer, false, || {
        let _ = crate::video::VideoPlayer::with_disconnected_opens_for_test(|| {
            wait_for_late_case(&case, || {
                app.poll_parked_live_detached_windows(&ctx);
                app.with_viewer_context(c, |owner| {
                    if let Some(pending) = owner.native_video_open_pending.as_ref() {
                        assert!(
                            target_media,
                            "discarded still result must not start a native open"
                        );
                        assert_eq!(pending.owner_context_id, c);
                        assert_eq!(pending.idx, target);
                        // Existing native-open seam supplies host readiness and the decoder;
                        // owner, current item, pending completion and continuation remain real.
                        owner.poll_native_video_open_pending_with_readiness(
                            &ctx,
                            |_| true,
                            || 0,
                            |owner, idx, _| install_media(owner, idx),
                        );
                    }
                    !owner.top_level_grid_view.collection_navigation_pending()
                        && owner.media_navigation_pending.is_none()
                        && (!target_media || owner.fullscreen_idx == Some(target))
                })
                .unwrap()
            });
        });
    });
    assert_eq!(
        format!("{:?}", app.active_detached_session),
        d_session,
        "{case}"
    );
    assert_eq!(app.active_detached_window_id(), Some(d));
    assert_eq!(
        app.locate_window_context(d),
        Some((d_context, ContextResidence::AtRest))
    );
    assert_eq!(app.viewer_context_window(d_context), Some(d));
    let runtime = app.detached_window_manager.runtime(d).unwrap();
    assert_eq!(
        (
            runtime.state,
            runtime.hwnd(),
            runtime.host_incarnation,
            runtime.linked,
            runtime.placement
        ),
        (
            d_runtime.state,
            d_runtime.hwnd(),
            d_runtime.host_incarnation,
            d_runtime.linked,
            d_runtime.placement
        )
    );
    assert_eq!(
        (
            app.items.clone(),
            app.selected,
            app.fullscreen_idx,
            app.items_generation
        ),
        main
    );
    assert_eq!(
        app.locate_window_context(a),
        Some((c, ContextResidence::AtRest))
    );
    assert_eq!(
        app.detached_window_state(a),
        Some(DetachedWindowState::ParkedLive)
    );
    assert!(
        app.detached_image_windows
            .iter()
            .any(|window| window.id == a)
    );
    assert_eq!(
        (
            app.fs_viewport_output.is_some(),
            app.fs_viewport_output.map(|output| output.presentation()),
            app.fs_viewport_generation,
            app.detached_viewer_borderless_fullscreen,
            app.detached_viewer_restore_placement,
            format!("{:?}", app.detached_viewer_borderless_transition),
            app.detached_viewer_focus_requested,
            app.fs_video_open_autoplay_override,
            app.fs_video_open_ignore_resume_once,
        ),
        d_globals,
        "late result leaves D's shared F11/focus/output state alone: {case}"
    );
    app.with_viewer_context(c, |owner| {
        assert_eq!(owner.detached_viewer_window_id(), Some(a));
        assert_eq!(
            owner.fullscreen_idx,
            Some(if target_media { target } else { 0 })
        );
        assert_eq!(owner.items, old_items);
        // This fixture's accepted Collection root is replaced once before landing.
        // A rejected still result must return before that install and preserve its generation.
        let expected_generation = if collection && target_media {
            old_generation.wrapping_add(1)
        } else {
            old_generation
        };
        assert_eq!(owner.items_generation, expected_generation);
        assert!(owner.detached_viewer_independent_active);
        if target_media {
            let FsCacheEntry::Video { player, .. } = owner.fs_cache.get(&target).unwrap() else {
                panic!("A owns the successor player: {case}")
            };
            assert_ne!(player.media_identity(), player_identity);
            assert!(
                !owner.fs_cache.contains_key(&0),
                "old player is retired: {case}"
            );
            if let Some(request) = old_request {
                assert!(!owner.video_presentation_transition.is_transitioning());
                assert!(!owner.video_presentation_transition.has_pending_effects());
                owner.video_presentation_transition.dispatch(
                    PresentationTransitionEvent::NativeReady {
                        request_id: request,
                        candidate: PresentationCandidate {
                            presenter_hwnd: 0xA,
                            native_generation: 1,
                            host_hwnd: 0x7673,
                            requires_retire: true,
                        },
                    },
                );
                owner.video_presentation_transition.dispatch(
                    PresentationTransitionEvent::NativeCommitted {
                        request_id: request,
                        candidate_generation: 1,
                    },
                );
                assert!(!owner.video_presentation_transition.is_transitioning());
                assert!(!owner.video_presentation_transition.has_pending_effects());
                assert_eq!(owner.detached_viewer_window_id(), Some(a));
            }
        } else {
            let FsCacheEntry::Video { player, .. } = owner.fs_cache.get(&0).unwrap() else {
                panic!("A still owns its player")
            };
            assert_eq!(player.media_identity(), player_identity);
            assert!(
                player.intent_playing(),
                "rejected still result does not stop A"
            );
            if let Some(request) = old_request {
                assert_eq!(
                    owner.video_presentation_transition.request_id(),
                    Some(request)
                );
                assert!(owner.video_presentation_transition.is_transitioning());
                owner.video_presentation_transition.dispatch(
                    PresentationTransitionEvent::NativeReady {
                        request_id: request,
                        candidate: PresentationCandidate {
                            presenter_hwnd: 0xA,
                            native_generation: 1,
                            host_hwnd: 0x7673,
                            requires_retire: false,
                        },
                    },
                );
                owner.video_presentation_transition.drive();
                let effects = owner.video_presentation_transition.take_effects();
                assert!(effects.iter().any(|effect| matches!(
                    effect,
                    PresentationTransitionEffect::PublishNative { .. }
                )));
                owner.video_presentation_transition.dispatch(
                    PresentationTransitionEvent::NativeCommitted {
                        request_id: request,
                        candidate_generation: 1,
                    },
                );
                // Native readiness/commit are fake facts; App's ApplyPresentation
                // and all subsequent effects run through the real handler.
                owner.execute_video_presentation_transition_effects(&ctx);
                assert!(!owner.video_presentation_transition.is_transitioning());
                assert!(!owner.video_presentation_transition.has_pending_effects());
                assert_eq!(owner.detached_viewer_window_id(), Some(a));
                assert_eq!(owner.fullscreen_idx, Some(0));
                assert!(owner.detached_viewer_independent_active);
            }
        }
    })
    .unwrap();
    assert_eq!(
        format!("{:?}", app.active_detached_session),
        d_session,
        "native completion: {case}"
    );
    assert_eq!(
        app.detached_window_state(a),
        Some(DetachedWindowState::ParkedLive)
    );
    assert_eq!(
        (
            app.fs_viewport_output.is_some(),
            app.fs_viewport_output.map(|output| output.presentation()),
            app.fs_viewport_generation,
            app.detached_viewer_borderless_fullscreen,
            app.detached_viewer_restore_placement,
            format!("{:?}", app.detached_viewer_borderless_transition),
            app.detached_viewer_focus_requested,
            app.fs_video_open_autoplay_override,
            app.fs_video_open_ignore_resume_once,
        ),
        d_globals,
        "native completion leaves D alone: {case}"
    );
}

#[test]
fn independent_media_exchange_late_manual_result_keeps_active_sibling() {
    for audio in [false, true] {
        for kind in 0..3 {
            run_late_manual_case(audio, false, false, false, kind, false);
        }
    }
}

#[test]
fn independent_media_exchange_late_same_kind_media_is_adopted_in_background() {
    for audio in [false, true] {
        run_late_manual_case(audio, true, false, false, 0, false);
    }
}

#[test]
fn independent_media_exchange_late_cross_kind_media_is_adopted_in_background() {
    for audio in [false, true] {
        for collection in [false, true] {
            run_late_manual_case(audio, true, false, collection, 0, true);
        }
    }
}

#[test]
fn independent_media_exchange_late_manual_during_native_request_keeps_active_sibling() {
    run_late_manual_case(false, false, true, false, 0, false);
}

#[test]
fn independent_media_exchange_late_media_retires_old_native_request() {
    for cross in [false, true] {
        run_late_manual_case(false, true, true, false, 0, cross);
    }
}

#[test]
fn independent_media_exchange_late_collection_manual_uses_same_admission() {
    for audio in [false, true] {
        for media in [false, true] {
            run_late_manual_case(audio, media, false, true, 0, false);
        }
    }
}

#[test]
fn independent_media_exchange_late_media_keeps_existing_startup_gate() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, true);
    let (a, c) = activate_independent_media(&mut app, &ctx);
    let d = 76_798;
    app.push_window_context_for_test(&ctx, d, |owner| {
        owner.items = vec![GridItem::Image(root.join("2.png"))];
        owner.thumbnails = vec![ThumbnailState::Pending];
        owner.image_metas = vec![None];
        owner.rebuild_visible_indices();
        owner.fullscreen_idx = Some(0);
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        install_still(owner, &ctx, 0);
    });
    let (request_tx, request_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    app.media_navigation_resolver = Some(MediaNavigationResolver {
        request_tx,
        result_rx,
        next_request_id: 0,
    });
    app.with_viewer_context(c, |owner| {
        let order = owner.get_nav_indices();
        owner.start_manual_media_navigation(
            &ctx,
            &order,
            0,
            1,
            false,
            "late_startup",
            ManualMediaNavigationLanding::Fullscreen,
        );
        assert!(owner.media_navigation_pending.is_some());
    })
    .unwrap();
    let request = request_rx.try_recv().unwrap();
    assert!(app.activate_detached_image_window_snapshot(&ctx, d));
    let d_session = format!("{:?}", app.active_detached_session);
    let (startup_tx, startup_rx) = mpsc::channel();
    app.vst3_startup_load = Some(Vst3StartupLoadPending {
        rx: startup_rx,
        progress: Arc::new(Mutex::new(String::new())),
        started_at: std::time::Instant::now(),
    });
    result_tx
        .send(MediaNavigationResolverResponse {
            request_id: request.request_id,
            result: MediaNavigationResolveResult {
                target_idx: Some(1),
                missing: Vec::new(),
            },
        })
        .unwrap();
    wait_for_late_case("parked startup gate", || {
        app.poll_parked_live_detached_windows(&ctx);
        app.with_viewer_context(c, |owner| {
            owner.vst3_deferred_media_open.map(|request| request.idx) == Some(1)
        })
        .unwrap()
    });
    app.with_viewer_context(c, |owner| {
        assert_eq!(owner.fullscreen_idx, Some(1));
        assert!(
            owner.fs_cache.contains_key(&0),
            "old player remains until the load boundary"
        );
        assert!(
            !owner.fs_cache.contains_key(&1),
            "startup gate prevents early decoder creation"
        );
    })
    .unwrap();
    assert_eq!(format!("{:?}", app.active_detached_session), d_session);
    startup_tx.send(()).unwrap();
    crate::video::VideoPlayer::with_disconnected_opens_for_test(|| {
        app.poll_vst3_startup_load(&ctx)
    });
    assert!(!app.media_startup_load_pending());
    app.with_viewer_context(c, |owner| {
        assert_eq!(
            owner.vst3_deferred_media_open.map(|request| request.idx),
            None
        );
        assert!(matches!(
            owner.fs_cache.get(&1),
            Some(FsCacheEntry::Video { .. })
        ));
        assert!(!owner.fs_cache.contains_key(&0));
        assert!(owner.detached_viewer_independent_active);
    })
    .unwrap();
    assert_eq!(format!("{:?}", app.active_detached_session), d_session);
    assert_eq!(
        app.detached_window_state(a),
        Some(DetachedWindowState::ParkedLive)
    );
    assert_eq!(app.detached_viewer_window_id(), None);
}

/// Run real F11 state transitions against the existing fake HWND geometry adapter.
pub(crate) fn prepare_f11_exchange(
    app: &mut App,
    ctx: &egui::Context,
    a: u64,
    p: PhysicalWindowPlacement,
    phase: usize,
) {
    app.set_detached_window_runtime_placement(a, p, "test_f11_exchange");
    if phase == 0 {
        return;
    }
    app.window_visible = true;
    app.set_detached_window_host_for_test(a, 0x7671);
    app.set_detached_window_live_hwnds_for_test([0x7671]);
    detached_placement::with_host_geometry_for_test(a, p.outer, p.maximized, || {
        detached_placement::with_host_normal_outer_for_test(a, p.outer, || {
            app.toggle_detached_viewer_borderless_fullscreen(ctx);
            if phase == 2 {
                return;
            }
            app.step_detached_viewer_borderless_transition(ctx);
            app.step_detached_viewer_borderless_transition(ctx);
            // Complete the synthetic SW_RESTORE acknowledgement for a maximized host.
            detached_placement::set_host_geometry_for_test(a, p.outer, false);
            if matches!(
                app.detached_viewer_borderless_transition.unwrap().phase,
                DetachedViewerBorderlessTransitionPhase::AwaitUnzoom
            ) {
                app.step_detached_viewer_borderless_transition(ctx);
            }
            assert!(app.detached_viewer_borderless_fullscreen);
            app.detached_viewer_borderless_transition
                .as_mut()
                .unwrap()
                .phase = DetachedViewerBorderlessTransitionPhase::Settle {
                until: std::time::Instant::now(),
            };
            app.step_detached_viewer_borderless_transition(ctx);
            if phase >= 3 {
                app.toggle_detached_viewer_borderless_fullscreen(ctx);
                if phase == 4 {
                    app.step_detached_viewer_borderless_transition(ctx);
                    app.step_detached_viewer_borderless_transition(ctx);
                    assert!(!app.detached_viewer_borderless_fullscreen);
                    assert!(app.detached_viewer_restore_placement.is_none());
                    assert!(matches!(
                        app.detached_viewer_borderless_transition.unwrap().phase,
                        DetachedViewerBorderlessTransitionPhase::Settle { .. }
                    ));
                }
            }
        });
    });
}

#[test]
fn activation_1149_media_exchange_ends_old_native_press_before_next_video() {
    use crate::ring_shortcut::{RightDragContext, RightDragMode, ViewerShortRightClickAction};
    use crate::video::native_window::{
        NativeVideoMouseButton, NativeVideoMouseButtonEvent, test_mouse_input_owner,
    };
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let root = app.tmp.path().to_path_buf();
    install_items(&mut app, &ctx, &root, false);
    let (_window, reader) = activate_independent_media(&mut app, &ctx);
    app.with_viewer_context(reader, |owner| {
        let FsCacheEntry::Video { player, .. } = owner.fs_cache.get_mut(&0).unwrap() else {
            unreachable!()
        };
        let _old_probe = player.install_native_ui_probe_for_test();
        owner
            .settings
            .ring_shortcuts
            .set_right_drag_mode(RightDragContext::VideoFullscreen, RightDragMode::Disabled);
        owner
            .settings
            .ring_shortcuts
            .set_viewer_short_right_click_action(
                RightDragContext::VideoFullscreen,
                ViewerShortRightClickAction::CloseFullscreen,
            );
        let down = NativeVideoMouseButtonEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1149),
            owner: test_mouse_input_owner(),
            button: NativeVideoMouseButton::Right,
            down: true,
            double_click: false,
            x: 320,
            y: 180,
            shift: false,
            ctrl: false,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        };
        owner.handle_native_video_mouse_button(&ctx, 0, down);
        assert!(matches!(
            owner.native_video_secondary_press_start,
            NativeVideoSecondaryPress::Pending { .. }
        ));
        // Deterministic old press age: no desktop input or wait.
        if let NativeVideoSecondaryPress::Pending { at, .. } =
            &mut owner.native_video_secondary_press_start
        {
            *at -= std::time::Duration::from_secs(1);
        }
        install_still(owner, &ctx, 2);
        resolve_navigation(owner, &ctx, Some(2), true);
        assert_eq!(owner.fullscreen_idx, Some(2));
        assert_eq!(
            owner.native_video_secondary_press_start,
            NativeVideoSecondaryPress::Idle
        );
        assert!(owner.native_video_last_move_client.is_none());
        owner.close_fullscreen_now_for_destination(
            FsMetadataBoundary::Manual,
            FullscreenCloseDestination::CurrentList,
        );
        let _ = crate::video::VideoPlayer::with_disconnected_opens_for_test(|| {
            owner.open_fullscreen(1, HistoryTrigger::UserChosen);
        });
        install_media(owner, 1);
        let FsCacheEntry::Video { player, .. } = owner.fs_cache.get_mut(&1).unwrap() else {
            unreachable!()
        };
        let _next_probe = player.install_native_ui_probe_for_test();
        assert_eq!(owner.fullscreen_idx, Some(1));
        owner.maybe_open_native_video_secondary_long_press_menu(&ctx, 1);
        assert!(owner.fs_context_menu_idx.is_none());
        // An old output's late release cannot operate the next video's Root fallback.
        assert!(
            owner
                .handle_native_video_output_event(
                    &ctx,
                    0,
                    0,
                    crate::video::NativeVideoOutputEvent::Window(
                        crate::video::native_window::NativeVideoWindowEvent::MouseButton(
                            NativeVideoMouseButtonEvent {
                                down: false,
                                ..down
                            }
                        )
                    )
                )
                .is_none()
        );
        assert_eq!(owner.fullscreen_idx, Some(1));
        assert!(owner.fs_context_menu_idx.is_none());
    })
    .unwrap();
}
