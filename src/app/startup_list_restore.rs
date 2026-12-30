//! Main's last explicitly adopted restorable list. Load execution and window placement do not
//! own this record; all semantic adoptions and cursor updates pass through this reducer.

use super::*;
use crate::settings::{ListCursorHint, StartupListRestore, StartupListTarget};

#[cfg(all(test, windows))]
mod compiled_book_route_tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StartupListIntent {
    /// Hydration has not yet received the caller's semantic adoption tail.
    InternalInstall,
    /// Hydrate rows with the original target (notably ZIP prefix), while the existing
    /// source/surface adoption tail still owns acceptance of this same request.
    InternalHydration(Box<StartupListIntent>),
    ExplicitList,
    PageContinuation,
    ClassifyFolder,
    PreservePresentation,
    /// Re-enumerate an adopted physical list, retaining its logical ZIP level and cursor.
    RefreshList {
        stack_origin: crate::filename_stack_ui::StackGroupingOrigin,
        automatic_observation: bool,
        book_append_refresh: Option<super::book_append_refresh::BookAppendRefresh>,
        target: StartupListTarget,
        cursor: Option<ListCursorHint>,
        local_search: Option<Arc<LocalSearchSubmission>>,
        search_draft: Option<String>,
    },
    RestoreList {
        target: StartupListTarget,
        cursor: Option<ListCursorHint>,
        origin_page: Option<OriginPageTarget>,
    },
    /// Resume an already explicit live list without adopting a new restore record.
    ResumeList {
        target: StartupListTarget,
        cursor: Option<ListCursorHint>,
    },
    /// Same presentation/search semantics as PreservePresentation, but the
    /// accepted CurrentViewOrderRefresh owns a same-folder color-filter refresh.
    PhysicalOrderRefresh,
}

/// Ephemeral explicit selection. Never serialized into StartupListRestore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OriginPageTarget {
    pub(crate) request_id: u64,
    pub(crate) origin: crate::book_page_origin::PageOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OriginPageLanding {
    Waiting {
        target: OriginPageTarget,
        generation: u64,
        selected: Option<usize>,
        prefix: Option<Vec<String>>,
        absence_unverified: bool,
    },
    Finished {
        request_id: u64,
        generation: u64,
    },
}

/// Match against the complete enumeration, with exact spelling taking priority.
pub(super) fn origin_archive_entry(tree: &crate::zip_tree::ZipTree, name: &str) -> Option<String> {
    fn visit<'a>(
        node: &'a crate::zip_tree::ZipTreeNode,
        name: &str,
        folded: &mut Option<&'a str>,
        ambiguous: &mut bool,
    ) -> Option<&'a str> {
        for entry in &node.images {
            let candidate = entry.entry_name.as_str();
            if candidate == name {
                return Some(candidate);
            }
            if candidate.eq_ignore_ascii_case(name) {
                if folded.is_some() {
                    *ambiguous = true;
                } else {
                    *folded = Some(candidate);
                }
            }
        }
        for child in node.dirs.values() {
            if let Some(exact) = visit(child, name, folded, ambiguous) {
                return Some(exact);
            }
        }
        None
    }
    let mut folded = None;
    let mut ambiguous = false;
    let exact = visit(&tree.raw_source().root, name, &mut folded, &mut ambiguous);
    exact
        .or_else(|| if ambiguous { None } else { folded })
        .map(str::to_owned)
}

pub(super) fn origin_page_zip_nav(
    tree: Arc<crate::zip_tree::ZipTree>,
    intent: &StartupListIntent,
) -> Option<crate::zip_tree::ZipNavState> {
    let crate::book_page_origin::PageOrigin::ArchiveEntry { entry, .. } =
        &intent.origin_page()?.origin
    else {
        return None;
    };
    let found = origin_archive_entry(&tree, entry)?;
    let prefix = crate::zip_loader::entry_dir(&found);
    Some(
        crate::zip_tree::ZipNavState::restore_prefix(tree.clone(), prefix)
            .unwrap_or_else(|| crate::zip_tree::ZipNavState::new(tree)),
    )
}

impl StartupListIntent {
    pub(crate) fn origin_page(&self) -> Option<&OriginPageTarget> {
        match self.materialization_intent() {
            Self::RestoreList { origin_page, .. } => origin_page.as_ref(),
            _ => None,
        }
    }
    /// Drop only the page to select; the list to restore stays.
    pub(crate) fn clear_origin_page(&mut self) {
        match self {
            Self::RestoreList { origin_page, .. } => *origin_page = None,
            Self::InternalHydration(intent) => intent.clear_origin_page(),
            _ => {}
        }
    }
    /// Container entry owners already distinguish an explicit open/restore from a refresh.
    /// Preserve that reason across enumeration, instead of inferring it from visible paths.
    pub(crate) fn auto_aspect_reset_cause(&self) -> AutoAspectResetCause {
        match self.materialization_intent() {
            Self::ExplicitList
            | Self::RestoreList { .. }
            | Self::ClassifyFolder
            | Self::PageContinuation => AutoAspectResetCause::Navigation,
            _ => AutoAspectResetCause::Reload,
        }
    }

    /// A semantic entry may revisit the very same path (e.g. a favorite click).
    /// Refresh/resume and internal rematerialization keep the current presentation.
    pub(super) fn enters_folder_list(&self) -> bool {
        matches!(
            self.materialization_intent(),
            Self::ExplicitList
                | Self::RestoreList { .. }
                | Self::ClassifyFolder
                | Self::PageContinuation
        )
    }

    pub(super) fn replaces_deferred_startup_open(&self) -> bool {
        !matches!(
            self.materialization_intent(),
            Self::InternalInstall
                | Self::PreservePresentation
                | Self::RefreshList { .. }
                | Self::ResumeList { .. }
        )
    }

    pub(super) fn imports_sidecars(&self) -> bool {
        !matches!(
            self.materialization_intent(),
            Self::RefreshList {
                automatic_observation: true,
                ..
            }
        )
    }
    pub(super) fn book_append_refresh(
        &self,
    ) -> Option<&super::book_append_refresh::BookAppendRefresh> {
        match self.materialization_intent() {
            Self::RefreshList {
                book_append_refresh,
                ..
            } => book_append_refresh.as_ref(),
            _ => None,
        }
    }
    pub(crate) fn captures_list_departure(&self) -> bool {
        matches!(
            self,
            Self::ExplicitList | Self::RestoreList { .. } | Self::ClassifyFolder
        )
    }

