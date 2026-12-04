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

const BLOCK_COUNT: usize = 16;
const BUCKET_COUNT: usize = 1 << 16;
const SLOT_COUNT: usize = BLOCK_COUNT * BUCKET_COUNT;
const CANCEL_INTERVAL: usize = 1 << 10;
// Tune in one place when comparing the book-query benchmark on the target CPU.
const PREFETCH_DISTANCE: usize = 8;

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
    offsets: Box<[u32]>,
    rows: Box<[u32]>,
}

impl MihPostings {
    fn build(
        row_count: usize,
        mut signature_at: impl FnMut(usize) -> Option<[u8; 32]>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, MihBuildError> {
        if row_count > u32::MAX as usize {
            return Err(MihBuildError::TooManyRows);
        }

        let mut counts = vec![0u32; SLOT_COUNT];
        let mut eligible = 0u32;
        for row in 0..row_count {
            check_cancelled_at(row, cancelled)?;
            let Some(signature) = signature_at(row) else {
                continue;
            };
            eligible = eligible.checked_add(1).ok_or(MihBuildError::TooManyRows)?;
            for block in 0..BLOCK_COUNT {
                let slot = posting_slot(&signature, block);
                counts[slot] = counts[slot]
                    .checked_add(1)
                    .ok_or(MihBuildError::BucketOverflow)?;
            }
        }
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }
        eligible
            .checked_mul(BLOCK_COUNT as u32)
            .ok_or(MihBuildError::TooManyPostings)?;

        let mut offsets = Vec::with_capacity(SLOT_COUNT + 1);
        offsets.push(0u32);
        for (slot, &count) in counts.iter().enumerate() {
            check_cancelled_at(slot, cancelled)?;
            offsets.push(
                offsets[slot]
                    .checked_add(count)
                    .ok_or(MihBuildError::TooManyPostings)?,
            );
        }
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }

