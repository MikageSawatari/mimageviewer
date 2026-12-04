//! Worker-local exact radius-32 MIH for book similarity queries.
//!
//! The index stores only row indices into immutable [`BaseArray`] and
//! [`SearchSnapshot`] owners. A completed base index can therefore be reused only
//! while the exact same base `Arc` remains mounted. Derived delta postings are
//! replaced as one unpublished generation.

use std::fmt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::similar_search_array::{BaseArray, SearchSnapshot};

const CANCEL_INTERVAL: usize = 1 << 10;
// Tune in one place when comparing the book-query benchmark on the target CPU.
const PREFETCH_DISTANCE: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MihBlock {
    bit_start: usize,
    width: u32,
    radius: u32,
    slot_start: usize,
}

const fn describe_blocks<const N: usize>(widths: [u32; N], radii: [u32; N]) -> [MihBlock; N] {
    let mut blocks = [MihBlock {
        bit_start: 0,
        width: 0,
        radius: 0,
        slot_start: 0,
    }; N];
    let mut bit_start = 0;
    let mut slot_start = 0;
    let mut index = 0;
    while index < N {
        blocks[index] = MihBlock {
            bit_start,
            width: widths[index],
            radius: radii[index],
            slot_start,
        };
        bit_start += widths[index] as usize;
        slot_start += 1usize << widths[index];
        index += 1;
    }
    blocks
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MihLayout {
    blocks: &'static [MihBlock],
}

const SMALL_LAYOUT: MihLayout = MihLayout {
    blocks: &describe_blocks([16; 16], [2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
};
const LARGE_LAYOUT: MihLayout = MihLayout {
    blocks: &describe_blocks(
        [21, 21, 21, 21, 21, 21, 21, 19, 18, 18, 18, 18, 18],
        [2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1],
    ),
};

impl MihLayout {
    fn slot_count(self) -> usize {
        let last = self.blocks.last().expect("nonempty MIH descriptor");
        last.slot_start + (1usize << last.width)
    }

    fn is_valid(self) -> bool {
        let mut bits = 0;
        let mut slots = 0;
        let mut excluded_distance = 0;
        for block in self.blocks {
            if block.bit_start != bits
                || block.slot_start != slots
                || !(1..=21).contains(&block.width)
                || block.radius > 2
            {
                return false;
            }
            bits += block.width as usize;
            slots += 1usize << block.width;
            excluded_distance += block.radius + 1;
        }
        bits == 256 && excluded_distance >= 33
    }
}

/// Choose 13 blocks only when their steady arrays do not exceed the pre-Stage-B
/// arrays, including the old base_marks (one u32 per total base row):
/// `(large_slots + 1) * 4 + 13 * eligible_rows * 4
///  <= (small_slots + 1) * 4 + 16 * eligible_rows * 4 + row_count * 4`.
/// Counts alone determine the choice; checked u64 arithmetic rejects overflow.
fn base_layout(row_count: u64, eligible_rows: u64) -> Result<MihLayout, MihBuildError> {
    let array_bytes = |layout: MihLayout| {
        let slots = u64::try_from(layout.slot_count()).ok()?.checked_add(1)?;
        let blocks = u64::try_from(layout.blocks.len()).ok()?;
        slots
            .checked_mul(4)?
            .checked_add(eligible_rows.checked_mul(blocks)?.checked_mul(4)?)
    };
    let large_bytes = array_bytes(LARGE_LAYOUT).ok_or(MihBuildError::TooManyPostings)?;
    let legacy_bytes = array_bytes(SMALL_LAYOUT)
        .and_then(|bytes| bytes.checked_add(row_count.checked_mul(4)?))
        .ok_or(MihBuildError::TooManyPostings)?;
    Ok(if large_bytes <= legacy_bytes {
        LARGE_LAYOUT
    } else {
        SMALL_LAYOUT
    })
}

fn count_indexed_base_rows(
    base: &BaseArray,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<u64, MihBuildError> {
    if base.len() > u32::MAX as usize {
        return Err(MihBuildError::TooManyRows);
    }
    let mut eligible = 0u64;
    for row in 0..base.len() {
        check_cancelled_at(row, cancelled)?;
        if base.meta(row).expect("base row metadata").quality > 0 {
            eligible = eligible.checked_add(1).ok_or(MihBuildError::TooManyRows)?;
        }
    }
    if cancelled() {
        return Err(MihBuildError::Cancelled);
    }
    Ok(eligible)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MihHit {
    pub(crate) item_id: u64,
    pub(crate) revision: u32,
    pub(crate) signature: [u8; 32],
    pub(crate) distance: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MihVisitControl {
    Continue,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MihVisitCompletion {
    Exhausted,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MihBuildError {
    Cancelled,
    TooManyRows,
    TooManyPostings,
    BucketOverflow,
    IncompatibleBase,
}

impl fmt::Display for MihBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("MIH build cancelled"),
            Self::TooManyRows => f.write_str("MIH row count exceeds u32 address space"),
            Self::TooManyPostings => f.write_str("MIH posting count exceeds u32 address space"),
            Self::BucketOverflow => f.write_str("MIH bucket count overflow"),
            Self::IncompatibleBase => {
                f.write_str("MIH derived snapshot does not share its base owner")
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MihQueryError<E> {
    Cancelled,
    RadiusOutOfRange(u32),
    CorruptIndex,
    Visitor(E),
}

#[derive(Debug)]
struct MihPostings {
    layout: MihLayout,
    offsets: Box<[u32]>,
    rows: Box<[u32]>,
}

impl MihPostings {
    fn build(
        layout: MihLayout,
        row_count: usize,
        mut signature_at: impl FnMut(usize) -> Option<[u8; 32]>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, MihBuildError> {
        if row_count > u32::MAX as usize {
            return Err(MihBuildError::TooManyRows);
        }

        debug_assert!(layout.is_valid());
        let slot_count = layout.slot_count();
        // This single table holds counts, then starts, then filling cursors.
        // Shifting the final cursors right restores starts without a second table.
        let mut offsets = vec![0u32; slot_count + 1];
        let mut eligible = 0u32;
        // Keep random slot accesses within one block's table (at most 8 MiB).
        // signature_at reads immutable rows; only the first block counts them.
        for (block_index, &block) in layout.blocks.iter().enumerate() {
            for row in 0..row_count {
                check_cancelled_at(row, cancelled)?;
                let Some(signature) = signature_at(row) else {
                    continue;
                };
                if block_index == 0 {
                    eligible = eligible.checked_add(1).ok_or(MihBuildError::TooManyRows)?;
                }
                let slot = posting_slot(&signature, block);
                offsets[slot] = offsets[slot]
                    .checked_add(1)
                    .ok_or(MihBuildError::BucketOverflow)?;
            }
        }
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }
        eligible
            .checked_mul(layout.blocks.len() as u32)
            .ok_or(MihBuildError::TooManyPostings)?;

        let mut total = 0u32;
        for (slot, count) in offsets[..slot_count].iter_mut().enumerate() {
            check_cancelled_at(slot, cancelled)?;
            let next = total
                .checked_add(*count)
                .ok_or(MihBuildError::TooManyPostings)?;
            *count = total;
            total = next;
        }
        offsets[slot_count] = total;
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }

        let posting_count = total as usize;
        let mut rows = vec![0u32; posting_count];
        // Each slot belongs to one block, and its rows still arrive in ascending
        // order, so this produces exactly the same rows as row-major filling.
        for &block in layout.blocks {
            for row in 0..row_count {
                check_cancelled_at(row, cancelled)?;
                let Some(signature) = signature_at(row) else {
                    continue;
                };
                let slot = posting_slot(&signature, block);
                let position = offsets[slot] as usize;
                let target = rows
                    .get_mut(position)
                    .ok_or(MihBuildError::TooManyPostings)?;
                *target = row as u32;
                offsets[slot] = offsets[slot]
                    .checked_add(1)
                    .ok_or(MihBuildError::TooManyPostings)?;
            }
        }
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }

        for position in 0..slot_count {
            check_cancelled_at(position, cancelled)?;
            let slot = slot_count - position;
            offsets[slot] = offsets[slot - 1];
        }
        offsets[0] = 0;
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }

        Ok(Self {
            layout,
            offsets: offsets.into_boxed_slice(),
            rows: rows.into_boxed_slice(),
        })
    }

    fn range(&self, block: usize, value: u32) -> Option<&[u32]> {
        let block = self.layout.blocks.get(block)?;
        if value >= 1 << block.width {
            return None;
        }
        let slot = block.slot_start.checked_add(value as usize)?;
        let start = *self.offsets.get(slot)? as usize;
        let end = *self.offsets.get(slot + 1)? as usize;
        self.rows.get(start..end)
    }
}

#[derive(Debug)]
struct BaseMih {
    array: Arc<BaseArray>,
    postings: MihPostings,
}

#[derive(Debug)]
struct DerivedSnapshotMih {
    snapshot: Arc<SearchSnapshot>,
    delta_postings: Option<MihPostings>,
}

#[derive(Debug, Default)]
enum MihCacheState {
    #[default]
    Empty,
    BaseOnly(BaseMih),
    Ready {
        base: BaseMih,
        derived: DerivedSnapshotMih,
    },
}

impl MihCacheState {
    fn ready(base: BaseMih, derived: DerivedSnapshotMih) -> Result<Self, MihBuildError> {
        if !Arc::ptr_eq(&base.array, &derived.snapshot.base) {
            return Err(MihBuildError::IncompatibleBase);
        }
        Ok(Self::Ready { base, derived })
    }
}

/// One worker's single-generation exact MIH cache.
///
/// `clear` is the explicit store-change/shutdown boundary. Origin and scope
/// changes intentionally leave this derived cache available for reuse.
#[derive(Debug, Default)]
pub(crate) struct BookMihRuntime {
    cache: MihCacheState,
    #[cfg(test)]
    phase_probe: Option<Arc<crate::similar_book_query_test_probe::BookQueryTestPhaseProbe>>,
}

impl BookMihRuntime {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn clear(&mut self) {
        self.cache = MihCacheState::Empty;
    }

    #[cfg(test)]
    pub(crate) fn set_test_phase_probe(
        &mut self,
        probe: Arc<crate::similar_book_query_test_probe::BookQueryTestPhaseProbe>,
    ) {
        self.phase_probe = Some(probe);
    }

    #[cfg(test)]
    pub(crate) fn test_phase_probe(
        &self,
    ) -> Option<Arc<crate::similar_book_query_test_probe::BookQueryTestPhaseProbe>> {
        self.phase_probe.clone()
    }

    /// Returns a worker-local candidate for the next snapshot selection.
    ///
    /// Ready generations share their exact snapshot. A cancelled derived build
    /// retains its completed base postings, so `BaseOnly` synthesizes a light
    /// base-sequence snapshot that shares the PDQ rows and copies no postings.
    pub(crate) fn cached_snapshot_candidate(&self) -> Option<Arc<SearchSnapshot>> {
        match &self.cache {
            MihCacheState::Ready { derived, .. } => Some(Arc::clone(&derived.snapshot)),
            MihCacheState::BaseOnly(base) => Some(Arc::new(SearchSnapshot {
                delta: Arc::from([]),
                superseded: vec![0; base.array.len().div_ceil(64)].into(),
                applied_seq: base.array.applied_seq,
                base: Arc::clone(&base.array),
            })),
            MihCacheState::Empty => None,
        }
    }

    /// Exact base allocation whose completed postings can break a snapshot rank tie.
    pub(crate) fn preferred_base(&self) -> Option<&Arc<BaseArray>> {
        match &self.cache {
            MihCacheState::BaseOnly(base) | MihCacheState::Ready { base, .. } => Some(&base.array),
            MihCacheState::Empty => None,
        }
    }

    pub(crate) fn prepare(
        &mut self,
        snapshot: Arc<SearchSnapshot>,
        cancel: &AtomicBool,
    ) -> Result<(), MihBuildError> {
        self.prepare_checked(snapshot, &mut || cancel.load(Ordering::Acquire))
    }

    fn prepare_checked(
        &mut self,
        snapshot: Arc<SearchSnapshot>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(), MihBuildError> {
        self.prepare_checked_inner(snapshot, cancelled, None)
    }

    // Tests can force either constant descriptor without allocating millions of rows.
    #[cfg(test)]
    fn prepare_checked_with_layout(
        &mut self,
        snapshot: Arc<SearchSnapshot>,
        cancelled: &mut impl FnMut() -> bool,
        layout: MihLayout,
    ) -> Result<(), MihBuildError> {
        self.prepare_checked_inner(snapshot, cancelled, Some(layout))
    }

    fn prepare_checked_inner(
        &mut self,
        snapshot: Arc<SearchSnapshot>,
        cancelled: &mut impl FnMut() -> bool,
        forced_layout: Option<MihLayout>,
    ) -> Result<(), MihBuildError> {
        if matches!(
            &self.cache,
            MihCacheState::Ready { base, derived }
                if Arc::ptr_eq(&derived.snapshot, &snapshot)
                    && forced_layout.is_none_or(|layout| base.postings.layout == layout)
        ) {
            return Ok(());
        }

        let previous = std::mem::take(&mut self.cache);
        let base = match previous {
            MihCacheState::BaseOnly(base)
                if Arc::ptr_eq(&base.array, &snapshot.base)
                    && forced_layout.is_none_or(|layout| base.postings.layout == layout) =>
            {
                base
            }
            MihCacheState::Ready { base, derived }
                if Arc::ptr_eq(&base.array, &snapshot.base)
                    && forced_layout.is_none_or(|layout| base.postings.layout == layout) =>
            {
                // Release snapshot-specific memory before allocating the replacement.
                drop(derived);
                base
            }
            previous => {
                // A row index is meaningful only for the exact BaseArray allocation.
                // Drop the old cache before evaluating the new build's allocations.
                drop(previous);
                let layout = match forced_layout {
                    Some(layout) => layout,
                    None => {
                        let eligible = count_indexed_base_rows(&snapshot.base, cancelled)?;
                        let row_count = u64::try_from(snapshot.base.len())
                            .map_err(|_| MihBuildError::TooManyRows)?;
                        base_layout(row_count, eligible)?
                    }
                };
                let postings = MihPostings::build(
                    layout,
                    snapshot.base.len(),
                    |row| {
                        snapshot
                            .base
                            .meta(row)
                            .filter(|meta| meta.quality > 0)
                            .and_then(|_| snapshot.base.signature(row).copied())
                    },
                    cancelled,
                )?;
                BaseMih {
                    array: Arc::clone(&snapshot.base),
                    postings,
                }
            }
        };

        self.cache = MihCacheState::BaseOnly(base);
        let delta_postings = match build_delta_postings(&snapshot, cancelled) {
            Ok(postings) => postings,
            Err(error) => return Err(error),
        };
        let base = match std::mem::take(&mut self.cache) {
            MihCacheState::BaseOnly(base) => base,
            _ => unreachable!("base postings are published before derived build"),
        };
        let derived = DerivedSnapshotMih {
            snapshot,
            delta_postings,
        };
        self.cache = MihCacheState::ready(base, derived)?;
        Ok(())
    }

    #[cfg(test)]
    fn prepare_with_layout(&mut self, snapshot: Arc<SearchSnapshot>, layout: MihLayout) {
        self.prepare_checked_with_layout(snapshot, &mut || false, layout)
            .unwrap();
    }

    pub(crate) fn visit_within<E>(
        &self,
        signature: &[u8; 32],
        radius: u32,
        cancel: &AtomicBool,
        mut visitor: impl FnMut(MihHit) -> Result<MihVisitControl, E>,
    ) -> Result<MihVisitCompletion, MihQueryError<E>> {
        self.visit_within_checked(
            signature,
            radius,
            &mut || cancel.load(Ordering::Acquire),
            &mut visitor,
        )
    }

    fn visit_within_checked<E>(
        &self,
        signature: &[u8; 32],
        radius: u32,
        cancelled: &mut impl FnMut() -> bool,
        visitor: &mut impl FnMut(MihHit) -> Result<MihVisitControl, E>,
    ) -> Result<MihVisitCompletion, MihQueryError<E>> {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("popcnt") {
            // SAFETY: dispatch is once per query, only on a CPU with POPCNT.
            return unsafe { self.visit_within_popcnt(signature, radius, cancelled, visitor) };
        }
        self.visit_within_kernel(signature, radius, cancelled, visitor, hamming256)
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[target_feature(enable = "popcnt")]
    unsafe fn visit_within_popcnt<E>(
        &self,
        signature: &[u8; 32],
        radius: u32,
        cancelled: &mut impl FnMut() -> bool,
        visitor: &mut impl FnMut(MihHit) -> Result<MihVisitControl, E>,
    ) -> Result<MihVisitCompletion, MihQueryError<E>> {
        self.visit_within_kernel(signature, radius, cancelled, visitor, |left, right| {
            // SAFETY: this whole scan is entered only after CPU feature detection.
            unsafe { hamming256_popcnt(left, right) }
        })
    }

    #[inline(always)]
    fn visit_within_kernel<E>(
        &self,
        signature: &[u8; 32],
        radius: u32,
        cancelled: &mut impl FnMut() -> bool,
        visitor: &mut impl FnMut(MihHit) -> Result<MihVisitControl, E>,
        distance_of: impl Fn(&[u8; 32], &[u8; 32]) -> u32 + Copy,
    ) -> Result<MihVisitCompletion, MihQueryError<E>> {
        if radius > 32 {
            return Err(MihQueryError::RadiusOutOfRange(radius));
        }
        let MihCacheState::Ready { base, derived } = &self.cache else {
            return Err(MihQueryError::CorruptIndex);
        };
        if !Arc::ptr_eq(&base.array, &derived.snapshot.base) {
            return Err(MihQueryError::CorruptIndex);
        }

        let base_completion = visit_postings(
            &base.postings,
            signature,
            radius,
            cancelled,
            #[cfg(test)]
            self.phase_probe.as_deref(),
            |row| base.array.signature(row),
            |row| {
                base.array
                    .meta(row)
                    .map(|meta| (meta.item_id, meta.revision))
            },
            |row| !derived.snapshot.base_record_is_superseded(row),
            distance_of,
            visitor,
        )?;
        if base_completion == MihVisitCompletion::Stopped {
            return Ok(base_completion);
        }

        let Some(delta_postings) = &derived.delta_postings else {
            return if cancelled() {
                Err(MihQueryError::Cancelled)
            } else {
                Ok(MihVisitCompletion::Exhausted)
            };
        };
        visit_postings(
            delta_postings,
            signature,
            radius,
            cancelled,
            #[cfg(test)]
            self.phase_probe.as_deref(),
            |row| {
                derived
                    .snapshot
                    .delta
                    .get(row)
                    .and_then(|entry| entry.record.as_ref())
                    .map(|record| &record.signature)
            },
            |row| {
                derived
                    .snapshot
                    .delta
                    .get(row)
                    .and_then(|entry| entry.record.as_ref())
                    .map(|record| (record.item_id, record.revision))
            },
            |_| true,
            distance_of,
            visitor,
        )
    }

    #[cfg(test)]
    fn cache_shape(&self) -> &'static str {
        match self.cache {
            MihCacheState::Empty => "empty",
            MihCacheState::BaseOnly(_) => "base-only",
            MihCacheState::Ready { .. } => "ready",
        }
    }
}

fn build_delta_postings(
    snapshot: &SearchSnapshot,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Option<MihPostings>, MihBuildError> {
    // Deleted and quality-zero entries do not justify even an empty slot table.
    let mut has_live_rows = false;
    for (row, entry) in snapshot.delta.iter().enumerate() {
        check_cancelled_at(row, cancelled)?;
        if entry.record.is_some_and(|record| record.quality > 0) {
            has_live_rows = true;
            break;
        }
    }
    if cancelled() {
        return Err(MihBuildError::Cancelled);
    }
    if !has_live_rows {
        return Ok(None);
    }
    MihPostings::build(
        SMALL_LAYOUT,
        snapshot.delta.len(),
        |row| {
            snapshot.delta[row]
                .record
                .filter(|record| record.quality > 0)
                .map(|record| record.signature)
        },
        cancelled,
    )
    .map(Some)
}

#[inline(always)]
fn visit_postings<'a, E>(
    postings: &MihPostings,
    query: &[u8; 32],
    radius: u32,
    cancelled: &mut impl FnMut() -> bool,
    #[cfg(test)] phase_probe: Option<
        &crate::similar_book_query_test_probe::BookQueryTestPhaseProbe,
    >,
    signature_at: impl Fn(usize) -> Option<&'a [u8; 32]>,
    identity_at: impl Fn(usize) -> Option<(u64, u32)>,
    row_is_live: impl Fn(usize) -> bool,
    distance_of: impl Fn(&[u8; 32], &[u8; 32]) -> u32,
    visitor: &mut impl FnMut(MihHit) -> Result<MihVisitControl, E>,
) -> Result<MihVisitCompletion, MihQueryError<E>> {
    let mut visited_postings = 0usize;
    for block_distance in 0..=2 {
        for (block, &descriptor) in postings.layout.blocks.iter().enumerate() {
            if block_distance > descriptor.radius {
                continue;
            }
            let value = block_value(query, descriptor);
            let mut completion = MihVisitCompletion::Exhausted;
            visit_neighbors(value, descriptor.width, block_distance, |neighbor| {
                if completion == MihVisitCompletion::Stopped {
                    return Ok(());
                }
                if cancelled() {
                    return Err(MihQueryError::Cancelled);
                }
                let rows = postings
                    .range(block, neighbor)
                    .ok_or(MihQueryError::CorruptIndex)?;
                for (position, &row) in rows.iter().enumerate() {
                    visited_postings += 1;
                    if visited_postings % CANCEL_INTERVAL == 0 {
                        #[cfg(test)]
                        if let Some(probe) = phase_probe {
                            probe.checkpoint(
                                crate::similar_book_query_test_probe::BookQueryTestPhase::MihPostingScan,
                            );
                        }
                        if cancelled() {
                            return Err(MihQueryError::Cancelled);
                        }
                    }
                    if let Some(&future_row) = rows.get(position + PREFETCH_DISTANCE) {
                        if let Some(signature) = signature_at(future_row as usize) {
                            prefetch_signature(signature);
                        }
                    }
                    let row = row as usize;
                    let signature = signature_at(row).ok_or(MihQueryError::CorruptIndex)?;
                    let distance = distance_of(query, signature);
                    if distance > radius {
                        continue;
                    }
                    if !row_is_live(row)
                        || !first_matching_block(
                            postings.layout,
                            query,
                            signature,
                            block_distance,
                            block,
                        )
                    {
                        continue;
                    }
                    // Metadata is cold until this row will actually reach the visitor.
                    let (item_id, revision) =
                        identity_at(row).ok_or(MihQueryError::CorruptIndex)?;
                    let hit = MihHit {
                        item_id,
                        revision,
                        signature: *signature,
                        distance,
                    };
                    match visitor(hit).map_err(MihQueryError::Visitor)? {
                        MihVisitControl::Continue => {}
                        MihVisitControl::Stop => {
                            completion = MihVisitCompletion::Stopped;
                            break;
                        }
                    }
                }
                Ok(())
            })?;
            if completion == MihVisitCompletion::Stopped {
                return Ok(completion);
            }
        }
    }
    if cancelled() {
        Err(MihQueryError::Cancelled)
    } else {
        Ok(MihVisitCompletion::Exhausted)
    }
}

fn visit_neighbors<E>(
    value: u32,
    width: u32,
    distance: u32,
    mut visit: impl FnMut(u32) -> Result<(), E>,
) -> Result<(), E> {
    debug_assert!(distance <= 2);
    if distance == 0 {
        visit(value)?;
    } else if distance == 1 {
        for first in 0..width {
            visit(value ^ (1 << first))?;
        }
    } else {
        for first in 0..width {
            for second in first + 1..width {
                visit(value ^ (1 << first) ^ (1 << second))?;
            }
        }
    }
    Ok(())
}

fn posting_slot(signature: &[u8; 32], block: MihBlock) -> usize {
    block.slot_start + block_value(signature, block) as usize
}

fn block_value(signature: &[u8; 32], block: MihBlock) -> u32 {
    // LSB-first, independent of byte/u64 boundaries. At most 21+7 bits are
    // needed; the zero-padded fourth byte handles the end of the signature.
    let byte = block.bit_start / 8;
    let word = u32::from_le_bytes(std::array::from_fn(|offset| {
        signature.get(byte + offset).copied().unwrap_or(0)
    }));
    (word >> (block.bit_start % 8)) & ((1u32 << block.width) - 1)
}

fn first_matching_block(
    layout: MihLayout,
    query: &[u8; 32],
    signature: &[u8; 32],
    block_distance: u32,
    block: usize,
) -> bool {
    // A row occurs in exactly one bucket per block. The lexicographically first
    // (distance, block) within that block's radius owns the hit, independently
    // for base and delta, in O(1) space. Only full-distance hits reach this test.
    // Hit sets/arrays cost memory and time on common pages with many hits.
    layout
        .blocks
        .iter()
        .enumerate()
        .all(|(earlier, &descriptor)| {
            let distance =
                (block_value(query, descriptor) ^ block_value(signature, descriptor)).count_ones();
            distance > descriptor.radius || (distance, earlier) >= (block_distance, block)
        })
}

#[inline(always)]
pub(crate) fn hamming256(left: &[u8; 32], right: &[u8; 32]) -> u32 {
    let word = |bytes: &[u8; 32], offset| {
        u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
    };
    (word(left, 0) ^ word(right, 0)).count_ones()
        + (word(left, 8) ^ word(right, 8)).count_ones()
        + (word(left, 16) ^ word(right, 16)).count_ones()
        + (word(left, 24) ^ word(right, 24)).count_ones()
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "popcnt")]
unsafe fn hamming256_popcnt(left: &[u8; 32], right: &[u8; 32]) -> u32 {
    hamming256(left, right)
}

#[inline]
fn prefetch_signature(signature: &[u8; 32]) {
    #[cfg(all(target_arch = "x86", target_feature = "sse"))]
    use std::arch::x86::{_MM_HINT_T0, _mm_prefetch};
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};

    #[cfg(any(
        target_arch = "x86_64",
        all(target_arch = "x86", target_feature = "sse")
    ))]
    // SAFETY: the pointer comes from a checked row lookup into the immutable
    // snapshot, which outlives this scan. The cfg guarantees baseline SSE.
    unsafe {
        _mm_prefetch(signature.as_ptr().cast(), _MM_HINT_T0);
    }
    #[cfg(not(any(
        target_arch = "x86_64",
        all(target_arch = "x86", target_feature = "sse")
    )))]
    let _ = signature;
}

