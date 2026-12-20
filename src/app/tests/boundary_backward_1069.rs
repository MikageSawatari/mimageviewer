//! Backward boundary requests use the existing physical/virtual book landing owner.
use super::*;
use crate::app::list_order_virtual_tests::{
    TargetKind, assert_single_last_open, book_1053_seed_resume, configure_previous_fixture,
    finish_reopen, replace_pdf_preflight, wait_for_folder_result,
};

fn enable(app: &mut App) {
    app.settings.fullscreen_manual_nav_wrap = false;
    app.settings.fullscreen_manual_nav_advance_folder = true;
    app.settings.fullscreen_manual_nav_advance_backward = true;
    app.settings.page_turn_animation_enabled = false;
}

fn previous(app: &mut App, ctx: &egui::Context) {
    let idx = app.fullscreen_idx.expect("source first page");
    let nav = app.spread_page_nav(-1);
    app.handle_fs_navigation(ctx, false, false, None, None, None, nav, None, idx);
}

#[test]
fn section1069_physical_previous_folder_zip_pdf_cached_archive_land_once_at_end() {
    for kind in [
        TargetKind::Folder,
        TargetKind::Zip,
        TargetKind::BranchZip,
        TargetKind::ColdPdf,
        TargetKind::WarmPdf,
        TargetKind::CachedArchive,
    ] {
        for resume in [false, true] {
            let mut env = phase_c_support::setup_app();
            let (source, target, _) = configure_previous_fixture(&mut env, kind);
            // Reuse the virtual fixture's real files, but traverse the physical order.
            let current = source.with_file_name("z-source");
            std::fs::rename(&source, &current).unwrap();
            env.load_folder_and_finish_for_test(current);
            env.finish_page_identity_preparation_for_test();
            env.fullscreen_idx = Some(0);
            env.fullscreen_open_events_for_test.clear();
            book_1053_seed_resume(&env, &target, Some(0));
            env.settings.book_nav_resume = if resume {
                crate::settings::ResumeMode::Resume
            } else {
                crate::settings::ResumeMode::FromStart
            };
            enable(&mut env);
            let ctx = egui::Context::default();
            previous(&mut env, &ctx);
            let pending = env
                .folder_nav_pending
                .as_ref()
                .expect("backward physical worker");
            assert!(!pending.forward);
            assert!(
                pending
                    .mode
                    .book_position()
                    .is_some_and(BookOpenPosition::is_last)
            );
            assert!(env.inflight_fullscreen_folder_nav_mode(false).is_none());
            assert!(matches!(env.fs_holdover_tex.as_deref(),
                Some(FsHoldover::NavigationSequence(sequence))
                    if matches!(sequence.purpose, FsNavigationPurpose::SingleBookNavigation(
                        BookNavigationAdmission::ExplicitLast))));
            let result = wait_for_folder_result(&mut env, &ctx);
            assert_eq!(result.target.as_ref().unwrap().logical_source(), target);
            env.apply_folder_nav_result(&ctx, result);
            env.settle_open_path_classification_for_test();
            if matches!(kind, TargetKind::ColdPdf | TargetKind::WarmPdf) {
                replace_pdf_preflight(&mut env);
            }
            finish_reopen(&mut env, &ctx);
            let first = env.get_nav_indices()[0];
            let end = env.fullscreen_boundary_jump_target(first, true).unwrap();
            assert_eq!(env.fullscreen_idx, Some(end), "{kind:?}, resume={resume}");
            assert_eq!(end, 2, "{kind:?}");
            assert_single_last_open(&env, &target, end);
            assert!(env.fs_nav_after_pdf_enumerate.is_none());
            assert_eq!(env.pending_folder_nav_steps, 0);
        }
    }
}

