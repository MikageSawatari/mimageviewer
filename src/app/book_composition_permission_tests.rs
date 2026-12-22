#![cfg(test)]

use super::*;

/// Finish the real worker replies while keeping handler admission deterministic.
fn settle_shuffle_permission(env: &mut App, ctx: &egui::Context) {
    for _ in 0..32 {
        let state = std::mem::take(&mut env.book_composition_permission.open);
        let state = match state {
            OpenPermission::Checking {
                intent,
                mut candidates,
            } => {
                for candidate in &mut candidates {
                    if let OpenCandidateState::Checking(receiver) = &candidate.state {
                        let reply = receiver
                            .recv_timeout(std::time::Duration::from_secs(30))
                            .unwrap();
                        let (sender, receiver) = mpsc::channel();
                        sender.send(reply).unwrap();
                        candidate.state = OpenCandidateState::Checking(receiver);
                    }
                }
                OpenPermission::Checking { intent, candidates }
            }
            OpenPermission::Idle => return,
            state => state,
        };
        env.book_composition_permission.open = state;
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.poll_book_presentation_permission(ctx)
        })
        .drop_without_applying_deltas();
    }
    panic!("Hidden slideshow search failed to terminate after a bounded sequence");
}

#[test]
fn slideshow_hidden_search_uses_stills_in_list_and_proposed_round_and_stops_all_hidden() {
    use crate::grid_item::{GridItem, ThumbnailState};
    use crate::settings::{SlideshowEndAction, SlideshowOrder, SpreadMode};
    for random in [false, true] {
        for all_hidden in [false, true] {
            let mut env = crate::app::tests::phase_c_support::setup_app();
            let pdf = env.tmp.path().join("hidden.pdf");
            std::fs::write(&pdf, b"permission fixture").unwrap();
            env.items = (0..4)
                .map(|page_num| GridItem::PdfPage {
                    pdf_path: pdf.clone(),
                    page_num,
                    content_type: None,
                })
                .collect();
            env.items
                .insert(2, GridItem::Video(env.tmp.path().join("skip.mp4")));
            env.visible_indices = (0..env.items.len()).collect();
            env.image_metas = vec![None; env.items.len()];
            env.thumbnails = vec![ThumbnailState::Pending; env.items.len()];
            env.items_generation += 1;
            env.projection_recipe =
                crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
                    crate::app::book_materialization::ExtractedSurface::Rating,
                );
            env.page_identity_index = std::sync::Arc::new(
                crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                    &env.items,
                    Some(&pdf),
                    env.settings.file_type_visibility.clone(),
                ),
            );
            env.spread_mode = SpreadMode::Single;
            env.fullscreen_idx = Some(0);
            env.selected = Some(0);
            env.settings.slideshow_order = if random {
                SlideshowOrder::Random
            } else {
                SlideshowOrder::List
            };
            env.settings.slideshow_end_action = SlideshowEndAction::LoopFolder;
            env.begin_slideshow_playback();
            let round = random.then(|| env.next_slideshow_round().unwrap());
            let order = round
                .map(|r| env.slideshow_order_for_round(r))
                .unwrap_or_else(|| env.get_still_image_indices().as_ref().clone());
            let hidden_target = if random { order[0] } else { order[1] };
            let survivor = order
                .iter()
                .copied()
                .find(|idx| *idx != hidden_target && *idx != 0)
                .unwrap();
            // Hide every page except the expected real destination. This also
            // makes the all-Hidden case cross the ordinary LoopFolder boundary.
            let pages: Vec<_> = (0..4)
                .map(crate::book_composition::fixtures::document_page)
                .collect();
            let mut record = BookComposition::new(ReadingDirection::Ltr, pages.clone());
            record.hidden_pages = env
                .items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| {
                    if let GridItem::PdfPage { page_num, .. } = item {
                        (all_hidden || idx != survivor).then(|| pages[*page_num as usize].clone())
                    } else {
                        None
                    }
                })
                .collect();
            let (service, owner) =
                BookCompositionService::spawn_at(env.tmp.path().join("hidden-data"), None).unwrap();
            service
                .save(
                    crate::book_scope::BookScopeKey::document(&pdf).unwrap(),
                    PageDomain::Document,
                    record,
                )
                .recv()
                .unwrap()
                .status
                .unwrap();
            env.install_book_composition_runtime(service);
            let ctx = egui::Context::default();
            crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                if random {
                    env.complete_book_slideshow_target(
                        ctx,
                        hidden_target,
                        None,
                        BookTargetPurpose::FirstInBook(round),
                    );
                } else {
                    env.advance_slideshow(ctx, 0);
                }
            })
            .drop_without_applying_deltas();
            settle_shuffle_permission(&mut env, &ctx);
            assert_ne!(
                env.fullscreen_idx,
                Some(2),
                "automatic navigation must never open the movie"
            );
            if all_hidden {
                assert!(!env.slideshow_playing);
                assert_eq!(
                    env.fullscreen_idx,
                    Some(0),
                    "end handling preserves fullscreen"
                );
            } else {
                assert_eq!(env.fullscreen_idx, Some(survivor));
                assert!(env.slideshow_playing);
                if let Some(round) = round {
                    assert_eq!(env.slideshow_shuffle.as_ref().unwrap().seed, round.seed);
                }
            }
            owner.shutdown_and_join();
        }
    }
}

#[test]
fn composition1669_extracted_absence_is_rechecked_after_sibling_save_and_remove() {
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let root = env.tmp.path().join("extracted.zip");
    let tree = std::sync::Arc::new(crate::zip_tree::ZipTree::build(
        root.clone(),
        vec![crate::zip_loader::ZipImageEntry {
            entry_name: "chapter/a.jpg".into(),
            uncompressed_size: 0,
            mtime: 0,
            container_ancestry: vec![],
        }],
    ));
    env.items = vec![crate::grid_item::GridItem::ZipImage {
        zip_path: root.clone(),
        entry_name: "chapter/a.jpg".into(),
    }];
    env.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    env.image_metas = vec![None];
    env.visible_indices = vec![0];
    env.items_generation += 1;
    env.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree));
    env.current_folder = None;
    env.fullscreen_idx = None;
    env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
        crate::app::book_materialization::ExtractedSurface::Rating,
    );
    let scope = crate::book_scope::BookScopeKey::archive(&root, &["chapter".into()]).unwrap();
    let domain = PageDomain::ArchiveLevel {
        prefix: "chapter".into(),
    };
    let (service, owner) =
        BookCompositionService::spawn_at(env.tmp.path().join("data"), None).unwrap();
    service
        .prepare(scope.clone(), domain.clone())
        .recv()
        .unwrap()
        .status
        .unwrap();
    env.install_book_composition_runtime(service.clone());
    env.bind_book_presentation_demand();
    let intent = OpenIntent {
        context_id: env.spread_shift_context_id().serial(),
        items_generation: env.items_generation,
        idx: 0,
        history_trigger: HistoryTrigger::UserChosen,
        materialization: FsOpenMaterialization::Eager,
        contract: FsPageLoadContract::Sequential,
        landing: None,
        purpose: BookTargetPurpose::Explicit,
        route: BookTargetRoute::FullscreenOpen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            metadata_boundary: FsMetadataBoundary::Manual,
            resume_notice: None,
        },
        navigation_origin: Vec::new(),
    };
    let candidates = env
        .qualify_book_unit_from_current_projection(&intent, &[occurrence(0)])
        .unwrap();
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.is_current(&service.snapshot()) && candidate.is_allowed())
    );
    // A separate service handle models the other context's publication. A Ready
    // continuation has not presented anything and must reject its stale receipt.
    let sibling = service.clone();
    let page = CompositionPageRef::ArchiveEntry {
        entry_name: "chapter/a.jpg".into(),
    };
    let mut record = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
    record.hidden_pages.push(page);
    sibling
        .save(scope.clone(), domain.clone(), record)
        .recv()
        .unwrap()
        .status
        .unwrap();
    assert!(
        candidates
            .iter()
            .all(|candidate| !candidate.is_current(&service.snapshot()))
    );
    env.book_composition_permission.open = OpenPermission::Ready {
        intent: intent.clone(),
        candidates,
    };
    assert!(env.defer_book_composition_fullscreen_open(
        0,
        HistoryTrigger::UserChosen,
        FsOpenMaterialization::Eager,
        FsPageLoadContract::Sequential,
        BookTargetPurpose::Explicit
    ));
    service
        .prepare(scope.clone(), domain.clone())
        .recv()
        .unwrap()
        .status
        .unwrap();
    env.poll_book_presentation_permission(&egui::Context::default());
    assert!(env.fullscreen_idx.is_none());
    assert_ne!(
        env.book_presentation_current(&[occurrence(0)]),
        PresentationDecision::Allowed(vec![true])
    );
    sibling
        .remove(scope, domain)
        .recv()
        .unwrap()
        .status
        .unwrap();
    let candidates = env
        .qualify_book_unit_from_current_projection(&intent, &[occurrence(0)])
        .unwrap();
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.is_current(&service.snapshot()) && candidate.is_allowed())
    );
    owner.shutdown_and_join();
}

#[test]
fn permission_free_target_only_resolves_missing_occurrences() {
    use crate::app::book_composition_runtime::{BookCompositionSource, ViewerBookComposition};
    let mut env = crate::app::setup_app_for_test();
    let (service, owner) =
        BookCompositionService::spawn_at(env.tmp.path().join("target-permission"), None).unwrap();
    env.install_book_composition_runtime(service);
    let pdf = env.tmp.path().join("book.pdf");
    env.items = vec![
        crate::grid_item::GridItem::Image(env.tmp.path().join("page.png")),
        crate::grid_item::GridItem::ZipImage {
            zip_path: env.tmp.path().join("book.zip"),
            entry_name: "page.png".into(),
        },
        crate::grid_item::GridItem::PdfPage {
            pdf_path: pdf.clone(),
            page_num: 0,
            content_type: None,
        },
    ];
    let image = occurrence(0);
    for idx in [1, 2] {
        assert!(env.presentation_candidate(idx).is_some());
        assert_eq!(
            env.book_presentation_target_allowed(&[occurrence(idx)]),
            PresentationDecision::Checking,
            "unregistered ZIP/PDF pages still need permission"
        );
    }
    assert_eq!(
        env.book_presentation_target_allowed(&[image]),
        PresentationDecision::Allowed(vec![true])
    );
    assert_eq!(
        env.book_presentation_allowed(&[image]),
        PresentationDecision::Checking
    );
    assert!(
        env.book_presentation_demand_snapshot().is_empty(),
        "target query is pure"
    );
    env.book_composition_permission
        .occurrences
        .insert(image, OccurrencePermission::Complete(hidden()));
    assert_eq!(
        env.book_presentation_target_allowed(&[image]),
        PresentationDecision::Hidden
    );
    let candidate = env.presentation_candidate(2).unwrap();
    env.bind_book_presentation_demand();
    let correlation = env
        .book_composition_permission
        .correlation(image, &candidate);
    let (_held, receiver) = mpsc::channel();
    env.book_composition_permission.occurrences.insert(
        image,
        OccurrencePermission::Checking {
            correlation,
            candidate,
            receiver,
        },
    );
    assert_eq!(
        env.book_presentation_target_allowed(&[image]),
        PresentationDecision::Checking
    );
    env.book_composition_permission.occurrences.insert(
        image,
        OccurrencePermission::Complete(CandidatePermission::Allowed(None)),
    );
    assert_eq!(
        env.book_presentation_target_allowed(&[image]),
        PresentationDecision::Allowed(vec![true])
    );
    env.book_composition_permission.occurrences.clear();

    let scope = crate::book_scope::BookScopeKey::document(&pdf).unwrap();
    env.current_folder = Some(pdf.clone());
    env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::Book(
        crate::app::book_materialization::BookScope::Document(pdf),
    );
    let (_hold_projection, receiver) = mpsc::channel();
    env.book_composition = ViewerBookComposition::Preparing {
        scope: scope.clone(),
        receiver,
        origin: Default::default(),
    };
    assert_eq!(
        env.book_presentation_target_allowed(&[image]),
        PresentationDecision::Checking
    );
    env.book_composition = ViewerBookComposition::Blocked {
        scope: scope.clone(),
        token: CompositionToken {
            service_epoch: 1,
            publication_sequence: 1,
        },
        error: "unreadable test".into(),
    };
    assert_eq!(
        env.pairing_edit_availability(),
        crate::spread_shift::PairingEditAvailability::Unreadable
    );
    assert_eq!(
        env.book_presentation_target_allowed(&[image]),
        PresentationDecision::Checking
    );
    env.book_composition = ViewerBookComposition::Ignored {
        scope,
        _source: BookCompositionSource::Unavailable,
        generation: env.items_generation,
    };
    assert!(env.presentation_candidate(2).is_none());
    assert_eq!(
        env.book_presentation_target_allowed(&[occurrence(2)]),
        PresentationDecision::Allowed(vec![true])
    );
    assert_eq!(
        env.book_presentation_allowed(&[occurrence(2)]),
        PresentationDecision::Checking
    );
    env.retain_book_presentation_demand(&[occurrence(2)]);
    assert_eq!(
        env.book_presentation_current(&[occurrence(2)]),
        PresentationDecision::Allowed(vec![true])
    );
    owner.shutdown_and_join();
}

#[test]
fn book_structure_waits_for_open_permission_but_not_passive_display_reads_or_adopted_episode() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    let admit = |app: &mut App| {
        app.request_book_structural_op(
            &ctx,
            "permission-admission-test",
            crate::books::BookOpIntent::SourceMutation,
            super::super::book_structural_op::Completion::Manager,
            || Err("test terminal".into()),
        )
    };
    let candidate = CandidatePage {
        identity: crate::book_resume_db::PageIdentity::Document {
            container: "C:/book.pdf".into(),
            page_num: 0,
        },
        physical_archive: None,
        raw_tree: None,
    };
    let context_id = app.spread_shift_context_id().serial();
    let items_generation = app.items_generation;
    app.book_composition_permission
        .bind(context_id, items_generation);
    let correlation = app
        .book_composition_permission
        .correlation(occurrence(0), &candidate);
    let (_tx, rx) = mpsc::channel();
    app.book_composition_permission.occurrences.insert(
        occurrence(0),
        OccurrencePermission::Checking {
            correlation,
            candidate,
            receiver: rx,
        },
    );
    assert!(app.book_composition_permission.pending());
    assert!(
        admit(&mut app),
        "passive reads do not own an unadopted open"
    );
    app.book_structural_op = None;
    let intent = OpenIntent {
        context_id: app.spread_shift_context_id().serial(),
        items_generation: app.items_generation,
        idx: 0,
        history_trigger: HistoryTrigger::UserChosen,
        materialization: FsOpenMaterialization::Eager,
        contract: FsPageLoadContract::Sequential,
        landing: None,
        purpose: BookTargetPurpose::Explicit,
        route: BookTargetRoute::FullscreenOpen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            metadata_boundary: FsMetadataBoundary::Manual,
            resume_notice: None,
        },
        navigation_origin: Vec::new(),
    };
    app.book_composition_permission.open = OpenPermission::Checking {
        intent: intent.clone(),
        candidates: Vec::new(),
    };
    assert!(!admit(&mut app));
    assert!(matches!(
        app.book_composition_permission.open,
        OpenPermission::Checking { .. }
    ));
    app.book_composition_permission.open = OpenPermission::Ready {
        intent: intent.clone(),
        candidates: Vec::new(),
    };
    assert!(!admit(&mut app), "buffered replies still require adoption");
    assert!(matches!(
        app.book_composition_permission.open,
        OpenPermission::Ready { .. }
    ));
    app.book_composition_permission.open = OpenPermission::Resuming {
        intent,
        candidates: Vec::new(),
    };
    assert!(
        admit(&mut app),
        "an adopted navigation episode may retain its proof"
    );
}

#[test]
fn d3_permission_direct_landing_adopts_before_its_first_lookup() {
    let ctx = egui::Context::default();
    let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
        &ctx,
        crate::settings::SpreadMode::Single,
    );
    let intent = OpenIntent {
        context_id: app.spread_shift_context_id().serial(),
        items_generation: app.items_generation,
        idx: 1,
        history_trigger: HistoryTrigger::UserChosen,
        materialization: FsOpenMaterialization::Eager,
        contract: FsPageLoadContract::Sequential,
        landing: None,
        purpose: BookTargetPurpose::Next,
        route: BookTargetRoute::FullscreenNavigation { slice: None },
        navigation_origin: Vec::new(),
    };
    app.book_composition_permission.open = OpenPermission::Resuming {
        intent: intent.clone(),
        candidates: Vec::new(),
    };
    let key = crate::app::final_prepare_tests::queued_final(&mut app, 1);
    crate::app::final_prepare_tests::expect_adopted_before_lookup(key, || {
        app.resume_qualified_book_target(&ctx, &intent)
    });
    assert_eq!(app.fullscreen_idx, Some(1));
}

