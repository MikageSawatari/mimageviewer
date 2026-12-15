//! Reading chooses a candidate; only successful source/GPU adoption creates autosave.
use super::*;
use crate::ui_dialogs::image_combine::resolver::{
    SourcePreparation, read_source_preparation, source_page_key,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Clone)]
pub(super) struct OpenRequest {
    pub source: LoopAnimSource,
    pub index: Option<usize>,
    pub long_edge: u32,
}
#[derive(Clone)]
pub(super) enum Snapshot {
    Capture(SourcePreparation),
    Ready(Arc<source::MaterialSnapshot>),
}
#[derive(Clone)]
pub(super) struct LoadPlan {
    pub request: OpenRequest,
    pub candidate: Option<Arc<LoopAnimDoc>>,
    pub replace_draft: bool,
    pub snapshot: Snapshot,
}
pub(super) struct ReadResult {
    pub candidate: Result<Option<LoopAnimDoc>, String>,
    pub preparation: SourcePreparation,
}
pub(super) struct ReadJob {
    pub rx: mpsc::Receiver<Result<ReadResult, String>>,
    cancel: Arc<AtomicBool>,
}
impl ReadJob {
    pub fn spawn(
        writer: crate::loop_anim::draft_writer::LoopAnimDraftWriter,
        request: &OpenRequest,
        ctx: egui::Context,
        input_seq: u64,
    ) -> Result<Self, String> {
        writer.set_repaint_context(ctx.clone());
        let response = writer.read(
            source_page_key(&request.source.source),
            request.source.clone(),
        )?;
        let source = request.source.source.clone();
        let absent = request.index.is_none();
        let data = crate::data_dir::get();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("loop-anim-read".into())
            .spawn(move || {
                let started = Instant::now();
                let result = (|| {
                    std::fs::metadata(crate::image_combine::store::source_path(&source))
                        .map_err(|_| "元の画像が見つかりません".to_string())?;
                    let candidate = loop {
                        if token.load(Ordering::Relaxed) {
                            return Err("キャンセルしました".into());
                        }
                        match response.recv_timeout(std::time::Duration::from_millis(20)) {
                            Ok(result) => break result,
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(_) => return Err("作業中の構成の読み込みが中断されました".into()),
                        }
                    };
                    let candidate = match candidate {
                        Ok(doc) => Ok(doc),
                        Err(crate::loop_anim::store::DraftReadError::Invalid(reason)) => {
                            Err(reason)
                        }
                        Err(crate::loop_anim::store::DraftReadError::Storage(reason)) => {
                            return Err(reason);
                        }
                    };
                    let preparation = if absent {
                        read_source_preparation(&data, &source)?
                    } else {
                        SourcePreparation {
                            page_key: source_page_key(&source),
                            page_params: None,
                        }
                    };
                    Ok(ReadResult {
                        candidate,
                        preparation,
                    })
                })();
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "loop_anim",
                        "open",
                        None,
                        input_seq,
                        &[
                            ("stage", "reading".into()),
                            ("ms", (started.elapsed().as_secs_f64() * 1000.).into()),
                        ],
                    );
                }
                let _ = tx.send(result);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { rx, cancel })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn drain(&self) -> bool {
        !matches!(self.rx.try_recv(), Err(mpsc::TryRecvError::Empty))
    }
}
impl Drop for ReadJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl App {
    pub(super) fn poll_loop_anim_open(&mut self, session: &mut Session, ctx: &egui::Context) {
        if let LoopAnimPhase::Reading { request, job } = &session.phase {
            match job.rx.try_recv() {
                Ok(Ok(result)) => {
                    let mut plan = LoadPlan {
                        request: request.clone(),
                        candidate: None,
                        replace_draft: false,
                        snapshot: Snapshot::Capture(result.preparation),
                    };
                    match result.candidate {
                        Ok(candidate) => {
                            plan.candidate = candidate.map(Arc::new);
                            self.start_loop_anim_loading(session, plan, ctx);
                        }
                        Err(reason) => {
                            crate::logger::log(format!("loop_anim: draft rejected: {reason}"));
                            session.phase = LoopAnimPhase::ChooseDraft { plan, reason };
                        }
                    }
                }
                Ok(Err(message)) => {
                    session.phase = LoopAnimPhase::Loading(Loading::Failed(message))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    session.phase = LoopAnimPhase::Loading(Loading::Failed(
                        "構成の読み込みが中断されました".into(),
                    ))
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50))
                }
            }
        }
    }
    pub(super) fn start_loop_anim_loading(
        &mut self,
        session: &mut Session,
        mut plan: LoadPlan,
        ctx: &egui::Context,
    ) {
        // Acceptance of Loading owns the activity lease before capturing edits.
        let lease = Arc::new(self.local_ai_activity_lease());
        // §1.177: capture one saved-edit snapshot on the UI, as image combine
        // does. A discard/reload reuses it and never repeats the synchronous reads.
        let captured = match &plan.snapshot {
            Snapshot::Ready(snapshot) => Ok(snapshot.clone()),
            Snapshot::Capture(preparation) => {
                let key = source_page_key(&plan.request.source.source);
                let item = if let Some(index) = plan.request.index {
                    self.batch_export_item_for_target(
                        &crate::ui_dialogs::export_batch::ExportBatchTarget::Item {
                            idx: index,
                            page_key: key,
                        },
                    )
                    .and_then(|item| item.ok_or_else(|| "この素材は使えません".into()))
                } else {
                    self.image_combine_item_for_source_with_credentials(
                        &plan.request.source.source,
                        preparation,
                        plan.request.source.annotation_space,
                        plan.request.source.composition_identity.as_ref(),
                        None,
                        |_, _| None,
                    )
                };
                item.map(|mut item| {
                    if let crate::books::CompositeSource::PdfPage { password, .. } =
                        &mut item.source
                    {
                        *password = None;
                    }
                    if let Some(space) = plan.request.source.annotation_space {
                        item.edits.comic_source_dims = Some(space.map(|v| v as usize));
                    }
                    if let Some(identity) = &plan.request.source.composition_identity {
                        if let Some(check) = item.composition_check.take() {
                            item.composition_check = Some(check.with_identity(identity.clone()));
                        }
                    }
                    let passwords = self.pdf_passwords.snapshot_for_paths(
                        match &plan.request.source.source {
                            CombineSourceRef::PdfPage { pdf_path, .. } => Some(pdf_path.as_path()),
                            _ => None,
                        },
                        self.current_folder.as_deref(),
                        self.pdf_current_password.as_deref(),
                    );
                    plan.request.source.composition_identity = item
                        .composition_check
                        .as_ref()
                        .map(|c| c.identity().clone());
                    plan.request.source.annotation_space =
                        item.edits.comic_source_dims.map(|d| d.map(|v| v as u32));
                    Arc::new(source::MaterialSnapshot::new(item, passwords))
                })
            }
        };
        let result = captured.and_then(|snapshot| {
            plan.snapshot = Snapshot::Ready(snapshot.clone());
            source::spawn(
                plan.request.source.clone(),
                snapshot,
                plan.request.long_edge,
                plan.candidate.as_ref().map(|d| d.work_size),
                crate::raw::RawDecodeContext::new(
                    self.raw_develop_executor.clone(),
                    self.settings.raw_brightness,
                ),
                ctx.clone(),
                self.input_seq,
                lease,
            )
        });
        session.phase = match result {
            Ok(job) => LoopAnimPhase::Loading(Loading::Source { plan, job }),
            Err(error) => LoopAnimPhase::Loading(Loading::Failed(error)),
        };
        ctx.request_repaint();
    }
    pub(super) fn apply_loop_anim_modal_action(
        &mut self,
        session: &mut Session,
        action: ModalAction,
        ctx: &egui::Context,
    ) {
        match action {
            ModalAction::None => {}
            ModalAction::DiscardDraft => {
                if let LoopAnimPhase::ChooseDraft { plan, .. } = &session.phase {
                    let mut plan = plan.clone();
                    plan.candidate = None;
                    plan.replace_draft = true;
                    self.start_loop_anim_loading(session, plan, ctx);
                }
            }
            ModalAction::AskReset => {
                if !matches!(session.phase, LoopAnimPhase::Editing(_)) {
                    return;
                }
                if let LoopAnimPhase::Editing(edit) = &session.phase {
                    if edit.stroke.is_some() {
                        return;
                    }
                }
                if let LoopAnimPhase::Editing(mut edit) = std::mem::replace(
                    &mut session.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                ) {
                    edit.finish_parameters();
                    session.phase = LoopAnimPhase::ConfirmReset(edit);
                }
            }
            ModalAction::Reset | ModalAction::CancelReset => {
                if !matches!(session.phase, LoopAnimPhase::ConfirmReset(_)) {
                    return;
                }
                if let LoopAnimPhase::ConfirmReset(mut edit) = std::mem::replace(
                    &mut session.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                ) {
                    if matches!(action, ModalAction::Reset) {
                        let doc = LoopAnimDoc::new(
                            edit.doc.source.clone(),
                            edit.doc.basis,
                            edit.doc.work_size,
                            session.underlay,
                        );
                        edit.history.record_reset(edit.doc.clone(), &doc);
                        edit.doc = Arc::new(doc);
                        edit.clear_previews();
                        session.ui.select_layer(None);
                        session.ui.mask = MaskUi::default();
                        if let Err(error) = edit.changed() {
                            crate::logger::log(format!("loop_anim: {error}"));
                            edit.notice = error;
                        }
                    }
                    session.phase = LoopAnimPhase::Editing(edit);
                }
            }
        }
    }
}