#[test]
fn section1069_last_mode_never_coalesces_or_reenters_locked_ctrl_request() {
    let mut env = phase_c_support::setup_app();
    let (source, _, _) = configure_previous_fixture(&mut env, TargetKind::Folder);
    let mode = FolderNavMode::Fullscreen {
        landing: FolderNavLanding::Last,
    };
    assert!(!folder_nav_mode_same_kind(&mode, &mode));
    assert!(!folder_nav_mode_same_kind(
        &mode,
        &FolderNavMode::Fullscreen {
            landing: FolderNavLanding::Configured
        }
    ));
    assert_eq!(
        mode.single_book_admission(),
        Some(BookNavigationAdmission::ExplicitLast)
    );
    env.start_folder_nav(source, false, mode);
    let cancel = Arc::clone(&env.folder_nav_pending.as_ref().unwrap().cancel);
    enable(&mut env);
    let ctx = egui::Context::default();
    for _ in 0..5 {
        previous(&mut env, &ctx);
        assert_eq!(env.pending_folder_nav_steps, 0);
        assert!(Arc::ptr_eq(
            &cancel,
            &env.folder_nav_pending.as_ref().unwrap().cancel
        ));
    }
    assert!(env.inflight_fullscreen_folder_nav_mode(false).is_none());
    assert!(!cancel.load(Ordering::Relaxed));
    env.cancel_pending_folder_nav();
}

#[test]
fn section1069_hydration_completion_keeps_last_and_reads_configured_setting_at_completion() {
    for landing in [FolderNavLanding::Configured, FolderNavLanding::Last] {
        for initial_resume in [false, true] {
            let mut env = phase_c_support::setup_app();
            let (source, target, _) = configure_previous_fixture(&mut env, TargetKind::Zip);
            let current = source.with_file_name("z-source");
            std::fs::rename(source, &current).unwrap();
            env.load_folder_and_finish_for_test(current);
            env.finish_page_identity_preparation_for_test();
            env.fullscreen_idx = Some(0);
            env.fullscreen_open_events_for_test.clear();
            enable(&mut env);
            book_1053_seed_resume(&env, &target, Some(1));
            env.settings.book_nav_resume = if initial_resume {
                crate::settings::ResumeMode::Resume
            } else {
                crate::settings::ResumeMode::FromStart
            };
            let ctx = egui::Context::default();
            if landing == FolderNavLanding::Last {
                previous(&mut env, &ctx);
            } else {
                env.handle_fullscreen_ctrl_nav_context(&ctx, 0, false, false);
            }
            let result = wait_for_folder_result(&mut env, &ctx);
            env.apply_folder_nav_result(&ctx, result);
            // Pump actual adoption/enumeration, but do not poll the hydration
            // owner. Its worker may finish, yet its completion remains queued.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !env.sidecar_restore_active() {
                env.settle_open_path_classification_for_test();
                env.poll_direct_navigation_scan_for_test(&ctx);
                env.poll_history_navigation_transition_for_test(&ctx);
                env.poll_zip_enumerate();
                assert!(
                    std::time::Instant::now() < deadline,
                    "ZIP hydration did not start"
                );
                std::thread::yield_now();
            }
            assert_eq!(env.effective_folder(), Some(target.clone()));
            assert!(env.fullscreen_idx.is_none());
            assert!(env.fullscreen_open_events_for_test.is_empty());
            // Both directions are material: a stale admission-time policy would
            // choose the opposite Configured landing (0 versus saved page 1).
            env.settings.book_nav_resume = if initial_resume {
                crate::settings::ResumeMode::FromStart
            } else {
                crate::settings::ResumeMode::Resume
            };
            finish_reopen(&mut env, &ctx);
            let expected = if landing == FolderNavLanding::Last {
                2
            } else if initial_resume {
                0
            } else {
                1
            };
            assert_eq!(
                env.fullscreen_idx,
                Some(expected),
                "{landing:?}, initial_resume={initial_resume}"
            );
            assert_single_last_open(&env, &target, expected);
        }
    }
}

