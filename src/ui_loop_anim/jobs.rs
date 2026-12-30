//! Bounded mask work. Admission owns the lease before the thread can start.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MaskJobKind {
    Subject,
    Regions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MaskJobHistory {
    Record,
    /// The preset already recorded its before-document; the modal job cannot
    /// interleave another edit before completing that same user operation.
    ExtendPreset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MaskJobRequest {
    pub kind: MaskJobKind,
    pub history: MaskJobHistory,
}

impl MaskJobRequest {
    pub fn new(kind: MaskJobKind) -> Self {
        Self {
            kind,
            history: MaskJobHistory::Record,
        }
    }

    pub fn preset_subject() -> Self {
        Self {
            kind: MaskJobKind::Subject,
            history: MaskJobHistory::ExtendPreset,
        }
    }
}

impl From<MaskJobKind> for MaskJobRequest {
    fn from(kind: MaskJobKind) -> Self {
        Self::new(kind)
    }
}

impl MaskJobKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Subject => "被写体を選んでいます…",
            Self::Regions => "領域を分けています…",
        }
    }
}

pub(super) type MaskLease = Option<Arc<crate::app::LocalAiActivityLease>>;

pub(super) struct MaskJob {
    cancel: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<Result<local_adjust_core::LocalMask, String>>>,
}

impl MaskJob {
    pub(super) fn spawn(
        ctx: egui::Context,
        lease: MaskLease,
        work: impl FnOnce(&AtomicBool) -> Result<local_adjust_core::LocalMask, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let lease = lease.map(|lease| lease.worker_execution());
        std::thread::Builder::new()
            .name("loop-anim-mask".into())
            .spawn(move || {
                let result = if worker_cancel.load(Ordering::Acquire) {
                    Err("キャンセルしました".into())
                } else {
                    work(&worker_cancel)
                };
                // Inference and its transient session are finished before the
                // terminal is published. The phase/tail retains its other Arc.
                drop(lease);
                let _ = tx.send(result);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            })
            .map_err(|e| format!("マスクの処理を開始できません: {e}"))?;
        Ok(Self {
            cancel,
            rx: Some(rx),
        })
    }

    pub(super) fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub(super) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    pub(super) fn pending(&self) -> bool {
        self.rx.is_some()
    }

    pub(super) fn poll(&mut self) -> Option<Result<local_adjust_core::LocalMask, String>> {
        let received = self.rx.as_ref()?.try_recv();
        let result = match received {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("マスクの処理が中断されました".into()),
        };
        self.rx = None;
        Some(result)
    }

    #[cfg(test)]
    pub(super) fn controlled(
        rx: mpsc::Receiver<Result<local_adjust_core::LocalMask, String>>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            rx: Some(rx),
            cancel,
        }
    }
}

