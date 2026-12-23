use crate::ref_board::{
    hotkey_preferences::{HotkeyEntry, RefBoardHotkeys},
    service::{HotkeyAction, RefBoardSnapshot},
};
use eframe::egui;

pub(crate) fn start_save_worker(
    job: crate::settings::RefBoardPreferencesSaveJob,
    service: crate::ref_board::service::RefBoardService,
) {
    start_save_worker_with(job, service, |body| {
        std::thread::Builder::new()
            .name("ref-board-settings-save".into())
            .spawn(body)
            .map(|_detached| ())
    });
}

fn save_failed(
    service: &crate::ref_board::service::RefBoardService,
    error: impl std::fmt::Display,
) {
    crate::logger::log(format!("[RefBoard] Board settings save failed: {error}"));
    service.notify_settings_save_failed();
}

fn start_save_worker_with(
    job: crate::settings::RefBoardPreferencesSaveJob,
    service: crate::ref_board::service::RefBoardService,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) {
    let worker_service = service.clone();
    if let Err(error) = spawn(Box::new(move || {
        if let Err(error) = job.run() {
            save_failed(&worker_service, error);
        }
    })) {
        save_failed(&service, format!("worker startup: {error}"));
    }
}

fn submit_save(
    job: Result<crate::settings::RefBoardPreferencesSaveJob, crate::settings_db::SettingsDbError>,
    service: crate::ref_board::service::RefBoardService,
    writer: &dyn Fn(
        crate::settings::RefBoardPreferencesSaveJob,
        crate::ref_board::service::RefBoardService,
    ),
) {
    match job {
        Ok(job) => writer(job, service),
        // A settings restore invalidates requests even before a job is made.
        Err(crate::settings_db::SettingsDbError::SettingsFamilyQuiescing) => {}
        Err(error) => save_failed(&service, error),
    }
}

pub(crate) type SettingsDraft = crate::ref_board::preferences::RefBoardPreferences;

#[derive(Default)]
pub(crate) enum FolderUi {
    #[default]
    Idle,
    Pending(std::sync::mpsc::Receiver<Result<FolderResult, String>>),
    Message(String),
}
pub(crate) enum FolderResult {
    Selected(Option<std::path::PathBuf>),
    Opened,
}
fn open_existing_folder(
    path: &std::path::Path,
    open: impl FnOnce(&std::path::Path) -> Result<(), String>,
) -> Result<FolderResult, String> {
    if !path.is_dir() {
        return Err(crate::known_folders::CAPTURE_DESTINATION_NOT_FOUND.into());
    }
    open(path)?;
    Ok(FolderResult::Opened)
}
impl FolderUi {
    fn poll(&mut self, draft: &mut SettingsDraft) {
        let Self::Pending(receiver) = self else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(FolderResult::Selected(Some(path)))) => {
                draft.history_dir = Some(path);
                *self = Self::Idle;
            }
            Ok(Ok(_)) => *self = Self::Idle,
            Ok(Err(message)) => *self = Self::Message(message),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                *self = Self::Message("保存先の操作を完了できませんでした".into())
            }
        }
    }
    fn start(&mut self, choose: bool, path: Option<std::path::PathBuf>, ctx: &egui::Context) {
        let (send, receive) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let result = std::thread::Builder::new()
            .name("ref-board-history-folder".into())
            .spawn(move || {
                let result = if choose {
                    let mut dialog = rfd::FileDialog::new();
                    if let Some(path) = &path {
                        dialog = dialog.set_directory(path);
                    }
                    Ok(FolderResult::Selected(dialog.pick_folder()))
                } else if let Some(path) = &path {
                    open_existing_folder(path, |path| {
                        #[cfg(windows)]
                        {
                            std::process::Command::new("explorer.exe")
                                .arg(path)
                                .spawn()
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        }
                        #[cfg(not(windows))]
                        {
                            let _ = path;
                            Err("Windows が必要です".into())
                        }
                    })
                } else {
                    Err("保存先を確認中です".into())
                };
                if let Err(error) = &result {
                    crate::logger::log(format!(
                        "[RefBoard] History folder operation failed: {error}"
                    ));
                }
                let _ = send.send(result);
                ctx.request_repaint();
            });
        *self = match result {
            Ok(_detached) => Self::Pending(receive),
            Err(error) => {
                crate::logger::log(format!(
                    "[RefBoard] Cannot start history folder operation: {error}"
                ));
                Self::Message(format!("保存先の操作を開始できませんでした: {error}"))
            }
        };
    }
}

