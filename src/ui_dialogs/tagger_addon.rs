//! Cached model management. Captured item targets belong only to AutoTagActivity.
use crate::addon::{AddonEvent, AddonOperation, AddonStatus, InstallProgress};
use crate::app::App;
use crate::auto_tag_job::{AutoTagActivity, AutoTagProgress};
use crate::feedback::FeedbackKind;
use crate::tagger_addon::TaggerAddon;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, PartialEq)]
enum Dialog {
    Checking,
    Confirm,
    Running,
    RemoveConfirm,
    Done,
    Cancelled,
    Error(String),
}

impl Dialog {
    fn is_modal(&self) -> bool {
        matches!(self, Self::Checking | Self::Confirm | Self::RemoveConfirm)
    }
}

#[derive(Default)]
pub(crate) struct TaggerSetup {
    addon: TaggerAddon,
    dialog: Option<Dialog>,
    folder_result: Option<mpsc::Receiver<Result<(), String>>>,
}

#[derive(Clone, Default)]
pub(crate) struct TaggerPreferencesView {
    pub status: String,
    pub size: String,
    pub path: PathBuf,
    pub busy: bool,
    pub activity: String,
    pub can_remove: bool,
}

impl TaggerSetup {
    pub(crate) fn modal_open(&self) -> bool {
        self.dialog.as_ref().is_some_and(Dialog::is_modal)
    }

    pub(crate) fn blocks_auto_tag_deletion(&self) -> bool {
        self.dialog.is_some()
            || self.addon.is_scanning()
            || self.addon.operation() != AddonOperation::None
    }

    pub(crate) fn finishing_operation(&self) -> bool {
        matches!(
            self.addon.operation(),
            AddonOperation::Cancelling | AddonOperation::Removing
        )
    }

    fn view(&self, activity_busy: bool) -> TaggerPreferencesView {
        let (status, size, installed) = match self.addon.status() {
            AddonStatus::Valid { bytes, .. } => (
                "導入済みです".into(),
                format!("{:.2} GB", *bytes as f64 / 1e9),
                true,
            ),
            AddonStatus::Missing => ("未導入です".into(), "約 0.84 GB".into(), false),
            AddonStatus::Corrupt(message) => (
                format!("導入データを確認できません: {message}"),
                "約 0.84 GB".into(),
                true,
            ),
        };
        let busy = activity_busy
            || self.addon.is_scanning()
            || self.addon.operation() != AddonOperation::None;
        let activity = match self.addon.operation() {
            AddonOperation::Installing => "ダウンロード中です",
            AddonOperation::Cancelling | AddonOperation::Removing => "前の処理を片付けています",
            AddonOperation::None if self.addon.is_scanning() => "モデルを確認中...",
            AddonOperation::None if activity_busy => "AI のタグを処理中です",
            AddonOperation::None => "",
        }
        .into();
        TaggerPreferencesView {
            status,
            size,
            path: self.addon.root().into(),
            busy,
            activity,
            can_remove: installed && !busy,
        }
    }
}

impl App {
    fn auto_tag_waiting_for_model(&self) -> bool {
        matches!(
            self.auto_tag.as_deref(),
            Some(AutoTagActivity::PreparingModel { .. })
        )
    }

    fn tagger_activity_busy(&self) -> bool {
        self.auto_tag
            .as_deref()
            .is_some_and(AutoTagActivity::blocks_model_removal)
    }

    /// Preferences downloads have no captured targets and never create an activity.
    pub(crate) fn request_tagger_addon_setup(&mut self, ctx: &egui::Context) {
        if self.tagger_activity_busy() {
            return;
        }
        self.request_tagger_model_check(ctx);
    }

    pub(crate) fn request_tagger_model_for_auto_tags(&mut self, ctx: &egui::Context) {
        if !self.auto_tag_waiting_for_model() {
            return;
        }
        self.request_tagger_model_check(ctx);
    }

    fn request_tagger_model_check(&mut self, ctx: &egui::Context) {
        crate::perf::event("auto_tag", "model_setup", None, self.input_seq, &[]);
        if matches!(
            self.tagger_setup.dialog,
            Some(Dialog::Checking | Dialog::Confirm | Dialog::RemoveConfirm)
        ) {
            return;
        }
        if self.tagger_setup.addon.operation() != AddonOperation::None {
            self.tagger_setup.dialog = Some(Dialog::Running);
        } else {
            self.tagger_setup.addon.request_scan();
            self.tagger_setup.dialog = Some(Dialog::Checking);
        }
        ctx.request_repaint();
    }