    pub(crate) fn materialization_intent(&self) -> &Self {
        match self {
            Self::InternalHydration(intent) => intent.materialization_intent(),
            Self::PhysicalOrderRefresh => &Self::PreservePresentation,
            intent => intent,
        }
    }

    pub(super) fn is_physical_order_refresh(&self) -> bool {
        match self {
            Self::InternalHydration(intent) => intent.is_physical_order_refresh(),
            Self::PhysicalOrderRefresh => true,
            _ => false,
        }
    }

    pub(crate) fn folder_navigation(mode: &FolderNavMode) -> Self {
        match mode {
            FolderNavMode::Grid
            | FolderNavMode::SiblingGrid
            | FolderNavMode::ListOrder {
                fullscreen: false, ..
            } => Self::ExplicitList,
            FolderNavMode::Favsearch {
                fullscreen: false, ..
            }
            | FolderNavMode::SmartFolder {
                fullscreen: false, ..
            } => Self::ExplicitList,
            _ => Self::PageContinuation,
        }
    }
    pub(crate) fn container_open(auto_open: bool) -> Self {
        if auto_open {
            Self::ClassifyFolder
        } else {
            Self::ExplicitList
        }
    }

    pub(crate) fn for_book(self) -> Self {
        match self {
            Self::ClassifyFolder => Self::PageContinuation,
            intent => intent,
        }
    }

    pub(crate) fn for_scanned_folder(self, auto_open: bool) -> Self {
        match self {
            Self::ClassifyFolder if auto_open => Self::PageContinuation,
            Self::ClassifyFolder => Self::ExplicitList,
            intent => intent,
        }
    }
}

enum MainListRestoreEvent {
    Adopt {
        target: StartupListTarget,
        cursor: Option<ListCursorHint>,
    },
    CaptureCursor {
        target: StartupListTarget,
        cursor: Option<ListCursorHint>,
    },
}

impl App {
    pub(super) fn cancel_origin_page_landing(&mut self) {
        if !self.main_folder_history_available() {
            return;
        }
        self.origin_page_landing = None;
    }

    pub(super) fn queue_origin_page_landing(&mut self, target: OriginPageTarget) {
        if !self.main_folder_history_available() {
            return;
        }
        let seen = self
            .origin_page_landing
            .as_ref()
            .is_some_and(|landing| match landing {
                OriginPageLanding::Waiting {
                    target: old,
                    generation,
                    ..
                } => old.request_id == target.request_id && *generation == self.items_generation,
                OriginPageLanding::Finished {
                    request_id,
                    generation,
                } => *request_id == target.request_id && *generation == self.items_generation,
            });
        if !seen {
            self.origin_page_landing = Some(OriginPageLanding::Waiting {
                target,
                generation: self.items_generation,
                selected: self.selected,
                prefix: self.zip_nav.as_ref().map(|nav| nav.current().to_vec()),
                absence_unverified: false,
            });
        }
    }

    pub(super) fn mark_origin_page_unverified(&mut self) {
        if !self.main_folder_history_available() {
            return;
        }
        if let Some(OriginPageLanding::Waiting {
            absence_unverified, ..
        }) = &mut self.origin_page_landing
        {
            *absence_unverified = true;
        }
    }

    /// Check user movement before a continuation replaces indices and selection.
    pub(super) fn prepare_origin_page_row_replacement(&mut self) {
        if !self.main_folder_history_available() {
            return;
        }
        if let Some(OriginPageLanding::Waiting {
            generation,
            selected,
            prefix,
            ..
        }) = &self.origin_page_landing
            && (*generation != self.items_generation
                || *selected != self.selected
                || *prefix != self.zip_nav.as_ref().map(|nav| nav.current().to_vec())
                || self.fullscreen_idx.is_some())
        {
            self.cancel_origin_page_landing();
        }
    }

    /// Composition and warm PDF verification continue the same installed source.
    pub(super) fn carry_origin_page_projection(&mut self, previous_generation: u64) {
        if !self.main_folder_history_available() {
            return;
        }
        if let Some(OriginPageLanding::Waiting {
            generation,
            selected,
            ..
        }) = &mut self.origin_page_landing
            && *generation == previous_generation
        {
            *generation = self.items_generation;
            *selected = self.selected;
        }
    }

    /// A decision belongs to the current scope and, for installed rows, generation.
    fn origin_page_composition_pending(&self) -> bool {
        use super::book_composition_runtime::ViewerBookComposition as C;
        if self.book_composition_service.is_none() {
            return false;
        }
        let Some((scope, _)) = self.composition_scope_domain() else {
            return false;
        };
        if self.book_composition_permission.pending() {
            return true;
        }
        !match &self.book_composition {
            C::Accepted {
                scope: accepted,
                generation,
                ..
            }
            | C::Ignored {
                scope: accepted,
                generation,
                ..
            } => accepted == &scope && *generation == self.items_generation,
            C::Blocked {
                scope: accepted, ..
            } => accepted == &scope,
            C::Automatic | C::Preparing { .. } | C::Projecting { .. } => false,
        }
    }

    pub(super) fn cancel_origin_page_landing_for_intent(&mut self, intent: &StartupListIntent) {
        if !self.main_folder_history_available() {
            return;
        }
        let Some(page) = intent.origin_page() else {
            return;
        };
        self.finish_origin_page_landing(page.request_id);
    }

    pub(super) fn finish_origin_page_landing(&mut self, request_id: u64) {
        if !self.main_folder_history_available() {
            return;
        }
        let generation = self
            .origin_page_landing
            .as_ref()
            .and_then(|landing| match landing {
                OriginPageLanding::Waiting {
                    target, generation, ..
                } if target.request_id == request_id => Some(*generation),
                OriginPageLanding::Finished {
                    request_id: old,
                    generation,
                } if *old == request_id => Some(*generation),
                _ => None,
            });
        if let Some(generation) = generation {
            self.origin_page_landing = Some(OriginPageLanding::Finished {
                request_id,
                generation,
            });
        }
    }