fn draw_history(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    default: Option<std::path::PathBuf>,
    folder: &mut FolderUi,
) {
    ui.push_id("ref-board/history-folder", |ui| {
        draw_history_controls(ui, draft, default, folder)
    });
}
fn draw_history_controls(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    default: Option<std::path::PathBuf>,
    folder: &mut FolderUi,
) {
    folder.poll(draft);
    ui.separator();
    ui.checkbox(
        &mut draft.history_enabled,
        "元ファイルのない画像 (貼り付け・範囲の取り込み) を履歴フォルダに保存する",
    );
    let effective = draft.history_dir.clone().or(default);
    let label = effective
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "確認中".into());
    ui.add(egui::Label::new(format!("保存先: {label}")).truncate())
        .on_hover_text(label);
    let mut choose = false;
    let mut open = false;
    ui.add_enabled_ui(!matches!(folder, FolderUi::Pending(_)), |ui| {
        ui.horizontal_wrapped(|ui| {
            choose = ui.button("変更…").clicked();
            if ui.button("既定に戻す").clicked() {
                draft.history_dir = None;
                *folder = FolderUi::Idle;
            }
            open = ui
                .add_enabled(effective.is_some(), egui::Button::new("フォルダを開く"))
                .clicked();
        });
    });
    ui.weak("月ごとのフォルダに保存します。最初の保存で作成し、自動では削除しません。");
    if let FolderUi::Message(message) = folder {
        ui.label(message.as_str());
    }
    if choose || open {
        folder.start(choose, effective, ui.ctx());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegistrationStatus {
    Disabled,
    Invalid,
    Pending,
    Registered,
    Failed(Option<u32>),
}
pub(crate) fn registration_status(
    entry: &HotkeyEntry,
    action: HotkeyAction,
    snapshot: &RefBoardSnapshot,
) -> RegistrationStatus {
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
        self.ref_board_settings = Some(SettingsDraft::from_settings(&self.settings));
        self.ref_board_history_folder = FolderUi::Idle;
    }
    pub(crate) fn show_ref_board_settings(&mut self, ctx: &egui::Context) {
        if self.ref_board_settings.is_none() {
            return;
        }
        let enter = self.dialog_enter_pressed(ctx);
        let escape = self.dialog_escape_pressed(ctx);
        let keyboard_allowed = !self.ime_input_active(ctx);
        // Inspect focus before drawing: selecting a popup entry can surrender
        // focus or close the popup in this very pass.
        let child_focused = ctx.memory(|memory| memory.focused().is_some());
        let popup_open_before = egui::Popup::is_any_open(ctx);
        let mut open = true;
        let mut accept = false;
        let mut cancelled = false;
        let snapshot = self.ref_board_service.snapshot();
        let draft = self.ref_board_settings.as_mut().unwrap();
        let folder = &mut self.ref_board_history_folder;
        egui::Window::new("付箋ボードの設定")
            .open(&mut open)
            .collapsible(false)
            .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
            .default_size(egui::vec2(760.0, 520.0))
            .max_size(
                (ctx.content_rect().size() - egui::vec2(120.0, 90.0)).max(egui::vec2(260.0, 180.0)),
            )
            .show(ctx, |ui| {
                let mut child_owns_keys = false;
                let draw_footer = |ui: &mut egui::Ui, child_owns_keys: bool| {
                    let mut accept = false;
                    let mut cancelled = false;
                    ui.separator();
                    ui.horizontal(|ui| {
                        let ok = ui.button("  OK  ");
                        // An explicit OK may be clicked or activated with its own
                        // keyboard focus. Never adopt an Enter belonging to a child,
                        // including the popup's termination pass.
                        accept = ok.clicked_by(egui::PointerButton::Primary)
                            || (keyboard_allowed
                                && !child_owns_keys
                                && (ok.clicked_with_keyboard_or_accessibility()
                                    || (!ui.is_sizing_pass()
                                        && enter
                                        && (!child_focused || ok.has_focus()))));
                        cancelled = ui.button("キャンセル").clicked();
                    });
                    (accept, cancelled)
                };
                let footer =
                    super::measured_footer::MeasuredFooter::new(ui, |ui| draw_footer(ui, false));
                let height = footer.body_height_at_least(ui, 40.0);
                super::measured_footer::MeasuredFooter::observe(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, true])
                        .max_height(height)
                        .show(ui, |ui| {
                            child_owns_keys = draw_settings(ui, &mut draft.hotkeys, &snapshot);
                            draw_appearance(ui, draft);
                            draw_history(
                                ui,
                                draft,
                                crate::ref_board::image_history::default_destination(),
                                folder,
                            );
                        })
                });
                (accept, cancelled) = footer.show(ui, |ui| draw_footer(ui, child_owns_keys));
            });
        if !open || cancelled || (escape && !popup_open_before) {
            self.ref_board_settings = None;
            self.ref_board_history_folder = FolderUi::Idle;
        } else if accept {
            let draft = self.ref_board_settings.take().unwrap();
            self.ref_board_history_folder = FolderUi::Idle;
            let mut edited = self.settings.preferences_snapshot();
            draft.install(&mut edited);
            self.install_preferences_settings(edited);
            submit_save(
                crate::settings::RefBoardPreferencesSaveJob::capture_preferences(
                    SettingsDraft::from_settings(&self.settings),
                ),
                self.ref_board_service.clone(),
                &*self.ref_board_settings_writer,
            );
        }
    }
}

