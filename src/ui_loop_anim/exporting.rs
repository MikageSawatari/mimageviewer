//! The adopted edit remains the owner through dialog, export and completion.
//! Both foreground and tail terminals pass through the same App application.
use super::*;
use crate::depth_export::{DepthExportEvent, DepthExportJob, ExportFailure};
use crate::loop_anim::export::{self, LoopAnimExportOutcome, RecipeSave};
use std::path::PathBuf;

/// One terminal owner, first the encoder and then the book owner's applied receipt.
pub(super) enum Job {
    Encoding(DepthExportJob<LoopAnimExportOutcome>),
    BookEncoding(DepthExportJob<LoopAnimExportOutcome>),
    Applied(std::sync::mpsc::Receiver<LoopAnimExportOutcome>),
}
impl From<DepthExportJob<LoopAnimExportOutcome>> for Job {
    fn from(job: DepthExportJob<LoopAnimExportOutcome>) -> Self {
        Self::Encoding(job)
    }
}
impl Job {
    fn cancel(&self) {
        if let Self::Encoding(job) | Self::BookEncoding(job) = self {
            job.cancel();
        }
    }
    fn try_recv(
        &self,
    ) -> Result<DepthExportEvent<LoopAnimExportOutcome>, std::sync::mpsc::TryRecvError> {
        match self {
            Self::Encoding(job) | Self::BookEncoding(job) => job.try_recv(),
            Self::Applied(rx) => rx
                .try_recv()
                .map(|outcome| DepthExportEvent::Finished(Ok(outcome))),
        }
    }
}

pub(super) struct Operation {
    pub job: Job,
    pub allocation_bytes: u64,
    pub options: LoopAnimExportOptions,
    pub completed: u32,
    pub total: u32,
    pub stopping: bool,
    pub started: Instant,
    pub _lease: Arc<crate::app::LocalAiActivityLease>,
}
impl Operation {
    pub fn cancel(&mut self) {
        self.job.cancel();
        self.stopping = true;
    }
    fn terminal(&mut self) -> Option<LoopAnimExportOutcome> {
        loop {
            match self.job.try_recv() {
                Ok(DepthExportEvent::Progress { completed, total }) => {
                    self.completed = completed;
                    self.total = total;
                }
                Ok(DepthExportEvent::Finished(Ok(LoopAnimExportOutcome::BookOwned { rx }))) => {
                    self.job = Job::Applied(rx);
                }
                Ok(DepthExportEvent::Finished(Ok(outcome))) => return Some(outcome),
                Ok(DepthExportEvent::Finished(Err(reason))) => {
                    return Some(LoopAnimExportOutcome::Failed(ExportFailure::Failed(reason)));
                }
                Ok(DepthExportEvent::Cancelled) => return Some(LoopAnimExportOutcome::Cancelled),
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if matches!(self.job, Job::BookEncoding(_)) {
                        // The reserved book receiver owns the interruption notice.
                        return Some(LoopAnimExportOutcome::BookApplied {
                            path: None,
                            notice: String::new(),
                        });
                    }
                    return Some(LoopAnimExportOutcome::Failed(ExportFailure::Failed(
                        "書き出し処理が終了しました。詳しくはログを確認してください。".into(),
                    )));
                }
            }
        }
    }
}
pub(super) struct Summary {
    pub path: PathBuf,
    pub size: [u32; 2],
    pub bytes: Option<u64>,
    pub warnings: Vec<String>,
    pub notice: String,
}
pub(crate) struct Applied {
    pub published: Option<(PathBuf, Option<u64>)>,
    pub notice: String,
}

impl Editing {
    pub(super) fn can_export(&self) -> bool {
        self.stroke.is_none()
            && self.parameter_before.is_none()
            && !self.worker.is_busy()
            && self.uploads.is_current(self.revision)
    }
}

impl App {
    /// Does not depend on the current foreground session. A tail uses this too.
    pub(crate) fn apply_loop_anim_export_outcome(
        &mut self,
        outcome: LoopAnimExportOutcome,
    ) -> Applied {
        self.apply_loop_anim_export_outcome_with_effects(outcome, Default::default())
    }

    pub(crate) fn apply_loop_anim_export_outcome_with_effects(
        &mut self,
        outcome: LoopAnimExportOutcome,
        effects: crate::rename_key_migration::StoreMutationEffects,
    ) -> Applied {
        self.apply_loop_anim_export_outcome_with_book_origin(outcome, effects, false)
    }

