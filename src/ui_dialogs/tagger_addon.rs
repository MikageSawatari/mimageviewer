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
    #[cfg(test)]
    pub(crate) fn dialog_stability_prepare(&mut self) {
        // addon.rs::request_scan returns immediately once scanned is true.
        self.addon.set_status_for_test(AddonStatus::Missing);
    }
    #[cfg(test)]
    pub(super) fn set_confirmation_for_test(&mut self, remove: bool) {
        self.dialog = Some(if remove {
            Dialog::RemoveConfirm
        } else {
            Dialog::Confirm
        });
    }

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
        if matches!(&event, AddonEvent::Installed { .. } | AddonEvent::Removed) {
            self.forget_favorite_tagger_model_presence();
        }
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
        // Capture before rendering: preferences follows this slot, including the
        // pass in which the confirmation closes. Rewrite even when absent.
        self.tagger_modal_before_draw = self.tagger_setup.modal_open();
        let Some(mut dialog) = self.tagger_setup.dialog.take() else {
            return;
        };
        let action = draw_dialog(
            ctx,
            &dialog,
            self.tagger_setup.addon.progress(),
            self.tagger_setup.addon.operation(),
            self.tagger_setup.addon.root(),
        );
        match action {
            Action::Download => match self
                .tagger_setup
                .addon
                .start_install_with_idle_hold(Some(self.idle_prepare.owner.hold()))
            {
                Ok(()) => dialog = Dialog::Running,
                Err(error) => {
                    self.fail_tagger_setup(error);
                    return;
                }
            },
            Action::Remove if !self.tagger_activity_busy() => {
                match self
                    .tagger_setup
                    .addon
                    .start_remove_with_idle_hold(Some(self.idle_prepare.owner.hold()))
                {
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
) -> Action {
    let mut open = true;
    let mut action = Action::None;
    let screen = ctx.content_rect();
    let margin = 16.0;
    let modal = super::modal_backdrop::ModalWindow::new(egui::Id::unique("tagger_model_dialog"));

    modal.window("AI タグ付けの追加モデル")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_pos(screen.min + egui::vec2(margin, margin))
        .default_width(520.0_f32.min((screen.width() - 2.0 * margin).max(160.0)))
        .default_height((screen.height() - 2.0 * margin).min(380.0))
        .max_height((screen.height() - 2.0 * margin).max(120.0))
        .show(ctx, |ui| {
            let draw_footer = |ui: &mut egui::Ui| {
                let mut action = Action::None;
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
                action
            };
            let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
            let body_height = footer.body_height_at_least(ui, 20.0);
            ui.style_mut().spacing.scroll = super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            super::measured_footer::MeasuredFooter::observe(ui, |ui| {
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
                })
            });
            action = footer.show(ui, draw_footer);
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
    fn favorite_model_presence_reads_once_per_open_and_addon_completion() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let old = app.favorites_editor_state.begin_model_query().unwrap();
        assert_eq!(app.favorites_editor_state.model_index_present(), None);
        assert!(app.favorites_editor_state.begin_model_query().is_none());
        app.handle_tagger_addon_event(
            &ctx,
            AddonEvent::Installed {
                model_id: "fictional".into(),
            },
            false,
        );
        // The old request is detached; its stale result cannot replace the new query.
        assert!(old.send(false).is_err());
        let installed = app.favorites_editor_state.begin_model_query().unwrap();
        assert_eq!(app.favorites_editor_state.model_index_present(), None);
        installed.send(true).unwrap();
        assert_eq!(app.favorites_editor_state.model_index_present(), Some(true));
        app.handle_tagger_addon_event(&ctx, AddonEvent::StatusChanged, false);
        assert!(app.favorites_editor_state.begin_model_query().is_none());
        app.handle_tagger_addon_event(&ctx, AddonEvent::Removed, false);
        let removed = app.favorites_editor_state.begin_model_query().unwrap();
        removed.send(false).unwrap();
        for _ in 0..4 {
            assert_eq!(
                app.favorites_editor_state.model_index_present(),
                Some(false)
            );
            assert!(app.favorites_editor_state.begin_model_query().is_none());
        }
        app.show_favorites_editor = false;
        app.show_favorites_editor_dialog(&ctx);
        assert!(app.favorites_editor_state.begin_model_query().is_some());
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
    use crate::ui_dialogs::modal_backdrop::test_support::check_modeless_child as check_child;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn pointer(
        harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
        pos: egui::Pos2,
        pressed: bool,
    ) {
        // Establish hover before pressing. RawInput keeps each intended frame
        // intact; Harness::event queues one frame per event.
        if pressed {
            harness
                .input_mut()
                .events
                .push(egui::Event::PointerMoved(pos));
            harness.run_steps(1);
        }
        harness.input_mut().events.extend([
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        harness.run_steps(1);
    }

    fn click_request<'tree>(node: &impl NodeT<'tree>) -> egui::Event {
        let (target_node, target_tree) = node.accesskit_node().locate();
        egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            target_node,
            target_tree,
            action: egui::accesskit::Action::Click,
            data: None,
        })
    }

    fn preferences_rect(
        harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
    ) -> egui::Rect {
        harness
            .ctx
            .memory(|m| {
                m.area_rect(
                    crate::ui_dialogs::modal_backdrop::test_support::window_layer("環境設定").id,
                )
            })
            .unwrap()
    }

    fn parent_harness(vlm: bool) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        use crate::reading_history_db::{ReadingHistoryEntry, ReadingHistoryKind};
        use crate::ui_dialogs::preferences::{PreferencesOpenRequest, PreferencesPage};
        let mut app = crate::app::setup_app_for_test();
        app.reading_history_db
            .as_ref()
            .unwrap()
            .upsert(
                ReadingHistoryEntry::new(
                    "C:/test-history/book.zip".into(),
                    ReadingHistoryKind::Zip,
                    None,
                    "book.zip".into(),
                    Some(1),
                    Some(2),
                ),
                1000,
            )
            .unwrap();
        app.open_preferences_request(PreferencesOpenRequest {
            page: PreferencesPage::PlaybackResume,
            anchor: Some("resume/history-enabled"),
        });
        crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(2400.0, 1600.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                move |ui, app| {
                    app.update_ime_state(ui.ctx());
                    app.show_tagger_setup_dialog(ui.ctx());
                    app.show_preferences_dialog(ui.ctx());
                    if vlm {
                        app.show_vlm_addon_dialog(ui.ctx());
                    }
                },
                app,
            )
    }

    #[test]
    fn tagger_closing_pass_blocks_held_release_and_accesskit_parent_actions() {
        for label in ["  OK  ", "閲覧履歴をすべてクリア"] {
            for accesskit in [false, true] {
                let mut h = parent_harness(false);
                h.run_steps(20);
                let live = serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap();
                h.state_mut()
                    .pref_state
                    .as_mut()
                    .unwrap()
                    .settings
                    .thumb_show_type_icon ^= true;
                h.run_steps(4);
                let draft = serde_json::to_value(
                    h.state()
                        .pref_state
                        .as_ref()
                        .unwrap()
                        .settings
                        .preferences_snapshot(),
                )
                .unwrap();
                let pos = h.get_by_label(label).rect().center();
                let parent_action = click_request(&h.get_by_label(label));
                if !accesskit {
                    pointer(&mut h, pos, true);
                }
                h.state_mut().tagger_setup.dialog = Some(Dialog::Confirm);
                // Allow the new Window's invisible sizing frame to finish,
                // then move it clear of the held parent target before release.
                h.run_steps(4);
                let child = egui::Id::unique("tagger_model_dialog");
                let mut area = egui::AreaState::load(&h.ctx, child).unwrap();
                area.set_left_top_pos(egui::pos2(1300.0, 40.0));
                h.ctx.memory_mut(|m| {
                    m.areas_mut()
                        .set_state(egui::LayerId::new(egui::Order::Foreground, child), area);
                });
                h.run_steps(4);
                assert!(!h.ctx.memory(|m| m.area_rect(child)).unwrap().contains(pos));
                assert_eq!(h.get_by_label(label).rect().center(), pos);
                if !accesskit {
                    assert!(h.ctx.input(|i| i.pointer.primary_down()));
                    assert!(h.ctx.input(|i| i.pointer.could_any_button_be_click()));
                }
                let cancel = click_request(&h.get_by_label("今はしない"));
                // Both actions enter exactly one RawInput / closing pass. The
                // child closes before preferences reads the pre-draw record.
                let mut events = vec![cancel];
                if accesskit {
                    events.push(parent_action);
                } else {
                    events.extend([
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                }
                h.input_mut().events.extend(events);
                h.run_steps(1);
                if !accesskit {
                    assert!(h.ctx.input(|i| i.pointer.primary_clicked()));
                }
                assert!(!h.state().tagger_setup.modal_open());
                assert!(h.state().tagger_modal_before_draw);
                assert!(h.state().show_preferences);
                assert!(!h.state().show_preferences_discard_confirm);
                assert_eq!(
                    serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap(),
                    live
                );
                assert_eq!(
                    serde_json::to_value(
                        h.state()
                            .pref_state
                            .as_ref()
                            .unwrap()
                            .settings
                            .preferences_snapshot()
                    )
                    .unwrap(),
                    draft
                );
                assert_eq!(h.state().reading_history_db.as_ref().unwrap().count(), 1);
                h.run_steps(1);
                assert!(!h.state().tagger_modal_before_draw);
                assert!(!h.get_by_label(label).accesskit_node().is_disabled());
                // Positive control uses the same input route after unblocking.
                if accesskit {
                    let action = click_request(&h.get_by_label(label));
                    h.input_mut().events.push(action);
                    h.run_steps(1);
                } else {
                    let pos = h.get_by_label(label).rect().center();
                    pointer(&mut h, pos, true);
                    assert!(h.ctx.input(|i| i.pointer.could_any_button_be_click()));
                    pointer(&mut h, pos, false);
                    assert!(h.ctx.input(|i| i.pointer.primary_clicked()));
                }
                if label == "閲覧履歴をすべてクリア" {
                    assert_eq!(h.state().reading_history_db.as_ref().unwrap().count(), 0);
                } else {
                    assert_eq!(
                        serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap(),
                        draft
                    );
                }
            }
        }
    }

    #[test]
    fn model_confirmation_blocks_accesskit_parent_actions_while_open() {
        for vlm in [false, true] {
            // Preferences applies via OK; there is no separate Apply button.
            for label in ["  OK  ", "閲覧履歴をすべてクリア"] {
                let mut h = parent_harness(vlm);
                h.run_steps(20);
                let live = serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap();
                h.state_mut()
                    .pref_state
                    .as_mut()
                    .unwrap()
                    .settings
                    .thumb_show_type_icon ^= true;
                if vlm {
                    h.state_mut().vlm_setup.set_confirmation_for_test(true);
                } else {
                    h.state_mut().tagger_setup.dialog = Some(Dialog::Confirm);
                }
                h.run_steps(4);
                assert!(h.get_by_label(label).accesskit_node().is_disabled());
                let event = click_request(&h.get_by_label(label));
                h.input_mut().events.push(event);
                h.run_steps(1);
                assert!(h.state().show_preferences);
                assert_eq!(
                    serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap(),
                    live
                );
                let pref = h.state().pref_state.as_ref().unwrap();
                assert!(!pref.reading_history_clear_requested);
                assert!(pref.reading_history_clear_result.is_none());
                assert_eq!(h.state().reading_history_db.as_ref().unwrap().count(), 1);
                let draft = serde_json::to_value(pref.settings.preferences_snapshot()).unwrap();
                let cancel = click_request(&h.get_by_label("今はしない"));
                h.input_mut().events.push(cancel);
                h.run_steps(4);
                assert!(!h.state().tagger_setup.modal_open());
                assert!(!h.state().vlm_setup.modal_open());
                assert!(!h.get_by_label(label).accesskit_node().is_disabled());
                let event = click_request(&h.get_by_label(label));
                h.input_mut().events.push(event);
                h.run_steps(1);
                if label == "閲覧履歴をすべてクリア" {
                    assert_eq!(h.state().reading_history_db.as_ref().unwrap().count(), 0);
                } else {
                    assert!(!h.state().show_preferences);
                    assert_eq!(
                        serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap(),
                        draft
                    );
                }
            }
        }
    }

    #[test]
    fn tagger_confirmation_freezes_preferences_move_resize_and_preserves_size() {
        let mut h = parent_harness(false);
        h.run_steps(20);
        let original = preferences_rect(&h);
        h.state_mut().tagger_setup.dialog = Some(Dialog::Confirm);
        h.run_steps(12);
        assert_eq!(preferences_rect(&h).size(), original.size());
        // Move child away so none of these probes are hidden behind it.
        let id = egui::Id::unique("tagger_model_dialog");
        let mut area = egui::AreaState::load(&h.ctx, id).unwrap();
        area.set_left_top_pos(egui::pos2(1300.0, 40.0));
        h.ctx.memory_mut(|m| {
            m.areas_mut()
                .set_state(egui::LayerId::new(egui::Order::Foreground, id), area)
        });
        h.run_steps(12);
        let rect = preferences_rect(&h);
        // Blank footer space, beside OK/Cancel and outside the scrolling body.
        // Use the identical relative point again after closing the child.
        let body_offset = egui::pos2(
            rect.right() - 40.0,
            h.get_by_label("  OK  ").rect().center().y,
        ) - rect.min;
        for pos in [
            rect.min + egui::vec2(100.0, 12.0), // title bar
            rect.min + body_offset,             // Anywhere body
            rect.left_center(),
            rect.right_center(),
            rect.center_top(),
            rect.center_bottom(),
            rect.min,
            rect.max,
            rect.left_bottom(),
            rect.right_top(),
        ] {
            pointer(&mut h, pos, true);
            h.input_mut()
                .events
                .push(egui::Event::PointerMoved(pos + egui::vec2(60.0, 50.0)));
            h.run_steps(3);
            pointer(&mut h, pos + egui::vec2(60.0, 50.0), false);
            assert_eq!(preferences_rect(&h), rect);
        }
        h.state_mut().tagger_setup.dialog = None;
        h.run_steps(12);
        assert_eq!(preferences_rect(&h).size(), original.size());
        for offset in [egui::vec2(100.0, 12.0), body_offset] {
            let before = preferences_rect(&h);
            let pos = before.min + offset;
            assert!(before.shrink(8.0).contains(pos));
            pointer(&mut h, pos, true);
            h.input_mut()
                .events
                .push(egui::Event::PointerMoved(pos + egui::vec2(60.0, 50.0)));
            h.run_steps(3);
            pointer(&mut h, pos + egui::vec2(60.0, 50.0), false);
            assert_ne!(preferences_rect(&h).min, before.min, "offset: {offset:?}");
        }

        // Open a confirmation during an active resize. egui may adopt the
        // already accepted request once; later pointer movement must do nothing.
        let before = preferences_rect(&h);
        let pos = before.max - egui::vec2(2.0, 2.0);
        pointer(&mut h, pos, true);
        h.input_mut()
            .events
            .push(egui::Event::PointerMoved(pos + egui::vec2(40.0, 40.0)));
        h.run_steps(1);
        h.state_mut().tagger_setup.dialog = Some(Dialog::Confirm);
        h.run_steps(3);
        let settled = preferences_rect(&h);
        assert!(settled.width() > before.width() || settled.height() > before.height());
        h.input_mut()
            .events
            .push(egui::Event::PointerMoved(pos + egui::vec2(120.0, 120.0)));
        h.run_steps(3);
        assert_eq!(preferences_rect(&h), settled);
        pointer(&mut h, pos + egui::vec2(120.0, 120.0), false);
    }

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
    fn tagger_setup_modeless_keeps_preferences_opaque_and_blocks_pointer_until_cancel() {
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
    fn tagger_setup_stays_modeless_through_confirmation_transitions() {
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
            // Two frames account for egui's documented previous-frame modal memory.
            for _ in 0..2 {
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
                        );
                        egui::Window::new("peer")
                            .id(other.id)
                            .order(other.order)
                            .show(ctx, |ui| {
                                ui.label("peer");
                            });
                        ctx.move_to_top(other);
                        assert!(ctx.memory(|m| m.areas().parent_layer(child)).is_none());
                    },
                );
                // This CPU-only test has no renderer to apply texture deltas.
                output.textures_delta.clear();
                let color = egui::Modal::new(modal.id).backdrop_color;
                assert_eq!(
                    crate::ui_dialogs::modal_backdrop::test_support::painted_rects(&output)
                        .iter()
                        .any(|r| r.rect == ctx.content_rect() && r.fill == color),
                    false
                );
            }
            assert!(ctx.memory(|m| m.top_modal_layer()).is_none());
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

#[cfg(test)]
pub(super) fn draw_footer_regression_fixture(ctx: &egui::Context) {
    let _ = draw_dialog(
        ctx,
        &Dialog::Error("Long error message. ".repeat(200)),
        &InstallProgress::Idle,
        AddonOperation::None,
        std::path::Path::new("model"),
    );
}

#[cfg(test)]
impl TaggerSetup {
    // Inert model-dialog state; all download/removal action buttons remain untouched.
    pub(crate) fn dialog_stability_fixture(&mut self, phase: usize) {
        self.dialog = Some(match phase {
            0 => Dialog::Confirm,
            1 => Dialog::RemoveConfirm,
            2 => Dialog::Running,
            3 => Dialog::Done,
            4 => Dialog::Error("fixture".into()),
            _ => Dialog::Cancelled,
        });
    }
}