    pub(super) fn origin_page_request_for_pdf(
        &self,
        path: &Path,
        phase: &PdfOpenPhase,
    ) -> Option<u64> {
        if !self.main_folder_history_available() {
            return None;
        }
        match phase {
            PdfOpenPhase::ColdCandidate { restore_intent, .. } => {
                restore_intent.origin_page().map(|target| target.request_id)
            }
            PdfOpenPhase::CommittedVerification { .. } => self
                .origin_page_landing
                .as_ref()
                .and_then(|landing| match landing {
                    OriginPageLanding::Waiting { target, .. }
                        if crate::folder_tree::path_eq(path, target.origin.container()) =>
                    {
                        Some(target.request_id)
                    }
                    _ => None,
                }),
        }
    }
    pub(super) fn cancel_origin_page_landing_for_pdf(&mut self, path: &Path, phase: &PdfOpenPhase) {
        if let Some(id) = self.origin_page_request_for_pdf(path, phase) {
            self.finish_origin_page_landing(id);
        }
    }

    fn origin_page_open_in_progress(&self, request_id: u64) -> bool {
        let matches = |intent: &StartupListIntent| {
            intent
                .origin_page()
                .is_some_and(|page| page.request_id == request_id)
        };
        self.archive_convert
            .as_ref()
            .is_some_and(|state| matches(&state.restore_intent))
            || self
                .epub_convert
                .as_ref()
                .is_some_and(|state| match &state.continuation {
                    crate::ui_dialogs::epub_convert::EpubOpenContinuation::Direct {
                        restore_intent,
                        ..
                    } => matches(restore_intent),
                    _ => false,
                })
            || self
                .zip_enumerate_pending
                .as_ref()
                .is_some_and(|pending| matches(&pending.presentation.restore_intent()))
            || matches!(self.top_level_grid_view.history_navigation_transition(),
                Some(HistoryNavigationTransition::Physical(request))
                    if matches(&request.restore_intent))
    }

    pub(super) fn show_missing_archive_origin(
        &mut self,
        origin: crate::book_page_origin::PageOrigin,
    ) {
        use crate::book_page_origin::PageOrigin;
        use crate::ui_dialogs::origin_missing::{
            OriginMissingKind, OriginMissingPage, OriginMissingPrompt,
        };
        let (path, page) = match origin {
            PageOrigin::ArchiveEntry { archive, entry } => {
                (archive, OriginMissingPage::ArchiveEntry(entry))
            }
            PageOrigin::DocumentPage { document, page } => {
                (document, OriginMissingPage::DocumentPage(page))
            }
            PageOrigin::File(_) => return,
        };
        self.origin_missing_prompt = Some(Box::new(OriginMissingPrompt {
            kind: OriginMissingKind::ArchivePage,
            path,
            page: Some(page),
            parent_exists: true,
        }));
    }

    pub(super) fn poll_origin_page_landing(&mut self, ctx: &egui::Context) {
        if !self.main_folder_history_available() {
            return;
        }
        use crate::book_page_origin::PageOrigin;
        let Some(OriginPageLanding::Waiting {
            target,
            generation,
            selected,
            prefix,
            absence_unverified,
        }) = self.origin_page_landing.clone()
        else {
            return;
        };
        if generation != self.items_generation
            || selected != self.selected
            || prefix != self.zip_nav.as_ref().map(|nav| nav.current().to_vec())
            || self.fullscreen_idx.is_some()
        {
            self.origin_page_landing = None;
            return;
        }
        if self.archive_convert.as_ref().is_some_and(|state| {
            state.restore_intent.origin_page().is_some_and(|page| page.request_id == target.request_id) && matches!(
                state.phase,
                crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Error { .. }
            )
        }) || self.epub_convert.as_ref().is_some_and(|state| {
            matches!(&state.continuation, crate::ui_dialogs::epub_convert::EpubOpenContinuation::Direct { restore_intent, .. } if restore_intent.origin_page().is_some_and(|page| page.request_id == target.request_id)) && matches!(
                state.phase,
                crate::ui_dialogs::epub_convert::EpubConvertPhase::Error(_)
                    | crate::ui_dialogs::epub_convert::EpubConvertPhase::SaveError(_)
                    | crate::ui_dialogs::epub_convert::EpubConvertPhase::Stale
            )
        }) {
            self.finish_origin_page_landing(target.request_id);
            return;
        }
        if self.origin_page_open_in_progress(target.request_id)
            || self
                .pdf_enumerate_pending
                .as_deref()
                .is_some_and(|pending| match &pending.5 {
                    PdfOpenPhase::ColdCandidate { restore_intent, .. } => restore_intent
                        .origin_page()
                        .is_some_and(|page| page.request_id == target.request_id),
                    PdfOpenPhase::CommittedVerification { .. } => {
                        crate::folder_tree::path_eq(&pending.0, target.origin.container())
                    }
                })
            || self.origin_page_composition_pending()
        {
            return;
        }
        self.origin_page_landing = Some(OriginPageLanding::Finished {
            request_id: target.request_id,
            generation,
        });
        // Warm PDF verification can end at a password/error dialog without a final page list.
        if self
            .pdf_password_request
            .as_ref()
            .is_some_and(|request| match &request.owner {
                PdfPasswordRequestOwner::Legacy(intent) => intent
                    .origin_page()
                    .is_some_and(|page| page.request_id == target.request_id),
                PdfPasswordRequestOwner::Direct(call) => call
                    .restore_intent
                    .origin_page()
                    .is_some_and(|page| page.request_id == target.request_id),
                PdfPasswordRequestOwner::StagedHistory(_) => false,
            })
        {
            return;
        }
        let canonical = match &target.origin {
            PageOrigin::ArchiveEntry { entry, .. } => self
                .zip_nav
                .as_ref()
                .and_then(|nav| origin_archive_entry(&nav.tree, entry)),
            _ => None,
        };
        let selected = self
            .items
            .iter()
            .position(|item| match (&target.origin, item) {
                (PageOrigin::ArchiveEntry { .. }, GridItem::ZipImage { entry_name, .. }) => {
                    canonical.as_ref() == Some(entry_name)
                }
                (PageOrigin::DocumentPage { page, .. }, GridItem::PdfPage { page_num, .. }) => {
                    page == page_num
                }
                _ => false,
            });
        if let Some(index) = selected {
            self.select_item_after_load(index);
            ctx.request_repaint();
            return;
        }
        let (path, identity) = match &target.origin {
            PageOrigin::ArchiveEntry { archive, entry } => (
                archive.clone(),
                crate::book_bookmarks::PageIdentity::ArchiveEntry(
                    canonical.clone().unwrap_or_else(|| entry.clone()),
                ),
            ),
            PageOrigin::DocumentPage { document, page } => (
                document.clone(),
                crate::book_bookmarks::PageIdentity::PdfPage(*page),
            ),
            PageOrigin::File(_) => return,
        };
        let bookmark = crate::book_bookmarks::BookBookmark {
            id: 0,
            container_key: String::new(),
            container_path: path,
            container_kind: if matches!(
                target.origin,
                crate::book_page_origin::PageOrigin::DocumentPage { .. }
            ) {
                crate::book_bookmarks::BookContainerKind::Pdf
            } else {
                crate::book_bookmarks::BookContainerKind::Zip
            },
            page_identity: identity,
            page_index_hint: 0,
            created_at_ms: 0,
            title: None,
        };
        if self.composition_hides_bookmark(&bookmark) {
            self.show_feedback_warning("このページは本の構成で非表示になっています".into());
        } else if canonical.is_some()
            || absence_unverified
            || matches!(
                (&target.origin, self.composition_source()),
                (PageOrigin::DocumentPage { page, .. }, super::book_composition_runtime::BookCompositionSource::Document { count, .. }) if *page < count
            )
        {
            self.show_feedback_warning("移動先の項目が見つかりませんでした".into());
        } else {
            self.show_missing_archive_origin(target.origin);
        }
        ctx.request_repaint();
    }

