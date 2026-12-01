//! Missing remembered A/B location confirmation, shared with headless UI tests.

use eframe::egui;
use std::path::Path;

#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuickFolderMissingAction {
    #[default]
    None,
    Move,
    Cancel,
}

#[doc(hidden)]
pub fn draw_quick_folder_missing_dialog(
    ctx: &egui::Context,
    slot_label: &str,
    remembered: &Path,
    parent: &Path,
    enter: bool,
    escape: bool,
) -> QuickFolderMissingAction {
    let mut open = true;
    let mut action = QuickFolderMissingAction::None;
    let ime_keyboard_click = crate::ime_focus::ime_input_active(ctx)
        && ctx.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    let width = 560.0_f32.min((ctx.content_rect().width() - 120.0).max(1.0));
    // The ordinary Window inherits both OS-resolved theme styles from os_theme.
    egui::Window::new(format!("{slot_label} の場所が見つかりません"))
        .id(egui::Id::unique("quick_folder_missing"))
        // Centered so the folder bar (A/B buttons and the current location) stays visible
        // behind the prompt (user, 2026-12-02). A pivot keeps the window draggable, unlike anchor().
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .default_width(width)
        .max_width(width)
        .default_height((ctx.content_rect().height() - 80.0).max(1.0))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            let footer =
                super::startup_dialog_footer_height(ui, &["上の階層へ移る", "キャンセル"], 8.0);
            super::startup_dialog_scroll_body(ui, "quick_folder_missing_body", footer, |ui| {
                ui.label(format!("{slot_label} の記憶した場所が見つかりません。"));
                ui.add(egui::Label::new(remembered.to_string_lossy()).wrap());
                ui.add_space(8.0);
                ui.label(format!(
                    "上の階層へ移ると、{slot_label} の記憶した場所をこの場所に変更します。"
                ));
                ui.add(egui::Label::new(parent.to_string_lossy()).wrap());
                ui.add_space(8.0);
                ui.label("キャンセルすると今の場所のままで、記憶した場所も残します。");
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let primary = egui::Button::new(
                    egui::RichText::new("上の階層へ移る")
                        .color(ui.visuals().selection.stroke.color),
                )
                .fill(ui.visuals().selection.bg_fill);
                let confirm = ui.add(primary).on_hover_text("Enter");
                let cancel = ui.button("キャンセル").on_hover_text("Esc");
                let confirm_clicked = confirm.clicked_by(egui::PointerButton::Primary)
                    || (confirm.clicked() && !ime_keyboard_click);
                let cancel_clicked = cancel.clicked_by(egui::PointerButton::Primary)
                    || (cancel.clicked() && !ime_keyboard_click && !enter);
                if cancel_clicked || escape {
                    action = QuickFolderMissingAction::Cancel;
                } else if confirm_clicked || enter {
                    action = QuickFolderMissingAction::Move;
                }
            });
        });
    if !open || escape {
        action = QuickFolderMissingAction::Cancel;
    }
    action
}

impl crate::app::App {
    pub(crate) fn show_quick_folder_missing_dialog(&mut self, ctx: &egui::Context) {
        if self.quick_folder_missing_prompt.is_none() {
            return;
        }
        let enter = self.dialog_enter_pressed(ctx);
        let escape = self.dialog_escape_pressed(ctx);
        let Some(prompt) = self.quick_folder_missing_prompt.as_ref() else {
            return;
        };
        let action = draw_quick_folder_missing_dialog(
            ctx,
            prompt.slot.label(),
            &prompt.remembered,
            &prompt.parent,
            enter,
            escape,
        );
        // The decision's key belongs to this dialog even after its state is taken.
        ctx.input_mut(|input| {
            if enter {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            }
            if escape {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            }
        });
        match action {
            QuickFolderMissingAction::Move => {
                self.resolve_quick_folder_missing_prompt(true);
            }
            QuickFolderMissingAction::Cancel => {
                self.resolve_quick_folder_missing_prompt(false);
            }
            QuickFolderMissingAction::None => {}
        }
    }
}