#[test]
fn deferred_projection_wait_is_retired_by_close_source_replacement_and_fork() {
    for close in ["replace", "manual", "rating"] {
        let mut env = crate::app::setup_app_for_test();
        let scope = crate::book_scope::BookScopeKey::document("C:/waiting.pdf").unwrap();
        let (_deliver, receiver) = mpsc::channel();
        env.book_composition =
            super::super::book_composition_runtime::ViewerBookComposition::Preparing {
                scope: scope.clone(),
                receiver,
                origin: Default::default(),
            };
        let deferred = DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: super::super::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
            position: (false).into(),
            from_explicit_open: true,
            preserve_after_password_prompt: true,
        };
        env.defer_book_projection_open(deferred.clone());
        assert!(env.book_deferred_open_wait_active());
        let fork = env.book_composition_permission.clone();
        assert!(!fork.pending(), "a fork cannot inherit an unfinished open");

        // The separately owned sibling may be waiting for the same book, but
        // closing or replacing this source must not consume its continuation.
        let mut sibling = ViewerPresentationPermission::default();
        sibling.open = OpenPermission::AwaitingProjection {
            context_id: 999,
            items_generation: 42,
            scope,
            deferred,
        };
        match close {
            "manual" => env.close_fullscreen(),
            "rating" => env.close_fullscreen_for_rating_membership(),
            _ => env.cancel_pending_folder_nav(),
        }
        assert!(!env.book_deferred_open_wait_active());
        assert!(matches!(
            &env.book_composition_permission.open,
            OpenPermission::Idle
        ));
        assert!(matches!(
            &sibling.open,
            OpenPermission::AwaitingProjection {
                context_id: 999,
                items_generation: 42,
                ..
            }
        ));
        assert!(sibling.pending());
    }
}

#[test]
fn deferred_projection_carry_requires_original_context_generation_and_scope() {
    for changed in ["none", "context", "generation", "scope"] {
        let mut env = crate::app::setup_app_for_test();
        let scope = crate::book_scope::BookScopeKey::document("C:/waiting.pdf").unwrap();
        let context_id = env.spread_shift_context_id().serial();
        let old_generation = env.items_generation;
        let deferred = DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: super::super::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
            position: (false).into(),
            from_explicit_open: true,
            preserve_after_password_prompt: true,
        };
        env.book_composition_permission.open = OpenPermission::AwaitingProjection {
            context_id: if changed == "context" {
                context_id + 1
            } else {
                context_id
            },
            items_generation: if changed == "generation" {
                old_generation + 1
            } else {
                old_generation
            },
            scope: if changed == "scope" {
                crate::book_scope::BookScopeKey::document("C:/sibling.pdf").unwrap()
            } else {
                scope.clone()
            },
            deferred,
        };
        env.items_generation += 1;
        let new_generation = env.items_generation;
        env.retire_book_permission_after_projection(&scope, old_generation, new_generation);
        assert_eq!(env.book_deferred_open_wait_active(), changed == "none");
        if changed == "none" {
            assert!(matches!(&env.book_composition_permission.open,
                OpenPermission::AwaitingProjection { items_generation, .. }
                    if *items_generation == new_generation
            ));
        } else {
            assert!(matches!(
                &env.book_composition_permission.open,
                OpenPermission::Idle
            ));
        }
    }
}

fn occurrence(idx: usize) -> PresentationOccurrence {
    PresentationOccurrence {
        item_index: idx,
        navigation_anchor: 0,
        role: PresentationRole::Navigation,
        slice: PresentationSlice::Full,
        slot: if idx == 0 {
            PresentationSlot::Left
        } else {
            PresentationSlot::Right
        },
    }
}

#[test]
fn fullscreen_open_captures_rating_metadata_boundary_in_composition_continuation() {
    for boundary in [
        FsMetadataBoundary::Manual,
        FsMetadataBoundary::RatingMembership,
    ] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let root = env.tmp.path().join("metadata-boundary.pdf");
        env.items = vec![crate::grid_item::GridItem::PdfPage {
            pdf_path: root,
            page_num: 0,
            content_type: None,
        }];
        env.visible_indices = vec![0];
        env.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        env.image_metas = vec![None];
        let data = env.tmp.path().join("permission");
        // Exercise the queued continuation before startup; initialized absence
        // correctly takes the §1.669 synchronous permission shortcut instead.
        let startup_lease = crate::book_composition::maintenance_at(&data).unwrap();
        let (service, process) = BookCompositionService::spawn_at(data, None).unwrap();
        env.install_book_composition_runtime(service);
        assert!(
            env.defer_book_composition_fullscreen_open_with_metadata_boundary(
                0,
                HistoryTrigger::UserChosen,
                FsOpenMaterialization::Eager,
                FsPageLoadContract::Sequential,
                BookTargetPurpose::Explicit,
                boundary
            )
        );
        let OpenPermission::Checking { intent, .. } = &env.book_composition_permission.open else {
            panic!("open must carry its own qualified continuation");
        };
        assert_eq!(
            intent.route,
            BookTargetRoute::FullscreenOpen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                metadata_boundary: boundary,
                resume_notice: None
            }
        );
        assert_eq!(
            intent.clone().route,
            BookTargetRoute::FullscreenOpen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                metadata_boundary: boundary,
                resume_notice: None
            }
        );
        assert_eq!(env.fullscreen_idx, None);
        drop(startup_lease);
        process.shutdown_and_join();
    }
}

#[test]
fn resume_notice_survives_permission_recheck_and_open_feedback() {
    use crate::app::file_type_resume::PositionResolution;
    for resolution in [
        PositionResolution::HiddenIdentity,
        PositionResolution::LegacyWithExclusions,
    ] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let root = env.tmp.path().join("notice-permission.pdf");
        env.items = vec![crate::grid_item::GridItem::PdfPage {
            pdf_path: root.clone(),
            page_num: 0,
            content_type: None,
        }];
        env.current_folder = None;
        env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::OrdinaryList;
        env.visible_indices = vec![0];
        env.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        env.image_metas = vec![None];
        env.settings.detached_viewer_open_images_in_window = false;
        env.adjustment_page_params
            .insert(0, crate::adjustment::AdjustParams::default());
        let (service, process) =
            BookCompositionService::spawn_at(env.tmp.path().join("notice-permission-data"), None)
                .unwrap();
        service
            .save(
                crate::book_scope::BookScopeKey::document(&root).unwrap(),
                PageDomain::Document,
                BookComposition::new(
                    ReadingDirection::Ltr,
                    vec![CompositionPageRef::PdfPage { page_num: 0 }],
                ),
            )
            .recv()
            .unwrap()
            .status
            .unwrap();
        env.install_book_composition_runtime(service);
        let notice = BookResumeNotice {
            label: crate::book_resume_key::BookResumeKey::legacy(&(root)).display_label(),
            resolution,
        };
        env.open_fullscreen_with_resume_notice(0, HistoryTrigger::UserChosen, Some(notice.clone()));
        let OpenPermission::Checking { intent, candidates } =
            std::mem::take(&mut env.book_composition_permission.open)
        else {
            panic!("saved composition requires asynchronous permission");
        };
        assert!(env.fs_feedback_toast.is_none());
        // Re-enter the common callback while its proof still needs requalification. The
        // retained request owns the notice even when the callback supplies no new notice.
        env.book_composition_permission.open = OpenPermission::Resuming { intent, candidates };
        env.open_fullscreen(0, HistoryTrigger::UserChosen);
        let OpenPermission::Checking { intent, .. } = &env.book_composition_permission.open else {
            panic!("permission must be rechecked");
        };
        assert!(
            matches!(&intent.route, BookTargetRoute::FullscreenOpen { resume_notice: Some(retained), .. } if retained == &notice)
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while env.fullscreen_idx.is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "permission did not finish"
            );
            env.poll_book_presentation_permission(&egui::Context::default());
            std::thread::yield_now();
        }
        assert_eq!(env.fullscreen_idx, Some(0));
        assert!(
            env.fs_feedback_toast
                .as_ref()
                .is_some_and(|toast| toast.0.contains(
                    if resolution == PositionResolution::HiddenIdentity {
                        "非表示"
                    } else {
                        "絞り込み"
                    }
                )),
            "final toast: {:?}",
            env.fs_feedback_toast
        );
        process.shutdown_and_join();
    }
}

#[cfg(windows)]
#[test]
fn realmachine50_composition_main_open_recheck_parks_previous_owner() {
    realmachine50_composition_open_recheck(false, false, None);
}

#[cfg(windows)]
#[test]
fn realmachine50_composition_hidden_main_target_does_not_handoff_previous_owner() {
    realmachine50_composition_open_recheck(false, true, None);
}

#[cfg(windows)]
#[test]
fn realmachine50_composition_context_continuation_recheck_keeps_its_window_owner() {
    realmachine50_composition_open_recheck(true, false, None);
}

#[cfg(windows)]
fn realmachine50_composition_open_recheck(
    continuation: bool,
    hidden_target: bool,
    explicit_request: Option<crate::app::ViewerOpenRequest>,
) {
    use crate::app::{
        DetachedSource, DetachedWindowState, StartupOpenPathOwner, ViewerOpenAdoption,
    };
    use crate::fs_exclusive_view::FsExclusiveView;
    let _input = crate::key_input::lock_test_input();
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let ctx = egui::Context::default();
    env.active_quick_folder_slot = None;
    env.settings.detached_viewer_enabled = true;
    env.settings.detached_viewer_open_images_in_window = true;
    env.settings.page_turn_animation_enabled = false;
    let main = env.viewer_context_main();
    let old_window = 89_052;
    let old = env.build_active_context_for_test(Some(old_window), DetachedSource::Image, |owner| {
        crate::app::depth_view_tests::install_pages(owner, &ctx);
        owner.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
        owner.detached_viewer_independent_active = true;
        if !continuation {
            crate::app::depth_view_tests::install_ready_depth_for_export(owner);
        }
    });
    let previous_depth = env
        .with_viewer_context(old, |owner| {
            owner.mark_active_detached_viewport_rendered(&ctx);
            match &owner.fs_exclusive_view {
                FsExclusiveView::Depth(depth) => Some(depth.ready().unwrap().resource_id),
                _ => None,
            }
        })
        .unwrap();
    let old_before = env
        .with_viewer_context(old, |owner| (owner.items.clone(), owner.items_generation))
        .unwrap();
    let main_before = env
        .with_viewer_context(main, |owner| {
            (
                owner.items.clone(),
                owner.items_generation,
                owner.fullscreen_idx,
            )
        })
        .unwrap();
    let root = env.tmp.path().join("realmachine50-permission.pdf");
    let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
    let page = CompositionPageRef::PdfPage { page_num: 0 };
    let (service, process) = BookCompositionService::spawn_at(
        env.tmp.path().join("realmachine50-permission-data"),
        None,
    )
    .unwrap();
    service
        .save(
            scope.clone(),
            PageDomain::Document,
            BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]),
        )
        .recv()
        .unwrap()
        .status
        .unwrap();
    env.install_book_composition_runtime(service.clone());
    let typed_owner = if continuation {
        StartupOpenPathOwner::Bookmark(crate::bookmark_browser::BookmarkOpenRequestOwner {
            request_id: crate::bookmark_browser::BookmarkOpenRequestId(50_304),
            target: crate::bookmark_browser::BookmarkViewReturnTarget::Book(root.clone()),
            detached_lease: Some(crate::app::DetachedSessionLease {
                window_id: old_window,
            }),
        })
    } else {
        StartupOpenPathOwner::Activation(
            explicit_request.unwrap_or_else(crate::app::ViewerOpenRequest::preferences),
        )
    };
    let adoption = typed_owner.viewer_open_adoption();
    let adoption = if explicit_request.is_some() {
        adoption.explicit_file()
    } else {
        adoption
    };
    assert_eq!(adoption.is_main_new(), !continuation);
    if let StartupOpenPathOwner::Activation(request) = typed_owner {
        assert_eq!(adoption.request(), Some(request));
    } else {
        assert_eq!(adoption, ViewerOpenAdoption::ContextContinuation);
    }
    let target_owner = if continuation { old } else { main };
    let notice = crate::app::BookResumeNotice {
        label: crate::book_resume_key::BookResumeKey::legacy(&root).display_label(),
        resolution: crate::app::file_type_resume::PositionResolution::LegacyWithExclusions,
    };
    env.with_viewer_context(target_owner, |owner| {
        owner.items = vec![crate::grid_item::GridItem::PdfPage {
            pdf_path: root.clone(),
            page_num: 0,
            content_type: None,
        }];
        owner.current_folder = None;
        owner.projection_recipe = crate::app::book_materialization::ProjectionRecipe::OrdinaryList;
        owner.visible_indices = vec![0];
        owner.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        owner.image_metas = vec![None];
        owner.fullscreen_idx = None;
        owner
            .adjustment_page_params
            .insert(0, crate::adjustment::AdjustParams::default());
        owner.open_fullscreen_with_metadata_boundary_and_adoption(
            0,
            HistoryTrigger::UserChosen,
            FsOpenMaterialization::Eager,
            FsPageLoadContract::Sequential,
            None,
            FsMetadataBoundary::RatingMembership,
            Some(notice.clone()),
            adoption,
        );
    })
    .unwrap();
    assert_eq!(env.active_viewer_context_id(), Some(old));
    assert!(
        env.detached_image_windows.is_empty(),
        "permission wait precedes handoff"
    );
    let (intent, candidates) = env
        .with_viewer_context(target_owner, |owner| {
            let OpenPermission::Checking { intent, candidates } =
                std::mem::take(&mut owner.book_composition_permission.open)
            else {
                panic!("the real common open must defer for composition permission");
            };
            (intent, candidates)
        })
        .unwrap();
    let expected_route = BookTargetRoute::FullscreenOpen {
        metadata_boundary: FsMetadataBoundary::RatingMembership,
        resume_notice: Some(notice.clone()),
        viewer_adoption: adoption,
    };
    assert_eq!(intent.route, expected_route);
    if let Some(request) = explicit_request {
        assert_eq!(adoption.request(), Some(request));
        // Put the same owner back temporarily to check its context/generation/identity
        // qualification without creating another presentation reservation.
        env.with_viewer_context(target_owner, |owner| {
            owner.book_composition_permission.open = OpenPermission::Checking {
                intent: intent.clone(),
                candidates: Vec::new(),
            };
            assert_eq!(owner.composition_explicit_open_selection(), None);
        })
        .unwrap();
    }

    // Advance the real service revision before its callback rechecks the open.
    // The callback supplies ordinary defaults; the accepted request retains
    // its metadata, notice and viewer owner through the renewed qualification.
    let mut revised = BookComposition::new(ReadingDirection::Rtl, vec![page.clone()]);
    if hidden_target {
        revised.hidden_pages.push(page);
    }
    service
        .save(scope, PageDomain::Document, revised)
        .recv()
        .unwrap()
        .status
        .unwrap();
    env.with_viewer_context(target_owner, |owner| {
        owner.book_composition_permission.open = OpenPermission::Resuming { intent, candidates };
        owner.open_fullscreen(0, HistoryTrigger::UserChosen);
        let OpenPermission::Checking { intent, .. } = &owner.book_composition_permission.open
        else {
            panic!("callback must requalify against the changed service revision");
        };
        assert_eq!(intent.route, expected_route);
        if explicit_request.is_some() {
            assert_eq!(owner.composition_explicit_open_selection(), Some(0));
            owner.items_generation += 1;
            assert_eq!(owner.composition_explicit_open_selection(), None);
            owner.items_generation -= 1;
            let original = owner.items[0].clone();
            owner.items[0] = crate::grid_item::GridItem::Image(root.join("wrong.png"));
            assert_eq!(owner.composition_explicit_open_selection(), None);
            owner.items[0] = original;
            assert_eq!(owner.composition_explicit_open_selection(), Some(0));
        }
        assert!(owner.fullscreen_idx.is_none());
    })
    .unwrap();
    assert_eq!(env.active_viewer_context_id(), Some(old));
    assert!(
        env.detached_image_windows.is_empty(),
        "requalification still precedes handoff"
    );
    if let Some(resource) = previous_depth {
        env.with_viewer_context(old, |owner| {
            let FsExclusiveView::Depth(depth) = &owner.fs_exclusive_view else {
                panic!("pending permission must preserve the live Depth owner");
            };
            assert_eq!(depth.ready().unwrap().resource_id, resource);
        })
        .unwrap();
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let finished = env
            .with_viewer_context(target_owner, |owner| {
                owner.poll_book_presentation_permission(&ctx);
                matches!(owner.book_composition_permission.open, OpenPermission::Idle)
                    && (hidden_target || owner.fullscreen_idx == Some(0))
            })
            .unwrap();
        if finished {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "composition open did not reach its terminal"
        );
        std::thread::yield_now();
    }
    if hidden_target {
        assert_eq!(env.active_viewer_context_id(), Some(old));
        assert_eq!(env.active_detached_window_id(), Some(old_window));
        assert_eq!(env.viewer_context_window(old), Some(old_window));
        assert!(env.detached_image_windows.is_empty());
        env.with_viewer_context(old, |owner| {
            let FsExclusiveView::Depth(depth) = &owner.fs_exclusive_view else {
                panic!("hidden target must not retire the old Depth owner");
            };
            assert_eq!(Some(depth.ready().unwrap().resource_id), previous_depth);
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert_eq!(owner.items, old_before.0);
            assert_eq!(owner.items_generation, old_before.1);
        })
        .unwrap();
        env.with_viewer_context(main, |owner| assert!(owner.fullscreen_idx.is_none()))
            .unwrap();
    } else if continuation {
        assert_eq!(env.active_viewer_context_id(), Some(old));
        assert_eq!(env.active_detached_window_id(), Some(old_window));
        assert_eq!(env.viewer_context_window(old), Some(old_window));
        assert!(
            env.detached_image_windows.is_empty(),
            "the continuation cannot park itself"
        );
        env.with_window_viewer_context(old_window, |owner| {
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert!(
                matches!(&owner.items[0], crate::grid_item::GridItem::PdfPage { pdf_path, .. }
                if pdf_path == &root)
            );
        })
        .unwrap();
        env.with_viewer_context(main, |owner| {
            assert_eq!(owner.items, main_before.0);
            assert_eq!(owner.items_generation, main_before.1);
            assert_eq!(owner.fullscreen_idx, main_before.2);
        })
        .unwrap();
    } else {
        assert_ne!(env.active_viewer_context_id(), Some(old));
        assert_eq!(
            env.detached_window_state(old_window),
            Some(DetachedWindowState::Parked)
        );
        assert_eq!(
            env.detached_image_windows
                .iter()
                .filter(|window| window.id == old_window)
                .count(),
            1
        );
        env.with_viewer_context(old, |owner| assert!(!owner.fs_exclusive_view.is_depth()))
            .unwrap();
        env.with_viewer_context(main, |owner| assert_eq!(owner.fullscreen_idx, Some(0)))
            .unwrap();
    }
    process.shutdown_and_join();
}

