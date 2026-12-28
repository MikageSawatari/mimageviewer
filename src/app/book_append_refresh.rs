//! Automatic observations and refresh results stay with the existing append/scan owners.
use super::*;
use crate::book_append_undo::{AppendOperation, BookAppendUndoReceipt};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BookAppendRefresh {
    pub(crate) operation: AppendOperation,
    pub(crate) adoption_owner: ViewerContextId,
    pub(crate) folder: PathBuf,
    pub(crate) items_generation: u64,
    pub(crate) scan_options: ExternalRescanOptions,
    pub(crate) observed_folder_mtime: Option<std::time::SystemTime>,
}

#[derive(Clone, Debug, Default)]
pub(crate) enum FolderRefreshCause {
    #[default]
    External,
    /// Refresh required by a user operation, independent of passive observation.
    Operation,
    /// General refresh returned by Append; no self-operation exception.
    /// It retains the existing deferred delivery across general Delete.
    BookAppendExternal,
    BookAppend(BookAppendUndoReceipt),
}

impl FolderRefreshCause {
    pub(crate) fn is_passive_observation(&self) -> bool {
        matches!(self, Self::External)
    }

    /// Coalesce only requests for the same owner, folder and scan options.
    /// Passive notifications cannot erase an operation's required delivery;
    /// combining operations never invents a receipt exception.
    pub(crate) fn merge_for_refresh(self, other: Self) -> Self {
        match (self, other) {
            (Self::External, cause) | (cause, Self::External) => cause,
            (Self::Operation, Self::Operation) => Self::Operation,
            (Self::BookAppend(left), Self::BookAppend(right))
                if left.operation() == right.operation() =>
            {
                Self::BookAppend(left)
            }
            _ => Self::BookAppendExternal,
        }
    }

