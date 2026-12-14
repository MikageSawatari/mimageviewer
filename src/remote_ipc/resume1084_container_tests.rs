// Included in container::tests to reuse the existing PDF/ZIP worker fixtures.
pub(in crate::remote_ipc) fn resume1084_pdf_bytes() -> Vec<u8> {
    minimal_remote_pdf_pages(72, 144, 4)
}

pub(in crate::remote_ipc) fn resume1084_jpeg_bytes() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 12)
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    bytes.into_inner()
}

fn remote1084_settle_meter_list(app: &mut crate::app::App) {
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        app.settle_open_path_classification_for_test();
        app.poll_history_navigation_transition_for_test(&ctx);
        app.finish_direct_navigation_scan_for_test();
        app.poll_zip_enumerate();
        app.poll_pdf_enumerate();
        app.poll_sidecar_restore(&ctx);
        app.poll_book_composition_service_for_test(&ctx);
        app.poll_fs_nav_lock(&ctx);
        if app
            .top_level_grid_view
            .open_path_classification()
            .is_none()
            && app
                .top_level_grid_view
                .history_navigation_transition()
                .is_none()
            && !app.direct_navigation_scan_pending()
            && app.zip_enumerate_pending.is_none()
            && app.pdf_enumerate_pending.is_none()
            && !app.sidecar_restore_active()
            && !app.book_composition.is_pending()
            && !app.book_composition_permission.pending()
            && !app.fs_nav_deferred_reopen_wait_active()
        {
            return;
        }
        assert!(Instant::now() < deadline, "meter book list did not settle");
        std::thread::yield_now();
    }
}