    fn start_auto_tags_with_installed_model(&mut self, ctx: &egui::Context) {
        // This is deliberately also checked for preferences-only completion.
        if !self.auto_tag_waiting_for_model() {
            return;
        }
        let Some(model_path) = self
            .tagger_setup
            .addon
            .installed_model_path()
            .map(ToOwned::to_owned)
        else {
            self.fail_tagger_setup("取得したモデルを確認できませんでした".into());
            return;
        };
        let config = crate::ai::auto_tag_job_worker::AutoTagWorkerConfig {
            metadata_path: crate::tagger_addon::metadata_path(&model_path),
            model_path,
            tags_db_path: crate::tags_db::TagsDb::db_path(),
            rotation_db_path: crate::rotation_db::RotationDb::db_path(),
            raw: crate::raw::RawDecodeContext::new(
                std::sync::Arc::clone(&self.raw_develop_executor),
                self.settings.raw_brightness,
            ),
            book_cover_env: self.book_cover_env(),
            input_seq: self.input_seq,
        };
        if self.auto_tag_model_ready(ctx, config).is_ok() {
            self.show_auto_tag_progress = true;
        }
    }

    fn cancel_auto_tag_model_preparation(&mut self) {
        if self.auto_tag_waiting_for_model() {
            self.stop_auto_tag_job();
        }
    }

    fn fail_tagger_setup(&mut self, error: String) {
        if self.auto_tag_waiting_for_model() {
            self.finish_auto_tag_start_failure(error.clone(), AutoTagProgress::default());
        } else {
            crate::logger::log(format!("[Tagger addon] {error}"));
            self.show_feedback_result(
                format!("AI タグ付けモデルの処理に失敗しました: {error}"),
                FeedbackKind::Error,
            );
        }
        self.tagger_setup.dialog = Some(Dialog::Error(error));
    }

    pub(crate) fn refresh_tagger_preferences(&mut self, _ctx: &egui::Context) {
        if self
            .pref_state
            .as_ref()
            .is_some_and(|state| state.selected == super::preferences::PreferencesPage::AiTagging)
        {
            self.tagger_setup.addon.request_scan();
        }
        let view = self.tagger_setup.view(self.tagger_activity_busy());
        if let Some(state) = self.pref_state.as_mut() {
            state.tagger_view = view;
        }
    }

    pub(crate) fn process_tagger_preferences_requests(&mut self, ctx: &egui::Context) {
        let Some(state) = self.pref_state.as_mut() else {
            return;
        };
        let download = std::mem::take(&mut state.tagger_download_requested);
        let remove = std::mem::take(&mut state.tagger_remove_requested);
        let folder = std::mem::take(&mut state.tagger_folder_requested);
        if download && !self.tagger_setup.view(self.tagger_activity_busy()).busy {
            self.request_tagger_addon_setup(ctx);
        }
        if remove
            && self
                .tagger_setup
                .view(self.tagger_activity_busy())
                .can_remove
        {
            self.tagger_setup.dialog = Some(Dialog::RemoveConfirm);
        }
        if folder {
            self.open_tagger_folder(ctx, self.tagger_setup.addon.root().to_owned());
        }
    }

    pub(crate) fn open_auto_tag_dictionary_folder(&mut self, ctx: &egui::Context) {
        self.open_tagger_folder(ctx, crate::data_dir::get().join("tagger"));
    }

    fn open_tagger_folder(&mut self, ctx: &egui::Context, dir: PathBuf) {
        if self.tagger_setup.folder_result.is_none() {
            let (tx, rx) = mpsc::channel();
            let repaint = ctx.clone();
            match std::thread::Builder::new()
                .name("tagger-open-folder".into())
                .spawn(move || {
                    let result = std::fs::create_dir_all(&dir).and_then(|_| {
                        std::process::Command::new("explorer.exe")
                            .arg(&dir)
                            .spawn()
                            .map(|_| ())
                    });
                    let _ = tx.send(result.map_err(|error| error.to_string()));
                    repaint.request_repaint();
                }) {
                Ok(_) => self.tagger_setup.folder_result = Some(rx),
                Err(error) => {
                    crate::logger::log(format!("[Tagger addon] open folder: {error}"));
                    self.show_feedback_result(
                        format!("フォルダを開けませんでした: {error}"),
                        FeedbackKind::Error,
                    );
                }
            }
        }
    }

