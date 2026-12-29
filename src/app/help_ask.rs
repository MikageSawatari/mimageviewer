//! Root-only admission. Accepted opens finish before this modal can exist.
use super::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HelpAskBlock {
    Viewer,
    Modal,
    Opening,
}

impl App {
    pub(crate) fn poll_help_preparation(&mut self) {
        use crate::help_ask::HelpPreparation;
        if !self
            .help_ask
            .as_ref()
            .is_some_and(|w| matches!(w.preparation, HelpPreparation::Checking))
        {
            return;
        }
        if let Some(mut configure) = self.vlm_setup.help_configuration() {
            if let crate::help_ask::Configure::Chat { hold, .. } = &mut configure {
                *hold = Some(std::sync::Arc::new(self.idle_prepare.owner.hold()));
            }
            let window = self.help_ask.as_mut().unwrap();
            window.preparation = HelpPreparation::Decided(configure);
            window.configure_if_decided();
        }
    }

    pub(crate) fn help_ask_block(&self, ctx: &egui::Context) -> Option<HelpAskBlock> {
        if ctx.viewport_id() != egui::ViewportId::ROOT
            || self.startup_notice_viewer_open()
            || self.current_viewer_session_is_detached_or_switching()
            || !self.main_folder_history_available()
        {
            return Some(HelpAskBlock::Viewer);
        }
        if self.common_modal_dialog_open() || self.document_open_modal_admission_blocked() {
            return Some(HelpAskBlock::Modal);
        }
        if self.help_accepted_open_pending() {
            return Some(HelpAskBlock::Opening);
        }
        None
    }

    fn help_accepted_open_pending(&self) -> bool {
        // MainListRequestKind::ALL owns the list inventory (including unresolved
        // external/browser opens and PDF prerequisites). Unlike ListOrder, help
        // also waits for a direct-navigation scan and viewer-open continuations.
        self.main_list_request_pending()
            // A resolver may already own a detached bookmark target before its
            // viewer exists. Help waits for that request too; ListOrder does not.
            || self.startup_open_path_resolve_pending.is_some()
            || self.direct_navigation_scan_pending()
            || self.folder_pane_open_pending.is_some()
            || self.pending_auto_fs_open
            || self.pending_rating_view_zipdir_open.is_some()
            || self.media_navigation_pending.is_some()
            || self.search_pending.is_some()
            || self.global_search.pending.is_some()
            || self.stack_script_pending.is_some()
            || self.fs_nav_deferred_reopen_wait_active()
            || self.archive_convert.is_some()
            || self.saved_group_open.is_some()
            || self.sidecar_restore.is_some()
            || self.location_navigation_pending()
            || self.smart_folder_transition.is_some()
            || self.staged_smart_child_preflight_from_visible_scope()
            || self.book_composition_permission.open_pending()
            || self.fs_nav_after_pdf_enumerate.is_some()
            || matches!(self.bookmark_view_state, Some(super::BookmarkViewState::Opening { .. }))
            || self.top_level_grid_view.collection_session().is_some_and(|session| {
                matches!(&session.load,
                    super::top_level_grid_view::CollectionGridLoadState::RequestNeeded { installed: None, .. }
                    | super::top_level_grid_view::CollectionGridLoadState::Snapshot { installed: None, .. }
                    | super::top_level_grid_view::CollectionGridLoadState::Preparing { installed: None, .. })
            })
    }

