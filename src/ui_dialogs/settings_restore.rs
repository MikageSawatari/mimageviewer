//! 設定の復元ダイアログ (`設定` メニュー → `設定の復元…`)。
//!
//! `<data_dir>/settings.db` と世代バックアップ (`settings.db.bak1` ..
//! `settings.db.bak10`) を一覧化し、選択した世代の内容で本体を入れ替える。
//! 完全リセット (= 家族全削除) もここから実行する。どちらの操作も成功後は
//! 完了ダイアログの「アプリを終了」で終了する。完了後の通常操作と保存は抑止する
//! (= 復元後の in-memory `Settings` 経由 save で `settings.db` を踏み潰す事故を防ぐ)。
//!
//! バックエンドは [`crate::settings_restore`]、UI 状態は
//! [`SettingsRestoreState`]。

use std::path::PathBuf;
use std::time::SystemTime;

use eframe::egui;

use crate::app::App;
use crate::settings_restore::{
    self, BackupCompatibility, BackupSource, BackupSummary, ResetReport, RestoreReport,
};
use crate::ui_helpers::format_bytes;

const OPERATION_MODAL_SIZE: egui::Vec2 = egui::vec2(720.0, 540.0);
const OPERATION_MODAL_MIN_SIZE: egui::Vec2 = egui::vec2(560.0, 420.0);
const OPERATION_MODAL_VIEWPORT_MARGIN: egui::Vec2 = egui::vec2(32.0, 32.0);
const OPERATION_MODAL_HEADER_RESERVE: f32 = 58.0;
const OPERATION_MODAL_FOOTER_RESERVE: f32 = 42.0;

/// ダイアログの状態。Default で「未起動」。`App::open_settings_restore` で
/// 一覧をロードし、`show_settings_restore_dialog` で描画する。

pub(crate) struct SettingsRestoreState {
    pub(crate) backups: Vec<BackupSummary>,
    pub(crate) pending: Option<PendingAction>,
    pub(crate) result: Option<ActionResult>,
    tab: SettingsRestoreTab,
    operation_modal: Option<OperationModal>,
    operation_message: Option<(bool, String)>,
    operation_task_rx: Option<std::sync::mpsc::Receiver<OperationTaskResult>>,
    family_operation: SettingsFamilyOperationState,
    pub(crate) preferences_transfer:
        Option<Box<crate::ui_dialogs::preferences::PreferencesTransferState>>,
}

impl Default for SettingsRestoreState {
    fn default() -> Self {
        Self {
            backups: Vec::new(),
            pending: None,
            result: None,
            tab: SettingsRestoreTab::Restore,
            operation_modal: None,
            operation_message: None,
            operation_task_rx: None,
            family_operation: SettingsFamilyOperationState::Idle,
            preferences_transfer: None,
        }
    }
}

impl SettingsRestoreState {
    #[cfg(test)]
    pub(crate) fn dialog_stability_running(&mut self) -> std::sync::mpsc::Sender<()> {
        let (task, release) = settings_restore::SettingsFamilyOperationTask::for_dialog_stability();
        self.family_operation = SettingsFamilyOperationState::Running {
            action: PendingAction::FullReset,
            task,
            deferred_close: None,
        };
        release
    }

    /// Fixed, worker-free states for real App-frame dialog geometry checks.
    #[cfg(test)]
    pub(crate) fn for_dialog_stability(kind: &str) -> Self {
        let mut state = Self::default();
        let bundle = crate::operation_customize_share::OperationCustomizeBundle::defaults();
        state.operation_modal = match kind {
            "operation_export" => Some(OperationModal::Export {
                source_label: "検査用の設定".into(),
                bundle: bundle.clone(),
                label: String::new(),
            }),
            "operation_diff" => Some(OperationModal::Diff {
                source_label: "検査用の設定".into(),
                source: BackupSource::Current,
                bundle: bundle.clone(),
                current: bundle.clone(),
                target: DiffCompareTarget::Standard,
                // The Previous selector must never dispatch begin_previous_operation_load.
                previous: Some(Ok(("検査用の前世代".into(), bundle.clone()))),
            }),
            "operation_import" => Some(OperationModal::Import {
                source_label: "検査用の設定".into(),
                bundle,
                warnings: vec!["検査用の注意".into()],
                ignored_items: 1,
            }),
            "operation_reset" => Some(OperationModal::ResetConfirm),
            _ => None,
        };
        match kind {
            "operation_list" => state.tab = SettingsRestoreTab::OperationCustomize,
            "restore_confirm" => {
                state.pending = Some(PendingAction::Restore(BackupSource::Current))
            }
            "reset_confirm" => state.pending = Some(PendingAction::FullReset),
            "recoverable" => {
                state.result = Some(ActionResult::FailedRecoverable {
                    action_label: "設定の復元".into(),
                    error: "検査用の読み込みエラーです。".into(),
                })
            }
            "terminal" => {
                state.result = Some(ActionResult::FailedTerminal {
                    action_label: "設定の復元".into(),
                    error: "検査用の復元エラーです。".into(),
                })
            }
            "restore_ok" => {
                state.result = Some(ActionResult::RestoreOk {
                    source: BackupSource::Bak(1),
                    report: RestoreReport {
                        snapshot_paths: vec![PathBuf::from("inert-backup")],
                    },
                })
            }
            "reset_ok" => {
                state.result = Some(ActionResult::ResetOk {
                    report: ResetReport {
                        snapshot_paths: vec![PathBuf::from("inert-backup")],
                        deleted: Vec::new(),
                    },
                })
            }
            _ => {}
        }
        state
    }

    pub(crate) fn operation_task_running(&self) -> bool {
        self.operation_task_rx.is_some()
    }

    fn blocks_parent(&self) -> bool {
        self.preferences_transfer.is_some()
            || self.pending.is_some()
            || self.operation_modal.is_some()
            || self.result.is_some()
            || self.family_operation.blocks_close()
    }
}

enum SettingsFamilyOperationState {
    Idle,
    Running {
        action: PendingAction,
        task: settings_restore::SettingsFamilyOperationTask,
        deferred_close: Option<DeferredRootClose>,
    },
    RemoteUnavailable {
        retry: settings_restore::RemoteFavoritesRetry,
        error: String,
        retry_task: Option<UiWorkerTask<Result<(), String>>>,
        deferred_close: Option<DeferredRootClose>,
    },
}