    pub(crate) fn poll_tagger_setup(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.tagger_setup.folder_result {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("フォルダを開く処理が終了しました".into()))
                }
            };
            if let Some(result) = result {
                self.tagger_setup.folder_result = None;
                if let Err(error) = result {
                    crate::logger::log(format!("[Tagger addon] open folder: {error}"));
                    self.show_feedback_result(
                        format!("フォルダを開けませんでした: {error}"),
                        FeedbackKind::Error,
                    );
                }
            }
        }
        for _ in 0..64 {
            let cancelling = self.tagger_setup.addon.operation() == AddonOperation::Cancelling;
            let Some(event) = self.tagger_setup.addon.poll() else {
                break;
            };
            self.handle_tagger_addon_event(ctx, event, cancelling);
        }
        if matches!(self.tagger_setup.dialog, Some(Dialog::Checking))
            && !self.tagger_setup.addon.is_scanning()
        {
            if self.tagger_setup.addon.installed_model_path().is_some() {
                self.tagger_setup.dialog = None;
                if self.auto_tag_waiting_for_model() {
                    self.start_auto_tags_with_installed_model(ctx);
                } else {
                    self.tagger_setup.dialog = Some(Dialog::Done);
                }
            } else {
                self.tagger_setup.dialog = Some(Dialog::Confirm);
            }
        }
        if self.tagger_setup.addon.is_scanning()
            || self.tagger_setup.addon.operation() != AddonOperation::None
            || self.tagger_setup.folder_result.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn handle_tagger_addon_event(
        &mut self,
        ctx: &egui::Context,
        event: AddonEvent,
        cancelling: bool,
    ) {
        match event {
            AddonEvent::Installed { .. } => {
                if cancelling {
                    self.cancel_auto_tag_model_preparation();
                    if self.tagger_setup.dialog.is_some() {
                        self.tagger_setup.dialog = Some(Dialog::Cancelled);
                    }
                } else {
                    self.tagger_setup.dialog = None;
                    if self.auto_tag_waiting_for_model() {
                        self.start_auto_tags_with_installed_model(ctx);
                    } else {
                        self.tagger_setup.dialog = Some(Dialog::Done);
                        self.show_feedback_result(
                            "AI タグ付けモデルの準備ができました".into(),
                            FeedbackKind::Info,
                        );
                    }
                }
            }
            AddonEvent::Cancelled => {
                self.cancel_auto_tag_model_preparation();
                if self.tagger_setup.dialog.is_some() {
                    self.tagger_setup.dialog = Some(Dialog::Cancelled);
                }
            }
            AddonEvent::Error { message } => self.fail_tagger_setup(message),
            AddonEvent::Removed => self.tagger_setup.dialog = None,
            AddonEvent::StatusChanged => {}
        }
    }

    pub(crate) fn show_tagger_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.tagger_setup.dialog.take() else {
            return;
        };
        let action = draw_dialog(
            ctx,
            &dialog,
            self.tagger_setup.addon.progress(),
            self.tagger_setup.addon.operation(),
            self.tagger_setup.addon.root(),
            self.show_preferences,
        );
        match action {
            Action::Download => match self.tagger_setup.addon.start_install() {
                Ok(()) => dialog = Dialog::Running,
                Err(error) => {
                    self.fail_tagger_setup(error);
                    return;
                }
            },
            Action::Remove if !self.tagger_activity_busy() => {
                match self.tagger_setup.addon.start_remove() {
                    Ok(()) => dialog = Dialog::Running,
                    Err(error) => {
                        self.fail_tagger_setup(error);
                        return;
                    }
                }
            }
            Action::Cancel => {
                self.tagger_setup.addon.cancel();
                self.cancel_auto_tag_model_preparation();
            }
            Action::Close => {
                self.tagger_setup.addon.cancel();
                self.cancel_auto_tag_model_preparation();
                return;
            }
            Action::None | Action::Remove => {}
        }
        self.tagger_setup.dialog = Some(dialog);
    }

    pub(crate) fn stop_tagger_setup_for_exit(&mut self) {
        self.tagger_setup.addon.cancel();
        self.cancel_auto_tag_model_preparation();
    }
}

