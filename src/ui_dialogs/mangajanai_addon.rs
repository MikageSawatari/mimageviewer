//! UI owner for MangaJaNai management. Never retains a requested model selection.
use crate::addon::{AddonEvent, AddonKind, AddonOperation, InstallProgress};
use crate::ai::upscale_selection::{MangaOverlay, MangaScale, MangaScope, OverlayAdmission};
use crate::app::{App, ViewerContextId};
use crate::mangajanai_addon::InstallationState;
use crate::settings::AiFeatureMode;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

const COMPLETED: &str = "白黒漫画モデルを選べるようになりました。もう一度選んでください。";
pub(crate) const DIALOG_TITLE: &str = "白黒漫画モデル";

pub(crate) enum Phase {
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
pub(crate) struct MangaSetup {
    dialog: Option<Dialog>,
    folder_result: Option<mpsc::Receiver<Result<(), String>>>,
}
impl MangaSetup {
    #[cfg(test)]
    pub(crate) fn confirm_for_test(&mut self) {
        self.phase(Phase::Confirm { bytes: 475_266_838 });
    }
    #[cfg(test)]
    pub(crate) fn close_for_test(&mut self) {
        self.close();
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
    fn close(&mut self) {
        if let Some(Dialog {
            phase: Phase::Index { cancel, .. },
            ..
        }) = self.dialog.take()
        {
            cancel.store(true, Ordering::Relaxed);
        }
    }
    fn phase(&mut self, phase: Phase) {
        if let Some(dialog) = &mut self.dialog {
            dialog.phase = phase;
        }
    }
}
impl Drop for MangaSetup {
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
    pub(crate) fn notify_displayed_manga_note(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        state: crate::app::DisplayedFinalAiState,
    ) {
        let info = match state {
            crate::app::DisplayedFinalAiState::Applied { stages, .. } => Some(stages.info),
            _ => None,
        };
        let id = egui::Id::new(("mangajanai_display_note", self.edit_request_owner_context()));
        let current = (self.item_id(idx), info);
        let changed = ctx.data_mut(|data| {
            let changed = data.get_temp::<(
                crate::item_identity::ItemId,
                Option<crate::ai::upscale_selection::AiResultInfo>,
            )>(id)
                != Some(current);
            data.insert_temp(id, current);
            changed
        });
        if changed && let Some(note) = info.and_then(|info| info.note()) {
            self.show_feedback_warning(note);
        }
    }
    /// All panel, fullscreen and key changes pass this admission before writing params.
    pub(crate) fn admit_manga_overlay(
        &mut self,
        ctx: &egui::Context,
        value: Option<MangaOverlay>,
    ) -> bool {
        match crate::ai::upscale_selection::admit_overlay(
            value,
            self.settings.ai_feature_mode,
            &self.mangajanai_addon.snapshot(),
        ) {
            OverlayAdmission::Allowed => true,
            OverlayAdmission::ModeRestricted => {
                self.show_feedback_warning(
                    "白黒漫画モデルは高画質モードで選べます (保存済み選択を維持)".into(),
                );
                false
            }
            OverlayAdmission::Preparing | OverlayAdmission::DownloadNeeded => {
                self.request_mangajanai_setup(ctx, Some(self.edit_request_owner_context()));
                false
            }
        }
    }
    pub(crate) fn request_mangajanai_setup(
        &mut self,
        ctx: &egui::Context,
        owner: Option<ViewerContextId>,
    ) {
        if self.mangajanai_setup.dialog.is_some() {
            return;
        }
        // The same admission used by the depth dialog prevents acquiring a modal
        // while its independent owner already has an accepted reopen in flight.
        if owner.is_some() && self.depth_modal_entry_waiting_for_transition() {
            self.show_feedback_warning(
                "表示の切り替えが終わってから、もう一度選んでください。".into(),
            );
            return;
        }
        let phase = if self.mangajanai_addon.is_busy()
            && self.mangajanai_addon.operation() != AddonOperation::None
        {
            Phase::Running
        } else {
            Phase::Checking
        };
        self.mangajanai_setup.dialog = Some(Dialog { owner, phase });
        if let Err(error) = self.mangajanai_addon.request_scan() {
            self.manga_error(error);
        }
        ctx.request_repaint();
    }
    fn manga_error(&mut self, error: String) {
        crate::logger::log(format!("[MangaJaNai addon] {error}"));
        self.show_feedback_warning(format!("白黒漫画モデルの処理に失敗しました: {error}"));
        self.mangajanai_setup.phase(Phase::Error(error));
    }
    pub(crate) fn apply_manga_selection(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        value: Option<MangaOverlay>,
    ) {
        if !self.admit_manga_overlay(ctx, value) {
            return;
        }
        let scope = self.resolve_adjust_scope(idx);
        let mut params = self.effective_params(idx).clone();
        let next = value.map(|v| v.as_str().to_owned());
        if params.manga_upscale == next {
            return;
        }
        params.manga_upscale = next;
        self.capture_adjust_full("白黒漫画モデルの選択".into(), |app| {
            app.write_params_for_scope(idx, scope, params);
            app.clear_all_adjustment_and_ai_caches(idx);
        });
        self.show_feedback_toast("白黒漫画モデルの選択を変更しました".into());
    }
    pub(crate) fn apply_manga_key_action(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        action: crate::keymap::KeyAction,
    ) {
        use crate::keymap::KeyAction;
        if self.settings.ai_feature_mode != AiFeatureMode::HighQuality {
            self.show_feedback_warning(
                "白黒漫画モデルは高画質モードで選べます (保存済み選択を維持)".into(),
            );
            return;
        }
        let current = self.effective_params(idx).manga_overlay();
        let next = match action {
            KeyAction::FsMangaScopeCycle => match current {
                None => Some(MangaOverlay {
                    scope: MangaScope::Mono,
                    scale: MangaScale::Auto,
                }),
                Some(v) if v.scope == MangaScope::Mono => Some(MangaOverlay {
                    scope: MangaScope::All,
                    ..v
                }),
                Some(_) => None,
            },
            KeyAction::FsMangaScaleCycle => {
                let Some(value) = current else {
                    self.show_feedback_warning("白黒漫画モデルを使っていません".into());
                    return;
                };
                Some(MangaOverlay {
                    scale: match value.scale {
                        MangaScale::Auto => MangaScale::X2,
                        MangaScale::X2 => MangaScale::X4,
                        MangaScale::X4 => MangaScale::Auto,
                    },
                    ..value
                })
            }
            _ => return,
        };
        self.apply_manga_selection(ctx, idx, next);
    }
    pub(crate) fn reset_fullscreen_ai_models(&mut self, idx: usize) {
        let mode = self.settings.ai_feature_mode;
        if mode == AiFeatureMode::Disabled {
            self.show_feedback_warning(
                "この AI モードでは変更しません (保存済み選択を維持)".into(),
            );
            return;
        }
        let scope = self.resolve_adjust_scope(idx);
        let mut params = self.effective_params(idx).clone();
        let old = params.clone();
        if mode == AiFeatureMode::HighQuality {
            params.upscale_model = None;
            params.manga_upscale = None;
        } else {
            let items = crate::adjustment::upscale_menu_items_for_mode(mode);
            if items
                .iter()
                .any(|(_, key)| *key == params.upscale_model.as_deref())
            {
                params.upscale_model = None;
            }
        }
        if old != params {
            self.capture_adjust_full("AI アップスケールのリセット".into(), |app| {
                app.write_params_for_scope(idx, scope, params);
                app.clear_all_adjustment_and_ai_caches(idx);
            });
        }
        if mode == AiFeatureMode::Light {
            self.show_feedback_warning(
                "白黒漫画モデルの保存済み選択は保持しました。このモードで変更できない通常のモデルも保持します。".into(),
            );
        } else {
            self.show_feedback_toast("AI アップスケールと白黒漫画モデルをリセットしました".into());
        }
    }
    fn manga_preferences_view(&self) -> PreferencesView {
        let snapshot = self.mangajanai_addon.snapshot();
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
            removal_pending: matches!(snapshot.state, InstallationState::RemovalPending),
            can_remove,
            path: self.mangajanai_addon.root().into(),
            busy: self.mangajanai_addon.is_busy(),
        }
    }
    pub(crate) fn refresh_manga_preferences(&mut self) {
        if self
            .pref_state
            .as_ref()
            .is_some_and(|s| s.selected == super::preferences::PreferencesPage::MangaAddon)
        {
            if let Err(error) = self.mangajanai_addon.request_scan() {
                self.manga_error(error);
            }
        }
        let view = self.manga_preferences_view();
        if let Some(state) = &mut self.pref_state {
            state.manga_view = view;
        }
    }
    pub(crate) fn process_manga_preferences_requests(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.pref_state else {
            return;
        };
        let download = std::mem::take(&mut state.manga_download_requested);
        let remove = std::mem::take(&mut state.manga_remove_requested);
        let folder = std::mem::take(&mut state.manga_folder_requested);
        let view = self.manga_preferences_view();
        if download && !view.busy && !view.installed {
            self.pref_state = None;
            self.show_preferences = false;
            self.request_mangajanai_setup(ctx, None);
        }
        if remove && view.can_remove && !view.busy {
            self.mangajanai_setup.dialog = Some(Dialog {
                owner: None,
                phase: Phase::RemoveConfirm,
            });
        }
        if folder && self.mangajanai_setup.folder_result.is_none() {
            let (tx, rx) = mpsc::channel();
            let repaint = ctx.clone();
            match std::thread::Builder::new()
                .name("mangajanai-open-folder".into())
                .spawn(move || {
                    let result = std::fs::create_dir_all(&view.path).and_then(|_| {
                        std::process::Command::new("explorer.exe")
                            .arg(&view.path)
                            .spawn()
                            .map(|_| ())
                    });
                    let _ = tx.send(result.map_err(|e| e.to_string()));
                    repaint.request_repaint();
                }) {
                Ok(_) => self.mangajanai_setup.folder_result = Some(rx),
                Err(e) => self.manga_error(e.to_string()),
            }
        }
    }
    pub(crate) fn poll_manga_setup(&mut self, ctx: &egui::Context) {
        self.mangajanai_addon.set_repaint_context(ctx);
        if let Some(event) = self.mangajanai_addon.poll() {
            self.manga_setup_event(event);
        }
        if self
            .mangajanai_setup
            .dialog
            .as_ref()
            .is_some_and(|d| matches!(d.phase, Phase::Checking))
            && !matches!(
                self.mangajanai_addon.snapshot().state,
                InstallationState::Checking
            )
        {
            if matches!(
                self.mangajanai_addon.snapshot().state,
                InstallationState::Installed(_)
            ) {
                self.mangajanai_setup.phase(Phase::Done);
            } else if matches!(
                self.mangajanai_addon.snapshot().state,
                InstallationState::RemovalPending
            ) {
                self.mangajanai_setup.phase(Phase::ReaddConfirm);
            } else {
                let (tx, rx) = mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                let repaint = ctx.clone();
                match std::thread::Builder::new()
                    .name("mangajanai-index".into())
                    .spawn(move || {
                        let kind = AddonKind::MangaJaNai;
                        let result = crate::addon::fetch_validated_index_for_kind(
                            kind,
                            &kind.base_url(),
                            &worker_cancel,
                        )
                        .map(|(index, _)| index.total_bytes());
                        let _ = tx.send(result);
                        repaint.request_repaint();
                    }) {
                    Ok(_) => self.mangajanai_setup.phase(Phase::Index { rx, cancel }),
                    Err(e) => self.manga_error(e.to_string()),
                }
            }
        }
        let index = match self.mangajanai_setup.dialog.as_ref().map(|d| &d.phase) {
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
                Ok(bytes) => self.mangajanai_setup.phase(Phase::Confirm { bytes }),
                Err(error) => self.manga_error(error),
            }
        }
        if let Some(rx) = &self.mangajanai_setup.folder_result {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("フォルダを開く処理が終了しました".into()))
                }
            };
            if let Some(result) = result {
                self.mangajanai_setup.folder_result = None;
                if let Err(error) = result {
                    self.manga_error(error);
                }
            }
        }
        if self.mangajanai_addon.is_busy()
            || self
                .mangajanai_setup
                .dialog
                .as_ref()
                .is_some_and(|d| matches!(d.phase, Phase::Checking | Phase::Index { .. }))
            || self.mangajanai_setup.folder_result.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    fn manga_setup_event(&mut self, event: AddonEvent) {
        match event {
            AddonEvent::Installed { .. } => {
                self.mangajanai_setup.phase(Phase::Done);
                self.show_feedback_toast(COMPLETED.into());
            }
            AddonEvent::Removed => {
                self.mangajanai_setup.close();
                self.show_feedback_toast("次回起動時に削除します".into());
            }
            AddonEvent::Cancelled => self.mangajanai_setup.phase(Phase::Cancelled),
            AddonEvent::Error { message } => self.manga_error(message),
            AddonEvent::StatusChanged => {}
        }
    }
    pub(crate) fn show_mangajanai_addon_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.mangajanai_setup.dialog else {
            return;
        };
        let action = draw_dialog(
            ctx,
            &dialog.phase,
            self.mangajanai_addon.progress(),
            self.mangajanai_addon.operation(),
            self.mangajanai_addon.root(),
        );
        match action {
            Action::Download => match self.mangajanai_addon.start_install() {
                Ok(()) => self.mangajanai_setup.phase(Phase::Running),
                Err(e) => self.manga_error(e),
            },
            Action::Remove => match self.mangajanai_addon.start_remove() {
                Ok(()) => self.mangajanai_setup.phase(Phase::Running),
                Err(e) => self.manga_error(e),
            },
            Action::Cancel => self.mangajanai_addon.cancel(),
            Action::Close => {
                self.mangajanai_addon.cancel();
                self.mangajanai_setup.close();
            }
            Action::None => {}
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Action {
    #[default]
    None,
    Download,
    Remove,
    Cancel,
    Close,
}

pub(crate) fn draw_dialog(
    ctx: &egui::Context,
    phase: &Phase,
    progress: &InstallProgress,
    operation: AddonOperation,
    root: &Path,
) -> Action {
    let mut action = Action::None;
    let mut open = true;
    let screen = ctx.content_rect();
    egui::Window::new(DIALOG_TITLE)
        .id(egui::Id::new("mangajanai_addon_dialog"))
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
                        ui.label("漫画向けの高画質化モデル MangaJaNai を追加します。");
                        ui.label(format!("大きさ: {:.2} GB", *bytes as f64 / 1e9));
                        ui.label("このモデルは mImageViewer とは別のライセンスで提供されています。");
                        crate::ui_mangajanai::draw_credits(ui);
                        ui.label("取得元: mImageViewer の GitHub Releases");
                    },
                    Phase::RemoveConfirm => { ui.label("白黒漫画モデルを削除しますか？"); ui.label("次回起動時に削除します。再起動するまでディスクの空きは戻りません。"); },
                    Phase::ReaddConfirm => { ui.label("削除予約を取り消して、既存の白黒漫画モデルを確認し直します。モデルの再ダウンロードは行いません。"); },
                    Phase::Running => super::model_addon::draw_download_status(ui, progress, operation),
                    Phase::Done => { ui.label(COMPLETED); },
                    Phase::Cancelled => super::model_addon::draw_download_cancelled(ui),
                    Phase::Error(error) => { ui.colored_label(ui.visuals().error_fg_color, "モデルの処理に失敗しました。もう一度追加してください。"); ui.label(error); },
                }
                ui.add_space(8.0);
                ui.label(format!("保存先: {}", root.display()));
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| match phase {
                Phase::Confirm { .. } => { if ui.button("ダウンロード").clicked() { action = Action::Download; } if ui.button("今はしない").clicked() { action = Action::Close; } },
                Phase::ReaddConfirm => { if ui.button("追加する").clicked() { action = Action::Download; } if ui.button("今はしない").clicked() { action = Action::Close; } },
                Phase::RemoveConfirm => { if ui.button("削除する").clicked() { action = Action::Remove; } if ui.button("今はしない").clicked() { action = Action::Close; } },
                Phase::Running => { if super::model_addon::draw_download_cancel(ui, operation) { action = Action::Cancel; } },
                _ => { if ui.button("閉じる").clicked() { action = Action::Close; } },
            });
        });
    if !open {
        action = Action::Close;
    }
    action
}