impl SettingsFamilyOperationState {
    fn blocks_close(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    fn defer_root_close(&mut self, requested: DeferredRootClose) -> bool {
        let deferred_close = match self {
            Self::Running { deferred_close, .. }
            | Self::RemoteUnavailable {
                retry_task: Some(_),
                deferred_close,
                ..
            } => deferred_close,
            Self::Idle
            | Self::RemoteUnavailable {
                retry_task: None, ..
            } => return false,
        };
        *deferred_close = Some(deferred_close.unwrap_or(requested).merge(requested));
        true
    }

    fn needs_hidden_root_wake(&self) -> bool {
        matches!(
            self,
            Self::Running {
                deferred_close: Some(_),
                ..
            } | Self::RemoteUnavailable {
                retry_task: Some(_),
                deferred_close: Some(_),
                ..
            }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeferredRootClose {
    WindowClose,
    ApplicationQuit,
}

impl DeferredRootClose {
    fn merge(self, newer: Self) -> Self {
        if matches!(self, Self::ApplicationQuit) || matches!(newer, Self::ApplicationQuit) {
            Self::ApplicationQuit
        } else {
            Self::WindowClose
        }
    }
}

fn settings_family_deferred_root_close(
    application_quit: bool,
    plain_close_hides_to_tray: bool,
) -> Option<DeferredRootClose> {
    if application_quit {
        Some(DeferredRootClose::ApplicationQuit)
    } else if plain_close_hides_to_tray {
        None
    } else {
        Some(DeferredRootClose::WindowClose)
    }
}

struct UiWorkerTask<T> {
    receiver: std::sync::mpsc::Receiver<T>,
    handle: Option<std::thread::JoinHandle<()>>,
}

enum UiWorkerPoll<T> {
    Running,
    Completed(T),
    Failed(String),
}

impl<T> UiWorkerTask<T> {
    fn poll_finished(&mut self) -> UiWorkerPoll<T> {
        let Some(handle) = self.handle.as_ref() else {
            return UiWorkerPoll::Failed("worker の所有権が失われました".to_owned());
        };
        if !handle.is_finished() {
            return UiWorkerPoll::Running;
        }
        let handle = self.handle.take().expect("checked above");
        if handle.join().is_err() {
            return UiWorkerPoll::Failed("worker が予期せず終了しました".to_owned());
        }
        match self.receiver.try_recv() {
            Ok(result) => UiWorkerPoll::Completed(result),
            Err(error) => {
                UiWorkerPoll::Failed(format!("worker の結果を確認できませんでした: {error}"))
            }
        }
    }

    fn finish_for_exit(mut self) -> Result<T, String> {
        let Some(handle) = self.handle.take() else {
            return Err("worker の所有権が失われました".to_owned());
        };
        handle
            .join()
            .map_err(|_| "worker が終了処理中に予期せず終了しました".to_owned())?;
        self.receiver
            .recv()
            .map_err(|error| format!("worker の終了結果を確認できませんでした: {error}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsRestoreTab {
    Restore,
    OperationCustomize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffCompareTarget {
    Standard,
    Current,
    Previous,
}

enum OperationTaskResult {
    LoadedRow {
        source: BackupSource,
        action: OperationRowAction,
        result: Result<crate::operation_customize_share::ParsedImport, String>,
    },
    ImportedFile {
        result: Result<crate::operation_customize_share::ParsedImport, String>,
        fallback_label: String,
    },
    LoadedPrevious {
        source: BackupSource,
        result: Result<
            (
                String,
                crate::operation_customize_share::OperationCustomizeBundle,
            ),
            String,
        >,
    },
    Exported {
        result: Result<String, String>,
    },
    PreparedApply {
        kind: OperationApplyKind,
        bundle: crate::operation_customize_share::OperationCustomizeBundle,
        result: Result<PathBuf, String>,
    },
}

#[derive(Clone)]
enum OperationApplyKind {
    Import { source_label: String },
    ResetDefaults,
}

fn operation_apply_success_message(kind: &OperationApplyKind, backup_name: &str) -> String {
    match kind {
        OperationApplyKind::Import { source_label } => format!(
            "{source_label} を取り込みました。取り込み前の設定は {backup_name} に退避しました。"
        ),
        OperationApplyKind::ResetDefaults => format!(
            "操作カスタマイズを初期値に戻しました。元の設定は {backup_name} に退避しました。"
        ),
    }
}

fn operation_apply_failure_message(kind: &OperationApplyKind, error: &str) -> String {
    match kind {
        OperationApplyKind::Import { .. } => {
            format!("取り込み前の自動退避に失敗したため、取り込みを中止しました: {error}")
        }
        OperationApplyKind::ResetDefaults => {
            format!("初期値へ戻す前の自動退避に失敗したため、リセットを中止しました: {error}")
        }
    }
}

enum OperationModal {
    Export {
        source_label: String,
        bundle: crate::operation_customize_share::OperationCustomizeBundle,
        label: String,
    },
    Diff {
        source_label: String,
        source: BackupSource,
        bundle: crate::operation_customize_share::OperationCustomizeBundle,
        current: crate::operation_customize_share::OperationCustomizeBundle,
        target: DiffCompareTarget,
        previous: Option<
            Result<
                (
                    String,
                    crate::operation_customize_share::OperationCustomizeBundle,
                ),
                String,
            >,
        >,
    },
    Import {
        source_label: String,
        bundle: crate::operation_customize_share::OperationCustomizeBundle,
        warnings: Vec<String>,
        ignored_items: usize,
    },
    ResetConfirm,
}

impl OperationModal {
    fn window_id(&self) -> egui::Id {
        egui::Id::unique(("settings_restore_operation_window", self.title()))
    }

    fn title(&self) -> &'static str {
        match self {
            Self::Export { .. } => "操作カスタマイズを書き出す",
            Self::Diff { .. } => "操作カスタマイズの差分",
            Self::Import { .. } => "操作カスタマイズを取り込む",
            Self::ResetConfirm => "操作カスタマイズを初期値に戻す",
        }
    }
}

#[derive(Clone)]
pub(crate) enum PendingAction {
    Restore(BackupSource),
    FullReset,
}

pub(crate) enum ActionResult {
    RestoreOk {
        source: BackupSource,
        report: RestoreReport,
    },
    ResetOk {
        report: ResetReport,
    },
    /// 何もファイルを触っていない or 完全 rollback 済みの失敗。
    /// アプリは続行可。ダイアログを閉じればユーザーは普通に使える。
    /// 2026-05-17 Codex P2 対応で `Failed` を 2 つに分割。
    FailedRecoverable {
        action_label: String,
        error: String,
    },
    /// `set_global_db(None)` 後の失敗。SQLite ハンドルが落ちている + SAVE_SUPPRESSED
    /// が立ったままで、続けて操作すると挙動が崩れる。アプリを **強制終了** + 再起動を
    /// 促す。
    FailedTerminal {
        action_label: String,
        error: String,
    },
}

impl App {
    pub(crate) fn settings_family_deferred_close_needs_hidden_wake(&self) -> bool {
        self.settings_restore_state
            .family_operation
            .needs_hidden_root_wake()
    }

    pub(crate) fn accept_settings_family_root_close(
        &mut self,
        ctx: &egui::Context,
        intent: crate::app::root_lifecycle::RootCloseIntent,
    ) -> bool {
        use crate::app::root_lifecycle::RootCloseIntent;
        let application_quit = matches!(intent, RootCloseIntent::ApplicationQuit);
        let plain_close_hides_to_tray = matches!(intent, RootCloseIntent::TrayHide)
            || (!application_quit
                && self.settings.minimize_to_tray_on_close
                && self.tray_controller.is_some());
        let Some(requested) =
            settings_family_deferred_root_close(application_quit, plain_close_hides_to_tray)
        else {
            return false;
        };
        let deferred = self
            .settings_restore_state
            .family_operation
            .defer_root_close(requested);
        if deferred {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::CancelClose);
            ctx.request_repaint();
        }
        deferred
    }

    /// Final process-exit fence for the destructive settings-family worker and its retry task.
    /// This is the only blocking App-side join; normal UI polls call `is_finished` first.
    pub(crate) fn resolve_settings_family_operation_for_exit(&mut self) {
        let state = std::mem::replace(
            &mut self.settings_restore_state.family_operation,
            SettingsFamilyOperationState::Idle,
        );
        match state {
            SettingsFamilyOperationState::Running { action, task, .. } => {
                crate::logger::log(format!(
                    "[settings_restore] draining action worker for exit: {}",
                    describe_pending(&action)
                ));
                match task.finish_for_exit() {
                    Ok(completed) => crate::logger::log(format!(
                        "[settings_restore] exit drain completed: {} reader_release={:?} mutation={:?}",
                        describe_pending(&action),
                        completed.reader_release,
                        completed.mutation,
                    )),
                    Err(error) => crate::logger::log(format!(
                        "[settings_restore] exit drain failed: {}: {error}",
                        describe_pending(&action)
                    )),
                }
            }
            SettingsFamilyOperationState::RemoteUnavailable {
                retry_task: Some(task),
                ..
            } => match task.finish_for_exit() {
                Ok(Ok(())) => {
                    crate::logger::log("[settings_restore] remote reader retry drained for exit")
                }
                Ok(Err(error)) | Err(error) => crate::logger::log(format!(
                    "[settings_restore] remote reader retry exit drain failed: {error}"
                )),
            },
            SettingsFamilyOperationState::Idle
            | SettingsFamilyOperationState::RemoteUnavailable {
                retry_task: None, ..
            } => {}
        }
    }

    /// メニューから呼ぶ起動エントリ。
    pub(crate) fn open_settings_restore_dialog(&mut self) {
        let dir = crate::data_dir::get();
        let backups = settings_restore::list_backups(&dir);
        *self.settings_restore_state = SettingsRestoreState {
            backups,
            ..SettingsRestoreState::default()
        };
        self.show_settings_restore = true;
    }

    pub(crate) fn open_operation_customize_share_dialog(&mut self) {
        self.open_settings_restore_dialog();
        self.settings_restore_state.tab = SettingsRestoreTab::OperationCustomize;
    }

    pub(crate) fn show_settings_restore_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_settings_restore {
            return;
        }

        // A child created by polling or a parent click must not accept that
        // same pass's key press.
        let confirm_was_open = self.settings_restore_state.pending.is_some();
        let operation_was_open = self.settings_restore_state.operation_modal.is_some();
        self.poll_operation_share_task(ctx);
        self.service_settings_family_operation(ctx);
        let preferences_transfer_was_open =
            self.settings_restore_state.preferences_transfer.is_some();
        self.show_preferences_transfer_dialog(ctx);
        if !self.show_settings_restore {
            return;
        }

        let mut open = true;
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let dialog_pos = ctx.content_rect().min + egui::vec2(60.0, 40.0);

        let parent_blocked =
            preferences_transfer_was_open || self.settings_restore_state.blocks_parent();

        egui::Window::new("設定の復元")
            .drag_area(egui::WindowDrag::Anywhere)
            .close_button_enabled(!parent_blocked)
            .open(&mut open)
            .movable(!parent_blocked)
            .resizable(!parent_blocked)
            .collapsible(false)
            .default_pos(dialog_pos)
            .default_width(860.0)
            .default_height((ctx.content_rect().height() - 80.0).max(1.0))
            .show(ctx, |ui| {
                if parent_blocked {
                    super::modal_backdrop::disable_without_fade(ui);
                }
                #[cfg(test)]
                ui.ctx().data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("settings_restore_parent_paint"),
                        (ui.is_enabled(), ui.visuals().disabled_alpha),
                    );
                });
                draw_body(self, ui);
            });

        // Parent buttons may have created a child in this pass. Discard any
        // simultaneous parent close result at the same ownership boundary.
        let parent_blocked =
            preferences_transfer_was_open || self.settings_restore_state.blocks_parent();
        let close_with_escape = !parent_blocked && escape_pressed;
        if !parent_blocked && (!open || close_with_escape) {
            if close_with_escape {
                Self::consume_dialog_key(ctx, egui::Key::Escape);
            }
            self.show_settings_restore = false;
            *self.settings_restore_state = SettingsRestoreState::default();
            if self.settings_boot_problem_source.is_some() {
                self.show_settings_boot_problem_notice = true;
            }
        }

        // 確認 / 完了の各ダイアログ。結果ダイアログは `egui::Modal` で背景全部を
        // ブロックするので、Terminal でも Recoverable でも背景 UI 操作は不可能。
        self.show_settings_restore_confirm_dialog(ctx, confirm_was_open);
        self.show_settings_family_running_dialog(ctx);
        self.show_settings_restore_result_dialog(ctx);
        self.show_operation_share_modal(ctx, operation_was_open);
    }

    fn show_settings_restore_confirm_dialog(&mut self, ctx: &egui::Context, was_open: bool) {
        let Some(pending) = self.settings_restore_state.pending.clone() else {
            return;
        };
        let mut confirm_open = true;
        let escape_pressed = was_open
            && restore_confirm_modal(&pending)
                .is_top_modal(ctx, egui::Id::unique("settings_restore_confirm_backdrop"))
            && self.dialog_escape_pressed(ctx);
        if escape_pressed {
            Self::consume_dialog_key(ctx, egui::Key::Escape);
        }
        let mut cancel = false;
        let mut execute = false;

        let action = draw_restore_confirm_dialog(ctx, &pending, &mut confirm_open);
        execute |= action.0;
        cancel |= action.1 || escape_pressed;

        if !confirm_open {
            cancel = true;
        }

        if cancel {
            self.settings_restore_state.pending = None;
        } else if execute {
            self.execute_pending_settings_restore(pending, ctx);
        }
    }

    fn execute_pending_settings_restore(&mut self, pending: PendingAction, ctx: &egui::Context) {
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        let dir = crate::data_dir::get();
        let action = match &pending {
            PendingAction::Restore(source) => {
                settings_restore::SettingsFamilyAction::Restore(source.clone())
            }
            PendingAction::FullReset => settings_restore::SettingsFamilyAction::FullReset,
        };
        self.settings_restore_state.pending = None;
        let repaint_ctx = ctx.clone();
        match settings_restore::start_settings_family_operation_with_activity(
            dir,
            action,
            self.remote_settings_reader_control(),
            std::sync::Arc::new(move || repaint_ctx.request_repaint()),
            Some(self.idle_file_activity()),
        ) {
            Ok(task) => {
                crate::logger::log(format!(
                    "[settings_restore] action worker started: {}",
                    describe_pending(&pending)
                ));
                self.settings_restore_state.family_operation =
                    SettingsFamilyOperationState::Running {
                        action: pending,
                        task,
                        deferred_close: None,
                    };
            }
            Err(error) => {
                self.settings_restore_state.result = Some(ActionResult::FailedRecoverable {
                    action_label: describe_pending(&pending).to_owned(),
                    error,
                });
            }
        }
    }

    pub(crate) fn service_settings_family_operation(&mut self, ctx: &egui::Context) {
        let mut deferred_close = None;
        let state = std::mem::replace(
            &mut self.settings_restore_state.family_operation,
            SettingsFamilyOperationState::Idle,
        );
        self.settings_restore_state.family_operation = match state {
            SettingsFamilyOperationState::Idle => SettingsFamilyOperationState::Idle,
            SettingsFamilyOperationState::Running {
                action,
                mut task,
                deferred_close: close_intent,
            } => match task.poll_finished() {
                settings_restore::SettingsFamilyOperationPoll::Running => {
                    SettingsFamilyOperationState::Running {
                        action,
                        task,
                        deferred_close: close_intent,
                    }
                }
                settings_restore::SettingsFamilyOperationPoll::Completed(completed) => {
                    deferred_close = close_intent;
                    let action_label = describe_pending(&action).to_owned();
                    let result = match completed.outcome {
                        Ok(settings_restore::SettingsFamilySuccess::Restore { source, report }) => {
                            ActionResult::RestoreOk { source, report }
                        }
                        Ok(settings_restore::SettingsFamilySuccess::FullReset(report)) => {
                            ActionResult::ResetOk { report }
                        }
                        Err(failure) => failure_to_action_result(failure, action_label),
                    };
                    crate::logger::log(format!(
                        "[settings_restore] action executed: {} -> {} reader_release={:?} mutation={:?}",
                        describe_pending(&action),
                        describe_result(&result),
                        completed.reader_release,
                        completed.mutation,
                    ));
                    if result_kind(&result) != ResultKind::FailedRecoverable {
                        self.idle_prepare.stop();
                    }
                    self.settings_restore_state.result = Some(result);
                    if let (Some(retry), Some(error)) =
                        (completed.remote_retry, completed.remote_resume_error)
                    {
                        SettingsFamilyOperationState::RemoteUnavailable {
                            retry,
                            error,
                            retry_task: None,
                            deferred_close: None,
                        }
                    } else {
                        SettingsFamilyOperationState::Idle
                    }
                }
                settings_restore::SettingsFamilyOperationPoll::WorkerFailed(error) => {
                    self.idle_prepare.stop();
                    deferred_close = close_intent;
                    let action_label = describe_pending(&action).to_owned();
                    self.settings_restore_state.result = Some(ActionResult::FailedTerminal {
                        action_label,
                        error,
                    });
                    SettingsFamilyOperationState::Idle
                }
            },
            SettingsFamilyOperationState::RemoteUnavailable {
                retry,
                mut error,
                retry_task,
                deferred_close: close_intent,
            } => match retry_task {
                Some(mut task) => match task.poll_finished() {
                    UiWorkerPoll::Completed(Ok(())) => {
                        deferred_close = close_intent;
                        SettingsFamilyOperationState::Idle
                    }
                    UiWorkerPoll::Completed(Err(retry_error)) => {
                        deferred_close = close_intent;
                        error = retry_error;
                        SettingsFamilyOperationState::RemoteUnavailable {
                            retry,
                            error,
                            retry_task: None,
                            deferred_close: None,
                        }
                    }
                    UiWorkerPoll::Running => SettingsFamilyOperationState::RemoteUnavailable {
                        retry,
                        error,
                        retry_task: Some(task),
                        deferred_close: close_intent,
                    },
                    UiWorkerPoll::Failed(task_error) => {
                        deferred_close = close_intent;
                        error = task_error;
                        SettingsFamilyOperationState::RemoteUnavailable {
                            retry,
                            error,
                            retry_task: None,
                            deferred_close: None,
                        }
                    }
                },
                None => SettingsFamilyOperationState::RemoteUnavailable {
                    retry,
                    error,
                    retry_task: None,
                    deferred_close: close_intent,
                },
            },
        };
        if let Some(close) = deferred_close {
            match close {
                DeferredRootClose::WindowClose => self.resume_root_lifecycle_close(
                    ctx,
                    crate::app::root_lifecycle::RootCloseIntent::WindowClose,
                ),
                DeferredRootClose::ApplicationQuit => self.resume_root_lifecycle_close(
                    ctx,
                    crate::app::root_lifecycle::RootCloseIntent::ApplicationQuit,
                ),
            }
        }
    }

    fn show_settings_family_running_dialog(&mut self, ctx: &egui::Context) {
        let message = match &self.settings_restore_state.family_operation {
            SettingsFamilyOperationState::Running { .. } => Some("設定ファイルを準備しています…"),
            SettingsFamilyOperationState::RemoteUnavailable {
                retry_task: Some(_),
                ..
            } => Some("リモート設定readerを再接続しています…"),
            _ => None,
        };
        if let Some(message) = message {
            super::show_startup_modal(
                ctx,
                egui::Id::unique("settings_family_operation_modal"),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(message);
                    });
                },
            );
        }
    }

    fn start_remote_favorites_retry(&mut self, ctx: &egui::Context) {
        let SettingsFamilyOperationState::RemoteUnavailable {
            retry,
            error,
            retry_task: None,
            deferred_close: None,
        } = std::mem::replace(
            &mut self.settings_restore_state.family_operation,
            SettingsFamilyOperationState::Idle,
        )
        else {
            return;
        };
        let worker_retry = retry.clone();
        let repaint_ctx = ctx.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("settings-favorites-resume".to_owned())
            .spawn(move || {
                let result = worker_retry.retry();
                let _ = tx.send(result);
                repaint_ctx.request_repaint();
            }) {
            Ok(handle) => {
                self.settings_restore_state.family_operation =
                    SettingsFamilyOperationState::RemoteUnavailable {
                        retry,
                        error,
                        retry_task: Some(UiWorkerTask {
                            receiver: rx,
                            handle: Some(handle),
                        }),
                        deferred_close: None,
                    };
            }
            Err(spawn_error) => {
                self.settings_restore_state.family_operation =
                    SettingsFamilyOperationState::RemoteUnavailable {
                        retry,
                        error: format!(
                            "リモート設定reader再接続 worker を開始できません: {spawn_error}"
                        ),
                        retry_task: None,
                        deferred_close: None,
                    };
            }
        }
    }

    fn show_settings_restore_result_dialog(&mut self, ctx: &egui::Context) {
        if self.settings_restore_state.result.is_none() {
            return;
        }
        if matches!(
            &self.settings_restore_state.family_operation,
            SettingsFamilyOperationState::RemoteUnavailable {
                retry_task: Some(_),
                ..
            }
        ) {
            return;
        }
        let remote_resume_error = match &self.settings_restore_state.family_operation {
            SettingsFamilyOperationState::RemoteUnavailable { error, .. } => Some(error.clone()),
            _ => None,
        };

        // self の借用を避けるため、必要情報を先に取り出してから描画する。
        let result_ref = self
            .settings_restore_state
            .result
            .as_ref()
            .expect("just checked is_some");
        let kind = result_kind(result_ref);
        let (title, lines) = build_result_body(result_ref);

        // 2026-05-17 Codex P2 round 2 対応: `egui::Modal` で背景 UI を完全にブロック
        // する。`egui::Window` だとモーダルでないので、ユーザーがダイアログを閉じずに
        // 背景の通常 UI を操作できてしまい、Terminal の「続行不可」分類が画面上は
        // 機能しなかった。Modal なら backdrop が背景クリックを全部吸う + 背景フォーカスを
        // 完全に奪う。
        let response = super::show_startup_modal(
            ctx,
            egui::Id::unique("settings_restore_result_modal"),
            |ui| {
                draw_settings_restore_result_content(
                    ui,
                    title,
                    &lines,
                    kind,
                    remote_resume_error.as_deref(),
                )
            },
        );

        let (mut closing, retry_remote, exit_for_remote) = response.inner;

        // Recoverable のみ backdrop クリック / Esc を「閉じる」として受け付ける。
        // Terminal は backdrop / Esc も無効 (= ボタンクリックでしか抜けられない)。
        if kind == ResultKind::FailedRecoverable
            && remote_resume_error.is_none()
            && response.should_close()
        {
            closing = true;
        }

        if retry_remote {
            self.start_remote_favorites_retry(ctx);
            return;
        }
        if exit_for_remote {
            self.show_settings_restore = false;
            *self.settings_restore_state = SettingsRestoreState::default();
            self.request_application_quit(ctx);
            return;
        }

        if closing {
            self.settings_restore_state.result = None;
            match kind {
                ResultKind::FailedRecoverable => {
                    // 状態は無傷、アプリ続行可。ダイアログを閉じるだけ。
                    self.show_settings_restore = false;
                    *self.settings_restore_state = SettingsRestoreState::default();
                    if self.settings_boot_problem_source.is_some() {
                        self.show_settings_boot_problem_notice = true;
                    }
                }
                ResultKind::Success | ResultKind::FailedTerminal => {
                    // 成功 or Terminal failure: どちらもアプリを終了する。
                    // Terminal failure は handle 落ち + SAVE_SUPPRESSED で続行不可なので
                    // 強制的に終了させて次回起動時にクリーンに再 open させる。
                    // `shutdown_requested` を立てて tray 常駐の close 横取りを通す
                    // ([src/ui_main.rs] の「終了」ボタンと同じ方式)。
                    //
                    // 親ダイアログも閉じる: viewport close は 1-2 frame 遅延するので、
                    // その間に親ウィンドウが flicker するのを防ぐ。
                    self.show_settings_restore = false;
                    *self.settings_restore_state = SettingsRestoreState::default();
                    self.request_application_quit(ctx);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultKind {
    Success,
    FailedRecoverable,
    FailedTerminal,
}

fn result_kind(result: &ActionResult) -> ResultKind {
    match result {
        ActionResult::RestoreOk { .. } | ActionResult::ResetOk { .. } => ResultKind::Success,
        ActionResult::FailedRecoverable { .. } => ResultKind::FailedRecoverable,
        ActionResult::FailedTerminal { .. } => ResultKind::FailedTerminal,
    }
}

fn failure_to_action_result(
    failure: settings_restore::RestoreFailure,
    action_label: String,
) -> ActionResult {
    let error = failure.to_string();
    if failure.is_terminal() {
        ActionResult::FailedTerminal {
            action_label,
            error,
        }
    } else {
        ActionResult::FailedRecoverable {
            action_label,
            error,
        }
    }
}

fn describe_result(result: &ActionResult) -> &'static str {
    match result {
        ActionResult::RestoreOk { .. } => "ok(restore)",
        ActionResult::ResetOk { .. } => "ok(reset)",
        ActionResult::FailedRecoverable { .. } => "failed(recoverable)",
        ActionResult::FailedTerminal { .. } => "failed(terminal)",
    }
}

fn describe_pending(action: &PendingAction) -> String {
    match action {
        PendingAction::Restore(source) => format!("restore({})", source.filename()),
        PendingAction::FullReset => "full_reset".to_string(),
    }
}

fn build_result_body(result: &ActionResult) -> (&'static str, Vec<String>) {
    match result {
        ActionResult::RestoreOk { source, report } => {
            let mut lines = vec![format!(
                "「{}」の内容で設定を復元しました。",
                source.label()
            )];
            push_snapshot_lines(&mut lines, &report.snapshot_paths);
            lines.push(
                "「アプリを終了」を押すとアプリを閉じます。次回起動時に反映されます。".to_string(),
            );
            ("復元が完了しました", lines)
        }
        ActionResult::ResetOk { report } => {
            let mut lines = vec![format!(
                "設定ファイル一式 ({} 個) を削除しました。",
                report.deleted.len()
            )];
            push_snapshot_lines(&mut lines, &report.snapshot_paths);
            lines.push(
                "「アプリを終了」を押すとアプリを閉じます。次回起動時は初期状態になります。"
                    .to_string(),
            );
            ("リセットが完了しました", lines)
        }
        ActionResult::FailedRecoverable {
            action_label,
            error,
        } => {
            let lines = vec![
                format!("{action_label} に失敗しました。"),
                String::new(),
                error.clone(),
                String::new(),
                "設定ファイルは変更されていません。もう一度試すか、別の世代を選んでください。"
                    .to_string(),
            ];
            ("エラー", lines)
        }
        ActionResult::FailedTerminal {
            action_label,
            error,
        } => {
            let lines = vec![
                format!("{action_label} の途中で致命的なエラーが発生しました。"),
                String::new(),
                error.clone(),
                String::new(),
                "設定ファイルが不整合な状態になっている可能性があります。\
                 アプリを終了して再起動してください。"
                    .to_string(),
                "操作前の状態は `before-restore-*` という名前で残してあります。\
                 設定フォルダ内で確認できます。"
                    .to_string(),
            ];
            ("致命的なエラー", lines)
        }
    }
}

fn push_snapshot_lines(lines: &mut Vec<String>, paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    lines.push(String::new());
    lines.push("操作前の状態は以下に退避しました (不要なら手動で削除できます):".to_string());
    for p in paths {
        // ファイル名だけ表示 (フルパスは長くて窓に収まらない)
        if let Some(name) = p.file_name() {
            lines.push(format!("  • {}", name.to_string_lossy()));
        } else {
            lines.push(format!("  • {}", p.display()));
        }
    }
}

// ──────────────────────────────────────────────────────────────────────
// 本体 (一覧 + ボタン)
// ──────────────────────────────────────────────────────────────────────

fn draw_body(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.selectable_value(
            &mut app.settings_restore_state.tab,
            SettingsRestoreTab::Restore,
            "設定の復元",
        );
        if app.settings_boot_problem_source.is_none() {
            ui.selectable_value(
                &mut app.settings_restore_state.tab,
                SettingsRestoreTab::OperationCustomize,
                "操作カスタマイズ",
            );
        }
    });
    ui.separator();
    ui.add_space(6.0);
    match app.settings_restore_state.tab {
        SettingsRestoreTab::Restore => draw_restore_body(app, ui),
        SettingsRestoreTab::OperationCustomize => draw_operation_customize_body(app, ui),
    }
}

fn draw_restore_body(app: &mut App, ui: &mut egui::Ui) {
    draw_restore_intro(ui);

    if app.settings_boot_problem_source.is_none() {
        draw_preferences_transfer_entry(app, ui);
        ui.separator();
        ui.add_space(8.0);
    }

    if let Some(pending) = draw_restore_backup_controls(
        ui,
        &app.settings_restore_state.backups,
        app.settings_boot_problem_source,
    ) {
        app.settings_restore_state.pending = Some(pending);
    }
}

fn draw_preferences_transfer_entry(app: &mut App, ui: &mut egui::Ui) {
    let ready = app.settings_restore_state.operation_task_rx.is_none()
        && !app.settings_restore_state.family_operation.blocks_close()
        && app.settings_restore_state.operation_modal.is_none()
        && app.settings_restore_state.pending.is_none()
        && app.settings_restore_state.result.is_none();
    let disabled_reason = app
        .show_preferences
        .then_some("環境設定を閉じてから行ってください");
    if let Some(action) = render_preferences_transfer_entry(ui, ready, disabled_reason) {
        app.start_preferences_transfer(action);
    }
}

fn render_preferences_transfer_entry(
    ui: &mut egui::Ui,
    ready: bool,
    disabled_reason: Option<&str>,
) -> Option<crate::ui_dialogs::preferences::PreferencesTransferAction> {
    use crate::ui_dialogs::preferences::PreferencesTransferAction;
    let mut action = None;
    let ready = ready && disabled_reason.is_none();
    ui.horizontal_wrapped(|ui| {
        ui.strong("環境設定");
        if ui
            .add_enabled(ready, egui::Button::new("環境設定を書き出し…"))
            .on_disabled_hover_text(disabled_reason.unwrap_or_default())
            .clicked()
        {
            action = Some(PreferencesTransferAction::Export);
        }
        if ui
            .add_enabled(ready, egui::Button::new("環境設定を取り込み…"))
            .on_disabled_hover_text(disabled_reason.unwrap_or_default())
            .clicked()
        {
            action = Some(PreferencesTransferAction::Import);
        }
    });
    action
}

#[doc(hidden)]
pub fn draw_preferences_transfer_entry_snapshot_fixture(ui: &mut egui::Ui) {
    let _ = render_preferences_transfer_entry(ui, true, None);
}

#[doc(hidden)]
pub fn draw_preferences_transfer_disabled_entry_snapshot_fixture(ui: &mut egui::Ui) {
    let _ = render_preferences_transfer_entry(ui, true, Some("環境設定を閉じてから行ってください"));
}

impl App {
    fn poll_operation_share_task(&mut self, ctx: &egui::Context) {
        let received = self
            .settings_restore_state
            .operation_task_rx
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(result) => Some(Ok(result)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
                    "バックグラウンド処理が応答せず終了しました。".to_string(),
                )),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        let Some(received) = received else {
            if self.settings_restore_state.operation_task_rx.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            return;
        };
        self.settings_restore_state.operation_task_rx = None;
        let result = match received {
            Ok(result) => result,
            Err(error) => {
                self.settings_restore_state.operation_message = Some((true, error));
                return;
            }
        };
        match result {
            OperationTaskResult::LoadedRow {
                source,
                action,
                result,
            } => finish_loaded_row_action(self, source, action, result),
            OperationTaskResult::ImportedFile {
                result,
                fallback_label,
            } => match result {
                Ok(parsed) => {
                    let source_label = parsed.bundle.label.clone().unwrap_or(fallback_label);
                    self.settings_restore_state.operation_modal = Some(OperationModal::Import {
                        source_label,
                        bundle: parsed.bundle,
                        warnings: parsed.warnings,
                        ignored_items: parsed.ignored_items,
                    });
                    self.settings_restore_state.operation_message = None;
                }
                Err(error) => {
                    self.settings_restore_state.operation_message =
                        Some((true, format!("ファイルを読み込めませんでした: {error}")));
                }
            },
            OperationTaskResult::LoadedPrevious { source, result } => {
                if let Some(OperationModal::Diff {
                    source: modal_source,
                    previous,
                    ..
                }) = self.settings_restore_state.operation_modal.as_mut()
                    && *modal_source == source
                {
                    *previous = Some(result);
                }
            }
            OperationTaskResult::Exported { result } => match result {
                Ok(message) => {
                    self.settings_restore_state.operation_message = Some((false, message));
                }
                Err(error) => {
                    self.settings_restore_state.operation_message =
                        Some((true, format!("書き出しに失敗しました: {error}")));
                }
            },
            OperationTaskResult::PreparedApply {
                kind,
                bundle,
                result,
            } => match result {
                Ok(path) => {
                    self.apply_operation_customize_bundle(bundle);
                    let backup_name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let message = operation_apply_success_message(&kind, &backup_name);
                    self.settings_restore_state.operation_message = Some((false, message));
                }
                Err(error) => {
                    let message = operation_apply_failure_message(&kind, &error);
                    self.settings_restore_state.operation_message = Some((true, message));
                }
            },
        }
    }

    fn show_operation_share_modal(&mut self, ctx: &egui::Context, was_open: bool) {
        let Some(mut modal) = self.settings_restore_state.operation_modal.take() else {
            return;
        };
        let window = super::modal_backdrop::ModalWindow::new(modal.window_id());
        let backdrop_id = egui::Id::unique("settings_restore_operation_backdrop");
        let accepts_keys = was_open && window.is_top_modal(ctx, backdrop_id);
        let escape_pressed = accepts_keys && self.dialog_escape_pressed(ctx);
        let enter_pressed = accepts_keys
            && matches!(modal, OperationModal::Export { .. })
            && self.dialog_enter_pressed(ctx);
        if escape_pressed {
            Self::consume_dialog_key(ctx, egui::Key::Escape);
        }
        if enter_pressed {
            Self::consume_dialog_key(ctx, egui::Key::Enter);
        }
        window.show_backdrop(ctx, backdrop_id);
        let mut keep_open = true;
        let mut apply_request = None;

        match &mut modal {
            OperationModal::Export {
                source_label,
                bundle,
                label,
            } => {
                let mut window_open = true;
                let mut save = false;
                window
                    .window("操作カスタマイズを書き出す")
                    .drag_area(egui::WindowDrag::Anywhere)
                    .open(&mut window_open)
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.label(format!("書き出し元: {source_label}"));
                        ui.label("共有用の名前 (省略可):");
                        crate::ime_focus::add_singleline(ui, label, None, |edit| {
                            edit.hint_text("例: ブラウザー風")
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("保存...").clicked() || enter_pressed {
                                save = true;
                            }
                            if ui.button("キャンセル").clicked() || escape_pressed {
                                keep_open = false;
                            }
                        });
                    });
                if !window_open {
                    keep_open = false;
                }
                if save {
                    let export_bundle = bundle.clone().with_label(label.clone());
                    if let Some(path) = operation_export_path(ctx) {
                        begin_operation_export(
                            self,
                            ensure_operation_customize_extension(path),
                            export_bundle,
                        );
                        keep_open = false;
                    }
                }
            }
            OperationModal::Diff {
                source_label,
                source,
                bundle,
                current,
                target,
                previous,
            } => {
                let mut window_open = true;
                let modal_size = operation_modal_size(ctx.content_rect().size());
                window
                    .window("操作カスタマイズの差分")
                    .drag_area(egui::WindowDrag::Anywhere)
                    .open(&mut window_open)
                    .collapsible(false)
                    .resizable(false)
                    .fixed_size(modal_size)
                    .show(ctx, |ui| {
                        ui.label(format!("比較する設定: {source_label}"));
                        ui.horizontal(|ui| {
                            ui.label("比較元:");
                            ui.selectable_value(target, DiffCompareTarget::Standard, "標準");
                            ui.add_enabled_ui(!source.is_current(), |ui| {
                                ui.selectable_value(target, DiffCompareTarget::Current, "現在");
                            });
                            ui.selectable_value(target, DiffCompareTarget::Previous, "前世代");
                        });

                        if *target == DiffCompareTarget::Previous && previous.is_none() {
                            if begin_previous_operation_load(self, source.clone()) {
                                *previous = Some(Err("前世代を読み込んでいます...".to_string()));
                            } else {
                                *previous = Some(Err(
                                    "前世代の読み込みを開始できませんでした。".to_string()
                                ));
                            }
                        }

                        let defaults =
                            crate::operation_customize_share::OperationCustomizeBundle::defaults();
                        let comparison = match *target {
                            DiffCompareTarget::Standard => Some(("標準".to_string(), &defaults)),
                            DiffCompareTarget::Current => Some(("現在".to_string(), &*current)),
                            DiffCompareTarget::Previous => match previous.as_ref() {
                                Some(Ok((label, previous_bundle))) => {
                                    Some((label.clone(), previous_bundle))
                                }
                                _ => None,
                            },
                        };
                        ui.add_space(6.0);
                        draw_operation_modal_scroll_body(
                            ui,
                            "operation_customize_diff_scroll",
                            modal_size.y,
                            |ui| {
                                if let Some((before_label, before)) = comparison {
                                    let operation_diff =
                                        crate::operation_customize_share::diff(before, bundle);
                                    ui.label(format!("{before_label} -> {source_label}"));
                                    draw_operation_diff(ui, &operation_diff);
                                } else if let Some(Err(error)) = previous.as_ref() {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(0xc0, 0x40, 0x40),
                                        error,
                                    );
                                }
                            },
                        );
                        ui.add_space(8.0);
                        ui.separator();
                        if ui.button("閉じる").clicked() || escape_pressed {
                            keep_open = false;
                        }
                    });
                if !window_open {
                    keep_open = false;
                }
            }
            OperationModal::Import {
                source_label,
                bundle,
                warnings,
                ignored_items,
            } => {
                let current =
                    crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                        &self.settings,
                    );
                let preview = crate::operation_customize_share::diff(&current, bundle);
                let mut window_open = true;
                let mut apply = false;
                let modal_size = operation_modal_size(ctx.content_rect().size());
                window
                    .window("操作カスタマイズを取り込む")
                    .drag_area(egui::WindowDrag::Anywhere)
                    .open(&mut window_open)
                    .collapsible(false)
                    .resizable(false)
                    .fixed_size(modal_size)
                    .show(ctx, |ui| {
                        ui.label(format!("取り込み元: {source_label}"));
                        ui.label("現在 -> 取り込み後の差分を確認してください。");
                        ui.add_space(6.0);
                        draw_operation_modal_scroll_body(
                            ui,
                            "operation_customize_import_scroll",
                            modal_size.y,
                            |ui| {
                                if *ignored_items > 0 {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(0xc0, 0x70, 0x20),
                                        format!("無視した項目: {ignored_items} 件"),
                                    );
                                }
                                if !warnings.is_empty() {
                                    egui::CollapsingHeader::new(format!(
                                        "読み込み時の注意: {} 件",
                                        warnings.len()
                                    ))
                                    .show(ui, |ui| {
                                        for warning in warnings.iter() {
                                            ui.label(warning);
                                        }
                                    });
                                }
                                draw_operation_diff(ui, &preview);
                            },
                        );
                        ui.add_space(8.0);
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("取り込む").clicked() {
                                apply = true;
                            }
                            if ui.button("キャンセル").clicked() || escape_pressed {
                                keep_open = false;
                            }
                        });
                    });
                if !window_open {
                    keep_open = false;
                }
                if apply {
                    apply_request = Some((
                        OperationApplyKind::Import {
                            source_label: source_label.clone(),
                        },
                        bundle.clone(),
                    ));
                    keep_open = false;
                }
            }
            OperationModal::ResetConfirm => {
                let mut window_open = true;
                let mut reset = false;
                window.window("操作カスタマイズを初期値に戻す").drag_area(egui::WindowDrag::Anywhere)
                    .open(&mut window_open)
                    .collapsible(false)
                    .resizable(false)
                    .default_pos(ctx.content_rect().min + egui::vec2(100.0, 80.0))
                    .show(ctx, |ui| {
                        ui.label(
                            "操作カスタマイズ (キー/リング/メニュー) を初期値に戻します。\nよろしいですか？",
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("初期値に戻す").clicked() {
                                reset = true;
                            }
                            if ui.button("キャンセル").clicked() || escape_pressed {
                                keep_open = false;
                            }
                        });
                    });
                if !window_open {
                    keep_open = false;
                }
                if reset {
                    apply_request = Some((
                        OperationApplyKind::ResetDefaults,
                        crate::operation_customize_share::OperationCustomizeBundle::defaults()
                            .with_label("初期値"),
                    ));
                    keep_open = false;
                }
            }
        }

        if let Some((kind, bundle)) = apply_request {
            begin_operation_apply_backup(self, kind, bundle);
        }

        if keep_open {
            self.settings_restore_state.operation_modal = Some(modal);
        }
    }
}

