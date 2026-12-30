//! `ファイル` メニューの明示メタ情報エクスポート / インポート。
//!
//! ダイアログが存在する間は [`App::common_modal_dialog_open`] が背面入力を止める。
//! ファイル列挙・JSON・SQLite はすべて worker で行い、UI スレッドは進捗だけを受け取る。

use crate::ui_dialogs::steady_modal;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

use eframe::egui;

use crate::app::App;
use crate::metadata_transfer::{
    ExportSummary, ImportPreview, ImportSummary, TransferError, TransferPhase, TransferProgress,
};

const WORKER_CHANNEL_CAPACITY: usize = 1;
const MAX_MESSAGES_PER_FRAME: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Export,
    Import,
}

#[derive(Clone, Copy)]
enum WriterWaitTarget {
    Preview,
    Transfer,
}

enum Stage {
    ExportOptions,
    LoadingPreview,
    ImportConfirm(ImportPreview),
    WaitingForWriters(WriterWaitTarget),
    Running,
    WaitingForEditPreviewClear(Receiver<Result<(), String>>),
    WaitingForSpreadShiftReload,
    RefreshPreparing,
    Refreshing,
    Result(ResultState),
}

enum ResultState {
    Export(Result<ExportSummary, String>),
    Import(Result<ImportSummary, String>),
}

fn append_pending_import_error(state: &mut MetadataTransferState, error: String) {
    let Some(result) = state.pending_import_result.as_mut() else {
        state.import_refresh_errors.push(error);
        return;
    };
    match result {
        Ok(summary) => {
            summary.incomplete_error = Some(
                summary
                    .incomplete_error
                    .take()
                    .map_or(error.clone(), |existing| format!("{existing}\n{error}")),
            );
        }
        Err(existing) => existing.push_str(&format!("\n{error}")),
    }
}

enum WorkerMessage {
    Progress(TransferProgress),
    Preview(Result<ImportPreview, String>),
    Export {
        result: Result<ExportSummary, String>,
        view_trim_saved: bool,
    },
    Import {
        result: Result<ImportSummary, String>,
        resource_error: Option<String>,
        view_trim_saved: bool,
    },
    Refresh(crate::app::metadata_import_refresh::RefreshResult),
}

impl WorkerMessage {
    fn committed_thumbnail_pin_changes(&self) -> usize {
        match self {
            Self::Import {
                result: Ok(summary),
                ..
            } => summary
                .committed
                .video_pins
                .saturating_add(summary.committed.folder_pins),
            Self::Progress(_)
            | Self::Preview(_)
            | Self::Export { .. }
            | Self::Import { result: Err(_), .. }
            | Self::Refresh(_) => 0,
        }
    }
}

struct ImportWorkerResources {
    sidecars: HashMap<PathBuf, crate::sidecar::SidecarFile>,
    tags_db: Option<crate::tags_db::TagsDb>,
}

struct ProgressRelay {
    tx: mpsc::SyncSender<WorkerMessage>,
    last_phase: Option<TransferPhase>,
    last_sent: std::time::Instant,
}

impl ProgressRelay {
    fn new(tx: mpsc::SyncSender<WorkerMessage>) -> Self {
        Self {
            tx,
            last_phase: None,
            last_sent: std::time::Instant::now() - std::time::Duration::from_secs(1),
        }
    }

    fn send(&mut self, progress: TransferProgress) {
        let phase_changed = self.last_phase != Some(progress.phase);
        let completed = progress.total > 0 && progress.processed >= progress.total;
        if phase_changed
            || completed
            || self.last_sent.elapsed() >= std::time::Duration::from_millis(40)
        {
            self.last_phase = Some(progress.phase);
            self.last_sent = std::time::Instant::now();
            let _ = self.tx.send(WorkerMessage::Progress(progress));
        }
    }
}

pub(crate) struct MetadataTransferState {
    root: PathBuf,
    operation: Operation,
    recursive: bool,
    stage: Stage,
    progress: Option<TransferProgress>,
    cancel: Arc<AtomicBool>,
    /// import本体の明示cancelとは分離した、終端refreshの終了・破棄専用cancel。
    refresh_cancel: Arc<AtomicBool>,
    rx: Option<Receiver<WorkerMessage>>,
    handle: Option<std::thread::JoinHandle<()>>,
    import_resources: Option<Arc<Mutex<ImportWorkerResources>>>,
    idle_hold: Option<Arc<crate::idle_prepare::owner::IdleHold>>,
    idle_wait_cancel: Option<crossbeam_channel::Sender<()>>,
    pending_view_trim: Option<crate::ui_view_trim::PendingViewTrimTransfer>,
    pending_import_result: Option<Result<ImportSummary, String>>,
    import_refresh_errors: Vec<String>,
}

impl MetadataTransferState {
    /// Fixed, worker-free states for the App-frame dialog stability fixture.
    #[cfg(test)]
    pub(crate) fn dialog_stability_export(
        root: PathBuf,
        settings: &crate::settings::Settings,
    ) -> Self {
        Self::export(root, settings)
    }

    #[cfg(test)]
    pub(crate) fn dialog_stability_running(&mut self) {
        // No receiver/handle means polling cannot start or complete a worker. Running
        // only draws progress and requests a repaint; no action button is pressed.
        assert!(self.rx.is_none() && self.handle.is_none());
        assert!(matches!(self.operation, Operation::Export));
        self.stage = Stage::Running;
    }

    #[cfg(test)]
    pub(crate) fn dialog_stability_result(&mut self) {
        assert!(self.rx.is_none() && self.handle.is_none());
        self.stage = Stage::Result(ResultState::Export(Err("固定のテスト結果".into())));
    }

    fn has_active_worker_or_refresh(&self) -> bool {
        matches!(
            &self.stage,
            Stage::LoadingPreview
                | Stage::WaitingForWriters(_)
                | Stage::Running
                | Stage::WaitingForEditPreviewClear(_)
                | Stage::WaitingForSpreadShiftReload
                | Stage::RefreshPreparing
                | Stage::Refreshing
        )
    }

    fn export(root: PathBuf, settings: &crate::settings::Settings) -> Self {
        Self {
            root,
            operation: Operation::Export,
            recursive: settings.metadata_export_recursive,
            stage: Stage::ExportOptions,
            progress: None,
            cancel: Arc::new(AtomicBool::new(false)),
            refresh_cancel: Arc::new(AtomicBool::new(false)),
            rx: None,
            handle: None,
            import_resources: None,
            idle_hold: None,
            idle_wait_cancel: None,
            pending_view_trim: None,
            pending_import_result: None,
            import_refresh_errors: Vec::new(),
        }
    }

    fn import(root: PathBuf) -> Self {
        Self {
            root,
            operation: Operation::Import,
            recursive: false,
            stage: Stage::WaitingForWriters(WriterWaitTarget::Preview),
            progress: None,
            cancel: Arc::new(AtomicBool::new(false)),
            refresh_cancel: Arc::new(AtomicBool::new(false)),
            rx: None,
            handle: None,
            import_resources: None,
            idle_hold: None,
            idle_wait_cancel: None,
            pending_view_trim: None,
            pending_import_result: None,
            import_refresh_errors: Vec::new(),
        }
    }
}

fn update_metadata_export_recursive_setting(
    settings: &mut crate::settings::Settings,
    recursive: bool,
) -> bool {
    if settings.metadata_export_recursive == recursive {
        return false;
    }
    settings.metadata_export_recursive = recursive;
    true
}

impl Drop for MetadataTransferState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.idle_wait_cancel.take();
        self.refresh_cancel.store(true, Ordering::Relaxed);
        // bounded channelでworkerがrefresh送信待ちの場合、receiverを先にdropして解除する。
        self.rx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

enum DialogAction {
    None,
    StartExport,
    StartImport,
    Cancel,
    Close,
}

fn should_resume_transfer_context_readers(
    sidecar_restore_active: bool,
    state: Option<&MetadataTransferState>,
) -> bool {
    !sidecar_restore_active
        && (state.is_none()
            || state.is_some_and(|state| {
                matches!(
                    state.stage,
                    Stage::ExportOptions | Stage::ImportConfirm(_) | Stage::Result(_)
                )
            }))
}

impl App {
    /// Model preparation/completion may overlap an export, but not an import,
    /// including its options/preview and terminal dialog stages.
    pub(crate) fn metadata_import_dialog_open(&self) -> bool {
        self.metadata_transfer
            .as_ref()
            .is_some_and(|state| state.operation == Operation::Import)
    }
    pub(crate) fn metadata_transfer_active_for_sidecar_restore(&self) -> bool {
        self.metadata_transfer
            .as_deref()
            .is_some_and(MetadataTransferState::has_active_worker_or_refresh)
    }

    /// 明示メタ情報転送の対象。ZIP/PDF/合成ビューではなく、現在表示中の実フォルダだけ。
    pub(crate) fn metadata_transfer_target(&self) -> Option<PathBuf> {
        if self.archive_source_override.is_some()
            || self.items_are_drive_list
            || self.items_are_global_search_view
            || self.items_are_tag_view
            || self.items_are_reading_history_view
            || self.items_are_bookmark_view
            || self.items_are_rating_view
            || self.items_are_subfolder_expansion_view
            || self.current_smart_folder_id.is_some()
            || self.global_search.active
            || self.favsearch.active
            || self.tag_view.active
            || self.current_folder_last_mtime.is_none()
            || self.pdf_enumerate_pending.is_some()
            || self.zip_enumerate_pending.is_some()
            || self.pdf_password_dialog_path().is_some()
        {
            return None;
        }
        self.current_folder.clone()
    }

    pub(crate) fn open_metadata_export_dialog(&mut self) {
        let Some(root) = self.metadata_transfer_target() else {
            self.show_feedback_warning("実フォルダを表示しているときに使用できます".to_string());
            return;
        };
        self.metadata_transfer = Some(Box::new(MetadataTransferState::export(
            root,
            &self.settings,
        )));
    }

    pub(crate) fn open_metadata_import_dialog(&mut self) {
        #[cfg(windows)]
        if self.auto_tag_blocks_import() {
            self.show_feedback_warning(
                "自動タグの作成・削除を終えてからメタ情報を取り込んでください".into(),
            );
            return;
        }
        let Some(root) = self.metadata_transfer_target() else {
            self.show_feedback_warning("実フォルダを表示しているときに使用できます".to_string());
            return;
        };
        let mut state = MetadataTransferState::import(root);
        state.idle_hold = Some(Arc::new(self.idle_prepare.owner.hold()));
        self.metadata_transfer = Some(Box::new(state));
    }

    fn accept_metadata_import_confirmation(&mut self) -> bool {
        if !self.admit_book_append_followup_mutation() {
            return false;
        }
        if let Some(state) = self.metadata_transfer.as_mut() {
            state.stage = Stage::WaitingForWriters(WriterWaitTarget::Transfer);
            state.progress = None;
        }
        true
    }

