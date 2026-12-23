//! Shared, asynchronous AI colorize pack management. A setup never retains a selection.
use crate::addon::{AddonEvent, AddonKind, AddonOperation, InstallProgress};
use crate::ai::sana_colorize::input::AiColorizeInputKind;
use crate::app::{App, ViewerContextId};
use crate::sana_colorize_addon::InstallationState;
use crate::settings::AiFeatureMode;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

const COMPLETED: &str = "AI 着色モデルを追加しました。もう一度 AI 着色を選んでください。";
const COMPLETED_MODE_RESTRICTED: &str = "AI 着色モデルを追加しました。AI 着色 (Sana) を使うには、環境設定 → 全体設定 →「表示時の AI 処理」を「高画質」にしてから選んでください。";
const MODE_GUIDE: &str = "AI 着色 (Sana) は AI 機能が「高画質」のときに動きます (環境設定 → 全体設定 →「表示時の AI 処理」)。";
pub(crate) const DIALOG_TITLE: &str = "AI 着色モデル (Sana)";
const OTHER_MODEL_BUSY: &str = "ほかの追加モデルを取得中です";
const V6_MODE_GUIDE: &str = "AI 着色 (V6) は「表示時の AI 処理」が「軽量」「高画質」のときに動きます (環境設定 → 全体設定)。";
const V6_COMPLETED_MODE_RESTRICTED: &str = "AI 着色モデルを追加しました。AI 着色 (V6) を使うには、環境設定 → 全体設定 →「表示時の AI 処理」を「軽量」または「高画質」にしてから選んでください。";

fn completed_message_for(mode: AiFeatureMode, model: AiColorizeInputKind) -> &'static str {
    match model {
        AiColorizeInputKind::Sana => completed_message(mode),
        AiColorizeInputKind::LightV6 if mode == AiFeatureMode::Disabled => {
            V6_COMPLETED_MODE_RESTRICTED
        }
        AiColorizeInputKind::LightV6 => COMPLETED,
    }
}

fn draw_mode_guide_for(ui: &mut egui::Ui, mode: AiFeatureMode, model: AiColorizeInputKind) {
    if model == AiColorizeInputKind::Sana {
        draw_mode_guide(ui, mode);
    } else {
        ui.label(V6_MODE_GUIDE);
        if mode == AiFeatureMode::Disabled {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "いまは「なし」のため、追加しても AI 着色は動きません。",
            );
        }
    }
}

fn completed_message(mode: AiFeatureMode) -> &'static str {
    if mode == AiFeatureMode::HighQuality {
        COMPLETED
    } else {
        COMPLETED_MODE_RESTRICTED
    }
}

fn draw_mode_guide(ui: &mut egui::Ui, mode: AiFeatureMode) {
    ui.label(MODE_GUIDE);
    if mode != AiFeatureMode::HighQuality {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "いまは「{}」のため、追加しても AI 着色 (Sana) は動きません。",
                mode.label()
            ),
        );
    }
}

enum Phase {
    Checking,
    Index {
        rx: mpsc::Receiver<Result<u64, String>>,
        cancel: Arc<AtomicBool>,
    },
    Confirm {
        bytes: u64,
    },
    ReaddConfirm,
    RemoveConfirm,
    Running,
    Done,
    Cancelled,
    Error(String),
}
struct Dialog {
    model: AiColorizeInputKind,
    owner: Option<ViewerContextId>,
    phase: Phase,
}
#[derive(Default)]
pub(crate) struct SanaSetup {
    dialog: Option<Dialog>,
    folder_result: Option<mpsc::Receiver<Result<(), String>>>,
}
impl SanaSetup {
    /// Inert UI fixture: no GPU probe, index request, or download is submitted.
    #[cfg(test)]
    pub(crate) fn dialog_stability_confirm(&mut self) {
        self.dialog = Some(Dialog {
            model: AiColorizeInputKind::Sana,
            owner: None,
            phase: Phase::Confirm { bytes: 123_456_789 },
        });
    }
    pub(crate) fn modal_open(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| {
            matches!(
                d.phase,
                Phase::Checking
                    | Phase::Index { .. }
                    | Phase::Confirm { .. }
                    | Phase::ReaddConfirm
                    | Phase::RemoveConfirm
            )
        })
    }
    pub(crate) fn dialog_owner_context(&self) -> Option<ViewerContextId> {
        self.dialog.as_ref().and_then(|d| d.owner)
    }
    pub(crate) fn modal_owner_context(&self) -> Option<ViewerContextId> {
        self.modal_open()
            .then(|| self.dialog_owner_context())
            .flatten()
    }
    fn phase(&mut self, phase: Phase) {
        if let Some(dialog) = &mut self.dialog {
            dialog.phase = phase;
        }
    }
    fn close(&mut self) {
        if let Some(Dialog {
            phase: Phase::Index { cancel, .. },
            ..
        }) = self.dialog.take()
        {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}
impl Drop for SanaSetup {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Clone, Default)]
pub(crate) struct PreferencesView {
    pub status: String,
    pub size: Option<u64>,
    pub path: PathBuf,
    pub busy: bool,
    pub installed: bool,
    pub removal_pending: bool,
    pub can_remove: bool,
}

// Keep model dispatch at the addon ownership boundary; the dialog and viewport owner
// remain singletons shared by both model packs.
macro_rules! colorize_addon {
    ($app:expr, $model:expr, $addon:ident => $body:expr) => {
        match $model {
            AiColorizeInputKind::Sana => {
                let $addon = &mut $app.sana_colorize_addon;
                $body
            }
            AiColorizeInputKind::LightV6 => {
                let $addon = &mut $app.light_v6_colorize_addon;
                $body
            }
        }
    };
}