#[derive(Clone, Copy)]
enum OperationRowAction {
    Diff,
    Export,
    Import,
}

fn operation_export_path(_ctx: &egui::Context) -> Option<PathBuf> {
    // Headless handler tests intercept the native picker, leaving the real
    // request/keyboard route intact.
    #[cfg(test)]
    {
        let id = egui::Id::unique("settings_restore_test_export_picker");
        if _ctx.data(|data| data.get_temp::<usize>(id)).is_some() {
            _ctx.data_mut(|data| {
                let count = data.get_temp::<usize>(id).unwrap();
                data.insert_temp(id, count + 1);
            });
            return None;
        }
    }
    rfd::FileDialog::new()
        .add_filter("mIV operation customize", &["json"])
        .set_file_name("operation-customize.mivkeys.json")
        .save_file()
}

fn draw_operation_customize_body(app: &mut App, ui: &mut egui::Ui) {
    ui.label(
        "キー割り当て、リング/マウス、メニュー構成をまとめて共有・比較できます。\n         操作カスタマイズだけを取り込み、再起動せずに反映します。",
    );
    ui.add_space(8.0);

    let backups = app.settings_restore_state.backups.clone();
    let now = SystemTime::now();
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .max_height(340.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("operation_customize_share_grid")
                .num_columns(5)
                .striped(true)
                .spacing(egui::vec2(10.0, 4.0))
                .show(ui, |ui| {
                    ui.strong("世代");
                    ui.strong("日時");
                    ui.strong("差分");
                    ui.strong("共有");
                    ui.strong("取り込み");
                    ui.end_row();

                    for backup in backups {
                        ui.label(backup.source.label());
                        let when = backup
                            .mtime
                            .map(|time| format_relative_time(time, now))
                            .unwrap_or_else(|| "-".to_string());
                        ui.label(when);
                        if ui.button("差分を見る...").clicked() {
                            begin_operation_row_action(
                                app,
                                backup.source.clone(),
                                OperationRowAction::Diff,
                            );
                        }
                        if ui.button("書き出す...").clicked() {
                            begin_operation_row_action(
                                app,
                                backup.source.clone(),
                                OperationRowAction::Export,
                            );
                        }
                        if backup.source.is_current() {
                            ui.weak("(現在使用中)");
                        } else if ui.button("取り込む...").clicked() {
                            begin_operation_row_action(
                                app,
                                backup.source.clone(),
                                OperationRowAction::Import,
                            );
                        }
                        ui.end_row();
                    }
                });
        });

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if ui.button("ファイルから読み込む...").clicked()
            && app.settings_restore_state.operation_task_rx.is_none()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("mIV operation customize", &["json"])
                .pick_file()
        {
            begin_file_import(app, path);
        }
        ui.weak("取り込みは現在の操作カスタマイズを置き換えます。");
    });

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("キー割り当て、リング/マウス、メニュー構成だけを初期値に戻す場合:");
        if ui
            .add_enabled(
                app.settings_restore_state.operation_task_rx.is_none(),
                egui::Button::new("操作カスタマイズを初期値に戻す..."),
            )
            .clicked()
        {
            app.settings_restore_state.operation_modal = Some(OperationModal::ResetConfirm);
        }
    });

    if let Some((is_error, message)) = &app.settings_restore_state.operation_message {
        ui.add_space(8.0);
        if *is_error {
            ui.colored_label(egui::Color32::from_rgb(0xc0, 0x40, 0x40), message);
        } else {
            ui.label(message);
        }
    }
}

