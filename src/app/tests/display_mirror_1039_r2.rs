use super::*;

fn waiting_entry(native_wait: bool) -> AppTestEnvForTest {
    waiting_media_entry(native_wait, false)
}

fn waiting_media_entry(native_wait: bool, audio: bool) -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    app.items = (0..3)
        .map(|idx| GridItem::Video(app.tmp.path().join(format!("pending-{idx}.mp4"))))
        .collect();
    if audio {
        app.items[0] = GridItem::Audio(app.tmp.path().join("pending-audio.wav"));
    }
    app.thumbnails = vec![ThumbnailState::Pending; 3];
    app.image_metas = vec![None; 3];
    app.rebuild_visible_indices();
    app.settings.video_hw_decode = false;
    app.settings.audio_normalize_enabled = false;
    app.settings.video_in_window_mode = false;
    app.settings.detached_viewer_enabled = false;
    app.main_hwnd = Some(0);
    app.display_mirror.0 = true;
    let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
    app.audio_plugin_migration = migration;
    app.fs_open_intent_from_grid = true.into();
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert!(
        app.vst3_deferred_media_open
            .unwrap()
            .open_intent
            .is_viewer_entry()
    );
    assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::None);
    if native_wait {
        app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, intent| {
            let GridItem::Video(path) = owner.items[idx].clone() else {
                unreachable!()
            };
            assert!(
                owner.defer_native_video_open_until_detached_host(idx, &path, intent, None, false,)
            );
        });
        assert!(
            app.native_video_open_pending
                .as_ref()
                .unwrap()
                .from_grid
                .is_viewer_entry()
        );
        assert!(app.vst3_deferred_media_open.is_none());
    }
    app
}

fn assert_no_entry_owner(app: &App) {
    assert!(!app.fs_open_intent_from_grid.is_viewer_entry());
    assert!(
        app.vst3_deferred_media_open
            .is_none_or(|request| !request.open_intent.is_viewer_entry())
    );
    assert!(
        app.native_video_open_pending
            .as_ref()
            .is_none_or(|request| !request.from_grid.is_viewer_entry())
    );
}

fn assert_following_non_grid_open_is_silent(app: &mut App) {
    app.close_fullscreen();
    assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::None);
    let idx = app.items.len() - 1;
    let (_, opens) = crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        app.open_fullscreen(idx, HistoryTrigger::UserChosen);
        app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, intent| {
            owner.start_fs_load_for_media_request(idx, intent)
        });
    });
    assert_eq!(
        opens.len(),
        1,
        "the subsequent open reached native attachment"
    );
    assert!(
        opens[0]
            .native_probe
            .as_ref()
            .unwrap()
            .drain_toasts()
            .is_empty()
    );
    assert_no_entry_owner(app);
}

#[derive(Clone, Copy, Debug)]
enum VstExit {
    Close,
    ReleasePath,
    MissingTarget,
    NonMediaTarget,
    CachedTarget,
    CachedReopen,
    ReplaceSame,
    ReplaceOther,
    ParkedReplaceSame,
    ParkedReplaceOther,
    RemoveTarget,
}

