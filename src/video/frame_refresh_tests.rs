use super::*;

#[derive(Default)]
struct FakePresenter {
    fence: u64,
    completed: Option<u64>,
    presents: Vec<(f64, u64)>,
    display_color_updates: Vec<Option<NativeDisplayColorSnapshot>>,
    presented_display_colors: Vec<Option<NativeDisplayColorSnapshot>>,
    resize_due: bool,
    fail_present: bool,
    fail_display_color: bool,
    anime4k_updates: usize,
    display_mirror: bool,
    user_rotation: crate::rotation_db::Rotation,
    presented_orientations: Vec<display_metadata::VideoOrientation>,
    applied_orientation: display_metadata::VideoOrientation,
    orientation_commits: Vec<display_metadata::VideoOrientation>,
    canvas: [u8; 3],
    pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
    geometry: Option<(u32, u32, display_metadata::VideoOrientation)>,
    layout_commands: Vec<&'static str>,
    layout_prepared: usize,
    prepared: Option<VideoScaleRequestIdentity>,
    prepared_presents: usize,
    strip_policies: Vec<seek_strip::SeekStripMaterialState>,
}

impl FakePresenter {
    fn apply_current_frame_orientation(&mut self, current_frame: Option<&VideoFrame>) {
        if let Some(frame) = current_frame {
            let orientation = display_metadata::effective_display_orientation(
                frame.orientation,
                display_metadata::user_rotation_orientation(self.user_rotation),
                self.display_mirror,
                self.pose.is_some(),
            );
            if orientation != self.applied_orientation {
                self.orientation_commits.push(orientation);
                self.applied_orientation = orientation;
            }
        }
    }

    fn outcome(
        &mut self,
        frame: &VideoFrame,
    ) -> Result<native_presenter::NativePresentOutcome, String> {
        if self.fail_present {
            return Err("injected present failure".to_string());
        }
        self.fence += 1;
        self.presents.push((frame.pts_secs, self.fence));
        self.presented_orientations
            .push(display_metadata::effective_display_orientation(
                frame.orientation,
                display_metadata::user_rotation_orientation(self.user_rotation),
                self.display_mirror,
                self.pose.is_some(),
            ));
        self.presented_display_colors
            .push(self.display_color_updates.last().cloned().flatten());
        self.applied_orientation = *self.presented_orientations.last().unwrap();
        Ok(native_presenter::NativePresentOutcome {
            path: "fake",
            shared_handle: 0,
            shared_cache_hit: false,
            shared_texture_gen: 0,
            fence_value: 0,
            copy_fence_value: self.fence,
            surface_width: 0,
            surface_height: 0,
            geometry_changed: false,
            surface_swapped: false,
            commit_sync_ms: 0.0,
            wait_ms: 0.0,
            wait_timed_out: false,
            fence_wait_ms: 0.0,
            open_shared_ms: 0.0,
            keyed_mutex_ms: 0.0,
            keyed_mutex_cast_ms: 0.0,
            keyed_mutex_acquire_ms: 0.0,
            copy_call_ms: 0.0,
            copy_ms: 0.0,
            present_waitable_ms: 0.0,
            present_call_ms: 0.0,
            present_ms: 0.0,
        })
    }
}

impl NativeDisplayColorCommandPresenter for FakePresenter {
    fn update_display_color(
        &mut self,
        snapshot: Option<NativeDisplayColorSnapshot>,
    ) -> Result<(), String> {
        self.display_color_updates.push(snapshot);
        if self.fail_display_color {
            return Err("injected display color failure".to_string());
        }
        Ok(())
    }

    fn present_display_color_frame(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
    ) -> Result<u64, String> {
        NativeFrameRefreshPresenter::present(self, frame, sync_interval)
            .map(|outcome| outcome.copy_fence_value)
    }

    fn display_color_completed_copy_fence(&self) -> Option<u64> {
        NativeFrameRefreshPresenter::copy_fence_completed_value(self)
    }
}

impl NativeFrameRefreshPresenter for FakePresenter {
    fn video_scale_shortcut_label(&self) -> Option<String> {
        crate::keymap::Keymap::default()
            .ui_chord_label(crate::keymap::KeyAction::VideoScaleFilterNext)
    }
    fn present(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
    ) -> Result<native_presenter::NativePresentOutcome, String> {
        assert_eq!(sync_interval, 1);
        self.outcome(frame)
    }
    fn copy_fence_completed_value(&self) -> Option<u64> {
        self.completed
    }
    fn take_settled_resize_refresh_due(&mut self, _now: std::time::Instant) -> bool {
        std::mem::take(&mut self.resize_due)
    }
    fn set_video_grade(
        &mut self,
        _grade: crate::creative_lut::VideoGradeSnapshot,
    ) -> Result<(), String> {
        Ok(())
    }
    fn set_panorama_pose(
        &mut self,
        panorama_pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
        current_frame: Option<&VideoFrame>,
    ) -> Result<(), String> {
        self.pose = panorama_pose;
        self.apply_current_frame_orientation(current_frame);
        Ok(())
    }
    fn set_video_zoom_state(
        &mut self,
        _state: Option<zoom_view::VideoZoomState>,
    ) -> Result<(), String> {
        Ok(())
    }
    fn set_video_display_mirror(
        &mut self,
        mirror_x: bool,
        current_frame: Option<&VideoFrame>,
    ) -> Result<bool, String> {
        let before = display_metadata::effective_display_orientation(
            display_metadata::VideoOrientation::IDENTITY,
            display_metadata::user_rotation_orientation(self.user_rotation),
            self.display_mirror,
            self.pose.is_some(),
        );
        self.display_mirror = mirror_x;
        let after = display_metadata::effective_display_orientation(
            display_metadata::VideoOrientation::IDENTITY,
            display_metadata::user_rotation_orientation(self.user_rotation),
            self.display_mirror,
            self.pose.is_some(),
        );
        self.apply_current_frame_orientation(current_frame);
        Ok(before != after)
    }
    fn adopt_video_source_rotation(&mut self, rotation: crate::rotation_db::Rotation) {
        self.user_rotation = rotation;
    }
    fn set_video_source_rotation(
        &mut self,
        rotation: crate::rotation_db::Rotation,
        current_frame: Option<&VideoFrame>,
    ) -> Result<bool, String> {
        let before = display_metadata::effective_display_orientation(
            display_metadata::VideoOrientation::IDENTITY,
            display_metadata::user_rotation_orientation(self.user_rotation),
            self.display_mirror,
            self.pose.is_some(),
        );
        self.user_rotation = rotation;
        let after = display_metadata::effective_display_orientation(
            display_metadata::VideoOrientation::IDENTITY,
            display_metadata::user_rotation_orientation(self.user_rotation),
            self.display_mirror,
            self.pose.is_some(),
        );
        self.apply_current_frame_orientation(current_frame);
        Ok(before != after)
    }
    fn set_video_canvas_color(&mut self, color: [u8; 3]) -> Result<bool, String> {
        let changed = self.canvas != color;
        self.canvas = color;
        Ok(changed)
    }
    fn discard_prepared_video_scale_settings(&mut self) {
        self.prepared = None;
    }
    fn prepare_video_scale_settings(
        &mut self,
        _frame: &VideoFrame,
        identity: VideoScaleRequestIdentity,
        _filter: crate::settings::VideoScaleFilter,
        _smoothing_percent: u32,
        _anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    ) -> Result<(), String> {
        self.prepared = Some(identity);
        Ok(())
    }
    fn present_prepared_video_scale_settings(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
        identity: VideoScaleRequestIdentity,
        _filter: crate::settings::VideoScaleFilter,
        _smoothing_percent: u32,
        _anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    ) -> Result<
        native_presenter::NativePresentOutcome,
        native_presenter::VideoScalePreparedPresentError,
    > {
        assert_eq!(self.prepared.take(), Some(identity));
        self.prepared_presents += 1;
        self.present(frame, sync_interval)
            .map_err(native_presenter::VideoScalePreparedPresentError::Present)
    }
    fn video_scale_fallback_notice(&self) -> Option<VideoScaleFallbackNotice> {
        None
    }
    fn show_overlay_toast(
        &mut self,
        _text: String,
        _centered: bool,
        _kind: crate::feedback::FeedbackKind,
        _linger: Option<crate::feedback::ResolvedFeedbackTiming>,
    ) {
    }
}