    pub(crate) fn apply_loop_anim_export_outcome_with_book_origin(
        &mut self,
        outcome: LoopAnimExportOutcome,
        mut effects: crate::rename_key_migration::StoreMutationEffects,
        origin_recording_failed: bool,
    ) -> Applied {
        let (published, mut notice, error) = match outcome {
            LoopAnimExportOutcome::BookApplied { path, notice } => {
                return Applied {
                    published: path,
                    notice,
                };
            }
            LoopAnimExportOutcome::BookOwned { .. } => {
                unreachable!("book owner receipt must be drained first")
            }
            LoopAnimExportOutcome::Published {
                path,
                recipe,
                bytes,
            } => {
                let (notice, error) = match recipe {
                    RecipeSave::Saved { effects: saved } => {
                        effects.merge(saved);
                        (String::new(), false)
                    }
                    RecipeSave::Failed { reason } => {
                        crate::logger::log(format!("loop_anim: recipe save failed: {reason}"));
                        ("書き出しました。構成を保存できなかったため、このファイルからは開き直せません".into(), true)
                    }
                };
                (Some((path, bytes)), notice, error)
            }
            LoopAnimExportOutcome::Skipped { path: _ } => (
                None,
                "同じ名前のファイルがあるため、書き出しませんでした".into(),
                false,
            ),
            LoopAnimExportOutcome::Cancelled
            | LoopAnimExportOutcome::Failed(ExportFailure::Cancelled) => {
                (None, String::new(), false)
            }
            LoopAnimExportOutcome::Failed(ExportFailure::Failed(reason)) => {
                crate::logger::log(format!("loop_anim: export failed: {reason}"));
                (None, reason, true)
            }
        };
        self.apply_content_identity_store_mutations(effects);
        if published.is_some() && origin_recording_failed {
            if notice.is_empty() {
                notice = crate::app::BOOK_EXPORT_SUCCESS_NOTICE.to_owned();
            }
            notice.push_str("\n元の場所を記録できませんでした");
        }
        if !notice.is_empty() {
            if error {
                self.show_feedback_error(notice.clone());
            } else {
                self.show_feedback_warning(notice.clone());
            }
        }
        Applied { published, notice }
    }

    pub(super) fn poll_loop_anim_export(&mut self, session: &mut Session) {
        let LoopAnimPhase::Exporting { operation, .. } = &mut session.phase else {
            return;
        };
        let Some(outcome) = operation.terminal() else {
            return;
        };
        let applied = self.apply_loop_anim_export_outcome(outcome);
        let LoopAnimPhase::Exporting {
            mut edit,
            operation,
            frozen_phase,
        } = std::mem::replace(
            &mut session.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        )
        else {
            unreachable!()
        };
        edit.notice = applied.notice.clone();
        session.phase = if let Some((path, bytes)) = applied.published {
            let size = operation.options.canvas_size(&edit.doc);
            let warnings = export_dialog::warnings(&edit.doc, &operation.options, bytes);
            LoopAnimPhase::ExportDone {
                edit,
                frozen_phase,
                summary: Summary {
                    path,
                    size,
                    bytes,
                    warnings,
                    notice: applied.notice,
                },
            }
        } else {
            LoopAnimPhase::Editing(edit)
        };
    }

    pub(super) fn open_loop_anim_export_dialog(
        &mut self,
        session: &mut Session,
        ctx: &egui::Context,
    ) {
        let LoopAnimPhase::Editing(edit) = &mut session.phase else {
            return;
        };
        edit.finish_parameters();
        if !edit.can_export() {
            return;
        }
        let source = source_naming(&edit.doc.source);
        let options = dialog_options(
            &edit.doc,
            session.ui.aspect,
            &session.export_options,
            &session.origin,
            self.loop_anim_last_export_options.as_ref(),
        );
        let reopened = match &session.origin {
            LoopAnimOrigin::Reopen {
                output_key,
                output_path,
                format,
            } => {
                debug_assert_eq!(
                    *output_key,
                    crate::adjustment_db::normalize_path(output_path)
                );
                Some((output_path.clone(), *format))
            }
            LoopAnimOrigin::New => None,
        };
        let mut dialog = export_dialog::Dialog::new(
            &edit.doc,
            options,
            source.visible_source_path.clone(),
            reopened,
            self.book_root_path(),
        );
        dialog.set_source_naming(source);
        self.ensure_book_list_loaded();
        dialog.set_book_choices(self.book_export_choices());
        if let Some(render) = &self.wgpu_render_state {
            edit.preview = edit.preview.with_editing(&render.device, BTreeMap::new());
        }
        session.ui.short_space = None;
        let frozen_phase = session.ui.playback.phase(Instant::now(), edit.doc.period_s);
        let LoopAnimPhase::Editing(edit) = std::mem::replace(
            &mut session.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ) else {
            unreachable!()
        };
        session.phase = LoopAnimPhase::ExportDialog {
            edit,
            dialog,
            frozen_phase,
        };
        ctx.request_repaint();
    }

