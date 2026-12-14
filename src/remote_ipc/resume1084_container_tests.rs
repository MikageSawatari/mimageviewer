// Included in container::tests to reuse the existing PDF/ZIP worker fixtures.
pub(in crate::remote_ipc) fn resume1084_pdf_bytes() -> Vec<u8> {
    minimal_remote_pdf_pages(72, 144, 4)
}

fn remote1084_compare_container_meter(archive: bool, composed: bool) {
    use crate::book_composition::*;
    use crate::grid_item::{GridItem, ThumbnailState};
    let mut app = crate::app::setup_app_for_test();
    let root = app
        .tmp
        .path()
        .join(if archive { "meter.zip" } else { "meter.pdf" });
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("png".into());
    if archive {
        write_remote_ai_test_zip(
            &root,
            &[
                ("child/extra.jpg", b"child"),
                ("excluded.png", b"excluded"),
                ("p0.jpg", b"0"),
                ("p1.jpg", b"1"),
                ("p2.jpg", b"2"),
                ("p3.jpg", b"3"),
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
    let mut items = if archive {
        let enumeration = crate::zip_loader::enumerate_image_entries_detailed(&root).unwrap();
        let tree = Arc::new(
            crate::zip_tree::ZipTree::build(root.clone(), enumeration.entries)
                .project(&app.settings.file_type_visibility),
        );
        let nav = crate::zip_tree::ZipNavState::new(tree);
        let items = nav.materialize_current(crate::settings::SortOrder::FileName).0;
        app.zip_nav = Some(nav);
        items
    } else {
        (0..4)
            .map(|page_num| GridItem::PdfPage {
                pdf_path: root.clone(),
                page_num,
                content_type: None,
            })
            .collect()
    };
    if composed {
        let raw = items
            .iter()
            .enumerate()
            .filter_map(|(raw_index, item)| match item {
                GridItem::ZipImage { entry_name, .. } => Some(CanonicalRawPage {
                    raw_index,
                    page: CompositionPageRef::ArchiveEntry {
                        entry_name: entry_name.clone(),
                    },
                }),
                GridItem::PdfPage { page_num, .. } => Some(CanonicalRawPage {
                    raw_index,
                    page: CompositionPageRef::PdfPage { page_num: *page_num },
                }),
                _ => None,
            })
            .collect::<Vec<_>>();
        let manifest = raw
            .iter()
            .map(|page| ManifestPage {
                page: page.page.clone(),
                availability: ManifestAvailability::Present { item_index: page.raw_index },
            })
            .collect::<Vec<_>>();
        let projection = project_composition(
            scope.clone(),
            &domain,
            service.snapshot().token_for(&scope),
            Some(&composition),
            &raw,
            &manifest,
            items.len(),
        )
        .unwrap();
        items = projection
            .output_to_input
            .iter()
            .map(|index| items[*index].clone())
            .collect();
        let CompositionProjectionOutcome::Composed(layout) = projection.outcome else {
            panic!("expected composed fixture");
        };
        app.install_composition_for_test(layout);
    }
    app.current_folder = Some(root.clone());
    app.image_metas = vec![None; items.len()];
    app.thumbnails = vec![ThumbnailState::Pending; items.len()];
    app.visible_indices = (0..items.len()).collect();
    app.items = items;
    app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
    assert!(app.search_filter.is_none());
    let context = RemoteAddress::file(root.to_string_lossy().into_owned());
    let visible_pages = if composed { vec![2, 3, 0] } else { vec![0, 1, 2, 3] };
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
        assert_eq!(resume.raw_index, local.1);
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
