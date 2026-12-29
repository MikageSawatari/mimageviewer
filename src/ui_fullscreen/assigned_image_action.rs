//! Image assignment bodies shared with the physical key handler.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageActionResult {
    Executed,
    Rejected,
    Unknown,
}
impl ImageActionResult {
    pub(super) fn accepted(self) -> bool {
        self == Self::Executed
    }
}
impl From<bool> for ImageActionResult {
    fn from(value: bool) -> Self {
        if value {
            Self::Executed
        } else {
            Self::Rejected
        }
    }
}

fn image_action_rejects_repeat(key: KeyAction) -> bool {
    use KeyAction::*;
    matches!(
        key,
        ToggleAlwaysOnTop
            | ToggleOtherMediaPlayback
            | ViewCvdSimToggle
            | ViewCvdSimCycle
            | ViewCvdSimProtan
            | ViewCvdSimDeutan
            | ViewCvdSimTritan
            | ViewCvdSimAchromat
            | ClearVideoMediaMemory
            | ClearBookResumePositions
            | HelpShowContextShortcuts
            | FsRefBoardPlaceImage
            | FsCopyExif
            | FsCopyEditBundle
            | FsPasteEditBundle
            | FsOpenFolderInExplorer
            | FsMinimizeWindow
            | FsQuitApplication
            | FsOpenFavoritePicker
            | FsZoomModeToggle
            | FsSiblingPrevLast
            | FsListOrderPrevLast
            | FsDisplayMirrorToggle
            | FsResetView
    )
}

pub(super) fn image_action_is_navigation(key: KeyAction) -> bool {
    use KeyAction::*;
    matches!(
        key,
        FsJumpFirst
            | FsJumpLast
            | VideoPrevFile
            | VideoNextFile
            | FsPageNext
            | FsPagePrev
            | FsFixedJumpNext
            | FsFixedJumpPrev
            | FsFixedJumpNextNoRtl
            | FsPageJumpBackSmall
            | FsPageJumpForwardSmall
            | FsPageJumpBackMedium
            | FsPageJumpForwardMedium
            | FsPageJumpBackLarge
            | FsPageJumpForwardLarge
            | FsFixedJumpPrevNoRtl
            | FsStackJumpNext
            | FsStackJumpPrev
            | FsPageNScrollNext
            | FsPageNScrollPrev
            | FsPageScrollUp
            | FsPageScrollDown
            | FsPageScrollLeft
            | FsPageScrollRight
            | FsContinuousScrollForward
            | FsContinuousScrollBack
            | FsPageScrollOrTurnNext
            | FsPageScrollOrTurnPrev
            | FsCtrlNavNext
            | FsCtrlNavPrev
            | FsSiblingNext
            | FsSiblingPrev
            | FsListOrderNext
            | FsListOrderPrev
            | FsSiblingPrevLast
            | FsListOrderPrevLast
    )
}

#[derive(Debug, PartialEq)]
struct AssignedDisplayPage {
    index: usize,
    key: Option<String>,
    side: SingletonSpreadPlacement,
    role: SpreadPageRole,
}

#[derive(Debug, PartialEq)]
pub(super) struct AssignedImageIdentity {
    display_unit: Option<[Option<AssignedDisplayPage>; 2]>,
    #[cfg(windows)]
    video_audio_mode: Option<usize>,
    destination: PresentationDestination,
    items_generation: u64,
    index: Option<usize>,
    page: crate::app::operation_script_runtime::ScriptPageScalars,
}

impl App {
    fn assigned_image_identity(&self) -> AssignedImageIdentity {
        AssignedImageIdentity {
            display_unit: self.assigned_display_unit_identity(),
            #[cfg(windows)]
            video_audio_mode: self.video_audio_mode,
            destination: self.page_turn_destination(),
            items_generation: self.items_generation,
            index: self.fullscreen_idx,
            page: self.operation_script_page_scalars(),
        }
    }
    /// Only the installed display topology is read: no rotation DB lookup,
    /// cache rebuild or navigation mutation may occur at either boundary.
    fn assigned_display_unit_identity(&self) -> Option<[Option<AssignedDisplayPage>; 2]> {
        let idx = self.fullscreen_idx?;
        if self.fullscreen_uses_video_ring_context(idx) {
            return Some([
                Some(AssignedDisplayPage {
                    index: idx,
                    key: self
                        .page_path_key(idx)
                        .or_else(|| self.rating_path_key(idx)),
                    side: SingletonSpreadPlacement::Center,
                    role: SpreadPageRole::Navigation,
                }),
                None,
            ]);
        }
        let composition = self.peek_spread_display_composition_for_anchor(idx)?;
        let pages = composition.pages_in_screen_order(self.viewer_unit_mode());
        let mut result = [None, None];
        for (slot, page) in pages.iter().enumerate() {
            let side = if pages.len() == 1 {
                composition.singleton_placement()
            } else if slot == 0 {
                SingletonSpreadPlacement::Left
            } else {
                SingletonSpreadPlacement::Right
            };
            *result.get_mut(slot)? = Some(AssignedDisplayPage {
                index: page.idx,
                key: self
                    .page_path_key(page.idx)
                    .or_else(|| self.rating_path_key(page.idx)),
                side,
                role: page.role,
            });
        }
        Some(result)
    }
    pub(crate) fn assigned_image_repeat_allowed(&self, action: KeyAction, repeat: bool) -> bool {
        !repeat || !image_action_rejects_repeat(action)
    }
    #[cfg(test)]
    pub(crate) fn assigned_image_draw_input(
        &self,
        action: KeyAction,
        operation_id: Option<ViewerOperationId>,
        repeat: bool,
        source: &'static str,
    ) -> FsScriptRequest {
        let screen = if self
            .fullscreen_idx
            .is_some_and(|idx| self.fullscreen_uses_video_ring_context(idx))
        {
            crate::keymap::OperationScreenId::Video
        } else {
            crate::keymap::OperationScreenId::Image
        };
        self.assigned_draw_input(crate::app::assigned_action::AssignedPress {
            surface: self.assigned_surface_for_screen(screen),
            screen,
            action,
            operation_id,
            repeat,
            source,
        })
    }
    pub(crate) fn assigned_draw_input(
        &self,
        press: crate::app::assigned_action::AssignedPress,
    ) -> FsScriptRequest {
        FsScriptRequest {
            slot: FsScriptInput::Assigned(press),
            entry: FsScriptEntry::Pointer,
            identity: FsInputDisplayIdentity::Assigned(self.assigned_image_identity()),
            duplicate_slots: Vec::new(),
        }
    }
}

