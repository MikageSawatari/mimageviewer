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

impl StartupListIntent {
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