#[test]
fn section1069_no_previous_book_retains_viewer_and_releases_lock_steps_and_request() {
    let mut env = phase_c_support::setup_app();
    let (source, _, _) = configure_previous_fixture(&mut env, TargetKind::Folder);
    enable(&mut env);
    let ctx = egui::Context::default();
    previous(&mut env, &ctx);
    let pending = env.folder_nav_pending.as_mut().expect("previous worker");
    assert!(!pending.forward);
    // DFS may escape the temporary library. Deliver its ordinary no-target
    // result through the accepted owner, independent of neighboring files.
    let (tx, rx) = mpsc::channel();
    pending.replace_search_receiver_for_test(rx);
    tx.send(FolderNavThreadResult {
        target: None,
        hit_image_folder: false,
    })
    .unwrap();
    let result = env
        .poll_folder_nav()
        .expect("accepted no-target completion");
    env.apply_folder_nav_result(&ctx, result);
    assert!(matches!(
        env.fs_boundary_hint,
        Some(crate::ui_fullscreen::FsBoundaryHint::NoImageFolder { forward: false, .. })
    ));
    assert_eq!(env.effective_folder(), Some(source));
    assert_eq!(env.fullscreen_idx, Some(0));
    assert!(!env.fs_nav_is_locked());
    assert!(!env.fs_navigation_sequence_blocks_new_target());
    assert!(env.folder_nav_pending.is_none());
    assert_eq!(env.pending_folder_nav_steps, 0);
}

#[test]
fn section1069_close_retires_completed_previous_last_before_late_adoption() {
    for landing in [FolderNavLanding::Configured, FolderNavLanding::Last] {
        for result_taken in [false, true] {
            let mut env = phase_c_support::setup_app();
            let (source, target, _) = configure_previous_fixture(&mut env, TargetKind::Folder);
            let current = source.with_file_name("z-source");
            std::fs::rename(source, &current).unwrap();
            env.load_folder_and_finish_for_test(current.clone());
            env.finish_page_identity_preparation_for_test();
            env.fullscreen_idx = Some(0);
            enable(&mut env);
            env.settings.book_nav_resume = crate::settings::ResumeMode::FromStart;
            let ctx = egui::Context::default();
            if landing == FolderNavLanding::Last {
                previous(&mut env, &ctx);
            } else {
                env.handle_fullscreen_ctrl_nav_context(&ctx, 0, false, false);
            }
            let cancel = env.folder_nav_pending.as_ref().unwrap().cancel.clone();
            if landing == FolderNavLanding::Last {
                // Ordinary Ctrl navigation cannot join this Last owner's burst.
                env.handle_fullscreen_ctrl_nav_context(&ctx, 0, true, false);
                assert!(Arc::ptr_eq(
                    &cancel,
                    &env.folder_nav_pending.as_ref().unwrap().cancel
                ));
            }
            assert_eq!(env.pending_folder_nav_steps, 0);
            let result = result_taken.then(|| wait_for_folder_result(&mut env, &ctx));
            if let Some(result) = result.as_ref() {
                assert_eq!(result.target.as_ref().unwrap().logical_source(), target);
                assert_eq!(
                    result
                        .mode
                        .book_position()
                        .is_some_and(BookOpenPosition::is_last),
                    landing == FolderNavLanding::Last
                );
                assert!(env.folder_nav_pending.is_none());
            }
            env.handle_fullscreen_close_request_immediate();
            assert!(env.fullscreen_idx.is_none());
            assert_eq!(env.effective_folder(), Some(current.clone()));
            env.fullscreen_open_events_for_test.clear();
            if let Some(result) = result {
                // poll moved the unique receiver/owner into this local result.
                // A close cannot cancel a receiver no longer held by App. This
                // artificial poll/close/apply interleaving also adopts for normal
                // Ctrl+Up; Last must preserve that existing ownership behavior.
                assert!(!cancel.load(Ordering::Relaxed));
                env.apply_folder_nav_result(&ctx, result);
                finish_reopen(&mut env, &ctx);
                let expected = if landing == FolderNavLanding::Last {
                    2
                } else {
                    0
                };
                assert_eq!(env.effective_folder(), Some(target.clone()));
                assert_eq!(env.fullscreen_idx, Some(expected));
                assert_single_last_open(&env, &target, expected);
            } else {
                // A real close while App still owns the receiver retires both
                // Configured and Last, including a later worker completion.
                assert!(cancel.load(Ordering::Relaxed));
                assert!(env.poll_folder_nav().is_none());
                assert_eq!(env.effective_folder(), Some(current));
                assert!(env.fullscreen_idx.is_none());
                assert!(env.fullscreen_open_events_for_test.is_empty());
                assert!(!env.fs_nav_is_locked());
                assert!(!env.fs_navigation_sequence_blocks_new_target());
            }
            assert!(env.folder_nav_pending.is_none());
            assert_eq!(env.pending_folder_nav_steps, 0);
        }
    }
}

