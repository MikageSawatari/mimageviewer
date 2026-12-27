use super::*;

fn queued_steps(app: &App) -> Option<i32> {
    match app
        .top_level_grid_view
        .collection_navigation_pending_ref()?
    {
        CollectionNavigationPending::AwaitingOuterContinuation { steps, .. } => Some(*steps),
        pending => match &pending.request()?.action {
            CollectionNavigationAction::OuterGrid { queued_steps, .. }
            | CollectionNavigationAction::OuterFullscreen { queued_steps, .. } => {
                Some(*queued_steps)
            }
            _ => None,
        },
    }
}

/// Service every owner a collection step can pass through until none is left.
#[track_caller]
fn settle(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while app.top_level_grid_view.collection_navigation_pending()
        || app.top_level_grid_view.open_path_classification().is_some()
        || app
            .top_level_grid_view
            .history_navigation_transition()
            .is_some()
        || app.sidecar_restore_list_adoption_blocked()
        || app.zip_enumerate_pending.is_some()
        || app.pdf_enumerate_pending.is_some()
    {
        assert!(Instant::now() < deadline, "collection navigation stalled");
        poll_before_hydration(app, ctx);
        app.poll_sidecar_restore(ctx);
        std::thread::yield_now();
    }
}

fn poll_before_hydration(app: &mut App, ctx: &egui::Context) {
    app.poll_collection_ui(ctx);
    app.poll_collection_navigation(ctx);
    app.poll_open_path_classification(ctx);
    app.poll_collection_history_transition(ctx);
    app.poll_zip_enumerate();
    app.poll_pdf_enumerate();
}

fn delivered_preflight_stays_in_receiver(app: &mut App) {
    let pending = app
        .top_level_grid_view
        .take_collection_navigation_pending()
        .unwrap();
    let CollectionNavigationPending::Preflighting {
        request,
        watch,
        prepared,
        target_kind,
        cancel,
        receiver,
    } = pending
    else {
        panic!("real preflight required");
    };
    let reply = receiver
        .recv_timeout(Duration::from_secs(15))
        .expect("real preflight reply");
    assert!(matches!(reply, Ok(Some(_))));
    let (tx, receiver) = std::sync::mpsc::channel();
    assert!(tx.send(reply).is_ok());
    app.top_level_grid_view
        .set_collection_navigation_pending(Some(CollectionNavigationPending::Preflighting {
            request,
            watch,
            prepared,
            target_kind,
            cancel,
            receiver,
        }));
}

#[cfg(windows)]
fn hydration_burst(cancel: bool) {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let temp = tempfile::tempdir().unwrap();
    let (mut app, client) = start_ready_app(&temp.path().join("hold-hydration.db"));
    let ctx = egui::Context::default();
    app.active_quick_folder_slot = None;
    app.settings.auto_fullscreen_image_folders = false;
    let paths = ["a", "b", "c"].map(|name| temp.path().join(name));
    for path in &paths {
        std::fs::create_dir_all(path).unwrap();
        image::RgbImage::new(2, 2)
            .save(path.join("page.png"))
            .unwrap();
    }
    let before = temp.path().join("before");
    std::fs::create_dir_all(&before).unwrap();
    app.load_folder_and_finish_for_test(before);
    let created = recv(client.create_collection("hydration burst".into()).unwrap());
    let added = recv(
        client
            .add_batch(
                created.collection_id(),
                created.revision(),
                paths
                    .iter()
                    .map(|path| {
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            path,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap()
                    })
                    .collect(),
            )
            .unwrap(),
    );
    let prepared = prepare_snapshot(&added.snapshot);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !app.collection_catalog_contains(prepared.collection_id) {
        app.poll_collection_ui(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity {
            collection_id: prepared.collection_id,
        }),
        None,
    );
    app.apply_collection_grid_prepared(prepared, None);
    app.finish_page_identity_preparation_for_test();
    app.selected = None;
    for _ in 0..3 {
        assert!(app.start_collection_outer_grid_navigation(&ctx, true));
    }
    while app.effective_folder().as_deref() != Some(paths[0].as_path())
        || !app.sidecar_restore_active()
    {
        poll_before_hydration(&mut app, &ctx);
        assert!(Instant::now() < deadline, "first list did not adopt");
        std::thread::yield_now();
    }
    while !matches!(
        app.top_level_grid_view.collection_navigation_pending_ref(),
        Some(CollectionNavigationPending::Preflighting { .. })
    ) {
        poll_before_hydration(&mut app, &ctx);
        assert!(
            Instant::now() < deadline,
            "second real preflight did not start"
        );
        std::thread::yield_now();
    }
    delivered_preflight_stays_in_receiver(&mut app);
    let queued = queued_steps(&app);
    assert_eq!(queued, Some(1));
    app.feedback_toasts_for_test.clear();
    app.poll_collection_navigation(&ctx);
    assert!(matches!(
        app.top_level_grid_view.collection_navigation_pending_ref(),
        Some(CollectionNavigationPending::Preflighting { .. })
    ));
    assert_eq!(queued_steps(&app), queued);
    assert_eq!(app.effective_folder().as_deref(), Some(paths[0].as_path()));
    assert!(
        app.feedback_toasts_for_test.is_empty(),
        "holding an accepted reply is silent"
    );
    if cancel {
        app.cancel_collection_navigation_intent();
    }
    app.finish_page_identity_preparation_for_test();
    settle(&mut app, &ctx);
    assert_eq!(
        app.effective_folder().as_deref(),
        Some(paths[if cancel { 0 } else { 2 }].as_path())
    );
    assert!(!app.top_level_grid_view.collection_navigation_pending());
    app.shutdown_collection_runtime_for_exit();
}