#[derive(Debug, Default, PartialEq)]
enum Action {
    #[default]
    None,
    Download,
    Remove,
    Cancel,
    Close,
}

fn draw_dialog(
    ctx: &egui::Context,
    dialog: &Dialog,
    progress: &InstallProgress,
    operation: AddonOperation,
    root: &std::path::Path,
    preferences_open: bool,
) -> Action {
    let mut open = true;
    let mut action = Action::None;
    let screen = ctx.content_rect();
    let margin = 16.0;
    let modal = super::modal_backdrop::ModalWindow::new(egui::Id::unique("tagger_model_dialog"));
    if super::modal_backdrop::preferences_model_backdrop(preferences_open, dialog.is_modal()) {
        modal.show_backdrop(ctx, egui::Id::unique("tagger_model_dialog_backdrop"));
    }
    modal.window("AI タグ付けの追加モデル")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_pos(screen.min + egui::vec2(margin, margin))
        .default_width(520.0_f32.min((screen.width() - 2.0 * margin).max(160.0)))
        .default_height((screen.height() - 2.0 * margin).min(380.0))
        .max_height((screen.height() - 2.0 * margin).max(120.0))
        .show(ctx, |ui| {
            let footer = ui.spacing().interact_size.y + ui.spacing().item_spacing.y + 12.0;
            let body_height = (ui.available_height() - footer).max(20.0);
            ui.style_mut().spacing.scroll = super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            egui::ScrollArea::vertical().max_height(body_height).auto_shrink([false, true]).show(ui, |ui| {
                match dialog {
                    Dialog::Checking => { ui.label("モデルを確認中..."); }
                    Dialog::Confirm => {
                        ui.label("画像に AI でタグと内容の区分を付ける追加モデルを取得します。");
                        ui.label("取得するもの: haruka-tagger (約 0.84 GB)");
                        crate::ai::model_footprint::draw_addon(ui, crate::ai::model_footprint::AddonKind::Tagger);
                        ui.label("ライセンス: Apache License 2.0 (土台: MIT。LICENSE と NOTICE を同時に取得)");
                        ui.label("取得元: mImageViewer の GitHub Releases (tagger-model-v1)");
                        ui.label("画像は PC の外へ出ません。");
                    }
                    Dialog::Running => super::model_addon::draw_download_status(ui, progress, operation),
                    Dialog::RemoveConfirm => {
                        ui.label("AI タグ付けの追加モデルを削除しますか？");
                        ui.label("作成済みのタグと辞書は残ります。必要になったら再ダウンロードできます。");
                    }
                    Dialog::Done => { ui.label("AI タグ付けモデルの準備ができました。"); }
                    Dialog::Cancelled => { ui.label("ダウンロードをキャンセルしました。"); }
                    Dialog::Error(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, "モデルの処理に失敗しました");
                        ui.label(error);
                    }
                }
                ui.add_space(8.0);
                ui.label(format!("保存先: {}", root.display()));
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| match dialog {
                Dialog::Confirm => {
                    if ui.button("ダウンロード").clicked() { action = Action::Download; }
                    if ui.button("今はしない").clicked() { action = Action::Close; }
                }
                Dialog::RemoveConfirm => {
                    if ui.button("削除する").clicked_by(egui::PointerButton::Primary) { action = Action::Remove; }
                    if ui.button("今はしない").clicked() { action = Action::Close; }
                }
                Dialog::Running => {
                    if super::model_addon::draw_download_cancel(ui, operation) { action = Action::Cancel; }
                }
                _ => { if ui.button("閉じる").clicked() { action = Action::Close; } }
            });
        });
    if !open {
        action = Action::Close;
    }
    action
}

