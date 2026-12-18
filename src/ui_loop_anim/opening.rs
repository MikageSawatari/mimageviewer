//! Reading chooses a candidate; only successful source/GPU adoption creates autosave.
use super::*;
use crate::ui_dialogs::image_combine::resolver::{
    ReopenLookup, SourcePreparation, read_source_preparation, source_page_key,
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
pub(super) enum ReadRequest {
    New(OpenRequest),
    Reopen(std::path::PathBuf),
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
    pub origin: LoopAnimOrigin,
    pub export_options: Option<LoopAnimExportOptions>,
    pub snapshot: Snapshot,
}
pub(super) struct ReadResult {
    pub request: OpenRequest,
    pub export_options: Option<LoopAnimExportOptions>,
    pub candidate: Result<Option<LoopAnimDoc>, String>,
    pub preparation: SourcePreparation,
}
pub(super) struct ReadJob {
    pub rx: mpsc::Receiver<Result<ReadResult, String>>,
    cancel: Arc<AtomicBool>,
    stage: ReadStage,
}
enum ReadStage {
    DraftWorker,
    RecipeWorker,
    Locate {
        result: ReadResult,
        lookup: ReopenLookup,
    },
    Finished,
}
impl ReadJob {
    pub fn spawn(
        writer: crate::loop_anim::draft_writer::LoopAnimDraftWriter,
        request: &OpenRequest,
        ctx: egui::Context,
        input_seq: u64,
    ) -> Result<Self, String> {
        let response = writer.read(
            source_page_key(&request.source.source),
            request.source.clone(),
        )?;
        let request = request.clone();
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
                        request,
                        export_options: None,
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
        Ok(Self {
            rx,
            cancel,
            stage: ReadStage::DraftWorker,
        })
    }
    pub fn spawn_reopen(
        output: std::path::PathBuf,
        ctx: egui::Context,
        input_seq: u64,
    ) -> Result<Self, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let data = crate::data_dir::get();
        std::thread::Builder::new()
            .name("loop-anim-reopen".into())
            .spawn(move || {
                let started = Instant::now();
                let result = read_reopen(&data, output, &token);
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "loop_anim",
                        "open",
                        None,
                        input_seq,
                        &[
                            ("stage", "reading_recipe".into()),
                            ("ms", (started.elapsed().as_secs_f64() * 1000.).into()),
                        ],
                    );
                }
                let _ = tx.send(result);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            rx,
            cancel,
            stage: ReadStage::RecipeWorker,
        })
    }
    pub(super) fn poll(&mut self, app: &App) -> Result<Option<ReadResult>, String> {
        if matches!(self.stage, ReadStage::DraftWorker | ReadStage::RecipeWorker) {
            match self.rx.try_recv() {
                Ok(Ok(result)) if matches!(self.stage, ReadStage::RecipeWorker) => {
                    let lookup =
                        ReopenLookup::new(app, std::iter::once(source_key(&result.request.source)));
                    self.stage = ReadStage::Locate { result, lookup };
                }
                Ok(result) => {
                    self.stage = ReadStage::Finished;
                    return result.map(Some);
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("構成の読み込みが中断されました".into());
                }
            }
        }
        if let ReadStage::Locate { result, lookup } = &mut self.stage {
            let started = Instant::now();
            if !lookup.advance(app, || {
                started.elapsed() < std::time::Duration::from_millis(6)
            })? {
                return Ok(None);
            }
            result.request.index = lookup.get(&result.request.source.source);
            let ReadStage::Locate { result, .. } =
                std::mem::replace(&mut self.stage, ReadStage::Finished)
            else {
                unreachable!()
            };
            return Ok(Some(result));
        }
        Ok(None)
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn drain(&self) -> bool {
        !matches!(self.stage, ReadStage::DraftWorker | ReadStage::RecipeWorker)
            || !matches!(self.rx.try_recv(), Err(mpsc::TryRecvError::Empty))
    }
}
impl Drop for ReadJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

const NO_RECIPE: &str = "このファイルにはアニメーションの構成がありません";
pub(super) fn read_reopen(
    data: &std::path::Path,
    output: std::path::PathBuf,
    cancel: &AtomicBool,
) -> Result<ReadResult, String> {
    let recipe = crate::loop_anim::store::read_recipe(data, &output)?
        .ok_or_else(|| NO_RECIPE.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("キャンセルしました".into());
    }
    let source = recipe.doc.source.clone();
    if !std::fs::metadata(crate::image_combine::store::source_path(&source.source))
        .is_ok_and(|meta| meta.is_file())
    {
        return Err("元の画像が見つかりません".into());
    }
    let preparation = read_source_preparation(data, &source.source)?;
    Ok(ReadResult {
        request: OpenRequest {
            source,
            index: None,
            long_edge: recipe.doc.work_size.into_iter().max().unwrap_or(1280),
        },
        export_options: Some(recipe.export),
        candidate: Ok(Some(recipe.doc)),
        preparation,
    })
}

