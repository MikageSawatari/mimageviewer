//! Resolved edit actions execute on the mounted editor; no request survives a pass.
use super::*;
use crate::app::assigned_action::{AssignedOutcome, AssignedPress, RingScriptPhase};
use crate::keymap::OperationScreenId as Screen;

impl App {
    pub(crate) fn edit_screen_from_flags(flags: [bool; 6]) -> Option<Screen> {
        [
            Screen::Erase,
            Screen::Text,
            Screen::Conceal,
            Screen::LocalAdjust,
            Screen::Crop,
            Screen::SnsSplit,
        ]
        .into_iter()
        .zip(flags)
        .find_map(|(screen, active)| active.then_some(screen))
    }
    pub(crate) fn assigned_edit_screen(&self) -> Option<Screen> {
        if !self.page_edit_tools_owned_by_projected_context() {
            return None;
        }
        Self::edit_screen_from_flags([
            self.erase_mode,
            self.text_mode,
            self.conceal_mode,
            self.local_adjust_mode,
            self.export_crop_mode,
            self.sns_split.is_some(),
        ])
    }
    pub(crate) fn prepare_edit_key_pass(&mut self, ctx: &egui::Context) {
        let screen = if self.erase_mode {
            Screen::Erase
        } else if self.conceal_mode {
            Screen::Conceal
        } else {
            return;
        };
        let id = egui::Id::unique((
            "edit-preview-before-keys",
            screen,
            self.edit_request_owner_context(),
            ctx.viewport_id(),
        ));
        let pass = ctx.cumulative_pass_nr();
        if ctx.data_mut(|d| {
            let done = d.get_temp::<u64>(id) == Some(pass);
            d.insert_temp(id, pass);
            done
        }) {
            return;
        }
        if self.erase_mode {
            let drawing = self.erase_drawing_in_progress();
            self.erase_preview_hold.read_before_keys(
                ctx,
                &self.keymap,
                KeyAction::ErasePreviewHold,
                drawing,
            );
        } else if self.conceal_mode {
            let drawing = self.conceal_drawing_in_progress();
            self.conceal_preview_hold.read_before_keys(
                ctx,
                &self.keymap,
                KeyAction::ConcealPreviewHold,
                drawing,
            );
        }
    }

    pub(crate) fn run_assigned_edit_action(
        &mut self,
        ctx: &egui::Context,
        press: AssignedPress,
        screen: Screen,
        _phase: RingScriptPhase,
    ) -> AssignedOutcome {
        if self.assigned_edit_screen() != Some(screen) || press.screen != screen {
            return AssignedOutcome::Rejected("editor changed");
        }
        let Some(idx) = self.fullscreen_idx else {
            return AssignedOutcome::Rejected("viewer closed");
        };
        let remote_viewport = self.assigned_remote_target(ctx, press);
        let remote_target = remote_viewport.is_some();
        if remote_viewport.is_some_and(|target| {
            self.page_overview.session().is_some()
                || self.capture_region_selection.is_some()
                || (self.fs_overflow_panel_state == FsOverflowPanelState::Slideshow
                    && ctx.memory(|memory| memory.focused_in(target).is_some()))
        }) {
            return AssignedOutcome::Rejected("edit foreground surface");
        }
        if !self.page_edit_tools_owned_by_projected_context()
            || (!remote_target
                && !matches!(
                    self.resolve_fs_key_surface_route(ctx, idx).disposition,
                    FsKeyDisposition::Terminal(FsKeyPrefixOwner::OverlayEdit(_))
                ))
        {
            return AssignedOutcome::Rejected("edit owner or foreground surface");
        }
        let key = press.action;
        if !remote_target {
            self.keyboard_owner_for_pass(ctx);
        }
        if !crate::assigned_route::action_screens(key).contains(&screen) {
            return AssignedOutcome::Rejected("not for editor");
        }
        if self.any_modal_dialog_open_for_fullscreen_keys()
            || (!remote_target && self.ime_input_active(ctx))
        {
            return AssignedOutcome::Rejected("modal or IME");
        }
        let history = matches!(
            key,
            KeyAction::EraseUndo
                | KeyAction::EraseRedo
                | KeyAction::ConcealUndo
                | KeyAction::ConcealRedo
                | KeyAction::TextUndo
                | KeyAction::TextRedo
                | KeyAction::UndoLastAction
        );
        if !remote_target
            && ((history && self.edit_history_key_permit(ctx).is_none())
                || (!history
                    && self
                        .keyboard_owner_for_pass(ctx)
                        .blocks_legacy_keymap_shortcuts()))
        {
            return AssignedOutcome::Rejected("keyboard owner");
        }
        let blocked = match screen {
            Screen::Erase => self.erase_input_blocked(),
            Screen::Conceal => self.conceal_input_blocked(),
            Screen::LocalAdjust => self.local_adjust_mask_input_blocked(),
            _ => self.book_structural_op.is_some(),
        };
        // Physical holds and drag releases belong to the target's drawing pass.
        // A mounted command must not sample the dispatching viewport's input.
        if !remote_target {
            self.prepare_edit_key_pass(ctx);
        }
        if blocked {
            return AssignedOutcome::Rejected("editor blocked");
        }
        match screen {
            Screen::Crop if !remote_target && key != KeyAction::HelpShowContextShortcuts => {
                self.service_export_crop_drag(ctx, idx, &Default::default())
            }
            Screen::SnsSplit => {
                if let Some(error) = self.sns_split_rotation_error(idx) {
                    self.reset_sns_split_mode();
                    self.show_feedback_error(error.message().to_string());
                    return AssignedOutcome::Executed {
                        navigation: None,
                        close_results: crate::app::ViewerCloseResults::default(),
                    };
                }
                if !remote_target && key != KeyAction::HelpShowContextShortcuts {
                    self.service_sns_split_drag(ctx, &Default::default());
                }
            }
            _ => {}
        }
        if key == KeyAction::HelpShowContextShortcuts {
            if press.repeat {
                return AssignedOutcome::Rejected("help repeat");
            }
            if matches!(screen, Screen::Text | Screen::LocalAdjust)
                && !remote_target
                && ctx.egui_wants_keyboard_input()
            {
                return AssignedOutcome::Rejected("editor focus");
            }
            self.show_context_shortcuts_help = true;
        } else if key == KeyAction::UndoLastAction && screen == Screen::LocalAdjust {
            // Fixed polygon Ctrl+Z precedes meta history in the physical-key path.
            // UndoLastAction itself is the resolved meta operation, not that fixed chord.
            self.execute_meta_history_action(ctx, true, false);
        } else {
            if key == KeyAction::LaToolBucket && !remote_target && ctx.egui_wants_keyboard_input() {
                return AssignedOutcome::Rejected("bucket focus");
            }
            let result = match screen {
                Screen::Erase => self.apply_erase_key_action(ctx, idx, key),
                Screen::Conceal => self.apply_conceal_key_action(ctx, idx, key),
                Screen::Crop => self.apply_crop_key_action(ctx, idx, key),
                Screen::SnsSplit => self.apply_sns_split_key_action(ctx, idx, key),
                Screen::Text => self.apply_text_key_action(ctx, idx, key),
                Screen::LocalAdjust => self.apply_local_adjust_key_action(ctx, idx, key),
                _ => return AssignedOutcome::Rejected("not an editor"),
            };
            if result == crate::ui_erase::EditActionBodyOutcome::NotForScreen {
                return AssignedOutcome::Rejected("edit body unavailable");
            }
        }
        AssignedOutcome::Executed {
            navigation: None,
            close_results: crate::app::ViewerCloseResults::default(),
        }
    }
}
