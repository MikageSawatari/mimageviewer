//! Context-owned playback order; persistent reader ordinals use the listing.
use super::*;
use crate::settings::ReadingFlow;
use crate::slideshow_shuffle::{Key, ShuffleRound};
use std::sync::atomic::{AtomicU64, Ordering};
#[derive(Clone, Debug)]
pub(crate) struct SlideshowShuffle {
    pub seed: u64,
    pub first: [Option<Key>; 2],
    pub last: [Option<Key>; 2],
    derived: Option<ShuffleDerived>,
    pub collection: Option<collection_navigation::CollectionShuffleCache>,
}
#[derive(Clone, Debug)]
struct ShuffleDerived {
    generation: u64,
    base: Vec<usize>,
    order: Option<Arc<[usize]>>,
}
pub(super) fn fresh_seed() -> u64 {
    static SERIAL: std::sync::OnceLock<AtomicU64> = std::sync::OnceLock::new();
    let serial = SERIAL.get_or_init(|| {
        AtomicU64::new(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64),
        )
    });
    serial
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .expect("slideshow seed exhausted")
}
impl App {
    pub(crate) fn slideshow_shuffle_active(&self) -> bool {
        self.slideshow_shuffle
            .as_ref()
            .and_then(|s| s.derived.as_ref())
            .is_some_and(|d| d.order.is_some())
    }
    pub(crate) fn viewer_sequence_order(&self) -> &[usize] {
        self.slideshow_shuffle
            .as_ref()
            .and_then(|s| s.derived.as_ref())
            .and_then(|d| d.order.as_deref())
            .unwrap_or_else(|| self.current_reader_order())
    }
    pub(crate) fn viewer_navigation_order(&self, source: usize) -> &[usize] {
        if self.items.get(source).is_some_and(GridItem::has_page_data) {
            self.viewer_sequence_order()
        } else {
            self.current_reader_order()
        }
    }
    pub(crate) fn viewer_navigation_source(&self) -> (u64, ReadingFlow, u64) {
        (
            self.items_generation,
            self.reading_flow,
            self.slideshow_sequence_revision,
        )
    }
    pub(crate) fn slideshow_random_eligible(&self) -> bool {
        use book_materialization::{BookScope, ProjectionRecipe};
        if self.extracted_result_surface().is_some() {
            return true;
        }
        if self.composed_book_layout().is_some() {
            return false;
        }
        match &self.projection_recipe {
            ProjectionRecipe::Book(BookScope::ImageFolder(_)) => return true,
            ProjectionRecipe::Book(_) => return false,
            _ => {}
        }
        !self.current_folder.as_deref().is_some_and(|path| {
            physical_page_order_locked_with_still_images(
                &self.settings,
                path,
                self.current_physical_source_kind(),
                false,
            )
        })
    }
    fn slideshow_navigation_keys(&mut self) -> [Option<Key>; 2] {
        let mut keys = [None; 2];
        let Some(idx) = self.fullscreen_idx else {
            return keys;
        };
        let pages = self.resolve_visible_spread_presentation_in_reading_order(idx);
        let indices: Vec<_> = pages
            .map(|pages| {
                pages
                    .into_iter()
                    .filter(|page| page.role == crate::ui_fullscreen::SpreadPageRole::Navigation)
                    .map(|page| page.idx)
                    .collect()
            })
            .unwrap_or_else(|| vec![idx]);
        for (slot, idx) in indices.into_iter().take(2).enumerate() {
            keys[slot] = crate::slideshow_shuffle::key_for_index(
                &self.items,
                self.current_reader_order(),
                idx,
            );
        }
        keys
    }
    pub(crate) fn begin_slideshow_playback(&mut self) {
        let previous = self.viewer_sequence_order().to_vec();
        let random = self.settings.slideshow_order == crate::settings::SlideshowOrder::Random;
        let first = if random {
            self.slideshow_navigation_keys()
        } else {
            [None; 2]
        };
        self.slideshow_playing = true;
        self.slideshow_shuffle = (self.settings.slideshow_order
            == crate::settings::SlideshowOrder::Random)
            .then(|| SlideshowShuffle {
                seed: fresh_seed(),
                first,
                last: [None; 2],
                derived: None,
                collection: None,
            });
        self.rebuild_slideshow_sequence(&previous);
        self.schedule_next_slideshow_from_now();
    }
    pub(crate) fn retire_slideshow_playback(&mut self) {
        let previous = self.viewer_sequence_order().to_vec();
        self.slideshow_playing = false;
        self.slideshow_shuffle = None;
        self.slideshow_anchor_idx = None;
        self.continuous_reading_scroll_transition = None;
        self.slideshow_scroll_range_cache = None;
        self.adopt_slideshow_sequence_change(&previous);
    }
    pub(crate) fn refresh_slideshow_sequence(&mut self) {
        if !self.slideshow_playing {
            return;
        }
        if self.settings.slideshow_order == crate::settings::SlideshowOrder::List {
            if self.slideshow_shuffle.is_some() {
                let previous = self.viewer_sequence_order().to_vec();
                self.slideshow_shuffle = None;
                self.adopt_slideshow_sequence_change(&previous);
            }
            return;
        }
        if self.slideshow_shuffle.is_none() {
            let first = self.slideshow_navigation_keys();
            self.slideshow_shuffle = Some(SlideshowShuffle {
                seed: fresh_seed(),
                first,
                last: [None; 2],
                derived: None,
                collection: None,
            });
        }
        let shuffle = self.slideshow_shuffle.as_ref().unwrap();
        if shuffle.derived.as_ref().is_some_and(|d| {
            d.generation == self.items_generation && d.base == self.current_reader_order()
        }) {
            return;
        }
        let previous = self.viewer_sequence_order().to_vec();
        self.rebuild_slideshow_sequence(&previous);
    }
    fn rebuild_slideshow_sequence(&mut self, previous: &[usize]) {
        let Some(shuffle) = self.slideshow_shuffle.as_ref() else {
            self.adopt_slideshow_sequence_change(previous);
            return;
        };
        let base = self.current_reader_order().to_vec();
        let order = self.slideshow_random_eligible().then(|| {
            Arc::from(crate::slideshow_shuffle::ranked_order(
                &self.items,
                &base,
                shuffle.seed,
                shuffle.first,
                shuffle.last,
            ))
        });
        self.slideshow_shuffle.as_mut().unwrap().derived = Some(ShuffleDerived {
            generation: self.items_generation,
            base,
            order,
        });
        self.adopt_slideshow_sequence_change(previous);
    }
    fn adopt_slideshow_sequence_change(&mut self, previous: &[usize]) {
        if previous == self.viewer_sequence_order() {
            return;
        }
        self.slideshow_sequence_revision = self
            .slideshow_sequence_revision
            .checked_add(1)
            .expect("slideshow sequence revision exhausted");
        self.viewer_navigation_caches.invalidate();
        retire_spread_step(&mut self.spread_step);
        self.close_page_overview();
        self.continuous_reading_scroll_transition = None;
        self.slideshow_scroll_range_cache = None;
        if let Some(idx) = self.fullscreen_idx {
            self.reanchor_continuous_reading_after_view_trim_change(idx);
        }
    }
    pub(crate) fn slideshow_order_for_round(&self, round: ShuffleRound) -> Vec<usize> {
        crate::slideshow_shuffle::ranked_order(
            &self.items,
            self.current_reader_order(),
            round.seed,
            [None; 2],
            round.last,
        )
    }
    pub(crate) fn next_slideshow_round(&mut self) -> Option<ShuffleRound> {
        if !self.slideshow_shuffle_active() {
            return None;
        }
        let previous = self.slideshow_navigation_keys();
        let shuffle = self.slideshow_shuffle.as_ref()?;
        Some(crate::slideshow_shuffle::next_round(
            &self.items,
            self.current_reader_order(),
            shuffle.seed,
            fresh_seed(),
            previous,
            if self.spread_mode.is_spread() { 2 } else { 1 },
        ))
    }
    pub(crate) fn adopt_slideshow_round(&mut self, round: ShuffleRound) {
        if !self.slideshow_playing {
            return;
        }
        let previous = self.viewer_sequence_order().to_vec();
        let Some(shuffle) = self.slideshow_shuffle.as_mut() else {
            return;
        };
        if shuffle.seed != round.from_seed {
            return;
        }
        shuffle.seed = round.seed;
        shuffle.first = [None; 2];
        shuffle.last = round.last;
        shuffle.collection = None;
        self.rebuild_slideshow_sequence(&previous);
    }
    pub(crate) fn slideshow_folder_entry_candidate(
        &self,
        fallback: Option<usize>,
        resume_slideshow: bool,
        explicit_leaf: bool,
    ) -> Option<usize> {
        // Discovery/admission owns whether this folder has an entry at all.
        fallback?;
        if !resume_slideshow
            || explicit_leaf
            || self.settings.slideshow_order != crate::settings::SlideshowOrder::Random
            || !self.slideshow_random_eligible()
        {
            return fallback;
        }
        crate::slideshow_shuffle::ranked_order(
            &self.items,
            self.current_reader_order(),
            fresh_seed(),
            [None; 2],
            [None; 2],
        )
        .first()
        .copied()
        .or(fallback)
    }
}