fn begin_operation_row_action(app: &mut App, source: BackupSource, action: OperationRowAction) {
    if app.settings_restore_state.operation_task_rx.is_some() {
        return;
    }
    let source_label = source.label();
    if source.is_current() {
        let result = normalize_operation_bundle(
            crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                &app.settings,
            )
            .with_label(source_label),
        );
        finish_loaded_row_action(app, source, action, result);
        return;
    }

    let data_dir = crate::data_dir::get();
    let worker_source = source.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    match std::thread::Builder::new()
        .name("operation-customize-load".to_string())
        .spawn(move || {
            let result = settings_restore::load_operation_customize(&data_dir, &worker_source)
                .map_err(|error| error.to_string())
                .and_then(|bundle| {
                    normalize_operation_bundle(bundle.with_label(worker_source.label()))
                });
            let _ = tx.send(OperationTaskResult::LoadedRow {
                source: worker_source,
                action,
                result,
            });
        }) {
        Ok(_) => {
            app.settings_restore_state.operation_task_rx = Some(rx);
            app.settings_restore_state.operation_message =
                Some((false, "世代を読み込んでいます...".to_string()));
        }
        Err(error) => {
            app.settings_restore_state.operation_message =
                Some((true, format!("読み込み処理を開始できませんでした: {error}")));
        }
    }
}

fn finish_loaded_row_action(
    app: &mut App,
    source: BackupSource,
    action: OperationRowAction,
    result: Result<crate::operation_customize_share::ParsedImport, String>,
) {
    match result {
        Ok(parsed) => {
            let source_label = source.label();
            let bundle = parsed.bundle;
            let current = crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                &app.settings,
            );
            app.settings_restore_state.operation_modal = Some(match action {
                OperationRowAction::Diff => OperationModal::Diff {
                    source_label,
                    source,
                    bundle,
                    current,
                    target: DiffCompareTarget::Standard,
                    previous: None,
                },
                OperationRowAction::Export => OperationModal::Export {
                    source_label,
                    bundle,
                    label: String::new(),
                },
                OperationRowAction::Import => OperationModal::Import {
                    source_label,
                    bundle,
                    warnings: parsed.warnings,
                    ignored_items: parsed.ignored_items,
                },
            });
            app.settings_restore_state.operation_message = None;
        }
        Err(error) => {
            app.settings_restore_state.operation_message =
                Some((true, format!("世代を読み込めませんでした: {error}")));
        }
    }
}

fn begin_file_import(app: &mut App, path: PathBuf) {
    if app.settings_restore_state.operation_task_rx.is_some() {
        return;
    }
    let fallback_label = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ファイル".to_string());
    let (tx, rx) = std::sync::mpsc::channel();
    match std::thread::Builder::new()
        .name("operation-customize-file-import".to_string())
        .spawn(move || {
            let result = std::fs::read_to_string(&path)
                .map_err(|error| error.to_string())
                .and_then(|json| {
                    crate::operation_customize_share::parse_json(&json)
                        .map_err(|error| error.to_string())
                });
            let _ = tx.send(OperationTaskResult::ImportedFile {
                result,
                fallback_label,
            });
        }) {
        Ok(_) => {
            app.settings_restore_state.operation_task_rx = Some(rx);
            app.settings_restore_state.operation_message =
                Some((false, "ファイルを読み込んでいます...".to_string()));
        }
        Err(error) => {
            app.settings_restore_state.operation_message =
                Some((true, format!("読み込み処理を開始できませんでした: {error}")));
        }
    }
}

fn begin_operation_export(
    app: &mut App,
    path: PathBuf,
    bundle: crate::operation_customize_share::OperationCustomizeBundle,
) {
    if app.settings_restore_state.operation_task_rx.is_some() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    match std::thread::Builder::new()
        .name("operation-customize-export".to_string())
        .spawn(move || {
            let result = crate::operation_customize_share::to_json(&bundle)
                .map_err(|error| error.to_string())
                .and_then(|json| std::fs::write(&path, json).map_err(|error| error.to_string()))
                .map(|()| {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    format!("{name} に書き出しました。")
                });
            let _ = tx.send(OperationTaskResult::Exported { result });
        }) {
        Ok(_) => {
            app.settings_restore_state.operation_task_rx = Some(rx);
            app.settings_restore_state.operation_message =
                Some((false, "ファイルへ書き出しています...".to_string()));
        }
        Err(error) => {
            app.settings_restore_state.operation_message =
                Some((true, format!("書き出し処理を開始できませんでした: {error}")));
        }
    }
}

