//! Shared missing original location dialog. No filesystem or database access.
use eframe::egui;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OriginMissingKind {
    BookPage,
    Collection,
    ArchivePage,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OriginMissingPage {
    ArchiveEntry(String),
    DocumentPage(u32),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginMissingPrompt {
    pub kind: OriginMissingKind,
    pub path: PathBuf,
    pub page: Option<OriginMissingPage>,
    pub parent_exists: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OriginMissingAction {
    #[default]
    None,
    CopyPath,
    OpenParent,
    Close,
}

pub fn origin_missing_path_text(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().to_string();
    #[cfg(windows)]
    let text = text.replace('/', "\\");
    text
}

/// egui paints nothing behind a read-only field, so it would look like plain text.
fn selectable_text(ui: &mut egui::Ui, mut text: &str) {
    let visuals = ui.visuals();
    let frame = egui::Frame::new()
        .fill(visuals.extreme_bg_color)
        .stroke(visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(visuals.widgets.noninteractive.corner_radius)
        .inner_margin(egui::Margin::symmetric(8, 4));
    ui.add(
        egui::TextEdit::multiline(&mut text)
            .frame(frame)
            .desired_width(f32::INFINITY)
            .desired_rows(1),
    );
}

pub fn draw_origin_missing_dialog(
    ctx: &egui::Context,
    prompt: &OriginMissingPrompt,
    escape: bool,
) -> OriginMissingAction {
    let mut open = true;
    let mut action = OriginMissingAction::None;
    let ime_keyboard_click = crate::ime_focus::ime_input_active(ctx)
        && ctx.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    let clicked = |response: egui::Response| {
        response.clicked_by(egui::PointerButton::Primary)
            || (response.clicked() && !ime_keyboard_click)
    };
    let width = 600.0_f32.min((ctx.content_rect().width() - 80.0).max(1.0));
    super::steady_modal(ctx, egui::Id::unique("origin_missing")).show(ctx, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.heading("元の場所が見つかりません");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = ui.button("×");
                    close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Close window"));
                    if clicked(close) { open = false; }
                });
            });
            ui.label(match prompt.kind {
                OriginMissingKind::BookPage => "このページを追加した元のファイルが見つかりませんでした。名前の変更・移動・削除をした可能性があります。",
                OriginMissingKind::Collection => "登録した元の項目が見つかりませんでした。名前の変更・移動・削除をした可能性があります。",
                OriginMissingKind::ArchivePage => "このページを追加した元のファイルは開けましたが、中に元のページが見つかりませんでした。",
            });
            let footer = super::startup_dialog_footer_height(ui, &["パスをコピー", "元のフォルダを開く", "閉じる"], 8.0);
            super::startup_dialog_scroll_body(ui, "origin_missing_body", footer, |ui| {
                ui.label("元のパス");
                selectable_text(ui, &origin_missing_path_text(&prompt.path));
                if let Some(page) = &prompt.page {
                    match page {
                        OriginMissingPage::ArchiveEntry(entry) => {
                            ui.label("中の名前");
                            selectable_text(ui, entry);
                        }
                        OriginMissingPage::DocumentPage(page) => { ui.label(format!("ページ: {}", u64::from(*page) + 1)); }
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if clicked(ui.button("パスをコピー")) { action = OriginMissingAction::CopyPath; }
                if clicked(ui.add_enabled(prompt.parent_exists, egui::Button::new("元のフォルダを開く"))
                    .on_disabled_hover_text("元の親フォルダが見つかりません")) { action = OriginMissingAction::OpenParent; }
                if clicked(ui.button("閉じる")) { action = OriginMissingAction::Close; }
            });
        });
    if !open || escape {
        action = OriginMissingAction::Close;
    }
    action
}

impl crate::app::App {
    pub(crate) fn show_origin_missing_dialog(&mut self, ctx: &egui::Context) {
        if self.origin_missing_prompt.is_none() {
            return;
        }
        let escape = self.dialog_escape_pressed(ctx);
        let prompt = self.origin_missing_prompt.as_ref().unwrap();
        let action = draw_origin_missing_dialog(ctx, prompt, escape);
        if escape {
            Self::consume_dialog_key(ctx, egui::Key::Escape);
        }
        self.apply_origin_missing_action(ctx, action);
    }

    pub(crate) fn apply_origin_missing_action(
        &mut self,
        ctx: &egui::Context,
        action: OriginMissingAction,
    ) {
        let Some(prompt) = self.origin_missing_prompt.as_ref() else {
            return;
        };
        match action {
            OriginMissingAction::CopyPath => {
                ctx.copy_text(origin_missing_path_text(&prompt.path));
            }
            OriginMissingAction::OpenParent => {
                if !prompt.parent_exists {
                    return;
                }
                let prompt = self.origin_missing_prompt.take().unwrap();
                if let Some(parent) = prompt.path.parent() {
                    self.begin_context_jump_to_folder(super::context_menu::JumpToFolderRequest {
                        destination:
                            super::context_menu::JumpToFolderDestination::PhysicalDirectory(
                                parent.to_path_buf(),
                            ),
                        selection: super::context_menu::JumpToFolderSelection::None,
                        origin: None,
                    });
                }
            }
            OriginMissingAction::Close => {
                self.origin_missing_prompt = None;
            }
            OriginMissingAction::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin1345_dialog_escape_closes_enter_has_no_default_action() {
        let ctx = egui::Context::default();
        let prompt = OriginMissingPrompt {
            kind: OriginMissingKind::BookPage,
            path: "C:/missing/page.jpg".into(),
            page: None,
            parent_exists: false,
        };
        for (enter, escape, expected) in [
            (false, false, OriginMissingAction::None),
            (true, false, OriginMissingAction::None),
            (false, true, OriginMissingAction::Close),
        ] {
            let mut observed = OriginMissingAction::None;
            let mut input = egui::RawInput::default();
            if enter {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            ctx.run_pass(input, |ctx| {
                observed = draw_origin_missing_dialog(ctx, &prompt, escape);
            })
            .drop_without_applying_deltas();
            assert_eq!(observed, expected);
        }
    }
}
