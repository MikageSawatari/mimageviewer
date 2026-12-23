//! UI projects the registry worker; registration never shares the Settings draft.
use crate::ai::model_catalog::UserModelId;
use crate::ai::user_upscale_registry::{
    RegistryEvent, RegistryOperation, RegistryPhase, UserRegistrySnapshot, UserUpscaleRegistry,
};
use crate::app::App;
use crate::ime_focus::TextInputDialogState;
use eframe::egui;
use std::sync::Arc;

const TRUST: &str = "配布元を信頼できるモデルだけを追加してください。重すぎるモデルは mIV を遅くしたり不安定にしたりすることがあります。";
const FORMAT: &str = "RGB・0〜1 の形式、入力と出力が各 1 つの ONNX に対応します。外部データを使わず、倍率は 2〜8 倍、入力は fp32 / fp16、可変寸法または正方形の固定寸法 (64〜1024) に限ります。";
pub(crate) const UPSCALE_MODELS_HEADING: &str = "アップスケールのモデル";

fn user_upscale_backdrop_layer() -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("user-upscale-backdrop"),
    )
}

#[derive(Clone, Copy)]
pub(crate) enum ManagementAction {
    Add,
    Rename(UserModelId),
    Delete(UserModelId),
    OpenFolder,
}

#[derive(Default)]
pub(crate) struct ModelManagementView {
    pub snapshot: Option<Arc<UserRegistrySnapshot>>,
    pub selected: Option<UserModelId>,
    pub action: Option<ManagementAction>,
}

#[derive(Clone, Copy)]
enum Dialog {
    // The name field is closed while inspecting, then opens at Review admission.
    Add(TextInputDialogState),
    Rename(UserModelId, TextInputDialogState),
    Delete(UserModelId),
}

#[derive(Default)]
pub(crate) struct UserUpscaleUi {
    registry: Option<UserUpscaleRegistry>,
    dialog: Option<Dialog>,
    name: String,
    memo: String,
    review_id: Option<UserModelId>,
    error: Option<String>,
    published: Option<Arc<UserRegistrySnapshot>>,
}

impl App {
    #[cfg(all(test, windows))]
    pub(crate) fn dialog_stability_user_model(&mut self, kind: u8) {
        // The product draws this child only from show_preferences_dialog, after its visibility gate.
        self.pref_state = Some(Box::new(
            super::preferences::PreferencesState::for_dialog_stability(
                &self.settings,
                super::preferences::PreferencesPage::General,
            ),
        ));
        self.open_preferences_page(super::preferences::PreferencesPage::General);
        let mut snapshot = crate::ai::user_upscale_registry::snapshot_for_test("検証用モデル");
        let id = snapshot.items[0].id;
        if kind == 0 {
            snapshot.operation = RegistryOperation::Inspecting;
        }
        self.user_upscale.registry = Some(UserUpscaleRegistry::for_typing_test(snapshot));
        self.user_upscale.name = "検証用モデル".into();
        self.user_upscale.memo = "固定のメモ".into();
        self.user_upscale.dialog = Some(match kind {
            0 => Dialog::Add(TextInputDialogState::Closed),
            1 => Dialog::Rename(id, TextInputDialogState::AwaitingFocus),
            2 => Dialog::Delete(id),
            _ => panic!("unknown user-model fixture"),
        });
    }
    #[cfg(all(test, windows))]
    pub(crate) fn prepare_user_model_typing_for_test(&mut self, ctx: &egui::Context) {
        self.prepare_user_model_name_open_for_test(ctx, false);
        self.user_upscale.name.clear();
        self.user_upscale.memo.clear();
    }

    #[cfg(all(test, windows))]
    pub(crate) fn prepare_user_model_name_open_for_test(
        &mut self,
        ctx: &egui::Context,
        registration: bool,
    ) {
        let mut snapshot = crate::ai::user_upscale_registry::snapshot_for_test("既存モデル");
        let id = snapshot.items[0].id;
        if registration {
            snapshot.operation = RegistryOperation::Inspecting;
        }
        self.user_upscale.registry = Some(UserUpscaleRegistry::for_typing_test(snapshot));
        self.apply_user_model_management(
            ctx,
            if registration {
                ManagementAction::Add
            } else {
                ManagementAction::Rename(id)
            },
        );
        self.open_preferences_page(super::preferences::PreferencesPage::AiBackend);
    }

    #[cfg(all(test, windows))]
    pub(crate) fn finish_user_model_inspection_for_test(&mut self) {
        let mut snapshot = crate::ai::user_upscale_registry::snapshot_for_test("検査済みモデル");
        let model = &snapshot.items[0];
        snapshot.operation =
            RegistryOperation::Review(crate::ai::user_upscale_registry::InspectedModel {
                id: model.id,
                default_name: model.name.clone(),
                sha256: "0".repeat(64),
                size: model.file_identity.size,
                tensors: model.tensors,
            });
        self.user_upscale.registry = Some(UserUpscaleRegistry::for_typing_test(snapshot));
    }

    #[cfg(all(test, windows))]
    pub(crate) fn user_model_typing_state_for_test(&self) -> (&str, &str, bool) {
        (
            &self.user_upscale.name,
            &self.user_upscale.memo,
            self.user_upscale.registry.as_ref().is_some_and(|registry| {
                let snapshot = registry.snapshot();
                snapshot.revision == 1 && matches!(snapshot.operation, RegistryOperation::Idle)
            }),
        )
    }

