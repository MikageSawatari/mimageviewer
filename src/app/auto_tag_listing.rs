//! Automatic metadata belongs to Main, outside the swapped viewer payload.
use super::*;
use crate::auto_tag_listing::{AutoTagListing, ListingRow, ListingStamp};
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const REFRESH_DELAY: Duration = Duration::from_millis(200);
const REFRESH_BATCH: usize = 32;
// Like detail-metadata preparation, key projection is bounded per update.
const KEYS_PER_FRAME: usize = 2048;

#[derive(Default)]
enum ListingKeys {
    #[default]
    Empty,
    Preparing {
        generation: u64,
        items_len: usize,
        next_item: usize,
        keys: Vec<String>,
    },
    Ready {
        generation: u64,
        items_len: usize,
        keys: Arc<Vec<String>>,
    },
}

#[derive(Default)]
enum Refresh {
    #[default]
    Clean,
    Queued {
        since: Instant,
        changes: usize,
        repaint: bool,
    },
}

impl Refresh {
    fn queue(&mut self, now: Instant) {
        self.queue_with_repaint(now, true);
    }
    fn queue_with_repaint(&mut self, now: Instant, request_repaint: bool) {
        match self {
            Self::Clean => {
                *self = Self::Queued {
                    since: now,
                    changes: 1,
                    repaint: request_repaint,
                }
            }
            Self::Queued {
                changes, repaint, ..
            } => {
                *changes = changes.saturating_add(1);
                *repaint |= request_repaint;
            }
        }
    }

    fn due(&self, now: Instant) -> bool {
        matches!(self, Self::Queued { since, changes, repaint }
            if !*repaint || *changes >= REFRESH_BATCH || now.duration_since(*since) >= REFRESH_DELAY)
    }
}

#[derive(Default)]
pub(crate) struct MainAutoTagListing {
    reader: AutoTagListing,
    keys: ListingKeys,
    refresh: Refresh,
    seen_writes: u64,
    facet_counts: Option<BTreeMap<String, usize>>,
}

impl App {
    /// Never inspect or mutate Main's table through a mounted sibling payload.
    fn auto_tag_listing_owned_by_main(&self) -> bool {
        self.projected_viewer_context_id() == self.viewer_context_main()
            && matches!(self.navigation_scope, ViewerNavigationScope::Main)
    }

    pub(crate) fn auto_tag_listing_available(&self) -> bool {
        use book_materialization::{BookScope, ProjectionRecipe};
        self.auto_tag_listing_owned_by_main()
            && !self.items_are_drive_list
            && self.zip_nav.is_none()
            && !matches!(
                self.projection_recipe,
                ProjectionRecipe::Book(
                    BookScope::Archive { .. }
                        | BookScope::Document(_)
                        | BookScope::ImageFolder(_)
                        | BookScope::CompiledFolder(_)
                )
            )
    }

    fn auto_tag_listing_stamp(&self, settings_version: u64) -> ListingStamp {
        ListingStamp {
            generation: self.items_generation,
            items_len: self.items.len(),
            settings_version,
        }
    }

    fn auto_tag_listing_key(&self, idx: usize) -> Option<String> {
        // This is the existing pure key projection, not a rating DB read.
        self.rating_path_key(idx)
    }