#[test]
fn resume_notice_is_discarded_with_cancelled_or_hidden_permission_target() {
    for cancel in [false, true] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let root = env.tmp.path().join("notice-refused.pdf");
        env.items = vec![crate::grid_item::GridItem::PdfPage {
            pdf_path: root.clone(),
            page_num: 0,
            content_type: None,
        }];
        env.current_folder = None;
        env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::OrdinaryList;
        env.visible_indices = vec![0];
        env.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        env.image_metas = vec![None];
        let (service, process) =
            BookCompositionService::spawn_at(env.tmp.path().join("notice-refused-data"), None)
                .unwrap();
        let page = CompositionPageRef::PdfPage { page_num: 0 };
        let mut record = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
        record.hidden_pages.push(page);
        service
            .save(
                crate::book_scope::BookScopeKey::document(&root).unwrap(),
                PageDomain::Document,
                record,
            )
            .recv()
            .unwrap()
            .status
            .unwrap();
        env.install_book_composition_runtime(service);
        env.open_fullscreen_with_resume_notice(
            0,
            HistoryTrigger::UserChosen,
            Some(BookResumeNotice {
                label: crate::book_resume_key::BookResumeKey::legacy(&(root)).display_label(),
                resolution: crate::app::file_type_resume::PositionResolution::LegacyWithExclusions,
            }),
        );
        assert!(matches!(
            env.book_composition_permission.open,
            OpenPermission::Checking { .. }
        ));
        if cancel {
            env.cancel_pending_folder_nav();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !matches!(env.book_composition_permission.open, OpenPermission::Idle) {
            assert!(
                std::time::Instant::now() < deadline,
                "permission did not terminate"
            );
            env.poll_book_presentation_permission(&egui::Context::default());
            std::thread::yield_now();
        }
        assert_eq!(env.fullscreen_idx, None);
        assert!(
            !env.fs_feedback_toast
                .as_ref()
                .is_some_and(|toast| toast.0.contains("絞り込み"))
        );
        process.shutdown_and_join();
    }
}

#[cfg(windows)]
#[test]
fn resume_notice_follows_materialized_open_into_its_detached_context() {
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let folder = env.tmp.path().join("notice-detached");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(
        folder.join("001.jpg"),
        b"fixture: no image decoding required",
    )
    .unwrap();
    env.load_folder_and_finish_for_test(folder.clone());
    env.finish_page_identity_preparation_for_test();
    env.settings.detached_viewer_open_images_in_window = true;
    env.fs_open_intent_from_grid = true.into();
    env.adjustment_page_params
        .insert(0, crate::adjustment::AdjustParams::default());
    env.open_fullscreen_with_resume_notice(
        0,
        HistoryTrigger::UserChosen,
        Some(BookResumeNotice {
            label: crate::book_resume_key::BookResumeKey::legacy(&(folder.clone())).display_label(),
            resolution: crate::app::file_type_resume::PositionResolution::LegacyWithExclusions,
        }),
    );
    assert_eq!(env.fullscreen_idx, None, "main retains its grid");
    env.with_active_viewer_context(|child| {
        assert_eq!(child.fullscreen_idx, Some(0));
        assert_eq!(child.current_folder.as_deref(), Some(folder.as_path()));
    })
    .expect("materialized open forks the detached context");
    assert!(
        env.fs_feedback_toast
            .as_ref()
            .is_some_and(|toast| toast.0.contains("絞り込み")),
        "final toast: {:?}",
        env.fs_feedback_toast
    );
}

fn hidden() -> CandidatePermission {
    CandidatePermission::Hidden(ScopePermissionToken {
        scope: crate::book_scope::BookScopeKey::document("C:/book.pdf").unwrap(),
        token: CompositionToken {
            service_epoch: 1,
            publication_sequence: 1,
        },
    })
}

fn assert_image_presentation_does_not_qualify(app: &mut crate::app::App) {
    let sequence = app.book_composition_permission.sequence;
    assert!(app.presentation_candidate(0).is_none());
    let demand = [occurrence(0)];
    assert_eq!(
        app.book_presentation_target_allowed(&demand),
        PresentationDecision::Allowed(vec![true]),
        "a saved ImageFolder row does not create an image presentation permission"
    );
    app.retain_book_presentation_demand(&demand);
    assert!(matches!(
        app.book_composition_permission.occurrences.get(&demand[0]),
        Some(OccurrencePermission::Complete(
            CandidatePermission::Allowed(None)
        ))
    ));
    assert_eq!(
        app.book_presentation_current(&demand),
        PresentationDecision::Allowed(vec![true])
    );
    assert!(!app.defer_book_composition_fullscreen_open(
        0,
        HistoryTrigger::UserChosen,
        FsOpenMaterialization::Eager,
        FsPageLoadContract::Sequential,
        BookTargetPurpose::Explicit,
    ));
    assert_eq!(
        app.book_composition_permission.sequence, sequence,
        "ordinary images do not send candidate requests to the composition worker"
    );
    assert!(matches!(
        app.book_composition_permission.open,
        OpenPermission::Idle
    ));
}

#[test]
fn saved_folder_hidden_row_is_ignored_by_book_ordinary_and_extracted_image_consumers() {
    use crate::app::book_materialization::{BookScope, ExtractedSurface, ProjectionRecipe};
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let root = env.tmp.path().join("plain-folder");
    std::fs::create_dir(&root).unwrap();
    let path = root.join("hidden.png");
    image::RgbaImage::new(8, 12).save(&path).unwrap();
    env.items = vec![crate::grid_item::GridItem::Image(path.clone())];
    env.image_metas = vec![None];
    env.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    env.visible_indices = vec![0];
    env.current_folder = Some(root.clone());
    env.fullscreen_idx = Some(0);
    env.selected = Some(0);
    let index = std::sync::Arc::new(
        crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
            &env.items,
            Some(&root),
            env.settings.file_type_visibility.clone(),
        ),
    );
    env.page_identity_index = index;
    let (service, owner) =
        BookCompositionService::spawn_at(env.tmp.path().join("folder-permission-data"), None)
            .unwrap();
    env.install_book_composition_runtime(service.clone());
    let scope = crate::book_scope::BookScopeKey::folder(&root).unwrap();
    let page = CompositionPageRef::RelativePath {
        path: "hidden.png".into(),
    };
    let mut record = BookComposition::new(ReadingDirection::Rtl, vec![page.clone()]);
    record.hidden_pages.push(page);
    service
        .save(scope.clone(), PageDomain::ImageFolder, record)
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .status
        .unwrap();
    let snapshot = service.snapshot();
    let row = snapshot.rows[&scope.storage_key()].clone();
    let token = snapshot.token_for(&scope);
    assert!(
        matches!(
            candidate_permission(
                &snapshot,
                &CandidatePage {
                    identity: crate::book_resume_db::PageIdentity::Image {
                        path: crate::path_key::normalize_keep_drive(&path),
                    },
                    physical_archive: None,
                    raw_tree: None,
                }
            )
            .unwrap(),
            CandidatePermission::Hidden(_)
        ),
        "preserve the saved row and the pure folder permission model"
    );
    for recipe in [
        ProjectionRecipe::Book(BookScope::ImageFolder(root.clone())),
        ProjectionRecipe::Book(BookScope::CompiledFolder(root.clone())),
        ProjectionRecipe::OrdinaryList,
        ProjectionRecipe::ExtractedResult(ExtractedSurface::Snapshot),
        ProjectionRecipe::ExtractedResult(ExtractedSurface::Rating),
    ] {
        env.projection_recipe = recipe;
        env.book_composition_permission = ViewerPresentationPermission::default();
        assert_image_presentation_does_not_qualify(&mut env);
    }
    #[cfg(windows)]
    {
        env.projection_recipe = ProjectionRecipe::Book(BookScope::ImageFolder(root.clone()));
        let detached = env.fork_materialized_still_context(&root, 0);
        env.with_window_context_for_test(detached, |app| {
            app.book_composition_permission = ViewerPresentationPermission::default();
            assert_image_presentation_does_not_qualify(app);
        });
        env.retire_context(
            detached,
            "folder_composition_excluded_permission_test",
            |_| (),
        )
        .unwrap();
        assert_image_presentation_does_not_qualify(&mut env);
    }
    let current = service.snapshot();
    assert_eq!(current.token_for(&scope), token);
    assert!(std::sync::Arc::ptr_eq(
        &current.rows[&scope.storage_key()],
        &row
    ));
    owner.shutdown_and_join();
}

#[test]
fn pair_projection_waits_atomically_and_retains_original_slot_mask() {
    let mut owner = ViewerPresentationPermission::default();
    let left = occurrence(0);
    let right = occurrence(1);
    owner.occurrences.insert(
        left,
        OccurrencePermission::Complete(CandidatePermission::Allowed(None)),
    );
    assert_eq!(
        owner.decision(&[left, right]),
        PresentationDecision::Checking
    );
    owner
        .occurrences
        .insert(right, OccurrencePermission::Complete(hidden()));
    assert_eq!(
        owner.decision(&[left, right]),
        PresentationDecision::Allowed(vec![true, false])
    );
    assert_eq!(
        owner.decision(&[left]),
        PresentationDecision::Allowed(vec![true])
    );
    owner
        .occurrences
        .insert(left, OccurrencePermission::Complete(hidden()));
    assert_eq!(owner.decision(&[left, right]), PresentationDecision::Hidden);
}
#[test]
fn presentation_binding_validity_preserves_current_and_fork_receipts_and_retires_stale() {
    for (binding, valid) in [
        (Some((2, 3)), true),
        (Some((8, 3)), false),
        (Some((2, 4)), false),
        (None, true), // An unbound fork's copied receipt survives its first binding.
    ] {
        let mut owner = ViewerPresentationPermission {
            binding,
            ..Default::default()
        };
        let page = occurrence(0);
        owner.occurrences.insert(
            page,
            OccurrencePermission::Complete(CandidatePermission::Allowed(None)),
        );
        let lifetime = owner.source_lifetime.clone();
        assert_eq!(owner.binding_is_valid_for(2, 3), valid, "{binding:?}");
        owner.bind(2, 3);
        assert_eq!(owner.binding, Some((2, 3)));
        assert_eq!(owner.occurrences.contains_key(&page), valid, "{binding:?}");
        assert_eq!(
            std::sync::Arc::ptr_eq(&owner.source_lifetime, &lifetime),
            valid,
            "{binding:?}"
        );
    }
}
#[test]
fn read_only_fork_copies_only_allowed_episodes_without_pending_or_hidden() {
    let mut owner = ViewerPresentationPermission::default();
    owner.bind(2, 3);
    owner.occurrences.insert(
        occurrence(0),
        OccurrencePermission::Complete(CandidatePermission::Allowed(None)),
    );
    owner
        .occurrences
        .insert(occurrence(1), OccurrencePermission::Complete(hidden()));
    let mut sibling = owner.clone();
    sibling.bind(8, 3);
    assert_eq!(
        sibling.decision(&[occurrence(0)]),
        PresentationDecision::Allowed(vec![true])
    );
    assert_eq!(
        sibling.decision(&[occurrence(1)]),
        PresentationDecision::Checking
    );
    sibling.bind(8, 4);
    assert_eq!(
        sibling.decision(&[occurrence(0)]),
        PresentationDecision::Checking
    );
    assert_eq!(
        owner.decision(&[occurrence(0)]),
        PresentationDecision::Allowed(vec![true])
    );
}
#[test]
fn role_slot_slice_and_anchor_are_independent_new_presentation_demands() {
    let mut owner = ViewerPresentationPermission::default();
    let source = occurrence(0);
    owner.occurrences.insert(
        source,
        OccurrencePermission::Complete(CandidatePermission::Allowed(None)),
    );
    for changed in [
        PresentationOccurrence {
            role: PresentationRole::Supplement,
            ..source
        },
        PresentationOccurrence {
            navigation_anchor: 10,
            ..source
        },
        PresentationOccurrence {
            slice: PresentationSlice::Right,
            ..source
        },
        PresentationOccurrence {
            slot: PresentationSlot::Center,
            ..source
        },
    ] {
        assert_eq!(owner.decision(&[changed]), PresentationDecision::Checking);
    }
}
#[test]
fn retired_receiver_reply_cannot_grant_a_reentered_episode_or_sibling() {
    let mut owner = ViewerPresentationPermission::default();
    owner.bind(2, 3);
    let candidate = CandidatePage {
        identity: crate::book_resume_db::PageIdentity::Document {
            container: "C:/book.pdf".into(),
            page_num: 0,
        },
        physical_archive: None,
        raw_tree: None,
    };
    let old = owner.correlation(occurrence(0), &candidate);
    let (tx, rx) = mpsc::channel();
    owner.occurrences.insert(
        occurrence(0),
        OccurrencePermission::Checking {
            correlation: old.clone(),
            candidate: candidate.clone(),
            receiver: rx,
        },
    );
    let sibling = owner.clone();
    assert_eq!(
        sibling.decision(&[occurrence(0)]),
        PresentationDecision::Checking
    );
    owner.occurrences.clear();
    assert!(
        tx.send(CandidatePermissionReply {
            trace: CompositionTrace::default(),
            correlation: old.clone(),
            status: Ok(CandidatePermission::Allowed(None))
        })
        .is_err()
    );
    let next = owner.correlation(occurrence(0), &candidate);
    assert_ne!(old.request_id, next.request_id);
    assert_eq!(
        owner.decision(&[occurrence(0)]),
        PresentationDecision::Checking
    );
}

#[test]
fn navigation_open_waits_for_atomic_unit_then_requalifies_same_unit_survivor() {
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let root = env.tmp.path().join("atomic-open.pdf");
    env.items = (0..2)
        .map(|page_num| crate::grid_item::GridItem::PdfPage {
            pdf_path: root.clone(),
            page_num,
            content_type: None,
        })
        .collect();
    env.current_folder = Some(root.clone());
    env.fullscreen_idx = Some(0);
    env.selected = Some(0);
    env.spread_mode = crate::settings::SpreadMode::Ltr;
    let (service, process) =
        BookCompositionService::spawn_at(env.tmp.path().join("permission"), None).unwrap();
    env.install_book_composition_runtime(service.clone());
    let context_id = env.spread_shift_context_id().serial();
    let generation = env.items_generation;
    env.book_composition_permission.bind(context_id, generation);
    let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
    service
        .prepare(scope.clone(), PageDomain::Document)
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .status
        .unwrap();
    let proof = ScopePermissionToken {
        token: service.snapshot().token_for(&scope),
        scope,
    };
    let mut candidates = Vec::new();
    let mut deliveries = Vec::new();
    for idx in 0..2 {
        let candidate = env.presentation_candidate(idx).unwrap();
        let correlation = env
            .book_composition_permission
            .correlation(occurrence(idx), &candidate);
        let (send, receiver) = mpsc::channel();
        deliveries.push((send, correlation.clone()));
        candidates.push(OpenCandidate {
            correlation,
            candidate,
            state: OpenCandidateState::Checking(receiver),
        });
    }
    env.book_composition_permission.open = OpenPermission::Checking {
        intent: OpenIntent {
            context_id,
            items_generation: generation,
            idx: 0,
            history_trigger: HistoryTrigger::UserChosen,
            materialization: FsOpenMaterialization::NavigationTargetMaterializationOnly,
            contract: FsPageLoadContract::Sequential,
            landing: None,
            purpose: BookTargetPurpose::Next,
            route: BookTargetRoute::FullscreenNavigation { slice: None },
            navigation_origin: Vec::new(),
        },
        candidates,
    };
    deliveries[0]
        .0
        .send(CandidatePermissionReply {
            trace: CompositionTrace::default(),
            correlation: deliveries[0].1.clone(),
            status: Ok(CandidatePermission::Hidden(proof.clone())),
        })
        .unwrap();
    env.poll_book_presentation_permission(&egui::Context::default());
    assert!(
        matches!(&env.book_composition_permission.open, OpenPermission::Checking { intent, .. } if intent.idx == 0)
    );
    assert_eq!(env.selected, Some(0));
    assert_eq!(env.fullscreen_idx, Some(0));
    deliveries[1]
        .0
        .send(CandidatePermissionReply {
            trace: CompositionTrace::default(),
            correlation: deliveries[1].1.clone(),
            status: Ok(CandidatePermission::Allowed(Some(proof))),
        })
        .unwrap();
    env.poll_book_presentation_permission(&egui::Context::default());
    assert!(
        matches!(&env.book_composition_permission.open, OpenPermission::Checking { intent, .. } if intent.idx == 1),
        "permitted trailing real stays in the same unit and obtains a fresh anchor episode"
    );
    assert_eq!(env.selected, Some(0));
    assert_eq!(env.fullscreen_idx, Some(0));
    assert_eq!(env.items_generation, generation);
    process.shutdown_and_join();
}