    /// 転送 worker と同じ DB を書き換え得る既存処理が完全に着地したか。
    /// モーダルはユーザー入力を止めるが、開始前から走っていた worker までは止めないため、
    /// この drain 待ちを必ず通してから export/import を開始する。
    pub(crate) fn metadata_transfer_writers_busy_for_sidecar_restore(
        &mut self,
        release_tag_db_for_import: bool,
    ) -> Result<bool, String> {
        // 既存 producer の drain が先。まだ書込みを生成できる間は、context reader
        // の静止だけ進め、tag DB の解放要求・期限の開始へは進まない。
        let producer_busy = self.rename_migration_writers_busy()
            || self.tag_maintenance_rx.is_some()
            || self.rename_migration_in_flight.is_some()
            || !self.rename_migration_queue.is_empty()
            || self.metadata_cleanup_pending.is_some()
            || self.delete_purge_retry_pending.is_some()
            || !self.book_bookmark_pending_requests.is_empty()
            || self.bookmark_delete_pending.is_some()
            || !self.drop_copy_pending.is_empty()
            || self.new_folder_pending.is_some()
            || self.rename_pending.is_some()
            || self.delete_pending.is_some()
            || self.book_op_pending.is_some()
            || self.capture_pending.is_some()
            || self.export_pending.is_some()
            || self.batch_convert.is_some()
            || self
                .spread_shift_service
                .as_ref()
                .is_some_and(|service| service.is_busy());
        let context_or_tag_writer_busy = self.quiesce_metadata_transfer_context_writers(
            release_tag_db_for_import && !producer_busy,
        )?;
        Ok(producer_busy || context_or_tag_writer_busy)
    }

    pub(crate) fn metadata_transfer_book_append_writers_busy(&self) -> bool {
        self.metadata_transfer.as_ref().is_some_and(|state| {
            matches!(state.operation, Operation::Import)
                && matches!(
                    state.stage,
                    Stage::WaitingForWriters(WriterWaitTarget::Transfer)
                        | Stage::Running
                        | Stage::WaitingForEditPreviewClear(_)
                        | Stage::WaitingForSpreadShiftReload
                        | Stage::RefreshPreparing
                        | Stage::Refreshing
                )
        })
    }

    pub(crate) fn metadata_transfer_writers_busy(
        &mut self,
        release_tag_db_for_import: bool,
    ) -> Result<bool, String> {
        #[cfg(windows)]
        if release_tag_db_for_import && self.auto_tag_blocks_import() {
            return Ok(true);
        }
        // A sent save survives its viewer closing. Its worker may still be
        // validating the source before submitting to the composition service,
        // or its completion may still await the sole UI receipt consumer.
        // Maintenance cannot begin until that existing ticket is harvested.
        if self.composition_editor_writes_pending() {
            return Ok(true);
        }
        self.metadata_transfer_writers_busy_for_sidecar_restore(release_tag_db_for_import)
    }

    // Move the existing transfer owner locally while admitting context reads. This
    // retains the committed scope set without cloning it or deriving it from manifest flags.
    fn start_ready_metadata_import_refresh(&mut self) {
        let Some(mut state) = self.metadata_transfer.take() else {
            return;
        };
        let requests = match state.pending_import_result.as_ref() {
            Some(Ok(summary)) => {
                self.take_metadata_import_refresh_requests(summary.changed, &summary.committed)
            }
            _ => {
                self.take_metadata_import_refresh_requests(Default::default(), &Default::default())
            }
        };
        start_metadata_import_refresh_worker(&mut state, requests);
        state.idle_hold.take();
        self.metadata_transfer = Some(state);
    }

    fn advance_metadata_transfer_writer_wait(&mut self) {
        let Some(wait_target) =
            self.metadata_transfer
                .as_ref()
                .and_then(|state| match state.stage {
                    Stage::WaitingForWriters(target) => Some(target),
                    _ => None,
                })
        else {
            return;
        };
        let operation = self
            .metadata_transfer
            .as_ref()
            .map(|state| state.operation)
            .expect("state checked above");
        let writer_status = match wait_target {
            // Preview only reads the bundle, but it acquires the same global
            // composition maintenance lease as the transfer body. Context/tag
            // writer quiescing remains the responsibility of the body stage.
            WriterWaitTarget::Preview => Ok(self.composition_editor_writes_pending()),
            WriterWaitTarget::Transfer => {
                self.metadata_transfer_writers_busy(matches!(operation, Operation::Import))
            }
        };
        let writers_ready = match writer_status {
            Ok(false) => true,
            Err(error) => {
                if let Some(state) = self.metadata_transfer.as_mut() {
                    state.idle_hold.take();
                    state.stage = Stage::Result(match operation {
                        Operation::Export => ResultState::Export(Err(error)),
                        Operation::Import => ResultState::Import(Err(error)),
                    });
                }
                false
            }
            Ok(true) => false,
        };
        if matches!(wait_target, WriterWaitTarget::Preview) {
            if writers_ready
                && let Some(state) = self.metadata_transfer.as_mut()
                && state.idle_hold.as_ref().is_none_or(|hold| hold.is_quiet())
            {
                start_preview_worker(state);
            }
            return;
        }
        let should_start_worker = writers_ready;
        if should_start_worker {
            // writer の結果反映で view-trim が再び dirty になり得るため、実行直前の
            // UI 状態をメモリ snapshot する。SQLite write は transfer worker に渡す。
            let pending_view_trim = self.take_pending_view_trim_transfer();
            let mut restore_view_trim = None;
            let mut import_start_failed = false;
            match operation {
                Operation::Export => {
                    if let Some(state) = self.metadata_transfer.as_mut() {
                        state.pending_view_trim = pending_view_trim;
                        let batch = state
                            .pending_view_trim
                            .as_ref()
                            .map(|pending| pending.detached_write());
                        if !start_export_worker(state, batch) {
                            restore_view_trim = state.pending_view_trim.take();
                        }
                    }
                }
                Operation::Import => {
                    // JSON serialize / temp write / rename and tags.db journal-mode
                    // handoff are part of the worker preparation stage.  Move their
                    // ownership instead of doing file I/O on the UI thread.
                    let resources = ImportWorkerResources {
                        sidecars: std::mem::take(&mut self.sidecars),
                        tags_db: self.tags_db.take(),
                    };
                    let observer = self
                        .content_identity_recorder
                        .as_ref()
                        .map(|recorder| recorder.producer());
                    if let Some(state) = self.metadata_transfer.as_mut() {
                        state.pending_view_trim = pending_view_trim;
                        let batch = state
                            .pending_view_trim
                            .as_ref()
                            .map(|pending| pending.detached_write());
                        if !start_import_worker(state, resources, batch, observer) {
                            restore_view_trim = state.pending_view_trim.take();
                            import_start_failed = true;
                        }
                    }
                }
            }
            if let Some(pending) = restore_view_trim {
                self.restore_pending_view_trim_transfer(pending);
            }
            if import_start_failed {
                self.abort_metadata_import_terminal_refresh();
            }
        }
    }

