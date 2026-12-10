#![cfg(windows)]

use super::*;

fn fixture() -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    app.settings.video_in_window_mode = false;
    app.settings.detached_viewer_enabled = false;
    app.settings.video_hw_decode = false;
    app.settings.audio_normalize_enabled = false;
    app.main_hwnd = Some(0);
    app.display_mirror.0 = true;
    app
}

fn install_media(owner: &mut App, path: PathBuf) {
    owner.items = vec![GridItem::Video(path)];
    owner.thumbnails = vec![ThumbnailState::Pending];
    owner.image_metas = vec![None];
    owner.visible_indices = vec![0];
}

fn admit_vst_entry(owner: &mut App) -> DeferredMediaOpen {
    assert!(owner.media_startup_load_pending());
    owner.fs_open_intent_from_grid = true.into();
    let (_, opens) = crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
        owner.open_fullscreen(0, HistoryTrigger::UserChosen);
    });
    assert!(opens.is_empty(), "startup owns the deferred media request");
    let request = owner.vst3_deferred_media_open.expect("admitted VST entry");
    assert_eq!(request.idx, 0);
    assert!(request.open_intent.is_viewer_entry());
    assert!(!owner.fs_open_intent_from_grid.is_from_grid());
    request
}

fn move_entry_to_host_wait(owner: &mut App) {
    let request = owner
        .take_mounted_deferred_vst3_media_open()
        .expect("the mounted owner consumes its admitted request");
    let GridItem::Video(path) = owner.items[request.idx].clone() else {
        panic!("video target")
    };
    assert!(owner.defer_native_video_open_until_detached_host(
        request.idx,
        &path,
        request.open_intent,
        None,
        false,
    ));
    assert!(owner.vst3_deferred_media_open.is_none());
    let pending = owner.native_video_open_pending.as_ref().unwrap();
    assert_eq!(
        pending.owner_context_id,
        owner.projected_viewer_context_id()
    );
    assert!(pending.from_grid.is_viewer_entry());
    assert!(!owner.fs_open_intent_from_grid.is_from_grid());
}

fn assert_non_grid_reopen_has_no_entry(owner: &mut App) {
    owner.audio_plugin_migration = Default::default();
    owner.close_fullscreen();
    assert!(owner.fullscreen_idx.is_none());
    assert!(!owner.fs_open_intent_from_grid.is_from_grid());
    let (_, mut opens) =
        crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
            owner.open_fullscreen(0, HistoryTrigger::UserChosen);
        });
    assert_eq!(opens.len(), 1);
    let probe = opens
        .remove(0)
        .native_probe
        .expect("non-grid follow-up native output");
    assert!(
        probe.drain_toasts().is_empty(),
        "the retired request must not announce entry for another open"
    );
}

