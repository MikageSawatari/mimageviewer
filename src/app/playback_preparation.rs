//! App-wide ownership of work that prepares a player for playback.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use super::normalize::NormalizeMessage;
use super::{App, ViewerContextId};
use crate::video::normalize_scanner::NormalizeScanProgress;
use crate::video::normalize_types::{NormalizeMeasurement, NormalizeResult};

pub(crate) struct PlaybackPreparation {
    pub owner_context_id: ViewerContextId,
    pub fs_idx: usize,
    pub file_path: PathBuf,
    pub stream_index: usize,
    pub resume_owed: bool,
    pub step: PreparationStep,
}

pub(crate) enum PreparationStep {
    Normalize(NormalizeScan),
    Stem(StemJob),
}

pub(super) enum PreparationStepKind {
    Normalize,
    Stem(usize),
}

pub(crate) struct StemJob {
    pub work: crate::stem::worker::StemWork,
    pub position: (f64, u64),
}

pub(crate) struct NormalizeScan {
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<NormalizeScanProgress>,
    pub rx: mpsc::Receiver<NormalizeMessage>,
    pub target_lufs_milli: i32,
    pub provisional_result: Option<NormalizeResult>,
    pub _join: Option<JoinHandle<()>>,
}

impl PlaybackPreparation {
    pub(crate) fn normalize(&self) -> Option<&NormalizeScan> {
        match &self.step {
            PreparationStep::Normalize(scan) => Some(scan),
            PreparationStep::Stem(_) => None,
        }
    }

    pub(crate) fn normalize_mut(&mut self) -> Option<&mut NormalizeScan> {
        match &mut self.step {
            PreparationStep::Normalize(scan) => Some(scan),
            PreparationStep::Stem(_) => None,
        }
    }

    pub(crate) fn matches_target(
        &self,
        owner: ViewerContextId,
        fs_idx: usize,
        path: &std::path::Path,
        stream: usize,
    ) -> bool {
        self.owner_context_id == owner
            && self.fs_idx == fs_idx
            && self.file_path.as_path() == path
            && self.stream_index == stream
    }

    pub(crate) fn blocks_input(&self) -> bool {
        match &self.step {
            PreparationStep::Normalize(scan) => scan.provisional_result.is_none(),
            PreparationStep::Stem(_) => true,
        }
    }

    pub(super) fn holds_playback(&self) -> bool {
        self.blocks_input() || self.resume_owed
    }