fn finish_vst(app: &mut App, exit: VstExit) {
    match exit {
        VstExit::Close => {
            app.close_fullscreen();
        }
        VstExit::ReleasePath => {
            let path = app.items[0].drag_source_path().unwrap().to_path_buf();
            app.release_viewer_surfaces_for_removed_paths(
                &egui::Context::default(),
                &[path],
                "test_remove_path",
            );
            assert!(app.fullscreen_idx.is_none());
        }
        VstExit::MissingTarget => {
            app.vst3_deferred_media_open.as_mut().unwrap().idx = usize::MAX;
            assert!(app.take_mounted_deferred_vst3_media_open().is_none());
        }
        VstExit::NonMediaTarget => {
            app.items[0] = GridItem::Image(PathBuf::from("not-media.png"));
            assert!(app.take_mounted_deferred_vst3_media_open().is_none());
        }
        VstExit::CachedTarget => {
            app.fs_cache.insert(0, FsCacheEntry::Failed);
            assert!(app.take_mounted_deferred_vst3_media_open().is_none());
        }
        VstExit::CachedReopen => {
            app.fs_cache.insert(0, FsCacheEntry::Failed);
            app.open_fullscreen(0, HistoryTrigger::UserChosen);
            assert!(app.vst3_deferred_media_open.is_none());
        }
        VstExit::ReplaceSame | VstExit::ReplaceOther => {
            let idx = if matches!(exit, VstExit::ReplaceSame) {
                0
            } else {
                1
            };
            app.open_fullscreen(idx, HistoryTrigger::UserChosen);
            let replacement = app.vst3_deferred_media_open.unwrap();
            assert_eq!(replacement.idx, idx);
            assert_eq!(replacement.open_intent, FsGridOpenIntent::None);
        }
        VstExit::RemoveTarget => app.remove_items_batch(&[0]),
        VstExit::ParkedReplaceSame | VstExit::ParkedReplaceOther => {
            let idx = if matches!(exit, VstExit::ParkedReplaceSame) {
                0
            } else {
                1
            };
            app.open_parked_live_media_target(
                &egui::Context::default(),
                idx,
                crate::video::PlaybackStartOrigin::NewSource,
                None,
                false,
            );
            assert_eq!(
                app.vst3_deferred_media_open.unwrap().open_intent,
                FsGridOpenIntent::None
            );
        }
    }
}

#[test]
fn display_mirror_1039_vst_close_invalid_discard_replacement_and_removal_retire_entry() {
    for audio in [false, true] {
        for exit in [
            VstExit::Close,
            VstExit::ReleasePath,
            VstExit::MissingTarget,
            VstExit::NonMediaTarget,
            VstExit::CachedTarget,
            VstExit::CachedReopen,
            VstExit::ReplaceSame,
            VstExit::ReplaceOther,
            VstExit::ParkedReplaceSame,
            VstExit::ParkedReplaceOther,
            VstExit::RemoveTarget,
        ] {
            let mut app = waiting_media_entry(false, audio);
            finish_vst(&mut app, exit);
            assert_no_entry_owner(&app);
            assert_following_non_grid_open_is_silent(&mut app);
        }
    }
}