pub(super) fn aspect_matches(size: [u32; 2], work: [u32; 2]) -> bool {
    let actual = u128::from(size[0]) * u128::from(work[1]);
    let expected = u128::from(work[0]) * u128::from(size[1]);
    expected > 0 && actual.abs_diff(expected) * 100 <= expected
}

pub(super) fn source_key(source: &LoopAnimSource) -> String {
    source_page_key(&source.source)
}
impl App {
    pub(super) fn flush_loop_anim_autosave(
        &mut self,
        session: &mut Session,
        now: Instant,
        closing: bool,
    ) {
        let Some(autosave) = &mut session.autosave else {
            return;
        };
        let edit = match &session.phase {
            LoopAnimPhase::Editing(edit)
            | LoopAnimPhase::ConfirmReset(edit)
            | LoopAnimPhase::MaskJobPending { edit, .. } => edit,
            _ => return,
        };
        if !closing && (edit.stroke.is_some() || edit.parameter_before.is_some()) {
            return;
        }
        if let Some(writer) = &self.loop_anim_draft_writer {
            if let Err(error) =
                autosave.flush(writer, edit.doc.clone(), edit.revision, now, closing)
            {
                crate::logger::log(format!("loop_anim: enqueue autosave failed: {error}"));
                self.show_feedback_error(crate::loop_anim::draft_writer::SAVE_FAILURE.into());
            }
        }
    }
}
#[cfg(test)]
impl LoadPlan {
    pub(super) fn for_test(source: LoopAnimSource) -> Self {
        Self {
            snapshot: Snapshot::Capture(SourcePreparation {
                page_key: source_page_key(&source.source),
                page_params: None,
            }),
            request: OpenRequest {
                source,
                index: None,
                long_edge: 1280,
            },
            candidate: None,
            replace_draft: false,
        }
    }
}
