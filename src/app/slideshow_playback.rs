//! Context-owned playback order; persistent reader ordinals use the listing.
use super::*;
use crate::settings::ReadingFlow;
use crate::slideshow_shuffle::{Key, ShuffleRound};
use std::sync::atomic::{AtomicU64, Ordering};
#[derive(Clone, Debug)]
pub(crate) struct SlideshowShuffle {
    pub seed: u64,
    pub first: Option<Key>,
    pub last: Option<Key>,
    derived: Option<ShuffleDerived>,
    round_cache: std::cell::RefCell<Option<(u64, Vec<usize>, ShuffleRound, Vec<usize>)>>,
    pub(in crate::app) collection: Option<collection_navigation::CollectionShuffleCache>,
}
#[derive(Clone, Debug)]
struct ShuffleDerived {
    generation: u64,
    recipe: book_materialization::ProjectionRecipe,
    folder: Option<PathBuf>,
    book_root: Option<PathBuf>,
    composed: bool,
    source_kind: PhysicalSourceKind,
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
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .expect("slideshow seed exhausted")
}
impl App {
    fn active_slideshow_order(&self) -> Option<&[usize]> {
        self.slideshow_shuffle
            .as_ref()?
            .derived
            .as_ref()
            .filter(|d| self.slideshow_playing && d.generation == self.items_generation)?
            .order
            .as_deref()
    }
    pub(crate) fn slideshow_shuffle_active(&self) -> bool {
        self.active_slideshow_order().is_some()
    }
    pub(crate) fn viewer_sequence_order(&self) -> &[usize] {
        self.active_slideshow_order()
            .unwrap_or_else(|| self.current_reader_order())
    }
    pub(crate) fn viewer_unit_mode(&self) -> crate::settings::SpreadMode {
        if self.slideshow_shuffle_active() {
            crate::settings::SpreadMode::Single
        } else {
            self.spread_mode
        }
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
    pub(crate) fn begin_slideshow_playback(&mut self, start_idx: usize) -> bool {
        let revision = self.slideshow_sequence_revision;
        let previous_mode = self.viewer_unit_mode();
        let random = self.settings.slideshow_order == crate::settings::SlideshowOrder::Random;
        let eligible = random && self.slideshow_random_eligible();
        let previous = (eligible || self.slideshow_shuffle_active())
            .then(|| self.viewer_sequence_order().to_vec());
        self.slideshow_playing = true;
        self.slideshow_shuffle = if random {
            let seed = fresh_seed();
            let first = if eligible {
                crate::slideshow_shuffle::key_for_index(
                    &self.items,
                    self.current_reader_order(),
                    start_idx,
                )
            } else {
                None
            };
            Some(SlideshowShuffle {
                seed,
                first,
                last: None,
                derived: None,
                collection: None,
                round_cache: Default::default(),
            })
        } else {
            None
        };
        if let Some(previous) = previous {
            self.rebuild_slideshow_sequence(&previous, previous_mode);
        } else if random {
            let derived = self.slideshow_derived(Vec::new(), None);
            self.slideshow_shuffle.as_mut().unwrap().derived = Some(derived);
        }
        revision != self.slideshow_sequence_revision
    }
    pub(crate) fn schedule_next_slideshow_after_begin(&mut self, sequence_changed: bool) {
        let reanchor = sequence_changed
            .then_some(self.continuous_reading_scroll_transition)
            .flatten()
            .filter(|t| {
                matches!(
                    t,
                    ContinuousReadingScrollTransition::AwaitingReanchor { .. }
                )
            });
        self.schedule_next_slideshow_from_now();
        if let Some(reanchor) = reanchor {
            self.continuous_reading_scroll_transition = Some(reanchor);
        }
    }
    pub(crate) fn retire_slideshow_playback(&mut self) {
        let previous_mode = self.viewer_unit_mode();
        let previous = self
            .slideshow_shuffle_active()
            .then(|| self.viewer_sequence_order().to_vec());
        self.slideshow_playing = false;
        self.slideshow_shuffle = None;
        self.slideshow_anchor_idx = None;
        self.continuous_reading_scroll_transition = None;
        self.slideshow_scroll_range_cache = None;
        if let Some(previous) = previous {
            self.adopt_slideshow_sequence_change(&previous, previous_mode);
        }
    }
    pub(crate) fn refresh_slideshow_sequence(&mut self) {
        let previous_mode = self.viewer_unit_mode();
        if !self.slideshow_playing {
            return;
        }
        if self.settings.slideshow_order == crate::settings::SlideshowOrder::List {
            if self.slideshow_shuffle.is_some() {
                let cancelled = self.cancel_active_shuffle_page_moves();
                let previous = self
                    .slideshow_shuffle_active()
                    .then(|| self.viewer_sequence_order().to_vec());
                self.slideshow_shuffle = None;
                if let Some(previous) = previous {
                    self.adopt_slideshow_sequence_change(&previous, previous_mode);
                }
                if cancelled {
                    self.schedule_next_slideshow_from_now();
                }
            }
            return;
        }
        if self.slideshow_shuffle.is_none() {
            let seed = fresh_seed();
            let first = if self.slideshow_random_eligible() {
                self.fullscreen_idx.and_then(|idx| {
                    crate::slideshow_shuffle::key_for_index(
                        &self.items,
                        self.current_reader_order(),
                        idx,
                    )
                })
            } else {
                None
            };
            self.slideshow_shuffle = Some(SlideshowShuffle {
                seed,
                first,
                last: None,
                derived: None,
                collection: None,
                round_cache: Default::default(),
            });
        }
        let shuffle = self.slideshow_shuffle.as_ref().unwrap();
        if shuffle.derived.as_ref().is_some_and(|d| {
            d.generation == self.items_generation
                && d.recipe == self.projection_recipe
                && d.folder == self.current_folder
                && d.book_root == self.settings.book_root
                && d.composed == self.composed_book_layout().is_some()
                && d.source_kind == self.current_physical_source_kind()
                && (d.order.is_none() || d.base == self.current_reader_order())
        }) {
            return;
        }
        if !self.slideshow_shuffle_active() && !self.slideshow_random_eligible() {
            let derived = self.slideshow_derived(Vec::new(), None);
            self.slideshow_shuffle.as_mut().unwrap().derived = Some(derived);
            return;
        }
        let previous = self.viewer_sequence_order().to_vec();
        self.rebuild_slideshow_sequence(&previous, previous_mode);
    }
    fn slideshow_derived(&self, base: Vec<usize>, order: Option<Arc<[usize]>>) -> ShuffleDerived {
        ShuffleDerived {
            generation: self.items_generation,
            recipe: self.projection_recipe.clone(),
            folder: self.current_folder.clone(),
            book_root: self.settings.book_root.clone(),
            composed: self.composed_book_layout().is_some(),
            source_kind: self.current_physical_source_kind(),
            base,
            order,
        }
    }
    fn rebuild_slideshow_sequence(
        &mut self,
        previous: &[usize],
        previous_mode: crate::settings::SpreadMode,
    ) {
        let Some(shuffle) = self.slideshow_shuffle.as_ref() else {
            self.adopt_slideshow_sequence_change(previous, previous_mode);
            return;
        };
        let eligible = self.slideshow_random_eligible();
        let base = if eligible {
            self.current_reader_order().to_vec()
        } else {
            Vec::new()
        };
        let order = eligible.then(|| {
            Arc::from(crate::slideshow_shuffle::ranked_order(
                &self.items,
                &base,
                shuffle.seed,
                shuffle.first,
                shuffle.last,
            ))
        });
        self.slideshow_shuffle.as_mut().unwrap().derived =
            Some(self.slideshow_derived(base, order));
        self.adopt_slideshow_sequence_change(previous, previous_mode);
    }
    fn adopt_slideshow_sequence_change(
        &mut self,
        previous: &[usize],
        previous_mode: crate::settings::SpreadMode,
    ) {
        if previous == self.viewer_sequence_order() && previous_mode == self.viewer_unit_mode() {
            return;
        }

        self.slideshow_sequence_revision = self
            .slideshow_sequence_revision
            .checked_add(1)
            .expect("slideshow sequence revision exhausted");
        self.viewer_navigation_caches.invalidate();
        self.fullscreen_page_layout.clear();
        retire_spread_step(&mut self.spread_step);
        self.close_page_overview();
        self.continuous_reading_scroll_transition = None;
        self.slideshow_scroll_range_cache = None;
        if let Some(idx) = self.fullscreen_idx {
            self.reanchor_continuous_reading_after_view_trim_change(idx);
        }
    }
    pub(crate) fn slideshow_order_for_round(&self, round: ShuffleRound) -> Vec<usize> {
        let base = self.current_reader_order();
        if let Some(shuffle) = self.slideshow_shuffle.as_ref() {
            if let Some((generation, cached_base, cached_round, order)) =
                shuffle.round_cache.borrow().as_ref()
            {
                if *generation == self.items_generation
                    && cached_base == base
                    && *cached_round == round
                {
                    return order.clone();
                }
            }
        }
        let order =
            crate::slideshow_shuffle::ranked_order(&self.items, base, round.seed, None, round.last);
        if let Some(shuffle) = self.slideshow_shuffle.as_ref() {
            *shuffle.round_cache.borrow_mut() =
                Some((self.items_generation, base.to_vec(), round, order.clone()));
        }
        order
    }

    pub(crate) fn next_slideshow_round(&mut self) -> Option<ShuffleRound> {
        if !self.slideshow_shuffle_active() {
            return None;
        }
        let previous = self.fullscreen_idx.and_then(|idx| {
            crate::slideshow_shuffle::key_for_index(&self.items, self.current_reader_order(), idx)
        });
        let shuffle = self.slideshow_shuffle.as_ref()?;
        let (round, order) = crate::slideshow_shuffle::next_round_keyed_with_order(
            &crate::slideshow_shuffle::keyed_items(&self.items, self.current_reader_order()),
            shuffle.seed,
            fresh_seed(),
            previous,
        );
        *shuffle.round_cache.borrow_mut() = Some((
            self.items_generation,
            self.current_reader_order().to_vec(),
            round,
            order,
        ));
        Some(round)
    }

    pub(crate) fn adopt_slideshow_round(&mut self, round: ShuffleRound) {
        if !self.slideshow_playing {
            return;
        }
        if self
            .slideshow_shuffle
            .as_ref()
            .is_none_or(|s| s.seed != round.from_seed)
        {
            return;
        }
        let previous_mode = self.viewer_unit_mode();
        let order = self.slideshow_order_for_round(round);
        let previous = self.viewer_sequence_order().to_vec();
        let base = self.current_reader_order().to_vec();
        let derived = self.slideshow_derived(base, Some(Arc::from(order)));
        let Some(shuffle) = self.slideshow_shuffle.as_mut() else {
            return;
        };
        if shuffle.seed != round.from_seed {
            return;
        }
        shuffle.seed = round.seed;
        shuffle.first = None;
        shuffle.last = round.last;
        shuffle.collection = None;
        shuffle.derived = Some(derived);
        self.adopt_slideshow_sequence_change(&previous, previous_mode);
    }
    pub(crate) fn slideshow_folder_entry_candidate_with_notice(
        &mut self,
        fallback: Option<usize>,
        resume_slideshow: bool,
        explicit_leaf: bool,
    ) -> Option<usize> {
        let candidate =
            self.slideshow_folder_entry_candidate(fallback, resume_slideshow, explicit_leaf);
        if candidate.is_none()
            && resume_slideshow
            && !explicit_leaf
            && self.settings.slideshow_order == crate::settings::SlideshowOrder::Random
            && self.slideshow_random_eligible()
        {
            self.show_feedback_toast(
                "表示できる画像が無いため、スライドショーを停止しました".into(),
            );
        }
        candidate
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
            None,
            None,
        )
        .first()
        .copied()
    }
}
