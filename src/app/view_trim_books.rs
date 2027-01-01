//! App-wide book rows, shared by all viewer contexts. Ordinary books retain
//! their context-local settings; extracted lists resolve the source per page.
use super::App;
use crate::grid_item::GridItem;
use crate::page_edit_write_epoch::{VIEW_TRIM_BOOK_WRITES, WriteStamp};
use crate::spread_db::SpreadContainerKey;
use crate::view_trim::{ViewTrimBookPreference, ViewTrimBookState};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum PendingViewTrimSave {
    #[default]
    None,
    PagesOnly,
    Book {
        key: SpreadContainerKey,
        normalized_exact: String,
        state: ViewTrimBookState,
    },
}
impl PendingViewTrimSave {
    pub(crate) fn is_pending(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub(crate) fn book(key: SpreadContainerKey, state: ViewTrimBookState) -> Self {
        let normalized_exact = crate::path_key::normalize(&key.exact);
        Self::Book {
            key,
            normalized_exact,
            state,
        }
    }
}

pub(crate) type ViewTrimBookRows = HashMap<String, ViewTrimBookState>;
struct PendingBookRead {
    stamp: WriteStamp,
    receiver: mpsc::Receiver<Result<ViewTrimBookRows, String>>,
    saved: HashSet<String>,
}
struct NormalizedZipBookKey {
    exact: String,
    fallback: Option<String>,
}
#[derive(Default)]
pub(crate) struct ViewTrimBookTable {
    rows: ViewTrimBookRows,
    // Only the pure path-to-key conversion is cached, never the book settings.
    normalized_paths: RefCell<HashMap<OsString, String>>,
    normalized_zip_paths: RefCell<HashMap<OsString, HashMap<String, NormalizedZipBookKey>>>,
    stamp: Option<WriteStamp>,
    pending: Option<PendingBookRead>,
    // A failed read stays unavailable until the next actual bulk mutation.
    failed_stamp: Option<WriteStamp>,
}

impl ViewTrimBookTable {
    pub(super) fn state_for_item(
        &self,
        item: Option<&GridItem>,
        pending: &PendingViewTrimSave,
    ) -> ViewTrimBookState {
        if self.rows.is_empty() && !pending.is_pending() {
            return ViewTrimBookState::default();
        }
        self.state_for_item_from_rows(item, pending, |key| self.rows.get(key).copied())
    }

