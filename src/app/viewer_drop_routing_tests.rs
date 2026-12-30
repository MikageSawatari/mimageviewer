#![cfg(windows)]
use super::*;

fn adoption() -> ViewerOpenAdoption {
    ViewerOpenAdoption::requested(ViewerOpenRequest::new(ViewerOpenIntent::ViewerDrop))
        .explicit_file()
}

#[test]
fn viewer_drop_1294_display_routing_matches_preferences_for_image_video_audio() {
    let mut app = setup_app_for_test();
    let path = app.tmp.path().to_path_buf();
    app.items = vec![
        GridItem::Image(path.join("page.png")),
        GridItem::Video(path.join("movie.mp4")),
        GridItem::Audio(path.join("song.mp3")),
    ];
    for in_window in [false, true] {
        for detached in [false, true] {
            for separate_images in [false, true] {
                for separate_media in [false, true] {
                    app.settings.video_in_window_mode = in_window;
                    app.settings.detached_viewer_enabled = detached;
                    app.settings.detached_viewer_open_images_in_window = separate_images;
                    app.settings.fullfeature_media_window = separate_media;
                    for idx in 0..3 {
                        assert_eq!(
                            app.requested_viewer_presentation_for_adoption(idx, adoption()),
                            app.requested_viewer_presentation_for_adoption(
                                idx,
                                ViewerOpenAdoption::requested(ViewerOpenRequest::preferences())
                                    .explicit_file()
                            )
                        );
                    }
                }
            }
        }
    }
    let seed = browser_presentation::DetachedWindowSeed::for_adoption(adoption());
    assert_eq!(seed.main_return, external_open::MainReturn::Keep);
    assert_eq!(
        seed.purpose,
        detached_window_manager::DetachedWindowPurpose::Normal
    );
}

#[test]
fn viewer_drop_1294_same_video_uses_existing_independent_window() {
    let mut app = setup_app_for_test();
    app.active_quick_folder_slot = None;
    let ctx = egui::Context::default();
    let path = app.tmp.path().join("movie.mp4");
    app.items = vec![GridItem::Video(path)];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.image_metas = vec![None];
    app.visible_indices = vec![0];
    let items = app.items.clone();
    app.push_window_context_for_test(&ctx, 1294, move |bundle| {
        bundle.items = items;
        bundle.fullscreen_idx = Some(0);
        bundle.viewer_presentation = ViewerPresentation::DetachedWindow;
        bundle.set_detached_window_binding_for_test(Some(1294));
    });
    app.transition_detached_window_state(1294, DetachedWindowState::ParkedLive, "test_setup");
    let seq = app.input_seq;
    app.open_fullscreen_with_adoption(0, HistoryTrigger::UserChosen, None, adoption());
    assert_eq!(
        app.detached_window_state(1294),
        Some(DetachedWindowState::Resuming)
    );
    assert_eq!(app.input_seq, seq);
    assert!(!App::browser_overlay_adoption(adoption()));
}

#[test]
fn viewer_drop_1294_independent_media_stays_for_image_and_closes_for_other_video() {
    for opening_video in [false, true] {
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        app.settings.fullfeature_media_window = true;
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        let path = app.tmp.path().join("new");
        app.items = vec![if opening_video {
            GridItem::Video(path.with_extension("mp4"))
        } else {
            GridItem::Image(path.with_extension("png"))
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.fs_cache.insert(0, FsCacheEntry::Failed);
        let unrelated_path = app.tmp.path().join("unrelated.png");
        let unrelated = app.build_window_context_for_test(1295, |reader| {
            reader.items = vec![GridItem::Image(unrelated_path.clone())];
            reader.fullscreen_idx = Some(0);
            reader.viewer_presentation = ViewerPresentation::DetachedWindow;
        });
        let unrelated_generation = app
            .with_viewer_context(unrelated, |reader| reader.items_generation)
            .unwrap();
        let old_path = app.tmp.path().join("old.mp4");
        let sibling = app.build_window_context_for_test(1294, |reader| {
            reader.items = vec![GridItem::Video(old_path.clone())];
            reader.fullscreen_idx = Some(0);
            reader.viewer_presentation = ViewerPresentation::DetachedWindow;
            reader.detached_viewer_independent_active = true;
            reader.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                        old_path, 23.,
                    )),
                    load_seq: 0,
                },
            );
        });
        app.detached_window_manager
            .create_with_purpose(
                1294,
                false,
                detached_window_manager::DetachedWindowPurpose::Normal,
                external_open::MainReturn::Keep,
                detached_window_manager::DetachedPlacementOrigin::Saved,
            )
            .unwrap();
        app.begin_active_detached_session(1294, DetachedSource::Video);
        app.open_fullscreen_with_adoption(0, HistoryTrigger::UserChosen, None, adoption());
        assert_eq!(app.viewer_context_window(unrelated), Some(1295));
        app.with_viewer_context(unrelated, |reader| {
            assert_eq!(reader.items, vec![GridItem::Image(unrelated_path)]);
            assert_eq!(reader.items_generation, unrelated_generation);
            assert_eq!(reader.fullscreen_idx, Some(0));
        })
        .unwrap();
        if opening_video {
            assert!(app.detached_window_manager.runtime(1294).is_none());
        } else {
            assert_eq!(
                app.detached_window_state(1294),
                Some(DetachedWindowState::ParkedLive)
            );
            assert_eq!(app.viewer_context_window(sibling), Some(1294));
            app.with_viewer_context(sibling, |reader| {
                let Some(FsCacheEntry::Video { player, .. }) = reader.fs_cache.get(&0) else {
                    panic!("old player lost");
                };
                assert_eq!(player.position(), 23.);
            })
            .unwrap();
        }
    }
}