#[test]
fn overview_select_closes_before_checking_and_lands_when_permission_arrives() {
    assert_overview_select_permission_completion(false);
}

#[test]
fn overview_select_stays_closed_and_notifies_when_late_permission_hides_target() {
    assert_overview_select_permission_completion(true);
}

fn assert_overview_select_permission_completion(hidden: bool) {
    use crate::{
        app::page_overview::PageOverviewCommand,
        book_composition::{
            ReadingDirection,
            fixtures::{document_page, four_page_book},
        },
        grid_item::ThumbnailState,
        settings::{ReadingFlow, SpreadMode},
    };
    use std::{sync::Arc, time::Duration};

    for flow in [ReadingFlow::Paged, ReadingFlow::Vertical] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let root = env.tmp.path().join("overview-permission.pdf");
        std::fs::write(&root, b"fixture: permission precedes page decode").unwrap();
        env.items = (0..3)
            .map(|page_num| crate::grid_item::GridItem::PdfPage {
                pdf_path: root.clone(),
                page_num,
                content_type: None,
            })
            .collect();
        env.thumbnails = vec![ThumbnailState::Pending; 3];
        env.image_metas = vec![None; 3];
        env.visible_indices = vec![0, 1, 2];
        env.items_generation += 1;
        // A result-list source exercises ordinary page permission without
        // concurrently starting the separate book projection/read transaction.
        env.current_folder = None;
        env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::OrdinaryList;
        env.page_identity_index = Arc::new(
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                &env.items,
                Some(&root),
                env.settings.file_type_visibility.clone(),
            ),
        );
        env.spread_mode = SpreadMode::Single;
        env.reading_flow = flow;
        env.fullscreen_idx = Some(0);
        env.selected = Some(0);
        env.grid_scroll.set_reveal_requested(false);
        let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
        let (service, process) =
            BookCompositionService::spawn_at(env.tmp.path().join("overview-permission-data"), None)
                .unwrap();
        let mut record = four_page_book(ReadingDirection::Ltr);
        if hidden {
            record.hidden_pages.push(document_page(1));
        }
        service
            .save(scope, PageDomain::Document, record)
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        env.install_book_composition_runtime(service);
        let ctx = egui::Context::default();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 500.0));
        let direction = env.page_overview_direction();
        assert!(env.open_page_overview(viewport, direction));
        let view = env.page_overview_view().unwrap();
        let selection = view.capture_select(1).unwrap();
        let active = env.page_overview_active_context_serial();
        let generation = env.items_generation;

        // Qualification failures leave the original overview and navigation
        // owner untouched; restoring eligibility never replays an old Select.
        for rejected in ["stamp", "identity", "active", "availability"] {
            let mut selection = selection.clone();
            let active = if rejected == "active" {
                active.map(|serial| serial + 1)
            } else {
                active
            };
            if rejected == "stamp" {
                selection.stamp.incarnation += 1;
            }
            if rejected == "identity" {
                selection.target.identity = view.capture_select(2).unwrap().target.identity;
            }
            env.view_trim_mode = rejected == "availability";
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                assert!(!env.handle_page_overview_command(
                    ctx,
                    &PageOverviewCommand::Select(selection.clone()),
                    viewport,
                    direction,
                    active,
                ));
            })
            .drop_without_applying_deltas();
            env.view_trim_mode = false;
            assert_eq!(env.page_overview_view().unwrap().stamp, view.stamp);
            assert_eq!(env.fullscreen_idx, Some(0));
            assert_eq!(env.selected, Some(0));
            assert!(!env.book_composition_permission.open_pending());
        }

        ctx.run_pass(egui::RawInput::default(), |ctx| {
            assert!(env.handle_page_overview_command(
                ctx,
                &PageOverviewCommand::Select(selection.clone()),
                viewport,
                direction,
                active,
            ));
        })
        .drop_without_applying_deltas();
        assert!(env.page_overview.session().is_none());
        assert!(env.still_seek_thumbnail_pages.is_empty());
        assert_eq!(env.fullscreen_idx, Some(0));
        assert_eq!(env.selected, Some(0));
        assert!(!env.grid_scroll.reveal_requested());
        let state = std::mem::take(&mut env.book_composition_permission.open);
        let OpenPermission::Checking {
            intent,
            mut candidates,
        } = state
        else {
            panic!("accepted overview Select owns an ordinary Checking navigation");
        };
        assert_eq!(intent.idx, 1);
        assert_eq!(intent.purpose, BookTargetPurpose::Explicit);
        assert_eq!(intent.contract, FsPageLoadContract::LatestSeek);
        assert!(match flow {
            ReadingFlow::Paged =>
                matches!(intent.route, BookTargetRoute::FullscreenNavigation { .. }),
            _ => matches!(intent.route, BookTargetRoute::ContinuousSeek { .. }),
        });
        assert_eq!(candidates.len(), 1);
        let OpenCandidateState::Checking(receiver) = &candidates[0].state else {
            panic!("target owns its ordinary candidate worker receiver");
        };
        let reply = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(reply.correlation, candidates[0].correlation);
        assert_eq!(
            matches!(&reply.status, Ok(CandidatePermission::Hidden(_))),
            hidden,
        );
        assert!(reply.status.is_ok());
        let (deliver, receiver) = mpsc::channel();
        candidates[0].state = OpenCandidateState::Checking(receiver);
        env.book_composition_permission.open = OpenPermission::Checking { intent, candidates };
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.poll_book_presentation_permission(ctx);
        })
        .drop_without_applying_deltas();
        assert!(env.book_composition_permission.open_pending());
        assert_eq!(env.fullscreen_idx, Some(0));
        assert!(env.page_overview.session().is_none());

        deliver.send(reply).unwrap();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.poll_book_presentation_permission(ctx);
        })
        .drop_without_applying_deltas();
        assert!(env.page_overview.session().is_none());
        assert_eq!(env.items_generation, generation);
        if hidden {
            assert_eq!(env.fullscreen_idx, Some(0));
            assert_eq!(env.selected, Some(0));
            assert!(!env.grid_scroll.reveal_requested());
            assert_eq!(
                env.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
                Some("このページは本の構成で非表示になっています"),
            );
        } else {
            assert_eq!(env.fullscreen_idx, Some(1));
            assert_eq!(env.selected, Some(1));
            assert!(env.grid_scroll.reveal_requested());
        }
        process.shutdown_and_join();
    }
}

#[test]
fn external_identity_permission_refuses_hidden_before_source_or_selection_changes() {
    use crate::book_composition::{
        PageDomain, ReadingDirection, fixtures::document_page, fixtures::four_page_book,
    };
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let root = env.tmp.path().join("external-hidden.pdf");
    let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
    let (service, process) =
        BookCompositionService::spawn_at(env.tmp.path().join("identity-permission"), None).unwrap();
    let mut record = four_page_book(ReadingDirection::Ltr);
    record.hidden_pages.push(document_page(1));
    service
        .save(scope.clone(), PageDomain::Document, record)
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .status
        .unwrap();
    env.install_book_composition_runtime(service.clone());
    let before = (
        env.items.clone(),
        env.current_folder.clone(),
        env.selected,
        env.fullscreen_idx,
        env.items_generation,
    );
    let candidate = CandidatePage {
        identity: document_page(1).resume_identity(&root),
        physical_archive: None,
        raw_tree: None,
    };
    let context_id = env.spread_shift_context_id().serial();
    let generation = env.items_generation;
    env.book_composition_permission.bind(context_id, generation);
    let correlation = env
        .book_composition_permission
        .correlation_for(CandidateOccurrence::IdentityOnly, &candidate);
    let (deliver, receiver) = mpsc::channel();
    env.book_composition_permission.open = OpenPermission::IdentityChecking {
        operation_id: 91,
        correlation: correlation.clone(),
        candidate: candidate.clone(),
        receiver,
    };
    let ctx = egui::Context::default();
    assert_eq!(
        env.qualify_book_identity_permission(&ctx, 91, candidate.clone()),
        BookIdentityPermission::Checking
    );
    assert_eq!(
        (
            env.items.clone(),
            env.current_folder.clone(),
            env.selected,
            env.fullscreen_idx,
            env.items_generation
        ),
        before
    );
    let reply = service
        .check_candidate(correlation, candidate.clone())
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    deliver.send(reply).unwrap();
    assert_eq!(
        env.qualify_book_identity_permission(&ctx, 91, candidate.clone()),
        BookIdentityPermission::Hidden
    );
    assert!(env.fs_feedback_toast.is_some());
    env.fs_feedback_toast = None;
    assert_eq!(
        env.qualify_book_identity_permission(&ctx, 91, candidate.clone()),
        BookIdentityPermission::Hidden
    );
    assert!(
        env.fs_feedback_toast.is_none(),
        "one refused external request publishes one notice"
    );
    assert_eq!(
        (
            env.items.clone(),
            env.current_folder.clone(),
            env.selected,
            env.fullscreen_idx,
            env.items_generation
        ),
        before
    );
    service
        .remove(scope, PageDomain::Document)
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .status
        .unwrap();
    let mut result = env.qualify_book_identity_permission(&ctx, 91, candidate.clone());
    if result == BookIdentityPermission::Checking {
        let state = std::mem::take(&mut env.book_composition_permission.open);
        let OpenPermission::IdentityChecking {
            operation_id,
            correlation,
            candidate: captured,
            receiver,
        } = state
        else {
            panic!("identity requalification request");
        };
        let reply = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        let (deliver, receiver) = mpsc::channel();
        deliver.send(reply).unwrap();
        env.book_composition_permission.open = OpenPermission::IdentityChecking {
            operation_id,
            correlation,
            candidate: captured,
            receiver,
        };
        result = env.qualify_book_identity_permission(&ctx, 91, candidate);
    }
    assert_eq!(
        result,
        BookIdentityPermission::Allowed,
        "a new publication requalifies the same logical external identity"
    );
    env.book_composition_permission.occurrences.insert(
        occurrence(0),
        OccurrencePermission::Complete(CandidatePermission::Allowed(None)),
    );
    env.retire_book_identity_permission(90);
    assert!(matches!(
        &env.book_composition_permission.open,
        OpenPermission::IdentityComplete {
            operation_id: 91,
            ..
        }
    ));
    env.retire_book_identity_permission(91);
    assert!(matches!(
        &env.book_composition_permission.open,
        OpenPermission::Idle
    ));
    assert_eq!(
        env.book_composition_permission.decision(&[occurrence(0)]),
        PresentationDecision::Allowed(vec![true])
    );
    process.shutdown_and_join();
}

#[test]
fn hidden_navigation_keeps_captured_identity_until_projection_order_is_ready() {
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let root = env.tmp.path().join("hidden-order.pdf");
    env.current_folder = Some(root.clone());
    env.items = (0..2)
        .map(|page_num| crate::grid_item::GridItem::PdfPage {
            pdf_path: root.clone(),
            page_num,
            content_type: None,
        })
        .collect();
    env.fullscreen_idx = Some(0);
    env.selected = Some(0);
    let (service, process) =
        BookCompositionService::spawn_at(env.tmp.path().join("hidden-order-data"), None).unwrap();
    env.install_book_composition_runtime(service.clone());
    let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
    service
        .prepare(scope.clone(), PageDomain::Document)
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .status
        .unwrap();
    let proof = ScopePermissionToken {
        token: service.snapshot().token_for(&scope),
        scope: scope.clone(),
    };
    let context_id = env.spread_shift_context_id().serial();
    let generation = env.items_generation;
    env.book_composition_permission.bind(context_id, generation);
    let mut candidates = Vec::new();
    for idx in 0..2 {
        let candidate = env.presentation_candidate(idx).unwrap();
        let correlation = env
            .book_composition_permission
            .correlation(occurrence(idx), &candidate);
        let permission = if idx == 0 {
            CandidatePermission::Hidden(proof.clone())
        } else {
            CandidatePermission::Allowed(Some(proof.clone()))
        };
        candidates.push(OpenCandidate {
            correlation,
            candidate,
            state: OpenCandidateState::Complete(permission),
        });
    }
    env.book_composition_permission.open = OpenPermission::Checking {
        intent: OpenIntent {
            context_id,
            items_generation: env.items_generation,
            idx: 0,
            history_trigger: HistoryTrigger::UserChosen,
            materialization: FsOpenMaterialization::NavigationTargetMaterializationOnly,
            contract: FsPageLoadContract::Sequential,
            landing: None,
            purpose: BookTargetPurpose::Next,
            route: BookTargetRoute::FullscreenNavigation { slice: None },
            navigation_origin: Vec::new(),
        },
        candidates,
    };
    let (_hold, receiver) = mpsc::channel();
    env.book_composition = crate::app::book_composition_runtime::ViewerBookComposition::Preparing {
        scope,
        receiver,
        origin: Default::default(),
    };
    env.poll_book_presentation_permission(&egui::Context::default());
    assert!(
        matches!(&env.book_composition_permission.open, OpenPermission::Ready { intent, candidates } if intent.idx == 0 && candidates[0].correlation.identity == crate::book_composition::fixtures::document_page(0).resume_identity(&root))
    );
    assert_eq!(env.fullscreen_idx, Some(0));
    assert_eq!(env.selected, Some(0));
    process.shutdown_and_join();
}

#[test]
fn unreadable_projection_cannot_turn_cached_candidate_allowance_into_legacy_paint() {
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let root = env.tmp.path().join("blocked-projection.pdf");
    env.current_folder = Some(root.clone());
    env.items = vec![crate::grid_item::GridItem::PdfPage {
        pdf_path: root.clone(),
        page_num: 0,
        content_type: None,
    }];
    env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::Book(
        crate::app::book_materialization::BookScope::Document(root.clone()),
    );
    let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
    let (service, process) =
        BookCompositionService::spawn_at(env.tmp.path().join("blocked-projection-data"), None)
            .unwrap();
    env.install_book_composition_runtime(service.clone());
    let token = service.snapshot().token_for(&scope);
    env.book_composition = crate::app::book_composition_runtime::ViewerBookComposition::Blocked {
        scope,
        token,
        error: "projection could not be resolved".into(),
    };
    let demand = [occurrence(0)];
    env.install_allowed_presentation_for_test(&demand);
    assert_eq!(
        env.book_presentation_current(&demand),
        PresentationDecision::Checking
    );
    let before = (env.selected, env.fullscreen_idx, env.items_generation);
    assert!(env.defer_book_composition_fullscreen_open(
        0,
        HistoryTrigger::UserChosen,
        FsOpenMaterialization::Eager,
        FsPageLoadContract::Sequential,
        BookTargetPurpose::Explicit
    ));
    assert_eq!(
        (env.selected, env.fullscreen_idx, env.items_generation),
        before
    );
    assert!(matches!(
        env.book_composition_permission.open,
        OpenPermission::Idle
    ));
    process.shutdown_and_join();
}