impl App {
    #[cfg(test)]
    pub(crate) fn request_sana_colorize_setup(
        &mut self,
        ctx: &egui::Context,
        owner: Option<ViewerContextId>,
    ) {
        self.request_ai_colorize_setup(ctx, owner, AiColorizeInputKind::Sana);
    }
    // Running work is never superseded. Terminal dialogs may be replaced without
    // cancelling either addon; nonterminal confirmations retain their owner.
    fn admit_ai_colorize_setup(&mut self, model: AiColorizeInputKind) -> bool {
        // A running installer can outlive its visible progress dialog.
        let other_running = match model {
            AiColorizeInputKind::Sana => {
                self.light_v6_colorize_addon.operation() != AddonOperation::None
            }
            AiColorizeInputKind::LightV6 => {
                self.sana_colorize_addon.operation() != AddonOperation::None
            }
        };
        if other_running {
            self.show_feedback_warning(OTHER_MODEL_BUSY.into());
            return false;
        }
        if let Some(dialog) = &self.sana_colorize_setup.dialog {
            match dialog.phase {
                Phase::Running => {
                    if dialog.model != model {
                        self.show_feedback_warning(OTHER_MODEL_BUSY.into());
                    }
                    return false;
                }
                Phase::Done | Phase::Cancelled | Phase::Error(_) => {}
                _ => return false,
            }
        }
        true
    }
    pub(crate) fn request_ai_colorize_setup(
        &mut self,
        ctx: &egui::Context,
        owner: Option<ViewerContextId>,
        model: AiColorizeInputKind,
    ) -> bool {
        if !self.admit_ai_colorize_setup(model) {
            return false;
        }
        if owner.is_some() && self.depth_modal_entry_waiting_for_transition() {
            self.show_feedback_warning(
                "表示の切り替えが終わってから、もう一度選んでください。".into(),
            );
            return false;
        }
        let running = colorize_addon!(self, model, addon =>
            addon.is_busy() && addon.operation() != AddonOperation::None);
        self.sana_colorize_setup.close();
        self.sana_colorize_setup.dialog = Some(Dialog {
            model,
            owner,
            phase: if running {
                Phase::Running
            } else {
                Phase::Checking
            },
        });
        if let Err(error) = colorize_addon!(self, model, addon => addon.request_scan()) {
            self.ai_colorize_setup_error(model, error);
        }
        ctx.request_repaint();
        true
    }
    fn ai_colorize_setup_error(&mut self, model: AiColorizeInputKind, error: String) {
        crate::logger::log(format!("[AI Colorize addon {model:?}] {error}"));
        self.show_feedback_warning(format!("AI 着色モデルの処理に失敗しました: {error}"));
        if self
            .sana_colorize_setup
            .dialog
            .as_ref()
            .is_some_and(|d| d.model == model)
        {
            self.sana_colorize_setup.phase(Phase::Error(error));
        }
    }
    pub(crate) fn ai_colorize_preferences_view(
        &self,
        model: AiColorizeInputKind,
    ) -> PreferencesView {
        macro_rules! view {
            ($addon:expr, $module:ident) => {{
                use crate::$module::InstallationState;
                let addon = &$addon;
                let snapshot = addon.snapshot();
                let (status, size, installed, can_remove) = match &snapshot.state {
                    InstallationState::Checking => ("モデルを確認中...", None, false, false),
                    InstallationState::Installed(models) => {
                        ("導入済みです", Some(models.bytes), true, true)
                    }
                    InstallationState::Missing => ("未導入です", None, false, false),
                    InstallationState::RemovalPending => {
                        ("次回起動時に削除します", None, false, false)
                    }
                };
                PreferencesView {
                    status: status.into(),
                    size,
                    installed,
                    can_remove,
                    removal_pending: matches!(snapshot.state, InstallationState::RemovalPending),
                    path: addon.root().into(),
                    busy: addon.is_busy(),
                }
            }};
        }
        match model {
            AiColorizeInputKind::Sana => view!(self.sana_colorize_addon, sana_colorize_addon),
            AiColorizeInputKind::LightV6 => {
                view!(self.light_v6_colorize_addon, light_v6_colorize_addon)
            }
        }
    }
    pub(crate) fn refresh_sana_colorize_preferences(&mut self) {
        if self.pref_state.as_ref().is_some_and(|state| {
            state.selected == super::preferences::PreferencesPage::SanaColorizeAddon
        }) {
            for model in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
                if let Err(error) = colorize_addon!(self, model, addon => addon.request_scan()) {
                    self.ai_colorize_setup_error(model, error);
                }
            }
        }
        let sana = self.ai_colorize_preferences_view(AiColorizeInputKind::Sana);
        let v6 = self.ai_colorize_preferences_view(AiColorizeInputKind::LightV6);
        if let Some(state) = &mut self.pref_state {
            state.sana_colorize_view = sana;
            state.light_v6_colorize_view = v6;
        }
    }
    fn request_ai_colorize_removal(&mut self, model: AiColorizeInputKind) -> bool {
        if !self.admit_ai_colorize_setup(model) {
            return false;
        }
        let view = self.ai_colorize_preferences_view(model);
        if !view.can_remove || view.busy {
            return false;
        }
        self.sana_colorize_setup.close();
        self.sana_colorize_setup.dialog = Some(Dialog {
            model,
            owner: None,
            phase: Phase::RemoveConfirm,
        });
        true
    }
    pub(crate) fn process_sana_colorize_preferences_requests(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.pref_state else {
            return;
        };
        let download = state.sana_colorize_download_requested.take();
        let remove = state.sana_colorize_remove_requested.take();
        let folder = state.sana_colorize_folder_requested.take();
        if let Some(model) = download {
            let view = self.ai_colorize_preferences_view(model);
            if !view.installed && self.request_ai_colorize_setup(ctx, None, model) {
                self.pref_state = None;
                self.show_preferences = false;
            }
        }
        if let Some(model) = remove {
            self.request_ai_colorize_removal(model);
        }
        if let Some(model) = folder
            && self.sana_colorize_setup.folder_result.is_none()
        {
            let path = self.ai_colorize_preferences_view(model).path;
            let (tx, rx) = mpsc::channel();
            let repaint = ctx.clone();
            match std::thread::Builder::new()
                .name("ai-colorize-open-folder".into())
                .spawn(move || {
                    let result = std::fs::create_dir_all(&path).and_then(|_| {
                        std::process::Command::new("explorer.exe")
                            .arg(&path)
                            .spawn()
                            .map(|_| ())
                    });
                    let _ = tx.send(result.map_err(|error| error.to_string()));
                    repaint.request_repaint();
                }) {
                Ok(_) => self.sana_colorize_setup.folder_result = Some(rx),
                Err(error) => self.show_feedback_warning(error.to_string()),
            }
        }
    }
    fn ai_colorize_addons_busy(&self) -> bool {
        self.sana_colorize_addon.is_busy() || self.light_v6_colorize_addon.is_busy()
    }
    pub(crate) fn service_sana_colorize_setup(&mut self, ctx: &egui::Context) {
        // Both packs progress while hidden. Each receipt is consumed exactly once.
        for model in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            colorize_addon!(self, model, addon => addon.set_repaint_context(ctx));
            if let Some(event) = colorize_addon!(self, model, addon => addon.poll()) {
                self.ai_colorize_setup_event(model, event);
            }
        }
        if self.ai_colorize_addons_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    pub(crate) fn poll_sana_colorize_setup(&mut self, ctx: &egui::Context) {
        let model = self.sana_colorize_setup.dialog.as_ref().map(|d| d.model);
        if let Some(model) = model
            && self
                .sana_colorize_setup
                .dialog
                .as_ref()
                .is_some_and(|d| matches!(d.phase, Phase::Checking))
        {
            let view = self.ai_colorize_preferences_view(model);
            let checking = match model {
                AiColorizeInputKind::Sana => matches!(
                    self.sana_colorize_addon.snapshot().state,
                    InstallationState::Checking
                ),
                AiColorizeInputKind::LightV6 => matches!(
                    self.light_v6_colorize_addon.snapshot().state,
                    crate::light_v6_colorize_addon::InstallationState::Checking
                ),
            };
            if view.installed {
                self.sana_colorize_setup.phase(Phase::Done);
            } else if view.removal_pending {
                self.sana_colorize_setup.phase(Phase::ReaddConfirm);
            } else if !checking {
                let (tx, rx) = mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                let repaint = ctx.clone();
                match std::thread::Builder::new()
                    .name("ai-colorize-index".into())
                    .spawn(move || {
                        let kind = addon_kind(model);
                        let result = crate::addon::fetch_validated_index_for_kind(
                            kind,
                            &kind.base_url(),
                            &worker_cancel,
                        )
                        .map(|(index, _)| index.total_bytes());
                        let _ = tx.send(result);
                        repaint.request_repaint();
                    }) {
                    Ok(_) => self.sana_colorize_setup.phase(Phase::Index { rx, cancel }),
                    Err(error) => self.ai_colorize_setup_error(model, error.to_string()),
                }
            }
        }
        let index = match self.sana_colorize_setup.dialog.as_ref().map(|d| &d.phase) {
            Some(Phase::Index { rx, .. }) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("配布一覧の取得が終了しました".into()))
                }
            },
            _ => None,
        };
        if let Some(result) = index {
            match result {
                Ok(bytes) => self.sana_colorize_setup.phase(Phase::Confirm { bytes }),
                Err(error) => self.ai_colorize_setup_error(model.expect("index dialog"), error),
            }
        }
        if let Some(rx) = &self.sana_colorize_setup.folder_result {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("フォルダを開く処理が終了しました".into()))
                }
            };
            if let Some(result) = result {
                self.sana_colorize_setup.folder_result = None;
                if let Err(error) = result {
                    self.show_feedback_warning(error);
                }
            }
        }
        if self.ai_colorize_addons_busy()
            || self
                .sana_colorize_setup
                .dialog
                .as_ref()
                .is_some_and(|d| matches!(d.phase, Phase::Checking | Phase::Index { .. }))
            || self.sana_colorize_setup.folder_result.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    fn ai_colorize_setup_event(&mut self, model: AiColorizeInputKind, event: AddonEvent) {
        let targeted = self
            .sana_colorize_setup
            .dialog
            .as_ref()
            .is_some_and(|d| d.model == model);
        match event {
            AddonEvent::Installed { .. } => {
                if targeted {
                    self.sana_colorize_setup.phase(Phase::Done);
                }
                self.show_feedback_toast(
                    completed_message_for(self.settings.ai_feature_mode, model).into(),
                );
            }
            AddonEvent::Removed => {
                if targeted {
                    self.sana_colorize_setup.close();
                }
                self.show_feedback_toast("次回起動時に削除します".into());
            }
            AddonEvent::Cancelled => {
                if targeted {
                    self.sana_colorize_setup.phase(Phase::Cancelled);
                }
            }
            AddonEvent::Error { message } => self.ai_colorize_setup_error(model, message),
            AddonEvent::StatusChanged => {}
        }
    }
    pub(crate) fn show_sana_colorize_setup(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.sana_colorize_setup.dialog else {
            return;
        };
        let model = dialog.model;
        let action = match model {
            AiColorizeInputKind::Sana => draw_dialog_for(
                ctx,
                &dialog.phase,
                self.sana_colorize_addon.progress(),
                self.sana_colorize_addon.operation(),
                self.sana_colorize_addon.root(),
                self.settings.ai_feature_mode,
                model,
            ),
            AiColorizeInputKind::LightV6 => draw_dialog_for(
                ctx,
                &dialog.phase,
                self.light_v6_colorize_addon.progress(),
                self.light_v6_colorize_addon.operation(),
                self.light_v6_colorize_addon.root(),
                self.settings.ai_feature_mode,
                model,
            ),
        };
        match action {
            Action::Download | Action::Remove => {
                let result = colorize_addon!(self, model, addon => if matches!(action, Action::Download) {
                    addon.start_install()
                } else { addon.start_remove() });
                match result {
                    Ok(()) => self.sana_colorize_setup.phase(Phase::Running),
                    Err(error) => self.ai_colorize_setup_error(model, error),
                }
            }
            Action::Cancel => colorize_addon!(self, model, addon => addon.cancel()),
            Action::Close => {
                colorize_addon!(self, model, addon => addon.cancel());
                self.sana_colorize_setup.close();
            }
            Action::None => {}
        }
    }
}