    fn state_for_item_from_rows(
        &self,
        item: Option<&GridItem>,
        pending: &PendingViewTrimSave,
        get: impl FnMut(&str) -> Option<ViewTrimBookState>,
    ) -> ViewTrimBookState {
        let Some(item) = item else {
            return ViewTrimBookState::default();
        };
        if let Some(path) = plain_source_book_path(item) {
            let mut paths = self.normalized_paths.borrow_mut();
            if let Some(key) = paths.get(path.as_os_str()) {
                return state_from_rows(key, None, pending, get);
            }
            let key = paths
                .entry(path.as_os_str().to_owned())
                .or_insert_with(|| crate::path_key::normalize(path));
            return state_from_rows(key, None, pending, get);
        }
        if let GridItem::ZipImage {
            zip_path,
            entry_name,
        } = item
        {
            let dir = crate::zip_loader::entry_dir(entry_name);
            let mut archives = self.normalized_zip_paths.borrow_mut();
            if let Some(key) = archives
                .get(zip_path.as_os_str())
                .and_then(|dirs| dirs.get(dir))
            {
                return state_from_rows(&key.exact, key.fallback.as_deref(), pending, get);
            }
            let key = archives
                .entry(zip_path.as_os_str().to_owned())
                .or_default()
                .entry(dir.to_owned())
                .or_insert_with(|| {
                    let key = zip_book_key(zip_path, dir);
                    NormalizedZipBookKey {
                        exact: crate::path_key::normalize(&key.exact),
                        fallback: key.fallback.as_deref().map(crate::path_key::normalize),
                    }
                });
            return state_from_rows(&key.exact, key.fallback.as_deref(), pending, get);
        }
        ViewTrimBookState::default()
    }
    fn known_book_state(&self, key: &SpreadContainerKey) -> Option<ViewTrimBookState> {
        self.rows
            .get(&crate::path_key::normalize(&key.exact))
            .copied()
            .or_else(|| {
                key.fallback
                    .as_deref()
                    .and_then(|path| self.rows.get(&crate::path_key::normalize(path)).copied())
            })
    }
    fn current(&self) -> bool {
        self.pending.is_none()
            && self
                .stamp
                .is_some_and(|stamp| VIEW_TRIM_BOOK_WRITES.accepts(stamp))
    }
    pub(crate) fn publish(
        &mut self,
        key: &str,
        has_fallback: bool,
        state: ViewTrimBookState,
    ) -> Option<ViewTrimBookState> {
        if let Some(read) = &mut self.pending {
            read.saved.insert(key.to_owned());
        }
        if !has_fallback && state == ViewTrimBookState::default() {
            self.rows.remove(key)
        } else {
            self.rows.insert(key.to_owned(), state)
        }
    }
}

fn plain_source_book_path(item: &GridItem) -> Option<&Path> {
    match item {
        GridItem::Image(path) => path.parent(),
        GridItem::PdfPage { pdf_path, .. } => Some(pdf_path),
        _ => None,
    }
}

pub(super) fn source_book_key(item: &GridItem) -> Option<SpreadContainerKey> {
    let exact = match item {
        GridItem::ZipImage {
            zip_path,
            entry_name,
        } => {
            return Some(zip_book_key(
                zip_path,
                crate::zip_loader::entry_dir(entry_name),
            ));
        }
        _ => plain_source_book_path(item)?.to_owned(),
    };
    Some(SpreadContainerKey {
        exact,
        fallback: None,
    })
}

fn zip_book_key(zip_path: &Path, dir: &str) -> SpreadContainerKey {
    let segments = dir
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    crate::spread_db::container_key_with_fallback(zip_path, &segments)
}

fn state_from_rows(
    exact: &str,
    fallback: Option<&str>,
    pending: &PendingViewTrimSave,
    mut get: impl FnMut(&str) -> Option<ViewTrimBookState>,
) -> ViewTrimBookState {
    if let PendingViewTrimSave::Book {
        normalized_exact,
        state,
        ..
    } = pending
        && normalized_exact == exact
    {
        return *state;
    }
    get(exact)
        .or_else(|| fallback.and_then(get))
        .unwrap_or_default()
}

impl App {
    pub(crate) fn view_trim_uses_source_books(&self) -> bool {
        self.extracted_result_surface().is_some()
            || self.items_are_bookmark_view
            || self.items_are_reading_history_view
    }
    pub(crate) fn view_trim_source_book(&self, idx: usize) -> Option<SpreadContainerKey> {
        source_book_key(self.items.get(idx)?)
    }
    pub(crate) fn view_trim_current_book_state(&self) -> ViewTrimBookState {
        ViewTrimBookState {
            preference: self.view_trim_book_preference,
            book_settings: self.view_trim_book_settings,
        }
    }
    pub(crate) fn view_trim_book_state_for_idx(&self, idx: usize) -> ViewTrimBookState {
        if !self.view_trim_uses_source_books() {
            return self.view_trim_current_book_state();
        }
        self.view_trim_books
            .state_for_item(self.items.get(idx), &self.view_trim_save_pending)
    }
    pub(crate) fn view_trim_source_controls_ready(&self, idx: usize) -> bool {
        !self.view_trim_uses_source_books()
            || (self.view_trim_books.current()
                && !self.saved_page_edits_pending()
                && self.view_trim_source_book(idx).is_some())
    }
    pub(crate) fn view_trim_editor_book_key(&self, idx: usize) -> Option<SpreadContainerKey> {
        if self.view_trim_uses_source_books() {
            self.view_trim_source_book(idx)
        } else {
            self.spread_container_key_with_fallback()
        }
    }
    pub(crate) fn view_trim_same_editor_book(&self, anchor: usize, idx: usize) -> bool {
        if !self.view_trim_uses_source_books() || anchor == idx {
            return true;
        }
        match (
            self.view_trim_source_book(anchor),
            self.view_trim_source_book(idx),
        ) {
            (Some(a), Some(b)) => {
                crate::path_key::normalize(&a.exact) == crate::path_key::normalize(&b.exact)
            }
            _ => false,
        }
    }
    pub(crate) fn view_trim_prepare_draft(&mut self, idx: usize) -> bool {
        if let PendingViewTrimSave::Book {
            normalized_exact, ..
        } = &self.view_trim_save_pending
            && self.view_trim_editor_book_key(idx).is_none_or(|current| {
                *normalized_exact != crate::path_key::normalize(&current.exact)
            })
        {
            self.persist_pending_view_trim_state();
            return !self.view_trim_save_pending.is_pending();
        }
        true
    }
    pub(crate) fn set_view_trim_editor_state(
        &mut self,
        idx: usize,
        state: ViewTrimBookState,
        changed: bool,
    ) {
        if !self.view_trim_uses_source_books() {
            self.update_ordinary_view_trim_book_state(state);
        }
        if changed {
            self.view_trim_save_pending = match self.view_trim_editor_book_key(idx) {
                Some(key) => PendingViewTrimSave::book(key, state),
                None => PendingViewTrimSave::PagesOnly,
            };
        }
    }