#[test]
fn display_mirror_1039_context_retirement_discards_deferred_media_entry_without_changing_sibling() {
    for native_wait in [false, true] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
        app.audio_plugin_migration = migration;
        let retired_path = app.tmp.path().join("retired-entry.mp4");
        let sibling_path = app.tmp.path().join("sibling-entry.mp4");
        let retired = app.build_window_context_for_test(1039201, |owner| {
            install_media(owner, retired_path);
        });
        let sibling = app.build_window_context_for_test(1039202, |owner| {
            install_media(owner, sibling_path);
        });
        app.with_viewer_context(retired, |owner| {
            admit_vst_entry(owner);
            if native_wait {
                move_entry_to_host_wait(owner);
            }
        })
        .unwrap();
        let sibling_request = app
            .with_viewer_context(sibling, |owner| {
                let request = admit_vst_entry(owner);
                owner.fs_open_intent_from_grid = true.into();
                request
            })
            .unwrap();
        app.fs_open_intent_from_grid = true.into();

        app.close_and_retire_context(
            retired,
            "display_mirror_1039_context_retire",
            |owner| {
                owner.close_fullscreen_to_completion(&ctx).unwrap();
                assert!(owner.vst3_deferred_media_open.is_none());
                assert!(owner.native_video_open_pending.is_none());
                assert!(!owner.fs_open_intent_from_grid.is_from_grid());
            },
            |_| (),
        )
        .unwrap();

        assert_eq!(
            app.viewer_context_residence(retired),
            ContextResidence::Retired
        );
        assert!(app.locate_window_context(1039201).is_none());
        assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
        app.with_viewer_context(sibling, |owner| {
            assert_eq!(owner.vst3_deferred_media_open, Some(sibling_request));
            assert_eq!(owner.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
        })
        .unwrap();

        // The next independent reader receives neither the retired request nor its entry.
        let replacement_path = app.tmp.path().join("replacement-entry.mp4");
        let replacement = app.build_window_context_for_test(1039203, |owner| {
            install_media(owner, replacement_path);
        });
        app.with_viewer_context(replacement, assert_non_grid_reopen_has_no_entry)
            .unwrap();
        assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
        app.with_viewer_context(sibling, |owner| {
            assert_eq!(owner.vst3_deferred_media_open, Some(sibling_request));
            assert_eq!(owner.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
        })
        .unwrap();
    }
}

#[test]
fn display_mirror_1039_parked_native_discard_retires_only_registered_owner_entry() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
    app.audio_plugin_migration = migration;
    let path = app.tmp.path().join("parked-entry.mp4");
    let owner_id = app.push_window_context_for_test(&ctx, 1039211, |owner| {
        install_media(owner, path);
    });
    let other = app.push_window_context_for_test(&ctx, 1039212, |_| {});
    app.with_viewer_context(owner_id, |owner| {
        admit_vst_entry(owner);
        move_entry_to_host_wait(owner);
    })
    .unwrap();
    assert_eq!(app.locate_window_context(1039211).unwrap().0, owner_id);
    assert_eq!(app.locate_window_context(1039212).unwrap().0, other);
    app.fs_open_intent_from_grid = true.into();

    assert!(!app.discard_parked_native_video_pending_for_window(
        1039212,
        "display_mirror_1039_other_parked_owner",
    ));
    assert_eq!(
        app.native_video_open_pending
            .as_ref()
            .unwrap()
            .owner_context_id,
        owner_id
    );
    assert!(
        app.native_video_open_pending
            .as_ref()
            .unwrap()
            .from_grid
            .is_viewer_entry()
    );
    assert!(app.discard_parked_native_video_pending_for_window(
        1039211,
        "display_mirror_1039_parked_owner_discard",
    ));
    assert!(app.native_video_open_pending.is_none());
    assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
    app.poll_native_video_open_pending_with_readiness(
        &ctx,
        |_| true,
        || 0,
        |_, _, _| panic!("discarded parked request must not resume"),
    );
    app.with_viewer_context(owner_id, assert_non_grid_reopen_has_no_entry)
        .unwrap();
    assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
}

#[test]
fn display_mirror_1039_mounted_cancel_preserves_foreign_native_entry_and_sibling_vst_request() {
    let mut app = fixture();
    let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
    app.audio_plugin_migration = migration;
    let native_path = app.tmp.path().join("native-owner-entry.mp4");
    let sibling_path = app.tmp.path().join("waiting-sibling-entry.mp4");
    let native_owner = app.build_window_context_for_test(1039221, |owner| {
        install_media(owner, native_path);
    });
    let sibling = app.build_window_context_for_test(1039222, |owner| {
        install_media(owner, sibling_path);
    });
    app.with_viewer_context(native_owner, |owner| {
        admit_vst_entry(owner);
        move_entry_to_host_wait(owner);
    })
    .unwrap();
    let sibling_request = app
        .with_viewer_context(sibling, |owner| {
            let request = admit_vst_entry(owner);
            owner.fs_open_intent_from_grid = true.into();
            owner.clear_mounted_native_video_pending();
            assert_eq!(owner.vst3_deferred_media_open, Some(request));
            assert_eq!(owner.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
            request
        })
        .unwrap();
    app.fs_open_intent_from_grid = true.into();
    app.clear_mounted_native_video_pending();
    let pending = app.native_video_open_pending.as_ref().unwrap();
    assert_eq!(pending.owner_context_id, native_owner);
    assert!(pending.from_grid.is_viewer_entry());

    app.with_viewer_context(native_owner, |owner| {
        owner.clear_mounted_native_video_pending();
        assert!(owner.native_video_open_pending.is_none());
        assert_non_grid_reopen_has_no_entry(owner);
    })
    .unwrap();
    assert_eq!(app.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
    app.with_viewer_context(sibling, |owner| {
        assert_eq!(owner.vst3_deferred_media_open, Some(sibling_request));
        assert_eq!(owner.fs_open_intent_from_grid, FsGridOpenIntent::Grid);
    })
    .unwrap();
}