impl App {
    /// Reject before either Read starts: a destination draft must not be created
    /// while a queued source-key migration still owns the old draft.
    pub(super) fn loop_anim_open_migration_reason(&self) -> Option<&'static str> {
        // A Shell completion can enqueue the migration in a later frame.
        if self.rename_pending.is_some() {
            return Some("名前の変更が完了するまでお待ちください");
        }
        (self.rename_migration_in_flight.is_some()
            || !self.rename_migration_queue.is_empty()
            || !self.rename_migration_boot_retry.is_empty())
        .then_some("名前変更後の情報を移行しています")
    }

    pub(super) fn poll_loop_anim_open(&mut self, session: &mut Session, ctx: &egui::Context) {
        if let LoopAnimPhase::Reading { request, job } = &mut session.phase {
            match job.poll(self) {
                Ok(Some(result)) => {
                    // The admitted request owns its route and replacement target.
                    let (request, origin) = match request {
                        ReadRequest::New(request) => (request.clone(), LoopAnimOrigin::New),
                        ReadRequest::Reopen(output) => (
                            result.request,
                            LoopAnimOrigin::Reopen {
                                output_key: crate::adjustment_db::normalize_path(output),
                                output_path: output.clone(),
                                format: result
                                    .export_options
                                    .as_ref()
                                    .expect("recipe options")
                                    .format,
                            },
                        ),
                    };
                    let mut plan = LoadPlan {
                        request,
                        candidate: None,
                        replace_draft: false,
                        origin,
                        export_options: result.export_options,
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
                Err(message) => {
                    if message == NO_RECIPE {
                        self.loop_anim_index.mark_stale();
                    }
                    session.phase = LoopAnimPhase::Loading(Loading::Failed(message));
                }
                Ok(None) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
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
                    if matches!(plan.origin, LoopAnimOrigin::Reopen { .. }) {
                        self.image_combine_item_for_source_with_credentials(
                            &plan.request.source.source,
                            preparation,
                            plan.request.source.annotation_space,
                            plan.request.source.composition_identity.as_ref(),
                            Some(index),
                            |_, _| None,
                        )
                    } else {
                        self.batch_export_item_for_target(
                            &crate::ui_dialogs::export_batch::ExportBatchTarget::Item {
                                idx: index,
                                page_key: key,
                            },
                        )
                        .and_then(|item| item.ok_or_else(|| "この素材は使えません".into()))
                    }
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
            ModalAction::AskExport => self.open_loop_anim_export_dialog(session, ctx),
            ModalAction::CloseExportDone => {
                if !matches!(session.phase, LoopAnimPhase::ExportDone { .. }) {
                    return;
                }
                if let LoopAnimPhase::ExportDone { edit, .. } = std::mem::replace(
                    &mut session.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                ) {
                    session.phase = LoopAnimPhase::Editing(edit);
                    ctx.request_repaint();
                }
            }
            ModalAction::DiscardDraft => {
                if let LoopAnimPhase::ChooseDraft { plan, .. } = &session.phase {
                    let mut plan = plan.clone();
                    plan.candidate = None;
                    plan.replace_draft = true;
                    self.start_loop_anim_loading(session, plan, ctx);
                }
            }
            ModalAction::AskClearFixed(target) => {
                let LoopAnimPhase::Editing(edit) = &session.phase else {
                    return;
                };
                if edit.stroke.is_some()
                    || !fixed_setting_has_content(&edit.doc, session.ui.aspect, target)
                {
                    return;
                }
                if let LoopAnimPhase::Editing(mut edit) = std::mem::replace(
                    &mut session.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                ) {
                    edit.finish_parameters();
                    session.ui.short_space = None;
                    session.phase = LoopAnimPhase::ConfirmClearFixed { edit, target };
                    ctx.request_repaint();
                }
            }
            ModalAction::ClearFixed | ModalAction::CancelClearFixed => {
                if !matches!(session.phase, LoopAnimPhase::ConfirmClearFixed { .. }) {
                    return;
                }
                if let LoopAnimPhase::ConfirmClearFixed { mut edit, target } = std::mem::replace(
                    &mut session.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                ) {
                    if matches!(action, ModalAction::ClearFixed) {
                        let mut doc = (*edit.doc).clone();
                        match target {
                            FixedTarget::Freeze => doc.freeze = None,
                            FixedTarget::Camera => doc.camera = None,
                        }
                        edit.retire_removed_mask_target(&mut session.ui, &doc);
                        if let Err(error) = edit.adopt(doc, false) {
                            crate::logger::log(format!(
                                "loop_anim: clear fixed setting failed: {error}"
                            ));
                            edit.notice = error;
                        }
                    }
                    session.phase = LoopAnimPhase::Editing(edit);
                    ctx.request_repaint();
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
                        set_canvas_target(&mut edit, &mut session.ui, None, CanvasMode::Effect);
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
            | LoopAnimPhase::ConfirmClearFixed { edit, .. }
            | LoopAnimPhase::MaskJobPending { edit, .. }
            | LoopAnimPhase::ExportDialog { edit, .. }
            | LoopAnimPhase::Exporting { edit, .. }
            | LoopAnimPhase::ExportDone { edit, .. } => edit,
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
            origin: LoopAnimOrigin::New,
            export_options: None,
        }
    }
}

impl App {
    /// Index polling only adopts worker results; it never opens a database on the UI.
    pub(crate) fn poll_loop_anim_index(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.loop_anim_index_stale) {
            self.loop_anim_index.mark_stale();
        }
        if let Some(error) = self.loop_anim_index.poll(&crate::data_dir::get(), ctx) {
            self.show_feedback_warning(format!(
                "アニメーションの構成の一覧を読み込めません: {error}"
            ));
        }
    }
    pub(crate) fn ensure_loop_anim_index(&mut self, ctx: &egui::Context) {
        self.poll_loop_anim_index(ctx);
    }
    fn loop_anim_reopen_output(
        &self,
        clicked: Option<usize>,
        background: bool,
    ) -> Option<&std::path::Path> {
        let mut indices = self
            .checked
            .iter()
            .copied()
            .chain(clicked.filter(|_| self.checked.is_empty() && !background));
        let index = indices.next()?;
        if indices.next().is_some() || !self.smart_folder_rule_qualifies_index(index) {
            return None;
        }
        let path = match self.items.get(index)? {
            GridItem::Image(path) | GridItem::Video(path) => path.as_path(),
            _ => return None,
        };
        path.extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("gif"))
            .then_some(path)
    }
    pub(crate) fn loop_anim_reopen_visible(
        &self,
        clicked: Option<usize>,
        background: bool,
    ) -> bool {
        self.loop_anim_reopen_output(clicked, background)
            .is_some_and(|path| {
                self.loop_anim_index
                    .contains_or_unloaded(&crate::adjustment_db::normalize_path(path))
            })
    }
    pub(crate) fn loop_anim_reopen_disabled_reason(
        &self,
        clicked: Option<usize>,
        background: bool,
    ) -> Option<String> {
        let reason = if self.remote_session_blocks_local_control() {
            Some("リモート接続中は使えません")
        } else if self.loop_anim_tail.is_some() {
            Some("前の処理を終わらせています")
        } else if self.loop_anim.is_some() {
            Some("ループアニメーションの操作中です")
        } else if let Some(reason) = self.loop_anim_open_migration_reason() {
            Some(reason)
        } else if self.fullscreen_idx.is_some() || !self.grid_item_input_allowed() {
            Some("一覧の準備中です")
        } else if self.has_page_edit_producers() {
            Some("マスクを作っています。終わってから開いてください")
        } else if self.loop_anim_reopen_output(clicked, background).is_none() {
            Some("MP4 または GIF を 1 件選んでください")
        } else if !self.loop_anim_reopen_visible(clicked, background) {
            Some(NO_RECIPE)
        } else {
            None
        };
        reason.map(str::to_owned)
    }
    pub(crate) fn open_loop_anim_reopen(
        &mut self,
        ctx: &egui::Context,
        clicked: Option<usize>,
        background: bool,
    ) {
        if ctx.viewport_id() != egui::ViewportId::ROOT
            || self.document_open_modal_admission_blocked()
            || self.common_modal_dialog_open()
        {
            return;
        }
        if let Some(reason) = self.loop_anim_reopen_disabled_reason(clicked, background) {
            self.show_feedback_warning(reason);
            return;
        }
        if self.loop_anim_draft_writer.is_none() {
            crate::logger::log("loop_anim: draft writer unavailable for reopening");
            self.show_feedback_error("作業の保存を準備できませんでした".into());
            return;
        }
        let Some(output) = self
            .loop_anim_reopen_output(clicked, background)
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };
        let job = match ReadJob::spawn_reopen(output.clone(), ctx.clone(), self.input_seq) {
            Ok(job) => job,
            Err(message) => {
                crate::logger::log(format!("loop_anim: {message}"));
                self.show_feedback_error(message);
                return;
            }
        };
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        self.loop_anim = Some(LoopAnimSession(Box::new(Session::reading(
            ReadRequest::Reopen(output),
            job,
            self.settings.fullscreen_image_margin_color,
            self.loop_anim_last_export_options
                .clone()
                .unwrap_or_default(),
        ))));
        ctx.request_repaint();
    }
}
