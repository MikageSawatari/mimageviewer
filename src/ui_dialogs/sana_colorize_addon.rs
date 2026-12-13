//! Shared, asynchronous Sana pack management. A setup never retains a selection.
use crate::addon::{AddonEvent, AddonKind, AddonOperation, InstallProgress};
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
const COMPLETED_MODE_RESTRICTED: &str = "AI 着色モデルを追加しました。AI 着色を使うには、環境設定 → 全体設定 →「表示時の AI 処理」を「高画質」にしてから選んでください。";
const MODE_GUIDE: &str =
    "AI 着色は AI 機能が「高画質」のときに動きます (環境設定 → 全体設定 →「表示時の AI 処理」)。";
pub(crate) const DIALOG_TITLE: &str = "AI 着色モデル (Sana)";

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
                "いまは「{}」のため、追加しても AI 着色は動きません。",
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
    owner: Option<ViewerContextId>,
    phase: Phase,
}
#[derive(Default)]
pub(crate) struct SanaSetup {
    dialog: Option<Dialog>,
    folder_result: Option<mpsc::Receiver<Result<(), String>>>,
}
impl SanaSetup {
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

impl App {
    pub(crate) fn request_sana_colorize_setup(
        &mut self,
        ctx: &egui::Context,
        owner: Option<ViewerContextId>,
    ) {
        if self.sana_colorize_setup.dialog.is_some() {
            return;
        }
        if owner.is_some() && self.depth_modal_entry_waiting_for_transition() {
            self.show_feedback_warning(
                "表示の切り替えが終わってから、もう一度選んでください。".into(),
            );
            return;
        }
        let phase = if self.sana_colorize_addon.is_busy()
            && self.sana_colorize_addon.operation() != AddonOperation::None
        {
            Phase::Running
        } else {
            Phase::Checking
        };
        self.sana_colorize_setup.dialog = Some(Dialog { owner, phase });
        if let Err(error) = self.sana_colorize_addon.request_scan() {
            self.sana_colorize_error(error);
        }
        ctx.request_repaint();
    }
    fn sana_colorize_error(&mut self, error: String) {
        crate::logger::log(format!("[Sana Colorize addon] {error}"));
        self.show_feedback_warning(format!("AI 着色モデルの処理に失敗しました: {error}"));
        self.sana_colorize_setup.phase(Phase::Error(error));
    }
    fn sana_colorize_preferences_view(&self) -> PreferencesView {
        let snapshot = self.sana_colorize_addon.snapshot();
        let (status, size, installed, can_remove) = match &snapshot.state {
            InstallationState::Checking => ("モデルを確認中...", None, false, false),
            InstallationState::Installed(models) => {
                ("導入済みです", Some(models.bytes), true, true)
            }
            InstallationState::Missing => ("未導入です", None, false, false),
            InstallationState::RemovalPending => ("次回起動時に削除します", None, false, false),
        };
        PreferencesView {
            status: status.into(),
            size,
            installed,
            can_remove,
            removal_pending: matches!(snapshot.state, InstallationState::RemovalPending),
            path: self.sana_colorize_addon.root().into(),
            busy: self.sana_colorize_addon.is_busy(),
        }
    }
    pub(crate) fn refresh_sana_colorize_preferences(&mut self) {
        if self.pref_state.as_ref().is_some_and(|state| {
            state.selected == super::preferences::PreferencesPage::SanaColorizeAddon
        }) {
            if let Err(error) = self.sana_colorize_addon.request_scan() {
                self.sana_colorize_error(error);
            }
        }
        let view = self.sana_colorize_preferences_view();
        if let Some(state) = &mut self.pref_state {
            state.sana_colorize_view = view;
        }
    }
    pub(crate) fn process_sana_colorize_preferences_requests(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.pref_state else {
            return;
        };
        let download = std::mem::take(&mut state.sana_colorize_download_requested);
        let remove = std::mem::take(&mut state.sana_colorize_remove_requested);
        let folder = std::mem::take(&mut state.sana_colorize_folder_requested);
        let view = self.sana_colorize_preferences_view();
        if download && !view.busy && !view.installed {
            self.pref_state = None;
            self.show_preferences = false;
            self.request_sana_colorize_setup(ctx, None);
        }
        if remove && view.can_remove && !view.busy && self.sana_colorize_setup.dialog.is_none() {
            self.sana_colorize_setup.dialog = Some(Dialog {
                owner: None,
                phase: Phase::RemoveConfirm,
            });
        }
        if folder && self.sana_colorize_setup.folder_result.is_none() {
            let path = view.path;
            let (tx, rx) = mpsc::channel();
            let repaint = ctx.clone();
            match std::thread::Builder::new()
                .name("sana-colorize-open-folder".into())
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
                Err(error) => self.sana_colorize_error(error.to_string()),
            }
        }
    }
    pub(crate) fn service_sana_colorize_setup(&mut self, ctx: &egui::Context) {
        // Pack receipts must progress while hidden, before service admission and Remote acquire.
        self.sana_colorize_addon.set_repaint_context(ctx);
        if let Some(event) = self.sana_colorize_addon.poll() {
            self.sana_colorize_setup_event(event);
        }
    }
    pub(crate) fn poll_sana_colorize_setup(&mut self, ctx: &egui::Context) {
        if self
            .sana_colorize_setup
            .dialog
            .as_ref()
            .is_some_and(|d| matches!(d.phase, Phase::Checking))
        {
            match &self.sana_colorize_addon.snapshot().state {
                InstallationState::Checking => {}
                InstallationState::Installed(_) => self.sana_colorize_setup.phase(Phase::Done),
                InstallationState::RemovalPending => {
                    self.sana_colorize_setup.phase(Phase::ReaddConfirm)
                }
                InstallationState::Missing => {
                    let (tx, rx) = mpsc::channel();
                    let cancel = Arc::new(AtomicBool::new(false));
                    let worker_cancel = cancel.clone();
                    let repaint = ctx.clone();
                    match std::thread::Builder::new()
                        .name("sana-colorize-index".into())
                        .spawn(move || {
                            let kind = AddonKind::SanaColorize;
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
                        Err(error) => self.sana_colorize_error(error.to_string()),
                    }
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
                Err(error) => self.sana_colorize_error(error),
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
                    self.sana_colorize_error(error);
                }
            }
        }
        if self.sana_colorize_addon.is_busy()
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
    fn sana_colorize_setup_event(&mut self, event: AddonEvent) {
        match event {
            AddonEvent::Installed { .. } => {
                self.sana_colorize_setup.phase(Phase::Done);
                self.show_feedback_toast(completed_message(self.settings.ai_feature_mode).into());
            }
            AddonEvent::Removed => {
                self.sana_colorize_setup.close();
                self.show_feedback_toast("次回起動時に削除します".into());
            }
            AddonEvent::Cancelled => self.sana_colorize_setup.phase(Phase::Cancelled),
            AddonEvent::Error { message } => self.sana_colorize_error(message),
            AddonEvent::StatusChanged => {}
        }
    }
    pub(crate) fn show_sana_colorize_setup(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.sana_colorize_setup.dialog else {
            return;
        };
        let action = draw_dialog(
            ctx,
            &dialog.phase,
            self.sana_colorize_addon.progress(),
            self.sana_colorize_addon.operation(),
            self.sana_colorize_addon.root(),
            self.settings.ai_feature_mode,
        );
        match action {
            Action::Download => match self.sana_colorize_addon.start_install() {
                Ok(()) => self.sana_colorize_setup.phase(Phase::Running),
                Err(error) => self.sana_colorize_error(error),
            },
            Action::Remove => match self.sana_colorize_addon.start_remove() {
                Ok(()) => self.sana_colorize_setup.phase(Phase::Running),
                Err(error) => self.sana_colorize_error(error),
            },
            Action::Cancel => self.sana_colorize_addon.cancel(),
            Action::Close => {
                self.sana_colorize_addon.cancel();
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

fn draw_credits(ui: &mut egui::Ui) {
    ui.label("追加モデル: Sana Manga Coloring v1 (Apache License 2.0)。");
    ui.label("ライセンス: Apache-2.0 (LICENSE・NOTICE をモデルと一緒に保存します)");
}

fn draw_dialog(
    ctx: &egui::Context,
    phase: &Phase,
    progress: &InstallProgress,
    operation: AddonOperation,
    root: &Path,
    mode: AiFeatureMode,
) -> Action {
    let mut action = Action::None;
    let mut open = true;
    let screen = ctx.content_rect();
    egui::Window::new(DIALOG_TITLE)
        .id(egui::Id::unique("sana_colorize_addon_dialog"))
        .order(egui::Order::Foreground).open(&mut open).collapsible(false).resizable(true)
        .default_pos(screen.min + egui::vec2(16.0, 16.0))
        .default_width(600.0_f32.min((screen.width() - 32.0).max(160.0)))
        .default_height((screen.height() - 64.0).min(490.0))
        .max_height((screen.height() - 64.0).max(120.0))
        .show(ctx, |ui| {
            let footer = ui.spacing().interact_size.y + ui.spacing().item_spacing.y + 12.0;
            let body_height = (ui.available_height() - footer).max(20.0);
            ui.style_mut().spacing.scroll = super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            egui::ScrollArea::vertical().max_height(body_height).auto_shrink([false, true]).show(ui, |ui| {
                match phase {
                    Phase::Checking => { ui.label("モデルを確認中..."); },
                    Phase::Index { .. } => { ui.label("配布一覧を取得中..."); },
                    Phase::Confirm { bytes } => {
                        #[cfg(not(test))]
                        crate::ai::runtime::directml::request_adapter_display(ctx);
                        ui.label("漫画向けの AI 着色モデル Sana を追加します。");
                        draw_mode_guide(ui, mode);
                        crate::ui_sana_colorize::draw_gpu_memory_note(ui);
                        ui.label(format!("大きさ: {:.2} GB", *bytes as f64 / 1e9));
                        crate::ai::model_footprint::draw_addon(ui, crate::ai::model_footprint::AddonKind::SanaColorize);
                        draw_credits(ui);
                        ui.label("取得元: mImageViewer の GitHub Releases");
                    },
                    Phase::ReaddConfirm => { ui.label("削除予約を取り消して、既存の AI 着色モデルを確認し直します。モデルの再ダウンロードは行いません。"); },
                    Phase::RemoveConfirm => {
                        ui.label("AI 着色モデルを削除しますか？");
                        ui.label("次回起動時に削除します。再起動するまでディスクの空きは戻りません。");
                    },
                    Phase::Running => super::model_addon::draw_download_status(ui, progress, operation),
                    Phase::Done => { ui.label(completed_message(mode)); },
                    Phase::Cancelled => super::model_addon::draw_download_cancelled(ui),
                    Phase::Error(error) => {
                        ui.colored_label(ui.visuals().error_fg_color, "モデルの処理に失敗しました。もう一度追加してください。");
                        ui.label(error);
                    },
                }
                ui.add_space(8.0);
                ui.label(format!("保存先: {}", root.display()));
            });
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
        });
    if !open {
        action = Action::Close;
    }
    action
}

pub(super) fn draw_preferences(
    ui: &mut egui::Ui,
    view: &PreferencesView,
    mode: AiFeatureMode,
) -> (bool, bool, bool) {
    ui.scope(|ui| {
        let scroll = super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
        if scroll.floating {
            ui.set_max_width((ui.available_width() - scroll.floating_allocated_width).max(0.0));
        }
        ui.label(egui::RichText::new(DIALOG_TITLE).strong());
        draw_mode_guide(ui, mode);
        crate::ui_sana_colorize::draw_gpu_memory_note(ui);
        ui.label(&view.status);
        if let Some(bytes) = view.size {
            ui.label(format!("モデルの大きさ: {:.2} GB", bytes as f64 / 1e9));
        }
        crate::ai::model_footprint::draw_addon(
            ui,
            crate::ai::model_footprint::AddonKind::SanaColorize,
        );
        draw_credits(ui);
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
                            "いまは「{}」のため、追加しても AI 着色は動きません。",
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
                owner: None,
                phase: Phase::Running,
            });
            app.sana_colorize_setup_event(AddonEvent::Installed {
                model_id: crate::sana_colorize_addon::MODEL_ID.into(),
            });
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
}
