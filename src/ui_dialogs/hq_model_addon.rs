//! App-owned cached HQ admission and modeless installation UI. No synchronous I/O.
use crate::addon::{AddonEvent, AddonKind, AddonOperation, InstallProgress, ModelAddon};
use crate::app::App;
use crate::hq_model_addon as hq;
use crate::settings::AiFeatureMode;
use eframe::egui;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Confirm,
    Running,
    Done,
    Cancelled,
    Error(String),
}

pub(crate) struct HqSetup {
    addon: ModelAddon,
    allows_high_quality: bool,
    dialog: Option<Phase>,
    startup_notice: Option<&'static str>,
}

impl Default for HqSetup {
    fn default() -> Self {
        Self {
            addon: ModelAddon::new_for_kind(AddonKind::HqModels, hq::addon_root()),
            allows_high_quality: false,
            dialog: None,
            startup_notice: None,
        }
    }
}

impl HqSetup {
    pub(crate) fn allows_high_quality(&self) -> bool {
        self.allows_high_quality
    }

    #[cfg(test)]
    pub(crate) fn set_admitted_for_test(&mut self, admitted: bool) {
        self.allows_high_quality = admitted;
    }

    #[cfg(test)]
    pub(crate) fn confirming_for_test(&self) -> bool {
        self.dialog == Some(Phase::Confirm)
    }
}

impl App {
    pub(crate) fn install_hq_startup(
        &mut self,
        allows_high_quality: bool,
        notice: Option<&'static str>,
    ) {
        self.hq_setup.allows_high_quality = allows_high_quality;
        self.hq_setup.startup_notice = notice;
    }

    pub(crate) fn request_hq_model_setup(&mut self, ctx: &egui::Context) {
        if self.hq_setup.allows_high_quality() {
            return;
        }
        self.hq_setup.dialog = Some(if self.hq_setup.addon.operation() != AddonOperation::None {
            Phase::Running
        } else {
            Phase::Confirm
        });
        ctx.request_repaint();
    }

