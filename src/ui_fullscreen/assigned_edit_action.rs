//! Resolved edit actions execute on the mounted editor; no request survives a pass.
use super::*;
use crate::app::assigned_action::{AssignedOutcome, AssignedPress, RingScriptPhase};
use crate::keymap::OperationScreenId as Screen;

impl App {
    pub(crate) fn assigned_edit_screen(&self) -> Option<Screen> {
        if self.erase_mode {
            Some(Screen::Erase)
        } else if self.text_mode {
            Some(Screen::Text)
        } else if self.conceal_mode {
            Some(Screen::Conceal)
        } else if self.local_adjust_mode {
            Some(Screen::LocalAdjust)
        } else if self.export_crop_mode {
            Some(Screen::Crop)
        } else if self.sns_split.is_some() {
            Some(Screen::SnsSplit)
        } else {
            None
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
        let key = press.action;
        self.keyboard_owner_for_pass(ctx);
        if !crate::assigned_route::action_screens(key).contains(&screen) {
            return AssignedOutcome::Rejected("not for editor");
        }
        if self.any_modal_dialog_open_for_fullscreen_keys() || self.ime_input_active(ctx) {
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
        if (history && self.edit_history_key_permit(ctx).is_none())
            || (!history
                && self
                    .keyboard_owner_for_pass(ctx)
                    .blocks_legacy_keymap_shortcuts())
        {
            return AssignedOutcome::Rejected("keyboard owner");
        }
        let blocked = match screen {
            Screen::Erase => self.erase_input_blocked(),
            Screen::Conceal => self.conceal_input_blocked(),
            Screen::LocalAdjust => self.local_adjust_mask_input_blocked(),
            _ => self.book_structural_op.is_some(),
        };
        if screen == Screen::Erase {
            let drawing = self.erase_drawing_in_progress();
            self.erase_preview_hold.read_before_keys(
                ctx,
                &self.keymap,
                KeyAction::ErasePreviewHold,
                drawing,
            );
        } else if screen == Screen::Conceal {
            let drawing = self.conceal_drawing_in_progress();
            self.conceal_preview_hold.read_before_keys(
                ctx,
                &self.keymap,
                KeyAction::ConcealPreviewHold,
                drawing,
            );
        }
        if blocked {
            return AssignedOutcome::Rejected("editor blocked");
        }
        match screen {
            Screen::Crop if key != KeyAction::HelpShowContextShortcuts => {
                self.service_export_crop_drag(ctx, idx, &Default::default())
            }
            Screen::SnsSplit => {
                if let Some(error) = self.sns_split_rotation_error(idx) {
                    self.reset_sns_split_mode();
                    self.show_feedback_error(error.message().to_string());
                    return AssignedOutcome::Rejected("SNS rotation");
                }
                if key != KeyAction::HelpShowContextShortcuts {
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
            if key == KeyAction::LaToolBucket && ctx.egui_wants_keyboard_input() {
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
