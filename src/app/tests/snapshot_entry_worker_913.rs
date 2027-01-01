//! §1.913: real admission, worker reply and production poll boundaries.
use super::*;
use crate::app::*;

thread_local! {
    static FINISHES: std::cell::RefCell<Vec<(u64, FsNavigationSequenceFinish)>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl App {
    pub(crate) fn record_snapshot_entry_finish_for_test(&self, finish: FsNavigationSequenceFinish) {
        if let Some(FsNavigationPurpose::SnapshotEntry { request_id }) = self
            .fs_holdover_tex
            .as_deref()
            .and_then(FsHoldover::navigation_sequence)
            .map(|sequence| &sequence.purpose)
        {
            FINISHES.with(|events| events.borrow_mut().push((*request_id, finish)));
        }
    }
    /// Existing snapshot tests keep their post-adoption expectations, using the actual poll.
    pub(crate) fn finish_snapshot_entry_scan_for_test(&mut self) {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while self
            .folder_pane_open_pending
            .as_ref()
            .is_some_and(|pending| {
                matches!(pending.purpose, FolderOpenScanPurpose::SnapshotEntryOpen(_))
            })
        {
            #[cfg(windows)]
            if self.direct_navigation_scan_pending() {
                self.post_render_main_navigation(&ctx, Default::default());
            } else {
                self.poll_main_embedded_required_fullscreen_folder_open(&ctx);
            }
            #[cfg(not(windows))]
            self.post_render_main_navigation(&ctx, Default::default());
            self.poll_sidecar_restore(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "snapshot entry scan did not settle"
            );
            std::thread::yield_now();
        }
        self.finish_page_identity_preparation_for_test();
    }
}

#[cfg(windows)]
mod tests {
    use super::*;
    use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};

    fn install_materialized_page(app: &mut App, ctx: &egui::Context, idx: usize, load_seq: u64) {
        let pixels = Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE));
        let tex = ctx.load_texture(
            "snapshot913-materialized",
            (*pixels).clone(),
            Default::default(),
        );
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels,
                source_dims: Some([2, 3]),
                load_seq,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
    }

    /// Run the existing generation/readiness, draw-latch and presentation-ACK consumers.
    /// Supplying resident pixels keeps the test independent of the decode worker's timing.
    fn present_adopted_folder(app: &mut App, ctx: &egui::Context, accepted_generation: u64) {
        let displayed = app.fullscreen_idx.unwrap();
        assert!(app.items_generation > accepted_generation);
        assert_eq!(app.fs_nav_locked_gen, Some(accepted_generation));
        assert!(
            matches!(app.fs_holdover_tex.as_deref().and_then(FsHoldover::navigation_sequence),
            Some(FsNavigationSequence { purpose: FsNavigationPurpose::Ordinary,
                target: FsNavigationSequenceTarget::FolderItems { accepted_generation: generation }, .. })
                if *generation == accepted_generation)
        );
        install_materialized_page(app, ctx, displayed, 914);
        app.poll_fs_nav_lock(ctx);
        assert!(matches!(
            app.fs_holdover_tex
                .as_deref()
                .and_then(FsHoldover::navigation_sequence)
                .map(|s| &s.target),
            Some(FsNavigationSequenceTarget::Display(
                FsNavigationDisplayTarget {
                    phase: FsNavigationTargetPhase::Ready {
                        presentation: FsNavigationPresentation::Materialized
                            | FsNavigationPresentation::Rendition,
                        ..
                    },
                    ..
                }
            ))
        ));
        assert!(
            app.fs_nav_is_locked(),
            "ready pixels still need a display acknowledgement"
        );
        // A trace before the draw latch must not retire Ready as if it were Presenting.
        app.observe_fs_navigation_pages_for_test(&[displayed]);
        assert!(app.fs_nav_is_locked());
        assert!(app.fs_nav_holdover_for_draw().is_none());
        assert!(matches!(
            app.fs_holdover_tex
                .as_deref()
                .and_then(FsHoldover::navigation_sequence)
                .map(|s| &s.target),
            Some(FsNavigationSequenceTarget::Display(
                FsNavigationDisplayTarget {
                    phase: FsNavigationTargetPhase::Presenting { .. },
                    ..
                }
            ))
        ));
        assert!(app.fs_nav_is_locked());
        app.observe_fs_navigation_pages_for_test(&[displayed]);
        assert!(!app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_none());
    }

    fn dispatch_key_action(app: &mut App, ctx: &egui::Context, fs_idx: usize) -> bool {
        let action = app.handle_fs_key_input(ctx, fs_idx, false);
        let requests_target = !action.page_nav.is_none()
            || action.jump_to.is_some()
            || action.ctrl_nav.is_some()
            || action.sibling_nav().is_some()
            || action.list_order_nav().is_some()
            || action.mouse_nav.is_some();
        app.handle_fs_navigation_with_book_operation(
            ctx,
            action.close,
            action.close_to_page_list,
            action.ctrl_nav,
            action.book_nav,
            action.mouse_nav,
            action.page_nav,
            action.jump_to,
            fs_idx,
            None,
        );
        requests_target
    }

    fn assert_wait_drops_key_frames(app: &mut App, ctx: &egui::Context) {
        let fs_idx = app.fullscreen_idx.unwrap();
        let selected = app.selected;
        let generation = app.items_generation;
        for (key, modifiers) in [
            (egui::Key::ArrowRight, egui::Modifiers::NONE),
            (egui::Key::PageDown, egui::Modifiers::NONE),
            (egui::Key::ArrowDown, egui::Modifiers::CTRL),
        ] {
            ctx.begin_pass(egui::RawInput {
                events: [true, false]
                    .into_iter()
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .collect(),
                ..Default::default()
            });
            // The collector may return a page request. The ordinary dispatcher owns
            // admission and must drop it while FolderItems blocks a new target.
            dispatch_key_action(app, ctx, fs_idx);
            ctx.end_pass().drop_without_applying_deltas();
            assert_eq!(app.fullscreen_idx, Some(fs_idx), "{key:?}");
            assert_eq!(app.selected, selected, "{key:?}");
            assert_eq!(app.items_generation, generation, "{key:?}");
            assert!(app.fs_nav_is_locked());
        }
    }

    fn fixture(leaves: bool, fullscreen: bool) -> (AppTestEnv, egui::Context, PathBuf, PathBuf) {
        let mut app = setup_app();
        app.active_quick_folder_slot = None;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.detached_viewer_open_images_in_window = false;
        let a = app.tmp.path().join("a");
        let b = app.tmp.path().join("b");
        for folder in [&a, &b] {
            std::fs::create_dir(folder).unwrap();
            for name in ["01.png", "02.png"] {
                image::RgbImage::new(2, 3).save(folder.join(name)).unwrap();
            }
        }
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = if leaves {
            vec![
                GridItem::Image(a.join("01.png")),
                GridItem::Image(b.join("02.png")),
            ]
        } else {
            vec![GridItem::Folder(a.clone()), GridItem::Folder(b.clone())]
        };
        app.thumbnails = vec![ThumbnailState::Failed; 2];
        app.image_metas = vec![Some((0, 0)); 2];
        app.visible_indices = vec![0, 1];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.finish_page_identity_preparation_for_test();
        let scan = folder_scan::scan_directory(&a);
        assert_eq!(
            app.snapshot_load_grid_with_scan(
                a.clone(),
                Some(scan),
                None,
                Some(OpenPathKind::Directory)
            ),
            FolderOpenOutcome::Loaded
        );
        app.finish_page_identity_preparation_for_test();
        let ctx = egui::Context::default();
        if fullscreen {
            app.open_fullscreen(0, HistoryTrigger::UserChosen);
            install_materialized_page(&mut app, &ctx, 0, 913);
        }
        (app, ctx, a, b)
    }

    fn hold(
        app: &mut App,
    ) -> (
        mpsc::Sender<FolderOpenScanResult>,
        FolderOpenScanResult,
        Arc<AtomicBool>,
    ) {
        let pending = app.folder_pane_open_pending.as_mut().unwrap();
        assert!(matches!(
            pending.purpose,
            FolderOpenScanPurpose::SnapshotEntryOpen(_)
        ));
        let result = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        let cancel = Arc::clone(&pending.cancel);
        let (tx, rx) = mpsc::channel();
        pending.rx = rx;
        (tx, result, cancel)
    }

    fn request_id(app: &App) -> u64 {
        let FolderOpenScanPurpose::SnapshotEntryOpen(call) =
            &app.folder_pane_open_pending.as_ref().unwrap().purpose
        else {
            panic!("snapshot request")
        };
        let SnapshotEntryMove::Fullscreen { request_id, .. } = call.move_kind else {
            panic!("fullscreen request")
        };
        request_id
    }

    fn next(app: &mut App, ctx: &egui::Context, slideshow: bool) {
        if slideshow {
            app.slideshow_playing = true;
            app.capture_fs_nav_holdover(0);
            assert!(app.snapshot_advance_for_slideshow(ctx, true));
        } else {
            app.handle_fullscreen_ctrl_nav_context(ctx, 0, true, false);
        }
    }

    #[test]
    fn slideshow_snapshot_scan_resumes_only_the_admitted_playback_policy() {
        use crate::app::snapshot_ops::SnapshotSlideshowResume;
        use crate::settings::SlideshowOrder;
        for (order, book, stop, expected) in [
            (SlideshowOrder::Random, true, true, false),
            (SlideshowOrder::Random, true, false, true),
            (SlideshowOrder::Random, false, false, true),
            (SlideshowOrder::List, false, true, false),
            (SlideshowOrder::List, false, false, true),
        ] {
            let (mut app, ctx, a, b) = fixture(false, true);
            if book {
                app.projection_recipe = book_materialization::ProjectionRecipe::Book(
                    book_materialization::BookScope::CompiledFolder(a.clone()),
                );
            }
            app.settings.slideshow_order = order;
            app.begin_slideshow_playback(0);
            let handed_off = order == SlideshowOrder::Random && !book;
            assert_eq!(app.slideshow_shuffle_active(), handed_off);
            if book {
                assert_eq!(app.viewer_sequence_order(), app.current_reader_order());
            }
            ctx.begin_pass(Default::default());
            app.capture_fs_nav_holdover(0);
            assert!(app.snapshot_advance_for_slideshow(&ctx, true));
            ctx.end_pass().drop_without_applying_deltas();
            let (tx, result, _) = hold(&mut app);
            let FolderOpenScanPurpose::SnapshotEntryOpen(call) =
                &app.folder_pane_open_pending.as_ref().unwrap().purpose
            else {
                panic!("snapshot scan owner");
            };
            let SnapshotEntryMove::Fullscreen {
                resume_slideshow, ..
            } = call.move_kind
            else {
                panic!("fullscreen scan owner");
            };
            assert!(matches!(
                (resume_slideshow, handed_off),
                (SnapshotSlideshowResume::HandedOff, true)
                    | (SnapshotSlideshowResume::WhilePlaying, false)
            ));
            assert_eq!(app.slideshow_playing, !handed_off);
            if stop {
                let current = app.fullscreen_idx.unwrap();
                app.toggle_fullscreen_slideshow(current);
                assert!(!app.slideshow_playing);
            }
            tx.send(result).unwrap();
            app.finish_snapshot_entry_scan_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&b));
            assert_eq!(
                app.slideshow_playing, expected,
                "order={order:?}, book={book}, stop={stop}"
            );
        }
    }

    #[test]
    fn section1913_s1_s4_worker_adoption_preserves_target_and_has_no_ui_scan_or_admission_focus() {
        for route in ["s1", "s2", "s3", "s4"] {
            let leaf = matches!(route, "s1" | "s3");
            let fullscreen = matches!(route, "s1" | "s2");
            let (mut app, ctx, a, b) = fixture(leaf, fullscreen);
            let back_entry: FolderNavHistoryEntry =
                FolderNavHistoryTarget::Path(app.tmp.path().join("history-back")).into();
            let forward_entry: FolderNavHistoryEntry =
                FolderNavHistoryTarget::Path(app.tmp.path().join("history-forward")).into();
            app.folder_nav_back_stack = vec![back_entry.clone()];
            app.folder_nav_forward_stack = vec![forward_entry.clone()];
            app.suppress_folder_nav_record_once = false;
            app.move_grid_cursor(Some(0), GridCursorIntent::Automatic);
            app.folder_history.insert(b.clone(), (0.0, Some(0)));
            app.select_after_load = Some(AfterLoadSelection::Name("02.png".into()));
            // Snapshot retains its original physical return location while visiting children.
            let source_entry = app.folder_nav_current_entry().unwrap();
            assert_eq!(
                source_entry.location,
                FolderNavHistoryTarget::Path(app.tmp.path().to_path_buf())
            );
            let accepted_generation = app.items_generation;
            let old_items = app.items.clone();
            let history = app.folder_nav_history_snapshot();
            let scans = folder_scan::caller_scan_count_for_test();
            ctx.begin_pass(Default::default());
            if fullscreen {
                next(&mut app, &ctx, route == "s2");
            } else if route == "s3" {
                assert!(app.snapshot_navigate_grid_page(false));
            } else {
                assert!(app.snapshot_navigate_grid(true));
            }
            let output = ctx.end_pass();
            assert!(
                output
                    .viewport_output
                    .get(&egui::ViewportId::ROOT)
                    .is_none_or(|v| !v
                        .commands
                        .iter()
                        .any(|c| matches!(c, egui::ViewportCommand::Focus)))
            );
            output.drop_without_applying_deltas();
            let (tx, result, _) = hold(&mut app);
            assert_eq!(folder_scan::caller_scan_count_for_test(), scans);
            assert_eq!(app.items, old_items);
            assert_eq!(app.selected, Some(0));
            assert_eq!(app.current_folder.as_ref(), Some(&a));
            assert_eq!(app.folder_nav_history_snapshot(), history);
            assert_eq!(app.direct_navigation_scan_pending(), !fullscreen);
            if !fullscreen {
                assert!(!app.grid_item_input_allowed());
            }
            if fullscreen {
                let id = request_id(&app);
                assert!(app.snapshot_entry_navigation_sequence_is_current(id));
                assert!(app.fs_nav_is_locked());
                assert_eq!(
                    app.fs_holdover_tex
                        .as_deref()
                        .and_then(FsHoldover::navigation_sequence)
                        .unwrap()
                        .previous
                        .as_ref()
                        .unwrap()
                        .pages[0]
                        .trace_load_seq,
                    913
                );
                let generation = app.items_generation;
                // Even an unrelated source-generation advance cannot unlock this request.
                app.items_generation += 1;
                app.poll_fs_nav_lock(&ctx);
                assert!(app.fs_nav_is_locked());
                app.items_generation = generation;
            }
            tx.send(result).unwrap();
            app.finish_snapshot_entry_scan_for_test();
            assert_eq!(folder_scan::caller_scan_count_for_test(), scans);
            assert_eq!(app.current_folder.as_ref(), Some(&b));
            assert_eq!(
                app.items,
                vec![
                    GridItem::Image(b.join("01.png")),
                    GridItem::Image(b.join("02.png"))
                ]
            );
            // The captured name hint beats the destination's saved cursor; an internal
            // fullscreen open does not replace this list selection with its own page index.
            assert_eq!(app.selected, Some(1), "{route}");
            assert_eq!(
                app.items[app.selected.unwrap()],
                GridItem::Image(b.join("02.png")),
                "{route}"
            );
            assert!(app.select_after_load.is_none());
            let adopted_history = app.folder_nav_history_snapshot();
            assert_eq!(history.back_stack, vec![back_entry.clone()]);
            assert_eq!(history.forward_stack, vec![forward_entry]);
            assert_eq!(
                adopted_history.back_stack,
                vec![back_entry, source_entry],
                "{route}"
            );
            assert!(adopted_history.forward_stack.is_empty(), "{route}");
            if route == "s4" {
                assert_eq!(app.fullscreen_idx, None);
            } else {
                assert_eq!(app.fullscreen_idx, Some(if leaf { 1 } else { 0 }));
                if fullscreen {
                    assert!(matches!(
                        app.fs_holdover_tex
                            .as_deref()
                            .and_then(FsHoldover::navigation_sequence)
                            .map(|s| &s.purpose),
                        Some(FsNavigationPurpose::Ordinary)
                    ));
                    present_adopted_folder(&mut app, &ctx, accepted_generation);
                }
            }
            assert_eq!(app.slideshow_playing, route == "s2");
            assert!(app.is_snapshot_active());
        }
    }

    #[test]
    fn section1913_fullscreen_handler_drops_page_and_ctrl_inputs_during_wait() {
        // The pre-existing Ordinary FolderItems wait uses the same input collector
        // and later dispatcher; neither purpose needs an extra collector-level gate.
        {
            let (mut app, ctx, _, _) = fixture(true, true);
            app.move_grid_cursor(Some(0), GridCursorIntent::Automatic);
            app.begin_fs_folder_navigation_sequence(&ctx, 0);
            assert_wait_drops_key_frames(&mut app, &ctx);
            app.finish_fs_navigation_sequence(FsNavigationSequenceFinish::Superseded);
            ctx.begin_pass(Default::default());
            assert!(!dispatch_key_action(&mut app, &ctx, 0));
            ctx.end_pass().drop_without_applying_deltas();
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.selected, Some(0));
        }
        let (mut app, ctx, _, b) = fixture(true, true);
        app.move_grid_cursor(Some(0), GridCursorIntent::Automatic);
        let accepted_generation = app.items_generation;
        next(&mut app, &ctx, false);
        let (tx, result, _) = hold(&mut app);
        let id = request_id(&app);
        assert!(!app.suspend_fs_navigation_sequence_for_password());
        assert!(!app.bind_fs_navigation_sequence_to_current_target());
        app.finish_visible_container_fs_nav_failed();
        assert!(app.snapshot_entry_navigation_sequence_is_current(id));
        assert_wait_drops_key_frames(&mut app, &ctx);
        assert_eq!(request_id(&app), id);
        assert_eq!(app.fullscreen_idx, Some(0));
        tx.send(result).unwrap();
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&b));
        assert_eq!(app.fullscreen_idx, Some(1));
        let adopted_selection = app.selected;
        present_adopted_folder(&mut app, &ctx, accepted_generation);
        // Check after the new destination's display lock has actually ended, so
        // that lock cannot hide a buffered source-frame request.
        ctx.begin_pass(Default::default());
        assert!(!dispatch_key_action(&mut app, &ctx, 1));
        ctx.end_pass().drop_without_applying_deltas();
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.selected, adopted_selection);
        assert!(app.folder_pane_open_pending.is_none());
    }

    #[test]
    fn section1913_slideshow_stop_during_wait_is_not_resumed() {
        for stop in [false, true] {
            let (mut app, ctx, _, b) = fixture(false, true);
            next(&mut app, &ctx, true);
            let (tx, result, _) = hold(&mut app);
            let id = request_id(&app);
            // The ordinary timer producer uses the same lock before attempting a second move.
            assert!(app.fs_nav_is_locked());
            app.slideshow_anchor_idx = Some(0);
            app.slideshow_next_at = std::time::Instant::now();
            for _ in 0..3 {
                ctx.begin_pass(Default::default());
                app.handle_fs_navigation(
                    &ctx,
                    false,
                    false,
                    None,
                    None,
                    None,
                    crate::ui_fullscreen::FsPageNav::None,
                    None,
                    0,
                );
                ctx.end_pass().drop_without_applying_deltas();
                assert_eq!(request_id(&app), id);
            }
            if stop {
                app.stop_projected_slideshow_playback();
            }
            assert_eq!(request_id(&app), id);
            tx.send(result).unwrap();
            app.finish_snapshot_entry_scan_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&b));
            assert_eq!(app.slideshow_playing, !stop);
        }
    }

    #[test]
    fn section1913_error_disconnect_cancel_and_replacement_release_only_the_owned_sequence() {
        for terminal in ["error", "disconnect", "cancel", "replacement"] {
            let (mut app, ctx, a, b) = fixture(false, true);
            next(&mut app, &ctx, true);
            let id = request_id(&app);
            let (tx, mut result, token) = hold(&mut app);
            match terminal {
                "error" => {
                    result.scan = Err(std::io::ErrorKind::PermissionDenied.into());
                    tx.send(result).unwrap();
                }
                "disconnect" => drop(tx),
                "cancel" => {
                    app.cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
                    assert!(token.load(Ordering::Relaxed));
                }
                _ => {
                    app.start_folder_open_scan(b, FolderOpenScanPurpose::PaneNavigation);
                    assert!(token.load(Ordering::Relaxed));
                    app.cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
                }
            }
            app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
            assert_eq!(app.current_folder.as_ref(), Some(&a));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            FINISHES.with(|events| {
                assert_eq!(
                    events
                        .borrow()
                        .iter()
                        .filter(|(owner, _)| *owner == id)
                        .copied()
                        .collect::<Vec<_>>(),
                    vec![(id, FsNavigationSequenceFinish::Superseded)]
                )
            });
            if matches!(terminal, "error" | "disconnect") {
                assert!(!app.slideshow_playing);
                assert!(app.fs_feedback_toast.is_some());
            }
        }
    }

    #[test]
    fn section1913_source_proof_navigation_and_modal_reject_stale_completion() {
        for stale in ["unpin", "generation", "entry", "navigation", "modal"] {
            let (mut app, ctx, a, _) = fixture(true, true);
            next(&mut app, &ctx, false);
            let id = request_id(&app);
            let (tx, result, token) = hold(&mut app);
            let generation = app.items_generation;
            let items = app.items.clone();
            let selected = app.selected;
            let history = app.folder_nav_history_snapshot();
            match stale {
                "unpin" => app.deactivate_snapshot(),
                "generation" => app.snapshot.as_mut().unwrap().generation_id += 1,
                "entry" => {
                    app.snapshot.as_mut().unwrap().membership.clear();
                }
                "navigation" => {
                    let navigation = app
                        .folder_pane_open_pending
                        .as_ref()
                        .unwrap()
                        .navigation
                        .clone()
                        .unwrap();
                    assert!(app.main_list_navigation_is_current(&navigation));
                    // Advance only the existing main switch epoch. Do not call the
                    // production retirement wrapper here: it would remove the pending
                    // before poll could test the captured navigation's currentness.
                    app.quick_folder_switch_sequence =
                        app.quick_folder_switch_sequence.wrapping_add(1);
                    assert!(!app.main_list_navigation_is_current(&navigation));
                    let pending = app.folder_pane_open_pending.as_ref().unwrap();
                    assert!(Arc::ptr_eq(&pending.cancel, &token));
                    assert!(!token.load(Ordering::Relaxed));
                    let FolderOpenScanPurpose::SnapshotEntryOpen(call) = &pending.purpose else {
                        unreachable!()
                    };
                    assert!(call.source.is_current(&app));
                    assert_eq!(request_id(&app), id);
                    assert!(app.snapshot_entry_navigation_sequence_is_current(id));
                    assert!(app.fs_nav_is_locked());
                }
                _ => {
                    let pdf = app.tmp.path().join("sibling.pdf");
                    app.build_window_context_for_test(1913, |sibling| {
                        sibling.pdf_password_request = Some(PdfPasswordRequest::legacy(pdf));
                    });
                }
            }
            if app.folder_pane_open_pending.is_some() {
                tx.send(result).unwrap();
                app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
            }
            assert!(app.folder_pane_open_pending.is_none());
            assert_eq!(app.current_folder.as_ref(), Some(&a));
            assert!(!app.fs_nav_is_locked());
            if stale == "navigation" {
                assert!(token.load(Ordering::Relaxed));
                assert_eq!(app.items_generation, generation);
                assert_eq!(app.items, items);
                assert_eq!(app.selected, selected);
                assert_eq!(app.fullscreen_idx, Some(0));
                assert_eq!(app.folder_nav_history_snapshot(), history);
                assert!(app.fs_holdover_tex.is_none());
                FINISHES.with(|events| {
                    assert_eq!(
                        events
                            .borrow()
                            .iter()
                            .filter(|(owner, _)| *owner == id)
                            .copied()
                            .collect::<Vec<_>>(),
                        vec![(id, FsNavigationSequenceFinish::Superseded)]
                    )
                });
            }
        }
    }

    #[test]
    fn section1913_policy_rescan_keeps_request_token_and_start_time() {
        let (mut app, ctx, _, b) = fixture(false, true);
        next(&mut app, &ctx, false);
        let id = request_id(&app);
        let start = app.folder_pane_open_pending.as_ref().unwrap().started_at;
        let (tx, result, token) = hold(&mut app);
        app.settings.show_hidden_files = !app.settings.show_hidden_files;
        tx.send(result).unwrap();
        assert!(app.poll_folder_pane_open(&ctx).is_none());
        let pending = app.folder_pane_open_pending.as_ref().unwrap();
        assert_eq!(request_id(&app), id);
        assert_eq!(pending.started_at, start);
        assert!(Arc::ptr_eq(&pending.cancel, &token));
        let FolderOpenScanPurpose::SnapshotEntryOpen(call) = &pending.purpose else {
            unreachable!()
        };
        assert_eq!(call.rescans, 1);
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&b));
    }

    #[test]
    fn section1913_true_close_handlers_and_focus_guard_retire_late_reply_with_viewer_exited() {
        use crate::ring_shortcut::{RightDragContext, RingActionId, RingShortcutContext};
        for close in ["escape", "enter", "right-click", "gamepad", "focus"] {
            let (mut app, ctx, _, _) = fixture(true, true);
            next(&mut app, &ctx, false);
            let id = request_id(&app);
            let (tx, result, token) = hold(&mut app);
            app.fs_info_panel.locked = true;
            if close == "focus" {
                app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
                    owner: app.projected_viewer_context_id(),
                    generation: app.fs_viewport_generation,
                    recreate_after_hide: false,
                });
                app.viewer_presentation = ViewerPresentation::Fullscreen;
                app.fs_focus_grace_elapsed = true;
                app.settings.fullscreen_keep_on_app_switch = false;
                app.reconcile_fullscreen_after_main_focus(&ctx, true, false, false);
            } else if close == "gamepad" {
                app.apply_ring_action(
                    &ctx,
                    RingShortcutContext::ImageFullscreen,
                    RingActionId::CloseFullscreen,
                    "section1913",
                )
                .navigation;
            } else {
                ctx.begin_pass(egui::RawInput {
                    events: if close == "right-click" {
                        vec![]
                    } else {
                        vec![egui::Event::Key {
                            key: if close == "enter" {
                                egui::Key::Enter
                            } else {
                                egui::Key::Escape
                            },
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }]
                    },
                    ..Default::default()
                });
                let accepted = if close == "right-click" {
                    app.settings.ring_shortcuts.short_right_click_image =
                        crate::ring_shortcut::ViewerShortRightClickAction::CloseFullscreen;
                    app.apply_viewer_short_right_click_action(
                        RightDragContext::ImageFullscreen,
                        Some(0),
                        egui::pos2(100.0, 100.0),
                    )
                } else {
                    app.handle_fs_key_input(&ctx, 0, false).close
                };
                assert!(accepted, "{close}");
                app.handle_fs_navigation(
                    &ctx,
                    accepted,
                    false,
                    None,
                    None,
                    None,
                    crate::ui_fullscreen::FsPageNav::None,
                    None,
                    0,
                );
                ctx.end_pass().drop_without_applying_deltas();
            }
            assert!(token.load(Ordering::Relaxed), "{close}");
            assert!(tx.send(result).is_err());
            assert!(app.folder_pane_open_pending.is_none());
            assert_eq!(app.fullscreen_idx, None, "{close}");
            assert!(!app.fs_info_panel.locked);
            FINISHES.with(|events| {
                assert_eq!(
                    events
                        .borrow()
                        .iter()
                        .filter(|(owner, _)| *owner == id)
                        .copied()
                        .collect::<Vec<_>>(),
                    vec![(id, FsNavigationSequenceFinish::ViewerExited)]
                )
            });
            app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
            app.open_fullscreen(0, HistoryTrigger::UserChosen);
            assert!(!app.fs_info_panel.locked);
        }
    }

    #[test]
    fn section1913_modal_refusal_releases_holdover_and_reschedules_slideshow() {
        for slideshow in [false, true] {
            let (mut app, ctx, a, _) = fixture(false, true);
            let pdf = app.tmp.path().join("modal.pdf");
            app.build_window_context_for_test(19130, |sibling| {
                sibling.pdf_password_request = Some(PdfPasswordRequest::legacy(pdf));
            });
            app.slideshow_playing = slideshow;
            let before = std::time::Instant::now();
            app.slideshow_next_at = before;
            app.capture_fs_nav_holdover(0);
            if slideshow {
                assert!(app.snapshot_advance_for_slideshow(&ctx, true));
            } else {
                assert!(!app.snapshot_navigate(
                    &ctx,
                    true,
                    false,
                    false,
                    HistoryTrigger::UserChosen
                ));
            }
            assert!(app.folder_pane_open_pending.is_none());
            assert!(app.fs_holdover_tex.is_none());
            assert!(!app.fs_nav_is_locked());
            assert_eq!(app.current_folder.as_ref(), Some(&a));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.slideshow_playing, slideshow);
            if slideshow {
                assert!(app.slideshow_next_at > before);
                let deadline = app.slideshow_next_at;
                for _ in 0..3 {
                    ctx.begin_pass(Default::default());
                    app.handle_fs_navigation(
                        &ctx,
                        false,
                        false,
                        None,
                        None,
                        None,
                        crate::ui_fullscreen::FsPageNav::None,
                        None,
                        0,
                    );
                    ctx.end_pass().drop_without_applying_deltas();
                    app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
                    assert!(std::time::Instant::now() < app.slideshow_next_at);
                    assert_eq!(app.slideshow_next_at, deadline);
                    assert!(app.folder_pane_open_pending.is_none());
                }
            }
        }
    }

    #[test]
    fn section1913_grid_wait_drops_item_key_and_keeps_existing_overlay_grace() {
        let (mut app, ctx, _, b) = fixture(true, false);
        assert!(app.snapshot_navigate_grid_page(false));
        let (tx, result, _) = hold(&mut app);
        let start = app.folder_pane_open_pending.as_ref().unwrap().started_at;
        assert!(
            app.direct_navigation_wait_overlay_delay_at(
                start + std::time::Duration::from_millis(499)
            )
            .is_some()
        );
        assert!(
            app.direct_navigation_wait_overlay_delay_at(
                start + std::time::Duration::from_millis(501)
            )
            .is_none()
        );
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
        assert!(app.handle_keyboard(&ctx).is_none());
        ctx.end_pass().drop_without_applying_deltas();
        assert_eq!(app.fullscreen_idx, None);
        tx.send(result).unwrap();
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&b));
        assert_eq!(app.fullscreen_idx, Some(1));
        ctx.begin_pass(Default::default());
        assert!(app.handle_keyboard(&ctx).is_none());
        ctx.end_pass().drop_without_applying_deltas();
        assert_eq!(app.fullscreen_idx, Some(1));
    }

    #[test]
    fn section1913_nonmain_snapshot_entry_stays_synchronous_and_main_wait_is_isolated() {
        let (mut app, ctx, _, b) = fixture(false, true);
        next(&mut app, &ctx, false);
        let (_tx, _result, token) = hold(&mut app);
        let id = request_id(&app);
        let sibling = app.build_window_context_for_test(19131, |sibling| {
            sibling.current_folder = Some(b.parent().unwrap().to_path_buf());
            sibling.items = vec![GridItem::Folder(b.clone())];
            sibling.thumbnails = vec![ThumbnailState::Failed];
            sibling.image_metas = vec![Some((0, 0))];
            sibling.visible_indices = vec![0];
            sibling.activate_snapshot(SnapshotSourceLabel::Mixed);
        });
        app.with_viewer_context(sibling, |sibling| {
            sibling.finish_page_identity_preparation_for_test();
            assert!(!sibling.direct_navigation_scan_pending());
            assert!(!sibling.main_pane_scan_holds_source_view());
            let scans = folder_scan::caller_scan_count_for_test();
            assert!(sibling.snapshot_navigate_grid(true));
            assert_eq!(folder_scan::caller_scan_count_for_test(), scans + 1);
            assert_eq!(sibling.current_folder.as_ref(), Some(&b));
            assert!(sibling.folder_pane_open_pending.is_none());
        })
        .expect("test viewer context must remain mounted");
        assert_eq!(request_id(&app), id);
        assert!(!token.load(Ordering::Relaxed));
    }

    fn with_section1996_nonmain_reader(
        kind: &str,
        check: impl FnOnce(&mut App, &egui::Context, &Path, &Path),
    ) {
        let (mut app, ctx, source, folder) = fixture(false, false);
        let target = if matches!(kind, "folder" | "missing-folder") {
            folder
        } else {
            let target = app.tmp.path().join(format!("target.{kind}"));
            // Refusal/classification is tested before native decoding or enumeration.
            std::fs::write(&target, b"book").unwrap();
            target
        };
        let sibling = app.build_window_context_for_test(19960, |sibling| {
            sibling.current_folder = Some(source.parent().unwrap().to_path_buf());
            sibling.items = vec![
                GridItem::Folder(source.clone()),
                match kind {
                    "folder" | "missing-folder" => GridItem::Folder(target.clone()),
                    "zip" => GridItem::ZipFile(target.clone()),
                    _ => GridItem::PdfFile(target.clone()),
                },
            ];
            sibling.thumbnails = vec![ThumbnailState::Failed; 2];
            sibling.image_metas = vec![None; 2];
            sibling.visible_indices = vec![0, 1];
            sibling.activate_snapshot(SnapshotSourceLabel::Mixed);
        });
        app.with_window_context_for_test(sibling, |sibling| {
            assert!(!sibling.main_folder_history_available());
            sibling.finish_page_identity_preparation_for_test();
            assert_eq!(
                sibling.snapshot_load_grid_with_scan(
                    source.clone(),
                    Some(folder_scan::scan_directory(&source)),
                    None,
                    Some(OpenPathKind::Directory),
                ),
                FolderOpenOutcome::Loaded
            );
            sibling.finish_page_identity_preparation_for_test();
            sibling.open_fullscreen(1, HistoryTrigger::UserChosen);
            install_materialized_page(sibling, &ctx, 1, 1996);
        });
        if kind == "folder" {
            // A sibling modal survives the tested reader's content-only teardown.
            app.pdf_password_request =
                Some(PdfPasswordRequest::legacy(app.tmp.path().join("modal.pdf")));
        } else if kind == "missing-folder" {
            // The fixed entry remains after this disposable fixture's folder disappears.
            std::fs::rename(&target, target.with_extension("moved")).unwrap();
        }
        app.with_window_context_for_test(sibling, |sibling| {
            check(sibling, &ctx, &source, &target);
        });
    }

    #[test]
    fn section1996_refused_snapshot_reader_never_opens_old_item_and_finishes_navigation() {
        for kind in ["zip", "pdf", "folder", "missing-folder"] {
            for caller in ["typed", "fullscreen", "plain-entry"] {
                with_section1996_nonmain_reader(kind, |app, ctx, source, _| {
                    if !matches!(kind, "folder" | "missing-folder") {
                        app.settings
                            .file_type_visibility
                            .excluded_extensions
                            .insert(kind.into());
                    }
                    let generation = app.items_generation;
                    let history = app.folder_nav_history_snapshot();
                    let snapshot_generation = app.snapshot.as_ref().unwrap().generation_id;
                    app.begin_fs_folder_navigation_sequence(ctx, 1);
                    app.fs_info_panel.locked = true;
                    app.feedback_toasts_for_test.clear();
                    match caller {
                        "typed" => {
                            assert_eq!(
                                app.snapshot_open_entry_with_navigation(
                                    1,
                                    false,
                                    HistoryTrigger::UserChosen,
                                    Some(ctx),
                                ),
                                SnapshotEntryOpen::Refused
                            );
                            // Typed producers leave terminal cleanup to their entry caller.
                            app.finish_required_fullscreen_folder_scan_failure();
                        }
                        "fullscreen" => assert!(!app.snapshot_open_entry_release_lock_if_direct(
                            1,
                            false,
                            HistoryTrigger::UserChosen,
                            Some(ctx),
                        )),
                        _ => {
                            assert!(!app.snapshot_open_entry(1, false, HistoryTrigger::UserChosen))
                        }
                    }
                    assert_eq!(app.fullscreen_idx, None, "{kind}/{caller}");
                    assert_eq!(app.current_folder.as_deref(), Some(source));
                    assert_eq!(app.items_generation, generation);
                    assert_eq!(app.folder_nav_history_snapshot(), history);
                    assert_eq!(
                        app.snapshot.as_ref().unwrap().generation_id,
                        snapshot_generation
                    );
                    assert!(app.fs_nav_after_pdf_enumerate.is_none());
                    assert!(app.pdf_enumerate_pending.is_none());
                    assert!(app.zip_enumerate_pending.is_none());
                    assert!(!app.fs_nav_is_locked());
                    assert!(app.fs_holdover_tex.is_none());
                    assert!(
                        !app.fs_info_panel.locked,
                        "failed reader must end panel ownership"
                    );
                    if kind != "folder" {
                        assert_eq!(app.feedback_toasts_for_test.len(), 1, "one loader refusal");
                    }
                });
            }
        }
    }

    #[test]
    fn section1996_grid_snapshot_refusal_returns_false_without_changing_location() {
        for kind in ["zip", "pdf", "folder", "missing-folder"] {
            with_section1996_nonmain_reader(kind, |app, _, source, _| {
                app.close_fullscreen();
                if !matches!(kind, "folder" | "missing-folder") {
                    app.settings
                        .file_type_visibility
                        .excluded_extensions
                        .insert(kind.into());
                }
                let generation = app.items_generation;
                let history = app.folder_nav_history_snapshot();
                assert!(!app.snapshot_navigate_grid(true), "{kind}");
                assert_eq!(app.current_folder.as_deref(), Some(source));
                assert_eq!(app.items_generation, generation);
                assert_eq!(app.folder_nav_history_snapshot(), history);
                assert!(app.fullscreen_idx.is_none());
                assert!(!app.fs_nav_is_locked());
            });
        }
    }

    #[test]
    fn section1996_nonmain_epub_classification_ends_reader_without_sync_open_or_lock() {
        with_section1996_nonmain_reader("epub", |app, ctx, source, _| {
            let generation = app.items_generation;
            app.begin_fs_folder_navigation_sequence(ctx, 1);
            app.fs_info_panel.locked = true;
            app.slideshow_playing = true;
            assert!(!app.snapshot_open_entry_release_lock_if_direct(
                1,
                true,
                HistoryTrigger::UserChosen,
                Some(ctx),
            ));
            assert!(matches!(
                app.top_level_grid_view
                    .open_path_classification()
                    .and_then(|pending| pending.continuation.as_deref()),
                Some(ClassifiedOpenContinuation::Direct {
                    auto_fullscreen: false,
                    ..
                })
            ));
            assert_eq!(app.current_folder.as_deref(), Some(source));
            assert_eq!(app.items_generation, generation);
            assert!(app.fullscreen_idx.is_none());
            assert!(!app.slideshow_playing);
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            assert!(!app.fs_info_panel.locked);
        });
    }

    #[test]
    fn section1996_refusal_does_not_attach_reopen_to_incumbent_pdf_pending() {
        let (mut app, ctx, source, _) = fixture(false, true);
        let pdf = mount_verifying_pdf(&mut app, &source);
        let target = app.tmp.path().join("excluded.pdf");
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("pdf".into());
        app.begin_fs_folder_navigation_sequence(&ctx, 0);
        assert_eq!(
            app.snapshot_load_and_open_with_scan(
                target,
                false,
                None,
                HistoryTrigger::UserChosen,
                None,
                None,
                None,
            ),
            SnapshotEntryOpen::Refused
        );
        app.finish_required_fullscreen_folder_scan_failure();
        assert_eq!(app.fullscreen_idx, None);
        assert_eq!(
            app.pdf_enumerate_pending
                .as_deref()
                .map(|pending| &pending.0),
            Some(&pdf)
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
        assert!(!app.fs_nav_is_locked());
    }

    fn mount_verifying_pdf(app: &mut AppTestEnv, a: &Path) -> PathBuf {
        let pdf = a.join("warm.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        app.current_folder = Some(pdf.clone());
        app.current_folder_last_mtime = None;
        app.address = pdf.to_string_lossy().into_owned();
        app.items = vec![GridItem::PdfPage {
            pdf_path: pdf.clone(),
            page_num: 0,
            content_type: None,
        }];
        app.thumbnails = vec![ThumbnailState::Failed];
        app.image_metas = vec![Some((0, 0))];
        app.visible_indices = vec![0];
        app.fullscreen_idx = Some(0);
        app.settings.auto_fullscreen_zip_pdf = true;
        let handle = crate::pdf_loader::completed_enumerate_result_handle(
            &pdf,
            Ok(crate::pdf_loader::PdfEnumerateResult {
                pages: (0..2)
                    .map(|page_num| crate::pdf_loader::PdfPageEntry {
                        page_num,
                        mtime: 0,
                        file_size: 0,
                    })
                    .collect(),
                direction: None,
                stamp: None,
            }),
        );
        app.pdf_enumerate_pending = Some(Box::new((
            pdf.clone(),
            None,
            handle,
            Box::new(OpenRequestOwner::Navigation),
            None,
            PdfOpenPhase::CommittedVerification {
                placeholder_count: 1,
            },
            crate::pdf_loader::LeasedEpubPath::try_new(pdf.clone()).unwrap(),
        )));
        app.pdf_placeholder_count = Some(1);
        pdf
    }

    #[test]
    fn section1913_source_pdf_verification_waits_until_snapshot_adoption_or_cancel() {
        for adopt in [true, false] {
            let (mut app, ctx, a, b) = fixture(false, true);
            let pdf = mount_verifying_pdf(&mut app, &a);
            next(&mut app, &ctx, false);
            let id = request_id(&app);
            let (tx, result, _) = hold(&mut app);
            let generation = app.items_generation;
            app.poll_pdf_enumerate();
            app.poll_fs_nav_lock(&ctx);
            assert_eq!(app.items_generation, generation);
            assert!(app.pdf_enumerate_pending.is_some());
            assert!(app.snapshot_entry_navigation_sequence_is_current(id));
            assert!(app.fs_nav_is_locked());
            if adopt {
                tx.send(result).unwrap();
                app.finish_snapshot_entry_scan_for_test();
                assert_eq!(app.current_folder.as_ref(), Some(&b));
                assert!(app.pdf_enumerate_pending.is_none());
            } else {
                app.cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
                assert!(tx.send(result).is_err());
                assert!(!app.main_pane_scan_holds_source_view());
                app.poll_pdf_enumerate();
                app.finish_page_identity_preparation_for_test();
                assert_eq!(app.current_folder.as_ref(), Some(&pdf));
                assert!(app.pdf_enumerate_pending.is_none());
                assert_eq!(app.items.len(), 2);
                assert!(app.items_generation > generation);
            }
        }
    }

    #[test]
    fn section1913_source_pdf_verification_is_held_by_c5_successor_and_c5_alone() {
        for snapshot_first in [true, false] {
            let (mut app, ctx, a, _) = fixture(false, true);
            mount_verifying_pdf(&mut app, &a);
            if snapshot_first {
                next(&mut app, &ctx, false);
                let (_tx, _result, _) = hold(&mut app);
                app.poll_pdf_enumerate();
                assert!(app.pdf_enumerate_pending.is_some());
            }
            app.handle_fullscreen_close_request();
            let nav = app
                .take_pending_return_to_parent_nav()
                .expect("PDF direct-open closes to its parent");
            assert!(app.apply_fullscreen_close_nav_immediate(nav));
            let pending = app.folder_pane_open_pending.as_mut().unwrap();
            assert!(pending.purpose.closes_main_fullscreen());
            let result = pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            let (tx, rx) = mpsc::channel();
            pending.rx = rx;
            let generation = app.items_generation;
            app.poll_pdf_enumerate();
            assert!(app.main_pane_scan_holds_source_view());
            assert!(app.pdf_enumerate_pending.is_some());
            assert_eq!(app.items_generation, generation);
            tx.send(result).unwrap();
            app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&a));
            assert_eq!(app.fullscreen_idx, None);
            assert!(app.pdf_enumerate_pending.is_none());
            assert!(!app.fs_nav_is_locked());
        }
    }

    #[test]
    fn section1913_fullscreen_poll_seams_adopt_without_ui_scan() {
        for seam in ["dedicated-tail", "embedded", "native-backdrop"] {
            let (mut app, ctx, _, b) = fixture(false, true);
            next(&mut app, &ctx, false);
            let (tx, result, _) = hold(&mut app);
            let scans = folder_scan::caller_scan_count_for_test();
            tx.send(result).unwrap();
            match seam {
                "dedicated-tail" => app.post_render_main_navigation(&ctx, Default::default()),
                "embedded" => app.poll_main_embedded_required_fullscreen_folder_open(&ctx),
                _ => app.dispatch_native_backdrop_navigation(&ctx, None, false, None),
            }
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&b), "{seam}");
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(folder_scan::caller_scan_count_for_test(), scans);
        }
    }

    #[test]
    fn section1913_stale_sequence_key_cannot_finish_a_new_navigation_owner() {
        let (mut app, ctx, a, _) = fixture(false, true);
        next(&mut app, &ctx, false);
        let (tx, result, _) = hold(&mut app);
        app.begin_fs_folder_navigation_sequence(&ctx, 0);
        tx.send(result).unwrap();
        app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&a));
        assert!(matches!(
            app.fs_holdover_tex
                .as_deref()
                .and_then(FsHoldover::navigation_sequence)
                .map(|s| &s.purpose),
            Some(FsNavigationPurpose::Ordinary)
        ));
        assert!(app.fs_nav_is_locked());
    }
}