#[test]
fn section1069_last_landing_spread_and_split_use_end_without_provisional_open() {
    use crate::{page_split::PageSlice, settings::SpreadMode};
    for mode in [
        SpreadMode::Single,
        SpreadMode::Ltr,
        SpreadMode::SplitLtr,
        SpreadMode::SplitRtl,
    ] {
        let mut env = phase_c_support::setup_app();
        let (_, target, _) = configure_previous_fixture(&mut env, TargetKind::Folder);
        env.load_folder_and_finish_for_test(target.clone());
        env.finish_page_identity_preparation_for_test();
        env.fullscreen_idx = None;
        env.spread_mode = mode;
        env.fullscreen_page_slice = PageSlice::Right;
        let ctx = egui::Context::default();
        for idx in 0..3 {
            crate::app::source_texture_test_support::seed(&mut env, &ctx, idx);
            if let Some(FsCacheEntry::Static { source_dims, .. }) = env.fs_cache.get_mut(&idx) {
                *source_dims = Some([2000, 1000]);
            }
            env.rotation_cache
                .insert(idx, crate::rotation_db::Rotation::None);
            env.record_page_dims_for_spread(idx, (2000, 1000));
        }
        env.fullscreen_open_events_for_test.clear();
        let end = env.fullscreen_boundary_jump_target(0, true).unwrap();
        env.reopen_fullscreen_after_folder_nav_load_for_mode(
            &ctx,
            false,
            false,
            HistoryTrigger::UserChosen,
            ViewerOpenAdoption::ContextContinuation,
            BookOpenPosition::Last,
            FolderNavMode::Fullscreen {
                landing: FolderNavLanding::Last,
            },
        );
        finish_reopen(&mut env, &ctx);
        assert_eq!(env.fullscreen_idx, Some(end), "{mode:?}");
        // End enters the last source's first half; display reconciliation resolves
        // Full from the known dimensions, rather than inheriting the old right half.
        assert_eq!(env.fullscreen_page_slice, PageSlice::Full, "{mode:?}");
        if let Some(direction) = crate::page_split::SplitDirection::from_spread_mode(mode) {
            env.section1069_reconcile_split_for_test(end);
            assert_eq!(env.fullscreen_page_slice, direction.first());
            assert_ne!(env.fullscreen_page_slice, direction.second());
        }
        assert_single_last_open(&env, &target, end);
    }
}

