use crate::ref_board::{
    hotkey_preferences::{HotkeyEntry, RefBoardHotkeys},
    service::{HotkeyAction, RefBoardSnapshot},
};
use eframe::egui;

/// This is the entire draft owner; future board preferences extend this value.
pub(crate) struct SettingsDraft {
    pub hotkeys: RefBoardHotkeys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegistrationStatus {
    Unimplemented,
    Disabled,
    Invalid,
    Pending,
    Registered,
    Failed(Option<u32>),
}
pub(crate) fn registration_status(
    entry: &HotkeyEntry,
    action: Option<HotkeyAction>,
    snapshot: &RefBoardSnapshot,
) -> RegistrationStatus {
    let Some(action) = action else {
        return RegistrationStatus::Unimplemented;
    };
    if !entry.enabled {
        return RegistrationStatus::Disabled;
    }
    if entry.effective() == crate::ref_board::hotkey::Hotkey::None {
        return RegistrationStatus::Invalid;
    }
    let result = snapshot
        .hotkeys
        .iter()
        .find(|r| r.action == action && r.key == entry.effective());
    match result {
        Some(r) if r.registered == Some(true) => RegistrationStatus::Registered,
        Some(r) if r.registered == Some(false) => RegistrationStatus::Failed(r.error_code),
        _ => RegistrationStatus::Pending,
    }
}

impl crate::app::App {
    pub(crate) fn open_ref_board_settings(&mut self) {
        if self.ref_board_settings.is_some()
            || self.common_modal_dialog_open()
            || self.remote_session_blocks_local_control()
        {
            return;
        }
        self.ref_board_settings = Some(SettingsDraft {
            hotkeys: self.settings.ref_board_hotkeys.clone(),
        });
    }
    pub(crate) fn show_ref_board_settings(&mut self, ctx: &egui::Context) {
        if self.ref_board_settings.is_none() {
            return;
        }
        let enter = self.dialog_enter_pressed(ctx);
        let escape = self.dialog_escape_pressed(ctx);
        let mut open = true;
        let mut accept = false;
        let mut cancelled = false;
        let snapshot = self.ref_board_service.snapshot();
        let draft = self.ref_board_settings.as_mut().unwrap();
        egui::Window::new("付箋ボードの設定")
            .open(&mut open)
            .collapsible(false)
            .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
            .default_size(egui::vec2(760.0, 440.0))
            .max_size(
                (ctx.content_rect().size() - egui::vec2(120.0, 90.0)).max(egui::vec2(260.0, 180.0)),
            )
            .show(ctx, |ui| {
                let footer = ui.spacing().interact_size.y + ui.spacing().item_spacing.y * 2.0;
                let height = (ui.available_height() - footer).max(40.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(height)
                    .show(ui, |ui| {
                        draw_settings(ui, &mut draft.hotkeys, &snapshot);
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    accept = ui.button("  OK  ").clicked() || enter;
                    cancelled = ui.button("キャンセル").clicked();
                });
            });
        if !open || escape || cancelled {
            self.ref_board_settings = None;
        } else if accept {
            let draft = self.ref_board_settings.take().unwrap();
            let mut edited = self.settings.preferences_snapshot();
            edited.ref_board_hotkeys = draft.hotkeys;
            self.install_preferences_settings(edited);
            self.settings.save();
        }
    }
}

fn draw_settings(ui: &mut egui::Ui, keys: &mut RefBoardHotkeys, snapshot: &RefBoardSnapshot) {
    ui.label("使いたい操作の「有効」にチェックを入れてください。OS 全体で効き、mIV の操作より優先します。競合は検出しません。");
    ui.small("全画面のゲームなど、フォーカスが移ると困る場合は、メニューを出さない直接のキーを使ってください。");
    ui.small("英数字には Ctrl / Shift / Alt が 1 つ以上必要です。数字は上段のキーです。");
    for (label, entry, action) in [
        ("メニュー", &mut keys.menu, Some(HotkeyAction::Menu)),
        (
            "付箋を出す / 隠す",
            &mut keys.toggle_display,
            Some(HotkeyAction::ToggleDisplay),
        ),
        ("範囲を取り込む", &mut keys.capture_region, None),
        (
            "見るだけ / 動かせる",
            &mut keys.toggle_mode,
            Some(HotkeyAction::ToggleMode),
        ),
        (
            "前のボード",
            &mut keys.previous_board,
            Some(HotkeyAction::PreviousBoard),
        ),
        (
            "次のボード",
            &mut keys.next_board,
            Some(HotkeyAction::NextBoard),
        ),
    ] {
        ui.add_enabled_ui(action.is_some(), |ui| {
            draw_hotkey_row(ui, label, entry);
            let status = registration_status(entry, action, snapshot);
            let text = match status {
                RegistrationStatus::Unimplemented => "取り込みはまだ使えません".into(),
                RegistrationStatus::Disabled => "無効".into(),
                RegistrationStatus::Invalid => "キーを確認してください".into(),
                RegistrationStatus::Pending => "OK で登録します".into(),
                RegistrationStatus::Registered => "登録済み".into(),
                RegistrationStatus::Failed(code) => format!(
                    "登録できません (Win32: {})",
                    code.map(|c| c.to_string())
                        .unwrap_or_else(|| "キーが不正です".into())
                ),
            };
            if matches!(
                status,
                RegistrationStatus::Failed(_) | RegistrationStatus::Invalid
            ) {
                ui.colored_label(ui.visuals().error_fg_color, text);
            } else {
                ui.weak(text);
            }
        });
    }
}

#[doc(hidden)]
pub fn draw_ref_board_hotkeys_snapshot_fixture(ui: &mut egui::Ui) {
    draw_settings(
        ui,
        &mut RefBoardHotkeys::default(),
        &RefBoardSnapshot::default(),
    );
}
#[doc(hidden)]
pub fn draw_ref_board_hotkeys_registration_result_snapshot_fixture(ui: &mut egui::Ui) {
    let mut keys = RefBoardHotkeys::default();
    keys.menu.enabled = true;
    let snapshot = RefBoardSnapshot {
        hotkeys: vec![crate::ref_board::service::HotkeyRegistration {
            action: HotkeyAction::Menu,
            key: keys.menu.effective(),
            registered: Some(false),
            error_code: Some(1409),
        }],
        ..Default::default()
    };
    draw_settings(ui, &mut keys, &snapshot);
}

#[cfg(test)]
#[path = "ref_board_settings_tests.rs"]
mod tests;
pub(crate) fn draw_hotkey_row(
    ui: &mut egui::Ui,
    label: &str,
    stored: &mut crate::ref_board::hotkey_preferences::HotkeyEntry,
) {
    use crate::ref_board::hotkey::{Hotkey, Key, Modifiers, validate};
    let (mut key, mut modifiers) = match stored.effective() {
        Hotkey::None => (None, [false; 3]),
        Hotkey::Chord { modifiers, key } => (
            Some(key),
            [modifiers.ctrl(), modifiers.shift(), modifiers.alt()],
        ),
    };
    let mut changed = false;
    ui.push_id(label, |ui| {
        ui.horizontal_wrapped(|ui| {
            let response = ui.checkbox(&mut stored.enabled, "有効");
            crate::ui_helpers::set_accessibility_label(&response, &format!("{label} 有効"));
            ui.add_sized(
                [150.0, ui.spacing().interact_size.y],
                egui::Label::new(label),
            );
            for (index, name) in ["Ctrl", "Shift", "Alt"].into_iter().enumerate() {
                let mut proposed = modifiers;
                proposed[index] = !proposed[index];
                let enabled = key.is_some_and(|key| {
                    validate(Hotkey::Chord {
                        modifiers: Modifiers::new(proposed[0], proposed[1], proposed[2]),
                        key,
                    })
                    .is_ok()
                });
                let response =
                    ui.add_enabled(enabled, egui::Checkbox::new(&mut modifiers[index], name));
                crate::ui_helpers::set_accessibility_label(&response, &format!("{label} {name}"));
                changed |= response.changed();
            }
            let selected_text = key
                .map(ref_board_key_label)
                .unwrap_or_else(|| "なし".into());
            let combo = egui::ComboBox::from_id_salt("key")
                .width(64.0)
                .height(200.0)
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    changed |= ui.selectable_value(&mut key, None, "なし").changed();
                    for &choice in Key::ALL {
                        changed |= ui
                            .selectable_value(&mut key, Some(choice), ref_board_key_label(choice))
                            .changed();
                    }
                });
            crate::ui_helpers::set_accessibility_label(&combo.response, &format!("{label} キー"));
            if combo.inner.is_some() {
                crate::wheel_input::consume_popup_wheel_input(ui.ctx());
            }
            // `inner` is still Some on the pass that selects an item or presses
            // Escape. Read the retained open state after show_ui to catch that
            // termination before the parent ScrollArea handles this pass.
            let is_open = egui::ComboBox::is_open(ui.ctx(), combo.response.id);
            let was_open = ui.ctx().data_mut(|data| {
                let id = combo.response.id.with("ref_board_hotkey_popup_open");
                let was_open = data.get_temp::<bool>(id).unwrap_or(false);
                data.insert_temp(id, is_open);
                was_open
            });
            if was_open && !is_open {
                // Closing by clicking the combo itself leaves `inner == None`, so
                // this pass's wheel was not consumed above. The closing pass still
                // belongs to the popup: consume it, then drop the smoothing tail.
                crate::wheel_input::consume_popup_wheel_input(ui.ctx());
                ui.ctx().input_mut(|input| input.discard_pending_scroll());
            }
        });
    });
    if changed {
        let hotkey = key.map_or(Hotkey::None, |key| {
            let mut chord = Hotkey::Chord {
                modifiers: Modifiers::new(modifiers[0], modifiers[1], modifiers[2]),
                key,
            };
            if validate(chord).is_err() {
                modifiers[0] = true;
                chord = Hotkey::Chord {
                    modifiers: Modifiers::new(modifiers[0], modifiers[1], modifiers[2]),
                    key,
                };
            }
            chord
        });
        stored.set(hotkey);
    }
}

fn ref_board_key_label(key: crate::ref_board::hotkey::Key) -> String {
    let name = key.to_string();
    name.strip_prefix('D')
        .filter(|digit| !digit.is_empty())
        .unwrap_or(&name)
        .to_owned()
}
