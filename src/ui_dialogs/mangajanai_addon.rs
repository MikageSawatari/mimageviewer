//! UI owner for MangaJaNai management. Never retains a requested model selection.
use crate::addon::{AddonEvent, AddonKind, AddonOperation, InstallProgress};
use crate::ai::upscale_selection::{MangaOverlay, MangaScale, MangaScope, OverlayAdmission};
use crate::app::{App, ViewerContextId};
use crate::mangajanai_addon::{InstallationState, MangaAddonEvent};
use crate::mangajanai_trt_addon::{TrtEngineState, TrtEngineUnavailable};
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
    target: AddonKind,
    phase: Phase,
}
#[derive(Default)]
pub(crate) struct MangaSetup {
    dialog: Option<Dialog>,
    folder_result: Option<mpsc::Receiver<Result<(), String>>>,
}
impl MangaSetup {
    /// Inert UI fixture: no model scan or install request is submitted.
    #[cfg(test)]
    pub(crate) fn dialog_stability_confirm(&mut self) {
        self.dialog = Some(Dialog {
            owner: None,
            target: AddonKind::MangaJaNai,
            phase: Phase::Confirm { bytes: 475_266_838 },
        });
    }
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
    pub engine: Option<EnginePreferencesView>,
}

#[derive(Clone, Default)]
pub(crate) struct EnginePreferencesView {
    pub status: String,
    pub size: Option<u64>,
    pub path: PathBuf,
    pub busy: bool,
    pub installed: bool,
    pub removal_pending: bool,
    pub can_download: bool,
    pub can_remove: bool,
}