    /// Replace only the return refresh's cursor; preserve its scope and search state.
    pub(crate) fn captured_book_resume_refresh_intent(
        &self,
        key: &crate::book_resume_key::BookResumeKey,
        position: &crate::book_resume_db::ReadingPosition,
    ) -> Option<StartupListIntent> {
        if !matches!(
            self.restorable_current_main_list(),
            Some(StartupListTarget::PhysicalList { .. })
        ) {
            return None;
        }
        let ResolvedBookResume::Page(index) = self.resolve_captured_book_resume(key, position)
        else {
            return None;
        };
        let mut intent = self.current_list_refresh_intent();
        if let StartupListIntent::RefreshList { cursor, .. } = &mut intent {
            *cursor = Some(ListCursorHint {
                name: self.items.get(index)?.name().into_owned(),
                rows_above: None,
            });
        }
        Some(intent)
    }

    pub(super) fn capture_refresh_search(
        &self,
        mut intent: StartupListIntent,
    ) -> StartupListIntent {
        if let StartupListIntent::RefreshList {
            local_search,
            search_draft,
            ..
        } = &mut intent
        {
            *local_search = self.submitted_local_search();
            *search_draft = self.show_search_bar.then(|| self.search_query.clone());
        }
        intent
    }

    pub(super) fn current_list_refresh_intent(&self) -> StartupListIntent {
        let physical_target = self.current_physical_refresh_target();
        let cursor = physical_target
            .as_ref()
            .and_then(|target| self.current_main_list_cursor(target));
        let target = physical_target.unwrap_or_else(|| StartupListTarget::PhysicalList {
            logical_path: self
                .archive_source_override
                .clone()
                .or_else(|| self.current_folder.clone())
                .unwrap_or_default(),
            zip_prefix: None,
        });
        StartupListIntent::RefreshList {
            stack_origin: crate::filename_stack_ui::StackGroupingOrigin::ListingRefresh,
            automatic_observation: false,
            book_append_refresh: None,
            target,
            cursor,
            local_search: self.submitted_local_search(),
            search_draft: self.show_search_bar.then(|| self.search_query.clone()),
        }
    }

    /// Current physical source for an accepted refresh, independently of whether this
    /// presentation may update Main's startup record (notably a snapshot's folder child).
    fn current_physical_refresh_target(&self) -> Option<StartupListTarget> {
        let backing = self.current_folder.as_ref()?;
        let logical_path = self.effective_folder()?;
        if is_synthetic_view_path(&logical_path) {
            return None;
        }
        let zip_prefix = if let Some(nav) = self.zip_nav.as_ref() {
            if !crate::folder_tree::path_eq(backing, &nav.tree.zip_path) {
                return None;
            }
            Some(zip_prefix_string(nav.current()))
        } else {
            None
        };
        Some(StartupListTarget::PhysicalList {
            logical_path,
            zip_prefix,
        })
    }

    /// Hydration consumes refresh restoration in its existing selection-priority pass.
    /// The adoption tail must not replay this lower-priority cursor afterwards.
    pub(super) fn take_hydration_refresh_cursor(
        &self,
        intent: &mut StartupListIntent,
    ) -> Option<ListCursorHint> {
        let StartupListIntent::RefreshList { target, cursor, .. } = intent else {
            return None;
        };
        let cursor = cursor.take()?;
        self.current_physical_refresh_target()
            .filter(|actual| same_list_target(target, actual))
            .map(|_| cursor)
    }

    #[cfg(test)]
    pub(crate) fn open_previous_startup_list(&mut self) {
        let mut settings = (*self.settings).clone();
        settings.startup_folder_mode = crate::settings::StartupFolderMode::Previous;
        self.start_default_startup_input(settings);
    }

    fn restorable_current_main_list(&self) -> Option<StartupListTarget> {
        use top_level_grid_view::{
            CollectionGridPosition, SmartFolderPosition, TopLevelGridSurface,
        };
        if !self.main_folder_history_available() {
            return None;
        }
        if self.is_snapshot_active()
            || self.sidecar_restore_list_adoption_blocked()
            || (self.zip_enumerate_pending.is_some() && self.zip_nav.is_none())
        {
            return None;
        }
        if self.items_are_drive_list {
            return matches!(
                self.top_level_grid_view.surface(),
                TopLevelGridSurface::DriveList
            )
            .then_some(StartupListTarget::DriveList);
        }
        if self.items_are_global_search_view
            || self.items_are_tag_view
            || self.items_are_reading_history_view
            || self.items_are_bookmark_view
            || self.items_are_rating_view
            || self.items_are_subfolder_expansion_view
            || self.items_are_smart_folder_view
        {
            return None;
        }
        let logical_path = self.effective_folder()?;
        if is_synthetic_view_path(&logical_path) {
            return None;
        }
        let position_matches = match self.top_level_grid_view.surface() {
            TopLevelGridSurface::Folder => true,
            TopLevelGridSurface::SmartFolder(state) => match &state.position {
                SmartFolderPosition::Root => false,
                SmartFolderPosition::Container { current, .. }
                | SmartFolderPosition::Scoped { current, .. } => {
                    crate::folder_tree::path_eq(current, &logical_path)
                }
            },
            TopLevelGridSurface::Collection(_) => self
                .top_level_grid_view
                .collection_session()
                .is_some_and(|session| match &session.position {
                    CollectionGridPosition::Root => false,
                    CollectionGridPosition::PhysicalSource { .. } => {
                        matches!(
                            session.load,
                            top_level_grid_view::CollectionGridLoadState::Deleted { .. }
                        ) || self
                            .collection_grid_physical_reload_owner(&logical_path)
                            .is_some_and(|owner| {
                                self.collection_grid_physical_load_owner_is_current(
                                    &owner,
                                    &logical_path,
                                )
                            })
                    }
                }),
            TopLevelGridSurface::Search(top_level_grid_view::TopLevelSearchView::Global) => {
                self.global_search.drill.as_ref().is_some_and(|drill| {
                    crate::folder_tree::path_eq(&drill.current_path, &logical_path)
                })
            }
            TopLevelGridSurface::Search(top_level_grid_view::TopLevelSearchView::Favorite) => self
                .favsearch
                .nav_stack
                .last()
                .is_some_and(|path| crate::folder_tree::path_eq(path, &logical_path)),
            TopLevelGridSurface::Search(top_level_grid_view::TopLevelSearchView::Tag) => self
                .tag_view
                .nav_stack
                .last()
                .is_some_and(|path| crate::folder_tree::path_eq(path, &logical_path)),
            _ => false,
        };
        if !position_matches {
            return None;
        }
        let zip_prefix = if let Some(nav) = self.zip_nav.as_ref() {
            if self
                .current_folder
                .as_ref()
                .is_none_or(|path| !crate::folder_tree::path_eq(path, &nav.tree.zip_path))
            {
                return None;
            }
            Some(zip_prefix_string(nav.current()))
        } else {
            None
        };
        Some(StartupListTarget::PhysicalList {
            logical_path,
            zip_prefix,
        })
    }