    #[cfg(all(test, windows))]
    pub(crate) fn user_model_name_open_state_for_test(&self) -> Option<TextInputDialogState> {
        match self.user_upscale.dialog {
            Some(Dialog::Add(state) | Dialog::Rename(_, state)) => Some(state),
            _ => None,
        }
    }

    pub(crate) fn user_upscale_modal_open(&self) -> bool {
        self.user_upscale.dialog.is_some()
    }

    pub(crate) fn user_upscale_blocks_preferences_keys(&self, ctx: &egui::Context) -> bool {
        // Completion is drained before UI drawing and may have retired the dialog.
        // Raw Enter/Escape must still respect egui's previous-pass input owner.
        self.user_upscale_modal_open()
            || ctx.memory(|memory| memory.top_modal_layer() == Some(user_upscale_backdrop_layer()))
    }

    pub(crate) fn upscale_user_options(&self) -> Vec<(String, String, bool)> {
        self.upscale_selection
            .current_snapshot()
            .map(|snapshot| snapshot.user_options().collect())
            .unwrap_or_default()
    }

    pub(crate) fn upscale_saved_label(&self, key: Option<&str>) -> String {
        crate::adjustment::upscale_selection_label_with_users(
            key,
            &self.settings.upscale_select_slots,
            &self.upscale_user_options(),
        )
    }

    pub(crate) fn poll_user_upscale_models(&mut self, ctx: &egui::Context) {
        // App tests must explicitly install a disposable service; never start I/O
        // merely because a headless test runs a logic-service frame.
        #[cfg(not(test))]
        if self.user_upscale.registry.is_none() {
            self.user_upscale.registry = Some(UserUpscaleRegistry::start(
                crate::data_dir::get(),
                ctx.clone(),
            ));
        }
        let Some(registry) = &self.user_upscale.registry else {
            return;
        };
        let (snapshot, events) = registry.drain();
        self.accept_user_registry_update(snapshot, events);
        let _ = ctx;
    }

    pub(crate) fn accept_user_registry_update(
        &mut self,
        snapshot: Arc<UserRegistrySnapshot>,
        events: Vec<RegistryEvent>,
    ) {
        if self
            .user_upscale
            .published
            .as_ref()
            .is_none_or(|old| old.revision != snapshot.revision || old.phase != snapshot.phase)
        {
            self.upscale_selection
                .publish_user_registry(snapshot.clone());
            self.user_upscale.published = Some(snapshot.clone());
        }
        for event in events {
            match event {
                RegistryEvent::Published { deleted } => {
                    if let Some(id) = deleted {
                        self.apply_ai_size_limit_change();
                        self.release_deleted_user_upscale_session(id);
                    }
                    if matches!(snapshot.operation, RegistryOperation::Idle) {
                        self.user_upscale.dialog = None;
                    }
                }
                RegistryEvent::AlreadyRegistered(name) => {
                    let message = format!("同じモデルは「{name}」として登録済みです");
                    self.user_upscale.error = Some(message.clone());
                    self.show_feedback_warning(message);
                }
                RegistryEvent::Error(message) => {
                    self.user_upscale.error = Some(message.clone());
                    self.show_feedback_warning(message);
                }
                RegistryEvent::Cancelled => self.user_upscale.dialog = None,
            }
        }
        if let RegistryOperation::Review(model) = &snapshot.operation
            && self.user_upscale.review_id != Some(model.id)
        {
            self.user_upscale.review_id = Some(model.id);
            self.user_upscale.name = model.default_name.clone();
            self.user_upscale.memo.clear();
            if let Some(Dialog::Add(name_dialog)) = self.user_upscale.dialog.as_mut() {
                name_dialog.open();
            }
        }
        if let Some(state) = self.pref_state.as_mut() {
            if state
                .user_models
                .selected
                .is_some_and(|id| !snapshot.items.iter().any(|model| model.id == id))
            {
                state.user_models.selected = None;
            }
            state.user_models.snapshot = Some(snapshot);
        }
    }

    pub(crate) fn apply_user_model_management(
        &mut self,
        ctx: &egui::Context,
        action: ManagementAction,
    ) {
        self.user_upscale.error = None;
        self.user_upscale.review_id = None;
        match action {
            ManagementAction::Add => {
                self.user_upscale.name.clear();
                self.user_upscale.memo.clear();
                self.open_user_model_dialog(ctx, Dialog::Add(TextInputDialogState::Closed));
            }
            ManagementAction::Rename(id) => {
                if let Some(model) = self.user_upscale.registry.as_ref().and_then(|registry| {
                    registry
                        .snapshot()
                        .items
                        .iter()
                        .find(|model| model.id == id)
                        .cloned()
                }) {
                    self.user_upscale.name = model.name;
                    self.user_upscale.memo = model.memo;
                    self.open_user_model_dialog(
                        ctx,
                        Dialog::Rename(id, TextInputDialogState::AwaitingFocus),
                    );
                }
            }
            ManagementAction::Delete(id) => self.open_user_model_dialog(ctx, Dialog::Delete(id)),
            ManagementAction::OpenFolder => {
                let path = crate::data_dir::get().join("models").join("user-upscale");
                std::thread::spawn(move || {
                    if let Err(error) = std::process::Command::new("explorer.exe").arg(path).spawn()
                    {
                        crate::logger::log(format!("[user upscale] フォルダを開けません: {error}"));
                    }
                });
            }
        }
    }