    /// Runs in the App-global logic service, including while windows are hidden.
    pub(crate) fn poll_hq_model_setup(&mut self, ctx: &egui::Context) {
        if let Some(message) = self.hq_setup.startup_notice.take() {
            self.show_feedback_warning(message.into());
        }
        if let Some(event) = self.hq_setup.addon.poll() {
            self.accept_hq_model_event(event);
            ctx.request_repaint();
        }
        if self.hq_setup.addon.operation() != AddonOperation::None {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn accept_hq_model_event(&mut self, event: AddonEvent) {
        let phase = match event {
            AddonEvent::Installed { .. } if self.hq_setup.addon.status().is_installed() => {
                self.hq_setup.allows_high_quality = true;
                Phase::Done
            }
            AddonEvent::Cancelled => {
                self.show_feedback_toast("追加モデルの取得をキャンセルしました".into());
                Phase::Cancelled
            }
            AddonEvent::Error { message } => {
                crate::logger::log(format!("[HQ models] {message}"));
                self.show_feedback_warning("高画質モードの追加モデルを取得できませんでした".into());
                Phase::Error(message)
            }
            AddonEvent::Installed { .. } => {
                let message = "取得した追加モデルを確認できませんでした".to_owned();
                crate::logger::log(format!("[HQ models] {message}"));
                self.show_feedback_warning(message.clone());
                Phase::Error(message)
            }
            _ => return,
        };
        // Closing progress does not suppress completion or change the mode.
        self.hq_setup.dialog = Some(phase);
    }

    pub(crate) fn show_hq_model_setup(&mut self, ctx: &egui::Context) {
        let Some(phase) = self.hq_setup.dialog.as_ref() else {
            return;
        };
        let action = draw_dialog(ctx, phase, self.hq_setup.addon.progress());
        self.apply_hq_model_action(action);
    }

    fn apply_hq_model_action(&mut self, action: Action) {
        match action {
            Action::Download => match self.hq_setup.addon.start_install() {
                Ok(()) => self.hq_setup.dialog = Some(Phase::Running),
                Err(message) => {
                    crate::logger::log(format!("[HQ models] {message}"));
                    self.show_feedback_warning(
                        "高画質モードの追加モデルを取得できませんでした".into(),
                    );
                    self.hq_setup.dialog = Some(Phase::Error(message));
                }
            },
            Action::Enable if self.hq_setup.allows_high_quality() => {
                if !self.admit_global_settings_commit() {
                    self.show_feedback_warning("mIV Remote の使用中は設定を変更できません".into());
                    return;
                }
                self.settings.ai_feature_mode = AiFeatureMode::HighQuality;
                self.settings.save();
                self.apply_ai_feature_mode_change();
                self.hq_setup.dialog = None;
            }
            Action::Cancel => self.hq_setup.addon.cancel(),
            Action::Close => self.hq_setup.dialog = None,
            _ => {}
        }
    }
}

#[derive(Default)]
enum Action {
    #[default]
    None,
    Download,
    Enable,
    Cancel,
    Close,
}

fn draw_dialog(ctx: &egui::Context, phase: &Phase, progress: &InstallProgress) -> Action {
    let mut open = true;
    let mut action = Action::None;
    let screen = ctx.content_rect();
    egui::Window::new("高画質モードの追加モデル")
        .id(egui::Id::unique("hq_model_dialog"))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_pos(screen.min + egui::vec2(16.0, 16.0))
        .default_width(520.0_f32.min((screen.width() - 32.0).max(160.0)))
        .default_height((screen.height() - 32.0).min(340.0))
        .max_height((screen.height() - 32.0).max(120.0))
        .show(ctx, |ui| {
            let footer = ui.spacing().interact_size.y + ui.spacing().item_spacing.y + 12.0;
            ui.style_mut().spacing.scroll =
                super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - footer).max(20.0))
                .auto_shrink([false, true])
                .show(ui, |ui| match phase {
                    Phase::Confirm => {
                        ui.label(
                            "写真・イラストの拡大と JPEG ノイズ除去の追加モデルを取得します。",
                        );
                        ui.label(format!("取得する大きさ: {}", hq::download_size_label()));
                        ui.label("取得元: mImageViewer の GitHub Releases");
                        ui.label(
                            "LICENSE と NOTICE も一緒に取得します。画像は PC の外へ出ません。",
                        );
                        ui.label(
                            "取得後に「高画質にする」を選ぶと、高画質モードへ切り替わります。",
                        );
                    }
                    Phase::Running => super::model_addon::draw_progress(ui, progress),
                    Phase::Done => {
                        ui.label("高画質モードを選べるようになりました。");
                    }
                    Phase::Cancelled => {
                        ui.label("取得をキャンセルしました。AI の設定は変わっていません。");
                    }
                    Phase::Error(message) => {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            "追加モデルを取得できませんでした",
                        );
                        ui.label(message);
                    }
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| match phase {
                Phase::Confirm => {
                    if ui.button("ダウンロード").clicked() {
                        action = Action::Download;
                    }
                    if ui.button("今はしない").clicked() {
                        action = Action::Close;
                    }
                }
                Phase::Running => {
                    if ui.button("キャンセル").clicked() {
                        action = Action::Cancel;
                    }
                    if ui.button("閉じる").clicked() {
                        action = Action::Close;
                    }
                }
                Phase::Done => {
                    if ui.button("高画質にする").clicked() {
                        action = Action::Enable;
                    }
                    if ui.button("閉じる").clicked() {
                        action = Action::Close;
                    }
                }
                _ => {
                    if ui.button("閉じる").clicked() {
                        action = Action::Close;
                    }
                }
            });
        });
    if !open {
        action = Action::Close;
    }
    action
}