#[derive(Default)]
enum Action {
    #[default]
    None,
    Download,
    Remove,
    Cancel,
    Close,
}

fn addon_kind(model: AiColorizeInputKind) -> AddonKind {
    match model {
        AiColorizeInputKind::Sana => AddonKind::SanaColorize,
        AiColorizeInputKind::LightV6 => AddonKind::LightV6Colorize,
    }
}
fn dialog_title(model: AiColorizeInputKind) -> &'static str {
    match model {
        AiColorizeInputKind::Sana => DIALOG_TITLE,
        AiColorizeInputKind::LightV6 => "AI 着色モデル (V6)",
    }
}
fn footprint_kind(model: AiColorizeInputKind) -> crate::ai::model_footprint::AddonKind {
    match model {
        AiColorizeInputKind::Sana => crate::ai::model_footprint::AddonKind::SanaColorize,
        AiColorizeInputKind::LightV6 => crate::ai::model_footprint::AddonKind::LightV6Colorize,
    }
}
fn draw_credits(ui: &mut egui::Ui, model: AiColorizeInputKind) {
    match model {
        AiColorizeInputKind::Sana => {
            ui.label("追加モデル: Sana Manga Coloring v1 (Apache License 2.0)。");
            ui.label("ライセンス: Apache-2.0 (LICENSE・NOTICE をモデルと一緒に保存します)");
        }
        AiColorizeInputKind::LightV6 => {
            ui.label("追加モデル: Manga Light Colorizer V6");
            ui.label("ライセンス: CC BY-NC-SA 4.0 (表示・非営利・継承)");
            ui.label("作者: sharky172");
            ui.hyperlink_to(
                "入手元: Hugging Face sharky172/manga-light-colorizer",
                "https://huggingface.co/sharky172/manga-light-colorizer",
            );
            ui.label("LICENSE・NOTICE をモデルと一緒に保存します。");
            ui.hyperlink_to(
                "ライセンス本文",
                "https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode",
            );
        }
    }
}

#[cfg(test)]
fn draw_dialog(
    ctx: &egui::Context,
    phase: &Phase,
    progress: &InstallProgress,
    operation: AddonOperation,
    root: &Path,
    mode: AiFeatureMode,
) -> Action {
    draw_dialog_for(
        ctx,
        phase,
        progress,
        operation,
        root,
        mode,
        AiColorizeInputKind::Sana,
    )
}

