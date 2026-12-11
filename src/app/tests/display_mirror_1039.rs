use super::*;

#[test]
fn display_mirror_1039_runtime_state_exclusions_and_settings() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    assert!(!app.display_mirror.is_enabled());
    app.items = vec![GridItem::Image(app.tmp.path().join("mirror.png"))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.toggle_display_mirror(&ctx, DisplayMirrorSource::Key);
    assert!(app.display_mirror_effective_for_view());
    assert!(app.fs_feedback_toast.is_none());
    for tool in 0..5 {
        app.erase_mode = tool == 0;
        app.conceal_mode = tool == 1;
        app.text_mode = tool == 2;
        app.local_adjust_mode = tool == 3;
        app.export_crop_mode = tool == 4;
        assert!(!app.display_mirror_effective_for_view());
        assert!(app.display_mirror.is_enabled());
    }
    app.export_crop_mode = false;
    app.compare_view_mode = CompareViewMode::PinnedNormal;
    assert!(!app.display_mirror_effective_for_view());
    app.compare_view_mode = CompareViewMode::Off;
    assert!(app.display_mirror_effective_for_view());
    let saved = serde_json::to_string(&*app.settings).unwrap();
    assert!(!saved.contains("display_mirror"));
    assert!(!saved.contains("mirror_x"));
    app.toggle_display_mirror(&ctx, DisplayMirrorSource::Key);
    assert!(!app.display_mirror.is_enabled());
}

#[test]
fn display_mirror_1039_exclusive_and_edit_facts_are_explicit() {
    let state = crate::display_mirror::DisplayMirror(true);
    assert!(state.effective(false, false, false));
    for facts in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        assert!(!state.effective(facts.0, facts.1, facts.2));
    }
    assert!(state.effective(false, false, false));
}

#[test]
fn display_mirror_1039_depth_and_plane_exclusions_restore_requested_value() {
    let mut app = setup_app_for_test();
    app.display_mirror.0 = true;
    app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Depth(Box::new(
        crate::depth_parallax::DepthViewState::new(app.projected_viewer_context_id()),
    ));
    assert!(!app.display_mirror_effective_for_view());
    app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::PlaneView(
        crate::plane_view::PlaneViewState::new(crate::plane_view::PlaneViewPose {
            anchor: crate::plane_view::PlaneViewAnchor {
                fs_idx: 0,
                items_generation: app.items_generation,
                unit: crate::plane_view::PlaneUnitIdentity::Unavailable,
            },
            strength: 1.0,
            lens_center: egui::vec2(0.5, 0.5),
        }),
    );
    assert!(!app.display_mirror_effective_for_view());
    app.fs_exclusive_view = Default::default();
    assert!(app.display_mirror_effective_for_view());
}

#[test]
fn display_mirror_1039_panorama_and_sns_exclusions_restore_requested_value() {
    let ctx = egui::Context::default();
    let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
        &ctx,
        crate::settings::SpreadMode::Single,
    );
    app.display_mirror.0 = true;
    if let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&0) {
        *source_dims = Some([240, 120]);
    }
    app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Panorama(
        crate::panorama::PanoramaState::new(0.0, 0.0, crate::panorama::PanoProjection::Perspective),
    );
    assert!(app.is_panorama_mode_active(0));
    assert!(!app.display_mirror_effective_for_view());
    app.fs_exclusive_view = Default::default();
    assert!(app.display_mirror_effective_for_view());
    app.enter_sns_split_mode(0).unwrap();
    assert!(!app.display_mirror_effective_for_view());
    app.reset_sns_split_mode();
    assert!(app.display_mirror_effective_for_view());
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_foreground_edit_and_comparison_do_not_exclude_sibling() {
    let mut app = setup_app_for_test();
    let sibling = app.build_window_context_for_test(10392, |owner| {
        owner.items = vec![GridItem::Image(PathBuf::from("sibling.png"))];
        owner.fullscreen_idx = Some(0);
    });
    app.display_mirror.0 = true;
    for comparing in [false, true] {
        app.erase_mode = !comparing;
        app.compare_view_mode = if comparing {
            CompareViewMode::Diff
        } else {
            CompareViewMode::Off
        };
        assert!(app.page_edit_tools_owned_by_projected_context());
        assert!(!app.display_mirror_effective_for_view());
        app.with_viewer_context(sibling, |owner| {
            assert!(!owner.page_edit_tools_owned_by_projected_context());
            assert!(owner.display_mirror_effective_for_view());
        })
        .unwrap();
        assert!(!app.display_mirror_effective_for_view());
    }
    app.compare_view_mode = CompareViewMode::Off;
    assert!(app.display_mirror_effective_for_view());
}