/// Same renderer as production, without App, files, workers or network.
#[doc(hidden)]
pub fn draw_hq_model_snapshot_fixture(ctx: &egui::Context, done: bool) {
    draw_dialog(
        ctx,
        &if done { Phase::Done } else { Phase::Confirm },
        &InstallProgress::Idle,
    );
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::app::tests::phase_c_support::setup_app;
    use crate::hq_model_addon::{Source, StartupCheck};

    #[test]
    fn hq_explicit_enable_retains_done_when_remote_owns_settings_admission() {
        let mut app = setup_app();
        app.settings.ai_feature_mode = AiFeatureMode::Light;
        app.hq_setup.set_admitted_for_test(true);
        app.hq_setup.dialog = Some(Phase::Done);
        let session = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(session.clone());
        session.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "hq-test".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert!(!app.admit_global_settings_commit());
        app.apply_hq_model_action(Action::Enable);
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::Light);
        assert_eq!(app.hq_setup.dialog, Some(Phase::Done));
    }

    #[test]
    fn hq_completion_requires_explicit_enable_and_failures_notify_once() {
        let mut app = setup_app();
        app.settings.ai_feature_mode = AiFeatureMode::Disabled;
        app.hq_setup
            .addon
            .set_status_for_test(crate::addon::AddonStatus::Valid {
                model_id: hq::MODEL_ID.into(),
                bytes: hq::download_bytes(),
                model_path: "unused/model.onnx".into(),
                mmproj_path: None,
            });
        app.accept_hq_model_event(AddonEvent::Installed {
            model_id: hq::MODEL_ID.into(),
        });
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::Disabled);
        assert_eq!(app.hq_setup.dialog, Some(Phase::Done));
        app.apply_hq_model_action(Action::Enable);
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::HighQuality);
        assert!(app.hq_setup.dialog.is_none());
        for event in [
            AddonEvent::Cancelled,
            AddonEvent::Error {
                message: "disk or hash".into(),
            },
        ] {
            app.feedback_toasts_for_test.clear();
            app.accept_hq_model_event(event);
            app.poll_hq_model_setup(&egui::Context::default());
            app.poll_hq_model_setup(&egui::Context::default());
            assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::HighQuality);
            assert_eq!(app.feedback_toasts_for_test.len(), 1);
        }
    }

    #[test]
    fn hq_g3_notice_is_consumed_once_after_startup_save() {
        let mut app = setup_app();
        app.settings.ai_feature_mode = AiFeatureMode::HighQuality;
        assert!(hq::reconcile_startup_mode(
            &mut app.settings.ai_feature_mode,
            &StartupCheck::Missing
        ));
        assert!(app.settings.save_checked());
        let persisted = crate::settings_db::SettingsDb::open(app.tmp.path())
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(persisted.ai_feature_mode, AiFeatureMode::Light);
        app.install_hq_startup(false, StartupCheck::Missing.startup_notice(true));
        app.feedback_toasts_for_test.clear();
        app.poll_hq_model_setup(&egui::Context::default());
        app.poll_hq_model_setup(&egui::Context::default());
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
        assert_eq!(app.feedback_toasts_for_test[0].0, hq::STARTUP_NOTICE);
    }

    #[test]
    fn hq_preferences_commits_other_items_but_keeps_mode_and_opens_confirm() {
        let ctx = egui::Context::default();
        let mut app = setup_app();
        app.hq_setup.set_admitted_for_test(false);
        app.settings.ai_feature_mode = AiFeatureMode::Disabled;
        let mut candidate = app.settings.preferences_snapshot();
        candidate.ai_feature_mode = AiFeatureMode::HighQuality;
        candidate.notification_duration = crate::settings::NotificationDuration::Long;
        app.install_headless_preferences_state(candidate);
        app.commit_preferences_dialog(&ctx);
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::Disabled);
        assert_eq!(
            app.settings.notification_duration,
            crate::settings::NotificationDuration::Long
        );
        assert_eq!(app.hq_setup.dialog, Some(Phase::Confirm));
        assert_eq!(app.hq_setup.addon.operation(), AddonOperation::None);
        assert!(!app.hq_setup.allows_high_quality());
    }

    #[test]
    fn hq_preferences_accepts_installed_models_and_startup_passes_admission() {
        let ctx = egui::Context::default();
        let mut app = setup_app();
        let check = StartupCheck::Available(hq::InstalledModels {
            source: Source::Local,
            root: "unused".into(),
        });
        app.install_hq_startup(check.allows_high_quality(), check.startup_notice(false));
        let mut candidate = app.settings.preferences_snapshot();
        candidate.ai_feature_mode = AiFeatureMode::HighQuality;
        app.install_headless_preferences_state(candidate);
        app.commit_preferences_dialog(&ctx);
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::HighQuality);
        assert!(app.hq_setup.dialog.is_none());
    }

    #[test]
    fn hq_incomplete_preferences_accepts_high_quality_without_download_or_guidance() {
        let ctx = egui::Context::default();
        let mut app = setup_app();
        app.settings.ai_feature_mode = AiFeatureMode::Light;
        let check = StartupCheck::Incomplete("injected manifest read error".into());
        app.install_hq_startup(check.allows_high_quality(), check.startup_notice(false));
        let mut candidate = app.settings.preferences_snapshot();
        candidate.ai_feature_mode = AiFeatureMode::HighQuality;
        app.install_headless_preferences_state(candidate);
        app.commit_preferences_dialog(&ctx);
        assert_eq!(
            crate::settings::Settings::load().ai_feature_mode,
            AiFeatureMode::HighQuality
        );
        assert!(app.hq_setup.dialog.is_none());
        app.request_hq_model_setup(&ctx);
        assert!(app.hq_setup.dialog.is_none());
        assert_eq!(app.hq_setup.addon.operation(), AddonOperation::None);
        app.feedback_toasts_for_test.clear();
        app.poll_hq_model_setup(&ctx);
        app.poll_hq_model_setup(&ctx);
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
        assert_eq!(app.feedback_toasts_for_test[0].0, hq::VERIFICATION_NOTICE);
    }
}