    pub(super) fn handle_loop_anim_export_dialog(
        &mut self,
        session: &mut Session,
        ctx: &egui::Context,
    ) {
        let action = match &mut session.phase {
            LoopAnimPhase::ExportDialog { dialog, .. } => {
                self.ensure_book_list_loaded();
                dialog.set_book_choices(self.book_export_choices());
                dialog.draw(ctx, &self.keymap, self.book_export_refusal())
            }
            _ => return,
        };
        if let Some(action) = action {
            self.apply_loop_anim_export_dialog_action(session, ctx, action, |directory| {
                rfd::FileDialog::new()
                    .set_directory(directory)
                    .pick_folder()
            });
        }
    }

    pub(super) fn apply_loop_anim_export_dialog_action(
        &mut self,
        session: &mut Session,
        ctx: &egui::Context,
        action: export_dialog::Action,
        choose_folder: impl FnOnce(PathBuf) -> Option<PathBuf>,
    ) {
        if !matches!(session.phase, LoopAnimPhase::ExportDialog { .. }) {
            return;
        }
        match action {
            export_dialog::Action::ChooseFolder => {
                if let LoopAnimPhase::ExportDialog { dialog, .. } = &mut session.phase {
                    let selected = choose_folder(dialog.directory());
                    dialog.set_folder(selected);
                    ctx.request_repaint();
                }
            }
            export_dialog::Action::Cancel => {
                let LoopAnimPhase::ExportDialog { edit, dialog, .. } = std::mem::replace(
                    &mut session.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                ) else {
                    unreachable!()
                };
                session.export_options = dialog.options().clone();
                session.ui.aspect = session.export_options.aspect;
                self.loop_anim_last_export_options = Some(session.export_options.clone());
                session.phase = LoopAnimPhase::Editing(edit);
                ctx.request_repaint();
            }
            export_dialog::Action::Submit(submission) => {
                self.start_loop_anim_export(session, ctx, submission)
            }
        }
    }

    pub(super) fn start_loop_anim_export(
        &mut self,
        session: &mut Session,
        ctx: &egui::Context,
        submission: export_dialog::Submission,
    ) {
        let LoopAnimPhase::ExportDialog { edit, .. } = &session.phase else {
            return;
        };
        if !edit.can_export() {
            return;
        }
        let book_output = matches!(
            &submission.output,
            export::LoopAnimOutput::New {
                naming: crate::anim_export_ui::Naming {
                    destination: crate::anim_export_ui::Destination::Book { .. },
                    ..
                }
            }
        );
        let result = (|| {
            submission
                .options
                .validate(&edit.doc)
                .map_err(|error| error.to_string())?;
            self.depth_export_workers
                .as_ref()
                .ok_or("書き出しを準備できませんでした")?;
            self.wgpu_render_state
                .as_ref()
                .ok_or("GPU の描画を利用できません")?;
            let book = self.reserve_loop_anim_export_destination(&submission.output)?;
            let workers = self
                .depth_export_workers
                .as_ref()
                .expect("checked export workers");
            let render = self
                .wgpu_render_state
                .as_ref()
                .expect("checked render state");
            let options = submission.options.clone();
            let plan = export::encoding_plan(&edit.doc, &options);
            let allocation_bytes = export::allocation_bytes(plan.size);
            let lease = Arc::new(self.local_ai_activity_lease());
            let request = export::LoopAnimExportRequest {
                doc: edit.doc.clone(),
                gpu: edit.gpu.clone(),
                options: options.clone(),
                output: submission.output,
                source: submission.source,
                data_dir: crate::data_dir::get(),
                device: render.device.clone(),
                queue: render.queue.clone(),
            };
            let registered_book = book.is_some();
            let job = export::start(workers, ctx.clone(), request, lease.clone(), book).map_err(
                |reason| {
                    if registered_book {
                        self.book_op_pending = None;
                    }
                    reason
                },
            )?;
            Ok::<_, String>(Operation {
                job: if registered_book {
                    Job::BookEncoding(job)
                } else {
                    job.into()
                },
                options,
                allocation_bytes,
                completed: 0,
                total: plan.steps,
                stopping: false,
                started: Instant::now(),
                _lease: lease,
            })
        })();
        match result {
            Ok(operation) => {
                session.export_options = operation.options.clone();
                session.ui.aspect = session.export_options.aspect;
                self.loop_anim_last_export_options = Some(session.export_options.clone());
                let LoopAnimPhase::ExportDialog {
                    edit, frozen_phase, ..
                } = std::mem::replace(
                    &mut session.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                )
                else {
                    unreachable!()
                };
                session.phase = LoopAnimPhase::Exporting {
                    edit,
                    operation,
                    frozen_phase,
                };
                ctx.request_repaint();
            }
            Err(reason) => {
                if reason.is_empty() {
                    return;
                }
                crate::logger::log(format!("loop_anim: cannot start export: {reason}"));
                self.show_feedback_error(reason.clone());
                let temporary = book_output && self.book_export_refusal() == Some(reason.as_str());
                if !temporary && let LoopAnimPhase::ExportDialog { dialog, .. } = &mut session.phase
                {
                    dialog.set_error(reason);
                }
            }
        }
    }
}