    fn current_main_list_cursor(&self, target: &StartupListTarget) -> Option<ListCursorHint> {
        if matches!(target, StartupListTarget::DriveList) {
            return None;
        }
        let selected = self.selected?;
        let name = self.items.get(selected)?.name().to_string();
        (!name.is_empty()).then(|| ListCursorHint {
            name,
            rows_above: Some(
                self.grid_scroll
                    .row_anchor()
                    .unwrap_or_else(|| self.selected_rows_below_view_top(selected)),
            ),
        })
    }

    fn commit_main_list_restore(&mut self, event: MainListRestoreEvent) {
        match event {
            MainListRestoreEvent::Adopt { target, cursor } => {
                self.settings.startup_list_restore =
                    Some(StartupListRestore::V1 { target, cursor });
            }
            MainListRestoreEvent::CaptureCursor { target, cursor } => {
                if let Some(StartupListRestore::V1 {
                    target: saved,
                    cursor: saved_cursor,
                }) = self.settings.startup_list_restore.as_mut()
                    && same_list_target(saved, &target)
                {
                    *saved_cursor = cursor;
                }
            }
        }
    }

    pub(crate) fn capture_main_list_restore_cursor(&mut self) {
        // A linked window can paint main's grid while its logical presentation is still a page.
        if self
            .fs_holdover_tex
            .as_deref()
            .and_then(FsHoldover::navigation_sequence)
            .is_some()
            || self.fs_nav_locked_gen.is_some()
            || self.fullscreen_idx.is_some()
            || self.stack_showing_flat
            || self.sidecar_restore_active()
        {
            return;
        }
        if let Some(target) = self.restorable_current_main_list() {
            let cursor = self.current_main_list_cursor(&target);
            self.commit_main_list_restore(MainListRestoreEvent::CaptureCursor { target, cursor });
        }
    }

    /// Called only after an input caller has accepted showing the already adopted page list.
    /// The record intentionally survives quitting before a deferred TerminalClose finishes.
    pub(super) fn accept_current_page_list_request(&mut self) {
        if self.fullscreen_idx.is_none() {
            return;
        }
        let Some(target) = self.restorable_current_main_list() else {
            return;
        };
        // Fullscreen's selected row may still be the original grid click. Derive precisely
        // the anchor used by close, without changing selection before that existing teardown.
        // Filename-stack close materializes aggregate rows later; flat names are not hints.
        let cursor = if self.stack_showing_flat {
            None
        } else {
            self.page_edit_navigation_anchor_idx()
                .or(self.fullscreen_idx)
                .filter(|&idx| self.items.get(idx).is_some())
                .and_then(|idx| {
                    let visible = &self.visible_indices;
                    if visible.binary_search(&idx).is_ok() {
                        Some(idx)
                    } else {
                        let pos = visible.partition_point(|&i| i < idx);
                        pos.checked_sub(1)
                            .map(|p| visible[p])
                            .or_else(|| visible.get(pos).copied())
                    }
                })
                .map(|idx| ListCursorHint {
                    name: self.items[idx].name().to_string(),
                    rows_above: None,
                })
        };
        self.commit_main_list_restore(MainListRestoreEvent::Adopt { target, cursor });
        self.settings.save();
    }

    pub(crate) fn close_fullscreen_to_page_list(&mut self) {
        let _ = self.try_close_fullscreen_to_page_list();
    }

    /// Preserve page-list preparation and report the close owner's acceptance.
    #[must_use]
    pub(crate) fn try_close_fullscreen_to_page_list(&mut self) -> bool {
        self.cancel_main_fullscreen_close_return_scan();
        self.accept_current_page_list_request();
        self.try_close_fullscreen()
    }

    /// Tray's existing media/session gate calls this only for main still fullscreen.
    /// Automatic closing must not expose a book list that was never explicitly opened.
    pub(crate) fn close_main_still_fullscreen_for_tray(&mut self) {
        let parent_restore = self
            .current_folder
            .as_deref()
            .filter(|path| {
                // Classify the adopted pages, not the preference used for future opens.
                self.current_physical_source_kind().is_container(path)
                    || self.items_are_image_only_folder_pages()
            })
            .and_then(|_| self.restorable_current_main_list())
            .and_then(|current| {
                let StartupListTarget::PhysicalList { logical_path, .. } = current else {
                    return None;
                };
                let parent = logical_path.parent()?;
                let StartupListRestore::V1 { target, cursor } =
                    self.settings.startup_list_restore.as_ref()?;
                let StartupListTarget::PhysicalList {
                    logical_path: saved_path,
                    zip_prefix: None,
                } = target
                else {
                    return None;
                };
                crate::folder_tree::path_eq(parent, saved_path)
                    .then(|| (target.clone(), cursor.clone()))
            });
        if let Some((target, cursor)) = parent_restore
            && let Some(crate::ui_main::AddressBarNav::Direct(path, _)) =
                self.resolve_return_to_parent_nav()
            && same_list_target(
                &target,
                &StartupListTarget::PhysicalList {
                    logical_path: path.clone(),
                    zip_prefix: None,
                },
            )
        {
            self.finish_fullscreen_navigation_for_true_close();
            let _ = self.load_folder_or_convert_archive_with_auto_fullscreen_owned_at_scan_route(
                path,
                false,
                OpenRequestOwner::Navigation,
                StartupListIntent::ResumeList { target, cursor },
                DirectoryScanRoute::UiThread(UiThreadScanReason::TrayClose),
            );
            self.clear_pending_folder_nav_steps();
            return;
        }
        self.close_fullscreen();
    }

