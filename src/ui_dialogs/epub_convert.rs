//! EPUB conversion follows the archive dialog's scan/confirm/convert/error phases,
//! while keeping a separate completion owner: the published PDF is reopened by its EPUB path.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui;

use crate::app::{App, OpenRequestOwner, PdfOpenFailure, PdfOpenFailureRoute, ViewerContextId};
use crate::epub_cache::PublishOutcome;
use crate::epub_convert::{
    self, CancelToken, ConvertProgress, EpubConvertError, EpubInspectSummary,
    PdfiumConvertedPdfVerifier,
};

fn epub_confirmation_line(layout: &str, direction: &str, spine_count: usize) -> String {
    let layout = match layout {
        "fixed" => "固定レイアウト",
        "mixed" => "固定とリフローの混在",
        _ => "リフロー",
    };
    let direction = summary_direction(direction);
    format!("{layout} / {direction} / 本文 {spine_count} 項目 / 保護なし")
}

/// Includes WebView2 startup and PDF verification on slower machines.
pub(crate) const EPUB_WORKER_TIMEOUT_SECS: u32 = 600;

pub(crate) enum EpubConvertPhase {
    Scanning,
    Confirm(EpubInspectSummary),
    Converting(Option<ConvertProgress>),
    Saving(Option<ConvertProgress>),
    Stale,
    Error(String),
    SaveError(String),
}

impl EpubConvertPhase {
    fn waits_for_error_response(&self) -> bool {
        // A changed source also displays an error with Retry/Close, rather than
        // continuing automatically. It has the same external-open ownership.
        matches!(self, Self::Error(_) | Self::SaveError(_) | Self::Stale)
    }
}

/// Abort restores the view owned by this request. Superseded only rejects a stale same-owner
/// completion or a context-close result; modal admission prevents an independent open here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EpubConvertExit {
    Abort,
    Parked,
    Superseded,
}

/// View state to restore if a request ends before any successor owns the view.
pub(crate) struct EpubOpenRestore {
    pub(crate) logical: PathBuf,
    pub(crate) address_before: Option<String>,
    /// Direct PDF/EPUB adoption survives the NotConverted dialog and resumes with the same
    /// source origin. Staged history carries its own transition instead.
    pub(crate) adoption: Option<Box<crate::app::DirectPdfAdoption>>,
}

#[derive(Clone, Debug)]
pub(crate) enum EpubOpenContinuation {
    Direct {
        owner: OpenRequestOwner,
        restore_intent: crate::app::StartupListIntent,
    },
    StagedHistory {
        context: ViewerContextId,
        request_id: u64,
    },
}

enum EpubConvertMsg {
    InspectDone(Result<EpubInspectSummary, EpubConvertError>),
    Progress(ConvertProgress),
    ConvertDone(epub_convert::ConvertResult),
    SaveDone(Result<epub_convert::SavedPdf, EpubConvertError>),
}

pub(crate) struct EpubConvertState {
    pub(crate) src_path: PathBuf,
    pub(crate) src_owner: crate::pdf_loader::LeasedEpubPath,
    pub(crate) continuation: EpubOpenContinuation,
    // Existing viewer-context surface identity and Smart staged-request identity. Item
    // refreshes do not supersede an open, but another top-level surface or staged Smart open does.
    pub(crate) surface_generation: u64,
    pub(crate) smart_transition_sequence: u64,
    pub(crate) open_restore: EpubOpenRestore,
    pub(crate) deferred_fullscreen: Option<crate::app::DeferredFsReopen>,
    pub(crate) phase: EpubConvertPhase,
    suppress_confirm_next_time: bool,
    cancel: CancelToken,
    rx: Receiver<EpubConvertMsg>,
}

impl EpubConvertState {
    /// Worker-free confirmation with a connected receiver owned by the test context.
    #[cfg(test)]
    pub(crate) fn dialog_stability_confirm(app: &App, ctx: &egui::Context) -> Box<Self> {
        let (tx, rx) = mpsc::channel();
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("late_epub_sender"),
                std::sync::Arc::new(std::sync::Mutex::new(tx)),
            )
        });
        let path = crate::data_dir::get().join("検証用.epub");
        Box::new(Self {
            src_owner: crate::pdf_loader::LeasedEpubPath::try_new(path.clone()).unwrap(),
            src_path: path.clone(),
            continuation: EpubOpenContinuation::Direct {
                owner: OpenRequestOwner::Navigation,
                restore_intent: crate::app::StartupListIntent::ExplicitList,
            },
            surface_generation: app.top_level_grid_view.generation(),
            smart_transition_sequence: app.smart_folder_transition_sequence,
            open_restore: EpubOpenRestore {
                logical: path,
                address_before: None,
                adoption: None,
            },
            deferred_fullscreen: None,
            phase: EpubConvertPhase::Confirm(EpubInspectSummary {
                layout: "fixed".into(),
                direction: "ltr".into(),
                spine_count: 12,
                sibling_pdf_exists: false,
            }),
            suppress_confirm_next_time: false,
            cancel: CancelToken::new().unwrap(),
            rx,
        })
    }
    pub(crate) fn retire_fullscreen_reopen(&mut self) -> bool {
        self.deferred_fullscreen.take().is_some()
    }
}

/// Test-owned replies at the inspect/convert worker boundary. Production admission,
/// dialog input, completion ownership and reopen all remain on their real paths.
#[cfg(test)]
pub(crate) mod worker_test_support {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Work {
        Inspect,
        Convert,
    }

    type Dispatch = (Work, mpsc::Sender<EpubConvertMsg>);
    static WORKERS: OnceLock<Mutex<HashMap<PathBuf, mpsc::Sender<Dispatch>>>> = OnceLock::new();

    pub(crate) struct Worker {
        path: PathBuf,
        rx: Receiver<Dispatch>,
    }

    impl Worker {
        pub(crate) fn new(path: &Path) -> Self {
            let (tx, rx) = mpsc::channel();
            assert!(
                WORKERS
                    .get_or_init(Default::default)
                    .lock()
                    .unwrap()
                    .insert(path.to_path_buf(), tx)
                    .is_none()
            );
            Self {
                path: path.to_path_buf(),
                rx,
            }
        }

        pub(crate) fn inspect(&self) {
            let (work, tx) = self.rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(work, Work::Inspect);
            tx.send(EpubConvertMsg::InspectDone(Ok(EpubInspectSummary {
                layout: "reflow".into(),
                direction: "rtl".into(),
                spine_count: 1,
                sibling_pdf_exists: false,
            })))
            .unwrap();
        }

        pub(crate) fn publication(&self) -> impl FnOnce() + use<> {
            let (work, tx) = self.rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(work, Work::Convert);
            move || {
                // A real cancellation may already have dropped this receiver.
                let _ = tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Published)));
            }
        }

        pub(crate) fn assert_idle(&self) {
            assert!(matches!(self.rx.try_recv(), Err(TryRecvError::Empty)));
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            WORKERS.get().unwrap().lock().unwrap().remove(&self.path);
        }
    }

    pub(super) fn dispatch(state: &mut EpubConvertState, work: Work) -> bool {
        let worker = WORKERS
            .get()
            .and_then(|workers| workers.lock().unwrap().get(&state.src_path).cloned());
        let Some(worker) = worker else {
            return false;
        };
        let (tx, rx) = mpsc::channel();
        state.rx = rx;
        state.phase = match work {
            Work::Inspect => EpubConvertPhase::Scanning,
            Work::Convert => EpubConvertPhase::Converting(None),
        };
        worker.send((work, tx)).unwrap();
        true
    }
}

fn apply_epub_suppress_confirm_choice(
    settings: &mut crate::settings::Settings,
    suppress_next_time: bool,
) {
    if suppress_next_time && !settings.epub_convert_suppresses_confirm() {
        settings.epub_file_handling = crate::settings::EpubFileHandling::Convert;
        settings.save();
    }
}