    pub(crate) fn show_metadata_transfer_dialog(&mut self, ctx: &egui::Context) {
        if self.metadata_transfer.is_none() {
            return;
        }
        self.poll_metadata_transfer_worker();
        self.advance_metadata_transfer_writer_wait();
        let refresh_target = self.metadata_transfer.as_ref().and_then(|state| {
            matches!(state.stage, Stage::RefreshPreparing)
                .then(|| (state.root.clone(), state.recursive))
        });
        let shift_ready = self
            .spread_shift_service
            .as_ref()
            .is_none_or(|service| service.is_ready());
        let refresh_ready = shift_ready
            && refresh_target.as_ref().is_some_and(|(root, recursive)| {
                self.advance_metadata_import_terminal_refresh(root, *recursive)
            });
        if refresh_ready {
            self.start_ready_metadata_import_refresh();
        }
        // Thread creation failure reaches Result without a receiver message, so
        // return the moved DB/sidecar ownership in the same frame as well.
        self.restore_metadata_import_resources();

        let escape_pressed = self.dialog_escape_pressed(ctx);
        let (action, export_recursive_changed) = {
            let state = self.metadata_transfer.as_mut().expect("checked above");
            draw_dialog(ctx, state, escape_pressed)
        };
        if let Some(recursive) = export_recursive_changed
            && update_metadata_export_recursive_setting(&mut self.settings, recursive)
        {
            self.settings.save();
        }
        match action {
            DialogAction::None => {}
            DialogAction::StartExport => {
                // Export publishes files as well as reading metadata. Its
                // accepted write must retire a concurrent append receipt.
                if !self.admit_book_append_followup_mutation() {
                    return;
                }
                if let Some(state) = self.metadata_transfer.as_mut() {
                    state.stage = Stage::WaitingForWriters(WriterWaitTarget::Transfer);
                    state.progress = None;
                }
            }
            DialogAction::StartImport => {
                if !self.accept_metadata_import_confirmation() {
                    return;
                }
            }
            DialogAction::Cancel => {
                let close_now = self.metadata_transfer.as_ref().is_some_and(|state| {
                    matches!(
                        state.stage,
                        Stage::ExportOptions
                            | Stage::ImportConfirm(_)
                            | Stage::WaitingForWriters(_)
                            | Stage::Result(_)
                    )
                });
                if close_now {
                    self.metadata_transfer = None;
                } else if let Some(state) = self.metadata_transfer.as_mut() {
                    state.cancel.store(true, Ordering::Relaxed);
                    state.idle_wait_cancel.take();
                }
            }
            DialogAction::Close => self.metadata_transfer = None,
        }

        // WaitingForWritersで止めたcontext所有XMP readerとtag write workerは、転送の
        // 結果表示・開始失敗・待機キャンセルでmodalを離れる時に再開する。
        // Running/Refreshing中はDB writerを新たに生成しない。
        let resume_context_readers = should_resume_transfer_context_readers(
            self.sidecar_restore_active(),
            self.metadata_transfer.as_deref(),
        );
        if resume_context_readers {
            self.resume_metadata_transfer_context_readers();
        }

        if self.metadata_transfer.as_ref().is_some_and(|state| {
            matches!(
                state.stage,
                Stage::LoadingPreview
                    | Stage::WaitingForWriters(_)
                    | Stage::Running
                    | Stage::WaitingForEditPreviewClear(_)
                    | Stage::WaitingForSpreadShiftReload
                    | Stage::RefreshPreparing
                    | Stage::Refreshing
            )
        }) {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    fn poll_metadata_transfer_worker(&mut self) {
        let mut messages = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = self
            .metadata_transfer
            .as_ref()
            .and_then(|state| state.rx.as_ref())
        {
            for _ in 0..MAX_MESSAGES_PER_FRAME {
                match rx.try_recv() {
                    Ok(message) => messages.push(message),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let mut restore_view_trim = None;
        let mut terminal_refresh = None;
        let mut begin_terminal_refresh = false;
        if self
            .metadata_transfer
            .as_ref()
            .is_some_and(|state| matches!(state.stage, Stage::WaitingForSpreadShiftReload))
            && self
                .spread_shift_service
                .as_ref()
                .is_none_or(|service| service.is_ready())
            && let Some(state) = self.metadata_transfer.as_mut()
        {
            state.stage = Stage::RefreshPreparing;
            begin_terminal_refresh = true;
        }
        let mut request_edit_preview_clear = false;
        let mut restart_terminal_refresh = false;
        let mut committed_thumbnail_pin_changes = 0usize;
        let clear_status = self.metadata_transfer.as_ref().and_then(|state| {
            let Stage::WaitingForEditPreviewClear(completed) = &state.stage else {
                return None;
            };
            match completed.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(
                    "編集プレビューキャッシュの消去完了を確認できませんでした".to_string(),
                )),
            }
        });
        if let Some(clear_status) = clear_status
            && let Some(state) = self.metadata_transfer.as_mut()
        {
            if let Err(error) = clear_status {
                append_pending_import_error(state, error);
            }
            state.stage = Stage::RefreshPreparing;
            begin_terminal_refresh = true;
        }
        for message in messages {
            committed_thumbnail_pin_changes = committed_thumbnail_pin_changes
                .saturating_add(message.committed_thumbnail_pin_changes());
            let Some(state) = self.metadata_transfer.as_mut() else {
                break;
            };
            match message {
                WorkerMessage::Progress(progress) => state.progress = Some(progress),
                WorkerMessage::Preview(result) => {
                    state.rx = None;
                    let result = if state.cancel.load(Ordering::Acquire) {
                        Err(crate::metadata_transfer::TransferError::Cancelled.to_string())
                    } else {
                        result
                    };
                    state.stage = match result {
                        Ok(preview) => Stage::ImportConfirm(preview),
                        Err(error) => {
                            state.idle_hold.take();
                            Stage::Result(ResultState::Import(Err(error)))
                        }
                    };
                }
                WorkerMessage::Export {
                    result,
                    view_trim_saved,
                } => {
                    if view_trim_saved {
                        state.pending_view_trim = None;
                    } else {
                        restore_view_trim = state.pending_view_trim.take();
                    }
                    state.rx = None;
                    state.stage = Stage::Result(ResultState::Export(result));
                }
                WorkerMessage::Import {
                    mut result,
                    resource_error,
                    view_trim_saved,
                } => {
                    if view_trim_saved {
                        state.pending_view_trim = None;
                    } else {
                        restore_view_trim = state.pending_view_trim.take();
                    }
                    state.idle_wait_cancel.take();
                    if let Some(error) = resource_error {
                        result = match result {
                            Ok(mut summary) => {
                                summary.incomplete_error = Some(
                                    summary
                                        .incomplete_error
                                        .map_or(error.clone(), |import_error| {
                                            format!("{import_error}\n{error}")
                                        }),
                                );
                                Ok(summary)
                            }
                            Err(import_error) => Err(format!("{import_error}\n{error}")),
                        };
                    }
                    state.rx = None;
                    let needs_refresh = result
                        .as_ref()
                        .is_ok_and(|summary| summary.applied_entries > 0);
                    if needs_refresh {
                        request_edit_preview_clear = result.as_ref().is_ok_and(|summary| {
                            summary.applied_entries > 0 && summary.changed.page_state
                        });
                        state.pending_import_result = Some(result);
                        state.stage = Stage::RefreshPreparing;
                        begin_terminal_refresh = !request_edit_preview_clear;
                    } else {
                        state.idle_hold.take();
                        state.stage = Stage::Result(ResultState::Import(result));
                    }
                }
                WorkerMessage::Refresh(result) => {
                    state.rx = None;
                    terminal_refresh = Some(result);
                }
            }
        }
        self.advance_collection_thumbnail_source_epoch_for_pin_commit(
            committed_thumbnail_pin_changes,
            "metadata_import",
        );
        if disconnected
            && self.metadata_transfer.as_ref().is_some_and(|state| {
                state.rx.is_some()
                    && matches!(
                        state.stage,
                        Stage::LoadingPreview | Stage::Running | Stage::Refreshing
                    )
            })
            && let Some(state) = self.metadata_transfer.as_mut()
        {
            restore_view_trim = state.pending_view_trim.take();
            state.idle_hold.take();
            state.idle_wait_cancel.take();
            state.rx = None;
            let worker_error = "worker が予期せず終了しました".to_string();
            state.stage = match state.operation {
                Operation::Export => Stage::Result(ResultState::Export(Err(worker_error))),
                Operation::Import => {
                    let result = state.pending_import_result.take().map_or_else(
                        || Err(worker_error.clone()),
                        |result| match result {
                            Ok(mut summary) => {
                                summary.incomplete_error = Some(
                                    summary
                                        .incomplete_error
                                        .map_or(worker_error.clone(), |existing| {
                                            format!("{existing}\n{worker_error}")
                                        }),
                                );
                                Ok(summary)
                            }
                            Err(existing) => Err(format!("{existing}\n{worker_error}")),
                        },
                    );
                    Stage::Result(ResultState::Import(result))
                }
            };
        }
        if let Some(pending) = restore_view_trim {
            self.restore_pending_view_trim_transfer(pending);
        }
        if request_edit_preview_clear {
            // 明示importは表示中context外も含むため、path一覧をUIへ全件保持せず、
            // 派生cacheを一度だけ破棄する。消去完了前にterminal refreshを始めると、
            // 別contextが旧previewを再materializeできるため、worker ACKを待つ。
            match self
                .edit_preview_cache
                .as_ref()
                .map(|service| service.clear_with_completion())
            {
                Some(Ok(completed)) => {
                    if let Some(state) = self.metadata_transfer.as_mut() {
                        state.stage = Stage::WaitingForEditPreviewClear(completed);
                    }
                }
                Some(Err(error)) => {
                    if let Some(state) = self.metadata_transfer.as_mut() {
                        append_pending_import_error(state, error);
                    }
                    begin_terminal_refresh = true;
                }
                None => begin_terminal_refresh = true,
            }
        }
        if begin_terminal_refresh {
            if self
                .spread_shift_service
                .as_ref()
                .is_some_and(|service| !service.is_ready())
            {
                if let Some(state) = self.metadata_transfer.as_mut() {
                    state.stage = Stage::WaitingForSpreadShiftReload;
                }
            } else {
                self.begin_metadata_import_terminal_refresh();
            }
        }
        self.restore_metadata_import_resources();
        if let Some(refresh) = terminal_refresh {
            let changed = self
                .metadata_transfer
                .as_ref()
                .and_then(|state| state.pending_import_result.as_ref())
                .and_then(|result| result.as_ref().ok())
                .map(|summary| summary.changed)
                .unwrap_or_default();
            let (errors, stale_context) =
                self.apply_metadata_import_terminal_refresh(refresh, changed);
            if let Some(state) = self.metadata_transfer.as_mut() {
                state.import_refresh_errors.extend(errors);
                if stale_context {
                    state.stage = Stage::RefreshPreparing;
                    restart_terminal_refresh = true;
                } else {
                    let mut result = state
                        .pending_import_result
                        .take()
                        .unwrap_or_else(|| Err("import結果を復元できませんでした".to_string()));
                    if !state.import_refresh_errors.is_empty() {
                        state.import_refresh_errors.sort();
                        state.import_refresh_errors.dedup();
                        let refresh_error = state.import_refresh_errors.join("\n");
                        state.import_refresh_errors.clear();
                        result = match result {
                            Ok(mut summary) => {
                                summary.incomplete_error = Some(
                                    summary
                                        .incomplete_error
                                        .map_or(refresh_error.clone(), |error| {
                                            format!("{error}\n{refresh_error}")
                                        }),
                                );
                                Ok(summary)
                            }
                            Err(error) => Err(format!("{error}\n{refresh_error}")),
                        };
                    }
                    state.stage = Stage::Result(ResultState::Import(result));
                }
            }
        }
        if restart_terminal_refresh {
            self.begin_metadata_import_terminal_refresh();
        }
    }

    fn restore_metadata_import_resources(&mut self) {
        let should_restore = self.metadata_transfer.as_ref().is_some_and(|state| {
            state.import_resources.is_some()
                && matches!(
                    state.stage,
                    Stage::WaitingForEditPreviewClear(_)
                        | Stage::WaitingForSpreadShiftReload
                        | Stage::RefreshPreparing
                        | Stage::Refreshing
                        | Stage::Result(ResultState::Import(_))
                )
        });
        if !should_restore {
            return;
        }
        let Some(resources) = self
            .metadata_transfer
            .as_mut()
            .and_then(|state| state.import_resources.take())
        else {
            return;
        };
        let mut resources = match resources.lock() {
            Ok(resources) => resources,
            Err(poisoned) => poisoned.into_inner(),
        };
        self.sidecars = std::mem::take(&mut resources.sidecars);
        self.tags_db = resources.tags_db.take();
    }
}

fn draw_export_options(ui: &mut egui::Ui, recursive: &mut bool) -> bool {
    let mut changed = false;
    if ui
        .checkbox(recursive, "サブフォルダも含める（再帰）")
        .changed()
    {
        changed = true;
    }
    if *recursive {
        ui.small("サブフォルダの中身もエクスポート対象になります。");
    } else {
        ui.small("このフォルダ直下の項目だけが対象です。サブフォルダの中身は含まれません。");
    }
    ui.add_space(6.0);
    ui.label(format!(
        "同じフォルダの {} フォルダに保存します。",
        crate::metadata_transfer::SIDECAR_FILENAME
    ));
    ui.small("既存のメタ情報は、完了時に新しい世代へ切り替えます。");
    changed
}

fn draw_export_phases(
    ui: &mut egui::Ui,
    state: &mut MetadataTransferState,
    escape: bool,
) -> (DialogAction, Option<bool>) {
    let mut action = DialogAction::None;
    let mut recursive_changed = None;
    let mut measure = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("export_body_measure")
            .max_rect(ui.available_rect_before_wrap())
            .invisible()
            .sizing_pass(),
    );
    draw_result(
        &mut measure,
        &ResultState::Export(Ok(ExportSummary {
            entries: 999999,
            ratings: 999999,
            tagged_items: 999999,
            timed_bookmarks: 999999,
            book_bookmarks: 999999,
            page_states: 999999,
            container_states: 999999,
            spread_shifts: 999999,
            compositions: 999999,
            ai_captions: 999999,
            thumbnail_pins: 999999,
            auto_tags: 999999,
            transcripts: 999999,
            ..Default::default()
        })),
        false,
    );
    let mut options_measure = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("export_options_measure")
            .max_rect(ui.available_rect_before_wrap())
            .invisible()
            .sizing_pass(),
    );
    draw_export_options(&mut options_measure, &mut false);
    let mut footer_measure = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("export_footer_measure")
            .max_rect(ui.available_rect_before_wrap())
            .invisible()
            .sizing_pass(),
    );
    footer_measure.horizontal(|ui| {
        let _ = ui.button("エクスポート");
        let _ = ui.button("キャンセル");
        let _ = ui.button("閉じる");
        ui.label("キャンセル処理中…");
    });
    let footer_height = footer_measure
        .min_size()
        .y
        .max(ui.spacing().interact_size.y);
    let frame_margin = ui
        .stack()
        .iter()
        .find(|stack| stack.kind() == Some(egui::UiKind::Frame))
        .map_or(egui::epaint::MarginF32::ZERO, |stack| {
            stack.frame().total_margin()
        });
    // The header already laid out the heading, path and their spacing. Use its
    // actual height rather than the modal's remaining rectangle from the last pass.
    let header_height = ui.cursor().top() - ui.min_rect().top();
    let max_height = (ui.ctx().content_rect().height()
        - frame_margin.sum().y
        - header_height
        - ui.spacing().item_spacing.y
        - 10.0
        - footer_height)
        .max(0.0);
    let pixels_per_point = ui.ctx().pixels_per_point();
    let max_height = (max_height * pixels_per_point).floor() / pixels_per_point;
    let height = measure
        .min_size()
        .y
        .max(options_measure.min_size().y)
        .min(max_height);
    ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
        ui.set_min_height(height);
        egui::ScrollArea::vertical()
            .id_salt("export_phase_body")
            .max_height(height)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(ui, |ui| match &state.stage {
                Stage::ExportOptions => {
                    if draw_export_options(ui, &mut state.recursive) {
                        recursive_changed = Some(state.recursive);
                    }
                }
                Stage::WaitingForWriters(_) => {
                    ui.label("実行中のメタ情報書き込みが完了するのを待っています…");
                    ui.spinner();
                    ui.small("待機中も安全にキャンセルできます。");
                }
                Stage::Running => draw_progress(ui, state.progress.as_ref()),
                Stage::Result(result) => draw_result(ui, result, state.recursive),
                Stage::LoadingPreview
                | Stage::ImportConfirm(_)
                | Stage::WaitingForEditPreviewClear(_)
                | Stage::WaitingForSpreadShiftReload
                | Stage::RefreshPreparing
                | Stage::Refreshing => unreachable!("import-only stage in export dialog"),
            });
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        // Keep the pressed button here. Otherwise the second click of a double click on it
        // would land on the button that took its place and cancel or close the dialog.
        let can_start = matches!(state.stage, Stage::ExportOptions);
        if ui
            .add_enabled(can_start, egui::Button::new("エクスポート"))
            .clicked()
        {
            action = DialogAction::StartExport;
        }
        match state.stage {
            Stage::Running if state.cancel.load(Ordering::Relaxed) => {
                ui.label("キャンセル処理中…");
            }
            Stage::ExportOptions | Stage::WaitingForWriters(_) | Stage::Running => {
                if ui.button("キャンセル").clicked() || escape {
                    action = DialogAction::Cancel;
                }
            }
            Stage::Result(_) => {
                if ui.button("閉じる").clicked() || escape {
                    action = DialogAction::Close;
                }
            }
            Stage::LoadingPreview
            | Stage::ImportConfirm(_)
            | Stage::WaitingForEditPreviewClear(_)
            | Stage::WaitingForSpreadShiftReload
            | Stage::RefreshPreparing
            | Stage::Refreshing => unreachable!("import-only stage in export dialog"),
        }
    });
    (action, recursive_changed)
}