#[test]
fn display_mirror_1039_actual_open_notifies_grid_entry_but_not_continuation() {
    let ctx = egui::Context::default();
    let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
        &ctx,
        crate::settings::SpreadMode::Single,
    );
    app.display_mirror.0 = true;
    app.settings.video_in_window_mode = false;
    app.settings.detached_viewer_enabled = false;
    app.fullscreen_idx = None;
    app.fs_open_intent_from_grid = true.into();
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert!(
        app.feedback_toasts_for_test
            .iter()
            .any(|(text, _)| text == "左右反転で表示しています")
    );
    app.feedback_toasts_for_test.clear();
    app.open_fullscreen(1, HistoryTrigger::UserChosen);
    assert!(
        !app.feedback_toasts_for_test
            .iter()
            .any(|(text, _)| text == "左右反転で表示しています")
    );
    // Folder/book continuation has already closed the preceding reader and consumes no grid intent.
    app.fullscreen_idx = None;
    app.fs_open_intent_from_grid = false.into();
    app.open_fullscreen(2, HistoryTrigger::UserChosen);
    assert!(
        !app.feedback_toasts_for_test
            .iter()
            .any(|(text, _)| text == "左右反転で表示しています")
    );
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_video_startup_wait_delivers_once_after_native_attach() {
    let mut app = setup_app_for_test();
    let path = app.tmp.path().join("startup-mirror.mp4");
    app.items = vec![GridItem::Video(path)];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.display_mirror.0 = true;
    app.settings.video_in_window_mode = false;
    app.settings.detached_viewer_enabled = false;
    app.settings.video_hw_decode = false;
    app.settings.audio_normalize_enabled = false;
    app.main_hwnd = Some(0);
    app.set_image_rotation(0, crate::rotation_db::Rotation::Cw90)
        .unwrap();
    let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
    app.audio_plugin_migration = migration;
    assert!(app.media_startup_load_pending());
    app.fs_open_intent_from_grid = true.into();
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert_eq!(
        app.vst3_deferred_media_open.map(|request| request.idx),
        Some(0)
    );
    assert!(
        !app.feedback_toasts_for_test
            .iter()
            .any(|(text, _)| text == "左右反転で表示しています")
    );
    assert!(!app.fs_open_intent_from_grid.is_from_grid());
    assert!(
        app.vst3_deferred_media_open
            .unwrap()
            .open_intent
            .is_viewer_entry()
    );
    app.set_image_rotation(0, crate::rotation_db::Rotation::Cw270)
        .unwrap();
    let (_, mut opens) =
        crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
            app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, open_intent| {
                owner.start_fs_load_for_media_request(idx, open_intent)
            });
        });
    assert_eq!(opens.len(), 1);
    assert_eq!(
        opens[0].native_output.as_ref().unwrap().user_rotation,
        crate::rotation_db::Rotation::Cw270
    );
    let probe = opens
        .remove(0)
        .native_probe
        .expect("output attached during open");
    assert_eq!(
        probe
            .drain_toasts()
            .into_iter()
            .map(|(text, _)| text)
            .collect::<Vec<_>>(),
        ["左右反転で表示しています"]
    );
    app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, open_intent| {
        owner.start_fs_load_for_media_request(idx, open_intent)
    });
    app.start_fs_load(0);
    assert!(probe.drain_toasts().is_empty());
    assert!(!app.fs_open_intent_from_grid.is_from_grid());
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_new_video_open_and_cached_reentry_deliver_to_native_output() {
    let mut app = setup_app_for_test();
    app.items = vec![GridItem::Video(app.tmp.path().join("entry.mp4"))];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.settings.video_hw_decode = false;
    app.settings.audio_normalize_enabled = false;
    app.settings.video_in_window_mode = false;
    app.settings.detached_viewer_enabled = false;
    app.main_hwnd = Some(0);
    app.display_mirror.0 = true;
    app.fs_open_intent_from_grid = true.into();
    let (_, mut opens) =
        crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
            app.open_fullscreen(0, HistoryTrigger::UserChosen);
        });
    assert_eq!(opens.len(), 1);
    let probe = opens.remove(0).native_probe.expect("initial output probe");
    let entry_count = |probe: &crate::video::NativeUiProbeForTest| {
        probe
            .drain_toasts()
            .iter()
            .filter(|(text, _)| text == "左右反転で表示しています")
            .count()
    };
    assert_eq!(entry_count(&probe), 1);
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert_eq!(
        entry_count(&probe),
        0,
        "continuation does not announce entry"
    );
    app.fs_open_intent_from_grid = true.into();
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert_eq!(
        entry_count(&probe),
        0,
        "grid provenance alone is not a new viewer entry"
    );
    app.fullscreen_idx = None;
    app.fs_open_intent_from_grid = true.into();
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert_eq!(
        entry_count(&probe),
        1,
        "an existing output handles actual reentry once"
    );
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_deferred_open_transports_entry_until_output_adoption() {
    let mut app = setup_app_for_test();
    let path = app.tmp.path().join("deferred-entry.mp4");
    app.items = vec![GridItem::Video(path.clone())];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.settings.video_hw_decode = false;
    app.settings.audio_normalize_enabled = false;
    app.settings.video_in_window_mode = false;
    app.main_hwnd = Some(0);
    app.display_mirror.0 = true;
    let intent = FsGridOpenIntent::from(true).admit_viewer_entry(false);
    app.set_image_rotation(0, crate::rotation_db::Rotation::Cw90)
        .unwrap();
    assert!(app.defer_native_video_open_until_detached_host(0, &path, intent, None, false));
    let ctx = egui::Context::default();
    // A host-ready pass can still wait for decoder capacity. Nothing is consumed yet.
    app.poll_native_video_open_pending_with_readiness(
        &ctx,
        |_| true,
        || usize::MAX,
        |_, _, _| panic!("must still wait"),
    );
    assert!(
        app.native_video_open_pending
            .as_ref()
            .unwrap()
            .from_grid
            .is_viewer_entry()
    );
    app.set_image_rotation(0, crate::rotation_db::Rotation::Cw270)
        .unwrap();
    let (_, mut opens) =
        crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
            app.poll_native_video_open_pending_with_readiness(
                &ctx,
                |_| true,
                || 0,
                |owner, idx, open_intent| owner.start_fs_load_for_media_request(idx, open_intent),
            );
        });
    assert!(app.native_video_open_pending.is_none());
    assert_eq!(opens.len(), 1);
    assert_eq!(
        opens[0].native_output.as_ref().unwrap().user_rotation,
        crate::rotation_db::Rotation::Cw270
    );
    let probe = opens.remove(0).native_probe.unwrap();
    assert_eq!(
        probe
            .drain_toasts()
            .iter()
            .filter(|(text, _)| text == "左右反転で表示しています")
            .count(),
        1
    );
    app.poll_native_video_open_pending_with_readiness(
        &ctx,
        |_| true,
        || 0,
        |_, _, _| panic!("already adopted"),
    );
    assert!(probe.drain_toasts().is_empty());
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_cancelled_native_open_discards_the_entry_without_delivery() {
    let mut app = setup_app_for_test();
    let path = app.tmp.path().join("cancelled-entry.mp4");
    app.items = vec![GridItem::Video(path.clone())];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.fullscreen_idx = Some(0);
    app.display_mirror.0 = true;
    let intent = FsGridOpenIntent::from(true).admit_viewer_entry(false);
    assert!(app.defer_native_video_open_until_detached_host(0, &path, intent, None, false));
    app.close_fullscreen();
    let ctx = egui::Context::default();
    let (_, opens) = crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        app.poll_native_video_open_pending_with_readiness(
            &ctx,
            |_| true,
            || 0,
            |_, _, _| panic!("cancelled open"),
        );
    });
    assert!(opens.is_empty());
    assert!(app.native_video_open_pending.is_none());
    assert!(!app.fs_open_intent_from_grid.is_from_grid());
    assert!(
        !app.feedback_toasts_for_test
            .iter()
            .any(|(text, _)| text == "左右反転で表示しています")
    );
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_viewer_entry_intent_is_scoped_to_existing_open_owner() {
    let mut app = setup_app_for_test();
    app.fs_open_intent_from_grid = true.into();
    let other = app.build_window_context_for_test(103910, |owner| {
        owner.fs_open_intent_from_grid = FsGridOpenIntent::from(true).admit_viewer_entry(false);
    });
    assert!(app.fs_open_intent_from_grid.is_from_grid());
    assert!(!app.fs_open_intent_from_grid.is_viewer_entry());
    app.with_viewer_context(other, |owner| {
        assert!(owner.fs_open_intent_from_grid.is_viewer_entry());
        assert!(std::mem::take(&mut owner.fs_open_intent_from_grid).is_viewer_entry());
    })
    .unwrap();
    assert!(
        app.fs_open_intent_from_grid.is_from_grid(),
        "a sibling did not consume the main request"
    );
    app.with_viewer_context(other, |owner| {
        assert!(!owner.fs_open_intent_from_grid.is_from_grid())
    })
    .unwrap();
    let entry = FsGridOpenIntent::from(true).admit_viewer_entry(false);
    assert!(
        !entry.admit_viewer_entry(true).is_viewer_entry(),
        "a superseding open in an existing viewer is not a new entry"
    );
    assert!(
        !FsGridOpenIntent::from(false)
            .admit_viewer_entry(false)
            .is_viewer_entry()
    );
}