#[cfg(windows)]
#[test]
fn section1069_last_mixed_video_tile_policy_uses_final_endpoint_including_continuous() {
    use crate::settings::ReadingFlow;
    for video_first in [false, true] {
        for continuous in [false, true] {
            let (expected_idx, video_endpoint) = match (video_first, continuous) {
                (false, false) => (2, true),
                (false, true) => (1, false),
                (true, false) | (true, true) => (2, false),
            };
            let mut env = phase_c_support::setup_app();
            let (_, target, _) = configure_previous_fixture(&mut env, TargetKind::Folder);
            env.load_folder_and_finish_for_test(target.clone());
            env.finish_page_identity_preparation_for_test();
            let video = GridItem::Video(target.join("fixture.mp4"));
            // No native presenter or drawing is run: this exercises the shared
            // post-adoption landing and its tile state, with a disposable fake file.
            std::fs::write(target.join("fixture.mp4"), b"headless video fixture").unwrap();
            env.items[if video_first { 0 } else { 2 }] = video;
            env.viewer_navigation_caches.invalidate();
            env.fullscreen_idx = Some(0);
            env.reading_flow = if continuous {
                ReadingFlow::Vertical
            } else {
                ReadingFlow::Paged
            };
            env.video_tile_mode_active = true;
            env.video_tile_reopen_pending = true;
            env.video_tile_reopen_deadline =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
            env.close_fullscreen_content();
            assert!(!env.video_tile_mode_active);
            assert!(!env.video_tile_reopen_pending);
            assert!(env.video_tile_reopen_deadline.is_none());
            let after_close = (
                env.video_tile_mode_active,
                env.video_tile_reopen_pending,
                env.video_tile_reopen_deadline,
            );
            let ctx = egui::Context::default();
            env.reopen_fullscreen_after_folder_nav_load_for_mode(
                &ctx,
                true,
                false,
                HistoryTrigger::UserChosen,
                ViewerOpenAdoption::ContextContinuation,
                BookOpenPosition::Last,
                FolderNavMode::Fullscreen {
                    landing: FolderNavLanding::Last,
                },
            );
            finish_reopen(&mut env, &ctx);
            let idx = env.fullscreen_idx.unwrap();
            assert_eq!(idx, expected_idx);
            assert_eq!(
                matches!(env.items.get(idx), Some(GridItem::Video(_))),
                video_endpoint
            );
            // Last keeps the shipped sibling-Last policy, even when the final
            // item is Video and the pre-close request captured restore=true.
            assert_eq!(
                (
                    env.video_tile_mode_active,
                    env.video_tile_reopen_pending,
                    env.video_tile_reopen_deadline,
                ),
                after_close,
                "video_first={video_first}, continuous={continuous}, endpoint={idx}"
            );
            if !video_first && continuous {
                assert!(
                    !video_endpoint,
                    "continuous reading lands on its last still page"
                );
                assert_eq!(idx, 1);
            }
        }
    }
}

#[cfg(windows)]
mod archives {
    use super::super::manual_nav_wrap::rar_boundary_tests::{
        RarBoundaryBranchBook, rar_boundary_grid_enter, rar_boundary_ready_page,
        rar_boundary_settle, rar_boundary_subfolders_fixture, section1041b_fixture,
        section1041b_open,
    };
    use super::*;

    fn first(app: &mut App, ctx: &egui::Context) {
        app.handle_fullscreen_close_request_immediate();
        rar_boundary_settle(app, ctx);
        rar_boundary_grid_enter(app, ctx, 0);
        rar_boundary_settle(app, ctx);
        rar_boundary_ready_page(app, ctx, 0);
        app.fullscreen_open_events_for_test.clear();
    }