fn draw_dialog(
    ctx: &egui::Context,
    state: &mut MetadataTransferState,
    escape_pressed: bool,
) -> (DialogAction, Option<bool>) {
    let mut action = DialogAction::None;
    let mut export_recursive_changed = None;
    let recursive = state.recursive;
    steady_modal(ctx, egui::Id::unique("metadata_transfer_modal")).show(ctx, |ui| {
        ui.set_min_width(430.0);
        ui.heading(match state.operation {
            Operation::Export => "メタ情報をエクスポート",
            Operation::Import => "メタ情報をインポート",
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(state.root.display().to_string())
                .small()
                .color(ui.visuals().weak_text_color()),
        );
        ui.add_space(8.0);

        if state.operation == Operation::Export {
            (action, export_recursive_changed) = draw_export_phases(ui, state, escape_pressed);
            return;
        }
        match &mut state.stage {
            Stage::ExportOptions => unreachable!("export options in import dialog"),
            Stage::LoadingPreview => {
                ui.label("メタ情報を確認しています…");
                ui.spinner();
                if ui.button("キャンセル").clicked() || escape_pressed {
                    action = DialogAction::Cancel;
                }
            }
            Stage::ImportConfirm(preview) => {
                ui.label(if preview.recursive {
                    "範囲: サブフォルダを含む"
                } else {
                    "範囲: このフォルダ直下"
                });
                ui.label(format!("記載項目: {} 件", preview.entries));
                ui.label(format!("適用可能: {} 件", preview.existing_entries));
                ui.label(format!(
                    "見開きの調整: 追加 {} / 置換 {} / 解除 {}",
                    preview.spread_shift_additions,
                    preview.spread_shift_replacements,
                    preview.spread_shift_removals,
                ));
                ui.label(format!(
                    "本の構成: 追加 {} / 置換 {} / 解除 {}",
                    preview.composition_additions,
                    preview.composition_replacements,
                    preview.composition_removals,
                ));
                if preview.missing_entries > 0 {
                    ui.label(format!(
                        "見つからないためスキップ: {} 件",
                        preview.missing_entries
                    ));
                }
                if preview.kind_mismatch_entries > 0 {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "ファイル種別が異なるためスキップ: {} 件",
                            preview.kind_mismatch_entries
                        ),
                    );
                }
                if preview.changed_files > 0 {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!("サイズが異なるためスキップ: {} 件", preview.changed_files),
                    );
                }
                ui.add_space(6.0);
                ui.label("記載されたファイル単位で、付随メタ情報を上書きします。");
                ui.small(
                    "評価・タグ・ブックマーク・見開き・表示トリム・回転・ページ編集・代表サムネを含みます。",
                );
                ui.small("構成なしと記録された本では、取り込み先の構成を解除します。");
                ui.small("このメタ情報に記載がない項目の既存メタ情報は保持します。");
                ui.small("見開きの調整は搬送範囲を上書きし、範囲内の未記載の本・章は解除します。旧形式で調整の記載がない場合は保持します。");
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("インポート").clicked() {
                        state.recursive = preview.recursive;
                        action = DialogAction::StartImport;
                    }
                    if ui.button("キャンセル").clicked() {
                        action = DialogAction::Cancel;
                    }
                });
                if escape_pressed {
                    action = DialogAction::Cancel;
                }
            }
            Stage::WaitingForWriters(_) => {
                ui.label("実行中のメタ情報書き込みが完了するのを待っています…");
                ui.spinner();
                ui.small("待機中も安全にキャンセルできます。");
                if ui.button("キャンセル").clicked() || escape_pressed {
                    action = DialogAction::Cancel;
                }
            }
            Stage::Running => {
                draw_progress(ui, state.progress.as_ref());
                let cancelling = state.cancel.load(Ordering::Relaxed);
                if cancelling {
                    ui.label("キャンセル処理中…");
                } else if ui.button("キャンセル").clicked() || escape_pressed {
                    action = DialogAction::Cancel;
                }
                if state.operation == Operation::Import {
                    ui.small("キャンセル時も、反映済みの項目はそのまま保持されます。");
                }
            }
            Stage::WaitingForEditPreviewClear(_)
            | Stage::WaitingForSpreadShiftReload
            | Stage::RefreshPreparing
            | Stage::Refreshing => {
                ui.label("表示用メタ情報を更新しています…");
                ui.spinner();
                ui.small("データベースへの反映は完了しています。");
            }
            Stage::Result(result) => {
                draw_result(ui, result, recursive);
                ui.add_space(8.0);
                if ui.button("閉じる").clicked() || escape_pressed {
                    action = DialogAction::Close;
                }
            }
        }
    });
    (action, export_recursive_changed)
}

fn draw_progress(ui: &mut egui::Ui, progress: Option<&TransferProgress>) {
    let Some(progress) = progress else {
        ui.spinner();
        ui.label("準備中…");
        draw_progress_path(ui, None);
        return;
    };
    let label = match progress.phase {
        TransferPhase::Scanning => "ファイルを列挙中",
        TransferPhase::ReadingMetadata => "メタ情報を読み取り中",
        TransferPhase::WritingSidecar => "メタ情報を書き込み中",
        TransferPhase::ReadingSidecar => "メタ情報を確認中",
        TransferPhase::Importing => "メタ情報を反映中",
    };
    ui.label(label);
    if progress.total > 0 {
        ui.label(format!("{} / {}", progress.processed, progress.total));
        ui.add(
            egui::ProgressBar::new(progress.processed as f32 / progress.total as f32)
                .show_percentage(),
        );
    } else {
        ui.spinner();
        ui.label(format!("{} 件", progress.processed));
    }
    draw_progress_path(ui, progress.current_path.as_deref());
}

const PROGRESS_PATH_ROWS: f32 = 3.0;

/// 現在処理中のpathが1〜3行へ折り返されても、後続buttonの位置を動かさない。
/// 3行を超える部分はclipし、hover時に全文を確認できるようにする。
fn draw_progress_path(ui: &mut egui::Ui, path: Option<&str>) {
    let row_height = ui.text_style_height(&egui::TextStyle::Small);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_height * PROGRESS_PATH_ROWS),
        egui::Sense::hover(),
    );
    let Some(path) = path else {
        return;
    };
    let text_color = ui.visuals().weak_text_color();
    let mut path_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    path_ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    path_ui.add(
        egui::Label::new(egui::RichText::new(path).small().color(text_color))
            .wrap()
            .selectable(false),
    );
    response.on_hover_text(path);
}

#[cfg(test)]
fn progress_widget_height(progress: TransferProgress) -> f32 {
    use std::sync::{Arc, Mutex};

    let height = Arc::new(Mutex::new(None));
    let captured_height = Arc::clone(&height);
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(430.0, 240.0))
        .build_ui(move |root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let top = ui.cursor().top();
                draw_progress(ui, Some(&progress));
                *captured_height.lock().unwrap() = Some(ui.cursor().top() - top);
            });
        });
    harness.run();
    let result = height.lock().unwrap().unwrap();
    result
}

#[cfg(test)]
fn test_progress(path: &str) -> TransferProgress {
    TransferProgress {
        phase: TransferPhase::ReadingMetadata,
        processed: 10,
        total: 100,
        current_path: Some(path.to_string()),
    }
}

fn draw_result(ui: &mut egui::Ui, result: &ResultState, recursive: bool) {
    match result {
        ResultState::Export(Ok(summary)) => {
            ui.label("エクスポートが完了しました。");
            let scope = if recursive {
                "サブフォルダを含む再帰"
            } else {
                "このフォルダ直下のみ"
            };
            ui.label(format!(
                "{} 項目（走査範囲: {scope}） / 評価 {} / タグ付き {} / 時刻ブックマーク {} / 本ブックマーク {} / ページ設定 {} / 本・フォルダ設定 {} / 見開き調整 {} / 本の構成 {} / AI説明文 {} / サムネピン {}",
                summary.entries,
                summary.ratings,
                summary.tagged_items,
                summary.timed_bookmarks,
                summary.book_bookmarks,
                summary.page_states,
                summary.container_states,
                summary.spread_shifts,
                summary.compositions,
                summary.ai_captions,
                summary.thumbnail_pins,
            ));
            ui.label(format!("AIタグ: {}", summary.auto_tags));
            ui.label(format!("文字起こし: {}", summary.transcripts));
            if summary.skipped_reparse_directories > 0 {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!(
                        "junction／シンボリックリンク {} フォルダの配下は、安全のため除外しました。",
                        summary.skipped_reparse_directories
                    ),
                );
                for path in &summary.skipped_reparse_paths {
                    ui.small(format!("・{path}"));
                }
                if summary.skipped_reparse_directories > summary.skipped_reparse_paths.len() {
                    ui.small(format!(
                        "ほか {} フォルダ",
                        summary.skipped_reparse_directories - summary.skipped_reparse_paths.len()
                    ));
                }
            }
        }
        ResultState::Import(Ok(summary)) => {
            if summary.cancelled {
                ui.label("インポートをキャンセルしました。反映済みの項目は保持されています。");
            } else if summary.incomplete_error.is_some() || summary.failed_entries > 0 {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    "一部の項目を反映できませんでした。反映済みの項目は保持されています。",
                );
            } else {
                ui.label("インポートが完了しました。");
            }
            ui.label(format!(
                "反映 {} / 見つからない {} / サイズ相違 {} / 失敗 {}（全 {} 項目）",
                summary.applied_entries,
                summary.skipped_missing,
                summary.skipped_changed,
                summary.failed_entries,
                summary.total_entries
            ));
            ui.label(format!(
                "見開きの調整: 追加 {} / 置換 {} / 解除 {}",
                summary.committed.spread_shift_additions,
                summary.committed.spread_shift_replacements,
                summary.committed.spread_shift_removals,
            ));
            ui.label(format!(
                "本の構成: 追加 {} / 置換 {} / 解除 {}",
                summary.committed.composition_additions,
                summary.committed.composition_replacements,
                summary.committed.composition_removals,
            ));
            ui.label(format!("AIタグ: 変更 {}", summary.committed.auto_tags));
            ui.label(format!("AI説明文: 変更 {}", summary.committed.ai_captions));
            ui.label(format!(
                "文字起こし: 変更 {}",
                summary.committed.transcripts
            ));
            if summary.skipped_kind_mismatch > 0 {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!(
                        "ファイル種別が異なるためスキップ: {} 件",
                        summary.skipped_kind_mismatch
                    ),
                );
            }
            if let Some(error) = summary.incomplete_error.as_deref() {
                ui.label(error);
            }
            for failure in &summary.failed_items {
                ui.small(format!("・{}: {}", failure.path, failure.reason));
            }
            if summary.failed_entries > summary.failed_items.len() {
                ui.small(format!(
                    "ほか {} 項目。詳細はmIVログを確認してください。",
                    summary.failed_entries - summary.failed_items.len()
                ));
            }
        }
        ResultState::Export(Err(error)) | ResultState::Import(Err(error)) => {
            if error == &TransferError::Cancelled.to_string() {
                ui.label("キャンセルしました。");
            } else {
                ui.colored_label(ui.visuals().error_fg_color, "処理を完了できませんでした。");
                ui.label(error);
            }
        }
    }
}