fn begin_operation_apply_backup(
    app: &mut App,
    kind: OperationApplyKind,
    bundle: crate::operation_customize_share::OperationCustomizeBundle,
) {
    if app.settings_restore_state.operation_task_rx.is_some() {
        return;
    }
    let backup_label = match &kind {
        OperationApplyKind::Import { .. } => "取り込み前",
        OperationApplyKind::ResetDefaults => "初期値へ戻す前",
    };
    let current =
        crate::operation_customize_share::OperationCustomizeBundle::from_settings(&app.settings)
            .with_label(backup_label);
    let data_dir = crate::data_dir::get();
    let worker_bundle = bundle.clone();
    let worker_kind = kind.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    match std::thread::Builder::new()
        .name("operation-customize-backup".to_string())
        .spawn(move || {
            let result =
                settings_restore::backup_operation_customize_before_import(&data_dir, &current)
                    .map_err(|error| error.to_string());
            let _ = tx.send(OperationTaskResult::PreparedApply {
                kind: worker_kind,
                bundle: worker_bundle,
                result,
            });
        }) {
        Ok(_) => {
            app.settings_restore_state.operation_task_rx = Some(rx);
            let message = match &kind {
                OperationApplyKind::Import { .. } => "取り込み前の設定を退避しています...",
                OperationApplyKind::ResetDefaults => "初期値へ戻す前の設定を退避しています...",
            };
            app.settings_restore_state.operation_message = Some((false, message.to_string()));
        }
        Err(error) => {
            let action = match &kind {
                OperationApplyKind::Import { .. } => "取り込み",
                OperationApplyKind::ResetDefaults => "リセット",
            };
            app.settings_restore_state.operation_message = Some((
                true,
                format!("自動退避処理を開始できなかったため、{action}を中止しました: {error}"),
            ));
        }
    }
}

pub(crate) fn normalize_operation_bundle(
    bundle: crate::operation_customize_share::OperationCustomizeBundle,
) -> Result<crate::operation_customize_share::ParsedImport, String> {
    crate::operation_customize_share::to_json(&bundle)
        .map_err(|error| error.to_string())
        .and_then(|json| {
            crate::operation_customize_share::parse_json(&json).map_err(|error| error.to_string())
        })
}

fn begin_previous_operation_load(app: &mut App, source: BackupSource) -> bool {
    if app.settings_restore_state.operation_task_rx.is_some() {
        return false;
    }
    let backups = app.settings_restore_state.backups.clone();
    let worker_source = source.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("operation-customize-previous".to_string())
        .spawn(move || {
            let result = load_previous_operation_bundle(&backups, &worker_source);
            let _ = tx.send(OperationTaskResult::LoadedPrevious {
                source: worker_source,
                result,
            });
        });
    if spawned.is_err() {
        return false;
    }
    app.settings_restore_state.operation_task_rx = Some(rx);
    true
}

fn load_previous_operation_bundle(
    backups: &[BackupSummary],
    source: &BackupSource,
) -> Result<
    (
        String,
        crate::operation_customize_share::OperationCustomizeBundle,
    ),
    String,
> {
    let previous = match source {
        BackupSource::Current => BackupSource::Bak(1),
        BackupSource::Bak(number) if *number < 10 => BackupSource::Bak(number + 1),
        BackupSource::Bak(_) => return Err("前世代はありません。".to_string()),
        BackupSource::PreUpgrade(_) => return Err("前世代はありません。".to_string()),
    };
    if !backups.iter().any(|backup| backup.source == previous) {
        return Err("前世代はありません。".to_string());
    }
    let label = previous.label();
    settings_restore::load_operation_customize(&crate::data_dir::get(), &previous)
        .map_err(|error| format!("前世代を読み込めませんでした: {error}"))
        .and_then(normalize_operation_bundle)
        .map(|parsed| (label, parsed.bundle))
}

fn draw_operation_modal_scroll_body(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    modal_height: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let body_height = operation_modal_body_height(modal_height);
    let body_size = egui::vec2(ui.available_width(), body_height);
    ui.allocate_ui_with_layout(body_size, egui::Layout::top_down(egui::Align::Min), |ui| {
        egui::ScrollArea::both()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .id_salt(id_salt)
            .auto_shrink([false, false])
            .max_height(body_height)
            .show(ui, add_contents);
    });
}

fn operation_modal_body_height(modal_height: f32) -> f32 {
    (modal_height - OPERATION_MODAL_HEADER_RESERVE - OPERATION_MODAL_FOOTER_RESERVE).max(80.0)
}

fn operation_modal_size(viewport_size: egui::Vec2) -> egui::Vec2 {
    let available = viewport_size - OPERATION_MODAL_VIEWPORT_MARGIN;
    egui::vec2(
        available
            .x
            .clamp(OPERATION_MODAL_MIN_SIZE.x, OPERATION_MODAL_SIZE.x),
        available
            .y
            .clamp(OPERATION_MODAL_MIN_SIZE.y, OPERATION_MODAL_SIZE.y),
    )
}

fn draw_operation_diff(
    ui: &mut egui::Ui,
    operation_diff: &crate::operation_customize_share::OperationDiff,
) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(format!(
            "キー割り当て: {} 件",
            operation_diff.key_changes.len()
        ));
        ui.separator();
        ui.label(format!(
            "リング/マウス: {}",
            if operation_diff.ring_change_count == 0 {
                "変更なし".to_string()
            } else {
                format!("変更 {} 件", operation_diff.ring_change_count)
            }
        ));
        ui.separator();
        ui.label(format!(
            "メニュー構成: {}",
            if operation_diff.menu_change_count == 0 {
                "変更なし".to_string()
            } else {
                format!("変更 {} 件", operation_diff.menu_change_count)
            }
        ));
    });
    if operation_diff.is_empty() {
        ui.weak("差分はありません。");
        return;
    }

    egui::Grid::new("operation_customize_diff_grid")
        .num_columns(3)
        .striped(true)
        .spacing(egui::vec2(12.0, 4.0))
        .show(ui, |ui| {
            ui.strong("コマンド");
            ui.strong("変更前");
            ui.strong("変更後");
            ui.end_row();
            for change in &operation_diff.key_changes {
                ui.label(format!(
                    "{} / {}",
                    change.action.context().description(),
                    change.action.description()
                ));
                ui.label(format_chords(&change.before));
                ui.label(format_chords(&change.after));
                ui.end_row();
            }
            if let Some((before, after)) = operation_diff.fullscreen_primary_click_change {
                ui.label("閲覧中の左クリック");
                ui.label(primary_click_diff_label(before));
                ui.label(primary_click_diff_label(after));
                ui.end_row();
            }
            if let Some((before, after)) = operation_diff.gamepad_enabled_change {
                ui.label("ゲームパッドの操作を受け付ける");
                ui.label(if before { "オン" } else { "オフ" });
                ui.label(if after { "オン" } else { "オフ" });
                ui.end_row();
            }
        });
}

fn primary_click_diff_label(mode: crate::settings::FullscreenPrimaryClickMode) -> &'static str {
    match mode {
        crate::settings::FullscreenPrimaryClickMode::PageTurn => "クリックでページを送る",
        crate::settings::FullscreenPrimaryClickMode::DoubleClickClose => {
            "クリックでは送らず、ダブルクリックで閉じる"
        }
    }
}

fn format_chords(chords: &[String]) -> String {
    if chords.is_empty() {
        "(なし)".to_string()
    } else {
        chords.join(" / ")
    }
}

fn ensure_operation_customize_extension(path: PathBuf) -> PathBuf {
    if path
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".mivkeys.json")
    {
        path
    } else {
        let mut filename = path.into_os_string();
        filename.push(".mivkeys.json");
        PathBuf::from(filename)
    }
}

fn first_partial_error(backups: &[BackupSummary]) -> Option<String> {
    backups
        .iter()
        .find_map(|b| b.partial_error.clone().map(|e| (b.source.label(), e)))
        .map(|(label, e)| format!("{label}: {e}"))
}