    fn cancel(&self) {
        match &self.step {
            PreparationStep::Normalize(scan) => scan.cancel.store(true, Ordering::Release),
            PreparationStep::Stem(job) => job.work.cancel.store(true, Ordering::Release),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum PreparationFinishReason {
    Provisional(NormalizeResult),
    Done(NormalizeMeasurement),
    Failed(&'static str),
    Cancelled,
    NormalizeDisabled,
    StemDisabled,
    StemModeChanged,
    StemDone(crate::stem::store::StemKey, Arc<crate::stem::StemData>),
    StemFailed(crate::video::stem_source::StemOriginalReason),
    SupersededByOtherContext,
    SupersededInSameContext,
    TrackChanged,
    RemoteStarted,
    DiscardPlayer,
}

impl App {
    pub(crate) fn preparation_belongs_to_current_context(&self, fs_idx: usize) -> bool {
        self.playback_preparation
            .as_ref()
            .is_some_and(|preparation| {
                preparation.owner_context_id == self.projected_viewer_context_id()
                    && preparation.fs_idx == fs_idx
            })
    }

    #[cfg(windows)]
    pub(crate) fn preparation_owned_by_current_player(&self, fs_idx: usize) -> bool {
        self.preparation_belongs_to_current_context(fs_idx)
            && self
                .playback_preparation
                .as_ref()
                .is_some_and(|preparation| {
                    self.fs_video_player(fs_idx)
                        .is_some_and(|player| player.path() == &preparation.file_path)
                })
    }

    #[cfg(windows)]
    pub(crate) fn preparation_blocks_input(&self, fs_idx: usize) -> bool {
        self.fs_video_player(fs_idx).is_some_and(|player| {
            self.preparation_blocks_player(self.projected_viewer_context_id(), fs_idx, player)
        })
    }

    #[cfg(windows)]
    pub(super) fn preparation_blocks_player(
        &self,
        owner: ViewerContextId,
        fs_idx: usize,
        player: &crate::video::VideoPlayer,
    ) -> bool {
        self.playback_preparation
            .as_ref()
            .is_some_and(|preparation| {
                preparation.blocks_input()
                    && player.applied_audio_stream_index().is_some_and(|stream| {
                        preparation.matches_target(owner, fs_idx, player.path(), stream)
                    })
            })
    }

    #[cfg(windows)]
    pub(super) fn preparation_normalize_ui_state(
        &self,
        owner: ViewerContextId,
        fs_idx: usize,
        player: Option<&crate::video::VideoPlayer>,
        state: crate::video::normalize_types::NormalizeUiState,
    ) -> crate::video::normalize_types::NormalizeUiState {
        use crate::video::normalize_types::NormalizeUiState;
        if player.is_some_and(|player| self.preparation_blocks_player(owner, fs_idx, player)) {
            NormalizeUiState::Scanning
        } else {
            state
        }
    }

    #[cfg(windows)]
    pub(crate) fn preparation_progress(
        &self,
        fs_idx: usize,
    ) -> Option<crate::video::normalize_types::NormalizeProgressSnapshot> {
        use crate::video::normalize_types::NormalizeProgressSnapshot;
        if !self.preparation_blocks_input(fs_idx) {
            return None;
        }
        let (progress, stem, elapsed_secs) = match &self.playback_preparation.as_ref()?.step {
            PreparationStep::Normalize(scan) => (&scan.progress, false, 0),
            PreparationStep::Stem(job) => (
                &job.work.progress,
                true,
                job.work.started_at.elapsed().as_secs(),
            ),
        };
        Some(NormalizeProgressSnapshot {
            pts_processed_ms: progress.pts_processed_ms.load(Ordering::Acquire),
            duration_ms: progress.duration_ms.load(Ordering::Acquire),
            indeterminate: progress.indeterminate.load(Ordering::Acquire),
            stem,
            elapsed_secs,
        })
    }

    #[cfg(windows)]
    pub(crate) fn preparation_allows_volume_off(&self, action: crate::keymap::KeyAction) -> bool {
        match action {
            crate::keymap::KeyAction::VideoNormalizeToggle => self.settings.audio_normalize_enabled,
            crate::keymap::KeyAction::VideoPartVolumeToggle => {
                self.stem_control.configuration.enabled
            }
            _ => false,
        }
    }

    #[cfg(windows)]
    pub(super) fn next_preparation_step(
        &self,
        fs_idx: usize,
        resume_owed: bool,
    ) -> Option<PreparationStepKind> {
        if self.normalize_auto_scan_target_ready(fs_idx) {
            Some(PreparationStepKind::Normalize)
        } else if let Some(stream) = self.stem_preparation_needed(fs_idx, resume_owed) {
            Some(PreparationStepKind::Stem(stream))
        } else {
            None
        }
    }

    #[cfg(windows)]
    pub(super) fn begin_preparation(&mut self, fs_idx: usize, resume_owed: bool) {
        let reason = if self
            .playback_preparation
            .as_ref()
            .is_some_and(|preparation| {
                preparation.owner_context_id == self.projected_viewer_context_id()
            }) {
            PreparationFinishReason::SupersededInSameContext
        } else {
            PreparationFinishReason::SupersededByOtherContext
        };
        self.finish_preparation(reason);
        self.range_fill.take();
        if let Some(player) = self.fs_video_player(fs_idx) {
            if resume_owed {
                player.set_audio_preroll_suspended(true);
                player.set_playing_internal(false, crate::video::InternalContinuation::Normalize);
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn relinquish_preparation_resume(&mut self, fs_idx: usize) {
        if self.preparation_owned_by_current_player(fs_idx) {
            if let Some(preparation) = self.playback_preparation.as_mut() {
                preparation.resume_owed = false;
            }
        }
    }

    /// The only terminal boundary. Cancel even if the owner was already retired;
    /// dropping the handle detaches the worker and never waits on the UI thread.
    pub(crate) fn finish_preparation(&mut self, reason: PreparationFinishReason) {
        if self
            .playback_preparation
            .as_ref()
            .is_some_and(|p| match &p.step {
                PreparationStep::Normalize(_) => matches!(
                    reason,
                    PreparationFinishReason::StemDisabled
                        | PreparationFinishReason::StemModeChanged
                ),
                PreparationStep::Stem(_) => {
                    matches!(reason, PreparationFinishReason::NormalizeDisabled)
                }
            })
        {
            return;
        }
        #[cfg(windows)]
        {
            let Some(owner) = self
                .playback_preparation
                .as_ref()
                .map(|p| p.owner_context_id)
            else {
                return;
            };
            if !matches!(reason, PreparationFinishReason::DiscardPlayer)
                && owner != self.projected_viewer_context_id()
                && matches!(
                    self.viewer_context_residence(owner),
                    super::viewer_context_registry::ContextResidence::AtRest
                )
            {
                self.with_viewer_context(owner, |app| app.finish_preparation(reason))
                    .expect("live preparation owner must mount for release");
                return;
            }
            if owner == self.projected_viewer_context_id()
                && let PreparationFinishReason::Provisional(result) = reason
            {
                self.apply_preparation_provisional(result);
                return;
            }
        }
        let Some(preparation) = self.playback_preparation.take() else {
            return;
        };
        preparation.cancel();
        #[cfg(windows)]
        if preparation.owner_context_id == self.projected_viewer_context_id() {
            match &preparation.step {
                PreparationStep::Normalize(_) => {
                    self.finish_normalize_preparation(preparation, reason)
                }
                PreparationStep::Stem(_) => self.finish_stem_preparation(preparation, reason),
            }
        } else {
            crate::logger::log(format!(
                "playback preparation owner discarded: {:?} idx={} reason={reason:?}",
                preparation.owner_context_id, preparation.fs_idx
            ));
        }
        #[cfg(not(windows))]
        let _ = reason;
    }

    #[cfg(windows)]
    fn apply_preparation_provisional(&mut self, result: NormalizeResult) {
        use super::native_video::apply_normalize_gain_with_perf;
        use super::normalize::NormalizeTargetKey;
        use crate::video::normalize_types::NormalizeUiState;
        let preparation = self.playback_preparation.as_ref().unwrap();
        let fs_idx = preparation.fs_idx;
        let stream = preparation.stream_index;
        let target_lufs_milli = preparation.normalize().unwrap().target_lufs_milli;
        let path = preparation.file_path.clone();
        let resume_owed = preparation.resume_owed;
        let valid = self.preparation_owned_by_current_player(fs_idx);
        if valid {
            self.stem_note_lookup_miss(
                fs_idx,
                stream,
                crate::video::stem_source::StemOriginalReason::LongerThanTenMinutes,
            );
            let player = self.fs_video_player(fs_idx).unwrap();
            apply_normalize_gain_with_perf(
                player,
                fs_idx,
                stream,
                10.0_f64.powf(result.gain_db as f64 / 20.0),
                result.gain_db,
                None,
                "scan_provisional",
            );
            let selected = player.applied_audio_stream_index() == Some(stream);
            if selected || !resume_owed {
                release_preparation_playback(player, resume_owed);
            }
            let preparation = self.playback_preparation.as_mut().unwrap();
            if selected {
                preparation.resume_owed = false;
            }
            preparation.normalize_mut().unwrap().provisional_result = Some(result);
            self.normalize_ui_states.insert(
                NormalizeTargetKey::new(fs_idx, path.clone(), stream),
                NormalizeUiState::ProvisionalApplied {
                    gain_db: result.gain_db,
                },
            );
        }
        self.emit_normalize_scan_diagnostic(
            fs_idx,
            &path,
            "normalize_scan_provisional",
            if valid { "applied" } else { "stale" },
            Some(result.gain_db),
            target_lufs_milli,
        );
    }

    #[cfg(windows)]
    fn finish_normalize_preparation(
        &mut self,
        preparation: PlaybackPreparation,
        reason: PreparationFinishReason,
    ) {
        use super::native_video::apply_normalize_gain_with_perf;
        use super::normalize::NormalizeTargetKey;
        use crate::video::normalize_gain::TrackMeasurement;
        use crate::video::normalize_types::NormalizeUiState;
        use PreparationFinishReason::*;

        let fs_idx = preparation.fs_idx;
        let stream = preparation.stream_index;
        let path = &preparation.file_path;
        let key = NormalizeTargetKey::new(fs_idx, path.clone(), stream);
        let provisional = preparation.normalize().unwrap().provisional_result;
        let target_lufs_milli = preparation.normalize().unwrap().target_lufs_milli;
        let mut gain_db = provisional.map(|result| result.gain_db);
        let mut status = match reason {
            Provisional(_) => unreachable!("provisional keeps the preparation"),
            Done(_) => "done",
            Failed(status) => status,
            Cancelled => "user_cancelled",
            NormalizeDisabled => "normalize_disabled",
            SupersededByOtherContext | SupersededInSameContext => "superseded",
            TrackChanged => "track_changed",
            RemoteStarted => "remote_started",
            DiscardPlayer => "owner_cleanup",
            StemDisabled | StemModeChanged | StemDone(..) | StemFailed(_) => {
                unreachable!("stem result on normalize preparation")
            }
        };
        if matches!(reason, DiscardPlayer) {
            self.emit_normalize_scan_diagnostic(
                fs_idx,
                path,
                "normalize_scan_terminal",
                status,
                gain_db,
                target_lufs_milli,
            );
            return;
        }

        let valid = self
            .fs_video_player(fs_idx)
            .is_some_and(|player| player.path() == path);
        let measured = if let Done(measured) = reason {
            let result = measured.result;
            gain_db = Some(result.gain_db);
            let scanned_at = self.audio_normalize_db.as_ref().and_then(|db| {
                match db.upsert(path, stream, &measured) {
                    Ok(scanned_at) => scanned_at,
                    Err(error) => {
                        crate::logger::log(format!("normalize measurement save failed: {error}"));
                        None
                    }
                }
            });
            Some((
                result,
                TrackMeasurement::new(
                    result.target_lufs_milli,
                    scanned_at,
                    measured.range,
                    result.true_peak_db,
                ),
            ))
        } else {
            None
        };
        let mut release = None;
        if self.stem_control.configuration.enabled
            && let Some(player) = self.fs_video_player(fs_idx).filter(|_| valid)
        {
            use crate::video::stem_source::StemOriginalReason as Reason;
            let yielded = matches!(reason, SupersededByOtherContext)
                && player.applied_audio_stream_index() == Some(stream)
                && (preparation.resume_owed || player.intent_playing());
            if matches!(reason, Cancelled) {
                self.stem_note_lookup_miss(fs_idx, stream, Reason::Cancelled);
            } else if yielded {
                self.stem_note_lookup_miss(fs_idx, stream, Reason::Yielded);
            }
        }
        if let Some(player) = self.fs_video_player(fs_idx).filter(|_| valid) {
            let selected = player.applied_audio_stream_index() == Some(stream);
            let yielded = matches!(reason, SupersededByOtherContext) && selected;
            let suppress = matches!(reason, Cancelled | Failed(_))
                || (yielded && (preparation.resume_owed || player.intent_playing()));
            let keep_provisional =
                provisional.is_some() && (yielded || matches!(reason, Failed(_)));
            let ui_state = if let Some((result, measurement)) = measured {
                apply_normalize_gain_with_perf(
                    player,
                    fs_idx,
                    stream,
                    10.0_f64.powf(result.gain_db as f64 / 20.0),
                    result.gain_db,
                    Some(measurement),
                    "scan_done",
                );
                NormalizeUiState::OnApplied {
                    gain_db: result.gain_db,
                }
            } else if keep_provisional {
                NormalizeUiState::ProvisionalApplied {
                    gain_db: provisional.unwrap().gain_db,
                }
            } else {
                if matches!(
                    reason,
                    Cancelled | Failed(_) | NormalizeDisabled | RemoteStarted
                ) {
                    player.set_normalize_gain_for_stream(stream, 1.0);
                }
                if matches!(reason, NormalizeDisabled) {
                    NormalizeUiState::Off
                } else {
                    NormalizeUiState::OnUnmeasured
                }
            };
            let resume = preparation.resume_owed
                && !matches!(reason, RemoteStarted)
                && (selected
                    || matches!(
                        reason,
                        NormalizeDisabled
                            | SupersededByOtherContext
                            | SupersededInSameContext
                            | TrackChanged
                    ));
            if suppress {
                self.normalize_auto_scan_suppressed.insert(key.clone());
            }
            if matches!(reason, NormalizeDisabled) {
                self.normalize_auto_scan_suppressed.remove(&key);
            }
            self.normalize_ui_states.insert(key.clone(), ui_state);
            release = Some((selected, resume));
        }
        if matches!(reason, Done(_)) {
            self.normalize_auto_scan_suppressed.remove(&key);
            if !valid {
                status = "done_stale";
            }
        } else if matches!(reason, Failed(_)) {
            self.normalize_auto_scan_suppressed.insert(key);
            if !valid {
                status = "stale_terminal";
            }
        }
        self.emit_normalize_scan_diagnostic(
            fs_idx,
            path,
            "normalize_scan_terminal",
            status,
            gain_db,
            target_lufs_milli,
        );
        if let Some((selected, resume)) = release {
            // A terminal stage can advance only on its still-applied stream.
            // The normal track-change poll admits other streams.
            if selected && matches!(reason, Done(_) | Failed(_) | NormalizeDisabled) {
                match self.next_preparation_step(fs_idx, resume) {
                    Some(PreparationStepKind::Normalize) => {
                        self.start_normalize_scan_inner(fs_idx, Some(preparation.resume_owed));
                        return;
                    }
                    Some(PreparationStepKind::Stem(stream)) if provisional.is_none() => {
                        if self.start_stem_preparation(
                            fs_idx,
                            stream,
                            preparation.resume_owed.then_some(true),
                        ) {
                            return;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(player) = self.fs_video_player(fs_idx) {
                release_preparation_playback(player, resume);
                if self.stem_control.configuration.enabled {
                    player.recheck_stem_playback_readiness();
                }
            }
        }
    }

    #[cfg(windows)]
    fn finish_stem_preparation(
        &mut self,
        preparation: PlaybackPreparation,
        reason: PreparationFinishReason,
    ) {
        use crate::video::stem_source::{StemOriginalReason as Reason, StemTrackSource as Source};
        use PreparationFinishReason::*;
        if matches!(reason, DiscardPlayer) {
            return;
        }
        let idx = preparation.fs_idx;
        let stream = preparation.stream_index;
        let PreparationStep::Stem(job) = preparation.step else {
            unreachable!()
        };
        let Some(player) = self
            .fs_video_player(idx)
            .filter(|player| player.path() == &preparation.file_path)
        else {
            return;
        };
        let reason = if matches!(reason, StemDone(..) | StemFailed(_))
            && player.stem_active_stream() != Some(stream)
        {
            TrackChanged
        } else {
            reason
        };
        let resume = preparation.resume_owed && !matches!(reason, RemoteStarted);
        let mode_changed = matches!(reason, StemModeChanged);
        let save = match reason {
            StemDone(key, data) => {
                player.stem_table().set(stream, Source::Ready(data.clone()));
                Some((key, data))
            }
            StemModeChanged => {
                player.stem_table().set(stream, Source::Lookup(None));
                None
            }
            Cancelled => {
                player
                    .stem_table()
                    .set(stream, Source::Original(Reason::Cancelled));
                None
            }
            StemFailed(reason) => {
                player.stem_table().set(stream, Source::Original(reason));
                None
            }
            Failed(_) => {
                player
                    .stem_table()
                    .set(stream, Source::Original(Reason::Failed));
                None
            }
            SupersededByOtherContext if resume => {
                player
                    .stem_table()
                    .set(stream, Source::Original(Reason::Yielded));
                None
            }
            _ => {
                player
                    .stem_table()
                    .set(stream, Source::Original(Reason::Unprepared));
                None
            }
        };
        let reseek = save.is_some() || mode_changed;
        if reseek {
            self.tick_stem_boundary(idx);
            self.resume_after_stem_preparation_at(idx, resume, Some(job.position));
            let changed = if let Some(player) = self.fs_video_player(idx) {
                player.set_audio_preroll_suspended(false);
                player
                    .stem_applied_stream()
                    .is_some_and(|applied| applied != stream)
            } else {
                false
            };
            if changed && !mode_changed {
                self.start_normalize_lookups_for_selected_tracks(idx);
                self.start_stem_lookup(idx);
            }
        } else {
            player.set_audio_preroll_suspended(false);
            if resume {
                player.set_playing_internal(true, crate::video::InternalContinuation::Normalize);
            }
            player.recheck_stem_playback_readiness();
        }
        if let Some((key, data)) = save {
            let _ = self.stem_store.save(
                key,
                preparation.file_path,
                data,
                self.settings.stem_cache_limit(),
            );
        }
        #[cfg(test)]
        if resume {
            PREPARATION_RESUME_CALLS.with(|calls| calls.set(calls.get() + 1));
        }
    }
}

#[cfg(test)]
pub(crate) fn test_provisional_result() -> NormalizeResult {
    NormalizeResult {
        gain_db: -3.0,
        integrated_lufs: -11.0,
        true_peak_db: -1.0,
        target_lufs_milli: -14_000,
    }
}

#[cfg(windows)]
fn release_preparation_playback(player: &crate::video::VideoPlayer, resume_owed: bool) {
    if resume_owed {
        player.set_playing_internal(true, crate::video::InternalContinuation::Normalize);
        #[cfg(test)]
        PREPARATION_RESUME_CALLS.with(|calls| calls.set(calls.get() + 1));
    }
    player.set_audio_preroll_suspended(false);
}

#[cfg(all(test, windows))]
thread_local! {
    static PREPARATION_RESUME_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(test, windows))]
pub(crate) fn take_preparation_resume_calls() -> usize {
    PREPARATION_RESUME_CALLS.with(|calls| calls.replace(0))
}