#[test]
fn display_mirror_1039_vst_terminal_boundaries_preserve_unaccepted_grid() {
    for exit in [
        VstExit::Close,
        VstExit::ReleasePath,
        VstExit::MissingTarget,
        VstExit::NonMediaTarget,
        VstExit::CachedTarget,
    ] {
        let mut app = waiting_entry(false);
        app.fs_open_intent_from_grid = FsGridOpenIntent::Grid;
        finish_vst(&mut app, exit);
        assert_no_entry_owner(&app);
        assert_eq!(
            app.fs_open_intent_from_grid,
            FsGridOpenIntent::Grid,
            "{exit:?}"
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum NativeExit {
    Close,
    ReleasePath,
    Clear,
    MountedClear,
    ChangedPath,
    NonVideo,
    MissingTarget,
    Cached,
    CachedReopen,
    ReplaceSameOpen,
    ReplaceOtherOpen,
    ParkedReplaceSame,
    ParkedReplaceOther,
    ReplaceRequest,
    HostTimeout,
    DecoderTimeout,
    RemoveTarget,
}

fn finish_native(app: &mut App, exit: NativeExit) {
    match exit {
        NativeExit::Close => {
            app.close_fullscreen();
        }
        NativeExit::ReleasePath => {
            let path = app.items[0].drag_source_path().unwrap().to_path_buf();
            app.release_viewer_surfaces_for_removed_paths(
                &egui::Context::default(),
                &[path],
                "test_remove_path",
            );
            assert!(app.fullscreen_idx.is_none());
        }
        NativeExit::Clear => app.clear_native_video_open_pending("test_cancel"),
        NativeExit::MountedClear => app.clear_mounted_native_video_pending(),
        NativeExit::ReplaceSameOpen | NativeExit::ReplaceOtherOpen => {
            let idx = if matches!(exit, NativeExit::ReplaceSameOpen) {
                0
            } else {
                1
            };
            app.open_fullscreen(idx, HistoryTrigger::UserChosen);
            assert!(
                app.native_video_open_pending.is_none(),
                "accepted open retires old request immediately"
            );
        }
        NativeExit::ReplaceRequest => {
            let GridItem::Video(path) = app.items[0].clone() else {
                unreachable!()
            };
            app.defer_native_video_open_until_detached_host(
                0,
                &path,
                FsGridOpenIntent::None,
                None,
                false,
            );
        }
        NativeExit::CachedReopen => {
            app.fs_cache.insert(0, FsCacheEntry::Failed);
            app.open_fullscreen(0, HistoryTrigger::UserChosen);
            assert!(app.native_video_open_pending.is_none());
        }
        NativeExit::RemoveTarget => app.remove_items_batch(&[0]),
        NativeExit::ParkedReplaceSame | NativeExit::ParkedReplaceOther => {
            let idx = if matches!(exit, NativeExit::ParkedReplaceSame) {
                0
            } else {
                1
            };
            app.open_parked_live_media_target(
                &egui::Context::default(),
                idx,
                crate::video::PlaybackStartOrigin::NewSource,
                None,
                false,
            );
            assert!(app.native_video_open_pending.is_none());
            assert_eq!(
                app.vst3_deferred_media_open.unwrap().open_intent,
                FsGridOpenIntent::None
            );
        }
        _ => {
            match exit {
                NativeExit::ChangedPath => {
                    app.items[0] = GridItem::Video(PathBuf::from("changed.mp4"))
                }
                NativeExit::NonVideo => {
                    app.items[0] = GridItem::Audio(PathBuf::from("changed.wav"))
                }
                NativeExit::MissingTarget => {
                    app.native_video_open_pending.as_mut().unwrap().idx = usize::MAX
                }
                NativeExit::Cached => {
                    app.fs_cache.insert(0, FsCacheEntry::Failed);
                }
                NativeExit::HostTimeout | NativeExit::DecoderTimeout => {
                    app.native_video_open_pending.as_mut().unwrap().deadline =
                        std::time::Instant::now() - std::time::Duration::from_secs(1);
                }
                _ => unreachable!(),
            }
            app.poll_native_video_open_pending_with_readiness(
                &egui::Context::default(),
                |_| !matches!(exit, NativeExit::HostTimeout),
                || usize::MAX,
                |_, _, _| panic!("terminated request must not resume: {exit:?}"),
            );
            assert!(app.native_video_open_pending.is_none(), "{exit:?}");
        }
    }
}

#[test]
fn display_mirror_1039_native_terminal_boundaries_retire_entry_before_next_open() {
    for exit in [
        NativeExit::Close,
        NativeExit::ReleasePath,
        NativeExit::Clear,
        NativeExit::MountedClear,
        NativeExit::ChangedPath,
        NativeExit::NonVideo,
        NativeExit::MissingTarget,
        NativeExit::Cached,
        NativeExit::CachedReopen,
        NativeExit::ReplaceSameOpen,
        NativeExit::ReplaceOtherOpen,
        NativeExit::ParkedReplaceSame,
        NativeExit::ParkedReplaceOther,
        NativeExit::ReplaceRequest,
        NativeExit::HostTimeout,
        NativeExit::DecoderTimeout,
        NativeExit::RemoveTarget,
    ] {
        let mut app = waiting_entry(true);
        finish_native(&mut app, exit);
        assert_no_entry_owner(&app);
        assert_following_non_grid_open_is_silent(&mut app);
    }
}

#[test]
fn display_mirror_1039_native_terminal_boundaries_preserve_unaccepted_grid() {
    for exit in [
        NativeExit::Close,
        NativeExit::ReleasePath,
        NativeExit::Clear,
        NativeExit::MountedClear,
        NativeExit::ChangedPath,
        NativeExit::NonVideo,
        NativeExit::MissingTarget,
        NativeExit::Cached,
        NativeExit::HostTimeout,
        NativeExit::DecoderTimeout,
    ] {
        let mut app = waiting_entry(true);
        app.fs_open_intent_from_grid = FsGridOpenIntent::Grid;
        finish_native(&mut app, exit);
        assert_no_entry_owner(&app);
        assert_eq!(
            app.fs_open_intent_from_grid,
            FsGridOpenIntent::Grid,
            "{exit:?}"
        );
    }
}

#[test]
fn display_mirror_1039_deferred_resume_does_not_consume_a_future_grid_intent() {
    for native_wait in [false, true] {
        let mut app = waiting_entry(native_wait);
        app.fs_open_intent_from_grid = FsGridOpenIntent::Grid;
        let (_, opens) =
            crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                if native_wait {
                    app.poll_native_video_open_pending_with_readiness(
                        &egui::Context::default(),
                        |_| true,
                        || 0,
                        |owner, idx, intent| owner.start_fs_load_for_media_request(idx, intent),
                    );
                } else {
                    app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, intent| {
                        owner.start_fs_load_for_media_request(idx, intent)
                    });
                }
            });
        assert_eq!(opens.len(), 1);
        assert_eq!(
            opens[0].native_probe.as_ref().unwrap().drain_toasts().len(),
            1
        );
        assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
    }
}