impl NativeFrameVisualCommandPresenter for FakePresenter {
    fn set_overlay_metadata(&mut self, _metadata: Option<native_presenter::NativeOverlayMetadata>) {
        self.layout_commands.push("metadata");
    }
    fn set_overlay_vst3_panel(&mut self, _panel: Option<native_presenter::NativeOverlayVst3Panel>) {
        self.layout_commands.push("vst3_panel");
    }
    fn set_overlay_tile_overlay(
        &mut self,
        _overlay: Option<native_presenter::NativeOverlayTileOverlay>,
    ) {
        self.layout_commands.push("tile_overlay");
    }
    fn prepare_initial_visual_layout(&mut self) -> Result<(), String> {
        self.layout_prepared += 1;
        Ok(())
    }
    fn set_video_geometry(
        &mut self,
        num: u32,
        den: u32,
        orientation: display_metadata::VideoOrientation,
    ) -> Result<(), String> {
        self.geometry = Some((num, den, orientation));
        Ok(())
    }
    fn set_video_compact(&mut self, _compact: bool) -> Result<(), String> {
        Ok(())
    }
    fn set_overlay_chrome_snapshot(
        &mut self,
        _snapshot: NativeChromeSnapshot,
    ) -> Result<(), String> {
        Ok(())
    }
    fn set_overlay_seek_strip(
        &mut self,
        _strip: Option<native_presenter::NativeOverlaySeekStrip>,
        availability: seek_strip::SeekStripMaterialState,
    ) -> Result<bool, String> {
        self.strip_policies.push(availability);
        Ok(false)
    }
    fn set_overlay_video_anime4k_state(
        &mut self,
        _budget: anime4k_policy::VideoAnime4kBudgetPreset,
        _status: native_presenter::NativeVideoAnime4kStatus,
    ) {
        self.anime4k_updates += 1;
    }
}

fn frame(pts_secs: f64) -> VideoFrame {
    VideoFrame {
        width: 1,
        height: 1,
        data: VideoFrameData::Cpu(vec![0; 4]),
        sar_num: 1,
        sar_den: 1,
        pts_secs,
        seek_serial: 0,
        orientation: display_metadata::VideoOrientation::IDENTITY,
    }
}

struct Harness {
    presenter: FakePresenter,
    source: PresenterSourceState,
    output: NativeFrameOutputContext,
    event_tx: NativeOutputEventSender,
    event_rx: NativeOutputEventReceiver,
    engine_rx: crossbeam_channel::Receiver<EngineEvent>,
    grade: crate::creative_lut::VideoGradeSnapshot,
    pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
    zoom: Option<zoom_view::VideoZoomState>,
    display_mirror: bool,
    canvas: [u8; 3],
    display_color: Option<NativeDisplayColorSnapshot>,
    scale_due: bool,
    filter: crate::settings::VideoScaleFilter,
    smoothing: u32,
    variant: Option<anime4k_policy::VideoAnime4kVariant>,
}

impl Harness {
    fn new() -> Self {
        let wake = Arc::new(VideoUiWake::default());
        let (engine_tx, engine_rx) = crossbeam_channel::bounded(8);
        let (_video_tx, video_rx) = crossbeam_channel::bounded(8);
        let (event_tx, event_rx) = native_output_event_bus(
            8,
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
            wake.clone(),
        );
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.set_paused_position(5.0);
        let source = PresenterSourceState::new(SwitchSourcePayload {
            video_rx,
            clock,
            user_seek_coalesce: Arc::new(Mutex::new(UserSeekCoalesceState::default())),
            engine_event_tx: EngineEventSender::new(engine_tx, wake),
            displayed_frame_seq: Arc::new(AtomicU64::new(0)),
            last_displayed_pts_bits: Arc::new(AtomicU64::new(5.0_f64.to_bits())),
            frame_step_active: Arc::new(AtomicBool::new(false)),
            duration_secs_bits: Arc::new(AtomicU64::new(60.0_f64.to_bits())),
            dynamic: Arc::new(decoder::VideoDynamicState::default()),
            audio_diagnostics: Arc::new(audio_diagnostics::AudioDiagnostics::new(
                std::time::Instant::now(),
            )),
            source_epoch: 11,
            user_rotation: crate::rotation_db::Rotation::None,
            fallback_file_name: String::new(),
            show_preparing_overlay: false,
        });
        let mut output = NativeFrameOutputContext::new();
        output.commit_presented(frame(4.0), 7);
        output.commit_presented(frame(5.0), 9);
        Self {
            presenter: FakePresenter {
                fence: 9,
                completed: Some(7),
                ..Default::default()
            },
            source,
            output,
            event_tx,
            event_rx,
            engine_rx,
            grade: Default::default(),
            pose: None,
            zoom: None,
            display_mirror: false,
            canvas: [0; 3],
            display_color: None,
            scale_due: false,
            filter: crate::settings::VideoScaleFilter::Sharp,
            smoothing: 0,
            variant: None,
        }
    }

    fn visibility(&mut self, visible: bool) {
        let _ = handle_native_frame_visibility_command(
            &NativeVideoOutputCommand::SetWindowVisible { visible },
            &mut self.presenter,
            &mut self.source,
            &mut self.output,
            1,
            &self.event_tx,
            &mut self.filter,
            &mut self.smoothing,
            &mut self.variant,
        );
    }

    fn rotation_payload(
        &self,
        source_epoch: u64,
        user_rotation: crate::rotation_db::Rotation,
    ) -> SwitchSourcePayload {
        SwitchSourcePayload {
            video_rx: self.source.video_rx.clone(),
            clock: Arc::clone(&self.source.clock),
            user_seek_coalesce: Arc::clone(&self.source.user_seek_coalesce),
            engine_event_tx: self.source.engine_event_tx.clone(),
            displayed_frame_seq: Arc::clone(&self.source.displayed_frame_seq),
            last_displayed_pts_bits: Arc::clone(&self.source.last_displayed_pts_bits),
            frame_step_active: Arc::clone(&self.source.frame_step_active),
            duration_secs_bits: Arc::clone(&self.source.duration_secs_bits),
            audio_diagnostics: Arc::clone(&self.source.audio_diagnostics),
            dynamic: Arc::new(decoder::VideoDynamicState::default()),
            source_epoch,
            user_rotation,
            fallback_file_name: "rotation-test.mp4".into(),
            show_preparing_overlay: false,
        }
    }