    #[test]
    fn section1069_previous_direct_and_converted_rar_and_zip_ignore_saved_first_page() {
        for kind in [
            RarBoundaryBranchBook::DirectRar,
            RarBoundaryBranchBook::CachedRar,
            RarBoundaryBranchBook::Zip,
        ] {
            let (mut env, ctx, [a, b, _]) = section1041b_fixture(kind, false);
            section1041b_open(&mut env.app, &ctx, &b);
            enable(&mut env.app);
            env.app.settings.reading_history_enabled = true;
            env.app.settings.book_nav_resume = crate::settings::ResumeMode::Resume;
            book_1053_seed_resume(&env.app, &a, Some(0));
            first(&mut env.app, &ctx);
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "wheel-back");
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder().as_ref(), Some(&a));
            assert_eq!(env.app.fullscreen_idx, Some(2));
            assert_single_last_open(&env.app, &a, 2);
            rar_boundary_ready_page(&mut env.app, &ctx, 2);
            // Once displayed, a new previous input turns a page in this book.
            previous(&mut env.app, &ctx);
            assert_eq!(env.app.fullscreen_idx, Some(1));
            assert!(env.app.folder_nav_pending.is_none());
        }
    }

    fn three_volumes(book: &Path, source: &Path, unsupported_middle: bool) {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(book).unwrap());
        for prefix in [
            "01巻",
            if unsupported_middle {
                "02:巻"
            } else {
                "02巻"
            },
            "03巻",
        ] {
            for page in 1..=2 {
                let bytes =
                    crate::rar_loader::read_entry_bytes(source, &format!("page{page:02}.png"))
                        .unwrap();
                writer
                    .start_file(
                        format!("{prefix}/page{page:02}.png"),
                        zip::write::SimpleFileOptions::default(),
                    )
                    .unwrap();
                std::io::Write::write_all(&mut writer, &bytes).unwrap();
            }
        }
        writer.finish().unwrap();
    }

    fn assert_single_origin(app: &App) {
        assert_eq!(
            app.fs_holdover_tex
                .as_deref()
                .map(FsHoldover::folder_navigation_origin),
            Some(FsFolderNavigationOrigin::Single(
                BookNavigationAdmission::ExplicitLast
            ))
        );
    }

    // Stop at the index/permission -> displayed-page handoff, before polling
    // display readiness. rar_boundary_settle also polls fs_nav_lock and may
    // legitimately finish the navigation when its texture worker wins the race.
    fn pump_zip_landing_before_display(app: &mut App, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.fullscreen_idx != Some(1)
            || app.sidecar_restore_active()
            || app.book_composition.is_pending()
            || app.book_composition_permission.pending()
        {
            app.poll_sidecar_restore(ctx);
            app.poll_book_composition_service_for_test(ctx);
            app.poll_book_presentation_permission(ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "ZIP last landing did not finish"
            );
            std::thread::yield_now();
        }
    }

    fn bind_single_display(app: &mut App) {
        assert!(matches!(
            app.fs_holdover_tex.as_deref(),
            Some(FsHoldover::NavigationSequence(sequence))
                if matches!(sequence.target, FsNavigationSequenceTarget::FolderItems { .. })
        ));
        assert!(app.bind_fs_navigation_sequence_to_current_target());
        assert!(matches!(
            app.fs_holdover_tex.as_deref(),
            Some(FsHoldover::NavigationSequence(sequence))
                if matches!(&sequence.target, FsNavigationSequenceTarget::Display(target)
                    if target.anchor_idx == 1 && target.items_generation == app.items_generation)
        ));
        assert_single_origin(app);
    }

    #[test]
    fn section1069_zip_previous_volume_scope_rejected_and_first_volume_exit() {
        for unsupported in [false, true] {
            let (mut env, outer, book) =
                rar_boundary_subfolders_fixture(RarBoundaryBranchBook::Zip);
            three_volumes(&book, &outer, unsupported);
            let ctx = egui::Context::default();
            section1041b_open_outer(&mut env.app, &ctx, &book);
            env.app.zip_nav.as_mut().unwrap().enter("03巻/");
            env.app
                .zip_nav_show_current_level(StartupListIntent::ExplicitList);
            env.app.finish_page_identity_preparation_for_test();
            first(&mut env.app, &ctx);
            enable(&mut env.app);
            env.app.settings.reading_history_enabled = true;
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "wheel-back");
            assert_single_origin(&env.app);
            pump_zip_landing_before_display(&mut env.app, &ctx);
            let prefix = if unsupported { "02:巻" } else { "02巻" };
            assert_eq!(env.app.effective_folder().as_ref(), Some(&book));
            assert_eq!(
                env.app.zip_nav.as_ref().unwrap().current().join("/"),
                prefix
            );
            assert_eq!(env.app.fullscreen_idx, Some(1));
            assert!(
                matches!(&env.app.items[1], GridItem::ZipImage { entry_name, .. }
                if entry_name == &format!("{prefix}/page02.png"))
            );
            assert_single_last_open(&env.app, &book, 1);
            bind_single_display(&mut env.app);
            rar_boundary_ready_page(&mut env.app, &ctx, 1);
            // Step into the first volume, then verify the original ZIP-exit case.
            first(&mut env.app, &ctx);
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "wheel-back");
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(
                env.app.zip_nav.as_ref().unwrap().current().join("/"),
                "01巻"
            );
            assert_eq!(env.app.fullscreen_idx, Some(1));
            first(&mut env.app, &ctx);
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "wheel-back");
            rar_boundary_settle(&mut env.app, &ctx);
            assert_eq!(env.app.effective_folder().as_ref(), Some(&outer));
            assert_eq!(env.app.fullscreen_idx, Some(3));
            assert_single_last_open(&env.app, &outer, 3);
        }
    }

    #[test]
    fn section1069_zip_previous_volume_display_recapture_keeps_explicit_last() {
        for unsupported in [false, true] {
            let (mut env, outer, book) =
                rar_boundary_subfolders_fixture(RarBoundaryBranchBook::Zip);
            three_volumes(&book, &outer, unsupported);
            let ctx = egui::Context::default();
            section1041b_open_outer(&mut env.app, &ctx, &book);
            env.app.zip_nav.as_mut().unwrap().enter("03巻/");
            env.app
                .zip_nav_show_current_level(StartupListIntent::ExplicitList);
            env.app.finish_page_identity_preparation_for_test();
            first(&mut env.app, &ctx);
            enable(&mut env.app);
            env.app
                .boundary_advance_rar_input_for_test(&ctx, "wheel-back");
            assert_single_origin(&env.app);
            pump_zip_landing_before_display(&mut env.app, &ctx);
            assert_eq!(env.app.fullscreen_idx, Some(1));
            assert_eq!(
                env.app.zip_nav.as_ref().unwrap().current().join("/"),
                if unsupported { "02:巻" } else { "02巻" }
            );
            bind_single_display(&mut env.app);
            // Recapture the actual ZIP's Display owner, rather than a manually
            // constructed Single sentinel. Its admission survives in the legacy
            // holdover owner too, even without a ready display texture.
            env.app.capture_fs_nav_holdover(1);
            assert!(matches!(
                env.app.fs_holdover_tex.as_deref(),
                Some(FsHoldover::FolderNavigation(
                    _,
                    FsFolderNavigationOrigin::Single(BookNavigationAdmission::ExplicitLast)
                ))
            ));
            assert_single_origin(&env.app);
            assert!(env.app.fs_list_order_navigation_blocks_new_target());
            assert_eq!(env.app.fs_nav_locked_gen, Some(env.app.items_generation));
        }
    }

    #[test]
    fn section1069_previous_middle_volume_all_hidden_never_continues_to_first() {
        let (mut env, outer, book) = rar_boundary_subfolders_fixture(RarBoundaryBranchBook::Zip);
        three_volumes(&book, &outer, false);
        let (service, _owner) = crate::book_composition::BookCompositionService::spawn_at(
            env.tmp.path().join("middle-hidden-composition"),
            None,
        )
        .unwrap();
        let pages = (1..=2)
            .map(
                |page| crate::book_composition::CompositionPageRef::ArchiveEntry {
                    entry_name: format!("02巻/page{page:02}.png"),
                },
            )
            .collect::<Vec<_>>();
        let mut record = crate::book_composition::BookComposition::new(
            crate::book_composition::ReadingDirection::Ltr,
            pages.clone(),
        );
        record.hidden_pages = pages;
        service
            .save(
                crate::book_scope::BookScopeKey::archive(&book, &["02巻".into()]).unwrap(),
                crate::book_composition::PageDomain::ArchiveLevel {
                    prefix: "02巻".into(),
                },
                record,
            )
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .status
            .unwrap();
        env.app.install_book_composition_runtime(service);
        let ctx = egui::Context::default();
        section1041b_open_outer(&mut env.app, &ctx, &book);
        env.app.zip_nav.as_mut().unwrap().enter("03巻/");
        env.app
            .zip_nav_show_current_level(StartupListIntent::ExplicitList);
        env.app.finish_page_identity_preparation_for_test();
        first(&mut env.app, &ctx);
        enable(&mut env.app);
        env.app
            .boundary_advance_rar_input_for_test(&ctx, "wheel-back");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while env.app.sidecar_restore_active()
            || env.app.book_composition.is_pending()
            || env.app.book_composition_permission.pending()
            || env.app.fs_nav_deferred_reopen_wait_active()
        {
            env.app.poll_sidecar_restore(&ctx);
            env.app.poll_book_composition_service_for_test(&ctx);
            env.app.poll_book_presentation_permission(&ctx);
            assert!(!env.app.section1069_has_dfs_continuation_for_test());
            assert!(
                std::time::Instant::now() < deadline,
                "hidden middle volume did not finish"
            );
            std::thread::yield_now();
        }
        assert_eq!(env.app.effective_folder().as_ref(), Some(&book));
        assert_eq!(
            env.app.zip_nav.as_ref().unwrap().current().join("/"),
            "02巻"
        );
        assert!(env.app.fullscreen_idx.is_none());
        assert!(env.app.fullscreen_open_events_for_test.is_empty());
        assert!(!env.app.fs_nav_is_locked());
        assert!(!env.app.book_composition_permission.pending());
    }

    fn section1041b_open_outer(app: &mut App, ctx: &egui::Context, book: &Path) {
        assert_eq!(
            app.load_folder_or_convert_archive_with_auto_fullscreen(book.to_path_buf(), false),
            FolderOpenOutcome::Loaded
        );
        rar_boundary_settle(app, ctx);
        assert!(app.fullscreen_idx.is_none());
    }
}