    fn prepare_main_auto_tag_listing_keys(
        &mut self,
        ctx: &egui::Context,
        stamp: ListingStamp,
    ) -> Option<Arc<Vec<String>>> {
        let previous = std::mem::take(&mut self.main_auto_tag_listing.keys);
        let (mut next_item, mut keys) = match previous {
            ListingKeys::Ready {
                generation,
                items_len,
                keys,
            } if generation == stamp.generation && items_len == stamp.items_len => {
                let result = Arc::clone(&keys);
                self.main_auto_tag_listing.keys = ListingKeys::Ready {
                    generation,
                    items_len,
                    keys,
                };
                return Some(result);
            }
            ListingKeys::Preparing {
                generation,
                items_len,
                next_item,
                keys,
            } if generation == stamp.generation && items_len <= stamp.items_len => {
                // Same-generation appends can continue the prepared prefix.
                (next_item, keys)
            }
            _ => (0, Vec::new()),
        };
        let end = next_item
            .saturating_add(KEYS_PER_FRAME)
            .min(stamp.items_len);
        for idx in next_item..end {
            if let Some(key) = self.auto_tag_listing_key(idx) {
                keys.push(key);
            }
        }
        next_item = end;
        if next_item == stamp.items_len {
            let keys = Arc::new(keys);
            self.main_auto_tag_listing.keys = ListingKeys::Ready {
                generation: stamp.generation,
                items_len: stamp.items_len,
                keys: Arc::clone(&keys),
            };
            Some(keys)
        } else {
            self.main_auto_tag_listing.keys = ListingKeys::Preparing {
                generation: stamp.generation,
                items_len: stamp.items_len,
                next_item,
                keys,
            };
            ctx.request_repaint();
            None
        }
    }

    fn auto_tag_listing_row(&self, idx: usize) -> Option<&Option<ListingRow>> {
        if !self.auto_tag_listing_available() {
            return None;
        }
        let version = self.auto_tag_read_context()?.settings_version;
        if self
            .main_auto_tag_listing
            .reader
            .requested_stamp()?
            .settings_version
            != version
        {
            return None;
        }
        let key = self.auto_tag_listing_key(idx)?;
        self.main_auto_tag_listing
            .reader
            .row(self.items_generation, &key)
    }

    pub(crate) fn invalidate_main_auto_tag_listing_counts(&mut self) {
        if self.auto_tag_listing_owned_by_main() {
            self.main_auto_tag_listing.facet_counts = None;
        }
    }

    pub(crate) fn mark_main_auto_tag_listing_dirty(&mut self) {
        if self.auto_tag_listing_owned_by_main() {
            self.main_auto_tag_listing.refresh.queue(Instant::now());
        }
    }

    pub(crate) fn poll_main_auto_tag_listing(&mut self, ctx: &egui::Context) {
        if !self.auto_tag_listing_available()
            || self.direct_navigation_scan_pending()
            || self.sidecar_restore_active()
        {
            return;
        }
        let Some(context) = self.auto_tag_read_context() else {
            return;
        };
        let stamp = self.auto_tag_listing_stamp(context.settings_version);
        if self
            .main_auto_tag_listing
            .reader
            .requested_stamp()
            .is_some_and(|previous| {
                previous.generation == stamp.generation
                    && previous.settings_version != stamp.settings_version
            })
        {
            // A settings revision replaces the listing through its existing
            // source owner. Never advance items_generation to validate a read.
            self.main_auto_tag_listing.reader.clear();
            self.main_auto_tag_listing.refresh = Refresh::Clean;
            self.main_auto_tag_listing.facet_counts = None;
            self.reload_top_level_grid_for_auto_tag_change(ctx);
            return;
        }

        let now = Instant::now();
        let writes = crate::auto_tags::AUTO_TAG_WRITES.sample().completed_writes;
        if self.main_auto_tag_listing.seen_writes != writes {
            let repaint = crate::auto_tags::AUTO_TAG_WRITES.last_repaint_generation()
                > self.main_auto_tag_listing.seen_writes;
            self.main_auto_tag_listing.seen_writes = writes;
            self.main_auto_tag_listing
                .refresh
                .queue_with_repaint(now, repaint);
        }
        let loud = matches!(
            self.main_auto_tag_listing.refresh,
            Refresh::Queued { repaint: true, .. }
        );
        if loud {
            self.main_auto_tag_listing.reader.wake_on_completion(stamp);
        }
        let (adopted, warning) = self.main_auto_tag_listing.reader.poll(stamp);
        if let Some(error) = warning {
            self.show_feedback_warning(format!("一覧の AI タグを読み込めませんでした: {error}"));
        }
        if adopted {
            self.publish_main_auto_tag_listing();
        }

        let now = Instant::now();
        let needs_request = self.main_auto_tag_listing.reader.needs_request(stamp);
        if needs_request
            || (self.main_auto_tag_listing.refresh.due(now)
                && !self.main_auto_tag_listing.reader.reading(stamp))
        {
            if let Some(keys) = self.prepare_main_auto_tag_listing_keys(ctx, stamp) {
                self.main_auto_tag_listing.refresh = Refresh::Clean;
                if let Err(error) = self.main_auto_tag_listing.reader.request(
                    ctx,
                    crate::tags_db::TagsDb::db_path(),
                    stamp,
                    keys,
                    Arc::new(context),
                    needs_request || loud,
                ) {
                    self.show_feedback_warning(format!(
                        "一覧の AI タグを読み込めませんでした: {error}"
                    ));
                }
            }
        } else if !self.main_auto_tag_listing.reader.reading(stamp)
            && let Refresh::Queued {
                since,
                repaint: true,
                ..
            } = &self.main_auto_tag_listing.refresh
        {
            ctx.request_repaint_after(REFRESH_DELAY.saturating_sub(now.duration_since(*since)));
        }
    }

