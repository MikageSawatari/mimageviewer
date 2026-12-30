//! Per-player Norm resolution. The pump looks up the gain by the decoded frame's stream.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::clock::clamp_normalize_gain;
use super::normalize_types::NormalizeRange;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NormalizeLookupRequest {
    pub table_epoch: u64,
    pub request_seq: u64,
    pub stream_index: usize,
    pub target_lufs_milli: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NormalizeTrackGain {
    Pending(Option<NormalizeLookupRequest>),
    Gain(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TrackRange {
    Missing,
    Available(NormalizeRange),
    Failed,
}

impl TrackRange {
    pub fn available(self) -> Option<NormalizeRange> {
        match self {
            Self::Available(range) => Some(range),
            Self::Missing | Self::Failed => None,
        }
    }
}

/// Measurement attached to a resolved gain. Provisional/unmeasured/unity gains
/// have no measurement; a failed DB save can still retain the measured range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TrackMeasurement {
    pub target_lufs_milli: i32,
    pub scanned_at: Option<i64>,
    pub range: TrackRange,
}

impl TrackMeasurement {
    pub fn new(
        target_lufs_milli: i32,
        scanned_at: Option<i64>,
        range: Option<NormalizeRange>,
    ) -> Self {
        Self {
            target_lufs_milli,
            scanned_at,
            range: range.map_or(TrackRange::Missing, TrackRange::Available),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RangeFillStamp {
    pub table_epoch: u64,
    pub target_lufs_milli: i32,
    pub scanned_at: i64,
}

#[derive(Clone, Copy)]
enum TrackEntry {
    Pending(Option<NormalizeLookupRequest>),
    Gain {
        gain: f64,
        measurement: Option<TrackMeasurement>,
    },
}

impl TrackEntry {
    fn state(self) -> NormalizeTrackGain {
        match self {
            Self::Pending(request) => NormalizeTrackGain::Pending(request),
            Self::Gain { gain, .. } => NormalizeTrackGain::Gain(gain),
        }
    }
}

struct Inner {
    epoch: u64,
    next_request_seq: u64,
    default: NormalizeTrackGain,
    explicit: HashMap<usize, TrackEntry>,
}

pub(crate) struct NormalizeGainTable(Mutex<Inner>);
static NEXT_TABLE_EPOCH: AtomicU64 = AtomicU64::new(1);

impl NormalizeGainTable {
    pub fn new(enabled: bool, initial_gain: f64) -> Self {
        Self(Mutex::new(Inner {
            epoch: NEXT_TABLE_EPOCH.fetch_add(1, Ordering::Relaxed),
            next_request_seq: 1,
            default: if enabled {
                NormalizeTrackGain::Pending(None)
            } else {
                NormalizeTrackGain::Gain(clamp_normalize_gain(initial_gain))
            },
            explicit: HashMap::new(),
        }))
    }

    pub fn reset(&self, enabled: bool) {
        let mut inner = self.0.lock().unwrap();
        inner.epoch = NEXT_TABLE_EPOCH.fetch_add(1, Ordering::Relaxed);
        inner.explicit.clear();
        inner.default = if enabled {
            NormalizeTrackGain::Pending(None)
        } else {
            NormalizeTrackGain::Gain(1.0)
        };
    }

    /// A live player moved to another viewer must issue its unfinished lookups
    /// from the new owner. Preserve resolved gains while invalidating old replies.
    pub fn rearm_pending_after_context_transfer(&self) -> Vec<usize> {
        let mut inner = self.0.lock().unwrap();
        let streams: Vec<usize> = inner
            .explicit
            .iter_mut()
            .filter_map(|(&stream, state)| {
                if matches!(state, TrackEntry::Pending(Some(_))) {
                    *state = TrackEntry::Pending(None);
                    Some(stream)
                } else {
                    None
                }
            })
            .collect();
        if !streams.is_empty() {
            inner.epoch = NEXT_TABLE_EPOCH.fetch_add(1, Ordering::Relaxed);
        }
        streams
    }

    pub fn get(&self, stream_index: usize) -> NormalizeTrackGain {
        let inner = self.0.lock().unwrap();
        inner
            .explicit
            .get(&stream_index)
            .map(|entry| entry.state())
            .unwrap_or(inner.default)
    }

    pub fn gain(&self, stream_index: usize) -> Option<f64> {
        match self.get(stream_index) {
            NormalizeTrackGain::Pending(_) => None,
            NormalizeTrackGain::Gain(gain) => Some(gain),
        }
    }

    pub fn begin_lookup(
        &self,
        stream_index: usize,
        target_lufs_milli: i32,
    ) -> Option<NormalizeLookupRequest> {
        let mut inner = self.0.lock().unwrap();
        if !matches!(
            inner
                .explicit
                .get(&stream_index)
                .map(|entry| entry.state())
                .unwrap_or(inner.default),
            NormalizeTrackGain::Pending(None)
        ) {
            return None;
        }
        let request = NormalizeLookupRequest {
            table_epoch: inner.epoch,
            request_seq: inner.next_request_seq,
            stream_index,
            target_lufs_milli,
        };
        inner.next_request_seq = inner.next_request_seq.wrapping_add(1);
        inner
            .explicit
            .insert(stream_index, TrackEntry::Pending(Some(request)));
        Some(request)
    }

    pub fn resolve(&self, request: NormalizeLookupRequest, gain: f64) -> bool {
        self.resolve_with_measurement(request, gain, None)
    }

    pub fn resolve_with_measurement(
        &self,
        request: NormalizeLookupRequest,
        gain: f64,
        measurement: Option<TrackMeasurement>,
    ) -> bool {
        let mut inner = self.0.lock().unwrap();
        if inner.epoch != request.table_epoch
            || inner
                .explicit
                .get(&request.stream_index)
                .map(|entry| entry.state())
                != Some(NormalizeTrackGain::Pending(Some(request)))
        {
            return false;
        }
        inner.explicit.insert(
            request.stream_index,
            TrackEntry::Gain {
                gain: clamp_normalize_gain(gain),
                measurement,
            },
        );
        true
    }

    pub fn set_gain(&self, stream_index: usize, gain: f64) {
        self.set_gain_with_measurement(stream_index, gain, None);
    }

    pub fn set_gain_with_measurement(
        &self,
        stream_index: usize,
        gain: f64,
        measurement: Option<TrackMeasurement>,
    ) {
        self.0.lock().unwrap().explicit.insert(
            stream_index,
            TrackEntry::Gain {
                gain: clamp_normalize_gain(gain),
                measurement,
            },
        );
    }

    pub fn range_fill_candidate(&self, stream_index: usize) -> Option<RangeFillStamp> {
        let inner = self.0.lock().unwrap();
        let TrackEntry::Gain {
            measurement: Some(measurement),
            ..
        } = inner.explicit.get(&stream_index)?
        else {
            return None;
        };
        if measurement.range.available().is_some() || measurement.range == TrackRange::Failed {
            return None;
        }
        Some(RangeFillStamp {
            table_epoch: inner.epoch,
            target_lufs_milli: measurement.target_lufs_milli,
            scanned_at: measurement.scanned_at?,
        })
    }

    pub fn finish_range_fill(
        &self,
        stream_index: usize,
        stamp: RangeFillStamp,
        range: TrackRange,
    ) -> bool {
        let mut inner = self.0.lock().unwrap();
        if inner.epoch != stamp.table_epoch {
            return false;
        }
        let Some(TrackEntry::Gain {
            measurement: Some(measurement),
            ..
        }) = inner.explicit.get_mut(&stream_index)
        else {
            return false;
        };
        if measurement.target_lufs_milli != stamp.target_lufs_milli
            || measurement.scanned_at != Some(stamp.scanned_at)
            || measurement.range != TrackRange::Missing
        {
            return false;
        }
        measurement.range = range;
        true
    }

    #[cfg(windows)]
    pub fn clear_range_fill_failures(&self) {
        for entry in self.0.lock().unwrap().explicit.values_mut() {
            if let TrackEntry::Gain {
                measurement: Some(measurement),
                ..
            } = entry
            {
                if measurement.range == TrackRange::Failed {
                    measurement.range = TrackRange::Missing;
                }
            }
        }
    }

    #[cfg(test)]
    pub fn track_measurement(&self, stream_index: usize) -> Option<TrackMeasurement> {
        match self.0.lock().unwrap().explicit.get(&stream_index)? {
            TrackEntry::Gain { measurement, .. } => *measurement,
            TrackEntry::Pending(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_range_1377_table_rejects_previous_epoch_even_same_timestamp() {
        let table = NormalizeGainTable::new(true, 1.0);
        let measurement = TrackMeasurement::new(-14000, Some(100), None);
        table.set_gain_with_measurement(1, 0.5, Some(measurement));
        let stale = table.range_fill_candidate(1).unwrap();
        table.reset(true);
        table.set_gain_with_measurement(1, 0.25, Some(measurement));
        let current = table.range_fill_candidate(1).unwrap();
        let range = NormalizeRange {
            lra_lu: 10.0,
            audio_duration_secs: 80.0,
        };
        assert!(!table.finish_range_fill(1, stale, TrackRange::Available(range)));
        assert_eq!(
            table.track_measurement(1).unwrap().range,
            TrackRange::Missing
        );
        assert!(table.finish_range_fill(1, current, TrackRange::Available(range)));
        assert_eq!(
            table.track_measurement(1).unwrap().range.available(),
            Some(range)
        );
        assert_eq!(table.gain(1), Some(0.25));
        assert_eq!(table.gain(2), None);
    }

    #[test]
    fn requests_are_exact_and_off_invalidates_old_results() {
        let table = NormalizeGainTable::new(true, 1.0);
        let old = table.begin_lookup(2, -14000).unwrap();
        assert!(table.begin_lookup(2, -14000).is_none());
        assert!(table.gain(2).is_none());
        table.reset(false);
        assert_eq!(table.gain(2), Some(1.0));
        table.reset(true);
        let new = table.begin_lookup(2, -16000).unwrap();
        assert!(!table.resolve(old, 2.0));
        assert_eq!(table.gain(2), None);
        assert!(table.resolve(new, 3.0));
        assert_eq!(table.gain(2), Some(3.0));
        assert_eq!(table.gain(1), None);

        table.reset(true);
        let superseded_by_scan = table.begin_lookup(1, -14000).unwrap();
        table.set_gain(1, 1.0);
        assert!(!table.resolve(superseded_by_scan, 4.0));
        assert_eq!(table.gain(1), Some(1.0));
    }
}
