//! §1.1230: credentials change with adopted rows and belong to each PDF page.
use super::*;

fn page(path: &Path) -> GridItem {
    GridItem::PdfPage {
        pdf_path: path.to_path_buf(),
        page_num: 0,
        content_type: None,
    }
}

#[cfg(windows)]
#[test]
fn pdf_password_1230_warm_rows_and_thumbnail_use_saved_password_before_enumeration() {
    let mut env = phase_c_support::setup_app();
    let parent = env.tmp.path().to_path_buf();
    let pdf = parent.join("next.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
    env.current_folder = Some(parent.join("previous.pdf"));
    env.pdf_current_password = Some("previous-session".into());
    env.pdf_passwords.set(&pdf, "next-saved");
    env.settings.follow_document_reading_direction = false;
    env.settings.auto_fullscreen_zip_pdf = false;
    let stamp = std::fs::metadata(&pdf).unwrap();
    let outcome = env.load_pdf_as_folder_with_prepared_pages_and_restore(
        pdf.clone(),
        None,
        OpenRequestOwner::Navigation,
        None,
        None,
        StartupListIntent::ExplicitList,
        None,
        Some(OpenPathKind::PdfFile(PdfFileOpenProof {
            warm: Some((2, crate::ui_helpers::mtime_secs(&stamp), stamp.len())),
            want_direction: false,
        })),
    );
    assert!(matches!(outcome, FolderOpenOutcome::Loaded));
    // The fake pool withholds the result: no PDF worker or document decode is needed.
    let job = pool.take();
    assert!(!job.cancelled());
    assert!(matches!(
        env.pdf_enumerate_pending
            .as_deref()
            .map(|pending| &pending.5),
        Some(PdfOpenPhase::CommittedVerification { .. })
    ));
    assert!(env.pdf_current_password.as_deref() == Some("next-saved"));
    assert!(
        env.folder_grid_request_for_test(0)
            .unwrap()
            .pdf_credential
            .resolve()
            .as_deref()
            == Some("next-saved")
    );
}

#[test]
fn pdf_password_1230_adoption_installs_none_and_refusal_preserves_session() {
    for accepted in [true, false] {
        let mut env = phase_c_support::setup_app();
        let pdf = env.tmp.path().join("plain.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let source = crate::pdf_loader::LeasedEpubPath::try_new(pdf.clone()).unwrap();
        env.pdf_current_password = Some("previous-session".into());
        // An expired bookmark request is refused before entering the install closure.
        let owner = if accepted {
            OpenRequestOwner::Navigation
        } else {
            OpenRequestOwner::Bookmark(crate::bookmark_browser::BookmarkOpenRequestOwner {
                request_id: crate::bookmark_browser::BookmarkOpenRequestId(u64::MAX),
                target: crate::bookmark_browser::BookmarkViewReturnTarget::Book(pdf.clone()),
                #[cfg(windows)]
                detached_lease: None,
            })
        };
        let installed = env.adopt_direct_pdf_rows(
            &pdf,
            &owner,
            &source,
            None, // A resolved None clears the previous value; do not re-resolve fallback here.
            None,
            vec![page(&pdf)],
            vec![Some((1, 10))],
            HashSet::new(),
            sidecar_restore::FirstDisplayAction::WarmPdf,
            StartupListIntent::ExplicitList,
            AutoAspectResetCause::Navigation,
        );
        assert_eq!(installed, accepted);
        if accepted {
            assert!(env.pdf_current_password.is_none());
            assert!(
                env.folder_grid_request_for_test(0)
                    .unwrap()
                    .pdf_credential
                    .resolve()
                    .is_none()
            );
        } else {
            assert!(env.pdf_current_password.as_deref() == Some("previous-session"));
        }
    }
}

#[cfg(windows)]
#[test]
fn pdf_password_1230_mixed_pages_use_document_password_for_thumbnail_color_and_composite() {
    let mut env = phase_c_support::setup_app();
    let a = env.tmp.path().join("a.pdf");
    let b = env.tmp.path().join("b.pdf");
    env.current_folder = Some(a.clone());
    env.pdf_current_password = Some("session-a".into());
    env.pdf_passwords.set(&b, "saved-b");
    env.items = vec![page(&a), page(&b), GridItem::PdfFile(b.clone())];
    env.image_metas = vec![Some((1, 10)); 3];
    env.thumbnails = vec![ThumbnailState::Pending; 3];
    env.rebuild_visible_indices();
    for (idx, path, expected) in [(0, &a, "session-a"), (1, &b, "saved-b")] {
        assert!(env.pdf_open_password(path).as_deref() == Some(expected));
        assert!(
            env.folder_grid_request_for_test(idx)
                .unwrap()
                .pdf_credential
                .resolve()
                .as_deref()
                == Some(expected)
        );
        let (_, request) = env
            .color_work_identity_for_idx_with_crop_scope(idx, &env.thumbnail_auto_crop_scope())
            .unwrap();
        assert!(request.pdf_credential.resolve().as_deref() == Some(expected));
        // Capture the real composite_source_for_idx output through its existing clipboard API.
        let captured = env.prepare_edited_clipboard_pages(idx, false).unwrap();
        let crate::edited_clipboard_copy::EditedClipboardPages::Single(captured) = captured else {
            panic!("single page fixture");
        };
        let crate::books::CompositeSource::PdfPage {
            pdf_path, password, ..
        } = captured.source
        else {
            panic!("PDF page fixture");
        };
        assert!(pdf_path == *path);
        assert!(password.as_deref() == Some(expected));
    }
    assert!(
        env.folder_grid_request_for_test(2)
            .unwrap()
            .pdf_credential
            .resolve()
            .as_deref()
            == Some("saved-b")
    );
}

#[test]
fn pdf_password_1230_fullscreen_load_and_rerender_resolve_document_password() {
    // Both readers build asynchronous requests internally. Check their small resolution
    // boundary without adding a capture framework or launching native PDF rendering.
    let source = include_str!("../../app.rs");
    for method in [
        "    fn start_fs_load_with_priority(",
        "    fn request_pdf_rerender_at_target_with_priority(",
    ] {
        let body = source
            .split_once(method)
            .unwrap()
            .1
            .split("\n    fn ")
            .next()
            .unwrap();
        assert!(body.contains("self.pdf_open_password(pdf_path)"));
        assert!(!body.contains("self.pdf_current_password.clone()"));
    }
}

#[cfg(windows)]
#[test]
fn pdf_password_1230_production_priority_keep_and_idle_queues_use_document_credentials() {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};
    let ctx = egui::Context::default();
    for route in ["priority", "keep", "idle"] {
        let mut env = phase_c_support::setup_app();
        let a = env.tmp.path().join("queue-a.pdf");
        let b = env.tmp.path().join("queue-b.pdf");
        let app = &mut env.app;
        app.current_folder = Some(a.clone());
        app.pdf_current_password = Some("session-a".into());
        app.pdf_passwords.set(&b, "saved-b");
        app.items = vec![page(&a), page(&b)];
        app.image_metas = vec![Some((10, 20)); 2];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.visible_indices = vec![0, 1];
        app.keep_set.extend(0..2);
        app.keep_range = (0, 2);
        app.last_vis_range = (0, 2);
        app.keep_start_shared.store(0, Ordering::Relaxed);
        app.keep_end_shared.store(2, Ordering::Relaxed);
        app.settings.grid_cols = 1;
        app.last_cell_size = 120.0;
        app.last_cell_h = 120.0;
        app.last_viewport_h = 240.0;
        app.last_scroll_change_time = Instant::now() - Duration::from_secs(2);
        app.last_input_at = Some(Instant::now() - Duration::from_secs(2));
        // As in the existing queue fixtures, install queues without starting consumers.
        app.reload_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
        app.heavy_io_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
        match route {
            "priority" => {
                for idx in 0..2 {
                    assert_eq!(
                        app.enqueue_priority_thumbnail(idx),
                        PriorityThumbnailAdmission::Enqueued
                    );
                }
            }
            "keep" => app.update_keep_range_and_requests(&ctx, Instant::now()),
            "idle" => {
                app.settings.thumb_idle_upgrade = true;
                app.display_px_shared.store(120, Ordering::Relaxed);
                let loaded = ThumbnailState::loaded_raster(
                    ctx.load_texture(
                        "pdf-password-queue",
                        egui::ColorImage::filled([32, 32], egui::Color32::WHITE),
                        Default::default(),
                    ),
                    crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
                    false,
                    32,
                    crate::source_coverage::SourceCoverage::FullSource,
                    Some((100, 100)),
                    None,
                );
                app.thumbnails.fill(loaded);
                app.enqueue_idle_upgrades();
            }
            _ => unreachable!(),
        }
        let queue = app.reload_queue.as_ref().unwrap().0.lock().unwrap();
        assert_eq!(queue.len(), 2, "{route}");
        for (idx, expected) in [(0, "session-a"), (1, "saved-b")] {
            let request = queue.iter().find(|request| request.idx == idx).unwrap();
            assert!(
                request.pdf_credential.resolve().as_deref() == Some(expected),
                "{route}, idx={idx}"
            );
        }
    }
}