impl App {
    pub(super) fn finish_fs_script_request(
        &mut self,
        ctx: &egui::Context,
        pass_destination: PresentationDestination,
        frame: &mut FsScriptFrame,
        action: &mut FsKeyAction,
        navigation_operation: &mut Option<ViewerOperationId>,
        continuation_committed: bool,
        request: FsScriptRequest,
    ) {
        if let FsScriptInput::Assigned(press) = request.slot {
            let FsInputDisplayIdentity::Assigned(identity) = &request.identity else {
                unreachable!()
            };
            if !press.surface.is_drawn()
                || press.surface != self.current_assigned_viewer_surface(ctx)
                || self.fs_frame_navigation_accepted(action, frame, continuation_committed)
                || identity.destination != pass_destination
                || *identity != self.assigned_image_identity()
            {
                crate::logger::log(format!(
                    "Assigned image action discarded: {}: display replaced or earlier navigation",
                    press.action.ini_name()
                ));
                return;
            }
            match self.run_assigned_action(
                ctx,
                press,
                crate::app::assigned_action::RingScriptPhase::DrawOwned,
            ) {
                crate::app::assigned_action::AssignedOutcome::Fullscreen {
                    action: result,
                    operation_id,
                } => {
                    let had_navigation = action.navigation_already_accepted();
                    let incoming_navigation = result.navigation_already_accepted();
                    action.merge_script_action(result, navigation_operation);
                    if !had_navigation
                        && incoming_navigation
                        && action.page_transition != FsKeyPageTransition::Closed
                    {
                        *navigation_operation = operation_id;
                    }
                }
                crate::app::assigned_action::AssignedOutcome::Rejected(reason) => {
                    crate::logger::log(format!(
                        "Assigned image action rejected: {}: {reason}",
                        press.action.ini_name()
                    ))
                }
                crate::app::assigned_action::AssignedOutcome::Executed { .. } => {
                    crate::logger::log(
                        "Assigned drawing input returned an immediate result".to_owned(),
                    );
                }
            }
            return;
        }
        let FsInputDisplayIdentity::Script(identity) = &request.identity else {
            unreachable!()
        };
        if identity.destination != pass_destination
            || pass_destination != self.page_turn_destination()
            || *identity != self.fs_script_display_identity()
        {
            frame.notices.push(ScriptFeedback::Warning(format!(
                "スクリプト操作 {}: 表示対象が変わったため実行できませんでした",
                request.slot
            )));
            return;
        }
        let FsScriptInput::Script(slot) = request.slot else {
            unreachable!()
        };
        let (result, feedback) = self.run_script_slot_with_feedback(
            ctx,
            slot,
            crate::app::operation_script_runtime::ScriptInputSurface::Viewer,
            self.fs_frame_navigation_accepted(action, frame, continuation_committed),
        );
        frame.notices.extend(feedback);
        #[cfg(windows)]
        {
            action.detached_close_owner = result
                .detached_close_owner()
                .or(action.detached_close_owner);
        }
        if let crate::app::operation_script_runtime::ScriptRunResult::Fullscreen {
            action: script_action,
            ..
        } = result
        {
            action.merge_script_action(script_action, navigation_operation);
        }
    }

