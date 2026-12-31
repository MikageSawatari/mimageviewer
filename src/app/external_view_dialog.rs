//! Dialog ownership and drawing destination share the same presentation query.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainContextDialog {
    ArchiveConversion,
    Document,
}

impl App {
    /// Native activation only: callers retain ownership of tray sync and egui focus.
    #[cfg(windows)]
    fn activate_main_for_root_dialog(
        &mut self,
        ctx: &egui::Context,
        _state: external_open::MainReturn,
    ) -> bool {
        #[cfg(test)]
        if test_effects::intercept(_state, egui::ViewportId::ROOT) {
            return true;
        }
        if let (Some(hwnd), Some(slot)) = (self.main_hwnd, self.placement_slot.as_ref()) {
            crate::window_activation::activate_main_window(hwnd, slot, ctx, "main_context_dialog");
        }
        false
    }

    // Shared by root dialogs and accepted navigation to the main list.
    pub(crate) fn reveal_minimized_main_for_root_dialog(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if self.external_view_main_return_now(ctx) == external_open::MainReturn::Minimize {
            self.activate_main_for_root_dialog(ctx, external_open::MainReturn::Minimize);
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    /// Errors keep ordinary opens' existing behavior. Only the current adopted
    /// external open promotes an error to a response-waiting dialog.
    pub(crate) fn foreground_external_view_error(
        &mut self,
        adoption: Option<ViewerOpenAdoption>,
        dialog: MainContextDialog,
        ctx: &egui::Context,
    ) {
        if adoption.is_some_and(ViewerOpenAdoption::requests_viewer) {
            self.foreground_main_context_dialog(dialog, ctx);
        }
    }

    /// The error already brought its owner forward. Consume its terminal without
    /// focusing again, unless the user hid/minimized the main window meanwhile.
    #[cfg(windows)]
    pub(crate) fn foreground_external_view_error_terminal(
        &mut self,
        adoption: ViewerOpenAdoption,
        ctx: &egui::Context,
    ) {
        if adoption.requests_viewer()
            && self.projected_viewer_context_id() == self.viewer_context_main()
        {
            let state = self.external_view_main_return_now(ctx);
            if state != external_open::MainReturn::Keep {
                self.foreground_external_view_terminal(adoption, ctx);
            }
        }
    }

    pub(crate) fn main_context_dialog_viewport(
        &self,
        dialog: MainContextDialog,
    ) -> Option<egui::ViewportId> {
        #[cfg(windows)]
        {
            if self.projected_viewer_context_id() != self.viewer_context_main() {
                return Some(egui::ViewportId::ROOT);
            }
            if dialog == MainContextDialog::ArchiveConversion
                && self.native_video_fullscreen_active_for_main_backdrop()
            {
                return None;
            }
        }
        let dedicated = match dialog {
            MainContextDialog::ArchiveConversion => {
                #[cfg(windows)]
                {
                    self.fullscreen_idx.is_some()
                        && !self.fullscreen_embedded_still_active()
                        && self.viewer_presentation == ViewerPresentation::Fullscreen
                }
                #[cfg(not(windows))]
                {
                    false
                }
            }
            MainContextDialog::Document => {
                self.fullscreen_idx.is_some()
                    && !self.fullscreen_embedded_still_active()
                    && !self.current_viewer_context_contains_video()
            }
        };
        if dedicated {
            return Some(self.fullscreen_viewport_id());
        }
        Some(egui::ViewportId::ROOT)
    }

    /// Independent contexts retain their own viewport callback; the main context uses
    /// the same destination query as transition-time foregrounding.
    pub(crate) fn document_dialog_draws_in(&self, ctx: &egui::Context) -> bool {
        #[cfg(windows)]
        if self.projected_viewer_context_id() != self.viewer_context_main() {
            return true;
        }
        self.main_context_dialog_viewport(MainContextDialog::Document) == Some(ctx.viewport_id())
    }

    /// Called once at a response-waiting transition, never by repeated drawing.
    pub(crate) fn foreground_main_context_dialog(
        &mut self,
        dialog: MainContextDialog,
        ctx: &egui::Context,
    ) {
        #[cfg(windows)]
        {
            if self.projected_viewer_context_id() != self.viewer_context_main() {
                return;
            }
            let state = self.external_view_main_return_now(ctx);
            if state == external_open::MainReturn::Keep {
                return;
            }
            let Some(destination) = self.main_context_dialog_viewport(dialog) else {
                // Archive callers prepare content-close before resolving this destination.
                return;
            };
            if destination == egui::ViewportId::ROOT {
                let suppress_native = self.activate_main_for_root_dialog(ctx, state);
                if state == external_open::MainReturn::Tray && !suppress_native {
                    self.sync_after_restore(ctx);
                }
                ctx.send_viewport_cmd_to(destination, egui::ViewportCommand::Focus);
            } else {
                #[cfg(test)]
                let suppress_native = test_effects::intercept(state, destination);
                #[cfg(not(test))]
                let suppress_native = false;
                if state == external_open::MainReturn::Tray && !suppress_native {
                    self.restore_for_browser_overlay(ctx);
                }
                // The transition owns this command; main-focus debounce must not discard it.
                self.restore_fullscreen_focus_commands(ctx);
            }
        }
        #[cfg(not(windows))]
        let _ = (dialog, ctx);
    }

    pub(crate) fn staged_conversion_viewer_adoption(
        &self,
        request_id: u64,
    ) -> Option<ViewerOpenAdoption> {
        match self.top_level_grid_view.history_navigation_transition()? {
            HistoryNavigationTransition::Physical(request)
                if request.request_id == request_id
                    && self.physical_history_source_is_current(request) =>
            {
                Some(request.navigation.viewer_adoption())
            }
            HistoryNavigationTransition::Collection(request)
                if request.request_id == request_id
                    && self.collection_history_source_is_current(request) =>
            {
                Some(request.navigation.viewer_adoption())
            }
            _ => None,
        }
    }

    pub(crate) fn archive_conversion_viewer_adoption(
        &self,
        completion: &crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy,
        deferred_adoption: Option<ViewerOpenAdoption>,
    ) -> Option<ViewerOpenAdoption> {
        use crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy;
        match completion {
            ArchiveConvertCompletionPolicy::StagedHistory(_, request_id) => {
                self.staged_conversion_viewer_adoption(*request_id)
            }
            _ => deferred_adoption,
        }
    }

    pub(crate) fn epub_conversion_viewer_adoption(
        &self,
        state: &crate::ui_dialogs::epub_convert::EpubConvertState,
    ) -> Option<ViewerOpenAdoption> {
        use crate::ui_dialogs::epub_convert::EpubOpenContinuation;
        state
            .open_restore
            .adoption
            .as_ref()
            .map(|adoption| adoption.navigation.viewer_adoption())
            .or_else(|| match state.continuation {
                EpubOpenContinuation::StagedHistory { request_id, .. } => {
                    self.staged_conversion_viewer_adoption(request_id)
                }
                EpubOpenContinuation::Direct { .. } => state
                    .deferred_fullscreen
                    .as_ref()
                    .map(|reopen| reopen.viewer_adoption),
            })
    }
}

#[cfg(all(test, windows))]
pub(crate) mod test_effects {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static EFFECTS: RefCell<Option<Vec<(external_open::MainReturn, egui::ViewportId)>>> = const { RefCell::new(None) };
    }

    pub(in crate::app) fn intercept(
        state: external_open::MainReturn,
        destination: egui::ViewportId,
    ) -> bool {
        EFFECTS.with_borrow_mut(|effects| {
            if let Some(effects) = effects {
                effects.push((state, destination));
                true
            } else {
                false
            }
        })
    }

    pub(crate) fn refuse_close(app: &mut App, root: &std::path::Path) {
        let folder = root.join("section1119-close-refusal");
        std::fs::create_dir_all(&folder).unwrap();
        let mut builder =
            crate::book_append_undo::AppendReceiptBuilder::begin(root, &folder, "test".into())
                .unwrap();
        let page = folder.join("page.png");
        std::fs::write(&page, b"page").unwrap();
        builder.record(&page).unwrap();
        let receipt = crate::book_append_undo::BookAppendUndoReceipt {
            files: builder.finish().unwrap(),
            operation_id: 1119,
            source_context: app.projected_viewer_context_id(),
            accepted_revision: app.book_append_undo_revision,
        };
        let (_, rx) = std::sync::mpsc::channel();
        app.book_op_pending = Some(crate::books::BookOpPending {
            rx,
            intent: crate::books::BookOpIntent::UndoAppend { receipt },
            shelf_scope: None,
        });
    }

    pub(crate) struct Scope;
    impl Scope {
        pub(crate) fn new() -> Self {
            EFFECTS.with_borrow_mut(|effects| {
                assert!(effects.is_none());
                *effects = Some(Vec::new());
            });
            Self
        }

        pub(crate) fn take(&self) -> Vec<(external_open::MainReturn, egui::ViewportId)> {
            EFFECTS.with_borrow_mut(|effects| std::mem::take(effects.as_mut().unwrap()))
        }
    }
    impl Drop for Scope {
        fn drop(&mut self) {
            EFFECTS.with_borrow_mut(|effects| *effects = None);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::test_effects::Scope;
    use super::*;
    use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
    use crate::ui_dialogs::archive_convert::{
        ArchiveConvertCompletionPolicy, ArchiveConvertMsg, ArchiveConvertPhase,
        ArchiveConvertState, ArchiveScanOutcome,
    };
    use crate::ui_dialogs::epub_convert::{EpubConvertState, EpubOpenContinuation};

    fn fixture() -> AppTestEnv {
        let mut app = setup_app();
        app.active_quick_folder_slot = None;
        app.initialized = true;
        app.window_visible = true;
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app
    }

    fn input(state: external_open::MainReturn, viewport: egui::ViewportId) -> egui::RawInput {
        let mut input = egui::RawInput {
            viewport_id: viewport,
            ..Default::default()
        };
        input.viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                minimized: Some(state == external_open::MainReturn::Minimize),
                ..Default::default()
            },
        );
        if viewport != egui::ViewportId::ROOT {
            input.viewports.insert(
                viewport,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
        }
        input
    }

    fn fullscreen(app: &mut App) {
        app.items = vec![GridItem::Image(PathBuf::from("dialog-page.png"))];
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
    }

    fn focus_count(output: &egui::FullOutput, viewport: egui::ViewportId) -> usize {
        output.viewport_output.get(&viewport).map_or(0, |viewport| {
            viewport
                .commands
                .iter()
                .filter(|cmd| matches!(cmd, egui::ViewportCommand::Focus))
                .count()
        })
    }

    fn summary() -> crate::archive_converter::ArchiveImageSummary {
        crate::archive_converter::ArchiveImageSummary {
            image_count: 1,
            total_uncompressed_bytes: 100,
            nested_archive_count: 0,
        }
    }

    fn archive(app: &mut App, suppress: bool) -> mpsc::Sender<ArchiveConvertMsg> {
        let (tx, rx) = mpsc::channel();
        app.archive_convert = Some(Box::new(ArchiveConvertState {
            src_path: PathBuf::from("dialog.rar"),
            input_seq: 0,
            format: crate::archive_converter::ArchiveFormat::Rar,
            password: None,
            password_input: String::new(),
            phase: ArchiveConvertPhase::Scanning,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
            pending_nav: None,
            pending_direct_nav: None,
            allow_direct_read: false,
            completion: ArchiveConvertCompletionPolicy::Navigation(
                crate::app::ViewerContextId::for_test(0),
            ),
            restore_intent: StartupListIntent::ExplicitList,
            pending_sibling_output: None,
            auto_fullscreen: false,
            deferred_fullscreen: None,
            suppress_confirm: suppress,
            suppress_confirm_next_time: false,
        }));
        tx
    }

    fn epub(app: &mut App) -> impl FnOnce() + use<> {
        let path = PathBuf::from("dialog.epub");
        let mut state = EpubConvertState::completed_for_test(
            path,
            OpenRequestOwner::Navigation,
            crate::epub_cache::PublishOutcome::Published,
            app.top_level_grid_view.generation(),
            app.smart_folder_transition_sequence,
            StartupListIntent::ExplicitList,
        );
        let send = state.fake_inspected_sender_for_test();
        app.epub_convert = Some(state);
        send
    }

    #[test]
    fn section1463_archive_wait_transitions_foreground_once_at_the_drawing_destination() {
        use crate::archive_converter::ConvertError;
        for main_state in [
            external_open::MainReturn::Tray,
            external_open::MainReturn::Minimize,
            external_open::MainReturn::Keep,
        ] {
            for dedicated in [false, true] {
                for entrance in 0..7 {
                    let mut app = fixture();
                    app.window_visible = main_state != external_open::MainReturn::Tray;
                    if dedicated {
                        fullscreen(&mut app);
                    }
                    let destination = app.archive_convert_dialog_viewport().unwrap();
                    let tx = archive(&mut app, false);
                    let msg = match entrance {
                        0 => ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::NeedsConversion {
                            source: PathBuf::from("dialog.rar"),
                            summary: summary(),
                        })),
                        1 => ArchiveConvertMsg::ScanDone(Err(ConvertError::PasswordRequired)),
                        2 => ArchiveConvertMsg::ScanDone(Err(ConvertError::BadPassword)),
                        3 => ArchiveConvertMsg::ConvertDone(Err(ConvertError::PasswordRequired)),
                        4 => ArchiveConvertMsg::ConvertDone(Err(ConvertError::BadPassword)),
                        5 => ArchiveConvertMsg::SiblingConvertDone(Err(
                            ConvertError::PasswordRequired,
                        )),
                        _ => ArchiveConvertMsg::SiblingConvertDone(Err(ConvertError::BadPassword)),
                    };
                    tx.send(msg).unwrap();
                    let effects = Scope::new();
                    let ctx = egui::Context::default();
                    ctx.set_embed_viewports(false);
                    app.fs_last_main_focus_restore_at = Some(Instant::now());
                    for pass in 0..2 {
                        let mut output =
                            ctx.run_pass(input(main_state, egui::ViewportId::ROOT), |ctx| {
                                if dedicated {
                                    // The root's real fullscreen renderer declares this child on
                                    // each pass. An undeclared child is retired by egui before
                                    // its queued commands can reach FullOutput.
                                    ctx.show_viewport_deferred(
                                        destination,
                                        Default::default(),
                                        |_, _| {},
                                    );
                                }
                                app.service_and_show_archive_convert_for_test(ctx);
                            });
                        output.textures_delta.clear();
                        let expected =
                            usize::from(pass == 0 && main_state != external_open::MainReturn::Keep);
                        assert_eq!(
                            effects.take().len(),
                            expected,
                            "{main_state:?}/{dedicated}/{entrance}/{pass}"
                        );
                        assert_eq!(focus_count(&output, destination), expected);
                        if dedicated {
                            assert_eq!(focus_count(&output, egui::ViewportId::ROOT), 0);
                            assert_eq!(app.fullscreen_idx, Some(0));
                            if expected == 1 {
                                let commands = &output.viewport_output[&destination].commands;
                                assert_eq!(
                                    commands
                                        .iter()
                                        .filter(|cmd| matches!(
                                            cmd,
                                            egui::ViewportCommand::Minimized(false)
                                        ))
                                        .count(),
                                    1
                                );
                                assert_eq!(
                                    commands
                                        .iter()
                                        .filter(|cmd| matches!(
                                            cmd,
                                            egui::ViewportCommand::Visible(true)
                                        ))
                                        .count(),
                                    1
                                );
                            }
                        }
                        output.drop_without_applying_deltas();
                    }
                }
            }
        }
    }