    fn visual_state(&mut self, command: NativeVideoOutputCommand) {
        let mut geometry = self.presenter.geometry;
        let mut chrome = NativeChromePolicy::default();
        let mut compact = None;
        let mut status = native_presenter::NativeVideoAnime4kStatus::Waiting;
        let mut strip = None;
        let mut availability = seek_strip::SeekStripMaterialState::default();
        handle_native_frame_visual_state_command(
            command,
            &mut self.presenter,
            &mut self.source,
            &mut self.output,
            1,
            &mut NativeFrameVisualCommandState {
                grade: &mut self.grade,
                pose: &mut self.pose,
                zoom: &mut self.zoom,
                display_mirror: &mut self.display_mirror,
                canvas: &mut self.canvas,
                display_color: &mut self.display_color,
                geometry: &mut geometry,
                chrome: &mut chrome,
                compact: &mut compact,
                anime4k_status: &mut status,
                strip: &mut strip,
                strip_availability: &mut availability,
                scale_due: &mut self.scale_due,
            },
            &Mutex::new(None),
            &self.event_tx,
        );
    }

    fn visual(&mut self, command: NativeVideoOutputCommand) {
        handle_native_frame_visual_command(
            command,
            &mut self.presenter,
            &mut self.source,
            &mut self.output,
            1,
            &mut self.grade,
            &mut self.pose,
            &mut self.zoom,
            &mut self.display_mirror,
            &mut self.canvas,
            &mut self.scale_due,
        );
    }

    fn display_color(&mut self, snapshot: Option<NativeDisplayColorSnapshot>) {
        let result = handle_native_display_color_command(
            NativeVideoOutputCommand::SetDisplayColorTransform { snapshot },
            &mut self.display_color,
            &mut self.presenter,
            &mut self.output,
            1,
        );
        assert_eq!(result, Ok(true));
    }

    fn assert_visible_fence(&self, fence: u64) {
        match &self.output.presentation {
            FramePresentationState::Visible {
                frame,
                fence: actual,
            } => {
                assert_eq!(*actual, fence);
                assert_eq!(frame.pts_secs, 5.0);
            }
            _ => panic!("successful present must own a visible frame"),
        }
    }

    fn request_scale(&mut self) {
        let request = VideoScaleSettingsRequest {
            identity: VideoScaleRequestIdentity {
                source_epoch: 11,
                revision: 3,
            },
            filter: crate::settings::VideoScaleFilter::Sharp,
            smoothing_percent: 25,
            anime4k_variant: None,
            origin: VideoScaleChangeOrigin::Panel,
        };
        let accepted =
            handle_video_scale_request_command(&mut self.presenter, &mut self.source, request);
        assert!(accepted);
    }

    fn apply_scale(&mut self, keep_hidden: bool) {
        let _ = apply_desired_video_scale_to_held_frame(
            &mut self.presenter,
            &mut self.source,
            &mut self.output,
            1,
            &self.event_tx,
            &mut self.filter,
            &mut self.smoothing,
            &mut self.variant,
            keep_hidden,
        );
    }
}

fn cvd_snapshot(kind: crate::cvd_sim::CvdSimKind, severity: u8) -> NativeDisplayColorSnapshot {
    NativeDisplayColorSnapshot {
        transform: crate::cvd_sim::transform(kind, severity),
        label: crate::cvd_sim::label(kind, severity),
    }
}

#[test]
fn native_cvd_frame_refresh_paused_hide_show_then_change_updates_fence() {
    let mut h = Harness::new();
    assert!(!h.source.clock.is_playing());
    h.visibility(false);
    assert!(h.output.is_hidden());
    assert!(h.presenter.presents.is_empty());
    h.source
        .last_displayed_pts_bits
        .store(3.0_f64.to_bits(), Ordering::Release);
    h.visibility(true);
    h.assert_visible_fence(10);
    assert_eq!(h.presenter.presents, [(5.0, 10)]);
    assert_eq!(h.output.retire_len(), 0);
    assert_eq!(
        f64::from_bits(h.source.last_displayed_pts_bits.load(Ordering::Acquire)),
        5.0
    );

    let selected = cvd_snapshot(crate::cvd_sim::CvdSimKind::Deutan, 100);
    h.display_color(Some(selected.clone()));
    h.assert_visible_fence(11);
    assert_eq!(h.presenter.presents, [(5.0, 10), (5.0, 11)]);
    assert_eq!(h.display_color, Some(selected.clone()));
    assert_eq!(h.presenter.display_color_updates, [Some(selected.clone())]);
    assert_eq!(
        h.presenter.presented_display_colors,
        [None, Some(selected.clone())]
    );
    h.visibility(true);
    h.display_color(Some(selected));
    h.assert_visible_fence(11);
    assert_eq!(
        h.presenter.presents.len(),
        2,
        "unchanged show/CVD stays idle"
    );
    assert!(!h.source.clock.is_playing());

    h.output.commit_presented(frame(6.0), 99);
    assert_eq!(
        h.output.present_retire.front().map(|(_, fence)| *fence),
        Some(11)
    );
    h.output.retire_completed(Some(10));
    assert_eq!(h.output.retire_len(), 1);
    h.output.retire_completed(Some(11));
    assert_eq!(h.output.retire_len(), 0);
}

#[test]
fn native_cvd_frame_refresh_hidden_changes_stay_idle_until_show() {
    let initial = cvd_snapshot(crate::cvd_sim::CvdSimKind::Deutan, 100);
    // The final hidden update may select another model/severity or turn CVD off.
    for latest in [
        Some(cvd_snapshot(crate::cvd_sim::CvdSimKind::Tritan, 40)),
        None,
    ] {
        let mut h = Harness::new();
        assert!(!h.source.clock.is_playing());
        h.visibility(false);
        h.display_color(Some(initial.clone()));
        h.display_color(latest.clone());
        h.display_color(latest.clone());
        assert!(h.output.is_hidden());
        assert!(h.presenter.presents.is_empty());
        assert!(h.presenter.presented_display_colors.is_empty());
        assert_eq!(h.presenter.fence, 9);
        assert_eq!(h.display_color, latest);
        assert_eq!(
            h.presenter.display_color_updates,
            [Some(initial.clone()), latest.clone(), latest.clone()]
        );
        assert_eq!(
            h.output.retire_len(),
            1,
            "hidden updates do not retire frames"
        );
        h.visibility(true);
        h.assert_visible_fence(10);
        assert_eq!(h.presenter.presents, [(5.0, 10)]);
        assert_eq!(h.presenter.presented_display_colors, [latest.clone()]);
        assert_eq!(h.output.retire_len(), 0);
        h.visibility(true);
        h.display_color(latest);
        h.assert_visible_fence(10);
        assert_eq!(
            h.presenter.presents.len(),
            1,
            "show uses the latest hidden snapshot exactly once"
        );
        assert!(!h.source.clock.is_playing());
    }
}

#[test]
fn native_frame_refresh_paused_hide_show_then_canvas_and_grade_represent() {
    let mut h = Harness::new();
    assert!(!h.source.clock.is_playing());
    h.visibility(false);
    h.source
        .last_displayed_pts_bits
        .store(3.0_f64.to_bits(), Ordering::Release);
    h.visibility(true);
    h.assert_visible_fence(10);
    assert_eq!(h.output.retire_len(), 0);
    assert_eq!(
        f64::from_bits(h.source.last_displayed_pts_bits.load(Ordering::Acquire)),
        5.0
    );

    h.visual(NativeVideoOutputCommand::SetVideoCanvasColor {
        color: [20, 30, 40],
    });
    h.assert_visible_fence(11);
    let mut grade = crate::creative_lut::VideoGradeSnapshot::default();
    grade.adjustments.brightness = 0.25;
    h.visual(NativeVideoOutputCommand::SetVideoGrade {
        grade: grade.clone(),
    });
    h.assert_visible_fence(12);
    assert_eq!(h.presenter.presents, [(5.0, 10), (5.0, 11), (5.0, 12)]);

    h.visibility(true);
    h.visual(NativeVideoOutputCommand::SetVideoCanvasColor {
        color: [20, 30, 40],
    });
    h.visual(NativeVideoOutputCommand::SetVideoGrade { grade });
    assert_eq!(
        h.presenter.presents.len(),
        3,
        "unchanged commands stay idle"
    );
    h.output.commit_presented(frame(6.0), 99);
    assert_eq!(
        h.output.present_retire.front().map(|(_, fence)| *fence),
        Some(12)
    );
    h.output.retire_completed(Some(11));
    assert_eq!(h.output.retire_len(), 1);
    h.output.retire_completed(Some(12));
    assert_eq!(h.output.retire_len(), 0);
}