    pub(super) fn finish_refresh_search(&mut self, intent: &StartupListIntent) {
        // PDF page search remains outside the released Ctrl+F scope.
        if self.grid_is_pdf_pages() {
            return;
        }
        if let StartupListIntent::RefreshList {
            local_search,
            search_draft,
            ..
        } = intent
        {
            if let Some(draft) = search_draft {
                self.show_search_bar = true;
                self.search_query = draft.clone();
            }
            if let Some(submitted) = local_search {
                let ctx = self.edit_preview_repaint_ctx.clone().unwrap_or_default();
                if self.folder_manual_order_applied() {
                    self.execute_submitted_local_search_with_cursor(
                        &ctx,
                        submitted.clone(),
                        LocalSearchCursorPolicy::Retain,
                    );
                } else {
                    self.execute_submitted_local_search(&ctx, submitted.clone());
                }
            }
        }
    }

    pub(crate) fn finish_main_list_open(&mut self, intent: StartupListIntent) {
        if matches!(
            intent,
            StartupListIntent::InternalInstall | StartupListIntent::InternalHydration(_)
        ) || !self.main_folder_history_available()
        {
            return;
        }
        if self.defer_startup_list_adoption(&intent) {
            return;
        }
        if let Some(page) = intent.origin_page() {
            self.queue_origin_page_landing(page.clone());
        }
        let Some(target) = self.restorable_current_main_list() else {
            return;
        };
        if let StartupListIntent::ResumeList {
            target: requested,
            cursor,
        }
        | StartupListIntent::RefreshList {
            target: requested,
            cursor,
            ..
        } = &intent
            && same_list_target(requested, &target)
            && let Some(cursor) = cursor
        {
            self.select_after_load = Some(cursor.name.clone().into());
            self.grid_scroll.set_row_anchor(cursor.rows_above);
            self.try_select_after_load();
        }
        if !matches!(
            intent,
            StartupListIntent::ExplicitList | StartupListIntent::RestoreList { .. }
        ) {
            // Refreshes retain the explicit startup target; cursor capture belongs to
            // the existing same-target departure/exit boundary, as for PreservePresentation.
            self.settings.save();
            return;
        }
        if let StartupListIntent::RestoreList {
            target: requested,
            cursor,
            ..
        } = intent
            && restore_cursor_matches(&requested, &target)
            && self.settings.restore_last_cursor
            && let Some(cursor) = cursor
        {
            self.select_after_load = Some(cursor.name.into());
            self.grid_scroll.set_row_anchor(cursor.rows_above);
            self.try_select_after_load();
        }
        let cursor = self.current_main_list_cursor(&target);
        self.commit_main_list_restore(MainListRestoreEvent::Adopt { target, cursor });
        self.settings.save();
    }
}

pub(super) fn zip_prefix_string(prefix: &[String]) -> String {
    if prefix.is_empty() {
        String::new()
    } else {
        format!("{}/", prefix.join("/"))
    }
}

fn same_list_target(left: &StartupListTarget, right: &StartupListTarget) -> bool {
    match (left, right) {
        (
            StartupListTarget::PhysicalList {
                logical_path: a,
                zip_prefix: ap,
            },
            StartupListTarget::PhysicalList {
                logical_path: b,
                zip_prefix: bp,
            },
        ) => crate::folder_tree::path_eq(a, b) && ap == bp,
        _ => left == right,
    }
}

fn restore_cursor_matches(requested: &StartupListTarget, actual: &StartupListTarget) -> bool {
    match (requested, actual) {
        // Prefix-less released book data denotes its initial (possibly collapsed) root.
        (
            StartupListTarget::PhysicalList {
                logical_path: a,
                zip_prefix: None,
            },
            StartupListTarget::PhysicalList {
                logical_path: b, ..
            },
        ) => crate::folder_tree::path_eq(a, b),
        _ => same_list_target(requested, actual),
    }
}

#[cfg(test)]
mod origin1345_tests {
    use super::*;