fn draw_settings(
    ui: &mut egui::Ui,
    keys: &mut RefBoardHotkeys,
    snapshot: &RefBoardSnapshot,
) -> bool {
    let mut child_owns_keys = false;
    ui.label("使いたい操作の「有効」にチェックを入れてください。OS 全体で効き、mIV の操作より優先します。mIV のキー操作との重なりは確かめません。");
    ui.small("全画面のゲームなど、フォーカスが移ると困る場合は、メニューを出さない直接のキーを使ってください。");
    ui.small(
        "範囲の取り込みでは選択画面を前面に出します。全画面のゲームが最小化されることがあります。",
    );
    ui.small("英数字には Ctrl / Shift / Alt が 1 つ以上必要です。数字は上段のキーです。");
    for (label, entry, action) in [
        ("メニュー", &mut keys.menu, HotkeyAction::Menu),
        (
            "付箋を出す / 隠す",
            &mut keys.toggle_display,
            HotkeyAction::ToggleDisplay,
        ),
        (
            "範囲を取り込む",
            &mut keys.capture_region,
            HotkeyAction::CaptureRegion,
        ),
        (
            "見るだけ / 動かせる",
            &mut keys.toggle_mode,
            HotkeyAction::ToggleMode,
        ),
        (
            "前のボード",
            &mut keys.previous_board,
            HotkeyAction::PreviousBoard,
        ),
        ("次のボード", &mut keys.next_board, HotkeyAction::NextBoard),
    ] {
        ui.scope(|ui| {
            child_owns_keys |= draw_hotkey_row(ui, label, entry);
            let status = registration_status(entry, action, snapshot);
            // Reserve one line for every status, including disabled rows. A
            // toggle or asynchronous registration reply must not move controls.
            let height = ui.text_style_height(&egui::TextStyle::Body);
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), height),
                egui::Sense::hover(),
            );
            // The font's pixel rounding must not enlarge the parent's row. The
            // text lives in a child of the already allocated rectangle only.
            let mut status_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            if let Some(text) = registration_text(status) {
                let rich = if matches!(
                    status,
                    RegistrationStatus::Failed(_) | RegistrationStatus::Invalid
                ) {
                    egui::RichText::new(&text).color(status_ui.visuals().error_fg_color)
                } else {
                    egui::RichText::new(&text).weak()
                };
                status_ui
                    .add(egui::Label::new(rich).truncate())
                    .on_hover_text(text);
            }
        });
    }
    child_owns_keys
}

