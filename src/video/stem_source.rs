//! Per-player, per-track stem resolution and shared effective mix levels.

use crate::stem::StemData;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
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
    #[allow(dead_code)] // Published by the stage 1c control side.
    Cancelled,
    #[allow(dead_code)] // Published by the stage 1c control side.
    Yielded,
    Failed,
    #[allow(dead_code)] // Published by the stage 1c control side.
    LongerThanTenMinutes,
    #[allow(dead_code)] // Published by the stage 1c control side.
    Unavailable,
}

#[derive(Clone, Debug)]
pub(crate) enum StemTrackSource {
    Lookup(#[allow(dead_code)] Option<StemLookupRequest>),
    #[allow(dead_code)] // Ready is published by the stage 1c control side.
    Ready(Arc<StemData>),
    Original(#[allow(dead_code)] StemOriginalReason),
}

struct Inner {
    #[allow(dead_code)] // Lookup requests are issued by stage 1c.
    epoch: u64,
    #[allow(dead_code)] // Lookup requests are issued by stage 1c.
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
    #[allow(dead_code)] // Control-side publication is wired in stage 1c.
    pub fn reset(&self, enabled: bool) {
        let mut inner = self.0.lock().unwrap();
        inner.epoch = NEXT_TABLE_EPOCH.fetch_add(1, SeqCst);
        inner.default = initial(enabled);
        inner.explicit.clear();
    }
    pub fn fail_if_current(&self, stream_index: usize, failed: &Arc<StemData>) -> bool {
        let mut inner = self.0.lock().unwrap();
        if !matches!(inner.explicit.get(&stream_index).unwrap_or(&inner.default),
            StemTrackSource::Ready(current) if Arc::ptr_eq(current, failed))
        {
            return false;
        }
        inner.explicit.insert(
            stream_index,
            StemTrackSource::Original(StemOriginalReason::Failed),
        );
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
    #[allow(dead_code)] // Control-side publication is wired in stage 1c.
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
    #[allow(dead_code)] // Control-side publication is wired in stage 1c.
    pub fn resolve(&self, request: StemLookupRequest, value: StemTrackSource) -> bool {
        assert!(!matches!(value, StemTrackSource::Lookup(_)));
        let mut inner = self.0.lock().unwrap();
        if inner.epoch != request.table_epoch
            || !matches!(inner.explicit.get(&request.stream_index), Some(StemTrackSource::Lookup(Some(current))) if *current == request)
        {
            return false;
        }
        inner.explicit.insert(request.stream_index, value);
        true
    }
    #[allow(dead_code)] // Control-side publication is wired in stage 1c.
    pub fn set(&self, stream_index: usize, value: StemTrackSource) {
        assert!(!matches!(value, StemTrackSource::Lookup(Some(_))));
        self.0.lock().unwrap().explicit.insert(stream_index, value);
    }
    #[allow(dead_code)] // Control-side publication is wired in stage 1c.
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
impl Default for StemMixSnapshot {
    fn default() -> Self {
        Self {
            enabled: false,
            gains: [1.0; 4],
        }
    }
}

fn clamp_gain(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Part controls are wired in stage 1c.
pub(crate) enum StemPartState {
    Normal,
    Mute,
    Solo,
}

/// Solo keeps the selected parts' knob values; otherwise mute suppresses its part.
#[allow(dead_code)] // Part controls are wired in stage 1c.
pub(crate) fn effective_levels(knobs: [f32; 4], states: [StemPartState; 4]) -> [f32; 4] {
    let any = states.contains(&StemPartState::Solo);
    std::array::from_fn(|i| {
        if (any && states[i] != StemPartState::Solo) || (!any && states[i] == StemPartState::Mute) {
            0.0
        } else {
            clamp_gain(knobs[i])
        }
    })
}

/// One published operation includes on/off and every effective part gain. Writers
/// serialize via the generation; readers try exactly once and retain the last
/// coherent snapshot if a concurrent publication is in progress.
pub(crate) struct StemMixLevels {
    generation: AtomicU64,
    enabled: AtomicBool,
    gains: [AtomicU32; 4],
}
impl Default for StemMixLevels {
    fn default() -> Self {
        Self {
            generation: AtomicU64::new(0),
            enabled: AtomicBool::new(false),
            gains: std::array::from_fn(|_| AtomicU32::new(1.0f32.to_bits())),
        }
    }
}
impl StemMixLevels {
    #[allow(dead_code)] // Control-side publication is wired in stage 1c.
    pub fn set(&self, enabled: bool, gains: [f32; 4]) {
        // Only control-side callers publish; the audio-side never spins or waits.
        let generation = loop {
            let generation = self.generation.load(SeqCst);
            if generation % 2 == 0
                && self
                    .generation
                    .compare_exchange(generation, generation.wrapping_add(1), SeqCst, SeqCst)
                    .is_ok()
            {
                break generation;
            }
            std::hint::spin_loop();
        };
        self.enabled.store(enabled, SeqCst);
        for (dst, gain) in self.gains.iter().zip(gains) {
            dst.store(clamp_gain(gain).to_bits(), SeqCst);
        }
        self.generation.store(generation.wrapping_add(2), SeqCst);
    }
    pub fn snapshot(&self, previous: StemMixSnapshot) -> StemMixSnapshot {
        let generation = self.generation.load(SeqCst);
        if generation % 2 != 0 {
            return previous;
        }
        let snapshot = StemMixSnapshot {
            enabled: self.enabled.load(SeqCst),
            gains: std::array::from_fn(|i| f32::from_bits(self.gains[i].load(SeqCst))),
        };
        if self.generation.load(SeqCst) == generation {
            snapshot
        } else {
            previous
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

pub(crate) enum StemDecision {
    Wait,
    Proceed(StemBlock),
}

pub(crate) struct StemPlayback {
    pub table: StemSourceTable,
    pub levels: Arc<StemMixLevels>,
}

impl StemPlayback {
    pub fn new(levels: Arc<StemMixLevels>) -> Self {
        let enabled = levels.snapshot(StemMixSnapshot::default()).enabled;
        Self {
            table: StemSourceTable::new(enabled),
            levels,
        }
    }

    /// The pump keeps the last coherent atomic snapshot. Off never locks the table.
    pub fn decide(&self, stream_index: usize, previous: &mut StemMixSnapshot) -> StemDecision {
        *previous = self.levels.snapshot(*previous);
        let source = if previous.enabled {
            match self.table.get(stream_index) {
                StemTrackSource::Lookup(_) => return StemDecision::Wait,
                StemTrackSource::Ready(data) => StemBlockSource::Mix(data),
                StemTrackSource::Original(_) => StemBlockSource::Original,
            }
        } else {
            StemBlockSource::Original
        };
        StemDecision::Proceed(StemBlock {
            source,
            levels: *previous,
        })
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
    fn stem_1406_levels_solo_and_coherent_snapshot() {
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
        let levels = StemMixLevels::default();
        let old = levels.snapshot(StemMixSnapshot::default());
        assert!(!old.enabled);
        levels.generation.store(1, SeqCst);
        levels.enabled.store(true, SeqCst);
        assert_eq!(levels.snapshot(old), old);
        levels.generation.store(2, SeqCst);
        levels.set(true, [0.25; 4]);
        assert_eq!(
            levels.snapshot(old),
            StemMixSnapshot {
                enabled: true,
                gains: [0.25; 4]
            }
        );
    }
}