    fn tree(names: &[&str]) -> Arc<crate::zip_tree::ZipTree> {
        Arc::new(crate::zip_tree::ZipTree::build(
            "C:/source.zip".into(),
            names
                .iter()
                .map(|name| crate::zip_loader::ZipImageEntry {
                    entry_name: (*name).into(),
                    uncompressed_size: 1,
                    mtime: 0,
                    container_ancestry: Vec::new(),
                })
                .collect(),
        ))
    }
    fn target(id: u64, entry: &str) -> OriginPageTarget {
        OriginPageTarget {
            request_id: id,
            origin: crate::book_page_origin::PageOrigin::ArchiveEntry {
                archive: "C:/source.zip".into(),
                entry: entry.into(),
            },
        }
    }
    fn intent(page: OriginPageTarget) -> StartupListIntent {
        StartupListIntent::RestoreList {
            target: StartupListTarget::PhysicalList {
                logical_path: "C:/source.zip".into(),
                zip_prefix: None,
            },
            cursor: None,
            origin_page: Some(page),
        }
    }
    #[test]
    fn origin1345_archive_match_exact_before_unique_case_insensitive() {
        let tree = tree(&["a/A.jpg", "a/a.jpg", "b/Page.jpg"]);
        assert_eq!(
            origin_archive_entry(&tree, "a/A.jpg").as_deref(),
            Some("a/A.jpg")
        );
        assert_eq!(origin_archive_entry(&tree, "A/A.JPG"), None);
        assert_eq!(
            origin_archive_entry(&tree, "B/PAGE.JPG").as_deref(),
            Some("b/Page.jpg")
        );
        assert_eq!(origin_archive_entry(&tree, "missing.jpg"), None);
    }
    #[test]
    fn origin1345_archive_nested_prefix_uses_matched_spelling_and_parent_stack() {
        let tree = tree(&[
            "cover.jpg",
            "chapter/index.jpg",
            "chapter/inner.zip/Page.jpg",
        ]);
        let mut nav =
            origin_page_zip_nav(tree, &intent(target(1, "CHAPTER/INNER.ZIP/PAGE.JPG"))).unwrap();
        assert_eq!(
            nav.current(),
            &["chapter".to_string(), "inner.zip".to_string()]
        );
        assert!(nav.back());
        assert_eq!(nav.current(), &["chapter".to_string()]);
    }
    #[test]
    fn origin1345_page_target_survives_internal_hydration_and_for_book() {
        let page = target(42, "p.jpg");
        let restore =
            StartupListIntent::InternalHydration(Box::new(intent(page.clone()))).for_book();
        assert_eq!(restore.origin_page(), Some(&page));
        assert_eq!(StartupListIntent::ExplicitList.origin_page(), None);
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_landing_duplicate_finish_cancel_and_projection_generation() {
        let mut app = setup_app_for_test();
        let page = target(7, "page.jpg");
        app.queue_origin_page_landing(page.clone());
        let old = app.items_generation;
        app.items_generation += 1;
        app.carry_origin_page_projection(old);
        assert!(
            matches!(app.origin_page_landing, Some(OriginPageLanding::Waiting {generation, ..}) if generation==app.items_generation)
        );
        app.origin_page_landing = Some(OriginPageLanding::Finished {
            request_id: 7,
            generation: app.items_generation,
        });
        app.queue_origin_page_landing(page.clone());
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Finished { .. })
        ));
        app.items_generation += 1;
        app.queue_origin_page_landing(page);
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Waiting { .. })
        ));
        app.cancel_origin_page_landing();
        assert!(app.origin_page_landing.is_none());
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_landing_user_selection_and_level_change_cancel_without_notice() {
        for level_change in [false, true] {
            let mut app = setup_app_for_test();
            app.queue_origin_page_landing(target(8, "page.jpg"));
            if level_change {
                app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree(&["page.jpg"])));
            } else {
                app.selected = Some(123);
            }
            app.poll_origin_page_landing(&egui::Context::default());
            assert!(app.origin_page_landing.is_none());
            assert!(app.origin_missing_prompt.is_none());
        }
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_zip_landing_selects_once_and_missing_page_shows_shared_dialog() {
        for missing in [false, true] {
            let mut app = setup_app_for_test();
            app.book_composition_service = None;
            app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree(&["a.jpg", "b.jpg"])));
            app.items = ["a.jpg", "b.jpg"]
                .into_iter()
                .map(|name| GridItem::ZipImage {
                    zip_path: "C:/source.zip".into(),
                    entry_name: name.into(),
                })
                .collect();
            app.visible_indices = vec![0, 1];
            app.selected = None;
            app.settings.restore_last_cursor = false;
            app.queue_origin_page_landing(target(9, if missing { "gone.jpg" } else { "B.JPG" }));
            app.poll_origin_page_landing(&egui::Context::default());
            if missing {
                assert!(matches!(
                    app.origin_missing_prompt.as_deref(),
                    Some(crate::ui_dialogs::origin_missing::OriginMissingPrompt {
                        kind: crate::ui_dialogs::origin_missing::OriginMissingKind::ArchivePage,
                        ..
                    })
                ));
                app.origin_missing_prompt = None;
            } else {
                assert_eq!(app.selected, Some(1));
                app.selected = Some(0);
            }
            app.poll_origin_page_landing(&egui::Context::default());
            assert!(app.origin_missing_prompt.is_none());
            if !missing {
                assert_eq!(app.selected, Some(0));
            }
        }
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_raw_present_but_filtered_and_unconverted_absence_do_not_show_dialog() {
        for unverified in [false, true] {
            let mut app = setup_app_for_test();
            app.book_composition_service = None;
            app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree(&["page.jpg"])));
            app.items.clear();
            app.selected = None;
            app.queue_origin_page_landing(target(
                10,
                if unverified {
                    "inner.rar/page.jpg"
                } else {
                    "page.jpg"
                },
            ));
            if unverified {
                app.mark_origin_page_unverified();
            }
            app.poll_origin_page_landing(&egui::Context::default());
            assert!(app.origin_missing_prompt.is_none());
            assert!(app.fs_feedback_toast.is_some());
        }
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_document_landing_selects_number_or_reports_missing_page() {
        for page in [1, 5] {
            let mut app = setup_app_for_test();
            app.book_composition_service = None;
            app.items = (0..3)
                .map(|page_num| GridItem::PdfPage {
                    pdf_path: "C:/source.pdf".into(),
                    page_num,
                    content_type: None,
                })
                .collect();
            app.visible_indices = vec![0, 1, 2];
            app.selected = None;
            app.queue_origin_page_landing(OriginPageTarget {
                request_id: 11,
                origin: crate::book_page_origin::PageOrigin::DocumentPage {
                    document: "C:/source.pdf".into(),
                    page,
                },
            });
            app.poll_origin_page_landing(&egui::Context::default());
            if page == 1 {
                assert_eq!(app.selected, Some(1));
                assert!(app.origin_missing_prompt.is_none());
            } else {
                assert!(matches!(
                    app.origin_missing_prompt
                        .as_deref()
                        .and_then(|prompt| prompt.page.as_ref()),
                    Some(crate::ui_dialogs::origin_missing::OriginMissingPage::DocumentPage(5))
                ));
            }
        }
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_warm_pdf_waits_for_real_enumeration_and_rebuilt_count_before_selecting_once() {
        for actual_count in [2, 4] {
            let mut app = setup_app_for_test();
            let folder = app.tmp.path().join("origin1345-warm-pdf");
            std::fs::create_dir(&folder).unwrap();
            let pdf = folder.join("book.pdf");
            std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
            let stamp = std::fs::metadata(&pdf).unwrap();
            app.get_or_open_catalog(&folder)
                .unwrap()
                .set_pdf_meta(
                    "book.pdf",
                    crate::ui_helpers::mtime_secs(&stamp),
                    stamp.len() as i64,
                    2,
                    false,
                )
                .unwrap();
            let _ = app.load_folder_or_convert_archive_with_auto_fullscreen(pdf.clone(), false);
            app.finish_page_identity_preparation_for_test();
            assert!(matches!(
                app.pdf_enumerate_pending
                    .as_deref()
                    .map(|pending| &pending.5),
                Some(PdfOpenPhase::CommittedVerification {
                    placeholder_count: 2
                })
            ));
            app.book_composition_service = None;
            let page = actual_count - 1;
            app.selected = Some(0);
            app.queue_origin_page_landing(OriginPageTarget {
                request_id: 1345,
                origin: crate::book_page_origin::PageOrigin::DocumentPage {
                    document: pdf.clone(),
                    page,
                },
            });
            let initial_generation = app.items_generation;
            app.poll_origin_page_landing(&egui::Context::default());
            assert_eq!(app.selected, Some(0));
            assert!(matches!(
                app.origin_page_landing,
                Some(OriginPageLanding::Waiting { .. })
            ));
            app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
                crate::pdf_loader::completed_enumerate_result_handle(
                    &pdf,
                    Ok(crate::pdf_loader::PdfEnumerateResult {
                        pages: (0..actual_count)
                            .map(|page_num| crate::pdf_loader::PdfPageEntry {
                                page_num,
                                mtime: crate::ui_helpers::mtime_secs(&stamp),
                                file_size: stamp.len(),
                            })
                            .collect(),
                        direction: None,
                        stamp: None,
                    }),
                );
            app.poll_pdf_enumerate();
            app.finish_page_identity_preparation_for_test();
            assert!(app.pdf_enumerate_pending.is_none());
            assert_eq!(app.items.len(), actual_count as usize);
            assert_eq!(
                app.items_generation != initial_generation,
                actual_count != 2
            );
            app.poll_origin_page_landing(&egui::Context::default());
            assert!(
                matches!(app.selected.and_then(|index|app.items.get(index)),Some(GridItem::PdfPage{page_num,..}) if *page_num==page)
            );
            app.selected = Some(0);
            app.poll_origin_page_landing(&egui::Context::default());
            assert_eq!(app.selected, Some(0));
            assert!(app.origin_missing_prompt.is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn origin1345_conversion_owner_waits_and_user_navigation_cancels_landing() {
        let mut app = setup_app_for_test();
        app.book_composition_service = None;
        let page = target(1345, "inner.rar/page.jpg");
        app.queue_origin_page_landing(page.clone());
        app.mark_origin_page_unverified();
        app.origin1345_install_pending_conversion_for_test(intent(page));
        app.poll_origin_page_landing(&egui::Context::default());
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Waiting { .. })
        ));
        assert!(app.origin_missing_prompt.is_none());
        assert!(app.cancel_archive_convert_for_navigation("origin1345_test_navigation"));
        app.retire_replaced_main_list_requests(None);
        app.poll_origin_page_landing(&egui::Context::default());
        assert!(app.origin_page_landing.is_none());
        assert!(app.origin_missing_prompt.is_none());
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_landing_terminal_repaints_without_new_input() {
        for result in 0..3 {
            let mut app = setup_app_for_test();
            app.book_composition_service = None;
            app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree(&[
                "first.jpg",
                "page.jpg",
            ])));
            app.items = if result == 0 {
                ["first.jpg", "page.jpg"]
                    .into_iter()
                    .map(|entry_name| GridItem::ZipImage {
                        zip_path: "C:/source.zip".into(),
                        entry_name: entry_name.into(),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            app.visible_indices = (0..app.items.len()).collect();
            app.selected = None;
            app.queue_origin_page_landing(target(
                1345,
                if result == 2 {
                    "absent.jpg"
                } else {
                    "page.jpg"
                },
            ));
            let ctx = egui::Context::default();
            for _ in 0..4 {
                ctx.run_pass(egui::RawInput::default(), |_| {})
                    .drop_without_applying_deltas();
            }
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                assert!(!ctx.has_requested_repaint());
                app.poll_origin_page_landing(ctx);
                assert!(ctx.has_requested_repaint());
            })
            .drop_without_applying_deltas();
            match result {
                0 => assert_eq!(app.selected, Some(1)),
                1 => assert!(app.fs_feedback_toast.is_some()),
                _ => assert!(app.origin_missing_prompt.is_some()),
            }
        }
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_mounted_sibling_cannot_mutate_main_landing() {
        let mut app = setup_app_for_test();
        let page = target(1345, "main.jpg");
        app.queue_origin_page_landing(page.clone());
        app.mark_origin_page_unverified();
        let before = app.origin_page_landing.clone();
        let child = app.build_window_context_for_test(134599, |_| {});
        app.with_viewer_context(child, |owner| {
            assert!(!owner.main_folder_history_available());
            owner.queue_origin_page_landing(target(99, "child.jpg"));
            owner.mark_origin_page_unverified();
            owner.prepare_origin_page_row_replacement();
            owner.carry_origin_page_projection(owner.items_generation);
            owner.cancel_origin_page_landing_for_intent(&intent(page.clone()));
            owner.cancel_origin_page_landing_for_pdf(
                Path::new("C:/child.pdf"),
                &PdfOpenPhase::CommittedVerification {
                    placeholder_count: 1,
                },
            );
            owner.cancel_origin_page_landing();
            owner.poll_origin_page_landing(&egui::Context::default());
            assert_eq!(owner.origin_page_landing, before);
        })
        .unwrap();
        assert_eq!(app.origin_page_landing, before);
    }
    #[cfg(windows)]
    #[test]
    fn origin1345_failed_request_does_not_requeue_on_duplicate_finish() {
        let mut app = setup_app_for_test();
        let page = target(1345, "main.jpg");
        let request = intent(page.clone());
        app.queue_origin_page_landing(page.clone());
        app.mark_origin_page_unverified();
        app.cancel_origin_page_landing_for_intent(&request);
        app.finish_main_list_open(request);
        app.queue_origin_page_landing(page);
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Finished {
                request_id: 1345,
                ..
            })
        ));
    }

    #[cfg(windows)]
    #[test]
    fn origin1345_unrelated_converter_error_and_pdf_password_do_not_finish_request() {
        let mut app = setup_app_for_test();
        app.book_composition_service = None;
        let page = target(1345, "main.jpg");
        app.queue_origin_page_landing(page);
        app.origin1345_install_pending_conversion_for_test(intent(target(999, "other.jpg")));
        app.archive_convert.as_mut().unwrap().phase =
            crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Error {
                message: "other request".into(),
            };
        app.pdf_password_request = Some(PdfPasswordRequest::legacy("C:/other.pdf".into()));
        app.poll_origin_page_landing(&egui::Context::default());
        assert!(matches!(
            app.origin_page_landing,
            Some(OriginPageLanding::Finished { .. })
        ));
        assert!(app.origin_missing_prompt.is_some());
    }
}
