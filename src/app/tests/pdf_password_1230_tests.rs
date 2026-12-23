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
            .pdf_password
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
                    .pdf_password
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
                .pdf_password
                .as_deref()
                == Some(expected)
        );
        let (_, request) = env
            .color_work_identity_for_idx_with_crop_scope(idx, &env.thumbnail_auto_crop_scope())
            .unwrap();
        assert!(request.pdf_password.as_deref() == Some(expected));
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
            .pdf_password
            .as_deref()
            == Some("session-a")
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