pub(super) fn fit_options(
    doc: &LoopAnimDoc,
    mut options: LoopAnimExportOptions,
) -> LoopAnimExportOptions {
    // A configured camera owns its aspect, including after history and reopen.
    // Without a camera, the process-local export preference remains authoritative.
    if let Some(camera) = doc.active_camera() {
        options.aspect = camera.aspect;
    }
    let candidates = options.long_edge_candidates(doc);
    if !candidates.contains(&options.long_edge) {
        options.long_edge = *candidates.last().unwrap();
    }
    if options.format == ExportFormat::Gif {
        options.repeats = 1;
    }
    if options.validate(doc).is_err() {
        return LoopAnimExportOptions::for_document(doc, options.format, options.aspect);
    }
    options
}

pub(super) fn dialog_options(
    doc: &LoopAnimDoc,
    aspect: AspectRatio,
    current: &LoopAnimExportOptions,
    origin: &LoopAnimOrigin,
    last: Option<&LoopAnimExportOptions>,
) -> LoopAnimExportOptions {
    // Compute first-use cadence from the document as it is when the dialog
    // opens. A recipe or a user-selected runtime preference keeps its repeats.
    let mut options = if matches!(origin, LoopAnimOrigin::New) && last.is_none() {
        LoopAnimExportOptions::for_document(doc, current.format, aspect)
    } else {
        current.clone()
    };
    options.aspect = aspect;
    fit_options(doc, options)
}

fn source_naming(source: &LoopAnimSource) -> crate::anim_export_ui::SourceNaming {
    let composite = match &source.source {
        CombineSourceRef::File { path } => {
            crate::books::CompositeSource::File { path: path.clone() }
        }
        CombineSourceRef::ZipEntry {
            zip_path,
            entry_name,
        } => crate::books::CompositeSource::ZipEntry {
            zip_path: zip_path.clone(),
            entry_name: entry_name.clone(),
        },
        CombineSourceRef::PdfPage { pdf_path, page_num } => {
            crate::books::CompositeSource::PdfPage {
                pdf_path: pdf_path.clone(),
                page_num: *page_num,
                password: None,
            }
        }
    };
    let path = match (&source.source, &source.composition_identity) {
        (
            CombineSourceRef::ZipEntry { .. },
            Some(crate::book_resume_db::PageIdentity::Archive { container, .. }),
        ) => PathBuf::from(container),
        _ => crate::image_combine::store::source_path(&source.source).to_owned(),
    };
    let mut naming = crate::anim_export_ui::SourceNaming::from_path(path.clone());
    naming.source_ext = crate::export_batch::source_ext(&composite);
    naming.filename = match &source.source {
        CombineSourceRef::File { .. } => crate::capture::basename_for_path(&path),
        CombineSourceRef::ZipEntry { entry_name, .. } => {
            let stem = std::path::Path::new(crate::zip_loader::entry_basename(entry_name))
                .file_stem()
                .and_then(|s| s.to_str())
                .map(crate::capture::basename_from_text)
                .unwrap_or_else(|| "entry".into());
            format!("{}_{stem}", crate::capture::basename_for_path(&path))
        }
        CombineSourceRef::PdfPage { page_num, .. } => format!(
            "{}_p{:04}",
            crate::capture::basename_for_path(&path),
            page_num + 1
        ),
    };
    naming
}