#[test]
fn native_frame_refresh_hidden_visual_changes_stay_idle_until_show() {
    let mut h = Harness::new();
    h.visibility(false);
    h.visual(NativeVideoOutputCommand::SetVideoCanvasColor { color: [7, 8, 9] });
    let mut grade = crate::creative_lut::VideoGradeSnapshot::default();
    grade.adjustments.brightness = 0.5;
    h.visual(NativeVideoOutputCommand::SetVideoGrade { grade });
    assert!(h.output.is_hidden());
    assert!(h.presenter.presents.is_empty());
    h.visibility(true);
    h.assert_visible_fence(10);
    assert_eq!(h.presenter.presents.len(), 1);
}

#[test]
fn native_frame_refresh_resize_scale_zoom_panorama_update_presented_fence() {
    let mut h = Harness::new();
    h.presenter.resize_due = true;
    refresh_settled_resize_if_due(&mut h.presenter, &mut h.output, 1);
    h.assert_visible_fence(10);
    refresh_settled_resize_if_due(&mut h.presenter, &mut h.output, 1);
    assert_eq!(
        h.presenter.presents.len(),
        1,
        "settled resize is consumed once"
    );

    h.request_scale();
    h.apply_scale(false);
    h.assert_visible_fence(11);
    assert!(!h.source.video_scale_state.has_desired());
    assert_eq!(h.presenter.prepared_presents, 1);
    assert_eq!(h.smoothing, 25);
    assert!(h.event_rx.drain().iter().any(|event| matches!(
        event.event,
        NativeVideoOutputEvent::VideoScaleSettingsCommitted { .. }
    )));

    h.visual(NativeVideoOutputCommand::SetVideoZoomState {
        state: Some(zoom_view::VideoZoomState::default()),
    });
    h.assert_visible_fence(12);
    let pose = Some((
        crate::panorama::PanoPose::new(0.25, 0.0, 1.0, Default::default()),
        crate::panorama::PanoUvTransform::IDENTITY,
    ));
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: pose,
    });
    h.assert_visible_fence(13);
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: pose,
    });
    assert_eq!(h.presenter.presents.len(), 4);
    h.output.commit_presented(frame(6.0), 99);
    assert_eq!(
        h.output.present_retire.back().map(|(_, fence)| *fence),
        Some(13)
    );
}

#[test]
fn native_frame_refresh_show_with_desired_scale_presents_only_once() {
    let mut h = Harness::new();
    h.visibility(false);
    h.request_scale();
    h.visibility(true);
    h.assert_visible_fence(10);
    assert_eq!(h.presenter.prepared_presents, 1);
    assert_eq!(
        h.presenter.presents.len(),
        1,
        "scale success already made the held frame visible"
    );
}

#[test]
fn native_frame_refresh_hidden_scale_keeps_hidden_when_requested() {
    let mut h = Harness::new();
    h.visibility(false);
    h.request_scale();
    h.apply_scale(true);
    assert!(h.output.is_hidden());
    assert_eq!(h.presenter.prepared_presents, 1);
    h.visibility(true);
    h.assert_visible_fence(11);
}

#[test]
fn native_frame_refresh_failed_present_does_not_advance_fence_or_pts() {
    let mut h = Harness::new();
    h.presenter.fail_present = true;
    h.visual(NativeVideoOutputCommand::SetVideoCanvasColor { color: [1, 2, 3] });
    h.assert_visible_fence(9);
    h.presenter.resize_due = true;
    refresh_settled_resize_if_due(&mut h.presenter, &mut h.output, 1);
    h.assert_visible_fence(9);
    h.request_scale();
    h.apply_scale(false);
    h.assert_visible_fence(9);
    assert!(
        h.event_rx.drain().is_empty(),
        "failed scale is never committed"
    );
    h.visibility(false);
    h.source
        .last_displayed_pts_bits
        .store(3.0_f64.to_bits(), Ordering::Release);
    h.visibility(true);
    assert!(matches!(
        h.output.presentation,
        FramePresentationState::Empty
    ));
    assert_eq!(h.presenter.fence, 9);
    assert_eq!(
        h.output.retire_len(),
        1,
        "failed show keeps existing retire ownership"
    );
    assert_eq!(
        f64::from_bits(h.source.last_displayed_pts_bits.load(Ordering::Acquire)),
        3.0
    );
    h.visibility(true);
    assert!(h.presenter.presents.is_empty(), "empty show cannot present");
}

#[test]
fn native_frame_refresh_retirement_stays_bounded_without_completed_fence() {
    let mut output = NativeFrameOutputContext::new();
    for value in 1..32 {
        output.commit_presented(frame(value as f64), value);
        output.retire_completed(None);
        assert!(output.retire_len() <= NATIVE_PRESENT_RETIRE_CAP);
    }
    assert_eq!(output.retire_len(), 4);
    output.clear_current();
    assert_eq!(output.retire_len(), 4);
    output.retire_completed(Some(32));
    assert_eq!(output.retire_len(), 0);
}