fn draw_appearance(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    ui.separator();
    ui.checkbox(&mut draft.border_enabled, "付箋に枠を表示する");
}

fn registration_text(status: RegistrationStatus) -> Option<String> {
    Some(match status {
        RegistrationStatus::Disabled => return None,
        RegistrationStatus::Invalid => "キーを確認してください".into(),
        RegistrationStatus::Pending => "OK で登録します".into(),
        RegistrationStatus::Registered => "登録済み".into(),
        RegistrationStatus::Failed(Some(1409)) => "ほかのソフトが同じキーを使っています".into(),
        RegistrationStatus::Failed(Some(code)) => format!("登録できません (エラー {code})"),
        RegistrationStatus::Failed(None) => "登録できません".into(),
    })
}

#[doc(hidden)]
pub fn draw_ref_board_hotkeys_snapshot_fixture(ui: &mut egui::Ui) {
    draw_settings(
        ui,
        &mut RefBoardHotkeys::default(),
        &RefBoardSnapshot::default(),
    );
    draw_appearance(
        ui,
        &mut SettingsDraft::from_settings(&crate::settings::Settings::default()),
    );
    draw_history(
        ui,
        &mut SettingsDraft::from_settings(&crate::settings::Settings::default()),
        None,
        &mut FolderUi::Idle,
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
    draw_appearance(
        ui,
        &mut SettingsDraft::from_settings(&crate::settings::Settings::default()),
    );
    draw_history(
        ui,
        &mut SettingsDraft::from_settings(&crate::settings::Settings::default()),
        None,
        &mut FolderUi::Idle,
    );
}

#[cfg(test)]
#[path = "ref_board_settings_tests.rs"]
mod tests;
pub(crate) fn draw_hotkey_row(
    ui: &mut egui::Ui,
    label: &str,
    stored: &mut crate::ref_board::hotkey_preferences::HotkeyEntry,
) -> bool {
    use crate::ref_board::hotkey::{Hotkey, Key, Modifiers, validate};
    let (mut key, mut modifiers) = match stored.effective() {
        Hotkey::None => (None, [false; 3]),
        Hotkey::Chord { modifiers, key } => (
            Some(key),
            [modifiers.ctrl(), modifiers.shift(), modifiers.alt()],
        ),
    };
    let mut changed = false;
    let mut owns_keys = false;
    ui.push_id(label, |ui| {
        ui.horizontal_wrapped(|ui| {
            let response = ui.checkbox(&mut stored.enabled, "有効");
            crate::ui_helpers::set_accessibility_label(&response, &format!("{label} 有効"));
            ui.allocate_ui_with_layout(
                egui::vec2(150.0, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_size(egui::vec2(150.0, ui.spacing().interact_size.y));
                    ui.label(label);
                },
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
            let combo_id = ui.make_persistent_id("key");
            let focused_before = ui.memory(|memory| memory.has_focus(combo_id));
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
            owns_keys |= focused_before
                || combo.response.has_focus()
                || combo.inner.is_some()
                || was_open
                || is_open;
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
    owns_keys
}

fn ref_board_key_label(key: crate::ref_board::hotkey::Key) -> String {
    let name = key.to_string();
    name.strip_prefix('D')
        .filter(|digit| !digit.is_empty())
        .unwrap_or(&name)
        .to_owned()
}