    fn open_user_model_dialog(&mut self, ctx: &egui::Context, dialog: Dialog) {
        // The modal owns subsequent input. Do not let its parent's activation
        // focus consume the child's one-shot initial name selection.
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        self.user_upscale.dialog = Some(dialog);
    }

    pub(crate) fn show_user_upscale_models(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.user_upscale.dialog.as_mut() else {
            return;
        };
        let Some(registry) = self.user_upscale.registry.as_ref() else {
            return;
        };
        let snapshot = registry.snapshot();
        let action = draw_dialog(
            ctx,
            dialog,
            &snapshot,
            &mut self.user_upscale.name,
            &mut self.user_upscale.memo,
            self.user_upscale.error.as_deref(),
        );
        let action = match action {
            DialogAction::Pick => rfd::FileDialog::new()
                .add_filter("ONNX", &["onnx"])
                .pick_file()
                .map(DialogAction::Inspect)
                .unwrap_or_default(),
            action => action,
        };
        if let Err(message) = self
            .user_upscale
            .apply_dialog_action(action, &snapshot.operation)
        {
            self.user_upscale.error = Some(message);
        }
    }
}

impl UserUpscaleUi {
    fn apply_dialog_action(
        &mut self,
        action: DialogAction,
        operation: &RegistryOperation,
    ) -> Result<(), String> {
        let (Some(dialog), Some(registry)) = (self.dialog, self.registry.as_ref()) else {
            return Ok(());
        };
        match action {
            DialogAction::Inspect(path) => {
                self.error = None;
                registry.inspect(path)
            }
            DialogAction::Save => {
                self.error = None;
                match dialog {
                    Dialog::Add(_) => registry.register(self.name.clone(), self.memo.clone()),
                    Dialog::Rename(id, _) => {
                        registry.rename(id, self.name.clone(), self.memo.clone())
                    }
                    Dialog::Delete(id) => registry.delete(id),
                }
            }
            DialogAction::Cancel => {
                self.error = None;
                if matches!(operation, RegistryOperation::Idle) {
                    self.dialog = None;
                } else {
                    registry.cancel();
                }
                Ok(())
            }
            DialogAction::None | DialogAction::Pick => Ok(()),
        }
    }
}

pub(crate) fn draw_management(ui: &mut egui::Ui, view: &mut ModelManagementView) {
    ui.label(egui::RichText::new(UPSCALE_MODELS_HEADING).strong());
    ui.label("追加・名前の変更・削除は、環境設定の OK を待たずに確定します。");
    let editable = view.snapshot.as_ref().is_some_and(|s| {
        s.phase == RegistryPhase::Ready && matches!(s.operation, RegistryOperation::Idle)
    });
    match view.snapshot.as_deref().map(|s| &s.phase) {
        None | Some(RegistryPhase::Loading) => {
            ui.label("持ち込みの登録表を読み込み中…");
        }
        Some(RegistryPhase::ReadOnly(message)) => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("登録表を利用できません。変更はできません: {message}"),
            );
        }
        _ => {}
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(editable, egui::Button::new("追加…"))
            .clicked()
        {
            view.action = Some(ManagementAction::Add);
        }
        let rename = ui.add_enabled(
            editable && view.selected.is_some(),
            egui::Button::new("名前を変える"),
        );
        #[cfg(test)]
        crate::ime_focus::typing_probe::target("user-upscale-rename", &rename);
        if rename.clicked() {
            view.action = view.selected.map(ManagementAction::Rename);
        }
        if ui
            .add_enabled(
                editable && view.selected.is_some(),
                egui::Button::new("削除"),
            )
            .clicked()
        {
            view.action = view.selected.map(ManagementAction::Delete);
        }
        if ui
            .add_enabled(
                view.snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.phase != RegistryPhase::Loading),
                egui::Button::new("フォルダを開く"),
            )
            .clicked()
        {
            view.action = Some(ManagementAction::OpenFolder);
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("upscale-model-list")
        .max_height(160.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for entry in crate::ai::model_catalog::BUILTIN_MODELS
                .iter()
                .filter(|entry| entry.menu_order.is_some())
            {
                ui.label(format!(
                    "{} / {} 倍 / {}",
                    entry.label,
                    entry.scale,
                    if matches!(
                        entry.location,
                        crate::ai::model_catalog::ModelLocation::Embedded(_)
                    ) {
                        "同梱"
                    } else {
                        "公式の追加モデル"
                    }
                ));
            }
            if let Some(snapshot) = &view.snapshot {
                for model in &snapshot.items {
                    if ui
                        .selectable_label(
                            view.selected == Some(model.id),
                            format!(
                                "{} / {} 倍 / 持ち込み{}",
                                model.name,
                                model.tensors.scale,
                                model
                                    .unavailable
                                    .as_ref()
                                    .map(|s| format!(" ({s})"))
                                    .unwrap_or_default()
                            ),
                        )
                        .clicked()
                    {
                        view.selected = Some(model.id);
                    }
                }
            }
        });
}