fn format_relative_time(mtime: SystemTime, now: SystemTime) -> String {
    let Ok(dur) = now.duration_since(mtime) else {
        return "未来".to_string();
    };
    let secs = dur.as_secs();
    if secs < 60 {
        "たった今".to_string()
    } else if secs < 3600 {
        format!("{} 分前", secs / 60)
    } else if secs < 86_400 {
        format!("{} 時間前", secs / 3600)
    } else if secs < 86_400 * 7 {
        format!("{} 日前", secs / 86_400)
    } else if secs < 86_400 * 30 {
        format!("{} 週間前", secs / (86_400 * 7))
    } else {
        format!("{} か月前", secs / (86_400 * 30))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeyBindingOverride;

    #[test]
    fn operation_screen_processing_rejects_open_once_and_reopens_after_apply_or_close() {
        const MESSAGE: &str = "操作の設定を処理しています。終わってから開いてください";
        for complete in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::ime_focus::install_ime_input_policy(&ctx);
            let mut imported =
                crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                    &app.settings,
                );
            imported.gamepad_enabled = !app.settings.gamepad_enabled;
            let original = app.settings.gamepad_enabled;
            let (send, receive) = std::sync::mpsc::channel();
            app.settings_restore_state.operation_task_rx = Some(receive);
            app.show_settings_restore = true;
            app.show_operation_customize = true;
            assert!(app.operation_customize_state.is_none());
            let frame = |app: &mut App, events: Vec<egui::Event>| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1400.0, 900.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        app.update_ime_state(ui.ctx());
                        app.show_operation_customize_dialog(ui.ctx());
                        app.show_settings_restore_dialog(ui.ctx());
                    },
                );
                output.textures_delta.clear();
            };
            frame(&mut app, vec![]);
            assert!(!app.show_operation_customize);
            assert!(app.operation_customize_state.is_none());
            assert!(app.settings_restore_state.operation_task_running());
            for _ in 0..3 {
                frame(&mut app, vec![]);
            }
            let warnings: Vec<_> = app
                .feedback_toasts_for_test
                .iter()
                .filter(|(text, _)| text == MESSAGE)
                .collect();
            assert_eq!(warnings.len(), 1);
            assert_eq!(warnings[0].1, crate::feedback::FeedbackKind::Warning);
            let prepared = OperationTaskResult::PreparedApply {
                kind: OperationApplyKind::Import {
                    source_label: "prepared fixture".into(),
                },
                bundle: imported.clone(),
                result: Ok(app.tmp.path().join("prepared-operation-backup.db")),
            };
            if complete {
                assert!(send.send(prepared).is_ok());
                frame(&mut app, vec![]);
                assert!(!app.settings_restore_state.operation_task_running());
                assert_eq!(app.settings.gamepad_enabled, imported.gamepad_enabled);
                assert!(app.operation_customize_state.is_none());
                assert!(!app.show_operation_customize);
            } else {
                frame(
                    &mut app,
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: Some(egui::Key::Escape),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                assert!(!app.show_settings_restore);
                assert!(!app.settings_restore_state.operation_task_running());
                assert!(send.send(prepared).is_err());
                assert_eq!(app.settings.gamepad_enabled, original);
                frame(
                    &mut app,
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: Some(egui::Key::Escape),
                        pressed: false,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            app.show_operation_customize = true;
            frame(&mut app, vec![]);
            assert!(app.show_operation_customize);
            let draft = app.operation_customize_state.as_ref().unwrap();
            assert_eq!(
                draft.settings.gamepad_enabled,
                if complete {
                    imported.gamepad_enabled
                } else {
                    original
                }
            );
            assert_eq!(
                app.feedback_toasts_for_test
                    .iter()
                    .filter(|(text, _)| text == MESSAGE)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn agent_operations_closed_restore_drops_import_worker_receiver_before_ai_commit() {
        use mimageviewer_agent_ipc::{AgentLevel, OperationEdits};
        let mut app = crate::app::setup_app_for_test();
        app.initialized = true;
        app.indexer_init = crate::app::IndexerInit::Unavailable;
        app.settings.agent_level = AgentLevel::ReadOnly;
        app.settings.agent_allow_settings = true;
        let ctx = egui::Context::default();
        app.install_agent_changes(crate::agent_ipc::changes::ChangeController::new(), &ctx);
        let old_bundle = crate::operation_customize_share::OperationCustomizeBundle::from_settings(
            &app.settings,
        );
        let (send, receive) = std::sync::mpsc::channel();
        app.settings_restore_state.operation_task_rx = Some(receive);
        app.show_settings_restore = true;
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = crate::test_ui::headless_paint_output(ctx.run_pass(raw, |ctx| {
            app.update_ime_state(ctx);
            app.show_settings_restore_dialog(ctx);
        }));
        assert!(!app.show_settings_restore);
        assert!(app.settings_restore_state.operation_task_rx.is_none());
        let edits: OperationEdits =
            serde_json::from_value(serde_json::json!({"keys":{"FsCopyImage":["F13"]}})).unwrap();
        app.agent_set_operations(&edits, "after-close").unwrap();
        let expected = app.settings.keymap.clone();
        assert!(
            send.send(OperationTaskResult::PreparedApply {
                kind: OperationApplyKind::Import {
                    source_label: "closed".into()
                },
                bundle: old_bundle,
                result: Ok("unused-backup.db".into()),
            })
            .is_err()
        );
        app.show_settings_restore = true;
        let _ =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.show_settings_restore_dialog(ctx)
            }));
        assert_eq!(app.settings.keymap, expected);
        assert_eq!(crate::settings::Settings::load().keymap, expected);
    }

    #[test]
    fn settings_family_close_policy_preserves_tray_hide_and_latches_process_exit() {
        assert_eq!(
            settings_family_deferred_root_close(false, true),
            None,
            "plain close remains owned by the existing tray-hide path"
        );
        assert_eq!(
            settings_family_deferred_root_close(false, false),
            Some(DeferredRootClose::WindowClose)
        );
        assert_eq!(
            settings_family_deferred_root_close(true, true),
            Some(DeferredRootClose::ApplicationQuit),
            "explicit/tray quit takes precedence over tray hide"
        );
        assert_eq!(
            DeferredRootClose::WindowClose.merge(DeferredRootClose::ApplicationQuit),
            DeferredRootClose::ApplicationQuit,
            "a later explicit quit upgrades an already deferred plain close"
        );
    }

    #[test]
    fn egui037_continuation_root_lifecycle_hidden_explicit_quit_keeps_the_wake_until_the_exact_task_reissues_close()
     {
        let mut app = crate::app::setup_app_for_test();
        app.settings.minimize_to_tray_on_close = false;
        app.window_visible = false;
        app.shutdown_requested
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let task = settings_restore::SettingsFamilyOperationTask::waiting_for_release_for_test(
            release_rx,
            std::sync::Arc::clone(&worker_finished),
        );
        app.settings_restore_state.family_operation = SettingsFamilyOperationState::Running {
            action: PendingAction::Restore(BackupSource::Bak(1)),
            task,
            deferred_close: None,
        };
        let finish_save = app.sent_composition_save_for_lifecycle_test();
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);

        let blocked = crate::test_ui::headless_paint_output(
            ctx.run_pass(raw, |ctx| app.service_root_lifecycle(ctx)),
        );
        assert!(
            blocked
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|viewport| viewport
                    .commands
                    .contains(&egui::ViewportCommand::CancelClose))
        );
        assert!(matches!(
            app.settings_restore_state.family_operation,
            SettingsFamilyOperationState::Running {
                deferred_close: Some(DeferredRootClose::ApplicationQuit),
                ..
            }
        ));
        assert!(app.tray_resident_media_updates_needed());
        let app_source = include_str!("../app.rs");
        let app_trait = app_source
            .split_once("impl eframe::App for App {")
            .expect("eframe application callbacks")
            .1;
        let (logic_source, ui_source) = app_trait
            .split_once("fn logic(&mut self, ctx: &egui::Context")
            .expect("eframe logic callback")
            .1
            .split_once("fn ui(&mut self, ui: &mut egui::Ui")
            .expect("eframe UI callback");
        let ui_source = ui_source.split_once("fn on_exit(").unwrap().0;
        assert!(logic_source.contains("self.service_app_logic(ctx, frame)"));
        assert!(ui_source.contains("self.update_frame(ui, frame)"));
        assert!(!ui_source.contains("accept_root_lifecycle_before_frame("));
        let logic_service = include_str!("../app/logic_service.rs");
        let close_latch = logic_service
            .find("self.accept_root_lifecycle_before_frame(ctx)")
            .expect("logic close latch");
        let tray_checkpoint = logic_service
            .find("self.service_root_lifecycle_tray_checkpoint(ctx, lifecycle)")
            .expect("logic tray checkpoint");
        let tray_wake = logic_service
            .find("self.sync_tray_resident_media_wake()")
            .expect("logic tray wake publication");
        assert!(
            close_latch < tray_checkpoint && tray_checkpoint < tray_wake,
            "the hidden-root close latch and tray checkpoint must precede logic's wake publication"
        );
        let integration =
            include_str!("../../vendor/eframe/src/native/epi_integration.rs").replace("\r\n", "\n");
        let full_update = integration
            .split_once("pub fn update(\n")
            .expect("native full update")
            .1
            .split_once("pub fn update_logic_only(")
            .unwrap()
            .0;
        assert!(
            full_update
                .find("app.logic(ui.ctx(), &mut self.frame)")
                .unwrap()
                < full_update.find("app.ui(ui, &mut self.frame)").unwrap(),
            "the full pass must service the close latch before the display callback"
        );

        finish_save(Ok(()));
        let still_blocked =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.service_root_lifecycle(ctx)
            }));
        assert!(!app.composition_editor_writes_pending());
        assert!(
            still_blocked.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
        assert!(
            !still_blocked.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Close),
            "a save receipt cannot bypass the settings worker's barrier"
        );

        release_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let output = crate::test_ui::headless_paint_output(
                ctx.run_pass(egui::RawInput::default(), |ctx| {
                    app.service_root_lifecycle(ctx)
                }),
            );
            if output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|viewport| viewport.commands.contains(&egui::ViewportCommand::Close))
            {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();

            output.drop_without_applying_deltas();
        }
        assert!(matches!(
            app.settings_restore_state.family_operation,
            SettingsFamilyOperationState::Idle
        ));
        assert!(worker_finished.load(std::sync::atomic::Ordering::Acquire));
        assert!(!app.tray_resident_media_updates_needed());
        let again =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.service_root_lifecycle(ctx)
            }));
        assert!(
            !again
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Close))
        );

        again.drop_without_applying_deltas();

        blocked.drop_without_applying_deltas();

        still_blocked.drop_without_applying_deltas();
    }

    #[test]
    fn exit_fence_joins_the_mutation_worker_before_settings_persistence() {
        let mut app = crate::app::setup_app_for_test();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let task = settings_restore::SettingsFamilyOperationTask::waiting_for_release_for_test(
            release_rx,
            std::sync::Arc::clone(&worker_finished),
        );
        app.settings_restore_state.family_operation = SettingsFamilyOperationState::Running {
            action: PendingAction::Restore(BackupSource::Bak(1)),
            task,
            deferred_close: None,
        };
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            release_tx.send(()).unwrap();
        });

        app.resolve_settings_family_operation_for_exit();

        release.join().unwrap();
        assert!(worker_finished.load(std::sync::atomic::Ordering::Acquire));
        assert!(matches!(
            app.settings_restore_state.family_operation,
            SettingsFamilyOperationState::Idle
        ));
        let app_source = include_str!("../app.rs");
        let on_exit = app_source
            .find("fn on_exit(&mut self")
            .expect("eframe on_exit owner");
        let exit_source = &app_source[on_exit..];
        assert!(
            exit_source
                .find("self.resolve_settings_family_operation_for_exit()")
                .expect("settings-family exit fence")
                < exit_source
                    .find("self.on_exit_inner()")
                    .expect("settings persistence boundary")
        );
    }

    #[test]
    fn operation_file_import_unknown_primary_click_mode_shows_error() {
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        let before = crate::operation_customize_share::OperationCustomizeBundle::from_settings(
            &app.settings,
        );
        let mut json = serde_json::to_value(&before).unwrap();
        json["fullscreen_primary_click"] = serde_json::json!("future_click_mode");
        let path = app.tmp.path().join("unknown-primary-click.mivkeys.json");
        std::fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();
        app.show_settings_restore = true;
        app.settings_restore_state.tab = SettingsRestoreTab::OperationCustomize;
        begin_file_import(&mut app, path);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1200.0, 950.0))
            .build_ui_state(
                |root_ui, app| app.show_settings_restore_dialog(root_ui.ctx()),
                app,
            );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while harness
            .state()
            .settings_restore_state
            .operation_task_rx
            .is_some()
        {
            harness.run_steps(2);
            assert!(
                std::time::Instant::now() < deadline,
                "file import did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        harness.run();
        let (is_error, message) = harness
            .state()
            .settings_restore_state
            .operation_message
            .as_ref()
            .unwrap();
        assert!(*is_error);
        assert!(message.contains("ファイルを読み込めませんでした"));
        assert!(message.contains("future_click_mode"));
        assert!(harness.query_by_label(message).is_some());
        assert!(
            harness
                .state()
                .settings_restore_state
                .operation_modal
                .is_none()
        );
        assert!(before.settings_eq(
            &crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                &harness.state().settings,
            )
        ));
    }

    #[test]
    fn operation_modal_size_is_clamped_to_the_viewport() {
        assert_eq!(
            operation_modal_size(egui::vec2(1_200.0, 900.0)),
            OPERATION_MODAL_SIZE
        );
        assert_eq!(
            operation_modal_size(egui::vec2(640.0, 580.0)),
            egui::vec2(608.0, 540.0)
        );
        assert_eq!(
            operation_modal_size(egui::vec2(500.0, 400.0)),
            OPERATION_MODAL_MIN_SIZE
        );
    }

    #[test]
    fn operation_modal_body_height_is_derived_only_from_the_fixed_modal_height() {
        assert_eq!(operation_modal_body_height(OPERATION_MODAL_SIZE.y), 440.0);
        assert_eq!(
            operation_modal_body_height(OPERATION_MODAL_MIN_SIZE.y),
            320.0
        );
    }

    #[test]
    fn operation_primary_click_change_is_visible_in_import_and_generation_previews() {
        use crate::operation_customize_share::OperationCustomizeBundle;

        let current = OperationCustomizeBundle::defaults();
        let mut imported = current.clone();
        imported.fullscreen_primary_click =
            crate::settings::FullscreenPrimaryClickMode::DoubleClickClose;
        assert_operation_setting_diff_previews(
            &current,
            &imported,
            "閲覧中の左クリック",
            "クリックでページを送る",
            "クリックでは送らず、ダブルクリックで閉じる",
        );
    }

    #[test]
    fn operation_older_bundle_primary_click_reset_is_visible_in_previews() {
        use crate::operation_customize_share::{OperationCustomizeBundle, parse_json};

        let mut current = OperationCustomizeBundle::defaults();
        current.fullscreen_primary_click =
            crate::settings::FullscreenPrimaryClickMode::DoubleClickClose;
        let imported =
            parse_json(r#"{"format":"mimageviewer.operation-customize","format_version":1}"#)
                .unwrap();
        assert_operation_setting_diff_previews(
            &current,
            &imported.bundle,
            "閲覧中の左クリック",
            "クリックでは送らず、ダブルクリックで閉じる",
            "クリックでページを送る",
        );
    }

    #[test]
    fn operation_gamepad_change_is_visible_in_import_and_generation_previews() {
        use crate::operation_customize_share::OperationCustomizeBundle;

        let current = OperationCustomizeBundle::defaults();
        let mut imported = current.clone();
        imported.gamepad_enabled = false;
        assert_operation_setting_diff_previews(
            &current,
            &imported,
            "ゲームパッドの操作を受け付ける",
            "オン",
            "オフ",
        );
    }

    fn assert_operation_setting_diff_previews(
        current: &crate::operation_customize_share::OperationCustomizeBundle,
        imported: &crate::operation_customize_share::OperationCustomizeBundle,
        label: &str,
        before: &str,
        after: &str,
    ) {
        use egui_kittest::kittest::Queryable;

        for target in [
            None,
            Some(DiffCompareTarget::Current),
            Some(DiffCompareTarget::Previous),
        ] {
            let mut app = crate::app::setup_app_for_test();
            current.apply_to(&mut app.settings);
            app.settings_restore_state.operation_modal = Some(match target {
                None => OperationModal::Import {
                    source_label: "取り込むファイル".into(),
                    bundle: imported.clone(),
                    warnings: vec![],
                    ignored_items: 0,
                },
                Some(target) => OperationModal::Diff {
                    source_label: "世代 1".into(),
                    source: BackupSource::Bak(1),
                    bundle: imported.clone(),
                    current: current.clone(),
                    target,
                    previous: Some(Ok(("世代 2".into(), current.clone()))),
                },
            });
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1200.0, 950.0))
                .build_ui_state(
                    |root_ui, app| app.show_operation_share_modal(root_ui.ctx(), true),
                    app,
                );
            harness.run();
            assert!(
                harness.query_by_label(label).is_some(),
                "{target:?}: {label}"
            );
            assert!(
                harness.query_by_label(before).is_some(),
                "{target:?}: {before}"
            );
            assert!(
                harness.query_by_label(after).is_some(),
                "{target:?}: {after}"
            );
            assert!(
                harness.query_by_label("差分はありません。").is_none(),
                "{target:?}"
            );
            assert!(
                harness
                    .query_by_label("クリックでページを送る (既定)")
                    .is_none()
            );
        }
    }

    #[test]
    fn operation_customize_diff_preview_snapshot() {
        let defaults = crate::operation_customize_share::OperationCustomizeBundle::defaults();
        let mut imported = defaults.clone();
        imported.keymap.overrides = vec![
            KeyBindingOverride {
                action: "GridPin".to_string(),
                chords: vec!["Ctrl+P".to_string()],
            },
            KeyBindingOverride {
                action: "FsSlideshow".to_string(),
                chords: Vec::new(),
            },
        ];
        imported.ring_shortcuts.mouse_ring_help_visible = false;
        imported.menu_layout.hidden_commands = vec!["SettingsOperationCustomize".to_string()];
        let operation_diff = crate::operation_customize_share::diff(&defaults, &imported);

        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            })
            .with_size(egui::vec2(760.0, 420.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::ui_fonts::configure_fonts(ctx);
                    if !fonts_ready {
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.heading("操作カスタマイズの差分");
                        ui.horizontal(|ui| {
                            let _ = ui.selectable_label(false, "標準");
                            let _ = ui.selectable_label(true, "現在");
                            let _ = ui.selectable_label(false, "前世代");
                        });
                        ui.separator();
                        draw_operation_diff(ui, &operation_diff);
                    });
                });
            });
        harness.run();
        harness.snapshot("settings_restore_operation_diff_preview");
    }
}

