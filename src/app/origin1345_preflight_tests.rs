use super::startup_list_restore::{OriginPageLanding, OriginPageTarget};
use super::*;
use crate::book_page_origin::PageOrigin;
use collection_navigation::{PhysicalHistoryPreflight, PhysicalHistoryPreflightPayload};

fn zip(path: &Path, entries: &[&str]) {
    let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for entry in entries {
        writer
            .start_file(*entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut writer, b"fixture").unwrap();
    }
    writer.finish().unwrap();
}

fn fixture(cached: bool) -> (AppTestEnvForTest, PathBuf, PathBuf, StartupListIntent) {
    let mut app = setup_app_for_test();
    app.active_quick_folder_slot = None;
    app.settings.sidecar_backup_enabled = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings
        .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
    let outer = app.tmp.path().join("outer.zip");
    let backing = app.tmp.path().join("expanded.zip");
    zip(&outer, &["outer.jpg"]);
    zip(&backing, &["inner/0001.jpg", "inner/page.jpg"]);
    app.load_folder_and_finish_for_test(outer.clone());
    app.book_composition_service = None;
    if cached {
        let meta = std::fs::metadata(&outer).unwrap();
        app.archive_cache_db
            .as_ref()
            .unwrap()
            .record(
                &outer,
                crate::ui_helpers::mtime_secs(&meta),
                meta.len() as i64,
                crate::archive_converter::ArchiveFormat::Zip,
                &backing,
                std::fs::metadata(&backing).unwrap().len() as i64,
                2,
                false,
            )
            .unwrap();
        assert_eq!(app.try_archive_cache_lookup(&outer), Some(backing.clone()));
    }
    let target = OriginPageTarget {
        request_id: 1345,
        origin: PageOrigin::ArchiveEntry {
            archive: outer.clone(),
            entry: "inner/page.jpg".into(),
        },
    };
    let intent = StartupListIntent::RestoreList {
        target: crate::settings::StartupListTarget::PhysicalList {
            logical_path: outer.clone(),
            zip_prefix: None,
        },
        cursor: None,
        origin_page: Some(target.clone()),
    };
    app.queue_origin_page_landing(target);
    app.mark_origin_page_unverified();
    app.offer_zip_foreign_archive_conversion(&outer, false, intent.clone());
    if !cached {
        // Deliver a real converter completion; it transfers the same intent into preflight.
        let (tx, rx) = mpsc::channel();
        let state = app.archive_convert.as_mut().expect("confirmation");
        state.rx = rx;
        state.phase = crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Converting {
            progress: Arc::new(
                crate::ui_dialogs::archive_convert::ArchiveConvertProgressShared::new(),
            ),
        };
        tx.send(
            crate::ui_dialogs::archive_convert::ArchiveConvertMsg::ConvertDone(Ok((
                crate::archive_converter::ArchiveImageSummary {
                    image_count: 2,
                    total_uncompressed_bytes: 14,
                    nested_archive_count: 0,
                },
                backing.clone(),
                std::fs::metadata(&backing).unwrap().len() as i64,
            ))),
        )
        .unwrap();
        let ctx = egui::Context::default();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.service_and_show_archive_convert_for_test(ctx)
        })
        .drop_without_applying_deltas();
    }
    assert!(app.archive_convert.is_none());
    assert!(
        matches!(app.top_level_grid_view.history_navigation_transition(),
        Some(HistoryNavigationTransition::Physical(request))
            if matches!(request.phase, PhysicalHistoryPhase::ArchivePreflighting { .. }))
    );
    app.fs_feedback_toast = None;
    (app, outer, backing, intent)
}

fn controlled(app: &mut App) -> mpsc::Sender<Result<PhysicalHistoryPreflightPayload, String>> {
    let Some(HistoryNavigationTransition::Physical(mut request)) =
        app.top_level_grid_view.take_history_navigation_transition()
    else {
        panic!("physical request");
    };
    let (preflight, sender) = PhysicalHistoryPreflight::controlled_for_test();
    let PhysicalHistoryPhase::ArchivePreflighting { backing_path, .. } = request.phase else {
        panic!("archive preflight");
    };
    request.phase = PhysicalHistoryPhase::ArchivePreflighting {
        backing_path,
        preflight,
    };
    app.top_level_grid_view
        .set_history_navigation_transition(Some(HistoryNavigationTransition::Physical(request)));
    sender
}

#[test]
fn origin1345_cached_and_converted_backing_wait_then_select_only_new_listing() {
    for cached in [true, false] {
        let (mut app, outer, backing, _) = fixture(cached);
        let sender = controlled(&mut app);
        let before = (
            app.items_generation,
            app.selected,
            app.current_folder.clone(),
        );
        let ctx = egui::Context::default();
        app.poll_origin_page_landing(&ctx);
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Waiting { .. })
        ));
        assert_eq!(
            (
                app.items_generation,
                app.selected,
                app.current_folder.clone()
            ),
            before
        );
        assert!(app.origin_missing_prompt.is_none());
        assert!(app.fs_feedback_toast.is_none());
        let enumeration = crate::zip_loader::PreparedZipEnumeration::prepare(
            backing.clone(),
            crate::zip_loader::enumerate_image_entries_detailed(&backing).unwrap(),
            app.settings.file_type_visibility.clone(),
        );
        sender
            .send(Ok(PhysicalHistoryPreflightPayload::Zip(enumeration)))
            .unwrap();
        app.poll_collection_history_transition(&ctx);
        // The landing is queued again once the installed listing is hydrated.
        app.finish_page_identity_preparation_for_test();
        app.poll_origin_page_landing(&ctx);
        assert_eq!(app.selected, Some(1));
        assert!(
            matches!(app.selected.and_then(|index| app.items.get(index)),
            Some(GridItem::ZipImage { entry_name, .. }) if entry_name == "inner/page.jpg")
        );
        assert_eq!(app.archive_source_override.as_ref(), Some(&outer));
        assert!(app.origin_missing_prompt.is_none());
    }
}