    pub(crate) fn open_help_ask(&mut self, ctx: &egui::Context) {
        if let Some(block) = self.help_ask_block(ctx) {
            if block == HelpAskBlock::Opening {
                self.show_feedback_toast("開いている途中です。終わってから使ってください".into());
            } else if block == HelpAskBlock::Modal && self.remote_session_blocks_local_control() {
                self.show_feedback_toast("リモート閲覧中は使えません".into());
            }
            return;
        }
        let lease = if let Some(handle) = self.remote_session_handle() {
            let Some(lease) = handle.try_local_modal_lease_with_notice(
                "PC でマニュアルに質問の窓を使っています。閉じてから接続してください",
            ) else {
                self.show_feedback_toast("リモート閲覧中は使えません".into());
                return;
            };
            Some(lease)
        } else {
            None
        };
        // Check after lease admission: no new remote acquisition can intervene.
        if self.remote_help_return_pending() {
            drop(lease);
            self.show_feedback_toast("少し待ってから使ってください".into());
            return;
        }
        match crate::help_ask::HelpAskWindow::open(ctx, lease) {
            Ok(mut window) => {
                use crate::help_ask::{Configure, HelpPreparation, SearchOnlyReason as R};
                #[cfg(windows)]
                let reason = if self.caption_job.is_some()
                    || self.transcript_job.is_some()
                    || self.vlm_setup.help_reserved()
                    || self.asr_setup.help_reserved()
                {
                    Some(R::JobRunning)
                } else if self.vlm_setup.help_pack_changing() {
                    Some(R::PackChanging)
                } else {
                    None
                };
                #[cfg(not(windows))]
                let reason = Some(R::GpuIneligible);
                if let Some(reason) = reason {
                    window.preparation =
                        HelpPreparation::Decided(Configure::SearchOnly(Some(reason)));
                    window.configure_if_decided();
                } else {
                    self.vlm_setup.ensure_checked(ctx);
                }
                self.help_ask = Some(window);
                self.poll_help_preparation();
            }
            Err(_) => {
                crate::logger::log("help: session thread startup failed");
                self.show_feedback_toast(
                    "マニュアルの検索を開始できませんでした。窓を開き直してください".into(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_modal_blocks_external_and_second_instance_admission() {
        let mut app = super::super::setup_app_for_test();
        let (window, _commands, _events, _) = crate::help_ask::test_window(None);
        app.help_ask = Some(window);
        assert_eq!(
            app.modal_dialog_block_reason_filtered(false, false),
            Some("help_ask")
        );
        assert!(app.document_open_nonarchive_modal_admission_blocked());
        assert!(app.activation_open_precheck(None).is_some());
        assert!(!app.grid_open_from_click_allowed());
    }

    #[cfg(windows)]
    #[test]
    fn help_modal_holds_second_instance_and_browser_handoff_in_channel() {
        use crate::app::{ViewerOpenIntent, ViewerOpenRequest};
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let (window, _commands, _events, _) = crate::help_ask::test_window(None);
        app.help_ask = Some(window);
        for intent in [
            ViewerOpenIntent::Preferences,
            ViewerOpenIntent::ExternalView {
                placement: None,
                main_return: crate::app::external_open::MainReturn::Keep,
            },
        ] {
            let path = app.tmp.path().join("held-browser.png");
            app.activation_open_path_tx
                .send(
                    crate::single_instance::ActivationOpenPath::received_with_request(
                        path.clone(),
                        None,
                        ViewerOpenRequest::new(intent),
                    ),
                )
                .unwrap();
            app.poll_activation_open_paths(&ctx);
            assert!(app.startup_open_path.is_none());
            assert!(app.startup_open_path_resolve_pending.is_none());
            assert_eq!(app.activation_open_path_rx.try_recv().unwrap().path, path);
        }
    }

    #[test]
    fn help_modal_blocks_slideshow_and_media_next_before_mutation() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let (window, _commands, _events, _) = crate::help_ask::test_window(None);
        app.help_ask = Some(window);
        app.advance_slideshow(&ctx, 0); // empty items are safe only if admission returns first
        assert!(app.fullscreen_idx.is_none());
        app.start_media_navigation_candidate_resolution(
            &ctx,
            Vec::new(),
            1,
            "help-test",
            super::super::MediaNavigationAction::VideoContinuousEof {
                fs_idx: 0,
                seek_serial: 1,
                player_identity: 1,
            },
        );
        assert!(app.media_navigation_pending.is_none());
        assert!(app.media_navigation_resolver.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn help_modal_blocks_detached_activation_at_existing_admission() {
        use super::super::detached_activation::{
            DetachedActivationDecision, DetachedActivationSource,
        };
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let (window, _commands, _events, _) = crate::help_ask::test_window(None);
        app.help_ask = Some(window);
        let request =
            app.detached_activation_request(&ctx, 17, DetachedActivationSource::ClientClick);
        assert_eq!(
            app.detached_activation_admission(&ctx, &request),
            DetachedActivationDecision::ModalOwned
        );
    }

    #[test]
    fn help_modal_blocks_remote_server_ui_entry() {
        let mut app = super::super::setup_app_for_test();
        let (window, _commands, _events, _) = crate::help_ask::test_window(None);
        app.help_ask = Some(window);
        app.open_remote_connection_dialog();
        assert!(!app.remote_connection_dialog_open());
    }

    #[cfg(windows)]
    #[test]
    fn help_root_close_releases_window_before_tray_policy() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        app.settings.minimize_to_tray_on_close = true;
        app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        let handle = crate::remote_ipc::session::SessionHandle::new();
        let (window, _commands, _events, lifetime) =
            crate::help_ask::test_window(Some(handle.try_local_modal_lease().unwrap()));
        app.help_ask = Some(window);
        let mut raw = egui::RawInput::default();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        ctx.begin_pass(raw);
        let snapshot = app.accept_root_lifecycle_before_frame(&ctx);
        app.service_root_lifecycle_tray_checkpoint(&ctx, snapshot);
        assert!(app.help_ask.is_none());
        assert!(lifetime.exit.load(std::sync::atomic::Ordering::Acquire));
        assert!(handle.try_local_modal_lease().is_some());
        assert!(!app.window_visible);
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn help_admission_refuses_existing_detached_viewer() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        app.build_active_context_for_test(
            Some(1124),
            super::super::DetachedSource::Image,
            |viewer| {
                viewer.fullscreen_idx = Some(0);
                viewer.viewer_presentation = super::super::ViewerPresentation::DetachedWindow;
            },
        );
        assert_eq!(app.help_ask_block(&ctx), Some(HelpAskBlock::Viewer));
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
    }

    #[test]
    fn help_admission_rejects_fullscreen_and_other_modal() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        app.fullscreen_idx = Some(0);
        assert_eq!(app.help_ask_block(&ctx), Some(HelpAskBlock::Viewer));
        app.fullscreen_idx = None;
        app.show_about_dialog = true;
        assert_eq!(app.help_ask_block(&ctx), Some(HelpAskBlock::Modal));
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
    }

    #[test]
    fn help_admission_preserves_accepted_open_before_completion() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        app.pending_auto_fs_open = true;
        assert!(app.help_accepted_open_pending());
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
        assert!(app.pending_auto_fs_open);
        app.pending_auto_fs_open = false; // original owner completes normally
        app.pending_reload = true;
        assert!(app.help_accepted_open_pending());
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
        assert!(app.pending_reload);
    }

    #[test]
    fn help_admission_keeps_unresolved_explicit_open_request() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let path = app.tmp.path().join("accepted.png");
        app.set_startup_open_request(super::super::ExplicitOpenPath::new(
            path.clone(),
            super::super::ViewerOpenRequest::preferences(),
        ));
        assert!(app.help_accepted_open_pending());
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
        assert_eq!(app.startup_open_path.as_ref().unwrap().path, path);
    }

    #[test]
    fn help_refused_during_resolve_keeps_receiver_and_adopts_completion_once() {
        use super::super::*;
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let target = app.tmp.path().join("accepted-folder");
        std::fs::create_dir(&target).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        app.startup_open_path_resolve_pending = Some(Box::new(StartupOpenPathResolvePending {
            requested: crate::pdf_loader::LeasedEpubPath::try_new(target.clone()).unwrap(),
            owner: StartupOpenPathOwner::InitialStartup(ViewerOpenRequest::preferences()),
            navigation: None,
            cancel: cancel.clone(),
            rx,
            started_at: std::time::Instant::now(),
            toast_shown: false,
            scan_phase: std::sync::Arc::new(startup_ops::StartupScanPhase::new()),
            input_kind: startup_ops::StartupResolveInputKind::Explicit(
                StartupOpenPathSource::InitialStartup,
            ),
            held_resolve_for_activation_admission: None,
            diagnostic: None,
        }));
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
        assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
        let policy = app.folder_scan_policy();
        assert!(
            tx.send(StartupOpenPathResolveResult {
                requested: target.clone(),
                resolved: Some(crate::folder_tree::OpenablePathResolution {
                    path: target.clone(),
                    kind: crate::folder_tree::OpenablePathKind::Directory,
                    requested_is_file: false,
                }),
                rar_volume_proof: None,
                bookmark_relative_page_openable: None,
                elapsed_ms: 1.0,
                direct_media: None,
                folder_scan: Some(Ok(scan_directory(&target))),
                scan_policy: Some(policy),
                scan_policy_mixed: false,
                default_target: None,
            })
            .is_ok()
        );
        app.poll_startup_open_path_resolve(&ctx);
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert_eq!(app.current_folder.as_ref(), Some(&target));
        let generation = app.items_generation;
        app.poll_startup_open_path_resolve(&ctx);
        assert_eq!(app.items_generation, generation);
    }

    #[test]
    fn help_remote_lease_refusal_does_not_create_window() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let handle = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        let _lease = handle.try_local_modal_lease().unwrap();
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
    }

    #[test]
    fn help_remote_owner_refuses_window_and_window_lease_refuses_acquire() {
        let mut app = super::super::setup_app_for_test();
        let ctx = egui::Context::default();
        let handle = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        let request = || mimageviewer_ipc::SessionAcquireRequest {
            client_id: "help-test".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        };
        let (window, _commands, _events, _) =
            crate::help_ask::test_window(Some(handle.try_local_modal_lease().unwrap()));
        app.help_ask = Some(window);
        assert_eq!(
            handle.acquire(request()).status,
            mimageviewer_ipc::SessionStatus::LocalInUse
        );
        app.help_ask.take();
        assert_eq!(
            handle.acquire(request()).status,
            mimageviewer_ipc::SessionStatus::Active
        );
        app.open_help_ask(&ctx);
        assert!(app.help_ask.is_none());
    }
}