impl App {
    pub(crate) fn notify_displayed_manga_note(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        state: crate::app::DisplayedFinalAiState,
    ) {
        let info = self
            .displayed_final_ai_stages(idx, state)
            .map(|stages| stages.info);
        let id = egui::Id::unique(("mangajanai_display_note", self.edit_request_owner_context()));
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
        if changed && let Some(note) = info.and_then(|info| info.toast_note()) {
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
        self.mangajanai_setup.dialog = Some(Dialog {
            owner,
            target: AddonKind::MangaJaNai,
            phase,
        });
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
        let next = value.map(|v| v.as_str().to_owned());
        let outcome = self.apply_adjust_shortcut_edit(
            idx,
            "白黒漫画モデルの選択".into(),
            |params| params.manga_upscale = next.clone(),
        );
        self.show_feedback_toast(
            outcome.toast(crate::app::ShortcutAdjustToast::ValueScopeInSuffix, |_| {
                "白黒漫画モデルの選択を変更しました".to_owned()
            }),
        );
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
        let items = crate::adjustment::upscale_menu_items_for_selection(
            mode,
            &self.settings.upscale_select_slots,
        );
        let outcome = self.apply_adjust_shortcut_edit(
            idx,
            "AI アップスケールのリセット".into(),
            |params| {
                if mode == AiFeatureMode::HighQuality {
                    params.upscale_model = None;
                    params.manga_upscale = None;
                } else if items
                    .iter()
                    .any(|(_, key)| *key == params.upscale_model.as_deref())
                {
                    params.upscale_model = None;
                }
            },
        );
        if mode == AiFeatureMode::Light {
            self.show_feedback_warning(outcome.toast(crate::app::ShortcutAdjustToast::ValueScopeInSuffix,
                |_| "白黒漫画モデルの保存済み選択は保持しました。このモードで変更できない通常のモデルも保持します。".to_owned()));
        } else {
            self.show_feedback_toast(
                outcome.toast(crate::app::ShortcutAdjustToast::ValueScopeInSuffix, |_| {
                    "AI アップスケールと白黒漫画モデルをリセットしました".to_owned()
                }),
            );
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
            engine: self.manga_engine_preferences_view(installed),
        }
    }
    fn manga_engine_preferences_view(
        &self,
        models_installed: bool,
    ) -> Option<EnginePreferencesView> {
        let pack_valid = self
            .pref_state
            .as_ref()
            .is_some_and(|state| state.trt_pack_installed);
        let snapshot = self.mangajanai_addon.engine_snapshot();
        let trt_selected = self.settings.ai_backend.as_deref() == Some("tensorrt");
        let (status, size, installed, removal_pending, can_remove) = match &snapshot.state {
            TrtEngineState::Checking => ("エンジンを確認中...".into(), None, false, false, false),
            TrtEngineState::Usable(engines) => (
                if trt_selected {
                    "導入済みです"
                } else {
                    "導入済み (TensorRT を使っていないので使われません)"
                }
                .into(),
                Some(engines.bytes),
                true,
                false,
                true,
            ),
            TrtEngineState::Unusable(TrtEngineUnavailable::Missing) => {
                ("未導入です".into(), None, false, false, false)
            }
            TrtEngineState::Unusable(TrtEngineUnavailable::VersionMismatch) => (
                "版が合いません (TensorRT パックの更新に合わせて作り直したエンジンが必要です)"
                    .into(),
                None,
                false,
                false,
                true,
            ),
            TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending) => {
                ("次回起動時に削除します".into(), None, false, true, false)
            }
            TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(error)) => (
                format!("エンジンを使えません: {error}"),
                None,
                false,
                false,
                true,
            ),
        };
        let can_download = pack_valid && models_installed;
        if !can_download
            && matches!(
                snapshot.state,
                TrtEngineState::Checking | TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
            )
        {
            return None;
        }
        Some(EnginePreferencesView {
            status,
            size,
            installed,
            removal_pending,
            can_remove,
            can_download,
            path: self.mangajanai_addon.engine_root().into(),
            busy: self.mangajanai_addon.engine_is_busy(),
        })
    }

    fn request_manga_engine_setup(&mut self, ctx: &egui::Context) {
        if self.mangajanai_setup.dialog.is_some() {
            return;
        }
        let snapshot = self.mangajanai_addon.engine_snapshot();
        let phase = if self.mangajanai_addon.engine_is_busy()
            && self.mangajanai_addon.engine_operation() != AddonOperation::None
        {
            Phase::Running
        } else if matches!(
            snapshot.state,
            TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending)
        ) {
            Phase::ReaddConfirm
        } else {
            Phase::Checking
        };
        self.mangajanai_setup.dialog = Some(Dialog {
            owner: None,
            target: AddonKind::MangaJaNaiTrt,
            phase,
        });
        if let Err(error) = self.mangajanai_addon.request_engine_scan() {
            self.manga_error(error);
        }
        ctx.request_repaint();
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
        let engine_download = std::mem::take(&mut state.manga_engine_download_requested);
        let engine_remove = std::mem::take(&mut state.manga_engine_remove_requested);
        let engine_folder = std::mem::take(&mut state.manga_engine_folder_requested);
        let view = self.manga_preferences_view();
        let engine_view = view.engine.clone();
        if download && !view.busy && !view.installed {
            self.pref_state = None;
            self.show_preferences = false;
            self.request_mangajanai_setup(ctx, None);
        }
        if remove && view.can_remove && !view.busy {
            self.mangajanai_setup.dialog = Some(Dialog {
                owner: None,
                target: AddonKind::MangaJaNai,
                phase: Phase::RemoveConfirm,
            });
        }
        if let Some(engine) = &engine_view {
            if engine_download && engine.can_download && !engine.installed && !engine.busy {
                self.request_manga_engine_setup(ctx);
                self.pref_state = None;
                self.show_preferences = false;
            }
            if engine_remove
                && engine.can_remove
                && !engine.busy
                && self.mangajanai_setup.dialog.is_none()
            {
                self.mangajanai_setup.dialog = Some(Dialog {
                    owner: None,
                    target: AddonKind::MangaJaNaiTrt,
                    phase: Phase::RemoveConfirm,
                });
            }
        }
        let folder_path = if folder {
            Some(view.path)
        } else if engine_folder {
            engine_view.map(|engine| engine.path)
        } else {
            None
        };
        if let Some(path) = folder_path
            && self.mangajanai_setup.folder_result.is_none()
        {
            let (tx, rx) = mpsc::channel();
            let repaint = ctx.clone();
            match std::thread::Builder::new()
                .name("mangajanai-open-folder".into())
                .spawn(move || {
                    let result = std::fs::create_dir_all(&path).and_then(|_| {
                        std::process::Command::new("explorer.exe")
                            .arg(&path)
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
            match event {
                MangaAddonEvent::Models(event) => {
                    self.manga_setup_event(AddonKind::MangaJaNai, event)
                }
                MangaAddonEvent::Engines(event) => {
                    self.manga_setup_event(AddonKind::MangaJaNaiTrt, event)
                }
            }
        }
        let target = self.mangajanai_setup.dialog.as_ref().map(|d| d.target);
        let engine_target = target == Some(AddonKind::MangaJaNaiTrt);
        let checking = if engine_target {
            matches!(
                self.mangajanai_addon.engine_snapshot().state,
                TrtEngineState::Checking
            )
        } else {
            matches!(
                self.mangajanai_addon.snapshot().state,
                InstallationState::Checking
            )
        };
        if self
            .mangajanai_setup
            .dialog
            .as_ref()
            .is_some_and(|d| matches!(d.phase, Phase::Checking))
            && !checking
        {
            let installed = if engine_target {
                matches!(
                    self.mangajanai_addon.engine_snapshot().state,
                    TrtEngineState::Usable(_)
                )
            } else {
                matches!(
                    self.mangajanai_addon.snapshot().state,
                    InstallationState::Installed(_)
                )
            };
            let removal_pending = if engine_target {
                matches!(
                    self.mangajanai_addon.engine_snapshot().state,
                    TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending)
                )
            } else {
                matches!(
                    self.mangajanai_addon.snapshot().state,
                    InstallationState::RemovalPending
                )
            };
            if installed {
                self.mangajanai_setup.phase(Phase::Done);
            } else if removal_pending {
                self.mangajanai_setup.phase(Phase::ReaddConfirm);
            } else {
                let (tx, rx) = mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = cancel.clone();
                let repaint = ctx.clone();
                let kind = target.expect("checking dialog has a target");
                match std::thread::Builder::new()
                    .name("mangajanai-index".into())
                    .spawn(move || {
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
        // Poll the shared worker even when only engine I/O remains and model
        // operations are already available.
        if self.mangajanai_addon.engine_is_busy()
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
    fn manga_setup_event(&mut self, target: AddonKind, event: AddonEvent) {
        // A completion belongs to its typed owner even if its tool window was closed.
        let owns_dialog = self
            .mangajanai_setup
            .dialog
            .as_ref()
            .is_some_and(|d| d.target == target);
        match event {
            AddonEvent::Installed { .. } => {
                if owns_dialog {
                    self.mangajanai_setup.phase(Phase::Done);
                }
                self.show_feedback_toast(
                    if target == AddonKind::MangaJaNaiTrt {
                        "TensorRT 用のエンジンを追加しました。次の処理から使えます。"
                    } else {
                        COMPLETED
                    }
                    .into(),
                );
            }
            AddonEvent::Removed => {
                if owns_dialog {
                    self.mangajanai_setup.close();
                }
                self.show_feedback_toast("次回起動時に削除します".into());
            }
            AddonEvent::Cancelled => {
                if owns_dialog {
                    self.mangajanai_setup.phase(Phase::Cancelled);
                }
            }
            AddonEvent::Error { message } => {
                if owns_dialog {
                    self.manga_error(message);
                } else {
                    crate::logger::log(format!("[MangaJaNai addon {target:?}] {message}"));
                    self.show_feedback_warning(format!(
                        "白黒漫画モデルの処理に失敗しました: {message}"
                    ));
                }
            }
            AddonEvent::StatusChanged => {}
        }
    }
    pub(crate) fn show_mangajanai_addon_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.mangajanai_setup.dialog else {
            return;
        };
        let engine = dialog.target == AddonKind::MangaJaNaiTrt;
        let action = draw_dialog_for_kind(
            ctx,
            &dialog.phase,
            if engine {
                self.mangajanai_addon.engine_progress()
            } else {
                self.mangajanai_addon.progress()
            },
            if engine {
                self.mangajanai_addon.engine_operation()
            } else {
                self.mangajanai_addon.operation()
            },
            if engine {
                self.mangajanai_addon.engine_root()
            } else {
                self.mangajanai_addon.root()
            },
            dialog.target,
        );
        match action {
            Action::Download => match if engine {
                self.mangajanai_addon.start_engine_install()
            } else {
                self.mangajanai_addon.start_install()
            } {
                Ok(()) => self.mangajanai_setup.phase(Phase::Running),
                Err(e) => self.manga_error(e),
            },
            Action::Remove => match if engine {
                self.mangajanai_addon.start_engine_remove()
            } else {
                self.mangajanai_addon.start_remove()
            } {
                Ok(()) => self.mangajanai_setup.phase(Phase::Running),
                Err(e) => self.manga_error(e),
            },
            Action::Cancel => {
                if engine {
                    self.mangajanai_addon.engine_cancel();
                } else {
                    self.mangajanai_addon.cancel();
                }
            }
            Action::Close => {
                if engine {
                    self.mangajanai_addon.engine_cancel();
                } else {
                    self.mangajanai_addon.cancel();
                }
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
    draw_dialog_for_kind(ctx, phase, progress, operation, root, AddonKind::MangaJaNai)
}

fn draw_dialog_for_kind(
    ctx: &egui::Context,
    phase: &Phase,
    progress: &InstallProgress,
    operation: AddonOperation,
    root: &Path,
    target: AddonKind,
) -> Action {
    let engine = target == AddonKind::MangaJaNaiTrt;
    let mut action = Action::None;
    let mut open = true;
    let screen = ctx.content_rect();
    egui::Window::new(if engine { "白黒漫画モデル用の TensorRT エンジン" } else { DIALOG_TITLE })
        .id(egui::Id::unique("mangajanai_addon_dialog"))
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
                    Phase::Confirm { .. } => { if ui.button("ダウンロード").clicked() { action = Action::Download; } if ui.button("今はしない").clicked() { action = Action::Close; } },
                    Phase::ReaddConfirm => { if ui.button("追加する").clicked() { action = Action::Download; } if ui.button("今はしない").clicked() { action = Action::Close; } },
                    Phase::RemoveConfirm => { if ui.button("削除する").clicked() { action = Action::Remove; } if ui.button("今はしない").clicked() { action = Action::Close; } },
                    Phase::Running => { if super::model_addon::draw_download_cancel(ui, operation) { action = Action::Cancel; } },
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
                        Phase::Checking => { ui.label(if engine { "エンジンを確認中..." } else { "モデルを確認中..." }); },
                        Phase::Index { .. } => { ui.label("配布一覧を取得中..."); },
                        Phase::Confirm { bytes } => {
                            ui.label(if engine { "白黒漫画モデル用の TensorRT エンジンを追加します。" } else { "漫画向けの高画質化モデル MangaJaNai を追加します。" });
                            ui.label(format!("大きさ: {:.2} GB", *bytes as f64 / 1e9));
                            if !engine { crate::ai::model_footprint::draw_addon(ui, crate::ai::model_footprint::AddonKind::MangaJaNai); }
                            ui.label("このモデルは mImageViewer とは別のライセンスで提供されています。");
                            if engine { crate::ui_mangajanai::draw_trt_credits(ui); } else { crate::ui_mangajanai::draw_credits(ui); }
                            ui.label("取得元: mImageViewer の GitHub Releases");
                        },
                        Phase::RemoveConfirm => { ui.label(if engine { "TensorRT 用のエンジンを削除しますか？" } else { "白黒漫画モデルを削除しますか？" }); ui.label("次回起動時に削除します。再起動するまでディスクの空きは戻りません。"); if !engine { ui.label("TensorRT 用のエンジンも次回起動時に削除します。"); } },
                        Phase::ReaddConfirm => { ui.label(if engine { "削除予約を取り消して、既存のエンジンを確認し直します。再ダウンロードは行いません。" } else { "削除予約を取り消して、既存の白黒漫画モデルを確認し直します。モデルの再ダウンロードは行いません。" }); },
                        Phase::Running => super::model_addon::draw_download_status(ui, progress, operation),
                        Phase::Done => { ui.label(if engine { "TensorRT 用のエンジンを追加しました。次の処理から使えます。" } else { COMPLETED }); },
                        Phase::Cancelled => super::model_addon::draw_download_cancelled(ui),
                        Phase::Error(error) => { ui.colored_label(ui.visuals().error_fg_color, "モデルの処理に失敗しました。もう一度追加してください。"); ui.label(error); },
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
        crate::ai::model_footprint::draw_addon(
            ui,
            crate::ai::model_footprint::AddonKind::MangaJaNai,
        );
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

pub(super) fn draw_engine_preferences(
    ui: &mut egui::Ui,
    view: &EnginePreferencesView,
) -> (bool, bool, bool) {
    ui.indent("mangajanai_trt_engines", |ui| {
        ui.add_space(8.0);
        ui.label(egui::RichText::new("TensorRT 用のエンジン").strong());
        ui.label(&view.status);
        if let Some(bytes) = view.size {
            ui.label(format!("エンジンの大きさ: {:.2} GB", bytes as f64 / 1e9));
        }
        ui.label(format!("保存先: {}", view.path.display()));
        let mut result = (false, false, false);
        ui.horizontal_wrapped(|ui| {
            if view.can_download && !view.installed {
                result.0 = ui
                    .add_enabled(
                        !view.busy,
                        egui::Button::new(if view.removal_pending {
                            "エンジンの削除を取り消す"
                        } else {
                            "エンジンをダウンロード"
                        }),
                    )
                    .clicked();
            }
            result.1 = ui
                .add_enabled(
                    view.can_remove && !view.busy,
                    egui::Button::new("エンジンを削除"),
                )
                .clicked();
            result.2 = ui.button("エンジンのフォルダを開く").clicked();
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

#[cfg(test)]
mod footprint_tests {
    use super::*;
    use crate::ai::model_footprint::{FootprintKey, assert_test_table_rendered};

    #[test]
    fn model_footprint_mangajanai_addon_confirmation_reads_shared_table() {
        assert_test_table_rendered(
            FootprintKey::Model(crate::ai::ModelKind::UpscaleMangaJaNai2x1600p),
            |ui| {
                let _ = draw_dialog(
                    ui.ctx(),
                    &Phase::Confirm {
                        bytes: 1_000_000_000,
                    },
                    &InstallProgress::Idle,
                    AddonOperation::None,
                    std::path::Path::new("C:/disposable/manga"),
                );
            },
        );
    }

    #[test]
    fn model_footprint_mangajanai_addon_preferences_reads_shared_table() {
        assert_test_table_rendered(
            FootprintKey::Model(crate::ai::ModelKind::UpscaleMangaJaNai2x1600p),
            |ui| {
                let _ = draw_preferences(ui, &PreferencesView::default());
            },
        );
    }
}

#[cfg(test)]
mod confirmation_input_tests {
    use super::*;

    #[test]
    fn addon_confirmation_app_handler_phase_table() {
        for target in [AddonKind::MangaJaNai, AddonKind::MangaJaNaiTrt] {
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
                app.mangajanai_setup.dialog = Some(Dialog {
                    owner: None,
                    target,
                    phase,
                });
                let blocking = app.mangajanai_setup.modal_open();
                crate::ui_dialogs::preferences::addon_confirmation_test_support::assert_input_boundary(
                    app,
                    App::show_mangajanai_addon_dialog,
                    |app| app.mangajanai_setup.modal_open(),
                    blocking,
                );
            }
        }
    }

    #[test]
    fn addon_confirmation_on_other_display_does_not_block_preferences() {
        let mut app = crate::app::setup_app_for_test();
        app.mangajanai_setup.dialog = Some(Dialog {
            owner: None,
            target: AddonKind::MangaJaNai,
            phase: Phase::Confirm { bytes: 123 },
        });
        app.fullscreen_idx = Some(0);
        crate::ui_dialogs::preferences::addon_confirmation_test_support::assert_input_boundary(
            app,
            |_, _| {},
            |app| app.mangajanai_setup.modal_open(),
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
    );
}