    pub(crate) fn run_assigned_image_action(
        &mut self,
        ctx: &egui::Context,
        press: crate::app::assigned_action::AssignedPress,
        phase: crate::app::assigned_action::RingScriptPhase,
    ) -> crate::app::assigned_action::AssignedOutcome {
        use crate::app::assigned_action::AssignedOutcome;
        let Some(idx) = self.fullscreen_idx else {
            return AssignedOutcome::Rejected("viewer closed");
        };
        if crate::app::operation_script_runtime::script_slot_number(press.action).is_some() {
            crate::logger::log(format!(
                "Noncanonical assigned script: {}",
                press.action.ini_name()
            ));
            return AssignedOutcome::Rejected("noncanonical script");
        }
        let video = matches!(
            press.surface,
            crate::app::assigned_action::AssignedSurface::EguiVideo
                | crate::app::assigned_action::AssignedSurface::Music
        );
        if !crate::assigned_route::action_screens(press.action).contains(&press.screen)
            || self.items.get(idx).is_none()
            || video != self.fullscreen_uses_video_ring_context(idx)
        {
            return AssignedOutcome::Rejected("viewer screen");
        }
        if !self.assigned_image_owner_allowed(
            ctx,
            idx,
            press.action,
            press.surface,
            self.assigned_remote_target(ctx, press).is_some(),
        ) || (video
            && !self.assigned_egui_video_owner_allowed(
                ctx,
                idx,
                press.action,
                self.assigned_remote_target(ctx, press).is_some(),
            ))
        {
            return AssignedOutcome::Rejected("keyboard owner");
        }
        // A rejected pointer assignment must leave the focused panel available
        // for editing. Physical keystrokes dismiss the menu in their own prelude;
        // slideshow settings focus is terminal for both paths.
        if self.fs_overflow_panel_state.is_open() {
            self.dismiss_fs_overflow_panel();
        }
        if press.repeat
            && if video {
                self.assigned_egui_video_rejects_repeat(idx, press.action)
            } else {
                image_action_rejects_repeat(press.action)
            }
        {
            return AssignedOutcome::Rejected("repeat");
        }
        let before_key = self
            .page_path_key(idx)
            .or_else(|| self.rating_path_key(idx));
        #[cfg(windows)]
        let before_video_audio_mode = self.video_audio_mode;
        let mut action = FsKeyAction::default();
        let accepted = if video {
            self.apply_assigned_egui_video_action(
                ctx,
                idx,
                press.action,
                if press.surface == crate::app::assigned_action::AssignedSurface::Music {
                    VideoKeyActionSurface::EguiMusic
                } else {
                    VideoKeyActionSurface::EguiVideo
                },
                &mut action,
                self.assigned_remote_target(ctx, press).is_some(),
            )
        } else if matches!(
            press.action,
            KeyAction::FsPageScrollOrTurnNext | KeyAction::FsPageScrollOrTurnPrev
        ) {
            self.apply_image_scroll_or_turn_action(
                ctx,
                press.action,
                &mut action,
                if press.repeat {
                    crate::keymap::PageTurnPressKind::AutoRepeat
                } else {
                    crate::keymap::PageTurnPressKind::InitialPress
                },
            )
        } else if matches!(
            press.action,
            KeyAction::FsStackJumpNext | KeyAction::FsStackJumpPrev
        ) && self.stack_showing_flat
        {
            self.apply_image_stack_jump_with(
                ctx,
                idx,
                press.action == KeyAction::FsStackJumpNext,
                |_| press.operation_id,
            );
            ImageActionResult::Executed
        } else {
            match self.apply_fullscreen_shared_key_action(ctx, idx, press.action, &mut action) {
                ImageActionResult::Unknown => self.apply_assigned_image_key_body(
                    ctx,
                    idx,
                    press.action,
                    &mut action,
                    self.assigned_remote_target(ctx, press).is_some(),
                ),
                result => result,
            }
        };
        match accepted {
            ImageActionResult::Unknown => return AssignedOutcome::Rejected("unknown action"),
            ImageActionResult::Rejected => return AssignedOutcome::Rejected("action admission"),
            ImageActionResult::Executed => {}
        }
        match self.fullscreen_idx {
            None => action.page_transition = FsKeyPageTransition::Closed,
            Some(current)
                if current != idx
                    || self
                        .page_path_key(current)
                        .or_else(|| self.rating_path_key(current))
                        != before_key =>
            {
                action.page_transition = FsKeyPageTransition::Rebased { idx: current }
            }
            _ => {}
        }
        #[cfg(windows)]
        if self.video_audio_mode != before_video_audio_mode && self.fullscreen_idx.is_some() {
            action.page_transition = FsKeyPageTransition::Rebased {
                idx: self.fullscreen_idx.unwrap(),
            };
        }
        match phase {
            crate::app::assigned_action::RingScriptPhase::DrawOwned => {
                AssignedOutcome::Fullscreen {
                    action,
                    operation_id: press.operation_id,
                }
            }
            crate::app::assigned_action::RingScriptPhase::BeforeRender => {
                AssignedOutcome::Executed {
                    navigation: None,
                    close_results: self.finish_fullscreen_key_action_with_operation(
                        ctx,
                        idx,
                        action,
                        press.operation_id,
                    ),
                }
            }
        }
    }