pub(super) fn draw_restore_result_snapshot_fixture(ctx: &egui::Context, fixture: &str) {
    let lines = vec![
        "設定の復元に失敗しました。".to_owned(),
        "読み込みエラーの詳細。".repeat(240),
    ];
    super::show_startup_modal(
        ctx,
        egui::Id::unique("settings_restore_result_modal"),
        |ui| {
            let kind = match fixture {
                "restore_success" => ResultKind::Success,
                "restore_recoverable" | "restore_remote" => ResultKind::FailedRecoverable,
                _ => ResultKind::FailedTerminal,
            };
            let remote_error = "リモート再接続エラーの詳細。".repeat(120);
            let success_lines = vec![
                "設定の復元が完了しました。".to_owned(),
                "退避ファイル: 設定バックアップ。".repeat(100),
            ];
            draw_settings_restore_result_content(
                ui,
                if kind == ResultKind::Success {
                    "復元完了"
                } else {
                    "エラー"
                },
                if kind == ResultKind::Success {
                    &success_lines
                } else {
                    &lines
                },
                kind,
                (fixture == "restore_remote").then_some(remote_error.as_str()),
            )
        },
    );
}

pub(super) fn draw_restore_list_snapshot_fixture(ctx: &egui::Context) {
    let backups = restore_backup_snapshot_fixture();
    egui::Window::new("設定の復元")
        .drag_area(egui::WindowDrag::Anywhere)
        .open(&mut true)
        .resizable(true)
        .collapsible(false)
        .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
        .default_width(860.0)
        .default_height((ctx.content_rect().height() - 80.0).max(1.0))
        .show(ctx, |ui| {
            let mut tab = SettingsRestoreTab::Restore;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut tab, SettingsRestoreTab::Restore, "設定の復元");
            });
            ui.separator();
            ui.add_space(6.0);
            draw_restore_intro(ui);
            draw_restore_backup_controls(
                ui,
                &backups,
                Some(crate::settings_db::BootSource::FailedFallbackDefault),
            );
        });
}

fn draw_settings_restore_result_content(
    ui: &mut egui::Ui,
    title: &str,
    lines: &[String],
    kind: ResultKind,
    remote_resume_error: Option<&str>,
) -> (bool, bool, bool) {
    let mut closing = false;
    let mut retry_remote = false;
    let mut exit_for_remote = false;
    ui.set_width(560.0_f32.min((ui.ctx().content_rect().width() - 48.0).max(1.0)));
    ui.heading(title);
    ui.add_space(8.0);
    let labels: &[&str] = if remote_resume_error.is_some() {
        &["リモート設定readerを再接続", "アプリを終了"]
    } else {
        match kind {
            ResultKind::Success => &["アプリを終了"],
            ResultKind::FailedRecoverable => &["閉じる"],
            ResultKind::FailedTerminal => &["アプリを終了して再起動を促す"],
        }
    };
    let footer = super::startup_dialog_footer_height(ui, labels, 18.0);
    super::startup_dialog_scroll_body(ui, "settings_restore_result_body", footer, |ui| {
        for line in lines {
            if kind != ResultKind::Success {
                ui.colored_label(egui::Color32::from_rgb(0xc0, 0x40, 0x40), line);
            } else {
                ui.label(line);
            }
        }
        if let Some(error) = remote_resume_error {
            ui.add_space(6.0);
            ui.colored_label(
                egui::Color32::from_rgb(0xc0, 0x40, 0x40),
                format!("リモートのお気に入り検索用readerを再接続できませんでした: {error}"),
            );
            ui.label("通常の設定アクセスは再開済みです。再試行するか、アプリを終了してください。");
        }
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if remote_resume_error.is_some() {
            if ui.button("リモート設定readerを再接続").clicked() {
                retry_remote = true;
            }
            if ui.button("アプリを終了").clicked() {
                exit_for_remote = true;
            }
        } else {
            let button_label = match kind {
                ResultKind::Success => "アプリを終了",
                ResultKind::FailedRecoverable => "閉じる",
                ResultKind::FailedTerminal => "アプリを終了して再起動を促す",
            };
            if ui.button(button_label).clicked() {
                closing = true;
            }
        }
    });
    (closing, retry_remote, exit_for_remote)
}

fn draw_restore_backup_controls(
    ui: &mut egui::Ui,
    backups: &[BackupSummary],
    boot_source: Option<crate::settings_db::BootSource>,
) -> Option<PendingAction> {
    let mut pending = None;
    let error_width = (ui.available_width()
        - super::non_overlapping_dialog_scroll_style(ui.spacing().scroll).allocated_width())
    .max(1.0);
    super::startup_dialog_scroll_body_with_axes(
        ui,
        "restore_backups_body",
        super::startup_dialog_captioned_footer_height(
            ui,
            "使えるバックアップが無い、または初期状態に戻したい場合:",
            &["設定を完全リセット…"],
            22.0,
        ),
        [true, true],
        |ui| {
            let now = SystemTime::now();
            egui::Grid::new("settings_restore_grid")
                .num_columns(9)
                .striped(true)
                .spacing(egui::vec2(12.0, 4.0))
                .show(ui, |ui| {
                    // ヘッダ
                    ui.strong("世代");
                    ui.strong("保存した版");
                    ui.strong("互換性");
                    ui.strong("日時");
                    ui.strong("サイズ");
                    ui.strong("お気に入り");
                    ui.strong("タグ");
                    ui.strong("動画再開");
                    ui.strong("操作");
                    ui.end_row();

                    for backup in backups {
                        // 世代
                        ui.label(backup.source.label());
                        ui.label(
                            backup
                                .content_app_version
                                .as_deref()
                                .unwrap_or("不明"),
                        );
                        let boot_incompatible_current = matches!(
                            boot_source,
                            Some(crate::settings_db::BootSource::IncompatibleSettings)
                        )
                            && backup.source.is_current();
                        let newer = boot_incompatible_current
                            || backup.compatibility == BackupCompatibility::NewerVersion;
                        if newer {
                            ui.colored_label(
                                egui::Color32::from_rgb(0xc0, 0x40, 0x40),
                                "利用不可（新しい版）",
                            );
                        } else {
                            match backup.compatibility {
                                BackupCompatibility::RestoreCandidate => {
                                    ui.label("復元候補");
                                }
                                BackupCompatibility::Unknown => {
                                    ui.weak("要確認");
                                }
                                BackupCompatibility::NewerVersion => unreachable!(),
                            }
                        }
                        // 日時 (= mtime の相対表現)
                        let when = backup
                            .mtime
                            .map(|t| format_relative_time(t, now))
                            .unwrap_or_else(|| "—".to_string());
                        ui.label(when);
                        // サイズ
                        ui.label(format_bytes(backup.size));
                        // 件数
                        ui.label(backup.favorites.to_string());
                        ui.label(backup.tags.to_string());
                        ui.label(backup.video_resume.to_string());
                        // 操作 (現在の設定行はボタンなし)
                        match &backup.source {
                            BackupSource::Current => {
                                ui.weak("(現在使用中)");
                            }
                            BackupSource::Bak(_) | BackupSource::PreUpgrade(_) => {
                                if ui
                                    .add_enabled(!newer, egui::Button::new("この時点に戻す…"))
                                    .on_disabled_hover_text(
                                        "このバックアップは現在のアプリより新しい版で保存されています。",
                                    )
                                    .clicked()
                                {
                                    pending =
                                        Some(PendingAction::Restore(backup.source.clone()));
                                }
                            }
                        }
                        ui.end_row();
                    }
                });

            if let Some(err) = first_partial_error(backups) {
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(error_width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(error_width);
                        ui.colored_label(
                            egui::Color32::from_rgb(0xc0, 0x40, 0x40),
                            format!("一部の世代は読み取りに問題があります: {err}"),
                        );
                    },
                );
            }
        },
    );

    ui.add_space(12.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label("使えるバックアップが無い、または初期状態に戻したい場合:");
        if ui.button("設定を完全リセット…").clicked() {
            pending = Some(PendingAction::FullReset);
        }
    });
    pending
}

fn draw_restore_intro(ui: &mut egui::Ui) {
    ui.label(
        "現在の設定または過去のバックアップから設定を復元できます。\n\
         復元すると現在の設定は上書きされます。完了画面の「アプリを終了」を押し、再起動してください。",
    );
    ui.add_space(8.0);
}

fn restore_backup_snapshot_fixture() -> Vec<BackupSummary> {
    (1..=10)
        .map(|index| BackupSummary {
            source: BackupSource::Bak(index),
            mtime: None,
            size: 4096,
            favorites: 3,
            tags: 8,
            video_resume: 2,
            vst3_plugins: 0,
            content_app_version: Some("4.3.0".into()),
            compatibility: BackupCompatibility::RestoreCandidate,
            partial_error: (index == 1).then(|| "読み込みに失敗しました。詳細。".repeat(160)),
        })
        .collect()
}

#[cfg(test)]
mod small_screen_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn startup_restore_footer_wraps_inside_narrow_window() {
        use egui_kittest::kittest::NodeT;
        for scale in [1.0, 2.0] {
            let backups = restore_backup_snapshot_fixture();
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1093.0, 614.0) / scale)
                .with_pixels_per_point(scale)
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui(move |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::test_ui::assert_logical_viewport(
                        ctx,
                        egui::vec2(1093.0, 614.0) / scale,
                        scale,
                    );
                    egui::Window::new("設定の復元")
                        .drag_area(egui::WindowDrag::Anywhere)
                        .fixed_size(egui::vec2(200.0, ctx.content_rect().height() - 80.0))
                        .default_pos(egui::pos2(60.0, 40.0))
                        .show(ctx, |ui| {
                            draw_restore_backup_controls(ui, &backups, None);
                        });
                });
            harness.run_steps(12);
            let node = harness.get_by_label("設定を完全リセット…");
            let id = unsafe {
                egui::Id::from_high_entropy_bits(
                    (u128::from(node.accesskit_node().id()) >> 64) as u64,
                )
            };
            let response = harness.ctx.read_response(id).unwrap();
            assert!(harness.ctx.content_rect().contains_rect(response.rect));
            assert!(
                response.interact_rect.contains_rect(response.rect),
                "scale {scale}: {response:?}"
            );
            harness.hover_at(response.rect.center());
            harness.run_steps(3);
            assert!(harness.ctx.read_response(id).unwrap().hovered());
        }
    }

    #[test]
    fn startup_restore_table_preserves_vertical_and_horizontal_drag() {
        for delta in [egui::vec2(0.0, 100.0), egui::vec2(100.0, 0.0)] {
            let backups = restore_backup_snapshot_fixture();
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui(move |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::Window::new("設定の復元")
                        .drag_area(egui::WindowDrag::Anywhere)
                        .fixed_size(egui::vec2(500.0, 420.0))
                        .default_pos(egui::pos2(60.0, 40.0))
                        .show(ctx, |ui| {
                            draw_restore_backup_controls(ui, &backups, None);
                        });
                });
            harness.run();
            let before = harness.get_by_label("世代").rect().min;
            let start = egui::pos2(350.0, 220.0);
            harness.hover_at(start);
            harness.event(egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
            harness.event(egui::Event::PointerMoved(start - delta));
            harness.run_steps(2);
            let after = harness.get_by_label("世代").rect().min;
            let movement = before - after;
            assert!(
                movement.dot(delta.normalized()) > 50.0,
                "{delta:?}: {before:?} -> {after:?}"
            );
        }
    }
}

fn draw_restore_confirm_dialog(
    ctx: &egui::Context,
    pending: &PendingAction,
    confirm_open: &mut bool,
) -> (bool, bool) {
    let mut execute = false;
    let mut cancel = false;
    let (title, body_top, body_warning, action_label) = match pending {
        PendingAction::Restore(source) => (
            "設定を復元",
            format!("「{}」の内容で現在の設定を上書きします。", source.label()),
            "現在の設定一式は別名でバックアップしてから書き換えます。\n\
                 復元完了後、完了画面の「アプリを終了」を押してください。次回起動時に内容が反映されます。",
            "復元する",
        ),
        PendingAction::FullReset => (
            "設定を完全リセット",
            "settings.db / bak1〜bak10 を含む設定ファイル一式を削除し、本の構成を解除します。"
                .to_string(),
            "現在の設定一式と本の構成は別名でバックアップしてから削除・解除します。\n\
                 完了後、完了画面の「アプリを終了」を押してください。次回起動時は初期状態になります。",
            "リセットする",
        ),
    };

    let window = restore_confirm_modal(pending);
    window.show_backdrop(ctx, egui::Id::unique("settings_restore_confirm_backdrop"));
    window
        .window(title)
        .drag_area(egui::WindowDrag::Anywhere)
        .open(confirm_open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
        .default_height((ctx.content_rect().height() - 80.0).max(1.0))
        .show(ctx, |ui| {
            ui.set_width(460.0_f32.min((ctx.content_rect().width() - 48.0).max(1.0)));
            let footer =
                super::startup_dialog_footer_height(ui, &[action_label, "キャンセル"], 18.0);
            super::startup_dialog_scroll_body(ui, "settings_restore_confirm_body", footer, |ui| {
                ui.label(body_top);
                ui.add_space(4.0);
                for line in body_warning.lines() {
                    ui.label(line);
                }
            });
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button(action_label).clicked() {
                    execute = true;
                }
                if ui.button("キャンセル").clicked() {
                    cancel = true;
                }
            });
        });

    (execute, cancel)
}

fn restore_confirm_modal(pending: &PendingAction) -> super::modal_backdrop::ModalWindow {
    let title = match pending {
        PendingAction::Restore(_) => "設定を復元",
        PendingAction::FullReset => "設定を完全リセット",
    };
    super::modal_backdrop::ModalWindow::new(egui::Id::unique((
        "settings_restore_confirm_window",
        title,
    )))
}

pub(super) fn draw_restore_confirm_snapshot_fixture(ctx: &egui::Context, reset: bool) {
    let pending = if reset {
        PendingAction::FullReset
    } else {
        PendingAction::Restore(BackupSource::Bak(1))
    };
    draw_restore_confirm_dialog(ctx, &pending, &mut true);
}

