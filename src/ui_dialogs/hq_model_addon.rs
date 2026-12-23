//! App-owned cached HQ admission and modeless installation UI. No synchronous I/O.
use crate::addon::{AddonEvent, AddonKind, AddonOperation, InstallProgress, ModelAddon};
use crate::ai::upscale_selection::UpscaleRequest;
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
    admission: hq::Admission,
    dialog: Option<Phase>,
    startup_notice: Option<&'static str>,
}

/// Shown when the user picks a direct model or slot that references an undownloaded extra model.
pub(crate) const SELECTION_NOT_DOWNLOADED_GUIDANCE: &str =
    "未取得の追加モデルがあります。環境設定の AI から取得できます";

impl Default for HqSetup {
    fn default() -> Self {
        Self {
            addon: ModelAddon::new_for_kind(AddonKind::HqModels, hq::addon_root()),
            admission: hq::Admission::Missing,
            dialog: None,
            startup_notice: None,
        }
    }
}

impl HqSetup {
    pub(crate) fn modal_open(&self) -> bool {
        matches!(self.dialog, Some(Phase::Confirm))
    }

    pub(crate) fn admission(&self) -> hq::Admission {
        self.admission
    }

    pub(crate) fn allows_high_quality(&self) -> bool {
        self.admission.allows_high_quality()
    }

    pub(crate) fn has_downloaded_pack(&self) -> bool {
        self.admission.has_downloaded_pack()
    }

    #[cfg(test)]
    pub(crate) fn set_admitted_for_test(&mut self, admitted: bool) {
        self.admission = if admitted {
            hq::Admission::Local
        } else {
            hq::Admission::Missing
        };
    }

    #[cfg(test)]
    pub(crate) fn confirming_for_test(&self) -> bool {
        self.dialog == Some(Phase::Confirm)
    }

    #[cfg(test)]
    pub(crate) fn dialog_open_for_test(&self) -> bool {
        self.dialog.is_some()
    }
}

impl App {
    pub(crate) fn install_hq_startup(
        &mut self,
        check: &hq::StartupCheck,
        notice: Option<&'static str>,
    ) {
        self.publish_hq_admission(check.admission());
        self.hq_setup.startup_notice = notice;
    }

    fn publish_hq_admission(&mut self, admission: hq::Admission) {
        self.hq_setup.admission = admission;
        self.upscale_selection
            .publish_downloaded_pack(admission.has_downloaded_pack());
    }

