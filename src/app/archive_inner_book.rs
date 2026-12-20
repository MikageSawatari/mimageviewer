//! Grid activation and first-display intent for one archive level.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ArchiveBookTarget {
    pub(crate) requested_prefix: String,
    pub(crate) scope: crate::book_scope::BookScopeKey,
    pub(crate) entry: ArchiveBookEntry,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DetachedZipTarget {
    RootBook,
    RootGridOpen(Box<archive_root_list_fallback::RootListAuthority>),
    BookScope(ArchiveBookTarget),
    RequiredPage { entry_name: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum ArchiveBookOpenOutcome {
    Opened,
    Waiting,
    ScopeMissing,
    ScopeChanged,
    NoDisplayablePages,
    Cancelled,
    Stale,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArchiveBookEntry {
    Activation,
    Dfs(book_composition_permission::BookDfsContinuation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum ZipDirActivationOutcome {
    NotApplicable,
    Refused,
    List,
    BookRequested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZipDirOpenRequest {
    Activation,
    ExplicitList,
}

#[derive(Clone, Debug)]
pub(crate) enum ZipListReturnRequest {
    PreparedLive(crate::zip_tree::ZipListReturnPlan),
    PreparedTerminal(crate::zip_tree::ZipListReturnPlan),
    Live { ticket: ZipListReturnTicket },
    Terminal { ticket: ZipListReturnTicket },
}

/// The existing close-continuation slot retains the sole delivery authority.
/// A moved-out navigation holds only a weak ticket, never another owner.
#[derive(Debug)]
pub(crate) struct ZipListReturnOwner {
    identity: Arc<()>,
    plan: crate::zip_tree::ZipListReturnPlan,
}

#[derive(Clone, Debug)]
pub(crate) struct ZipListReturnTicket(std::sync::Weak<()>);

impl ZipListReturnOwner {
    pub(super) fn new(plan: crate::zip_tree::ZipListReturnPlan) -> Self {
        Self {
            identity: Arc::new(()),
            plan,
        }
    }

    pub(super) fn ticket(&self) -> ZipListReturnTicket {
        ZipListReturnTicket(Arc::downgrade(&self.identity))
    }

    pub(super) fn accepts(&self, ticket: &ZipListReturnTicket) -> bool {
        std::sync::Weak::ptr_eq(&Arc::downgrade(&self.identity), &ticket.0)
    }

    pub(super) fn has_outstanding_tickets(&self) -> bool {
        Arc::weak_count(&self.identity) != 0
    }

    pub(super) fn plan(&self) -> &crate::zip_tree::ZipListReturnPlan {
        &self.plan
    }

    pub(super) fn into_plan(self) -> crate::zip_tree::ZipListReturnPlan {
        self.plan
    }
}

impl ZipListReturnRequest {
    pub(super) fn prepared_plan(&self) -> Option<&crate::zip_tree::ZipListReturnPlan> {
        match self {
            Self::PreparedLive(plan) | Self::PreparedTerminal(plan) => Some(plan),
            Self::Live { .. } | Self::Terminal { .. } => None,
        }
    }

    pub(super) fn into_terminal(self) -> Self {
        match self {
            Self::PreparedLive(plan) | Self::PreparedTerminal(plan) => Self::PreparedTerminal(plan),
            Self::Live { ticket } | Self::Terminal { ticket } => Self::Terminal { ticket },
        }
    }
}

enum ArchiveLevelOpenIntent {
    List,
    Book(ArchiveBookTarget),
    UnsupportedBook {
        logical_root: PathBuf,
        reason: String,
    },
}

impl App {
    /// Ordinary activation shares the chosen-list owner with explicit list opens.
    /// Programmatic ZIP navigation never calls here.
    pub(crate) fn activate_main_zipdir(
        &mut self,
        idx: usize,
        ctx: &egui::Context,
    ) -> ZipDirActivationOutcome {
        self.activate_main_zipdir_with_admission(idx, ctx, ZipDirOpenRequest::Activation)
            .0
    }

    pub(crate) fn activate_main_zipdir_with_admission(
        &mut self,
        idx: usize,
        ctx: &egui::Context,
        request: ZipDirOpenRequest,
    ) -> (ZipDirActivationOutcome, ActionAdmission) {
        if self.projected_viewer_context_id() != self.viewer_context_main()
            || self.items_are_rating_view
        {
            return (
                ZipDirActivationOutcome::NotApplicable,
                ActionAdmission::Rejected,
            );
        }
        let Some(GridItem::ZipDir {
            zip_path,
            dir_prefix,
            ..
        }) = self.items.get(idx)
        else {
            return (
                ZipDirActivationOutcome::NotApplicable,
                ActionAdmission::Rejected,
            );
        };
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("zipdir_open");
            return (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected);
        }
        let Some(nav) = self.zip_nav.as_ref() else {
            return (
                ZipDirActivationOutcome::NotApplicable,
                ActionAdmission::Rejected,
            );
        };
        if !self.grid_item_input_allowed()
            || !crate::folder_tree::path_eq(zip_path, &nav.tree.zip_path)
            || self
                .current_folder
                .as_deref()
                .is_none_or(|path| !crate::folder_tree::path_eq(path, &nav.tree.zip_path))
        {
            return (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected);
        }
        let requested_prefix = dir_prefix.clone();
        let segments = requested_prefix
            .trim_end_matches('/')
            .split('/')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if segments.len() != nav.current().len() + 1
            || !segments.starts_with(nav.current())
            || nav.tree.node_at(&segments).is_none()
        {
            return (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected);
        }
        if self.is_snapshot_active() {
            self.maybe_suppress_rating_filter_for_opened_zip_book(idx);
            self.zip_nav_enter(&requested_prefix);
            return (ZipDirActivationOutcome::List, ActionAdmission::Accepted);
        }
        let mut destination = nav.clone();
        destination.choose_current_list(Some(self.selected_rows_below_view_top(idx)));
        destination.enter(&requested_prefix);
        let book_candidate = request == ZipDirOpenRequest::Activation
            && self.settings.effective_auto_fullscreen_zip_pdf()
            && archive_root_list_fallback::archive_level_has_direct_pages(&destination);
        let intent = if book_candidate {
            let logical = self
                .archive_source_override
                .as_deref()
                .unwrap_or(&destination.tree.zip_path);
            match crate::book_scope::BookScopeKey::archive(logical, destination.current_raw()) {
                Ok(scope) => ArchiveLevelOpenIntent::Book(ArchiveBookTarget {
                    requested_prefix,
                    scope,
                    entry: ArchiveBookEntry::Activation,
                }),
                Err(reason) => ArchiveLevelOpenIntent::UnsupportedBook {
                    logical_root: logical.to_path_buf(),
                    reason,
                },
            }
        } else {
            ArchiveLevelOpenIntent::List
        };
        #[cfg(windows)]
        if self.settings.detached_viewer_open_images_in_window {
            match &intent {
                ArchiveLevelOpenIntent::Book(target) => {
                    let descriptor = ViewerContextDescriptor::Zip {
                        path: destination.tree.zip_path.clone(),
                        target: DetachedZipTarget::BookScope(target.clone()),
                        archive_source_override: self.archive_source_override.clone(),
                    };
                    let route = self.execute_detached_grid_item_open_plan_with_admission(
                        ctx,
                        DetachedGridItemOpenPlan::Descriptor {
                            descriptor,
                            collection_restore: None,
                        },
                        None,
                    );
                    if !route.handled {
                        self.show_feedback_warning(
                            "内部の本を別ウィンドウで開けませんでした".into(),
                        );
                        return (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected);
                    }
                    return (ZipDirActivationOutcome::BookRequested, route.admission);
                }
                ArchiveLevelOpenIntent::UnsupportedBook { .. } | ArchiveLevelOpenIntent::List => {}
            }
        }
        self.capture_main_list_restore_cursor();
        self.maybe_suppress_rating_filter_for_opened_zip_book(idx);
        self.accept_zip_level_navigation();
        self.zip_nav = Some(destination);
        self.zip_nav_show_current_level(if matches!(&intent, ArchiveLevelOpenIntent::Book(_)) {
            StartupListIntent::PageContinuation
        } else {
            StartupListIntent::ExplicitList
        });
        let target = match intent {
            ArchiveLevelOpenIntent::List => {
                return (ZipDirActivationOutcome::List, ActionAdmission::Accepted);
            }
            ArchiveLevelOpenIntent::Book(target) => target,
            ArchiveLevelOpenIntent::UnsupportedBook {
                logical_root,
                reason,
            } => {
                self.accept_unsupported_archive_composition(
                    &logical_root,
                    reason,
                    "この内部フォルダは本として開けないため、一覧を表示します",
                    crate::feedback::FeedbackKind::Info,
                );
                return (ZipDirActivationOutcome::List, ActionAdmission::Accepted);
            }
        };
        if !self.archive_book_target_is_current(&target) {
            return (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected);
        }
        let deferred = DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: DeferredFsTarget::CurrentArchiveBook(target),
            position: self.settings.book_open_resume.resumes().into(),
            from_explicit_open: true,
            preserve_after_password_prompt: false,
            restore_video_tile: false,
        };
        self.fs_suppress_enter_close_until_release = true;
        if self.attach_archive_book_index_continuation(deferred) {
            (
                ZipDirActivationOutcome::BookRequested,
                ActionAdmission::Accepted,
            )
        } else {
            crate::logger::log("archive book open: accepted level has no index continuation");
            self.show_feedback_warning(
                "本の準備を開始できませんでした。一覧を再読み込みしてください".into(),
            );
            (ZipDirActivationOutcome::Refused, ActionAdmission::Rejected)
        }
    }

    pub(super) fn resolve_archive_book_nav(
        tree: Arc<crate::zip_tree::ZipTree>,
        logical_source: &Path,
        target: &ArchiveBookTarget,
    ) -> Result<crate::zip_tree::ZipNavState, ArchiveBookOpenOutcome> {
        let parts = target
            .requested_prefix
            .trim_end_matches('/')
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if tree.raw_source().node_at(&parts).is_none() {
            return Err(ArchiveBookOpenOutcome::ScopeMissing);
        }
        if tree.node_at(&parts).is_none() {
            return Err(ArchiveBookOpenOutcome::NoDisplayablePages);
        }
        let nav = crate::zip_tree::ZipNavState::restore_prefix(tree, &target.requested_prefix)
            .ok_or(ArchiveBookOpenOutcome::ScopeChanged)?;
        let scope = crate::book_scope::BookScopeKey::archive(logical_source, nav.current_raw())
            .map_err(|_| ArchiveBookOpenOutcome::ScopeChanged)?;
        if scope != target.scope {
            return Err(ArchiveBookOpenOutcome::ScopeChanged);
        }
        Ok(nav)
    }

    pub(super) fn finalize_archive_book_open_outcome(&mut self, outcome: ArchiveBookOpenOutcome) {
        use ArchiveBookOpenOutcome::*;
        crate::logger::log(format!("detached archive book open: {outcome:?}"));
        let message = match outcome {
            Opened | Waiting | Stale => return,
            ScopeMissing | ScopeChanged => {
                "書庫内の本が見つかりません。元の一覧を再読み込みしてください"
            }
            NoDisplayablePages => "この内部の本には表示できるページがありません",
            Cancelled => "内部の本を開く操作を取り消しました",
            Failed => "内部の本を別ウィンドウで開けませんでした",
        };
        self.show_feedback_warning(message.into());
        #[cfg(windows)]
        self.terminate_active_detached_open_before_viewport("archive_book_open_terminal");
    }

    pub(super) fn archive_book_target_is_current(&self, target: &ArchiveBookTarget) -> bool {
        let Some(nav) = self.zip_nav.as_ref() else {
            return false;
        };
        let logical = self
            .archive_source_override
            .as_deref()
            .unwrap_or(&nav.tree.zip_path);
        let requested = if target.requested_prefix.is_empty() {
            Vec::new()
        } else {
            target
                .requested_prefix
                .trim_end_matches('/')
                .split('/')
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        nav.tree.node_at(&requested).is_some()
            && nav.tree.collapse_redundant(&requested) == nav.current()
            && crate::book_scope::BookScopeKey::archive(logical, nav.current_raw()).as_ref()
                == Ok(&target.scope)
    }

    /// Composition defines order; the final visible set defines eligibility.
    pub(super) fn first_visible_archive_book_page(&self) -> Option<usize> {
        let eligible = |idx: usize| {
            self.visible_indices.contains(&idx)
                && matches!(self.items.get(idx), Some(GridItem::ZipImage { .. }))
        };
        match self.composed_book_layout() {
            Some(layout) => layout
                .visible_pages
                .iter()
                .map(|page| page.item_index)
                .find(|&idx| eligible(idx)),
            None => self
                .current_reader_order()
                .iter()
                .copied()
                .find(|&idx| eligible(idx)),
        }
    }

    pub(super) fn chosen_zip_list_return(&self) -> Option<crate::zip_tree::ZipListReturnPlan> {
        if self.projected_viewer_context_id() != self.viewer_context_main()
            || !self.settings.effective_auto_fullscreen_zip_pdf()
            || self.is_snapshot_active()
        {
            return None;
        }
        self.zip_nav.as_ref()?.chosen_list_return_plan()
    }

    pub(super) fn zip_list_return_stale_reason(
        &self,
        plan: &crate::zip_tree::ZipListReturnPlan,
    ) -> Option<&'static str> {
        if self.is_snapshot_active() {
            Some("snapshot active")
        } else {
            match self.zip_nav.as_ref() {
                None => Some("archive navigation missing"),
                Some(nav) if !nav.matches_list_return_plan(plan) => {
                    Some("archive tree/current level/choice changed")
                }
                Some(_) => None,
            }
        }
    }

    pub(super) fn apply_zip_list_return(&mut self, request: ZipListReturnRequest) {
        if self.projected_viewer_context_id() != self.viewer_context_main() {
            crate::logger::log("archive list return dropped: foreign context");
            return;
        }
        let (ticket, needs_close) = match request {
            ZipListReturnRequest::Live { ticket } => (ticket, true),
            ZipListReturnRequest::Terminal { ticket } => (ticket, false),
            ZipListReturnRequest::PreparedLive(_) | ZipListReturnRequest::PreparedTerminal(_) => {
                crate::logger::log("archive list return dropped: unissued request");
                return;
            }
        };
        // Reader acceptance retires this context's authority even when rows,
        // prefix and Chosen are unchanged. Consume it once, including stale plans.
        let Some(plan) = self.consume_issued_zip_list_return(&ticket) else {
            crate::logger::log("archive list return dropped: delivery lifetime ended");
            return;
        };
        if let Some(reason) = self.zip_list_return_stale_reason(&plan) {
            crate::logger::log(format!("archive list return destination dropped: {reason}"));
            if needs_close && self.fullscreen_idx.is_some() {
                self.accept_current_page_list_request();
                self.finish_main_fullscreen_list_return(FullscreenCloseDestination::CurrentList);
            }
            return;
        }
        // Live must close its owning reader on OLD rows. Terminal has already
        // completed that close and must never tear down a later viewer.
        if needs_close && self.fullscreen_idx.is_some() {
            self.finish_main_fullscreen_list_return(FullscreenCloseDestination::ChosenZipList);
        }
        let Some(nav) = self.zip_nav.as_mut() else {
            return;
        };
        if !nav.apply_list_return_plan(&plan) {
            crate::logger::log("archive list return dropped after teardown: stale choice");
            return;
        }
        self.accept_zip_level_navigation();
        self.zip_nav_show_current_level(StartupListIntent::ExplicitList);
        let selected = self.items.iter().position(|item| match item {
            GridItem::ZipDir { dir_prefix, .. } => {
                let segments = dir_prefix
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>();
                !segments.is_empty()
                    && segments.len() <= plan.left_prefix().len()
                    && segments
                        .iter()
                        .zip(plan.left_prefix())
                        .all(|(a, b)| *a == b)
            }
            _ => false,
        });
        self.move_grid_cursor(selected, GridCursorIntent::Automatic);
        self.grid_scroll.set_row_anchor(plan.rows_above());
        self.grid_scroll.set_reveal_requested(true);
        self.capture_main_list_restore_cursor();
    }
}