fn remote1084_compare_container_meter(archive: bool, composed: bool) {
    use crate::book_composition::*;
    use crate::book_resume_db::PageIdentity as ResumePageIdentity;
    use crate::grid_item::GridItem;
    let mut app = crate::app::setup_app_for_test();
    app.indexer_init = crate::app::IndexerInit::Unavailable;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
    let root = app
        .tmp
        .path()
        .join(if archive { "meter.zip" } else { "meter.pdf" });
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("png".into());
    if archive {
        let jpeg = resume1084_jpeg_bytes();
        write_remote_ai_test_zip(
            &root,
            &[
                ("child/extra.jpg", jpeg.as_slice()),
                ("excluded.png", b"excluded"),
                ("p0.jpg", jpeg.as_slice()),
                ("p1.jpg", jpeg.as_slice()),
                ("p2.jpg", jpeg.as_slice()),
                ("p3.jpg", jpeg.as_slice()),
            ],
        );
    } else {
        std::fs::write(&root, resume1084_pdf_bytes()).unwrap();
    }
    let _backend = (!archive).then(|| crate::pdf_loader::RemotePdfTestBackend::for_path(&root));
    let scope = if archive {
        crate::book_scope::BookScopeKey::archive(&root, &[]).unwrap()
    } else {
        crate::book_scope::BookScopeKey::document(&root).unwrap()
    };
    let domain = if archive {
        PageDomain::ArchiveLevel {
            prefix: String::new(),
        }
    } else {
        PageDomain::Document
    };
    let page_ref = |page_num| {
        if archive {
            CompositionPageRef::ArchiveEntry {
                entry_name: format!("p{page_num}.jpg"),
            }
        } else {
            CompositionPageRef::PdfPage { page_num }
        }
    };
    let mut composition =
        BookComposition::new(ReadingDirection::Rtl, [2, 1, 3, 0].map(page_ref).to_vec());
    composition.hidden_pages.push(page_ref(1));
    let (service, process) =
        BookCompositionService::spawn_at(app.tmp.path().join("meter-composition"), None).unwrap();
    if composed {
        service
            .save(scope.clone(), domain.clone(), composition.clone())
            .recv()
            .unwrap()
            .status
            .unwrap();
    }
    let session = super::super::session::SessionHandle::new();
    session.install_book_composition_service(Some(service.clone()));
    let mut engine = ContainerEngine::new((*app.settings).clone());
    engine.session = Some(session);
    app.install_book_composition_runtime(service.clone());
    assert!(matches!(
        app.load_folder_or_convert_archive_with_auto_fullscreen(root.clone(), false),
        crate::app::FolderOpenOutcome::Loaded | crate::app::FolderOpenOutcome::Classifying
    ));
    remote1084_settle_meter_list(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&root));
    assert_eq!(
        app.current_book_resume_key(),
        Some(crate::book_resume_key::BookResumeKey::legacy(&root))
    );
    assert_eq!(app.zip_nav.is_some(), archive);
    assert!(app.fullscreen_idx.is_none());
    assert_eq!(app.composed_book_layout().is_some(), composed);
    assert_eq!(app.visible_indices, (0..app.items.len()).collect::<Vec<_>>());
    assert_eq!(app.current_reader_order(), app.visible_indices.as_slice());
    assert!(app.search_filter.is_none());
    let context = RemoteAddress::file(root.to_string_lossy().into_owned());
    let visible_pages = if composed { vec![2, 3, 0] } else { vec![0, 1, 2, 3] };
    let expected_pages = visible_pages
        .iter()
        .copied()
        .map(|page_num| {
            if archive {
                ResumePageIdentity::Archive {
                    container: crate::path_key::normalize_keep_drive(&root),
                    entry_name: format!("p{page_num}.jpg"),
                }
            } else {
                ResumePageIdentity::Document {
                    container: crate::path_key::normalize_keep_drive(&root),
                    page_num: page_num as usize,
                }
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        app.items
            .iter()
            .filter_map(|item| ResumePageIdentity::for_item(item, None))
            .collect::<Vec<_>>(),
        expected_pages
    );
    for (ordinal, page_num) in visible_pages.iter().copied().enumerate() {
        let address = if archive {
            zip_entry_address(&context, &format!("p{page_num}.jpg"))
        } else {
            RemoteAddress {
                path: context.path.clone(),
                subresource: RemoteSubresource::PdfPage { page_number: page_num },
            }
        };
        let index = app
            .items
            .iter()
            .position(|item| match item {
                GridItem::ZipImage { entry_name, .. } => *entry_name == format!("p{page_num}.jpg"),
                GridItem::PdfPage { page_num: actual, .. } => *actual == page_num,
                _ => false,
            })
            .unwrap();
        app.record_book_resume(index);
        let local = app.last_book_resume.as_ref().unwrap();
        let payload = engine
            .qualified_write_payload(RemoteWriteRequest::RecordReadingProgress {
                address,
                context_address: context.clone(),
                page_index: 999,
                page_number: 999,
                page_count: 999,
                record_resume: false,
                record_history: false,
            })
            .unwrap();
        let super::super::session::RemoteWritePayload::ReadingProgress { validated, .. } = payload
        else {
            panic!("progress payload");
        };
        let resume = validated.resume.unwrap();
        let expected =
            crate::book_resume_db::ReadingMeterValue::new(ordinal + 1, visible_pages.len());
        assert_eq!(resume.meter, expected);
        assert_eq!(resume.meter, local.2);
        // Local composed records retain pre-policy source slots, while Remote
        // records its validated materialized column. Identity and meter must
        // agree; the numeric slots have different existing domains.
        assert_eq!(
            resume.key,
            crate::book_resume_key::BookResumeKey::legacy(&root)
        );
        assert_eq!(Some(resume.identity), local.3);
    }
    process.shutdown_and_join();
}

#[test]
fn remote1084_zip_meter_matches_local_with_file_type_exclusions() {
    remote1084_compare_container_meter(true, false);
}

#[test]
fn remote1084_pdf_meter_matches_local_without_temporary_view_state() {
    remote1084_compare_container_meter(false, false);
}

#[test]
fn remote1084_composed_zip_and_pdf_meter_match_local_projection() {
    remote1084_compare_container_meter(true, true);
    remote1084_compare_container_meter(false, true);
}