#[test]
fn display_mirror_1039_native_initial_prime_applies_accepted_pose_geometry_and_visual_state_before_submit()
 {
    let mut h = Harness::new();
    h.output = NativeFrameOutputContext::new();
    h.source.queue.push_back(frame(6.0));
    h.presenter.fail_display_color = true;
    let pose = Some((
        crate::panorama::PanoPose::new(0.25, 0.1, 1.0, Default::default()),
        crate::panorama::PanoUvTransform::IDENTITY,
    ));
    let orientation = display_metadata::VideoOrientation::new(90, false);
    let geometry = Some((4, 3, orientation));
    let (tx, rx) = native_command_bus(
        16,
        Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
    );
    tx.send(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: pose,
    })
    .unwrap();
    tx.send(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true })
        .unwrap();
    tx.send(NativeVideoOutputCommand::SetVideoGeometry {
        num: 4,
        den: 3,
        orientation,
    })
    .unwrap();
    tx.send(NativeVideoOutputCommand::SetVideoCanvasColor { color: [4, 5, 6] })
        .unwrap();
    tx.send(NativeVideoOutputCommand::SetVideoCompact { compact: true })
        .unwrap();
    let display_color = Some(cvd_snapshot(crate::cvd_sim::CvdSimKind::Tritan, 40));
    tx.send(NativeVideoOutputCommand::SetDisplayColorTransform {
        snapshot: display_color.clone(),
    })
    .unwrap();
    tx.send(NativeVideoOutputCommand::SetMetadata { metadata: None })
        .unwrap();
    tx.send(NativeVideoOutputCommand::SetVst3Panel { panel: None })
        .unwrap();
    tx.send(NativeVideoOutputCommand::SetTileOverlay { tile_overlay: None })
        .unwrap();
    let mut pending = std::collections::VecDeque::new();
    let mut cur_geometry = None;
    let mut chrome = NativeChromePolicy::default();
    let mut compact = None;
    let mut status = native_presenter::NativeVideoAnime4kStatus::Waiting;
    let mut strip = None;
    let mut availability = seek_strip::SeekStripMaterialState::default();
    let failure = Mutex::new(None);
    let mut timeline =
        native_startup_timeline::NativeStartupTimeline::new(std::time::Instant::now(), false);
    let result = prime_initial_native_frame(
        &mut h.source,
        &mut h.output,
        &mut timeline,
        &AtomicBool::new(false),
        false,
        NativeVideoInitialVisibility::Visible,
        std::time::Instant::now(),
        |source, frames, frame| {
            prepare_native_initial_frame_visuals(
                &rx,
                &mut pending,
                &mut h.presenter,
                source,
                frames,
                1,
                NativeFrameVisualCommandState {
                    grade: &mut h.grade,
                    pose: &mut h.pose,
                    zoom: &mut h.zoom,
                    display_mirror: &mut h.display_mirror,
                    canvas: &mut h.canvas,
                    display_color: &mut h.display_color,
                    geometry: &mut cur_geometry,
                    chrome: &mut chrome,
                    compact: &mut compact,
                    anime4k_status: &mut status,
                    strip: &mut strip,
                    strip_availability: &mut availability,
                    scale_due: &mut h.scale_due,
                },
                &failure,
                &h.event_tx,
            )?;
            assert_eq!(h.presenter.pose, pose);
            assert!(h.presenter.display_mirror);
            assert!(h.display_mirror);
            assert_eq!(h.presenter.geometry, geometry);
            assert_eq!(h.presenter.canvas, [4, 5, 6]);
            assert_eq!(h.pose, pose);
            assert_eq!(cur_geometry, geometry);
            assert_eq!(compact, Some(true));
            assert_eq!(h.presenter.layout_prepared, 1);
            assert_eq!(
                h.presenter.layout_commands,
                vec!["metadata", "vst3_panel", "tile_overlay"]
            );
            assert!(h.presenter.display_color_updates.is_empty());
            assert!(h.display_color.is_none());
            submit_native_initial_frame(&mut h.presenter, frame, 1)
        },
    )
    .unwrap();
    assert!(result.is_some());
    assert_eq!(h.presenter.presents, vec![(6.0, 10)]);
    assert!(matches!(
        pending.pop_front(),
        Some(NativeVideoOutputCommand::SetDisplayColorTransform { snapshot })
            if snapshot == display_color
    ));
    assert!(pending.is_empty());
    assert!(h.event_rx.drain().is_empty());
    assert!(failure.lock().unwrap().is_none());
}

#[test]
fn native_initial_prime_ordered_barrier_preserves_deferred_order_across_attempts() {
    let mut h = Harness::new();
    h.output = NativeFrameOutputContext::new();
    h.source.queue.extend([frame(6.0), frame(7.0)]);
    let pose = Some((
        crate::panorama::PanoPose::new(0.5, 0.0, 1.0, Default::default()),
        crate::panorama::PanoUvTransform::IDENTITY,
    ));
    let (tx, rx) = native_command_bus(
        16,
        Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
    );
    tx.send(NativeVideoOutputCommand::SetChecked { checked: true })
        .unwrap();
    tx.send(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: pose,
    })
    .unwrap();
    tx.send(NativeVideoOutputCommand::SetWindowVisible { visible: false })
        .unwrap();
    tx.send(NativeVideoOutputCommand::SetVideoGeometry {
        num: 2,
        den: 1,
        orientation: display_metadata::VideoOrientation::new(180, false),
    })
    .unwrap();
    let mut pending = std::collections::VecDeque::new();
    let mut geometry = None;
    let mut chrome = NativeChromePolicy::default();
    let mut compact = None;
    let mut status = native_presenter::NativeVideoAnime4kStatus::Waiting;
    let mut strip = None;
    let mut availability = seek_strip::SeekStripMaterialState::default();
    let failure = Mutex::new(None);
    let mut timeline =
        native_startup_timeline::NativeStartupTimeline::new(std::time::Instant::now(), false);
    let mut attempts = 0;
    let result = prime_initial_native_frame(
        &mut h.source,
        &mut h.output,
        &mut timeline,
        &AtomicBool::new(false),
        false,
        NativeVideoInitialVisibility::Visible,
        std::time::Instant::now(),
        |source, frames, frame| {
            prepare_native_initial_frame_visuals(
                &rx,
                &mut pending,
                &mut h.presenter,
                source,
                frames,
                1,
                NativeFrameVisualCommandState {
                    grade: &mut h.grade,
                    pose: &mut h.pose,
                    zoom: &mut h.zoom,
                    display_mirror: &mut h.display_mirror,
                    canvas: &mut h.canvas,
                    display_color: &mut h.display_color,
                    geometry: &mut geometry,
                    chrome: &mut chrome,
                    compact: &mut compact,
                    anime4k_status: &mut status,
                    strip: &mut strip,
                    strip_availability: &mut availability,
                    scale_due: &mut h.scale_due,
                },
                &failure,
                &h.event_tx,
            )?;
            attempts += 1;
            assert_eq!(h.presenter.pose, pose);
            assert!(h.presenter.geometry.is_none());
            assert!(geometry.is_none());
            if attempts == 1 {
                tx.send(NativeVideoOutputCommand::SetVideoCanvasColor { color: [9; 3] })
                    .unwrap();
                return Err("first candidate fails".to_string());
            }
            assert_eq!(h.presenter.canvas, [0; 3]);
            let outcome = h.presenter.present(frame, 1)?;
            Ok((outcome, h.presenter.completed))
        },
    )
    .unwrap();
    assert!(result.is_some());
    assert_eq!(attempts, 2);
    pending.extend(rx.drain());
    assert!(matches!(
        pending.pop_front(),
        Some(NativeVideoOutputCommand::SetChecked { checked: true })
    ));
    assert!(matches!(
        pending.pop_front(),
        Some(NativeVideoOutputCommand::SetWindowVisible { visible: false })
    ));
    assert!(matches!(
        pending.pop_front(),
        Some(NativeVideoOutputCommand::SetVideoGeometry { num: 2, .. })
    ));
    assert!(matches!(
        pending.pop_front(),
        Some(NativeVideoOutputCommand::SetVideoCanvasColor { color }) if color == [9; 3]
    ));
    assert!(pending.is_empty());
}

#[derive(Clone, Copy)]
enum InitialScaleStartupExit {
    Published,
    Cancelled,
    Superseded,
}

struct ScaleStartupPublicationSink;

impl NativePresentPublicationSink for ScaleStartupPublicationSink {
    fn push_overlay_perf_sample(
        &mut self,
        _sample: native_presenter::NativeOverlayPerfSample,
        _snapshot: native_presenter::NativeOverlayPerfSnapshot,
    ) {
    }

    fn first_present_probe(&mut self, _pts: f64, _serial: u64, _elapsed_ms: f64) {}
}