#[derive(Default)]
enum DialogAction {
    #[default]
    None,
    Pick,
    Inspect(std::path::PathBuf),
    Save,
    Cancel,
}

fn draw_metadata_fields(
    ui: &mut egui::Ui,
    name: &mut String,
    memo: &mut String,
    name_dialog: &mut TextInputDialogState,
) {
    let label = ui.label("名前 (1〜64 文字):");
    let mut output = crate::ime_focus::show_singleline(ui, name, None, |edit| {
        edit.id(egui::Id::unique("user-upscale-name"))
            .desired_width(f32::INFINITY)
    });
    output.response.response = output.response.response.labelled_by(label.id);
    // A new Window first measures its contents in an invisible, disabled UI.
    // Keep AwaitingFocus until the first interactive draw instead of consuming
    // the one-shot request on a field that cannot own focus yet.
    let interactive = !ui.is_sizing_pass() && ui.is_visible() && output.response.enabled();
    let focused = ui.memory(|memory| memory.focused());
    // Another focused widget in this modal is the user's choice, including a
    // button focused while inspection was running. Parent focus never consumes
    // the request. Releasing child focus later must not select the name.
    if interactive
        && *name_dialog == TextInputDialogState::AwaitingFocus
        && focused.is_some_and(|id| {
            id != output.response.id
                && ui
                    .ctx()
                    .read_response(id)
                    .is_some_and(|response| response.layer_id == ui.layer_id())
        })
    {
        *name_dialog = TextInputDialogState::Open;
    }
    let can_focus = interactive
        && ui.ctx().input(|input| input.focused)
        && (output.response.has_focus() || focused.is_none());
    crate::ime_focus::select_all_on_dialog_open(&mut output, name_dialog, can_focus);
    let label = ui.label("出典・ライセンスのメモ (任意、1,000 文字まで):");
    crate::ime_focus::add_singleline(ui, memo, None, |edit| {
        edit.id(egui::Id::unique("user-upscale-memo"))
            .desired_width(f32::INFINITY)
    })
    .labelled_by(label.id);
}

