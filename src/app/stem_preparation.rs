//! Shared Part controls and asynchronous cache lookup. The preparation itself
//! remains owned by PlaybackPreparation.
use super::{App, FsCacheEntry};
use crate::stem::{
    StemData, StemMode,
    store::StemKey,
    worker::{StemWorkRequest, StemWorker},
};
use crate::video::{
    clock::AvClock,
    stem_source::{
        StemLookupRequest, StemMixLevels, StemOriginalReason as Reason, StemPartState,
        StemTrackSource as Source, effective_levels,
    },
};
use std::sync::{Arc, Weak, mpsc};

#[derive(Clone, PartialEq)]
pub(crate) struct StemConfiguration {
    pub enabled: bool,
    pub mode: StemMode,
    pub knobs: [[f32; 4]; 2],
    pub states: [[StemPartState; 4]; 2],
}

impl Default for StemConfiguration {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: StemMode::Vocals,
            knobs: [[1.0; 4]; 2],
            states: [[StemPartState::Normal; 4]; 2],
        }
    }
}

pub(crate) fn offered_stem_modes() -> &'static [StemMode] {
    &[StemMode::Vocals, StemMode::Four]
}

impl StemConfiguration {
    pub(crate) fn from_settings(settings: &crate::settings::Settings) -> Self {
        let saved = if settings.audio_stem_mode == StemMode::Four.index() as u32 {
            StemMode::Four
        } else {
            StemMode::Vocals
        };
        let mode = if offered_stem_modes().contains(&saved) {
            saved
        } else {
            StemMode::Vocals
        };
        let mut configuration = Self {
            enabled: settings.audio_stem_enabled,
            mode,
            ..Self::default()
        };
        for (knob, value) in configuration.knobs[StemMode::Vocals.index()]
            .iter_mut()
            .zip(settings.audio_stem_vocal_levels)
        {
            *knob = value.min(100) as f32 / 100.0;
        }
        configuration.knobs[StemMode::Four.index()] = settings
            .audio_stem_four_levels
            .map(|v| v.min(100) as f32 / 100.0);
        configuration
    }

    pub(super) fn write_settings(&self, settings: &mut crate::settings::Settings) {
        settings.audio_stem_enabled = self.enabled;
        settings.audio_stem_mode = self.mode.index() as u32;
        settings.audio_stem_vocal_levels = std::array::from_fn(|i| {
            (self.knobs[StemMode::Vocals.index()][i] * 100.0).round() as u32
        });
        settings.audio_stem_four_levels =
            self.knobs[StemMode::Four.index()].map(|v| (v * 100.0).round() as u32);
    }

    fn gains(&self) -> [f32; 4] {
        let index = self.mode.index();
        let mut states = self.states[index];
        states[self.mode.part_names().len()..].fill(StemPartState::Normal);
        effective_levels(self.knobs[index], states)
    }
}

impl StemControl {
    pub(super) fn from_settings(settings: &mut crate::settings::Settings) -> Self {
        let configuration = StemConfiguration::from_settings(settings);
        configuration.write_settings(settings);
        let control = Self {
            configuration,
            ..Self::default()
        };
        control
            .levels
            .set(control.configuration.enabled, control.configuration.gains());
        control
    }
}

enum LookupPhase {
    Model,
    Key(mpsc::Receiver<Option<StemKey>>),
    Data(mpsc::Receiver<Option<Arc<StemData>>>),
}

struct PendingLookup {
    player: u64,
    clock: Weak<AvClock>,
    request: StemLookupRequest,
    phase: LookupPhase,
    miss: Option<Reason>,
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum StemRestartKind {
    Configuration,
    Disabled,
    ModelInstalled,
}

#[cfg(windows)]
struct StemRestart {
    idx: usize,
    suspended: bool,
}

#[derive(Default)]
pub(crate) struct StemControl {
    pub configuration: StemConfiguration,
    pub levels: Arc<StemMixLevels>,
    lookups: Vec<PendingLookup>,
    worker: StemWorker,
    #[cfg(test)]
    model_for_test: Option<(std::path::PathBuf, String)>,
    #[cfg(test)]
    key_reply_for_test: Option<mpsc::Receiver<Option<StemKey>>>,
    #[cfg(test)]
    data_reply_for_test: Option<mpsc::Receiver<Option<Arc<StemData>>>>,
}

fn stem_duration_exceeds_limit(duration: f64) -> bool {
    duration > 2.0 * 60.0 * 60.0
}

fn miss_reason(duration: f64, miss: Option<Reason>) -> Reason {
    if stem_duration_exceeds_limit(duration) {
        Reason::Unavailable
    } else if let Some(reason) = miss {
        reason
    } else if duration > crate::video::normalize_scanner::PROVISIONAL_SCAN_AFTER_SECS {
        Reason::LongerThanTenMinutes
    } else {
        Reason::Unprepared
    }
}

impl App {
    #[cfg(windows)]
    pub(super) fn stem_resident_updates_needed(&self) -> bool {
        self.stem_control.configuration.enabled
            && (!self.stem_control.lookups.is_empty()
                || self.playback_preparation.as_ref().is_some_and(|p| {
                    matches!(
                        p.step,
                        super::playback_preparation::PreparationStep::Stem(_)
                    )
                }))
    }

    pub(super) fn poll_stem_model_for_viewer(&mut self, ctx: &egui::Context) {
        // A detached playback screen may be mounted while the main grid has no
        // player. Check its model before the first Part press too.
        if self
            .fullscreen_idx
            .is_some_and(|idx| self.fs_video_player(idx).is_some())
            || (self.stem_control.configuration.enabled
                && self
                    .stem_control
                    .lookups
                    .iter()
                    .any(|lookup| matches!(lookup.phase, LookupPhase::Model)))
        {
            self.poll_stem_setup(ctx);
        }
    }
    fn stem_preparation_model(
        &mut self,
        mode: StemMode,
    ) -> Option<Option<(std::path::PathBuf, String)>> {
        #[cfg(test)]
        if let Some(model) = &self.stem_control.model_for_test {
            return Some(Some(model.clone()));
        }
        self.stem_setup.preparation_model(mode)
    }

    fn capture_stem_lookup_key(
        &mut self,
        idx: usize,
        stream: usize,
        mode: StemMode,
        version: String,
    ) -> mpsc::Receiver<Option<StemKey>> {
        #[cfg(test)]
        if let Some(reply) = self.stem_control.key_reply_for_test.take() {
            return reply;
        }
        let path = self.fs_video_player(idx).unwrap().path().clone();
        self.stem_store.capture_key(path, stream, mode, version)
    }

    fn lookup_stem_data(&mut self, key: StemKey) -> mpsc::Receiver<Option<Arc<StemData>>> {
        #[cfg(test)]
        if let Some(reply) = self.stem_control.data_reply_for_test.take() {
            return reply;
        }
        self.stem_store.lookup(key)
    }

    #[cfg(windows)]
    pub(crate) fn change_stem_configuration(&mut self, configuration: StemConfiguration) {
        use super::playback_preparation::{PreparationFinishReason as Finish, PreparationStep};
        let old = &self.stem_control.configuration;
        let restart = configuration.enabled && (!old.enabled || old.mode != configuration.mode);
        let disabling = old.enabled && !configuration.enabled;
        let mode_changed = old.mode != configuration.mode;
        let gains = configuration.gains();
        let enabled = configuration.enabled;
        configuration.write_settings(&mut self.settings);
        self.stem_control.configuration = configuration;
        if disabling {
            self.stem_control.levels.set(false, gains);
        }
        let finishing = self.playback_preparation.as_ref().and_then(|p| {
            matches!(p.step, PreparationStep::Stem(_)).then_some((p.owner_context_id, p.fs_idx))
        });
        if disabling {
            self.finish_preparation(Finish::StemDisabled);
        } else if mode_changed {
            self.finish_preparation(Finish::StemModeChanged);
        }
        if restart || disabling {
            self.stem_control.lookups.clear();
            let kind = if disabling {
                StemRestartKind::Disabled
            } else {
                StemRestartKind::Configuration
            };
            self.restart_stem_players(kind, finishing.filter(|_| mode_changed));
        } else {
            self.stem_control.levels.set(enabled, gains);
        }
    }

    #[cfg(windows)]
    pub(crate) fn select_stem_mode(&mut self, ctx: &egui::Context, mode: StemMode) -> bool {
        if !offered_stem_modes().contains(&mode) || self.stem_control.configuration.mode == mode {
            return false;
        }
        let mut config = self.stem_control.configuration.clone();
        config.mode = mode;
        self.change_stem_configuration(config);
        self.schedule_settings_save(ctx, std::time::Instant::now());
        true
    }

    #[cfg(windows)]
    pub(crate) fn stem_model_installed(&mut self, mode: StemMode) {
        let config = &self.stem_control.configuration;
        if config.enabled && config.mode == mode {
            self.restart_stem_players(StemRestartKind::ModelInstalled, None);
        }
    }

    #[cfg(windows)]
    fn restart_stem_players(
        &mut self,
        kind: StemRestartKind,
        finished: Option<(super::ViewerContextId, usize)>,
    ) {
        let current = self.projected_viewer_context_id();
        let mut restarts = vec![(current, self.arm_stem_restart(kind, finished))];
        for owner in self.viewer_context_ids() {
            if owner != current {
                let work = self
                    .with_viewer_context_state(owner, |app| app.arm_stem_restart(kind, finished))
                    .expect("live stem viewer must mount");
                restarts.push((owner, work));
            }
        }
        // All old preroll is held before the shared enabled/gains word changes.
        let config = &self.stem_control.configuration;
        self.stem_control.levels.set(config.enabled, config.gains());
        for (owner, work) in restarts {
            if owner == current {
                self.issue_stem_restarts(work);
            } else {
                self.with_viewer_context_state(owner, |app| app.issue_stem_restarts(work))
                    .expect("live stem viewer must mount");
            }
        }
    }

    #[cfg(windows)]
    fn arm_stem_restart(
        &mut self,
        kind: StemRestartKind,
        finished: Option<(super::ViewerContextId, usize)>,
    ) -> Vec<StemRestart> {
        let ids: Vec<_> = self.fs_cache.keys().copied().collect();
        let mut work = Vec::new();
        for idx in ids {
            let Some(player) = self.fs_video_player(idx) else {
                continue;
            };
            if !player.uses_stem_levels(&self.stem_control.levels) {
                continue;
            }
            if kind == StemRestartKind::Disabled {
                player.recheck_stem_playback_readiness();
                continue;
            }
            if kind == StemRestartKind::ModelInstalled
                && stem_duration_exceeds_limit(player.duration())
            {
                continue;
            }
            if let Some(stream) = player.stem_active_stream()
                && (if kind == StemRestartKind::ModelInstalled {
                    matches!(
                        player.stem_table().get(stream),
                        Source::Original(Reason::Unavailable)
                    )
                } else {
                    !matches!(player.stem_table().get(stream), Source::Ready(data) if data.mode == self.stem_control.configuration.mode)
                })
                && finished != Some((self.projected_viewer_context_id(), idx))
                && !player.is_at_eof()
            {
                let suspended = player.audio_preroll_suspended();
                player.set_audio_preroll_suspended(true);
                work.push(StemRestart { idx, suspended });
            }
            if kind == StemRestartKind::ModelInstalled {
                player.stem_table().restart_unavailable();
            } else {
                player
                    .stem_table()
                    .restart_lookup(self.stem_control.configuration.mode);
            }
        }
        work
    }

    #[cfg(windows)]
    fn issue_stem_restarts(&mut self, work: Vec<StemRestart>) {
        for StemRestart { idx, suspended } in work {
            let Some(player) = self.fs_video_player(idx) else {
                continue;
            };
            let play = player.stem_requested_playback() && !player.is_at_eof();
            self.tick_stem_boundary(idx);
            self.resume_after_stem_preparation(idx, play);
            if let Some(player) = self.fs_video_player(idx) {
                player.set_audio_preroll_suspended(suspended);
            }
        }
    }

    pub(super) fn start_stem_lookup(&mut self, idx: usize) {
        if !self.stem_control.configuration.enabled {
            return;
        }
        let Some(player) = self.fs_video_player(idx) else {
            return;
        };
        let Some(stream) = player.stem_applied_stream() else {
            return;
        };
        if !matches!(player.stem_table().get(stream), Source::Lookup(None)) {
            return;
        }
        #[cfg(windows)]
        let miss = matches!(
            self.normalize_ui_state_for_player(idx),
            crate::video::normalize_types::NormalizeUiState::ProvisionalApplied { .. }
        )
        .then_some(Reason::LongerThanTenMinutes);
        #[cfg(not(windows))]
        let miss = None;
        self.begin_stem_lookup_for_stream(idx, stream, miss);
    }

    fn begin_stem_lookup_for_stream(&mut self, idx: usize, stream: usize, miss: Option<Reason>) {
        let Some(player) = self.fs_video_player(idx) else {
            return;
        };
        let Some(request) = player.stem_table().begin_lookup(stream) else {
            return;
        };
        let id = player.media_identity();
        let clock = player.stem_clock();
        self.stem_control.lookups.push(PendingLookup {
            player: id,
            clock,
            request,
            phase: LookupPhase::Model,
            miss,
        });
    }