fn check_cancelled_at(
    position: usize,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), MihBuildError> {
    if position % CANCEL_INTERVAL == 0 && cancelled() {
        Err(MihBuildError::Cancelled)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::convert::Infallible;
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::similar_search_array::{DeltaEntry, SearchRecord};

    fn record(item_id: u64, signature: [u8; 32], quality: u8) -> SearchRecord {
        SearchRecord {
            item_id,
            signature,
            quality,
            revision: item_id as u32 + 10,
        }
    }

    fn snapshot(
        base: Arc<BaseArray>,
        delta: Vec<DeltaEntry>,
        superseded_rows: &[usize],
    ) -> Arc<SearchSnapshot> {
        let mut superseded = vec![0u64; base.len().div_ceil(64)];
        for &row in superseded_rows {
            superseded[row / 64] |= 1u64 << (row % 64);
        }
        Arc::new(SearchSnapshot {
            applied_seq: base.applied_seq + delta.len() as u64,
            base,
            delta: delta.into(),
            superseded: superseded.into(),
        })
    }

    fn base(records: Vec<SearchRecord>, seq: u64) -> Arc<BaseArray> {
        Arc::new(BaseArray::from_records(records, [7; 16], seq))
    }

    fn signature_with_bits(bits: &[usize]) -> [u8; 32] {
        let mut signature = [0u8; 32];
        for &bit in bits {
            signature[bit / 8] |= 1 << (bit % 8);
        }
        signature
    }

    fn query_all(
        runtime: &mut BookMihRuntime,
        signature: &[u8; 32],
        radius: u32,
    ) -> Result<Vec<MihHit>, MihQueryError<Infallible>> {
        let mut hits = Vec::new();
        let completion =
            runtime.visit_within(signature, radius, &AtomicBool::new(false), |hit| {
                hits.push(hit);
                Ok(MihVisitControl::Continue)
            })?;
        assert_eq!(completion, MihVisitCompletion::Exhausted);
        hits.sort_by_key(|hit| hit.item_id);
        Ok(hits)
    }

    fn bytewise_hamming_reference(left: &[u8; 32], right: &[u8; 32]) -> u32 {
        left.iter()
            .zip(right)
            .map(|(left, right)| (left ^ right).count_ones())
            .sum()
    }

    fn book_mih_brute_hits(
        snapshot: &SearchSnapshot,
        query: &[u8; 32],
        radius: u32,
    ) -> Vec<MihHit> {
        let mut hits = snapshot
            .base
            .iter()
            .enumerate()
            .filter(|(row, record)| record.quality > 0 && !snapshot.base_record_is_superseded(*row))
            .map(|(_, record)| record)
            .chain(
                snapshot
                    .delta
                    .iter()
                    .filter_map(|entry| entry.record)
                    .filter(|record| record.quality > 0),
            )
            .filter_map(|record| {
                let distance = bytewise_hamming_reference(query, &record.signature);
                (distance <= radius).then_some(MihHit {
                    item_id: record.item_id,
                    revision: record.revision,
                    signature: record.signature,
                    distance,
                })
            })
            .collect::<Vec<_>>();
        hits.sort_by_key(|hit| hit.item_id);
        hits
    }

    // Independent de-duplication: mark every posting before looking up the
    // record, using the Stage C shell order and bytewise distance.
    fn book_mih_marks_reference(
        runtime: &BookMihRuntime,
        query: &[u8; 32],
        radius: u32,
        stop_after: Option<usize>,
    ) -> (Vec<MihHit>, MihVisitCompletion) {
        let MihCacheState::Ready { base, derived } = &runtime.cache else {
            panic!("reference requires ready postings");
        };
        let mut hits = Vec::new();
        for (postings, row_count, is_base) in [
            (Some(&base.postings), base.array.len(), true),
            (
                derived.delta_postings.as_ref(),
                derived.snapshot.delta.len(),
                false,
            ),
        ] {
            let Some(postings) = postings else { continue };
            let mut marks = vec![false; row_count];
            for block_distance in 0..=2 {
                for (block, &descriptor) in postings.layout.blocks.iter().enumerate() {
                    if block_distance > descriptor.radius {
                        continue;
                    }
                    let stopped = visit_neighbors(
                        block_value(query, descriptor),
                        descriptor.width,
                        block_distance,
                        |neighbor| {
                            for &row in postings.range(block, neighbor).unwrap() {
                                let row = row as usize;
                                if marks[row] {
                                    continue;
                                }
                                marks[row] = true;
                                let record = if is_base {
                                    if derived.snapshot.base_record_is_superseded(row) {
                                        None
                                    } else {
                                        base.array.record(row)
                                    }
                                } else {
                                    derived.snapshot.delta[row]
                                        .record
                                        .filter(|record| record.quality > 0)
                                };
                                let Some(record) = record else { continue };
                                let distance = bytewise_hamming_reference(query, &record.signature);
                                if distance <= radius {
                                    hits.push(MihHit {
                                        item_id: record.item_id,
                                        revision: record.revision,
                                        signature: record.signature,
                                        distance,
                                    });
                                    if stop_after == Some(hits.len()) {
                                        return Err(());
                                    }
                                }
                            }
                            Ok(())
                        },
                    );
                    if stopped.is_err() {
                        return (hits, MihVisitCompletion::Stopped);
                    }
                }
            }
        }
        (hits, MihVisitCompletion::Exhausted)
    }

    fn random_u64(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    fn random_signature(state: &mut u64) -> [u8; 32] {
        let mut signature = [0; 32];
        for chunk in signature.chunks_exact_mut(8) {
            chunk.copy_from_slice(&random_u64(state).to_le_bytes());
        }
        signature
    }

    fn randomly_flipped(signature: [u8; 32], count: usize, state: &mut u64) -> [u8; 32] {
        let mut bits = (0..256).collect::<Vec<_>>();
        let mut result = signature;
        for index in 0..count {
            let chosen = index + random_u64(state) as usize % (256 - index);
            bits.swap(index, chosen);
            let bit = bits[index];
            result[bit / 8] ^= 1 << (bit % 8);
        }
        result
    }

    // The previous row-major count/fill algorithm, independent of the product
    // builder's block-major traversal. No cancellation is needed by this oracle.
    fn book_mih_row_major_postings_reference(
        layout: MihLayout,
        row_count: usize,
        signature_at: impl Fn(usize) -> Option<[u8; 32]>,
    ) -> MihPostings {
        let slot_count = layout.slot_count();
        let mut offsets = vec![0u32; slot_count + 1];
        for row in 0..row_count {
            let Some(signature) = signature_at(row) else {
                continue;
            };
            for &block in layout.blocks {
                let slot = posting_slot(&signature, block);
                offsets[slot] = offsets[slot].checked_add(1).unwrap();
            }
        }
        let mut total = 0u32;
        for count in &mut offsets[..slot_count] {
            let next = total.checked_add(*count).unwrap();
            *count = total;
            total = next;
        }
        offsets[slot_count] = total;
        let mut rows = vec![0u32; total as usize];
        for row in 0..row_count {
            let Some(signature) = signature_at(row) else {
                continue;
            };
            for &block in layout.blocks {
                let slot = posting_slot(&signature, block);
                rows[offsets[slot] as usize] = row as u32;
                offsets[slot] = offsets[slot].checked_add(1).unwrap();
            }
        }
        offsets.copy_within(..slot_count, 1);
        offsets[0] = 0;
        MihPostings {
            layout,
            offsets: offsets.into_boxed_slice(),
            rows: rows.into_boxed_slice(),
        }
    }

    #[test]
    fn book_mih_block_major_postings_match_row_major_with_random_base_delta() {
        let mut state = 0x79ab_cdef_0123_4567;
        let records = (0..CANCEL_INTERVAL + 73)
            .map(|row| {
                let signature = if row % 7 < 2 {
                    [0; 32] // duplicates, including both quality-zero and live rows
                } else {
                    random_signature(&mut state)
                };
                record(row as u64 + 1, signature, u8::from(row % 5 != 0))
            })
            .collect();
        let array = base(records, 0);
        let delta = (0..97)
            .map(|row| DeltaEntry {
                item_id: row as u64 + 1,
                seq: row as u64 + 1,
                record: (row % 4 != 0).then(|| {
                    record(
                        row as u64 + 1,
                        if row % 3 == 0 {
                            [0; 32]
                        } else {
                            random_signature(&mut state)
                        },
                        u8::from(row % 5 != 0),
                    )
                }),
            })
            .collect::<Vec<_>>();
        let superseded = (0..delta.len()).collect::<Vec<_>>();
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let expected_base = book_mih_row_major_postings_reference(layout, array.len(), |row| {
                array
                    .meta(row)
                    .filter(|meta| meta.quality > 0)
                    .and_then(|_| array.signature(row).copied())
            });
            let mut runtime = BookMihRuntime::new();
            for with_delta in [false, true] {
                let snapshot = snapshot(
                    Arc::clone(&array),
                    if with_delta {
                        delta.clone()
                    } else {
                        Vec::new()
                    },
                    if with_delta { &superseded } else { &[] },
                );
                runtime.prepare_with_layout(snapshot, layout);
                let MihCacheState::Ready { base, derived } = &runtime.cache else {
                    panic!("ready postings");
                };
                assert!(
                    base.postings.offsets.as_ref() == expected_base.offsets.as_ref(),
                    "base offsets, layout={layout:?}, delta={with_delta}"
                );
                assert!(
                    base.postings.rows.as_ref() == expected_base.rows.as_ref(),
                    "base rows, layout={layout:?}, delta={with_delta}"
                );
                if !with_delta {
                    assert!(derived.delta_postings.is_none());
                    continue;
                }
                let actual_delta = derived.delta_postings.as_ref().unwrap();
                let expected_delta = book_mih_row_major_postings_reference(
                    SMALL_LAYOUT,
                    derived.snapshot.delta.len(),
                    |row| {
                        derived.snapshot.delta[row]
                            .record
                            .filter(|record| record.quality > 0)
                            .map(|record| record.signature)
                    },
                );
                assert!(
                    actual_delta.offsets.as_ref() == expected_delta.offsets.as_ref(),
                    "delta offsets, base layout={layout:?}"
                );
                assert!(
                    actual_delta.rows.as_ref() == expected_delta.rows.as_ref(),
                    "delta rows, base layout={layout:?}"
                );
            }
        }
    }

    #[test]
    fn book_mih_order_stop_and_brute_force_match_with_random_base_delta() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let mut state = 0x0123_4567_89ab_cdef;
            let queries = std::iter::once([0; 32])
                .chain((0..4).map(|_| random_signature(&mut state)))
                .collect::<Vec<_>>();
            let mut records = Vec::new();
            let mut delta = Vec::new();
            let mut superseded_rows = Vec::new();
            for query in &queries {
                for index in 0..160 {
                    let distance = match index % 8 {
                        0 | 1 => 0, // repeated signatures are separate rows
                        2 => 32,
                        3 => 33,
                        _ => (random_u64(&mut state) % 41) as usize,
                    };
                    let signature = randomly_flipped(*query, distance, &mut state);
                    let row = records.len();
                    let item_id = row as u64 + 1;
                    records.push(record(item_id, signature, u8::from(index % 13 != 0)));
                    if index % 11 == 0 {
                        superseded_rows.push(row);
                        let replacement = (index % 22 != 0)
                            .then(|| record(item_id, signature, u8::from(index % 33 != 0)));
                        delta.push(DeltaEntry {
                            item_id,
                            seq: delta.len() as u64 + 1,
                            record: replacement,
                        });
                    }
                    // Additional delta-only live, quality-zero and deleted rows.
                    if index % 5 == 0 {
                        let item_id = 10_000 + delta.len() as u64;
                        delta.push(DeltaEntry {
                            item_id,
                            seq: delta.len() as u64 + 1,
                            record: (index % 15 != 0)
                                .then(|| record(item_id, signature, u8::from(index % 10 != 0))),
                        });
                    }
                }
            }
            // Force each possible first block at the radius-32 boundary: block 0
            // is distance 3, all later blocks distance 2 except one at distance 1.
            for rescue in 1..SMALL_LAYOUT.blocks.len() {
                let bits = [0, 1, 2]
                    .into_iter()
                    .chain((1..SMALL_LAYOUT.blocks.len()).flat_map(|block| {
                        [
                            Some(block * 16),
                            (block != rescue).then_some(block * 16 + 1),
                        ]
                        .into_iter()
                        .flatten()
                    }))
                    .collect::<Vec<_>>();
                records.push(record(
                    20_000 + rescue as u64,
                    signature_with_bits(&bits),
                    1,
                ));
            }
            let base = base(records, 0);
            for with_delta in [false, true] {
                let snapshot = snapshot(
                    Arc::clone(&base),
                    if with_delta {
                        delta.clone()
                    } else {
                        Vec::new()
                    },
                    &superseded_rows,
                );
                let mut runtime = BookMihRuntime::new();
                runtime.prepare_with_layout(Arc::clone(&snapshot), layout);
                for query in &queries {
                    for radius in [0, 1, 2, 15, 31, 32] {
                        let full = book_mih_marks_reference(&runtime, query, radius, None);
                        let mut sorted = full.0.clone();
                        sorted.sort_by_key(|hit| hit.item_id);
                        assert_eq!(sorted, book_mih_brute_hits(&snapshot, query, radius));
                        assert!(
                            sorted
                                .windows(2)
                                .all(|pair| pair[0].item_id != pair[1].item_id)
                        );
                        for stop_after in [
                            None,
                            Some(1),
                            Some(2),
                            Some(9),
                            Some(full.0.len()),
                            Some(full.0.len() + 1),
                        ] {
                            let expected =
                                book_mih_marks_reference(&runtime, query, radius, stop_after);
                            // Exercise generic scan even on POPCNT machines, as well
                            // as the production dispatch (POPCNT when available).
                            for generic in [true, false] {
                                let mut hits = Vec::new();
                                let mut visitor = |hit| {
                                    hits.push(hit);
                                    Ok::<_, Infallible>(if stop_after == Some(hits.len()) {
                                        MihVisitControl::Stop
                                    } else {
                                        MihVisitControl::Continue
                                    })
                                };
                                let completion = if generic {
                                    runtime.visit_within_kernel(
                                        query,
                                        radius,
                                        &mut || false,
                                        &mut visitor,
                                        hamming256,
                                    )
                                } else {
                                    runtime.visit_within_checked(
                                        query,
                                        radius,
                                        &mut || false,
                                        &mut visitor,
                                    )
                                }
                                .unwrap();
                                assert_eq!(
                                    (hits, completion),
                                    expected,
                                    "delta={with_delta}, radius={radius}, stop={stop_after:?}, generic={generic}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn book_mih_hamming_generic_and_popcnt_match_bytewise_random_and_boundaries() {
        let mut state = 0xfedc_ba98_7654_3210;
        for pair in 0..8192 {
            let left = random_signature(&mut state);
            let right = if pair < 4096 {
                random_signature(&mut state)
            } else {
                randomly_flipped(left, [0, 32, 33, 256][pair % 4], &mut state)
            };
            let expected = bytewise_hamming_reference(&left, &right);
            if pair >= 4096 {
                assert_eq!(expected, [0, 32, 33, 256][pair % 4] as u32);
            }
            assert_eq!(hamming256(&left, &right), expected);
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            if std::is_x86_feature_detected!("popcnt") {
                // SAFETY: the test also checks CPU support before calling.
                assert_eq!(unsafe { hamming256_popcnt(&left, &right) }, expected);
            }
        }
    }

    #[test]
    fn book_mih_soa_metadata_is_read_only_for_emitted_hits() {
        let records = vec![
            record(1, [0; 32], 1),
            record(2, signature_with_bits(&(0..33).collect::<Vec<_>>()), 1),
            record(3, [0; 32], 1), // superseded
            record(4, [0; 32], 0), // not indexed
            record(5, [0; 32], 1), // same signature, different row
        ];
        let snapshot = snapshot(base(records, 0), Vec::new(), &[2]);
        let mut runtime = BookMihRuntime::new();
        runtime.prepare(snapshot, &AtomicBool::new(false)).unwrap();
        let MihCacheState::Ready { base, derived } = &runtime.cache else {
            panic!("expected ready postings");
        };
        for stop in [false, true] {
            let metadata_reads = std::cell::Cell::new(0);
            let mut hits = Vec::new();
            let completion = visit_postings(
                &base.postings,
                &[0; 32],
                32,
                &mut || false,
                None,
                |row| base.array.signature(row),
                |row| {
                    metadata_reads.set(metadata_reads.get() + 1);
                    base.array
                        .meta(row)
                        .map(|meta| (meta.item_id, meta.revision))
                },
                |row| !derived.snapshot.base_record_is_superseded(row),
                hamming256,
                &mut |hit| {
                    hits.push(hit.item_id);
                    Ok::<_, Infallible>(if stop {
                        MihVisitControl::Stop
                    } else {
                        MihVisitControl::Continue
                    })
                },
            )
            .unwrap();
            assert_eq!(metadata_reads.get(), hits.len());
            assert_eq!(hits, if stop { vec![1] } else { vec![1, 5] });
            assert_eq!(
                completion,
                if stop {
                    MihVisitCompletion::Stopped
                } else {
                    MihVisitCompletion::Exhausted
                }
            );
        }
    }

    #[test]
    fn book_mih_exact_radius32_matches_brute_force_and_excludes_distance33() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let mut records = Vec::new();
            for item_id in 1..=192u64 {
                let mut signature = [0u8; 32];
                let mut state = item_id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                for byte in &mut signature {
                    state ^= state << 7;
                    state ^= state >> 9;
                    state ^= state << 8;
                    *byte = state as u8;
                }
                records.push(record(item_id, signature, 1));
            }
            records.push(record(1000, signature_with_bits(&[]), 1));
            records.push(record(
                1001,
                signature_with_bits(&(0..32).collect::<Vec<_>>()),
                1,
            ));
            records.push(record(
                1002,
                signature_with_bits(&(0..33).collect::<Vec<_>>()),
                1,
            ));
            let all_blocks_distance_two = (0..SMALL_LAYOUT.blocks.len())
                .flat_map(|block| [block * 16, block * 16 + 1])
                .collect::<Vec<_>>();
            records.push(record(
                1100,
                signature_with_bits(&all_blocks_distance_two),
                1,
            ));
            for rescue_block in 1..SMALL_LAYOUT.blocks.len() {
                let mut bits = vec![0, 1, 2];
                for block in 1..SMALL_LAYOUT.blocks.len() {
                    bits.push(block * 16);
                    if block != rescue_block {
                        bits.push(block * 16 + 1);
                    }
                }
                assert_eq!(bits.len(), 32);
                records.push(record(
                    1100 + rescue_block as u64,
                    signature_with_bits(&bits),
                    1,
                ));
            }
            let no_rescue_distance_33 = std::iter::once(0)
                .chain(std::iter::once(1))
                .chain(std::iter::once(2))
                .chain(
                    (1..SMALL_LAYOUT.blocks.len()).flat_map(|block| [block * 16, block * 16 + 1]),
                )
                .collect::<Vec<_>>();
            records.push(record(1200, signature_with_bits(&no_rescue_distance_33), 1));
            let base = base(records, 0);
            let snapshot = snapshot(base, Vec::new(), &[]);
            let mut runtime = BookMihRuntime::new();
            runtime.prepare_with_layout(Arc::clone(&snapshot), layout);

            for query in [
                [0u8; 32],
                *snapshot.base.signature(17).unwrap(),
                *snapshot.base.signature(91).unwrap(),
            ] {
                let actual = query_all(&mut runtime, &query, 32).unwrap();
                let expected = snapshot
                    .base
                    .iter()
                    .filter(|record| hamming256(&query, &record.signature) <= 32)
                    .map(|record| record.item_id)
                    .collect::<Vec<_>>();
                assert_eq!(
                    actual.iter().map(|hit| hit.item_id).collect::<Vec<_>>(),
                    expected
                );
                for hit in &actual {
                    let record = snapshot
                        .base
                        .iter()
                        .find(|record| record.item_id == hit.item_id)
                        .expect("each MIH hit must retain its source record");
                    assert_eq!(hit.signature, record.signature);
                }
            }

            let zero_hits = query_all(&mut runtime, &[0; 32], 32).unwrap();
            assert!(zero_hits.iter().any(|hit| hit.item_id == 1001));
            assert!(!zero_hits.iter().any(|hit| hit.item_id == 1002));
            assert!(zero_hits.iter().any(|hit| hit.item_id == 1100));
            for rescue_block in 1..SMALL_LAYOUT.blocks.len() {
                assert!(
                    zero_hits
                        .iter()
                        .any(|hit| hit.item_id == 1100 + rescue_block as u64),
                    "block {rescue_block} must rescue its only distance-one projection"
                );
            }
            assert!(!zero_hits.iter().any(|hit| hit.item_id == 1200));
        }
    }

    #[test]
    fn book_mih_base_layout_legacy_capacity_boundary_and_checked_overflow() {
        // The fixed tables differ by 61,865,984 bytes. Each fully indexed row
        // saves 12 posting bytes plus the legacy 4-byte mark: equality here.
        let equal_rows = 3_866_624;
        assert_eq!(base_layout(equal_rows, equal_rows), Ok(LARGE_LAYOUT));
        assert_eq!(
            base_layout(equal_rows - 1, equal_rows - 1),
            Ok(SMALL_LAYOUT)
        );
        // Three extra total rows trade exactly for one fewer indexed row.
        assert_eq!(
            base_layout(equal_rows + 3, equal_rows - 1),
            Ok(LARGE_LAYOUT)
        );
        assert_eq!(
            base_layout(equal_rows + 3, equal_rows - 2),
            Ok(SMALL_LAYOUT)
        );
        assert_eq!(
            base_layout(equal_rows + 2, equal_rows - 1),
            Ok(SMALL_LAYOUT)
        );
        assert_eq!(base_layout(4_662_417, 4_662_417), Ok(LARGE_LAYOUT));
        assert_eq!(base_layout(1 << 21, 3), Ok(SMALL_LAYOUT));
        assert_eq!(base_layout(4_662_417, 3), Ok(SMALL_LAYOUT));
        assert_eq!(
            base_layout(u64::MAX, 0),
            Err(MihBuildError::TooManyPostings)
        );
        assert_eq!(
            base_layout(u64::MAX, u64::MAX),
            Err(MihBuildError::TooManyPostings)
        );
    }

    #[test]
    fn book_mih_base_layout_counts_quality_and_cancels_before_publication() {
        let row_count = 2 * CANCEL_INTERVAL + 1;
        let array = base(
            (0..row_count)
                .map(|row| {
                    record(
                        row as u64 + 1,
                        [0; 32],
                        u8::from(row % CANCEL_INTERVAL == 0),
                    )
                })
                .collect(),
            0,
        );
        let eligible = count_indexed_base_rows(&array, &mut || false).unwrap();
        assert_eq!(eligible, 3);
        assert_eq!(base_layout(4_662_417, eligible), Ok(SMALL_LAYOUT));
        // Superseded quality-positive rows still belong to the base postings.
        let target_snapshot = snapshot(array, Vec::new(), &[0]);
        let checkpoints = row_count.div_ceil(CANCEL_INTERVAL) + 1;
        for cancel_at in 0..checkpoints {
            let mut runtime = BookMihRuntime::new();
            // A different old base must be retired even if the counting pass cancels.
            runtime
                .prepare(
                    snapshot(base(vec![record(9000, [0; 32], 1)], 0), Vec::new(), &[]),
                    &AtomicBool::new(false),
                )
                .unwrap();
            let mut calls = 0;
            let result = runtime.prepare_checked(Arc::clone(&target_snapshot), &mut || {
                let cancel = calls == cancel_at;
                calls += 1;
                cancel
            });
            assert_eq!(result, Err(MihBuildError::Cancelled));
            assert_eq!(runtime.cache_shape(), "empty");
            runtime
                .prepare(Arc::clone(&target_snapshot), &AtomicBool::new(false))
                .unwrap();
            assert_eq!(
                query_all(&mut runtime, &[0; 32], 32).unwrap(),
                book_mih_brute_hits(&target_snapshot, &[0; 32], 32)
            );
        }
    }

    #[test]
    fn book_mih_base_layout_reuses_completed_base_without_recounting() {
        let base = base(vec![record(1, [0; 32], 1)], 0);
        let first = snapshot(Arc::clone(&base), Vec::new(), &[]);
        let second = snapshot(base, Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime.prepare(first, &AtomicBool::new(false)).unwrap();
        let mut checks = 0;
        runtime
            .prepare_checked(Arc::clone(&second), &mut || {
                checks += 1;
                false
            })
            .unwrap();
        // Only the empty delta's terminal check; no base counting or rebuilding.
        assert_eq!(checks, 1);
        runtime
            .prepare_checked(second, &mut || panic!("ready snapshot needs no rebuild"))
            .unwrap();
    }

    #[test]
    fn book_mih_descriptors_and_bit_extraction() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            assert!(layout.is_valid());
            assert_eq!(layout.blocks.iter().map(|b| b.width).sum::<u32>(), 256);
            assert!(layout.blocks.iter().all(|b| b.radius <= 2));
            assert!(layout.blocks.iter().map(|b| b.radius + 1).sum::<u32>() >= 33);
            let mut state = 0x9876_5432_1234_5678;
            // Single-bit fixtures cover every side of byte/u64/block boundaries.
            for signature in (0..256)
                .map(|bit| signature_with_bits(&[bit]))
                .chain((0..64).map(|_| random_signature(&mut state)))
            {
                for &block in layout.blocks {
                    let expected = (0..block.width).fold(0u32, |value, bit| {
                        let source = block.bit_start + bit as usize;
                        value | (u32::from((signature[source / 8] >> (source % 8)) & 1) << bit)
                    });
                    assert_eq!(block_value(&signature, block), expected);
                }
            }
        }
        assert_eq!(SMALL_LAYOUT.slot_count(), 1_048_576);
        assert_eq!(LARGE_LAYOUT.slot_count(), 16_515_072);
    }

    fn only_matching_signature(
        layout: MihLayout,
        rescue: usize,
        distance: u32,
        anchor: u32,
    ) -> [u8; 32] {
        let bits = layout
            .blocks
            .iter()
            .enumerate()
            .flat_map(|(index, block)| {
                let count = if index == rescue {
                    distance
                } else {
                    block.radius + 1
                };
                (0..count)
                    .map(move |offset| block.bit_start + ((anchor + offset) % block.width) as usize)
            })
            .collect::<Vec<_>>();
        signature_with_bits(&bits)
    }

    #[test]
    fn book_mih_large_radius32_unique_rescue_at_every_block_bit_and_distance33_excluded() {
        let layout = LARGE_LAYOUT;
        let mut records = Vec::new();
        for (rescue, block) in layout.blocks.iter().enumerate() {
            for anchor in 0..block.width {
                let signature = only_matching_signature(layout, rescue, block.radius, anchor);
                assert_eq!(bytewise_hamming_reference(&[0; 32], &signature), 32);
                records.push(record(records.len() as u64 + 1, signature, 1));
                let excluded = only_matching_signature(layout, rescue, block.radius + 1, anchor);
                assert_eq!(bytewise_hamming_reference(&[0; 32], &excluded), 33);
                records.push(record(records.len() as u64 + 1, excluded, 1));
            }
        }
        let snapshot = snapshot(base(records, 0), Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime.prepare_with_layout(Arc::clone(&snapshot), layout);
        let hits = query_all(&mut runtime, &[0; 32], 32).unwrap();
        assert_eq!(hits, book_mih_brute_hits(&snapshot, &[0; 32], 32));
        assert_eq!(hits.len(), 256);
        assert!(hits.iter().all(|hit| hit.item_id % 2 == 1));
    }

    #[test]
    fn book_mih_scan_visits_all_distance_zero_before_one_before_two() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let last = layout.blocks.len() - 1;
            let records = vec![
                record(1, only_matching_signature(layout, 0, 2, 0), 1),
                record(2, only_matching_signature(layout, last, 0, 0), 1),
                record(3, only_matching_signature(layout, last, 1, 0), 1),
            ];
            let mut runtime = BookMihRuntime::new();
            runtime.prepare_with_layout(snapshot(base(records, 0), Vec::new(), &[]), layout);
            let mut order = Vec::new();
            runtime
                .visit_within(&[0; 32], 32, &AtomicBool::new(false), |hit| {
                    order.push(hit.item_id);
                    Ok::<_, Infallible>(MihVisitControl::Continue)
                })
                .unwrap();
            assert_eq!(order, [2, 3, 1]);
        }
    }

    #[test]
    fn book_mih_empty_or_ineligible_delta_has_no_postings_or_bucket_scan() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let base = base(vec![record(1, [0; 32], 0)], 0);
            let mut runtime = BookMihRuntime::new();
            for delta in [
                Vec::new(),
                vec![
                    DeltaEntry {
                        item_id: 2,
                        seq: 1,
                        record: None,
                    },
                    DeltaEntry {
                        item_id: 3,
                        seq: 2,
                        record: Some(record(3, [0; 32], 0)),
                    },
                ],
            ] {
                runtime.prepare_with_layout(snapshot(Arc::clone(&base), delta, &[]), layout);
                let MihCacheState::Ready { derived, .. } = &runtime.cache else {
                    panic!("ready")
                };
                assert!(derived.delta_postings.is_none());
                let mut checks = 0;
                let completion = runtime
                    .visit_within_checked(
                        &[0; 32],
                        32,
                        &mut || {
                            checks += 1;
                            false
                        },
                        &mut |_| -> Result<_, Infallible> { panic!("no eligible rows") },
                    )
                    .unwrap();
                assert_eq!(completion, MihVisitCompletion::Exhausted);
                let buckets = layout
                    .blocks
                    .iter()
                    .map(|block| {
                        1 + if block.radius >= 1 { block.width } else { 0 }
                            + if block.radius == 2 {
                                block.width * (block.width - 1) / 2
                            } else {
                                0
                            }
                    })
                    .sum::<u32>();
                // Every base bucket, base completion, and the empty-delta terminal check.
                assert_eq!(checks, buckets + 2);
            }
            runtime.prepare_with_layout(
                snapshot(
                    base,
                    vec![DeltaEntry {
                        item_id: 2,
                        seq: 3,
                        record: Some(record(2, [0; 32], 1)),
                    }],
                    &[],
                ),
                layout,
            );
            let MihCacheState::Ready { derived, .. } = &runtime.cache else {
                panic!("ready")
            };
            assert_eq!(
                derived.delta_postings.as_ref().unwrap().layout,
                SMALL_LAYOUT
            );
            assert_eq!(query_all(&mut runtime, &[0; 32], 32).unwrap().len(), 1);
        }
    }

    #[test]
    fn book_mih_cancel_each_build_phase_never_publishes_partial_postings() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let row_count = CANCEL_INTERVAL + 1;
            let row_checks_per_block = row_count.div_ceil(CANCEL_INTERVAL);
            let row_checks = row_checks_per_block * layout.blocks.len();
            let slot_checks = layout.slot_count().div_ceil(CANCEL_INTERVAL);
            let prefix = row_checks + 1;
            let fill = prefix + slot_checks + 1;
            let restore = fill + row_checks + 1;
            let snapshot = snapshot(
                base(
                    (0..row_count)
                        .map(|row| record(row as u64 + 1, [row as u8; 32], 1))
                        .collect(),
                    0,
                ),
                Vec::new(),
                &[],
            );
            for cancel_at in [
                1,
                row_checks_per_block + 1,
                prefix + 1,
                fill + 1,
                fill + row_checks_per_block + 1,
                restore + 1,
                restore + slot_checks,
            ] {
                let mut calls = 0;
                let mut runtime = BookMihRuntime::new();
                let result = runtime.prepare_checked_with_layout(
                    Arc::clone(&snapshot),
                    &mut || {
                        let cancel = calls == cancel_at;
                        calls += 1;
                        cancel
                    },
                    layout,
                );
                assert_eq!(
                    result,
                    Err(MihBuildError::Cancelled),
                    "checkpoint {cancel_at}"
                );
                assert_eq!(runtime.cache_shape(), "empty");
            }
        }
    }

    #[test]
    fn book_mih_cancel_each_delta_build_phase_retains_only_completed_base() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let base = base(vec![record(1, [0; 32], 1)], 0);
            let mut runtime = BookMihRuntime::new();
            runtime.prepare_with_layout(snapshot(Arc::clone(&base), Vec::new(), &[]), layout);
            let base_rows_ptr = match &runtime.cache {
                MihCacheState::Ready { base, .. } => base.postings.rows.as_ptr(),
                _ => panic!("ready base"),
            };
            let row_count = CANCEL_INTERVAL + 1;
            let delta = (0..row_count)
                .map(|row| DeltaEntry {
                    item_id: row as u64 + 2,
                    seq: row as u64 + 1,
                    record: Some(record(row as u64 + 2, [0; 32], 1)),
                })
                .collect();
            let snapshot = snapshot(base, delta, &[]);
            // Two preflight checks find the first live delta row; the remaining
            // checkpoints are the same four phases as the base builder.
            let row_checks_per_block = row_count.div_ceil(CANCEL_INTERVAL);
            let row_checks = row_checks_per_block * SMALL_LAYOUT.blocks.len();
            let slot_checks = SMALL_LAYOUT.slot_count().div_ceil(CANCEL_INTERVAL);
            let prefix = 2 + row_checks + 1;
            let fill = prefix + slot_checks + 1;
            let restore = fill + row_checks + 1;
            for cancel_at in [
                3,
                2 + row_checks_per_block + 1,
                prefix + 1,
                fill + 1,
                fill + row_checks_per_block + 1,
                restore + 1,
                restore + slot_checks,
            ] {
                let mut calls = 0;
                let result = runtime.prepare_checked_with_layout(
                    Arc::clone(&snapshot),
                    &mut || {
                        let cancel = calls == cancel_at;
                        calls += 1;
                        cancel
                    },
                    layout,
                );
                assert_eq!(
                    result,
                    Err(MihBuildError::Cancelled),
                    "checkpoint {cancel_at}"
                );
                let MihCacheState::BaseOnly(retained) = &runtime.cache else {
                    panic!("base-only")
                };
                assert_eq!(retained.postings.rows.as_ptr(), base_rows_ptr);
                assert!(
                    runtime
                        .cached_snapshot_candidate()
                        .unwrap()
                        .delta
                        .is_empty()
                );
            }
            runtime.prepare_with_layout(Arc::clone(&snapshot), layout);
            assert_eq!(
                query_all(&mut runtime, &[0; 32], 32).unwrap(),
                book_mih_brute_hits(&snapshot, &[0; 32], 32)
            );
        }
    }

    #[test]
    fn book_mih_duplicate_bucket_probes_emit_each_row_once() {
        let base = base(vec![record(1, [0; 32], 1), record(2, [0; 32], 1)], 0);
        let snapshot = snapshot(base, Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime.prepare(snapshot, &AtomicBool::new(false)).unwrap();
        let hits = query_all(&mut runtime, &[0; 32], 0).unwrap();
        assert_eq!(
            hits.iter().map(|hit| hit.item_id).collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn superseded_base_quality_zero_and_delta_delete_are_not_emitted() {
        let base = base(
            vec![
                record(1, [0; 32], 1),
                record(2, [0; 32], 1),
                record(3, [0; 32], 0),
                record(4, [0; 32], 1),
            ],
            10,
        );
        let snapshot = snapshot(
            base,
            vec![
                DeltaEntry {
                    item_id: 1,
                    seq: 11,
                    record: Some(record(1, [0; 32], 2)),
                },
                DeltaEntry {
                    item_id: 2,
                    seq: 12,
                    record: None,
                },
                DeltaEntry {
                    item_id: 5,
                    seq: 13,
                    record: Some(record(5, [0; 32], 0)),
                },
            ],
            &[0, 1],
        );
        let mut runtime = BookMihRuntime::new();
        runtime.prepare(snapshot, &AtomicBool::new(false)).unwrap();
        let hits = query_all(&mut runtime, &[0; 32], 0).unwrap();
        assert_eq!(
            hits.iter().map(|hit| hit.item_id).collect::<Vec<_>>(),
            [1, 4]
        );
        assert_eq!(hits[0].revision, 11);
    }

    #[test]
    fn visitor_stop_error_and_cancel_are_distinct() {
        let base = base(vec![record(1, [0; 32], 1), record(2, [0; 32], 1)], 0);
        let snapshot = snapshot(base, Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime.prepare(snapshot, &AtomicBool::new(false)).unwrap();

        let stopped = runtime
            .visit_within(&[0; 32], 0, &AtomicBool::new(false), |_| {
                Ok::<_, &'static str>(MihVisitControl::Stop)
            })
            .unwrap();
        assert_eq!(stopped, MihVisitCompletion::Stopped);

        let error = runtime.visit_within(&[0; 32], 0, &AtomicBool::new(false), |_| {
            Err::<MihVisitControl, _>("visitor")
        });
        assert_eq!(error, Err(MihQueryError::Visitor("visitor")));

        let cancel = AtomicBool::new(true);
        let error = runtime.visit_within(&[0; 32], 0, &cancel, |_| {
            Ok::<_, Infallible>(MihVisitControl::Continue)
        });
        assert_eq!(error, Err(MihQueryError::Cancelled));
    }

    #[test]
    fn book_mih_same_base_reuses_base_postings_and_cancelled_delta_leaves_base_only() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let base = base(vec![record(1, [0; 32], 1)], 5);
            let first = snapshot(Arc::clone(&base), Vec::new(), &[]);
            let second = snapshot(
                Arc::clone(&base),
                vec![DeltaEntry {
                    item_id: 2,
                    seq: 6,
                    record: Some(record(2, [0; 32], 1)),
                }],
                &[],
            );
            let mut runtime = BookMihRuntime::new();
            runtime.prepare_with_layout(first, layout);
            let postings_ptr = match &runtime.cache {
                MihCacheState::Ready { base, .. } => base.postings.rows.as_ptr(),
                _ => panic!("expected ready cache"),
            };

            let checks = AtomicUsize::new(0);
            let error = runtime.prepare_checked_with_layout(
                second,
                &mut || checks.fetch_add(1, Ordering::Relaxed) >= 1,
                layout,
            );
            assert_eq!(error, Err(MihBuildError::Cancelled));
            assert_eq!(runtime.cache_shape(), "base-only");
            let retained_ptr = match &runtime.cache {
                MihCacheState::BaseOnly(base) => base.postings.rows.as_ptr(),
                _ => panic!("expected retained base cache"),
            };
            assert_eq!(retained_ptr, postings_ptr);

            let candidate = runtime.cached_snapshot_candidate().unwrap();
            assert!(Arc::ptr_eq(&candidate.base, &base));
            assert!(candidate.delta.is_empty());
            assert_eq!(candidate.applied_seq, base.applied_seq);
            assert_eq!(candidate.superseded.len(), base.len().div_ceil(64));
            runtime.prepare_with_layout(candidate, layout);
            let reused_ptr = match &runtime.cache {
                MihCacheState::Ready { base, .. } => base.postings.rows.as_ptr(),
                _ => panic!("expected rebuilt derived generation"),
            };
            assert_eq!(reused_ptr, postings_ptr);
            assert_eq!(
                query_all(&mut runtime, &[0; 32], 0)
                    .unwrap()
                    .iter()
                    .map(|hit| hit.item_id)
                    .collect::<Vec<_>>(),
                [1]
            );
        }
    }

    #[test]
    fn book_mih_different_base_same_seq_is_dropped_before_cancelled_rebuild() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let old_base = base(vec![record(1, [0; 32], 1)], 5);
            let old_snapshot = snapshot(Arc::clone(&old_base), Vec::new(), &[]);
            let new_base = base(vec![record(2, [0; 32], 1)], 5);
            let new_snapshot = snapshot(new_base, Vec::new(), &[]);
            let mut runtime = BookMihRuntime::new();
            runtime.prepare_with_layout(old_snapshot, layout);
            assert_eq!(Arc::strong_count(&old_base), 3);

            let error = runtime.prepare_checked_with_layout(new_snapshot, &mut || true, layout);
            assert_eq!(error, Err(MihBuildError::Cancelled));
            assert_eq!(runtime.cache_shape(), "empty");
            assert_eq!(Arc::strong_count(&old_base), 1);
        }
    }

    #[test]
    fn book_mih_base_build_cancellation_never_publishes_partial_postings() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let records = (0..3000)
                .map(|index| record(index + 1, [index as u8; 32], 1))
                .collect();
            let snapshot = snapshot(base(records, 0), Vec::new(), &[]);
            let mut runtime = BookMihRuntime::new();
            let calls = AtomicUsize::new(0);
            let error = runtime.prepare_checked_with_layout(
                snapshot,
                &mut || calls.fetch_add(1, Ordering::Relaxed) >= 2,
                layout,
            );
            assert_eq!(error, Err(MihBuildError::Cancelled));
            assert_eq!(runtime.cache_shape(), "empty");
        }
    }

    #[test]
    fn book_mih_cancelled_scan_retries_without_missing_or_duplicate_base_delta_hits() {
        for layout in [SMALL_LAYOUT, LARGE_LAYOUT] {
            let records = (0..3000)
                .map(|index| record(index + 1, [0; 32], 1))
                .collect();
            let delta = (3000..5500)
                .map(|index| DeltaEntry {
                    item_id: index + 1,
                    seq: index + 1,
                    record: Some(record(index + 1, [0; 32], 1)),
                })
                .collect();
            let snapshot = snapshot(base(records, 0), delta, &[]);
            let mut runtime = BookMihRuntime::new();
            runtime.prepare_with_layout(snapshot, layout);
            for cancel_after in [0, 1, 1024, 3000, 4024] {
                let emitted = std::cell::Cell::new(0);
                let mut partial = Vec::new();
                let cancelled = runtime.visit_within_checked(
                    &[0; 32],
                    0,
                    &mut || emitted.get() >= cancel_after,
                    &mut |hit| {
                        partial.push(hit.item_id);
                        emitted.set(emitted.get() + 1);
                        Ok::<_, Infallible>(MihVisitControl::Continue)
                    },
                );
                assert_eq!(cancelled, Err(MihQueryError::Cancelled));
                assert_eq!(partial, (1..=partial.len() as u64).collect::<Vec<_>>());

                let hits = query_all(&mut runtime, &[0; 32], 0).unwrap();
                assert_eq!(
                    hits.iter().map(|hit| hit.item_id).collect::<Vec<_>>(),
                    (1..=5500).collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn clear_retires_ready_cache_and_query_requires_a_ready_generation() {
        let snapshot = snapshot(base(vec![record(1, [0; 32], 1)], 0), Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime.prepare(snapshot, &AtomicBool::new(false)).unwrap();
        runtime.clear();
        assert_eq!(runtime.cache_shape(), "empty");
        let result = runtime.visit_within(&[0; 32], 32, &AtomicBool::new(false), |_| {
            Ok::<_, Infallible>(MihVisitControl::Continue)
        });
        assert_eq!(result, Err(MihQueryError::CorruptIndex));
    }

    #[test]
    fn streamed_hits_match_brute_force_for_each_supported_radius_boundary() {
        let signatures = (0..80u64)
            .map(|item_id| {
                let bits = (0..256)
                    .filter(|bit| ((item_id.wrapping_mul(37) + *bit as u64 * 13) % 17) == 0)
                    .collect::<Vec<_>>();
                record(item_id + 1, signature_with_bits(&bits), 1)
            })
            .collect::<Vec<_>>();
        let snapshot = snapshot(base(signatures, 0), Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime
            .prepare(Arc::clone(&snapshot), &AtomicBool::new(false))
            .unwrap();

        for radius in [0, 1, 2, 15, 31, 32] {
            for query in snapshot.base.iter().step_by(7) {
                let hits = query_all(&mut runtime, &query.signature, radius).unwrap();
                let actual = hits
                    .iter()
                    .map(|hit| (hit.item_id, hit.distance))
                    .collect::<BTreeMap<_, _>>();
                let expected = snapshot
                    .base
                    .iter()
                    .filter_map(|candidate| {
                        let distance = hamming256(&query.signature, &candidate.signature);
                        (distance <= radius).then_some((candidate.item_id, distance))
                    })
                    .collect::<BTreeMap<_, _>>();
                assert_eq!(actual, expected);
            }
        }
    }
}