#[cfg(test)]
mod settings_restore_modal_input_tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn set_child(app: &mut App, variant: usize) {
        let bundle = crate::operation_customize_share::OperationCustomizeBundle::defaults();
        match variant {
            0 => {
                app.settings_restore_state.pending =
                    Some(PendingAction::Restore(BackupSource::Bak(1)));
            }
            1 => app.settings_restore_state.pending = Some(PendingAction::FullReset),
            _ => {
                app.settings_restore_state.operation_modal = Some(match variant {
                    2 => OperationModal::Export {
                        source_label: "現在".into(),
                        bundle,
                        label: String::new(),
                    },
                    3 => OperationModal::Diff {
                        source_label: "現在".into(),
                        source: BackupSource::Current,
                        current: bundle.clone(),
                        bundle,
                        target: DiffCompareTarget::Standard,
                        previous: None,
                    },
                    4 => OperationModal::Import {
                        source_label: "ファイル".into(),
                        bundle,
                        warnings: vec![],
                        ignored_items: 0,
                    },
                    5 => OperationModal::ResetConfirm,
                    _ => unreachable!(),
                });
            }
        }
    }

    fn child_open(app: &App) -> bool {
        app.settings_restore_state.pending.is_some()
            || app.settings_restore_state.operation_modal.is_some()
    }

    fn harness() -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
        let mut app = crate::app::setup_app_for_test();
        app.show_settings_restore = true;
        crate::test_ui::builder()
            .with_size(egui::vec2(1800.0, 1100.0))
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("settings_restore_test_export_picker"),
                        0_usize,
                    );
                });
            })
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| draw_pass(app, ui.ctx()),
                app,
            )
    }

    fn draw_pass(app: &mut App, ctx: &egui::Context) {
        app.update_ime_state(ctx);
        app.show_settings_restore_dialog(ctx);
        let keys = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter),
            )
        });
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("settings_restore_test_keys"), keys));
    }

    fn keys_after_pass(ctx: &egui::Context) -> (bool, bool) {
        ctx.data(|data| {
            data.get_temp(egui::Id::unique("settings_restore_test_keys"))
                .unwrap()
        })
    }

    fn picker_requests(ctx: &egui::Context) -> usize {
        ctx.data(|data| {
            data.get_temp(egui::Id::unique("settings_restore_test_export_picker"))
                .unwrap()
        })
    }

    fn draw_popup_combo(ctx: &egui::Context) -> egui::Id {
        egui::Window::new("設定復元のpopupテスト")
            .default_pos(egui::pos2(1000.0, 40.0))
            .show(ctx, |ui| {
                egui::ComboBox::from_id_salt("settings_restore_popup_combo")
                    .selected_text("popupの選択肢")
                    .show_ui(ui, |ui| {
                        ui.label("popup内の項目");
                    })
                    .response
                    .id
                    .with("popup")
            })
            .unwrap()
            .inner
            .unwrap()
    }

    fn show_higher_modal(ctx: &egui::Context) {
        let id = egui::Id::unique("settings_restore_other_modal");
        egui::Modal::new(id)
            .area(egui::Modal::default_area(id).order(egui::Order::Tooltip))
            .show(ctx, |ui| {
                ui.label("上位ダイアログ");
            });
    }

    fn press(
        harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
        key: egui::Key,
    ) {
        let ctx = harness.ctx.clone();
        let input = egui::RawInput {
            screen_rect: Some(ctx.content_rect()),
            events: vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        };
        let _ = ctx
            .run_pass(input, |ctx| draw_pass(harness.state_mut(), ctx))
            .drop_without_applying_deltas();
    }

    #[test]
    fn section1202_settings_diff_reopens_above_parent_and_accepts_close() {
        let mut h = harness();
        h.run_steps(12);
        for _ in 0..2 {
            // Same renderer/state as the real "差分を見る…" entry; no file I/O.
            set_child(h.state_mut(), 3);
            h.run_steps(12);
            let child = h
                .state()
                .settings_restore_state
                .operation_modal
                .as_ref()
                .unwrap()
                .window_id();
            let backdrop = egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("settings_restore_operation_backdrop"),
            );
            let layers: Vec<_> = h.ctx.memory(|m| m.layer_ids().collect());
            let at = layers.iter().position(|l| *l == backdrop).unwrap();
            assert_eq!(layers[at + 1].id, child);
            assert_eq!(layers[at + 1].order, egui::Order::Foreground);
            assert!(h.ctx.memory(|m| m.allows_interaction(layers[at + 1])));
            press(&mut h, egui::Key::Escape);
            assert!(!child_open(h.state()));
            h.run_steps(12);
            let parent = super::super::modal_backdrop::test_support::window_layer("設定の復元");
            h.ctx.move_to_top(parent);
            h.run_steps(1);
        }
    }

    #[test]
    fn settings_restore_children_disable_parent_and_escape_restores_it() {
        for variant in 0..6 {
            let mut harness = harness();
            harness.run_steps(12);
            set_child(harness.state_mut(), variant);
            harness.run_steps(12);
            let child_id = harness
                .state()
                .settings_restore_state
                .operation_modal
                .as_ref()
                .map(OperationModal::window_id)
                .unwrap_or_else(|| {
                    restore_confirm_modal(
                        harness
                            .state()
                            .settings_restore_state
                            .pending
                            .as_ref()
                            .unwrap(),
                    )
                    .layer()
                    .id
                });
            let mut area = egui::AreaState::load(&harness.ctx, child_id).unwrap();
            area.set_left_top_pos(egui::pos2(1000.0, 40.0));
            harness.ctx.memory_mut(|m| {
                m.areas_mut()
                    .set_state(egui::LayerId::new(egui::Order::Foreground, child_id), area);
            });
            harness.run_steps(12);
            super::super::modal_backdrop::test_support::assert_opaque(
                &harness,
                super::super::modal_backdrop::test_support::window_layer("設定の復元"),
            );
            assert!(
                harness
                    .get_by_label("設定を完全リセット…")
                    .accesskit_node()
                    .is_disabled()
            );
            assert_eq!(
                harness.ctx.data(|data| {
                    data.get_temp::<(bool, f32)>(egui::Id::unique("settings_restore_parent_paint"))
                }),
                Some((false, 1.0)),
            );
            assert!(
                harness
                    .get_all_by_label("Close window")
                    .any(|node| node.accesskit_node().is_disabled())
            );
            let pos = harness.get_by_label("設定を完全リセット…").rect().center();
            super::super::modal_backdrop::test_support::click_at(&mut harness, pos);
            assert!(child_open(harness.state()));
            if variant >= 2 {
                assert!(harness.state().settings_restore_state.pending.is_none());
            }
            press(&mut harness, egui::Key::Escape);
            assert!(!child_open(harness.state()), "variant {variant}");
            assert!(harness.state().show_settings_restore);
            assert_eq!(keys_after_pass(&harness.ctx), (false, false));
            harness.run_steps(12);
            assert!(
                !harness
                    .get_by_label("設定を完全リセット…")
                    .accesskit_node()
                    .is_disabled()
            );
            let pos = harness.get_by_label("設定を完全リセット…").rect().center();
            super::super::modal_backdrop::test_support::click_at(&mut harness, pos);
            assert!(matches!(
                harness.state().settings_restore_state.pending,
                Some(PendingAction::FullReset)
            ));
            harness.run_steps(12);
            press(&mut harness, egui::Key::Escape);
            assert!(harness.state().show_settings_restore);
            // The next pass's distinct Escape belongs to the restored parent,
            // even while egui still remembers the child backdrop.
            press(&mut harness, egui::Key::Escape);
            assert!(!harness.state().show_settings_restore);
            assert_eq!(keys_after_pass(&harness.ctx), (false, false));
            harness.state_mut().show_settings_restore = true;
            harness.run_steps(12);
            let close = harness.get_by_label("Close window");
            assert!(!close.accesskit_node().is_disabled());
            let pos = close.rect().center();
            super::super::modal_backdrop::test_support::click_at(&mut harness, pos);
            assert!(!harness.state().show_settings_restore);
        }
    }

    #[test]
    fn settings_restore_enter_only_requests_export_picker_and_is_consumed() {
        for variant in 0..6 {
            let mut harness = harness();
            set_child(harness.state_mut(), variant);
            harness.run_steps(12);
            press(&mut harness, egui::Key::Enter);
            assert!(child_open(harness.state()));
            assert!(
                harness
                    .state()
                    .settings_restore_state
                    .operation_task_rx
                    .is_none()
            );
            assert!(
                !harness
                    .state()
                    .settings_restore_state
                    .family_operation
                    .blocks_close()
            );
            assert_eq!(picker_requests(&harness.ctx), usize::from(variant == 2));
            assert_eq!(keys_after_pass(&harness.ctx), (false, variant != 2));
        }
    }

    #[test]
    fn settings_restore_new_child_does_not_accept_parent_pass_keys() {
        for variant in 0..6 {
            let mut harness = harness();
            harness.run_steps(12);
            set_child(harness.state_mut(), variant);
            // There is no registered child backdrop at the beginning of this pass.
            press(&mut harness, egui::Key::Escape);
            assert!(child_open(harness.state()));
            assert!(harness.state().show_settings_restore);
        }
    }

    #[test]
    fn settings_restore_child_requested_with_escape_preserves_parent_and_child() {
        for operation in [false, true] {
            let mut harness = harness();
            if operation {
                harness.state_mut().settings_restore_state.tab =
                    SettingsRestoreTab::OperationCustomize;
            }
            harness.run_steps(12);
            let label = if operation {
                "操作カスタマイズを初期値に戻す..."
            } else {
                "設定を完全リセット…"
            };
            let pos = harness.get_by_label(label).rect().center();
            harness.event(egui::Event::PointerMoved(pos));
            harness.run_steps(1);
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
            assert!(!child_open(harness.state()));
            let ctx = harness.ctx.clone();
            let _ = ctx
                .run_pass(
                    egui::RawInput {
                        screen_rect: Some(ctx.content_rect()),
                        events: vec![
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                            egui::Event::Key {
                                key: egui::Key::Escape,
                                physical_key: Some(egui::Key::Escape),
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ctx| draw_pass(harness.state_mut(), ctx),
                )
                .drop_without_applying_deltas();
            assert!(harness.state().show_settings_restore);
            assert!(child_open(harness.state()));
            assert_eq!(keys_after_pass(&ctx), (true, false));
        }
    }

    #[test]
    #[expect(
        deprecated,
        reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
    )]
    fn settings_restore_child_keys_require_top_modal_and_respect_ime_and_popup() {
        for variant in 0..6 {
            for mode in 0..3 {
                let composing = mode == 1;
                let mut harness = harness();
                set_child(harness.state_mut(), variant);
                harness.run_steps(12);
                let ctx = harness.ctx.clone();
                let mut popup_id = None;
                if mode == 0 {
                    // Modal ownership is retained from the preceding pass.
                    // Render a real modal above the child before delivering keys.
                    for _ in 0..2 {
                        let _ = ctx
                            .run_pass(
                                egui::RawInput {
                                    screen_rect: Some(ctx.content_rect()),
                                    ..Default::default()
                                },
                                |ctx| {
                                    draw_pass(harness.state_mut(), ctx);
                                    show_higher_modal(ctx);
                                },
                            )
                            .drop_without_applying_deltas();
                    }
                } else if mode == 2 {
                    crate::keyboard_input::install_pass_input_ownership_policy(&ctx);
                    // Render a real ComboBox popup before the key pass. The
                    // retained owner must protect the child even before the
                    // ComboBox processes Escape and closes its popup.
                    for _ in 0..2 {
                        let _ = ctx
                            .run_pass(
                                egui::RawInput {
                                    screen_rect: Some(ctx.content_rect()),
                                    ..Default::default()
                                },
                                |ctx| {
                                    draw_pass(harness.state_mut(), ctx);
                                    let id = draw_popup_combo(ctx);
                                    egui::Popup::open_id(ctx, id);
                                    popup_id = Some(id);
                                },
                            )
                            .drop_without_applying_deltas();
                    }
                }
                let mut events = Vec::new();
                if composing {
                    events.push(egui::Event::Ime(egui::ImeEvent::Enabled));
                    events.push(egui::Event::Ime(egui::ImeEvent::Preedit {
                        text: "設定".into(),
                        active_range_chars: None,
                    }));
                }
                for key in [egui::Key::Escape, egui::Key::Enter] {
                    if mode == 2 && key == egui::Key::Enter {
                        continue;
                    }
                    events.push(egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let _ = ctx
                    .run_pass(
                        egui::RawInput {
                            screen_rect: Some(ctx.content_rect()),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            if mode == 0 {
                                assert_eq!(
                                    ctx.memory(|m| m.top_modal_layer()),
                                    Some(egui::LayerId::new(
                                        egui::Order::Tooltip,
                                        egui::Id::unique("settings_restore_other_modal"),
                                    )),
                                );
                            } else if mode == 2 {
                                assert_eq!(
                                    crate::keyboard_input::popup_at_pass_start(ctx),
                                    popup_id,
                                );
                                assert!(ctx.input(|i| i.key_pressed(egui::Key::Escape)));
                                assert!(!crate::keyboard_input::app_escape_allowed(ctx));
                            }
                            draw_pass(harness.state_mut(), ctx);
                            assert!(child_open(harness.state()));
                            assert_eq!(picker_requests(ctx), 0);
                            assert_eq!(keys_after_pass(ctx), (true, mode != 2));
                            if mode == 0 {
                                show_higher_modal(ctx);
                            } else if mode == 2 {
                                assert_eq!(draw_popup_combo(ctx), popup_id.unwrap());
                                assert!(!egui::Popup::is_id_open(ctx, popup_id.unwrap()));
                            }
                        },
                    )
                    .drop_without_applying_deltas();
            }
        }
    }
}