#[test]
fn external_bookmark_handler_qualifies_hidden_identity_before_installing_source() {
    use crate::book_bookmarks::{BookBookmark, BookContainerKind, PageIdentity};
    use crate::book_composition::{
        PageDomain, ReadingDirection,
        fixtures::{document_page, four_page_book},
    };
    use crate::bookmark_browser::{BookmarkBrowserRow, BookmarkRowSource};
    let mut env = crate::app::tests::phase_c_support::setup_app();
    let root = env.tmp.path().join("external-bookmark.pdf");
    std::fs::write(&root, b"hidden bookmark never starts document loading").unwrap();
    let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
    let (service, process) =
        BookCompositionService::spawn_at(env.tmp.path().join("external-bookmark-data"), None)
            .unwrap();
    let mut record = four_page_book(ReadingDirection::Ltr);
    record.hidden_pages.push(document_page(1));
    service
        .save(scope, PageDomain::Document, record)
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .status
        .unwrap();
    env.install_book_composition_runtime(service.clone());
    let bookmark = BookBookmark {
        id: 71,
        container_key: crate::path_key::normalize(&root),
        container_path: root.clone(),
        container_kind: BookContainerKind::Pdf,
        page_identity: PageIdentity::PdfPage(1),
        page_index_hint: 99,
        created_at_ms: 10,
        title: Some("saved external target".into()),
    };
    let row = BookmarkBrowserRow {
        source: BookmarkRowSource::Book(bookmark.clone()),
        item: crate::grid_item::GridItem::PdfPage {
            pdf_path: root.clone(),
            page_num: 1,
            content_type: None,
        },
        relative_page_provenance: None,
        image_meta: None,
        marker_thumbnail: None,
        created_at_ms: 10,
        missing: false,
    };
    let before = (
        env.items.clone(),
        env.current_folder.clone(),
        env.selected,
        env.fullscreen_idx,
        env.items_generation,
        env.bookmark_view_state.clone(),
    );
    let candidate = CandidatePage {
        identity: document_page(1).resume_identity(&root),
        physical_archive: None,
        raw_tree: None,
    };
    let context_id = env.spread_shift_context_id().serial();
    let generation = env.items_generation;
    env.book_composition_permission.bind(context_id, generation);
    let correlation = env
        .book_composition_permission
        .correlation_for(CandidateOccurrence::IdentityOnly, &candidate);
    let operation_id = env.bookmark_open_request_seq + 1;
    let (deliver, receiver) = mpsc::channel();
    env.book_composition_permission.open = OpenPermission::IdentityChecking {
        operation_id,
        correlation: correlation.clone(),
        candidate: candidate.clone(),
        receiver,
    };
    let ctx = egui::Context::default();
    env.open_bookmark_browser_row_classified_with_navigation(&ctx, &row, None);
    assert!(env.bookmark_open_pending.is_some());
    assert_eq!(
        (
            env.items.clone(),
            env.current_folder.clone(),
            env.selected,
            env.fullscreen_idx,
            env.items_generation,
            env.bookmark_view_state.clone()
        ),
        before
    );
    deliver
        .send(
            service
                .check_candidate(correlation, candidate)
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap(),
        )
        .unwrap();
    env.poll_bookmark_book_open(&ctx);
    assert!(env.bookmark_open_pending.is_none());
    assert!(matches!(
        env.book_composition_permission.open,
        OpenPermission::Idle
    ));
    assert_eq!(
        (
            env.items.clone(),
            env.current_folder.clone(),
            env.selected,
            env.fullscreen_idx,
            env.items_generation,
            env.bookmark_view_state.clone()
        ),
        before
    );
    assert_eq!(row.source, BookmarkRowSource::Book(bookmark));
    assert!(env.fs_feedback_toast.is_some());
    process.shutdown_and_join();
}

#[test]
fn all_hidden_zip_level_keeps_dfs_continuation_for_manual_and_slideshow() {
    use crate::app::{
        book_composition_runtime::{
            BookCompositionSource, BookProjectionReply, ProjectionOrigin, ViewerBookComposition,
        },
        book_materialization::{
            BookScope, ProjectionRecipe, materialize_archive_level, project_archive_composition,
        },
        file_type_resume::PreparedPageIdentityIndex,
    };
    use crate::book_composition::{
        BookComposition, CompositionPageRef, PageDomain, ReadingDirection,
    };
    use crate::grid_item::ThumbnailState;
    use std::{
        io::Write,
        sync::Arc,
        time::{Duration, Instant},
    };
    for slideshow in [false, true] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let root = env.tmp.path().join("dfs.zip");
        let names = ["a-old/a.jpg", "b-hidden/b.jpg", "c-show/c.jpg"];
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
        for name in names {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer
                .write_all(b"fixture navigation; no paint or texture work")
                .unwrap();
        }
        writer.finish().unwrap();
        let tree = Arc::new(crate::zip_tree::ZipTree::build(
            root.clone(),
            names
                .into_iter()
                .map(|name| crate::zip_loader::ZipImageEntry {
                    entry_name: name.into(),
                    uncompressed_size: 0,
                    mtime: 0,
                    container_ancestry: vec![],
                })
                .collect(),
        ));
        let prefix = vec!["b-hidden".to_owned()];
        let nav = crate::zip_tree::ZipNavState::restore_prefix(tree.clone(), "b-hidden").unwrap();
        let policy = env.settings.file_type_visibility.clone();
        let (items, metas) = materialize_archive_level(
            &tree,
            &prefix,
            crate::app::BOOK_READING_PAGE_ORDER,
            Some(&env.settings.grid_display_order),
        );
        env.current_folder = Some(root.clone());
        env.zip_nav = Some(nav);
        env.items = items.clone();
        env.image_metas = metas.clone();
        env.thumbnails = vec![ThumbnailState::Pending; items.len()];
        env.visible_indices = (0..items.len()).collect();
        env.page_identity_index = Arc::new(PreparedPageIdentityIndex::prepare(
            &items,
            Some(&root),
            policy.clone(),
        ));
        env.projection_recipe = ProjectionRecipe::Book(BookScope::Archive {
            logical_root: root.clone(),
            prefix: prefix.clone(),
        });
        env.fullscreen_idx = Some(0); // Previous shown unit waits while this level adopts.
        env.selected = Some(0);
        env.slideshow_playing = slideshow;
        env.slideshow_anchor_idx = Some(0);
        let old_timer = Instant::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap();
        env.slideshow_next_at = old_timer;
        let scope = crate::book_scope::BookScopeKey::archive(&root, &prefix).unwrap();
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: "b-hidden/b.jpg".into(),
        };
        let mut composition = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
        composition.hidden_pages.push(page);
        let (service, process) =
            BookCompositionService::spawn_at(env.tmp.path().join("dfs-data"), None).unwrap();
        service
            .save(
                scope.clone(),
                PageDomain::ArchiveLevel {
                    prefix: "b-hidden".into(),
                },
                composition,
            )
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        env.install_book_composition_runtime(service.clone());
        let snapshot = service.snapshot();
        let record = snapshot.rows[&scope.storage_key()].clone();
        let token = snapshot.token_for(&scope);
        let rows = project_archive_composition(
            &tree,
            &root,
            &prefix,
            (items, metas),
            crate::app::BOOK_READING_PAGE_ORDER,
            Some(&env.settings.grid_display_order),
            policy,
            token,
            Some(&record.composition),
        )
        .unwrap();
        assert!(rows.items.is_empty());
        let context_id = env.spread_shift_context_id().serial();
        let generation = env.items_generation;
        env.book_composition_permission.bind(context_id, generation);
        let demand = env.book_target_presentation_demand(0);
        let candidates = demand
            .into_iter()
            .map(|occurrence| {
                let candidate = env.presentation_candidate(occurrence.item_index).unwrap();
                let correlation = env
                    .book_composition_permission
                    .correlation(occurrence, &candidate);
                let permission =
                    crate::book_composition::candidate_permission(&snapshot, &candidate).unwrap();
                assert!(matches!(permission, CandidatePermission::Hidden(_)));
                OpenCandidate {
                    correlation,
                    candidate,
                    state: OpenCandidateState::Complete(permission),
                }
            })
            .collect();
        let continuation = if slideshow {
            BookDfsContinuation::Slideshow
        } else {
            BookDfsContinuation::Navigation { forward: true }
        };
        env.book_composition_permission.open = OpenPermission::Ready {
            intent: OpenIntent {
                context_id,
                items_generation: generation,
                idx: 0,
                history_trigger: HistoryTrigger::UserChosen,
                materialization: FsOpenMaterialization::Eager,
                contract: FsPageLoadContract::Sequential,
                landing: None,
                purpose: BookTargetPurpose::FirstInBook(None),
                route: BookTargetRoute::ZipDfs(continuation),
                navigation_origin: Vec::new(),
            },
            candidates,
        };
        let (deliver, receiver) = mpsc::channel();
        assert!(
            deliver
                .send(Ok(BookProjectionReply {
                    trace: CompositionTrace::default(),
                    rows,
                    landing: None,
                    rotations: HashMap::new(),
                    rotation_invalidation_revision: env.rotation_cache.invalidation_revision(),
                    edits: None,
                    automatic_preferences: None,
                    refresh_landings: HashMap::new(),
                    saved_trim: None
                }))
                .is_ok()
        );
        env.book_composition = ViewerBookComposition::Projecting {
            scope,
            token,
            record: Some(record),
            source: BookCompositionSource::Archive {
                tree: tree.clone(),
                prefix: prefix.clone(),
                display_prefix: prefix,
            },
            generation,
            origin: Box::new(ProjectionOrigin::Fresh),
            receiver,
        };
        let ctx = egui::Context::default();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        // C now enters through IndexOnly before permission qualification. Hold
        // its real FIFO read so the unqualified timer/anchor phase is observable.
        let resume_release = env.book_resume_writer.as_ref().unwrap().pause_for_test();
        // A paused idle worker alone can still serve a completed immutable
        // snapshot. Admit a write after its pause ACK so C's cutoff exceeds
        // that snapshot, without publishing an App-level reading transition.
        let c_key =
            crate::book_resume_key::BookResumeKey::archive(&root, &["c-show".into()]).unwrap();
        let c_identity = crate::book_resume_db::PageIdentity::for_item(
            &crate::grid_item::GridItem::ZipImage {
                zip_path: root.clone(),
                entry_name: "c-show/c.jpg".into(),
            },
            Some(&root),
        )
        .unwrap();
        let resume_writer = env.book_resume_writer.as_ref().unwrap();
        assert!(resume_writer.record_key_identity(&c_key, 0, None, Some(c_identity)));
        let pending = resume_writer.watermarks();
        assert!(pending.admitted > pending.completed_through);
        let resume_before = env.last_book_resume.clone();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.poll_book_composition_read(ctx)
        })
        .drop_without_applying_deltas();
        assert_eq!(
            env.zip_nav.as_ref().unwrap().current(),
            &["c-show".to_owned()],
            "all-hidden adoption must not close and retire the DFS continuation"
        );
        assert_eq!(
            env.slideshow_next_at, old_timer,
            "an unqualified next level cannot restart the slideshow from the old numeric index"
        );
        assert_eq!(
            env.slideshow_anchor_idx,
            if slideshow { Some(0) } else { None },
            "manual Ctrl-navigation clears the stopped slideshow anchor; automatic DFS retains its unscheduled anchor while checking"
        );
        assert!(env.sidecar_restore_active());
        assert!(
            env.sidecar_restore_navigation_fullscreen_wait_active(),
            "C's exact accepted archive-book request must survive inside the index owner"
        );
        assert!(env.fs_nav_is_locked());
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.poll_sidecar_restore(ctx);
            env.poll_book_composition_read(ctx);
        })
        .drop_without_applying_deltas();
        assert!(
            env.sidecar_restore_active(),
            "the actual destination FIFO read remains blocked"
        );
        assert_eq!(env.slideshow_next_at, old_timer);
        assert_eq!(
            env.last_book_resume, resume_before,
            "unqualified C must not publish reading progress"
        );

        // Release the actual index/fence owner and let its composition and
        // permission handlers finish. A validated manifest may qualify C directly;
        // no synthetic Checking state or replacement request is needed.
        resume_release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                env.poll_sidecar_restore(ctx);
                env.poll_book_composition_read(ctx);
                env.poll_fs_nav_lock(ctx);
            })
            .drop_without_applying_deltas();
            if !env.sidecar_restore_active()
                && !env.book_composition.is_pending()
                && !env.book_composition_permission.pending()
                && !env.fs_nav_deferred_reopen_wait_active()
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "C's index/composition/permission continuation did not complete"
            );
            std::thread::yield_now();
        }
        assert!(
            matches!(env.items.get(env.fullscreen_idx.unwrap()), Some(crate::grid_item::GridItem::ZipImage { entry_name, .. }) if entry_name == "c-show/c.jpg")
        );
        assert_eq!(env.selected, env.fullscreen_idx);
        assert_eq!(env.slideshow_playing, slideshow);
        if slideshow {
            assert!(env.slideshow_next_at > old_timer);
            assert_eq!(env.slideshow_anchor_idx, env.fullscreen_idx);
        } else {
            assert_eq!(env.slideshow_next_at, old_timer);
        }
        process.shutdown_and_join();
    }
}

fn book_1040_last_permission_fixture(
    hidden_pages: &[usize],
    spread: crate::settings::SpreadMode,
) -> (
    crate::app::tests::phase_c_support::AppTestEnv,
    BookCompositionService,
    crate::book_composition::BookCompositionProcessOwner,
) {
    use crate::app::book_materialization::{
        BookScope, ProjectionRecipe, materialize_archive_level,
    };
    use std::{io::Write, sync::Arc};

    let mut env = crate::app::tests::phase_c_support::setup_app();
    env.settings.detached_viewer_open_images_in_window = false;
    env.settings.reading_history_enabled = true;
    assert!(env.reading_history_writer.is_some());
    let root = env.tmp.path().join("last-permission.zip");
    let names = [
        "a-previous/page.png",
        "b-target/001.png",
        "b-target/002.png",
        "b-target/003.png",
        "b-target/004.png",
        "c-next/page.png",
    ];
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 12)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
    for name in names {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(png.get_ref()).unwrap();
    }
    zip.finish().unwrap();
    let tree = Arc::new(crate::zip_tree::ZipTree::build(
        root.clone(),
        names
            .into_iter()
            .map(|name| crate::zip_loader::ZipImageEntry {
                entry_name: name.into(),
                uncompressed_size: 0,
                mtime: 0,
                container_ancestry: vec![],
            })
            .collect(),
    ));
    let prefix = vec!["b-target".to_owned()];
    let (items, metas) = materialize_archive_level(
        &tree,
        &prefix,
        crate::app::BOOK_READING_PAGE_ORDER,
        Some(&env.settings.grid_display_order),
    );
    env.current_folder = Some(root.clone());
    env.zip_nav =
        Some(crate::zip_tree::ZipNavState::restore_prefix(tree.clone(), "b-target/").unwrap());
    env.items = items;
    env.image_metas = metas;
    env.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 4];
    env.visible_indices = vec![0, 1, 2, 3];
    env.items_generation += 1;
    env.page_identity_index = Arc::new(
        crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
            &env.items,
            Some(&root),
            env.settings.file_type_visibility.clone(),
        ),
    );
    env.projection_recipe = ProjectionRecipe::Book(BookScope::Archive {
        logical_root: root.clone(),
        prefix: prefix.clone(),
    });
    env.fullscreen_idx = None;
    env.selected = Some(0);
    env.spread_mode = spread;
    env.reading_flow = crate::settings::ReadingFlow::Paged;
    for idx in 0..4 {
        env.record_page_dims_for_spread(idx, (8, 12));
    }
    let scope = crate::book_scope::BookScopeKey::archive(&root, &prefix).unwrap();
    let pages = names[1..5]
        .iter()
        .map(|name| CompositionPageRef::ArchiveEntry {
            entry_name: (*name).into(),
        })
        .collect::<Vec<_>>();
    let mut composition = BookComposition::new(ReadingDirection::Ltr, pages.clone());
    composition.hidden_pages = hidden_pages.iter().map(|idx| pages[*idx].clone()).collect();
    let (service, process) =
        BookCompositionService::spawn_at(env.tmp.path().join("last-permission-data"), None)
            .unwrap();
    service
        .save(
            scope.clone(),
            PageDomain::ArchiveLevel {
                prefix: "b-target".into(),
            },
            composition,
        )
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .status
        .unwrap();
    env.install_book_composition_runtime(service.clone());
    // Keep the displayed rows and their generation accepted while the separate
    // permission episode queries the service's hidden-page decisions.
    env.book_composition = crate::app::book_composition_runtime::ViewerBookComposition::Accepted {
        scope: scope.clone(),
        token: service.snapshot().token_for(&scope),
        record: None,
        layout: crate::book_composition::CompositionProjectionOutcome::Automatic,
        source: crate::app::book_composition_runtime::BookCompositionSource::Archive {
            tree,
            prefix: prefix.clone(),
            display_prefix: prefix,
        },
        generation: env.items_generation,
        cause: crate::app::book_composition_runtime::ProjectionAdoptionCause::Normal,
    };
    env.fullscreen_open_events_for_test.clear();
    (env, service, process)
}

fn book_1040_last_deferred(env: &App) -> DeferredFsReopen {
    use crate::app::{ArchiveBookEntry, ArchiveBookTarget, BookOpenPosition, DeferredFsTarget};
    let root = env.effective_folder().unwrap();
    let prefix = env.zip_nav.as_ref().unwrap().current_raw();
    DeferredFsReopen {
        viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
        history_trigger: HistoryTrigger::UserChosen,
        resume_slideshow: false,
        target: DeferredFsTarget::CurrentArchiveBook(ArchiveBookTarget {
            requested_prefix: "b-target".into(),
            scope: crate::book_scope::BookScopeKey::archive(&root, prefix).unwrap(),
            // A normal DFS entry has a continuation, but Last must never use it.
            entry: ArchiveBookEntry::Dfs(BookDfsContinuation::Navigation { forward: false }),
        }),
        position: BookOpenPosition::Last,
        from_explicit_open: false,
        preserve_after_password_prompt: false,
    }
}

fn book_1040_begin_last_permission(env: &mut App, idx: usize, deferred: DeferredFsReopen) {
    let context_id = env.spread_shift_context_id().serial();
    let generation = env.items_generation;
    env.book_composition_permission.bind(context_id, generation);
    let purpose = if deferred.position.is_last() {
        BookTargetPurpose::LastInBook
    } else {
        BookTargetPurpose::FirstInBook(None)
    };
    let intent = OpenIntent {
        context_id,
        items_generation: generation,
        idx,
        history_trigger: HistoryTrigger::UserChosen,
        materialization: FsOpenMaterialization::Eager,
        contract: FsPageLoadContract::Sequential,
        landing: None,
        purpose,
        route: BookTargetRoute::DeferredBook(Box::new(deferred)),
        navigation_origin: Vec::new(),
    };
    let demand = env.book_target_presentation_demand(idx);
    env.begin_qualified_book_unit(intent, demand);
    assert!(matches!(
        env.book_composition_permission.open,
        OpenPermission::Checking { .. }
    ));
}