pub(super) fn draw_preferences(ui: &mut egui::Ui, view: &PreferencesView) -> (bool, bool, bool) {
    ui.scope(|ui| {
        // The preferences pane's solid scrollbar already reserves its width. The
        // standalone section also needs that gutter when drawn with a floating style.
        let scroll = super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
        if scroll.floating {
            ui.set_max_width((ui.available_width() - scroll.floating_allocated_width).max(0.0));
        }
        ui.label(egui::RichText::new("白黒漫画モデル").strong());
        ui.label(&view.status);
        if let Some(bytes) = view.size {
            ui.label(format!("モデルの大きさ: {:.2} GB", bytes as f64 / 1e9));
        }
        crate::ui_mangajanai::draw_credits(ui);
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

pub fn draw_download_snapshot_fixture(ctx: &egui::Context) {
    let _ = draw_dialog(
        ctx,
        &Phase::Confirm { bytes: 475_266_838 },
        &InstallProgress::Idle,
        AddonOperation::None,
        Path::new(r"C:\Users\reader\AppData\Roaming\mimageviewer\addons\mangajanai"),
    );
}
pub fn draw_preferences_snapshot_fixture(ui: &mut egui::Ui) {
    let _ = draw_preferences(
        ui,
        &PreferencesView {
            status: "次回起動時に削除します".into(),
            removal_pending: true,
            path: PathBuf::from(r"C:\Users\reader\AppData\Roaming\mimageviewer\addons\mangajanai"),
            ..Default::default()
        },
    );
}

#[cfg(test)]
mod tests;