#[test]
fn origin1345_cached_and_converted_backing_failure_keeps_only_failure_notice() {
    for cached in [true, false] {
        let (mut app, _, _, _) = fixture(cached);
        let sender = controlled(&mut app);
        sender
            .send(Err("injected backing read failure".into()))
            .unwrap();
        let ctx = egui::Context::default();
        app.poll_collection_history_transition(&ctx);
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Finished { .. })
        ));
        let failure = app.fs_feedback_toast.as_ref().unwrap().0.clone();
        app.poll_origin_page_landing(&ctx);
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, failure);
        assert_eq!(failure, "[書庫を読み込めませんでした]");
        assert!(app.origin_missing_prompt.is_none());
    }
}

#[test]
fn origin1345_physical_continuation_wait_is_request_scoped_and_phase_independent() {
    for phase in [
        PhysicalHistoryPhase::ArchiveConverting,
        PhysicalHistoryPhase::EpubConverting,
        PhysicalHistoryPhase::PdfPassword,
    ] {
        let (mut app, _, _, _) = fixture(true);
        let Some(HistoryNavigationTransition::Physical(mut request)) =
            app.top_level_grid_view.take_history_navigation_transition()
        else {
            unreachable!()
        };
        request.phase = phase;
        app.top_level_grid_view
            .set_history_navigation_transition(Some(HistoryNavigationTransition::Physical(
                request,
            )));
        let ctx = egui::Context::default();
        app.poll_origin_page_landing(&ctx);
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Waiting { .. })
        ));
        assert!(app.fs_feedback_toast.is_none());
        let Some(HistoryNavigationTransition::Physical(mut request)) =
            app.top_level_grid_view.take_history_navigation_transition()
        else {
            unreachable!()
        };
        if let StartupListIntent::RestoreList {
            origin_page: Some(target),
            ..
        } = &mut request.restore_intent
        {
            target.request_id += 1;
        }
        app.top_level_grid_view
            .set_history_navigation_transition(Some(HistoryNavigationTransition::Physical(
                request,
            )));
        app.poll_origin_page_landing(&ctx);
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Finished { .. })
        ));
        assert!(app.fs_feedback_toast.is_some());
        assert!(app.origin_missing_prompt.is_none());
    }
}

#[test]
fn origin1345_backing_start_failure_and_rejected_commit_retire_only_matching_landing() {
    for terminal in 0..3 {
        let (mut app, _, backing, intent) = fixture(true);
        let transition = app
            .top_level_grid_view
            .take_history_navigation_transition()
            .unwrap();
        if terminal == 0 {
            app.finish_staged_history_archive_preflight_start(
                transition,
                backing,
                Err("injected start failure".into()),
            );
        } else {
            let HistoryNavigationTransition::Physical(request) = transition else {
                unreachable!()
            };
            let payload = if terminal == 1 {
                PhysicalHistoryPreflightPayload::Folder(scan_directory(app.tmp.path()))
            } else {
                app.top_level_grid_view
                    .replace_surface(top_level_grid_view::TopLevelGridSurface::DriveList);
                PhysicalHistoryPreflightPayload::Zip(
                    crate::zip_loader::PreparedZipEnumeration::prepare(
                        backing.clone(),
                        crate::zip_loader::enumerate_image_entries_detailed(&backing).unwrap(),
                        app.settings.file_type_visibility.clone(),
                    ),
                )
            };
            app.commit_converted_physical_history_transition(
                &egui::Context::default(),
                request,
                backing,
                payload,
            );
        }
        let failure = app
            .fs_feedback_toast
            .as_ref()
            .map(|notice| notice.0.clone());
        app.finish_main_list_open(intent.clone());
        app.poll_origin_page_landing(&egui::Context::default());
        assert_eq!(
            app.fs_feedback_toast
                .as_ref()
                .map(|notice| notice.0.clone()),
            failure
        );
        assert!(app.origin_missing_prompt.is_none());
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Finished { .. })
        ));
        app.queue_origin_page_landing(OriginPageTarget {
            request_id: 9999,
            origin: PageOrigin::File("unrelated.jpg".into()),
        });
        app.cancel_origin_page_landing_for_intent(&intent);
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Waiting { .. })
        ));
    }
}

#[test]
fn origin1345_declined_foreign_conversion_finishes_against_outer_list() {
    let (mut app, outer, _, intent) = fixture(false);
    // Start another real confirmation and decline it through its existing cancellation path.
    app.top_level_grid_view.take_history_navigation_transition();
    app.archive_cache_db = None;
    app.offer_zip_foreign_archive_conversion(&outer, false, intent);
    assert!(app.archive_convert.is_some());
    assert!(app.cancel_archive_convert_for_navigation("origin1345_decline"));
    let ctx = egui::Context::default();
    app.poll_collection_history_transition(&ctx);
    app.poll_origin_page_landing(&ctx);
    assert!(matches!(
        app.origin_page_landing,
        Some(OriginPageLanding::Finished { .. })
    ));
    assert!(app.fs_feedback_toast.is_some());
    assert!(app.origin_missing_prompt.is_none());
}