pub(super) fn draw_preferences(
    ui: &mut egui::Ui,
    view: &TaggerPreferencesView,
) -> (bool, bool, bool) {
    ui.label(egui::RichText::new("AI タグ付けの追加モデル").strong());
    ui.label("画像のタグと内容の区分を PC 内で作成します。");
    ui.add_space(8.0);
    ui.label(&view.status);
    ui.label(format!("モデルの大きさ: {}", view.size));
    crate::ai::model_footprint::draw_addon(ui, crate::ai::model_footprint::AddonKind::Tagger);
    ui.label("モデル: haruka-tagger / ライセンス: Apache License 2.0 (土台: MIT)");
    ui.label("取得元: mImageViewer の GitHub Releases (tagger-model-v1)");
    ui.label(format!("保存先: {}", view.path.display()));
    if !view.activity.is_empty() {
        ui.label(&view.activity);
    }
    ui.add_space(8.0);
    super::model_addon::draw_actions(ui, view.busy, view.can_remove)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    fn preparing() -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        app.request_auto_tags(vec!["a.png".into()].into()).unwrap();
        app
    }

    #[test]
    fn auto_tag_model_setup_cancel_and_error_finish_the_single_target_owner() {
        let ctx = egui::Context::default();
        for case in 0..3 {
            let mut app = preparing();
            if case == 0 {
                app.cancel_auto_tag_model_preparation();
            } else if case == 1 {
                app.handle_tagger_addon_event(&ctx, AddonEvent::Cancelled, false);
            } else {
                app.handle_tagger_addon_event(
                    &ctx,
                    AddonEvent::Error {
                        message: "failed".into(),
                    },
                    false,
                );
            }
            assert!(matches!(
                app.auto_tag.as_deref(),
                Some(AutoTagActivity::Finished { .. })
            ));
            assert!(!app.auto_tag_blocks_import());
        }
    }

    #[test]
    fn auto_tag_preferences_only_completion_never_creates_a_job() {
        let mut app = crate::app::setup_app_for_test();
        app.handle_tagger_addon_event(
            &egui::Context::default(),
            AddonEvent::Installed {
                model_id: "test".into(),
            },
            false,
        );
        assert!(app.auto_tag.is_none());
        assert!(!app.show_auto_tag_progress);
    }

    #[test]
    fn auto_tag_model_management_and_cancel_preserve_unapplied_preferences() {
        use super::super::preferences::PreferencesPage;
        use crate::settings::AutoTagNameMode;
        let mut app = crate::app::setup_app_for_test();
        app.open_preferences_page(PreferencesPage::AiTagging);
        app.ensure_preferences_state_for_test();
        let live = serde_json::to_value(&app.settings).unwrap();
        let state = app.pref_state.as_mut().unwrap();
        state.selected = PreferencesPage::AiTagging;
        state.settings.auto_tag_threshold_general = 0.7;
        state.settings.auto_tag_cap_character = 3;
        state.settings.auto_tag_name_mode = AutoTagNameMode::Japanese;
        state.tagger_download_requested = true;
        let edited = serde_json::to_value(&state.settings).unwrap();
        app.process_tagger_preferences_requests(&egui::Context::default());
        assert!(matches!(app.tagger_setup.dialog, Some(Dialog::Checking)));
        assert!(app.show_preferences);
        assert_eq!(
            serde_json::to_value(&app.pref_state.as_ref().unwrap().settings).unwrap(),
            edited
        );
        assert_eq!(serde_json::to_value(&app.settings).unwrap(), live);
        assert!(
            app.auto_tag.is_none(),
            "a preferences-only download has no tagging targets"
        );

        // Cancel the acquisition confirmation through the real dialog renderer.
        // No install/network operation is started by this regression.
        app.tagger_setup.dialog = Some(Dialog::Confirm);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 600.0))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.show_tagger_setup_dialog(ui.ctx());
                },
                app,
            );
        harness.run_steps(3);
        harness.get_by_label("今はしない").click();
        harness.run_steps(2);
        assert!(harness.state().tagger_setup.dialog.is_none());
        assert!(harness.state().show_preferences);
        assert_eq!(
            serde_json::to_value(&harness.state().pref_state.as_ref().unwrap().settings).unwrap(),
            edited
        );
        assert_eq!(
            serde_json::to_value(&harness.state().settings).unwrap(),
            live
        );
        for event in [
            AddonEvent::Cancelled,
            AddonEvent::Error {
                message: "failed".into(),
            },
            AddonEvent::Installed {
                model_id: "test".into(),
            },
        ] {
            harness
                .state_mut()
                .handle_tagger_addon_event(&egui::Context::default(), event, false);
            assert!(harness.state().show_preferences);
            assert_eq!(
                serde_json::to_value(&harness.state().pref_state.as_ref().unwrap().settings)
                    .unwrap(),
                edited
            );
            assert_eq!(
                serde_json::to_value(&harness.state().settings).unwrap(),
                live
            );
        }
    }

    #[test]
    fn auto_tag_model_setup_cancel_racing_install_completion_never_starts() {
        let mut app = preparing();
        app.handle_tagger_addon_event(
            &egui::Context::default(),
            AddonEvent::Installed {
                model_id: "test".into(),
            },
            true,
        );
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Finished { .. })
        ));
    }

    #[test]
    fn auto_tag_model_management_modal_boundary_keeps_download_modeless() {
        let mut setup = TaggerSetup::default();
        for dialog in [Dialog::Checking, Dialog::Confirm, Dialog::RemoveConfirm] {
            setup.dialog = Some(dialog);
            assert!(setup.modal_open());
        }
        for dialog in [
            Dialog::Running,
            Dialog::Done,
            Dialog::Cancelled,
            Dialog::Error("failed".into()),
        ] {
            setup.dialog = Some(dialog);
            assert!(!setup.modal_open());
        }
    }

    #[test]
    fn auto_tag_model_confirmation_cancel_finishes_preparation_without_losing_targets_elsewhere() {
        for button in ["今はしない", "Close window"] {
            let mut app = preparing();
            app.tagger_setup.dialog = Some(Dialog::Confirm);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(900.0, 600.0))
                .build_ui_state(
                    |ui, app: &mut crate::app::AppTestEnvForTest| {
                        app.show_tagger_setup_dialog(ui.ctx())
                    },
                    app,
                );
            harness.run_steps(4);
            harness.get_by_label(button).click();
            harness.run_steps(2);
            assert!(matches!(
                harness.state().auto_tag.as_deref(),
                Some(AutoTagActivity::Finished { .. })
            ));
            assert!(!harness.state().auto_tag_blocks_import());
            assert!(harness.state().tagger_setup.dialog.is_none());
        }
    }

    #[test]
    fn auto_tag_model_setup_small_windows_keep_actions_clickable() {
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            for (dialog, operation, button) in [
                (Dialog::Confirm, AddonOperation::None, "ダウンロード"),
                (Dialog::Running, AddonOperation::Installing, "キャンセル"),
                (Dialog::RemoveConfirm, AddonOperation::None, "削除する"),
                (
                    Dialog::Error("長いエラーメッセージです。".repeat(50)),
                    AddonOperation::None,
                    "閉じる",
                ),
            ] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(size)
                    .build_ui_state(
                        move |ui, action| {
                            let result = draw_dialog(
                                ui.ctx(),
                                &dialog,
                                &InstallProgress::Idle,
                                operation,
                                std::path::Path::new("C:/disposable/addons/tagger"),
                                true,
                            );
                            if result != Action::None {
                                *action = result;
                            }
                        },
                        Action::None,
                    );
                harness.run_steps(4);
                let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                for button in harness.get_all_by_role(egui::accesskit::Role::Button) {
                    assert!(bounds.contains_rect(button.rect()));
                }
                harness
                    .get_by_role_and_label(egui::accesskit::Role::Button, button)
                    .click();
                harness.run_steps(2);
                assert_ne!(*harness.state(), Action::None);
            }
        }
    }
}