fn book_1040_stage_last_projection(
    env: &mut App,
    service: &BookCompositionService,
) -> (
    mpsc::Sender<Result<crate::app::book_composition_runtime::BookProjectionReply, String>>,
    crate::app::book_composition_runtime::BookProjectionReply,
) {
    use crate::app::{
        book_composition_runtime::{
            BookCompositionSource, BookProjectionReply, ProjectionOrigin, ViewerBookComposition,
        },
        book_materialization::{materialize_archive_level, project_archive_composition},
    };
    let nav = env.zip_nav.as_ref().unwrap();
    let tree = nav.tree.clone();
    let prefix = nav.current_raw().to_vec();
    let root = env.effective_folder().unwrap();
    let scope = crate::book_scope::BookScopeKey::archive(&root, &prefix).unwrap();
    let snapshot = service.snapshot();
    let record = snapshot.rows.get(&scope.storage_key()).cloned();
    let token = snapshot.token_for(&scope);
    let base_rows = materialize_archive_level(
        &tree,
        &prefix,
        crate::app::BOOK_READING_PAGE_ORDER,
        Some(&env.settings.grid_display_order),
    );
    let rows = project_archive_composition(
        &tree,
        &root,
        &prefix,
        base_rows,
        crate::app::BOOK_READING_PAGE_ORDER,
        Some(&env.settings.grid_display_order),
        env.settings.file_type_visibility.clone(),
        token,
        record.as_ref().map(|record| &record.composition),
    )
    .unwrap();
    let origin = match &env.book_composition {
        ViewerBookComposition::Accepted {
            layout: crate::book_composition::CompositionProjectionOutcome::Composed(previous),
            source,
            ..
        } => ProjectionOrigin::Refresh {
            source: source.clone(),
            previous: Some(previous.clone()),
            anchor: None,
            previous_order: env
                .items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| {
                    crate::book_resume_db::PageIdentity::for_item(item, Some(&root))
                        .map(|identity| (idx, identity))
                })
                .collect::<Vec<_>>()
                .into(),
        },
        _ => ProjectionOrigin::Fresh,
    };
    let (deliver, receiver) = mpsc::channel();
    let reply = BookProjectionReply {
        trace: CompositionTrace::default(),
        rows,
        landing: None,
        rotations: HashMap::new(),
        rotation_invalidation_revision: env.rotation_cache.invalidation_revision(),
        edits: None,
        automatic_preferences: None,
        refresh_landings: HashMap::new(),
        saved_trim: None,
    };
    env.book_composition = ViewerBookComposition::Projecting {
        scope,
        token,
        record,
        source: BookCompositionSource::Archive {
            tree,
            prefix: prefix.clone(),
            display_prefix: prefix,
        },
        generation: env.items_generation,
        origin: Box::new(origin),
        receiver,
    };
    (deliver, reply)
}

fn book_1040_adopt_last_projection(env: &mut App, service: &BookCompositionService) {
    let (deliver, reply) = book_1040_stage_last_projection(env, service);
    deliver.send(Ok(reply)).unwrap();
    env.poll_book_composition_read(&egui::Context::default());
}

fn book_1040_poll_last_permission(env: &mut App, expected_entry: Option<&str>) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        assert!(!matches!(
            env.book_composition_permission.open,
            OpenPermission::ContinueDfs(_)
        ));
        env.poll_book_presentation_permission(&ctx);
        // Advance any independently pending projection and hydration without
        // starting a new projection for the already accepted raw-row fixture.
        env.poll_sidecar_restore(&ctx);
        if env.book_composition.is_pending() {
            env.poll_book_composition_read(&ctx);
        }
        let landed = match expected_entry {
            Some(expected) => matches!(
                env.fullscreen_idx.and_then(|idx| env.items.get(idx)),
                Some(crate::grid_item::GridItem::ZipImage { entry_name, .. }) if entry_name == expected
            ),
            None => matches!(env.book_composition_permission.open, OpenPermission::Idle),
        };
        if landed
            && !env.book_composition_permission.pending()
            && !env.book_composition.is_pending()
            && !env.sidecar_restore_active()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Last permission did not finish"
        );
        std::thread::yield_now();
    }
    assert_eq!(
        env.zip_nav.as_ref().unwrap().current(),
        &["b-target".to_owned()]
    );
    assert!(!env.book_deferred_open_wait_active());
    assert!(env.fs_nav_after_pdf_enumerate.is_none());
}

fn book_1040_assert_last_spread_unit(env: &mut App) {
    let mut pages = env
        .book_target_presentation_demand(3)
        .into_iter()
        .filter(|occurrence| occurrence.role == PresentationRole::Navigation)
        .map(|occurrence| occurrence.item_index)
        .collect::<Vec<_>>();
    pages.sort_unstable();
    assert_eq!(pages, vec![2, 3]);
}

fn book_1040_assert_only_resolved_last_open(env: &App, index: usize) {
    use crate::app::FullscreenOpenTestEvent;
    assert!(matches!(
        env.book_composition_permission.open,
        OpenPermission::Idle
    ));
    let source = env.effective_folder();
    assert_eq!(
        env.fullscreen_open_events_for_test,
        vec![
            FullscreenOpenTestEvent::Accepted {
                source: source.clone(),
                index,
                history_trigger: HistoryTrigger::UserChosen,
            },
            FullscreenOpenTestEvent::ReadingHistory {
                source,
                index,
                history_trigger: HistoryTrigger::UserChosen,
            },
        ]
    );
}

#[test]
fn book_1040_last_common_open_requalification_consumes_deferred_request() {
    let (mut env, _service, process) =
        book_1040_last_permission_fixture(&[], crate::settings::SpreadMode::Ltr);
    let context_id = env.spread_shift_context_id().serial();
    let generation = env.items_generation;
    env.book_composition_permission.bind(context_id, generation);
    let mut intent = OpenIntent {
        context_id,
        items_generation: generation,
        idx: 0,
        history_trigger: HistoryTrigger::UserChosen,
        materialization: FsOpenMaterialization::Eager,
        contract: FsPageLoadContract::Sequential,
        landing: None,
        purpose: BookTargetPurpose::LastInBook,
        route: BookTargetRoute::DeferredBook(Box::new(book_1040_last_deferred(&env))),
        navigation_origin: Vec::new(),
    };
    let checked_demand = env.book_target_presentation_demand(0);
    let candidates = env
        .qualify_book_unit_from_current_projection(&intent, &checked_demand)
        .expect("the accepted all-visible unit has a current manifest proof");
    // Last selects the tail of the checked unit. The pages stay the same, but
    // their presentation occurrences name a different navigation anchor.
    intent.idx = 1;
    let opening_demand = env.book_target_presentation_demand(1);
    assert_ne!(checked_demand, opening_demand);
    assert_eq!(
        checked_demand
            .iter()
            .map(|page| page.item_index)
            .collect::<Vec<_>>(),
        opening_demand
            .iter()
            .map(|page| page.item_index)
            .collect::<Vec<_>>()
    );
    env.book_composition_permission.open = OpenPermission::Resuming { intent, candidates };
    assert!(env.book_deferred_open_wait_active());
    env.open_fullscreen(1, HistoryTrigger::UserChosen);
    assert_eq!(env.fullscreen_idx, Some(1));
    assert!(!env.book_deferred_open_wait_active());
    book_1040_assert_only_resolved_last_open(&env, 1);
    // More polling must not be needed to consume the callback or reopen it.
    env.poll_book_presentation_permission(&egui::Context::default());
    book_1040_assert_only_resolved_last_open(&env, 1);
    process.shutdown_and_join();
}

#[test]
fn book_1040_last_permission_same_unit_survivor_is_final_open() {
    let (mut env, _service, process) =
        book_1040_last_permission_fixture(&[3], crate::settings::SpreadMode::Ltr);
    let generation = env.items_generation;
    book_1040_assert_last_spread_unit(&mut env);
    let deferred = book_1040_last_deferred(&env);
    assert!(deferred.zip_dfs_continuation().is_none());
    book_1040_begin_last_permission(&mut env, 3, deferred);
    book_1040_poll_last_permission(&mut env, Some("b-target/003.png"));
    assert_eq!(env.fullscreen_idx, Some(2));
    assert_eq!(env.selected, Some(2));
    assert_eq!(env.items_generation, generation);
    book_1040_assert_only_resolved_last_open(&env, 2);
    process.shutdown_and_join();
}

#[test]
fn book_1040_last_permission_previous_unit_is_final_open() {
    let (mut env, _service, process) =
        book_1040_last_permission_fixture(&[2, 3], crate::settings::SpreadMode::Ltr);
    let generation = env.items_generation;
    book_1040_assert_last_spread_unit(&mut env);
    let deferred = book_1040_last_deferred(&env);
    book_1040_begin_last_permission(&mut env, 3, deferred);
    book_1040_poll_last_permission(&mut env, Some("b-target/002.png"));
    assert_eq!(env.fullscreen_idx, Some(1));
    assert_eq!(env.selected, Some(1));
    assert_eq!(env.items_generation, generation);
    book_1040_assert_only_resolved_last_open(&env, 1);
    let key = env.current_book_resume_key().unwrap();
    let writer = env.book_resume_writer.as_ref().unwrap();
    let saved = writer
        .read_position_after(&key.storage_key(), writer.watermarks().admitted)
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(saved.status.is_ok());
    let saved = saved.position.unwrap();
    assert_eq!(saved.page, 1);
    assert_eq!(
        saved.identity,
        crate::book_resume_db::PageIdentity::for_item(
            &env.items[1],
            env.effective_folder().as_deref(),
        )
    );
    process.shutdown_and_join();
}

#[test]
fn book_1040_last_projection_wait_opens_only_resolved_last_once() {
    let (mut env, service, process) =
        book_1040_last_permission_fixture(&[0], crate::settings::SpreadMode::Single);
    let deferred = book_1040_last_deferred(&env);
    let (deliver, reply) = book_1040_stage_last_projection(&mut env, &service);
    env.complete_deferred_book_composition_open(deferred);
    assert!(env.book_deferred_open_wait_active());
    assert!(env.fullscreen_idx.is_none());
    assert!(env.fullscreen_open_events_for_test.is_empty());
    deliver.send(Ok(reply)).unwrap();
    book_1040_poll_last_permission(&mut env, Some("b-target/004.png"));
    assert_eq!(env.fullscreen_idx, Some(2));
    book_1040_assert_only_resolved_last_open(&env, 2);
    process.shutdown_and_join();
}

#[cfg(windows)]
#[test]
fn section1069_last_immediate_attempt_with_pending_projection_keeps_tile_unchanged() {
    let (mut env, service, process) =
        book_1040_last_permission_fixture(&[], crate::settings::SpreadMode::Single);
    let (deliver, reply) = book_1040_stage_last_projection(&mut env, &service);
    let tile_deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    env.video_tile_mode_active = true;
    env.video_tile_reopen_pending = true;
    env.video_tile_reopen_deadline = Some(tile_deadline);
    let ctx = egui::Context::default();
    env.reopen_fullscreen_after_folder_nav_load_for_mode(
        &ctx,
        true,
        false,
        HistoryTrigger::UserChosen,
        crate::app::ViewerOpenAdoption::ContextContinuation,
        crate::app::BookOpenPosition::Last,
        crate::app::FolderNavMode::Fullscreen {
            landing: crate::app::FolderNavLanding::Last,
        },
    );
    assert!(env.book_deferred_open_wait_active());
    assert!(env.fullscreen_idx.is_none());
    assert!(env.fullscreen_open_events_for_test.is_empty());
    assert!(env.video_tile_mode_active);
    assert!(env.video_tile_reopen_pending);
    assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
    deliver.send(Ok(reply)).unwrap();
    book_1040_poll_last_permission(&mut env, Some("b-target/004.png"));
    assert_eq!(env.fullscreen_idx, Some(3));
    assert!(matches!(
        env.items[3],
        crate::grid_item::GridItem::ZipImage { .. }
    ));
    assert!(env.video_tile_mode_active);
    assert!(env.video_tile_reopen_pending);
    assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
    book_1040_assert_only_resolved_last_open(&env, 3);
    // The same fully prepared book now opens synchronously. Its ZipImage
    // destination must still be excluded, independently of the waiting case.
    env.fullscreen_idx = None;
    env.fullscreen_open_events_for_test.clear();
    let warm_deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    env.video_tile_reopen_deadline = Some(warm_deadline);
    env.reopen_fullscreen_after_folder_nav_load_for_mode(
        &ctx,
        true,
        false,
        HistoryTrigger::UserChosen,
        crate::app::ViewerOpenAdoption::ContextContinuation,
        crate::app::BookOpenPosition::Last,
        crate::app::FolderNavMode::Fullscreen {
            landing: crate::app::FolderNavLanding::Last,
        },
    );
    assert_eq!(
        env.fullscreen_idx,
        Some(3),
        "the prepared ZIP must open synchronously"
    );
    assert!(!env.book_deferred_open_wait_active());
    assert!(matches!(
        env.items[3],
        crate::grid_item::GridItem::ZipImage { .. }
    ));
    assert!(env.video_tile_mode_active);
    assert!(env.video_tile_reopen_pending);
    assert_eq!(env.video_tile_reopen_deadline, Some(warm_deadline));
    book_1040_assert_only_resolved_last_open(&env, 3);
    process.shutdown_and_join();
}