fn check_initial_prime_scale_notification_boundary(exit: InitialScaleStartupExit) {
    let mut h = Harness::new();
    h.output = NativeFrameOutputContext::new();
    h.source.queue.push_back(frame(6.0));
    // Even a request already accepted by the source must survive the prime.
    h.request_scale();
    let (tx, rx) = native_command_bus(
        8,
        Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
    );
    tx.send(NativeVideoOutputCommand::SetAnime4kState {
        budget: Default::default(),
        status: native_presenter::NativeVideoAnime4kStatus::Waiting,
    })
    .unwrap();
    tx.send(NativeVideoOutputCommand::RequestVideoScaleSettings {
        identity: VideoScaleRequestIdentity {
            source_epoch: 11,
            revision: 4,
        },
        filter: crate::settings::VideoScaleFilter::Sharp,
        // The published command handler rounds smoothing to the nearest 10%.
        smoothing_percent: 75,
        anime4k_variant: None,
        origin: VideoScaleChangeOrigin::Panel,
    })
    .unwrap();
    let mut pending = std::collections::VecDeque::new();
    let mut geometry = None;
    let mut chrome = NativeChromePolicy::default();
    let mut compact = None;
    let mut status = native_presenter::NativeVideoAnime4kStatus::Waiting;
    let mut strip = None;
    let mut availability = seek_strip::SeekStripMaterialState::default();
    let failure = Mutex::new(None);
    let cancel = AtomicBool::new(false);
    let requested_epoch = AtomicU64::new(11);
    let started = std::time::Instant::now();
    let mut timeline = native_startup_timeline::NativeStartupTimeline::new(started, false);
    let result = prime_initial_native_frame(
        &mut h.source,
        &mut h.output,
        &mut timeline,
        &cancel,
        false,
        NativeVideoInitialVisibility::Visible,
        started,
        |source, frames, frame| {
            prepare_native_initial_frame_visuals(
                &rx,
                &mut pending,
                &mut h.presenter,
                source,
                frames,
                1,
                NativeFrameVisualCommandState {
                    grade: &mut h.grade,
                    pose: &mut h.pose,
                    zoom: &mut h.zoom,
                    display_mirror: &mut h.display_mirror,
                    canvas: &mut h.canvas,
                    display_color: &mut h.display_color,
                    geometry: &mut geometry,
                    chrome: &mut chrome,
                    compact: &mut compact,
                    anime4k_status: &mut status,
                    strip: &mut strip,
                    strip_availability: &mut availability,
                    scale_due: &mut h.scale_due,
                },
                &failure,
                &h.event_tx,
            )?;
            let submitted = submit_native_initial_frame(&mut h.presenter, frame, 1);
            if matches!(exit, InitialScaleStartupExit::Cancelled) {
                cancel.store(true, Ordering::Release);
            }
            submitted
        },
    );
    assert_eq!(h.presenter.presents, [(6.0, 10)]);
    assert_eq!(h.presenter.prepared_presents, 0);
    assert_eq!(h.presenter.anime4k_updates, 0);
    assert!(matches!(
        &h.source.video_scale_state,
        SourceVideoScaleState::AwaitingFrame(request) if request.identity.revision == 3
    ));
    assert_eq!(pending.len(), 2);
    assert!(matches!(
        &pending[0],
        NativeVideoOutputCommand::SetAnime4kState { .. }
    ));
    assert!(matches!(
        &pending[1],
        NativeVideoOutputCommand::RequestVideoScaleSettings { identity, .. }
            if identity.revision == 4
    ));
    assert!(
        h.event_rx.drain().is_empty(),
        "prime must not notify the App"
    );
    assert!(h.engine_rx.is_empty());
    if matches!(exit, InitialScaleStartupExit::Cancelled) {
        assert!(matches!(result, Err(NativeOutputExit::Stopped)));
        assert!(h.event_rx.drain().is_empty());
        return;
    }

    let completion = result.unwrap().unwrap();
    if matches!(exit, InitialScaleStartupExit::Superseded) {
        requested_epoch.store(12, Ordering::Release);
    }
    let first = AtomicBool::new(false);
    let mut preview_clear = None;
    let mut probe_logged = false;
    let mut summary_at = started;
    let mut present_at = started;
    completion.publish(
        h.output.frame().unwrap(),
        &mut h.source,
        &mut ScaleStartupPublicationSink,
        &mut timeline,
        &requested_epoch,
        &first,
        &mut preview_clear,
        &mut probe_logged,
        &mut summary_at,
        &mut present_at,
        started,
        false,
        1,
        h.output.retire_len(),
    );
    assert!(
        h.event_rx.drain().is_empty(),
        "publication does not commit scale"
    );
    if matches!(exit, InitialScaleStartupExit::Superseded) {
        assert!(!first.load(Ordering::Acquire));
        assert!(h.engine_rx.is_empty());
        return;
    }
    assert!(first.load(Ordering::Acquire));
    assert_eq!(h.engine_rx.try_iter().count(), 1);

    // The published loop consumes the original commands, then presents the
    // next frame through its ordinary desired-scale commit/notification path.
    while let Some(command) = pending.pop_front() {
        handle_native_frame_visual_state_command(
            command,
            &mut h.presenter,
            &mut h.source,
            &mut h.output,
            1,
            &mut NativeFrameVisualCommandState {
                grade: &mut h.grade,
                pose: &mut h.pose,
                zoom: &mut h.zoom,
                display_mirror: &mut h.display_mirror,
                canvas: &mut h.canvas,
                display_color: &mut h.display_color,
                geometry: &mut geometry,
                chrome: &mut chrome,
                compact: &mut compact,
                anime4k_status: &mut status,
                strip: &mut strip,
                strip_availability: &mut availability,
                scale_due: &mut h.scale_due,
            },
            &failure,
            &h.event_tx,
        );
    }
    assert!(h.event_rx.drain().is_empty());
    assert_eq!(h.presenter.anime4k_updates, 1);
    let next_frame = frame(7.0);
    let DesiredVideoScalePresent::Presented { request, outcome } =
        present_desired_video_scale_for_frame(
            &mut h.presenter,
            &mut h.source.video_scale_state,
            &next_frame,
            h.source.source_epoch,
            1,
        )
    else {
        panic!("the published loop must apply the pending scale request");
    };
    assert_eq!(request.identity.revision, 4);
    finish_video_scale_commit(
        &h.presenter,
        &h.event_tx,
        h.source.source_epoch,
        request,
        &mut h.filter,
        &mut h.smoothing,
        &mut h.variant,
    );
    h.output
        .commit_presented(next_frame, outcome.copy_fence_value);
    let events = h.event_rx.drain();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].source_epoch, 11);
    assert!(matches!(
        &events[0].event,
        NativeVideoOutputEvent::VideoScaleSettingsCommitted {
            smoothing_percent: 80,
            ..
        }
    ));
    assert_eq!(h.presenter.prepared_presents, 1);
    assert_eq!(h.presenter.presents, [(6.0, 10), (7.0, 11)]);
    assert_eq!(h.smoothing, 80);
    assert!(!h.source.video_scale_state.has_desired());
    assert!(matches!(
        present_desired_video_scale_for_frame(
            &mut h.presenter,
            &mut h.source.video_scale_state,
            &frame(8.0),
            h.source.source_epoch,
            1,
        ),
        DesiredVideoScalePresent::None
    ));
    assert!(h.event_rx.drain().is_empty());
}

#[test]
fn native_initial_prime_scale_commits_once_on_published_loop_present() {
    check_initial_prime_scale_notification_boundary(InitialScaleStartupExit::Published);
}

#[test]
fn native_initial_prime_scale_cancel_sends_no_output_events() {
    check_initial_prime_scale_notification_boundary(InitialScaleStartupExit::Cancelled);
}

#[test]
fn native_initial_prime_scale_superseded_receipt_sends_no_output_events() {
    check_initial_prime_scale_notification_boundary(InitialScaleStartupExit::Superseded);
}

