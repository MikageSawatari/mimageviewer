//! The existing frame-refresh paths, shared with headless command-handler tests.
//! Only GPU/presenter calls are substituted; source ownership, request transitions,
//! refresh gates, visibility and retirement are production code.

use super::*;

pub(super) trait NativeFrameRefreshPresenter {
    fn video_scale_shortcut_label(&self) -> Option<String>;
    fn present(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
    ) -> Result<native_presenter::NativePresentOutcome, String>;
    fn copy_fence_completed_value(&self) -> Option<u64>;
    fn take_settled_resize_refresh_due(&mut self, now: std::time::Instant) -> bool;
    fn set_video_grade(
        &mut self,
        grade: crate::creative_lut::VideoGradeSnapshot,
    ) -> Result<(), String>;
    fn set_panorama_pose(
        &mut self,
        panorama_pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
        current_frame: Option<&VideoFrame>,
    ) -> Result<(), String>;
    fn set_video_zoom_state(
        &mut self,
        state: Option<zoom_view::VideoZoomState>,
    ) -> Result<(), String>;
    fn set_video_display_mirror(
        &mut self,
        mirror_x: bool,
        current_frame: Option<&VideoFrame>,
    ) -> Result<bool, String>;
    fn adopt_video_source_rotation(&mut self, rotation: crate::rotation_db::Rotation);
    fn set_video_source_rotation(
        &mut self,
        rotation: crate::rotation_db::Rotation,
        current_frame: Option<&VideoFrame>,
    ) -> Result<bool, String>;
    fn set_video_canvas_color(&mut self, color: [u8; 3]) -> Result<bool, String>;
    fn discard_prepared_video_scale_settings(&mut self);
    fn prepare_video_scale_settings(
        &mut self,
        frame: &VideoFrame,
        identity: VideoScaleRequestIdentity,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    ) -> Result<(), String>;
    fn present_prepared_video_scale_settings(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
        identity: VideoScaleRequestIdentity,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    ) -> Result<
        native_presenter::NativePresentOutcome,
        native_presenter::VideoScalePreparedPresentError,
    >;
    fn video_scale_fallback_notice(&self) -> Option<VideoScaleFallbackNotice>;
    fn show_overlay_toast(
        &mut self,
        text: String,
        centered: bool,
        kind: crate::feedback::FeedbackKind,
        linger: Option<crate::feedback::ResolvedFeedbackTiming>,
    );
}