    /// Table adoption and its queued color reconciliation share the same intent.
    fn publish_main_auto_tag_listing(&mut self) {
        let started = crate::perf::is_enabled().then(Instant::now);
        self.mark_color_filter_scope_dirty_for_metadata_publication();
        self.rebuild_visible_indices_for_metadata_publication(false);
        if let Some(started) = started {
            crate::perf_event!(
                "auto_tag_listing",
                "publish",
                seq = 0,
                {
                    "rows": self.items.len(),
                    "visible": self.visible_indices.len(),
                    "elapsed_ms": started.elapsed().as_secs_f64() * 1000.0,
                },
            );
        }
    }

    /// Explicit UI predicate edits retain ordinary membership/scroll handling.
    pub(crate) fn auto_tag_listing_filter_changed(&mut self) {
        if !self.auto_tag_listing_owned_by_main() {
            return;
        }
        self.mark_color_filter_scope_dirty();
        self.rebuild_visible_indices_preserving_facet_scope();
    }

    /// Pending is not the same as a confirmed missing inference record.
    #[cfg(test)]
    pub(crate) fn passes_content_category_filter(&self, idx: usize) -> bool {
        self.passes_content_category_filter_with(idx, &OnceCell::new())
    }

    /// Share one lazy books root across the caller's item pass. Resolving the
    /// default root calls the Shell, so do it only for folder records that need it.
    pub(crate) fn passes_content_category_filter_with(
        &self,
        idx: usize,
        books_root: &OnceCell<PathBuf>,
    ) -> bool {
        if self
            .settings
            .content_category_filter
            .iter()
            .all(|enabled| *enabled)
        {
            return true;
        }
        if idx >= self.items.len() {
            return false;
        }
        self.content_category_bucket(idx, books_root)
            .is_none_or(|bucket| self.settings.content_category_filter[bucket])
    }

    /// Only classify rows from the already adopted table. Pending/structural rows
    /// pass the predicate and are not counted as confirmed unclassified items.
    fn content_category_bucket(&self, idx: usize, books_root: &OnceCell<PathBuf>) -> Option<usize> {
        let item = self.items.get(idx)?;
        if !item.accepts_rating() {
            return None;
        }
        let known = self.auto_tag_listing_row(idx)?;
        let bucket = match (item, known) {
            (GridItem::Folder(_), None) => return None,
            (GridItem::Folder(path), Some(_))
                if !self.settings.auto_fullscreen_image_folders_enabled()
                    && !crate::books::is_direct_book_folder(
                        books_root.get_or_init(|| self.book_root_path()),
                        path,
                    ) =>
            {
                return None;
            }
            (GridItem::Video(_) | GridItem::Audio(_), _) | (_, None) => 0,
            (_, Some(row)) => crate::content_category_filter::category_bucket(&row.ratings),
        };
        Some(bucket)
    }

    pub(crate) fn facet_content_category_counts(&mut self) -> [usize; 5] {
        let mut counts = [0; 5];
        let books_root = OnceCell::new();
        for idx in self.facet_candidate_indices(FacetField::ContentCategory) {
            if let Some(bucket) = self.content_category_bucket(idx, &books_root) {
                counts[bucket] += 1;
            }
        }
        counts
    }