#[test]
fn display_mirror_1039_refreshes_paused_and_playing_frames_without_resetting_zoom() {
    for playing in [false, true] {
        let mut h = Harness::new();
        h.source.clock.set_playing(playing);
        let zoom = Some(zoom_view::VideoZoomState::default());
        h.visual(NativeVideoOutputCommand::SetVideoZoomState { state: zoom });
        let before = h.presenter.presents.len();
        h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true });
        assert!(h.display_mirror);
        assert!(h.presenter.display_mirror);
        assert_eq!(h.zoom, zoom);
        assert_eq!(h.presenter.presents.len(), before + 1);
        h.assert_visible_fence(11);
        h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true });
        assert_eq!(h.presenter.presents.len(), before + 1);
        h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: false });
        h.assert_visible_fence(12);
        assert!(!h.presenter.display_mirror);
    }
}

#[test]
fn display_mirror_1039_invalidates_preparation_and_applies_desired_scale_once() {
    let mut h = Harness::new();
    h.request_scale();
    assert!(
        begin_desired_video_scale_prepare(
            &mut h.presenter,
            &mut h.source.video_scale_state,
            &frame(5.0),
            11,
        )
        .unwrap()
        .is_some()
    );
    assert!(h.presenter.prepared.is_some());
    h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true });
    assert!(h.presenter.prepared.is_none());
    assert!(h.scale_due);
    assert!(h.presenter.presents.is_empty());
    h.apply_scale(false);
    h.assert_visible_fence(10);
    assert_eq!(h.presenter.presents.len(), 1);
    assert!(h.presenter.display_mirror);
}

#[test]
fn display_mirror_1039_hidden_and_panorama_requests_are_retained_without_rendering() {
    let mut h = Harness::new();
    h.visibility(false);
    h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true });
    assert!(h.presenter.presents.is_empty());
    assert!(h.presenter.display_mirror);
    h.visibility(true);
    h.assert_visible_fence(10);
    let pose = Some((
        crate::panorama::PanoPose::new(0.25, 0.0, 1.0, Default::default()),
        crate::panorama::PanoUvTransform::IDENTITY,
    ));
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: pose,
    });
    let before = h.presenter.presents.len();
    h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: false });
    h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true });
    assert_eq!(h.presenter.presents.len(), before);
    assert!(h.presenter.display_mirror);
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: None,
    });
    assert!(h.presenter.display_mirror);
    assert_eq!(h.presenter.presents.len(), before + 1);
}

#[test]
fn display_mirror_1039_latest_slot_and_initial_visual_routing() {
    let (tx, rx) = native_command_bus(
        16,
        Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
    );
    for mirror_x in [true, false, true] {
        let command = NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x };
        assert!(native_initial_frame_visual_command(&command));
        assert_eq!(native_command_latest_slot(&command), Some(36));
        tx.send(command).unwrap();
    }
    let mut pending = std::collections::VecDeque::new();
    let commands = take_native_initial_visual_commands(&rx, &mut pending);
    assert!(matches!(
        &commands[..],
        [NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true }]
    ));
    assert!(pending.is_empty());
    let mut h = Harness::new();
    for command in commands {
        h.visual(command);
    }
    assert!(h.presenter.display_mirror);
    h.assert_visible_fence(10);
}

#[test]
fn video_rotation_1039_paused_playing_and_late_geometry_keep_source_rotation() {
    use crate::rotation_db::Rotation;
    use display_metadata::VideoOrientation;
    for playing in [false, true] {
        let mut h = Harness::new();
        h.source.clock.set_playing(playing);
        h.visual_state(NativeVideoOutputCommand::SetVideoSourceRotation {
            source_epoch: 11,
            rotation: Rotation::Cw90,
        });
        assert_eq!(h.source.user_rotation, Rotation::Cw90);
        assert_eq!(h.presenter.user_rotation, Rotation::Cw90);
        assert_eq!(
            h.presenter.presented_orientations,
            [VideoOrientation::new(90, false)]
        );
        h.visual_state(NativeVideoOutputCommand::SetVideoGeometry {
            num: 4,
            den: 3,
            orientation: VideoOrientation::new(270, true),
        });
        assert_eq!(
            h.presenter.geometry,
            Some((4, 3, VideoOrientation::new(270, true)))
        );
        assert_eq!(h.presenter.user_rotation, Rotation::Cw90);
        h.visual_state(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true });
        assert_eq!(
            h.presenter.presented_orientations.last(),
            Some(&VideoOrientation::new(90, true))
        );
        h.visual_state(NativeVideoOutputCommand::SetVideoSourceRotation {
            source_epoch: 10,
            rotation: Rotation::Cw270,
        });
        assert_eq!(h.source.user_rotation, Rotation::Cw90);
        assert_eq!(h.presenter.user_rotation, Rotation::Cw90);
        assert_eq!(h.presenter.presents.len(), 2);
    }
}

#[test]
fn video_rotation_1039_source_rotation_invalidates_preparation_then_renders_once() {
    use crate::rotation_db::Rotation;
    let mut h = Harness::new();
    h.request_scale();
    begin_desired_video_scale_prepare(
        &mut h.presenter,
        &mut h.source.video_scale_state,
        &frame(5.0),
        11,
    )
    .unwrap()
    .unwrap();
    h.visual(NativeVideoOutputCommand::SetVideoSourceRotation {
        source_epoch: 11,
        rotation: Rotation::Cw90,
    });
    assert!(h.scale_due);
    assert!(h.presenter.prepared.is_none());
    assert!(h.presenter.presents.is_empty());
    h.apply_scale(false);
    h.assert_visible_fence(10);
    assert_eq!(
        h.presenter.presented_orientations,
        [display_metadata::VideoOrientation::new(90, false)]
    );
}

#[test]
fn video_rotation_1039_source_adoption_first_frame_and_stale_epoch_use_adopted_rotation() {
    use crate::rotation_db::Rotation;
    use display_metadata::VideoOrientation;
    for (old, new) in [
        (Rotation::None, Rotation::Cw90),
        (Rotation::Cw270, Rotation::Cw180),
    ] {
        let mut h = Harness::new();
        h.presenter.adopt_video_source_rotation(old);
        h.presenter.set_video_display_mirror(true, None).unwrap();
        h.output.clear_current();
        let payload = h.rotation_payload(12, new);
        h.source = adopt_native_video_source(&mut h.presenter, payload);
        assert_eq!(h.presenter.user_rotation, new);
        assert_eq!(h.source.user_rotation, new);
        let mut incoming = frame(6.0);
        incoming.orientation = VideoOrientation::new(90, true);
        let expected = match new {
            Rotation::Cw90 => VideoOrientation::new(0, false),
            Rotation::Cw180 => VideoOrientation::new(270, false),
            _ => unreachable!(),
        };
        submit_native_initial_frame(&mut h.presenter, &incoming, 1).unwrap();
        assert_eq!(h.presenter.presented_orientations, [expected]);
        // A stale command after adoption cannot restore the previous source's rotation.
        h.visual_state(NativeVideoOutputCommand::SetVideoSourceRotation {
            source_epoch: 11,
            rotation: old,
        });
        assert_eq!(h.presenter.user_rotation, new);
        assert_eq!(h.presenter.presented_orientations, [expected]);
    }
}