#[cfg(test)]
mod footprint_tests {
    use super::*;
    use crate::ai::model_footprint::{FootprintKey, assert_test_table_rendered};

    #[test]
    fn model_footprint_tagger_addon_confirmation_reads_shared_table() {
        assert_test_table_rendered(FootprintKey::Tagger, |ui| {
            let _ = draw_dialog(
                ui.ctx(),
                &Dialog::Confirm,
                &InstallProgress::Idle,
                AddonOperation::None,
                std::path::Path::new("C:/disposable/tagger"),
                true,
            );
        });
    }

    #[test]
    fn model_footprint_tagger_addon_preferences_reads_shared_table() {
        assert_test_table_rendered(FootprintKey::Tagger, |ui| {
            let _ = draw_preferences(ui, &TaggerPreferencesView::default());
        });
    }
}

#[cfg(test)]
mod backdrop_tests {
    use super::*;
    use crate::ui_dialogs::modal_backdrop::test_support::check_child;

    #[test]
    fn tagger_remove_confirmation_blocks_held_parent_history_clear_release() {
        crate::ui_dialogs::modal_backdrop::test_support::check_held_history_clear_release_after_child_request(
            None,
            |_| {},
            |app| app.tagger_setup.dialog = Some(Dialog::RemoveConfirm),
            |app, ctx| app.show_tagger_setup_dialog(ctx),
            |app| app.tagger_setup.dialog = None,
        );
    }

