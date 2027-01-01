//! Per-player, per-track stem resolution and shared effective mix levels.

use crate::stem::StemData;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StemLookupRequest {
    pub table_epoch: u64,
    pub request_seq: u64,
    pub stream_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StemOriginalReason {
    Unprepared,
    Cancelled,
    Yielded,
    Failed,
    LongerThanTenMinutes,
    Unavailable,
}

#[derive(Clone, Debug)]
pub(crate) enum StemTrackSource {
    Lookup(Option<StemLookupRequest>),
    Ready(Arc<StemData>),
    Original(StemOriginalReason),
}

struct Inner {
    epoch: u64,
    next_request_seq: u64,
    default: StemTrackSource,
    explicit: HashMap<usize, StemTrackSource>,
}

static NEXT_TABLE_EPOCH: AtomicU64 = AtomicU64::new(1);
pub(crate) struct StemSourceTable(Mutex<Inner>);

fn initial(enabled: bool) -> StemTrackSource {
    if enabled {
        StemTrackSource::Lookup(None)
    } else {
        StemTrackSource::Original(StemOriginalReason::Unprepared)
    }
}

impl StemSourceTable {
    pub fn new(enabled: bool) -> Self {
        Self(Mutex::new(Inner {
            epoch: NEXT_TABLE_EPOCH.fetch_add(1, SeqCst),
            next_request_seq: 1,
            default: initial(enabled),
            explicit: HashMap::new(),
        }))
    }

    pub(crate) fn restart_lookup(&self, mode: crate::stem::StemMode) {
        let mut inner = self.0.lock().unwrap();
        inner.epoch = NEXT_TABLE_EPOCH.fetch_add(1, SeqCst);
        let old_default = std::mem::replace(&mut inner.default, StemTrackSource::Lookup(None));
        let mut old = std::mem::take(&mut inner.explicit);
        inner.explicit.extend(old.extract_if(
            |_, source| matches!(source, StemTrackSource::Ready(data) if data.mode == mode),
        ));
        drop(inner);
        drop((old_default, old));
    }
    /// Model installation reopens only sources that were unavailable. Existing
    /// requests retain their epoch and sequence, as do Ready and other reasons.
    pub(crate) fn restart_unavailable(&self) {
        let mut inner = self.0.lock().unwrap();
        for value in inner.explicit.values_mut() {
            if matches!(
                value,
                StemTrackSource::Original(StemOriginalReason::Unavailable)
            ) {
                *value = StemTrackSource::Lookup(None);
            }
        }
        if matches!(
            inner.default,
            StemTrackSource::Original(StemOriginalReason::Unavailable)
        ) {
            inner.default = StemTrackSource::Lookup(None);
        }
    }

    #[cfg(test)]
    pub fn reset(&self, enabled: bool) {
        let mut inner = self.0.lock().unwrap();
        inner.epoch = NEXT_TABLE_EPOCH.fetch_add(1, SeqCst);
        let old_default = std::mem::replace(&mut inner.default, initial(enabled));
        let old_explicit = std::mem::take(&mut inner.explicit);
        drop(inner);
        drop((old_default, old_explicit));
    }
    pub fn fail_if_current(&self, stream_index: usize, failed: &Arc<StemData>) -> bool {
        let mut inner = self.0.lock().unwrap();
        if !matches!(inner.explicit.get(&stream_index).unwrap_or(&inner.default),
            StemTrackSource::Ready(current) if Arc::ptr_eq(current, failed))
        {
            return false;
        }
        let old = inner.explicit.insert(
            stream_index,
            StemTrackSource::Original(StemOriginalReason::Failed),
        );
        drop(inner);
        drop(old);
        true
    }

    pub fn get(&self, stream_index: usize) -> StemTrackSource {
        let inner = self.0.lock().unwrap();
        inner
            .explicit
            .get(&stream_index)
            .unwrap_or(&inner.default)
            .clone()
    }
    pub fn begin_lookup(&self, stream_index: usize) -> Option<StemLookupRequest> {
        let mut inner = self.0.lock().unwrap();
        if !matches!(
            inner.explicit.get(&stream_index).unwrap_or(&inner.default),
            StemTrackSource::Lookup(None)
        ) {
            return None;
        }
        let request = StemLookupRequest {
            table_epoch: inner.epoch,
            request_seq: inner.next_request_seq,
            stream_index,
        };
        inner.next_request_seq = inner.next_request_seq.wrapping_add(1);
        inner
            .explicit
            .insert(stream_index, StemTrackSource::Lookup(Some(request)));
        Some(request)
    }
    pub fn resolve(&self, request: StemLookupRequest, value: StemTrackSource) -> bool {
        assert!(!matches!(value, StemTrackSource::Lookup(_)));
        let mut inner = self.0.lock().unwrap();
        if inner.epoch != request.table_epoch
            || !matches!(inner.explicit.get(&request.stream_index), Some(StemTrackSource::Lookup(Some(current))) if *current == request)
        {
            return false;
        }
        let old = inner.explicit.insert(request.stream_index, value);
        drop(inner);
        drop(old);
        true
    }
    pub fn set(&self, stream_index: usize, value: StemTrackSource) {
        assert!(!matches!(value, StemTrackSource::Lookup(Some(_))));
        let mut inner = self.0.lock().unwrap();
        let old = inner.explicit.insert(stream_index, value);
        drop(inner);
        drop(old);
    }
    pub fn rearm_pending_after_context_transfer(&self) -> Vec<usize> {
        let mut inner = self.0.lock().unwrap();
        let streams = inner
            .explicit
            .iter_mut()
            .filter_map(|(&stream, value)| {
                if matches!(value, StemTrackSource::Lookup(Some(_))) {
                    *value = StemTrackSource::Lookup(None);
                    Some(stream)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if !streams.is_empty() {
            inner.epoch = NEXT_TABLE_EPOCH.fetch_add(1, SeqCst);
        }
        streams
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StemMixSnapshot {
    pub enabled: bool,
    pub gains: [f32; 4],
}
fn clamp_gain(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StemPartState {
    Normal,
    Mute,
    Solo,
}

impl StemPartState {
    pub(crate) fn toggle(self, requested: Self) -> Self {
        if self == requested {
            Self::Normal
        } else {
            requested
        }
    }
}

pub(crate) fn part_suppressed(states: &[StemPartState], part: usize) -> bool {
    let state = states[part];
    if states.contains(&StemPartState::Solo) {
        state != StemPartState::Solo
    } else {
        state == StemPartState::Mute
    }
}

/// Solo keeps the selected parts' knob values; otherwise mute suppresses its part.
pub(crate) fn effective_levels(knobs: [f32; 4], states: [StemPartState; 4]) -> [f32; 4] {
    std::array::from_fn(|i| {
        if part_suppressed(&states, i) {
            0.0
        } else {
            clamp_gain(knobs[i])
        }
    })
}

const GAIN_BITS: u32 = 15;
const GAIN_MAX: u64 = (1 << GAIN_BITS) - 1;
const ENABLED_BIT: u64 = 1 << (4 * GAIN_BITS);

/// One atomic word publishes the enabled flag and all four effective gains.
pub(crate) struct StemMixLevels(AtomicU64);

impl Default for StemMixLevels {
    fn default() -> Self {
        Self(AtomicU64::new(ENABLED_BIT - 1))
    }
}

impl StemMixLevels {
    pub fn set(&self, enabled: bool, gains: [f32; 4]) {
        let mut packed = if enabled { ENABLED_BIT } else { 0 };
        for (i, gain) in gains.into_iter().enumerate() {
            let quantized = (clamp_gain(gain) * GAIN_MAX as f32).round() as u64;
            packed |= quantized << (i as u32 * GAIN_BITS);
        }
        self.0.store(packed, SeqCst);
    }

    pub fn snapshot(&self) -> StemMixSnapshot {
        let packed = self.0.load(SeqCst);
        StemMixSnapshot {
            enabled: packed & ENABLED_BIT != 0,
            gains: std::array::from_fn(|i| {
                ((packed >> (i as u32 * GAIN_BITS)) & GAIN_MAX) as f32 / GAIN_MAX as f32
            }),
        }
    }
}

/// One immutable decision carried with a dequeued raw frame.
pub(crate) enum StemBlockSource {
    Original,
    Mix(Arc<StemData>),
}

pub(crate) struct StemBlock {
    pub source: StemBlockSource,
    pub levels: StemMixSnapshot,
}

impl StemBlock {
    pub fn from_source(data: Option<&Arc<StemData>>, levels: StemMixSnapshot) -> Self {
        Self {
            source: data.map_or(StemBlockSource::Original, |data| {
                StemBlockSource::Mix(data.clone())
            }),
            levels,
        }
    }
}

pub(crate) enum StemDecision<T> {
    Wait,
    Proceed(T),
}

pub(crate) struct StemPlayback {
    pub table: StemSourceTable,
    pub levels: Arc<StemMixLevels>,
}

impl StemPlayback {
    pub fn new(levels: Arc<StemMixLevels>) -> Self {
        let enabled = levels.snapshot().enabled;
        Self {
            table: StemSourceTable::new(enabled),
            levels,
        }
    }

    /// The dequeue maps a ready source to an owned block; readiness only maps
    /// it to (). The short callback runs under the table lock and off skips it.
    pub fn decide<T>(
        &self,
        stream_index: usize,
        proceed: impl FnOnce(Option<&Arc<StemData>>, StemMixSnapshot) -> T,
    ) -> StemDecision<T> {
        let levels = self.levels.snapshot();
        if !levels.enabled {
            return StemDecision::Proceed(proceed(None, levels));
        }
        let inner = self.table.0.lock().unwrap();
        match inner.explicit.get(&stream_index).unwrap_or(&inner.default) {
            StemTrackSource::Lookup(_) => StemDecision::Wait,
            StemTrackSource::Ready(data) => StemDecision::Proceed(proceed(Some(data), levels)),
            StemTrackSource::Original(_) => StemDecision::Proceed(proceed(None, levels)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stem_1406_table_exact_requests_and_context_transfer() {
        let table = StemSourceTable::new(true);
        let old = table.begin_lookup(2).unwrap();
        let other = table.begin_lookup(3).unwrap();
        let ready = crate::stem::test_support::data(crate::stem::StemMode::Vocals, 1001, 0.0);
        assert!(table.resolve(other, StemTrackSource::Ready(ready.clone())));
        assert!(table.begin_lookup(2).is_none());
        assert_eq!(table.rearm_pending_after_context_transfer(), vec![2]);
        let new = table.begin_lookup(2).unwrap();
        assert!(!table.resolve(
            old,
            StemTrackSource::Original(StemOriginalReason::Unprepared)
        ));
        assert!(matches!(table.get(3), StemTrackSource::Ready(data) if Arc::ptr_eq(&ready, &data)));
        table.reset(false);
        assert!(!table.resolve(new, StemTrackSource::Original(StemOriginalReason::Failed)));
        assert!(matches!(
            table.get(2),
            StemTrackSource::Original(StemOriginalReason::Unprepared)
        ));
        table.reset(true);
        let old = table.begin_lookup(2).unwrap();
        table.set(2, StemTrackSource::Original(StemOriginalReason::Cancelled));
        assert!(!table.resolve(old, StemTrackSource::Original(StemOriginalReason::Failed)));
    }
    #[test]
    fn stem_1406_levels_solo_and_mute() {
        assert_eq!(
            effective_levels(
                [0.5, 0.3, 0.2, 1.0],
                [
                    StemPartState::Mute,
                    StemPartState::Solo,
                    StemPartState::Normal,
                    StemPartState::Normal
                ]
            ),
            [0.0, 0.3, 0.0, 0.0]
        );
        assert_eq!(
            effective_levels([0.5, -1.0, 2.0, f32::NAN], [StemPartState::Normal; 4]),
            [0.5, 0.0, 1.0, 0.0]
        );
        assert_eq!(
            effective_levels(
                [0.5, 0.3, 0.2, 1.0],
                [
                    StemPartState::Normal,
                    StemPartState::Mute,
                    StemPartState::Normal,
                    StemPartState::Mute
                ]
            ),
            [0.5, 0.0, 0.2, 0.0]
        );
    }

    #[test]
    fn stem_1406_pump_levels_quantization() {
        let levels = StemMixLevels::default();
        assert_eq!(
            levels.snapshot(),
            StemMixSnapshot {
                enabled: false,
                gains: [1.0; 4]
            }
        );
        for i in 0..=1000 {
            let gains = [0.0, 1.0, i as f32 / 1000.0, 1.0 - i as f32 / 1000.0];
            for enabled in [false, true] {
                levels.set(enabled, gains);
                let snapshot = levels.snapshot();
                assert_eq!(snapshot.enabled, enabled);
                assert_eq!(snapshot.gains[0], 0.0);
                assert_eq!(snapshot.gains[1], 1.0);
                for (actual, expected) in snapshot.gains.into_iter().zip(gains) {
                    assert!((actual - expected).abs() <= 1.0 / GAIN_MAX as f32);
                }
            }
        }
        levels.set(true, [-1.0, 2.0, f32::NAN, f32::INFINITY]);
        assert_eq!(levels.snapshot().gains, [0.0, 1.0, 0.0, 0.0]);
    }
}