    #[test]
    fn section1463_archive_automatic_confirm_does_not_foreground_but_password_does() {
        let mut app = fixture();
        app.window_visible = false;
        // No converter is started without a cache; the real temporary Confirm path still runs.
        app.archive_cache_db = None;
        let tx = archive(&mut app, true);
        tx.send(ArchiveConvertMsg::ScanDone(Ok(
            ArchiveScanOutcome::NeedsConversion {
                source: PathBuf::from("dialog.rar"),
                summary: summary(),
            },
        )))
        .unwrap();
        let effects = Scope::new();
        let ctx = egui::Context::default();
        ctx.run_pass(Default::default(), |ctx| {
            app.service_and_show_archive_convert_for_test(ctx)
        })
        .drop_without_applying_deltas();
        assert!(effects.take().is_empty());
        tx.send(ArchiveConvertMsg::ConvertDone(Err(
            crate::archive_converter::ConvertError::PasswordRequired,
        )))
        .unwrap();
        ctx.run_pass(Default::default(), |ctx| {
            app.service_and_show_archive_convert_for_test(ctx)
        })
        .drop_without_applying_deltas();
        assert_eq!(
            effects.take(),
            [(external_open::MainReturn::Tray, egui::ViewportId::ROOT)]
        );
    }

    #[test]
    fn section1463_native_archive_wait_prepares_content_close_before_foreground_query() {
        let mut app = fixture();
        fullscreen(&mut app);
        app.items[0] = GridItem::Video(PathBuf::from("dialog-video.mp4"));
        assert_eq!(app.archive_convert_dialog_viewport(), None);
        app.window_visible = false;
        let tx = archive(&mut app, false);
        tx.send(ArchiveConvertMsg::ScanDone(Err(
            crate::archive_converter::ConvertError::PasswordRequired,
        )))
        .unwrap();
        let effects = Scope::new();
        let ctx = egui::Context::default();
        ctx.run_pass(Default::default(), |ctx| {
            app.service_and_show_archive_convert_for_test(ctx)
        })
        .drop_without_applying_deltas();
        assert_eq!(app.fullscreen_idx, None);
        assert_eq!(
            effects.take(),
            [(external_open::MainReturn::Tray, egui::ViewportId::ROOT)]
        );
    }

    #[test]
    fn section1463_epub_confirmation_foregrounds_only_its_main_owner_once() {
        for main_state in [
            external_open::MainReturn::Tray,
            external_open::MainReturn::Minimize,
            external_open::MainReturn::Keep,
        ] {
            for dedicated in [false, true] {
                let mut app = fixture();
                if dedicated {
                    fullscreen(&mut app);
                }
                app.window_visible = main_state != external_open::MainReturn::Tray;
                let destination = app
                    .main_context_dialog_viewport(MainContextDialog::Document)
                    .unwrap();
                let send = epub(&mut app);
                send();
                let effects = Scope::new();
                let ctx = egui::Context::default();
                ctx.set_embed_viewports(false);
                app.fs_last_main_focus_restore_at = Some(Instant::now());
                for pass in 0..2 {
                    let mut output =
                        ctx.run_pass(input(main_state, egui::ViewportId::ROOT), |ctx| {
                            if dedicated {
                                ctx.show_viewport_deferred(
                                    destination,
                                    Default::default(),
                                    |_, _| {},
                                );
                            }
                            // The real root handler must receive even when only the
                            // dedicated callback will draw this owner's dialog.
                            app.render_update_owner_dialogs(ctx);
                        });
                    output.textures_delta.clear();
                    let expected =
                        usize::from(pass == 0 && main_state != external_open::MainReturn::Keep);
                    let expected_effects = if expected == 1 {
                        vec![(main_state, destination)]
                    } else {
                        Vec::new()
                    };
                    assert_eq!(
                        effects.take(),
                        expected_effects,
                        "{main_state:?}/{dedicated}/{pass}"
                    );
                    assert!(matches!(
                        app.epub_convert.as_ref().unwrap().phase,
                        crate::ui_dialogs::epub_convert::EpubConvertPhase::Confirm(_)
                    ));
                    assert_eq!(focus_count(&output, destination), expected);
                    if dedicated {
                        assert_eq!(focus_count(&output, egui::ViewportId::ROOT), 0);
                    }
                    output.drop_without_applying_deltas();
                    if dedicated {
                        let mut output = ctx.run_pass(input(main_state, destination), |ctx| {
                            app.service_mounted_document_open_dialogs(ctx)
                        });
                        output.textures_delta.clear();
                        assert!(effects.take().is_empty());
                        assert_eq!(focus_count(&output, destination), 0);
                        assert_eq!(focus_count(&output, egui::ViewportId::ROOT), 0);
                        output.drop_without_applying_deltas();
                    }
                }
            }
        }
        let mut app = fixture();
        app.window_visible = false;
        let id = app.build_active_context_for_test(Some(1463001), DetachedSource::Book, |reader| {
            reader.viewer_presentation = ViewerPresentation::DetachedWindow;
            let send = epub(reader);
            send();
        });
        let effects = Scope::new();
        let ctx = egui::Context::default();
        app.with_viewer_context(id, |reader| {
            ctx.run_pass(Default::default(), |ctx| {
                reader.show_epub_convert_dialog(ctx)
            })
            .drop_without_applying_deltas();
        })
        .unwrap();
        assert!(effects.take().is_empty());
    }