        for (slot, cursor) in counts.iter_mut().enumerate() {
            check_cancelled_at(slot, cancelled)?;
            *cursor = offsets[slot];
        }
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }
        let posting_count = offsets.last().copied().unwrap_or(0) as usize;
        let mut rows = vec![0u32; posting_count];
        for row in 0..row_count {
            check_cancelled_at(row, cancelled)?;
            let Some(signature) = signature_at(row) else {
                continue;
            };
            for block in 0..BLOCK_COUNT {
                let slot = posting_slot(&signature, block);
                let position = counts[slot] as usize;
                let target = rows
                    .get_mut(position)
                    .ok_or(MihBuildError::TooManyPostings)?;
                *target = row as u32;
                counts[slot] = counts[slot]
                    .checked_add(1)
                    .ok_or(MihBuildError::TooManyPostings)?;
            }
        }
        if cancelled() {
            return Err(MihBuildError::Cancelled);
        }

        Ok(Self {
            offsets: offsets.into_boxed_slice(),
            rows: rows.into_boxed_slice(),
        })
    }

    fn range(&self, block: usize, value: u16) -> Option<&[u32]> {
        let slot = block
            .checked_mul(BUCKET_COUNT)?
            .checked_add(value as usize)?;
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
    delta_postings: MihPostings,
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
        if matches!(
            &self.cache,
            MihCacheState::Ready { derived, .. }
                if Arc::ptr_eq(&derived.snapshot, &snapshot)
        ) {
            return Ok(());
        }

        let previous = std::mem::take(&mut self.cache);
        let base = match previous {
            MihCacheState::BaseOnly(base) if Arc::ptr_eq(&base.array, &snapshot.base) => base,
            MihCacheState::Ready { base, derived } if Arc::ptr_eq(&base.array, &snapshot.base) => {
                // Release snapshot-specific memory before allocating the replacement.
                drop(derived);
                base
            }
            previous => {
                // A row index is meaningful only for the exact BaseArray allocation.
                // Drop the old cache before evaluating the new build's allocations.
                drop(previous);
                let postings = MihPostings::build(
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
        let delta_postings = match MihPostings::build(
            snapshot.delta.len(),
            |row| {
                snapshot
                    .delta
                    .get(row)
                    .and_then(|entry| entry.record)
                    .filter(|record| record.quality > 0)
                    .map(|record| record.signature)
            },
            cancelled,
        ) {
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

        visit_postings(
            &derived.delta_postings,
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
    for block in 0..BLOCK_COUNT {
        let value = block_value(query, block);
        let mut completion = MihVisitCompletion::Exhausted;
        visit_neighbors(value, block == 0, |neighbor| {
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
                if !row_is_live(row) || !first_matching_block(query, signature, block) {
                    continue;
                }
                // Metadata is cold until this row will actually reach the visitor.
                let (item_id, revision) = identity_at(row).ok_or(MihQueryError::CorruptIndex)?;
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
    if cancelled() {
        Err(MihQueryError::Cancelled)
    } else {
        Ok(MihVisitCompletion::Exhausted)
    }
}

fn visit_neighbors<E>(
    value: u16,
    distance_two: bool,
    mut visit: impl FnMut(u16) -> Result<(), E>,
) -> Result<(), E> {
    visit(value)?;
    for first in 0..16 {
        visit(value ^ (1 << first))?;
    }
    if distance_two {
        for first in 0..16 {
            for second in first + 1..16 {
                visit(value ^ (1 << first) ^ (1 << second))?;
            }
        }
    }
    Ok(())
}

fn posting_slot(signature: &[u8; 32], block: usize) -> usize {
    block * BUCKET_COUNT + block_value(signature, block) as usize
}

fn block_value(signature: &[u8; 32], block: usize) -> u16 {
    u16::from_le_bytes([signature[block * 2], signature[block * 2 + 1]])
}

fn first_matching_block(query: &[u8; 32], signature: &[u8; 32], block: usize) -> bool {
    // A row occurs in exactly one bucket per block. Earlier blocks therefore
    // determine its first visit, independently for base and delta, in O(1) space.
    // Hit sets/arrays cost memory and time on common pages with many hits.
    (0..block).all(|earlier| {
        let distance = (block_value(query, earlier) ^ block_value(signature, earlier)).count_ones();
        distance > if earlier == 0 { 2 } else { 1 }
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

    // The pre-Stage-B algorithm: mark every posting before looking up the
    // record (including the superseded check), then compute bytewise distance.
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
            (&base.postings, base.array.len(), true),
            (&derived.delta_postings, derived.snapshot.delta.len(), false),
        ] {
            let mut marks = vec![false; row_count];
            for block in 0..BLOCK_COUNT {
                let stopped = visit_neighbors(block_value(query, block), block == 0, |neighbor| {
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
                });
                if stopped.is_err() {
                    return (hits, MihVisitCompletion::Stopped);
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

    #[test]
    fn book_mih_order_and_stop_match_marks_reference_with_random_base_delta() {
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
        for rescue in 1..BLOCK_COUNT {
            let bits = [0, 1, 2]
                .into_iter()
                .chain((1..BLOCK_COUNT).flat_map(|block| {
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
            runtime.prepare(snapshot, &AtomicBool::new(false)).unwrap();
            for query in &queries {
                for radius in [0, 1, 2, 15, 31, 32] {
                    let full = book_mih_marks_reference(&runtime, query, radius, None);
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
    fn exact_radius32_matches_brute_force_and_excludes_distance33() {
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
        let all_blocks_distance_two = (0..BLOCK_COUNT)
            .flat_map(|block| [block * 16, block * 16 + 1])
            .collect::<Vec<_>>();
        records.push(record(
            1100,
            signature_with_bits(&all_blocks_distance_two),
            1,
        ));
        for rescue_block in 1..BLOCK_COUNT {
            let mut bits = vec![0, 1, 2];
            for block in 1..BLOCK_COUNT {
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
            .chain((1..BLOCK_COUNT).flat_map(|block| [block * 16, block * 16 + 1]))
            .collect::<Vec<_>>();
        records.push(record(1200, signature_with_bits(&no_rescue_distance_33), 1));
        let base = base(records, 0);
        let snapshot = snapshot(base, Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime
            .prepare(Arc::clone(&snapshot), &AtomicBool::new(false))
            .unwrap();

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
        for rescue_block in 1..BLOCK_COUNT {
            assert!(
                zero_hits
                    .iter()
                    .any(|hit| hit.item_id == 1100 + rescue_block as u64),
                "block {rescue_block} must rescue its only distance-one projection"
            );
        }
        assert!(!zero_hits.iter().any(|hit| hit.item_id == 1200));
    }

    #[test]
    fn duplicate_bucket_probes_emit_each_row_once() {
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
    fn same_base_reuses_base_postings_and_cancelled_delta_leaves_base_only() {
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
        runtime.prepare(first, &AtomicBool::new(false)).unwrap();
        let postings_ptr = match &runtime.cache {
            MihCacheState::Ready { base, .. } => base.postings.rows.as_ptr(),
            _ => panic!("expected ready cache"),
        };

        let checks = AtomicUsize::new(0);
        let error =
            runtime.prepare_checked(second, &mut || checks.fetch_add(1, Ordering::Relaxed) >= 1);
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
        runtime.prepare(candidate, &AtomicBool::new(false)).unwrap();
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

    #[test]
    fn different_base_same_seq_is_dropped_before_cancelled_rebuild() {
        let old_base = base(vec![record(1, [0; 32], 1)], 5);
        let old_snapshot = snapshot(Arc::clone(&old_base), Vec::new(), &[]);
        let new_base = base(vec![record(2, [0; 32], 1)], 5);
        let new_snapshot = snapshot(new_base, Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        runtime
            .prepare(old_snapshot, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(Arc::strong_count(&old_base), 3);

        let error = runtime.prepare_checked(new_snapshot, &mut || true);
        assert_eq!(error, Err(MihBuildError::Cancelled));
        assert_eq!(runtime.cache_shape(), "empty");
        assert_eq!(Arc::strong_count(&old_base), 1);
    }

    #[test]
    fn base_build_cancellation_never_publishes_partial_postings() {
        let records = (0..3000)
            .map(|index| record(index + 1, [index as u8; 32], 1))
            .collect();
        let snapshot = snapshot(base(records, 0), Vec::new(), &[]);
        let mut runtime = BookMihRuntime::new();
        let calls = AtomicUsize::new(0);
        let error =
            runtime.prepare_checked(snapshot, &mut || calls.fetch_add(1, Ordering::Relaxed) >= 2);
        assert_eq!(error, Err(MihBuildError::Cancelled));
        assert_eq!(runtime.cache_shape(), "empty");
    }

    #[test]
    fn book_mih_cancelled_scan_retries_without_missing_or_duplicate_base_delta_hits() {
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
        runtime.prepare(snapshot, &AtomicBool::new(false)).unwrap();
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