    pub(super) fn assigned_image_owner_allowed(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        key: KeyAction,
        surface: crate::app::assigned_action::AssignedSurface,
        remote_target: bool,
    ) -> bool {
        if remote_target {
            if self.assigned_edit_screen().is_some()
                || self.page_overview.session().is_some()
                || self.capture_region_selection.is_some()
                || self.any_modal_dialog_open_for_fullscreen_keys()
            {
                return false;
            }
        } else {
            // Producer ownership/focus is already resolved. Reuse the physical handler's
            // state-only prefix, without requiring a discrete keyboard edge for pointer input.
            if !matches!(
                self.resolve_fs_key_surface_route(ctx, idx).disposition,
                FsKeyDisposition::Continue(_)
            ) || self.ime_input_active(ctx)
                || ctx.text_edit_focused()
            {
                return false;
            }
            self.keyboard_owner_for_pass(ctx);
            if key == KeyAction::UndoLastAction {
                return self.edit_history_key_permit(ctx).is_some();
            }
            if crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
                return false;
            }
        }
        self.image_action_context_allowed(ctx, idx, key, surface, remote_target)
    }
    pub(super) fn image_action_context_allowed(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        key: KeyAction,
        surface: crate::app::assigned_action::AssignedSurface,
        remote_target: bool,
    ) -> bool {
        use KeyAction::*;
        if key == FsResetView {
            return self.fs_reset_view_input_allowed(ctx, idx, remote_target);
        }
        if matches!(
            key,
            HelpShowContextShortcuts
                | FsRefBoardPlaceImage
                | FsCopyExif
                | FsCopyFiles
                | FsCopyPath
                | FsCopyFileName
                | FsCopyImage
                | FsCopyEditedImage
                | FsCopyEditBundle
                | FsPasteEditBundle
                | FsOpenFolderInExplorer
                | FsMinimizeWindow
                | FsQuitApplication
                | FsOpenFavoritePicker
                | FsZoomModeToggle
                | FsCapture
                | FsAddToActiveBook
                | FsAddToCollectionTarget
                | FsExport
                | FsSnsSplitMode
                | FsCompareToggle
                | FsCompareCycle
                | FsCompareWipe
                | FsCompareDiff
                | FsBookBookmark
                | FsSeekStripToggle
                | FsDisplayMirrorToggle
                | VideoPlayPause
        ) && self.fs_context_menu_idx.is_some()
        {
            return false;
        }
        if (key == FsDisplayMirrorToggle
            || (key == VideoPlayPause
                && surface != crate::app::assigned_action::AssignedSurface::EguiVideo))
            && !remote_target
            && ctx.egui_wants_keyboard_input()
        {
            return false;
        }
        #[cfg(windows)]
        let normalize_nav = if remote_target {
            self.fs_music_view_active(idx)
                && self.music_normalize_modal_active(idx)
                && !self.music_bookmark_modal_open()
                && matches!(key, KeyAction::VideoPrevFile | KeyAction::VideoNextFile)
        } else {
            self.music_normalize_file_nav_allowed(ctx, idx, key)
        };
        #[cfg(not(windows))]
        let normalize_nav = false;
        if image_action_is_navigation(key)
            && !normalize_nav
            && self.fs_assignment_navigation_menu_presented(ctx, remote_target)
        {
            return false;
        }
        true
    }
    pub(super) fn fs_assignment_navigation_menu_presented(
        &mut self,
        ctx: &egui::Context,
        remote_target: bool,
    ) -> bool {
        if remote_target {
            self.fs_context_menu_idx.is_some()
                || self.spread_popup_open
                || self.fit_popup_open
                || self.fs_overflow_panel_state.is_open()
        } else {
            self.fs_navigation_front_menu_presented(ctx)
        }
    }

    pub(super) fn apply_assigned_image_key_body(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        key: KeyAction,
        action: &mut FsKeyAction,
        remote_target: bool,
    ) -> ImageActionResult {
        use KeyAction::*;
        let double = matches!(
            self.resolve_visible_spread_pair(fs_idx),
            SpreadPair::Double { .. }
        );
        if let Some((family, edit)) = crate::app::operation_script_grid::script_rating_key_edit(key)
        {
            return self
                .apply_fullscreen_shared_rating_edit(Some(fs_idx), family, edit)
                .into();
        }
        if let Some((_, model, label)) =
            crate::ai::model_catalog::direct_actions().find(|(a, _, _)| *a == key)
        {
            self.apply_fullscreen_ai_model_selection(fs_idx, model, label, "AI");
            return ImageActionResult::Executed;
        }
        if let Some((_, filter)) = FS_POST_FILTER_DIRECT_ACTIONS
            .iter()
            .find(|(a, _)| *a == key)
        {
            self.apply_fullscreen_post_filter_selection(
                fs_idx,
                *filter,
                "PF",
                ctx.pixels_per_point(),
            );
            return ImageActionResult::Executed;
        }
        const SLOTS: [KeyAction; 10] = [
            FsAdjustSlot1,
            FsAdjustSlot2,
            FsAdjustSlot3,
            FsAdjustSlot4,
            FsAdjustSlot5,
            FsAdjustSlot6,
            FsAdjustSlot7,
            FsAdjustSlot8,
            FsAdjustSlot9,
            FsAdjustSlot10,
        ];
        const DEFAULTS: [KeyAction; 10] = [
            FsAdjustSlotDefault1,
            FsAdjustSlotDefault2,
            FsAdjustSlotDefault3,
            FsAdjustSlotDefault4,
            FsAdjustSlotDefault5,
            FsAdjustSlotDefault6,
            FsAdjustSlotDefault7,
            FsAdjustSlotDefault8,
            FsAdjustSlotDefault9,
            FsAdjustSlotDefault10,
        ];
        if let Some(slot) = SLOTS.iter().position(|a| *a == key) {
            self.apply_slot_to_shortcut_pages(fs_idx, slot);
            return ImageActionResult::Executed;
        }
        if let Some(slot) = DEFAULTS.iter().position(|a| *a == key) {
            self.apply_image_default_slot_key(fs_idx, slot);
            return ImageActionResult::Executed;
        }
        if matches!(
            key,
            KeyAction::FsMinimizeWindow
                | KeyAction::FsQuitApplication
                | KeyAction::FsOpenFavoritePicker
                | KeyAction::FsZoomModeToggle
        ) {
            action.mouse_nav = self.execute_ring_command_key_action(ctx, key);
            return ImageActionResult::Executed;
        }
        if matches!(
            key,
            KeyAction::FsOpenFolderInExplorer
                | KeyAction::FsCopyEditBundle
                | KeyAction::FsPasteEditBundle
        ) {
            return self.execute_d2_key_action(ctx, key).is_ok().into();
        }
        match key {
            ToggleAlwaysOnTop => self.toggle_always_on_top(ctx, crate::app::ActionSurface::Viewer),
            ViewCvdSimToggle | ViewCvdSimCycle | ViewCvdSimProtan | ViewCvdSimDeutan
            | ViewCvdSimTritan | ViewCvdSimAchromat => {
                return ((remote_target || self.cvd_sim_shortcuts_allowed(ctx))
                    && self.execute_cvd_sim_action(ctx, key))
                .into();
            }
            ToggleOtherMediaPlayback => {
                if !(remote_target || self.cvd_sim_shortcuts_allowed(ctx))
                    || !self.saved_position_clear_shortcuts_allowed()
                {
                    return ImageActionResult::Rejected;
                }
                self.toggle_other_media_playback(ctx);
            }
            ClearVideoMediaMemory | ClearBookResumePositions => {
                if !self.saved_position_clear_shortcuts_allowed() {
                    return ImageActionResult::Rejected;
                }
                self.execute_saved_position_clear(key, crate::app::ActionSurface::Viewer);
            }
            UndoLastAction => {
                if !remote_target && self.edit_history_key_permit(ctx).is_none() {
                    return ImageActionResult::Rejected;
                }
                self.execute_meta_history_action(ctx, true, false);
            }
            HelpShowContextShortcuts => self.open_image_shortcuts_help(),
            FsFixedJumpNextNoRtl | FsFixedJumpPrevNoRtl => {
                if self.continuous_reading_active_for_idx(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                self.apply_image_fixed_jump_no_rtl_key(fs_idx, key == FsFixedJumpNextNoRtl, action);
            }
            FsStackJumpNext | FsStackJumpPrev => {
                if !self.stack_showing_flat {
                    return ImageActionResult::Rejected;
                }
                self.apply_image_stack_jump_with(ctx, fs_idx, key == FsStackJumpNext, |_| None);
            }
            FsContinuousScrollForward | FsContinuousScrollBack => {
                if !self.continuous_reading_active_for_idx(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                let delta = self.image_continuous_page_step(ctx, self.reading_flow.is_horizontal())
                    * if key == FsContinuousScrollForward {
                        1.0
                    } else {
                        -1.0
                    };
                self.scroll_vertical_reading_by(ctx, delta, crate::app::HistoryTrigger::UserChosen);
            }
            FsTogglePageAfterCoverAlone => self.apply_image_after_cover_key(ctx),
            FsToggleLastPageAlone => self.apply_image_last_alone_key(ctx),
            FsSeekStripToggle => {
                if !self.fullscreen_seek_overlay_allowed(fs_idx, false) {
                    return ImageActionResult::Rejected;
                }
                self.toggle_still_seek_strip_visible(ctx);
            }
            FsSpaceCheck => {
                if self.fs_entry_is_animated(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                self.apply_image_check_key(fs_idx);
            }
            FsRefBoardPlaceImage => return self.execute_copy_key_action(ctx, key).into(),
            FsCopyExif => self.copy_current_exif_to_clipboard(ctx),
            FsCompareCycle | FsCompareWipe | FsCompareDiff => {
                let view_allowed =
                    image_exclusive_key_allowed(key, self.fs_exclusive_view_active(fs_idx));
                self.show_continuous_reading_shortcut_noop(
                    ctx,
                    fs_idx,
                    view_allowed,
                    FsContinuousReadingUnavailableFeature::Comparison,
                );
                if !view_allowed || self.continuous_reading_active_for_idx(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                match key {
                    FsCompareCycle => self.toggle_compare_pinned_view(ctx, fs_idx),
                    FsCompareWipe => self.toggle_compare_wipe_mode(ctx, fs_idx),
                    _ => self.toggle_compare_diff_mode(ctx, fs_idx),
                }
            }
            FsImageAnalysis => {
                let view_allowed =
                    image_exclusive_key_allowed(key, self.fs_exclusive_view_active(fs_idx));
                let continuous_blocked = self.show_continuous_reading_shortcut_noop(
                    ctx,
                    fs_idx,
                    view_allowed,
                    FsContinuousReadingUnavailableFeature::ImageAnalysis,
                );
                if double || !view_allowed || continuous_blocked {
                    return ImageActionResult::Rejected;
                }
                self.apply_image_analysis_key(ctx);
            }
            FsFisheyeIn | FsFisheyeOut => self.apply_image_fisheye_key(
                ctx,
                fs_idx,
                if key == FsFisheyeIn { 1.0 } else { -1.0 },
            ),
            FsPlaneTiltReset => self.reset_plane_tilt(ctx),
            FsResetView => return self.reset_fs_view_for_input(ctx, fs_idx, false).into(),
            FsLoupeLockToggle => {
                if !image_exclusive_key_allowed(key, self.fs_exclusive_view_active(fs_idx)) {
                    return ImageActionResult::Rejected;
                }
                if self.analysis_mode && !double {
                    self.apply_image_analysis_grid_key();
                } else if !self.still_adjustment_blocks_actions() {
                    self.toggle_fs_loupe_lock();
                } else {
                    return ImageActionResult::Rejected;
                }
            }
            FsEraseMode | FsLocalAdjustMode | FsConcealMode | FsTextMode | FsSnsSplitMode => {
                let image_edit_unavailable = self
                    .detached_viewer_image_edit_tools_disabled_reason()
                    .is_some();
                // E reports continuous-reading unavailability before the tool and
                // animation gates; the other editing keys report it in their bodies.
                if key == FsEraseMode
                    && !image_edit_unavailable
                    && self.show_continuous_reading_shortcut_noop(
                        ctx,
                        fs_idx,
                        true,
                        FsContinuousReadingUnavailableFeature::Erase,
                    )
                {
                    return ImageActionResult::Rejected;
                }
                let tool = match key {
                    FsEraseMode => PageEditTool::Erase,
                    FsLocalAdjustMode => PageEditTool::LocalAdjustment,
                    FsConcealMode => PageEditTool::Conceal,
                    FsTextMode => PageEditTool::Text,
                    _ => PageEditTool::SnsSplit,
                };
                if !self.image_edit_key_allowed(tool) || self.fs_entry_is_animated(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                match key {
                    FsEraseMode => {
                        self.apply_image_erase_key(ctx, fs_idx, image_edit_unavailable);
                    }
                    FsLocalAdjustMode => {
                        self.apply_image_local_adjust_key(ctx, fs_idx, image_edit_unavailable)
                    }
                    FsConcealMode => {
                        self.apply_image_conceal_key(ctx, fs_idx, image_edit_unavailable)
                    }
                    FsTextMode => self.apply_image_text_key(ctx, fs_idx, image_edit_unavailable),
                    _ => self.apply_image_sns_split_key(ctx, fs_idx, image_edit_unavailable),
                }
            }
            FsBookBookmark => self.add_current_book_bookmark(fs_idx),
            FsSpreadSplitLtr | FsSpreadSplitRtl | FsViewLandscapeSplit => {
                let (view, spread, number) = match key {
                    FsSpreadSplitLtr => (None, Some(SpreadMode::SplitLtr), 8),
                    FsSpreadSplitRtl => (None, Some(SpreadMode::SplitRtl), 9),
                    _ => (Some(FullscreenViewMode::LandscapeSplit), None, 9),
                };
                return self
                    .apply_fullscreen_shared_spread_actions(
                        ctx, fs_idx, view, spread, number, action,
                    )
                    .into();
            }
            FsReadingFlowCycle => {
                if !self.continuous_reading_supported_idx(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                self.apply_image_reading_flow_key(ctx, fs_idx);
            }
            FsPageScrollUp | FsPageScrollDown | FsPageScrollLeft | FsPageScrollRight
            | FsPageNScrollNext | FsPageNScrollPrev => {
                if !self.fs_in_page_scroll_surface() || self.fs_overflow_panel_state.is_open() {
                    return ImageActionResult::Rejected;
                }
                self.apply_fs_page_scroll_key(ctx, key);
            }
            FsPageScrollOrTurnNext | FsPageScrollOrTurnPrev => {
                return self.apply_image_scroll_or_turn_action(
                    ctx,
                    key,
                    action,
                    crate::keymap::PageTurnPressKind::InitialPress,
                );
            }
            FsAiModelNext | FsAiModelPrev => {
                self.apply_image_ai_cycle_key(fs_idx, key == FsAiModelPrev)
            }
            FsAiModelReset => self.reset_fullscreen_ai_models(fs_idx),
            FsMangaScopeCycle | FsMangaScaleCycle => {
                self.apply_manga_key_action(ctx, fs_idx, key);
            }
            FsDenoiseCycle => self.apply_image_denoise_key(fs_idx),
            FsPostFilterNext | FsPostFilterPrev | FsPostFilterReset => self
                .apply_image_filter_cycle_key(
                    ctx,
                    fs_idx,
                    key == FsPostFilterPrev,
                    key == FsPostFilterReset,
                ),
            FsPostFilterPseudoColor4 | FsPostFilterPseudoColorSkin => self
                .apply_fullscreen_colorize_selection(
                    fs_idx,
                    if key == FsPostFilterPseudoColor4 {
                        crate::colorize::ColorizePalette::Legacy4Color
                    } else {
                        crate::colorize::ColorizePalette::LegacySkin
                    },
                    "カラー化",
                ),
            FsAdjustCopyGlobalDefaultToFavorite => {
                self.apply_image_copy_default_key(fs_idx);
            }
            FsClearAdjust => self.clear_shortcut_page_params(fs_idx),
            FsApplyErase1 | FsApplyErase2 | FsApplyConceal1 | FsApplyConceal2
            | FsDeleteEraseMask | FsDeleteConcealMask => {
                if !self.image_mask_slot_key_permit(
                    ctx,
                    self.detached_viewer_image_edit_tools_disabled_reason()
                        .is_some(),
                ) {
                    return ImageActionResult::Rejected;
                }
                match key {
                    FsApplyErase1 => self.apply_slot_in_viewing_mode(ctx, 1),
                    FsApplyErase2 => self.apply_slot_in_viewing_mode(ctx, 2),
                    FsApplyConceal1 => self.apply_conceal_slot_in_viewing_mode(1),
                    FsApplyConceal2 => self.apply_conceal_slot_in_viewing_mode(2),
                    FsDeleteEraseMask => self.delete_erase_mask_in_viewing_mode(),
                    _ => self.delete_conceal_mask_in_viewing_mode(),
                }
            }
            FsDisplayMirrorToggle => {
                self.toggle_display_mirror(ctx, crate::app::DisplayMirrorSource::Key);
            }
            FsPanorama => {
                if self.show_continuous_reading_shortcut_noop(
                    ctx,
                    fs_idx,
                    true,
                    FsContinuousReadingUnavailableFeature::Panorama,
                ) || !self.panorama_entry_allowed(fs_idx, double)
                {
                    return ImageActionResult::Rejected;
                }
                self.toggle_panorama_mode(fs_idx);
            }
            FsPanoramaProjection => {
                if !self.is_panorama_mode_active(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                self.apply_image_projection_key(ctx);
            }
            VideoPlayPause => {
                if !self.fs_entry_is_animated(fs_idx) {
                    return ImageActionResult::Rejected;
                }
                return self
                    .fs_cache
                    .get_mut(&fs_idx)
                    .is_some_and(|entry| entry.toggle_animation(ctx.input(|i| i.time)))
                    .into();
            }
            FsExport => {
                if self.show_continuous_reading_shortcut_noop(
                    ctx,
                    fs_idx,
                    true,
                    FsContinuousReadingUnavailableFeature::Export,
                ) {
                    return ImageActionResult::Rejected;
                }
                self.open_export_dialog_for_current(ctx, fs_idx);
            }
            _ => return ImageActionResult::Unknown,
        }
        ImageActionResult::Executed
    }
    pub(super) fn apply_image_reading_flow_key(&mut self, ctx: &egui::Context, fs_idx: usize) {
        let flow = self.reading_flow.next();
        self.set_reading_flow_for_fullscreen(ctx, fs_idx, flow);
        if self.reading_flow == flow {
            self.show_feedback_toast(
                self.keymap
                    .ui_colon_label(flow.label(), KeyAction::FsReadingFlowCycle),
            );
        }
    }
    pub(super) fn apply_image_denoise_key(&mut self, fs_idx: usize) {
        if !self.settings.ai_feature_mode.allows_denoise() {
            self.show_feedback_warning(format!(
                "{}\nAI 機能: {}",
                self.keymap
                    .ui_colon_label("デノイズ無効", KeyAction::FsDenoiseCycle),
                self.settings.ai_feature_mode.label()
            ));
        } else {
            let enabled = self.effective_params(fs_idx).denoise_model.is_none();
            let next = enabled.then(|| crate::ai::ModelKind::DenoiseRealplksr.as_str().to_owned());
            let outcome = self.apply_adjust_shortcut_edit(
                fs_idx,
                "AI デノイズの切替".to_owned(),
                |params| params.denoise_model = next.clone(),
            );
            self.show_feedback_toast(outcome.toast(
                crate::app::ShortcutAdjustToast::Value,
                |scope| {
                    self.keymap.ui_colon_label(
                        &format!("{scope}デノイズ {}", if enabled { "ON" } else { "OFF" }),
                        KeyAction::FsDenoiseCycle,
                    )
                },
            ));
        }
    }
    pub(super) fn apply_image_ai_cycle_key(&mut self, fs_idx: usize, key_u_shift: bool) {
        let items = crate::adjustment::upscale_menu_items_with_users(
            self.settings.ai_feature_mode,
            &self.settings.upscale_select_slots,
            &self.upscale_user_options(),
        );
        let cur = items.iter().position(|(_, k)| {
            match (k, self.effective_params(fs_idx).upscale_model.as_deref()) {
                (None, None) => true,
                (Some(a), Some(b)) => a == b,
                _ => false,
            }
        });
        // 制限モードでは保存済みモデルを潰さない:
        //   - Disabled は「なし」のみ (= items.len() <= 1) で循環の意味が無い。
        //   - 保存済みモデルがこの AI モードのメニューに無い (cur=None) ときは、
        //     そのモデルは隠れて保持されているだけ。U で None / 別モデルに上書きすると
        //     full モードへ戻したときに選択が失われるため、変更せず維持する。
        if items.len() <= 1 || cur.is_none() {
            self.show_feedback_warning(format!(
                "{}\nこの AI モード ({}) では変更しません (保存済み選択を維持)",
                self.keymap.ui_colon_label(
                    "アップスケール",
                    if key_u_shift {
                        KeyAction::FsAiModelPrev
                    } else {
                        KeyAction::FsAiModelNext
                    }
                ),
                self.settings.ai_feature_mode.label()
            ));
        } else {
            let cur = cur.unwrap_or(0);
            let next = if key_u_shift {
                (cur + items.len() - 1) % items.len()
            } else {
                (cur + 1) % items.len()
            };
            let (label, key) = &items[next];
            let shortcut = self
                .keymap
                .ui_chord_label(if key_u_shift {
                    KeyAction::FsAiModelPrev
                } else {
                    KeyAction::FsAiModelNext
                })
                .unwrap_or_default();
            self.apply_fullscreen_ai_model_selection(fs_idx, key.as_deref(), label, &shortcut);
        }
    }
    pub(super) fn apply_image_filter_cycle_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        key_t_shift: bool,
        key_t_alt: bool,
    ) {
        let all = PostFilter::ALL;
        let cur = all
            .iter()
            .position(|f| *f == self.effective_params(fs_idx).post_filter)
            .unwrap_or(0);
        let next_idx = if key_t_alt {
            0
        } else if key_t_shift {
            (cur + all.len() - 1) % all.len()
        } else {
            (cur + 1) % all.len()
        };
        let next = all[next_idx];
        let shortcut = self
            .keymap
            .ui_chord_label(if key_t_alt {
                KeyAction::FsPostFilterReset
            } else if key_t_shift {
                KeyAction::FsPostFilterPrev
            } else {
                KeyAction::FsPostFilterNext
            })
            .unwrap_or_default();
        self.apply_fullscreen_post_filter_selection(
            fs_idx,
            next,
            &shortcut,
            ctx.pixels_per_point(),
        );
    }
    pub(super) fn apply_image_check_key(&mut self, fs_idx: usize) {
        if self.slideshow_playing {
            self.stop_slideshow_by_user();
        } else {
            match self.items.get(fs_idx) {
                Some(GridItem::Image(_))
                | Some(GridItem::ZipImage { .. })
                | Some(GridItem::PdfPage { .. }) => {
                    if self.checked.contains(&fs_idx) {
                        self.checked.remove(&fs_idx);
                    } else {
                        self.checked.insert(fs_idx);
                    }
                }
                _ => {}
            }
        }
    }
    pub(super) fn apply_image_analysis_key(&mut self, ctx: &egui::Context) {
        if !self.analysis_mode && self.adjustment_mode.is_open() {
            crate::ime_focus::record_side_panel_close(
                ctx,
                "ui_fullscreen::handle_fs_key_input:FsImageAnalysis",
            );
        }
        self.toggle_analysis_mode();
    }
    pub(super) fn apply_image_projection_key(&mut self, ctx: &egui::Context) {
        self.cycle_panorama_projection();
        ctx.request_repaint();
    }
    pub(super) fn apply_image_analysis_grid_key(&mut self) {
        self.analysis_mosaic_grid = !self.analysis_mosaic_grid;
        if self.analysis_mosaic_grid {
            self.analysis_guide_drag = None;
        }
    }
    pub(super) fn apply_image_after_cover_key(&mut self, ctx: &egui::Context) {
        let mut preferences = self.page_alone_preferences;
        preferences.after_cover = preferences
            .after_cover
            .toggled(self.settings.page_after_cover_alone_enabled);
        self.set_page_alone_preferences_for_fullscreen(ctx, preferences);
    }
    pub(super) fn apply_image_last_alone_key(&mut self, ctx: &egui::Context) {
        let mut preferences = self.page_alone_preferences;
        preferences.last = preferences
            .last
            .toggled(self.settings.last_page_alone_enabled);
        self.set_page_alone_preferences_for_fullscreen(ctx, preferences);
    }
    pub(super) fn apply_image_default_slot_key(&mut self, fs_idx: usize, slot_idx: usize) {
        let pages = self.shortcut_adjust_pages(fs_idx);
        let key_label = crate::adjustment::slot_key_label(slot_idx);
        self.capture_adjust_full(format!("スロット{key_label}を標準に適用"), |app| {
            app.apply_slot_to_default_scope_for(&pages, slot_idx)
        });
    }
    pub(super) fn apply_image_fisheye_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        notches: f32,
    ) {
        let full_rect = ctx.content_rect();
        let seek_geometry = self.still_seek_geometry_for_idx(full_rect, fs_idx, false);
        let canvas =
            self.fullscreen_media_rect_with_geometry(full_rect, fs_idx, false, seek_geometry);
        let cover = self.plane_cover_input_for_canvas(ctx, canvas);
        if let Some(input) = self.plane_view_wheel_input(
            canvas,
            None,
            notches,
            self.fs_zoom,
            self.fs_pan,
            self.plane_view_pose(),
            cover,
        ) {
            let outcome = crate::plane_view::plane_view_wheel_transition(input);
            self.apply_plane_view_outcome(ctx, outcome);
        }
    }
    pub(super) fn apply_image_erase_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        image_edit_unavailable: bool,
    ) {
        if self.erase_mode {
            // 2回目のE: inpaint実行
            self.execute_erase_inpaint(ctx, fs_idx);
        } else if image_edit_unavailable {
            self.show_fullscreen_nav_noop(ctx, FsNavNoOpReason::DetachedEditUnavailable, false);
        } else {
            // 1回目のE: マスクモード開始
            self.enter_erase_mode(fs_idx);
        }
    }
    pub(super) fn apply_image_local_adjust_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        image_edit_unavailable: bool,
    ) {
        if image_edit_unavailable {
            self.show_fullscreen_nav_noop(ctx, FsNavNoOpReason::DetachedEditUnavailable, false);
        } else if !self.show_continuous_reading_shortcut_noop(
            ctx,
            fs_idx,
            true,
            FsContinuousReadingUnavailableFeature::LocalAdjust,
        ) {
            self.enter_local_adjust_mode(ctx);
        }
    }
    pub(super) fn apply_image_conceal_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        image_edit_unavailable: bool,
    ) {
        if image_edit_unavailable {
            self.show_fullscreen_nav_noop(ctx, FsNavNoOpReason::DetachedEditUnavailable, false);
        } else if !self.show_continuous_reading_shortcut_noop(
            ctx,
            fs_idx,
            true,
            FsContinuousReadingUnavailableFeature::Conceal,
        ) {
            self.enter_conceal_mode(ctx, fs_idx);
        }
    }
    pub(super) fn apply_image_text_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        image_edit_unavailable: bool,
    ) {
        if image_edit_unavailable {
            self.show_fullscreen_nav_noop(ctx, FsNavNoOpReason::DetachedEditUnavailable, false);
        } else if !self.show_continuous_reading_shortcut_noop(
            ctx,
            fs_idx,
            true,
            FsContinuousReadingUnavailableFeature::Text,
        ) {
            self.enter_text_mode(fs_idx);
        }
    }
    pub(super) fn apply_image_sns_split_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        image_edit_unavailable: bool,
    ) {
        if image_edit_unavailable {
            self.show_fullscreen_nav_noop(ctx, FsNavNoOpReason::DetachedEditUnavailable, false);
        } else if !self.show_continuous_reading_shortcut_noop(
            ctx,
            fs_idx,
            true,
            FsContinuousReadingUnavailableFeature::SnsSplit,
        ) && self.fullscreen_edit_mode_entry_allowed(fs_idx)
        {
            if let Err(error) = self.enter_sns_split_mode(fs_idx) {
                self.show_feedback_error(error.message().to_string());
            }
        }
    }
    pub(super) fn apply_image_fixed_jump_no_rtl_key(
        &mut self,
        fs_idx: usize,
        forward: bool,
        action: &mut FsKeyAction,
    ) {
        let target = self.fullscreen_large_jump_target(fs_idx, forward);
        self.apply_image_jump_target(target, forward, action);
    }
    pub(super) fn apply_image_jump_target(
        &mut self,
        target: Option<usize>,
        forward: bool,
        action: &mut FsKeyAction,
    ) {
        if let Some(new_idx) = target {
            action.jump_to = Some(new_idx);
        } else {
            self.fs_boundary_hint = Some(FsBoundaryHint::Edge {
                scope: crate::ui_fullscreen::FsBoundaryEdgeScope::Page,
                at_end: forward,
                at: std::time::Instant::now(),
            });
        }
    }
    pub(super) fn apply_image_stack_jump_with(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        stack_jump_next: bool,
        operation: impl Fn(&App) -> Option<ViewerOperationId>,
    ) {
        if self.page_turn_barrier_active() {
            if let Some(target) = self
                .stack_view
                .as_ref()
                .and_then(|view| view.stack_jump_target(fs_idx, stack_jump_next))
            {
                let operation = operation(self);
                self.page_turn_defer_navigation(
                    ctx,
                    target,
                    None,
                    crate::fs_page_load_scheduler::FsPageLoadContract::Sequential,
                    operation,
                );
            }
        } else {
            if self.stack_jump(ctx, stack_jump_next) {
                let operation = self
                    .settings
                    .page_turn_animation_enabled
                    .then(|| operation(self))
                    .flatten();
                self.page_turn_excluded_navigation_with_operation(
                    ctx,
                    "nonadjacent_stack_jump",
                    operation,
                );
            }
        }
    }
    pub(super) fn image_continuous_page_step(&self, ctx: &egui::Context, horizontal: bool) -> f32 {
        let viewport = ctx.content_rect();
        (if horizontal {
            viewport.width()
        } else {
            viewport.height()
        }) * VERTICAL_READING_PAGE_SCROLL_FRAC
    }
    pub(super) fn apply_image_copy_default_key(&mut self, idx: usize) {
        let pages = self.shortcut_adjust_pages(idx);
        self.copy_global_default_to_favorite_for(&pages);
    }
    pub(super) fn image_edit_key_allowed(&self, tool: PageEditTool) -> bool {
        !self.analysis_mode
            && !self.still_adjustment_blocks_actions()
            && self.page_edit_tool_entry_allowed(tool)
    }
    fn apply_image_scroll_or_turn_action(
        &mut self,
        ctx: &egui::Context,
        key: KeyAction,
        action: &mut FsKeyAction,
        kind: crate::keymap::PageTurnPressKind,
    ) -> ImageActionResult {
        if !self.fs_in_page_scroll_surface() || self.fs_overflow_panel_state.is_open() {
            return ImageActionResult::Rejected;
        }
        action.page_nav =
            self.fs_page_scroll_or_turn_key(ctx, key == KeyAction::FsPageScrollOrTurnNext, kind);
        ImageActionResult::Executed
    }
    pub(super) fn open_image_shortcuts_help(&mut self) {
        self.show_context_shortcuts_help = true;
    }
    pub(super) fn image_mask_slot_key_permit(
        &mut self,
        ctx: &egui::Context,
        unavailable: bool,
    ) -> bool {
        if unavailable {
            self.show_fullscreen_nav_noop(ctx, FsNavNoOpReason::DetachedEditUnavailable, false);
        }
        !unavailable
    }
}

pub(super) fn image_exclusive_key_allowed(
    key: KeyAction,
    exclusive: Option<crate::fs_exclusive_view::ExclusiveViewKind>,
) -> bool {
    match key {
        KeyAction::FsImageAnalysis
        | KeyAction::FsLoupeLockToggle
        | KeyAction::FsCompareToggle
        | KeyAction::FsCompareCycle
        | KeyAction::FsCompareWipe
        | KeyAction::FsCompareDiff => exclusive.is_none(),
        _ => true,
    }
}