    #[test]
    fn section1463_document_drawing_uses_the_foreground_destination() {
        fn painted_text(output: &egui::FullOutput) -> String {
            let mut text = String::new();
            let mut stack: Vec<_> = output.shapes.iter().map(|shape| &shape.shape).collect();
            while let Some(shape) = stack.pop() {
                match shape {
                    egui::Shape::Text(shape) => text.push_str(shape.galley.text()),
                    egui::Shape::Vec(shapes) => stack.extend(shapes.iter()),
                    _ => {}
                }
            }
            text
        }

        let mut app = fixture();
        fullscreen(&mut app);
        let destination = app
            .main_context_dialog_viewport(MainContextDialog::Document)
            .unwrap();
        let pdf = app.tmp.path().join("dialog.pdf");
        app.pdf_password_request = Some(PdfPasswordRequest::legacy(pdf));
        let send = epub(&mut app);
        send();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        for pass in 0..2 {
            let mut root_input = input(external_open::MainReturn::Keep, egui::ViewportId::ROOT);
            root_input.events = escape();
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(root_input, |ctx| {
                ctx.show_viewport_deferred(destination, Default::default(), |_, _| {});
                // Also cover direct calls, as used by existing collection tests.
                app.show_pdf_password_dialog_window(ctx);
                app.show_epub_convert_dialog(ctx);
            }));
            let text = painted_text(&output);
            output.drop_without_applying_deltas();
            assert!(!text.contains("dialog.epub"), "ROOT/{pass}: {text}");
            assert!(!text.contains("dialog.pdf"), "ROOT/{pass}: {text}");
            assert!(
                app.pdf_password_request.is_some(),
                "ROOT must not handle PDF Escape"
            );
            assert!(
                matches!(
                    app.epub_convert.as_ref().unwrap().phase,
                    crate::ui_dialogs::epub_convert::EpubConvertPhase::Confirm(_)
                ),
                "ROOT must receive InspectDone without handling EPUB Escape"
            );

            let output = crate::test_ui::headless_paint_output(
                ctx.run_pass(input(external_open::MainReturn::Keep, destination), |ctx| {
                    app.service_mounted_document_open_dialogs(ctx)
                }),
            );
            let text = painted_text(&output);
            output.drop_without_applying_deltas();
            // The first pass establishes each Window's geometry; inspect its paint next.
            if pass == 1 {
                assert!(text.contains("dialog.epub"), "viewer EPUB: {text}");
                assert!(text.contains("dialog.pdf"), "viewer PDF: {text}");
            }
        }
    }

    fn stage(
        app: &mut App,
        path: PathBuf,
        phase: PhysicalHistoryPhase,
        request: external_open::ViewerOpenRequest,
    ) -> u64 {
        let mut navigation = app.capture_main_list_navigation(
            MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
            MainListSourceProof::Row,
        );
        navigation.set_viewer_adoption(ViewerOpenAdoption::requested(request), &app.settings);
        let request_id = request.id();
        app.top_level_grid_view
            .set_history_navigation_transition(Some(HistoryNavigationTransition::Physical(
                PhysicalHistoryTransition {
                    request_id,
                    restore_intent: StartupListIntent::ExplicitList,
                    intent: PhysicalHistoryIntent::Navigation {
                        replay: None,
                        auto_fullscreen: false,
                    },
                    path,
                    path_owner: None,
                    classified_kind: Some(OpenPathKind::File),
                    phase,
                    navigation,
                    dfs_continuation: None,
                    favsearch_origin: None,
                    tag_view_origin: None,
                    global_search_origin: None,
                    grid_open_effects: None,
                },
            )));
        request_id
    }

    fn request() -> external_open::ViewerOpenRequest {
        external_open::ViewerOpenRequest::new(external_open::ViewerOpenIntent::ExternalView {
            placement: None,
            main_return: external_open::MainReturn::Tray,
        })
    }

    fn escape() -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    #[test]
    fn section1463_archive_and_epub_cancellation_read_the_current_request_before_consuming_owner() {
        for epub_conversion in [false, true] {
            for stale in [false, true] {
                let mut app = fixture();
                let request = request();
                let source = app.tmp.path().join(if epub_conversion {
                    "cancel.epub"
                } else {
                    "cancel.rar"
                });
                std::fs::write(&source, b"conversion fixture").unwrap();
                let phase = if epub_conversion {
                    PhysicalHistoryPhase::EpubConverting
                } else {
                    PhysicalHistoryPhase::ArchiveConverting
                };
                let id = stage(&mut app, source.clone(), phase, request);
                if epub_conversion {
                    let mut state = EpubConvertState::completed_for_test(
                        source,
                        OpenRequestOwner::Navigation,
                        crate::epub_cache::PublishOutcome::Stale,
                        app.top_level_grid_view.generation(),
                        app.smart_folder_transition_sequence,
                        StartupListIntent::ExplicitList,
                    );
                    // Hold worker publication and use the real visible cancellation handler.
                    let _held = state.fake_inspected_sender_for_test();
                    state.phase = crate::ui_dialogs::epub_convert::EpubConvertPhase::Error(
                        "cancel fixture".into(),
                    );
                    state.continuation = EpubOpenContinuation::StagedHistory {
                        context: app.viewer_context_main(),
                        request_id: id,
                    };
                    app.epub_convert = Some(state);
                } else {
                    let _tx = archive(&mut app, false);
                    let state = app.archive_convert.as_mut().unwrap();
                    state.src_path = source;
                    state.completion = ArchiveConvertCompletionPolicy::StagedHistory(
                        crate::app::ViewerContextId::for_test(0),
                        id,
                    );
                    state.phase = ArchiveConvertPhase::Confirm { summary: summary() };
                }
                if stale {
                    app.top_level_grid_view
                        .set_history_navigation_transition(None);
                }
                let ctx = egui::Context::default();
                let mut raw = egui::RawInput::default();
                raw.events = escape();
                let mut output = ctx.run_pass(raw, |ctx| {
                    if epub_conversion {
                        app.show_epub_convert_dialog(ctx);
                    } else {
                        app.service_and_show_archive_convert_for_test(ctx);
                    }
                });
                output.textures_delta.clear();
                assert_eq!(
                    focus_count(&output, egui::ViewportId::ROOT),
                    // The visible EPUB Error has already surfaced its result;
                    // closing it consumes ownership without focusing again.
                    usize::from(!stale && !epub_conversion)
                );
                assert!(app.epub_convert.is_none());
                assert!(app.archive_convert.is_none());
                if !stale && epub_conversion {
                    assert!(
                        app.top_level_grid_view
                            .history_navigation_transition()
                            .is_none()
                    );
                }
                output.drop_without_applying_deltas();
                let mut output = ctx.run_pass(Default::default(), |ctx| {
                    if epub_conversion {
                        app.show_epub_convert_dialog(ctx);
                    } else {
                        app.service_and_show_archive_convert_for_test(ctx);
                    }
                });
                output.textures_delta.clear();
                assert_eq!(focus_count(&output, egui::ViewportId::ROOT), 0);
                output.drop_without_applying_deltas();
            }
        }
    }

    fn archive_error_owner(
        app: &mut AppTestEnv,
        suppress: bool,
        external: bool,
    ) -> (mpsc::Sender<ArchiveConvertMsg>, u64, PathBuf) {
        let path = app.tmp.path().join("no-pages.7z");
        std::fs::write(&path, b"scan result is supplied by the test worker").unwrap();
        let request = if external {
            request()
        } else {
            external_open::ViewerOpenRequest::preferences()
        };
        let id = stage(
            app,
            path.clone(),
            PhysicalHistoryPhase::ArchiveConverting,
            request,
        );
        let tx = archive(app, suppress);
        let state = app.archive_convert.as_mut().unwrap();
        state.src_path = path.clone();
        state.format = crate::archive_converter::ArchiveFormat::SevenZ;
        state.completion = ArchiveConvertCompletionPolicy::StagedHistory(
            crate::app::ViewerContextId::for_test(0),
            id,
        );
        (tx, id, path)
    }

    fn archive_error_frame(
        app: &mut App,
        ctx: &egui::Context,
        state: external_open::MainReturn,
        close: bool,
    ) -> egui::FullOutput {
        let mut raw = input(state, egui::ViewportId::ROOT);
        if close {
            raw.events = escape();
        }
        crate::test_ui::headless_paint_output(ctx.run_pass(raw, |ctx| {
            app.service_and_show_archive_convert_for_test(ctx);
        }))
    }

    #[test]
    fn section1463_empty_converted_archive_error_foregrounds_once_and_consumes_its_request() {
        for main_state in [
            external_open::MainReturn::Tray,
            external_open::MainReturn::Minimize,
        ] {
            for suppress in [false, true] {
                for owner in ["external", "ordinary", "replaced"] {
                    let case = format!("{main_state:?}/{suppress}/{owner}");
                    let mut app = fixture();
                    app.window_visible = main_state != external_open::MainReturn::Tray;
                    let (tx, id, path) =
                        archive_error_owner(&mut app, suppress, owner != "ordinary");
                    let replacement = (owner == "replaced").then(|| {
                        stage(
                            &mut app,
                            path.clone(),
                            PhysicalHistoryPhase::ArchiveConverting,
                            request(),
                        )
                    });
                    tx.send(ArchiveConvertMsg::ScanDone(Ok(
                        ArchiveScanOutcome::NeedsConversion {
                            source: path,
                            summary: crate::archive_converter::ArchiveImageSummary {
                                image_count: 0,
                                total_uncompressed_bytes: 17,
                                nested_archive_count: 0,
                            },
                        },
                    )))
                    .unwrap();
                    let effects = Scope::new();
                    let ctx = egui::Context::default();
                    let output = archive_error_frame(&mut app, &ctx, main_state, false);
                    let count = focus_count(&output, egui::ViewportId::ROOT);
                    output.drop_without_applying_deltas();
                    let expected = usize::from(owner == "external");
                    assert_eq!(count, expected, "{case}: error entry focus");
                    assert_eq!(
                        effects.take().len(),
                        expected,
                        "{case}: error entry activation"
                    );
                    if replacement.is_none() {
                        assert!(
                            matches!(
                                app.archive_convert.as_ref().unwrap().phase,
                                ArchiveConvertPhase::Error { .. }
                            ),
                            "{case}"
                        );
                        assert!(
                            app.staged_conversion_viewer_adoption(id).is_some(),
                            "{case}: retain until error closes"
                        );
                    } else {
                        assert!(
                            app.archive_convert.is_none(),
                            "{case}: discard stale dialog"
                        );
                        assert!(
                            app.staged_conversion_viewer_adoption(replacement.unwrap())
                                .is_some(),
                            "{case}: replacement survives"
                        );
                    }
                    let output = archive_error_frame(&mut app, &ctx, main_state, false);
                    let count = focus_count(&output, egui::ViewportId::ROOT);
                    output.drop_without_applying_deltas();
                    assert_eq!(count, 0, "{case}: repaint must not focus again");
                    assert!(
                        effects.take().is_empty(),
                        "{case}: repaint must not activate again"
                    );

                    // The backend has applied the entry's restore command by this input.
                    app.window_visible = true;
                    let output =
                        archive_error_frame(&mut app, &ctx, external_open::MainReturn::Keep, true);
                    let count = focus_count(&output, egui::ViewportId::ROOT);
                    output.drop_without_applying_deltas();
                    assert_eq!(count, 0, "{case}: visible error close must not focus again");
                    assert!(
                        effects.take().is_empty(),
                        "{case}: visible error close must not activate again"
                    );
                    assert!(app.archive_convert.is_none(), "{case}: error dialog closed");
                    if owner == "external" {
                        assert!(
                            app.top_level_grid_view
                                .history_navigation_transition()
                                .is_none(),
                            "{case}: consume request and MainReturn at close"
                        );
                        assert!(!app.fs_nav_is_locked(), "{case}: release navigation owner");
                    }
                    if let Some(replacement) = replacement {
                        assert!(
                            app.staged_conversion_viewer_adoption(replacement).is_some(),
                            "{case}: stale close cannot consume replacement"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn section1463_archive_error_close_restores_main_if_hidden_again() {
        for main_state in [
            external_open::MainReturn::Tray,
            external_open::MainReturn::Minimize,
        ] {
            let mut app = fixture();
            let (tx, _, _) = archive_error_owner(&mut app, true, true);
            tx.send(ArchiveConvertMsg::ScanDone(Ok(
                ArchiveScanOutcome::Rejected {
                    message: "no usable pages".into(),
                },
            )))
            .unwrap();
            let effects = Scope::new();
            let ctx = egui::Context::default();
            archive_error_frame(&mut app, &ctx, external_open::MainReturn::Keep, false)
                .drop_without_applying_deltas();
            assert!(effects.take().is_empty());
            app.window_visible = main_state != external_open::MainReturn::Tray;
            let output = archive_error_frame(&mut app, &ctx, main_state, true);
            let count = focus_count(&output, egui::ViewportId::ROOT);
            output.drop_without_applying_deltas();
            assert_eq!(count, 1, "{main_state:?}: terminal restores hidden main");
            assert_eq!(effects.take(), [(main_state, egui::ViewportId::ROOT)]);
            assert!(
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
            );
            assert!(app.archive_convert.is_none());
        }
    }

    #[test]
    fn section1463_archive_error_sources_share_the_response_wait_boundary() {
        use crate::archive_converter::ConvertError;
        for external in [false, true] {
            for entrance in [
                "rejected",
                "scan",
                "convert",
                "sibling",
                "cache-result",
                "cache-adopt",
                "automatic-start",
                "password-scan",
                "password-convert",
            ] {
                let mut app = fixture();
                app.window_visible = false;
                let (tx, _, path) = archive_error_owner(&mut app, true, external);
                if entrance == "sibling" {
                    // Sibling ZIP creation is a separate ordinary command, never an
                    // adopted external open. Do not invent that owner/message pair.
                    if external {
                        continue;
                    }
                    app.archive_convert.as_mut().unwrap().completion =
                        ArchiveConvertCompletionPolicy::SiblingZip(
                            crate::app::ViewerContextId::for_test(0),
                        );
                    app.top_level_grid_view
                        .set_history_navigation_transition(None);
                }
                if matches!(
                    entrance,
                    "convert" | "password-convert" | "sibling" | "cache-result"
                ) {
                    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
                        progress: Arc::new(
                            crate::ui_dialogs::archive_convert::ArchiveConvertProgressShared::new(),
                        ),
                    };
                }
                if entrance.starts_with("password-") {
                    app.archive_convert.as_mut().unwrap().password = Some("verified input".into());
                }
                let message = match entrance {
                    "rejected" => Some(ArchiveConvertMsg::ScanDone(Ok(
                        ArchiveScanOutcome::Rejected {
                            message: "rejected content".into(),
                        },
                    ))),
                    "scan" | "password-scan" => Some(ArchiveConvertMsg::ScanDone(Err(
                        ConvertError::Archive("scan failure".into()),
                    ))),
                    "convert" | "password-convert" => Some(ArchiveConvertMsg::ConvertDone(Err(
                        ConvertError::Archive("conversion failure".into()),
                    ))),
                    "sibling" => Some(ArchiveConvertMsg::SiblingConvertDone(Err(
                        ConvertError::Archive("sibling failure".into()),
                    ))),
                    "cache-result" => Some(ArchiveConvertMsg::ConvertDone(Ok((
                        summary(),
                        app.tmp.path().join("missing-result.zip"),
                        0,
                    )))),
                    "cache-adopt" => {
                        app.archive_convert.as_mut().unwrap().pending_nav =
                            Some(app.tmp.path().join("missing-adoption.zip"));
                        None
                    }
                    "automatic-start" => {
                        app.archive_cache_db = None;
                        Some(ArchiveConvertMsg::ScanDone(Ok(
                            ArchiveScanOutcome::NeedsConversion {
                                source: path,
                                summary: summary(),
                            },
                        )))
                    }
                    _ => unreachable!(),
                };
                if let Some(message) = message {
                    tx.send(message).unwrap();
                }
                let effects = Scope::new();
                let ctx = egui::Context::default();
                for pass in 0..2 {
                    let output =
                        archive_error_frame(&mut app, &ctx, external_open::MainReturn::Tray, false);
                    let count = focus_count(&output, egui::ViewportId::ROOT);
                    output.drop_without_applying_deltas();
                    let expected = usize::from(external && pass == 0);
                    assert_eq!(count, expected, "{external}/{entrance}/{pass}");
                    assert_eq!(
                        effects.take().len(),
                        expected,
                        "{external}/{entrance}/{pass}"
                    );
                    assert!(
                        matches!(
                            app.archive_convert.as_ref().unwrap().phase,
                            ArchiveConvertPhase::Error { .. }
                        ),
                        "{external}/{entrance}/{pass}"
                    );
                }
            }
        }
    }

    #[test]
    fn section1463_epub_errors_foreground_the_current_external_owner_once() {
        use crate::ui_dialogs::epub_convert::EpubConvertPhase;
        for main_state in [
            external_open::MainReturn::Tray,
            external_open::MainReturn::Minimize,
        ] {
            for dedicated in [false, true] {
                for owner in ["external", "ordinary", "replaced"] {
                    for entrance in [
                        "inspect",
                        "convert",
                        "save",
                        "stale",
                        "disconnected",
                        "startup",
                    ] {
                        let case = format!("{main_state:?}/{dedicated}/{owner}/{entrance}");
                        let mut app = fixture();
                        if dedicated {
                            fullscreen(&mut app);
                        }
                        app.window_visible = main_state != external_open::MainReturn::Tray;
                        let path = app.tmp.path().join("failed.epub");
                        std::fs::write(&path, b"worker result fixture").unwrap();
                        let viewer_request = if owner == "ordinary" {
                            external_open::ViewerOpenRequest::preferences()
                        } else {
                            request()
                        };
                        let id = stage(
                            &mut app,
                            path.clone(),
                            PhysicalHistoryPhase::EpubConverting,
                            viewer_request,
                        );
                        let mut state = EpubConvertState::completed_for_test(
                            path.clone(),
                            OpenRequestOwner::Navigation,
                            crate::epub_cache::PublishOutcome::Stale,
                            app.top_level_grid_view.generation(),
                            app.smart_folder_transition_sequence,
                            StartupListIntent::PageContinuation,
                        );
                        state.continuation = EpubOpenContinuation::StagedHistory {
                            context: app.viewer_context_main(),
                            request_id: id,
                        };
                        match entrance {
                            "inspect" => state.fake_inspect_error_sender_for_test()(),
                            "convert" => state.fake_error_sender_for_test()(),
                            "save" => state.fake_save_error_sender_for_test()(),
                            "stale" => state.fake_stale_sender_for_test()(),
                            "disconnected" => drop(state.fake_inspected_sender_for_test()),
                            "startup" => {
                                drop(state.fake_inspected_sender_for_test());
                                state.phase =
                                    EpubConvertPhase::Error("worker could not start".into());
                            }
                            _ => unreachable!(),
                        }
                        app.epub_convert = Some(state);
                        let replacement = (owner == "replaced").then(|| {
                            stage(
                                &mut app,
                                path,
                                PhysicalHistoryPhase::EpubConverting,
                                request(),
                            )
                        });
                        let destination = app
                            .main_context_dialog_viewport(MainContextDialog::Document)
                            .unwrap();
                        let ctx = egui::Context::default();
                        ctx.set_embed_viewports(false);
                        let effects = Scope::new();
                        for pass in 0..2 {
                            let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                                input(main_state, egui::ViewportId::ROOT),
                                |ctx| {
                                    if dedicated {
                                        ctx.show_viewport_deferred(
                                            destination,
                                            Default::default(),
                                            |_, _| {},
                                        );
                                    }
                                    if entrance == "startup" && pass == 0 {
                                        app.foreground_new_epub_conversion_error(ctx);
                                    }
                                    app.show_epub_convert_dialog(ctx);
                                },
                            ));
                            let count = focus_count(&output, destination);
                            let root_count = focus_count(&output, egui::ViewportId::ROOT);
                            output.drop_without_applying_deltas();
                            let expected = usize::from(owner == "external" && pass == 0);
                            assert_eq!(count, expected, "{case}/{pass}: destination");
                            if dedicated {
                                assert_eq!(root_count, 0, "{case}/{pass}: no ROOT Focus");
                            }
                            let expected_effects = if expected == 1 {
                                vec![(main_state, destination)]
                            } else {
                                Vec::new()
                            };
                            assert_eq!(
                                effects.take(),
                                expected_effects,
                                "{case}/{pass}: activation"
                            );
                            if owner == "replaced" {
                                assert!(app.epub_convert.is_none(), "{case}: stale dialog retired");
                                assert!(
                                    app.staged_conversion_viewer_adoption(replacement.unwrap())
                                        .is_some(),
                                    "{case}: replacement survives"
                                );
                            } else {
                                assert!(
                                    matches!(
                                        app.epub_convert.as_ref().unwrap().phase,
                                        EpubConvertPhase::Error(_)
                                            | EpubConvertPhase::SaveError(_)
                                            | EpubConvertPhase::Stale
                                    ),
                                    "{case}: error retained until close"
                                );
                            }
                        }
                        app.window_visible = true;
                        let mut raw = input(external_open::MainReturn::Keep, destination);
                        raw.events = escape();
                        let output = crate::test_ui::headless_paint_output(
                            ctx.run_pass(raw, |ctx| app.show_epub_convert_dialog(ctx)),
                        );
                        let root_count = focus_count(&output, egui::ViewportId::ROOT);
                        let viewer_count = focus_count(&output, destination);
                        output.drop_without_applying_deltas();
                        assert_eq!(root_count, 0, "{case}: visible close does not focus again");
                        assert_eq!(
                            viewer_count, 0,
                            "{case}: visible close does not focus again"
                        );
                        assert!(
                            effects.take().is_empty(),
                            "{case}: visible close does not activate again"
                        );
                        assert!(app.epub_convert.is_none(), "{case}: dialog consumed");
                        if owner != "replaced" {
                            assert!(
                                app.top_level_grid_view
                                    .history_navigation_transition()
                                    .is_none(),
                                "{case}: request and MainReturn consumed"
                            );
                        } else {
                            assert!(
                                app.staged_conversion_viewer_adoption(replacement.unwrap())
                                    .is_some(),
                                "{case}: stale close does not consume replacement"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn section1463_archive_password_retry_start_error_enters_response_wait_once() {
        use crate::ui_dialogs::archive_convert::ArchivePasswordResume;
        for external in [false, true] {
            let mut app = fixture();
            app.window_visible = false;
            app.archive_cache_db = None;
            let (_tx, _, _) = archive_error_owner(&mut app, true, external);
            let state = app.archive_convert.as_mut().unwrap();
            state.phase = ArchiveConvertPhase::PasswordRequired {
                message: None,
                resume: ArchivePasswordResume::Convert,
            };
            state.password_input = "password input".into();
            let effects = Scope::new();
            let ctx = egui::Context::default();
            archive_error_frame(&mut app, &ctx, external_open::MainReturn::Tray, false)
                .drop_without_applying_deltas();
            assert!(effects.take().is_empty());
            let mut raw = input(external_open::MainReturn::Tray, egui::ViewportId::ROOT);
            raw.events = vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }];
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(raw, |ctx| {
                app.service_and_show_archive_convert_for_test(ctx)
            }));
            let count = focus_count(&output, egui::ViewportId::ROOT);
            output.drop_without_applying_deltas();
            assert_eq!(
                count,
                usize::from(external),
                "{external}: synchronous startup failure"
            );
            assert_eq!(
                effects.take().len(),
                usize::from(external),
                "{external}: activation"
            );
            assert!(
                matches!(
                    app.archive_convert.as_ref().unwrap().phase,
                    ArchiveConvertPhase::Error { .. }
                ),
                "{external}: entered Error after password acceptance"
            );
            let output =
                archive_error_frame(&mut app, &ctx, external_open::MainReturn::Tray, false);
            let count = focus_count(&output, egui::ViewportId::ROOT);
            output.drop_without_applying_deltas();
            assert_eq!(
                count, 0,
                "{external}: next ROOT service must not repeat UI's error effect"
            );
            assert!(effects.take().is_empty());
        }
    }

    #[test]
    fn section1463_pdf_read_error_consumes_only_its_current_external_request() {
        for main_state in [
            external_open::MainReturn::Tray,
            external_open::MainReturn::Minimize,
        ] {
            for owner in ["external", "ordinary", "replaced"] {
                let case = format!("{main_state:?}/{owner}");
                let mut app = fixture();
                app.window_visible = main_state != external_open::MainReturn::Tray;
                let path = app.tmp.path().join("unreadable.pdf");
                std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
                let preflight = app
                    .start_physical_history_preflight(
                        path.clone(),
                        Some(crate::collection_store::CollectionResolvedKind::Pdf),
                    )
                    .unwrap();
                let viewer_request = if owner == "ordinary" {
                    external_open::ViewerOpenRequest::preferences()
                } else {
                    request()
                };
                stage(
                    &mut app,
                    path.clone(),
                    PhysicalHistoryPhase::Preflighting {
                        preflight,
                        pdf_password_submission: None,
                    },
                    viewer_request,
                );
                let job = pool.take_with_context(&case);
                let replacement = if owner == "replaced" {
                    // Retire the actual preflight/cancellation owner before its late reply.
                    let id = stage(
                        &mut app,
                        path.clone(),
                        PhysicalHistoryPhase::PdfPassword,
                        request(),
                    );
                    app.pdf_password_request =
                        Some(PdfPasswordRequest::staged_history(path, id).unwrap());
                    Some(id)
                } else {
                    None
                };
                job.fail(crate::pdf_loader::PdfReadError::Other(Arc::new(
                    std::io::Error::other("test PDF read failure"),
                )));
                let effects = Scope::new();
                let ctx = egui::Context::default();
                app.edit_preview_repaint_ctx = Some(ctx.clone());
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut focus = 0;
                loop {
                    let output = crate::test_ui::headless_paint_output(
                        ctx.run_pass(input(main_state, egui::ViewportId::ROOT), |ctx| {
                            app.poll_collection_history_transition(ctx)
                        }),
                    );
                    focus += focus_count(&output, egui::ViewportId::ROOT);
                    output.drop_without_applying_deltas();
                    if owner == "replaced"
                        || app
                            .top_level_grid_view
                            .history_navigation_transition()
                            .is_none()
                    {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "{case}: PDF failure was not consumed"
                    );
                    std::thread::yield_now();
                }
                assert_eq!(
                    focus,
                    usize::from(owner == "external"),
                    "{case}: terminal focus"
                );
                assert_eq!(
                    effects.take().len(),
                    usize::from(owner == "external"),
                    "{case}: terminal activation"
                );
                let output = crate::test_ui::headless_paint_output(
                    ctx.run_pass(input(main_state, egui::ViewportId::ROOT), |ctx| {
                        app.poll_collection_history_transition(ctx)
                    }),
                );
                let focus = focus_count(&output, egui::ViewportId::ROOT);
                output.drop_without_applying_deltas();
                assert_eq!(focus, 0, "{case}: terminal is consumed once");
                assert!(effects.take().is_empty(), "{case}: no retained effect");
                if let Some(id) = replacement {
                    assert!(
                        app.staged_conversion_viewer_adoption(id).is_some(),
                        "{case}: late error cannot consume replacement"
                    );
                }
            }
        }
    }

    #[test]
    fn section1463_archive_error_uses_drawing_destination_after_content_prepare() {
        for native in [false, true] {
            let mut app = fixture();
            fullscreen(&mut app);
            if native {
                app.items[0] = GridItem::Video(PathBuf::from("previous-video.mp4"));
            }
            app.window_visible = false;
            let (tx, id, path) = archive_error_owner(&mut app, true, true);
            tx.send(ArchiveConvertMsg::ScanDone(Ok(
                ArchiveScanOutcome::NeedsConversion {
                    source: path,
                    summary: crate::archive_converter::ArchiveImageSummary {
                        image_count: 0,
                        total_uncompressed_bytes: 0,
                        nested_archive_count: 0,
                    },
                },
            )))
            .unwrap();
            let viewer = app.fullscreen_viewport_id();
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            let effects = Scope::new();
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                input(external_open::MainReturn::Tray, egui::ViewportId::ROOT),
                |ctx| {
                    if !native {
                        ctx.show_viewport_deferred(viewer, Default::default(), |_, _| {});
                    }
                    app.service_and_show_archive_convert_for_test(ctx);
                },
            ));
            let destination = if native {
                egui::ViewportId::ROOT
            } else {
                viewer
            };
            let root_focus = focus_count(&output, egui::ViewportId::ROOT);
            let focus = focus_count(&output, destination);
            output.drop_without_applying_deltas();
            assert_eq!(focus, 1, "{native}: error drawing destination");
            assert_eq!(
                root_focus,
                usize::from(native),
                "{native}: ROOT only after native content is retired"
            );
            assert_eq!(
                effects.take(),
                [(external_open::MainReturn::Tray, destination)],
                "{native}: activation"
            );
            assert_eq!(
                app.fullscreen_idx,
                if native { None } else { Some(0) },
                "{native}: preserve existing presentation rule"
            );
            assert!(
                app.staged_conversion_viewer_adoption(id).is_some(),
                "{native}: keep accepted request until error closes"
            );
        }
    }

    fn write_zip(path: &Path) {
        use std::io::Write;
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(2, 3))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for name in ["a.png", "b.png", "c.png"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(png.get_ref()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn section1463_rar_and_epub_completion_keep_the_request_through_real_staged_continuations() {
        for epub_conversion in [false, true] {
            for external in [true, false] {
                let case = match (epub_conversion, external) {
                    (false, true) => "RAR/external",
                    (false, false) => "RAR/ordinary",
                    (true, true) => "EPUB/external",
                    (true, false) => "EPUB/ordinary",
                };
                let mut app = fixture();
                // The ordinary request reserves page display through its usual preference;
                // the external request must work with that preference disabled.
                app.settings.auto_fullscreen_zip_pdf = !external;
                app.settings.book_open_resume = crate::settings::ResumeMode::Resume;
                let source = app.tmp.path().join(if epub_conversion {
                    "resume.epub"
                } else {
                    "resume.rar"
                });
                std::fs::write(&source, b"conversion source")
                    .expect(&format!("{case}: source fixture write"));
                let backing = source.with_extension("zip");
                let request = if external {
                    request()
                } else {
                    external_open::ViewerOpenRequest::preferences()
                };
                let phase = if epub_conversion {
                    PhysicalHistoryPhase::EpubConverting
                } else {
                    PhysicalHistoryPhase::ArchiveConverting
                };
                let id = stage(&mut app, source.clone(), phase, request);
                let Some(HistoryNavigationTransition::Physical(transition)) =
                    app.top_level_grid_view.history_navigation_transition_mut()
                else {
                    panic!("{case}: conversion keeps its physical request");
                };
                transition.intent = PhysicalHistoryIntent::Navigation {
                    replay: None,
                    auto_fullscreen: transition.navigation.display_policy().books_enabled(),
                };
                transition.restore_intent = StartupListIntent::PageContinuation;
                assert!(
                    matches!(
                        transition.intent,
                        PhysicalHistoryIntent::Navigation {
                            auto_fullscreen: true,
                            ..
                        }
                    ),
                    "{case}"
                );
                assert_eq!(
                    transition.navigation.viewer_adoption().request(),
                    Some(request),
                    "{case}"
                );
                // PC archive-root resume uses the current backing ZIP path. The logical
                // RAR alias is used for inner archive levels, not this released root key.
                // EPUB remains a document at its original path after in-memory conversion.
                let resume_path = if epub_conversion { &source } else { &backing };
                let resume_key = crate::book_resume_key::BookResumeKey::legacy(resume_path);
                assert!(
                    app.book_resume_writer
                        .as_ref()
                        .expect(&format!("{case}: resume writer"))
                        .record(resume_path, 1, None),
                    "{case}"
                );
                crate::app::tests::wait_startup_book_io_settled_for_test(&app);
                assert_eq!(
                    app.book_resume_db
                        .as_ref()
                        .expect(&format!("{case}: resume DB"))
                        .get_position_key(&resume_key)
                        .map(|position| position.page),
                    Some(1),
                    "{case}: fixture must save the real resume key: epub={epub_conversion} external={external}"
                );
                let ctx = egui::Context::default();
                app.edit_preview_repaint_ctx = Some(ctx.clone());
                let mut epub_pin = None;
                let mut pdf_pool = None;
                if epub_conversion {
                    epub_pin = Some(crate::pdf_loader::pin_epub_for_test(&source, 1463007, 100));
                    let read =
                        crate::pdf_loader::pinned_epub_target(&source).unwrap_or_else(|| {
                            panic!("{case}: converted EPUB generation must be pinned")
                        });
                    assert_ne!(
                        read.read_path.as_path(),
                        source.as_path(),
                        "{case}: EPUB enumeration reads the converted PDF, not its logical source"
                    );
                    assert!(
                        read.read_path.as_path().starts_with(app.tmp.path()),
                        "{case}: the pinned generation belongs to this fixture, not a prior case"
                    );
                    // The worker pool lookup uses the resolved physical read path.
                    // Register before delivering ConvertDone, as the real preflight starts here.
                    pdf_pool = Some(crate::pdf_loader::TestPdfEnumeratePool::new(
                        read.read_path.as_path(),
                    ));
                    let mut state = EpubConvertState::completed_for_test(
                        source.clone(),
                        OpenRequestOwner::Navigation,
                        crate::epub_cache::PublishOutcome::Published,
                        app.top_level_grid_view.generation(),
                        app.smart_folder_transition_sequence,
                        StartupListIntent::ExplicitList,
                    );
                    state.continuation = EpubOpenContinuation::StagedHistory {
                        context: app.viewer_context_main(),
                        request_id: id,
                    };
                    app.epub_convert = Some(state);
                    ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
                        .drop_without_applying_deltas();
                    assert!(
                        app.epub_convert.is_none(),
                        "{case}: ConvertDone must be consumed before awaiting enumeration"
                    );
                    let Some(HistoryNavigationTransition::Physical(transition)) =
                        app.top_level_grid_view.history_navigation_transition()
                    else {
                        panic!("{case}: ConvertDone must retain the physical request");
                    };
                    assert_eq!(
                        transition.request_id, id,
                        "{case}: ConvertDone must preserve the request owner"
                    );
                    assert!(
                        matches!(transition.phase, PhysicalHistoryPhase::Preflighting { .. }),
                        "{case}: ConvertDone must advance to PDF preflight before awaiting its job"
                    );
                    let job = pdf_pool
                        .as_ref()
                        .expect(&format!("{case}: EPUB pool was just installed"))
                        .take_with_context(&format!("{case}: post-conversion PDF preflight"));
                    assert!(
                        !job.cancelled(),
                        "{case}: the enqueued enumeration must still belong to this request"
                    );
                    job.complete(3);
                } else {
                    write_zip(&backing);
                    let tx = archive(&mut app, true);
                    let state = app
                        .archive_convert
                        .as_mut()
                        .expect(&format!("{case}: archive conversion state"));
                    state.src_path = source.clone();
                    state.completion = ArchiveConvertCompletionPolicy::StagedHistory(
                        crate::app::ViewerContextId::for_test(0),
                        id,
                    );
                    tx.send(ArchiveConvertMsg::ConvertDone(Ok((
                        summary(),
                        backing,
                        100,
                    ))))
                    .expect(&format!("{case}: conversion completion send"));
                    assert!(!app.service_archive_convert(&ctx), "{case}");
                }
                assert_eq!(
                    app.staged_conversion_viewer_adoption(id)
                        .expect(&format!("{case}: staged conversion adoption"))
                        .request(),
                    Some(request),
                    "{case}"
                );
                let deadline = Instant::now() + std::time::Duration::from_secs(30);
                let mut final_continuation_seen = false;
                while app.fullscreen_idx.is_none() && app.detached_window_manager.is_empty() {
                    assert!(
                        Instant::now() < deadline,
                        "{case}: converted book did not reach its first displayed page: epub={epub_conversion} external={external} folder={:?} fullscreen={:?} staged={} hydration={} deferred={} composition={}",
                        app.current_folder,
                        app.fullscreen_idx,
                        app.top_level_grid_view
                            .history_navigation_transition()
                            .is_some(),
                        app.sidecar_restore_active(),
                        app.fs_nav_after_pdf_enumerate.is_some(),
                        app.book_composition.is_pending(),
                    );
                    if let Some(adoption) = app.staged_conversion_viewer_adoption(id) {
                        assert_eq!(adoption.request(), Some(request), "{case}");
                    }
                    if let Some(state) = &app.sidecar_restore {
                        if let Some(adoption) = state.live_viewer_open_adoption_for_test() {
                            assert_eq!(adoption.request(), Some(request), "{case}");
                            assert_eq!(
                                app.current_book_resume_key().as_ref(),
                                Some(&resume_key),
                                "{case}: hydration must retain the released resume key: epub={epub_conversion} external={external}"
                            );
                            final_continuation_seen = true;
                        }
                    }
                    app.poll_history_navigation_transition_for_test(&ctx);
                    if let Some(state) = &app.sidecar_restore {
                        if let Some(adoption) = state.live_viewer_open_adoption_for_test() {
                            assert_eq!(adoption.request(), Some(request), "{case}");
                            assert_eq!(
                                app.current_book_resume_key().as_ref(),
                                Some(&resume_key),
                                "{case}: hydration must retain the released resume key: epub={epub_conversion} external={external}"
                            );
                            final_continuation_seen = true;
                        }
                    }
                    app.poll_zip_enumerate();
                    app.poll_pdf_enumerate();
                    app.poll_sidecar_restore(&ctx);
                    app.poll_book_composition_service_for_test(&ctx);
                    app.poll_book_composition_read(&ctx);
                    app.poll_book_presentation_permission(&ctx);
                    app.poll_main_navigation_without_input_for_test(&ctx);
                    if let Some(deferred) = &app.fs_nav_after_pdf_enumerate {
                        assert_eq!(deferred.viewer_adoption.request(), Some(request), "{case}");
                        final_continuation_seen = true;
                    }
                    if app.fullscreen_idx.is_none() && app.detached_window_manager.is_empty() {
                        // A settled list is not asynchronous work. Report a missing page
                        // request immediately instead of spinning until the deadline.
                        assert!(
                            app.top_level_grid_view
                                .history_navigation_transition()
                                .is_some()
                                || app.top_level_grid_view.open_path_classification().is_some()
                                || app.zip_enumerate_pending.is_some()
                                || app.pdf_enumerate_pending.is_some()
                                || app.sidecar_restore_active()
                                || app.fs_nav_after_pdf_enumerate.is_some()
                                || app.book_composition.is_pending()
                                || app.book_composition_permission.open_pending(),
                            "{case}: converted request settled without a viewer: epub={epub_conversion} external={external} folder={:?} fullscreen={:?}",
                            app.current_folder,
                            app.fullscreen_idx,
                        );
                    }
                    std::thread::yield_now();
                }
                assert!(
                    final_continuation_seen,
                    "{case}: page adoption must pass the real hydration/deferred owner"
                );
                if external {
                    let window_id = app
                        .detached_viewer_window_id()
                        .or_else(|| app.active_detached_window_id())
                        .expect(&format!("{case}: external window"));
                    let runtime = app
                        .detached_window_manager
                        .runtime(window_id)
                        .expect(&format!("{case}: external runtime"));
                    assert_eq!(
                        runtime.main_return(),
                        external_open::MainReturn::Tray,
                        "{case}"
                    );
                    assert_eq!(
                        runtime.purpose(),
                        detached_window_manager::DetachedWindowPurpose::BrowserView,
                        "{case}"
                    );
                    let owner = app
                        .active_viewer_context_id()
                        .unwrap_or_else(|| app.viewer_context_main());
                    app.with_viewer_context(owner, |reader| {
                        assert_eq!(
                            reader.fullscreen_idx,
                            Some(1),
                            "{case}: external resume: epub={epub_conversion}"
                        );
                    })
                    .expect(&format!("{case}: external reader context"));
                } else {
                    assert!(app.detached_window_manager.is_empty(), "{case}");
                    assert_eq!(
                        app.fullscreen_idx,
                        Some(1),
                        "{case}: ordinary resume: epub={epub_conversion}"
                    );
                    assert_eq!(
                        app.current_book_resume_key().as_ref(),
                        Some(&resume_key),
                        "{case}"
                    );
                }
                drop(app);
                drop(pdf_pool);
                drop(epub_pin);
            }
        }
    }

    fn await_pdf_password(
        app: &mut App,
        ctx: &egui::Context,
        main_state: external_open::MainReturn,
        staged: bool,
    ) {
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while app.pdf_password_request.is_none() {
            assert!(
                Instant::now() < deadline,
                "PDF worker did not reach its password transition"
            );
            ctx.run_pass(input(main_state, egui::ViewportId::ROOT), |ctx| {
                if staged {
                    app.poll_history_navigation_transition_for_test(ctx);
                } else {
                    app.poll_pdf_enumerate();
                }
            })
            .drop_without_applying_deltas();
            std::thread::yield_now();
        }
    }

    #[test]
    fn section1463_pdf_direct_and_staged_password_transitions_and_reentry_foreground_once() {
        for staged in [false, true] {
            for main_state in [
                external_open::MainReturn::Tray,
                external_open::MainReturn::Minimize,
                external_open::MainReturn::Keep,
            ] {
                for dedicated in [false, true] {
                    let mut app = fixture();
                    if dedicated {
                        fullscreen(&mut app);
                    }
                    app.window_visible = main_state != external_open::MainReturn::Tray;
                    let path = app.tmp.path().join("password.pdf");
                    std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
                    let ctx = egui::Context::default();
                    app.edit_preview_repaint_ctx = Some(ctx.clone());
                    if staged {
                        let preflight = app
                            .start_physical_history_preflight(
                                path.clone(),
                                Some(crate::collection_store::CollectionResolvedKind::Pdf),
                            )
                            .unwrap();
                        stage(
                            &mut app,
                            path,
                            PhysicalHistoryPhase::Preflighting {
                                preflight,
                                pdf_password_submission: None,
                            },
                            external_open::ViewerOpenRequest::preferences(),
                        );
                    } else {
                        assert_eq!(
                            app.load_pdf_as_folder_owned_with_restore(
                                path,
                                OpenRequestOwner::Navigation,
                                StartupListIntent::ExplicitList,
                                None
                            ),
                            FolderOpenOutcome::Loaded
                        );
                    }
                    pool.take()
                        .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
                    let effects = Scope::new();
                    await_pdf_password(&mut app, &ctx, main_state, staged);
                    let expected = usize::from(main_state != external_open::MainReturn::Keep);
                    assert_eq!(
                        effects.take().len(),
                        expected,
                        "{staged}/{main_state:?}/{dedicated}"
                    );
                    let destination = app
                        .main_context_dialog_viewport(MainContextDialog::Document)
                        .unwrap();
                    ctx.run_pass(input(main_state, destination), |ctx| {
                        app.show_pdf_password_dialog_window(ctx)
                    })
                    .drop_without_applying_deltas();
                    assert!(
                        effects.take().is_empty(),
                        "drawing must not foreground again"
                    );
                    assert!(app.retry_pdf_password_dialog_request("wrong password".into(), false));
                    pool.take()
                        .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
                    await_pdf_password(&mut app, &ctx, main_state, staged);
                    assert_eq!(
                        effects.take().len(),
                        expected,
                        "each reentry is a fresh waiting transition"
                    );
                    if dedicated {
                        assert_eq!(app.fullscreen_idx, Some(0));
                    }
                }
            }
        }
    }

    #[test]
    fn section1463_independent_pdf_password_transition_does_not_foreground_main() {
        let mut app = fixture();
        app.window_visible = false;
        let path = app.tmp.path().join("independent-password.pdf");
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
        let id = app.build_active_context_for_test(Some(1463002), DetachedSource::Book, |reader| {
            reader.viewer_presentation = ViewerPresentation::DetachedWindow;
        });
        let effects = Scope::new();
        let ctx = egui::Context::default();
        app.with_viewer_context(id, |reader| {
            reader.edit_preview_repaint_ctx = Some(ctx.clone());
            assert_eq!(
                reader.load_pdf_as_folder_owned_with_restore(
                    path,
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList,
                    None
                ),
                FolderOpenOutcome::Loaded
            );
            pool.take()
                .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
            await_pdf_password(reader, &ctx, external_open::MainReturn::Tray, false);
        })
        .unwrap();
        assert!(effects.take().is_empty());
    }

    #[test]
    fn section1463_epub_automatic_conversion_does_not_enter_confirmation_foreground() {
        use crate::ui_dialogs::epub_convert::worker_test_support::Worker;
        let mut app = fixture();
        app.window_visible = false;
        app.settings.epub_file_handling = crate::settings::EpubFileHandling::Convert;
        let path = app.tmp.path().join("automatic.epub");
        std::fs::write(&path, b"epub fixture").unwrap();
        let worker = Worker::new(&path);
        assert_eq!(
            app.route_pdf_open_failure(
                OpenRequestOwner::Navigation,
                &path,
                PdfOpenFailure::NotConverted,
                StartupListIntent::ExplicitList
            ),
            PdfOpenFailureRoute::ConversionDialogOpened
        );
        let _publication = worker.publication();
        let effects = Scope::new();
        egui::Context::default()
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(effects.take().is_empty());
    }

    #[test]
    fn section1463_late_main_confirmation_restores_after_the_external_window_closes() {
        use crate::app::detached_close::{
            DetachedCloseOwner, MainReturnAction, MainReturnEffectsGuard,
        };
        for main_state in [
            external_open::MainReturn::Tray,
            external_open::MainReturn::Minimize,
        ] {
            for dedicated in [false, true] {
                for pdf in [false, true] {
                    let mut app = fixture();
                    if dedicated {
                        fullscreen(&mut app);
                    }
                    app.settings.minimize_to_tray_on_close = true;
                    app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
                    let ctx = egui::Context::default();
                    app.edit_preview_repaint_ctx = Some(ctx.clone());
                    let mut archive_sender = None;
                    let mut pdf_pool = None;
                    let mut pdf_job = None;
                    if pdf {
                        let path = app.tmp.path().join("late-password.pdf");
                        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                        pdf_pool = Some(crate::pdf_loader::TestPdfEnumeratePool::new(&path));
                        let preflight = app
                            .start_physical_history_preflight(
                                path.clone(),
                                Some(crate::collection_store::CollectionResolvedKind::Pdf),
                            )
                            .unwrap();
                        stage(
                            &mut app,
                            path,
                            PhysicalHistoryPhase::Preflighting {
                                preflight,
                                pdf_password_submission: None,
                            },
                            external_open::ViewerOpenRequest::preferences(),
                        );
                        pdf_job = Some(pdf_pool.as_ref().unwrap().take());
                    } else {
                        archive_sender = Some(archive(&mut app, false));
                        // The real RAR direct/cache probe does not show a scanning modal.
                        app.archive_convert.as_mut().unwrap().allow_direct_read = true;
                    }
                    assert!(!app.main_waits_for_user_response());
                    let close_effects = MainReturnEffectsGuard::install();
                    let owner = DetachedCloseOwner {
                        placement_origin:
                            crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
                        lease: App::detached_session_lease(1463010),
                        purpose: detached_window_manager::DetachedWindowPurpose::BrowserView,
                        cause: ViewerCloseCause::User,
                        main_return: main_state,
                    };
                    assert!(app.apply_detached_close_batch(
                        &ctx,
                        &[owner],
                        "section1463_late_dialog"
                    ));
                    assert_eq!(
                        close_effects.actions(),
                        [if main_state == external_open::MainReturn::Tray {
                            MainReturnAction::HideToTray
                        } else {
                            MainReturnAction::Minimize
                        }]
                    );
                    // Feed the native action's readback without touching the desktop.
                    app.window_visible = main_state != external_open::MainReturn::Tray;
                    if let Some(job) = pdf_job {
                        job.fail(crate::pdf_loader::PdfReadError::PasswordRequired);
                    }
                    if let Some(sender) = &archive_sender {
                        sender
                            .send(ArchiveConvertMsg::ScanDone(Ok(
                                ArchiveScanOutcome::NeedsConversion {
                                    source: PathBuf::from("dialog.rar"),
                                    summary: summary(),
                                },
                            )))
                            .unwrap();
                    }
                    let effects = Scope::new();
                    if pdf {
                        await_pdf_password(&mut app, &ctx, main_state, true);
                    } else {
                        ctx.run_pass(input(main_state, egui::ViewportId::ROOT), |ctx| {
                            app.service_and_show_archive_convert_for_test(ctx)
                        })
                        .drop_without_applying_deltas();
                    }
                    let dialog = if pdf {
                        MainContextDialog::Document
                    } else {
                        MainContextDialog::ArchiveConversion
                    };
                    let destination = app.main_context_dialog_viewport(dialog).unwrap();
                    assert_eq!(effects.take(), [(main_state, destination)]);
                    ctx.run_pass(input(main_state, egui::ViewportId::ROOT), |ctx| {
                        if pdf {
                            app.poll_history_navigation_transition_for_test(ctx);
                        } else {
                            app.service_and_show_archive_convert_for_test(ctx);
                        }
                    })
                    .drop_without_applying_deltas();
                    assert!(effects.take().is_empty());
                    drop(app);
                    drop(pdf_pool);
                }
            }
        }
    }

    #[test]
    fn section1463_navigation_archive_confirmation_and_password_retain_requested_reopen_until_cancel()
     {
        use crate::ui_dialogs::archive_convert::ArchiveConvertDeferredFullscreen;
        for password in [false, true] {
            for requested in [false, true] {
                let mut app = fixture();
                let request = request();
                let adoption = if requested {
                    ViewerOpenAdoption::requested(request)
                } else {
                    ViewerOpenAdoption::ContextContinuation
                };
                let sender = archive(&mut app, false);
                app.archive_convert.as_mut().unwrap().deferred_fullscreen =
                    Some(ArchiveConvertDeferredFullscreen {
                        owner_context: app.viewer_context_main(),
                        restore_video_tile: false,
                        reopen: DeferredFsReopen {
                            viewer_adoption: adoption,
                            history_trigger: HistoryTrigger::UserChosen,
                            resume_slideshow: false,
                            target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
                            position: true.into(),
                            from_explicit_open: requested,
                            preserve_after_password_prompt: requested,
                        },
                    });
                sender
                    .send(if password {
                        ArchiveConvertMsg::ScanDone(Err(
                            crate::archive_converter::ConvertError::PasswordRequired,
                        ))
                    } else {
                        ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::NeedsConversion {
                            source: PathBuf::from("dialog.rar"),
                            summary: summary(),
                        }))
                    })
                    .unwrap();
                let ctx = egui::Context::default();
                ctx.run_pass(Default::default(), |ctx| {
                    app.service_and_show_archive_convert_for_test(ctx)
                })
                .drop_without_applying_deltas();
                let retained = app
                    .archive_convert
                    .as_ref()
                    .unwrap()
                    .deferred_fullscreen
                    .as_ref();
                assert_eq!(
                    retained.map(|deferred| deferred.reopen.viewer_adoption),
                    requested.then_some(adoption)
                );
                if let Some(deferred) = retained {
                    assert_eq!(deferred.reopen.viewer_adoption.request(), Some(request));
                }
                let mut raw = egui::RawInput::default();
                raw.events = escape();
                let mut output = ctx.run_pass(raw, |ctx| app.show_archive_convert_dialog(ctx));
                output.textures_delta.clear();
                assert_eq!(
                    focus_count(&output, egui::ViewportId::ROOT),
                    usize::from(requested)
                );
                assert!(app.archive_convert.is_none());
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn section1463_pdf_password_cancel_park_and_stale_preserve_terminal_ownership() {
        for staged in [false, true] {
            for stale in [false, true] {
                for parked in [false, true] {
                    let mut app = fixture();
                    let ctx = egui::Context::default();
                    app.edit_preview_repaint_ctx = Some(ctx.clone());
                    let path = app.tmp.path().join("cancel-password.pdf");
                    std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                    let request = request();
                    if staged {
                        let id = stage(
                            &mut app,
                            path.clone(),
                            PhysicalHistoryPhase::PdfPassword,
                            request,
                        );
                        app.pdf_password_request =
                            Some(PdfPasswordRequest::staged_history(path, id).unwrap());
                        if stale {
                            app.top_level_grid_view
                                .set_history_navigation_transition(None);
                        }
                    } else {
                        let mut navigation = app.capture_main_list_navigation(
                            MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
                            MainListSourceProof::Row,
                        );
                        navigation.set_viewer_adoption(
                            ViewerOpenAdoption::requested(request),
                            &app.settings,
                        );
                        if stale {
                            navigation.source_items_generation =
                                navigation.source_items_generation.wrapping_add(1);
                        }
                        let restore = crate::ui_dialogs::epub_convert::EpubOpenRestore {
                            logical: path.clone(),
                            address_before: None,
                            adoption: Some(Box::new(DirectPdfAdoption {
                                navigation,
                                grid_open_effects: None,
                            })),
                        };
                        app.pdf_password_request = Some(
                            PdfPasswordRequest::direct(
                                path,
                                OpenRequestOwner::Navigation,
                                restore,
                                StartupListIntent::ExplicitList,
                            )
                            .unwrap(),
                        );
                    }
                    let mut finished = false;
                    let mut output = ctx.run_pass(Default::default(), |_| {
                        finished = app.finish_pdf_password_request_in_mounted_context(if parked {
                            PdfPasswordExit::Parked
                        } else {
                            PdfPasswordExit::Cancel
                        });
                    });
                    output.textures_delta.clear();
                    assert!(finished);
                    assert_eq!(
                        focus_count(&output, egui::ViewportId::ROOT),
                        usize::from(!stale && !parked),
                        "{staged}/{stale}/{parked}"
                    );
                    assert!(app.pdf_password_request.is_none());
                    output.drop_without_applying_deltas();
                }
            }
        }
    }

    #[test]
    fn section1463_actual_response_wait_blocks_previous_return_for_normal_and_external_requests() {
        use crate::app::detached_close::{DetachedCloseOwner, MainReturnEffectsGuard};
        for kind in ["rar", "epub", "pdf"] {
            for external in [false, true] {
                let mut app = fixture();
                app.window_visible = true;
                let source = app.tmp.path().join(format!("modal.{kind}"));
                std::fs::write(&source, b"modal worker fixture").unwrap();
                let request = if external {
                    request()
                } else {
                    external_open::ViewerOpenRequest::preferences()
                };
                let ctx = egui::Context::default();
                app.edit_preview_repaint_ctx = Some(ctx.clone());
                match kind {
                    "rar" => {
                        let id = stage(
                            &mut app,
                            source.clone(),
                            PhysicalHistoryPhase::ArchiveConverting,
                            request,
                        );
                        let sender = archive(&mut app, false);
                        let state = app.archive_convert.as_mut().unwrap();
                        state.src_path = source.clone();
                        state.completion = ArchiveConvertCompletionPolicy::StagedHistory(
                            crate::app::ViewerContextId::for_test(0),
                            id,
                        );
                        sender
                            .send(ArchiveConvertMsg::ScanDone(Ok(
                                ArchiveScanOutcome::NeedsConversion {
                                    source,
                                    summary: summary(),
                                },
                            )))
                            .unwrap();
                        ctx.run_pass(Default::default(), |ctx| {
                            app.service_and_show_archive_convert_for_test(ctx)
                        })
                        .drop_without_applying_deltas();
                    }
                    "epub" => {
                        let id = stage(
                            &mut app,
                            source.clone(),
                            PhysicalHistoryPhase::EpubConverting,
                            request,
                        );
                        let mut state = EpubConvertState::completed_for_test(
                            source,
                            OpenRequestOwner::Navigation,
                            crate::epub_cache::PublishOutcome::Published,
                            app.top_level_grid_view.generation(),
                            app.smart_folder_transition_sequence,
                            StartupListIntent::ExplicitList,
                        );
                        state.continuation = EpubOpenContinuation::StagedHistory {
                            context: app.viewer_context_main(),
                            request_id: id,
                        };
                        let send = state.fake_inspected_sender_for_test();
                        app.epub_convert = Some(state);
                        send();
                        ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
                            .drop_without_applying_deltas();
                    }
                    _ => {
                        let preflight = collection_navigation::PhysicalHistoryPreflight::ready_for_test(collection_navigation::PhysicalHistoryPreflightPayload::PdfPasswordRequired);
                        stage(
                            &mut app,
                            source,
                            PhysicalHistoryPhase::Preflighting {
                                preflight,
                                pdf_password_submission: None,
                            },
                            request,
                        );
                        await_pdf_password(&mut app, &ctx, external_open::MainReturn::Keep, true);
                    }
                }
                assert!(app.main_waits_for_user_response(), "{kind}/{external}");
                let effects = MainReturnEffectsGuard::install();
                let owner = DetachedCloseOwner {
                    placement_origin:
                        crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
                    lease: App::detached_session_lease(1463012),
                    purpose: detached_window_manager::DetachedWindowPurpose::BrowserView,
                    cause: ViewerCloseCause::User,
                    main_return: external_open::MainReturn::Tray,
                };
                assert!(app.apply_detached_close_batch(
                    &ctx,
                    &[owner],
                    "section1463_modal_late_close"
                ));
                assert!(
                    effects.actions().is_empty(),
                    "a real response wait must keep main visible"
                );
                let mut raw = egui::RawInput::default();
                raw.events = escape();
                let mut output = ctx.run_pass(raw, |ctx| match kind {
                    "rar" => app.show_archive_convert_dialog(ctx),
                    "epub" => app.show_epub_convert_dialog(ctx),
                    _ => app.show_pdf_password_dialog_window(ctx),
                });
                output.textures_delta.clear();
                assert_eq!(
                    focus_count(&output, egui::ViewportId::ROOT),
                    usize::from(external),
                    "{kind}/{external}"
                );
                assert!(app.window_visible);
                assert!(effects.actions().is_empty());
                output.drop_without_applying_deltas();
            }
        }
    }
}