impl NativeFrameRefreshPresenter for native_presenter::NativeRenderCore {
    fn video_scale_shortcut_label(&self) -> Option<String> {
        native_presenter::NativeRenderCore::video_scale_shortcut_label(self)
    }
    fn present(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
    ) -> Result<native_presenter::NativePresentOutcome, String> {
        native_presenter::NativeRenderCore::present(self, frame, sync_interval)
    }
    fn copy_fence_completed_value(&self) -> Option<u64> {
        native_presenter::NativeRenderCore::copy_fence_completed_value(self)
    }
    fn take_settled_resize_refresh_due(&mut self, now: std::time::Instant) -> bool {
        native_presenter::NativeRenderCore::take_settled_resize_refresh_due(self, now)
    }
    fn set_video_grade(
        &mut self,
        grade: crate::creative_lut::VideoGradeSnapshot,
    ) -> Result<(), String> {
        native_presenter::NativeRenderCore::set_video_grade(self, grade)
    }
    fn set_panorama_pose(
        &mut self,
        panorama_pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
        current_frame: Option<&VideoFrame>,
    ) -> Result<(), String> {
        native_presenter::NativeRenderCore::set_panorama_pose(self, panorama_pose, current_frame)
    }
    fn set_video_zoom_state(
        &mut self,
        state: Option<zoom_view::VideoZoomState>,
    ) -> Result<(), String> {
        native_presenter::NativeRenderCore::set_video_zoom_state(self, state)
    }
    fn set_video_source_rotation(
        &mut self,
        rotation: crate::rotation_db::Rotation,
        current_frame: Option<&VideoFrame>,
    ) -> Result<bool, String> {
        native_presenter::NativeRenderCore::set_video_source_rotation(self, rotation, current_frame)
    }
    fn adopt_video_source_rotation(&mut self, rotation: crate::rotation_db::Rotation) {
        native_presenter::NativeRenderCore::adopt_video_source_rotation(self, rotation);
    }
    fn set_video_display_mirror(
        &mut self,
        mirror_x: bool,
        current_frame: Option<&VideoFrame>,
    ) -> Result<bool, String> {
        native_presenter::NativeRenderCore::set_video_display_mirror(self, mirror_x, current_frame)
    }
    fn set_video_canvas_color(&mut self, color: [u8; 3]) -> Result<bool, String> {
        native_presenter::NativeRenderCore::set_video_canvas_color(self, color)
    }
    fn discard_prepared_video_scale_settings(&mut self) {
        native_presenter::NativeRenderCore::discard_prepared_video_scale_settings(self)
    }
    fn prepare_video_scale_settings(
        &mut self,
        frame: &VideoFrame,
        identity: VideoScaleRequestIdentity,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    ) -> Result<(), String> {
        native_presenter::NativeRenderCore::prepare_video_scale_settings(
            self,
            frame,
            identity,
            filter,
            smoothing_percent,
            anime4k_variant,
        )
    }
    fn present_prepared_video_scale_settings(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
        identity: VideoScaleRequestIdentity,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    ) -> Result<
        native_presenter::NativePresentOutcome,
        native_presenter::VideoScalePreparedPresentError,
    > {
        native_presenter::NativeRenderCore::present_prepared_video_scale_settings(
            self,
            frame,
            sync_interval,
            identity,
            filter,
            smoothing_percent,
            anime4k_variant,
        )
    }
    fn video_scale_fallback_notice(&self) -> Option<VideoScaleFallbackNotice> {
        native_presenter::NativeRenderCore::video_scale_fallback_notice(self)
    }
    fn show_overlay_toast(
        &mut self,
        text: String,
        centered: bool,
        kind: crate::feedback::FeedbackKind,
        linger: Option<crate::feedback::ResolvedFeedbackTiming>,
    ) {
        native_presenter::NativeRenderCore::show_overlay_toast(self, text, centered, kind, linger)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_native_frame_visual_command(
    command: NativeVideoOutputCommand,
    presenter: &mut impl NativeFrameRefreshPresenter,
    source: &mut PresenterSourceState,
    frame_output: &mut NativeFrameOutputContext,
    sync_interval: u32,
    cur_video_grade: &mut crate::creative_lut::VideoGradeSnapshot,
    cur_panorama_pose: &mut Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
    cur_video_zoom_state: &mut Option<zoom_view::VideoZoomState>,
    cur_video_display_mirror: &mut bool,
    cur_video_canvas_color: &mut [u8; 3],
    desired_scale_apply_due: &mut bool,
) {
    match command {
        NativeVideoOutputCommand::SetVideoGrade { grade } => {
            let render_grade_changed = video_grade_render_changed(cur_video_grade, &grade);
            *cur_video_grade = grade;
            match presenter.set_video_grade(cur_video_grade.clone()) {
                Ok(()) => {
                    if render_grade_changed
                        && source
                            .video_scale_state
                            .invalidate_preparation_and_keep_desired()
                    {
                        presenter.discard_prepared_video_scale_settings();
                        *desired_scale_apply_due = true;
                    }
                    // Grade has its own paused-state refresh. Scaling selections
                    // use the source-owned desired-state present path below.
                    // Empty, Hidden, and render-equivalent snapshots stay idle.
                    if frame_output.should_represent_for_grade_change(render_grade_changed)
                        && !source.video_scale_state.has_desired()
                    {
                        let refresh = frame_output
                            .visible_frame()
                            .map(|frame| presenter.present(frame, sync_interval));
                        match refresh {
                            Some(Ok(outcome)) => {
                                frame_output.did_present_current_frame(outcome.copy_fence_value);
                                frame_output
                                    .retire_completed(presenter.copy_fence_completed_value());
                            }
                            Some(Err(error)) => crate::logger::log(format!(
                                "[native-video] grade refresh present failed: {error}"
                            )),
                            None => {}
                        }
                    }
                }
                Err(error) => crate::logger::log(format!(
                    "[native-video] Creative LUT shader update failed: {error}"
                )),
            }
        }
        NativeVideoOutputCommand::SetPanoramaPose { panorama_pose } => {
            let changed = *cur_panorama_pose != panorama_pose;
            let activation_changed = cur_panorama_pose.is_some() != panorama_pose.is_some();
            *cur_panorama_pose = panorama_pose;
            match presenter.set_panorama_pose(*cur_panorama_pose, frame_output.frame()) {
                Ok(()) => {
                    if activation_changed
                        && source
                            .video_scale_state
                            .invalidate_preparation_and_keep_desired()
                    {
                        presenter.discard_prepared_video_scale_settings();
                        *desired_scale_apply_due = true;
                    }
                    if frame_output.should_represent_for_visual_change(changed)
                        && !source.video_scale_state.has_desired()
                    {
                        let refresh = frame_output
                            .visible_frame()
                            .map(|frame| presenter.present(frame, sync_interval));
                        match refresh {
                            Some(Ok(outcome)) => {
                                frame_output.did_present_current_frame(outcome.copy_fence_value);
                                frame_output
                                    .retire_completed(presenter.copy_fence_completed_value());
                            }
                            Some(Err(error)) => crate::logger::log(format!(
                                "[native-video] panorama refresh present failed: {error}"
                            )),
                            None => {}
                        }
                    }
                }
                Err(error) => crate::logger::log(format!(
                    "[native-video] panorama pose update failed: {error}"
                )),
            }
        }
        NativeVideoOutputCommand::SetVideoZoomState { state } => {
            let changed = *cur_video_zoom_state != state;
            let activation_changed = cur_video_zoom_state.is_some() != state.is_some();
            *cur_video_zoom_state = state;
            match presenter.set_video_zoom_state(*cur_video_zoom_state) {
                Ok(()) => {
                    if activation_changed
                        && source
                            .video_scale_state
                            .invalidate_preparation_and_keep_desired()
                    {
                        presenter.discard_prepared_video_scale_settings();
                        *desired_scale_apply_due = true;
                    }
                    if frame_output.should_represent_for_visual_change(changed)
                        && !source.video_scale_state.has_desired()
                    {
                        let refresh = frame_output
                            .visible_frame()
                            .map(|frame| presenter.present(frame, sync_interval));
                        match refresh {
                            Some(Ok(outcome)) => {
                                frame_output.did_present_current_frame(outcome.copy_fence_value);
                                frame_output
                                    .retire_completed(presenter.copy_fence_completed_value());
                            }
                            Some(Err(error)) => crate::logger::log(format!(
                                "[native-video] zoom refresh present failed: {error}"
                            )),
                            None => {}
                        }
                    }
                }
                Err(error) => {
                    crate::logger::log(format!("[native-video] zoom state update failed: {error}"))
                }
            }
        }
        NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x } => {
            *cur_video_display_mirror = mirror_x;
            match presenter.set_video_display_mirror(mirror_x, frame_output.frame()) {
                Ok(changed) => {
                    if changed
                        && source
                            .video_scale_state
                            .invalidate_preparation_and_keep_desired()
                    {
                        presenter.discard_prepared_video_scale_settings();
                        *desired_scale_apply_due = true;
                    }
                    if frame_output.should_represent_for_visual_change(changed)
                        && !source.video_scale_state.has_desired()
                    {
                        let refresh = frame_output
                            .visible_frame()
                            .map(|frame| presenter.present(frame, sync_interval));
                        match refresh {
                            Some(Ok(outcome)) => {
                                frame_output.did_present_current_frame(outcome.copy_fence_value);
                                frame_output
                                    .retire_completed(presenter.copy_fence_completed_value());
                            }
                            Some(Err(error)) => crate::logger::log(format!(
                                "[native-video] display mirror refresh present failed: {error}"
                            )),
                            None => {}
                        }
                    }
                }
                Err(error) => crate::logger::log(format!(
                    "[native-video] display mirror update failed: {error}"
                )),
            }
        }
        NativeVideoOutputCommand::SetVideoSourceRotation {
            source_epoch,
            rotation,
        } => {
            if source_epoch != source.source_epoch {
                return;
            }
            source.user_rotation = rotation;
            match presenter.set_video_source_rotation(rotation, frame_output.frame()) {
                Ok(changed) => {
                    if changed
                        && source
                            .video_scale_state
                            .invalidate_preparation_and_keep_desired()
                    {
                        presenter.discard_prepared_video_scale_settings();
                        *desired_scale_apply_due = true;
                    }
                    if frame_output.should_represent_for_visual_change(changed)
                        && !source.video_scale_state.has_desired()
                    {
                        let refresh = frame_output
                            .visible_frame()
                            .map(|frame| presenter.present(frame, sync_interval));
                        match refresh {
                            Some(Ok(outcome)) => {
                                frame_output.did_present_current_frame(outcome.copy_fence_value);
                                frame_output
                                    .retire_completed(presenter.copy_fence_completed_value());
                            }
                            Some(Err(error)) => crate::logger::log(format!(
                                "[native-video] source rotation refresh present failed: {error}"
                            )),
                            None => {}
                        }
                    }
                }
                Err(error) => crate::logger::log(format!(
                    "[native-video] source rotation update failed: {error}"
                )),
            }
        }
        NativeVideoOutputCommand::SetVideoCanvasColor { color } => {
            // §1.931: canonical source color is independent of GPU presentation
            // success (the presenter compares source color + display transform).
            *cur_video_canvas_color = color;
            match presenter.set_video_canvas_color(color) {
                Ok(changed) => {
                    if frame_output.should_represent_for_visual_change(changed) {
                        let refresh = frame_output
                            .visible_frame()
                            .map(|frame| presenter.present(frame, sync_interval));
                        match refresh {
                            Some(Ok(outcome)) => {
                                frame_output.did_present_current_frame(outcome.copy_fence_value);
                                frame_output
                                    .retire_completed(presenter.copy_fence_completed_value());
                            }
                            Some(Err(error)) => crate::logger::log(format!(
                                "[native-video] canvas color refresh present failed: {error}"
                            )),
                            None => {}
                        }
                    }
                }
                Err(error) => crate::logger::log(format!(
                    "[native-video] canvas color update failed: {error}"
                )),
            }
        }
        _ => unreachable!("only frame visual commands are routed here"),
    }
}

/// Called before pump show, and after pump hide/ack, just as the original arm.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_native_frame_visibility_command(
    command: &NativeVideoOutputCommand,
    presenter: &mut impl NativeFrameRefreshPresenter,
    source: &mut PresenterSourceState,
    frame_output: &mut NativeFrameOutputContext,
    sync_interval: u32,
    ui_event_tx: &NativeOutputEventSender,
    cur_filter: &mut crate::settings::VideoScaleFilter,
    cur_smoothing: &mut u32,
    cur_variant: &mut Option<anime4k_policy::VideoAnime4kVariant>,
) -> Option<native_presenter::NativePresentOutcome> {
    let NativeVideoOutputCommand::SetWindowVisible { visible } = command else {
        unreachable!("only visibility commands are routed here");
    };
    let mut presented = None;
    if *visible {
        if frame_output.is_hidden() && source.video_scale_state.has_desired() {
            presented = apply_desired_video_scale_to_held_frame(
                presenter,
                source,
                frame_output,
                sync_interval,
                ui_event_tx,
                cur_filter,
                cur_smoothing,
                cur_variant,
                false,
            );
        }
        let hidden_present = if frame_output.is_hidden() {
            frame_output
                .frame()
                .map(|frame| (frame.pts_secs, presenter.present(frame, sync_interval)))
        } else {
            None
        };
        if let Some((pts, result)) = hidden_present {
            match result {
                Ok(outcome) => {
                    source
                        .last_displayed_pts_bits
                        .store(pts.to_bits(), Ordering::Release);
                    frame_output.did_present_current_frame(outcome.copy_fence_value);
                    frame_output.retire_completed(presenter.copy_fence_completed_value());
                    presented = Some(outcome);
                }
                Err(err) => {
                    crate::logger::log(format!("[native-video] hidden-show present failed: {err}"));
                    frame_output.clear_current();
                }
            }
        }
    } else {
        frame_output.hide();
    }
    presented
}

#[cfg(test)]
#[path = "frame_refresh_tests.rs"]
mod tests;