#[test]
fn display_mirror_1039_retained_target_index_remap_preserves_the_owned_entry() {
    for native_wait in [false, true] {
        let mut app = waiting_entry(false);
        app.close_fullscreen();
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(1, HistoryTrigger::UserChosen);
        if native_wait {
            app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, intent| {
                let GridItem::Video(path) = owner.items[idx].clone() else {
                    unreachable!()
                };
                owner.defer_native_video_open_until_detached_host(idx, &path, intent, None, false);
            });
        }
        app.remove_items_batch(&[0]);
        assert_eq!(app.fullscreen_idx, Some(0));
        if native_wait {
            let request = app.native_video_open_pending.as_ref().unwrap();
            assert_eq!(request.idx, 0);
            assert!(request.from_grid.is_viewer_entry());
        } else {
            let request = app.vst3_deferred_media_open.unwrap();
            assert_eq!(request.idx, 0);
            assert!(request.open_intent.is_viewer_entry());
        }
        let (_, opens) =
            crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                if native_wait {
                    app.poll_native_video_open_pending_with_readiness(
                        &egui::Context::default(),
                        |_| true,
                        || 0,
                        |owner, idx, intent| owner.start_fs_load_for_media_request(idx, intent),
                    );
                } else {
                    app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, intent| {
                        owner.start_fs_load_for_media_request(idx, intent)
                    });
                }
            });
        assert_eq!(opens.len(), 1);
        assert_eq!(
            opens[0].native_probe.as_ref().unwrap().drain_toasts().len(),
            1
        );
        assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::None);
    }
}

#[test]
fn display_mirror_1039_source_swap_cancels_regular_open_with_its_entry() {
    let mut app = waiting_entry(true);
    let GridItem::Video(path) = app.items[0].clone() else {
        unreachable!()
    };
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(crate::video::VideoPlayer::stream_ready_disconnected_for_test(path)),
            load_seq: 0,
        },
    );
    assert!(app.defer_native_video_source_swap_until_decoder_free(
        &egui::Context::default(),
        1,
        None,
        false,
        false,
        "test",
        HistoryTrigger::UserChosen,
    ));
    assert!(app.native_video_open_pending.is_none());
    assert_no_entry_owner(&app);
    assert_following_non_grid_open_is_silent(&mut app);
}