#[cfg(windows)]
#[test]
fn section1069_detached_previous_last_keeps_main_context_unchanged() {
    let mut env = phase_c_support::setup_app();
    let root = env.tmp.path().join("previous-last-detached");
    let first = root.join("01");
    let second = root.join("02");
    for folder in [&first, &second] {
        std::fs::create_dir_all(folder).unwrap();
        for name in ["01.png", "02.png", "03.png"] {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([30, 60, 90, 255]))
                .save(folder.join(name))
                .unwrap();
        }
    }
    let app = &mut env.app;
    let ctx = egui::Context::default();
    enable(app);
    app.current_folder = Some(root.join("main"));
    app.items = vec![GridItem::Image(root.join("main/page.png"))];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.fullscreen_idx = Some(0);
    app.pending_folder_nav_steps = 2;
    app.show_search_bar = true;
    let items = app.items.clone();
    let folder = app.current_folder.clone();
    app.build_active_context_for_test(Some(1069), DetachedSource::Image, |context| {
        context.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        context.current_folder = Some(second.clone());
        context.items = vec![GridItem::Image(second.join("01.png"))];
        context.thumbnails = vec![ThumbnailState::Pending];
        context.visible_indices = vec![0];
        context.fullscreen_idx = Some(0);
        context.viewer_presentation = ViewerPresentation::DetachedWindow;
        context.detached_viewer_independent_active = true;
    });
    app.with_active_viewer_context(|mounted| {
        previous(mounted, &ctx);
        let pending = mounted
            .folder_nav_pending
            .as_ref()
            .expect("detached previous DFS");
        assert!(!pending.forward);
        assert!(
            pending
                .mode
                .book_position()
                .is_some_and(BookOpenPosition::is_last)
        );
        let result = wait_for_folder_result(mounted, &ctx);
        assert_eq!(result.target.as_ref().unwrap().logical_source(), first);
        mounted.apply_folder_nav_result(&ctx, result);
        finish_reopen(mounted, &ctx);
        assert_eq!(mounted.fullscreen_idx, Some(2));
        assert_eq!(mounted.effective_folder().as_ref(), Some(&first));
    })
    .expect("detached context");
    assert_eq!(app.items, items);
    assert_eq!(app.current_folder, folder);
    assert_eq!(app.fullscreen_idx, Some(0));
    assert_eq!(app.pending_folder_nav_steps, 2);
    assert!(app.folder_nav_pending.is_none());
    assert!(app.show_search_bar);
}