impl Drop for MaskJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl App {
    pub(super) fn start_loop_anim_mask_job(
        &mut self,
        ctx: &egui::Context,
        request: impl Into<MaskJobRequest>,
    ) {
        let MaskJobRequest { kind, history } = request.into();
        let Some(session) = self.loop_anim.as_mut() else {
            return;
        };
        let LoopAnimPhase::Editing(edit) = &mut session.0.phase else {
            return;
        };
        let slot = session
            .0
            .ui
            .selected_layer
            .map_or(SlotId::Freeze, SlotId::Layer);
        if mask::mask_ref(&edit.doc, slot).is_none() {
            return;
        }
        edit.finish_stroke(&mut session.0.ui.mask);
        edit.finish_parameters();
        let source = edit.source.clone();
        let thresholds = (
            session.0.ui.mask.edge.clamp(0., 255.),
            session.0.ui.mask.ink.clamp(0., 255.),
            session.0.ui.mask.boundary_gap.round().clamp(0., 8.) as usize,
        );
        let color_tolerance = session.0.ui.mask.region_color_tolerance;
        let min_area = session.0.ui.mask.region_min_area.max(1);
        let model = self.subject_matte_path.clone();
        if kind == MaskJobKind::Subject && model.is_none() {
            self.show_feedback_warning("被写体の選択には編集用の追加ファイルが必要です".into());
            return;
        }
        let lease =
            (kind == MaskJobKind::Subject).then(|| Arc::new(self.local_ai_activity_lease()));
        if kind == MaskJobKind::Subject {
            self.ensure_ai_runtime();
        }
        let runtime = self.ai_runtime_init.clone();
        let job = MaskJob::spawn(ctx.clone(), lease.clone(), move |cancel| match kind {
            MaskJobKind::Subject => {
                let runtime = match runtime.wait_terminal_while(|| !cancel.load(Ordering::Acquire))
                {
                    crate::ai::runtime::AiRuntimeInitWait::Ready(runtime) => runtime,
                    crate::ai::runtime::AiRuntimeInitWait::Failed(error) => {
                        return Err(format!("AI ランタイム初期化失敗: {error}"));
                    }
                    crate::ai::runtime::AiRuntimeInitWait::Cancelled => {
                        return Err("被写体の選択をキャンセルしました".into());
                    }
                };
                crate::ui_adjustment_panel::run_local_adjust_subject_segmentation(
                    runtime,
                    model.expect("subject model admitted on UI"),
                    source,
                    cancel,
                )
                .map(|mask| {
                    local_adjust_core::LocalMask::Subject(
                        local_adjust_core::SubjectMask::from_raster(mask),
                    )
                })
            }
            MaskJobKind::Regions => {
                crate::ui_adjustment_panel::build_local_adjust_region_segmentation(
                    &source,
                    None,
                    crate::app::LocalAdjustRegionSegmentationScope::Full,
                    color_tolerance,
                    min_area,
                    thresholds.0,
                    thresholds.1,
                    thresholds.2,
                )
                .map(local_adjust_core::LocalMask::Segmentation)
            }
        });
        match job {
            Ok(job) => {
                // No input or other owner can change the phase during this UI call.
                let session = self.loop_anim.as_mut().unwrap();
                let LoopAnimPhase::Editing(edit) = std::mem::replace(
                    &mut session.0.phase,
                    LoopAnimPhase::Loading(Loading::Failed(String::new())),
                ) else {
                    unreachable!()
                };
                session.0.phase = LoopAnimPhase::MaskJobPending {
                    kind,
                    history,
                    job,
                    lease,
                    edit,
                    slot,
                };
                session.0.ui.short_space = None;
                ctx.request_repaint();
            }
            Err(message) => {
                crate::logger::log(format!("loop_anim: {message}"));
                self.show_feedback_error(message);
            }
        }
    }
}

impl Session {
    pub(super) fn poll_mask_job(&mut self) -> Option<String> {
        let LoopAnimPhase::MaskJobPending { job, .. } = &mut self.phase else {
            return None;
        };
        let result = job.poll()?;
        let cancelled = job.cancelled();
        let LoopAnimPhase::MaskJobPending {
            mut edit,
            slot,
            history,
            ..
        } = std::mem::replace(
            &mut self.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        )
        else {
            unreachable!()
        };
        let failure = if cancelled {
            edit.notice = "マスクの処理をキャンセルしました".into();
            None
        } else {
            match result {
                Ok(generated) => {
                    let mut next = (*edit.doc).clone();
                    let mask = mask::mask_mut(&mut next, slot)
                        .expect("mask job owns the editing document");
                    mask.source = generated;
                    self.ui.mask.selected_shape = None;
                    let adopted = match history {
                        MaskJobHistory::Record => edit.adopt(next, false),
                        MaskJobHistory::ExtendPreset => {
                            edit.pending_previews.remove(&slot);
                            edit.doc = Arc::new(next);
                            edit.refresh_previews();
                            edit.changed()
                        }
                    };
                    match adopted {
                        Ok(()) => {
                            if history == MaskJobHistory::Record {
                                let layer = self.ui.selected_layer;
                                set_canvas_target(
                                    &mut edit,
                                    &mut self.ui,
                                    layer,
                                    CanvasMode::Range,
                                );
                            }
                            if history == MaskJobHistory::ExtendPreset {
                                // A preset selects a new procedural mask, whose
                                // original range is not the manual Base target.
                                // Ordinary mask jobs retain the user's target.
                                self.ui.mask.target = crate::app::LocalAdjustMaskEditTarget::None;
                            }
                            if history == MaskJobHistory::Record {
                                edit.notice.clear();
                            }
                            None
                        }
                        Err(message) => Some(message),
                    }
                }
                Err(message) => Some(message),
            }
        };
        if let Some(message) = &failure {
            edit.notice = message.clone();
        }
        self.phase = LoopAnimPhase::Editing(edit);
        failure
    }
}