    pub(super) fn update_ordinary_view_trim_book_state(&mut self, state: ViewTrimBookState) {
        self.view_trim_book_preference = state.preference;
        self.view_trim_book_settings = state.book_settings;
        if !matches!(
            self.view_trim_save_pending,
            PendingViewTrimSave::Book { .. }
        ) || self.view_trim_uses_source_books()
        {
            return;
        }
        if let Some(current) = self.spread_container_key_with_fallback()
            && let PendingViewTrimSave::Book {
                normalized_exact,
                state: pending_state,
                ..
            } = &mut self.view_trim_save_pending
            && *normalized_exact == crate::path_key::normalize(&current.exact)
        {
            *pending_state = state;
        }
    }

    #[cfg(test)]
    pub(crate) fn mark_current_view_trim_pending_for_test(&mut self) {
        self.view_trim_save_pending = match self.spread_container_key_with_fallback() {
            Some(key) => PendingViewTrimSave::book(key, self.view_trim_current_book_state()),
            None => PendingViewTrimSave::PagesOnly,
        };
    }

    pub(crate) fn pending_view_trim_book(&self) -> Option<(SpreadContainerKey, ViewTrimBookState)> {
        match &self.view_trim_save_pending {
            PendingViewTrimSave::None | PendingViewTrimSave::PagesOnly => None,
            PendingViewTrimSave::Book { key, state, .. } => Some((key.clone(), *state)),
        }
    }
    pub(super) fn record_view_trim_source_book_identity(&self, path: &std::path::Path) {
        let Some(recorder) = self.content_identity_recorder.as_ref() else {
            return;
        };
        let cache = if crate::archive_cache::is_under_cache_root(path) {
            let Some(cache) = self.archive_cache_db.clone() else {
                crate::log!(
                    "view trim: cannot record original archive identity for {}",
                    path.display()
                );
                return;
            };
            Some(cache)
        } else {
            None
        };
        recorder.producer().record_view_trim_book(path, cache);
    }
    pub(crate) fn view_trim_visible_pages(&self) -> impl Iterator<Item = usize> + '_ {
        self.fullscreen_idx
            .into_iter()
            .chain(self.fullscreen_page_layout.page_indices())
    }
    pub(crate) fn view_trim_visible_follows_global(&self) -> bool {
        if !self.view_trim_uses_source_books() {
            return self.view_trim_book_preference == ViewTrimBookPreference::FollowGlobal;
        }
        self.view_trim_visible_pages().any(|idx| {
            self.view_trim_book_state_for_idx(idx).preference
                == ViewTrimBookPreference::FollowGlobal
        })
    }
    pub(crate) fn view_trim_source_display_changed_by_row(
        &self,
        changed_key: &str,
        previous: Option<ViewTrimBookState>,
    ) -> bool {
        self.view_trim_uses_source_books()
            && self.view_trim_visible_pages().any(|idx| {
                let old = self.view_trim_books.state_for_item_from_rows(
                    self.items.get(idx),
                    &self.view_trim_save_pending,
                    |key| {
                        if key == changed_key {
                            previous
                        } else {
                            self.view_trim_books.rows.get(key).copied()
                        }
                    },
                );
                old != self.view_trim_book_state_for_idx(idx)
            })
    }
    fn view_trim_source_display_changed_by_table(&self, previous: &ViewTrimBookRows) -> bool {
        self.view_trim_uses_source_books()
            && self.view_trim_visible_pages().any(|idx| {
                let old = self.view_trim_books.state_for_item_from_rows(
                    self.items.get(idx),
                    &self.view_trim_save_pending,
                    |key| previous.get(key).copied(),
                );
                old != self.view_trim_book_state_for_idx(idx)
            })
    }
    pub(super) fn poll_view_trim_books(&mut self, ctx: &egui::Context) {
        if self.book_composition_service.is_none() && self.view_trim_books.pending.is_none() {
            return;
        }
        if let Some(read) = self.view_trim_books.pending.take() {
            match read.receiver.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.view_trim_books.pending = Some(read);
                    return;
                }
                result => {
                    if VIEW_TRIM_BOOK_WRITES.accepts(read.stamp) {
                        match result {
                            Ok(Ok(mut rows)) => {
                                for key in read.saved {
                                    if let Some(state) = self.view_trim_books.rows.get(&key) {
                                        rows.insert(key, *state);
                                    } else {
                                        rows.remove(&key);
                                    }
                                }
                                let previous =
                                    std::mem::replace(&mut self.view_trim_books.rows, rows);
                                self.view_trim_books.normalized_paths.get_mut().clear();
                                self.view_trim_books.normalized_zip_paths.get_mut().clear();
                                self.view_trim_books.stamp = Some(read.stamp);
                                self.view_trim_books.failed_stamp = None;
                                let reanchor = |app: &mut App| {
                                    let changed = if app.view_trim_uses_source_books() {
                                        app.view_trim_source_display_changed_by_table(&previous)
                                    } else if !app.view_trim_save_pending.is_pending()
                                        && let Some(key) = app.spread_container_key_with_fallback()
                                        && let Some(state) =
                                            app.view_trim_books.known_book_state(&key)
                                    {
                                        app.apply_shared_view_trim_book_state(state)
                                    } else {
                                        false
                                    };
                                    if changed && let Some(idx) = app.fullscreen_idx {
                                        app.reanchor_continuous_reading_after_view_trim_change(idx);
                                    }
                                };
                                reanchor(self);
                                #[cfg(windows)]
                                for id in self.other_viewer_context_ids() {
                                    let _ = self.with_viewer_context_state(id, |app| reanchor(app));
                                }
                            }
                            failure => {
                                let error = match failure {
                                    Ok(Err(error)) => error,
                                    _ => "worker disconnected".to_string(),
                                };
                                crate::log!("view trim books: {error}");
                                self.show_feedback_warning(
                                    "表示トリムの設定を読み込めませんでした".to_string(),
                                );
                                self.view_trim_books.failed_stamp = Some(read.stamp);
                            }
                        }
                    }
                }
            }
        }
        let stamp = VIEW_TRIM_BOOK_WRITES.sample();
        if stamp.active_writers == 0
            && self.view_trim_books.stamp != Some(stamp)
            && self.view_trim_books.failed_stamp != Some(stamp)
            && let Some(receiver) = self
                .book_composition_service
                .as_ref()
                .and_then(|service| service.read_view_trim_books(ctx))
        {
            self.view_trim_books.pending = Some(PendingBookRead {
                stamp,
                receiver,
                saved: HashSet::new(),
            });
        }
    }
    pub(super) fn restore_view_trim_after_snapshot(&mut self) {
        if self.view_trim_uses_source_books() {
            return;
        }
        let Some(key) = self.spread_container_key_with_fallback() else {
            return;
        };
        if self.view_trim_books.current() {
            let state = self
                .view_trim_books
                .known_book_state(&key)
                .unwrap_or_default();
            self.apply_shared_view_trim_book_state(state);
        } else {
            self.apply_view_trim_for_key_with_fallback(&key.exact, key.fallback.as_deref());
        }
    }

    pub(super) fn apply_shared_view_trim_book_state(&mut self, state: ViewTrimBookState) -> bool {
        let changed = self.view_trim_current_book_state() != state;
        self.view_trim_book_preference = state.preference;
        self.view_trim_book_settings = state.book_settings;
        self.view_trim_page_spread_separate = state.book_settings.spread_separate;
        changed
    }
}

#[cfg(all(test, windows))]
#[path = "view_trim_source_book_tests.rs"]
mod tests;