fn draw_dialog(
    ctx: &egui::Context,
    dialog: &mut Dialog,
    snapshot: &UserRegistrySnapshot,
    name: &mut String,
    memo: &mut String,
    error: Option<&str>,
) -> DialogAction {
    let modal = super::modal_backdrop::ModalWindow::new(egui::Id::unique("user-upscale-dialog"));
    modal.show_backdrop(ctx, user_upscale_backdrop_layer().id);
    let mut action = DialogAction::None;
    let mut open = true;
    let busy = matches!(
        snapshot.operation,
        RegistryOperation::Inspecting | RegistryOperation::Saving | RegistryOperation::Cancelling
    );
    let saving = matches!(snapshot.operation, RegistryOperation::Saving);
    let review = matches!(snapshot.operation, RegistryOperation::Review(_));
    let screen = ctx.content_rect().shrink(12.0);
    modal.window(match dialog { Dialog::Add(_) => "モデルを追加", Dialog::Rename(..) => "モデルの名前を変える", Dialog::Delete(_) => "モデルを削除" })
        .open(&mut open).collapsible(false).resizable(true)
        .default_pos(screen.min).default_size(egui::vec2(520.0, 420.0).min(screen.size()))
        .max_size(screen.size()).constrain_to(screen)
        .show(ctx, |ui| {
            let is_add = matches!(dialog, Dialog::Add(_));
            let save_label = match dialog { Dialog::Add(_) => "登録", Dialog::Rename(..) => "保存", Dialog::Delete(_) => "削除する" };
            let draw_footer = |ui: &mut egui::Ui| {
                let mut action = DialogAction::None;
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let can_save = !busy && (review || !is_add);
                    if ui.add_enabled(can_save, egui::Button::new(save_label)).clicked() { action = DialogAction::Save; }
                    let cancel = ui.add_enabled(!saving, egui::Button::new("キャンセル"));
                    #[cfg(test)]
                    if !ui.is_sizing_pass() {
                        crate::ime_focus::typing_probe::target("user-upscale-cancel", &cancel);
                    }
                    if cancel.clicked() { action = DialogAction::Cancel; }
                });
                action
            };
            let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
            ui.style_mut().spacing.scroll = super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            super::measured_footer::MeasuredFooter::observe(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false])
                    .max_height(footer.body_height_at_least(ui, 20.0)).show(ui, |ui| {
                    match &*dialog {
                        Dialog::Add(_) => {
                            ui.label(TRUST); ui.label(FORMAT);
                            ui.label("色や明るさがおかしいモデル、固有の余白処理が必要なモデルには対応しません。追加したモデルは端末内に写して使い、再配布しません。");
                            if !busy && !review && ui.button("ONNX ファイルを選ぶ…").clicked() { action = DialogAction::Pick; }
                            if let RegistryOperation::Review(model) = &snapshot.operation {
                                ui.label(format!("検査済み: {} 倍 / タイル {} px / {}", model.tensors.scale, model.tensors.tile_size, crate::ui_helpers::format_bytes(model.size)));
                            }
                        }
                        Dialog::Delete(_) => {
                            ui.label("このモデルを選んでいるページ・標準・選択の型の枠では拡大しなくなり、理由が表示されます。");
                            ui.label("削除しても次の起動まで容量は空きません。同じファイルを追加し直しても、以前の選択には戻りません。");
                        }
                        Dialog::Rename(..) => {}
                    }
                    if !busy && (review || matches!(dialog, Dialog::Rename(..))) {
                        match dialog {
                            Dialog::Add(name_dialog) | Dialog::Rename(_, name_dialog) => draw_metadata_fields(ui, name, memo, name_dialog),
                            Dialog::Delete(_) => {}
                        }
                    }
                    if busy { ui.spinner(); ui.label(if saving { "保存中…" } else { "検査中… (取消後は処理の終了を待つ場合があります)" }); }
                    if let Some(error) = error { ui.colored_label(ui.visuals().error_fg_color, error); }
                })
            });
            let footer_action = footer.show(ui, draw_footer);
            if !matches!(footer_action, DialogAction::None) {
                action = footer_action;
            }
        });
    if !open && !saving {
        action = DialogAction::Cancel;
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    fn review() -> UserRegistrySnapshot {
        let mut snapshot = crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル");
        let model = &snapshot.items[0];
        snapshot.operation =
            RegistryOperation::Review(crate::ai::user_upscale_registry::InspectedModel {
                id: model.id,
                default_name: model.name.clone(),
                sha256: "0".repeat(64),
                size: model.file_identity.size,
                tensors: model.tensors,
            });
        snapshot
    }

    #[test]
    fn user_upscale_duplicate_event_names_registered_model_and_keeps_add_dialog() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.user_upscale.dialog = Some(Dialog::Add(TextInputDialogState::Closed));
        let snapshot = crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル");
        app.accept_user_registry_update(
            Arc::new(snapshot),
            vec![RegistryEvent::AlreadyRegistered("写真用モデル".into())],
        );

        let expected = "同じモデルは「写真用モデル」として登録済みです";
        assert_eq!(app.user_upscale.error.as_deref(), Some(expected));
        assert!(matches!(app.user_upscale.dialog, Some(Dialog::Add(_))));
        assert_eq!(
            app.feedback_toasts_for_test.last(),
            Some(&(expected.to_owned(), crate::feedback::FeedbackKind::Warning))
        );
    }

    #[cfg(windows)]
    #[test]
    fn user_upscale_new_inspection_clears_previous_error_at_submission() {
        let mut state = UserUpscaleUi {
            registry: Some(UserUpscaleRegistry::for_typing_test(
                crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル"),
            )),
            dialog: Some(Dialog::Add(TextInputDialogState::Closed)),
            error: Some("前のモデルの検査エラー".into()),
            ..Default::default()
        };

        // The disposable service has a disconnected sender. Admission still
        // reaches Inspecting before returning the new submission error.
        let result = state.apply_dialog_action(
            DialogAction::Inspect("next.onnx".into()),
            &RegistryOperation::Idle,
        );
        assert_eq!(result.unwrap_err(), "モデルの処理を開始できません");
        assert!(state.error.is_none(), "the previous error must be retired");
        assert!(matches!(state.dialog, Some(Dialog::Add(_))));
    }

    #[cfg(windows)]
    #[test]
    fn user_upscale_all_save_operations_clear_previous_error_at_submission() {
        let idle = crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル");
        let id = idle.items[0].id;
        for (dialog, snapshot) in [
            (Dialog::Add(TextInputDialogState::Open), review()),
            (Dialog::Rename(id, TextInputDialogState::Open), idle.clone()),
            (Dialog::Delete(id), idle),
        ] {
            let mut state = UserUpscaleUi {
                registry: Some(UserUpscaleRegistry::for_typing_test(snapshot)),
                dialog: Some(dialog),
                name: "新しい名前".into(),
                error: Some("前の保存エラー".into()),
                ..Default::default()
            };

            let operation = state.registry.as_ref().unwrap().snapshot();
            let result = state.apply_dialog_action(DialogAction::Save, &operation.operation);
            assert_eq!(result.unwrap_err(), "モデルの処理を開始できません");
            assert!(state.error.is_none(), "the previous error must be retired");
            assert!(state.dialog.is_some());
        }
    }

    #[cfg(windows)]
    #[test]
    fn user_upscale_cancel_clears_previous_error_while_cancelling() {
        let mut inspecting = crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル");
        inspecting.operation = RegistryOperation::Inspecting;
        for snapshot in [review(), inspecting] {
            let mut state = UserUpscaleUi {
                registry: Some(UserUpscaleRegistry::for_typing_test(snapshot)),
                dialog: Some(Dialog::Add(TextInputDialogState::Closed)),
                error: Some("前の検査・保存エラー".into()),
                ..Default::default()
            };
            let operation = state.registry.as_ref().unwrap().snapshot();
            state
                .apply_dialog_action(DialogAction::Cancel, &operation.operation)
                .unwrap();
            assert!(state.error.is_none());
            assert!(state.dialog.is_some());
            assert!(matches!(
                state.registry.as_ref().unwrap().snapshot().operation,
                RegistryOperation::Cancelling
            ));
        }
    }

    #[cfg(windows)]
    #[test]
    fn user_upscale_file_picker_cancel_preserves_previous_error() {
        let mut state = UserUpscaleUi {
            registry: Some(UserUpscaleRegistry::for_typing_test(
                crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル"),
            )),
            dialog: Some(Dialog::Add(TextInputDialogState::Closed)),
            error: Some("前のモデルの検査エラー".into()),
            ..Default::default()
        };
        let picked_path: Option<std::path::PathBuf> = None;
        state
            .apply_dialog_action(
                picked_path.map(DialogAction::Inspect).unwrap_or_default(),
                &RegistryOperation::Idle,
            )
            .unwrap();
        assert_eq!(state.error.as_deref(), Some("前のモデルの検査エラー"));
        assert!(matches!(state.dialog, Some(Dialog::Add(_))));
        assert!(matches!(
            state.registry.as_ref().unwrap().snapshot().operation,
            RegistryOperation::Idle
        ));
    }

    #[cfg(windows)]
    fn assert_completion_keeps_preferences_key_ownership(make_event: fn() -> RegistryEvent) {
        use super::super::preferences::PreferencesPage;

        for (key, dirty, searching) in [
            (egui::Key::Escape, false, false),
            (egui::Key::Escape, true, false),
            (egui::Key::Escape, true, true),
            (egui::Key::Enter, false, true),
            (egui::Key::Enter, true, true),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let idle = Arc::new(crate::ai::user_upscale_registry::snapshot_for_test(
                "写真用モデル",
            ));
            let mut busy = (*idle).clone();
            let event = make_event();
            busy.operation = match &event {
                RegistryEvent::Published { .. } => RegistryOperation::Saving,
                RegistryEvent::Cancelled => RegistryOperation::Cancelling,
                _ => unreachable!(),
            };
            app.user_upscale.registry = Some(UserUpscaleRegistry::for_typing_test(busy));
            app.user_upscale.dialog = Some(Dialog::Delete(idle.items[0].id));
            app.open_preferences_page(PreferencesPage::AiBackend);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(|ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::ime_focus::install_ime_input_policy(ctx);
                })
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    move |root,
                          (app, completion): &mut (
                        crate::app::AppTestEnvForTest,
                        Option<RegistryEvent>,
                    )| {
                        let ctx = root.ctx();
                        app.update_ime_state(ctx);
                        if let Some(event) = completion.take() {
                            // Use the production completion consumer before drawing, as logic_service does.
                            assert_eq!(
                                ctx.memory(|memory| memory.top_modal_layer()),
                                Some(user_upscale_backdrop_layer())
                            );
                            app.accept_user_registry_update(idle.clone(), vec![event]);
                            assert!(!app.user_upscale_modal_open());
                            assert!(ctx.input(|input| input.key_pressed(key)));
                            assert!(app.user_upscale_blocks_preferences_keys(ctx));
                        }
                        app.show_preferences_dialog(ctx);
                    },
                    (app, None),
                );
            harness.run_steps(12);
            let initial_restore = harness.state().0.settings.preferences_restore_position;
            {
                let draft = harness.state_mut().0.pref_state.as_mut().unwrap();
                if dirty {
                    draft.settings.preferences_restore_position = !initial_restore;
                }
                if searching {
                    draft.search_query = "アップスケール".into();
                    draft.showing_results = true;
                }
            }
            harness.ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
            harness.state_mut().1 = Some(make_event());
            harness.key_press(key);
            harness.run_steps(1);
            let app = &harness.state().0;
            assert!(!app.user_upscale_modal_open());
            assert!(
                app.show_preferences,
                "completion must not close preferences: {event:?}, {key:?}"
            );
            assert!(
                !app.show_preferences_discard_confirm,
                "completion must not ask to discard the draft"
            );
            let draft = app.pref_state.as_ref().unwrap();
            assert_eq!(
                draft.settings.preferences_restore_position,
                initial_restore ^ dirty
            );
            assert_eq!(
                draft.search_query,
                if searching {
                    "アップスケール"
                } else {
                    ""
                }
            );
            assert_eq!(draft.showing_results, searching);

            // The boundary expires naturally; no sticky state may swallow a later key.
            harness.run_steps(12);
            assert!(
                !harness
                    .state()
                    .0
                    .user_upscale_blocks_preferences_keys(&harness.ctx)
            );
            if key == egui::Key::Enter {
                harness.ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
                harness.key_press(egui::Key::Enter);
                harness.run_steps(1);
                assert!(
                    !harness
                        .state()
                        .0
                        .pref_state
                        .as_ref()
                        .unwrap()
                        .showing_results,
                    "Enter must select a search result once the modal boundary is gone"
                );
            }
            {
                let draft = harness.state_mut().0.pref_state.as_mut().unwrap();
                draft.settings.preferences_restore_position = initial_restore;
                draft.search_query.clear();
                draft.showing_results = false;
            }
            harness.key_press(egui::Key::Escape);
            harness.run_steps(1);
            assert!(
                !harness.state().0.show_preferences,
                "Escape without a child modal must still close clean preferences"
            );
            assert!(!harness.state().0.show_preferences_discard_confirm);
        }
    }

    #[cfg(windows)]
    #[test]
    fn user_upscale_published_completion_keeps_preferences_enter_escape_owned_by_modal() {
        assert_completion_keeps_preferences_key_ownership(|| RegistryEvent::Published {
            deleted: None,
        });
    }

    #[cfg(windows)]
    #[test]
    fn user_upscale_cancelled_completion_keeps_preferences_enter_escape_owned_by_modal() {
        assert_completion_keeps_preferences_key_ownership(|| RegistryEvent::Cancelled);
    }

    #[cfg(windows)]
    #[test]
    fn user_upscale_modal_keeps_preferences_opaque_and_blocks_background_until_cancel() {
        use super::super::preferences::{PreferencesOpenRequest, PreferencesPage};
        use egui_kittest::kittest::NodeT;

        use super::super::modal_backdrop::test_support::{click_at, painted_rects};

        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            let mut app = crate::app::setup_app_for_test();
            let snapshot = crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル");
            let id = snapshot.items[0].id;
            app.user_upscale.registry = Some(UserUpscaleRegistry::for_typing_test(snapshot));
            app.open_preferences_request(PreferencesOpenRequest {
                page: PreferencesPage::AiBackend,
                anchor: Some("ai-backend/upscale-models"),
            });
            let mut harness = crate::test_ui::builder()
                .with_context_setup(move |ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::ime_focus::install_ime_input_policy(ctx);
                    crate::os_theme::apply_resolved(ctx, theme);
                })
                .with_size(egui::vec2(1600.0, 1600.0))
                .build_ui_state(
                    |root, app| {
                        app.update_ime_state(root.ctx());
                        app.poll_user_upscale_models(root.ctx());
                        app.show_preferences_dialog(root.ctx());
                    },
                    app,
                );
            harness.run_steps(20);
            // egui::Window::new(title) hashes `title.text()` (an Option<Cow<str>>), not the bare str.
            let background = egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique(Some(std::borrow::Cow::Borrowed("環境設定"))),
            );
            let backdrop = user_upscale_backdrop_layer();
            let dialog = egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("user-upscale-dialog"),
            );
            let fill = egui::Frame::window(&harness.ctx.global_style()).fill;
            assert_eq!(fill.a(), 255);
            let backdrop_color = egui::Modal::new(backdrop.id).backdrop_color;
            // The second Add also exercises the reused Window/backdrop layers.
            for action in [
                ManagementAction::Add,
                ManagementAction::Rename(id),
                ManagementAction::Delete(id),
                ManagementAction::Add,
            ] {
                let ctx = harness.ctx.clone();
                harness
                    .state_mut()
                    .apply_user_model_management(&ctx, action);
                // A leaked Add would clear this draft even if the dialog kind stayed Add.
                harness.state_mut().user_upscale.name = "保持する名前".into();
                harness.run_steps(12);
                // Keep parent targets exposed: clicks must reach the backdrop, not child controls.
                let mut area = egui::AreaState::load(&harness.ctx, dialog.id).unwrap();
                area.set_left_top_pos(egui::pos2(950.0, 40.0));
                harness
                    .ctx
                    .memory_mut(|memory| memory.areas_mut().set_state(dialog, area));
                harness.run_steps(12);
                let layers: Vec<_> = harness.ctx.memory(|memory| memory.layer_ids().collect());
                let at = |layer| {
                    layers
                        .iter()
                        .position(|candidate| *candidate == layer)
                        .unwrap()
                };
                assert!(at(background) < at(backdrop));
                assert_eq!(at(backdrop) + 1, at(dialog));
                assert_eq!(
                    harness.ctx.memory(|memory| memory.top_modal_layer()),
                    Some(backdrop)
                );
                assert!(
                    !harness
                        .ctx
                        .memory(|memory| memory.allows_interaction(background))
                );
                assert!(
                    harness
                        .ctx
                        .memory(|memory| memory.allows_interaction(dialog))
                );
                let rects = painted_rects(harness.output());
                assert!(
                    rects
                        .iter()
                        .any(|rect| rect.rect == harness.ctx.content_rect()
                            && rect.fill == backdrop_color)
                );
                for layer in [background, dialog] {
                    let window = harness
                        .ctx
                        .memory(|memory| memory.area_rect(layer.id))
                        .unwrap();
                    assert!(
                        rects
                            .iter()
                            .any(|rect| (rect.rect.left() - window.left()).abs() <= 1.0
                                && (rect.rect.width() - window.width()).abs() <= 1.0
                                && (rect.rect.height() - window.height()).abs() <= 1.0
                                && rect.fill == fill),
                        "Window frame must remain fully opaque: {layer:?}"
                    );
                }
                let original =
                    std::mem::discriminant(&harness.state().user_upscale.dialog.unwrap());
                // Raw pointer events exercise hit testing rather than AccessKit's disabled gate.
                for label in ["追加…", "  OK  "] {
                    let pos = harness.get_by_label(label).rect().center();
                    let window = harness
                        .ctx
                        .memory(|memory| memory.area_rect(dialog.id))
                        .unwrap();
                    assert!(
                        !window.contains(pos),
                        "background target must be exposed: {label}"
                    );
                    click_at(&mut harness, pos);
                    assert_eq!(harness.state().user_upscale.name, "保持する名前");
                    assert!(harness.state().show_preferences);
                    assert!(harness.state().pref_state.is_some());
                    assert_eq!(
                        std::mem::discriminant(&harness.state().user_upscale.dialog.unwrap()),
                        original
                    );
                }
                let window = harness
                    .ctx
                    .memory(|memory| memory.area_rect(dialog.id))
                    .unwrap();
                let cancel = harness
                    .get_all_by_label("キャンセル")
                    .find(|node| window.contains_rect(node.rect()))
                    .unwrap();
                assert!(!cancel.accesskit_node().is_disabled());
                let pos = cancel.rect().center();
                click_at(&mut harness, pos);
                harness.run_steps(12);
                assert!(!harness.state().user_upscale_modal_open());
                assert!(harness.state().show_preferences);
                assert!(
                    harness
                        .ctx
                        .memory(|memory| memory.top_modal_layer())
                        .is_none()
                );
                assert!(
                    harness
                        .ctx
                        .memory(|memory| memory.allows_interaction(background))
                );
                // Positive control: the same parent button works again after cancellation.
                let pos = harness.get_by_label("追加…").rect().center();
                click_at(&mut harness, pos);
                harness.run_steps(12);
                assert!(matches!(
                    harness.state().user_upscale.dialog,
                    Some(Dialog::Add(_))
                ));
                let window = harness
                    .ctx
                    .memory(|memory| memory.area_rect(dialog.id))
                    .unwrap();
                let pos = harness
                    .get_all_by_label("キャンセル")
                    .find(|node| window.contains_rect(node.rect()))
                    .unwrap()
                    .rect()
                    .center();
                click_at(&mut harness, pos);
                harness.run_steps(12);
                assert!(!harness.state().user_upscale_modal_open());
            }
            // Close the clean preferences draft without writing settings.
            let pos = harness.get_by_label("キャンセル").rect().center();
            click_at(&mut harness, pos);
            assert!(!harness.state().show_preferences);
        }
    }

    #[test]
    fn user_upscale_registration_small_viewport_keeps_footer_clickable() {
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            let snapshot = review();
            let mut dialog = Dialog::Add(TextInputDialogState::AwaitingFocus);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    move |ui, state: &mut (String, String, bool)| {
                        state.2 |= matches!(
                            draw_dialog(
                                ui.ctx(),
                                &mut dialog,
                                &snapshot,
                                &mut state.0,
                                &mut state.1,
                                None
                            ),
                            DialogAction::Save
                        );
                    },
                    ("写真用モデル".to_owned(), String::new(), false),
                );
            harness.run();
            harness.get_by_label("登録").click();
            harness.run();
            assert!(
                harness.state().2,
                "registration footer must remain reachable at {size:?}"
            );
        }
    }

    #[test]
    fn user_upscale_management_loading_and_read_only_disable_mutation() {
        for phase in [
            RegistryPhase::Loading,
            RegistryPhase::ReadOnly("登録表が壊れています".into()),
        ] {
            let mut snapshot = crate::ai::user_upscale_registry::snapshot_for_test("写真");
            snapshot.phase = phase;
            let selected = Some(snapshot.items[0].id);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700.0, 500.0))
                .build_ui_state(
                    |ui, view| draw_management(ui, view),
                    ModelManagementView {
                        snapshot: Some(Arc::new(snapshot)),
                        selected,
                        action: None,
                    },
                );
            harness.run();
            harness.get_by_label("追加…").click();
            harness.run();
            assert!(harness.state().action.is_none());
            harness.get_by_label("削除").click();
            harness.run();
            assert!(harness.state().action.is_none());
        }
    }

    mod gpu_tests {
        use super::*;

        fn snapshot(name: &str, registration: bool, theme: crate::os_theme::ResolvedTheme) {
            let registry = review();
            // The list is shown in its normal idle state; the review state belongs to the dialog.
            let idle = crate::ai::user_upscale_registry::snapshot_for_test("写真用モデル");
            let mut view = ModelManagementView {
                selected: Some(idle.items[0].id),
                snapshot: Some(Arc::new(idle)),
                action: None,
            };
            let mut model_name = "写真用モデル".to_owned();
            let mut memo = "作者とライセンスを確認しました".to_owned();
            let mut dialog = Dialog::Add(TextInputDialogState::AwaitingFocus);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(546.5, 307.0))
                .build_ui(move |ui| {
                    crate::os_theme::apply_resolved(ui.ctx(), theme);
                    if registration {
                        let _ = draw_dialog(
                            ui.ctx(),
                            &mut dialog,
                            &registry,
                            &mut model_name,
                            &mut memo,
                            None,
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| draw_management(ui, &mut view));
                    }
                });
            harness.run();
            harness.snapshot(name);
        }

        #[test]
        fn user_upscale_list_light() {
            snapshot(
                "user_upscale_list_light",
                false,
                crate::os_theme::ResolvedTheme::Light,
            );
        }
        #[test]
        fn user_upscale_list_dark() {
            snapshot(
                "user_upscale_list_dark",
                false,
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
        #[test]
        fn user_upscale_register_light() {
            snapshot(
                "user_upscale_register_light",
                true,
                crate::os_theme::ResolvedTheme::Light,
            );
        }
        #[test]
        fn user_upscale_register_dark() {
            snapshot(
                "user_upscale_register_dark",
                true,
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
    }
}

#[cfg(test)]
pub(super) fn draw_footer_regression_fixture(ctx: &egui::Context) {
    let _ = draw_dialog(
        ctx,
        &mut Dialog::Add(TextInputDialogState::Closed),
        &crate::ai::user_upscale_registry::snapshot_for_test("Model"),
        &mut String::new(),
        &mut String::new(),
        Some(&"Long error message. ".repeat(200)),
    );
}
