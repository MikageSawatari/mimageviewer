//! Real Collection actor/preflight/conversion; metadata-only native presentation.
use super::*;
use crate::app::{
    HistoryNavigationTransition, PhysicalHistoryIntent, PhysicalHistoryPhase, ViewerPresentation,
};
use crate::grid_item::GridItem;
use crate::ui_dialogs::archive_convert::{ArchiveConvertCompletionPolicy, ArchiveConvertPhase};

fn tick(app: &mut App, ctx: &egui::Context) {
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

fn native_collection_archive(cancel_after_close: bool) {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let temp = tempfile::tempdir().unwrap();
    let video = temp.path().join("01-metadata-only.mp4");
    let second = temp.path().join("02-solid.rar");
    std::fs::write(&video, b"metadata only; no player is created").unwrap();
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/multiwindow-rar-nav/02-solid.rar"),
        &second,
    )
    .unwrap();
    let (mut env, client) = super::tests::start_ready_app(&temp.path().join("collection.db"));
    let app = &mut env.app;
    app.indexer_init.mark_unavailable_if_not_ready();
    app.active_quick_folder_slot = None;
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.book_nav_resume = crate::settings::ResumeMode::FromStart;
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.page_turn_animation_enabled = false;
    app.settings
        .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
    let created = super::tests::recv(client.create_collection("section1046".into()).unwrap());
    let added = super::tests::recv(
        client
            .add_batch(
                created.collection_id(),
                created.revision(),
                vec![
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &video,
                        CollectionResolvedKind::Video,
                    )
                    .unwrap(),
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &second,
                        CollectionResolvedKind::ConvertibleArchive,
                    )
                    .unwrap(),
                ],
            )
            .unwrap(),
    );
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app.collection_catalog_contains(added.snapshot.collection_id()) {
        assert!(
            Instant::now() < deadline,
            "Collection catalog did not reach the committed revision"
        );
        app.poll_collection_ui(&ctx);
        std::thread::yield_now();
    }
    let prepared = super::tests::prepare_snapshot(&added.snapshot);
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity {
            collection_id: prepared.collection_id,
        }),
        None,
    );
    app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
    app.finish_page_identity_preparation_for_test();
    let index = app
        .items
        .iter()
        .position(|item| matches!(item, GridItem::Video(path) if path == &video))
        .unwrap();
    app.selected = Some(index);
    app.fullscreen_idx = Some(index);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.native_video_in_window_active = false;
    app.video_presentation_transition
        .reset_stable(ViewerPresentation::Fullscreen);
    let source = app.effective_folder();
    assert!(app.native_video_fullscreen_active_for_main_backdrop());
    assert!(app.start_collection_outer_fullscreen_navigation(&ctx, index, true, false, false));
    let sequence = app.top_level_grid_view.collection_navigation_sequence();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app
        .archive_convert
        .as_ref()
        .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::Confirm { .. }))
    {
        assert!(
            Instant::now() < deadline,
            "Collection next book must reach confirmation"
        );
        tick(app, &ctx);
        std::thread::yield_now();
    }
    assert!(app.fullscreen_idx.is_none());
    assert_eq!(app.effective_folder(), source);
    assert_eq!(
        app.top_level_grid_view.collection_navigation_sequence(),
        sequence
    );
    let ArchiveConvertCompletionPolicy::StagedHistory(request_id) =
        app.archive_convert.as_ref().unwrap().completion
    else {
        panic!("Collection transfer must retain its staged physical owner");
    };
    let cancel = Arc::clone(&app.archive_convert.as_ref().unwrap().cancel);
    for _ in 0..3 {
        tick(app, &ctx);
        let Some(HistoryNavigationTransition::Physical(request)) =
            app.top_level_grid_view.history_navigation_transition()
        else {
            panic!("Collection request lost after native presentation close");
        };
        assert_eq!(request.request_id, request_id);
        assert!(matches!(
            request.phase,
            PhysicalHistoryPhase::ArchiveConverting
        ));
        let PhysicalHistoryIntent::CollectionNavigation { owner } = &request.intent else {
            panic!("typed Collection continuation must survive transfer");
        };
        assert!(owner.is_current(app));
        assert!(
            !app.collection_navigation_request_is_current(&owner.request),
            "old fullscreen action must no longer be the continuation's validity proof"
        );
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.archive_convert.is_some());
        assert_eq!(
            app.archive_convert_dialog_viewport(),
            Some(egui::ViewportId::ROOT)
        );
    }
    if cancel_after_close {
        // The accepted target is independent of presentation, not of its
        // navigation sequence. Explicit cancellation must still revoke it.
        app.cancel_collection_navigation_intent();
        tick(app, &ctx);
        tick(app, &ctx);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.archive_convert.is_none());
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert_eq!(app.effective_folder(), source);
    } else {
        app.confirm_archive_convert_for_test();
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.effective_folder().as_ref() != Some(&second) || app.fullscreen_idx != Some(0) {
            assert!(
                Instant::now() < deadline,
                "confirmed Collection target must land fullscreen"
            );
            tick(app, &ctx);
            std::thread::yield_now();
        }
        assert!(
            matches!(&app.items[0], GridItem::ZipImage { entry_name, .. } if entry_name == "page01.png")
        );
        assert!(app.archive_convert.is_none());
        assert_eq!(app.viewer_presentation, ViewerPresentation::Fullscreen);
    }
    app.shutdown_collection_runtime_for_exit();
}

#[test]
fn section1046_native_collection_request_survives_next_frame_and_lands() {
    native_collection_archive(false);
}

#[test]
fn section1046_native_collection_explicit_cancel_retires_transferred_request() {
    native_collection_archive(true);
}
