use super::*;

#[test]
fn display_mirror_1039_runtime_state_exclusions_and_settings() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    assert!(!app.display_mirror.is_enabled());
    app.items = vec![GridItem::Image(app.tmp.path().join("mirror.png"))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.toggle_display_mirror(&ctx);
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
    app.toggle_display_mirror(&ctx);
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
    app.fs_open_intent_from_grid = true;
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
    app.fs_open_intent_from_grid = false;
    app.open_fullscreen(2, HistoryTrigger::UserChosen);
    assert!(
        !app.feedback_toasts_for_test
            .iter()
            .any(|(text, _)| text == "左右反転で表示しています")
    );
}

#[cfg(windows)]
#[test]
fn display_mirror_1039_video_startup_wait_still_notifies_accepted_grid_entry() {
    let mut app = setup_app_for_test();
    let path = app.tmp.path().join("startup-mirror.mp4");
    app.items = vec![GridItem::Video(path)];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.display_mirror.0 = true;
    app.settings.video_in_window_mode = false;
    app.settings.detached_viewer_enabled = false;
    let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
    app.audio_plugin_migration = migration;
    assert!(app.media_startup_load_pending());
    app.fs_open_intent_from_grid = true;
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    assert_eq!(app.vst3_deferred_media_open, Some(0));
    assert!(
        app.feedback_toasts_for_test
            .iter()
            .any(|(text, _)| text == "左右反転で表示しています")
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
    app.toggle_display_mirror(&ctx);
    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "左右反転: オフ");
    app.toggle_display_mirror(&ctx);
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
    app.toggle_display_mirror(&ctx);
    assert!(frozen.clone().mirror_x);
    assert!(view.mirror_x);
    assert!(!app.display_mirror_effective_for_view());
    app.toggle_display_mirror(&ctx);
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
        app.toggle_display_mirror(&ctx);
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