    // Selection-time text only: a slot may still upscale with its other side, so it must not
    // claim "not upscaled" (that claim belongs to the execution-result note).
    /// Selection-time feedback also applies when the size limit skips AI execution.
    /// Read the execution owner's in-memory projection; never probe model files here.
    pub(crate) fn upscale_model_selection_guidance(
        &self,
        request: UpscaleRequest,
    ) -> Option<&'static str> {
        let snapshot = self.upscale_selection.current_snapshot()?;
        // Guidance covers every reference, without evaluating size/category rules.
        let candidates: Vec<String> = match request {
            UpscaleRequest::Model(kind) => vec![kind.as_saved()],
            UpscaleRequest::SelectSlot(number) => snapshot
                .slot(number)?
                .rule
                .candidates()
                .into_iter()
                .filter_map(|candidate| candidate.clone())
                .collect(),
            _ => return None,
        };
        let mode = self.settings.ai_feature_mode;
        if let Some(guidance) = candidates
            .iter()
            .find_map(|id| crate::adjustment::upscale_model_mode_guidance(mode, Some(id)))
        {
            return Some(guidance);
        }
        let reason = crate::ai::upscale_slots::UnselectedReason::NotDownloaded;
        candidates
            .iter()
            .any(|id| snapshot.evaluate_model(id, mode) == Err(reason))
            .then_some(SELECTION_NOT_DOWNLOADED_GUIDANCE)
    }

    pub(crate) fn request_hq_model_setup(&mut self, ctx: &egui::Context) {
        if self.hq_setup.allows_high_quality() {
            return;
        }
        self.open_hq_model_setup(ctx);
    }

    pub(crate) fn request_extra_hq_model_setup(&mut self, ctx: &egui::Context) {
        if !self.hq_setup.has_downloaded_pack() {
            self.open_hq_model_setup(ctx);
        }
    }

    fn open_hq_model_setup(&mut self, ctx: &egui::Context) {
        self.offer_hq_model_setup();
        ctx.request_repaint();
    }

    fn offer_hq_model_setup(&mut self) {
        self.hq_setup.dialog = Some(if self.hq_setup.addon.operation() != AddonOperation::None {
            Phase::Running
        } else {
            Phase::Confirm
        });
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
                self.publish_hq_admission(hq::Admission::Downloaded);
                self.apply_ai_size_limit_change();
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
                if let Some(draft) = self.pref_state.as_mut() {
                    draft.settings.ai_feature_mode = AiFeatureMode::HighQuality;
                }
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
            let draw_footer = |ui: &mut egui::Ui| {
                let mut action = Action::None;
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
                action
            };
            let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
            ui.style_mut().spacing.scroll =
                super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            super::measured_footer::MeasuredFooter::observe(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(footer.body_height_at_least(ui, 20.0))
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
                    })
            });
            action = footer.show(ui, draw_footer);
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

    fn nomosuni_slots() -> crate::ai::upscale_slots::UpscaleSelectSlots {
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        [
            Some(UpscaleSelectSlot {
                name: "2倍".into(),
                rule: UpscaleSelectRule::Size {
                    metric: SelectionSizeMetric::LongEdge,
                    threshold: 0,
                    at_least: Some("nomosuni_2x".into()),
                    below: None,
                },
            }),
            None,
            None,
            None,
            None,
        ]
    }

    #[test]
    fn nomosuni_slot_guidance_reads_all_snapshot_candidates_without_rule_evaluation() {
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        let mut app = setup_app();
        // Settings deliberately disagree: only the published snapshot owns this decision.
        app.settings.upscale_select_slots = Default::default();
        for target in 0..6 {
            let nomos = || "nomosuni_2x".to_owned();
            let rule = if target < 2 {
                UpscaleSelectRule::Size {
                    metric: SelectionSizeMetric::LongEdge,
                    threshold: u64::MAX,
                    at_least: (target == 0).then(nomos),
                    below: (target == 1).then(nomos),
                }
            } else {
                UpscaleSelectRule::ImageType {
                    photo: (target == 2).then(nomos),
                    illustration: (target == 3).then(nomos),
                    comic: (target == 4).then(nomos),
                    three_d: (target == 5).then(nomos),
                }
            };
            let mut slots = nomosuni_slots();
            slots[0] = None;
            slots[4] = Some(UpscaleSelectSlot {
                name: "snapshot-only".into(),
                rule,
            });
            app.upscale_selection.publish(slots);
            for downloaded in [false, true] {
                app.upscale_selection.publish_downloaded_pack(downloaded);
                for mode in [AiFeatureMode::HighQuality, AiFeatureMode::Light] {
                    app.settings.ai_feature_mode = mode;
                    let direct = app.upscale_model_selection_guidance(UpscaleRequest::Model(
                        crate::ai::ModelKind::UpscaleNomosUni2x.into(),
                    ));
                    let expected = match mode {
                        AiFeatureMode::HighQuality if !downloaded => {
                            Some(SELECTION_NOT_DOWNLOADED_GUIDANCE)
                        }
                        AiFeatureMode::Light => Some("このモデルは高画質モードで使えます"),
                        _ => None,
                    };
                    assert_eq!(direct, expected);
                    assert_eq!(
                        app.upscale_model_selection_guidance(UpscaleRequest::SelectSlot(5)),
                        direct,
                        "target={target}, mode={mode:?}, downloaded={downloaded}"
                    );
                    for request in [
                        UpscaleRequest::None,
                        UpscaleRequest::Auto,
                        UpscaleRequest::Unknown("unknown".into()),
                        UpscaleRequest::SelectSlot(1),
                    ] {
                        assert_eq!(app.upscale_model_selection_guidance(request), None);
                    }
                }
            }
        }
    }

    #[test]
    fn hq_download_completion_refreshes_open_preferences_labels_without_enabling() {
        use super::super::preferences::{PreferencesOpenRequest, PreferencesPage};
        use egui_kittest::kittest::Queryable;

        let mut app = setup_app();
        app.settings.ai_feature_mode = AiFeatureMode::Light;
        app.install_hq_startup(&StartupCheck::Missing, None);
        app.open_preferences_request(PreferencesOpenRequest {
            page: PreferencesPage::General,
            anchor: Some("general/ai-processing"),
        });
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1100.0, 1000.0))
            .build_ui_state(
                |ui, app| app.show_preferences_dialog(&ui.ctx().clone()),
                app,
            );
        harness.run_steps(2);
        harness.get_by_label(&hq::mode_choice_label(
            AiFeatureMode::HighQuality,
            hq::Admission::Missing,
        ));
        let app = harness.state_mut();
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
        harness.run_steps(2);
        harness.get_by_label(&hq::mode_choice_label(
            AiFeatureMode::HighQuality,
            hq::Admission::Downloaded,
        ));
        assert_eq!(
            harness.state().settings.ai_feature_mode,
            AiFeatureMode::Light
        );
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .ai_feature_mode,
            AiFeatureMode::Light,
        );
    }

    #[test]
    fn nomosuni_local_preferences_save_selection_and_completion_changes_admission() {
        use crate::ai::upscale_selection::UpscaleRequest;
        use crate::ai::upscale_slots::UnselectedReason;
        let ctx = egui::Context::default();
        let mut app = setup_app();
        app.settings.ai_feature_mode = AiFeatureMode::HighQuality;
        app.install_hq_startup(
            &StartupCheck::Available(hq::InstalledModels {
                source: Source::Local,
                root: "unused".into(),
            }),
            None,
        );
        let mut candidate = app.settings.preferences_snapshot();
        candidate.upscale_select_slots = nomosuni_slots();
        app.install_headless_preferences_state(candidate);
        app.commit_preferences_dialog(&ctx);
        assert!(app.hq_setup.confirming_for_test());
        assert_eq!(
            crate::settings::Settings::load().upscale_select_slots,
            nomosuni_slots()
        );
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::HighQuality);
        let request = UpscaleRequest::from_saved(Some("nomosuni_2x"));
        assert_eq!(
            app.upscale_model_selection_guidance(request.clone()),
            Some(SELECTION_NOT_DOWNLOADED_GUIDANCE)
        );
        let old = app
            .upscale_selection
            .capture()
            .try_admit(request.clone(), None)
            .unwrap();
        assert_eq!(
            old.snapshot
                .as_ref()
                .unwrap()
                .evaluate_model("nomosuni_2x", AiFeatureMode::HighQuality),
            Err(UnselectedReason::NotDownloaded)
        );
        app.hq_setup.dialog = None;
        app.request_extra_hq_model_setup(&ctx);
        assert!(app.hq_setup.confirming_for_test());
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
        assert_eq!(app.upscale_model_selection_guidance(request.clone()), None);
        let new = app
            .upscale_selection
            .capture()
            .try_admit(request, None)
            .unwrap();
        assert_ne!(old.selection_digest(), new.selection_digest());
        assert_eq!(
            new.snapshot
                .as_ref()
                .unwrap()
                .evaluate_model("nomosuni_2x", AiFeatureMode::HighQuality),
            Ok(crate::ai::ModelKind::UpscaleNomosUni2x.into())
        );
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::HighQuality);
    }

    #[test]
    fn nomosuni_startup_projection_distinguishes_downloaded_local_and_incomplete() {
        use crate::ai::upscale_selection::UpscaleRequest;
        use crate::ai::upscale_slots::UnselectedReason;
        let mut app = setup_app();
        for (check, expected) in [
            (
                StartupCheck::Available(hq::InstalledModels {
                    source: Source::Downloaded,
                    root: "unused".into(),
                }),
                Ok(crate::ai::ModelKind::UpscaleNomosUni2x.into()),
            ),
            (
                StartupCheck::Available(hq::InstalledModels {
                    source: Source::Local,
                    root: "unused".into(),
                }),
                Err(UnselectedReason::NotDownloaded),
            ),
            (
                StartupCheck::Incomplete("injected".into()),
                Err(UnselectedReason::NotDownloaded),
            ),
            (StartupCheck::Missing, Err(UnselectedReason::NotDownloaded)),
        ] {
            app.install_hq_startup(&check, None);
            let admitted = app
                .upscale_selection
                .capture()
                .try_admit(UpscaleRequest::from_saved(Some("nomosuni_2x")), None)
                .unwrap();
            assert_eq!(
                admitted
                    .snapshot
                    .unwrap()
                    .evaluate_model("nomosuni_2x", AiFeatureMode::HighQuality),
                expected
            );
        }
    }

    #[test]
    fn nomosuni_explicit_enable_updates_the_open_preferences_draft() {
        let mut app = setup_app();
        app.settings.ai_feature_mode = AiFeatureMode::Light;
        let mut candidate = app.settings.preferences_snapshot();
        candidate.upscale_select_slots = nomosuni_slots();
        app.install_headless_preferences_state(candidate);
        app.publish_hq_admission(hq::Admission::Downloaded);
        app.hq_setup.dialog = Some(Phase::Done);
        app.apply_hq_model_action(Action::Enable);
        assert_eq!(app.settings.ai_feature_mode, AiFeatureMode::HighQuality);
        assert_eq!(
            app.pref_state.as_ref().unwrap().settings.ai_feature_mode,
            AiFeatureMode::HighQuality
        );
        assert_eq!(
            app.pref_state
                .as_ref()
                .unwrap()
                .settings
                .upscale_select_slots,
            nomosuni_slots()
        );
        app.commit_preferences_dialog(&egui::Context::default());
        assert_eq!(
            crate::settings::Settings::load().ai_feature_mode,
            AiFeatureMode::HighQuality
        );
    }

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
        app.install_hq_startup(
            &StartupCheck::Missing,
            StartupCheck::Missing.startup_notice(true),
        );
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
        app.install_hq_startup(&check, check.startup_notice(false));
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
        app.install_hq_startup(&check, check.startup_notice(false));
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

#[cfg(test)]
mod confirmation_input_tests {
    use super::*;

    #[test]
    fn addon_confirmation_app_handler_phase_table() {
        for phase in [
            Phase::Confirm,
            Phase::Running,
            Phase::Done,
            Phase::Cancelled,
            Phase::Error("failure".into()),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.hq_setup.dialog = Some(phase);
            let blocking = app.hq_setup.modal_open();
            crate::ui_dialogs::preferences::addon_confirmation_test_support::assert_input_boundary(
                app,
                App::show_hq_model_setup,
                |app| app.hq_setup.modal_open(),
                blocking,
            );
        }
    }
}

#[cfg(test)]
pub(super) fn draw_footer_regression_fixture(ctx: &egui::Context) {
    let _ = draw_dialog(
        ctx,
        &Phase::Error("Long error message. ".repeat(200)),
        &InstallProgress::Idle,
    );
}