impl Drop for EpubConvertState {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[cfg(test)]
impl EpubConvertState {
    pub(crate) fn fake_inspected_sender_for_test(&mut self) -> impl FnOnce() + use<> {
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        self.phase = EpubConvertPhase::Scanning;
        move || {
            let _ = tx.send(EpubConvertMsg::InspectDone(Ok(EpubInspectSummary {
                layout: "reflow".into(),
                direction: "ltr".into(),
                spine_count: 1,
                sibling_pdf_exists: false,
            })));
        }
    }

    pub(crate) fn fake_published_sender_for_test(&mut self) -> impl FnOnce() + use<> {
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        self.phase = EpubConvertPhase::Converting(None);
        move || {
            let _ = tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Published)));
        }
    }

    pub(crate) fn fake_stale_sender_for_test(&mut self) -> impl FnOnce() + use<> {
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        self.phase = EpubConvertPhase::Converting(None);
        move || {
            let _ = tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Stale)));
        }
    }

    pub(crate) fn fake_error_sender_for_test(&mut self) -> impl FnOnce() + use<> {
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        self.phase = EpubConvertPhase::Converting(None);
        move || {
            let _ = tx.send(EpubConvertMsg::ConvertDone(Err(EpubConvertError::Drm)));
        }
    }

    #[cfg(windows)]
    pub(crate) fn fake_inspect_error_sender_for_test(&mut self) -> impl FnOnce() + use<> {
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        self.phase = EpubConvertPhase::Scanning;
        move || {
            let _ = tx.send(EpubConvertMsg::InspectDone(Err(EpubConvertError::Invalid)));
        }
    }

    #[cfg(windows)]
    pub(crate) fn fake_save_error_sender_for_test(&mut self) -> impl FnOnce() + use<> {
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        self.phase = EpubConvertPhase::Saving(None);
        move || {
            let _ = tx.send(EpubConvertMsg::SaveDone(Err(EpubConvertError::ExistingPdf)));
        }
    }

    pub(crate) fn completed_for_test(
        src_path: PathBuf,
        owner: OpenRequestOwner,
        outcome: PublishOutcome,
        surface_generation: u64,
        smart_transition_sequence: u64,
        restore_intent: crate::app::StartupListIntent,
    ) -> Box<Self> {
        let (tx, rx) = mpsc::channel();
        tx.send(EpubConvertMsg::ConvertDone(Ok(outcome))).unwrap();
        let logical = src_path.clone();
        Box::new(Self {
            src_owner: crate::pdf_loader::LeasedEpubPath::try_new(src_path.clone()).unwrap(),
            src_path,
            continuation: EpubOpenContinuation::Direct {
                owner,
                restore_intent,
            },
            surface_generation,
            smart_transition_sequence,
            open_restore: EpubOpenRestore {
                logical,
                address_before: None,
                adoption: None,
            },
            deferred_fullscreen: None,
            phase: EpubConvertPhase::Converting(None),
            suppress_confirm_next_time: false,
            cancel: CancelToken::new().unwrap(),
            rx,
        })
    }

    pub(crate) fn saved_for_test(
        src_path: PathBuf,
        owner: OpenRequestOwner,
        saved: epub_convert::SavedPdf,
        surface_generation: u64,
        smart_transition_sequence: u64,
        restore_intent: crate::app::StartupListIntent,
    ) -> Box<Self> {
        let (tx, rx) = mpsc::channel();
        tx.send(EpubConvertMsg::SaveDone(Ok(saved))).unwrap();
        let logical = src_path.clone();
        Box::new(Self {
            src_owner: crate::pdf_loader::LeasedEpubPath::try_new(src_path.clone()).unwrap(),
            src_path,
            continuation: EpubOpenContinuation::Direct {
                owner,
                restore_intent,
            },
            surface_generation,
            smart_transition_sequence,
            open_restore: EpubOpenRestore {
                logical,
                address_before: None,
                adoption: None,
            },
            deferred_fullscreen: None,
            phase: EpubConvertPhase::Saving(None),
            suppress_confirm_next_time: false,
            cancel: CancelToken::new().unwrap(),
            rx,
        })
    }
}

pub(crate) fn error_message(error: &EpubConvertError) -> String {
    match error {
        EpubConvertError::Drm => "この EPUB は保護されているため変換できません".into(),
        EpubConvertError::Invalid => "不正な EPUB のため開けません".into(),
        EpubConvertError::WebView2Missing => "WebView2 Runtime が見つかりません".into(),
        EpubConvertError::WebView2Unsupported => {
            "WebView2 Runtime が古いか、必要な機能がありません".into()
        }
        EpubConvertError::RenderFailed
        | EpubConvertError::Protocol
        | EpubConvertError::InvalidPdf => "EPUB の変換に失敗しました".into(),
        EpubConvertError::Timeout => "EPUB の変換がタイムアウトしました".into(),
        EpubConvertError::SourceBusy => "EPUB ファイルが使用中です".into(),
        EpubConvertError::SourceChanged => {
            "変換中に EPUB が変更されました。もう一度お試しください".into()
        }
        EpubConvertError::ExistingPdf => "同じ名前の PDF が既にあります".into(),
        EpubConvertError::Unavailable(reason) => format!("EPUB 変換が無効です: {reason}"),
        EpubConvertError::Cancelled => "EPUB の変換を取り消しました".into(),
        EpubConvertError::Io(_) | EpubConvertError::Cache(_) => {
            "EPUB の変換に失敗しました。ファイルと保存先を確認してください".into()
        }
    }
}

fn progress_label(progress: &ConvertProgress) -> String {
    match progress.phase {
        epub_convert::Phase::Parse => "本を確認中",
        epub_convert::Phase::Extract => "内容を準備中",
        epub_convert::Phase::Init => "変換を準備中",
        epub_convert::Phase::Print => {
            return progress
                .pages
                .map(|pages| format!("ページを変換中 ({pages} ページ)"))
                .unwrap_or_else(|| "ページを変換中".into());
        }
        epub_convert::Phase::Merge => "ページをまとめています",
        epub_convert::Phase::Verify => "変換結果を確認中",
    }
    .into()
}

fn progress_fraction(progress: &ConvertProgress) -> f32 {
    if progress.total == 0 {
        0.0
    } else {
        (progress.done as f32 / progress.total as f32).clamp(0.0, 1.0)
    }
}

fn summary_direction(direction: &str) -> &'static str {
    match direction {
        "rtl" => "右開き",
        "ltr" => "左開き",
        _ => "指定なし",
    }
}

fn save_pdf_button(ui: &mut egui::Ui, summary: &EpubInspectSummary) -> egui::Response {
    ui.add_enabled(
        !summary.sibling_pdf_exists,
        egui::Button::new("PDF ファイルとして保存して開く"),
    )
}