#[test]
fn video_rotation_1039_recreated_render_config_uses_adopted_and_edited_source_rotation() {
    use crate::rotation_db::Rotation;

    // This is the old output's initial configuration. Source adoption and edits must
    // supersede its rotation before constructing a replacement NativeRenderCore.
    let config = NativeVideoOutputConfig {
        rect: windows::Win32::Foundation::RECT::default(),
        owner_hwnd: 0,
        fallback_file_name: "old-source.mp4".into(),
        sync_interval: 1,
        perf_overlay_visible: false,
        initial_tile_overlay: false,
        vst3_available: false,
        checked: false,
        cursor_hide_delay_secs: 2.0,
        ui_scale: 1.25,
        text_contrast: crate::settings::TextContrast::Standard,
        ui_font: Default::default(),
        video_grade: Default::default(),
        scale_filter: crate::settings::VideoScaleFilter::Sharp,
        downscale_smoothing_percent: 20,
        anime4k_variant: None,
        anime4k_budget: Default::default(),
        editor_ui_snapshot: None,
        main_hwnd_for_raise: 0,
        hud_overlay_enabled: true,
        placement: NativeVideoPlacement::FullscreenBorderless,
        activate_on_show: false,
        initial_visibility: NativeVideoInitialVisibility::Visible,
        in_main_window: false,
        audio_only: false,
        video_canvas_color: [12, 34, 56],
        display_mirror: true,
        user_rotation: Rotation::Cw180,
        display_color_transform: None,
        chrome: NativeChromeSnapshot::default(),
    };
    // The target lease is inert: neither HWND nor DComp creation occurs here.
    let attach = NativeWindowAttach {
        targets: native_window_host::NativeRenderTargetTransfer::for_wait_test(7).into_targets(),
        width: 960,
        height: 540,
        pixels_per_point: 1.5,
        observation: Default::default(),
        presenter_hwnd: 0,
    };
    let health = native_window_health::NativeWindowHealth::new_registered();
    let mut h = Harness::new();
    h.output.clear_current();
    let payload = h.rotation_payload(12, Rotation::Cw90);
    h.source = adopt_native_video_source(&mut h.presenter, payload);

    for rotation in [Rotation::Cw90, Rotation::Cw270] {
        if rotation == Rotation::Cw270 {
            h.visual_state(NativeVideoOutputCommand::SetVideoSourceRotation {
                source_epoch: 12,
                rotation,
            });
        }
        let render_config = recreated_native_render_config(
            &config,
            &h.source,
            &attach,
            NativeChromeState {
                policy: config.chrome.policy,
                placement: NativeVideoPlacement::MainWindowChild,
                generation: 7,
                detached: None,
            },
            &health,
        );
        assert_eq!(render_config.user_rotation, rotation);
        assert_ne!(render_config.user_rotation, config.user_rotation);
        assert_eq!((render_config.width, render_config.height), (960, 540));
        assert_eq!(render_config.os_pixels_per_point, 1.5);
        assert_eq!(render_config.window_epoch, 7);
        assert_eq!(
            render_config.chrome.placement,
            NativeVideoPlacement::MainWindowChild
        );
        assert_eq!(render_config.video_canvas_color, [12, 34, 56]);
        assert!(Arc::ptr_eq(&render_config.health, &health));
    }
}

#[test]
fn video_rotation_1039_panorama_retains_rotation_request_and_restores_on_exit() {
    use crate::rotation_db::Rotation;
    let mut h = Harness::new();
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: Some((
            crate::panorama::PanoPose::new(0.0, 0.0, 1.0, Default::default()),
            crate::panorama::PanoUvTransform::IDENTITY,
        )),
    });
    let before = h.presenter.presents.len();
    h.visual(NativeVideoOutputCommand::SetVideoSourceRotation {
        source_epoch: 11,
        rotation: Rotation::Cw270,
    });
    assert_eq!(h.presenter.presents.len(), before);
    assert_eq!(h.source.user_rotation, Rotation::Cw270);
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: None,
    });
    assert_eq!(
        h.presenter.presented_orientations.last(),
        Some(&display_metadata::VideoOrientation::new(270, false))
    );
}

#[test]
fn video_rotation_1039_latest_rotation_is_epoch_tagged_and_initial_visual() {
    use crate::rotation_db::Rotation;
    let (tx, rx) = native_command_bus(
        16,
        Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
    );
    for (source_epoch, rotation) in [(10, Rotation::Cw90), (11, Rotation::Cw270)] {
        let command = NativeVideoOutputCommand::SetVideoSourceRotation {
            source_epoch,
            rotation,
        };
        assert!(native_initial_frame_visual_command(&command));
        assert_eq!(native_command_latest_slot(&command), Some(37));
        tx.send(command).unwrap();
    }
    let mut pending = std::collections::VecDeque::new();
    let commands = take_native_initial_visual_commands(&rx, &mut pending);
    assert!(matches!(
        &commands[..],
        [NativeVideoOutputCommand::SetVideoSourceRotation {
            source_epoch: 11,
            rotation: Rotation::Cw270,
        }]
    ));
    let mut h = Harness::new();
    for command in commands {
        h.visual_state(command);
    }
    assert_eq!(h.presenter.user_rotation, Rotation::Cw270);
    assert_eq!(h.source.user_rotation, Rotation::Cw270);
    h.assert_visible_fence(10);
}

#[test]
fn video_rotation_1039_source_gap_edits_and_late_metadata_do_not_commit_old_pixels() {
    use crate::rotation_db::Rotation;
    use display_metadata::VideoOrientation;
    let mut h = Harness::new();
    h.visual(NativeVideoOutputCommand::SetVideoSourceRotation {
        source_epoch: 11,
        rotation: Rotation::Cw90,
    });
    let old = h.presenter.applied_orientation;
    let commits = h.presenter.orientation_commits.len();
    h.output.clear_current();
    let payload = h.rotation_payload(12, Rotation::Cw180);
    h.source = adopt_native_video_source(&mut h.presenter, payload);
    assert_eq!(h.presenter.applied_orientation, old);
    h.visual_state(NativeVideoOutputCommand::SetVideoGeometry {
        num: 1,
        den: 1,
        orientation: VideoOrientation::new(90, false),
    });
    h.visual(NativeVideoOutputCommand::SetVideoSourceRotation {
        source_epoch: 12,
        rotation: Rotation::Cw270,
    });
    h.visual(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x: true });
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: Some((
            crate::panorama::PanoPose::new(0.0, 0.0, 1.0, Default::default()),
            crate::panorama::PanoUvTransform::IDENTITY,
        )),
    });
    h.visual(NativeVideoOutputCommand::SetPanoramaPose {
        panorama_pose: None,
    });
    assert_eq!(h.presenter.applied_orientation, old);
    assert_eq!(h.presenter.orientation_commits.len(), commits);
    let mut incoming = frame(6.0);
    incoming.orientation = VideoOrientation::new(90, false);
    submit_native_initial_frame(&mut h.presenter, &incoming, 1).unwrap();
    assert_eq!(
        h.presenter.applied_orientation,
        VideoOrientation::new(180, true)
    );
}

#[test]
fn sparse_1291_visual_router_forwards_selected_mode_without_a_payload() {
    use crate::settings::VideoSeekStripMode::Waveform;
    let mut h = Harness::new();
    let policy = seek_strip::SeekStripMaterialState {
        availability: seek_strip::SeekStripMaterialAvailability::Unavailable(
            seek_strip::StripAxisUnavailableReason::KeyframesTooSparse,
        ),
        selected_mode: Some(Waveform),
    };
    h.visual_state(NativeVideoOutputCommand::SetSeekStrip {
        seek_strip: None,
        material_availability: policy,
    });
    assert_eq!(h.presenter.strip_policies, vec![policy]);
}