#[test]
fn display_mirror_1039_title_and_entry_feedback() {
    assert_eq!(
        main_window_title(Some("写真"), true, true),
        "写真 - mimageviewer (左右反転)  (インデックス更新中)"
    );
    assert_eq!(main_window_title(None, false, false), "mimageviewer");
    let mut app = setup_app_for_test();
    app.items = vec![GridItem::Image(app.tmp.path().join("mirror.png"))];
    app.display_mirror.0 = true;
    assert!(!app.main_window_is_browsing());
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    assert!(app.main_window_is_browsing());
    app.notify_display_mirror_on_viewer_entry(true);
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "左右反転で表示しています"
    );
    app.fs_feedback_toast = None;
    app.notify_display_mirror_on_viewer_entry(false);
    assert!(app.fs_feedback_toast.is_none());
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.notify_display_mirror_on_viewer_entry(true);
    assert!(app.fs_feedback_toast.is_none());
    let ctx = egui::Context::default();
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.toggle_display_mirror(&ctx, DisplayMirrorSource::Key);
    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "左右反転: オフ");
    app.toggle_display_mirror(&ctx, DisplayMirrorSource::Key);
    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "左右反転: オン");
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_frozen_snapshot_keeps_capture_orientation() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let mut frozen = contextless_test_window(&ctx, 1039);
    frozen.mirror_x = true;
    let placement = crate::detached_window_geometry::PhysicalWindowPlacement {
        outer: crate::detached_window_geometry::PhysicalRect {
            left: 0,
            top: 0,
            right: 900,
            bottom: 600,
        },
        maximized: false,
    };
    let view = DeferredDetachedImageWindowView::from_snapshot(
        &frozen,
        placement,
        false,
        None,
        egui::Color32::BLACK,
    );
    app.display_mirror.0 = true;
    app.toggle_display_mirror(&ctx, DisplayMirrorSource::Key);
    assert!(frozen.clone().mirror_x);
    assert!(view.mirror_x);
    assert!(!app.display_mirror_effective_for_view());
    app.toggle_display_mirror(&ctx, DisplayMirrorSource::Key);
    assert!(app.display_mirror_effective_for_view());
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_global_request_reaches_each_context_output() {
    let mut app = setup_app_for_test();
    let a = app.build_window_context_for_test(10390, |owner| {
        let path = PathBuf::from("mirror-a.mp4");
        owner.items = vec![GridItem::Video(path.clone())];
        owner.fullscreen_idx = Some(0);
        owner.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                ),
                load_seq: 0,
            },
        );
    });
    let b = app.build_window_context_for_test(10391, |owner| {
        let path = PathBuf::from("mirror-b.mp4");
        owner.items = vec![GridItem::Video(path.clone())];
        owner.fullscreen_idx = Some(0);
        owner.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path),
                ),
                load_seq: 0,
            },
        );
    });
    let ctx = egui::Context::default();
    for requested in [true, false] {
        app.toggle_display_mirror(&ctx, DisplayMirrorSource::Key);
        for id in [a, b] {
            app.with_viewer_context(id, |owner| {
                let FsCacheEntry::Video { player, .. } = owner.fs_cache.get(&0).unwrap() else {
                    panic!("video");
                };
                assert_eq!(
                    player.native_video_display_mirror_for_test(),
                    Some(requested)
                );
                assert_eq!(owner.display_mirror.is_enabled(), requested);
            })
            .unwrap();
        }
    }
}