fn start_preview_worker(state: &mut MetadataTransferState) {
    let root = state.root.clone();
    let data_dir = crate::data_dir::get();
    let cancel = Arc::clone(&state.cancel);
    let (tx, rx) = mpsc::sync_channel(WORKER_CHANNEL_CAPACITY);
    state.rx = Some(rx);
    state.stage = Stage::LoadingPreview;
    let spawn = std::thread::Builder::new()
        .name("metadata-import-preview".to_string())
        .spawn(move || {
            let mut progress_relay = ProgressRelay::new(tx.clone());
            let lease = crate::spread_shift::maintenance_at(&data_dir);
            let composition_lease = crate::book_composition::maintenance_at(&data_dir);
            let result = lease.as_ref().map_err(Clone::clone).and_then(|_| {
                composition_lease.as_ref().map_err(Clone::clone)?;
                crate::metadata_transfer::inspect_import_with_data_at(
                    &data_dir,
                    &root,
                    &cancel,
                    move |value| {
                        progress_relay.send(value);
                    },
                )
                .map_err(|error| error.to_string())
            });
            drop(composition_lease);
            drop(lease);
            let _ = tx.send(WorkerMessage::Preview(result));
        });
    match spawn {
        Ok(handle) => state.handle = Some(handle),
        Err(error) => {
            state.rx = None;
            state.idle_hold.take();
            state.stage = Stage::Result(ResultState::Import(Err(error.to_string())));
        }
    }
}

fn start_export_worker(
    state: &mut MetadataTransferState,
    view_trim_batch: Option<crate::view_trim_db::DetachedViewTrimWrite>,
) -> bool {
    let root = state.root.clone();
    let recursive = state.recursive;
    let data_dir = crate::data_dir::get();
    let cancel = Arc::clone(&state.cancel);
    cancel.store(false, Ordering::Relaxed);
    let (tx, rx) = mpsc::sync_channel(WORKER_CHANNEL_CAPACITY);
    state.rx = Some(rx);
    state.stage = Stage::Running;
    #[cfg(test)]
    let test_epoch = crate::page_edit_write_epoch::TestEpochScope::capture();
    let spawn = std::thread::Builder::new()
        .name("metadata-export".to_string())
        .spawn(move || {
            #[cfg(test)]
            let _test_epoch = test_epoch.map(crate::page_edit_write_epoch::TestEpochScope::enter);
            let mut progress_relay = ProgressRelay::new(tx.clone());
            let lease = crate::spread_shift::maintenance_at(&data_dir);
            let composition_lease = crate::book_composition::maintenance_at(&data_dir);
            let preparation = lease
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|_| composition_lease.as_ref().map(|_| ()).map_err(Clone::clone))
                .and_then(|_| flush_view_trim_batch(&data_dir, view_trim_batch.as_ref(), "export"));
            let view_trim_saved = preparation.is_ok();
            let result = preparation.and_then(|()| {
                crate::metadata_transfer::export_at(
                    &data_dir,
                    &root,
                    recursive,
                    &cancel,
                    move |value| {
                        progress_relay.send(value);
                    },
                )
                .map_err(|error| error.to_string())
            });
            drop(composition_lease);
            drop(lease);
            let _ = tx.send(WorkerMessage::Export {
                result,
                view_trim_saved,
            });
        });
    match spawn {
        Ok(handle) => {
            state.handle = Some(handle);
            true
        }
        Err(error) => {
            state.rx = None;
            state.stage = Stage::Result(ResultState::Export(Err(error.to_string())));
            false
        }
    }
}

fn start_import_worker(
    state: &mut MetadataTransferState,
    resources: ImportWorkerResources,
    view_trim_batch: Option<crate::view_trim_db::DetachedViewTrimWrite>,
    observer: Option<crate::content_identity::ContentIdentityProducer>,
) -> bool {
    start_import_worker_with_progress(state, resources, view_trim_batch, observer, |_| {})
}

fn start_import_worker_with_progress(
    state: &mut MetadataTransferState,
    resources: ImportWorkerResources,
    view_trim_batch: Option<crate::view_trim_db::DetachedViewTrimWrite>,
    observer: Option<crate::content_identity::ContentIdentityProducer>,
    mut on_progress: impl FnMut(&TransferProgress) + Send + 'static,
) -> bool {
    if let Some(preview_handle) = state.handle.take() {
        let _ = preview_handle.join();
    }
    let root = state.root.clone();
    let data_dir = crate::data_dir::get();
    let cancel = Arc::clone(&state.cancel);
    cancel.store(false, Ordering::Relaxed);
    let (tx, rx) = mpsc::sync_channel(WORKER_CHANNEL_CAPACITY);
    state.rx = Some(rx);
    state.stage = Stage::Running;
    let resources = Arc::new(Mutex::new(resources));
    state.import_resources = Some(Arc::clone(&resources));
    let hold = state.idle_hold.clone();
    let (cancel_wake, cancelled) = crossbeam_channel::bounded(0);
    state.idle_wait_cancel = Some(cancel_wake);
    #[cfg(test)]
    let test_epoch = crate::page_edit_write_epoch::TestEpochScope::capture();
    let spawn = std::thread::Builder::new()
        .name("metadata-import".to_string())
        .spawn(move || {
            #[cfg(test)]
            let _test_epoch = test_epoch.map(crate::page_edit_write_epoch::TestEpochScope::enter);
            if hold.as_ref().is_some_and(|hold| {
                !hold.wait_until_quiet_or_cancel(|| cancel.load(Ordering::Acquire), &cancelled)
            }) {
                let _ = tx.send(WorkerMessage::Import {
                    result: Ok(ImportSummary {
                        cancelled: true,
                        ..Default::default()
                    }),
                    resource_error: None,
                    view_trim_saved: false,
                });
                return;
            }
            let worker_started = std::time::Instant::now();
            // tags.db is normally held open in WAL mode by App.  Drop that idle
            // connection on this worker before metadata_transfer switches it to
            // DELETE journal mode for a crash-atomic attached transaction.
            let tags_db = {
                let mut resources = match resources.lock() {
                    Ok(resources) => resources,
                    Err(poisoned) => poisoned.into_inner(),
                };
                resources.tags_db.take()
            };
            drop(tags_db);

            let mut progress_relay = ProgressRelay::new(tx.clone());
            let preparation_started = std::time::Instant::now();
            let lease = crate::spread_shift::maintenance_at(&data_dir);
            let composition_lease = crate::book_composition::maintenance_at(&data_dir);
            let view_trim_result = lease
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|_| composition_lease.as_ref().map(|_| ()).map_err(Clone::clone))
                .and_then(|_| flush_view_trim_batch(&data_dir, view_trim_batch.as_ref(), "import"));
            let view_trim_saved = view_trim_result.is_ok();
            let flush_result = view_trim_result.and_then(|()| flush_import_sidecars(&resources));
            let preparation_ms = preparation_started.elapsed().as_secs_f64() * 1000.0;
            let result = match flush_result {
                Ok(()) => {
                    crate::metadata_transfer::import_at(&data_dir, &root, &cancel, move |value| {
                        on_progress(&value);
                        progress_relay.send(value);
                    })
                    .map_err(|error| error.to_string())
                }
                Err(error) => Err(error),
            };

            // Reopening restores tags.db to its normal WAL mode before the UI
            // regains ownership.  Report a reopen failure even when DB import
            // itself succeeded; the caller still extracts the applied-key delta.
            let (tags_db, resource_error) =
                match crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db")) {
                    Ok(tags_db) => (Some(tags_db), None),
                    Err(error) => (None, Some(format!("タグDBを再開できませんでした: {error}"))),
                };
            {
                let mut resources = match resources.lock() {
                    Ok(resources) => resources,
                    Err(poisoned) => poisoned.into_inner(),
                };
                resources.tags_db = tags_db;
            }
            let worker_ms = worker_started.elapsed().as_secs_f64() * 1000.0;
            crate::logger::log(format!(
                "metadata import worker: preparation_ms={preparation_ms:.1} \
                 through_db_reopen_ms={worker_ms:.1}"
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "metadata_import",
                    "worker_summary",
                    None,
                    0,
                    &[
                        ("preparation_ms", serde_json::Value::from(preparation_ms)),
                        ("through_db_reopen_ms", serde_json::Value::from(worker_ms)),
                    ],
                );
            }
            if let (Some(observer), Ok(summary)) = (&observer, &result) {
                for root in summary
                    .committed
                    .spread_shift_observation_roots
                    .union(&summary.committed.composition_observation_roots)
                {
                    observer.record_for_path(
                        root,
                        crate::content_identity::ContentIdentityTrigger::Edit,
                    );
                }
            }
            // The worker owns observation even if cancel/exit drops the receiver.
            // Release the writer before UI terminal handling starts snapshot refresh.
            // An Err alone does not prove impact: manifest/preflight cancel
            // and validation errors precede writes. Lease release reloads the
            // actual committed rows, stamps only their changed scopes, and uses
            // the owner's global fallback only if that snapshot is unreadable.
            drop(composition_lease);
            drop(lease);
            invalidate_idle_after_import(hold.as_deref(), &result);
            let _ = tx.send(WorkerMessage::Import {
                result,
                resource_error,
                view_trim_saved,
            });
        });
    match spawn {
        Ok(handle) => {
            state.handle = Some(handle);
            true
        }
        Err(error) => {
            state.rx = None;
            state.idle_hold.take();
            state.idle_wait_cancel.take();
            state.stage = Stage::Result(ResultState::Import(Err(error.to_string())));
            false
        }
    }
}

fn invalidate_idle_after_import(
    hold: Option<&crate::idle_prepare::owner::IdleHold>,
    result: &Result<ImportSummary, String>,
) {
    if let (Some(hold), Ok(summary)) = (hold, result) {
        use crate::idle_prepare::decision::{Kind, KindSet};
        let rotations = !summary.committed.rotation_keys.is_empty();
        let mut kinds = KindSet::empty();
        if summary.committed.auto_tags > 0 || rotations {
            kinds = kinds.union(KindSet::one(Kind::AutoTag));
        }
        if summary.committed.ai_captions > 0 || rotations {
            kinds = kinds.union(KindSet::one(Kind::Caption));
        }
        if !kinds.is_empty() {
            hold.invalidate_kinds(kinds);
        }
    }
}