pub(super) fn available_preview_size(
    doc: &LoopAnimDoc,
    aspect: AspectRatio,
    format: ExportFormat,
) -> [u32; 2] {
    LoopAnimExportOptions {
        aspect,
        format,
        ..Default::default()
    }
    .preview_size(doc)
}

pub(super) fn paint_frozen_canvas(
    ui: &mut egui::Ui,
    edit: &Editing,
    state: &LoopAnimUiState,
    phase: f32,
    size: [u32; 2],
) {
    let rect = ui
        .allocate_exact_size(ui.available_size(), egui::Sense::hover())
        .0;
    let crop = camera_crop(
        &edit.doc,
        phase,
        rect_array(state.aspect.crop(edit.doc.work_size)),
    );
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::unique("loop_anim_frozen_canvas_phase"), phase)
    });
    let paint = CanvasTransform::fit(rect.shrink(8.), size, 1., egui::Vec2::ZERO).rect();
    ui.painter()
        .with_clip_rect(rect)
        .add(egui_wgpu::Callback::new_paint_callback(
            paint.intersect(rect),
            LoopAnimShaderCallback {
                overlay_colors: crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                view: CanvasView::Preview,
                overlay: None,
                preview: edit.preview.clone(),
                doc: edit.doc.clone(),
                phase,
                paint,
                crop,
            },
        ));
}

#[cfg(test)]
mod book_receipt_tests {
    use super::*;

    fn make_operation() -> (
        Operation,
        std::sync::mpsc::Sender<DepthExportEvent<LoopAnimExportOutcome>>,
    ) {
        let app = crate::app::setup_app_for_test();
        let (job, tx, _) = DepthExportJob::controlled_typed_for_test();
        (
            Operation {
                job: job.into(),
                allocation_bytes: 0,
                options: Default::default(),
                completed: 0,
                total: 1,
                stopping: false,
                started: Instant::now(),
                _lease: Arc::new(app.local_ai_activity_lease()),
            },
            tx,
        )
    }

    #[test]
    fn book_receipt_retains_the_receiver_until_applied_and_handles_both_disconnects() {
        for applied_first in [false, true] {
            let (mut operation, worker) = make_operation();
            let (applied, rx) = std::sync::mpsc::channel();
            if applied_first {
                applied
                    .send(LoopAnimExportOutcome::BookApplied {
                        path: None,
                        notice: "once".into(),
                    })
                    .unwrap();
            }
            worker
                .send(DepthExportEvent::Finished(Ok(
                    LoopAnimExportOutcome::BookOwned { rx },
                )))
                .unwrap();
            if !applied_first {
                assert!(operation.terminal().is_none());
                operation.cancel();
                applied
                    .send(LoopAnimExportOutcome::BookApplied {
                        path: None,
                        notice: "once".into(),
                    })
                    .unwrap();
            }
            assert!(
                matches!(operation.terminal(), Some(LoopAnimExportOutcome::BookApplied { notice, .. }) if notice == "once")
            );
        }
        let (mut operation, worker) = make_operation();
        drop(worker);
        assert!(matches!(
            operation.terminal(),
            Some(LoopAnimExportOutcome::Failed(_))
        ));
        let (mut book_operation, worker) = make_operation();
        let Job::Encoding(job) = book_operation.job else {
            unreachable!()
        };
        book_operation.job = Job::BookEncoding(job);
        drop(worker);
        assert!(
            matches!(
                book_operation.terminal(),
                Some(LoopAnimExportOutcome::BookApplied { path: None, .. })
            ),
            "book owner supplies the interruption notice"
        );
        let (mut operation, worker) = make_operation();
        let (applied, rx) = std::sync::mpsc::channel();
        worker
            .send(DepthExportEvent::Finished(Ok(
                LoopAnimExportOutcome::BookOwned { rx },
            )))
            .unwrap();
        drop(applied);
        assert!(matches!(
            operation.terminal(),
            Some(LoopAnimExportOutcome::Failed(_))
        ));
    }
}
