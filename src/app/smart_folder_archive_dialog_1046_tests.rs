//! Real Smart DFS/archive workers, metadata-only native presentation, disposable profile.
use super::*;
use crate::app::top_level_grid_view::{SmartFolderViewState, TopLevelGridSurface};
use crate::app::{IndexerInit, ViewerPresentation};
use crate::ui_dialogs::archive_convert::{ArchiveConvertCompletionPolicy, ArchiveConvertPhase};
use std::time::{Duration, Instant};

fn tick(app: &mut App, ctx: &egui::Context) {
    if let Some(result) = app.poll_folder_nav() {
        app.apply_folder_nav_result(ctx, result);
        if let Some(transition) = app.smart_folder_transition.as_ref()
            && matches!(
                transition.phase,
                SmartFolderTransitionPhase::ChildPreflight {
                    child: SmartPhysicalPreflight::ArchiveConvert,
                    ..
                }
            )
        {
            let archive = app
                .archive_convert
                .as_ref()
                .expect("accepted Smart archive DFS must start its archive owner");
            assert!(matches!(&archive.completion,
                ArchiveConvertCompletionPolicy::MainGridArchive(_, owner)
                    if matches!(owner.smart_folder_owner,
                        crate::app::SmartGridArchiveOwner::Transition(id)
                            if id == transition.request_id)));
        }
    }
    app.poll_smart_folder(ctx);
    ctx.run_pass(Default::default(), |ctx| {
        app.render_update_before_frame(ctx);
        app.poll_video_presentation_transition(ctx);
    })
    .drop_without_applying_deltas();
    app.poll_zip_enumerate();
    app.poll_sidecar_restore(ctx);
    app.poll_book_composition_service_for_test(ctx);
    app.poll_fs_nav_lock(ctx);
}

fn assert_grid_has_no_viewer(app: &App) {
    assert!(app.fullscreen_idx.is_none());
    assert!(!app.viewer_session_blocks_main_window());
    assert!(!app.native_video_fullscreen_active_for_main_backdrop());
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
    assert!(!app.pending_auto_fs_open);
    assert_eq!(
        app.archive_convert_dialog_viewport(),
        Some(egui::ViewportId::ROOT)
    );
}