#[cfg(windows)]
#[test]
fn section1069_last_tile_projection_wait_restores_only_final_video_or_still() {
    // First represents Configured/FromStart. Archive projection is tested with
    // its actual ZIP rows, not synthetic Video rows in an Automatic reply:
    // Fresh + Automatic preserves the currently installed rows by contract.
    for last in [false, true] {
        let (mut env, service, process) =
            book_1040_last_permission_fixture(&[], crate::settings::SpreadMode::Single);
        let mut deferred = book_1040_last_deferred(&env);
        deferred.target =
            crate::app::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation);
        deferred.position = if last {
            crate::app::BookOpenPosition::Last
        } else {
            crate::app::BookOpenPosition::First
        };
        let (deliver, reply) = book_1040_stage_last_projection(&mut env, &service);
        assert!(
            reply
                .rows
                .items
                .iter()
                .all(|item| matches!(item, crate::grid_item::GridItem::ZipImage { .. }))
        );
        let tile_deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        env.video_tile_mode_active = true;
        env.video_tile_reopen_pending = true;
        env.video_tile_reopen_deadline = Some(tile_deadline);
        env.complete_deferred_book_composition_open(deferred);
        assert!(env.book_deferred_open_wait_active());
        assert!(env.fullscreen_idx.is_none());
        assert!(env.fullscreen_open_events_for_test.is_empty());
        assert!(env.video_tile_mode_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        deliver.send(Ok(reply)).unwrap();
        let expected_idx = if last { 3 } else { 0 };
        let expected_entry = if last {
            "b-target/004.png"
        } else {
            "b-target/001.png"
        };
        book_1040_poll_last_permission(&mut env, Some(expected_entry));
        assert_eq!(env.fullscreen_idx, Some(expected_idx));
        assert!(matches!(&env.items[expected_idx],
            crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == expected_entry));
        assert!(env.video_tile_mode_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        book_1040_assert_only_resolved_last_open(&env, expected_idx);
        process.shutdown_and_join();
    }
}

#[cfg(windows)]
#[test]
fn section1069_last_tile_hydration_wait_lands_on_video_without_restore() {
    use crate::app::list_order_virtual_tests::{
        TargetKind, assert_single_last_open, configure_previous_fixture, finish_reopen,
    };
    use crate::app::{ArchiveBookEntry, BookOpenPosition, DeferredFsTarget};

    for last in [false, true] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let (_, target, _) = configure_previous_fixture(&mut env, TargetKind::Folder);
        let video = target.join("004.mp4");
        // Only row recognition/adoption is tested; no native window or playback
        // verification is requested. The scanner sees a real disposable file.
        std::fs::write(&video, b"headless media fixture").unwrap();
        env.settings.file_type_visibility = Default::default();
        env.spread_mode = crate::settings::SpreadMode::Single;
        env.reading_flow = crate::settings::ReadingFlow::Paged;
        // AppTestEnv's directory loader settles scanning but deliberately leaves
        // the real identity/hydration completion queued until explicitly polled.
        env.load_folder(target.clone());
        assert!(env.sidecar_restore_active());
        assert!(env.fullscreen_idx.is_none());
        assert_eq!(env.items.len(), 4);
        assert!(matches!(&env.items[3], crate::grid_item::GridItem::Video(path) if path == &video));
        assert!(matches!(
            env.projection_recipe,
            crate::app::book_materialization::ProjectionRecipe::OrdinaryList
        ));
        assert!(env.composition_scope_domain().is_none());
        env.fullscreen_open_events_for_test.clear();
        let tile_deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let initial_active = !last;
        env.video_tile_mode_active = initial_active;
        env.video_tile_reopen_pending = true;
        env.video_tile_reopen_deadline = Some(tile_deadline);
        env.complete_deferred_book_composition_open(DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
            position: if last {
                BookOpenPosition::Last
            } else {
                BookOpenPosition::First
            },
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        });
        assert!(env.sidecar_restore_active());
        assert!(
            env.fullscreen_idx.is_none(),
            "hydration must defer the actual open"
        );
        assert!(env.fullscreen_open_events_for_test.is_empty());
        assert_eq!(env.video_tile_mode_active, initial_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        let ctx = egui::Context::default();
        finish_reopen(&mut env, &ctx);
        let expected_idx = if last { 3 } else { 0 };
        assert_eq!(env.fullscreen_idx, Some(expected_idx));
        assert!(matches!(&env.items[3], crate::grid_item::GridItem::Video(path) if path == &video));
        assert_eq!(
            matches!(
                env.items[expected_idx],
                crate::grid_item::GridItem::Video(_)
            ),
            last
        );
        assert_eq!(env.video_tile_mode_active, initial_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        if last {
            assert_single_last_open(&env, &target, expected_idx);
        } else {
            // A folder that mixes pages and media has no page-history position
            // (`current_reading_history_page_position` stops at the video row),
            // so the still landing records only the single accepted open.
            assert_eq!(
                env.fullscreen_open_events_for_test.as_slice(),
                &[crate::app::FullscreenOpenTestEvent::Accepted {
                    source: Some(target.clone()),
                    index: expected_idx,
                    history_trigger: HistoryTrigger::UserChosen,
                }]
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn section1069_last_tile_permission_wait_clears_tile_for_final_still() {
    // Keep the existing test name so the focused filter remains stable. A
    // permission-wait landing now preserves the tile, just like Configured.
    for last in [false, true] {
        let (mut env, _service, process) =
            book_1040_last_permission_fixture(&[3], crate::settings::SpreadMode::Single);
        let mut deferred = book_1040_last_deferred(&env);
        if !last {
            deferred.position = crate::app::BookOpenPosition::First;
        }
        let tile_deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        env.video_tile_mode_active = true;
        env.video_tile_reopen_pending = true;
        env.video_tile_reopen_deadline = Some(tile_deadline);
        book_1040_begin_last_permission(&mut env, if last { 3 } else { 0 }, deferred);
        assert!(env.fullscreen_idx.is_none());
        assert!(env.video_tile_mode_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        let (index, entry) = if last {
            (2, "b-target/003.png")
        } else {
            (0, "b-target/001.png")
        };
        book_1040_poll_last_permission(&mut env, Some(entry));
        assert_eq!(env.fullscreen_idx, Some(index));
        assert!(env.video_tile_mode_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        book_1040_assert_only_resolved_last_open(&env, index);
        process.shutdown_and_join();
    }
}

#[cfg(windows)]
#[test]
fn section1069_last_tile_projection_close_drops_restore_intent() {
    // There is no restoration intent in the deferred payload. Closing either
    // kind of waiting request cannot change the existing tile companion state.
    for last in [false, true] {
        let (mut env, service, process) =
            book_1040_last_permission_fixture(&[], crate::settings::SpreadMode::Single);
        let mut deferred = book_1040_last_deferred(&env);
        if !last {
            deferred.position = crate::app::BookOpenPosition::First;
        }
        let tile_deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        env.video_tile_mode_active = true;
        env.video_tile_reopen_pending = true;
        env.video_tile_reopen_deadline = Some(tile_deadline);
        let (deliver, reply) = book_1040_stage_last_projection(&mut env, &service);
        env.complete_deferred_book_composition_open(deferred);
        assert!(env.book_deferred_open_wait_active());
        assert!(env.fullscreen_idx.is_none());
        assert!(env.video_tile_mode_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        env.finish_fullscreen_navigation_for_true_close();
        assert!(!env.book_deferred_open_wait_active());
        deliver.send(Ok(reply)).unwrap();
        let ctx = egui::Context::default();
        env.poll_book_composition_read(&ctx);
        env.poll_book_presentation_permission(&ctx);
        assert!(env.fullscreen_idx.is_none());
        assert!(env.fullscreen_open_events_for_test.is_empty());
        assert!(env.video_tile_mode_active);
        assert!(env.video_tile_reopen_pending);
        assert_eq!(env.video_tile_reopen_deadline, Some(tile_deadline));
        process.shutdown_and_join();
    }
}

#[test]
fn book_1040_last_hidden_volume_finishes_without_dfs_continuation() {
    for stage in ["permission", "empty_projection", "reprojection"] {
        let (mut env, service, process) =
            book_1040_last_permission_fixture(&[0, 1, 2, 3], crate::settings::SpreadMode::Single);
        let deferred = book_1040_last_deferred(&env);
        let ctx = egui::Context::default();
        env.begin_fs_folder_navigation_sequence(&ctx, 0);
        assert!(env.fs_nav_is_locked());
        if stage == "empty_projection" {
            book_1040_adopt_last_projection(&mut env, &service);
            env.complete_deferred_book_composition_open(deferred);
        } else {
            book_1040_begin_last_permission(&mut env, 3, deferred);
            if stage == "reprojection" {
                book_1040_adopt_last_projection(&mut env, &service);
            }
        }
        book_1040_poll_last_permission(&mut env, None);
        assert!(env.fullscreen_idx.is_none(), "{stage}");
        assert!(!env.fs_nav_is_locked(), "{stage}");
        assert!(
            !env.sidecar_restore_navigation_fullscreen_wait_active(),
            "{stage}"
        );
        assert_eq!(env.pending_folder_nav_steps_for_test(), 0);
        assert!(env.folder_nav_pending.is_none());
        assert!(
            env.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("この巻には表示できるページがありません")
        );
        process.shutdown_and_join();
    }
}

#[test]
fn book_1040_last_permission_cancel_and_other_book_open_do_not_leak() {
    for retirement in ["cancel", "true_close", "other_book"] {
        for resume in [false, true] {
            let (mut env, service, process) =
                book_1040_last_permission_fixture(&[], crate::settings::SpreadMode::Single);
            let other = env.tmp.path().join("ordinary-next-book");
            std::fs::create_dir(&other).unwrap();
            for name in ["001.png", "002.png", "003.png"] {
                image::RgbImage::new(8, 12).save(other.join(name)).unwrap();
            }
            env.settings.auto_fullscreen_image_folders = false;
            env.settings.apply_default_spread_to_plain_folders = true;
            env.settings.default_spread_mode = crate::settings::SpreadMode::Single;
            let writer = env.book_resume_writer.as_ref().unwrap();
            assert!(writer.record(&other, 1, None));
            let saved = writer
                .read_position_after(
                    &crate::path_key::normalize(&other),
                    writer.watermarks().admitted,
                )
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            assert!(saved.status.is_ok());
            assert_eq!(
                saved.position.as_ref().map(|position| position.page),
                Some(1)
            );

            let deferred = book_1040_last_deferred(&env);
            let scope = match &deferred.target {
                crate::app::DeferredFsTarget::CurrentArchiveBook(target) => target.scope.clone(),
                _ => unreachable!(),
            };
            let ctx = egui::Context::default();
            env.begin_fs_folder_navigation_sequence(&ctx, 0);
            book_1040_begin_last_permission(&mut env, 3, deferred);
            match retirement {
                "cancel" => env.cancel_pending_folder_nav(),
                "true_close" => env.finish_fullscreen_navigation_for_true_close(),
                _ => env.load_folder_and_finish_for_test(other.clone()),
            }
            assert!(matches!(
                env.book_composition_permission.open,
                OpenPermission::Idle
            ));
            assert!(!env.book_deferred_open_wait_active());
            assert!(env.fs_nav_after_pdf_enumerate.is_none());
            assert!(!env.fs_nav_is_locked());

            // This FIFO acknowledgement waits for the retired request's real
            // candidate check. Polling afterward cannot re-adopt its reply.
            service
                .prepare(
                    scope,
                    PageDomain::ArchiveLevel {
                        prefix: "b-target".into(),
                    },
                )
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .status
                .unwrap();
            env.poll_book_presentation_permission(&ctx);
            assert!(env.fullscreen_idx.is_none(), "{retirement}");
            assert!(matches!(
                env.book_composition_permission.open,
                OpenPermission::Idle
            ));

            if retirement != "other_book" {
                env.load_folder_and_finish_for_test(other.clone());
            }
            env.finish_page_identity_preparation_for_test();
            env.complete_deferred_book_composition_open(DeferredFsReopen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                history_trigger: HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: crate::app::DeferredFsTarget::First(
                    crate::app::ArchiveBookEntry::Activation,
                ),
                position: resume.into(),
                from_explicit_open: false,
                preserve_after_password_prompt: false,
            });
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while env.fullscreen_idx.is_none()
                || env.sidecar_restore_active()
                || env.book_composition.is_pending()
                || env.book_composition_permission.pending()
            {
                env.poll_sidecar_restore(&ctx);
                env.poll_book_composition_read(&ctx);
                assert!(
                    std::time::Instant::now() < deadline,
                    "ordinary deferred open did not finish: {retirement}, resume={resume}"
                );
                std::thread::yield_now();
            }
            assert_eq!(env.effective_folder().as_ref(), Some(&other));
            assert!(env.zip_nav.is_none());
            assert_eq!(
                env.fullscreen_idx,
                Some(if resume { 1 } else { 0 }),
                "{retirement}, resume={resume}"
            );
            assert!(!env.book_deferred_open_wait_active());
            process.shutdown_and_join();
        }
    }
}

#[test]
fn book_1040_last_reprojection_requalifies_new_endpoint() {
    for remove_composition in [false, true] {
        let (mut env, service, process) =
            book_1040_last_permission_fixture(&[], crate::settings::SpreadMode::Single);
        let root = env.effective_folder().unwrap();
        let scope = crate::book_scope::BookScopeKey::archive(&root, &["b-target".into()]).unwrap();
        let domain = PageDomain::ArchiveLevel {
            prefix: "b-target".into(),
        };
        let page = |name: &str| CompositionPageRef::ArchiveEntry {
            entry_name: name.into(),
        };
        let reordered = || {
            BookComposition::new(
                ReadingDirection::Ltr,
                ["003", "001", "004", "002"]
                    .map(|name| page(&format!("b-target/{name}.png")))
                    .into(),
            )
        };
        if remove_composition {
            service
                .save(scope.clone(), domain.clone(), reordered())
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .status
                .unwrap();
            book_1040_adopt_last_projection(&mut env, &service);
            assert!(
                matches!(&env.items[3], crate::grid_item::GridItem::ZipImage { entry_name, .. }
                    if entry_name == "b-target/002.png")
            );
        }
        // Start a real candidate read even when the current manifest can already
        // prove permission. Its Checking owner must survive both projection kinds.
        let deferred = book_1040_last_deferred(&env);
        book_1040_begin_last_permission(&mut env, 3, deferred);
        if remove_composition {
            service
                .remove(scope, domain)
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .status
                .unwrap();
        } else {
            let mut composition = reordered();
            composition.hidden_pages.push(page("b-target/004.png"));
            service
                .save(scope, domain, composition)
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .status
                .unwrap();
        }
        let generation = env.items_generation;
        book_1040_adopt_last_projection(&mut env, &service);
        assert_ne!(env.items_generation, generation);
        let (expected, index) = if remove_composition {
            ("b-target/004.png", 3)
        } else {
            ("b-target/002.png", 2)
        };
        book_1040_poll_last_permission(&mut env, Some(expected));
        assert_eq!(env.fullscreen_idx, Some(index));
        assert_eq!(env.selected, Some(index));
        process.shutdown_and_join();
    }
}

#[test]
fn section1675_inner_resume_hidden_saved_reprojection_defers_fallback_until_adoption_finishes() {
    use crate::app::{
        ArchiveBookEntry, ArchiveBookTarget, BookOpenPosition, BookResumeRead, DeferredFsTarget,
        book_composition_runtime::{
            BookCompositionSource, BookProjectionReply, ProjectionOrigin, ViewerBookComposition,
        },
        book_materialization::{
            BookScope, ProjectionRecipe, materialize_archive_level, project_archive_composition,
        },
        file_type_resume::PreparedPageIdentityIndex,
    };
    use crate::book_resume_db::{PageIdentity, ReadingMeterValue, ReadingPosition};
    use crate::book_resume_key::BookResumeKey;
    use crate::grid_item::{GridItem, ThumbnailState};
    use std::{
        io::Write,
        sync::Arc,
        time::{Duration, Instant},
    };

    for (checking, entry) in [false, true].into_iter().flat_map(|checking| {
        [
            ArchiveBookEntry::Activation,
            ArchiveBookEntry::Dfs(BookDfsContinuation::Navigation { forward: true }),
        ]
        .map(move |entry| (checking, entry))
    }) {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        env.settings.detached_viewer_open_images_in_window = false;
        let root = env.tmp.path().join("resume-hidden-reprojection.zip");
        let names = [
            "chapter/001.png",
            "chapter/002.png",
            "chapter/003.png",
            "sibling/001.png",
        ];
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(8, 12)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
        for name in names {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(png.get_ref()).unwrap();
        }
        writer.finish().unwrap();
        let tree = Arc::new(crate::zip_tree::ZipTree::build(
            root.clone(),
            names
                .into_iter()
                .map(|name| crate::zip_loader::ZipImageEntry {
                    entry_name: name.into(),
                    uncompressed_size: 0,
                    mtime: 0,
                    container_ancestry: vec![],
                })
                .collect(),
        ));
        let prefix = vec!["chapter".to_owned()];
        let (items, metas) = materialize_archive_level(
            &tree,
            &prefix,
            crate::app::BOOK_READING_PAGE_ORDER,
            Some(&env.settings.grid_display_order),
        );
        env.current_folder = Some(root.clone());
        env.zip_nav =
            Some(crate::zip_tree::ZipNavState::restore_prefix(tree.clone(), "chapter").unwrap());
        env.items = items.clone();
        env.image_metas = metas.clone();
        env.thumbnails = vec![ThumbnailState::Pending; items.len()];
        env.visible_indices = (0..items.len()).collect();
        let policy = env.settings.file_type_visibility.clone();
        env.page_identity_index = Arc::new(PreparedPageIdentityIndex::prepare(
            &items,
            Some(&root),
            policy.clone(),
        ));
        env.projection_recipe = ProjectionRecipe::Book(BookScope::Archive {
            logical_root: root.clone(),
            prefix: prefix.clone(),
        });
        env.spread_mode = crate::settings::SpreadMode::Single;
        env.fullscreen_idx = Some(1);
        env.selected = Some(1);
        let scope = crate::book_scope::BookScopeKey::archive(&root, &prefix).unwrap();
        let key = BookResumeKey::archive(&root, &prefix).unwrap();
        let saved = ReadingPosition {
            page: 1,
            identity: PageIdentity::for_item(&items[1], Some(&root)),
        };

        // The request already froze 002 at its fence. A later writer snapshot
        // points at visible 003, and must not be read during refusal/fallback.
        assert!(env.persist_book_resume_key_with_identity(
            key.clone(),
            2,
            ReadingMeterValue::new(3, 3),
            PageIdentity::for_item(&items[2], Some(&root))
        ));
        let resume_writer = env.book_resume_writer.as_ref().unwrap();
        let cutoff = resume_writer.watermarks().admitted;
        let latest = resume_writer
            .read_position_after(&key.storage_key(), cutoff)
            .recv_timeout(Duration::from_secs(30))
            .unwrap();
        latest.status.unwrap();
        assert_eq!(
            latest.position.unwrap().identity,
            PageIdentity::for_item(&items[2], Some(&root))
        );

        let pages = names[..3]
            .iter()
            .map(|entry_name| CompositionPageRef::ArchiveEntry {
                entry_name: (*entry_name).into(),
            })
            .collect();
        let mut composition = BookComposition::new(ReadingDirection::Ltr, pages);
        composition
            .hidden_pages
            .push(CompositionPageRef::ArchiveEntry {
                entry_name: names[1].into(),
            });
        let (service, process) =
            BookCompositionService::spawn_at(env.tmp.path().join("resume-hidden-data"), None)
                .unwrap();
        service
            .save(
                scope.clone(),
                PageDomain::ArchiveLevel {
                    prefix: scope.level_prefix.clone(),
                },
                composition,
            )
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        env.install_book_composition_runtime(service.clone());
        let snapshot = service.snapshot();
        let record = snapshot.rows[&scope.storage_key()].clone();
        let token = snapshot.token_for(&scope);
        let rows = project_archive_composition(
            &tree,
            &root,
            &prefix,
            (items, metas),
            crate::app::BOOK_READING_PAGE_ORDER,
            Some(&env.settings.grid_display_order),
            policy,
            token,
            Some(&record.composition),
        )
        .unwrap();
        assert_eq!(rows.items.len(), 2);
        let context_id = env.spread_shift_context_id().serial();
        let generation = env.items_generation;
        env.book_composition_permission.bind(context_id, generation);
        let candidates = env
            .book_target_presentation_demand(1)
            .into_iter()
            .map(|occurrence| {
                let candidate = env.presentation_candidate(occurrence.item_index).unwrap();
                let correlation = env
                    .book_composition_permission
                    .correlation(occurrence, &candidate);
                let permission =
                    crate::book_composition::candidate_permission(&snapshot, &candidate).unwrap();
                assert!(matches!(permission, CandidatePermission::Hidden(_)));
                OpenCandidate {
                    correlation,
                    candidate,
                    state: OpenCandidateState::Complete(permission),
                }
            })
            .collect();
        let intent = OpenIntent {
            context_id,
            items_generation: generation,
            idx: 1,
            history_trigger: HistoryTrigger::UserChosen,
            materialization: FsOpenMaterialization::Eager,
            contract: FsPageLoadContract::Sequential,
            landing: None,
            purpose: BookTargetPurpose::Explicit,
            route: BookTargetRoute::DeferredBook(Box::new(DeferredFsReopen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                history_trigger: HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: DeferredFsTarget::CurrentArchiveBook(ArchiveBookTarget {
                    requested_prefix: "chapter".into(),
                    scope: scope.clone(),
                    entry,
                }),
                position: BookOpenPosition::Saved(BookResumeRead::Captured {
                    key,
                    position: Some(saved),
                }),
                from_explicit_open: matches!(entry, ArchiveBookEntry::Activation),
                preserve_after_password_prompt: false,
            })),
            navigation_origin: Vec::new(),
        };
        env.book_composition_permission.open = if checking {
            OpenPermission::Checking { intent, candidates }
        } else {
            OpenPermission::Ready { intent, candidates }
        };
        let (deliver, receiver) = mpsc::channel();
        assert!(
            deliver
                .send(Ok(BookProjectionReply {
                    trace: CompositionTrace::default(),
                    rows,
                    landing: None,
                    rotations: HashMap::new(),
                    rotation_invalidation_revision: env.rotation_cache.invalidation_revision(),
                    edits: None,
                    automatic_preferences: None,
                    refresh_landings: HashMap::new(),
                    saved_trim: None,
                }))
                .is_ok()
        );
        env.book_composition = ViewerBookComposition::Projecting {
            scope,
            token,
            record: Some(record),
            source: BookCompositionSource::Archive {
                tree,
                prefix: prefix.clone(),
                display_prefix: prefix,
            },
            generation,
            origin: Box::new(ProjectionOrigin::Fresh),
            receiver,
        };
        let ctx = egui::Context::default();
        env.fs_feedback_toast = None;
        // Activation can retain a shown main reader when its grid lives alongside
        // linked F12. Both it and DFS must survive the same adoption tail, which
        // used to open the fallback in remap and then close it with landing=None.
        env.poll_book_composition_read(&ctx);
        assert!(
            env.fullscreen_idx.is_some() || env.book_deferred_open_wait_active(),
            "adoption must retain either the accepted fallback or its request: checking={checking} entry={entry:?}"
        );
        // A current projection often qualifies synchronously, but a service
        // snapshot/metadata gate may still require its normal worker completion.
        let deadline = Instant::now() + Duration::from_secs(30);
        while !matches!(env.fullscreen_idx.and_then(|index| env.items.get(index)), Some(GridItem::ZipImage { entry_name, .. }) if entry_name == "chapter/001.png")
        {
            env.poll_sidecar_restore(&ctx);
            env.poll_book_composition_read(&ctx);
            env.poll_fs_nav_lock(&ctx);
            assert!(
                Instant::now() < deadline,
                "fallback did not finish: checking={checking} entry={entry:?}"
            );
            std::thread::yield_now();
        }
        assert_eq!(env.selected, env.fullscreen_idx);
        assert!(
            env.fs_feedback_toast
                .as_ref()
                .expect("saved hidden position is explained")
                .0
                .contains("非表示")
        );
        let accepted = (
            env.fullscreen_idx,
            env.items_generation,
            env.last_book_resume.clone(),
        );
        env.fs_feedback_toast = None;
        env.poll_book_composition_read(&ctx);
        env.poll_book_presentation_permission(&ctx);
        assert_eq!(
            (
                env.fullscreen_idx,
                env.items_generation,
                env.last_book_resume.clone()
            ),
            accepted
        );
        assert!(
            env.fs_feedback_toast.is_none(),
            "the consumed refusal must not notify again"
        );
        process.shutdown_and_join();
    }
}

#[test]
fn slideshow_handler_preserves_selection_and_timer_while_hidden_target_is_qualified() {
    use crate::book_composition::{
        PageDomain, ReadingDirection,
        fixtures::{document_page, four_page_book},
    };
    use crate::grid_item::ThumbnailState;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    for stop_mode in 0..3 {
        let stop_while_checking = stop_mode != 0;
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let root = env.tmp.path().join("slideshow-permission.pdf");
        std::fs::write(&root, b"fixture: permission precedes page decode").unwrap();
        env.items = (0..3)
            .map(|page_num| crate::grid_item::GridItem::PdfPage {
                pdf_path: root.clone(),
                page_num,
                content_type: None,
            })
            .collect();
        env.thumbnails = vec![ThumbnailState::Pending; 3];
        env.image_metas = vec![None; 3];
        env.visible_indices = vec![0, 1, 2];
        env.items_generation += 1;
        env.current_folder = None;
        env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::OrdinaryList;
        env.page_identity_index = Arc::new(
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                &env.items,
                Some(&root),
                env.settings.file_type_visibility.clone(),
            ),
        );
        env.spread_mode = crate::settings::SpreadMode::Single;
        env.fullscreen_idx = Some(0);
        env.selected = Some(0);
        env.grid_scroll.set_reveal_requested(false);
        env.slideshow_playing = true;
        env.slideshow_anchor_idx = Some(0);
        let old_timer = Instant::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap();
        env.slideshow_next_at = old_timer;
        let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
        let (service, process) = BookCompositionService::spawn_at(
            env.tmp.path().join("slideshow-permission-data"),
            None,
        )
        .unwrap();
        let mut record = four_page_book(ReadingDirection::Ltr);
        record.hidden_pages.push(document_page(1));
        service
            .save(scope, PageDomain::Document, record)
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        env.install_book_composition_runtime(service.clone());
        let context_id = env.spread_shift_context_id().serial();
        let generation = env.items_generation;
        env.book_composition_permission.bind(context_id, generation);
        let ctx = egui::Context::default();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.advance_slideshow(ctx, 0)
        })
        .drop_without_applying_deltas();
        assert_eq!(
            (
                env.fullscreen_idx,
                env.selected,
                env.grid_scroll.reveal_requested(),
                env.slideshow_anchor_idx,
                env.slideshow_next_at
            ),
            (Some(0), Some(0), false, Some(0), old_timer)
        );
        let state = std::mem::take(&mut env.book_composition_permission.open);
        let OpenPermission::Checking {
            intent,
            mut candidates,
        } = state
        else {
            panic!("actual slideshow handler admits a typed B request");
        };
        assert_eq!(intent.idx, 1);
        assert!(matches!(
            intent.route,
            BookTargetRoute::Slideshow { slice: None }
        ));
        assert_eq!(candidates.len(), 1);
        let OpenCandidateState::Checking(receiver) = &candidates[0].state else {
            panic!("candidate B receiver");
        };
        let hidden_reply = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(hidden_reply.correlation, candidates[0].correlation);
        assert!(matches!(
            &hidden_reply.status,
            Ok(CandidatePermission::Hidden(_))
        ));
        let (deliver, receiver) = mpsc::channel();
        candidates[0].state = OpenCandidateState::Checking(receiver);
        env.book_composition_permission.open = OpenPermission::Checking { intent, candidates };
        if stop_while_checking {
            assert!(env.stop_slideshow_playback());
            if stop_mode == 2 {
                env.begin_slideshow_playback();
            }
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                env.poll_book_presentation_permission(ctx)
            })
            .drop_without_applying_deltas();
            assert!(deliver.send(hidden_reply).is_err());
            assert!(matches!(
                env.book_composition_permission.open,
                OpenPermission::Idle
            ));
            assert_eq!((env.fullscreen_idx, env.selected), (Some(0), Some(0)));
            if stop_mode == 1 {
                assert_eq!(env.slideshow_next_at, old_timer);
            }
            assert_eq!(env.slideshow_playing, stop_mode == 2);
        } else {
            deliver.send(hidden_reply).unwrap();
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                env.poll_book_presentation_permission(ctx)
            })
            .drop_without_applying_deltas();
            assert_eq!(
                (
                    env.fullscreen_idx,
                    env.selected,
                    env.grid_scroll.reveal_requested(),
                    env.slideshow_anchor_idx,
                    env.slideshow_next_at
                ),
                (Some(0), Some(0), false, Some(0), old_timer)
            );
            let pending = match &env.book_composition_permission.open {
                OpenPermission::Checking { candidates, .. } => candidates
                    .iter()
                    .map(|candidate| candidate.correlation.clone())
                    .collect::<Vec<_>>(),
                _ => panic!("C checking request"),
            };
            let sequence = env.book_composition_permission.sequence;
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                env.advance_slideshow(ctx, 0)
            })
            .drop_without_applying_deltas();
            assert!(
                matches!(&env.book_composition_permission.open, OpenPermission::Checking { intent, candidates } if intent.idx == 2 && candidates.iter().map(|candidate| candidate.correlation.clone()).collect::<Vec<_>>() == pending)
            );
            assert_eq!(
                env.book_composition_permission.sequence, sequence,
                "expired timer reentry cannot replace the in-flight qualified skip cursor"
            );
            assert_eq!(
                (env.fullscreen_idx, env.selected, env.slideshow_next_at),
                (Some(0), Some(0), old_timer)
            );
            let state = std::mem::take(&mut env.book_composition_permission.open);
            let OpenPermission::Checking {
                intent,
                mut candidates,
            } = state
            else {
                panic!("hidden B admits a fresh candidate episode for visible C");
            };
            assert_eq!(intent.idx, 2);
            for candidate in &mut candidates {
                let OpenCandidateState::Checking(receiver) = &candidate.state else {
                    panic!("new candidate receiver");
                };
                let reply = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
                assert_eq!(reply.correlation, candidate.correlation);
                let (deliver, receiver) = mpsc::channel();
                deliver.send(reply).unwrap();
                candidate.state = OpenCandidateState::Checking(receiver);
            }
            env.book_composition_permission.open = OpenPermission::Checking { intent, candidates };
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                env.poll_book_presentation_permission(ctx)
            })
            .drop_without_applying_deltas();
            assert_eq!(env.fullscreen_idx, Some(2));
            assert_eq!(env.selected, Some(2));
            assert!(env.slideshow_playing);
            assert_eq!(env.slideshow_anchor_idx, Some(2));
            assert!(env.slideshow_next_at > old_timer);
        }
        process.shutdown_and_join();
    }
}