    pub(super) fn operation(&self) -> Option<AppendOperation> {
        match self {
            Self::External | Self::Operation | Self::BookAppendExternal => None,
            Self::BookAppend(receipt) => Some(receipt.operation()),
        }
    }
    // All filesystem inspection stays on the scan worker. A changed composition
    // is an ordinary external refresh, never an exception to receipt invalidation.
    pub(super) fn verified_for_folder(self, folder: &Path) -> Self {
        match self {
            Self::BookAppend(receipt)
                if crate::folder_tree::path_eq(folder, &receipt.files.folder)
                    && receipt.files.verify_current().is_ok() =>
            {
                Self::BookAppend(receipt)
            }
            Self::BookAppendExternal => Self::BookAppendExternal,
            Self::BookAppend(_) => Self::BookAppendExternal,
            Self::External => Self::External,
            Self::Operation => Self::Operation,
        }
    }
    pub(super) fn is_append_delivery(&self) -> bool {
        matches!(self, Self::BookAppend(_) | Self::BookAppendExternal)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FolderRefreshRequest {
    pub(crate) folder: PathBuf,
    pub(crate) cause: FolderRefreshCause,
}
impl From<PathBuf> for FolderRefreshRequest {
    fn from(folder: PathBuf) -> Self {
        Self {
            folder,
            cause: FolderRefreshCause::External,
        }
    }
}

impl App {
    /// Read current durable presence through the same Append receiver. This is
    /// not the copy report and never replaces a context's values or drafts.
    pub(super) fn start_book_append_presence_prepare(
        &mut self,
        ctx: &egui::Context,
        summary: crate::books::BookAppendSummary,
    ) {
        let available = page_edit_snapshot::PageEditAvailability::for_app(self);
        let payload = Arc::new(std::sync::Mutex::new(Some(summary)));
        let worker_payload = Arc::clone(&payload);
        let (tx, rx) = mpsc::channel();
        let fallback_tx = tx.clone();
        let repaint = ctx.clone();
        #[cfg(test)]
        let test_epoch = crate::page_edit_write_epoch::TestEpochScope::capture();
        let spawned = std::thread::Builder::new()
            .name("book-append-refresh".into())
            .spawn(move || {
                #[cfg(test)]
                let _scope = test_epoch.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                let summary = worker_payload
                    .lock()
                    .unwrap()
                    .take()
                    .expect("one Append preparation");
                let presence =
                    super::book_append_undo::load_book_append_edit_presence(&summary, available)
                        .map(|prepared| prepared.map(crate::books::BookAppendEditPresence));
                let _ = tx.send(Ok(crate::books::BookOpResult::AppendPresencePrepared {
                    summary,
                    presence,
                }));
                repaint.request_repaint();
            });
        self.book_op_pending
            .as_mut()
            .expect("existing Append owner")
            .rx = rx;
        if let Err(error) = spawned {
            let summary = payload
                .lock()
                .unwrap()
                .take()
                .expect("failed spawn retains payload");
            let _ = fallback_tx.send(Ok(crate::books::BookOpResult::AppendPresencePrepared {
                summary,
                presence: Err(error.to_string()),
            }));
            ctx.request_repaint();
        }
    }

    pub(super) fn book_append_refresh_request(
        &self,
        operation: AppendOperation,
        folder: PathBuf,
    ) -> BookAppendRefresh {
        BookAppendRefresh {
            operation,
            folder,
            adoption_owner: self.projected_viewer_context_id(),
            items_generation: self.items_generation,
            scan_options: self.current_external_scan_options(),
            observed_folder_mtime: None,
        }
    }
    pub(super) fn current_external_scan_options(&self) -> ExternalRescanOptions {
        ExternalRescanOptions {
            file_type_visibility: self.settings.file_type_visibility.clone(),
            include_convertible_archives: !self
                .settings
                .archive_file_handling_ignores_convertible(),
            include_epub: !self.settings.epub_file_handling_ignores_epub(),
            show_hidden_files: self.settings.show_hidden_files,
        }
    }
    pub(super) fn book_append_refresh_is_current(&self, refresh: &BookAppendRefresh) -> bool {
        if refresh.adoption_owner != self.projected_viewer_context_id()
            || refresh.items_generation != self.items_generation
            || refresh.scan_options != self.current_external_scan_options()
            || !self.book_append_refresh_folder_is_current(&refresh.folder)
            || !self.book_append_operation_is_live(refresh.operation)
        {
            return false;
        }
        let expected = match self.book_op_pending.as_ref().map(|pending| &pending.intent) {
            Some(crate::books::BookOpIntent::Append { target_folder, .. }) => Some(target_folder),
            _ => self
                .book_append_undo_receipt
                .as_ref()
                .map(|receipt| &receipt.files.folder),
        };
        expected.is_some_and(|folder| crate::folder_tree::path_eq(folder, &refresh.folder))
    }
    fn book_append_refresh_folder_is_current(&self, folder: &Path) -> bool {
        self.current_folder
            .as_ref()
            .is_some_and(|current| crate::folder_tree::path_eq(current, folder))
            && !self.items_are_global_search_view
            && !self.global_search.active
            && !self.items_are_tag_view
            && !self.tag_view.on_results_grid()
            && !self.favsearch.on_results_grid()
    }
    pub(super) fn defer_book_append_observation(
        &mut self,
        folder: &Path,
        context: ViewerContextId,
    ) -> bool {
        let Some(pending) = self.book_op_pending.as_mut() else {
            return false;
        };
        let crate::books::BookOpIntent::Append {
            target_folder,
            observations,
            ..
        } = &mut pending.intent
        else {
            return false;
        };
        if !crate::folder_tree::path_eq(folder, target_folder) {
            return false;
        }
        observations.record(context);
        true
    }

    pub(super) fn cancel_book_append_readonly_refresh(&mut self) {
        let Some(receipt) = self.book_append_undo_receipt.as_ref() else {
            return;
        };
        if self.external_rescan_pending.as_ref().is_some_and(|scan| {
            scan.cause.is_append_delivery()
                && crate::folder_tree::path_eq(&scan.folder, &receipt.files.folder)
        }) {
            let scan = self.external_rescan_pending.take().unwrap();
            scan.cancel_and_retire();
        }
        if self
            .folder_refresh_pending
            .as_ref()
            .is_some_and(|request| request.cause.operation() == Some(receipt.operation()))
        {
            self.folder_refresh_pending = None;
        }
        #[cfg(windows)]
        {
            let folder = receipt.files.folder.clone();
            self.cancel_at_rest_book_append_observations(&folder);
        }
        // Existing generation/cancel owners reject readonly results after Undo.
        self.cancel_pending_folder_nav();
        if self
            .top_level_grid_view
            .open_path_classification()
            .is_some_and(|request| request.context == self.projected_viewer_context_id())
        {
            self.top_level_grid_view.set_open_path_classification(None);
        }
    }

    pub(super) fn finish_book_append_terminal(
        &mut self,
        ctx: &egui::Context,
        mut summary: crate::books::BookAppendSummary,
        scan: Option<(
            ScannedDir,
            crate::book_append_undo::BookCompositionStamp,
            BookAppendRefresh,
        )>,
    ) -> bool {
        let Some(crate::books::BookOpIntent::Append {
            operation_id,
            source_context,
            accepted_revision,
            target_folder,
            skipped_containers,
            ..
        }) = self.book_op_pending.as_ref().map(|pending| &pending.intent)
        else {
            return false;
        };
        let export = matches!(
            self.book_op_pending.as_ref().map(|pending| &pending.intent),
            Some(crate::books::BookOpIntent::Append {
                origin: crate::books::BookAppendOrigin::Export,
                ..
            })
        );
        if export {
            summary.undo_files = None;
        }
        let operation = AppendOperation {
            operation_id: *operation_id,
            source_context: *source_context,
            accepted_revision: *accepted_revision,
        };
        let skipped_containers = *skipped_containers;
        if !crate::folder_tree::path_eq(target_folder, &summary.folder) {
            summary.undo_files = None;
        }
        let same_context = operation.source_context == self.projected_viewer_context_id();
        let current_target =
            same_context && self.book_append_refresh_folder_is_current(&summary.folder);
        let valid = operation.accepted_revision == self.book_append_undo_revision && same_context;
        if !valid {
            summary.undo_files = None;
        }

        if !export
            && current_target
            && self.fullscreen_idx.is_none()
            && !self.viewer_session_blocks_main_window()
            && scan.is_none()
        {
            self.start_book_append_refresh_terminal(ctx, summary);
            return true; // receiver changed, same Append intent remains owned
        }

        self.finish_book_append_metadata(&summary);
        let receipt = summary
            .undo_files
            .clone()
            .map(|files| BookAppendUndoReceipt {
                files,
                operation_id: operation.operation_id,
                source_context: operation.source_context,
                accepted_revision: operation.accepted_revision,
            });
        if let Some((scan, composition, request)) = scan {
            if !self.book_append_refresh_is_current(&request) {
                summary.undo_files = None;
                if let Some(crate::books::BookOpIntent::Append { observations, .. }) = self
                    .book_op_pending
                    .as_mut()
                    .map(|pending| &mut pending.intent)
                {
                    observations.record(request.adoption_owner);
                }
            } else {
                let explained = receipt
                    .as_ref()
                    .is_some_and(|receipt| receipt.files.verify_composition(&composition).is_ok());
                let observed_folder_mtime = request.observed_folder_mtime;
                let mut refresh = self.current_list_refresh_intent();
                if let StartupListIntent::RefreshList {
                    automatic_observation,
                    ..
                } = &mut refresh
                {
                    *automatic_observation = true;
                }
                if explained
                    && self.book_append_operation_is_current(operation)
                    && let StartupListIntent::RefreshList {
                        book_append_refresh,
                        ..
                    } = &mut refresh
                {
                    *book_append_refresh = Some(request);
                }
                let owner = self.current_folder_reload_owner(&summary.folder);
                if current_target {
                    let signature = signature_from_scan(&scan);
                    let accepted = if self
                        .current_folder_signature
                        .is_some_and(|old| old.same_listing(signature))
                    {
                        self.current_folder_signature = Some(signature);
                        self.current_folder_last_mtime =
                            observed_folder_mtime.or(self.current_folder_last_mtime);
                        true
                    } else {
                        self.load_folder_with_scan_owned(
                            summary.folder.clone(),
                            Some(scan),
                            owner,
                            refresh,
                        )
                    };
                    if !explained || !accepted {
                        summary.undo_files = None;
                    }
                } else {
                    summary.undo_files = None;
                }
            }
        } else if current_target {
            self.retain_folder_refresh(FolderRefreshRequest {
                folder: summary.folder.clone(),
                cause: receipt
                    .clone()
                    .map(FolderRefreshCause::BookAppend)
                    .unwrap_or(FolderRefreshCause::BookAppendExternal),
            });
        }
        // Publish only after metadata and the immediate visible adoption terminal.
        if operation.accepted_revision == self.book_append_undo_revision && same_context {
            self.book_append_undo_receipt =
                summary
                    .undo_files
                    .clone()
                    .map(|files| BookAppendUndoReceipt {
                        files,
                        operation_id: operation.operation_id,
                        source_context: operation.source_context,
                        accepted_revision: operation.accepted_revision,
                    });
        }
        if let Some(shelf) = summary.shelf.take() {
            let scope = self
                .book_op_pending
                .as_ref()
                .and_then(|pending| pending.shelf_scope.clone());
            self.adopt_book_shelf_completion(shelf, scope.as_ref());
        } else if self.pending_book_shelf_current()
            && let Some(rows) = self.book_shelf.snapshot.as_mut()
        {
            if let Err(error) = crate::books::apply_append_to_cached_shelf(
                rows,
                &summary.book_name,
                &summary.folder,
                summary.added,
            ) {
                crate::logger::log(format!("[book-order] Append cache update: {error}"));
                self.show_feedback_warning(format!("本棚一覧を更新できません: {error}"));
            }
        }
        crate::logger::log(format!(
            "book append: {} added={} folder={}",
            summary.book_name,
            summary.added,
            summary.folder.display()
        ));
        let mut message = format!(
            "「{}」に {} ページ追加しました",
            summary.book_name, summary.added
        );
        if skipped_containers > 0 {
            message.push_str(&format!(" (フォルダ・本 {skipped_containers} 件は対象外)"));
        }
        message.push_str(&summary.ai_notes.suffix());
        if summary.erase_fallback_pages > 0 {
            message.push_str(&format!(
                "\n{} ページの消しゴム補完は簡易処理で再作成しました",
                summary.erase_fallback_pages
            ));
        }
        if summary.skipped_hidden > 0 {
            message.push_str(&format!(
                "\n本の構成で非表示の {} ページを除外しました",
                summary.skipped_hidden,
            ));
        }
        if summary.undo_files.is_none() {
            message.push_str("\nこの追加は取り消せません");
        }
        if summary.origin_recording_failed {
            message.push_str("\n元の場所を記録できませんでした");
        }
        if !export {
            self.show_feedback_warning_with_duration(message, 4.5);
        }
        false
    }

    fn start_book_append_refresh_terminal(
        &mut self,
        ctx: &egui::Context,
        summary: crate::books::BookAppendSummary,
    ) {
        let books_root = self.settings.book_root.clone();
        let visibility = self.settings.file_type_visibility.clone();
        let archives = !self.settings.archive_file_handling_ignores_convertible();
        let epub = !self.settings.epub_file_handling_ignores_epub();
        let hidden = self.settings.show_hidden_files;
        let operation = match &self.book_op_pending.as_ref().expect("Append owner").intent {
            crate::books::BookOpIntent::Append {
                operation_id,
                source_context,
                accepted_revision,
                ..
            } => AppendOperation {
                operation_id: *operation_id,
                source_context: *source_context,
                accepted_revision: *accepted_revision,
            },
            _ => unreachable!("Append refresh"),
        };
        let mut request = self.book_append_refresh_request(operation, summary.folder.clone());
        let payload = Arc::new(std::sync::Mutex::new(Some(summary)));
        let worker_payload = Arc::clone(&payload);
        let repaint = ctx.clone();
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("book-append-refresh".into())
            .spawn(move || {
                let mut summary = worker_payload
                    .lock()
                    .unwrap()
                    .take()
                    .expect("one refresh payload");
                let result = (|| {
                    let before =
                        crate::book_append_undo::capture_book_composition(&summary.folder)?;
                    let scan = folder_scan::scan_directory_with_filename_policy_cancel(
                        &summary.folder,
                        archives,
                        epub,
                        hidden,
                        &visibility,
                        folder_scan::FolderFilenamePolicy::with_root(
                            &summary.folder,
                            &books_root
                                .clone()
                                .unwrap_or_else(crate::books::default_books_root),
                        ),
                        None,
                    )
                    .map_err(|error| error.to_string())?;
                    let composition =
                        crate::book_append_undo::capture_book_composition(&summary.folder)?;
                    if before != composition {
                        summary.undo_files = None;
                    }
                    request.observed_folder_mtime = summary
                        .folder
                        .metadata()
                        .and_then(|meta| meta.modified())
                        .ok();
                    Ok(crate::books::BookOpResult::AppendRefreshPrepared {
                        summary,
                        scan,
                        composition,
                        request,
                    })
                })();
                let _ = tx.send(result);
                repaint.request_repaint();
            }) {
            Ok(_) => {
                self.book_op_pending.as_mut().expect("Append owner").rx = rx;
            }
            Err(error) => {
                crate::logger::log(format!("book append refresh worker: {error}"));
                let mut fallback = payload
                    .lock()
                    .unwrap()
                    .take()
                    .expect("failed spawn retains payload");
                fallback.undo_files = None;
                self.finish_book_append_metadata(&fallback);
                let intent = self
                    .book_op_pending
                    .as_ref()
                    .expect("Append owner")
                    .intent
                    .clone();
                self.book_op_pending = None;
                self.retain_folder_refresh(FolderRefreshRequest {
                    folder: fallback.folder,
                    cause: FolderRefreshCause::BookAppendExternal,
                });
                self.release_book_append_observations(ctx, &intent);
                self.show_feedback_warning(
                    "追加後の一覧を更新できませんでした。追加の取り消しは利用できません".into(),
                );
            }
        }
    }

    pub(super) fn release_book_append_observations(
        &mut self,
        ctx: &egui::Context,
        intent: &crate::books::BookOpIntent,
    ) {
        let crate::books::BookOpIntent::Append {
            target_folder,
            source_context,
            observations,
            ..
        } = intent
        else {
            return;
        };
        let cause = self
            .book_append_undo_receipt
            .as_ref()
            .filter(|receipt| {
                receipt.accepted_revision == self.book_append_undo_revision
                    && crate::folder_tree::path_eq(&receipt.files.folder, target_folder)
            })
            .cloned()
            .map(FolderRefreshCause::BookAppend)
            .unwrap_or(FolderRefreshCause::BookAppendExternal);
        let current = self.edit_request_owner_context();
        for context in observations.contexts().iter().copied() {
            if context == current {
                continue;
            }
            #[cfg(windows)]
            self.enqueue_at_rest_book_append_observation(context, target_folder, cause.clone());
        }
        if (observations.contexts().contains(&current)
            || *source_context != self.projected_viewer_context_id())
            && self.book_append_refresh_folder_is_current(target_folder)
        {
            if self.delete_pending.is_some() {
                self.retain_folder_refresh(FolderRefreshRequest {
                    folder: target_folder.clone(),
                    cause,
                });
                return;
            }
            self.start_external_rescan_with_cause(
                ctx,
                target_folder.clone(),
                std::time::SystemTime::UNIX_EPOCH,
                cause,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book_append_undo::{AppendObservations, AppendReceiptBuilder};
    use crate::books::{BookAppendSummary, BookOpIntent, BookOpPending, BookOpResult};

    #[test]
    fn c1_refresh_cause_distinguishes_passive_and_general_operation() {
        assert!(FolderRefreshCause::External.is_passive_observation());
        assert!(!FolderRefreshCause::Operation.is_passive_observation());
        assert!(!FolderRefreshCause::Operation.is_append_delivery());
        assert!(!FolderRefreshCause::BookAppendExternal.is_passive_observation());
        assert!(FolderRefreshCause::BookAppendExternal.is_append_delivery());
        assert!(matches!(
            FolderRefreshCause::Operation.verified_for_folder(Path::new("unused")),
            FolderRefreshCause::Operation
        ));
    }

    #[test]
    fn c1_refresh_cause_merge_preserves_operations_without_reviving_receipt() {
        use FolderRefreshCause::{BookAppend, BookAppendExternal, External, Operation};

        let (_app, receipt, _) = fixture();
        assert!(matches!(External.merge_for_refresh(External), External));
        assert!(matches!(Operation.merge_for_refresh(Operation), Operation));
        for (left, right) in [(External, Operation), (Operation, External)] {
            assert!(matches!(left.merge_for_refresh(right), Operation));
        }
        for (left, right) in [
            (External, BookAppend(receipt.clone())),
            (BookAppend(receipt.clone()), External),
            (BookAppend(receipt.clone()), BookAppend(receipt.clone())),
        ] {
            assert_eq!(
                left.merge_for_refresh(right).operation(),
                Some(receipt.operation())
            );
        }
        let mut different = receipt.clone();
        different.operation_id += 1;
        for (left, right) in [
            (BookAppend(receipt.clone()), BookAppend(different)),
            (BookAppend(receipt.clone()), Operation),
            (Operation, BookAppend(receipt.clone())),
            (BookAppendExternal, BookAppend(receipt.clone())),
            (BookAppend(receipt), BookAppendExternal),
            (BookAppendExternal, Operation),
            (Operation, BookAppendExternal),
            (BookAppendExternal, External),
            (External, BookAppendExternal),
        ] {
            assert!(matches!(left.merge_for_refresh(right), BookAppendExternal));
        }
    }

    fn fixture() -> (AppTestEnvForTest, BookAppendUndoReceipt, BookAppendSummary) {
        let mut app = setup_app_for_test();
        let root = app.tmp.path().join("refresh-books");
        let folder = root.join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let mut builder = AppendReceiptBuilder::begin(&root, &folder, "book".into()).unwrap();
        let page = folder.join("0001_page.jpg");
        std::fs::write(&page, b"generated").unwrap();
        builder.record(&page).unwrap();
        let receipt = BookAppendUndoReceipt {
            files: builder.finish().unwrap(),
            operation_id: 42,
            source_context: app.projected_viewer_context_id(),
            accepted_revision: app.book_append_undo_revision,
        };
        app.current_folder = Some(folder.clone());
        let summary = BookAppendSummary {
            ai_notes: Default::default(),
            shelf: None,
            book_name: "book".into(),
            folder,
            added: 1,
            first_path: Some(page),
            erase_fallback_pages: 0,
            skipped_hidden: 0,
            edit_copies: vec![],
            semantic_copies: vec![],
            created_videos: Vec::new(),
            undo_files: Some(receipt.files.clone()),
            metadata_copy: Default::default(),
            origin_recording_failed: false,
        };
        (app, receipt, summary)
    }

    fn hold(
        app: &mut App,
        receipt: &BookAppendUndoReceipt,
    ) -> mpsc::Sender<Result<BookOpResult, String>> {
        let (tx, rx) = mpsc::channel();
        app.book_op_pending = Some(BookOpPending {
            rx,
            shelf_scope: None,
            intent: BookOpIntent::Append {
                copy_source_books: Vec::new(),
                origin: crate::books::BookAppendOrigin::User,
                operation_id: receipt.operation_id,
                source_context: receipt.source_context,
                accepted_revision: receipt.accepted_revision,
                target_folder: receipt.files.folder.clone(),
                skipped_containers: 0,
                observations: AppendObservations::default(),
            },
        });
        tx
    }

    #[test]
    fn book_shelf_old_root_append_keeps_viewer_terminal_without_patching_current_counts() {
        for return_to_original_root in [false, true] {
            let (mut app, receipt, summary) = fixture();
            let original_root = summary.folder.parent().unwrap().to_path_buf();
            app.settings.book_root = Some(original_root.clone());
            let scope = app.shelf_scope();
            let _tx = hold(&mut app, &receipt);
            app.book_op_pending.as_mut().unwrap().shelf_scope = Some(scope);
            app.settings.book_root = Some(app.tmp.path().join("other-shelf"));
            app.book_shelf_root_changed();
            if return_to_original_root {
                app.settings.book_root = Some(original_root);
                app.book_shelf_root_changed();
            }
            app.book_shelf.snapshot = Some(
                vec![crate::books::BookInfo {
                    name: summary.book_name.clone(),
                    path: summary.folder.clone(),
                    page_count: 9,
                }]
                .into(),
            );
            // The originating viewer still receives its valid receipt; only
            // the App-global shelf projection belongs to the newer selection.
            app.current_folder = None;
            assert!(!app.finish_book_append_terminal(&egui::Context::default(), summary, None,));
            assert_eq!(app.book_shelf.snapshot.as_ref().unwrap()[0].page_count, 9);
            assert_eq!(
                app.book_append_undo_receipt.as_ref().unwrap().operation(),
                receipt.operation(),
            );
        }
    }

    #[test]
    fn section1683_existing_append_terminal_keeps_count_delta_order_and_save_state() {
        use crate::book_order::{BookOrderPolicy, BookOrderReadState, BookOrderWriteError};
        for mode in ["manual", "unsaved", "readonly"] {
            let (mut app, receipt, initial) = fixture();
            let root = initial.folder.parent().unwrap().to_path_buf();
            app.settings.book_root = Some(root.clone());
            let rows = ["A", "book", "Z"]
                .into_iter()
                .map(|name| crate::books::BookInfo {
                    name: name.into(),
                    path: root.join(name),
                    // Deliberately distinct from filesystem counts: success must
                    // add to the displayed count, never substitute a full scan.
                    page_count: 4,
                })
                .collect::<Vec<_>>();
            app.book_shelf.snapshot = Some(rows.into());
            let ctx = egui::Context::default();
            if mode == "readonly" {
                app.book_shelf.snapshot.as_mut().unwrap().read =
                    BookOrderReadState::ReadOnly("protected order".into());
            } else {
                let writes = app.book_order_writes_for_test();
                app.move_book_order("Z", -2, &ctx);
                let request = writes.try_recv().unwrap();
                let result = if mode == "unsaved" {
                    Err(BookOrderWriteError::Failed("write failed".into()))
                } else {
                    Ok(request.token)
                };
                request
                    .reply
                    .send(Ok(BookOpResult::ShelfOrderSaved(result)))
                    .unwrap();
                app.poll_book_op_pending(&ctx);
                assert!(writes.try_recv().is_err());
            }
            let before = app.book_shelf.snapshot.as_ref().unwrap().clone();
            let status = app.book_order_status();
            assert_eq!(status == Some("未保存"), mode == "unsaved");
            let source = app.tmp.path().join("delta-source.jpg");
            std::fs::write(&source, b"append delta").unwrap();
            let data = crate::data_dir::get();
            let result = crate::books::append_pages_at_with_raw_and_shelf(
                data.clone(),
                root,
                initial.book_name,
                crate::books::pages_without_origin(vec![crate::books::BookPageSource::File {
                    src: source,
                    original_name: "delta-source.jpg".into(),
                }]),
                crate::book_append_undo::AppendMetadataStores::existing_at(&data),
                None,
            )
            .unwrap();
            let BookOpResult::Append(summary) = result else {
                panic!("expected Append result");
            };
            assert!(summary.shelf.is_none());
            let _tx = hold(&mut app, &receipt);
            app.book_op_pending.as_mut().unwrap().shelf_scope = Some(app.shelf_scope());
            app.current_folder = None;
            assert!(!app.finish_book_append_terminal(&ctx, summary, None));
            let after = app.book_shelf.snapshot.as_ref().unwrap();
            assert_eq!(
                after
                    .rows
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>(),
                before
                    .rows
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                after
                    .rows
                    .iter()
                    .find(|row| row.name == "book")
                    .unwrap()
                    .page_count,
                5
            );
            assert!(
                after
                    .rows
                    .iter()
                    .filter(|row| row.name != "book")
                    .all(|row| row.page_count == 4)
            );
            assert_eq!(after.policy, before.policy);
            assert_eq!(after.token(), before.token());
            assert_eq!(app.book_order_status(), status);
            assert_eq!(
                matches!(after.policy, BookOrderPolicy::Manual(_)),
                mode != "readonly"
            );
            assert!(app.book_append_undo_receipt.is_some());
        }
    }

    fn scan(folder: &Path) -> ScannedDir {
        folder_scan::scan_directory_with_visibility_cancel(
            folder,
            true,
            true,
            true,
            &Default::default(),
            None,
        )
        .unwrap()
    }

    fn drain_append(app: &mut App, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.book_op_pending.is_some() {
            app.poll_book_op_pending(ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "Append preparation did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn grid_append_completion_fixture() -> AppTestEnvForTest {
        let mut app = setup_app_for_test();
        let source = app.tmp.path().join("source.jpg");
        std::fs::write(&source, b"unchanged page bytes").unwrap();
        app.settings.book_root = Some(app.tmp.path().join("books"));
        app.settings.active_book_name = "target".into();
        app.items = vec![GridItem::Image(source)];
        app
    }

    #[test]
    fn section1732_book_add_completion_reports_skipped_containers() {
        let mut app = grid_append_completion_fixture();
        let folder = app.tmp.path().join("folder");
        let zip = app.tmp.path().join("book.zip");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&zip, b"excluded container").unwrap();
        app.items
            .extend([GridItem::Folder(folder), GridItem::ZipFile(zip)]);
        app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
        app.checked = (0..app.items.len()).collect();
        app.rebuild_visible_indices();
        let ctx = egui::Context::default();
        app.add_grid_selection_to_active_book(&ctx);
        assert!(matches!(
            app.book_op_pending.as_ref().map(|pending| &pending.intent),
            Some(BookOpIntent::Append {
                skipped_containers: 2,
                ..
            })
        ));
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            "「target」へ追加中: 1 ページ (フォルダ・本 2 件は対象外)"
        );
        drain_append(&mut app, &ctx);
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            "「target」に 1 ページ追加しました (フォルダ・本 2 件は対象外)"
        );
        let output = &app.book_append_undo_receipt.as_ref().unwrap().files.created[0].path;
        assert_eq!(std::fs::read(output).unwrap(), b"unchanged page bytes");
    }

    #[test]
    fn section1732_book_add_completion_without_skips_keeps_existing_message() {
        let mut app = grid_append_completion_fixture();
        app.thumbnails = vec![ThumbnailState::Pending];
        app.checked.insert(0);
        app.rebuild_visible_indices();
        let ctx = egui::Context::default();
        app.add_grid_selection_to_active_book(&ctx);
        assert!(matches!(
            app.book_op_pending.as_ref().map(|pending| &pending.intent),
            Some(BookOpIntent::Append {
                skipped_containers: 0,
                ..
            })
        ));
        drain_append(&mut app, &ctx);
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            "「target」に 1 ページ追加しました"
        );
    }

    #[test]
    fn section1732_book_append_refresh_retains_skipped_count_on_the_same_intent() {
        let (mut app, receipt, summary) = fixture();
        let tx = hold(&mut app, &receipt);
        let BookOpIntent::Append {
            skipped_containers, ..
        } = &mut app.book_op_pending.as_mut().unwrap().intent
        else {
            unreachable!()
        };
        *skipped_containers = 2;
        tx.send(Ok(BookOpResult::Append(summary))).unwrap();
        let ctx = egui::Context::default();
        app.poll_book_op_pending(&ctx);
        // Viewing the target schedules a real readonly refresh under the same request.
        assert!(matches!(
            app.book_op_pending.as_ref().map(|pending| &pending.intent),
            Some(BookOpIntent::Append {
                operation_id: 42,
                skipped_containers: 2,
                ..
            })
        ));
        drain_append(&mut app, &ctx);
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .starts_with("「book」に 1 ページ追加しました (フォルダ・本 2 件は対象外)")
        );
    }

    #[test]
    fn book_origin_failure_notice_survives_append_refresh_once_with_other_warnings() {
        let (mut app, receipt, mut summary) = fixture();
        summary.origin_recording_failed = true;
        summary.erase_fallback_pages = 2;
        summary.skipped_hidden = 3;
        let tx = hold(&mut app, &receipt);
        tx.send(Ok(BookOpResult::Append(summary))).unwrap();
        let ctx = egui::Context::default();
        drain_append(&mut app, &ctx);
        let message = &app.fs_feedback_toast.as_ref().unwrap().0;
        assert!(message.starts_with("「book」に 1 ページ追加しました"));
        assert!(message.contains("2 ページの消しゴム補完"));
        assert!(message.contains("非表示の 3 ページ"));
        assert_eq!(message.matches("元の場所を記録できませんでした").count(), 1);
        app.fs_feedback_toast = None;
        app.poll_book_op_pending(&ctx);
        assert!(app.fs_feedback_toast.is_none());
    }

    #[test]
    fn section1732_book_append_failure_and_disconnect_do_not_report_skipped_count() {
        for disconnected in [false, true] {
            let (mut app, receipt, _) = fixture();
            let tx = hold(&mut app, &receipt);
            let BookOpIntent::Append {
                skipped_containers, ..
            } = &mut app.book_op_pending.as_mut().unwrap().intent
            else {
                unreachable!()
            };
            *skipped_containers = 2;
            if !disconnected {
                tx.send(Err("copy failed".into())).unwrap();
            }
            drop(tx);
            app.poll_book_op_pending(&egui::Context::default());
            assert!(app.book_op_pending.is_none());
            assert_eq!(
                app.fs_feedback_toast.as_ref().unwrap().0,
                if disconnected {
                    "製本処理に失敗しました: 製本処理が中断されました"
                } else {
                    "製本処理に失敗しました: copy failed"
                }
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1373_non_target_terminal_reads_current_six_presence_and_keeps_parked_edits() {
        use crate::book_append_undo::append_test_support::TestMetadata;
        for clear in [false, true] {
            let (mut app, receipt, mut summary) = fixture();
            let destination = receipt.files.created[0].path.clone();
            let key = crate::adjustment_db::normalize_path(&destination);
            let source_folder = app.tmp.path().join("source-view");
            std::fs::create_dir(&source_folder).unwrap();
            let source = source_folder.join("original.jpg");
            let source_key = crate::adjustment_db::normalize_path(&source);
            let mut dbs = TestMetadata::open(&crate::data_dir::get());
            dbs.set_all(&key, 5); // Initialized values already precede this visible result.
            if clear {
                dbs.clear_all(&key);
            } else {
                dbs.set_all(&key, 3);
            }
            let stars = if clear { 0 } else { 3 };
            let tags = if clear {
                vec![]
            } else {
                vec!["#v3".to_owned()]
            };
            let parked = app
                .build_viewer_context("r7_destination", |owner, _| {
                    owner.current_folder = Some(summary.folder.clone());
                    owner.items = vec![GridItem::Image(destination.clone())];
                    owner.rating_cache.insert(0, stars);
                    owner.tags_cache.insert(key.clone(), tags.clone());
                    owner.local_adjust_selected_layers.insert(0, 7);
                    BuildOutcome::Commit
                })
                .unwrap();
            app.current_folder = Some(source_folder.clone());
            app.items = vec![GridItem::Image(source)];
            app.rating_cache.insert(0, 2);
            app.tags_cache
                .insert(source_key.clone(), vec!["#source".into()]);
            app.erase_mask = Some(vec![true, false]);
            let owner: &mut App = &mut app;
            for keys in [
                &mut owner.adjusted_page_keys,
                &mut owner.local_adjust_page_keys,
                &mut owner.export_crop_page_keys,
                &mut owner.mask_page_keys,
                &mut owner.conceal_page_keys,
                &mut owner.comic_page_keys,
            ] {
                keys.insert(source_key.clone());
            }
            summary.metadata_copy = crate::book_append_undo::BookAppendMetadataCopySummary {
                adjusted: vec![key.clone()],
                local_adjusted: vec![key.clone()],
                cropped: vec![key.clone()],
                erased: vec![key.clone()],
                concealed: vec![key.clone()],
                annotated: vec![key.clone()],
                ratings: vec![key.clone()],
                tags: vec![key.clone()],
                ..Default::default()
            };
            let tx = hold(&mut app, &receipt);
            app.admit_book_append_followup_mutation(); // Later edit expires only the Undo receipt.
            let generation = app.items_generation;
            tx.send(Ok(BookOpResult::Append(summary))).unwrap();
            drain_append(&mut app, &egui::Context::default());
            for keys in [
                &app.adjusted_page_keys,
                &app.local_adjust_page_keys,
                &app.export_crop_page_keys,
                &app.mask_page_keys,
                &app.conceal_page_keys,
                &app.comic_page_keys,
            ] {
                assert_eq!(keys.contains(&key), !clear);
                assert!(keys.contains(&source_key));
            }
            assert_eq!(app.items_generation, generation);
            assert_eq!(app.current_folder.as_ref(), Some(&source_folder));
            assert_eq!(app.rating_cache.get(&0), Some(&2));
            assert_eq!(
                app.tags_cache.get(&source_key),
                Some(&vec!["#source".into()])
            );
            assert_eq!(app.erase_mask.as_deref(), Some([true, false].as_slice()));
            app.with_owner_viewer_context(parked, |owner| {
                assert_eq!(owner.rating_cache.get(&0), Some(&stars));
                assert_eq!(owner.tags_cache.get(&key), Some(&tags));
                assert_eq!(owner.local_adjust_selected_layers.get(&0), Some(&7));
            })
            .unwrap();
            assert!(app.book_append_undo_receipt.is_none());
            assert!(app.external_rescan_pending.is_none());
            dbs.assert_all(&key, if clear { None } else { Some(3) });
        }
    }

    #[test]
    fn section1373_stale_presence_receiver_reprepares_without_reinstating_later_clear() {
        let (mut app, receipt, mut summary) = fixture();
        let key = crate::adjustment_db::normalize_path(&receipt.files.created[0].path);
        app.current_folder = Some(app.tmp.path().join("other-view"));
        summary.metadata_copy.adjusted.push(key.clone());
        app.adjustment_db
            .as_ref()
            .unwrap()
            .set_page_params(&key, &crate::adjustment::AdjustParams::default())
            .unwrap();
        let prepared = super::super::book_append_undo::load_book_append_edit_presence(
            &summary,
            page_edit_snapshot::PageEditAvailability::for_app(&app),
        )
        .unwrap()
        .unwrap();
        app.adjustment_db
            .as_ref()
            .unwrap()
            .remove_page_params(&key)
            .unwrap();
        let tx = hold(&mut app, &receipt);
        app.admit_book_append_followup_mutation();
        tx.send(Ok(BookOpResult::AppendPresencePrepared {
            summary,
            presence: Ok(Some(crate::books::BookAppendEditPresence(prepared))),
        }))
        .unwrap();
        let writing = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(&key);
        app.poll_book_op_pending(&egui::Context::default());
        assert!(app.book_op_pending.is_some());
        drop(writing);
        drain_append(&mut app, &egui::Context::default());
        assert!(!app.adjusted_page_keys.contains(&key));
        assert!(app.book_append_undo_receipt.is_none());
    }

    #[test]
    fn section1373_automatic_request_exact_folder_stays_with_append_before_io() {
        let (mut app, receipt, _) = fixture();
        let _tx = hold(&mut app, &receipt);
        app.check_external_folder_changes(&egui::Context::default(), ExternalChangeCheck::Notified);
        assert!(app.external_rescan_pending.is_none());
        assert!(!app.defer_book_append_observation(
            &receipt.files.folder.join("child"),
            receipt.source_context
        ));
        let BookOpIntent::Append { observations, .. } =
            &app.book_op_pending.as_ref().unwrap().intent
        else {
            panic!()
        };
        assert_eq!(observations.contexts(), &[receipt.source_context]);
    }

    #[test]
    fn section1373_preappend_scan_completion_is_deferred_without_operation_identity() {
        let (mut app, receipt, _) = fixture();
        let scan = scan(&receipt.files.folder);
        let signature = signature_from_scan(&scan);
        let (tx, rx) = mpsc::channel();
        tx.send(Some(ExternalRescanResult::Different(
            scan,
            signature,
            FolderRefreshCause::External,
        )))
        .unwrap();
        app.external_rescan_pending = Some(Box::new(ExternalRescanPending {
            proof: None,
            owner_context_id: app.edit_request_owner_context(),
            folder: receipt.files.folder.clone(),
            mtime: std::time::SystemTime::UNIX_EPOCH,
            items_generation: app.items_generation,
            scan_options: ExternalRescanOptions {
                file_type_visibility: app.settings.file_type_visibility.clone(),
                include_convertible_archives: true,
                include_epub: true,
                show_hidden_files: true,
            },
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
            restart_requested: false,
            cause: FolderRefreshCause::External,
        }));
        let _append = hold(&mut app, &receipt);
        let generation = app.items_generation;
        app.poll_external_rescan(&egui::Context::default());
        assert_eq!(app.items_generation, generation);
        assert!(app.current_folder_signature.is_none());
        let BookOpIntent::Append { observations, .. } =
            &app.book_op_pending.as_ref().unwrap().intent
        else {
            panic!()
        };
        assert_eq!(observations.contexts(), &[receipt.source_context]);
    }

    #[test]
    fn section1373_immediate_refresh_publishes_receipt_after_adoption() {
        let (mut app, receipt, summary) = fixture();
        let tx = hold(&mut app, &receipt);
        let scan = scan(&receipt.files.folder);
        tx.send(Ok(BookOpResult::AppendRefreshPrepared {
            summary,
            scan,
            composition: receipt.files.composition.clone(),
            request: app
                .book_append_refresh_request(receipt.operation(), receipt.files.folder.clone()),
        }))
        .unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert!(app.book_op_pending.is_none());
        assert!(app.book_append_operation_matches_receipt(receipt.operation()));
        assert_eq!(app.items.len(), 1);
        assert!(app.current_folder_signature.is_some());
    }

    #[test]
    fn section1373_external_composition_change_never_publishes_self_receipt() {
        let (mut app, receipt, summary) = fixture();
        let tx = hold(&mut app, &receipt);
        std::fs::write(receipt.files.folder.join("outside.jpg"), b"external").unwrap();
        let scan = scan(&receipt.files.folder);
        let composition =
            crate::book_append_undo::capture_book_composition(&receipt.files.folder).unwrap();
        tx.send(Ok(BookOpResult::AppendRefreshPrepared {
            summary,
            scan,
            composition,
            request: app
                .book_append_refresh_request(receipt.operation(), receipt.files.folder.clone()),
        }))
        .unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert!(app.book_append_undo_receipt.is_none());
        assert_eq!(app.items.len(), 2);
    }

    #[test]
    fn section1373_fullscreen_append_retires_into_typed_deferred_refresh() {
        let (mut app, receipt, summary) = fixture();
        let tx = hold(&mut app, &receipt);
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        tx.send(Ok(BookOpResult::Append(summary))).unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert!(app.book_op_pending.is_none());
        assert!(app.book_append_operation_matches_receipt(receipt.operation()));
        let request = app.folder_refresh_pending.as_ref().unwrap();
        assert_eq!(request.cause.operation(), Some(receipt.operation()));
        assert_eq!(app.fullscreen_idx, Some(0));
        app.cancel_book_append_readonly_refresh();
        assert!(app.folder_refresh_pending.is_none());
    }

    #[test]
    fn c1_invalidated_append_terminal_keeps_active_refresh_without_receipt() {
        let (mut app, receipt, summary) = fixture();
        let tx = hold(&mut app, &receipt);
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        assert!(app.admit_book_append_followup_mutation());
        tx.send(Ok(BookOpResult::Append(summary))).unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert!(app.book_op_pending.is_none());
        assert!(app.book_append_undo_receipt.is_none());
        let request = app.folder_refresh_pending.as_ref().unwrap();
        assert_eq!(request.folder, receipt.files.folder);
        assert!(matches!(
            request.cause,
            FolderRefreshCause::BookAppendExternal
        ));
    }

    #[test]
    fn c1_cancel_append_refresh_preserves_general_operation_scan_and_hold() {
        for append_owned in [false, true] {
            let (mut app, receipt, _) = fixture();
            let cause = if append_owned {
                FolderRefreshCause::BookAppend(receipt.clone())
            } else {
                FolderRefreshCause::Operation
            };
            let (_tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            app.external_rescan_pending = Some(Box::new(ExternalRescanPending {
                proof: None,
                owner_context_id: app.projected_viewer_context_id(),
                folder: receipt.files.folder.clone(),
                mtime: std::time::SystemTime::UNIX_EPOCH,
                items_generation: app.items_generation,
                scan_options: app.current_external_scan_options(),
                cancel: Arc::clone(&cancel),
                rx,
                restart_requested: false,
                cause: cause.clone(),
            }));
            app.folder_refresh_pending = Some(FolderRefreshRequest {
                folder: receipt.files.folder.clone(),
                cause,
            });
            app.book_append_undo_receipt = Some(receipt);
            app.cancel_book_append_readonly_refresh();
            assert_eq!(cancel.load(Ordering::Relaxed), append_owned);
            assert_eq!(app.external_rescan_pending.is_none(), append_owned);
            assert_eq!(app.folder_refresh_pending.is_none(), append_owned);
        }
    }

    #[test]
    fn section1373_changed_hidden_composition_downgrades_deferred_cause() {
        let (_app, receipt, _) = fixture();
        assert!(matches!(
            FolderRefreshCause::BookAppend(receipt.clone())
                .verified_for_folder(&receipt.files.folder),
            FolderRefreshCause::BookAppend(_)
        ));
        std::fs::write(receipt.files.folder.join("sidecar.txt"), b"external").unwrap();
        assert!(matches!(
            FolderRefreshCause::BookAppend(receipt.clone())
                .verified_for_folder(&receipt.files.folder),
            FolderRefreshCause::BookAppendExternal
        ));
    }

    #[test]
    fn section1373_invalidated_fullscreen_receipt_still_dispatches_general_refresh() {
        let (mut app, receipt, _) = fixture();
        app.book_append_undo_receipt = Some(receipt.clone());
        app.folder_refresh_pending = Some(FolderRefreshRequest {
            folder: receipt.files.folder.clone(),
            cause: FolderRefreshCause::BookAppend(receipt),
        });
        app.clear_meta_undo(); // ordinary fullscreen close uses this boundary
        app.consume_folder_refresh_pending(&egui::Context::default());
        assert!(app.folder_refresh_pending.is_none());
        let pending = app.external_rescan_pending.as_ref().unwrap();
        assert!(matches!(
            pending.cause,
            FolderRefreshCause::BookAppendExternal
        ));
    }

    #[test]
    fn section1373_newer_mutation_prevents_late_append_receipt() {
        let (mut app, receipt, summary) = fixture();
        let tx = hold(&mut app, &receipt);
        app.invalidate_book_append_undo();
        let scan = scan(&receipt.files.folder);
        tx.send(Ok(BookOpResult::AppendRefreshPrepared {
            summary,
            scan,
            composition: receipt.files.composition.clone(),
            request: app
                .book_append_refresh_request(receipt.operation(), receipt.files.folder.clone()),
        }))
        .unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert!(app.book_append_undo_receipt.is_none());
    }

    #[test]
    fn section1373_unchanged_visible_projection_keeps_generation_and_receipt() {
        let (mut app, receipt, summary) = fixture();
        app.settings
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Image);
        let scan = folder_scan::scan_directory_with_filename_policy_cancel(
            &receipt.files.folder,
            true,
            true,
            false,
            &app.settings.file_type_visibility,
            folder_scan::FolderFilenamePolicy::for_path(&receipt.files.folder, &app.settings),
            None,
        )
        .unwrap();
        app.current_folder_signature = Some(signature_from_scan(&scan));
        let generation = app.items_generation;
        let request =
            app.book_append_refresh_request(receipt.operation(), receipt.files.folder.clone());
        let tx = hold(&mut app, &receipt);
        tx.send(Ok(BookOpResult::AppendRefreshPrepared {
            summary,
            scan,
            composition: receipt.files.composition.clone(),
            request,
        }))
        .unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert_eq!(app.items_generation, generation);
        assert!(app.items.is_empty());
        assert!(app.book_append_operation_matches_receipt(receipt.operation()));
    }

    #[test]
    fn section1373_old_scan_cannot_restore_deleted_rows_or_old_visibility() {
        for cause in ["delete", "visibility"] {
            let (mut app, receipt, summary) = fixture();
            let request =
                app.book_append_refresh_request(receipt.operation(), receipt.files.folder.clone());
            let old_scan = scan(&receipt.files.folder);
            let tx = hold(&mut app, &receipt);
            app.items = vec![GridItem::Image(receipt.files.folder.join("newer.jpg"))];
            if cause == "delete" {
                app.items_generation = app.items_generation.wrapping_add(1);
            } else {
                app.settings
                    .file_type_visibility
                    .excluded_categories
                    .insert(crate::file_type_visibility::FileTypeCategory::Image);
            }
            let generation = app.items_generation;
            tx.send(Ok(BookOpResult::AppendRefreshPrepared {
                summary,
                scan: old_scan,
                composition: receipt.files.composition.clone(),
                request,
            }))
            .unwrap();
            app.poll_book_op_pending(&egui::Context::default());
            assert_eq!(app.items_generation, generation, "{cause}");
            assert_eq!(
                app.items[0].drag_source_path(),
                Some(receipt.files.folder.join("newer.jpg").as_path()),
                "{cause}"
            );
            assert!(app.book_append_undo_receipt.is_none());
            assert!(
                app.external_rescan_pending.is_some(),
                "{cause}: stale result returns to current prepare owner"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1373_detached_source_terminal_and_main_refresh_keep_separate_owners() {
        let (mut app, mut receipt, summary) = fixture();
        let main = app.projected_viewer_context_id();
        let source_folder = app.tmp.path().join("source");
        std::fs::create_dir_all(&source_folder).unwrap();
        let other = app
            .build_viewer_context("book_append_other", |owner, _| {
                owner.current_folder = Some(source_folder.clone());
                owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                owner.fullscreen_idx = Some(0);
                owner.viewer_presentation = ViewerPresentation::Fullscreen;
                BuildOutcome::Commit
            })
            .unwrap();
        receipt.source_context = other;
        receipt.accepted_revision = app.book_append_undo_revision;
        let tx = hold(&mut app, &receipt);
        let BookOpIntent::Append {
            skipped_containers, ..
        } = &mut app.book_op_pending.as_mut().unwrap().intent
        else {
            unreachable!()
        };
        *skipped_containers = 3;
        let generation = app.items_generation;
        tx.send(Ok(BookOpResult::Append(summary))).unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("(フォルダ・本 3 件は対象外)")
        );
        assert_eq!(app.projected_viewer_context_id(), main);
        assert_eq!(app.items_generation, generation);
        assert!(app.book_append_operation_matches_receipt(receipt.operation()));
        let pending = app.external_rescan_pending.as_ref().unwrap();
        assert_eq!(pending.owner_context_id, main);
        assert_eq!(pending.cause.operation(), Some(receipt.operation()));
        let qualification =
            app.book_append_refresh_request(receipt.operation(), receipt.files.folder.clone());
        assert!(app.book_append_refresh_is_current(&qualification));
        assert!(!app.book_append_refresh_is_current(&BookAppendRefresh {
            adoption_owner: other,
            ..qualification
        }));
        // Complete the actual Main scan consumer, rather than only checking its
        // request header. Source A stays parked while B adopts the fresh rows.
        let mut pending = app.external_rescan_pending.take().unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        let fresh = scan(&receipt.files.folder);
        let signature = signature_from_scan(&fresh);
        let (scan_tx, scan_rx) = mpsc::channel();
        scan_tx
            .send(Some(ExternalRescanResult::Different(
                fresh,
                signature,
                FolderRefreshCause::BookAppend(receipt.clone()),
            )))
            .unwrap();
        pending.rx = scan_rx;
        pending.cancel = Arc::new(AtomicBool::new(false));
        app.external_rescan_pending = Some(pending);
        app.poll_external_rescan(&egui::Context::default());
        assert!(app.external_rescan_pending.is_none());
        assert_eq!(app.projected_viewer_context_id(), main);
        assert!(app.items_generation > generation);
        assert!(
            app.items.iter().any(
                |item| item.drag_source_path() == Some(receipt.files.created[0].path.as_path())
            )
        );
        assert!(app.book_append_operation_matches_receipt(receipt.operation()));
        assert!(
            app.with_viewer_context_ref(other, |source| source
                .current_folder()
                .as_ref()
                .is_some_and(|folder| crate::folder_tree::path_eq(folder, &source_folder)))
                .unwrap()
        );
    }

    #[test]
    fn section1373_closed_source_preserves_success_and_newer_sibling_draft() {
        let (mut app, mut receipt, mut summary) = fixture();
        receipt.source_context = ViewerContextId::for_test(u64::MAX);
        summary.edit_copies.push(crate::books::BookPathMapping {
            from: PathBuf::from("source.jpg"),
            to: receipt.files.created[0].path.clone(),
        });
        app.erase_mask = Some(vec![true, false]);
        let tx = hold(&mut app, &receipt);
        let BookOpIntent::Append {
            skipped_containers, ..
        } = &mut app.book_op_pending.as_mut().unwrap().intent
        else {
            unreachable!()
        };
        *skipped_containers = 4;
        let generation = app.items_generation;
        tx.send(Ok(BookOpResult::Append(summary))).unwrap();
        app.poll_book_op_pending(&egui::Context::default());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("(フォルダ・本 4 件は対象外)")
        );
        assert!(app.book_append_undo_receipt.is_none());
        assert!(app.book_op_pending.is_none());
        assert_eq!(app.erase_mask, Some(vec![true, false]));
        assert_eq!(app.items_generation, generation);
        assert!(app.external_rescan_pending.is_some()); // Main's target gets ordinary latest refresh
    }

    #[test]
    fn section1373_append_return_refresh_survives_both_general_delete_orders() {
        for case in ["in_flight", "delete_done"] {
            let (mut app, receipt, _) = fixture();
            let scan = scan(&receipt.files.folder);
            let signature = signature_from_scan(&scan);
            let (scan_tx, scan_rx) = mpsc::channel();
            scan_tx
                .send(Some(ExternalRescanResult::Different(
                    scan,
                    signature,
                    FolderRefreshCause::BookAppendExternal,
                )))
                .unwrap();
            app.external_rescan_pending = Some(Box::new(ExternalRescanPending {
                proof: None,
                owner_context_id: app.projected_viewer_context_id(),
                folder: receipt.files.folder.clone(),
                mtime: std::time::SystemTime::UNIX_EPOCH,
                items_generation: app.items_generation,
                scan_options: app.current_external_scan_options(),
                cancel: Arc::new(AtomicBool::new(false)),
                rx: scan_rx,
                restart_requested: false,
                cause: FolderRefreshCause::BookAppendExternal,
            }));
            let (_delete_tx, delete_rx) = mpsc::channel();
            app.delete_pending = Some(crate::delete_worker::DeletePending {
                cancel: Arc::new(AtomicBool::new(false)),
                rx: delete_rx,
                total: 1,
                succeeded: vec![],
                failed: vec![],
                purged_pdf_password_paths: vec![],
                purge_deferred: false,
                source_scopes: vec![],
            });
            if case == "delete_done" {
                app.delete_pending = None;
                app.items_generation = app.items_generation.wrapping_add(1);
            }
            app.poll_external_rescan(&egui::Context::default());
            assert!(app.external_rescan_pending.is_none(), "{case}");
            assert!(
                app.folder_refresh_pending
                    .as_ref()
                    .unwrap()
                    .cause
                    .is_append_delivery(),
                "{case}"
            );
            app.consume_folder_refresh_pending(&egui::Context::default());
            if case == "in_flight" {
                assert!(app.folder_refresh_pending.is_some());
                assert!(app.external_rescan_pending.is_none());
                app.delete_pending = None;
                app.consume_folder_refresh_pending(&egui::Context::default());
            }
            assert!(app.folder_refresh_pending.is_none());
            assert!(matches!(
                app.external_rescan_pending.as_ref().unwrap().cause,
                FolderRefreshCause::BookAppendExternal
            ));
        }
    }

    #[test]
    fn section1373_append_delivery_replaces_preappend_scan_instead_of_borrowing_its_result() {
        let (mut app, receipt, _) = fixture();
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.external_rescan_pending = Some(Box::new(ExternalRescanPending {
            proof: None,
            owner_context_id: app.projected_viewer_context_id(),
            folder: receipt.files.folder.clone(),
            mtime: std::time::SystemTime::UNIX_EPOCH,
            items_generation: app.items_generation,
            scan_options: app.current_external_scan_options(),
            cancel: Arc::clone(&cancel),
            rx,
            restart_requested: false,
            cause: FolderRefreshCause::External,
        }));
        app.book_append_undo_receipt = Some(receipt.clone());
        app.start_external_rescan_with_cause(
            &egui::Context::default(),
            receipt.files.folder.clone(),
            std::time::SystemTime::UNIX_EPOCH,
            FolderRefreshCause::BookAppend(receipt.clone()),
        );
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(
            app.external_rescan_pending
                .as_ref()
                .unwrap()
                .cause
                .operation(),
            Some(receipt.operation())
        );
    }
}