    #[test]
    fn tagger_child_request_discards_held_parent_ok_release() {
        crate::ui_dialogs::modal_backdrop::test_support::check_held_parent_ok_release_after_child_request(
            |app| app.tagger_setup.dialog = Some(Dialog::RemoveConfirm),
            |app, ctx| app.show_tagger_setup_dialog(ctx),
            |app| app.tagger_setup.modal_open(),
        );
    }

    #[test]
    fn tagger_confirmation_without_preferences_keeps_progress_peer_clickable() {
        crate::ui_dialogs::modal_backdrop::test_support::check_model_confirmation_without_preferences(
            |app| app.tagger_setup.dialog = Some(Dialog::Confirm),
            |app, ctx| app.show_tagger_setup_dialog(ctx),
            "取得するもの: haruka-tagger (約 0.84 GB)",
        );
    }

    #[test]
    fn tagger_setup_modal_keeps_preferences_opaque_and_blocks_pointer_until_cancel() {
        check_child(
            |app| app.tagger_setup.dialog = Some(Dialog::Confirm),
            |app, ctx| app.show_tagger_setup_dialog(ctx),
            |app| app.tagger_setup.modal_open(),
            egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("tagger_model_dialog_backdrop"),
            ),
            egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("tagger_model_dialog"),
            ),
            "今はしない",
            false,
        );
    }

    #[test]
    fn tagger_setup_backdrop_follows_modal_modeless_transitions() {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let modal = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("tagger_model_dialog_backdrop"),
        );
        let child = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("tagger_model_dialog"),
        );
        let other = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("modeless-peer"));
        let progress = InstallProgress::default();
        for dialog in [
            Dialog::Checking,
            Dialog::Confirm,
            Dialog::RemoveConfirm,
            Dialog::Running,
            Dialog::Done,
            Dialog::Cancelled,
            Dialog::Error("injected".into()),
            Dialog::Confirm,
        ] {
            let expected = dialog.is_modal();
            // Two frames account for egui's documented previous-frame modal memory.
            for frame in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1600.0, 1200.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let ctx = ui.ctx();
                        let _ = draw_dialog(
                            ctx,
                            &dialog,
                            &progress,
                            AddonOperation::None,
                            std::path::Path::new("test-model"),
                            true,
                        );
                        if !expected {
                            egui::Window::new("peer")
                                .id(other.id)
                                .order(other.order)
                                .show(ctx, |ui| {
                                    ui.label("peer");
                                });
                            ctx.move_to_top(other);
                        }
                        assert_eq!(
                            ctx.memory(|m| m.areas().parent_layer(child)),
                            expected.then_some(modal)
                        );
                    },
                );
                // This CPU-only test has no renderer to apply texture deltas.
                output.textures_delta.clear();
                let color = egui::Modal::new(modal.id).backdrop_color;
                if !expected || frame == 1 {
                    assert_eq!(
                        crate::ui_dialogs::modal_backdrop::test_support::painted_rects(&output)
                            .iter()
                            .any(|r| r.rect == ctx.content_rect() && r.fill == color),
                        expected
                    );
                }
            }
            assert_eq!(
                ctx.memory(|m| m.top_modal_layer()),
                expected.then_some(modal)
            );
            if !expected {
                assert!(ctx.memory(|m| m.allows_interaction(
                    crate::ui_dialogs::modal_backdrop::test_support::window_layer("parent")
                )));
                assert_eq!(
                    ctx.memory(|m| m.areas().top_layer_id(egui::Order::Foreground)),
                    Some(other)
                );
            }
        }
    }
}