#[cfg(test)]
pub(crate) fn run_import_worker_for_test(
    root: PathBuf,
    mut on_progress: impl FnMut(&TransferProgress, &AtomicBool) + Send + 'static,
) -> Result<ImportSummary, String> {
    let mut state = MetadataTransferState::import(root);
    let cancel = Arc::clone(&state.cancel);
    assert!(start_import_worker_with_progress(
        &mut state,
        ImportWorkerResources {
            sidecars: HashMap::new(),
            tags_db: None
        },
        None,
        None,
        move |value| on_progress(value, &cancel),
    ));
    loop {
        match state
            .rx
            .as_ref()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        {
            WorkerMessage::Progress(_) => {}
            WorkerMessage::Import { result, .. } => {
                state.handle.take().unwrap().join().unwrap();
                return result;
            }
            _ => panic!("unexpected import worker message"),
        }
    }
}

fn start_metadata_import_refresh_worker(
    state: &mut MetadataTransferState,
    requests: Vec<crate::app::metadata_import_refresh::ContextRequest>,
) {
    state.refresh_cancel.store(true, Ordering::Relaxed);
    if let Some(handle) = state.handle.take() {
        let _ = handle.join();
    }
    let changed = state
        .pending_import_result
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map(|summary| summary.changed)
        .unwrap_or_default();
    let data_dir = crate::data_dir::get();
    let refresh_cancel = Arc::new(AtomicBool::new(false));
    state.refresh_cancel = Arc::clone(&refresh_cancel);
    let (tx, rx) = mpsc::sync_channel(WORKER_CHANNEL_CAPACITY);
    state.rx = Some(rx);
    state.stage = Stage::Refreshing;
    match std::thread::Builder::new()
        .name("metadata-import-refresh".to_string())
        .spawn(move || {
            if let Some(result) = crate::app::metadata_import_refresh::run(
                data_dir,
                requests,
                changed,
                &refresh_cancel,
            ) {
                let _ = tx.send(WorkerMessage::Refresh(result));
            }
        }) {
        Ok(handle) => state.handle = Some(handle),
        Err(error) => {
            state.rx = None;
            let error = format!("表示用メタ情報を更新できませんでした: {error}");
            let result = state
                .pending_import_result
                .take()
                .unwrap_or_else(|| Err(error.clone()));
            state.stage = Stage::Result(ResultState::Import(match result {
                Ok(mut summary) => {
                    summary.incomplete_error = Some(
                        summary
                            .incomplete_error
                            .map_or(error.clone(), |existing| format!("{existing}\n{error}")),
                    );
                    Ok(summary)
                }
                Err(existing) => Err(format!("{existing}\n{error}")),
            }));
        }
    }
}

fn flush_view_trim_batch(
    data_dir: &std::path::Path,
    batch: Option<&crate::view_trim_db::DetachedViewTrimWrite>,
    operation: &str,
) -> Result<(), String> {
    let Some(batch) = batch else {
        return Ok(());
    };
    let result = crate::view_trim_db::ViewTrimDb::open_at(&data_dir.join("view_trim.db"))
        .map_err(|error| {
            format!("表示トリムDBを開けないため、{operation}を開始しませんでした: {error}")
        })
        .and_then(|mut db| {
            db.apply_detached_write_batch(&batch.batch).map_err(|error| {
        format!("未保存の表示トリムを保存できないため、{operation}を開始しませんでした: {error}")
    })
        });
    batch.complete();
    result
}