fn draw_dialog_for(
    ctx: &egui::Context,
    phase: &Phase,
    progress: &InstallProgress,
    operation: AddonOperation,
    root: &Path,
    mode: AiFeatureMode,
    model: AiColorizeInputKind,
) -> Action {
    let mut action = Action::None;
    let mut open = true;
    let screen = ctx.content_rect();
    egui::Window::new(dialog_title(model))
        .id(egui::Id::unique("sana_colorize_addon_dialog"))
        .order(egui::Order::Foreground).open(&mut open).collapsible(false).resizable(true)
        .default_pos(screen.min + egui::vec2(16.0, 16.0))
        .default_width(600.0_f32.min((screen.width() - 32.0).max(160.0)))
        .default_height((screen.height() - 64.0).min(490.0))
        .max_height((screen.height() - 64.0).max(120.0))
        .show(ctx, |ui| {
            let draw_footer = |ui: &mut egui::Ui| {
                let mut action = Action::None;
                ui.separator();
                ui.horizontal_wrapped(|ui| match phase {
                    Phase::Confirm { .. } => {
                        if ui.button("ダウンロード").clicked() { action = Action::Download; }
                        if ui.button("今はしない").clicked() { action = Action::Close; }
                    },
                    Phase::ReaddConfirm => {
                        if ui.button("追加する").clicked() { action = Action::Download; }
                        if ui.button("今はしない").clicked() { action = Action::Close; }
                    },
                    Phase::RemoveConfirm => {
                        if ui.button("削除する").clicked() { action = Action::Remove; }
                        if ui.button("今はしない").clicked() { action = Action::Close; }
                    },
                    Phase::Running => {
                        if super::model_addon::draw_download_cancel(ui, operation) { action = Action::Cancel; }
                    },
                    _ => { if ui.button("閉じる").clicked() { action = Action::Close; } },
                });
                action
            };
            let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
            let body_height = footer.body_height_at_least(ui, 20.0);
            ui.style_mut().spacing.scroll = super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            super::measured_footer::MeasuredFooter::observe(ui, |ui| {
                egui::ScrollArea::vertical().max_height(body_height).auto_shrink([false, true]).show(ui, |ui| {
                    match phase {
                        Phase::Checking => { ui.label("モデルを確認中..."); },
                        Phase::Index { .. } => { ui.label("配布一覧を取得中..."); },
                        Phase::Confirm { bytes } => {
                            #[cfg(not(test))]
                            crate::ai::runtime::directml::request_adapter_display(ctx);
                            ui.label(match model {
                                AiColorizeInputKind::Sana => "漫画向けの AI 着色モデル Sana を追加します。",
                                AiColorizeInputKind::LightV6 => "漫画向けの AI 着色モデル V6 を追加します。",
                            });
                            draw_mode_guide_for(ui, mode, model);
                            crate::ui_sana_colorize::draw_gpu_memory_note_for(ui, model);
                            match model {
                                AiColorizeInputKind::Sana => { ui.label(format!("大きさ: {:.2} GB", *bytes as f64 / 1e9)); }
                                AiColorizeInputKind::LightV6 => { ui.label(format!("大きさ: 約 {:.0} MB", *bytes as f64 / 1e6)); }
                            }
                            crate::ai::model_footprint::draw_addon(ui, footprint_kind(model));
                            draw_credits(ui, model);
                            ui.label("取得元: mImageViewer の GitHub Releases");
                        },
                        Phase::ReaddConfirm => { ui.label("削除予約を取り消して、既存の AI 着色モデルを確認し直します。モデルの再ダウンロードは行いません。"); },
                        Phase::RemoveConfirm => {
                            ui.label("AI 着色モデルを削除しますか？");
                            ui.label("次回起動時に削除します。再起動するまでディスクの空きは戻りません。");
                        },
                        Phase::Running => super::model_addon::draw_download_status(ui, progress, operation),
                        Phase::Done => { ui.label(completed_message_for(mode, model)); },
                        Phase::Cancelled => super::model_addon::draw_download_cancelled(ui),
                        Phase::Error(error) => {
                            ui.colored_label(ui.visuals().error_fg_color, "モデルの処理に失敗しました。もう一度追加してください。");
                            ui.label(error);
                        },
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

#[cfg(test)]
pub(super) fn draw_preferences(
    ui: &mut egui::Ui,
    view: &PreferencesView,
    mode: AiFeatureMode,
) -> (bool, bool, bool) {
    draw_preferences_for(ui, view, mode, AiColorizeInputKind::Sana)
}

pub(super) fn draw_preferences_for(
    ui: &mut egui::Ui,
    view: &PreferencesView,
    mode: AiFeatureMode,
    model: AiColorizeInputKind,
) -> (bool, bool, bool) {
    ui.scope(|ui| {
        let scroll = super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
        if scroll.floating {
            ui.set_max_width((ui.available_width() - scroll.floating_allocated_width).max(0.0));
        }
        ui.label(egui::RichText::new(dialog_title(model)).strong());
        draw_mode_guide_for(ui, mode, model);
        crate::ui_sana_colorize::draw_gpu_memory_note_for(ui, model);
        ui.label(&view.status);
        if let Some(bytes) = view.size {
            match model {
                AiColorizeInputKind::Sana => {
                    ui.label(format!("モデルの大きさ: {:.2} GB", bytes as f64 / 1e9));
                }
                AiColorizeInputKind::LightV6 => {
                    ui.label(format!("モデルの大きさ: 約 {:.0} MB", bytes as f64 / 1e6));
                }
            }
        }
        crate::ai::model_footprint::draw_addon(ui, footprint_kind(model));
        draw_credits(ui, model);
        ui.label("取得元: mImageViewer の GitHub Releases");
        ui.label(format!("保存先: {}", view.path.display()));
        let mut result = (false, false, false);
        ui.horizontal_wrapped(|ui| {
            if !view.installed {
                result.0 = ui
                    .add_enabled(
                        !view.busy,
                        egui::Button::new(if view.removal_pending {
                            "削除を取り消す"
                        } else {
                            "ダウンロード"
                        }),
                    )
                    .clicked();
            }
            result.1 = ui
                .add_enabled(view.can_remove && !view.busy, egui::Button::new("削除"))
                .clicked();
            result.2 = ui.button("フォルダを開く").clicked();
        });
        result
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixed display inputs only: these fixtures never construct App or the addon owner.
    const FIXTURE_BYTES: u64 = 2_700_000_000;
    const FIXTURE_ROOT: &str = r"C:\Users\reader\AppData\Roaming\mimageviewer\addons\sana-colorize";

    fn draw_ai_colorize_download_fixture(ctx: &egui::Context, phase: &Phase) -> Action {
        draw_dialog(
            ctx,
            phase,
            &InstallProgress::Idle,
            AddonOperation::None,
            Path::new(FIXTURE_ROOT),
            AiFeatureMode::Light,
        )
    }

    #[test]
    fn ai_colorize_gpu_memory_note_in_preferences_and_download_follows_adapter_display() {
        use crate::ai::runtime::directml::{
            AdapterDisplay, AdapterDisplayState, AdapterKind, directml_adapter_display,
            with_test_adapter_display,
        };
        use egui_kittest::kittest::Queryable;

        let ready = |dedicated_mib: u64| {
            AdapterDisplayState::Ready(AdapterDisplay {
                name: "test GPU".into(),
                device_id: 0,
                dedicated_bytes: dedicated_mib * 1024 * 1024,
                shared_bytes: 0,
                kind: AdapterKind::Discrete,
            })
        };
        let note = "この GPU の専用メモリは 8.0 GB で、AI 着色の目安（約 10 GB）より少ないため、1 ページに時間がかかることがあります。";
        let before = directml_adapter_display();
        for (state, should_show) in [
            (AdapterDisplayState::Checking, false),
            (AdapterDisplayState::Unavailable, false),
            (ready(0), false),
            (ready(8192), true),
            (ready(10240), false),
        ] {
            with_test_adapter_display(state, || {
                for preferences in [false, true] {
                    let mut harness = crate::test_ui::builder()
                        .with_context_setup(crate::ui_fonts::configure_fonts)
                        .with_size(egui::vec2(1093.0, 900.0))
                        .build_ui(|ui| {
                            if preferences {
                                assert_eq!(
                                    draw_preferences(
                                        ui,
                                        &PreferencesView::default(),
                                        AiFeatureMode::Light
                                    ),
                                    (false, false, false)
                                );
                            } else {
                                assert!(matches!(
                                    draw_ai_colorize_download_fixture(
                                        ui.ctx(),
                                        &Phase::Confirm {
                                            bytes: FIXTURE_BYTES
                                        },
                                    ),
                                    Action::None
                                ));
                            }
                        });
                    harness.run();
                    assert_eq!(harness.query_by_label(note).is_some(), should_show);
                    harness.get_by_label("ダウンロード");
                }
            });
            assert_eq!(directml_adapter_display(), before);
        }
    }

    #[test]
    fn ai_colorize_setup_guides_follow_mode_in_preferences_confirm_and_done() {
        use egui_kittest::kittest::Queryable;

        for &mode in AiFeatureMode::all() {
            for page in ["preferences", "confirm", "done"] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 900.0))
                    .build_ui(|ui| match page {
                        "preferences" => {
                            let _ = draw_preferences(ui, &PreferencesView::default(), mode);
                        }
                        _ => {
                            let phase = if page == "confirm" {
                                Phase::Confirm {
                                    bytes: FIXTURE_BYTES,
                                }
                            } else {
                                Phase::Done
                            };
                            let _ = draw_dialog(
                                ui.ctx(),
                                &phase,
                                &InstallProgress::Idle,
                                AddonOperation::None,
                                Path::new(FIXTURE_ROOT),
                                mode,
                            );
                        }
                    });
                harness.run();
                if page == "done" {
                    harness.get_by_label(if mode == AiFeatureMode::HighQuality {
                        COMPLETED
                    } else {
                        COMPLETED_MODE_RESTRICTED
                    });
                } else {
                    harness.get_by_label(MODE_GUIDE);
                    for restricted in [AiFeatureMode::Disabled, AiFeatureMode::Light] {
                        let warning = format!(
                            "いまは「{}」のため、追加しても AI 着色 (Sana) は動きません。",
                            restricted.label()
                        );
                        assert_eq!(
                            harness.query_by_label(&warning).is_some(),
                            mode == restricted
                        );
                    }
                    if page == "confirm" {
                        // Guidance alone must not remove the existing download action.
                        harness.get_by_label("ダウンロード");
                    }
                }
            }
        }
    }

    fn assert_ai_colorize_button_paint_inside(
        shape: &egui::Shape,
        clip: egui::Rect,
        label: &str,
        button: egui::Rect,
    ) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes
                .iter()
                .any(|shape| assert_ai_colorize_button_paint_inside(shape, clip, label, button)),
            egui::Shape::Text(text) if text.galley.text() == label => {
                assert!(
                    clip.contains_rect(button),
                    "{label}: button {button:?}, clip {clip:?}"
                );
                let ink = text.galley.rect.translate(text.pos.to_vec2());
                assert!(
                    clip.contains_rect(ink),
                    "{label}: text {ink:?}, clip {clip:?}"
                );
                true
            }
            _ => false,
        }
    }

    #[test]
    fn ai_colorize_download_small_viewport_actions_are_visible_and_clickable() {
        use egui_kittest::kittest::Queryable;

        // The second logical size represents the same 1093x614 screen at 200%.
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            for theme in [
                crate::os_theme::ResolvedTheme::Light,
                crate::os_theme::ResolvedTheme::Dark,
            ] {
                for label in ["ダウンロード", "今はしない", "Close window"] {
                    let mut harness = crate::test_ui::builder()
                        .with_context_setup(move |ctx| {
                            crate::ui_fonts::configure_fonts(ctx);
                            crate::os_theme::apply_resolved(ctx, theme);
                        })
                        .with_size(size)
                        .build_ui_state(
                            |ui, last| {
                                let action = draw_ai_colorize_download_fixture(
                                    ui.ctx(),
                                    &Phase::Confirm {
                                        bytes: FIXTURE_BYTES,
                                    },
                                );
                                if !matches!(action, Action::None) {
                                    *last = action;
                                }
                            },
                            Action::None,
                        );
                    harness.run_steps(5);
                    // Check every fixed control before activating the requested one.
                    for fixed_label in ["ダウンロード", "今はしない", "Close window"] {
                        let rect = harness.get_by_label(fixed_label).rect();
                        assert!(
                            harness.ctx.content_rect().contains_rect(rect),
                            "{fixed_label}: {rect:?} at {size:?}"
                        );
                        if fixed_label != "Close window" {
                            assert!(
                                harness.output().shapes.iter().any(|clipped| {
                                    assert_ai_colorize_button_paint_inside(
                                        &clipped.shape,
                                        clipped.clip_rect,
                                        fixed_label,
                                        rect,
                                    )
                                }),
                                "the action must be painted outside the scrolling body"
                            );
                        }
                    }
                    harness.get_by_label(label).click();
                    harness.run_steps(2);
                    assert!(match label {
                        "ダウンロード" => matches!(harness.state(), Action::Download),
                        _ => matches!(harness.state(), Action::Close),
                    });
                }
            }
        }
    }

    mod gpu_tests {
        use super::*;
        use egui_kittest::kittest::Queryable;

        #[test]
        fn ai_colorize_download_snapshot_small_light() {
            assert_eq!(
                crate::ai::runtime::directml::directml_adapter_display(),
                crate::ai::runtime::directml::AdapterDisplayState::Checking
            );
            let mut harness = crate::test_ui::builder()
                .with_context_setup(|ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                })
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui(|ui| {
                    // The harness applies its default (dark) theme after context setup,
                    // so the Light theme is applied inside the frame.
                    let ctx = ui.ctx().clone();
                    crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Light);
                    let _ = draw_ai_colorize_download_fixture(
                        &ctx,
                        &Phase::Confirm {
                            bytes: FIXTURE_BYTES,
                        },
                    );
                });
            harness.run();
            assert!(!harness.ctx.global_style().visuals.dark_mode);
            harness.get_by_label("ダウンロード");
            harness.get_by_label("今はしない");
            harness.snapshot("ai_colorize_download_small_light");
        }

        #[test]
        fn ai_colorize_preferences_snapshot_dark() {
            assert_eq!(
                crate::ai::runtime::directml::directml_adapter_display(),
                crate::ai::runtime::directml::AdapterDisplayState::Checking
            );
            let view = PreferencesView {
                status: "導入済みです".into(),
                size: Some(FIXTURE_BYTES),
                path: PathBuf::from(FIXTURE_ROOT),
                installed: true,
                can_remove: true,
                ..Default::default()
            };
            let mut harness = crate::test_ui::builder()
                .with_context_setup(|ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                })
                .with_size(egui::vec2(620.0, 360.0))
                .build_ui(|ui| {
                    assert_eq!(
                        draw_preferences(ui, &view, AiFeatureMode::Light),
                        (false, false, false)
                    );
                });
            harness.run();
            harness.get_by_label(DIALOG_TITLE);
            harness.get_by_label("導入済みです");
            harness.get_by_label("削除");
            harness.get_by_label("フォルダを開く");
            harness.snapshot("ai_colorize_preferences_dark");
        }
    }

    #[test]
    fn ai_colorize_setup_request_opens_without_mutating_saved_colorize() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.sana_colorize_addon
            .set_state_for_test(InstallationState::Missing);
        let before = app.settings.global_preset.colorize.clone();
        let availability = crate::final_composite::AiColorizeAvailability {
            kind: crate::final_composite::AiColorizeAvailabilityKind::NotInstalled,
            revision: 1,
        };
        let (changed, requested) = crate::ui_sana_colorize::select_ai_method(
            &mut app.settings.global_preset.colorize,
            &availability,
            crate::colorize::ColorizeMethod::Ai,
        );
        assert!(!changed);
        assert!(requested);
        app.request_sana_colorize_setup(&ctx, None);
        assert!(app.sana_colorize_setup.modal_open());
        assert!(matches!(
            app.sana_colorize_setup.dialog.as_ref().unwrap().phase,
            Phase::Checking
        ));
        assert_eq!(app.settings.global_preset.colorize, before);
        app.sana_colorize_setup.close();
    }

    #[test]
    fn ai_colorize_setup_completion_does_not_select_method() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.global_preset.colorize.ai_mix = 46;
        app.settings.global_preset.colorize.ai_tags.mood = 7;
        let before = app.settings.global_preset.clone();
        for &mode in AiFeatureMode::all() {
            app.settings.ai_feature_mode = mode;
            app.sana_colorize_setup.dialog = Some(Dialog {
                model: AiColorizeInputKind::Sana,
                owner: None,
                phase: Phase::Running,
            });
            app.ai_colorize_setup_event(
                AiColorizeInputKind::Sana,
                AddonEvent::Installed {
                    model_id: crate::sana_colorize_addon::MODEL_ID.into(),
                },
            );
            assert_eq!(app.settings.global_preset, before);
            assert!(matches!(
                app.sana_colorize_setup.dialog.as_ref().unwrap().phase,
                Phase::Done
            ));
            assert!(!app.sana_colorize_setup.modal_open());
            assert_eq!(
                app.feedback_toasts_for_test.last().unwrap().0,
                if mode == AiFeatureMode::HighQuality {
                    COMPLETED
                } else {
                    COMPLETED_MODE_RESTRICTED
                }
            );
        }
    }

    #[test]
    fn ai_colorize_setup_running_and_terminal_phases_are_nonmodal() {
        let mut setup = SanaSetup::default();
        setup.dialog = Some(Dialog {
            model: AiColorizeInputKind::Sana,
            owner: None,
            phase: Phase::Confirm {
                bytes: 2_700_000_000,
            },
        });
        assert!(setup.modal_open());
        for phase in [
            Phase::Running,
            Phase::Done,
            Phase::Cancelled,
            Phase::Error("test".into()),
        ] {
            setup.phase(phase);
            assert!(!setup.modal_open());
        }
    }

    #[test]
    fn ai_colorize_setup_main_modal_uses_common_document_admission() {
        let mut app = crate::app::setup_app_for_test();
        for owner in [None, Some(app.edit_request_owner_context())] {
            app.sana_colorize_setup.dialog = Some(Dialog {
                model: AiColorizeInputKind::Sana,
                owner,
                phase: Phase::Confirm { bytes: 17 },
            });
            assert!(app.common_modal_dialog_open());
            assert_eq!(
                app.modal_dialog_block_reason(),
                Some("ai_colorize_model_setup")
            );
            // Main follows the same common-modal registration as MangaJaNai;
            // the separate admission query is for independently owned modals.
            assert!(app.sana_colorize_independent_modal_owner().is_none());
            app.sana_colorize_setup.close();
            assert!(!app.common_modal_dialog_open());
        }
    }

    #[cfg(windows)]
    #[test]
    fn ai_colorize_setup_independent_modal_blocks_document_open_until_nonmodal_or_closed() {
        let mut app = crate::app::setup_app_for_test();
        let owner = app.build_window_context_for_test(1020003, |viewer| {
            viewer.fullscreen_idx = Some(0);
        });
        let (_tx, rx) = mpsc::channel();
        for phase in [
            Phase::Checking,
            Phase::Index {
                rx,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            Phase::Confirm { bytes: 17 },
            Phase::ReaddConfirm,
            Phase::RemoveConfirm,
        ] {
            app.sana_colorize_setup.dialog = Some(Dialog {
                model: AiColorizeInputKind::Sana,
                owner: Some(owner),
                phase,
            });
            assert!(app.common_modal_dialog_open());
            assert!(app.document_open_modal_admission_blocked());
            assert_eq!(app.sana_colorize_independent_modal_owner(), Some(owner));
            app.sana_colorize_setup.close();
            assert!(!app.document_open_modal_admission_blocked());
        }
        for phase in [
            Phase::Running,
            Phase::Done,
            Phase::Cancelled,
            Phase::Error("fixture".into()),
        ] {
            app.sana_colorize_setup.dialog = Some(Dialog {
                model: AiColorizeInputKind::Sana,
                owner: Some(owner),
                phase,
            });
            assert!(!app.common_modal_dialog_open());
            assert!(!app.document_open_modal_admission_blocked());
            assert!(app.sana_colorize_independent_modal_owner().is_none());
        }
        app.sana_colorize_setup.close();
        assert!(app.sana_colorize_setup.dialog_owner_context().is_none());
    }

    #[test]
    fn ai_colorize_setup_close_cancels_only_index_request() {
        let mut setup = SanaSetup::default();
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        setup.dialog = Some(Dialog {
            model: AiColorizeInputKind::Sana,
            owner: None,
            phase: Phase::Index {
                rx,
                cancel: cancel.clone(),
            },
        });
        setup.close();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(setup.dialog.is_none());
    }

    fn installed_ai_colorize_models_for_test(app: &mut App) {
        app.sana_colorize_addon.queue_completion_for_test(
            crate::sana_colorize_addon::Snapshot::installed_for_test(1).state,
        );
        app.light_v6_colorize_addon.queue_completion_for_test(
            crate::light_v6_colorize_addon::Snapshot::installed_for_test(1).state,
        );
        app.sana_colorize_addon.poll();
        app.light_v6_colorize_addon.poll();
    }

    fn light_v6_missing_preferences_view_for_test() -> PreferencesView {
        let mut app = crate::app::setup_app_for_test();
        app.light_v6_colorize_addon = crate::light_v6_colorize_addon::LightV6ColorizeAddon::new(
            "addons/light-v6-colorize".into(),
        );
        app.light_v6_colorize_addon
            .queue_completion_for_test(crate::light_v6_colorize_addon::InstallationState::Missing);
        app.light_v6_colorize_addon.poll();
        app.ai_colorize_preferences_view(AiColorizeInputKind::LightV6)
    }

    #[test]
    fn ai_colorize_v6_removal_and_confirmation_cancel_preserve_preference_draft() {
        use egui_kittest::kittest::Queryable;
        for model in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            let mut app = crate::app::setup_app_for_test();
            installed_ai_colorize_models_for_test(&mut app);
            let settings = (*app.settings).clone();
            app.install_headless_preferences_state(settings);
            app.show_preferences = true;
            let original = app.settings.ai_feature_mode;
            assert_ne!(original, AiFeatureMode::Disabled);
            let state = app.pref_state.as_mut().unwrap();
            state.settings.ai_feature_mode = AiFeatureMode::Disabled;
            state.sana_colorize_remove_requested = Some(model);
            app.process_sana_colorize_preferences_requests(&egui::Context::default());
            assert!(app.show_preferences);
            assert_eq!(
                app.pref_state.as_ref().unwrap().settings.ai_feature_mode,
                AiFeatureMode::Disabled
            );
            assert_eq!(app.settings.ai_feature_mode, original);
            assert!(matches!(
                app.sana_colorize_setup.dialog.as_ref().unwrap().phase,
                Phase::RemoveConfirm
            ));
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(800.0, 600.0))
                .build_ui_state(
                    |ui, app: &mut crate::app::AppTestEnvForTest| {
                        app.show_sana_colorize_setup(ui.ctx())
                    },
                    app,
                );
            harness.run();
            harness.get_by_label("今はしない").click();
            harness.run();
            let app = harness.state();
            assert!(app.sana_colorize_setup.dialog.is_none());
            assert!(app.show_preferences);
            assert_eq!(
                app.pref_state.as_ref().unwrap().settings.ai_feature_mode,
                AiFeatureMode::Disabled
            );
            assert_eq!(app.settings.ai_feature_mode, original);
        }
    }

    #[test]
    fn ai_colorize_v6_refused_removal_preserves_finished_result_and_error_dialog() {
        for model in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            for installed in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                if installed {
                    installed_ai_colorize_models_for_test(&mut app);
                    colorize_addon!(app, model, addon => addon.running_install_for_test());
                } else {
                    app.sana_colorize_addon
                        .queue_completion_for_test(InstallationState::Missing);
                    app.light_v6_colorize_addon.queue_completion_for_test(
                        crate::light_v6_colorize_addon::InstallationState::Missing,
                    );
                    app.sana_colorize_addon.poll();
                    app.light_v6_colorize_addon.poll();
                    assert!(!app.ai_colorize_preferences_view(model).busy);
                }
                app.sana_colorize_setup.dialog = Some(Dialog {
                    model,
                    owner: None,
                    phase: Phase::Error("keep result".into()),
                });
                assert!(!app.request_ai_colorize_removal(model));
                assert!(
                    matches!(&app.sana_colorize_setup.dialog.as_ref().unwrap().phase, Phase::Error(error) if error == "keep result")
                );
            }
        }
    }

    #[test]
    fn ai_colorize_v6_transition_refusal_preserves_terminal_dialog() {
        for model in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            for phase in [
                Phase::Done,
                Phase::Cancelled,
                Phase::Error("keep result".into()),
            ] {
                let mut app = crate::app::setup_app_for_test();
                let ctx = egui::Context::default();
                app.sana_colorize_setup.dialog = Some(Dialog {
                    model,
                    owner: None,
                    phase,
                });
                let owner = app.build_window_context_for_test(1_020_004, |_| {});
                app.with_owner_viewer_context(owner, |app| {
                    let (_tx, rx) = mpsc::channel();
                    app.zip_enumerate_pending = Some(Box::new(crate::app::ZipEnumeratePending {
                        auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
                        zip_path: PathBuf::from("fixture.zip"),
                        presentation: crate::app::ZipEnumerationPresentation::Existing(
                            crate::app::StartupListIntent::ExplicitList,
                        ),
                        input_seq: 0,
                        cancel: Arc::new(AtomicBool::new(false)),
                        rx,
                    }));
                    assert!(app.depth_modal_entry_waiting_for_transition());
                    let previous = std::mem::discriminant(
                        &app.sana_colorize_setup.dialog.as_ref().unwrap().phase,
                    );
                    assert!(!app.request_ai_colorize_setup(&ctx, Some(owner), model));
                    let dialog = app.sana_colorize_setup.dialog.as_ref().unwrap();
                    assert_eq!(dialog.model, model);
                    assert_eq!(std::mem::discriminant(&dialog.phase), previous);
                    if let Phase::Error(error) = &dialog.phase {
                        assert_eq!(error, "keep result");
                    }
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn light_v6_poll_requests_repaint_when_only_v6_is_busy() {
        let mut app = crate::app::setup_app_for_test();
        installed_ai_colorize_models_for_test(&mut app);
        assert!(!app.ai_colorize_addons_busy());
        let ctx = egui::Context::default();
        for _ in 0..5 {
            ctx.run_ui(Default::default(), |ui| {
                app.poll_sana_colorize_setup(ui.ctx())
            })
            .drop_without_applying_deltas();
        }
        let idle = ctx.run_ui(Default::default(), |ui| {
            app.poll_sana_colorize_setup(ui.ctx())
        });
        assert!(
            idle.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                > std::time::Duration::from_millis(100)
        );
        idle.drop_without_applying_deltas();
        let _cancel = app.light_v6_colorize_addon.running_install_for_test();
        assert!(!app.sana_colorize_addon.is_busy());
        assert!(app.ai_colorize_addons_busy());
        let output = ctx.run_ui(Default::default(), |ui| {
            app.poll_sana_colorize_setup(ui.ctx())
        });
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                <= std::time::Duration::from_millis(100)
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn ai_colorize_v6_running_refuses_other_model_download_and_removal_without_cancelling() {
        for model in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            installed_ai_colorize_models_for_test(&mut app);
            let cancel = colorize_addon!(app, model, addon => addon.running_install_for_test());
            assert!(app.request_ai_colorize_setup(&ctx, None, model));
            let other = match model {
                AiColorizeInputKind::Sana => AiColorizeInputKind::LightV6,
                AiColorizeInputKind::LightV6 => AiColorizeInputKind::Sana,
            };
            let notices = app.feedback_toasts_for_test.len();
            assert!(!app.request_ai_colorize_setup(&ctx, None, model));
            assert_eq!(app.feedback_toasts_for_test.len(), notices);
            assert!(!app.request_ai_colorize_setup(&ctx, None, other));
            assert_eq!(app.feedback_toasts_for_test.len(), notices + 1);
            assert_eq!(
                app.feedback_toasts_for_test.last().unwrap().0,
                OTHER_MODEL_BUSY
            );
            assert!(app.ai_colorize_preferences_view(other).can_remove);
            assert!(!app.ai_colorize_preferences_view(other).busy);
            let settings = (*app.settings).clone();
            app.install_headless_preferences_state(settings);
            app.show_preferences = true;
            let state = app.pref_state.as_mut().unwrap();
            state.settings.ai_feature_mode = AiFeatureMode::Disabled;
            state.sana_colorize_remove_requested = Some(other);
            app.process_sana_colorize_preferences_requests(&ctx);
            assert_eq!(app.feedback_toasts_for_test.len(), notices + 2);
            assert_eq!(
                app.feedback_toasts_for_test.last().unwrap().0,
                OTHER_MODEL_BUSY
            );
            assert!(app.show_preferences);
            assert_eq!(
                app.pref_state.as_ref().unwrap().settings.ai_feature_mode,
                AiFeatureMode::Disabled
            );
            assert!(!cancel.load(Ordering::Relaxed));
            let dialog = app.sana_colorize_setup.dialog.as_ref().unwrap();
            assert_eq!(dialog.model, model);
            assert!(matches!(dialog.phase, Phase::Running));
            assert_eq!(
                colorize_addon!(app, model, addon => addon.operation()),
                AddonOperation::Installing
            );
            assert_eq!(
                app.feedback_toasts_for_test.last().unwrap().0,
                "ほかの追加モデルを取得中です"
            );
            // Choosing an already installed model does not submit a setup
            // request and remains possible while the other installer runs.
            let method = match other {
                AiColorizeInputKind::Sana => crate::colorize::ColorizeMethod::Ai,
                AiColorizeInputKind::LightV6 => crate::colorize::ColorizeMethod::LightV6Rgb,
            };
            assert_eq!(
                crate::ui_sana_colorize::select_ai_method(
                    &mut app.settings.global_preset.colorize,
                    &crate::final_composite::AiColorizeAvailability {
                        kind: crate::final_composite::AiColorizeAvailabilityKind::Ready,
                        revision: 1,
                    },
                    method,
                ),
                (true, false),
            );
            assert_eq!(app.settings.global_preset.colorize.method, method);
            assert!(!cancel.load(Ordering::Relaxed));
            // Closing the singleton alone cannot make an active worker disappear.
            app.sana_colorize_setup.close();
            assert!(!app.request_ai_colorize_setup(&ctx, None, other));
            assert!(!cancel.load(Ordering::Relaxed));
        }
    }

    #[test]
    fn ai_colorize_v6_terminal_dialog_accepts_new_model_and_preferences_close_only_on_acceptance() {
        for phase in [
            Phase::Done,
            Phase::Cancelled,
            Phase::Error("fixture".into()),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.light_v6_colorize_addon
                .set_state_for_test(crate::light_v6_colorize_addon::InstallationState::Missing);
            app.sana_colorize_setup.dialog = Some(Dialog {
                model: AiColorizeInputKind::Sana,
                owner: None,
                phase,
            });
            let settings = (*app.settings).clone();
            app.install_headless_preferences_state(settings);
            app.show_preferences = true;
            app.pref_state
                .as_mut()
                .unwrap()
                .sana_colorize_download_requested = Some(AiColorizeInputKind::LightV6);
            app.process_sana_colorize_preferences_requests(&egui::Context::default());
            assert!(app.pref_state.is_none());
            assert!(!app.show_preferences);
            assert_eq!(
                app.sana_colorize_setup.dialog.as_ref().unwrap().model,
                AiColorizeInputKind::LightV6
            );
        }
        let mut app = crate::app::setup_app_for_test();
        app.sana_colorize_addon
            .set_state_for_test(InstallationState::Missing);
        app.light_v6_colorize_addon
            .set_state_for_test(crate::light_v6_colorize_addon::InstallationState::Missing);
        let cancel = app.sana_colorize_addon.running_install_for_test();
        assert!(app.request_ai_colorize_setup(
            &egui::Context::default(),
            None,
            AiColorizeInputKind::Sana
        ));
        let settings = (*app.settings).clone();
        app.install_headless_preferences_state(settings);
        app.show_preferences = true;
        app.pref_state
            .as_mut()
            .unwrap()
            .sana_colorize_download_requested = Some(AiColorizeInputKind::LightV6);
        app.process_sana_colorize_preferences_requests(&egui::Context::default());
        assert!(app.pref_state.is_some());
        assert!(app.show_preferences);
        assert!(!cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn ai_colorize_v6_terminal_dialog_accepts_removal_and_sibling_events_do_not_change_target() {
        let mut app = crate::app::setup_app_for_test();
        app.sana_colorize_addon.queue_completion_for_test(
            crate::sana_colorize_addon::Snapshot::installed_for_test(1).state,
        );
        app.sana_colorize_addon.poll();
        app.sana_colorize_setup.dialog = Some(Dialog {
            model: AiColorizeInputKind::LightV6,
            owner: None,
            phase: Phase::Done,
        });
        let settings = (*app.settings).clone();
        app.install_headless_preferences_state(settings);
        app.show_preferences = true;
        app.pref_state
            .as_mut()
            .unwrap()
            .sana_colorize_remove_requested = Some(AiColorizeInputKind::Sana);
        app.process_sana_colorize_preferences_requests(&egui::Context::default());
        assert!(app.pref_state.is_some());
        assert!(app.show_preferences);
        for event in [
            AddonEvent::Cancelled,
            AddonEvent::Removed,
            AddonEvent::Error {
                message: "fixture".into(),
            },
            AddonEvent::Installed {
                model_id: "v6".into(),
            },
        ] {
            app.ai_colorize_setup_event(AiColorizeInputKind::LightV6, event);
            let dialog = app.sana_colorize_setup.dialog.as_ref().unwrap();
            assert_eq!(dialog.model, AiColorizeInputKind::Sana);
            assert!(matches!(dialog.phase, Phase::RemoveConfirm));
        }
    }

    #[test]
    fn light_v6_completion_keeps_saved_selection_and_uses_target_mode_notice() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.global_preset.colorize.ai_mix = 165;
        app.settings.global_preset.colorize.ai_tags.palette = 3;
        let before = app.settings.global_preset.clone();
        for &mode in AiFeatureMode::all() {
            app.settings.ai_feature_mode = mode;
            app.sana_colorize_setup.dialog = Some(Dialog {
                model: AiColorizeInputKind::LightV6,
                owner: None,
                phase: Phase::Running,
            });
            app.ai_colorize_setup_event(
                AiColorizeInputKind::LightV6,
                AddonEvent::Installed {
                    model_id: crate::light_v6_colorize_addon::MODEL_ID.into(),
                },
            );
            assert_eq!(app.settings.global_preset, before);
            assert!(matches!(
                app.sana_colorize_setup.dialog.as_ref().unwrap().phase,
                Phase::Done
            ));
            assert_eq!(
                app.feedback_toasts_for_test.last().unwrap().0,
                if mode == AiFeatureMode::Disabled {
                    V6_COMPLETED_MODE_RESTRICTED
                } else {
                    COMPLETED
                }
            );
        }
    }

    #[test]
    fn light_v6_setup_and_preferences_show_license_source_and_size() {
        use egui_kittest::kittest::Queryable;
        for preferences in [false, true] {
            let view = light_v6_missing_preferences_view_for_test();
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 900.0))
                .build_ui(|ui| {
                    if preferences {
                        let _ = draw_preferences_for(
                            ui,
                            &view,
                            AiFeatureMode::HighQuality,
                            AiColorizeInputKind::LightV6,
                        );
                    } else {
                        let _ = draw_dialog_for(
                            ui.ctx(),
                            &Phase::Confirm { bytes: 191_335_312 },
                            &InstallProgress::Idle,
                            AddonOperation::None,
                            Path::new("addons/light-v6-colorize"),
                            AiFeatureMode::HighQuality,
                            AiColorizeInputKind::LightV6,
                        );
                    }
                });
            harness.run();
            harness.get_by_label("ライセンス: CC BY-NC-SA 4.0 (表示・非営利・継承)");
            harness.get_by_label("作者: sharky172");
            harness.get_by_label("入手元: Hugging Face sharky172/manga-light-colorizer");
            harness.get_by_label("LICENSE・NOTICE をモデルと一緒に保存します。");
            harness.get_by_label("ライセンス本文");
            if preferences {
                assert!(
                    harness
                        .query_by_label("モデルの大きさ: 約 191 MB")
                        .is_none()
                );
            } else {
                harness.get_by_label("大きさ: 約 191 MB");
            }
            harness.get_by_label("ダウンロード");
        }
    }

    #[test]
    fn light_v6_setup_guidance_and_completion_follow_mode() {
        use egui_kittest::kittest::Queryable;
        for &mode in AiFeatureMode::all() {
            assert_eq!(
                completed_message_for(mode, AiColorizeInputKind::LightV6),
                if mode == AiFeatureMode::Disabled {
                    V6_COMPLETED_MODE_RESTRICTED
                } else {
                    COMPLETED
                }
            );
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(620.0, 680.0))
                .build_ui(|ui| {
                    let _ = draw_preferences_for(
                        ui,
                        &PreferencesView::default(),
                        mode,
                        AiColorizeInputKind::LightV6,
                    );
                });
            harness.run();
            harness.get_by_label(V6_MODE_GUIDE);
            assert_eq!(
                harness
                    .query_by_label("いまは「なし」のため、追加しても AI 着色は動きません。")
                    .is_some(),
                mode == AiFeatureMode::Disabled
            );
            assert!(harness.query_by_label(MODE_GUIDE).is_none());
        }
    }

    #[test]
    fn light_v6_download_small_viewport_actions_remain_visible_and_clickable() {
        use egui_kittest::kittest::Queryable;
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            for theme in [
                crate::os_theme::ResolvedTheme::Light,
                crate::os_theme::ResolvedTheme::Dark,
            ] {
                for label in ["ダウンロード", "今はしない", "Close window"] {
                    let mut harness = crate::test_ui::builder()
                        .with_context_setup(move |ctx| {
                            crate::ui_fonts::configure_fonts(ctx);
                            crate::os_theme::apply_resolved(ctx, theme);
                        })
                        .with_size(size)
                        .build_ui_state(
                            |ui, last| {
                                let action = draw_dialog_for(
                                    ui.ctx(),
                                    &Phase::Confirm { bytes: 191_335_312 },
                                    &InstallProgress::Idle,
                                    AddonOperation::None,
                                    Path::new("addons/light-v6-colorize"),
                                    AiFeatureMode::Light,
                                    AiColorizeInputKind::LightV6,
                                );
                                if !matches!(action, Action::None) {
                                    *last = action;
                                }
                            },
                            Action::None,
                        );
                    harness.run_steps(5);
                    for fixed in ["ダウンロード", "今はしない", "Close window"] {
                        let rect = harness.get_by_label(fixed).rect();
                        assert!(harness.ctx.content_rect().contains_rect(rect));
                        if fixed != "Close window" {
                            assert!(harness.output().shapes.iter().any(|clipped| {
                                assert_ai_colorize_button_paint_inside(
                                    &clipped.shape,
                                    clipped.clip_rect,
                                    fixed,
                                    rect,
                                )
                            }));
                        }
                    }
                    harness.get_by_label(label).click();
                    harness.run_steps(2);
                    assert!(if label == "ダウンロード" {
                        matches!(harness.state(), Action::Download)
                    } else {
                        matches!(harness.state(), Action::Close)
                    });
                }
            }
        }
    }

    mod light_v6 {
        mod gpu_tests {
            use super::super::*;

            fn snapshot(preferences: bool, light: bool, name: &str) {
                let view = light_v6_missing_preferences_view_for_test();
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(if preferences {
                        egui::vec2(620.0, 680.0)
                    } else {
                        egui::vec2(546.5, 307.0)
                    })
                    .build_ui(|ui| {
                        let ctx = ui.ctx().clone();
                        crate::os_theme::apply_resolved(
                            &ctx,
                            if light {
                                crate::os_theme::ResolvedTheme::Light
                            } else {
                                crate::os_theme::ResolvedTheme::Dark
                            },
                        );
                        if preferences {
                            let _ = draw_preferences_for(
                                ui,
                                &view,
                                AiFeatureMode::HighQuality,
                                AiColorizeInputKind::LightV6,
                            );
                        } else {
                            let _ = draw_dialog_for(
                                &ctx,
                                &Phase::Confirm { bytes: 191_335_312 },
                                &InstallProgress::Idle,
                                AddonOperation::None,
                                Path::new("addons/light-v6-colorize"),
                                AiFeatureMode::HighQuality,
                                AiColorizeInputKind::LightV6,
                            );
                        }
                    });
                harness.run();
                harness.snapshot(name);
            }
            #[test]
            fn light_v6_download_small_light() {
                snapshot(false, true, "light_v6_download_small_light");
            }
            #[test]
            fn light_v6_download_small_dark() {
                snapshot(false, false, "light_v6_download_small_dark");
            }
            #[test]
            fn light_v6_preferences_dark() {
                snapshot(true, false, "light_v6_preferences_dark");
            }
        }
    }
}