fn smart_archive_dfs(fullscreen: bool, in_window_preference: bool) {
    let mut env = crate::app::setup_app_for_test();
    let first = env.tmp.path().join("01-video-book");
    let second = env.tmp.path().join("02-solid.rar");
    std::fs::create_dir(&first).unwrap();
    let video = first.join("metadata-only.mp4");
    std::fs::write(&video, b"metadata only; no player is created").unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/multiwindow-rar-nav/02-solid.rar"),
        &second,
    )
    .unwrap();
    let app = &mut env.app;
    app.indexer_init = IndexerInit::Unavailable;
    app.active_quick_folder_slot = None;
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.video_in_window_mode = in_window_preference;
    app.settings.book_nav_resume = crate::settings::ResumeMode::FromStart;
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.page_turn_animation_enabled = false;
    app.settings
        .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
    let rows = vec![
        GridItem::Folder(first.clone()),
        GridItem::ConvertibleArchive {
            path: second.clone(),
            format: crate::archive_converter::ArchiveFormat::Rar,
        },
    ];
    let id = super::tests::install_smart_identity_test_root_with_items(
        app,
        Default::default(),
        rows.clone(),
    );
    let definition = app
        .top_level_grid_view
        .smart_folder_session()
        .unwrap()
        .root_snapshot()
        .unwrap()
        .definition
        .clone();
    app.settings.smart_folders = vec![definition];
    let grid = app.take_visible_smart_folder_grid();
    let mut session = app.top_level_grid_view.take_smart_folder_session().unwrap();
    session.phase = SmartFolderOpenPhase::Child {
        logical_path: first.clone(),
        parked_root: SmartFolderRootPayload::Visible(grid),
    };
    app.top_level_grid_view
        .install_smart_folder_session(session);
    let mut state = SmartFolderViewState::root_with_navigation_entries(
        id,
        smart_root_navigation_entries(&rows),
    );
    assert!(state.enter_containing_path(&first));
    app.top_level_grid_view
        .replace_surface(TopLevelGridSurface::SmartFolder(state));
    app.current_folder = Some(first.clone());
    app.items_are_smart_folder_view = false;
    app.items = vec![GridItem::Video(video)];
    app.thumbnails = vec![ThumbnailState::Failed];
    app.image_metas = vec![None];
    app.visible_indices = vec![0];
    app.details_order = vec![0];
    app.selected = Some(0);
    app.page_identity_index = Arc::new(
        crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
            &app.items,
            None,
            app.settings.file_type_visibility.clone(),
        ),
    );
    app.fullscreen_idx = fullscreen.then_some(0);
    // This is the viewer's host preference even with no active item. Listing
    // adoption resets it through prepare_viewer_presentation_close, not to a
    // special "grid" value. Keep setup consistent with the configured preference.
    let expected_presentation = if in_window_preference {
        ViewerPresentation::MainWindow
    } else {
        ViewerPresentation::Fullscreen
    };
    app.viewer_presentation = expected_presentation;
    app.native_video_in_window_active = false;
    app.video_presentation_transition
        .reset_stable(app.viewer_presentation);
    let ctx = egui::Context::default();
    assert_eq!(
        app.native_video_fullscreen_active_for_main_backdrop(),
        fullscreen
    );
    if !fullscreen {
        assert_grid_has_no_viewer(app);
    }
    assert!(app.start_smart_folder_scope_nav(true, fullscreen));
    assert!(
        app.folder_nav_pending.is_some(),
        "real DFS must be admitted"
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app
        .archive_convert
        .as_ref()
        .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::Confirm { .. }))
    {
        assert!(
            Instant::now() < deadline,
            "Smart next book must reach confirmation"
        );
        tick(app, &ctx);
        if !fullscreen {
            assert_grid_has_no_viewer(app);
        }
        std::thread::yield_now();
    }
    assert!(app.fullscreen_idx.is_none());
    assert_eq!(app.effective_folder(), Some(first.clone()));
    let transition = app
        .smart_folder_transition
        .as_ref()
        .expect("close must retain Smart transition");
    let request_id = transition.request_id;
    let navigation = transition.navigation.clone();
    assert!(
        matches!(&transition.intent, SmartTransitionIntent::FolderNav(nav)
        if matches!(nav.mode, crate::app::FolderNavMode::SmartFolder { fullscreen: captured, .. }
            if captured == fullscreen))
    );
    let cancel = Arc::clone(&app.archive_convert.as_ref().unwrap().cancel);
    for _ in 0..3 {
        tick(app, &ctx);
        let transition = app
            .smart_folder_transition
            .as_ref()
            .expect("Smart request lost after presentation close");
        assert_eq!(transition.request_id, request_id);
        assert_eq!(transition.navigation, navigation);
        assert!(app.smart_folder_transition_request_is_current(request_id, &second));
        assert!(matches!(
            app.archive_convert.as_ref().unwrap().phase,
            ArchiveConvertPhase::Confirm { .. }
        ));
        assert_eq!(app.effective_folder(), Some(first.clone()));
        assert!(matches!(&app.items[0], GridItem::Video(_)));
        if !fullscreen {
            assert_grid_has_no_viewer(app);
        }
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(
            app.archive_convert_dialog_viewport(),
            Some(egui::ViewportId::ROOT)
        );
    }
    app.confirm_archive_convert_for_test();
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Converting { .. }
    ));
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.effective_folder().as_ref() != Some(&second)
        || app.fullscreen_idx != fullscreen.then_some(0)
    {
        assert!(
            Instant::now() < deadline,
            "confirmed Smart target must land with the accepted presentation"
        );
        tick(app, &ctx);
        if !fullscreen {
            assert_grid_has_no_viewer(app);
        }
        std::thread::yield_now();
    }
    assert!(
        matches!(&app.items[0], GridItem::ZipImage { entry_name, .. } if entry_name == "page01.png")
    );
    assert!(app.archive_convert.is_none());
    assert!(app.smart_folder_transition.is_none());
    assert_eq!(app.settings.video_in_window_mode, in_window_preference);
    assert_eq!(app.viewer_presentation, expected_presentation);
    if !fullscreen {
        assert_grid_has_no_viewer(app);
    }
}

#[test]
fn section1046_native_smart_request_survives_next_frame_and_lands() {
    // Before this fix DFS parks ArchiveConvert without ever starting the archive worker.
    smart_archive_dfs(true, false);
}

#[test]
fn section1046_smart_grid_dfs_starts_archive_confirmation_and_lands() {
    // The same missing worker start also strands ordinary scoped grid traversal.
    // Fullscreen/MainWindow describe the next viewer host, not whether a grid
    // is being shown. Both preferences must keep this accepted request in grid.
    for in_window_preference in [false, true] {
        smart_archive_dfs(false, in_window_preference);
    }
}