fn start_inspect(state: &mut EpubConvertState) -> Result<(), String> {
    #[cfg(test)]
    if worker_test_support::dispatch(state, worker_test_support::Work::Inspect) {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    let path = state.src_path.clone();
    let cancel = state.cancel.clone();
    std::thread::Builder::new()
        .name("epub-inspect".into())
        .spawn(move || {
            let result = epub_convert::inspect(&path, &cancel, EPUB_WORKER_TIMEOUT_SECS);
            let _ = tx.send(EpubConvertMsg::InspectDone(result));
        })
        .map_err(|_| "EPUB の確認を開始できませんでした".to_owned())?;
    state.rx = rx;
    state.phase = EpubConvertPhase::Scanning;
    Ok(())
}

fn start_convert(
    state: &mut EpubConvertState,
    activity: crate::idle_prepare::owner::IdleActivity,
) -> Result<(), String> {
    #[cfg(test)]
    if worker_test_support::dispatch(state, worker_test_support::Work::Convert) {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    let path = state.src_path.clone();
    let cancel = state.cancel.clone();
    std::thread::Builder::new()
        .name("epub-convert".into())
        .spawn(move || {
            let _activity = activity;
            let (progress_tx, progress_rx) = mpsc::channel();
            let forward_tx = tx.clone();
            let forward = std::thread::spawn(move || {
                while let Ok(progress) = progress_rx.recv() {
                    if forward_tx.send(EpubConvertMsg::Progress(progress)).is_err() {
                        break;
                    }
                }
            });
            let result = match crate::pdf_loader::epub_conversion_guard() {
                Ok(guard) => epub_convert::convert(
                    guard,
                    &path,
                    &cancel,
                    &progress_tx,
                    EPUB_WORKER_TIMEOUT_SECS,
                    &PdfiumConvertedPdfVerifier,
                ),
                Err(crate::pdf_loader::PdfReadError::EpubUnavailable { reason }) => {
                    Err(EpubConvertError::Unavailable(reason.to_string()))
                }
                Err(error) => Err(EpubConvertError::Unavailable(error.to_string())),
            };
            drop(progress_tx);
            let _ = forward.join();
            let _ = tx.send(EpubConvertMsg::ConvertDone(result));
        })
        .map_err(|_| "EPUB の変換を開始できませんでした".to_owned())?;
    state.rx = rx;
    state.phase = EpubConvertPhase::Converting(None);
    Ok(())
}

fn start_save(
    state: &mut EpubConvertState,
    activity: crate::idle_prepare::owner::IdleActivity,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let path = state.src_path.clone();
    let cancel = state.cancel.clone();
    std::thread::Builder::new()
        .name("epub-save-pdf".into())
        .spawn(move || {
            let _activity = activity;
            let (progress_tx, progress_rx) = mpsc::channel();
            let forward_tx = tx.clone();
            let forward = std::thread::spawn(move || {
                while let Ok(progress) = progress_rx.recv() {
                    if forward_tx.send(EpubConvertMsg::Progress(progress)).is_err() {
                        break;
                    }
                }
            });
            let result = match crate::pdf_loader::epub_conversion_guard() {
                Ok(guard) => epub_convert::save_sibling(
                    guard,
                    &path,
                    &cancel,
                    &progress_tx,
                    EPUB_WORKER_TIMEOUT_SECS,
                    &PdfiumConvertedPdfVerifier,
                ),
                Err(error) => Err(EpubConvertError::Unavailable(error.to_string())),
            };
            drop(progress_tx);
            let _ = forward.join();
            send_save_done(&tx, result);
        })
        .map_err(|_| "PDF の保存を開始できませんでした".to_owned())?;
    state.rx = rx;
    state.phase = EpubConvertPhase::Saving(None);
    Ok(())
}

fn send_save_done(
    tx: &mpsc::Sender<EpubConvertMsg>,
    result: Result<epub_convert::SavedPdf, EpubConvertError>,
) -> bool {
    send_save_done_with_log(tx, result, crate::logger::write)
}

fn send_save_done_with_log(
    tx: &mpsc::Sender<EpubConvertMsg>,
    result: Result<epub_convert::SavedPdf, EpubConvertError>,
    log: impl FnOnce(mimageviewer_safe_log::SafeText),
) -> bool {
    if let Err(error) = tx.send(EpubConvertMsg::SaveDone(result)) {
        if let EpubConvertMsg::SaveDone(Ok(saved)) = error.0 {
            log(epub_convert::saved_pdf_completion_not_received_message(
                &saved.path,
            ));
        }
        return false;
    }
    true
}

impl App {
    pub(crate) fn restore_address_after_epub_open_aborted(&mut self, logical: &Path) {
        // A direct PDF-style open updates the address before asynchronous enumeration. On an
        // EPUB refusal/cancel the previous visible book is still installed.
        if self.address == logical.to_string_lossy() {
            self.address = self
                .effective_folder()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
    }

    /// Plain PDF failures remain with their established password and empty-book paths.
    pub(crate) fn route_pdf_open_failure(
        &mut self,
        owner: OpenRequestOwner,
        logical: &Path,
        failure: PdfOpenFailure,

        restore_intent: crate::app::StartupListIntent,
    ) -> PdfOpenFailureRoute {
        self.route_pdf_open_failure_with_continuation(
            EpubOpenContinuation::Direct {
                owner,
                restore_intent,
            },
            logical,
            failure,
        )
    }

    pub(crate) fn route_staged_epub_open_failure(
        &mut self,
        context: ViewerContextId,
        request_id: u64,
        logical: &Path,
        failure: PdfOpenFailure,
    ) -> PdfOpenFailureRoute {
        self.route_pdf_open_failure_with_continuation(
            EpubOpenContinuation::StagedHistory {
                context,
                request_id,
            },
            logical,
            failure,
        )
    }

    fn route_pdf_open_failure_with_continuation(
        &mut self,
        continuation: EpubOpenContinuation,
        logical: &Path,
        failure: PdfOpenFailure,
    ) -> PdfOpenFailureRoute {
        match failure {
            PdfOpenFailure::NotConverted => {
                if self.settings.epub_file_handling_ignores_epub() {
                    self.show_feedback_warning("設定により変換が必要な本を無視しています".into());
                    if matches!(continuation, EpubOpenContinuation::Direct { .. }) {
                        self.restore_address_after_epub_open_aborted(logical);
                    }
                    return PdfOpenFailureRoute::Handled;
                }
                let Ok(cancel) = CancelToken::new() else {
                    self.show_feedback_warning("EPUB の変換を開始できませんでした".into());
                    if matches!(continuation, EpubOpenContinuation::Direct { .. }) {
                        self.restore_address_after_epub_open_aborted(logical);
                    }
                    return PdfOpenFailureRoute::Handled;
                };
                let (_, rx) = mpsc::channel();
                let src_owner = match crate::pdf_loader::LeasedEpubPath::try_new(logical.to_owned())
                {
                    Ok(owner) => owner,
                    Err(reason) => {
                        self.show_open_admission_refusal(reason.into());
                        return PdfOpenFailureRoute::Handled;
                    }
                };
                let mut state = Box::new(EpubConvertState {
                    src_path: logical.to_owned(),
                    src_owner,
                    continuation,
                    surface_generation: self.top_level_grid_view.generation(),
                    smart_transition_sequence: self.smart_folder_transition_sequence,
                    open_restore: EpubOpenRestore {
                        logical: logical.to_owned(),
                        address_before: None,
                        adoption: None,
                    },
                    deferred_fullscreen: None,
                    phase: EpubConvertPhase::Scanning,
                    suppress_confirm_next_time: false,
                    cancel,
                    rx,
                });
                let started = if self.settings.epub_convert_suppresses_confirm() {
                    start_convert(&mut state, self.idle_file_activity())
                } else {
                    start_inspect(&mut state)
                };
                if let Err(message) = started {
                    state.phase = EpubConvertPhase::Error(message);
                }
                self.replace_epub_convert_state(state);
                PdfOpenFailureRoute::ConversionDialogOpened
            }
            PdfOpenFailure::EpubUnavailable(reason) => {
                self.show_feedback_warning(format!("EPUB 変換が無効です: {reason}"));
                if matches!(continuation, EpubOpenContinuation::Direct { .. }) {
                    self.restore_address_after_epub_open_aborted(logical);
                }
                PdfOpenFailureRoute::Handled
            }
            PdfOpenFailure::PasswordRequired | PdfOpenFailure::Other(_) => {
                PdfOpenFailureRoute::Unhandled
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn epub_convert_dialog_visible(&self) -> bool {
        self.epub_convert.is_some()
    }

    pub(crate) fn restore_epub_open(&mut self, restore: EpubOpenRestore) {
        if let Some(address) = restore.address_before {
            self.address = address;
            self.update_global_search_address();
        } else {
            self.restore_address_after_epub_open_aborted(&restore.logical);
        }
    }

    pub(crate) fn finish_epub_convert(&mut self, exit: EpubConvertExit) {
        let Some(mut state) = self.epub_convert.take() else {
            return;
        };
        let had_deferred = state.retire_fullscreen_reopen();
        let continuation = state.continuation.clone();
        let restore = std::mem::replace(
            &mut state.open_restore,
            EpubOpenRestore {
                logical: state.src_path.clone(),
                address_before: None,
                adoption: None,
            },
        );
        drop(state);
        match &continuation {
            EpubOpenContinuation::Direct { owner, .. } => {
                self.abort_smart_archive_open_for_owner(owner);
            }
            EpubOpenContinuation::StagedHistory {
                context,
                request_id,
            } => {
                self.abort_staged_history_epub_conversion(*context, *request_id);
            }
        }
        if had_deferred {
            if matches!(exit, EpubConvertExit::Abort | EpubConvertExit::Parked) {
                self.finish_visible_container_fs_nav_failed();
            }
            // Archive conversion uses this same terminal path. No replacement conversion or
            // pane scan explicitly takes over the old fullscreen navigation lock.
            self.release_fs_nav_lock();
        }
        match exit {
            EpubConvertExit::Abort | EpubConvertExit::Parked => {
                if matches!(continuation, EpubOpenContinuation::Direct { .. }) {
                    self.restore_epub_open(restore);
                }
            }
            EpubConvertExit::Superseded => {}
        }
    }

    fn replace_epub_convert_state(&mut self, state: Box<EpubConvertState>) {
        // A different open cannot be admitted while the modal owns the current conversion.
        // This terminal only rejects a stale same-owner child completion.
        self.finish_epub_convert(EpubConvertExit::Superseded);
        self.epub_convert = Some(state);
    }

    fn finish_epub_conversion_open(
        &mut self,
        mut state: Box<EpubConvertState>,
        path: PathBuf,
        saved_sibling: bool,
        user_data_errors: Vec<String>,
    ) {
        let continuation = state.continuation.clone();
        if !self.epub_conversion_owner_is_current(&state) {
            self.epub_convert = Some(state);
            self.finish_epub_convert(EpubConvertExit::Superseded);
            return;
        }
        let restore = std::mem::replace(
            &mut state.open_restore,
            EpubOpenRestore {
                logical: state.src_path.clone(),
                address_before: None,
                adoption: None,
            },
        );
        let deferred = state.deferred_fullscreen.take();
        let source = state.src_path.clone();
        let _source_owner = state.src_owner.clone();
        drop(state);
        if !user_data_errors.is_empty() {
            self.show_feedback_warning(format!(
                "PDF は保存されましたが、一部の設定を引き継げませんでした: {}",
                user_data_errors.join("; ")
            ));
        }
        if let EpubOpenContinuation::StagedHistory {
            context,
            request_id,
        } = continuation
        {
            self.complete_staged_history_epub_conversion(
                context,
                request_id,
                &source,
                path,
                saved_sibling,
            );
            return;
        }
        let EpubOpenContinuation::Direct {
            mut owner,
            mut restore_intent,
        } = continuation
        else {
            unreachable!()
        };
        if saved_sibling {
            restore_intent.clear_origin_page();
        }
        if saved_sibling && let OpenRequestOwner::CollectionGridPhysical(collection) = &mut owner {
            collection.target_path = path.clone();
        }
        if matches!(
            &owner,
            OpenRequestOwner::MainGridArchive(intent)
                if matches!(intent.smart_folder_owner, crate::app::SmartGridArchiveOwner::Transition(_))
        ) {
            if saved_sibling {
                let _ = self.supply_smart_saved_epub_pdf(&source, &path, &owner);
            } else {
                let _ = self.supply_smart_epub_conversion(&path, &owner);
            }
            if deferred.is_some() {
                self.release_fs_nav_lock();
            }
            return;
        }
        let reopened = matches!(
            self.load_pdf_as_folder_owned_with_restore(
                path.clone(),
                owner.clone(),
                restore_intent.clone(),
                Some(restore),
            ),
            crate::app::FolderOpenOutcome::Loaded
        );
        if reopened
            && let Some(pending) = self.pdf_enumerate_pending.as_deref_mut()
            && crate::folder_tree::path_eq(&pending.0, &path)
            && pending.3.as_ref() == &owner
        {
            if deferred.is_some() {
                self.fs_nav_after_pdf_enumerate = deferred;
            }
        } else if deferred.is_some() {
            self.release_fs_nav_lock();
        }
    }

    /// Called once after the new conversion's continuation/adoption is installed.
    /// Thread startup can fail before that handoff, so it cannot foreground earlier.
    pub(crate) fn foreground_new_epub_conversion_error(&mut self, ctx: &egui::Context) {
        let adoption = self
            .epub_convert
            .as_ref()
            .filter(|state| {
                state.phase.waits_for_error_response()
                    && self.epub_conversion_owner_is_current(state)
            })
            .and_then(|state| self.epub_conversion_viewer_adoption(state));
        self.foreground_external_view_error(adoption, crate::app::MainContextDialog::Document, ctx);
    }

    pub(crate) fn show_epub_convert_dialog(&mut self, ctx: &egui::Context) {
        if self
            .epub_convert
            .as_ref()
            .is_some_and(|state| !self.epub_conversion_owner_is_current(state))
        {
            self.finish_epub_convert(EpubConvertExit::Superseded);
            return;
        }
        let Some(mut state) = self.epub_convert.take() else {
            return;
        };
        let was_error = state.phase.waits_for_error_response();
        loop {
            match state.rx.try_recv() {
                Ok(EpubConvertMsg::InspectDone(Ok(summary))) => {
                    state.phase = EpubConvertPhase::Confirm(summary);
                    self.foreground_main_context_dialog(
                        crate::app::MainContextDialog::Document,
                        ctx,
                    );
                }
                Ok(EpubConvertMsg::InspectDone(Err(error))) => {
                    state.phase = EpubConvertPhase::Error(error_message(&error));
                }
                Ok(EpubConvertMsg::Progress(progress)) => {
                    state.phase = match state.phase {
                        EpubConvertPhase::Saving(_) => EpubConvertPhase::Saving(Some(progress)),
                        _ => EpubConvertPhase::Converting(Some(progress)),
                    };
                }
                Ok(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Stale))) => {
                    state.phase = EpubConvertPhase::Stale;
                }
                Ok(EpubConvertMsg::ConvertDone(Ok(
                    PublishOutcome::Published | PublishOutcome::Adopted(_),
                ))) => {
                    let path = state.src_path.clone();
                    self.finish_epub_conversion_open(state, path, false, Vec::new());
                    return;
                }
                Ok(EpubConvertMsg::SaveDone(Ok(saved))) => {
                    self.apply_epub_saved_metadata(saved.metadata);
                    self.finish_epub_conversion_open(
                        state,
                        saved.path,
                        true,
                        saved.user_data_errors,
                    );
                    return;
                }
                Ok(EpubConvertMsg::SaveDone(Err(error))) => {
                    state.phase = EpubConvertPhase::SaveError(format!(
                        "PDF を保存できませんでした: {}。『変換して開く』をお試しください",
                        error_message(&error)
                    ));
                }
                Ok(EpubConvertMsg::ConvertDone(Err(error))) => {
                    state.phase = EpubConvertPhase::Error(error_message(&error));
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if matches!(
                        state.phase,
                        EpubConvertPhase::Scanning
                            | EpubConvertPhase::Converting(_)
                            | EpubConvertPhase::Saving(_)
                    ) {
                        state.phase = EpubConvertPhase::Error("EPUB の処理が中断されました".into());
                    }
                    break;
                }
            }
        }

        if !was_error && state.phase.waits_for_error_response() {
            self.foreground_external_view_error(
                self.epub_conversion_viewer_adoption(&state),
                crate::app::MainContextDialog::Document,
                ctx,
            );
        }

        let mut close = false;
        let mut convert = false;
        let mut save = false;
        // Receiving and adopting worker results belongs to the owner, regardless of
        // which viewport services it. Only drawing and input use the destination.
        if self.document_dialog_draws_in(ctx) {
            let escape = self.dialog_escape_pressed(ctx);
            let enter = self.dialog_enter_pressed(ctx);
            let mut open = true;
            let name = state
                .src_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("EPUB");
            egui::Window::new("EPUB を PDF に変換").drag_area(egui::WindowDrag::Anywhere)
                .id(egui::Id::unique("epub_convert_dialog"))
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
                .show(ctx, |ui| {
                    ui.set_min_width(400.0);
                    ui.label(name);
                    match &state.phase {
                        EpubConvertPhase::Scanning => { ui.label("本の内容を確認しています..."); }
                        EpubConvertPhase::Confirm(_) | EpubConvertPhase::Converting(_) | EpubConvertPhase::Saving(_) => {
                            let summary = if let EpubConvertPhase::Confirm(summary) = &state.phase { Some(summary) } else { None };
                            let confirming = summary.is_some();
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let sample = epub_confirmation_line("mixed", "", 999999);
                            // The progress takes the place of the summary, so every row below stays put.
                            let summary_height = ui.painter().layout(sample, font, ui.visuals().text_color(), ui.available_width()).size().y
                                .max(ui.spacing().interact_size.y);
                            ui.allocate_ui(egui::vec2(ui.available_width(), summary_height), |ui| {
                                ui.set_min_height(summary_height);
                                match &state.phase {
                                    EpubConvertPhase::Confirm(summary) => {
                                        ui.label(epub_confirmation_line(&summary.layout, &summary.direction, summary.spine_count));
                                    }
                                    EpubConvertPhase::Converting(progress) | EpubConvertPhase::Saving(progress) => {
                                        if let Some(progress) = progress {
                                            ui.add(egui::ProgressBar::new(progress_fraction(progress)).text(progress_label(progress)));
                                        } else {
                                            ui.label(if matches!(state.phase, EpubConvertPhase::Saving(_)) { "PDF の保存を準備しています..." } else { "変換を準備しています..." });
                                        }
                                    }
                                    _ => {}
                                }
                            });
                            ui.add_enabled(confirming, egui::Checkbox::new(&mut state.suppress_confirm_next_time, "次回から表示しない"));
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui.add_enabled(confirming, egui::Button::new("変換して開く")).clicked() || (confirming && enter) { convert = true; }
                                if let Some(summary) = summary {
                                    if save_pdf_button(ui, summary).clicked() { save = true; }
                                } else {
                                    ui.add_enabled(false, egui::Button::new("PDF ファイルとして保存して開く"));
                                }
                                if ui.button("キャンセル").clicked() { close = true; }
                            });
                            let note_height = super::text_row_height(ui.ctx(), &egui::TextStyle::Body);
                            ui.allocate_ui(egui::vec2(ui.available_width(), note_height), |ui| {
                                ui.set_min_height(note_height);
                                if summary.is_some_and(|summary| summary.sibling_pdf_exists) {
                                    ui.weak("同じ名前の PDF があるため保存できません");
                                }
                            });
                        }
                        EpubConvertPhase::Stale => {
                            ui.label("変換中に EPUB ファイルが変更されました。もう一度変換してください。");
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui.button("再試行").clicked() { convert = true; }
                                if ui.button("閉じる").clicked() { close = true; }
                            });
                        }
                        EpubConvertPhase::Error(message) => {
                            ui.colored_label(ui.visuals().error_fg_color, message);
                            if ui.button("閉じる").clicked() { close = true; }
                        }
                        EpubConvertPhase::SaveError(message) => {
                            ui.colored_label(ui.visuals().error_fg_color, message);
                            ui.horizontal(|ui| {
                                if ui.button("変換して開く").clicked() { convert = true; }
                                if ui.button("閉じる").clicked() { close = true; }
                            });
                        }
                    }
                });
            close |= !open || escape;
        }
        if convert || save {
            apply_epub_suppress_confirm_choice(
                &mut self.settings,
                state.suppress_confirm_next_time,
            );
        }
        if convert && let Err(message) = start_convert(&mut state, self.idle_file_activity()) {
            state.phase = EpubConvertPhase::Error(message);
            self.foreground_external_view_error(
                self.epub_conversion_viewer_adoption(&state),
                crate::app::MainContextDialog::Document,
                ctx,
            );
        }
        if save && let Err(message) = start_save(&mut state, self.idle_file_activity()) {
            state.phase = EpubConvertPhase::SaveError(message);
            self.foreground_external_view_error(
                self.epub_conversion_viewer_adoption(&state),
                crate::app::MainContextDialog::Document,
                ctx,
            );
        }
        if close {
            let error_close = state.phase.waits_for_error_response();
            let terminal_adoption = self.epub_conversion_viewer_adoption(&state);
            self.epub_convert = Some(state);
            self.finish_epub_convert(EpubConvertExit::Abort);
            #[cfg(windows)]
            if let Some(adoption) = terminal_adoption {
                if error_close {
                    self.foreground_external_view_error_terminal(adoption, ctx);
                } else {
                    self.foreground_external_view_terminal(adoption, ctx);
                }
            }
            #[cfg(not(windows))]
            let _ = (terminal_adoption, error_close);
        } else {
            if matches!(
                state.phase,
                EpubConvertPhase::Scanning
                    | EpubConvertPhase::Converting(_)
                    | EpubConvertPhase::Saving(_)
            ) {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            self.epub_convert = Some(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // PDF rendering/publication are omitted; exercise the actual shared worker tail.
    fn section1761_copy_saved_metadata(data_dir: &Path, source: &Path) -> epub_convert::SavedPdf {
        let saved = epub_convert::copy_saved_pdf_metadata(
            data_dir,
            source,
            source.with_extension("pdf"),
            false,
        );
        assert!(
            saved.user_data_errors.is_empty(),
            "{:?}",
            saved.user_data_errors
        );
        saved
    }

    fn section1761_seed_rotation(app: &mut App, source: &Path) -> String {
        let key = format!("{}::page_1", crate::adjustment_db::normalize_path(source));
        app.rotation_db
            .as_ref()
            .unwrap()
            .set_key(&key, crate::rotation_db::Rotation::Cw90)
            .unwrap();
        app.update_rotation_page_owner([(key.clone(), crate::rotation_db::Rotation::Cw90)]);
        key
    }

    fn section1761_assert_copied_rotation_visible(app: &mut App, destination: PathBuf) {
        let key = format!(
            "{}::page_1",
            crate::adjustment_db::normalize_path(&destination)
        );
        assert_eq!(
            app.rotation_db.as_ref().unwrap().get_key(&key),
            Some(crate::rotation_db::Rotation::Cw90),
            "the real worker helper committed the destination rotation"
        );
        app.items = vec![crate::grid_item::GridItem::PdfFile(destination)];
        assert_eq!(
            (
                app.rotation_for_page_key(&key),
                app.grid_edit_badges(0).rotation
            ),
            (crate::rotation_db::Rotation::Cw90, true),
            "a committed copied rotation must reach the memory-only cover and badge owner"
        );
    }

    #[test]
    fn section1761_single_save_completion_adopts_committed_rotation() {
        let mut app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("single.epub");
        section1761_seed_rotation(&mut app, &source);
        let data_dir = app.tmp.path().to_path_buf();
        let worker_source = source.clone();
        let epoch = crate::page_edit_write_epoch::TestEpochScope::capture().unwrap();
        let saved = std::thread::spawn(move || {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::enter(epoch);
            section1761_copy_saved_metadata(&data_dir, &worker_source)
        })
        .join()
        .unwrap();
        let destination = saved.path.clone();
        app.epub_convert = Some(EpubConvertState::saved_for_test(
            source,
            OpenRequestOwner::Navigation,
            saved,
            0,
            0,
            crate::app::StartupListIntent::PageContinuation,
        ));
        egui::Context::default()
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(app.epub_convert.is_none());
        assert!(
            app.pdf_enumerate_pending
                .as_deref()
                .is_some_and(|pending| pending.0 == destination),
            "the real SaveDone handler accepted and opened the saved PDF"
        );
        section1761_assert_copied_rotation_visible(&mut app, destination);
    }

    #[test]
    fn section1761_readback_failure_warns_and_opens_without_replacing_owner() {
        let mut app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("failed_read.epub");
        let destination = source.with_extension("pdf");
        let key = crate::edit_source::page_key_for_pdf(&destination, 1);
        app.update_rotation_page_owner([(key.clone(), crate::rotation_db::Rotation::Cw270)]);
        let data = app.tmp.path().to_path_buf();
        // The worker's actual readback fails after the copy tail, rather than a hand-built report.
        rusqlite::Connection::open(data.join("rotation.db"))
            .unwrap()
            .execute_batch("DROP TABLE rotations")
            .unwrap();
        let epoch = crate::page_edit_write_epoch::TestEpochScope::capture().unwrap();
        let worker_source = source.clone();
        let saved = std::thread::spawn(move || {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::enter(epoch);
            epub_convert::copy_saved_pdf_metadata(
                &data,
                &worker_source,
                worker_source.with_extension("pdf"),
                false,
            )
        })
        .join()
        .unwrap();
        assert!(saved.metadata.presence.is_err());
        app.epub_convert = Some(EpubConvertState::saved_for_test(
            source,
            OpenRequestOwner::Navigation,
            saved,
            0,
            0,
            crate::app::StartupListIntent::PageContinuation,
        ));
        egui::Context::default()
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert_eq!(
            app.rotation_for_page_key(&key),
            crate::rotation_db::Rotation::Cw270
        );
        assert!(
            app.pdf_enumerate_pending
                .as_deref()
                .is_some_and(|pending| pending.0 == destination)
        );
        assert!(app.feedback_toasts_for_test.iter().any(|(text, kind)| {
            text.contains("一部の設定を引き継げませんでした")
                && *kind == crate::feedback::FeedbackKind::Warning
        }));
    }

    #[test]
    fn section1761_replaced_dialog_late_copy_defers_memory_adoption() {
        let mut app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("replaced.epub");
        section1761_seed_rotation(&mut app, &source);
        let (mut state, tx, cancel) = fake_state(EpubConvertPhase::Saving(None));
        state.src_path = source.clone();
        state.src_owner = crate::pdf_loader::LeasedEpubPath::try_new(source.clone()).unwrap();
        app.epub_convert = Some(state);
        let data_dir = app.tmp.path().to_path_buf();
        let worker_source = source.clone();
        let (release, wait) = mpsc::channel();
        let epoch = crate::page_edit_write_epoch::TestEpochScope::capture().unwrap();
        let worker = std::thread::spawn(move || {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::enter(epoch);
            wait.recv().unwrap();
            // The actual post-publication copy accepts no CancelToken: retiring
            // the dialog cannot prevent this already-published worker tail.
            let saved = section1761_copy_saved_metadata(&data_dir, &worker_source);
            let mut logged = None;
            let sent = send_save_done_with_log(&tx, Ok(saved), |message| logged = Some(message));
            (!sent, logged)
        });
        let (replacement, _replacement_tx, _) = fake_state(EpubConvertPhase::Scanning);
        app.replace_epub_convert_state(replacement);
        assert!(cancel.is_cancelled());
        release.send(()).unwrap();
        let (not_received, logged) = worker.join().unwrap();
        assert!(not_received, "the old dialog receiver was retired");
        let logged = logged.expect("send failure must log deferred display adoption");
        assert!(logged.as_str().contains("次回起動時"));
        assert!(
            logged
                .as_str()
                .contains(crate::safe_format!("{}", source.with_extension("pdf")).as_str())
        );
        egui::Context::default()
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(matches!(
            app.epub_convert.as_ref().map(|state| &state.phase),
            Some(EpubConvertPhase::Scanning)
        ));
        let key = format!(
            "{}::page_1",
            crate::adjustment_db::normalize_path(&source.with_extension("pdf"))
        );
        assert_eq!(
            app.rotation_db.as_ref().unwrap().get_key(&key),
            Some(crate::rotation_db::Rotation::Cw90)
        );
        assert_eq!(
            app.rotation_for_page_key(&key),
            crate::rotation_db::Rotation::None
        );
        // R4 user decision: the receiver is gone; the worker logs deferred RAM adoption.
    }

    #[test]
    fn epub_do_not_ask_again_changes_only_epub_policy() {
        let app = crate::app::setup_app_for_test();
        let mut settings = (*app.settings).clone();
        settings.set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        apply_epub_suppress_confirm_choice(&mut settings, false);
        assert_eq!(
            settings.epub_file_handling,
            crate::settings::EpubFileHandling::Ask
        );
        apply_epub_suppress_confirm_choice(&mut settings, true);
        assert_eq!(
            settings.epub_file_handling,
            crate::settings::EpubFileHandling::Convert
        );
        assert_eq!(
            settings.archive_file_handling,
            crate::settings::ArchiveFileHandling::Ask
        );
        assert_eq!(
            crate::settings::Settings::load().epub_file_handling,
            crate::settings::EpubFileHandling::Convert
        );
    }

    fn fake_state(
        phase: EpubConvertPhase,
    ) -> (
        Box<EpubConvertState>,
        mpsc::Sender<EpubConvertMsg>,
        CancelToken,
    ) {
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new().unwrap();
        (
            Box::new(EpubConvertState {
                src_path: PathBuf::from("C:/books/book.epub"),
                src_owner: crate::pdf_loader::LeasedEpubPath::try_new(PathBuf::from(
                    "C:/books/book.epub",
                ))
                .unwrap(),
                continuation: EpubOpenContinuation::Direct {
                    owner: OpenRequestOwner::Navigation,
                    restore_intent: crate::app::StartupListIntent::PageContinuation,
                },
                surface_generation: 0,
                smart_transition_sequence: 0,
                open_restore: EpubOpenRestore {
                    logical: PathBuf::from("C:/books/book.epub"),
                    address_before: None,
                    adoption: None,
                },
                deferred_fullscreen: None,
                phase,
                suppress_confirm_next_time: false,
                cancel: cancel.clone(),
                rx,
            }),
            tx,
            cancel,
        )
    }

    #[test]
    fn convert_mode_scanning_keeps_visible_modal_and_input_owner() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.epub_file_handling = crate::settings::EpubFileHandling::Convert;
        let (state, _sender, _cancel) = fake_state(EpubConvertPhase::Scanning);
        let allocation = std::ptr::from_ref(state.as_ref());
        app.epub_convert = Some(state);
        assert!(app.epub_convert_dialog_visible());
        assert_eq!(app.modal_dialog_block_reason(), Some("epub_convert"));
        let output = crate::test_ui::headless_paint_output(egui::Context::default().run_pass(
            Default::default(),
            |ctx| {
                app.show_epub_convert_dialog(ctx);
            },
        ));
        assert!(!output.shapes.is_empty());
        assert_eq!(
            std::ptr::from_ref(app.epub_convert.as_deref().unwrap()),
            allocation,
            "dialog polling must retain the conversion allocation"
        );
    }

    #[test]
    fn every_conversion_phase_keeps_visible_modal_in_ask_and_convert_modes() {
        let phases = || {
            vec![
                EpubConvertPhase::Scanning,
                EpubConvertPhase::Confirm(EpubInspectSummary {
                    layout: "fixed".into(),
                    direction: "ltr".into(),
                    spine_count: 1,
                    sibling_pdf_exists: false,
                }),
                EpubConvertPhase::Converting(None),
                EpubConvertPhase::Saving(None),
                EpubConvertPhase::Stale,
                EpubConvertPhase::Error("failure".into()),
                EpubConvertPhase::SaveError("failure".into()),
            ]
        };
        for handling in [
            crate::settings::EpubFileHandling::Ask,
            crate::settings::EpubFileHandling::Convert,
        ] {
            for phase in phases() {
                let mut app = crate::app::setup_app_for_test();
                app.settings.epub_file_handling = handling;
                let (state, _sender, _cancel) = fake_state(phase);
                app.epub_convert = Some(state);
                assert!(app.epub_convert_dialog_visible());
                assert_eq!(app.modal_dialog_block_reason(), Some("epub_convert"));
                let output = crate::test_ui::headless_paint_output(
                    egui::Context::default().run_pass(Default::default(), |ctx| {
                        app.show_epub_convert_dialog(ctx);
                    }),
                );
                assert!(!output.shapes.is_empty());
                assert_eq!(app.modal_dialog_block_reason(), Some("epub_convert"));
            }
        }
    }

    #[test]
    fn fake_worker_drives_epub_dialog_progress_stale_and_inspect_error() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (state, tx, cancel) = fake_state(EpubConvertPhase::Converting(None));
        app.epub_convert = Some(state);
        tx.send(EpubConvertMsg::Progress(ConvertProgress {
            phase: epub_convert::Phase::Print,
            done: 2,
            total: 4,
            pages: Some(12),
        }))
        .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(matches!(
            app.epub_convert.as_ref().map(|state| &state.phase),
            Some(EpubConvertPhase::Converting(Some(progress))) if progress.done == 2
        ));
        tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Stale)))
            .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(matches!(
            app.epub_convert.as_ref().map(|state| &state.phase),
            Some(EpubConvertPhase::Stale)
        ));
        app.epub_convert = None;
        assert!(cancel.is_cancelled());

        let (state, tx, _) = fake_state(EpubConvertPhase::Scanning);
        app.epub_convert = Some(state);
        tx.send(EpubConvertMsg::InspectDone(Err(EpubConvertError::Drm)))
            .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(matches!(
            app.epub_convert.as_ref().map(|state| &state.phase),
            Some(EpubConvertPhase::Error(message)) if message.contains("保護")
        ));
    }

    #[test]
    fn epub_inspect_default_direction_dialog_says_unspecified() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (state, tx, _) = fake_state(EpubConvertPhase::Scanning);
        app.epub_convert = Some(state);
        tx.send(EpubConvertMsg::InspectDone(Ok(EpubInspectSummary {
            layout: "fixed".into(),
            direction: "default".into(),
            spine_count: 7,
            sibling_pdf_exists: false,
        })))
        .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        let output = crate::test_ui::headless_paint_output(
            ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx)),
        );
        let mut text = String::new();
        let mut stack: Vec<&egui::epaint::Shape> =
            output.shapes.iter().map(|shape| &shape.shape).collect();
        while let Some(shape) = stack.pop() {
            match shape {
                egui::epaint::Shape::Text(shape) => text.push_str(shape.galley.text()),
                egui::epaint::Shape::Vec(shapes) => stack.extend(shapes.iter()),
                _ => {}
            }
        }
        assert!(text.contains("指定なし"), "{text}");
        assert!(!text.contains("左開き"), "{text}");

        output.drop_without_applying_deltas();
    }

    #[test]
    fn epub_convert_dialog_print_progress_shows_page_count() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (state, tx, _) = fake_state(EpubConvertPhase::Converting(None));
        app.epub_convert = Some(state);
        tx.send(EpubConvertMsg::Progress(ConvertProgress {
            phase: epub_convert::Phase::Print,
            done: 2,
            total: 4,
            pages: Some(17),
        }))
        .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        let Some(EpubConvertPhase::Converting(Some(progress))) =
            app.epub_convert.as_ref().map(|state| &state.phase)
        else {
            panic!("progress was not adopted by the dialog");
        };
        assert_eq!(
            (progress.done, progress.total, progress.pages),
            (2, 4, Some(17))
        );
        assert_eq!(progress_fraction(progress), 0.5);
        let output = crate::test_ui::headless_paint_output(
            ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx)),
        );
        let mut text = String::new();
        let mut stack: Vec<&egui::epaint::Shape> =
            output.shapes.iter().map(|shape| &shape.shape).collect();
        while let Some(shape) = stack.pop() {
            match shape {
                egui::epaint::Shape::Text(shape) => text.push_str(shape.galley.text()),
                egui::epaint::Shape::Vec(shapes) => stack.extend(shapes.iter()),
                _ => {}
            }
        }
        assert!(text.contains("ページを変換中 (17 ページ)"), "{text}");

        output.drop_without_applying_deltas();
    }

    #[test]
    fn fake_worker_publication_reopens_logical_epub_with_same_owner() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (mut state, tx, _) = fake_state(EpubConvertPhase::Converting(None));
        let source = state.src_path.clone();
        let EpubOpenContinuation::Direct { owner, .. } = state.continuation.clone() else {
            unreachable!()
        };
        state.deferred_fullscreen = Some(crate::app::DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: crate::app::HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: crate::app::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
            position: (false).into(),
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        });
        app.fs_nav_locked_gen = Some(7);
        app.epub_convert = Some(state);
        tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Published)))
            .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(app.epub_convert.is_none());
        assert!(
            app.pdf_enumerate_pending
                .as_deref()
                .is_some_and(|pending| { pending.0 == source && pending.3.as_ref() == &owner })
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_some());
        assert_eq!(app.fs_nav_locked_gen, Some(7));
        assert!(matches!(
            &app.pdf_enumerate_pending.as_deref().unwrap().5,
            crate::app::PdfOpenPhase::ColdCandidate {
                restore_intent: crate::app::StartupListIntent::PageContinuation,
                ..
            }
        ));
    }

    #[test]
    fn origin1345_epub_saved_sibling_drops_only_origin_page_while_conversion_keeps_it() {
        use crate::app::{OriginPageTarget, StartupListIntent};
        for saved_sibling in [false, true] {
            for recorded in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                let (mut state, tx, _) = fake_state(EpubConvertPhase::Saving(None));
                let source = state.src_path.clone();
                let cursor = crate::settings::ListCursorHint {
                    name: "previous.jpg".into(),
                    rows_above: Some(2),
                };
                let origin_page = recorded.then(|| OriginPageTarget {
                    request_id: 1345,
                    origin: crate::book_page_origin::PageOrigin::DocumentPage {
                        document: source.clone(),
                        page: 8,
                    },
                });
                let target = crate::settings::StartupListTarget::PhysicalList {
                    logical_path: source.clone(),
                    zip_prefix: None,
                };
                state.continuation = EpubOpenContinuation::Direct {
                    owner: OpenRequestOwner::Navigation,
                    restore_intent: StartupListIntent::RestoreList {
                        target: target.clone(),
                        cursor: Some(cursor.clone()),
                        origin_page: origin_page.clone(),
                    },
                };
                app.epub_convert = Some(state);
                if saved_sibling {
                    tx.send(EpubConvertMsg::SaveDone(Ok(epub_convert::SavedPdf {
                        path: source.with_extension("pdf"),
                        reused_cache: false,
                        user_data_errors: Vec::new(),
                        metadata: Default::default(),
                    })))
                    .unwrap();
                } else {
                    tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Published)))
                        .unwrap();
                }
                egui::Context::default()
                    .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
                    .drop_without_applying_deltas();
                let phase = &app
                    .pdf_enumerate_pending
                    .as_deref()
                    .expect("saved or converted PDF reading")
                    .5;
                let crate::app::PdfOpenPhase::ColdCandidate { restore_intent, .. } = phase else {
                    panic!("cold PDF");
                };
                assert_eq!(
                    restore_intent,
                    &StartupListIntent::RestoreList {
                        target,
                        cursor: Some(cursor),
                        origin_page: if saved_sibling { None } else { origin_page }
                    }
                );
            }
        }
    }

    #[test]
    fn sibling_save_result_opens_pdf_with_original_owner_and_fullscreen_handover() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (mut state, tx, _) = fake_state(EpubConvertPhase::Saving(None));
        let pdf = state.src_path.with_extension("pdf");
        let EpubOpenContinuation::Direct { owner, .. } = state.continuation.clone() else {
            unreachable!()
        };
        state.deferred_fullscreen = Some(crate::app::DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: crate::app::HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: crate::app::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
            position: (false).into(),
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        });
        app.fs_nav_locked_gen = Some(7);
        app.epub_convert = Some(state);
        tx.send(EpubConvertMsg::SaveDone(Ok(epub_convert::SavedPdf {
            path: pdf.clone(),
            reused_cache: false,
            user_data_errors: Vec::new(),
            metadata: Default::default(),
        })))
        .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(app.epub_convert.is_none());
        assert!(
            app.pdf_enumerate_pending
                .as_deref()
                .is_some_and(|pending| pending.0 == pdf && pending.3.as_ref() == &owner)
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_some());
        assert!(matches!(
            &app.pdf_enumerate_pending.as_deref().unwrap().5,
            crate::app::PdfOpenPhase::ColdCandidate {
                restore_intent: crate::app::StartupListIntent::PageContinuation,
                ..
            }
        ));
    }

    #[cfg(windows)]
    #[test]
    fn startup_notices_epub_backend_close_retires_only_reopen_before_late_completion() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (mut state, tx, cancel) = fake_state(EpubConvertPhase::Converting(None));
        state.deferred_fullscreen = Some(crate::app::DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: crate::app::HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: crate::app::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
            position: (false).into(),
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        });
        app.epub_convert = Some(state);
        app.show_whats_new = true;
        app.show_mouse_nav_migration_prompt = false;
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id_for_test(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
        let viewport_id = app.fullscreen_viewport_id();
        ctx.set_embed_viewports(false);
        ctx.run_ui(Default::default(), |_| {
            ctx.show_viewport_deferred(viewport_id, egui::ViewportBuilder::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        let mut input = egui::RawInput {
            viewport_id,
            ..Default::default()
        };
        input.viewports.insert(viewport_id, Default::default());
        ctx.run_pass(input, |ctx| {
            app.capture_current_detached_viewport_registration(ctx)
        })
        .drop_without_applying_deltas();
        assert!(matches!(
            eframe::App::on_viewport_close_requested(&mut *app, &ctx, viewport_id),
            eframe::ViewportCloseResponse::RetirementTransferred
        ));
        assert!(
            app.epub_convert
                .as_ref()
                .unwrap()
                .deferred_fullscreen
                .is_none()
        );
        assert!(!cancel.is_cancelled());
        assert!(app.whats_new_visible());
        tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Published)))
            .unwrap();
        ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(app.epub_convert.is_none());
        assert!(
            app.pdf_enumerate_pending.is_some(),
            "conversion still adopts its list"
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
        assert!(app.fullscreen_idx.is_none());
        assert!(app.whats_new_visible());
    }

    #[cfg(windows)]
    #[test]
    fn startup_notices_epub_settings_close_keeps_conversion_but_retires_late_reopen() {
        for embedded in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let (mut state, tx, cancel) = fake_state(EpubConvertPhase::Converting(None));
            state.deferred_fullscreen = Some(crate::app::DeferredFsReopen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                history_trigger: crate::app::HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: crate::app::DeferredFsTarget::First(
                    crate::app::ArchiveBookEntry::Activation,
                ),
                position: (false).into(),
                from_explicit_open: false,
                preserve_after_password_prompt: false,
            });
            app.epub_convert = Some(state);
            app.show_whats_new = true;
            app.show_mouse_nav_migration_prompt = false;
            app.native_video_in_window_active = embedded;
            app.viewer_presentation = if embedded {
                crate::app::ViewerPresentation::MainWindow
            } else {
                crate::app::ViewerPresentation::Fullscreen
            };
            app.fs_viewport_output = app.shown_viewport_fixture_output(app.viewer_presentation);
            assert!(!app.whats_new_visible());
            let scale = app.settings.ui_scale_factor + 0.25;
            app.set_ui_scale_factor(&ctx, scale);
            assert!(
                app.epub_convert
                    .as_ref()
                    .unwrap()
                    .deferred_fullscreen
                    .is_none()
            );
            assert!(!cancel.is_cancelled());
            assert!(app.whats_new_visible());
            tx.send(EpubConvertMsg::ConvertDone(Ok(PublishOutcome::Published)))
                .unwrap();
            ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
                .drop_without_applying_deltas();
            assert!(
                app.pdf_enumerate_pending.is_some(),
                "list adoption continues"
            );
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            assert!(app.fullscreen_idx.is_none());
            assert!(app.whats_new_visible());
        }
    }

    #[test]
    fn inspect_same_name_pdf_shows_disabled_save_reason() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (state, tx, _) = fake_state(EpubConvertPhase::Scanning);
        app.epub_convert = Some(state);
        let summary = EpubInspectSummary {
            layout: "fixed".into(),
            direction: "ltr".into(),
            spine_count: 2,
            sibling_pdf_exists: true,
        };
        tx.send(EpubConvertMsg::InspectDone(Ok(summary.clone())))
            .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        let output = crate::test_ui::headless_paint_output(
            ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx)),
        );
        assert!(
            matches!(app.epub_convert.as_ref().map(|state| &state.phase), Some(EpubConvertPhase::Confirm(summary)) if summary.sibling_pdf_exists)
        );
        let mut text = String::new();
        let mut stack: Vec<&egui::epaint::Shape> =
            output.shapes.iter().map(|shape| &shape.shape).collect();
        while let Some(shape) = stack.pop() {
            match shape {
                egui::epaint::Shape::Text(shape) => text.push_str(shape.galley.text()),
                egui::epaint::Shape::Vec(shapes) => stack.extend(shapes.iter()),
                _ => {}
            }
        }
        assert!(
            text.contains("同じ名前の PDF があるため保存できません"),
            "{text}"
        );
        let mut enabled = true;
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        enabled = save_pdf_button(ui, &summary).enabled();
                    })
                });
            })
            .drop_without_applying_deltas();
        assert!(!enabled);
        let mut available = summary;
        available.sibling_pdf_exists = false;
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        enabled = save_pdf_button(ui, &available).enabled();
                    })
                });
            })
            .drop_without_applying_deltas();
        assert!(enabled);

        output.drop_without_applying_deltas();
    }

    #[test]
    fn save_failure_explains_cache_fallback() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let (state, tx, _) = fake_state(EpubConvertPhase::Saving(None));
        app.epub_convert = Some(state);
        tx.send(EpubConvertMsg::SaveDone(Err(EpubConvertError::Io(
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "read-only"),
        ))))
        .unwrap();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(
            matches!(app.epub_convert.as_ref().map(|state| &state.phase), Some(EpubConvertPhase::SaveError(message)) if message.contains("変換して開く"))
        );
    }

    #[test]
    fn epub_error_messages_cover_typed_failures() {
        let errors = [
            (EpubConvertError::Drm, "保護"),
            (EpubConvertError::Invalid, "不正な EPUB"),
            (EpubConvertError::WebView2Missing, "見つかりません"),
            (EpubConvertError::WebView2Unsupported, "古い"),
            (EpubConvertError::RenderFailed, "変換に失敗"),
            (EpubConvertError::Timeout, "タイムアウト"),
            (EpubConvertError::SourceBusy, "使用中"),
            (
                EpubConvertError::Unavailable("起動時の確認に失敗".into()),
                "無効",
            ),
            (EpubConvertError::Cancelled, "取り消し"),
            (EpubConvertError::Protocol, "変換に失敗"),
            (EpubConvertError::InvalidPdf, "変換に失敗"),
            (
                EpubConvertError::Io(std::io::Error::other("test")),
                "変換に失敗",
            ),
            (
                EpubConvertError::Cache(crate::epub_cache::CacheError::InvalidState("test")),
                "変換に失敗",
            ),
        ];
        for (error, expected) in errors {
            assert!(error_message(&error).contains(expected), "{error:?}");
        }
    }
}