    pub(super) fn poll_stem_lookups(&mut self) {
        if !self.stem_control.configuration.enabled {
            return;
        }
        let mut pending = std::mem::take(&mut self.stem_control.lookups);
        for mut lookup in pending.drain(..) {
            let Some(clock) = lookup.clock.upgrade() else {
                continue;
            };
            if !matches!(clock.stem_playback.table.get(lookup.request.stream_index), Source::Lookup(Some(request)) if request == lookup.request)
            {
                continue;
            }
            let Some(idx) = self.fs_cache.iter().find_map(|(&idx, entry)| match entry {
                FsCacheEntry::Video { player, .. } if player.media_identity() == lookup.player => {
                    Some(idx)
                }
                _ => None,
            }) else {
                self.stem_control.lookups.push(lookup);
                continue;
            };
            let value = loop {
                match &lookup.phase {
                    LookupPhase::Model => {
                        let mode = self.stem_control.configuration.mode;
                        match self.stem_preparation_model(mode) {
                            None => {
                                break None;
                            }
                            Some(None) => break Some(Source::Original(Reason::Unavailable)),
                            Some(Some((_, version))) => {
                                lookup.phase = LookupPhase::Key(self.capture_stem_lookup_key(
                                    idx,
                                    lookup.request.stream_index,
                                    mode,
                                    version,
                                ));
                                continue;
                            }
                        }
                    }
                    LookupPhase::Key(rx) => match rx.try_recv() {
                        Ok(Some(key)) => {
                            lookup.phase = LookupPhase::Data(self.lookup_stem_data(key));
                            continue;
                        }
                        Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                            break Some(Source::Original(Reason::Failed));
                        }
                        Err(mpsc::TryRecvError::Empty) => {
                            break None;
                        }
                    },
                    LookupPhase::Data(rx) => match rx.try_recv() {
                        Ok(Some(data)) => break Some(Source::Ready(data)),
                        Ok(None) => {
                            break Some(Source::Original(miss_reason(
                                self.fs_video_player(idx).unwrap().duration(),
                                lookup.miss,
                            )));
                        }
                        Err(mpsc::TryRecvError::Disconnected) => {
                            break Some(Source::Original(Reason::Failed));
                        }
                        Err(mpsc::TryRecvError::Empty) => {
                            break None;
                        }
                    },
                }
            };
            let Some(value) = value else {
                self.stem_control.lookups.push(lookup);
                continue;
            };
            let player = self.fs_video_player(idx).unwrap();
            if player.stem_table().resolve(lookup.request, value) {
                player.recheck_stem_playback_readiness();
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn rearm_stem_lookups_after_transfer(&mut self) {
        if !self.stem_control.configuration.enabled {
            return;
        }
        let ids: Vec<_> = self.fs_cache.keys().copied().collect();
        for idx in ids {
            let Some(player) = self.fs_video_player(idx) else {
                continue;
            };
            let id = player.media_identity();
            let clock = player.stem_clock();
            let has_audio = player.stem_active_stream().is_some();
            let streams = player.stem_table().rearm_pending_after_context_transfer();
            let misses: std::collections::HashMap<_, _> = self
                .stem_control
                .lookups
                .iter()
                .filter(|lookup| lookup.player == id)
                .map(|lookup| (lookup.request.stream_index, lookup.miss))
                .collect();
            self.stem_control.lookups.retain(|lookup| {
                lookup.player != id || !streams.contains(&lookup.request.stream_index)
            });
            if has_audio {
                for stream in streams {
                    let player = self.fs_video_player(idx).unwrap();
                    if let Some(request) = player.stem_table().begin_lookup(stream) {
                        self.stem_control.lookups.push(PendingLookup {
                            player: id,
                            clock: clock.clone(),
                            request,
                            phase: LookupPhase::Model,
                            miss: misses.get(&stream).copied().flatten(),
                        });
                    }
                }
            }
            self.start_stem_lookup(idx);
        }
    }

    #[cfg(windows)]
    pub(super) fn stem_note_lookup_miss(&mut self, idx: usize, stream: usize, reason: Reason) {
        if !self.stem_control.configuration.enabled {
            return;
        }
        let Some(player) = self.fs_video_player(idx) else {
            return;
        };
        let id = player.media_identity();
        match player.stem_table().get(stream) {
            Source::Original(Reason::Unprepared) => player.stem_table().set(
                stream,
                Source::Original(miss_reason(player.duration(), Some(reason))),
            ),
            Source::Lookup(Some(request)) => {
                if let Some(lookup) = self
                    .stem_control
                    .lookups
                    .iter_mut()
                    .find(|lookup| lookup.player == id && lookup.request == request)
                {
                    lookup.miss = Some(reason);
                }
            }
            Source::Lookup(None) if player.stem_active_stream().is_some() => {
                let wake = player.ui_wake_handle();
                self.begin_stem_lookup_for_stream(idx, stream, Some(reason));
                wake.wake();
            }
            _ => {}
        }
    }

    #[cfg(windows)]
    pub(super) fn stem_preparation_needed(&self, idx: usize, resume_owed: bool) -> Option<usize> {
        self.stem_preparation_ready_for_resume(idx).filter(|_| {
            resume_owed
                || self
                    .fs_video_player(idx)
                    .is_some_and(|player| player.stem_requested_playback())
        })
    }

    #[cfg(windows)]
    fn stem_preparation_ready_for_resume(&self, idx: usize) -> Option<usize> {
        if !self.stem_control.configuration.enabled || self.fullscreen_idx != Some(idx) {
            return None;
        }
        let player = self.fs_video_player(idx)?;
        let stream = player.stem_applied_stream()?;
        (!player.is_at_eof()
            && matches!(
                player.stem_table().get(stream),
                Source::Original(Reason::Unprepared)
            )
            && (!self.settings.audio_normalize_enabled
                || matches!(
                    player.normalize_track_gain(stream),
                    crate::video::normalize_gain::NormalizeTrackGain::Gain(_)
                )))
        .then_some(stream)
    }

    #[cfg(windows)]
    pub(super) fn tick_stem_boundary(&mut self, idx: usize) {
        let mode = self.video_audio_mode;
        let vst = self.video_audio_vst.as_ref().map(|state| state.fs_idx);
        self.tick_media_loop_boundary(idx, mode, vst);
    }

    #[cfg(windows)]
    fn stem_worker_activity(&self) -> Box<dyn FnOnce() -> super::LocalAiActivityLease + Send> {
        let active = self.local_ai_activity.clone();
        let idle = self.idle_prepare.owner.activity_source();
        let diagnostic = self.diagnostic_checkpoint.clone();
        Box::new(move || {
            let mut lease = super::LocalAiActivityLease::new(active);
            lease.attach_idle_activity(&idle);
            lease.diagnostic = diagnostic.as_ref().map(|publisher| publisher.activity());
            lease
        })
    }

    #[cfg(windows)]
    pub(super) fn start_stem_preparation(
        &mut self,
        idx: usize,
        stream: usize,
        resume: Option<bool>,
    ) -> bool {
        use super::playback_preparation::{
            PlaybackPreparation, PreparationFinishReason, PreparationStep, StemJob,
        };
        let mode = self.stem_control.configuration.mode;
        let Some(player) = self.fs_video_player(idx) else {
            return false;
        };
        if player.stem_applied_stream() != Some(stream)
            || !matches!(
                player.stem_table().get(stream),
                Source::Original(Reason::Unprepared)
            )
        {
            return false;
        }
        let Some(model) = self.stem_preparation_model(mode) else {
            return false;
        };
        let Some(player) = self.fs_video_player(idx) else {
            return false;
        };
        if player.stem_applied_stream() != Some(stream)
            || !matches!(
                player.stem_table().get(stream),
                Source::Original(Reason::Unprepared)
            )
        {
            return false;
        }
        let Some((model_path, version)) = model else {
            player
                .stem_table()
                .set(stream, Source::Original(Reason::Unavailable));
            player.recheck_stem_playback_readiness();
            return false;
        };
        let path = player.path().clone();
        let was_playing = resume.unwrap_or_else(|| player.stem_requested_playback());
        if player.is_at_eof() && was_playing {
            return false;
        }
        let wake = player.ui_wake_handle();
        let pending = player.settle_pending_stem_preparation_seek();
        self.tick_stem_boundary(idx);
        let position = pending.unwrap_or_else(|| {
            self.fs_video_player(idx)
                .unwrap()
                .begin_stem_preparation_position()
        });
        self.begin_preparation(idx, was_playing);
        if !was_playing && let Some(player) = self.fs_video_player(idx) {
            player.set_audio_preroll_suspended(true);
            player.set_playing_internal(false, crate::video::InternalContinuation::Normalize);
        }
        self.ai_runtime_init
            .trt_worker_lifecycle()
            .ai_use_tracker()
            .request_early_release();
        self.request_ai_colorize_early_release_for_tray();
        let request = StemWorkRequest {
            source: path.clone(),
            stream,
            mode,
            model_path,
            version,
            wake,
            activity: self.stem_worker_activity(),
        };
        let (work, failed_to_start) = match self.stem_control.worker.start(request) {
            Ok(work) => (work, false),
            Err(error) => {
                crate::logger::log(format!("stem worker start failed: {error:?}"));
                let (tx, rx) = mpsc::channel();
                let _ = tx.send((0, Err(error)));
                (
                    crate::stem::worker::StemWork {
                        started_at: std::time::Instant::now(),
                        id: 0,
                        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        progress: Default::default(),
                        rx,
                    },
                    true,
                )
            }
        };
        self.playback_preparation = Some(PlaybackPreparation {
            owner_context_id: self.projected_viewer_context_id(),
            fs_idx: idx,
            file_path: path,
            stream_index: stream,
            resume_owed: was_playing,
            step: PreparationStep::Stem(StemJob { work, position }),
        });
        if failed_to_start {
            self.finish_preparation(PreparationFinishReason::StemFailed(Reason::Failed));
        }
        true
    }

    pub(crate) fn part_popup_state(
        &self,
        idx: usize,
    ) -> crate::video::normalize_types::PartPopupState {
        self.part_popup_state_for_player(self.fs_video_player(idx))
    }

    pub(super) fn part_popup_state_for_player(
        &self,
        player: Option<&crate::video::VideoPlayer>,
    ) -> crate::video::normalize_types::PartPopupState {
        use crate::video::normalize_types::{PartPopupState, PartTrackState as Track};
        let config = &self.stem_control.configuration;
        let availability = self.stem_setup.popup_availability(config.mode);
        let track = if !config.enabled {
            Track::Off
        } else if let Some(player) = player {
            if let Some(stream) = player.stem_applied_stream() {
                match player.stem_table().get(stream) {
                    Source::Lookup(_) => Track::Checking,
                    Source::Ready(_) => Track::Ready,
                    Source::Original(reason) => match reason {
                        Reason::Unprepared => Track::Unprepared,
                        Reason::Cancelled => Track::Cancelled,
                        Reason::Yielded => Track::Yielded,
                        Reason::Failed => Track::Failed,
                        Reason::LongerThanTenMinutes => Track::LongerThanTenMinutes,
                        Reason::Unavailable if stem_duration_exceeds_limit(player.duration()) => {
                            Track::LongerThanTwoHours
                        }
                        Reason::Unavailable => Track::Unavailable,
                    },
                }
            } else if player.info().is_some_and(|info| !info.has_audio) {
                Track::MissingAudio
            } else {
                Track::Checking
            }
        } else {
            Track::MissingAudio
        };
        let index = config.mode.index();
        PartPopupState {
            enabled: config.enabled,
            availability,
            other_availability: offered_stem_modes()
                .iter()
                .copied()
                .find(|mode| *mode != config.mode)
                .map_or(Default::default(), |mode| {
                    self.stem_setup.popup_availability(mode)
                }),
            mode: config.mode,
            offered_modes: offered_stem_modes(),
            states: config.states[index],
            track,
            levels: config.knobs[index].map(|v| (v * 100.0).round() as u32),
            can_prepare: !self
                .playback_preparation
                .as_ref()
                .is_some_and(|p| !p.blocks_input()),
        }
    }

    #[cfg(windows)]
    pub(crate) fn set_part_volume_enabled(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        enabled: bool,
    ) {
        if self.fullscreen_idx != Some(idx)
            || self.fs_video_player(idx).is_none()
            || (enabled && self.preparation_blocks_input(idx))
        {
            return;
        }
        let mut config = self.stem_control.configuration.clone();
        if config.enabled == enabled {
            return;
        }
        if enabled && !self.part_popup_state(idx).available() {
            self.stem_setup.request_part_check(config.mode, ctx);
            return;
        }
        config.enabled = enabled;
        self.change_stem_configuration(config);
        self.settings.save();
        ctx.request_repaint();
    }

    #[cfg(windows)]
    pub(crate) fn handle_part_popup_action(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        action: crate::video::normalize_types::PartPopupAction,
    ) -> bool {
        use crate::video::normalize_types::PartPopupAction as Action;
        if self.fullscreen_idx != Some(idx)
            || self.fs_video_player(idx).is_none()
            || self.preparation_blocks_input(idx)
        {
            return false;
        }
        match action {
            Action::Open => self
                .stem_setup
                .request_part_check(self.stem_control.configuration.mode, ctx),
            Action::Enable | Action::Disable => {
                self.set_part_volume_enabled(ctx, idx, action == Action::Enable);
                self.mark_native_video_hud_activity(ctx);
            }
            Action::Download(mode) => {
                return self
                    .request_main_window_dialog_from_viewer(
                        ctx,
                        super::MainWindowDialogRequest::StemModelDownload(mode),
                    )
                    .closes_viewer();
            }
            Action::SelectMode(mode) => {
                if !offered_stem_modes().contains(&mode) {
                    return false;
                }
                match self.stem_setup.availability(mode) {
                    crate::stem_addon::PartAvailability::Available => {
                        self.select_stem_mode(ctx, mode);
                    }
                    crate::stem_addon::PartAvailability::Missing => {
                        return self
                            .request_main_window_dialog_from_viewer(
                                ctx,
                                super::MainWindowDialogRequest::StemModelDownload(mode),
                            )
                            .closes_viewer();
                    }
                    _ => {}
                }
            }
            Action::ToggleMute(mode, part) | Action::ToggleSolo(mode, part) => {
                let state = self.part_popup_state(idx);
                if state.mode != mode
                    || !state.enabled
                    || !state.available()
                    || part >= state.mode.part_names().len()
                {
                    return false;
                }
                let mut config = self.stem_control.configuration.clone();
                let requested = if matches!(action, Action::ToggleMute(..)) {
                    StemPartState::Mute
                } else {
                    StemPartState::Solo
                };
                let value = &mut config.states[config.mode.index()][part];
                *value = value.toggle(requested);
                self.change_stem_configuration(config);
                self.mark_native_video_hud_activity(ctx);
            }
            Action::SetLevel(mode, part, value) => {
                let mut config = self.stem_control.configuration.clone();
                let state = self.part_popup_state(idx);
                if state.mode != mode
                    || !state.enabled
                    || !state.available()
                    || part >= state.mode.part_names().len()
                {
                    return false;
                }
                let index = config.mode.index();
                let value = value.min(100) as f32 / 100.0;
                if config.knobs[index][part] != value {
                    config.knobs[index][part] = value;
                    self.change_stem_configuration(config);
                    self.schedule_settings_save(ctx, std::time::Instant::now());
                    self.mark_native_video_hud_activity(ctx);
                }
            }
            Action::Reset(mode) => {
                let mut config = self.stem_control.configuration.clone();
                if config.mode != mode || !config.enabled || !self.part_popup_state(idx).available()
                {
                    return false;
                }
                let index = config.mode.index();
                let levels_changed = config.knobs[index] != [1.0; 4];
                config.knobs[index] = [1.0; 4];
                config.states[index] = [StemPartState::Normal; 4];
                if config != self.stem_control.configuration {
                    self.change_stem_configuration(config);
                    if levels_changed {
                        self.schedule_settings_save(ctx, std::time::Instant::now());
                    }
                    self.mark_native_video_hud_activity(ctx);
                }
            }
            Action::Prepare => {
                self.prepare_stems_manually(idx);
                self.mark_native_video_hud_activity(ctx);
            }
        }
        false
    }

    #[cfg(windows)]
    pub(crate) fn prepare_stems_manually(&mut self, idx: usize) -> bool {
        if !self.stem_control.configuration.enabled
            || self.preparation_blocks_input(idx)
            || self
                .playback_preparation
                .as_ref()
                .is_some_and(|p| !p.blocks_input())
        {
            return false;
        }
        let Some(player) = self.fs_video_player(idx) else {
            return false;
        };
        let Some(stream) = player.stem_applied_stream() else {
            return false;
        };
        if !matches!(player.stem_table().get(stream), Source::Original(reason) if reason != Reason::Unavailable)
        {
            return false;
        }
        if !matches!(
            self.stem_preparation_model(self.stem_control.configuration.mode),
            Some(Some(_))
        ) {
            return false;
        }
        let player = self.fs_video_player(idx).unwrap();
        let play = player.stem_requested_playback() && !player.is_at_eof();
        self.tick_stem_boundary(idx);
        let player = self.fs_video_player(idx).unwrap();
        let suspended = player.audio_preroll_suspended();
        player.set_audio_preroll_suspended(true);
        player
            .stem_table()
            .set(stream, Source::Original(Reason::Unprepared));
        self.resume_after_stem_preparation(idx, play);
        if self.start_stem_preparation(idx, stream, Some(play)) {
            true
        } else {
            self.fs_video_player(idx)
                .unwrap()
                .set_audio_preroll_suspended(suspended);
            false
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::app::{
        AppTestEnvForTest, GridItem, ThumbnailState,
        playback_preparation::{
            PlaybackPreparation, PreparationFinishReason as Finish, PreparationStep, StemJob,
        },
        setup_app_for_test,
    };
    use crate::video::{InternalContinuation, SeekOrigin, VideoPlayer};
    use std::path::PathBuf;

    fn fixture() -> (AppTestEnvForTest, usize) {
        let mut app = setup_app_for_test();
        app.settings.audio_normalize_enabled = false;
        let path = PathBuf::from(r"C:\clips\stem-preparation-fixture.mkv");
        let idx = install_shared_player(&mut app, path);
        (app, idx)
    }

    fn install_shared_player(app: &mut App, path: PathBuf) -> usize {
        let idx = app.items.len();
        app.items.push(GridItem::Video(path.clone()));
        app.thumbnails.push(ThumbnailState::Pending);
        let player =
            VideoPlayer::stem_ready_disconnected_for_test(path, app.stem_control.levels.clone());
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        app.fullscreen_idx = Some(idx);
        idx
    }

    fn enable(app: &mut App) {
        let mut config = app.stem_control.configuration.clone();
        config.enabled = true;
        app.change_stem_configuration(config);
    }

    fn fake_model(app: &mut App) {
        app.stem_control.model_for_test = Some((PathBuf::from("fake.onnx"), "fixture".into()));
        app.stem_control.worker.use_fake_model_for_test();
    }

    fn successful_result(data: Arc<StemData>) -> Finish {
        Finish::StemDone(
            StemKey {
                path_key: "fixture".into(),
                mtime: 0,
                source_size: 0,
                stream_index: 1,
                mode: data.mode,
                model_version: "fixture".into(),
                format_version: 0,
            },
            data,
        )
    }

    #[test]
    fn stem_1406_part_mute_solo_transition_matrix() {
        use StemPartState::{Mute, Normal, Solo};
        for (initial, mute, solo) in [
            (Normal, Mute, Solo),
            (Mute, Normal, Solo),
            (Solo, Mute, Normal),
        ] {
            assert_eq!(initial.toggle(Mute), mute);
            assert_eq!(initial.toggle(Solo), solo);
        }
        let knobs = [0.5, 0.25, 0.75, 1.0];
        for (states, expected) in [
            ([Normal, Mute, Normal, Normal], [0.5, 0.0, 0.75, 1.0]),
            ([Normal, Solo, Mute, Normal], [0.0, 0.25, 0.0, 0.0]),
            ([Solo, Solo, Mute, Normal], [0.5, 0.25, 0.0, 0.0]),
        ] {
            assert_eq!(effective_levels(knobs, states), expected);
        }
        let mut config = StemConfiguration::default();
        config.states[StemMode::Vocals.index()][0] = Mute;
        config.states[StemMode::Four.index()][0] = Solo;
        assert_eq!(config.gains()[0], 0.0);
        config.mode = StemMode::Four;
        assert_eq!(config.gains(), [1.0, 0.0, 0.0, 0.0]);
        let mut settings = crate::settings::Settings::default();
        config.write_settings(&mut settings);
        assert_eq!(
            StemConfiguration::from_settings(&settings).states,
            [[Normal; 4]; 2]
        );
    }

    #[test]
    fn stem_1406_part_mute_solo_live_across_windows_and_reload() {
        use crate::video::normalize_types::PartPopupAction as Action;
        use StemPartState::{Mute, Normal, Solo};
        let (mut app, first) = fixture();
        app.stem_setup.part_model_for_test(true);
        let owner = app.stash_mounted_and_start_fresh("stem-part-ms");
        let second = install_shared_player(&mut app, PathBuf::from("stem-part-ms.flac"));
        let ctx = egui::Context::default();
        app.handle_part_popup_action(&ctx, second, Action::Enable);
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        let ready = |app: &mut App, idx| {
            let player = app.fs_video_player(idx).unwrap();
            player.stem_table().set(1, Source::Ready(data.clone()));
            player.complete_seek_for_test(0.0);
            player.consume_post_seek_output_for_test();
            player.current_seek_serial()
        };
        let first_serial = app
            .with_viewer_context(owner, |app| ready(app, first))
            .unwrap();
        let second_serial = ready(&mut app, second);
        let saves = crate::settings::save_attempts_for_test();
        app.handle_part_popup_action(&ctx, second, Action::ToggleMute(StemMode::Vocals, 0));
        assert_eq!(app.part_popup_state(second).states[0], Mute);
        assert!(app.part_popup_state(second).muted(0));
        assert_eq!(app.stem_control.levels.snapshot().gains[0], 0.0);
        app.with_viewer_context(owner, |app| {
            assert_eq!(app.part_popup_state(first).states[0], Mute);
            app.handle_part_popup_action(&ctx, first, Action::ToggleSolo(StemMode::Vocals, 0));
            assert_eq!(
                app.fs_video_player(first).unwrap().current_seek_serial(),
                first_serial
            );
        })
        .unwrap();
        assert_eq!(app.part_popup_state(second).states[0], Solo);
        assert!(app.part_popup_state(second).muted(1));
        app.sync_part_configuration();
        assert_eq!(app.part_popup_state(second).states[0], Solo);
        assert_eq!(
            app.fs_video_player(second).unwrap().current_seek_serial(),
            second_serial
        );
        assert!(app.stem_control.lookups.is_empty());
        assert_eq!(crate::settings::save_attempts_for_test(), saves);
        app.handle_part_popup_action(&ctx, second, Action::Disable);
        app.handle_part_popup_action(&ctx, second, Action::ToggleMute(StemMode::Vocals, 0));
        assert_eq!(app.part_popup_state(second).states[0], Solo);
        assert!(!app.part_popup_state(second).muted(1));
        app.handle_part_popup_action(&ctx, second, Action::Enable);
        app.handle_part_popup_action(&ctx, second, Action::Reset(StemMode::Vocals));
        assert_eq!(app.part_popup_state(second).states, [Normal; 4]);
    }

    #[test]
    fn stem_1406_four_worker_activity_releases_idle_preparation() {
        use crate::idle_prepare::decision::AppReason;
        use std::sync::atomic::Ordering;
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("stem-activity.flac");
        std::fs::write(&source, b"source identity fixture").unwrap();
        let mut app = setup_app_for_test();
        app.settings.audio_normalize_enabled = false;
        let idx = install_shared_player(&mut app, source);
        app.stem_setup
            .part_model_kind_for_test(StemMode::Four, true);
        let mut config = app.stem_control.configuration.clone();
        config.enabled = true;
        config.mode = StemMode::Four;
        app.change_stem_configuration(config);
        app.fs_video_player(idx)
            .unwrap()
            .stem_table()
            .set(1, Source::Original(Reason::Unprepared));
        let counts = |app: &App| {
            (
                app.local_ai_activity.load(Ordering::Acquire),
                app.idle_prepare
                    .owner
                    .activity_count_for_test(AppReason::LocalAi),
            )
        };
        let before = counts(&app);
        let (entered, release) = app.stem_control.worker.block_model_load_for_test();
        assert!(app.start_stem_preparation(idx, 1, Some(false)));
        assert_eq!(
            entered.recv_timeout(Duration::from_secs(10)).unwrap(),
            StemMode::Four
        );
        let running = counts(&app);
        release.send(()).unwrap();
        let PreparationStep::Stem(job) = &app.playback_preparation.as_ref().unwrap().step else {
            panic!("expected stem job");
        };
        let (_, outcome) = job.work.rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(outcome.is_err());
        let after = counts(&app);
        assert_eq!((running, after), ((before.0 + 1, before.1 + 1), before));
    }

    #[test]
    fn stem_1406_four_install_selection_matrix() {
        use crate::addon::AddonEvent;
        let mut failures = Vec::new();
        for popup in [false, true] {
            for missing in [false, true] {
                for enabled in [false, true] {
                    for outcome in [
                        "installed",
                        "cancelled",
                        "failed",
                        "closed",
                        "cancel-race",
                        "other-running",
                    ] {
                        // A second download of the previous mode is possible only if it is missing.
                        if outcome == "other-running" && !missing {
                            continue;
                        }
                        let (mut app, first) = fixture();
                        let ctx = egui::Context::default();
                        app.stem_setup
                            .part_model_kind_for_test(StemMode::Vocals, !missing);
                        app.stem_setup
                            .part_model_kind_for_test(StemMode::Four, false);
                        let owner = app.stash_mounted_and_start_fresh("stem-four-install");
                        let second = install_shared_player(
                            &mut app,
                            PathBuf::from("stem-four-install.flac"),
                        );
                        if enabled {
                            enable(&mut app);
                        }
                        app.settings.save();
                        let prepare = |app: &mut App, idx| {
                            let player = app.fs_video_player(idx).unwrap();
                            player.set_playing(true);
                            player.complete_seek_for_test(8.0);
                            player.consume_post_seek_output_for_test();
                            player
                                .stem_table()
                                .set(1, Source::Original(Reason::Unavailable));
                            player.current_seek_serial()
                        };
                        let first_serial = app
                            .with_viewer_context(owner, |app| prepare(app, first))
                            .unwrap();
                        let second_serial = prepare(&mut app, second);
                        let event = match outcome {
                            "cancelled" => AddonEvent::Cancelled,
                            "failed" => AddonEvent::Error {
                                message: "fixture".into(),
                            },
                            _ => AddonEvent::Installed {
                                model_id: "fixture".into(),
                            },
                        };
                        let finish = app.stem_setup.start_part_install_for_test(
                            StemMode::Four,
                            popup,
                            event,
                            &ctx,
                        );
                        if matches!(
                            outcome,
                            "closed" | "other-running" | "cancel-race" | "cancelled"
                        ) {
                            app.stem_setup.close_part_install_for_test(
                                StemMode::Four,
                                matches!(outcome, "closed" | "other-running"),
                            );
                        }
                        let _other = (outcome == "other-running").then(|| {
                            app.stem_setup.start_part_install_for_test(
                                StemMode::Vocals,
                                true,
                                AddonEvent::Installed {
                                    model_id: "fixture".into(),
                                },
                                &ctx,
                            )
                        });
                        finish();
                        app.poll_stem_setup(&ctx);
                        let select = outcome == "installed" && (popup || missing);
                        let expected = if select {
                            StemMode::Four
                        } else {
                            StemMode::Vocals
                        };
                        let expected_seek = u64::from(select && enabled);
                        if let Some(deadline) = app.scheduled_settings_save_deadline_for_test() {
                            app.poll_scheduled_settings_save(&ctx, deadline);
                        }
                        let persisted = crate::settings::Settings::load();
                        let observe = |app: &mut App, idx, serial| {
                            let player = app.fs_video_player(idx).unwrap();
                            player.current_seek_serial() == serial + expected_seek
                                && player.intent_playing()
                                && (!select
                                    || !enabled
                                    || matches!(player.stem_table().get(1), Source::Lookup(_)))
                        };
                        let first_ok = app
                            .with_viewer_context(owner, |app| observe(app, first, first_serial))
                            .unwrap();
                        let second_ok = observe(&mut app, second, second_serial);
                        if app.stem_control.configuration.mode != expected
                            || app.settings.audio_stem_mode != expected.index() as u32
                            || app.stem_control.configuration.enabled != enabled
                            || persisted.audio_stem_mode != expected.index() as u32
                            || persisted.audio_stem_enabled != enabled
                            || (outcome == "other-running"
                                && !app
                                    .stem_setup
                                    .running_part_install_for_test(StemMode::Vocals))
                            || app.stem_setup.installed_model(StemMode::Four).is_some()
                                != matches!(
                                    outcome,
                                    "installed" | "closed" | "cancel-race" | "other-running"
                                )
                            || !first_ok
                            || !second_ok
                        {
                            failures.push(format!("popup={popup} missing={missing} enabled={enabled} outcome={outcome}: mode={:?} expected={expected:?} first={first_ok} second={second_ok}", app.stem_control.configuration.mode));
                        }
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_install_uses_completion_time_selection_and_requeries_once() {
        use crate::addon::AddonEvent;
        let mut failures = Vec::new();
        for (popup, mode, missing_at_start, missing_at_end, enabled) in [
            (false, StemMode::Four, false, true, true),
            (false, StemMode::Four, true, false, true),
            (true, StemMode::Vocals, true, true, true),
            (false, StemMode::Vocals, true, true, true),
            (true, StemMode::Vocals, true, true, false),
            (false, StemMode::Vocals, true, true, false),
        ] {
            let (mut app, idx) = fixture();
            let ctx = egui::Context::default();
            app.stem_setup
                .part_model_kind_for_test(StemMode::Vocals, !missing_at_start);
            app.stem_setup
                .part_model_kind_for_test(StemMode::Four, false);
            if enabled {
                enable(&mut app);
            }
            let player = app.fs_video_player(idx).unwrap();
            player
                .stem_table()
                .set(1, Source::Original(Reason::Unavailable));
            player.complete_seek_for_test(0.0);
            player.consume_post_seek_output_for_test();
            let serial = player.current_seek_serial();
            let finish = app.stem_setup.start_part_install_for_test(
                mode,
                popup,
                AddonEvent::Installed {
                    model_id: "fixture".into(),
                },
                &ctx,
            );
            if mode != StemMode::Vocals {
                app.stem_setup
                    .part_model_kind_for_test(StemMode::Vocals, !missing_at_end);
            }
            finish();
            app.poll_stem_setup(&ctx);
            let select = mode == StemMode::Four && (popup || missing_at_end);
            let expected = if select {
                StemMode::Four
            } else {
                StemMode::Vocals
            };
            let restart = enabled && (select || mode == StemMode::Vocals);
            let actual = app.fs_video_player(idx).unwrap().current_seek_serial();
            if app.stem_control.configuration.mode != expected
                || actual != serial + u64::from(restart)
            {
                failures.push(format!("{popup:?} {mode:?} {missing_at_start} -> {missing_at_end} enabled={enabled}: mode={:?}, seeks={}", app.stem_control.configuration.mode, actual - serial));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_simultaneous_install_completions() {
        use crate::addon::AddonEvent;
        let mut failures = Vec::new();
        for selected in [StemMode::Vocals, StemMode::Four] {
            let target = if selected == StemMode::Vocals {
                StemMode::Four
            } else {
                StemMode::Vocals
            };
            for popup in [false, true] {
                for reverse_delivery in [false, true] {
                    let (mut app, idx) = fixture();
                    let ctx = egui::Context::default();
                    for mode in offered_stem_modes() {
                        app.stem_setup.part_model_kind_for_test(*mode, false);
                    }
                    let mut config = app.stem_control.configuration.clone();
                    config.mode = selected;
                    config.enabled = true;
                    app.change_stem_configuration(config);
                    let player = app.fs_video_player(idx).unwrap();
                    player
                        .stem_table()
                        .set(1, Source::Original(Reason::Unavailable));
                    player.complete_seek_for_test(0.0);
                    player.consume_post_seek_output_for_test();
                    let serial = player.current_seek_serial();
                    let old = app.stem_setup.start_part_install_for_test(
                        selected,
                        true,
                        if popup {
                            AddonEvent::Installed {
                                model_id: "late".into(),
                            }
                        } else {
                            AddonEvent::Cancelled
                        },
                        &ctx,
                    );
                    app.stem_setup.close_part_install_for_test(selected, true);
                    let current = app.stem_setup.start_part_install_for_test(
                        target,
                        popup,
                        AddonEvent::Installed {
                            model_id: "new".into(),
                        },
                        &ctx,
                    );
                    if reverse_delivery {
                        current();
                        old();
                    } else {
                        old();
                        current();
                    }
                    app.poll_stem_setup(&ctx);
                    let actual = (
                        app.stem_control.configuration.mode,
                        app.fs_video_player(idx).unwrap().current_seek_serial(),
                    );
                    if actual != (target, serial + 1) {
                        failures.push(format!("selected={selected:?} popup={popup} reverse={reverse_delivery}: {actual:?} != {:?}", (target, serial + 1)));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_mode_save_is_deferred_and_coalesced() {
        use crate::video::normalize_types::PartPopupAction as A;
        let mut failures = Vec::new();
        for popup in [false, true] {
            let (mut app, idx) = fixture();
            let ctx = egui::Context::default();
            app.stem_setup.part_model_for_test(true);
            app.stem_setup
                .part_model_kind_for_test(StemMode::Four, !popup);
            app.settings.save();
            let saves = crate::settings::save_attempts_for_test();
            if popup {
                let finish = app.stem_setup.start_part_install_for_test(
                    StemMode::Four,
                    true,
                    crate::addon::AddonEvent::Installed {
                        model_id: "fixture".into(),
                    },
                    &ctx,
                );
                finish();
                app.poll_stem_setup(&ctx);
            } else {
                for mode in [StemMode::Four, StemMode::Vocals, StemMode::Four] {
                    app.handle_part_popup_action(&ctx, idx, A::SelectMode(mode));
                }
            }
            let Some(deadline) = app.scheduled_settings_save_deadline_for_test() else {
                failures.push(format!("popup={popup}: no save deadline"));
                continue;
            };
            app.poll_scheduled_settings_save(&ctx, deadline - std::time::Duration::from_millis(1));
            let before = (
                crate::settings::save_attempts_for_test(),
                crate::settings::Settings::load().audio_stem_mode,
            );
            app.poll_scheduled_settings_save(&ctx, deadline);
            app.poll_scheduled_settings_save(&ctx, deadline + std::time::Duration::from_secs(1));
            let after = (
                crate::settings::save_attempts_for_test(),
                crate::settings::Settings::load().audio_stem_mode,
            );
            if before != (saves, 0) || after != (saves + 1, 1) || app.settings.audio_stem_mode != 1
            {
                failures.push(format!(
                    "popup={popup}: before={before:?}, after={after:?}, baseline={saves}"
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_drag_and_delayed_actions_keep_original_mode() {
        use crate::video::NativeVideoOutputEvent;
        use crate::video::native_presenter::overlay_draw::draw_part_popup;
        use crate::video::normalize_types::PartPopupAction as A;
        let mut failures = Vec::new();
        for video in [true, false] {
            let (mut app, idx) = fixture();
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            if !video {
                let path = app.fs_video_player(idx).unwrap().path().clone();
                app.items[idx] = GridItem::Audio(path);
            }
            for mode in offered_stem_modes() {
                app.stem_setup.part_model_kind_for_test(*mode, true);
            }
            let mut config = app.stem_control.configuration.clone();
            config.enabled = true;
            config.knobs[StemMode::Four.index()] = [0.4, 0.7, 0.8, 0.9];
            config.states[StemMode::Four.index()][2] = StemPartState::Mute;
            app.change_stem_configuration(config);
            let epoch = app
                .fs_video_player(idx)
                .unwrap()
                .native_source_epoch()
                .unwrap();
            let id = egui::Id::unique("stem-mode-drag");
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(543.0, 307.0));
            let run = |app: &App, events| {
                let state = app.part_popup_state(idx);
                let mut action = None;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |_| {
                        action = draw_part_popup(
                            &ctx, id, 280.0, 0.0, 543.0, 243.0, 243.0, state, video, !video,
                            &mut None,
                        );
                    },
                );
                crate::egui_output::discard_headless_output(output);
                action
            };
            let deliver = |app: &mut App, intent| {
                if video {
                    let _ = app.handle_native_video_output_event(
                        &ctx,
                        idx,
                        epoch,
                        NativeVideoOutputEvent::PartPopup(intent),
                    );
                } else {
                    app.handle_part_popup_action(&ctx, idx, intent);
                }
            };
            let pointer = |pos, pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            for _ in 0..3 {
                run(&app, vec![]);
            }
            let old = id.with(("level", StemMode::Vocals.index(), 1usize));
            let Some(response) = ctx.read_response(old) else {
                failures.push(format!("video={video}: vocal slider absent"));
                continue;
            };
            let slider = response.rect;
            let pos = slider.center();
            if let Some(action) = run(&app, pointer(pos, true)) {
                deliver(&mut app, action);
            }
            let delayed = run(
                &app,
                vec![egui::Event::PointerMoved(pos + egui::vec2(20.0, 0.0))],
            );
            if !matches!(delayed, Some(A::SetLevel(StemMode::Vocals, 1, _))) {
                failures.push(format!(
                    "video={video}: old drag did not produce a delayed action: {delayed:?}"
                ));
            }
            app.select_stem_mode(&ctx, StemMode::Four);
            let before = app.stem_control.configuration.clone();
            for _ in 0..3 {
                run(&app, vec![]);
            }
            let new = id.with(("level", StemMode::Four.index(), 1usize));
            let Some(response) = ctx.read_response(new) else {
                failures.push(format!("video={video}: drum slider absent"));
                continue;
            };
            let new_pos = response.rect.center();
            for events in [
                vec![egui::Event::PointerMoved(new_pos)],
                vec![egui::Event::PointerMoved(new_pos - egui::vec2(25.0, 0.0))],
                pointer(new_pos, false),
            ] {
                if let Some(action) = run(&app, events) {
                    deliver(&mut app, action);
                }
            }
            if app.stem_control.configuration != before {
                failures.push(format!("video={video}: held operation changed settings"));
            }
            for intent in delayed.into_iter().chain([
                A::ToggleMute(StemMode::Vocals, 1),
                A::ToggleSolo(StemMode::Vocals, 1),
                A::Reset(StemMode::Vocals),
            ]) {
                let immediately_before = app.stem_control.configuration.clone();
                deliver(&mut app, intent);
                if app.stem_control.configuration != immediately_before {
                    failures.push(format!(
                        "video={video}: delayed {intent:?} changed settings"
                    ));
                }
            }
            let pos = new_pos - egui::vec2(20.0, 0.0);
            for events in [pointer(pos, true), pointer(pos, false)] {
                if let Some(action) = run(&app, events) {
                    deliver(&mut app, action);
                }
            }
            let after = &app.stem_control.configuration;
            if after.knobs[StemMode::Four.index()][1] == before.knobs[StemMode::Four.index()][1]
                || after.knobs[StemMode::Vocals.index()] != before.knobs[StemMode::Vocals.index()]
            {
                failures.push(format!(
                    "video={video}: fresh drum press failed or affected vocals"
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_switch_rejects_old_lookup_and_keeps_knobs() {
        use crate::video::normalize_types::PartPopupAction as A;
        let mut failures = Vec::new();
        for play in [false, true] {
            let (mut app, idx) = fixture();
            let ctx = egui::Context::default();
            for mode in offered_stem_modes() {
                app.stem_setup.part_model_kind_for_test(*mode, true);
            }
            app.fs_video_player(idx).unwrap().set_playing(play);
            enable(&mut app);
            app.start_stem_lookup(idx);
            let (tx, rx) = mpsc::channel();
            app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
            let old_request = app.stem_control.lookups[0].request;
            let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
            app.handle_part_popup_action(&ctx, idx, A::SetLevel(StemMode::Vocals, 0, 35));
            app.handle_part_popup_action(&ctx, idx, A::ToggleMute(StemMode::Vocals, 1));
            app.handle_part_popup_action(&ctx, idx, A::SelectMode(StemMode::Four));
            let player = app.fs_video_player(idx).unwrap();
            let old_result =
                Source::Ready(crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0));
            let stale = player.stem_table().resolve(old_request, old_result);
            let sent = tx
                .send(Some(crate::stem::test_support::data(
                    StemMode::Vocals,
                    1001,
                    0.0,
                )))
                .is_ok();
            app.start_stem_lookup(idx);
            if stale
                || sent
                || app.stem_control.lookups.len() != 1
                || app.fs_video_player(idx).unwrap().current_seek_serial() != serial + 1
            {
                failures.push(format!(
                    "play={play}: stale={stale} sent={sent}, lookup count={}",
                    app.stem_control.lookups.len()
                ));
            }
            for part in 0..4 {
                app.handle_part_popup_action(
                    &ctx,
                    idx,
                    A::SetLevel(StemMode::Four, part, 20 + part as u32 * 15),
                );
                app.handle_part_popup_action(
                    &ctx,
                    idx,
                    if part % 2 == 0 {
                        A::ToggleMute(StemMode::Four, part)
                    } else {
                        A::ToggleSolo(StemMode::Four, part)
                    },
                );
            }
            app.handle_part_popup_action(&ctx, idx, A::SelectMode(StemMode::Vocals));
            let vocals = app.part_popup_state(idx);
            app.handle_part_popup_action(&ctx, idx, A::SelectMode(StemMode::Four));
            let four = app.part_popup_state(idx);
            if vocals.levels[..2] != [35, 100]
                || vocals.states[1] != StemPartState::Mute
                || four.levels != [20, 35, 50, 65]
                || four.states
                    != [
                        StemPartState::Mute,
                        StemPartState::Solo,
                        StemPartState::Mute,
                        StemPartState::Solo,
                    ]
            {
                failures.push(format!("play={play}: round trip values differ"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_popup_real_input_and_layout() {
        use crate::video::native_presenter::overlay_draw::draw_part_popup;
        use crate::video::normalize_types::PartPopupAction as A;
        let mut failures = Vec::new();
        for video in [true, false] {
            for size in [egui::vec2(543.0, 307.0), egui::vec2(1093.0, 614.0)] {
                let (mut app, idx) = fixture();
                if !video {
                    let path = app.fs_video_player(idx).unwrap().path().clone();
                    app.items[idx] = GridItem::Audio(path);
                }
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                for &mode in offered_stem_modes() {
                    app.stem_setup.part_model_kind_for_test(mode, true);
                }
                enable(&mut app);
                let id = egui::Id::unique("four-real-input");
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let hud_top = size.y
                    - if video {
                        crate::video::native_presenter::HUD_BOTTOM_HEIGHT
                    } else {
                        crate::ui_music_panels::MUSIC_HUD_HEIGHT
                    };
                let run = |app: &mut App, events| {
                    let state = app.part_popup_state(idx);
                    let mut action = None;
                    let mut rect = None;
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |_| {
                            action = draw_part_popup(
                                &ctx,
                                id,
                                size.x / 2.0,
                                0.0,
                                size.x,
                                hud_top,
                                hud_top,
                                state,
                                video,
                                !video,
                                &mut rect,
                            );
                        },
                    );
                    crate::egui_output::discard_headless_output(output);
                    if let Some(action) = action {
                        app.handle_part_popup_action(&ctx, idx, action);
                    }
                    (action, rect)
                };
                let click = |app: &mut App, widget: egui::Id, fraction: Option<f32>| {
                    for _ in 0..3 {
                        run(app, vec![]);
                    }
                    let Some(response) = ctx.read_response(widget) else {
                        return (None, None);
                    };
                    let rect = response.rect;
                    let pos = if let Some(fraction) = fraction {
                        egui::pos2(
                            rect.left() + 6.5 + (rect.width() - 13.0) * fraction,
                            rect.center().y,
                        )
                    } else {
                        rect.center()
                    };
                    let edge = |pressed| {
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]
                    };
                    let down = run(app, edge(true)).0;
                    let up = run(app, edge(false)).0;
                    (down.or(up), Some(rect))
                };
                let check = |failures: &mut Vec<String>, actual, expected, label| {
                    if actual != expected {
                        failures.push(format!(
                            "video={video} size={size:?} {label}: {actual:?} != {expected:?}"
                        ));
                    }
                };
                check(
                    &mut failures,
                    click(&mut app, id.with(("mode", 1usize)), None).0,
                    Some(A::SelectMode(StemMode::Four)),
                    "select four",
                );
                // The real lower status row uses the ready source and Reset.
                app.fs_video_player(idx).unwrap().stem_table().set(
                    1,
                    Source::Ready(crate::stem::test_support::data(StemMode::Four, 1001, 0.0)),
                );
                for _ in 0..3 {
                    run(&mut app, vec![]);
                }
                let (_, popup) = run(&mut app, vec![]);
                let popup = popup.unwrap();
                for part in 0..4usize {
                    let fraction = (part + 1) as f32 / 5.0;
                    let value = (part + 1) as u32 * 20;
                    let (actual, rect) = click(
                        &mut app,
                        id.with(("level", StemMode::Four.index(), part)),
                        Some(fraction),
                    );
                    check(
                        &mut failures,
                        actual,
                        Some(A::SetLevel(StemMode::Four, part, value)),
                        "level",
                    );
                    if !rect
                        .is_some_and(|rect| popup.contains_rect(rect) && screen.contains_rect(rect))
                    {
                        failures.push(format!("video={video} size={size:?} slider {part} clipped"));
                    }
                    let (action, _) = click(
                        &mut app,
                        id.with(("ms", StemMode::Four.index(), part, 0usize)),
                        None,
                    );
                    check(
                        &mut failures,
                        action,
                        Some(A::ToggleMute(StemMode::Four, part)),
                        "mute",
                    );
                    let (action, _) = click(
                        &mut app,
                        id.with(("ms", StemMode::Four.index(), part, 1usize)),
                        None,
                    );
                    check(
                        &mut failures,
                        action,
                        Some(A::ToggleSolo(StemMode::Four, part)),
                        "solo",
                    );
                }
                let four = app.part_popup_state(idx);
                let (action, _) = click(&mut app, id.with(("mode", 0usize)), None);
                check(
                    &mut failures,
                    action,
                    Some(A::SelectMode(StemMode::Vocals)),
                    "select vocals",
                );
                check(
                    &mut failures,
                    click(
                        &mut app,
                        id.with(("ms", StemMode::Vocals.index(), 0usize, 0usize)),
                        None,
                    )
                    .0,
                    Some(A::ToggleMute(StemMode::Vocals, 0)),
                    "vocal mute",
                );
                check(
                    &mut failures,
                    click(&mut app, id.with(("mode", 1usize)), None).0,
                    Some(A::SelectMode(StemMode::Four)),
                    "return four",
                );
                let restored = app.part_popup_state(idx);
                if four.levels != [20, 40, 60, 80]
                    || four.states != [StemPartState::Solo; 4]
                    || restored.levels != four.levels
                    || restored.states != four.states
                {
                    failures.push(format!(
                        "video={video} size={size:?} incorrect part settings after round trip"
                    ));
                }
                app.fs_video_player(idx).unwrap().stem_table().set(
                    1,
                    Source::Ready(crate::stem::test_support::data(StemMode::Four, 1001, 0.0)),
                );
                for _ in 0..3 {
                    run(&mut app, vec![]);
                }
                for widget in [
                    id.with(("reset_levels", StemMode::Four.index())),
                    id.with(("mode", 0usize)),
                    id.with(("mode", 1usize)),
                ] {
                    if !ctx.read_response(widget).is_some_and(|response| {
                        popup.contains_rect(response.rect) && screen.contains_rect(response.rect)
                    }) {
                        failures.push(format!("video={video} size={size:?} clipped {widget:?}"));
                    }
                }
                if popup.height() < if video { 166.0 } else { 184.0 }
                    || popup.top() < screen.top()
                    || popup.bottom() > hud_top
                {
                    failures.push(format!(
                        "video={video} size={size:?} popup clipped {popup:?}"
                    ));
                }
                app.stem_setup
                    .part_model_kind_for_test(StemMode::Four, false);
                check(
                    &mut failures,
                    click(&mut app, id.with(("mode", 0usize)), None).0,
                    Some(A::SelectMode(StemMode::Vocals)),
                    "leave missing four",
                );
                if app.stem_control.configuration.mode != StemMode::Vocals
                    || !app.stem_control.configuration.enabled
                {
                    failures.push(format!(
                        "video={video} size={size:?} cannot switch away from missing four"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_part_model_installed_restarts_only_unavailable() {
        let (mut app, first) = fixture();
        app.stem_setup.part_model_for_test(false);
        let owner = app.stash_mounted_and_start_fresh("stem-install");
        let second = install_shared_player(&mut app, PathBuf::from("stem-install.flac"));
        enable(&mut app);
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        let first_serial = app
            .with_viewer_context(owner, |app| {
                let player = app.fs_video_player(first).unwrap();
                player.stem_table().set(1, Source::Ready(data.clone()));
                player.complete_seek_for_test(0.0);
                player.consume_post_seek_output_for_test();
                player.current_seek_serial()
            })
            .unwrap();
        let player = app.fs_video_player(second).unwrap();
        player
            .stem_table()
            .set(1, Source::Original(Reason::Unavailable));
        player
            .stem_table()
            .set(2, Source::Original(Reason::Cancelled));
        player.complete_seek_for_test(0.0);
        player.consume_post_seek_output_for_test();
        let serial = player.current_seek_serial();
        app.stem_model_installed(StemMode::Four);
        assert_eq!(
            app.fs_video_player(second).unwrap().current_seek_serial(),
            serial
        );
        let finish = app.stem_setup.pending_part_install_for_test();
        finish();
        app.poll_stem_setup(&egui::Context::default());
        let player = app.fs_video_player(second).unwrap();
        assert!(matches!(player.stem_table().get(1), Source::Lookup(_)));
        assert!(matches!(
            player.stem_table().get(2),
            Source::Original(Reason::Cancelled)
        ));
        assert_eq!(player.current_seek_serial(), serial + 1);
        app.stem_model_installed(StemMode::Vocals);
        assert_eq!(
            app.fs_video_player(second).unwrap().current_seek_serial(),
            serial + 1
        );
        app.with_viewer_context(owner, |app| {
            let player = app.fs_video_player(first).unwrap();
            assert!(matches!(player.stem_table().get(1), Source::Ready(actual) if Arc::ptr_eq(&actual, &data)));
            assert_eq!(player.current_seek_serial(), first_serial);
        }).unwrap();
    }

    #[test]
    fn stem_1406_part_preferences_ok_keeps_other_viewer_action() {
        use crate::video::normalize_types::PartPopupAction as Action;
        let (mut app, idx) = fixture();
        app.stem_setup.part_model_for_test(true);
        let owner = app.stash_mounted_and_start_fresh("stem-preferences-other-viewer");
        let ctx = egui::Context::default();
        app.open_preferences_page(crate::ui_dialogs::preferences::PreferencesPage::General);
        app.ensure_preferences_state_for_test();
        assert!(app.pref_state.is_some());
        app.with_viewer_context_state(owner, |app| {
            app.handle_part_popup_action(&ctx, idx, Action::Enable);
            app.handle_part_popup_action(&ctx, idx, Action::SetLevel(StemMode::Vocals, 0, 35));
        })
        .unwrap();
        assert!(app.settings.audio_stem_enabled);
        assert_eq!(app.settings.audio_stem_vocal_levels, [35, 100]);
        app.apply_preferences_dialog(&ctx);
        assert!(!app.show_preferences);
        assert!(app.settings.audio_stem_enabled);
        assert_eq!(app.settings.audio_stem_vocal_levels, [35, 100]);
        assert!(app.stem_control.configuration.enabled);
    }

    #[test]
    fn stem_1406_part_install_does_not_retry_over_two_hours() {
        use crate::video::normalize_types::PartTrackState;
        let mut failures = Vec::new();
        for duration in [7199.0, 7200.0, 7200.001, 8000.0] {
            for parked in [false, true] {
                let (mut app, idx) = fixture();
                app.stem_setup.part_model_for_test(false);
                enable(&mut app);
                let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&idx).unwrap() else {
                    unreachable!();
                };
                player.set_duration_for_test(duration);
                player
                    .stem_table()
                    .set(1, Source::Original(Reason::Unavailable));
                player.complete_seek_for_test(0.0);
                player.consume_post_seek_output_for_test();
                let before = player.current_seek_serial();
                let owner = if parked {
                    app.stash_mounted_and_start_fresh("stem-duration-limit")
                } else {
                    app.projected_viewer_context_id()
                };
                let finish = app.stem_setup.pending_part_install_for_test();
                finish();
                app.poll_stem_setup(&egui::Context::default());
                let observe = |app: &mut App| {
                    let player = app.fs_video_player(idx).unwrap();
                    (
                        matches!(player.stem_table().get(1), Source::Lookup(_)),
                        player.current_seek_serial() != before,
                        app.part_popup_state(idx).track,
                    )
                };
                let actual = if parked {
                    app.with_viewer_context_state(owner, observe).unwrap()
                } else {
                    observe(&mut app)
                };
                let expected = if duration > 7200.0 {
                    (false, false, PartTrackState::LongerThanTwoHours)
                } else {
                    (true, true, PartTrackState::Checking)
                };
                if actual != expected {
                    failures.push(format!(
                        "duration={duration} parked={parked}: {actual:?} != {expected:?}"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_part_install_while_off_updates_availability_only() {
        let (mut app, idx) = fixture();
        app.stem_setup.part_model_for_test(false);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        let finish = app.stem_setup.pending_part_install_for_test();
        finish();
        app.poll_stem_setup(&egui::Context::default());
        assert!(app.part_popup_state(idx).available());
        assert!(!app.settings.audio_stem_enabled);
        assert_eq!(app.settings.audio_stem_mode, 0);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial
        );
        assert!(app.stem_control.lookups.is_empty());
    }

    #[test]
    fn stem_1406_part_removed_model_keeps_ready_and_enabled() {
        let (mut app, idx) = fixture();
        app.stem_setup.part_model_for_test(true);
        enable(&mut app);
        let player = app.fs_video_player(idx).unwrap();
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        player.stem_table().set(1, Source::Ready(data.clone()));
        player.complete_seek_for_test(0.0);
        player.consume_post_seek_output_for_test();
        let serial = player.current_seek_serial();
        app.stem_setup.part_model_for_test(false);
        app.poll_stem_setup(&egui::Context::default());
        let player = app.fs_video_player(idx).unwrap();
        assert!(
            matches!(player.stem_table().get(1), Source::Ready(actual) if Arc::ptr_eq(&actual, &data))
        );
        assert_eq!(player.current_seek_serial(), serial);
        assert!(app.settings.audio_stem_enabled);
        assert!(app.stem_control.levels.snapshot().enabled);
        assert!(!app.part_popup_state(idx).available());
    }

    #[test]
    fn stem_1406_part_assigned_enable_refused_leaves_playback() {
        use crate::app::VideoKeyActionSurface;
        use crate::keymap::KeyAction;
        for surface in [
            VideoKeyActionSurface::Native,
            VideoKeyActionSurface::EguiVideo,
            VideoKeyActionSurface::EguiMusic,
        ] {
            let (mut app, idx) = fixture();
            app.stem_setup.part_model_for_test(false);
            let player = app.fs_video_player(idx).unwrap();
            player.set_playing(true);
            let serial = player.current_seek_serial();
            app.execute_video_key_action(
                &egui::Context::default(),
                idx,
                KeyAction::VideoPartVolumeToggle,
                surface,
            );
            assert!(!app.settings.audio_stem_enabled);
            assert!(!app.stem_setup.modal_open());
            assert!(app.stem_control.lookups.is_empty());
            let player = app.fs_video_player(idx).unwrap();
            assert!(player.intent_playing());
            assert_eq!(player.current_seek_serial(), serial);
        }
    }

    #[test]
    fn stem_1406_part_download_confirmation_main_window_route() {
        use crate::app::{
            MainWindowDialogOpen as Open, MainWindowDialogRequest as Request, ViewerPresentation,
        };
        use crate::video::normalize_types::PartPopupAction as Action;
        for detached in [false, true] {
            let (mut app, idx) = fixture();
            let ctx = egui::Context::default();
            app.stem_setup.part_model_for_test(false);
            app.viewer_presentation = if detached {
                ViewerPresentation::DetachedWindow
            } else {
                ViewerPresentation::Fullscreen
            };
            let player = app.fs_video_player(idx).unwrap();
            player.set_playing(true);
            let serial = player.current_seek_serial();
            app.show_favorites_editor = true;
            assert!(!app.handle_part_popup_action(&ctx, idx, Action::Download(StemMode::Vocals)));
            assert!(!app.stem_setup.modal_open());
            assert_eq!(app.fullscreen_idx, Some(idx));
            assert!(!app.settings.audio_stem_enabled);
            assert_eq!(
                app.fs_video_player(idx).unwrap().current_seek_serial(),
                serial
            );
            app.show_favorites_editor = false;
            assert_eq!(
                app.handle_part_popup_action(&ctx, idx, Action::SelectMode(StemMode::Four)),
                !detached
            );
            assert!(app.stem_setup.modal_open());
            assert!(!app.show_preferences);
            assert!(!app.settings.audio_stem_enabled);
            assert_eq!(app.settings.audio_stem_mode, 0);
            assert_eq!(
                app.part_popup_state(idx).availability,
                crate::stem_addon::PartAvailability::Missing
            );
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), serial);
            assert!(player.intent_playing());
            let before = app.stem_control.configuration.clone();
            assert_eq!(
                app.request_main_window_dialog_from_viewer(
                    &ctx,
                    Request::StemModelDownload(StemMode::Vocals)
                ),
                Open::Refused
            );
            assert!(before == app.stem_control.configuration);
            assert!(app.stem_control.lookups.is_empty());
        }
    }

    #[test]
    fn stem_1406_part_native_download_uses_viewer_close_route() {
        use crate::app::ViewerPresentation;
        use crate::video::NativeVideoOutputEvent;
        use crate::video::normalize_types::PartPopupAction;
        for detached in [false, true] {
            let (mut app, idx) = fixture();
            let ctx = egui::Context::default();
            app.stem_setup.part_model_for_test(false);
            app.viewer_presentation = if detached {
                ViewerPresentation::DetachedWindow
            } else {
                ViewerPresentation::Fullscreen
            };
            let player = app.fs_video_player(idx).unwrap();
            player.set_playing(true);
            let epoch = player.native_source_epoch().unwrap();
            let _ = app.handle_native_video_output_event(
                &ctx,
                idx,
                epoch,
                NativeVideoOutputEvent::PartPopup(PartPopupAction::Download(StemMode::Vocals)),
            );
            assert!(app.stem_setup.modal_open());
            assert!(!app.settings.audio_stem_enabled);
            assert_eq!(app.settings.audio_stem_mode, 0);
            assert_eq!(app.fullscreen_idx, detached.then_some(idx));
            if detached {
                assert!(app.fs_video_player(idx).unwrap().intent_playing());
            }
        }
    }

    #[test]
    fn stem_1406_part_assigned_toggle_off_during_both_stages() {
        use crate::app::VideoKeyActionSurface;
        use crate::keymap::KeyAction;
        for surface in [
            VideoKeyActionSurface::Native,
            VideoKeyActionSurface::EguiVideo,
            VideoKeyActionSurface::EguiMusic,
        ] {
            for stem in [false, true] {
                let (mut app, idx) = fixture();
                app.stem_setup.part_model_for_test(true);
                enable(&mut app);
                let ctx = egui::Context::default();
                if stem {
                    install_job(&mut app, idx, false);
                } else {
                    install_norm_job(&mut app, idx, false);
                }
                app.execute_video_key_action(&ctx, idx, KeyAction::VideoPartVolumeToggle, surface);
                assert!(!app.settings.audio_stem_enabled);
                assert_eq!(app.playback_preparation.is_some(), !stem);
                if !stem {
                    app.execute_video_key_action(
                        &ctx,
                        idx,
                        KeyAction::VideoPartVolumeToggle,
                        surface,
                    );
                    assert!(!app.settings.audio_stem_enabled);
                }
            }
        }
    }

    #[test]
    fn stem_1406_part_preparation_volume_off_admission() {
        use crate::keymap::KeyAction;
        for stem in [false, true] {
            let (mut app, idx) = fixture();
            if stem {
                install_job(&mut app, idx, false);
            } else {
                install_norm_job(&mut app, idx, false);
            }
            for enabled in [false, true] {
                app.settings.audio_normalize_enabled = enabled;
                app.stem_control.configuration.enabled = enabled;
                assert_eq!(
                    app.preparation_allows_volume_off(KeyAction::VideoNormalizeToggle),
                    enabled
                );
                assert_eq!(
                    app.preparation_allows_volume_off(KeyAction::VideoPartVolumeToggle),
                    enabled
                );
                assert!(!app.preparation_allows_volume_off(KeyAction::VideoAudioEffectsToggle));
            }
        }
    }

    #[test]
    fn stem_1406_part_settings_roundtrip_startup_and_reload() {
        let mut settings = crate::settings::Settings {
            audio_stem_enabled: true,
            audio_stem_mode: 1,
            audio_stem_vocal_levels: [35, 105],
            audio_stem_four_levels: [0, 20, 105, 60],
            ..Default::default()
        };
        let control = StemControl::from_settings(&mut settings);
        assert_eq!(offered_stem_modes(), &[StemMode::Vocals, StemMode::Four]);
        assert_eq!(control.configuration.mode, StemMode::Four);
        assert_eq!(settings.audio_stem_mode, 1);
        assert_eq!(settings.audio_stem_vocal_levels, [35, 100]);
        assert_eq!(settings.audio_stem_four_levels, [0, 20, 100, 60]);
        assert!(control.levels.snapshot().enabled);
        assert_eq!(control.levels.snapshot().gains[0], 0.0);
        let value = serde_json::to_value(&settings).unwrap();
        let restored = serde_json::from_value::<crate::settings::Settings>(value).unwrap();
        assert!(StemConfiguration::from_settings(&restored) == control.configuration);
        let (mut app, idx) = fixture();
        app.stem_setup.part_model_for_test(true);
        app.settings.audio_stem_enabled = true;
        app.settings.audio_stem_mode = 999;
        app.settings.audio_stem_vocal_levels = [55, 101];
        app.sync_part_configuration();
        assert!(app.stem_control.configuration.enabled);
        assert_eq!(app.part_popup_state(idx).levels[..2], [55, 100]);
        assert_eq!(app.settings.audio_stem_mode, 0);
        assert_eq!(app.settings.audio_stem_vocal_levels, [55, 100]);
        assert!(matches!(
            app.fs_video_player(idx).unwrap().stem_table().get(1),
            Source::Lookup(_)
        ));
    }

    #[test]
    fn stem_1406_part_off_startup_and_enable_refused() {
        use crate::video::normalize_types::PartPopupAction as Action;
        let (mut app, idx) = fixture();
        let ctx = egui::Context::default();
        app.fullscreen_idx = None;
        app.poll_stem_setup(&ctx);
        assert!(!app.stem_setup.part_scan_started_for_test());
        app.fullscreen_idx = Some(idx);
        assert!(!app.stem_control.levels.snapshot().enabled);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        app.stem_setup.part_model_for_test(false);
        app.handle_part_popup_action(&ctx, idx, Action::Enable);
        assert!(!app.settings.audio_stem_enabled);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial
        );
        assert!(app.stem_control.lookups.is_empty());
        app.handle_part_popup_action(&ctx, idx, Action::SetLevel(StemMode::Vocals, 0, 0));
        assert_eq!(app.settings.audio_stem_vocal_levels, [100; 2]);
    }

    #[test]
    fn stem_1406_part_playing_screen_checks_the_model_while_off() {
        let (mut app, _idx) = fixture();
        app.poll_stem_setup(&egui::Context::default());
        assert!(app.stem_setup.part_scan_started_for_test());
        assert!(!app.settings.audio_stem_enabled);
        assert!(app.stem_control.lookups.is_empty());
        assert!(app.playback_preparation.is_none());
    }

    #[test]
    fn stem_1406_part_detached_screen_checks_model_while_off() {
        let (mut app, _) = fixture();
        let owner = app.stash_mounted_and_start_fresh("stem-part-detached-scan");
        let ctx = egui::Context::default();
        app.poll_stem_setup(&ctx);
        assert!(!app.stem_setup.part_scan_started_for_test());
        app.with_viewer_context(owner, |app| {
            app.poll_stem_model_for_viewer(&ctx);
        })
        .unwrap();
        assert!(app.stem_setup.part_scan_started_for_test());
        assert!(!app.settings.audio_stem_enabled);
        assert!(app.stem_control.lookups.is_empty());
    }

    #[test]
    fn stem_1406_part_popup_enable_lookup_cancel_and_ready() {
        use crate::video::normalize_types::{PartPopupAction as Action, PartTrackState as Track};
        for success in [false, true] {
            let (mut app, idx) = fixture();
            let ctx = egui::Context::default();
            app.stem_setup.part_model_for_test(true);
            fake_model(&mut app);
            let player = app.fs_video_player(idx).unwrap();
            player.set_playing(true);
            player.set_frozen_position_for_test(8.0);
            app.handle_part_popup_action(&ctx, idx, Action::Enable);
            assert!(app.settings.audio_stem_enabled);
            assert_eq!(app.part_popup_state(idx).track, Track::Checking);
            let player = app.fs_video_player(idx).unwrap();
            player.complete_seek_for_test(8.0);
            player.consume_post_seek_output_for_test();
            app.start_stem_lookup(idx);
            let (tx, rx) = mpsc::channel();
            tx.send(None).unwrap();
            app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
            app.poll_stem_lookups();
            assert!(app.maybe_start_normalize_scan_for_play_intent(idx));
            assert!(app.preparation_blocks_input(idx));
            let before = app.stem_control.configuration.clone();
            app.handle_part_popup_action(&ctx, idx, Action::Disable);
            app.handle_part_popup_action(&ctx, idx, Action::SetLevel(StemMode::Vocals, 0, 0));
            assert!(before == app.stem_control.configuration);
            if success {
                app.finish_preparation(successful_result(crate::stem::test_support::data(
                    StemMode::Vocals,
                    1001,
                    0.0,
                )));
            } else {
                app.handle_cancel_normalize_scan(&ctx, idx);
            }
            assert!(app.playback_preparation.is_none());
            assert_eq!(
                app.part_popup_state(idx).track,
                if success {
                    Track::Ready
                } else {
                    Track::Cancelled
                }
            );
            let player = app.fs_video_player(idx).unwrap();
            player.complete_seek_for_test(8.0);
            player.consume_post_seek_output_for_test();
            assert!(player.intent_playing());
            assert!(player.is_playing());
        }
    }

    #[test]
    fn stem_1406_part_saved_on_missing_model_resolves_once() {
        let (mut app, idx) = fixture();
        // Loading an enabled setting bypasses the click-time eligibility check;
        // the existing lookup owns the unavailable result.
        app.settings.audio_stem_enabled = true;
        app.sync_part_configuration();
        app.start_stem_lookup(idx);
        app.start_stem_lookup(idx);
        assert_eq!(app.stem_control.lookups.len(), 1);
        app.stem_setup.part_model_for_test(false);
        app.poll_stem_lookups();
        let player = app.fs_video_player(idx).unwrap();
        assert!(matches!(
            player.stem_table().get(1),
            Source::Original(Reason::Unavailable)
        ));
        assert!(app.stem_control.lookups.is_empty());
        assert!(app.settings.audio_stem_enabled);
        assert!(!app.stem_control.worker.is_started_for_test());
        assert!(app.playback_preparation.is_none());
        app.start_stem_lookup(idx);
        assert!(app.stem_control.lookups.is_empty());
    }

    #[test]
    fn stem_1406_part_prepare_action_after_cancel() {
        use crate::video::normalize_types::PartPopupAction as Action;
        let (mut app, idx) = fixture();
        let ctx = egui::Context::default();
        app.stem_setup.part_model_for_test(true);
        fake_model(&mut app);
        app.handle_part_popup_action(&ctx, idx, Action::Enable);
        let player = app.fs_video_player(idx).unwrap();
        player
            .stem_table()
            .set(1, Source::Original(Reason::Cancelled));
        player.complete_seek_for_test(0.0);
        player.consume_post_seek_output_for_test();
        player.set_playing(true);
        player.set_frozen_position_for_test(8.0);
        let serial = player.current_seek_serial();
        app.handle_part_popup_action(&ctx, idx, Action::Prepare);
        assert!(app.preparation_blocks_input(idx));
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial + 1
        );
        app.handle_part_popup_action(&ctx, idx, Action::Prepare);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial + 1
        );
        app.handle_cancel_normalize_scan(&ctx, idx);
        assert!(app.playback_preparation.is_none());
        assert!(app.fs_video_player(idx).unwrap().intent_playing());
    }

    #[test]
    fn stem_1406_part_levels_are_live_shared_and_saved_once() {
        use crate::video::normalize_types::PartPopupAction as Action;
        let (mut app, first) = fixture();
        app.stem_setup.part_model_for_test(true);
        let owner = app.stash_mounted_and_start_fresh("stem-part-levels");
        let second = install_shared_player(&mut app, PathBuf::from("stem-part-second.flac"));
        let ctx = egui::Context::default();
        app.handle_part_popup_action(&ctx, second, Action::Enable);
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        let install_ready = |app: &mut App, idx: usize| {
            let player = app.fs_video_player(idx).unwrap();
            player.stem_table().set(1, Source::Ready(data.clone()));
            player.complete_seek_for_test(0.0);
            player.consume_post_seek_output_for_test();
            player.current_seek_serial()
        };
        let first_serial = app
            .with_viewer_context(owner, |app| install_ready(app, first))
            .unwrap();
        let second_serial = install_ready(&mut app, second);
        let saves = crate::settings::save_attempts_for_test();
        for level in [45, 30, 0] {
            app.handle_part_popup_action(
                &ctx,
                second,
                Action::SetLevel(StemMode::Vocals, 0, level),
            );
            assert_eq!(app.settings.audio_stem_vocal_levels[0], level);
        }
        let deadline = app.scheduled_settings_save_deadline_for_test().unwrap();
        assert_eq!(crate::settings::save_attempts_for_test(), saves);
        assert_eq!(app.stem_control.levels.snapshot().gains[0], 0.0);
        app.with_viewer_context(owner, |app| {
            assert_eq!(app.part_popup_state(first).levels[0], 0);
            assert_eq!(
                app.fs_video_player(first).unwrap().current_seek_serial(),
                first_serial
            );
            app.handle_part_popup_action(&ctx, first, Action::SetLevel(StemMode::Vocals, 1, 65));
        })
        .unwrap();
        assert_eq!(
            app.fs_video_player(second).unwrap().current_seek_serial(),
            second_serial
        );
        assert!(app.stem_control.lookups.is_empty());
        assert!(!app.stem_control.worker.is_started_for_test());
        assert!(app.playback_preparation.is_none());
        let latest = app.scheduled_settings_save_deadline_for_test().unwrap();
        assert!(latest >= deadline);
        app.poll_scheduled_settings_save(&ctx, latest);
        assert_eq!(crate::settings::save_attempts_for_test(), saves + 1);
        assert_eq!(
            crate::settings::Settings::load().audio_stem_vocal_levels,
            [0, 65]
        );
        app.handle_part_popup_action(&ctx, second, Action::Reset(StemMode::Vocals));
        assert_eq!(app.settings.audio_stem_vocal_levels, [100; 2]);
        app.settings.audio_stem_vocal_levels[0] = 25;
        app.sync_part_configuration();
        assert!((app.stem_control.levels.snapshot().gains[0] - 0.25).abs() < 0.0001);
        assert_eq!(
            app.fs_video_player(second).unwrap().current_seek_serial(),
            second_serial
        );
        assert!(app.stem_control.lookups.is_empty());
        app.handle_part_popup_action(&ctx, second, Action::SetLevel(StemMode::Vocals, 1, 55));
        app.on_exit_inner();
        assert_eq!(
            crate::settings::Settings::load().audio_stem_vocal_levels,
            [25, 55]
        );
    }

    #[test]
    fn stem_1406_prep_mode_change_while_lookup_pending_keeps_loop_target() {
        let (mut app, idx) = fixture();
        app.video_continuous_mode = crate::video::VideoContinuousMode::Off;
        let player = app.fs_video_player(idx).unwrap();
        player.set_ab_repeat(crate::video::AbRepeatState::Active { a: 10.0, b: 20.0 });
        player.set_playing(true);
        player.set_frozen_position_for_test(19.95);
        app.apply_loop_mode_to_player(idx);
        enable(&mut app);
        app.start_stem_lookup(idx);
        let player = app.fs_video_player(idx).unwrap();
        let serial = player.current_seek_serial();
        assert_eq!(app.last_loop_pos[&idx], (19.95, serial));
        player.land_seek_picture_before_audio_for_test(19.95, 20.01);
        app.tick_stem_boundary(idx);
        let mut config = app.stem_control.configuration.clone();
        config.mode = StemMode::Four;
        app.change_stem_configuration(config);
        assert_eq!(app.last_loop_pos[&idx], (19.95, serial + 1));
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.position_secs(), 19.95);
        player.land_seek_picture_before_audio_for_test(19.95, 20.01);
        app.start_stem_lookup(idx);
        let (tx, rx) = mpsc::channel();
        tx.send(Some(crate::stem::test_support::data(
            StemMode::Four,
            1001,
            0.0,
        )))
        .unwrap();
        app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
        app.poll_stem_lookups();
        let player = app.fs_video_player(idx).unwrap();
        player.complete_audio_readiness_for_test(20.02);
        player.consume_post_seek_output_for_test();
        assert!(player.is_playing());
        player.set_frozen_position_for_test(20.02);
        app.tick_stem_boundary(idx);
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.current_seek_serial(), serial + 2);
        assert_eq!(player.position_secs(), 10.0);
    }

    #[test]
    fn stem_1406_prep_dsp_lookup_miss_does_not_interrupt_norm() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        fake_model(&mut app);
        app.settings.audio_normalize_enabled = true;
        let cancel = install_norm_job(&mut app, idx, false);
        app.start_stem_lookup(idx);
        let player = app.fs_video_player(idx).unwrap();
        player.stage_stem_pending_seek_for_test(10.0, true);
        assert!(!player.intent_playing());
        assert!(player.stem_requested_playback());
        let (tx, rx) = mpsc::channel();
        tx.send(None).unwrap();
        app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
        app.poll_stem_lookups();
        assert_eq!(app.stem_preparation_needed(idx, false), Some(1));
        assert!(!app.maybe_start_normalize_scan_for_play_intent(idx));
        assert!(
            app.playback_preparation
                .as_ref()
                .unwrap()
                .normalize()
                .is_some()
        );
        assert!(!cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(app.preparation_blocks_input(idx));
        assert!(!app.stem_control.worker.is_started_for_test());
    }

    #[test]
    fn stem_1406_prep_norm_terminal_transfers_live_dsp_request_without_prior_debt() {
        use crate::app::playback_preparation::{
            take_preparation_resume_calls, test_provisional_result,
        };
        use crate::video::normalize_types::NormalizeMeasurement;
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for (dsp, pause) in [(true, false), (false, false), (true, true)] {
            for reason in [
                Finish::Done(NormalizeMeasurement::without_range(
                    test_provisional_result(),
                )),
                Finish::Failed("fixture"),
                Finish::NormalizeDisabled,
            ] {
                let (mut app, idx) = fixture();
                app.audio_normalize_db = None;
                enable(&mut app);
                fake_model(&mut app);
                app.settings.audio_normalize_enabled = true;
                let cancel = install_norm_job(&mut app, idx, false);
                app.start_stem_lookup(idx);
                let player = app.fs_video_player(idx).unwrap();
                if dsp {
                    player.stage_stem_pending_seek_for_test(10.0, true);
                }
                assert!(!player.intent_playing());
                assert_eq!(player.stem_requested_playback(), dsp);
                let (tx, rx) = mpsc::channel();
                tx.send(None).unwrap();
                app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
                app.poll_stem_lookups();
                if pause {
                    app.relinquish_preparation_resume(idx);
                    app.fs_video_player(idx).unwrap().set_playing(false);
                }
                let expected_resume = dsp && !pause;
                let player = app.fs_video_player(idx).unwrap();
                let serial = player.current_seek_serial();
                assert_eq!(player.stem_requested_playback(), expected_resume);
                assert!(!app.playback_preparation.as_ref().unwrap().resume_owed);
                if matches!(reason, Finish::NormalizeDisabled) {
                    app.settings.audio_normalize_enabled = false;
                }
                take_preparation_resume_calls();
                app.finish_preparation(reason);
                assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
                assert_eq!(take_preparation_resume_calls(), 0);
                assert_eq!(
                    app.stem_control.worker.is_started_for_test(),
                    expected_resume
                );
                if expected_resume {
                    let preparation = app.playback_preparation.as_ref().unwrap();
                    let PreparationStep::Stem(job) = &preparation.step else {
                        unreachable!()
                    };
                    assert!(preparation.resume_owed);
                    assert_eq!(job.work.id, 1);
                    assert_eq!(job.position, (10.0, serial + 1));
                    app.finish_preparation(successful_result(data.clone()));
                    assert_eq!(take_preparation_resume_calls(), 1);
                    let player = app.fs_video_player(idx).unwrap();
                    assert!(player.intent_playing());
                    assert_eq!(player.position_secs(), 10.0);
                    assert_eq!(player.current_seek_serial(), serial + 2);
                    assert!(!player.audio_preroll_suspended());
                } else {
                    let player = app.fs_video_player(idx).unwrap();
                    assert!(!player.intent_playing());
                    assert_eq!(player.current_seek_serial(), serial);
                    assert!(!player.audio_preroll_suspended());
                }
                assert!(app.playback_preparation.is_none());
            }
        }
    }

    #[test]
    fn stem_1406_prep_start_rejects_mismatched_unprepared_stream() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        fake_model(&mut app);
        let player = app.fs_video_player(idx).unwrap();
        for stream in [1, 2] {
            player
                .stem_table()
                .set(stream, Source::Original(Reason::Unprepared));
        }
        assert_eq!(app.stem_preparation_needed(idx, true), Some(1));
        let serial = player.current_seek_serial();
        let playing = player.intent_playing();
        let suspended = player.audio_preroll_suspended();
        assert!(!app.start_stem_preparation(idx, 2, Some(true)));
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.current_seek_serial(), serial);
        assert_eq!(player.intent_playing(), playing);
        assert_eq!(player.audio_preroll_suspended(), suspended);
        for stream in [1, 2] {
            assert!(matches!(
                player.stem_table().get(stream),
                Source::Original(Reason::Unprepared)
            ));
        }
        assert!(app.playback_preparation.is_none());
        assert!(!app.stem_control.worker.is_started_for_test());
    }

    #[test]
    fn stem_1406_prep_start_rechecks_source_before_mutating_playback() {
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for (source, begin_lookup) in [
            (Source::Ready(data.clone()), false),
            (Source::Lookup(None), false),
            (Source::Lookup(None), true),
        ] {
            let (mut app, idx) = fixture();
            enable(&mut app);
            fake_model(&mut app);
            let player = app.fs_video_player(idx).unwrap();
            player.stem_table().set(1, source.clone());
            if begin_lookup {
                app.start_stem_lookup(idx);
            }
            let player = app.fs_video_player(idx).unwrap();
            let source = player.stem_table().get(1);
            let serial = player.current_seek_serial();
            let playing = player.intent_playing();
            let suspended = player.audio_preroll_suspended();
            assert!(!app.start_stem_preparation(idx, 1, Some(true)));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), serial);
            assert_eq!(player.intent_playing(), playing);
            assert_eq!(player.audio_preroll_suspended(), suspended);
            match source {
                Source::Ready(data) => assert!(
                    matches!(player.stem_table().get(1), Source::Ready(current) if Arc::ptr_eq(&current, &data))
                ),
                Source::Lookup(request) => {
                    assert!(
                        matches!(player.stem_table().get(1), Source::Lookup(current) if current == request)
                    )
                }
                _ => unreachable!(),
            }
            assert!(app.playback_preparation.is_none());
            assert!(!app.stem_control.worker.is_started_for_test());
        }
    }

    #[test]
    fn stem_1406_prep_worker_error_preserves_unavailable_reason_and_releases_playback() {
        for resume in [false, true] {
            for (error, reason) in [
                (crate::stem::StemError::TooLong, Reason::Unavailable),
                (crate::stem::StemError::Model, Reason::Failed),
            ] {
                let (mut app, idx) = fixture();
                enable(&mut app);
                install_job(&mut app, idx, resume);
                let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
                let (tx, rx) = mpsc::channel();
                let PreparationStep::Stem(job) =
                    &mut app.playback_preparation.as_mut().unwrap().step
                else {
                    unreachable!()
                };
                job.work.rx = rx;
                tx.send((job.work.id, Err(error))).unwrap();
                app.poll_normalize_scan(&egui::Context::default());
                let player = app.fs_video_player(idx).unwrap();
                assert!(
                    matches!(player.stem_table().get(1), Source::Original(current) if current == reason)
                );
                assert_eq!(player.intent_playing(), resume);
                assert_eq!(player.current_seek_serial(), serial);
                assert!(!player.audio_preroll_suspended());
                assert!(app.playback_preparation.is_none());
                if reason == Reason::Unavailable {
                    assert!(!app.prepare_stems_manually(idx));
                }
            }
        }
    }

    #[test]
    fn stem_1406_prep_shared_levels_restart_and_finish_in_two_viewers() {
        let (mut app, first_idx) = fixture();
        let player = app.fs_video_player(first_idx).unwrap();
        player.set_playing(true);
        player.set_frozen_position_for_test(8.0);
        let first_serial = player.current_seek_serial();
        let owner = app.stash_mounted_and_start_fresh("stem_1406_prep_shared_levels");
        let second_idx = install_shared_player(
            &mut app,
            PathBuf::from(r"C:\clips\stem-preparation-second.mkv"),
        );
        let player = app.fs_video_player(second_idx).unwrap();
        player.set_playing(true);
        player.set_frozen_position_for_test(12.0);
        let second_serial = player.current_seek_serial();

        fake_model(&mut app);
        enable(&mut app);
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        let verify_and_finish = |app: &mut App, idx: usize, serial: u64, target: f64| {
            let player = app.fs_video_player(idx).unwrap();
            assert!(player.uses_stem_levels(&app.stem_control.levels));
            assert_eq!(player.current_seek_serial(), serial + 1);
            assert_eq!(player.position_secs(), target);
            assert!(player.intent_playing());
            assert!(matches!(player.stem_table().get(1), Source::Lookup(None)));
            player.complete_seek_for_test(target);
            assert!(!player.is_playing());
            app.start_stem_lookup(idx);
            let (tx, rx) = mpsc::channel();
            tx.send(None).unwrap();
            assert_eq!(app.stem_control.lookups.len(), 1);
            app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
            app.poll_stem_lookups();
            assert!(matches!(
                app.fs_video_player(idx).unwrap().stem_table().get(1),
                Source::Original(Reason::Unprepared)
            ));
            assert!(app.maybe_start_normalize_scan_for_play_intent(idx));
            assert!(app.preparation_blocks_input(idx));
            assert!(app.fs_video_player(idx).unwrap().audio_preroll_suspended());
            let Finish::StemDone(key, result) = successful_result(data.clone()) else {
                unreachable!()
            };
            let (tx, rx) = mpsc::channel();
            let PreparationStep::Stem(job) = &mut app.playback_preparation.as_mut().unwrap().step
            else {
                unreachable!()
            };
            job.work.rx = rx;
            tx.send((job.work.id, Ok((key, result)))).unwrap();
            app.poll_normalize_scan(&egui::Context::default());
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), serial + 2);
            assert_eq!(player.position_secs(), target);
            assert!(player.intent_playing());
            assert!(!player.audio_preroll_suspended());
            assert!(
                matches!(player.stem_table().get(1), Source::Ready(current) if Arc::ptr_eq(&current, &data))
            );
            assert!(app.playback_preparation.is_none());
            player.complete_seek_for_test(target);
            assert!(player.is_playing());
        };
        verify_and_finish(&mut app, second_idx, second_serial, 12.0);
        app.with_viewer_context(owner, |app| {
            verify_and_finish(app, first_idx, first_serial, 8.0)
        })
        .unwrap();
        let player = app.fs_video_player(second_idx).unwrap();
        assert!(player.is_playing());
        assert_eq!(player.current_seek_serial(), second_serial + 2);
    }

    #[test]
    fn stem_1406_prep_enable_preserves_ready_but_mode_change_seeks_same_position() {
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for play in [false, true] {
            let (mut app, idx) = fixture();
            let player = app.fs_video_player(idx).unwrap();
            player.stem_table().set(1, Source::Ready(data.clone()));
            player.set_playing(play);
            player.set_frozen_position_for_test(8.0);
            let serial = player.current_seek_serial();
            enable(&mut app);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), serial);
            assert!(
                matches!(player.stem_table().get(1), Source::Ready(current) if Arc::ptr_eq(&current, &data))
            );
            let mut config = app.stem_control.configuration.clone();
            config.mode = StemMode::Four;
            app.change_stem_configuration(config);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), serial + 1);
            assert_eq!(player.position_secs(), 8.0);
            assert_eq!(player.intent_playing(), play);
            assert!(matches!(player.stem_table().get(1), Source::Lookup(None)));
        }
    }

    #[test]
    fn stem_1406_prep_enable_at_eof_waits_for_replay_seek_before_starting() {
        let (mut app, idx) = fixture();
        let player = app.fs_video_player(idx).unwrap();
        player.set_loop_enabled(false);
        player.set_playing(true);
        player.mark_eof_for_test(30.0);
        assert!(player.is_at_eof());
        let serial = player.current_seek_serial();
        enable(&mut app);
        let player = app.fs_video_player(idx).unwrap();
        assert!(player.is_at_eof());
        assert_eq!(player.current_seek_serial(), serial);
        player
            .stem_table()
            .set(1, Source::Original(Reason::Unprepared));
        assert_eq!(app.stem_preparation_needed(idx, false), None);
        fake_model(&mut app);
        let player = app.fs_video_player(idx).unwrap();
        player.set_playing(true);
        assert_eq!(player.current_seek_serial(), serial + 1);
        assert_eq!(player.position_secs(), 0.0);
        assert!(app.maybe_start_normalize_scan_for_play_intent(idx));
        let preparation = app.playback_preparation.as_ref().unwrap();
        let PreparationStep::Stem(job) = &preparation.step else {
            panic!("Stem should start after replay seek")
        };
        assert_eq!(job.position, (0.0, serial + 1));
        assert!(preparation.resume_owed);
    }

    #[test]
    fn stem_1406_prep_enable_before_metadata_keeps_saved_resume_seek() {
        for play in [false, true] {
            let mut app = setup_app_for_test();
            app.settings.audio_normalize_enabled = false;
            let idx = app.items.len();
            let path = PathBuf::from(r"C:\clips\stem-preparation-resume.mkv");
            app.items.push(GridItem::Video(path.clone()));
            app.thumbnails.push(ThumbnailState::Pending);
            let (player, tx, info) = VideoPlayer::loading_resume_with_stem_levels_for_test(
                path,
                crate::settings::VideoResumePosition::Media(8.0),
                play,
                app.stem_control.levels.clone(),
            );
            app.fs_cache.insert(
                idx,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            app.fullscreen_idx = Some(idx);
            enable(&mut app);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), 0);
            assert!(matches!(player.stem_table().get(1), Source::Lookup(None)));
            app.start_stem_lookup(idx);
            assert!(app.stem_control.lookups.is_empty());
            tx.send(Ok(info)).unwrap();
            if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
                player.tick(&egui::Context::default());
            }
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), 1);
            assert_eq!(player.position_secs(), 8.0);
            assert_eq!(player.intent_playing(), play);
        }
    }

    #[test]
    fn stem_1406_prep_manual_preparation_clears_old_seek_and_keeps_play_intent() {
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for play in [false, true] {
            for succeed in [false, true] {
                let (mut app, idx) = fixture();
                enable(&mut app);
                fake_model(&mut app);
                let player = app.fs_video_player(idx).unwrap();
                player
                    .stem_table()
                    .set(1, Source::Original(Reason::Cancelled));
                player.complete_seek_for_test(0.0);
                player.consume_post_seek_output_for_test();
                player.set_playing(play);
                player.set_frozen_position_for_test(8.0);
                assert_eq!(player.position_secs(), 8.0);
                let serial = player.current_seek_serial();
                assert!(app.prepare_stems_manually(idx));
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(player.current_seek_serial(), serial + 1);
                assert!(!player.intent_playing());
                assert!(player.audio_preroll_suspended());
                assert_eq!(app.playback_preparation.as_ref().unwrap().resume_owed, play);
                app.finish_preparation(if succeed {
                    successful_result(data.clone())
                } else {
                    Finish::Cancelled
                });
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(
                    player.current_seek_serial(),
                    serial + if succeed { 2 } else { 1 }
                );
                assert_eq!(player.position_secs(), 8.0);
                assert_eq!(player.intent_playing(), play);
                assert!(!player.audio_preroll_suspended());
            }
        }
    }

    #[test]
    fn stem_1406_prep_off_has_no_jobs_and_releases_both_waiting_states() {
        for playing in [false, true] {
            let (mut app, idx) = fixture();
            app.start_stem_lookup(idx);
            app.poll_stem_lookups();
            assert!(app.stem_control.lookups.is_empty());
            assert!(!app.stem_control.worker.is_started_for_test());
            app.fs_video_player(idx).unwrap().set_playing(playing);
            enable(&mut app);
            let player = app.fs_video_player(idx).unwrap();
            player.complete_seek_for_test(0.0);
            if !playing {
                player.set_playing(true);
            }
            assert_eq!(
                player.engine_state_name(),
                if playing { "Buffering" } else { "Paused" }
            );
            assert!(player.intent_playing());
            let mut config = app.stem_control.configuration.clone();
            config.enabled = false;
            app.change_stem_configuration(config);
            assert!(app.fs_video_player(idx).unwrap().is_playing());
            assert!(!app.stem_control.worker.is_started_for_test());
        }
    }

    #[test]
    fn stem_1406_prep_unknown_length_provisional_then_final_then_lookup_miss() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
            player.set_duration_for_test(0.0);
        }
        app.start_stem_lookup(idx);
        assert_eq!(app.stem_control.lookups.len(), 1);
        app.settings.audio_normalize_enabled = true;
        let path = app.fs_video_player(idx).unwrap().path().clone();
        let key = crate::app::normalize::NormalizeTargetKey::new(idx, path, 1);
        app.normalize_ui_states.insert(
            key.clone(),
            crate::video::normalize_types::NormalizeUiState::ProvisionalApplied { gain_db: -3.0 },
        );
        app.stem_note_lookup_miss(idx, 1, Reason::LongerThanTenMinutes);
        assert_eq!(
            app.stem_control.lookups[0].miss,
            Some(Reason::LongerThanTenMinutes)
        );
        app.normalize_ui_states.insert(
            key,
            crate::video::normalize_types::NormalizeUiState::OnApplied { gain_db: -4.0 },
        );
        let (tx, rx) = mpsc::channel();
        tx.send(None).unwrap();
        app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
        app.poll_stem_lookups();
        assert!(matches!(
            app.fs_video_player(idx).unwrap().stem_table().get(1),
            Source::Original(Reason::LongerThanTenMinutes)
        ));
        assert_eq!(app.stem_preparation_needed(idx, false), None);
    }

    #[test]
    fn stem_1406_prep_lookup_miss_duration_policy() {
        let ten = crate::video::normalize_scanner::PROVISIONAL_SCAN_AFTER_SECS;
        for (duration, provisional, expected) in [
            (0.0, false, Reason::Unprepared),
            (ten, false, Reason::Unprepared),
            (ten + 0.001, false, Reason::LongerThanTenMinutes),
            (7200.0, false, Reason::LongerThanTenMinutes),
            (7200.001, false, Reason::Unavailable),
            (0.0, true, Reason::LongerThanTenMinutes),
            (7200.001, true, Reason::Unavailable),
        ] {
            assert_eq!(
                miss_reason(
                    duration,
                    provisional.then_some(Reason::LongerThanTenMinutes)
                ),
                expected
            );
        }
    }

    #[test]
    fn stem_1406_prep_context_rearm_replaces_pending_request_and_keeps_provisional() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        app.start_stem_lookup(idx);
        app.stem_note_lookup_miss(idx, 1, Reason::LongerThanTenMinutes);
        let old = app.stem_control.lookups[0].request;
        app.rearm_stem_lookups_after_transfer();
        assert_eq!(app.stem_control.lookups.len(), 1);
        let current = &app.stem_control.lookups[0];
        assert_ne!(old, current.request);
        assert_eq!(current.miss, Some(Reason::LongerThanTenMinutes));
        let table = app.fs_video_player(idx).unwrap().stem_table();
        assert!(!table.resolve(old, Source::Original(Reason::Unprepared)));
        assert!(
            matches!(table.get(1), Source::Lookup(Some(request)) if request == current.request)
        );
    }

    fn install_job(app: &mut App, idx: usize, resume: bool) -> Arc<std::sync::atomic::AtomicBool> {
        let player = app.fs_video_player(idx).unwrap();
        player.seek_with_play_state(
            8.0,
            false,
            SeekOrigin::Internal(InternalContinuation::Normalize),
        );
        player.complete_seek_for_test(8.0);
        player.consume_post_seek_output_for_test();
        player.set_audio_preroll_suspended(true);
        player
            .stem_table()
            .set(1, Source::Original(Reason::Unprepared));
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (_, rx) = mpsc::channel();
        app.playback_preparation = Some(PlaybackPreparation {
            owner_context_id: app.projected_viewer_context_id(),
            fs_idx: idx,
            file_path: player.path().clone(),
            stream_index: 1,
            resume_owed: resume,
            step: PreparationStep::Stem(StemJob {
                work: crate::stem::worker::StemWork {
                    started_at: std::time::Instant::now(),
                    id: 1,
                    cancel: cancel.clone(),
                    progress: Default::default(),
                    rx,
                },
                position: (8.0, player.current_seek_serial()),
            }),
        });
        cancel
    }

    fn install_norm_job(
        app: &mut App,
        idx: usize,
        resume: bool,
    ) -> Arc<std::sync::atomic::AtomicBool> {
        use crate::app::playback_preparation::NormalizeScan;
        let player = app.fs_video_player(idx).unwrap();
        player.set_playing(false);
        if resume {
            player.set_audio_preroll_suspended(true);
        }
        player.set_normalize_gain_for_stream(1, 1.0);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (_, rx) = mpsc::channel();
        app.playback_preparation = Some(PlaybackPreparation {
            owner_context_id: app.projected_viewer_context_id(),
            fs_idx: idx,
            file_path: player.path().clone(),
            stream_index: 1,
            resume_owed: resume,
            step: PreparationStep::Normalize(NormalizeScan {
                cancel: cancel.clone(),
                progress: Default::default(),
                rx,
                target_lufs_milli: -14_000,
                provisional_result: None,
                _join: None,
            }),
        });
        cancel
    }

    #[test]
    fn stem_1406_prep_norm_terminal_reason_matrix_with_part_enabled() {
        use crate::app::playback_preparation::{
            take_preparation_resume_calls, test_provisional_result,
        };
        use crate::video::normalize_types::NormalizeMeasurement;
        for resume in [false, true] {
            for reason in [
                Finish::Done(NormalizeMeasurement::without_range(
                    test_provisional_result(),
                )),
                Finish::Failed("fixture"),
                Finish::Cancelled,
                Finish::StemDisabled,
                Finish::NormalizeDisabled,
                Finish::StemModeChanged,
                Finish::TrackChanged,
                Finish::SupersededByOtherContext,
                Finish::SupersededInSameContext,
                Finish::RemoteStarted,
                Finish::DiscardPlayer,
            ] {
                let (mut app, idx) = fixture();
                app.audio_normalize_db = None;
                enable(&mut app);
                app.settings.audio_normalize_enabled = !matches!(reason, Finish::NormalizeDisabled);
                let cancel = install_norm_job(&mut app, idx, resume);
                let player = app.fs_video_player(idx).unwrap();
                player
                    .stem_table()
                    .set(1, Source::Original(Reason::LongerThanTenMinutes));
                let serial = player.current_seek_serial();
                let continuing = matches!(reason, Finish::StemDisabled | Finish::StemModeChanged);
                let discarded = matches!(reason, Finish::DiscardPlayer);
                let returned =
                    resume && !continuing && !discarded && !matches!(reason, Finish::RemoteStarted);
                take_preparation_resume_calls();
                app.finish_preparation(reason.clone());
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(app.playback_preparation.is_some(), continuing, "{reason:?}");
                assert_eq!(
                    cancel.load(std::sync::atomic::Ordering::Acquire),
                    !continuing
                );
                assert_eq!(take_preparation_resume_calls(), usize::from(returned));
                assert_eq!(player.current_seek_serial(), serial);
                assert_eq!(player.intent_playing(), returned);
                assert_eq!(
                    player.audio_preroll_suspended(),
                    resume && (continuing || discarded)
                );
                let expected_gain = if matches!(reason, Finish::Done(_)) {
                    10.0_f64.powf(test_provisional_result().gain_db as f64 / 20.0)
                } else {
                    1.0
                };
                assert!(
                    (player.normalize_gain_for_stream(1).unwrap() - expected_gain).abs() < 1e-6
                );
                let expected = Reason::LongerThanTenMinutes;
                assert!(
                    matches!(player.stem_table().get(1), Source::Original(value) if value == expected)
                );
            }
        }
    }

    #[test]
    fn stem_1406_prep_norm_cancel_and_yield_preserve_ready_and_pending_lookup() {
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for (finish, miss) in [
            (Finish::Cancelled, Reason::Cancelled),
            (Finish::SupersededByOtherContext, Reason::Yielded),
        ] {
            for initial in 0..4 {
                for hit in [false, true] {
                    let (mut app, idx) = fixture();
                    enable(&mut app);
                    app.settings.audio_normalize_enabled = true;
                    install_norm_job(&mut app, idx, true);
                    let player = app.fs_video_player(idx).unwrap();
                    player.stem_table().set(
                        1,
                        match initial {
                            0 => Source::Ready(data.clone()),
                            1 | 2 => Source::Lookup(None),
                            _ => Source::Original(Reason::Unprepared),
                        },
                    );
                    if initial == 2 {
                        app.start_stem_lookup(idx);
                    }
                    let request_before = app
                        .stem_control
                        .lookups
                        .first()
                        .map(|lookup| lookup.request);
                    app.finish_preparation(finish.clone());
                    let player = app.fs_video_player(idx).unwrap();
                    match initial {
                        0 => assert!(
                            matches!(player.stem_table().get(1), Source::Ready(current) if Arc::ptr_eq(&current, &data))
                        ),
                        1 | 2 => {
                            assert_eq!(app.stem_control.lookups.len(), 1);
                            let lookup = &mut app.stem_control.lookups[0];
                            assert_eq!(lookup.miss, Some(miss));
                            if let Some(request) = request_before {
                                assert_eq!(lookup.request, request);
                            }
                            let (tx, rx) = mpsc::channel();
                            tx.send(hit.then(|| data.clone())).unwrap();
                            lookup.phase = LookupPhase::Data(rx);
                            app.poll_stem_lookups();
                            let player = app.fs_video_player(idx).unwrap();
                            if hit {
                                assert!(
                                    matches!(player.stem_table().get(1), Source::Ready(current) if Arc::ptr_eq(&current, &data))
                                );
                            } else {
                                assert!(
                                    matches!(player.stem_table().get(1), Source::Original(value) if value == miss)
                                );
                            }
                        }
                        _ => assert!(
                            matches!(player.stem_table().get(1), Source::Original(value) if value == miss)
                        ),
                    }
                }
            }
        }
    }

    #[test]
    fn stem_1406_prep_one_poll_consumes_all_available_lookup_phases() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        fake_model(&mut app);
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        let Finish::StemDone(key, _) = successful_result(data.clone()) else {
            unreachable!()
        };
        let (key_tx, key_rx) = mpsc::channel();
        key_tx.send(Some(key)).unwrap();
        let (data_tx, data_rx) = mpsc::channel();
        data_tx.send(Some(data.clone())).unwrap();
        app.stem_control.key_reply_for_test = Some(key_rx);
        app.stem_control.data_reply_for_test = Some(data_rx);
        app.start_stem_lookup(idx);
        app.stem_note_lookup_miss(idx, 1, Reason::LongerThanTenMinutes);
        app.stem_note_lookup_miss(idx, 1, Reason::Cancelled);
        app.rearm_stem_lookups_after_transfer();
        assert_eq!(app.stem_control.lookups[0].miss, Some(Reason::Cancelled));
        app.poll_stem_lookups();
        assert!(app.stem_control.lookups.is_empty());
        assert!(
            matches!(app.fs_video_player(idx).unwrap().stem_table().get(1), Source::Ready(current) if Arc::ptr_eq(&current, &data))
        );
        assert_eq!(
            miss_reason(7201.0, Some(Reason::Cancelled)),
            Reason::Unavailable
        );
    }

    #[test]
    fn stem_1406_prep_remote_never_starts_app_lookup() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        let path = app.fs_video_player(idx).unwrap().path().clone();
        let player =
            VideoPlayer::stem_remote_disconnected_for_test(path, app.stem_control.levels.clone());
        assert!(!player.uses_stem_levels(&app.stem_control.levels));
        player.stem_table().set(1, Source::Lookup(None));
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        app.start_stem_lookup(idx);
        assert!(app.stem_control.lookups.is_empty());
        assert!(matches!(
            app.fs_video_player(idx).unwrap().stem_table().get(1),
            Source::Lookup(None)
        ));
    }

    #[test]
    fn stem_1406_prep_hidden_lookup_and_job_keep_tray_updates() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        app.window_visible = false;
        assert!(!app.fs_video_player(idx).unwrap().intent_playing());
        app.start_stem_lookup(idx);
        assert!(app.tray_resident_media_updates_needed());
        install_job(&mut app, idx, true);
        app.poll_stem_lookups();
        assert!(app.stem_control.lookups.is_empty());
        assert!(app.tray_resident_media_updates_needed());
        app.finish_preparation(Finish::DiscardPlayer);
        assert!(!app.tray_resident_media_updates_needed());
    }

    #[test]
    fn stem_1406_prep_pending_and_dsp_seek_survive_stem_terminal_paths() {
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for dsp in [false, true] {
            for pause in [false, true] {
                for finish in [
                    successful_result(data.clone()),
                    Finish::Cancelled,
                    Finish::SupersededByOtherContext,
                    Finish::StemFailed(Reason::Failed),
                    Finish::StemDisabled,
                    Finish::StemModeChanged,
                ] {
                    let (mut app, idx) = fixture();
                    enable(&mut app);
                    fake_model(&mut app);
                    let player = app.fs_video_player(idx).unwrap();
                    player
                        .stem_table()
                        .set(1, Source::Original(Reason::Unprepared));
                    player.stage_stem_pending_seek_for_test(10.0, dsp);
                    assert!(app.start_stem_preparation(idx, 1, None));
                    let preparation = app.playback_preparation.as_ref().unwrap();
                    let PreparationStep::Stem(job) = &preparation.step else {
                        unreachable!()
                    };
                    assert_eq!(job.position.0, 10.0);
                    assert!(preparation.resume_owed);
                    let serial = job.position.1;
                    if pause {
                        app.relinquish_preparation_resume(idx);
                        app.fs_video_player(idx).unwrap().set_playing(false);
                    }
                    let reseek = matches!(finish, Finish::StemDone(..) | Finish::StemModeChanged);
                    match finish {
                        Finish::StemDisabled | Finish::StemModeChanged => {
                            let mut config = app.stem_control.configuration.clone();
                            if matches!(finish, Finish::StemDisabled) {
                                config.enabled = false;
                            } else {
                                config.mode = StemMode::Four;
                            }
                            app.change_stem_configuration(config);
                        }
                        _ => app.finish_preparation(finish),
                    }
                    let player = app.fs_video_player(idx).unwrap();
                    assert_eq!(player.position_secs(), 10.0, "dsp={dsp} pause={pause}");
                    assert_eq!(player.intent_playing(), !pause);
                    assert_eq!(player.current_seek_serial(), serial + u64::from(reseek));
                    assert!(!player.audio_preroll_suspended());
                    assert!(app.playback_preparation.is_none());
                }
            }
        }
    }

    #[test]
    fn stem_1406_prep_norm_terminal_advances_to_stem_with_the_same_debt() {
        use crate::app::playback_preparation::{
            take_preparation_resume_calls, test_provisional_result,
        };
        use crate::video::normalize_types::NormalizeMeasurement;
        for resume in [false, true] {
            for reason in [
                Finish::Done(NormalizeMeasurement::without_range(
                    test_provisional_result(),
                )),
                Finish::Failed("fixture"),
                Finish::NormalizeDisabled,
            ] {
                let (mut app, idx) = fixture();
                app.audio_normalize_db = None;
                enable(&mut app);
                app.settings.audio_normalize_enabled = !matches!(reason, Finish::NormalizeDisabled);
                fake_model(&mut app);
                let cancel = install_norm_job(&mut app, idx, resume);
                let player = app.fs_video_player(idx).unwrap();
                player
                    .stem_table()
                    .set(1, Source::Original(Reason::Unprepared));
                take_preparation_resume_calls();
                app.finish_preparation(reason.clone());
                assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
                assert_eq!(take_preparation_resume_calls(), 0);
                assert_eq!(app.stem_control.worker.is_started_for_test(), resume);
                let expected_gain = if matches!(reason, Finish::Done(_)) {
                    10.0_f64.powf(test_provisional_result().gain_db as f64 / 20.0)
                } else {
                    1.0
                };
                let player = app.fs_video_player(idx).unwrap();
                assert!(
                    (player.normalize_gain_for_stream(1).unwrap() - expected_gain).abs() < 1e-6
                );
                if resume {
                    let preparation = app.playback_preparation.as_ref().unwrap();
                    assert!(preparation.resume_owed);
                    assert!(matches!(preparation.step, PreparationStep::Stem(_)));
                    assert!(player.audio_preroll_suspended());
                    assert!(!player.intent_playing());
                    app.finish_preparation(Finish::StemFailed(Reason::Failed));
                    assert_eq!(take_preparation_resume_calls(), 1);
                    let player = app.fs_video_player(idx).unwrap();
                    assert!(player.intent_playing());
                    assert!(!player.audio_preroll_suspended());
                    assert!(
                        (player.normalize_gain_for_stream(1).unwrap() - expected_gain).abs() < 1e-6
                    );
                } else {
                    assert!(app.playback_preparation.is_none());
                    assert!(!player.intent_playing());
                }
            }
        }
    }

    #[test]
    fn stem_1406_prep_provisional_and_part_reply_in_either_order() {
        use crate::app::playback_preparation::{
            take_preparation_resume_calls, test_provisional_result,
        };
        use crate::video::normalize_types::NormalizeMeasurement;
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for part_first in [false, true] {
            for hit in [false, true] {
                let (mut app, idx) = fixture();
                app.audio_normalize_db = None;
                enable(&mut app);
                app.settings.audio_normalize_enabled = true;
                app.start_stem_lookup(idx);
                let cancel = install_norm_job(&mut app, idx, true);
                let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
                if part_first {
                    let (tx, rx) = mpsc::channel();
                    tx.send(hit.then(|| data.clone())).unwrap();
                    app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
                    app.poll_stem_lookups();
                }
                take_preparation_resume_calls();
                app.finish_preparation(Finish::Provisional(test_provisional_result()));
                assert_eq!(take_preparation_resume_calls(), 1);
                assert!(!cancel.load(std::sync::atomic::Ordering::Acquire));
                assert!(!app.playback_preparation.as_ref().unwrap().resume_owed);
                app.finish_preparation(Finish::Done(NormalizeMeasurement::without_range(
                    test_provisional_result(),
                )));
                assert_eq!(take_preparation_resume_calls(), 0);
                if !part_first {
                    let (tx, rx) = mpsc::channel();
                    tx.send(hit.then(|| data.clone())).unwrap();
                    app.stem_control.lookups[0].phase = LookupPhase::Data(rx);
                    app.poll_stem_lookups();
                }
                let player = app.fs_video_player(idx).unwrap();
                if hit {
                    assert!(
                        matches!(player.stem_table().get(1), Source::Ready(current) if Arc::ptr_eq(&current, &data))
                    );
                } else {
                    assert!(matches!(
                        player.stem_table().get(1),
                        Source::Original(Reason::LongerThanTenMinutes)
                    ));
                }
                assert!(player.intent_playing());
                assert_eq!(player.current_seek_serial(), serial);
                assert!(app.playback_preparation.is_none());
                assert!(!app.stem_control.worker.is_started_for_test());
            }
        }
    }

    #[test]
    fn stem_1406_prep_stem_terminal_reason_matrix() {
        let data = crate::stem::test_support::data(StemMode::Vocals, 1001, 0.0);
        for resume in [false, true] {
            for reason in [
                Finish::Cancelled,
                Finish::StemFailed(Reason::Failed),
                Finish::StemDisabled,
                Finish::StemModeChanged,
                Finish::TrackChanged,
                Finish::SupersededByOtherContext,
                Finish::SupersededInSameContext,
                Finish::RemoteStarted,
                Finish::DiscardPlayer,
                successful_result(data.clone()),
            ] {
                let (mut app, idx) = fixture();
                enable(&mut app);
                let cancel = install_job(&mut app, idx, resume);
                let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
                let discard = matches!(reason, Finish::DiscardPlayer);
                let reseek = matches!(reason, Finish::StemModeChanged | Finish::StemDone(..));
                let return_play =
                    resume && !matches!(reason, Finish::RemoteStarted | Finish::DiscardPlayer);
                super::super::playback_preparation::take_preparation_resume_calls();
                app.finish_preparation(reason.clone());
                assert_eq!(
                    super::super::playback_preparation::take_preparation_resume_calls(),
                    usize::from(return_play)
                );
                assert!(app.playback_preparation.is_none(), "{reason:?}");
                assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(player.audio_preroll_suspended(), discard);
                assert_eq!(player.intent_playing(), return_play);
                assert_eq!(
                    player.current_seek_serial(),
                    if reseek { serial + 1 } else { serial }
                );
                if reseek {
                    assert_eq!(player.position_secs(), 8.0);
                }
                match reason {
                    Finish::StemDone(..) => {
                        assert!(matches!(player.stem_table().get(1), Source::Ready(_)))
                    }
                    Finish::StemModeChanged => {
                        assert!(matches!(player.stem_table().get(1), Source::Lookup(_)))
                    }
                    Finish::Cancelled => assert!(matches!(
                        player.stem_table().get(1),
                        Source::Original(Reason::Cancelled)
                    )),
                    Finish::StemFailed(Reason::Failed) => assert!(matches!(
                        player.stem_table().get(1),
                        Source::Original(Reason::Failed)
                    )),
                    Finish::SupersededByOtherContext if resume => assert!(matches!(
                        player.stem_table().get(1),
                        Source::Original(Reason::Yielded)
                    )),
                    _ => assert!(matches!(
                        player.stem_table().get(1),
                        Source::Original(Reason::Unprepared)
                    )),
                }
            }
        }
    }

    #[test]
    fn stem_1406_prep_norm_off_during_stem_does_not_return_playback() {
        let (mut app, idx) = fixture();
        enable(&mut app);
        let cancel = install_job(&mut app, idx, true);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        app.finish_preparation(Finish::NormalizeDisabled);
        assert!(app.playback_preparation.as_ref().unwrap().resume_owed);
        assert!(!cancel.load(std::sync::atomic::Ordering::Acquire));
        let player = app.fs_video_player(idx).unwrap();
        assert!(!player.intent_playing());
        assert!(player.audio_preroll_suspended());
        assert_eq!(player.current_seek_serial(), serial);
    }

    #[test]
    fn stem_1406_prep_egui_video_fx_is_blocked_during_both_steps() {
        for stem in [false, true] {
            let (mut app, idx) = fixture();
            if stem {
                enable(&mut app);
                install_job(&mut app, idx, true);
            } else {
                install_norm_job(&mut app, idx, true);
            }
            let before = app.audio_effects_bypassed();
            let result = app.execute_video_key_action(
                &egui::Context::default(),
                idx,
                crate::keymap::KeyAction::VideoAudioEffectsToggle,
                crate::app::VideoKeyActionSurface::EguiVideo,
            );
            assert!(matches!(
                result,
                crate::app::native_video::VideoKeyActionResult::Rejected
            ));
            assert_eq!(app.audio_effects_bypassed(), before);
        }
    }

    #[test]
    fn stem_1406_prep_user_pause_relinquishes_stem_resume_for_every_terminal_path() {
        for reason in [
            Finish::Cancelled,
            Finish::StemFailed(Reason::Failed),
            Finish::StemDisabled,
            Finish::StemModeChanged,
            Finish::SupersededByOtherContext,
        ] {
            let (mut app, idx) = fixture();
            enable(&mut app);
            install_job(&mut app, idx, true);
            app.relinquish_preparation_resume(idx);
            app.finish_preparation(reason);
            let player = app.fs_video_player(idx).unwrap();
            assert!(!player.intent_playing());
            assert_eq!(player.position_secs(), 8.0);
            assert!(!player.audio_preroll_suspended());
        }
    }
}