fn flush_import_sidecars(resources: &Arc<Mutex<ImportWorkerResources>>) -> Result<(), String> {
    let mut resources = match resources.lock() {
        Ok(resources) => resources,
        Err(poisoned) => poisoned.into_inner(),
    };
    let mut failed = Vec::new();
    // 全部積んでから 1 度だけ待つ。1 件ずつ待つと writer の直列化ぶんだけ遅くなる。
    for sidecar in resources.sidecars.values_mut() {
        sidecar.queue_flush();
    }
    crate::sidecar::wait_for_pending_writes();
    for sidecar in resources.sidecars.values_mut() {
        if !sidecar.written_to_disk() {
            failed.push(sidecar.folder().display().to_string());
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        const MAX_REPORTED: usize = 3;
        let omitted = failed.len().saturating_sub(MAX_REPORTED);
        let mut detail = failed
            .iter()
            .take(MAX_REPORTED)
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        if omitted > 0 {
            detail.push_str(&format!("、ほか {omitted} フォルダ"));
        }
        Err(format!(
            "既存の自動バックアップを保存できなかったため、importを開始しませんでした: {detail}"
        ))
    }
}

#[cfg(test)]
pub(crate) mod save_ticket_test_support {
    use super::*;

    #[derive(Clone, Copy, Debug)]
    pub(crate) enum Entry {
        Preview,
        Import,
        Export,
    }

    pub(crate) fn open(app: &mut App, entry: Entry) {
        match entry {
            Entry::Preview | Entry::Import => app.open_metadata_import_dialog(),
            Entry::Export => app.open_metadata_export_dialog(),
        }
        if !matches!(entry, Entry::Preview) {
            // The confirmation buttons submit this same existing transfer stage.
            app.metadata_transfer.as_mut().unwrap().stage =
                Stage::WaitingForWriters(WriterWaitTarget::Transfer);
        }
    }

    pub(crate) fn advance(app: &mut App) {
        app.advance_metadata_transfer_writer_wait();
    }

    pub(crate) fn waiting_without_worker(app: &App) -> bool {
        app.metadata_transfer.as_ref().is_some_and(|state| {
            matches!(state.stage, Stage::WaitingForWriters(_))
                && state.rx.is_none()
                && state.handle.is_none()
        })
    }

    pub(crate) fn finish_worker(app: &mut App) {
        let state = app.metadata_transfer.as_mut().unwrap();
        let rx = state.rx.take().expect("transfer worker must have started");
        let terminal = loop {
            let message = rx
                .recv_timeout(std::time::Duration::from_secs(15))
                .expect("actual transfer worker completion");
            match &message {
                WorkerMessage::Progress(_) => continue,
                WorkerMessage::Preview(result) => assert!(result.is_ok(), "{result:?}"),
                WorkerMessage::Export { .. } | WorkerMessage::Import { .. } => {}
                WorkerMessage::Refresh(_) => panic!("expected transfer terminal"),
            }
            break message;
        };
        match &terminal {
            WorkerMessage::Export { result, .. } => assert!(result.is_ok(), "{result:?}"),
            WorkerMessage::Import { result, .. } => assert!(result.is_ok(), "{result:?}"),
            _ => {}
        }
        state.handle.take().unwrap().join().unwrap();
        // Preserve the real completion and use the production terminal consumer.
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(terminal).unwrap();
        state.rx = Some(rx);
        app.poll_metadata_transfer_worker();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_prepare_import_preview_waits_for_quiet_and_cancel_returns_hold() {
        for cancel in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            app.current_folder = Some(app.tmp.path().to_owned());
            app.current_folder_last_mtime = Some(std::time::SystemTime::UNIX_EPOCH);
            app.open_metadata_import_dialog();
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
            app.advance_metadata_transfer_writer_wait();
            assert!(save_ticket_test_support::waiting_without_worker(&app));
            if cancel {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui_state(
                        |ui, app: &mut crate::app::AppTestEnvForTest| {
                            app.show_metadata_transfer_dialog(ui.ctx())
                        },
                        app,
                    );
                harness.run_steps(3);
                assert!(save_ticket_test_support::waiting_without_worker(
                    harness.state()
                ));
                harness.get_by_label("キャンセル").click();
                harness.run_steps(2);
                assert!(harness.state().metadata_transfer.is_none());
                assert_eq!(harness.state().idle_prepare.owner.hold_count_for_test(), 0);
                harness.state().idle_prepare.owner.stop();
                release.send(()).unwrap();
            } else {
                let (tx, quiet) = mpsc::channel();
                app.metadata_transfer
                    .as_ref()
                    .unwrap()
                    .idle_hold
                    .as_ref()
                    .unwrap()
                    .notify_when_quiet(move || tx.send(()).unwrap());
                release.send(()).unwrap();
                quiet
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .unwrap();
                app.advance_metadata_transfer_writer_wait();
                let state = app.metadata_transfer.as_mut().unwrap();
                assert!(matches!(state.stage, Stage::LoadingPreview));
                // The production reader may report a missing bundle in this
                // empty fixture; it must have started and finished after quiet.
                loop {
                    let message = state
                        .rx
                        .as_ref()
                        .unwrap()
                        .recv_timeout(std::time::Duration::from_secs(10))
                        .unwrap();
                    if matches!(message, WorkerMessage::Preview(_)) {
                        break;
                    }
                    assert!(matches!(message, WorkerMessage::Progress(_)));
                }
                state.handle.take().unwrap().join().unwrap();
                app.metadata_transfer = None;
                assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
                app.idle_prepare.owner.stop();
            }
            exit.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }
    }

    #[test]
    fn idle_prepare_import_hold_is_admitted_before_preview_and_reused_or_released() {
        for outcome in ["confirm", "cancel", "failed", "cancelled_preview"] {
            let mut app = crate::app::setup_app_for_test();
            let root = app.tmp.path().to_owned();
            app.current_folder = Some(root);
            app.current_folder_last_mtime = Some(std::time::SystemTime::UNIX_EPOCH);
            app.open_metadata_import_dialog();
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
            let state = app.metadata_transfer.as_mut().unwrap();
            let original = Arc::as_ptr(state.idle_hold.as_ref().unwrap());
            let (tx, rx) = mpsc::sync_channel(WORKER_CHANNEL_CAPACITY);
            state.rx = Some(rx);
            state.stage = Stage::LoadingPreview;
            if outcome == "cancelled_preview" {
                state.cancel.store(true, Ordering::Release);
            }
            tx.send(WorkerMessage::Preview(if outcome == "failed" {
                Err("fictional count failure".into())
            } else {
                Ok(ImportPreview::default())
            }))
            .unwrap();
            app.poll_metadata_transfer_worker();
            if matches!(outcome, "failed" | "cancelled_preview") {
                assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
                assert!(matches!(
                    app.metadata_transfer.as_ref().unwrap().stage,
                    Stage::Result(_)
                ));
            } else if outcome == "confirm" {
                assert!(app.accept_metadata_import_confirmation());
                let state = app.metadata_transfer.as_ref().unwrap();
                assert_eq!(Arc::as_ptr(state.idle_hold.as_ref().unwrap()), original);
                assert!(matches!(
                    state.stage,
                    Stage::WaitingForWriters(WriterWaitTarget::Transfer)
                ));
                assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
            } else {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui_state(
                        |ui, app: &mut crate::app::AppTestEnvForTest| {
                            app.show_metadata_transfer_dialog(ui.ctx())
                        },
                        app,
                    );
                harness.run_steps(3);
                harness.get_by_label("キャンセル").click();
                harness.run_steps(2);
                assert!(harness.state().metadata_transfer.is_none());
                assert_eq!(harness.state().idle_prepare.owner.hold_count_for_test(), 0);
                continue;
            }
            app.metadata_transfer = None;
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        }
    }

    #[test]
    fn idle_prepare_import_invalidates_committed_changes_even_when_cancelled() {
        for change in ["none", "tag", "caption", "rotation", "failed"] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let hold = app.idle_prepare.owner.hold();
            app.idle_prepare.stop();
            release.send(()).unwrap();
            exit.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            let mut summary = ImportSummary {
                cancelled: true,
                ..Default::default()
            };
            if change == "tag" {
                summary.committed.auto_tags = 1;
            }
            if change == "caption" {
                summary.committed.ai_captions = 1;
            }
            if change == "rotation" {
                summary.committed.rotation_keys.insert("fiction.png".into());
            }
            let result = if change == "failed" {
                Err("fictional preflight failure".into())
            } else {
                Ok(summary)
            };
            invalidate_idle_after_import(Some(&hold), &result);
            use crate::idle_prepare::decision::{Kind, KindSet};
            let expected = match change {
                "tag" => KindSet::one(Kind::AutoTag),
                "caption" => KindSet::one(Kind::Caption),
                "rotation" => KindSet::one(Kind::AutoTag).union(KindSet::one(Kind::Caption)),
                _ => KindSet::empty(),
            };
            assert!(app.idle_prepare.owner.review_pending_for_test(expected));
            assert!(!app.idle_prepare.owner.reset_pending_for_test());
            drop(hold);
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        }
    }

    #[test]
    fn idle_prepare_import_cancellation_disconnects_quiet_wait_before_join() {
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = app.start_blocked_idle_prepare_for_test();
        let root = app.tmp.path().join("fictional-bundle");
        let export = MetadataTransferState::export(root.clone(), &app.settings);
        assert!(export.idle_hold.is_none());
        let mut state = MetadataTransferState::import(root);
        assert!(state.idle_hold.is_none());
        state.idle_hold = Some(Arc::new(app.idle_prepare.owner.hold()));
        assert!(start_import_worker(
            &mut state,
            ImportWorkerResources {
                sidecars: HashMap::new(),
                tags_db: None
            },
            None,
            None
        ));
        app.idle_prepare.owner.wait_for_hold_waiter_for_test();
        assert!(state.rx.as_ref().unwrap().try_recv().is_err());
        state.cancel.store(true, Ordering::Release);
        state.idle_wait_cancel.take();
        let WorkerMessage::Import { result, .. } = state
            .rx
            .as_ref()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
        else {
            panic!("expected cancelled import");
        };
        assert!(result.unwrap().cancelled);
        drop(state);
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        app.idle_prepare.stop();
        release.send(()).unwrap();
        exit.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
    }

    #[test]
    fn append_undo_writer_check_tracks_accepted_import_only() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.metadata_transfer = Some(Box::new(MetadataTransferState::export(
            app.tmp.path().to_path_buf(),
            &app.settings,
        )));
        app.metadata_transfer.as_mut().unwrap().stage = Stage::Running;
        assert!(!app.metadata_transfer_book_append_writers_busy());
        app.metadata_transfer = Some(Box::new(MetadataTransferState::import(
            app.tmp.path().to_path_buf(),
        )));
        for stage in [
            Stage::LoadingPreview,
            Stage::WaitingForWriters(WriterWaitTarget::Preview),
            Stage::ImportConfirm(ImportPreview::default()),
        ] {
            app.metadata_transfer.as_mut().unwrap().stage = stage;
            assert!(!app.metadata_transfer_book_append_writers_busy());
        }
        for stage in [
            Stage::WaitingForWriters(WriterWaitTarget::Transfer),
            Stage::Running,
            Stage::RefreshPreparing,
            Stage::Refreshing,
        ] {
            app.metadata_transfer.as_mut().unwrap().stage = stage;
            assert!(app.metadata_transfer_book_append_writers_busy());
        }
        app.metadata_transfer.as_mut().unwrap().stage =
            Stage::Result(ResultState::Import(Err("failed".into())));
        assert!(!app.metadata_transfer_book_append_writers_busy());
    }
    use egui_kittest::kittest::Queryable;

    #[test]
    fn export_small_screens_keep_all_phase_buttons_inside_and_at_the_same_height() {
        for size in [egui::vec2(546.0, 307.0), egui::vec2(480.0, 240.0)] {
            let state = MetadataTransferState::export(
                PathBuf::from("C:/Pictures"),
                &crate::settings::Settings::default(),
            );
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    |ui, state| {
                        let _ = draw_dialog(ui.ctx(), state, false);
                    },
                    state,
                );
            harness.run_steps(4);
            let start = harness.get_by_label("エクスポート").rect();
            let cancel = harness.get_by_label("キャンセル").rect();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(
                screen.contains_rect(start),
                "size={size:?}, start={start:?}"
            );
            assert!(
                screen.contains_rect(cancel),
                "size={size:?}, cancel={cancel:?}"
            );
            for stage in [
                Stage::Running,
                Stage::Result(ResultState::Export(Ok(ExportSummary {
                    entries: 999999,
                    ratings: 999999,
                    tagged_items: 999999,
                    timed_bookmarks: 999999,
                    book_bookmarks: 999999,
                    page_states: 999999,
                    container_states: 999999,
                    spread_shifts: 999999,
                    compositions: 999999,
                    auto_tags: 999999,
                    ai_captions: 999999,
                    transcripts: 999999,
                    thumbnail_pins: 999999,
                    skipped_reparse_directories: 1,
                    skipped_reparse_paths: vec!["C:/Pictures/long-folder/".repeat(20)],
                    ..Default::default()
                }))),
            ] {
                harness.state_mut().stage = stage;
                harness.run_steps(4);
                let actual_start = harness.get_by_label("エクスポート").rect();
                assert_eq!(actual_start, start, "size={size:?}");
                let label = if matches!(harness.state().stage, Stage::Result(_)) {
                    "閉じる"
                } else {
                    "キャンセル"
                };
                let actual_cancel = harness.get_by_label(label).rect();
                assert_eq!(actual_cancel.top(), cancel.top(), "size={size:?}");
                assert_eq!(actual_cancel.bottom(), cancel.bottom(), "size={size:?}");
                for button in harness.get_all_by_role(egui::accesskit::Role::Button) {
                    assert!(
                        screen.contains_rect(button.rect()),
                        "size={size:?}, button={:?}",
                        button.rect()
                    );
                }
            }
        }
    }

    #[test]
    fn export_second_click_on_start_never_cancels_or_closes() {
        let state = MetadataTransferState::export(
            PathBuf::from("C:/Pictures"),
            &crate::settings::Settings::default(),
        );
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |ui, (state, action): &mut (MetadataTransferState, DialogAction)| {
                    let (next, _) = draw_dialog(ui.ctx(), state, false);
                    if !matches!(next, DialogAction::None) {
                        *action = next;
                    }
                },
                (state, DialogAction::None),
            );
        harness.run_steps(4);
        let start = harness.get_by_label("エクスポート").rect();
        harness.get_by_label("エクスポート").click();
        harness.run_steps(2);
        assert!(matches!(harness.state().1, DialogAction::StartExport));
        for stage in [
            Stage::WaitingForWriters(WriterWaitTarget::Transfer),
            Stage::Running,
            Stage::Result(ResultState::Export(Err("fixture".into()))),
        ] {
            harness.state_mut().0.stage = stage;
            harness.state_mut().1 = DialogAction::None;
            harness.run_steps(4);
            assert_eq!(harness.get_by_label("エクスポート").rect(), start);
            harness.get_by_label("エクスポート").click();
            harness.run_steps(2);
            assert!(matches!(harness.state().1, DialogAction::None));
        }
    }

    #[test]
    fn export_writer_wait_keeps_cancel_row_and_accepts_click_and_escape() {
        for target in [WriterWaitTarget::Preview, WriterWaitTarget::Transfer] {
            let state = MetadataTransferState::export(
                PathBuf::from("C:/Pictures"),
                &crate::settings::Settings::default(),
            );
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    |ui, (state, action): &mut (MetadataTransferState, DialogAction)| {
                        let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
                        let (next, _) = draw_dialog(ui.ctx(), state, escape);
                        if !matches!(next, DialogAction::None) {
                            *action = next;
                        }
                    },
                    (state, DialogAction::None),
                );
            harness.run_steps(4);
            let options_cancel = harness.get_by_label("キャンセル").rect();
            harness.state_mut().0.stage = Stage::Running;
            harness.run_steps(4);
            let running_cancel = harness.get_by_label("キャンセル").rect();
            harness.state_mut().0.stage = Stage::WaitingForWriters(target);
            harness.run_steps(4);
            harness.get_by_label("実行中のメタ情報書き込みが完了するのを待っています…");
            harness.get_by_label("待機中も安全にキャンセルできます。");
            let waiting_cancel = harness.get_by_label("キャンセル").rect();
            assert_eq!(options_cancel, waiting_cancel);
            assert_eq!(running_cancel, waiting_cancel);
            harness.get_by_label("キャンセル").click();
            harness.run_steps(2);
            assert!(matches!(harness.state().1, DialogAction::Cancel));
            harness.state_mut().1 = DialogAction::None;
            harness.key_press(egui::Key::Escape);
            harness.run_steps(2);
            assert!(matches!(harness.state().1, DialogAction::Cancel));
        }
    }

    #[test]
    fn ai_caption_transfer_result_displays_exported_and_committed_counts() {
        let export = ResultState::Export(Ok(ExportSummary {
            auto_tags: 5,
            ai_captions: 3,
            ..Default::default()
        }));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui(move |ui| draw_result(ui, &export, false));
        harness.run();
        harness.get_by_label("AIタグ: 5");
        harness.get_by_label("0 項目（走査範囲: このフォルダ直下のみ） / 評価 0 / タグ付き 0 / 時刻ブックマーク 0 / 本ブックマーク 0 / ページ設定 0 / 本・フォルダ設定 0 / 見開き調整 0 / 本の構成 0 / AI説明文 3 / サムネピン 0");

        let mut summary = ImportSummary::default();
        summary.committed.auto_tags = 6;
        summary.committed.ai_captions = 4;
        let import = ResultState::Import(Ok(summary));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui(move |ui| draw_result(ui, &import, false));
        harness.run();
        harness.get_by_label("AI説明文: 変更 4");
        harness.get_by_label("AIタグ: 変更 6");
    }

    #[test]
    fn import_shift_and_composition_confirmation_keeps_counts_and_actions_reachable() {
        let state = std::rc::Rc::new(std::cell::RefCell::new(MetadataTransferState::import(
            PathBuf::from("C:/Pictures"),
        )));
        state.borrow_mut().stage = Stage::ImportConfirm(ImportPreview {
            entries: 12,
            existing_entries: 9,
            missing_entries: 1,
            kind_mismatch_entries: 1,
            changed_files: 1,
            spread_shift_additions: 2,
            spread_shift_replacements: 3,
            spread_shift_removals: 4,
            composition_additions: 5,
            composition_replacements: 6,
            composition_removals: 7,
            ..ImportPreview::default()
        });
        let render_state = std::rc::Rc::clone(&state);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();
                let _ = draw_dialog(ctx, &mut render_state.borrow_mut(), false);
            });
        harness.run();
        harness.get_by_label("見開きの調整: 追加 2 / 置換 3 / 解除 4");
        harness.get_by_label("本の構成: 追加 5 / 置換 6 / 解除 7");
        harness.get_by_label("構成なしと記録された本では、取り込み先の構成を解除します。");
        for label in ["インポート", "キャンセル"] {
            let rect = harness.get_by_label(label).rect();
            assert!(
                rect.top() >= 0.0 && rect.bottom() <= 614.0,
                "{label}: {rect:?}"
            );
        }
    }

    #[test]
    fn export_state_initializes_recursive_from_settings() {
        for recursive in [true, false] {
            let mut settings = crate::settings::Settings::default();
            settings.metadata_export_recursive = recursive;

            let state = MetadataTransferState::export(PathBuf::from("C:/Pictures"), &settings);

            assert_eq!(state.recursive, recursive);
        }
    }

    #[test]
    fn export_recursive_setting_changes_only_when_value_differs() {
        let mut settings = crate::settings::Settings::default();

        assert!(!update_metadata_export_recursive_setting(
            &mut settings,
            true
        ));
        assert!(update_metadata_export_recursive_setting(
            &mut settings,
            false
        ));
        assert!(!settings.metadata_export_recursive);
        assert!(!update_metadata_export_recursive_setting(
            &mut settings,
            false
        ));
    }

    #[test]
    fn import_preparation_flushes_dirty_sidecars_off_thread() {
        let temp = tempfile::TempDir::new().unwrap();
        let folder = temp.path().join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_adjust("page.jpg", crate::adjustment::AdjustParams::default());
        let resources = Arc::new(Mutex::new(ImportWorkerResources {
            sidecars: HashMap::from([(folder.clone(), sidecar)]),
            tags_db: None,
        }));
        let worker_resources = Arc::clone(&resources);
        std::thread::Builder::new()
            .name("metadata-sidecar-flush-test".to_string())
            .spawn(move || flush_import_sidecars(&worker_resources))
            .unwrap()
            .join()
            .unwrap()
            .unwrap();

        let resources = resources.lock().unwrap();
        assert!(!resources.sidecars[&folder].is_dirty());
        assert!(folder.join(crate::sidecar::SIDECAR_FILENAME).is_file());
    }

    #[test]
    fn import_preparation_reports_sidecar_failure_before_db_work() {
        let temp = tempfile::TempDir::new().unwrap();
        let missing_folder = temp.path().join("missing");
        let mut sidecar = crate::sidecar::SidecarFile::new(missing_folder.clone());
        sidecar.set_adjust("page.jpg", crate::adjustment::AdjustParams::default());
        let resources = Arc::new(Mutex::new(ImportWorkerResources {
            sidecars: HashMap::from([(missing_folder, sidecar)]),
            tags_db: None,
        }));

        let error = flush_import_sidecars(&resources).unwrap_err();
        assert!(error.contains("importを開始しませんでした"));
    }

    #[test]
    fn transfer_preparation_flushes_pending_view_trim_on_worker() {
        let temp = tempfile::TempDir::new().unwrap();
        let book = temp.path().join("book");
        let state = crate::view_trim::ViewTrimBookState {
            preference: crate::view_trim::ViewTrimBookPreference::Manual,
            book_settings: crate::view_trim::ViewTrimBookSettings {
                enabled: true,
                ..Default::default()
            },
        };
        let batch = crate::view_trim_db::DetachedViewTrimWrite {
            batch: crate::view_trim_db::ViewTrimWriteBatch {
                book: Some((book.clone(), None, state)),
                pages: Vec::new(),
            },
            ticket: None,
        };
        let data_dir = temp.path().to_path_buf();
        std::thread::Builder::new()
            .name("metadata-view-trim-flush-test".to_string())
            .spawn(move || flush_view_trim_batch(&data_dir, Some(&batch), "test"))
            .unwrap()
            .join()
            .unwrap()
            .unwrap();

        let db =
            crate::view_trim_db::ViewTrimDb::open_at(&temp.path().join("view_trim.db")).unwrap();
        assert_eq!(
            db.load_book_preference_with_fallback(&book, None)
                .state_or_default(),
            state
        );
    }

    #[test]
    fn progress_height_does_not_change_when_current_path_wraps() {
        let short = progress_widget_height(test_progress("C:/images/page.jpg"));
        let long = progress_widget_height(test_progress(
            "C:/very-long-folder-name/another-very-long-folder-name/\
             third-very-long-folder-name/fourth-very-long-folder-name/page.jpg",
        ));

        assert!(
            (short - long).abs() < f32::EPSILON,
            "progress widget height changed: short={short}, long={long}"
        );
    }

    #[test]
    fn dropping_transfer_state_cancels_import_and_terminal_refresh_workers() {
        let state = MetadataTransferState::import(PathBuf::from("C:/Pictures"));
        let import_cancel = Arc::clone(&state.cancel);
        let refresh_cancel = Arc::clone(&state.refresh_cancel);

        drop(state);

        assert!(import_cancel.load(Ordering::Relaxed));
        assert!(refresh_cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn committed_video_pin_epoch_signal_belongs_only_to_the_import_result() {
        let mut summary = ImportSummary::default();
        summary.committed.video_pins = 3;
        summary.committed.folder_pins = 2;
        let import = WorkerMessage::Import {
            result: Ok(summary),
            resource_error: None,
            view_trim_saved: true,
        };
        let refresh = WorkerMessage::Refresh(crate::app::metadata_import_refresh::RefreshResult {
            contexts: Vec::new(),
            page_snapshot: None,
            errors: vec!["retryable refresh detail".into()],
        });

        assert_eq!(import.committed_thumbnail_pin_changes(), 5);
        assert_eq!(refresh.committed_thumbnail_pin_changes(), 0);
        assert_eq!(
            WorkerMessage::Import {
                result: Err("import failed".into()),
                resource_error: None,
                view_trim_saved: false,
            }
            .committed_thumbnail_pin_changes(),
            0
        );
    }

    #[cfg(windows)]
    #[test]
    fn spread_shift_import_dispatcher_refreshes_only_committed_scopes() {
        use crate::app::{ViewerContextId, file_type_resume, tests::phase_c_support};
        use crate::book_scope::BookScopeKey;
        use crate::grid_item::{GridItem, ThumbnailState};
        use crate::spread_shift::{ShiftOperation, SpreadShiftPageRef, SpreadShiftService};
        use std::time::{Duration, Instant};

        fn install(app: &mut App, root: &std::path::Path, anchor: usize) {
            app.current_folder = Some(root.to_path_buf());
            app.items = (0..6)
                .map(|page| GridItem::Image(root.join(format!("{page}.png"))))
                .collect();
            app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
            app.image_metas = vec![None; app.items.len()];
            app.visible_indices = (0..app.items.len()).collect();
            app.page_identity_index =
                Arc::new(file_type_resume::PreparedPageIdentityIndex::prepare(
                    &app.items,
                    Some(root),
                    app.settings.file_type_visibility.clone(),
                ));
            app.viewer_navigation_caches.invalidate();
            app.spread_mode = crate::settings::SpreadMode::Ltr;
            app.settings.remember_spread_shift_per_book = false;
            assert!(app.set_live_spread_shift(anchor));
            app.settings.remember_spread_shift_per_book = true;
        }

        // The manifest always contains shift data. No-op, other-scope commit,
        // Set commit, and covered Clear commit must have different live effects.
        for (changed_scope, cleared) in [(0, false), (1, false), (2, false), (2, true)] {
            let mut env = phase_c_support::setup_app();
            let books = env.tmp.path().join("books");
            let root = books.join("book");
            let other = books.join("other");
            let scope = BookScopeKey::folder(&root).unwrap();
            let other_scope = BookScopeKey::folder(&other).unwrap();
            install(&mut env, &root, 1);
            let ctx = egui::Context::default();
            let sibling =
                env.push_window_context_for_test(&ctx, 136_420, |app| install(app, &root, 3));
            let unrelated =
                env.push_window_context_for_test(&ctx, 136_421, |app| install(app, &other, 2));
            let (service, owner) =
                SpreadShiftService::spawn_at(env.tmp.path().join("shift-data"), None).unwrap();
            env.spread_shift_service = Some(service.clone());
            service
                .set_shift(
                    scope.clone(),
                    SpreadShiftPageRef::RelativePath("5.png".into()),
                    ShiftOperation {
                        context_id: ViewerContextId::for_test(136_499),
                        items_generation: 1,
                        operation_sequence: 1,
                    },
                )
                .unwrap();
            if cleared {
                service
                    .clear_shift(
                        scope.clone(),
                        ShiftOperation {
                            context_id: ViewerContextId::for_test(136_499),
                            items_generation: 1,
                            operation_sequence: 2,
                        },
                    )
                    .unwrap();
            }
            service
                .read_after(scope.clone(), service.watermarks().admitted)
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            let before = env.spread_shift.clone();
            let unrelated_before =
                env.with_window_context_for_test(unrelated, |app| app.spread_shift.clone());
            env.begin_metadata_import_terminal_refresh();
            while !env.advance_metadata_import_terminal_refresh(&books, true) {}
            let mut summary = ImportSummary::default();
            summary.changed.spread_shift = true;
            // A cancelled import still refreshes scopes committed before cancellation.
            summary.cancelled = changed_scope == 2;
            if changed_scope != 0 {
                summary.committed.spread_shift_scopes.insert(
                    if changed_scope == 2 {
                        &scope
                    } else {
                        &other_scope
                    }
                    .storage_key(),
                );
            }
            let expected_committed = summary.committed.clone();
            let mut state = MetadataTransferState::import(books.clone());
            state.stage = Stage::RefreshPreparing;
            state.pending_import_result = Some(Ok(summary));
            env.metadata_transfer = Some(Box::new(state));
            env.start_ready_metadata_import_refresh();
            let deadline = Instant::now() + Duration::from_secs(10);
            while env
                .metadata_transfer
                .as_ref()
                .is_some_and(|state| matches!(state.stage, Stage::Refreshing))
            {
                assert!(Instant::now() < deadline, "import refresh did not complete");
                env.poll_metadata_transfer_worker();
                std::thread::sleep(Duration::from_millis(2));
            }
            let expected = if changed_scope == 2 {
                (!cleared).then_some(5)
            } else {
                Some(1)
            };
            assert_eq!(env.spread_shift_anchor_idx(), expected);
            env.with_window_context_for_test(sibling, |app| {
                assert_eq!(
                    app.spread_shift_anchor_idx(),
                    if changed_scope == 2 {
                        expected
                    } else {
                        Some(3)
                    }
                );
            });
            if changed_scope != 2 {
                assert_eq!(
                    env.spread_shift, before,
                    "unchanged book keeps its live session"
                );
            }
            if changed_scope != 1 {
                assert_eq!(
                    env.with_window_context_for_test(unrelated, |app| app.spread_shift.clone()),
                    unrelated_before
                );
            }
            let state = env.metadata_transfer.as_ref().unwrap();
            let Stage::Result(ResultState::Import(Ok(summary))) = &state.stage else {
                panic!("refresh did not finish successfully");
            };
            assert_eq!(summary.committed, expected_committed);
            assert!(summary.incomplete_error.is_none());
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn sidecar_restore_waits_only_for_transfer_stages_with_active_work() {
        let settings = crate::settings::Settings::default();
        let mut state = MetadataTransferState::export(PathBuf::from("C:/Pictures"), &settings);
        assert!(!state.has_active_worker_or_refresh());

        state.stage = Stage::LoadingPreview;
        assert!(state.has_active_worker_or_refresh());
        state.stage = Stage::WaitingForWriters(WriterWaitTarget::Transfer);
        assert!(state.has_active_worker_or_refresh());
        state.stage = Stage::Running;
        assert!(state.has_active_worker_or_refresh());
        state.stage = Stage::RefreshPreparing;
        assert!(state.has_active_worker_or_refresh());
        state.stage = Stage::WaitingForSpreadShiftReload;
        assert!(state.has_active_worker_or_refresh());
        state.stage = Stage::Refreshing;
        assert!(state.has_active_worker_or_refresh());

        state.stage = Stage::Result(ResultState::Export(Err("done".into())));
        assert!(!state.has_active_worker_or_refresh());
    }

    #[test]
    fn transfer_dialog_cannot_resume_released_readers_during_sidecar_restore() {
        let settings = crate::settings::Settings::default();
        let mut state = MetadataTransferState::export(PathBuf::from("C:/Pictures"), &settings);

        assert!(!should_resume_transfer_context_readers(true, Some(&state)));
        state.stage = Stage::Result(ResultState::Export(Err("done".into())));
        assert!(!should_resume_transfer_context_readers(true, Some(&state)));
        assert!(!should_resume_transfer_context_readers(true, None));

        assert!(should_resume_transfer_context_readers(false, Some(&state)));
        assert!(should_resume_transfer_context_readers(false, None));
    }
}