#[cfg(windows)]
#[test]
fn browse_nav_whole_collection_three_presses_survive_previous_list_hydration() {
    hydration_burst(false);
}
#[cfg(windows)]
#[test]
fn browse_nav_whole_collection_cancel_while_reply_is_held_discards_the_tail() {
    hydration_burst(true);
}

fn fullscreen_hydration(cancel: bool) {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.png");
    image::RgbImage::new(2, 2).save(&source).unwrap();
    let target = temp.path().join("target");
    std::fs::create_dir_all(&target).unwrap();
    image::RgbImage::new(2, 2)
        .save(target.join("page.png"))
        .unwrap();
    let (mut app, client) = start_ready_app(&temp.path().join("fullscreen-hydration.db"));
    app.active_quick_folder_slot = None;
    let ctx = egui::Context::default();
    app.load_folder_and_finish_for_test(temp.path().to_path_buf());
    let created = recv(
        client
            .create_collection("fullscreen hydration".into())
            .unwrap(),
    );
    let added = recv(
        client
            .add_batch(
                created.collection_id(),
                created.revision(),
                vec![
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &source,
                        CollectionResolvedKind::Image,
                    )
                    .unwrap(),
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &target,
                        CollectionResolvedKind::Folder,
                    )
                    .unwrap(),
                ],
            )
            .unwrap(),
    );
    let prepared = prepare_snapshot(&added.snapshot);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !app.collection_catalog_contains(prepared.collection_id) {
        app.poll_collection_ui(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity {
            collection_id: prepared.collection_id,
        }),
        None,
    );
    app.apply_collection_grid_prepared(prepared, None);
    app.finish_page_identity_preparation_for_test();
    let index = app
        .items
        .iter()
        .position(|item| item == &GridItem::Image(source.clone()))
        .unwrap();
    app.open_fullscreen(index, crate::app::HistoryTrigger::UserChosen);
    assert!(app.start_collection_outer_fullscreen_navigation(&ctx, index, true, false, false));
    while !matches!(
        app.top_level_grid_view.collection_navigation_pending_ref(),
        Some(CollectionNavigationPending::Preflighting { .. })
    ) {
        poll_before_hydration(&mut app, &ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    delivered_preflight_stays_in_receiver(&mut app);
    let folder = temp.path().to_path_buf();
    let source_place = app.effective_folder();
    let _thumbs = app.activate_live_main_sidecar_restore_for_test(folder.clone());
    let index_ready = app
        .sidecar_restore
        .as_mut()
        .unwrap()
        .hold_page_index_for_test();
    app.feedback_toasts_for_test.clear();
    app.poll_collection_navigation(&ctx);
    assert!(matches!(
        app.top_level_grid_view.collection_navigation_pending_ref(),
        Some(CollectionNavigationPending::Preflighting { .. })
    ));
    assert!(app.feedback_toasts_for_test.is_empty());
    assert_eq!(app.fullscreen_idx, Some(index));
    if cancel {
        app.cancel_collection_navigation_intent();
    }
    index_ready
        .send((*app.page_identity_index).clone())
        .unwrap();
    app.finish_page_identity_preparation_for_test();
    settle(&mut app, &ctx);
    assert_eq!(
        app.effective_folder(),
        if cancel { source_place } else { Some(target) }
    );
    assert!(app.fullscreen_idx.is_some());
    assert!(!app.top_level_grid_view.collection_navigation_pending());
    app.shutdown_collection_runtime_for_exit();
}

#[test]
fn browse_nav_whole_collection_fullscreen_reply_waits_for_existing_hydration() {
    fullscreen_hydration(false);
}

#[test]
fn browse_nav_whole_collection_fullscreen_cancel_discards_held_reply() {
    fullscreen_hydration(true);
}