#[test]
fn same_page_slideshow_qualifies_requested_half_before_slice_and_timer_effects() {
    use crate::{book_composition::PageDomain, grid_item::ThumbnailState, page_split::PageSlice};
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    for stop_while_checking in [false, true] {
        let mut env = crate::app::tests::phase_c_support::setup_app();
        let root = env.tmp.path().join("slideshow-split-permission.pdf");
        std::fs::write(
            &root,
            b"fixture: candidate admission does not decode images",
        )
        .unwrap();
        env.items = vec![crate::grid_item::GridItem::PdfPage {
            pdf_path: root.clone(),
            page_num: 0,
            content_type: None,
        }];
        env.thumbnails = vec![ThumbnailState::Pending];
        env.image_metas = vec![None];
        env.visible_indices = vec![0];
        env.items_generation += 1;
        env.current_folder = None;
        env.projection_recipe = crate::app::book_materialization::ProjectionRecipe::OrdinaryList;
        env.page_identity_index = Arc::new(
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                &env.items,
                Some(&root),
                env.settings.file_type_visibility.clone(),
            ),
        );
        env.spread_mode = crate::settings::SpreadMode::SplitLtr;
        env.record_page_dims_for_spread(0, (2000, 1000));
        env.rotation_cache
            .insert(0, crate::rotation_db::Rotation::None);
        env.fullscreen_idx = Some(0);
        env.fullscreen_page_slice = PageSlice::Left;
        env.selected = Some(0);
        env.grid_scroll.set_reveal_requested(false);
        env.slideshow_playing = true;
        env.slideshow_anchor_idx = Some(0);
        let old_timer = Instant::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap();
        env.slideshow_next_at = old_timer;
        let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
        let (service, process) =
            BookCompositionService::spawn_at(env.tmp.path().join("slideshow-split-data"), None)
                .unwrap();
        // This regression exercises the asynchronous requested-half owner.
        // A row-free book now qualifies immediately from the snapshot instead.
        service
            .save(
                scope,
                PageDomain::Document,
                BookComposition::new(
                    ReadingDirection::Ltr,
                    vec![CompositionPageRef::PdfPage { page_num: 0 }],
                ),
            )
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        env.install_book_composition_runtime(service);
        let left = PresentationOccurrence {
            item_index: 0,
            navigation_anchor: 0,
            role: PresentationRole::Navigation,
            slice: PresentationSlice::Left,
            slot: PresentationSlot::Center,
        };
        let right = PresentationOccurrence {
            slice: PresentationSlice::Right,
            ..left
        };
        env.install_allowed_presentation_for_test(&[left]);
        let original_generation = env.items_generation;
        let original_items = env.items.clone();
        assert_eq!(
            env.book_presentation_current(&[left]),
            PresentationDecision::Allowed(vec![true])
        );
        assert_eq!(
            env.book_presentation_current(&[right]),
            PresentationDecision::Checking
        );
        let ctx = egui::Context::default();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.advance_slideshow(ctx, 0)
        })
        .drop_without_applying_deltas();
        assert_eq!(
            (
                env.fullscreen_page_slice,
                env.selected,
                env.grid_scroll.reveal_requested(),
                env.slideshow_anchor_idx,
                env.slideshow_next_at
            ),
            (PageSlice::Left, Some(0), false, Some(0), old_timer)
        );
        let state = std::mem::take(&mut env.book_composition_permission.open);
        let OpenPermission::Checking {
            intent,
            mut candidates,
        } = state
        else {
            panic!("same-page flip owns a new requested-half qualification");
        };
        assert!(matches!(
            &intent.route,
            BookTargetRoute::Slideshow {
                slice: Some(PageSlice::Right)
            }
        ));
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            candidates[0].occurrence(),
            right,
            "the existing Left proof cannot qualify the requested Right half"
        );
        let correlation = candidates[0].correlation.clone();
        let OpenCandidateState::Checking(receiver) = &candidates[0].state else {
            panic!("requested-half worker receiver");
        };
        let reply = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(reply.correlation, correlation);
        assert!(matches!(
            &reply.status,
            Ok(CandidatePermission::Allowed(Some(_)))
        ));
        let (deliver, receiver) = mpsc::channel();
        candidates[0].state = OpenCandidateState::Checking(receiver);
        env.book_composition_permission.open = OpenPermission::Checking { intent, candidates };
        let sequence = env.book_composition_permission.sequence;
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            env.advance_slideshow(ctx, 0)
        })
        .drop_without_applying_deltas();
        assert_eq!(env.book_composition_permission.sequence, sequence);
        assert!(
            matches!(&env.book_composition_permission.open, OpenPermission::Checking { candidates, .. } if candidates[0].correlation == correlation)
        );
        assert_eq!(
            (env.fullscreen_page_slice, env.slideshow_next_at),
            (PageSlice::Left, old_timer)
        );
        if stop_while_checking {
            assert!(env.stop_slideshow_playback());
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                env.poll_book_presentation_permission(ctx)
            })
            .drop_without_applying_deltas();
            assert!(deliver.send(reply).is_err());
            assert!(matches!(
                env.book_composition_permission.open,
                OpenPermission::Idle
            ));
            assert_eq!(
                (
                    env.fullscreen_page_slice,
                    env.selected,
                    env.slideshow_next_at
                ),
                (PageSlice::Left, Some(0), old_timer)
            );
            assert_eq!(
                env.book_presentation_current(&[right]),
                PresentationDecision::Checking
            );
        } else {
            deliver.send(reply).unwrap();
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                env.poll_book_presentation_permission(ctx)
            })
            .drop_without_applying_deltas();
            assert_eq!(env.fullscreen_idx, Some(0));
            assert_eq!(env.fullscreen_page_slice, PageSlice::Right);
            assert_eq!(
                env.items_generation, original_generation,
                "a same-source half change never rematerializes the source"
            );
            assert_eq!(env.items, original_items);
            assert_eq!(env.current_folder, None);
            assert!(matches!(
                env.projection_recipe,
                crate::app::book_materialization::ProjectionRecipe::OrdinaryList
            ));
            assert_eq!(env.spread_mode, crate::settings::SpreadMode::SplitLtr);
            assert_eq!(env.selected, Some(0));
            assert!(env.grid_scroll.reveal_requested());
            assert!(env.slideshow_playing);
            assert!(env.slideshow_next_at > old_timer);
            assert!(!env.has_book_slideshow_continuation());
            assert_eq!(
                env.book_presentation_current(&[right]),
                PresentationDecision::Allowed(vec![true]),
                "exact requested-half receipt is adopted before display/timer effects"
            );
        }
        process.shutdown_and_join();
    }
}

#[cfg(windows)]
#[test]
fn browser818_open_owner_composition_requalification_preserves_overlay_and_exact_selection() {
    let intent = crate::app::external_open::ViewerOpenIntent::ExternalView {
        placement: Some(crate::detached_window_geometry::PhysicalWindowPlacement {
            outer: crate::detached_window_geometry::PhysicalRect {
                left: 10,
                top: 20,
                right: 810,
                bottom: 620,
            },
            maximized: false,
        }),
        main_return: crate::app::external_open::MainReturn::Keep,
    };
    for hidden in [false, true] {
        realmachine50_composition_open_recheck(
            false,
            hidden,
            Some(crate::app::ViewerOpenRequest::new(intent)),
        );
    }
}