    /// One Any/All selection across both layers, inside the existing Tags facet.
    pub(crate) fn passes_listing_tag_filter(&self, idx: usize, item: &GridItem) -> bool {
        use crate::settings::FacetTagMode;
        if !facet_tag_filter_applies(item) {
            return true;
        }
        let filter = &self.settings.facet_filter;
        let automatic = self.auto_tag_listing_row(idx);
        // In a mixed Any selection, a pending AI row may still satisfy the union.
        // Only rows with a listing key and a usable read context can be pending.
        if filter.tag_mode == FacetTagMode::Any
            && !filter.tags.is_empty()
            && !filter.auto_tags.is_empty()
            && automatic.is_none()
            && self.auto_tag_listing_available()
            && self.auto_tag_read_context().is_some()
            && self.auto_tag_listing_key(idx).is_some()
        {
            return true;
        }
        let has_auto_selection = automatic.is_some() && !filter.auto_tags.is_empty();
        let has_selection = !filter.tags.is_empty() || has_auto_selection;
        if !has_selection && !filter.include_untagged {
            return true;
        }
        let manual_loaded = self.cell_tags_loaded(idx);
        if !manual_loaded && (!filter.tags.is_empty() || filter.include_untagged) {
            return true;
        }
        let tags: &[String] = if manual_loaded {
            self.cell_tag_list(idx)
        } else {
            &[]
        };
        let manual_matches = |wanted: &String| {
            tags.iter()
                .any(|tag| crate::tags_db::normalize_tag_key(tag) == *wanted)
        };
        let auto_matches = |wanted: &String| {
            automatic
                .and_then(Option::as_ref)
                .is_some_and(|row| row.tags.contains(wanted))
        };
        let selected = has_selection
            && match filter.tag_mode {
                FacetTagMode::Any => {
                    filter.tags.iter().any(manual_matches)
                        || (has_auto_selection && filter.auto_tags.iter().any(auto_matches))
                }
                FacetTagMode::All => {
                    filter.tags.iter().all(manual_matches)
                        && (!has_auto_selection || filter.auto_tags.iter().all(auto_matches))
                }
            };
        (filter.include_untagged && tags.is_empty()) || selected
    }

    pub(crate) fn facet_auto_tag_counts(&mut self) -> BTreeMap<String, usize> {
        if !self.auto_tag_listing_available() {
            return BTreeMap::new();
        }
        let version = self
            .auto_tag_read_context()
            .map(|context| context.settings_version);
        if !self
            .main_auto_tag_listing
            .reader
            .requested_stamp()
            .is_some_and(|requested| {
                requested.generation == self.items_generation
                    && Some(requested.settings_version) == version
            })
        {
            return BTreeMap::new();
        }
        if let Some(counts) = &self.main_auto_tag_listing.facet_counts {
            return counts.clone();
        }
        let mut counts = BTreeMap::new();
        for idx in self.facet_candidate_indices(FacetField::Tags) {
            if !self.items.get(idx).is_some_and(facet_tag_filter_applies) {
                continue;
            }
            if let Some(Some(row)) = self.auto_tag_listing_row(idx) {
                for tag in &row.tags {
                    *counts.entry(tag.clone()).or_insert(0) += 1;
                }
            }
        }
        self.main_auto_tag_listing.facet_counts = Some(counts.clone());
        counts
    }

    #[cfg(test)]
    pub(super) fn seed_confirmed_unclassified_auto_tags_for_test(&mut self) {
        let context = self
            .auto_tag_read_context()
            .expect("test requires a ready dictionary");
        let stamp = self.auto_tag_listing_stamp(context.settings_version);
        let rows = (0..self.items.len())
            .filter_map(|idx| self.auto_tag_listing_key(idx).map(|key| (key, None)))
            .collect();
        self.main_auto_tag_listing.reader.seed_for_test(stamp, rows);
        self.main_auto_tag_listing.seen_writes =
            crate::auto_tags::AUTO_TAG_WRITES.sample().completed_writes;
    }
}

#[cfg(test)]
mod tests;