#[cfg(test)]
mod confirmation_input_tests {
    use super::*;

    #[test]
    fn addon_confirmation_app_handler_phase_table() {
        for model in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
            for phase in [
                Phase::Checking,
                Phase::Index {
                    rx: mpsc::channel().1,
                    cancel: Arc::new(AtomicBool::new(false)),
                },
                Phase::Confirm { bytes: 123 },
                Phase::ReaddConfirm,
                Phase::RemoveConfirm,
                Phase::Running,
                Phase::Done,
                Phase::Cancelled,
                Phase::Error("failure".into()),
            ] {
                let mut app = crate::app::setup_app_for_test();
                app.sana_colorize_setup.dialog = Some(Dialog {
                    owner: None,
                    model,
                    phase,
                });
                let blocking = app.sana_colorize_setup.modal_open();
                crate::ui_dialogs::preferences::addon_confirmation_test_support::assert_input_boundary(
                    app,
                    App::show_sana_colorize_setup,
                    |app| app.sana_colorize_setup.modal_open(),
                    blocking,
                );
            }
        }
    }

    #[test]
    fn addon_confirmation_on_other_display_does_not_block_preferences() {
        let mut app = crate::app::setup_app_for_test();
        app.sana_colorize_setup.dialog = Some(Dialog {
            owner: None,
            model: AiColorizeInputKind::Sana,
            phase: Phase::Confirm { bytes: 123 },
        });
        app.fullscreen_idx = Some(0);
        crate::ui_dialogs::preferences::addon_confirmation_test_support::assert_input_boundary(
            app,
            |_, _| {},
            |app| app.sana_colorize_setup.modal_open(),
            false,
        );
    }
}

#[cfg(test)]
pub(super) fn draw_footer_regression_fixture(ctx: &egui::Context) {
    let _ = draw_dialog(
        ctx,
        &Phase::Error("Long error message. ".repeat(200)),
        &InstallProgress::Idle,
        AddonOperation::None,
        Path::new("model"),
        AiFeatureMode::Light,
    );
}
