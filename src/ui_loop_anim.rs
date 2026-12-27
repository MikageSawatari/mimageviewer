//! ROOT-owned animation modal. Source I/O and derivation run on workers.
use crate::app::App;
use crate::grid_item::GridItem;
use crate::image_combine::CombineSourceRef;
use crate::loop_anim::{derive::*, model::*, render::*, source};
use crate::ui_dialogs::steady_modal;
use crate::ui_helpers::PanelSlider;
use eframe::egui;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
mod canvas_input;
mod export_dialog;
mod exporting;
mod jobs;
mod mask;
mod opening;
mod stage_d;
use jobs::{MaskJob, MaskJobHistory, MaskJobKind, MaskJobRequest, MaskLease};
use mask::{MaskUi, Stroke};
use opening::{LoadPlan, OpenRequest, ReadJob, ReadRequest};

const LOOP_ANIM_TITLE: &str = "ループアニメーション";

pub(crate) struct LoopAnimSession(Box<Session>);
/// One cancelled session owns all resources until every worker terminal arrives.
pub(crate) struct LoopAnimTail(Box<Session>);

/// Modal lifecycle fixture without textures, GPU resources, or source workers.
#[cfg(test)]
pub(crate) fn loop_anim_modal_for_test() -> LoopAnimSession {
    LoopAnimSession(Box::new(Session {
        phase: LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ui: tests::state(),
        underlay: [0; 3],
        uploaded_frame: None,
        autosave: None,
        origin: LoopAnimOrigin::New,
        export_options: Default::default(),
    }))
}

struct Session {
    phase: LoopAnimPhase,
    ui: LoopAnimUiState,
    underlay: [u8; 3],
    uploaded_frame: Option<u64>,
    autosave: Option<crate::loop_anim::autosave::LoopAnimAutosave>,
    origin: LoopAnimOrigin,
    export_options: LoopAnimExportOptions,
}

#[cfg(test)]
impl App {
    pub(crate) fn dialog_stability_loop_draft(&mut self) {
        let path = crate::data_dir::get().join("dialog-loop.png");
        let source = LoopAnimSource {
            source: CombineSourceRef::File { path: path.clone() },
            composition_identity: None,
            annotation_space: None,
        };
        self.loop_anim = Some(LoopAnimSession(Box::new(Session {
            phase: LoopAnimPhase::ChooseDraft {
                reason: "固定の構成エラー".into(),
                plan: LoadPlan {
                    request: OpenRequest {
                        source,
                        index: None,
                        long_edge: 1280,
                    },
                    candidate: None,
                    replace_draft: false,
                    origin: LoopAnimOrigin::New,
                    export_options: None,
                    snapshot: opening::Snapshot::Capture(
                        crate::ui_dialogs::image_combine::resolver::SourcePreparation {
                            page_key: path.display().to_string(),
                            page_params: None,
                        },
                    ),
                },
            },
            ui: LoopAnimUiState {
                selected_layer: None,
                camera_settings_open: false,
                pending_settings_scroll: None,
                playback: Playback::Paused(0.),
                aspect: AspectRatio::Source,
                canvas_mode: CanvasMode::Effect,
                zoom: 1.,
                pan: egui::Vec2::ZERO,
                path: vec![],
                line_input: None,
                ripple_drag: None,
                short_space: None,
                mask: MaskUi::default(),
                view_drag: None,
            },
            underlay: [20, 30, 40],
            uploaded_frame: None,
            autosave: None,
            origin: LoopAnimOrigin::New,
            export_options: LoopAnimExportOptions::default(),
        })));
    }
}

#[derive(Clone)]
enum LoopAnimOrigin {
    New,
    Reopen {
        output_key: String,
        output_path: std::path::PathBuf,
        format: ExportFormat,
    },
}

enum LoopAnimPhase {
    Reading {
        request: ReadRequest,
        job: ReadJob,
    },
    ChooseDraft {
        plan: LoadPlan,
        reason: String,
    },
    ConfirmReset(Editing),
    ExportDialog {
        edit: Editing,
        dialog: export_dialog::Dialog,
        frozen_phase: f32,
    },
    Exporting {
        edit: Editing,
        operation: exporting::Operation,
        frozen_phase: f32,
    },
    ExportDone {
        edit: Editing,
        summary: exporting::Summary,
        frozen_phase: f32,
    },
    Loading(Loading),
    Editing(Editing),
    MaskJobPending {
        kind: MaskJobKind,
        history: MaskJobHistory,
        job: MaskJob,
        lease: MaskLease,
        edit: Editing,
        slot: SlotId,
    },
}

enum Loading {
    Source {
        plan: LoadPlan,
        job: source::SourceJob,
    },
    Upload {
        plan: LoadPlan,
        prepared: source::PreparedSource,
    },
    Failed(String),
}

struct Editing {
    doc: Arc<LoopAnimDoc>,
    revision: u64,
    worker: DeriveWorker,
    uploads: UploadState,
    gpu: Arc<LoopAnimGpuSet>,
    preview: Arc<LoopAnimPreview>,
    source: Arc<egui::ColorImage>,
    mask_image: Arc<local_adjust_core::RgbaImageBuf>,
    history: crate::loop_anim::history::History,
    stroke: Option<Stroke>,
    pending_previews: BTreeMap<SlotId, (u64, Arc<StrokePreview>)>,
    parameter_before: Option<Arc<LoopAnimDoc>>,
    notice: String,
    #[cfg(test)]
    synced_rects: Vec<local_adjust_core::MaskRect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsScrollTarget {
    Selection,
    Camera,
}

#[derive(Clone)]
struct LoopAnimUiState {
    selected_layer: Option<u32>,
    camera_settings_open: bool,
    pending_settings_scroll: Option<SettingsScrollTarget>,
    playback: Playback,
    aspect: AspectRatio,
    canvas_mode: CanvasMode,
    zoom: f32,
    pan: egui::Vec2,
    path: Vec<[f32; 2]>,
    line_input: LineInput,
    ripple_drag: Option<RippleCenterDrag>,
    short_space: Option<(Instant, Option<egui::Pos2>)>,
    mask: MaskUi,
    view_drag: Option<ViewDrag>,
}

// Only accepted line releases participate; egui's global click history is
// intentionally ignored. EdgeTime preserves real intervals through frame stalls.
// Press-time work coordinates live in PointerOwner.
#[derive(Clone)]
struct LineClick {
    time: egui::EdgeTime,
    position: egui::Pos2,
}
type LineInput = Option<LineClick>;

fn show_selected_settings(state: &mut LoopAnimUiState) {
    state.camera_settings_open = false;
    state.pending_settings_scroll = Some(SettingsScrollTarget::Selection);
}

#[derive(Clone, Copy)]
enum ViewDrag {
    Pan {
        button: egui::PointerButton,
        start: egui::Pos2,
        pan: egui::Vec2,
    },
    Zoom {
        start: egui::Pos2,
        pan: egui::Vec2,
        zoom: f32,
    },
    AwaitRelease(egui::PointerButton),
}

impl ViewDrag {
    fn button(self) -> egui::PointerButton {
        match self {
            Self::Pan { button, .. } | Self::AwaitRelease(button) => button,
            Self::Zoom { .. } => egui::PointerButton::Primary,
        }
    }
}

#[derive(Clone)]
struct RippleCenterDrag {
    layer_id: u32,
    index: usize,
    center: [f32; 2],
    pointer_work: [f32; 2],
}

const RIPPLE_HANDLE_RADIUS: f32 = 5.0;

#[derive(Default)]
struct CanvasInput {
    pointer: Option<egui::Pos2>,
    pressed_at: Option<egui::Pos2>,
    dragged: bool,
    held: bool,
    released: bool,
    clicked: bool,
    line_origin: Option<[f32; 2]>,
    time: f64,
    edge_time: Option<egui::EdgeTime>,
    long_press: bool,
    click_options: egui::InputOptions,
    focused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CanvasMode {
    Effect,
    Range,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputOwner {
    Effect,
    Mask,
}

fn point_effect(effect: &LoopAnimEffect) -> bool {
    matches!(
        effect,
        LoopAnimEffect::Flow(_) | LoopAnimEffect::Sway(_) | LoopAnimEffect::Ripple(_)
    )
}

fn canvas_input_owner(doc: &LoopAnimDoc, state: &LoopAnimUiState) -> InputOwner {
    if state.canvas_mode == CanvasMode::Effect
        && doc
            .layers
            .iter()
            .any(|l| Some(l.id) == state.selected_layer && point_effect(&l.effect))
    {
        InputOwner::Effect
    } else {
        InputOwner::Mask
    }
}

fn set_canvas_target(
    edit: &mut Editing,
    state: &mut LoopAnimUiState,
    layer: Option<u32>,
    mode: CanvasMode,
) {
    let changed_layer = state.selected_layer != layer;
    let old_owner = canvas_input_owner(&edit.doc, state);
    let mode = if changed_layer {
        CanvasMode::Effect
    } else {
        mode
    };
    // New panel layers can exist only in its document copy. Their ID alone
    // determines mode initialization; no lookup of the new layer is needed.
    state.selected_layer = layer;
    state.canvas_mode = mode;
    if changed_layer || old_owner != canvas_input_owner(&edit.doc, state) {
        edit.apply_mask_cleanup(
            &mut state.mask,
            crate::mask_edit::mask_interruption_cleanup(true),
        );
        state.path.clear();
        state.line_input = None;
        state.ripple_drag = None;
        state.view_drag = None;
        state.short_space = None;
    }
}

fn set_mask_paint(
    state: &mut LoopAnimUiState,
    paint: bool,
    set_target: &mut impl FnMut(&mut LoopAnimUiState, Option<u32>, CanvasMode),
) {
    state.mask.paint = paint;
    set_target(state, state.selected_layer, CanvasMode::Range);
}
fn initial_freeze(size: [u32; 2]) -> AnimMask {
    AnimMask {
        source: local_adjust_core::LocalMask::RasterVector(
            local_adjust_core::RasterVectorMask::empty(size[0] as usize, size[1] as usize),
        ),
        ..Default::default()
    }
}
fn initial_camera(_size: [u32; 2], aspect: AspectRatio) -> CameraMotion {
    CameraMotion::new(aspect)
}

#[derive(Clone)]
enum Playback {
    Paused(f32),
    Playing { started: Instant, position: f32 },
}
impl Playback {
    fn phase(&self, now: Instant, period: f32) -> f32 {
        match self {
            Self::Paused(p) => *p,
            Self::Playing { started, position } => crate::loop_anim::timing::phase(
                f64::from(*position)
                    + now.duration_since(*started).as_secs_f64() / f64::from(period),
            ),
        }
    }
    fn toggle(&mut self, now: Instant, period: f32) {
        let position = self.phase(now, period);
        *self = match self {
            Self::Paused(_) => Self::Playing {
                started: now,
                position,
            },
            Self::Playing { .. } => Self::Paused(position),
        };
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum LoopAnimCloseReason {
    User,
    AppExit,
    RemoteAcquired,
    LoadFailed,
}

impl App {
    pub(crate) fn install_loop_anim_draft_writer(
        &mut self,
        writer: Option<crate::loop_anim::draft_writer::LoopAnimDraftWriter>,
        ctx: &egui::Context,
    ) {
        self.loop_anim_draft_writer = writer.map(|writer| {
            writer.set_repaint_context(ctx.clone());
            writer
        });
    }

    /// Exporting remains owned until App consumes its terminal and store effects,
    /// including a terminal already queued by a worker retained in the Remote tail.
    pub(crate) fn loop_anim_writes_pending(&self) -> bool {
        self.loop_anim_draft_writer
            .as_ref()
            .is_some_and(|writer| writer.is_busy())
            || self
                .loop_anim
                .as_ref()
                .map(|session| &session.0)
                .into_iter()
                .chain(self.loop_anim_tail.as_ref().map(|tail| &tail.0))
                .any(|session| matches!(session.phase, LoopAnimPhase::Exporting { .. }))
    }

    fn loop_anim_target(
        &self,
        clicked: Option<usize>,
        background: bool,
    ) -> Result<usize, &'static str> {
        if self.remote_session_blocks_local_control() {
            return Err("リモート接続中は使えません");
        }
        if self.loop_anim_tail.is_some() {
            return Err("前の処理を終わらせています");
        }
        if let Some(reason) = self.loop_anim_open_migration_reason() {
            return Err(reason);
        }
        if self.fullscreen_idx.is_some() || !self.grid_item_input_allowed() {
            return Err("一覧の準備中です");
        }
        if self.has_page_edit_producers() {
            return Err("マスクを作っています。終わってから開いてください");
        }
        if background {
            return Err("1 枚の画像を選んでください");
        }
        let mut indices = self
            .checked
            .iter()
            .copied()
            .chain(clicked.filter(|_| self.checked.is_empty()));
        let index = indices.next().ok_or("1 枚の画像を選んでください")?;
        if indices.next().is_some() || !self.smart_folder_rule_qualifies_index(index) {
            return Err("1 枚の画像を選んでください");
        }
        if !matches!(
            self.items.get(index),
            Some(GridItem::Image(_) | GridItem::ZipImage { .. } | GridItem::PdfPage { .. })
        ) {
            return Err("1 枚の静止画を選んでください");
        }
        if self.fs_entry_is_animated(index) {
            return Err("アニメーション画像は素材にできません");
        }
        Ok(index)
    }

    pub(crate) fn loop_anim_disabled_reason(
        &self,
        clicked: Option<usize>,
        background: bool,
    ) -> Option<String> {
        self.loop_anim_target(clicked, background)
            .err()
            .map(str::to_owned)
    }

    pub(crate) fn open_loop_anim(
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
        let index = match self.loop_anim_target(clicked, background) {
            Ok(index) => index,
            Err(message) => {
                self.show_feedback_warning(message.into());
                return;
            }
        };
        let source = match &self.items[index] {
            GridItem::Image(path) => CombineSourceRef::File { path: path.clone() },
            GridItem::ZipImage {
                zip_path,
                entry_name,
            } => CombineSourceRef::ZipEntry {
                zip_path: zip_path.clone(),
                entry_name: entry_name.clone(),
            },
            GridItem::PdfPage {
                pdf_path, page_num, ..
            } => CombineSourceRef::PdfPage {
                pdf_path: pdf_path.clone(),
                page_num: *page_num,
            },
            _ => return,
        };
        let source = LoopAnimSource {
            source,
            composition_identity: None,
            annotation_space: None,
        };
        let snapshot = self.vram_accounting_snapshot();
        use crate::vram_budget::{VramSubsystem, rgba8_texels_to_bytes};
        let thumbs = [
            VramSubsystem::Thumbnails,
            VramSubsystem::ThumbTextures,
            VramSubsystem::ThumbAdjustTex,
        ]
        .into_iter()
        .map(|kind| snapshot.subsystem_texels(kind))
        .sum();
        let budget = crate::flipbook::model::flipbook_texel_budget(
            self.vram_pool_budget(),
            snapshot
                .total_bytes()
                .saturating_sub(rgba8_texels_to_bytes(thumbs)),
        );
        let long_edge = choose_work_long_edge(rgba8_texels_to_bytes(budget));
        let Some(writer) = self.loop_anim_draft_writer.clone() else {
            self.show_feedback_error("作業の保存を準備できませんでした".into());
            return;
        };
        let request = OpenRequest {
            source,
            index: Some(index),
            long_edge,
        };
        let job = match ReadJob::spawn(writer, &request, ctx.clone(), self.input_seq) {
            Ok(job) => job,
            Err(message) => {
                crate::logger::log(format!("loop_anim: {message}"));
                self.show_feedback_error(message);
                return;
            }
        };
        if crate::perf::is_enabled() {
            crate::perf::event(
                "loop_anim",
                "open_request",
                None,
                self.input_seq,
                &[("long_edge", long_edge.into())],
            );
        }
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        self.loop_anim = Some(LoopAnimSession(Box::new(Session::reading(
            ReadRequest::New(request),
            job,
            self.settings.fullscreen_image_margin_color,
            self.loop_anim_last_export_options
                .clone()
                .unwrap_or_default(),
        ))));
        ctx.request_repaint();
    }

    pub(crate) fn accept_loop_anim_root_close(
        &mut self,
        ctx: &egui::Context,
        intent: crate::app::root_lifecycle::RootCloseIntent,
    ) -> bool {
        use crate::app::root_lifecycle::RootCloseIntent;
        let tray = intent != RootCloseIntent::ApplicationQuit
            && (intent == RootCloseIntent::TrayHide
                || (self.settings.minimize_to_tray_on_close && self.tray_controller.is_some()));
        if !tray {
            end_panel_wheel_owner(ctx);
            self.close_loop_anim(LoopAnimCloseReason::AppExit);
        }
        false
    }

    pub(crate) fn close_loop_anim(&mut self, reason: LoopAnimCloseReason) {
        let Some(mut session) = self.loop_anim.take() else {
            return;
        };
        match &mut session.0.phase {
            LoopAnimPhase::Editing(edit)
            | LoopAnimPhase::MaskJobPending { edit, .. }
            | LoopAnimPhase::ConfirmReset(edit)
            | LoopAnimPhase::ExportDialog { edit, .. }
            | LoopAnimPhase::Exporting { edit, .. }
            | LoopAnimPhase::ExportDone { edit, .. } => {
                edit.finish_stroke(&mut session.0.ui.mask);
                edit.finish_parameters();
                edit.clear_previews();
            }
            _ => {}
        }
        session.0.cancel_jobs();
        self.poll_loop_anim_export(&mut session.0);
        self.flush_loop_anim_autosave(&mut session.0, Instant::now(), true);
        // Remote keeps a UI-side completion owner. Other closes discard their
        // results; workers retain their own lease until the actual end of work.
        if matches!(reason, LoopAnimCloseReason::RemoteAcquired)
            && !session.0.drain_cancelled_jobs()
        {
            debug_assert!(self.loop_anim_tail.is_none());
            self.loop_anim_tail = Some(LoopAnimTail(session.0));
        }
        if matches!(reason, LoopAnimCloseReason::RemoteAcquired) {
            self.show_feedback_warning(
                "リモート接続が始まったため、ループアニメーションを閉じました。作業は保存されています".into(),
            );
        }
    }

    pub(crate) fn poll_loop_anim_tail(&mut self, ctx: &egui::Context) {
        let errors = self
            .loop_anim_draft_writer
            .as_ref()
            .map(|w| w.errors())
            .unwrap_or_default();
        for message in errors {
            self.show_feedback_error(message);
        }
        if let Some(mut tail) = self.loop_anim_tail.take() {
            self.poll_loop_anim_export(&mut tail.0);
            if !tail.0.drain_cancelled_jobs() {
                self.loop_anim_tail = Some(tail);
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        self.poll_loop_anim_index(ctx);
    }

    pub(crate) fn loop_anim_vram_bytes(&self) -> u64 {
        self.loop_anim.as_ref().map_or(0, |s| s.0.vram_bytes())
            + self.loop_anim_tail.as_ref().map_or(0, |s| s.0.vram_bytes())
    }

    pub(crate) fn draw_loop_anim(&mut self, ctx: &egui::Context) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let Some(mut session) = self.loop_anim.take() else {
            return;
        };
        let overlay_colors = self.local_adjust_mask_color_preset.colors();
        let now = Instant::now();
        let began = now;
        // A pre-adoption child owns this delivery before a ready worker can
        // replace it. In particular, Escape cannot adopt a recipe and then save
        // it while trying to cancel its Loading screen in the same frame.
        let before_adoption = matches!(
            session.0.phase,
            LoopAnimPhase::Reading { .. } | LoopAnimPhase::Loading(_)
        );
        let initial_outcome = before_adoption.then(|| {
            draw_session_with_palette(
                ctx,
                &mut session.0,
                now,
                &self.keymap,
                self.wgpu_render_state.as_ref(),
                self.subject_matte_path.is_some(),
                overlay_colors,
                Some(&mut self.local_adjust_mask_color_preset),
            )
        });
        if !matches!(
            initial_outcome.as_ref(),
            Some(Ok((true, _, _))) | Some(Err(_))
        ) {
            self.poll_loop_anim_open(&mut session.0, ctx);
            session.0.poll(ctx, self.wgpu_render_state.as_ref());
        }
        let poll_error = match (&mut session.0.phase, self.wgpu_render_state.as_ref()) {
            (
                LoopAnimPhase::Editing(edit)
                | LoopAnimPhase::ConfirmReset(edit)
                | LoopAnimPhase::ExportDialog { edit, .. }
                | LoopAnimPhase::ExportDone { edit, .. },
                Some(render),
            ) => edit.poll(ctx, render, &mut session.0.uploaded_frame).err(),
            (LoopAnimPhase::Editing(_) | LoopAnimPhase::ConfirmReset(_), None) => {
                Some("GPU の描画を利用できません".into())
            }
            _ => None,
        };
        let mut failed = match &session.0.phase {
            LoopAnimPhase::Loading(Loading::Failed(message)) => Some(message.clone()),
            _ => poll_error,
        };
        let mask_pending = matches!(session.0.phase, LoopAnimPhase::MaskJobPending { .. });
        let outcome = initial_outcome.unwrap_or_else(|| {
            draw_session_with_palette(
                ctx,
                &mut session.0,
                now,
                &self.keymap,
                self.wgpu_render_state.as_ref(),
                self.subject_matte_path.is_some(),
                overlay_colors,
                Some(&mut self.local_adjust_mask_color_preset),
            )
        });
        let (close, mask_request, action) = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                failed = Some(error);
                (false, None, ModalAction::None)
            }
        };
        // The child that owned this frame handles Cancel/Esc before its
        // terminal is harvested, including completion in the same frame.
        if let Some(message) = session.0.poll_mask_job() {
            crate::logger::log(format!("loop_anim: {message}"));
            self.show_feedback_error(message);
        }
        if mask_pending && matches!(session.0.phase, LoopAnimPhase::Editing(_)) {
            ctx.request_repaint();
        }
        if !close {
            self.apply_loop_anim_modal_action(&mut session.0, action, ctx);
            self.handle_loop_anim_export_dialog(&mut session.0, ctx);
        }
        self.poll_loop_anim_export(&mut session.0);
        self.poll_loop_anim_index(ctx);
        self.flush_loop_anim_autosave(&mut session.0, now, false);
        if let Some(due) = session.0.autosave.as_ref().and_then(|save| save.due) {
            if due > now {
                ctx.request_repaint_after(due.duration_since(now));
            }
        }
        self.loop_anim = Some(session);
        if let Some(message) = failed {
            end_panel_wheel_owner(ctx);
            crate::logger::log(format!("loop_anim: {message}"));
            self.show_feedback_error(message);
            self.close_loop_anim(LoopAnimCloseReason::LoadFailed);
        } else if close {
            end_panel_wheel_owner(ctx);
            self.close_loop_anim(LoopAnimCloseReason::User);
        } else if let Some(request) = mask_request {
            self.start_loop_anim_mask_job(ctx, request);
        }
        if crate::perf::is_enabled() {
            crate::perf::event(
                "loop_anim",
                "frame",
                None,
                self.input_seq,
                &[(
                    "ms",
                    began.elapsed().as_secs_f64().mul_add(1000.0, 0.0).into(),
                )],
            );
        }
    }
}

impl Session {
    fn reading(
        request: ReadRequest,
        job: ReadJob,
        underlay: [u8; 3],
        export_options: LoopAnimExportOptions,
    ) -> Self {
        Self {
            phase: LoopAnimPhase::Reading { request, job },
            ui: LoopAnimUiState {
                selected_layer: None,
                camera_settings_open: false,
                pending_settings_scroll: None,
                playback: Playback::Paused(0.),
                aspect: export_options.aspect,
                canvas_mode: CanvasMode::Effect,
                zoom: 1.,
                pan: egui::Vec2::ZERO,
                path: Vec::new(),
                line_input: None,
                ripple_drag: None,
                short_space: None,
                mask: MaskUi::default(),
                view_drag: None,
            },
            underlay,
            uploaded_frame: None,
            autosave: None,
            origin: LoopAnimOrigin::New,
            export_options,
        }
    }
    fn cancel_jobs(&mut self) {
        match &mut self.phase {
            LoopAnimPhase::Reading { job, .. } => job.cancel(),
            LoopAnimPhase::Loading(Loading::Source { job, .. }) => job.cancel(),
            LoopAnimPhase::Editing(edit)
            | LoopAnimPhase::ConfirmReset(edit)
            | LoopAnimPhase::ExportDialog { edit, .. }
            | LoopAnimPhase::ExportDone { edit, .. } => edit.worker.cancel(),
            LoopAnimPhase::Exporting {
                operation, edit, ..
            } => {
                operation.cancel();
                edit.worker.cancel();
            }
            LoopAnimPhase::MaskJobPending { job, edit, .. } => {
                job.cancel();
                edit.worker.cancel();
            }
            _ => {}
        }
    }

    fn drain_cancelled_jobs(&mut self) -> bool {
        match &mut self.phase {
            LoopAnimPhase::Exporting { .. } => false,
            LoopAnimPhase::Reading { job, .. } => job.drain(),
            LoopAnimPhase::Loading(Loading::Source { job, .. }) => job.discard_if_finished(),
            LoopAnimPhase::Editing(edit)
            | LoopAnimPhase::ConfirmReset(edit)
            | LoopAnimPhase::ExportDialog { edit, .. }
            | LoopAnimPhase::ExportDone { edit, .. } => {
                let _ = edit.worker.poll(edit.revision);
                !edit.worker.is_busy()
            }
            LoopAnimPhase::MaskJobPending {
                job, lease, edit, ..
            } => {
                if job.poll().is_some() {
                    drop(lease.take());
                }
                let _ = edit.worker.poll(edit.revision);
                !job.pending() && !edit.worker.is_busy()
            }
            _ => true,
        }
    }

    fn vram_bytes(&self) -> u64 {
        let export = match &self.phase {
            LoopAnimPhase::Exporting { operation, .. } => operation.allocation_bytes,
            _ => 0,
        };
        export
            + match &self.phase {
                LoopAnimPhase::Editing(edit)
                | LoopAnimPhase::MaskJobPending { edit, .. }
                | LoopAnimPhase::ConfirmReset(edit)
                | LoopAnimPhase::ExportDialog { edit, .. }
                | LoopAnimPhase::Exporting { edit, .. }
                | LoopAnimPhase::ExportDone { edit, .. } => {
                    edit.gpu.resident_bytes() + edit.preview.draw_bytes() + edit.stroke_vram_bytes()
                }
                _ => 0,
            }
    }

    fn poll(&mut self, ctx: &egui::Context, render: Option<&egui_wgpu::RenderState>) {
        if matches!(
            self.phase,
            LoopAnimPhase::MaskJobPending { .. }
                | LoopAnimPhase::Reading { .. }
                | LoopAnimPhase::ChooseDraft { .. }
        ) {
            return;
        }
        if let LoopAnimPhase::Loading(Loading::Source { plan, job }) = &self.phase {
            match job.rx.try_recv() {
                Ok(Ok((prepared, source))) => {
                    let mut plan = plan.clone();
                    plan.request.source = source;
                    if plan.candidate.as_ref().is_some_and(|doc| {
                        !opening::aspect_matches(prepared.basis.composed_size, doc.work_size)
                    }) {
                        let reason = "元の画像の縦横比が作業したときと合わないため、マスクの位置を合わせられません。\
                                      極端に細長い画像では、元の画像を変えていなくてもこうなることがあります"
                            .into();
                        self.phase = if matches!(plan.origin, LoopAnimOrigin::Reopen { .. }) {
                            LoopAnimPhase::Loading(Loading::Failed(reason))
                        } else {
                            LoopAnimPhase::ChooseDraft { plan, reason }
                        };
                        ctx.request_repaint();
                        return;
                    }
                    self.phase = LoopAnimPhase::Loading(Loading::Upload { plan, prepared });
                }
                Ok(Err(message)) => self.phase = LoopAnimPhase::Loading(Loading::Failed(message)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.phase =
                        LoopAnimPhase::Loading(Loading::Failed("画像の準備が中断されました".into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (),
            }
        }
        if !matches!(
            self.phase,
            LoopAnimPhase::Loading(Loading::Source { .. } | Loading::Upload { .. })
        ) {
            return;
        }
        let frame = ctx.cumulative_frame_nr();
        let Some(render) = render else {
            self.phase =
                LoopAnimPhase::Loading(Loading::Failed("GPU の描画を利用できません".into()));
            return;
        };
        if let LoopAnimPhase::Loading(Loading::Upload { plan, prepared }) = &self.phase {
            if self.uploaded_frame == Some(frame) {
                ctx.request_repaint();
                return;
            }
            let result = (|| {
                let gpu = Arc::new(LoopAnimGpuSet::new(
                    &render.device,
                    &render.queue,
                    &prepared.image,
                )?);
                let mut doc = plan
                    .candidate
                    .as_ref()
                    .map(|doc| (**doc).clone())
                    .unwrap_or_else(|| {
                        LoopAnimDoc::new(
                            plan.request.source.clone(),
                            prepared.basis,
                            [
                                prepared.image.resolution()[0] as u32,
                                prepared.image.resolution()[1] as u32,
                            ],
                            self.underlay,
                        )
                    });
                let changed_basis = plan
                    .candidate
                    .as_ref()
                    .is_some_and(|old| old.basis != prepared.basis);
                doc.source = plan.request.source.clone();
                doc.basis = prepared.basis;
                let doc = Arc::new(doc);
                let revision = u64::from(
                    plan.replace_draft || matches!(plan.origin, LoopAnimOrigin::Reopen { .. }),
                );
                let autosave = crate::loop_anim::autosave::LoopAnimAutosave::new(
                    opening::source_key(&doc.source),
                    0,
                );
                let mut worker = DeriveWorker::new(prepared.mask_image.clone(), ctx.clone())
                    .map_err(|e| e.to_string())?;
                worker.request(revision, doc.clone())?;
                let preview =
                    LoopAnimPreview::new(&render.device, gpu.clone(), render.target_format);
                Ok::<_, String>((
                    autosave,
                    Editing {
                        doc,
                        revision,
                        worker,
                        uploads: UploadState::default(),
                        gpu,
                        preview,
                        source: Arc::new(prepared.image.clone()),
                        mask_image: prepared.mask_image.clone(),
                        history: Default::default(),
                        stroke: None,
                        pending_previews: BTreeMap::new(),
                        parameter_before: None,
                        notice: if changed_basis {
                            if matches!(plan.origin, LoopAnimOrigin::Reopen { .. }) {
                                "元の画像か、その編集が、書き出したときから変わっています。マスクの位置を確かめてください".into()
                            } else {
                                "元の画像か、その編集が、前回から変わっています。マスクの位置を確かめてください".into()
                            }
                        } else {
                            String::new()
                        },
                        #[cfg(test)]
                        synced_rects: Vec::new(),
                    },
                ))
            })();
            self.phase = match result {
                Ok((autosave, edit)) => {
                    self.autosave = Some(autosave);
                    self.origin = plan.origin.clone();
                    self.export_options = exporting::fit_options(
                        &edit.doc,
                        plan.export_options
                            .clone()
                            .unwrap_or_else(|| self.export_options.clone()),
                    );
                    self.ui.aspect = self.export_options.aspect;
                    self.ui.playback = Playback::Playing {
                        started: Instant::now(),
                        position: 0.,
                    };
                    LoopAnimPhase::Editing(edit)
                }
                Err(message) => LoopAnimPhase::Loading(Loading::Failed(message)),
            };
            self.uploaded_frame = Some(frame);
            ctx.request_repaint();
            return;
        }
    }
}

impl Editing {
    fn refresh_previews(&mut self) {
        self.preview = self.preview.refresh_strokes(self.render_previews());
    }
    fn clear_previews(&mut self) {
        self.pending_previews.clear();
        if let Some(stroke) = &mut self.stroke {
            stroke.stroke_preview = None;
        }
        self.refresh_previews();
    }
    fn stroke_vram_bytes(&self) -> u64 {
        let mut seen = std::collections::BTreeSet::new();
        self.pending_previews
            .values()
            .map(|(_, p)| p)
            .chain(self.stroke.as_ref().and_then(|s| s.stroke_preview.as_ref()))
            .chain(self.preview.stroke_previews())
            .filter(|p| seen.insert(Arc::as_ptr(p) as usize))
            .map(|p| p.bytes())
            .sum()
    }
    fn cancel_stroke(&mut self, ui: &mut MaskUi) -> bool {
        let cancelled = self.stroke.take().is_some();
        if cancelled {
            ui.pointer.cancel();
            self.refresh_previews();
        }
        cancelled
    }
    // Finish document payloads only. Capture retirement belongs to the input
    // transport, including scope changes, so an old Cancel cannot erase a new Press.
    fn apply_mask_cleanup(
        &mut self,
        ui: &mut MaskUi,
        cleanup: crate::mask_edit::MaskSwitchCleanup,
    ) {
        if cleanup.commit {
            self.finish_stroke(ui);
            self.finish_parameters();
        }
        if cleanup.clear_selection {
            ui.selected_shape = None;
        }
        if cleanup.clear_points_and_shape_endpoints {
            ui.polygon.clear();
        }
    }
    fn mask_ui_changed(&mut self, state: &mut LoopAnimUiState, before: &MaskUi) {
        let target = crate::mask_edit::mask_target_switch_cleanup(before.target, state.mask.target);
        let tool = crate::mask_edit::mask_tool_switch_cleanup(before.tool, state.mask.tool);
        self.apply_mask_cleanup(&mut state.mask, target);
        self.apply_mask_cleanup(&mut state.mask, tool);
    }
    fn history_ui_boundary(&mut self, state: &mut LoopAnimUiState, previous_index: Option<usize>) {
        state.pending_settings_scroll = None;
        // History already owns stroke cleanup; silently retire physical holds
        // so their queued releases cannot become fresh clicks in the restored doc.
        state.mask.pointer.cancel();
        self.apply_mask_cleanup(
            &mut state.mask,
            crate::mask_edit::mask_interruption_cleanup(true),
        );
        let layer = if state
            .selected_layer
            .is_some_and(|id| !self.doc.layers.iter().any(|l| l.id == id))
        {
            self.doc
                .layers
                .get(
                    previous_index
                        .unwrap_or(0)
                        .min(self.doc.layers.len().saturating_sub(1)),
                )
                .map(|l| l.id)
        } else {
            state.selected_layer
        };
        let mode = state.canvas_mode;
        set_canvas_target(self, state, layer, mode);
        let slot = state.selected_layer.map_or(SlotId::Freeze, SlotId::Layer);
        if let Some(mask) = mask::mask_ref(&self.doc, slot) {
            state.mask.target = mask::effective_target(mask, state.mask.target)
                .unwrap_or(crate::app::LocalAdjustMaskEditTarget::None);
        }
        sync_camera_ui(&self.doc, state);
        if let Some(camera) = self.doc.active_camera() {
            state.aspect = camera.aspect;
        }
        state.path.clear();
        state.line_input = None;
        state.ripple_drag = None;
        state.view_drag = None;
        state.short_space = None;
        self.clear_previews();
    }

    fn apply_mask_operation(
        &mut self,
        slot: SlotId,
        settings: &mut MaskUi,
        operation: mask::Operation,
    ) -> Result<(), String> {
        self.finish_parameters();
        let mut next = (*self.doc).clone();
        let changed = match operation {
            mask::Operation::Bucket(uv) => {
                mask::bucket(&mut next, slot, settings, &self.source, uv)
            }
            mask::Operation::Polygon(points) => {
                settings.polygon = points;
                mask::polygon_click(
                    &mut next,
                    slot,
                    settings,
                    &self.source,
                    [0.; 2],
                    1.,
                    false,
                    true,
                )
            }
        };
        if changed {
            self.adopt(next, false)?;
            self.notice.clear();
        } else {
            self.notice = "マスクは変わりませんでした".into();
        }
        Ok(())
    }
    fn render_previews(&self) -> BTreeMap<SlotId, Arc<StrokePreview>> {
        let mut previews: BTreeMap<_, _> = self
            .pending_previews
            .iter()
            .map(|(slot, (_, p))| (*slot, p.clone()))
            .collect();
        if let Some(stroke) = &self.stroke
            && let Some(preview) = &stroke.stroke_preview
        {
            previews.insert(stroke.layer, preview.clone());
        }
        previews
    }
    fn finish_parameters(&mut self) {
        if let Some(before) = self.parameter_before.take() {
            self.history.record(before, &self.doc);
        }
    }
    fn retire_removed_mask_target(&mut self, state: &mut LoopAnimUiState, next: &LoopAnimDoc) {
        if state.selected_layer.is_none() && self.doc.freeze.is_some() && next.freeze.is_none() {
            self.apply_mask_cleanup(
                &mut state.mask,
                crate::mask_edit::mask_interruption_cleanup(true),
            );
        }
    }
    fn adopt(&mut self, doc: LoopAnimDoc, grouped: bool) -> Result<(), String> {
        if grouped {
            self.parameter_before
                .get_or_insert_with(|| self.doc.clone());
        } else if let Some(before) = self.parameter_before.take() {
            self.history.record(before, &doc);
        } else {
            self.history.record(self.doc.clone(), &doc);
        }
        // Only previews for an unchanged mask can seed another stroke.
        self.pending_previews.retain(|slot, _| {
            mask::mask_ref(&doc, *slot).is_some()
                && mask::mask_ref(&self.doc, *slot) == mask::mask_ref(&doc, *slot)
        });
        self.doc = Arc::new(doc);
        self.refresh_previews();
        self.changed()
    }
    fn finish_stroke(&mut self, ui: &mut MaskUi) {
        self.finish_stroke_at(ui, crate::mask_edit::MaskGestureEnd::Interrupted);
    }
    fn finish_stroke_at(&mut self, ui: &mut MaskUi, end: crate::mask_edit::MaskGestureEnd) {
        let Some(mut stroke) = self.stroke.take() else {
            return;
        };
        mask::finish_at(&mut stroke, ui, end);
        if !stroke.changed {
            self.refresh_previews();
            return;
        }
        self.finish_parameters();
        self.history.record(stroke.before, &stroke.work);
        self.doc = Arc::new(stroke.work);
        if let Err(message) = self.changed() {
            crate::logger::log(format!("loop_anim: {message}"));
            self.notice = message;
        } else {
            self.notice.clear();
        }
        if let Some(preview) = stroke.stroke_preview {
            self.pending_previews
                .insert(stroke.layer, (self.revision, preview));
        } else {
            self.pending_previews.remove(&stroke.layer);
        }
        self.refresh_previews();
    }
    fn sync_stroke(&mut self, render: &egui_wgpu::RenderState) -> Result<(), String> {
        let started = Instant::now();
        let Some(stroke) = &mut self.stroke else {
            return Ok(());
        };
        let Some(rect) = stroke.dirty.take() else {
            return Ok(());
        };
        #[cfg(test)]
        self.synced_rects.push(rect);
        if stroke.stroke_preview.is_none() {
            let before =
                mask::mask_ref(&stroke.before, stroke.layer).ok_or("筆のマスクがありません")?;
            let preview = if let Some((_, previous)) = self.pending_previews.get(&stroke.layer) {
                StrokePreview::copied(&render.device, &render.queue, previous)
            } else if self.uploads.is_current(self.revision) {
                StrokePreview::new(&render.device, &render.queue, &self.gpu, stroke.layer)
            } else {
                // Initialize once from the exact press document. Partial updates
                // must not expose stale revisions or an unwritten resident slice.
                let base_started = Instant::now();
                let alpha = local_adjust_core::evaluate_mask(
                    self.mask_image.as_ref().as_ref(),
                    &before.as_spec(),
                )
                .map_err(|e| e.to_string())?;
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "loop_anim",
                        "stroke_base",
                        None,
                        self.revision,
                        &[
                            ("pixels", serde_json::json!(alpha.len())),
                            (
                                "ms",
                                serde_json::json!(base_started.elapsed().as_secs_f64() * 1000.),
                            ),
                        ],
                    );
                }
                StrokePreview::from_alpha(
                    &render.device,
                    &render.queue,
                    stroke.before.work_size,
                    &alpha,
                )
            };
            stroke.stroke_preview = Some(preview);
        }
        let preview = stroke.stroke_preview.as_ref().unwrap();
        if let Some(mask) = mask::mask_ref(&stroke.work, stroke.layer) {
            let alpha = local_adjust_core::evaluate_mask_before_expand_rect(
                self.mask_image.as_ref().as_ref(),
                &mask.as_spec(),
                rect,
            )
            .map_err(|e| e.to_string())?;
            preview.update(&render.queue, rect, &alpha);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "loop_anim",
                    "stroke_rect",
                    None,
                    0,
                    &[
                        ("pixels", serde_json::json!(rect.width * rect.height)),
                        (
                            "ms",
                            serde_json::json!(started.elapsed().as_secs_f64() * 1000.),
                        ),
                    ],
                );
            }
        }
        Ok(())
    }
    fn changed(&mut self) -> Result<(), String> {
        self.revision += 1;
        self.worker.request(self.revision, self.doc.clone())
    }
    // Filled by the common resident/target upload state machine; never compare
    // a new worker result against another worker result's presumed GPU state.
    fn poll(
        &mut self,
        ctx: &egui::Context,
        render: &egui_wgpu::RenderState,
        uploaded_frame: &mut Option<u64>,
    ) -> Result<(), String> {
        let mut gpu_changed = false;
        if let Some(result) = self.worker.poll(self.revision) {
            match result {
                Ok(snapshot) => {
                    Arc::make_mut(&mut self.gpu).ensure_layout(
                        &render.device,
                        &render.queue,
                        &snapshot,
                    );
                    self.uploads.set_target(snapshot, self.revision);
                    gpu_changed = true;
                }
                Err(message) => return Err(message),
            }
        }
        // Layout and its constants must reach the preview together, including
        // on a repeated pass after the source/another texture used this frame.
        gpu_changed |= self.uploads.upload_uniforms(|unit, data| {
            Arc::make_mut(&mut self.gpu).upload_unit(&render.device, &render.queue, unit, data)
        })?;
        if let Some((unit, data)) = self.uploads.next_upload() {
            let frame = ctx.cumulative_frame_nr();
            if *uploaded_frame != Some(frame) {
                Arc::make_mut(&mut self.gpu).upload_unit(
                    &render.device,
                    &render.queue,
                    unit,
                    &data,
                )?;
                self.uploads.mark_uploaded(unit, data);
                *uploaded_frame = Some(frame);
                gpu_changed = true;
            }
            ctx.request_repaint();
        }
        if gpu_changed {
            self.preview = self.preview.with_gpu(&render.device, self.gpu.clone());
            ctx.request_repaint();
        }
        if self
            .uploads
            .retire_applied_previews(&mut self.pending_previews)
        {
            self.preview = self
                .preview
                .with_editing(&render.device, self.render_previews());
            ctx.request_repaint();
        }
        Ok(())
    }
}

fn rect_array(rect: NormalizedRect) -> [f32; 4] {
    [rect.min[0], rect.min[1], rect.max[0], rect.max[1]]
}

// The fixed status band is outside the scrolling controls. A notice takes
// precedence over progress; truncation never changes the reserved band height.
fn editing_status(ui: &mut egui::Ui, preparing: bool, notice: &str) {
    let text = if !notice.is_empty() {
        notice
    } else if preparing {
        "効果を準備しています..."
    } else {
        ""
    };
    if !text.is_empty() {
        ui.add(egui::Label::new(text).truncate());
    }
}

// Modal mask progress always owns the one-line band, ahead of notices.
fn mask_job_status(ui: &mut egui::Ui, kind: MaskJobKind, job: &MaskJob) {
    let height = ui.available_height();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui
            .add_enabled(!job.cancelled(), egui::Button::new("キャンセル"))
            .clicked()
        {
            job.cancel();
        }
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spinner();
                ui.add(
                    egui::Label::new(if job.cancelled() {
                        "処理が終わるのを待っています…"
                    } else {
                        kind.label()
                    })
                    .truncate(),
                );
            },
        );
    });
}

// Keep this identity independent of status content and its async transitions.
fn editing_controls<R>(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let id = ui.make_persistent_id("loop_anim_editing_controls");
    ui.scope_builder(egui::UiBuilder::new().scope_id(id), draw)
        .inner
}

fn own_popup(ctx: &egui::Context, response: &egui::Response, open: bool) {
    own_popup_id(ctx, response, response.id.with("popup"), open);
}

fn own_popup_id(ctx: &egui::Context, response: &egui::Response, id: egui::Id, open: bool) {
    let started = crate::keyboard_input::popup_at_pass_start(ctx);
    if open || started == Some(id) {
        if started == Some(id) && crate::keyboard_input::popup_escape_pressed(ctx) {
            egui::Popup::close_id(ctx, id);
            crate::keyboard_input::claim_popup_escape(ctx);
        }
        ctx.set_sublayer(
            response.layer_id,
            egui::LayerId::new(egui::Order::Foreground, id),
        );
    }
}

#[derive(Clone, Copy)]
struct PanelWheelInput {
    popup_owns: bool,
}

impl PanelWheelInput {
    fn scroll_source(self) -> egui::scroll_area::ScrollSource {
        egui::scroll_area::ScrollSource {
            mouse_wheel: !self.popup_owns,
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, Default)]
struct PanelWheelOwner {
    popup: Option<egui::Id>,
}

fn panel_wheel_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("loop_anim_panel_wheel", viewport))
}

struct LoopAnimPopupWheelPolicy;
impl egui::Plugin for LoopAnimPopupWheelPolicy {
    fn debug_name(&self) -> &'static str {
        "loop_anim_popup_wheel_boundary"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        // Memory has retired the previous pass's abandoned popups, but
        // begin_pass has not merged this RawInput with the old wheel queue.
        // The Context may still be on another viewport: address the incoming
        // viewport explicitly and never modify its new RawInput events.
        let viewport = input.viewport_id;
        let id = panel_wheel_id(viewport);
        let previous = ctx.data(|data| data.get_temp::<PanelWheelOwner>(id));
        if previous
            .and_then(|p| p.popup)
            .is_some_and(|popup| egui::Popup::current_open_id_for(ctx, viewport) != Some(popup))
        {
            ctx.input_mut_for(viewport, |input| input.discard_pending_scroll());
            ctx.data_mut(|data| data.remove::<PanelWheelOwner>(id));
        }
    }
}

// A real modal close also ends its popup, even when that popup ignored clicks.
// Called while the closing pass still owns the InputState, never next pass.
fn end_panel_wheel_owner(ctx: &egui::Context) {
    let viewport = ctx.viewport_id();
    let id = panel_wheel_id(viewport);
    let previous = ctx.data_mut(|data| data.remove_temp::<PanelWheelOwner>(id));
    if let Some(popup) = previous.and_then(|p| p.popup) {
        egui::Popup::close_id(ctx, popup);
        ctx.input_mut_for(viewport, |input| input.discard_pending_scroll());
    }
}

// Decide before any panel widgets/ScrollAreas, including footer controls.
// The pre-input policy ends retired owners before new input is merged;
// this function only decides who receives this pass's wheel.
fn panel_wheel_input(ctx: &egui::Context) -> PanelWheelInput {
    ctx.add_plugin(LoopAnimPopupWheelPolicy);
    let id = panel_wheel_id(ctx.viewport_id());
    let popup = crate::keyboard_input::popup_at_pass_start(ctx);
    ctx.data_mut(|data| data.insert_temp(id, PanelWheelOwner { popup }));
    PanelWheelInput {
        popup_owns: popup.is_some(),
    }
}

fn finish_panel_wheel_input(ctx: &egui::Context, input: PanelWheelInput) {
    if input.popup_owns {
        // Popup ScrollAreas have now read their smooth delta. Canvas tools
        // consume raw events, so suppress passthrough without ending the tail.
        // Ownership is the immutable decision from the panel's start.
        crate::wheel_input::consume_popup_wheel_input(ctx);
    }
}

fn labeled_choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        choice(ui, label, value, options)
    })
    .inner
}
fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let before = *value;
    let response = egui::ComboBox::from_id_salt(label)
        .selected_text(
            options
                .iter()
                .find(|(v, _)| v == value)
                .map_or("", |(_, text)| *text),
        )
        .show_ui(ui, |ui| {
            for (option, text) in options {
                ui.selectable_value(value, *option, *text);
            }
        });
    crate::ui_helpers::set_accessibility_label(&response.response, label);
    own_popup(ui.ctx(), &response.response, response.inner.is_some());
    before != *value
}

fn numeric_slider<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    slider: PanelSlider<'_, N>,
) -> egui::Response {
    let response = ui.add(slider);
    // Slider returns its DragValue id while the number has/gains/loses focus.
    // Inspect that widget's own response: the rail is drag-only and can also
    // have focus, but only the number's click/drag response is a text editor.
    // The combined Slider response unions both senses, so don't use it here.
    if let Some(number) = ui.ctx().read_response(response.id)
        && number.sense.senses_click()
    {
        crate::ime_focus::track_drag_value_focus(&number);
    }
    response
}

fn knob(ui: &mut egui::Ui, label: &str, value: &mut f32, range: ParamRange) -> bool {
    numeric_slider(
        ui,
        PanelSlider::new(value, range.min..=range.max).text(label),
    )
    .changed()
}

// Keep this tool's absolute rail while sharing the pair rule with adjustment masks.
fn unit_mask_edit_range(
    editable: Option<std::ops::RangeInclusive<f32>>,
) -> Option<std::ops::RangeInclusive<f32>> {
    let range = editable?;
    let start = range.start().max(limits::UNIT.min);
    let end = range.end().min(limits::UNIT.max);
    (start <= end).then_some(start..=end)
}

fn bounded_knob(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    editable: Option<std::ops::RangeInclusive<f32>>,
) -> bool {
    let editable = unit_mask_edit_range(editable);
    numeric_slider(
        ui,
        PanelSlider::from_get_set(0.0..=1.0, |new_value| {
            if let (Some(new_value), Some(range)) = (new_value, editable.as_ref()) {
                *value = (new_value as f32).clamp(*range.start(), *range.end());
            }
            f64::from(*value)
        })
        .clamping(egui::SliderClamping::Edits)
        .text(label),
    )
    .changed()
}

fn cycles(ui: &mut egui::Ui, value: &mut u32, period: f32) -> bool {
    let changed = numeric_slider(
        ui,
        PanelSlider::new(value, limits::CYCLES.min as u32..=limits::CYCLES.max as u32)
            .text("1 ループの回数"),
    )
    .changed();
    ui.label(format!(
        "1 ループに {} 回 ({:0.2} 秒ごと)",
        *value,
        period / *value as f32
    ));
    changed
}

fn effect_canvas_button(
    ui: &mut egui::Ui,
    state: &mut LoopAnimUiState,
    id: u32,
    ripple: bool,
    set_target: &mut impl FnMut(&mut LoopAnimUiState, Option<u32>, CanvasMode),
) {
    let label = if ripple {
        "画面で中心を置く"
    } else {
        "画面で線を置く"
    };
    if ui
        .add(
            egui::Button::new(label)
                .frame(true)
                .selected(state.canvas_mode == CanvasMode::Effect),
        )
        .clicked()
    {
        set_target(state, Some(id), CanvasMode::Effect);
    }
    let hint = if ripple {
        "編集の画面でクリックして中心を置き、中心をドラッグして動かします。"
    } else {
        "編集の画面でクリックして点、ドラッグして両端を置き、ダブルクリックか「線を確定」で決めます。"
    };
    if state.canvas_mode == CanvasMode::Effect {
        ui.label(hint);
    } else {
        ui.weak(hint);
    }
}

// Draft guidance and command emphasis share the same point-count rule.
fn line_draft_presentation(
    visuals: &egui::Visuals,
    points: usize,
) -> (&'static str, Option<egui::Color32>) {
    if points >= limits::MIN_PATH_POINTS {
        (
            "確定でプレビューに反映します",
            Some(visuals.selection.bg_fill),
        )
    } else if points > 0 {
        ("もう1点置くと確定できます", None)
    } else {
        ("確定済みの線だけを反映します", None)
    }
}

fn line_press_captured(state: &LoopAnimUiState) -> bool {
    // The primary stream can instead belong to Space-pan or scrub zoom.
    // line_origin=None also covers a valid line press in the image margin.
    state
        .view_drag
        .is_none_or(|view| view.button() != egui::PointerButton::Primary)
        && state.mask.pointer.captured(egui::PointerButton::Primary)
}

fn cancel_line_draft(state: &mut LoopAnimUiState) {
    state.path.clear();
    state.line_input = None;
    if line_press_captured(state) {
        state
            .mask
            .pointer
            .cancel_button(egui::PointerButton::Primary);
    }
}

fn line_controls(
    ui: &mut egui::Ui,
    state: &mut LoopAnimUiState,
    effect: &mut LoopAnimEffect,
) -> (bool, bool) {
    let (count, limit) = match effect {
        LoopAnimEffect::Flow(p) => (p.paths.len(), limits::MAX_FLOW_PATHS),
        LoopAnimEffect::Sway(p) => (p.roots.len(), limits::MAX_ROOT_PATHS),
        _ => return (false, false),
    };
    let mut changed = false;
    let mut confirm = false;
    ui.group(|ui| {
        ui.label(format!("入力中の点: {}", state.path.len()));
        ui.label(format!("確定した線: {count} / {limit} 本"));
        let (hint, fill) = line_draft_presentation(ui.visuals(), state.path.len());
        let mut button = egui::Button::new(if fill.is_some() {
            egui::RichText::new("線を確定").color(ui.visuals().selection.stroke.color)
        } else {
            egui::RichText::new("線を確定")
        });
        if let Some(fill) = fill {
            button = button.fill(fill);
        }
        confirm = ui
            .add_enabled(state.path.len() >= limits::MIN_PATH_POINTS, button)
            .clicked();
        let text = egui::RichText::new(hint);
        ui.add(
            egui::Label::new(if state.path.is_empty() {
                text.weak()
            } else {
                text.color(ui.visuals().text_color())
            })
            .truncate(),
        );
        if ui
            .add_enabled(
                !state.path.is_empty(),
                egui::Button::new("入力中の線をやめる"),
            )
            .clicked()
        {
            cancel_line_draft(state);
        }
        ui.separator();
        if ui
            .add_enabled(count > 0, egui::Button::new("線を消す"))
            .clicked()
        {
            match effect {
                LoopAnimEffect::Flow(p) => p.paths.clear(),
                LoopAnimEffect::Sway(p) => p.roots.clear(),
                _ => (),
            }
            state.path.clear();
            state.line_input = None;
            changed = true;
        }
    });
    (changed, confirm)
}

fn effect_controls(
    ui: &mut egui::Ui,
    effect: &mut LoopAnimEffect,
    mask: &mut AnimMask,
    period: f32,
) -> bool {
    use limits::*;
    let mut changed = false;
    match effect {
        LoopAnimEffect::LineBoil(p) => {
            changed |= knob(ui, "強さ", &mut p.strength, BOIL_STRENGTH);
            changed |= knob(ui, "粒の大きさ", &mut p.grain, BOIL_GRAIN);
            changed |= numeric_slider(
                ui,
                PanelSlider::new(
                    &mut p.drawings,
                    BOIL_DRAWINGS.min as u32..=BOIL_DRAWINGS.max as u32,
                )
                .text("描き直しの枚数"),
            )
            .changed();
            changed |= knob(ui, "切り替え (枚/秒)", &mut p.rate, BOIL_RATE);
            let switches = crate::loop_anim::timing::line_boil_switches(period, p.rate, p.drawings);
            ui.label(format!(
                "実際の切り替え {:0.2} 枚/秒",
                switches as f32 / period
            ));
            if ui.button("線だけを動かす").clicked() {
                mask.source =
                    local_adjust_core::LocalMask::LumaRange(local_adjust_core::RangeMask {
                        min: 0.0,
                        max: 0.35,
                        feather: 0.08,
                    });
                mask.feather_px = 1.0;
                changed = true;
            }
        }
        LoopAnimEffect::Jiggle(p) => {
            if choice(
                ui,
                "ぷるぷるの型",
                &mut p.kind,
                &[
                    (JiggleKind::Bounce, "弾む"),
                    (JiggleKind::Soft, "柔らかく揺れる"),
                    (JiggleKind::Breath, "呼吸"),
                ],
            ) {
                p.select_kind(p.kind);
                changed = true;
            }
            changed |= choice(
                ui,
                "固定する側",
                &mut p.anchor,
                &[
                    (AnchorSide::Bottom, "下"),
                    (AnchorSide::Top, "上"),
                    (AnchorSide::Left, "左"),
                    (AnchorSide::Right, "右"),
                ],
            );
            changed |= knob(ui, "強さ", &mut p.strength, JIGGLE_STRENGTH);
            changed |= cycles(ui, &mut p.cycles, period);
        }
        LoopAnimEffect::Sway(p) => {
            changed |= knob(ui, "強さ", &mut p.strength, SWAY_STRENGTH);
            changed |= knob(ui, "波の長さ", &mut p.wavelength, SWAY_WAVELENGTH);
            changed |= knob(ui, "しなり", &mut p.bend, SWAY_BEND);
            let mut auto = matches!(p.direction, SwayDirection::Auto);
            if ui.checkbox(&mut auto, "揺れの向きを自動で決める").changed() {
                p.direction = if auto {
                    SwayDirection::Auto
                } else {
                    SwayDirection::Angle(ANGLE.default)
                };
                changed = true;
            }
            if let SwayDirection::Angle(value) = &mut p.direction {
                changed |=
                    stage_d::angle_knob(ui, "角度 (度)", value, stage_d::AngleControl::Direction);
            }
            changed |= cycles(ui, &mut p.cycles, period);
        }
        LoopAnimEffect::Turbulence(p) => {
            changed |= knob(ui, "強さ", &mut p.strength, TURBULENCE_STRENGTH);
            changed |= knob(ui, "粒の大きさ", &mut p.grain, TURBULENCE_GRAIN);
            changed |= knob(ui, "時間の粗さ", &mut p.time_radius, TIME_RADIUS);
            changed |= cycles(ui, &mut p.cycles, period);
        }
        LoopAnimEffect::Ripple(p) => {
            changed |= knob(ui, "強さ", &mut p.strength, RIPPLE_STRENGTH);
            changed |= knob(ui, "波の長さ", &mut p.wavelength, RIPPLE_WAVELENGTH);
            changed |= knob(ui, "広がる半径", &mut p.radius, RIPPLE_RADIUS);
            changed |= cycles(ui, &mut p.cycles, period);
            if ui
                .add_enabled(p.centers.len() > 1, egui::Button::new("最後の中心を消す"))
                .clicked()
            {
                changed |= remove_last_ripple_center(p);
            }
        }
        LoopAnimEffect::Flow(p) => {
            changed |= knob(ui, "1 周期で流れる距離", &mut p.distance, FLOW_DISTANCE);
            changed |= cycles(ui, &mut p.cycles, period);
            changed |= labeled_choice(
                ui,
                "混ぜ方",
                &mut p.blend,
                &[
                    (FlowBlend::Smooth, "なめらか"),
                    (FlowBlend::Patchy, "まだら"),
                ],
            );
        }
        LoopAnimEffect::Flicker(_)
        | LoopAnimEffect::Sparkle(_)
        | LoopAnimEffect::LightSweep(_)
        | LoopAnimEffect::HueCycle(_)
        | LoopAnimEffect::Particles(_) => {
            changed |= stage_d::effect_controls(ui, effect, period);
        }
    }
    changed
}

fn remove_last_ripple_center(params: &mut RippleParams) -> bool {
    if params.centers.len() <= 1 {
        return false;
    }
    params.centers.pop();
    true
}

#[cfg(test)]
fn mask_controls(ui: &mut egui::Ui, mask: &mut AnimMask, size: [u32; 2]) -> bool {
    mask_controls_with_actions(ui, mask, size, &mut |_, _| {})
}

fn mask_controls_with_actions(
    ui: &mut egui::Ui,
    mask: &mut AnimMask,
    size: [u32; 2],
    actions: &mut impl FnMut(&mut egui::Ui, MaskJobKind),
) -> bool {
    if matches!(mask.source, local_adjust_core::LocalMask::Full) {
        ui.weak("「全体」のままでは元の範囲に塗れません。「マスクの種類」を「手動」などにすると描けます。削除の範囲は下の「削除を編集」で描けます。");
    }

    use local_adjust_core::{LinearGradientMask, LocalMask, RadialGradientMask, RangeMask};
    let mut kind = match mask.source {
        LocalMask::Full => 0,
        LocalMask::LinearGradient(_) => 1,
        LocalMask::RadialGradient(_) => 2,
        LocalMask::LumaRange(_) => 3,
        LocalMask::Raster(_) | LocalMask::RasterVector(_) => 4,
        LocalMask::ColorRange(_) => 5,
        LocalMask::Subject(_) => 6,
        LocalMask::Segmentation(_) => 7,
    };
    let mut changed = false;
    if labeled_choice(
        ui,
        "マスクの種類",
        &mut kind,
        &[
            (0, "全体"),
            (4, "手動"),
            (1, "線形"),
            (2, "円形"),
            (3, "輝度"),
            (5, "カラー"),
            (6, "被写体"),
            (7, "領域"),
        ],
    ) {
        mask.source = match kind {
            1 => LocalMask::LinearGradient(LinearGradientMask {
                initialized: true,
                start: [0.25, 0.5],
                end: [0.75, 0.5],
            }),
            2 => LocalMask::RadialGradient(RadialGradientMask {
                initialized: true,
                center: [0.5, 0.5],
                inner_radius: 0.0,
                inner_radius_y: 0.0,
                outer_radius: 0.4,
                outer_radius_y: 0.4,
            }),
            3 => LocalMask::LumaRange(RangeMask::default()),
            4 => LocalMask::RasterVector(local_adjust_core::RasterVectorMask::empty(
                size[0] as usize,
                size[1] as usize,
            )),
            5 => LocalMask::ColorRange(local_adjust_core::ColorRangeMask::default()),
            6 => LocalMask::Subject(local_adjust_core::SubjectMask {
                width: size[0] as usize,
                height: size[1] as usize,
                alpha: Arc::new(vec![0.; (size[0] * size[1]) as usize]),
                source_alpha: None,
                refinement: Default::default(),
            }),
            7 => LocalMask::Segmentation(local_adjust_core::RegionMask::empty(
                size[0] as usize,
                size[1] as usize,
            )),
            _ => LocalMask::Full,
        };
        changed = true;
    }
    match &mut mask.source {
        LocalMask::LinearGradient(p) => {
            for (label, value) in [("始点 X", &mut p.start[0]), ("終点 X", &mut p.end[0])] {
                changed |= knob(ui, label, value, limits::UNIT);
            }
            for (label, value) in [("始点 Y", &mut p.start[1]), ("終点 Y", &mut p.end[1])] {
                changed |= knob(ui, label, value, limits::UNIT);
            }
        }
        LocalMask::RadialGradient(p) => {
            changed |= knob(ui, "中心 X", &mut p.center[0], limits::UNIT);
            changed |= knob(ui, "中心 Y", &mut p.center[1], limits::UNIT);
            use local_adjust_core::{PairEndpoint, radial_mask_edit_range};
            let range = radial_mask_edit_range(p.outer_radius, PairEndpoint::Lower);
            changed |= bounded_knob(ui, "内側の横半径", &mut p.inner_radius, range);
            let range = radial_mask_edit_range(p.outer_radius_y, PairEndpoint::Lower);
            changed |= bounded_knob(ui, "内側の縦半径", &mut p.inner_radius_y, range);
            let range = radial_mask_edit_range(p.inner_radius, PairEndpoint::Upper);
            changed |= bounded_knob(ui, "外側の横半径", &mut p.outer_radius, range);
            let range = radial_mask_edit_range(p.inner_radius_y, PairEndpoint::Upper);
            changed |= bounded_knob(ui, "外側の縦半径", &mut p.outer_radius_y, range);
        }
        LocalMask::LumaRange(p) => {
            use local_adjust_core::{PairEndpoint, luma_range_edit_range};
            let range = luma_range_edit_range(p.max, PairEndpoint::Lower);
            changed |= bounded_knob(ui, "明るさの下限", &mut p.min, range);
            let range = luma_range_edit_range(p.min, PairEndpoint::Upper);
            changed |= bounded_knob(ui, "明るさの上限", &mut p.max, range);
            changed |= knob(ui, "明るさの幅のぼかし", &mut p.feather, limits::UNIT);
        }
        LocalMask::ColorRange(p) => {
            ui.label("編集の画面でクリックして色を選ぶ");
            changed |= knob(ui, "色の範囲", &mut p.tolerance, limits::UNIT);
            changed |= knob(ui, "色の幅のぼかし", &mut p.feather, limits::UNIT);
        }
        LocalMask::Subject(mask) => {
            ui.weak(if mask.source_alpha.is_some() {
                "被写体マスク"
            } else {
                "被写体が選ばれていません"
            });
            actions(ui, MaskJobKind::Subject);
        }
        LocalMask::Segmentation(mask) => {
            ui.weak(format!(
                "領域数: {}。編集の画面でクリックして選択してください",
                mask.label_count()
            ));
            actions(ui, MaskJobKind::Regions);
        }
        _ => (),
    }
    changed |= ui.checkbox(&mut mask.inverted, "反転").changed();
    changed |= knob(ui, "拡張 (px)", &mut mask.expand_px, limits::MASK_EXPAND);
    changed |= knob(
        ui,
        "ぼかし (px)",
        &mut mask.feather_px,
        limits::MASK_FEATHER,
    );
    changed
}

#[derive(Clone, Copy)]
struct CameraZoomTextEdit {
    base_center: [f32; 2],
    last_written: CameraPose,
}

fn camera_pose_bits(pose: CameraPose) -> [u32; 3] {
    [
        pose.zoom.to_bits(),
        pose.center[0].to_bits(),
        pose.center[1].to_bits(),
    ]
}

fn camera_frame_controls(
    ui: &mut egui::Ui,
    pose: &mut CameraPose,
    size: [u32; 2],
    aspect: AspectRatio,
) -> bool {
    let mut next = *pose;
    let edit_id = ui.make_persistent_id("camera_zoom_text_edit");
    let response = numeric_slider(
        ui,
        PanelSlider::new(
            &mut next.zoom,
            limits::CAMERA_ZOOM.min..=limits::CAMERA_ZOOM.max,
        )
        .text("拡大率")
        .custom_formatter(|value, _| format!("{value:.3}"))
        // DragValue applies only changed text with update_while_editing=true.
        // Parse real edits normally; the display text must not mask deletions.
        .custom_parser(|text| {
            text.trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
        }),
    );
    // The combined Slider response also contains the rail's sense/focus.
    // Only the number's own focus denotes text entry, not either drag route.
    let number = ui.ctx().read_response(response.id).filter(|number| {
        number.sense.senses_click() && (number.has_focus() || number.lost_focus())
    });
    let mut text_edit = number.as_ref().map(|number| {
        ui.data(|data| data.get_temp::<CameraZoomTextEdit>(edit_id))
            .filter(|edit| {
                !number.gained_focus()
                    && camera_pose_bits(edit.last_written) == camera_pose_bits(*pose)
            })
            .unwrap_or(CameraZoomTextEdit {
                base_center: pose.center,
                last_written: *pose,
            })
    });
    let mut changed = next.zoom.to_bits() != pose.zoom.to_bits();
    // The number keeps text focus while the rail is dragged (egui drops it on
    // release), so focus alone cannot tell typing from either drag route. A
    // pointer on the focused number itself only moves its text cursor.
    if changed
        && (response.interact_pointer_pos().is_none()
            || number.as_ref().is_some_and(|number| {
                number.has_focus() && number.interact_pointer_pos().is_some()
            }))
        && let Some(edit) = &mut text_edit
    {
        next.center = edit.base_center;
        next = next.constrained(size, aspect);
        // Remember only this text edit's write. A later X/Y write in this
        // same draw must differ next pass and establish its own center base.
        edit.last_written = next;
    }
    let [x_range, y_range] = next.center_ranges(size, aspect);
    changed |= bounded_knob(ui, "位置 X", &mut next.center[0], Some(x_range));
    changed |= bounded_knob(ui, "位置 Y", &mut next.center[1], Some(y_range));
    if changed {
        *pose = next.constrained(size, aspect);
    }
    if let Some(edit) = &mut text_edit
        && number
            .as_ref()
            .is_some_and(|number| number.has_focus() && !number.lost_focus())
    {
        ui.data_mut(|data| data.insert_temp(edit_id, *edit));
    } else {
        ui.data_mut(|data| data.remove::<CameraZoomTextEdit>(edit_id));
    }
    changed
}

fn finish_path(ui_state: &mut LoopAnimUiState, doc: &mut LoopAnimDoc) -> bool {
    ui_state.line_input = None;
    if ui_state.path.len() < limits::MIN_PATH_POINTS
        || !ui_state.path.windows(2).any(|pair| pair[0] != pair[1])
    {
        ui_state.path.clear();
        return false;
    }
    let Some(layer) = doc
        .layers
        .iter_mut()
        .find(|layer| Some(layer.id) == ui_state.selected_layer)
    else {
        return false;
    };
    let max = if matches!(&layer.effect, LoopAnimEffect::Flow(_)) {
        limits::MAX_FLOW_PATHS
    } else {
        limits::MAX_ROOT_PATHS
    };
    let paths = match &mut layer.effect {
        LoopAnimEffect::Flow(p) => &mut p.paths,
        LoopAnimEffect::Sway(p) => &mut p.roots,
        _ => return false,
    };
    if paths.len() >= max {
        return false;
    }
    paths.push(std::mem::take(&mut ui_state.path));
    true
}

#[cfg(test)]
fn panel_body(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    warnings: Option<&DeriveWarnings>,
) -> bool {
    panel_body_with_target(ui, doc, state, warnings, &mut tests::panel_target)
}

fn sync_camera_ui(doc: &LoopAnimDoc, state: &mut LoopAnimUiState) {
    if doc.camera.is_none() {
        state.camera_settings_open = false;
    }
    if let Some(camera) = doc.active_camera() {
        state.aspect = camera.aspect;
    }
}
fn settings_heading(ui: &mut egui::Ui, text: String, requested: bool) {
    let response = ui.add(egui::Label::new(egui::RichText::new(text).heading()).truncate());
    let outside = !ui.clip_rect().contains_rect(response.rect);
    if requested && outside {
        response.scroll_to_me(None);
    }
    #[cfg(test)]
    if requested {
        ui.ctx().data_mut(|d| {
            d.get_temp_mut_or_default::<Vec<bool>>(egui::Id::unique("loop_settings_scroll_trace"))
                .push(outside)
        });
    }
}
#[derive(Default)]
struct SettingsRowResponse {
    enabled_changed: bool,
    selected: bool,
    remove: bool,
    up: bool,
    down: bool,
}

// Allocate the checkbox and trailing controls first; only the name consumes
// the remainder. No guessed text widths or minimum name width can expand a row.
fn settings_row(
    ui: &mut egui::Ui,
    enabled: &mut bool,
    name: &str,
    selected: bool,
    enabled_label: &str,
    remove_label: &str,
    arrows: Option<(bool, bool)>,
) -> SettingsRowResponse {
    let mut result = SettingsRowResponse::default();
    ui.horizontal(|ui| {
        let check = ui.checkbox(enabled, "");
        crate::ui_helpers::set_accessibility_label(&check, enabled_label);
        result.enabled_changed = check.changed();
        let height = ui.spacing().interact_size.y;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width().max(0.), height),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if let Some((up, down)) = arrows {
                    result.down = ui
                        .add_enabled(down, egui::Button::new("↓").small())
                        .clicked();
                    result.up = ui.add_enabled(up, egui::Button::new("↑").small()).clicked();
                }
                let remove = ui.small_button("削除");
                crate::ui_helpers::set_accessibility_label(&remove, remove_label);
                result.remove = remove.clicked();
                result.selected = ui
                    .add_sized(
                        [ui.available_width().max(0.), height],
                        egui::Button::new(name)
                            .frame(true)
                            .selected(selected)
                            .truncate(),
                    )
                    .clicked();
            },
        );
    });
    result
}

#[cfg(test)]
fn panel_body_with_target(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    warnings: Option<&DeriveWarnings>,
    set_target: &mut impl FnMut(&mut LoopAnimUiState, Option<u32>, CanvasMode),
) -> bool {
    panel_body_with_palette(
        ui,
        doc,
        state,
        warnings,
        set_target,
        None,
        &mut |_, _, _| {},
    )
}

fn panel_body_with_palette(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    warnings: Option<&DeriveWarnings>,
    set_target: &mut impl FnMut(&mut LoopAnimUiState, Option<u32>, CanvasMode),
    mut palette: Option<&mut crate::app::LocalAdjustMaskColorPreset>,
    mask_actions: &mut impl FnMut(&mut egui::Ui, &mut MaskUi, MaskJobKind),
) -> bool {
    sync_camera_ui(doc, state);
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            egui::Id::unique("loop_settings_scroll_trace"),
            Vec::<bool>::new(),
        )
    });
    let mode = state.canvas_mode;
    let before_slot = state.selected_layer.map_or(SlotId::Freeze, SlotId::Layer);
    let before_source_kind =
        mask::mask_ref(doc, before_slot).map(|m| std::mem::discriminant(&m.source));
    let mut changed = false;
    ui.weak("元の画像を使用しています");
    let menu = ui.menu_button("効果を追加", |ui| {
        for kind in EffectKind::ALL {
            if ui
                .add_enabled(
                    doc.layers.len() < limits::MAX_LAYERS,
                    egui::Button::new(kind.label()),
                )
                .clicked()
            {
                let id = (1..=limits::MAX_LAYERS as u32 + 1)
                    .find(|id| doc.layers.iter().all(|layer| layer.id != *id))
                    .unwrap();
                let mut effect = kind.effect();
                match &mut effect {
                    LoopAnimEffect::Flow(p) => p.seed = id,
                    LoopAnimEffect::Sparkle(p) => p.seed = id,
                    LoopAnimEffect::Particles(p) => p.seed = id,
                    _ => {}
                }
                show_selected_settings(state);
                doc.layers.push(LoopAnimLayer {
                    id,
                    name: kind.label().into(),
                    enabled: true,
                    effect,
                    mask: AnimMask::default(),
                });
                set_target(state, Some(id), mode);
                changed = true;
                ui.close();
            }
        }
    });
    own_popup(ui.ctx(), &menu.response, menu.inner.is_some());
    let mut remove = None;
    let mut reorder = None;
    let layer_count = doc.layers.len();
    for (index, layer) in doc.layers.iter_mut().enumerate() {
        ui.push_id(layer.id, |ui| {
            let row = settings_row(
                ui,
                &mut layer.enabled,
                &layer.name,
                !state.camera_settings_open && state.selected_layer == Some(layer.id),
                &format!("{}の効果を表示", layer.name),
                "削除",
                Some((index > 0, index + 1 < layer_count)),
            );
            changed |= row.enabled_changed;
            if row.selected {
                show_selected_settings(state);
                set_target(state, Some(layer.id), mode);
            }
            if row.remove {
                remove = Some(layer.id);
            }
            if row.up {
                reorder = Some((index, index - 1));
            }
            if row.down {
                reorder = Some((index, index + 1));
            }
        });
    }
    if let Some((a, b)) = reorder {
        doc.layers.swap(a, b);
        changed = true;
    }
    if let Some(id) = remove {
        doc.layers.retain(|layer| layer.id != id);
        if state.selected_layer == Some(id) {
            set_target(state, doc.layers.last().map(|layer| layer.id), mode);
        }
        changed = true;
    }
    if doc.layers.is_empty() && doc.freeze.is_none() {
        ui.add(
            egui::Label::new(
                egui::RichText::new("まず効果か、動かさない範囲を追加します。").weak(),
            )
            .wrap(),
        );
    }
    ui.separator();
    if doc.freeze.is_some() {
        let row = settings_row(
            ui,
            &mut doc.freeze_enabled,
            "動かさない範囲",
            !state.camera_settings_open && state.selected_layer.is_none(),
            "動かさない範囲を使用",
            "動かさない範囲を削除",
            None,
        );
        changed |= row.enabled_changed;
        if row.selected {
            show_selected_settings(state);
            set_target(state, None, mode);
        }
        if row.remove {
            doc.freeze = None;
            changed = true;
            if state.selected_layer.is_none() {
                set_target(state, doc.layers.last().map(|l| l.id), mode);
            }
        }
    } else if ui.button("動かさない範囲を追加").clicked() {
        show_selected_settings(state);
        doc.freeze = Some(initial_freeze(doc.work_size));
        doc.freeze_enabled = true;
        set_target(state, None, mode);
        changed = true;
    }
    if doc.camera.is_some() {
        let row = settings_row(
            ui,
            &mut doc.camera_enabled,
            "カメラ",
            state.camera_settings_open,
            "カメラを使用",
            "カメラを削除",
            None,
        );
        changed |= row.enabled_changed;
        if row.selected {
            state.camera_settings_open = true;
            state.pending_settings_scroll = Some(SettingsScrollTarget::Camera);
        }
        if row.remove {
            doc.camera = None;
            changed = true;
        }
    } else if ui.button("カメラを追加").clicked() {
        doc.camera = Some(initial_camera(doc.work_size, state.aspect));
        doc.camera_enabled = true;
        state.camera_settings_open = true;
        state.pending_settings_scroll = Some(SettingsScrollTarget::Camera);
        changed = true;
    }

    sync_camera_ui(doc, state);
    ui.separator();
    // Disabled child backgrounds use a clone and retain the live request.
    let scroll = if ui.is_enabled() {
        state.pending_settings_scroll.take()
    } else {
        None
    };
    let mut confirm_path = false;
    if !state.camera_settings_open {
        let settings_frame = if state.selected_layer.is_some() || doc.freeze.is_some() {
            egui::Frame::group(ui.style())
        } else {
            egui::Frame::NONE
        };
        let group = settings_frame.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(layer) = doc
                .layers
                .iter_mut()
                .find(|layer| Some(layer.id) == state.selected_layer)
            {
                ui.push_id(layer.id, |ui| {
                    settings_heading(
                        ui,
                        format!("「{}」の設定", layer.name),
                        scroll == Some(SettingsScrollTarget::Selection),
                    );
                    if layer.name != layer.effect.kind().label() {
                        ui.weak(format!("種類: {}", layer.effect.kind().label()));
                    }
                    let name =
                        crate::ime_focus::show_singleline(ui, &mut layer.name, None, |edit| {
                            edit.char_limit(limits::MAX_NAME_CHARS).desired_width(240.)
                        });
                    crate::ui_helpers::set_accessibility_label_with(
                        &name.response,
                        || "効果の名前",
                    );
                    changed |= name.response.changed();
                    if point_effect(&layer.effect) {
                        effect_canvas_button(
                            ui,
                            state,
                            layer.id,
                            matches!(layer.effect, LoopAnimEffect::Ripple(_)),
                            set_target,
                        );
                    }
                    if matches!(
                        layer.effect,
                        LoopAnimEffect::Flow(_) | LoopAnimEffect::Sway(_)
                    ) {
                        let (edited, confirm) = line_controls(ui, state, &mut layer.effect);
                        changed |= edited;
                        confirm_path |= confirm;
                    }
                    changed |=
                        effect_controls(ui, &mut layer.effect, &mut layer.mask, doc.period_s);
                    ui.separator();
                    ui.label("動かす範囲");
                    if point_effect(&layer.effect)
                        && ui
                            .add(
                                egui::Button::new("画面で範囲を描く")
                                    .frame(true)
                                    .selected(state.canvas_mode == CanvasMode::Range),
                            )
                            .clicked()
                    {
                        set_target(state, Some(layer.id), CanvasMode::Range);
                    }
                    let mut fallback = crate::app::LocalAdjustMaskColorPreset::PinkCyan;
                    crate::ui_adjustment_panel::draw_mask_color_preset_controls(
                        ui,
                        palette.as_deref_mut().unwrap_or(&mut fallback),
                        crate::ui_adjustment_panel::MaskColorControlsLayout::LoopAnimation,
                    );
                    changed |= mask_controls_with_actions(
                        ui,
                        &mut layer.mask,
                        doc.work_size,
                        &mut |ui, kind| mask_actions(ui, &mut state.mask, kind),
                    );
                });
            }
            if state.selected_layer.is_none()
                && let Some(mask) = &mut doc.freeze
            {
                settings_heading(
                    ui,
                    "「動かさない範囲」の設定".into(),
                    scroll == Some(SettingsScrollTarget::Selection),
                );
                ui.weak("流れや揺れなどの変形を止めます。色・光・粒子は止まりません。");
                let mut fallback = crate::app::LocalAdjustMaskColorPreset::PinkCyan;
                crate::ui_adjustment_panel::draw_mask_color_preset_controls(
                    ui,
                    palette.as_deref_mut().unwrap_or(&mut fallback),
                    crate::ui_adjustment_panel::MaskColorControlsLayout::LoopAnimation,
                );
                changed |= mask_controls_with_actions(ui, mask, doc.work_size, &mut |ui, kind| {
                    mask_actions(ui, &mut state.mask, kind)
                });
            }
            let slot = state.selected_layer.map_or(SlotId::Freeze, SlotId::Layer);
            if slot == before_slot
                && let Some(mask) = mask::mask_ref(doc, slot)
                && before_source_kind != Some(std::mem::discriminant(&mask.source))
            {
                // The released mask-kind switch starts in its source plane and retires
                // selection even when the target enum happens to stay unchanged.
                state.mask.target =
                    mask::effective_target(mask, crate::app::LocalAdjustMaskEditTarget::None)
                        .unwrap_or(crate::app::LocalAdjustMaskEditTarget::None);
                state.mask.selected_shape = None;
            }
            changed |= mask::tool_panel_with_target(ui, doc, state, set_target);
        });
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(egui::Id::unique("loop_settings_rect"), group.response.rect)
        });
        let _ = group;
    }
    if state.camera_settings_open
        && let Some(camera) = &mut doc.camera
    {
        let camera_group = egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            settings_heading(
                ui,
                "「カメラ」の設定".into(),
                scroll == Some(SettingsScrollTarget::Camera),
            );
            let aspect = camera.aspect;
            ui.push_id("camera_start", |ui| {
                ui.label("始まりの枠");
                changed |= camera_frame_controls(ui, &mut camera.start, doc.work_size, aspect);
            });
            ui.push_id("camera_middle", |ui| {
                ui.label("途中の枠");
                changed |= camera_frame_controls(ui, &mut camera.middle, doc.work_size, aspect);
            });
        });
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::unique("loop_camera_rect"),
                camera_group.response.rect,
            )
        });
        let _ = camera_group;
    }
    if confirm_path {
        changed |= finish_path(state, doc);
    }
    if let Some(warnings) = warnings {
        if warnings.overlap {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "動きが重なって大きいため、絵が折れて見えることがあります",
            );
        }
        if !warnings.boundary_layers.is_empty() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "ぼかしより動きが大きいため、境目が折れて見えることがあります",
            );
        }
    }
    changed
}

/// One work-to-canvas transform owns paint, point entry and overlay geometry.
struct CanvasTransform {
    origin: egui::Pos2,
    size: egui::Vec2,
}
impl CanvasTransform {
    fn fit(canvas: egui::Rect, work: [u32; 2], zoom: f32, pan: egui::Vec2) -> Self {
        let source = egui::vec2(work[0] as f32, work[1] as f32);
        let scale = (canvas.width() / source.x).min(canvas.height() / source.y) * zoom;
        let size = source * scale;
        Self {
            origin: canvas.center() - size * 0.5 + pan,
            size,
        }
    }
    fn point(&self, p: [f32; 2]) -> egui::Pos2 {
        self.origin + egui::vec2(p[0] * self.size.x, p[1] * self.size.y)
    }
    fn inverse(&self, p: egui::Pos2) -> Option<[f32; 2]> {
        let uv = self.work_point(p);
        uv.iter().all(|v| (0.0..=1.0).contains(v)).then_some(uv)
    }
    fn work_point(&self, p: egui::Pos2) -> [f32; 2] {
        [
            (p.x - self.origin.x) / self.size.x,
            (p.y - self.origin.y) / self.size.y,
        ]
    }
    fn rect(&self) -> egui::Rect {
        egui::Rect::from_min_size(self.origin, self.size)
    }
}

fn ripple_center_at(
    params: &RippleParams,
    transform: &CanvasTransform,
    position: egui::Pos2,
) -> Option<usize> {
    params
        .centers
        .iter()
        .rposition(|point| transform.point(*point).distance(position) <= RIPPLE_HANDLE_RADIUS)
}

/// Shared by the canvas and headless handler tests. Hit testing is in logical
/// canvas points; stored positions and drags use the one work transform.
fn handle_canvas_input(
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    transform: &CanvasTransform,
    input: CanvasInput,
) -> bool {
    if !input.focused {
        state.ripple_drag = None;
        state.line_input = None;
        return false;
    }
    let Some(layer) = doc
        .layers
        .iter_mut()
        .find(|layer| Some(layer.id) == state.selected_layer)
    else {
        state.ripple_drag = None;
        state.line_input = None;
        return false;
    };
    let mut changed = false;
    if let LoopAnimEffect::Ripple(params) = &mut layer.effect {
        state.line_input = None;
        if state
            .ripple_drag
            .as_ref()
            .is_some_and(|drag| drag.layer_id != layer.id || drag.index >= params.centers.len())
        {
            state.ripple_drag = None;
        }
        // A captured press owns the gesture until release, including egui's
        // replay of that press after a discarded pass moved the center.
        if state.ripple_drag.is_none()
            && let Some(position) = input.pressed_at
        {
            state.ripple_drag =
                ripple_center_at(params, transform, position).map(|index| RippleCenterDrag {
                    layer_id: layer.id,
                    index,
                    center: params.centers[index],
                    pointer_work: transform.work_point(position),
                });
        }
        if let Some(drag) = &state.ripple_drag {
            if (input.held || input.released)
                && let Some(position) = input.pointer
            {
                let pointer_work = transform.work_point(position);
                let next: [f32; 2] = std::array::from_fn(|axis| {
                    (drag.center[axis] + (pointer_work[axis] - drag.pointer_work[axis]))
                        .clamp(0.0, 1.0)
                });
                if params.centers[drag.index] != next {
                    params.centers[drag.index] = next;
                    changed = true;
                }
            }
            // A release on a captured handle must never fall through to adding
            // another center, even when egui classifies it as a short click.
            if input.released || !input.held {
                state.ripple_drag = None;
            }
            return changed;
        }
        if input.clicked
            && let Some(position) = input.pointer
        {
            if ripple_center_at(params, transform, position).is_none()
                && params.centers.len() < limits::MAX_CENTERS
            {
                if let Some(point) = transform.inverse(position) {
                    params.centers.push(point);
                    changed = true;
                }
            }
        }
        return changed;
    }
    state.ripple_drag = None;
    if !input.released {
        return changed;
    }
    let Some(position) = input.pointer else {
        state.line_input = None;
        return changed;
    };
    let end = transform.inverse(position);
    if !input.dragged && end.is_none() {
        // A standalone margin click breaks the sequence without adding a point.
        // Drags still contribute whichever of their two endpoints is in bounds.
        state.line_input = None;
        return changed;
    }
    let time = input.edge_time.unwrap_or_else(|| input.time.into());
    let previous = state.line_input.take();
    let double_clicked = !input.dragged
        // A long hold begins a new sequence even when the OS double-click
        // interval is longer than egui's maximum click duration.
        && !input.long_press
        && previous.is_some_and(|click| {
            let elapsed = time.since(click.time);
            elapsed >= 0.
                && elapsed <= input.click_options.max_double_click_delay
                && click.position.distance(position) <= input.click_options.max_click_dist
        });
    if !input.dragged && !double_clicked {
        state.line_input = Some(LineClick { time, position });
    }
    if !double_clicked {
        // Duration alone is not a drag. A threshold crossing is sticky even if
        // the cursor returns to its origin; the transport measures it in points.
        for point in input
            .dragged
            .then_some(input.line_origin)
            .flatten()
            .into_iter()
            .chain(end)
        {
            let limit = match &layer.effect {
                LoopAnimEffect::Flow(params) if params.paths.len() < limits::MAX_FLOW_PATHS => {
                    Some(limits::MAX_PATH_POINTS)
                }
                LoopAnimEffect::Sway(params) if params.roots.len() < limits::MAX_ROOT_PATHS => {
                    Some(limits::MAX_PATH_POINTS)
                }
                _ => None,
            };
            if limit.is_some_and(|limit| state.path.len() < limit) {
                state.path.push(point);
            }
        }
    }
    if double_clicked {
        changed |= finish_path(state, doc);
    }
    changed
}

fn split_canvas(canvas: egui::Rect, landscape: bool) -> (egui::Rect, egui::Rect) {
    let gap = 8.;
    if landscape {
        let half = ((canvas.height() - gap) * 0.5).max(0.);
        (
            egui::Rect::from_min_size(canvas.min, egui::vec2(canvas.width(), half)),
            egui::Rect::from_min_max(
                egui::pos2(canvas.left(), canvas.bottom() - half),
                canvas.max,
            ),
        )
    } else {
        let half = ((canvas.width() - gap) * 0.5).max(0.);
        (
            egui::Rect::from_min_size(canvas.min, egui::vec2(half, canvas.height())),
            egui::Rect::from_min_max(egui::pos2(canvas.right() - half, canvas.top()), canvas.max),
        )
    }
}

fn canvas_heading_height(ctx: &egui::Context) -> f32 {
    let font = egui::TextStyle::Body.resolve(&ctx.global_style());
    ctx.fonts_mut(|fonts| fonts.row_height(&font)) + 6.
}
fn canvas_views(
    ctx: &egui::Context,
    bounds: egui::Rect,
    landscape: bool,
) -> (egui::Rect, egui::Rect) {
    let (mut a, mut b) = split_canvas(bounds, landscape);
    let height = canvas_heading_height(ctx);
    a.min.y = (a.top() + height).min(a.bottom());
    b.min.y = (b.top() + height).min(b.bottom());
    (a, b)
}
fn paint_canvas_heading(ui: &egui::Ui, rect: egui::Rect, text: &str) {
    let pos = egui::pos2(
        rect.left() + 8.,
        rect.top() - (ui.text_style_height(&egui::TextStyle::Body) + 6.),
    );
    let band = egui::Rect::from_min_max(
        egui::pos2(rect.left(), pos.y),
        egui::pos2(rect.right(), rect.top()),
    );
    let painter = ui.painter().with_clip_rect(band);
    let mut job = egui::text::LayoutJob::simple(
        text.into(),
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
        (band.width() - 16.).max(1.),
    );
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = painter.layout_job(job);
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            egui::Id::unique(("loop_heading", text)),
            egui::Rect::from_min_size(pos, galley.size()),
        )
    });
    painter.galley(pos, galley, ui.visuals().text_color());
}

fn paint_view_callback(
    painter: &egui::Painter,
    rect: egui::Rect,
    callback: LoopAnimShaderCallback,
) {
    #[cfg(test)]
    mask_progress_tests::record_view(painter.ctx(), callback.view, callback.phase);
    #[cfg(test)]
    if callback.view == CanvasView::Edit {
        painter
            .ctx()
            .data_mut(|d| d.insert_temp(egui::Id::unique("loop_edit_paint"), callback.paint));
    }
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, callback));
}

fn paint_preview(
    ui: &mut egui::Ui,
    edit: &Editing,
    state: &LoopAnimUiState,
    phase: f32,
    format: ExportFormat,
) {
    let rect = ui
        .allocate_exact_size(ui.available_size(), egui::Sense::hover())
        .0;
    let size = exporting::available_preview_size(&edit.doc, state.aspect, format);
    let paint = CanvasTransform::fit(rect.shrink(8.), size, 1., egui::Vec2::ZERO).rect();
    paint_view_callback(
        &ui.painter().with_clip_rect(rect),
        paint.intersect(rect),
        LoopAnimShaderCallback {
            overlay_colors: crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
            view: CanvasView::Preview,
            overlay: None,
            preview: edit.preview.clone(),
            doc: edit.doc.clone(),
            phase,
            paint,
            crop: camera_crop(
                &edit.doc,
                phase,
                rect_array(state.aspect.crop(edit.doc.work_size)),
            ),
        },
    );
}

fn editing_heading(doc: &LoopAnimDoc, state: &LoopAnimUiState) -> &'static str {
    let effect = doc
        .layers
        .iter()
        .find(|layer| Some(layer.id) == state.selected_layer)
        .map(|layer| &layer.effect);
    match (state.canvas_mode, effect) {
        (CanvasMode::Effect, Some(LoopAnimEffect::Flow(_) | LoopAnimEffect::Sway(_))) => {
            "編集: 線を置く"
        }
        (CanvasMode::Effect, Some(LoopAnimEffect::Ripple(_))) => "編集: 中心を置く",
        _ => "編集: 範囲を編集",
    }
}

fn two_view_canvas(
    ui: &mut egui::Ui,
    bounds: egui::Rect,
    edit: &mut Editing,
    state: &mut LoopAnimUiState,
    phase: f32,
    format: ExportFormat,
    input: Option<(&crate::keymap::Keymap, &egui_wgpu::RenderState)>,
    overlay_colors: crate::app::LocalAdjustMaskPreviewColors,
) -> Result<(), String> {
    let (edit_rect, preview_rect) = canvas_views(
        ui.ctx(),
        bounds,
        state.aspect.ratio(edit.doc.work_size) > 1.,
    );
    let result = ui
        .scope_builder(egui::UiBuilder::new().max_rect(edit_rect), |ui| {
            if let Some((keymap, render)) = input {
                canvas(
                    ui,
                    edit,
                    state,
                    phase,
                    keymap,
                    render,
                    format,
                    overlay_colors,
                )
            } else {
                paint_edit_view(ui, edit, state, phase, overlay_colors);
                Ok(())
            }
        })
        .inner;
    ui.scope_builder(egui::UiBuilder::new().max_rect(preview_rect), |ui| {
        paint_preview(ui, edit, state, phase, format);
    });
    let edit_heading = editing_heading(&edit.doc, state);
    paint_canvas_heading(ui, edit_rect, edit_heading);
    paint_canvas_heading(ui, preview_rect, "プレビュー");
    result
}

fn canvas(
    ui: &mut egui::Ui,
    edit: &mut Editing,
    state: &mut LoopAnimUiState,
    phase: f32,
    keymap: &crate::keymap::Keymap,
    render: &egui_wgpu::RenderState,
    _format: ExportFormat,
    overlay_colors: crate::app::LocalAdjustMaskPreviewColors,
) -> Result<(), String> {
    use crate::app::LocalAdjustMaskTool as Tool;
    use crate::mask_edit::{
        MaskPressAction as Press, MaskSourcePress as Source, MaskToolStart, mask_polygon_can_fill,
        mask_polygon_secondary_press, mask_space_pan_allowed,
    };
    let rect = ui
        .allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag())
        .0;
    let ctx = ui.ctx();
    let protected = crate::keyboard_input::popup_owns_keyboard(ctx) || text_input_owns(ctx);
    let primary = egui::PointerButton::Primary;
    let process_input = !state.mask.pointer.processed(ctx.cumulative_frame_nr());
    let (focused, held, pointer) = ctx.input(|i| {
        (
            i.focused,
            i.pointer.button_down(primary),
            i.pointer.interact_pos(),
        )
    });
    let middle = egui::PointerButton::Middle;
    use crate::app::canvas_gesture::CanvasPointerInput as I;
    let scope = mask::PointerScope {
        slot: state.selected_layer.map_or(SlotId::Freeze, SlotId::Layer),
        tool: state.mask.tool,
        target: state.mask.target,
        mask_active: canvas_input_owner(&edit.doc, state) == InputOwner::Mask,
    };
    let slot = scope.slot;
    // Dispatch borrows the document/UI; the transport owns the physical holds
    // separately. Restore it even on a reported mutation/GPU error.
    let mut pointer_owner = std::mem::take(&mut state.mask.pointer);
    let input_result = mask::pointer_inputs(
        ctx,
        &mut pointer_owner,
        scope,
        !protected,
        keymap,
        |sample| {
            let (button, input, click_count, holds, dragged, line_origin, edge_time, long_press) =
                match sample {
                    mask::Sample::Wheel {
                        brush_notches,
                        position,
                        input,
                        ordinal,
                    } => {
                        let brush_notches = brush_notches.filter(|_| {
                            canvas_input_owner(&edit.doc, state) == InputOwner::Mask
                                && matches!(
                                    state.mask.tool,
                                    Tool::Brush | Tool::EdgeBrush | Tool::GapFillBrush
                                )
                        });
                        let accepted = position.is_some_and(|p| rect.contains(p))
                            && brush_notches
                                .map_or(input.delta.y != 0., |n| n.abs() > f32::EPSILON);
                        if accepted {
                            if let Some(notches) = brush_notches {
                                state.mask.radius =
                                    crate::manual_mask_tools::brush_radius_after_wheel(
                                        state.mask.radius,
                                        notches,
                                        1.,
                                        512.,
                                    );
                            } else {
                                // View changes break screen-space click pairs,
                                // but leave any captured press-time work point intact.
                                state.line_input = None;
                                state.zoom =
                                    (state.zoom * (input.delta.y * 0.002).exp()).clamp(0.1, 16.);
                            }
                            crate::wheel_input::consume_wheel_segment(
                                ctx,
                                crate::wheel_input::WheelSegment {
                                    input,
                                    // Consumption uses the raw interval, not this diagnostic value.
                                    vertical_before_axis_mapping: 0.,
                                    first_raw_ordinal: Some(ordinal),
                                    last_raw_ordinal: Some(ordinal),
                                },
                            );
                        }
                        return Ok(accepted.into());
                    }
                    mask::Sample::Pointer {
                        button,
                        input,
                        click_count,
                        dragged,
                        line_origin,
                        edge_time,
                        long_press,
                        holds,
                    } => (
                        button,
                        input,
                        click_count,
                        holds,
                        dragged,
                        line_origin,
                        edge_time,
                        long_press,
                    ),
                };
            let pan_held = holds.pan;
            let scrub_held = holds.scrub;
            if (input.pressed() || input.secondary())
                && input.position().is_some_and(|p| !rect.contains(p))
            {
                return Ok(false.into());
            }
            if matches!(input, I::Cancel) {
                if state.view_drag.is_some_and(|mode| mode.button() == button) {
                    state.view_drag = None;
                }
                if button == primary {
                    state.line_input = None;
                    edit.sync_stroke(render)?;
                    edit.apply_mask_cleanup(
                        &mut state.mask,
                        crate::mask_edit::mask_interruption_cleanup(false),
                    );
                    state.ripple_drag = None;
                }
                return Ok(false.into());
            }
            // A view stream owns its samples through its own terminal. An older
            // release cannot end the next pan/zoom started later in this same list.
            if let Some(mode) = state.view_drag {
                if mode.button() == button {
                    state.line_input = None;
                    if input.down()
                        && let Some(pos) = input.position()
                    {
                        match mode {
                            ViewDrag::Pan { button, start, pan } => {
                                if button == primary && !pan_held {
                                    state.view_drag = Some(ViewDrag::AwaitRelease(button));
                                } else {
                                    state.pan = pan + (pos - start);
                                }
                            }
                            ViewDrag::Zoom { start, pan, zoom } => {
                                if !scrub_held {
                                    state.view_drag = Some(ViewDrag::AwaitRelease(primary));
                                } else if (pos.x - start.x).abs() >= 4. {
                                    state.zoom = (zoom * 2.0_f32.powf((pos.x - start.x) / 100.))
                                        .clamp(0.1, 16.);
                                    let center = rect.center() + pan;
                                    let ratio = state.zoom / zoom;
                                    state.pan = pan + (start - center) * (1. - ratio);
                                }
                            }
                            ViewDrag::AwaitRelease(_) => {}
                        }
                    }
                    if input.released() {
                        state.view_drag = None;
                    }
                    return Ok(false.into());
                }
                // A middle-button pan does not swallow a primary line release.
                // Keep its press-time work point and resolve only its endpoint
                // against the current pan/zoom transform.
                if button != primary
                    || !input.released()
                    || state.canvas_mode != CanvasMode::Effect
                    || !edit.doc.layers.iter().any(|l| {
                        Some(l.id) == state.selected_layer
                            && matches!(l.effect, LoopAnimEffect::Flow(_) | LoopAnimEffect::Sway(_))
                    })
                {
                    return Ok(false.into());
                }
            }
            let gesture = edit.stroke.as_ref().map(|s| &s.gesture);
            let can_pan = mask_space_pan_allowed(
                matches!(gesture, Some(mask::Gesture::Brush { .. })),
                matches!(gesture, Some(mask::Gesture::Vector { .. })),
                matches!(
                    gesture,
                    Some(mask::Gesture::Gradient(_) | mask::Gesture::GradientCreation { .. })
                ),
                matches!(gesture, Some(mask::Gesture::Shape { .. })),
                !state.mask.polygon.is_empty()
                    || matches!(gesture, Some(mask::Gesture::Lasso(points)) if !points.is_empty()),
            );
            if input.pressed()
                && (button == middle || (can_pan && (pan_held || scrub_held)))
                && let Some(start) = input.position()
            {
                state.line_input = None;
                if edit.stroke.is_some() {
                    edit.sync_stroke(render)?;
                    edit.apply_mask_cleanup(
                        &mut state.mask,
                        crate::mask_edit::mask_interruption_cleanup(false),
                    );
                }
                edit.finish_parameters();
                state.ripple_drag = None;
                state.view_drag = Some(if button == primary && scrub_held {
                    ViewDrag::Zoom {
                        start,
                        pan: state.pan,
                        zoom: state.zoom,
                    }
                } else {
                    ViewDrag::Pan {
                        button,
                        start,
                        pan: state.pan,
                    }
                });
                state.short_space = None;
                return Ok(true.into());
            }
            if button != primary {
                return Ok(false.into());
            }
            let canvas_from_work =
                CanvasTransform::fit(rect.shrink(8.), edit.doc.work_size, state.zoom, state.pan);
            let line_input = state.canvas_mode == CanvasMode::Effect
                && edit.doc.layers.iter().any(|l| {
                    Some(l.id) == state.selected_layer
                        && matches!(l.effect, LoopAnimEffect::Flow(_) | LoopAnimEffect::Sway(_))
                });
            if !line_input
                && (input.pressed() || input.secondary())
                && input
                    .position()
                    .is_some_and(|p| canvas_from_work.inverse(p).is_none())
            {
                // Pan may start in the canvas margin. Editing still starts inside
                // the work image, after the ordered pan decision has declined it.
                return Ok(false.into());
            }
            if canvas_input_owner(&edit.doc, state) == InputOwner::Effect {
                let mut next = (*edit.doc).clone();
                let effect_input = CanvasInput {
                    pointer: input.position(),
                    pressed_at: input.pressed().then(|| input.position()).flatten(),
                    dragged,
                    held: input.down(),
                    released: input.released(),
                    clicked: click_count.is_some(),
                    line_origin,
                    edge_time,
                    long_press,
                    time: ctx.input(|i| i.time),
                    click_options: ctx.options(|o| o.input_options),
                    focused: true,
                };
                if handle_canvas_input(&mut next, state, &canvas_from_work, effect_input) {
                    edit.adopt(next, input.down())?;
                }
                if input.released() {
                    edit.finish_parameters();
                }
                return Ok(if line_input && input.pressed() {
                    canvas_input::PressAcceptance {
                        accepted: true,
                        line_origin: input.position().and_then(|p| canvas_from_work.inverse(p)),
                    }
                } else {
                    input.pressed().into()
                });
            }
            let Some(position) = input.position() else {
                return Ok(false.into());
            };
            let uv = canvas_from_work
                .work_point(position)
                .map(|v| v.clamp(0., 1.));
            let modifiers = input.modifiers();
            let target = mask::mask_ref(&edit.doc, slot)
                .and_then(|m| mask::effective_target(m, state.mask.target));
            if mask_polygon_secondary_press(state.mask.tool, input.secondary()) {
                if target.is_some() {
                    let points = std::mem::take(&mut state.mask.polygon);
                    if mask_polygon_can_fill(points.len()) {
                        edit.apply_mask_operation(
                            slot,
                            &mut state.mask,
                            mask::Operation::Polygon(points),
                        )?;
                    }
                }
                return Ok(false.into());
            }
            if input.pressed() {
                let press =
                    mask::resolve_press(&edit.doc, slot, &state.mask, &canvas_from_work, uv);
                match press.action {
                    Press::Bucket => edit.apply_mask_operation(
                        slot,
                        &mut state.mask,
                        mask::Operation::Bucket(uv),
                    )?,
                    Press::Tool(MaskToolStart::Polygon) => {
                        if let Some(operation) = mask::polygon_vertex(
                            &mut state.mask,
                            &edit.source,
                            uv,
                            canvas_from_work.size.x / edit.doc.work_size[0] as f32,
                            modifiers.ctrl,
                        ) {
                            edit.apply_mask_operation(slot, &mut state.mask, operation)?;
                        }
                    }
                    Press::Source(Source::Region) => {
                        let mut next = (*edit.doc).clone();
                        if mask::select_region(&mut next, slot, uv, state.mask.paint) {
                            edit.adopt(next, false)?;
                        }
                    }
                    Press::Source(Source::ColorPick) => {
                        let mut next = (*edit.doc).clone();
                        if let Some(AnimMask {
                            source: local_adjust_core::LocalMask::ColorRange(m),
                            ..
                        }) = mask::mask_mut(&mut next, slot)
                        {
                            let rgb = mask::sample(&edit.source, uv);
                            let changed = !m.initialized || m.target_rgb != rgb;
                            m.initialized = true;
                            m.target_rgb = rgb;
                            if changed {
                                edit.adopt(next, false)?;
                            }
                        }
                    }
                    _ => {
                        edit.finish_parameters();
                        edit.stroke = mask::start_resolved(
                            edit.doc.clone(),
                            slot,
                            &mut state.mask,
                            &edit.source,
                            &canvas_from_work,
                            uv,
                            press,
                        );
                    }
                }
            }
            if let Some(stroke) = &mut edit.stroke {
                mask::drag_input(
                    stroke,
                    &state.mask,
                    &edit.source,
                    uv,
                    modifiers,
                    input.down(),
                    input.pressed(),
                );
            }
            if input.released() && edit.stroke.is_some() {
                edit.sync_stroke(render)?;
                edit.finish_stroke_at(&mut state.mask, crate::mask_edit::MaskGestureEnd::Released);
            }
            Ok(input.pressed().into())
        },
    );
    state.mask.pointer = pointer_owner;
    input_result?;
    if process_input && edit.stroke.is_some() {
        edit.sync_stroke(render)?;
    }
    if !held || !focused {
        edit.finish_parameters();
    }
    edit.preview = edit
        .preview
        .with_editing(&render.device, edit.render_previews());
    let canvas_from_work =
        CanvasTransform::fit(rect.shrink(8.), edit.doc.work_size, state.zoom, state.pan);
    let doc = edit.stroke.as_ref().map_or(edit.doc.as_ref(), |s| &s.work);
    let color = ui.visuals().selection.stroke.color;
    let mut brush = None;
    if canvas_input_owner(&edit.doc, state) == InputOwner::Mask
        && !protected
        && state.view_drag.is_none()
        && let Some(pointer) = pointer.filter(|p| rect.contains(*p))
    {
        let uv = canvas_from_work
            .work_point(pointer)
            .map(|v| v.clamp(0., 1.));
        ui.ctx().set_cursor_icon(mask::cursor(
            doc,
            slot,
            &state.mask,
            &canvas_from_work,
            uv,
            edit.stroke.as_ref(),
            ctx.input(|i| i.pointer.button_pressed(primary)),
        ));
        if matches!(
            state.mask.tool,
            Tool::Brush | Tool::EdgeBrush | Tool::GapFillBrush
        ) && mask::mask_ref(doc, slot)
            .and_then(|m| mask::effective_target(m, state.mask.target))
            .is_some()
        {
            brush = Some(egui::Shape::circle_stroke(
                pointer,
                state.mask.radius * canvas_from_work.size.x
                    / doc.work_size[0].saturating_sub(1).max(1) as f32,
                (1., color),
            ));
        }
    }
    paint_edit_contents(ui, rect, edit, state, phase, brush, overlay_colors);
    Ok(())
}

// Read-only counterpart of canvas(): no pointer, wheel or keyboard dispatch.
fn paint_edit_view(
    ui: &mut egui::Ui,
    edit: &Editing,
    state: &LoopAnimUiState,
    phase: f32,
    overlay_colors: crate::app::LocalAdjustMaskPreviewColors,
) {
    let rect = ui
        .allocate_exact_size(ui.available_size(), egui::Sense::hover())
        .0;
    paint_edit_contents(ui, rect, edit, state, phase, None, overlay_colors);
}

// All line/point dimensions are egui points. Theme foreground/background halos
// keep both palette colors visible over photographs in either application theme.
struct LineOverlayStyle {
    stroke: egui::Stroke,
    halos: [egui::Stroke; 2],
    point_radius: f32,
    last_radius: f32,
}

fn line_overlay_style(
    visuals: &egui::Visuals,
    colors: crate::app::LocalAdjustMaskPreviewColors,
    draft: bool,
) -> LineOverlayStyle {
    let (width, color, point_radius, last_radius) = if draft {
        (3., colors.edit(255), 3.5, 6.)
    } else {
        (1.25, colors.base(120), 2., 2.)
    };
    LineOverlayStyle {
        stroke: egui::Stroke::new(width, color),
        halos: [
            egui::Stroke::new(
                width + 4.,
                visuals
                    .extreme_bg_color
                    .gamma_multiply(if draft { 1. } else { 0.45 }),
            ),
            egui::Stroke::new(
                width + 2.,
                visuals
                    .text_color()
                    .gamma_multiply(if draft { 1. } else { 0.45 }),
            ),
        ],
        point_radius,
        last_radius,
    }
}

fn paint_line_path(
    painter: &egui::Painter,
    transform: &CanvasTransform,
    path: &[[f32; 2]],
    style: &LineOverlayStyle,
) {
    for stroke in style.halos.into_iter().chain(std::iter::once(style.stroke)) {
        for pair in path.windows(2) {
            painter.line_segment([transform.point(pair[0]), transform.point(pair[1])], stroke);
        }
        for (index, point) in path.iter().enumerate() {
            let radius = if index + 1 == path.len() {
                style.last_radius
            } else {
                style.point_radius
            };
            painter.circle_filled(
                transform.point(*point),
                radius + (stroke.width - style.stroke.width) * 0.5,
                stroke.color,
            );
        }
    }
}

fn paint_edit_contents(
    ui: &egui::Ui,
    rect: egui::Rect,
    edit: &Editing,
    state: &LoopAnimUiState,
    phase: f32,
    brush: Option<egui::Shape>,
    overlay_colors: crate::app::LocalAdjustMaskPreviewColors,
) {
    #[cfg(test)]
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::unique("loop_overlay_colors"), overlay_colors));
    let canvas_from_work =
        CanvasTransform::fit(rect.shrink(8.), edit.doc.work_size, state.zoom, state.pan);
    let slot = state.selected_layer.map_or(SlotId::Freeze, SlotId::Layer);
    let doc = edit.stroke.as_ref().map_or(edit.doc.as_ref(), |s| &s.work);
    let frame = camera_crop(doc, phase, rect_array(state.aspect.crop(doc.work_size)));
    let paint = canvas_from_work.rect();
    let painter = ui.painter().with_clip_rect(rect);
    paint_view_callback(
        &painter,
        paint.intersect(rect),
        LoopAnimShaderCallback {
            overlay_colors,
            view: CanvasView::Edit,
            overlay: mask::mask_ref(doc, slot).map(|_| slot),
            preview: edit.preview.clone(),
            doc: edit.doc.clone(),
            phase,
            paint,
            crop: [0., 0., 1., 1.],
        },
    );
    {
        let color = ui.visuals().selection.stroke.color;
        painter.rect_stroke(
            egui::Rect::from_min_max(
                canvas_from_work.point([frame[0], frame[1]]),
                canvas_from_work.point([frame[2], frame[3]]),
            ),
            0.,
            (1., color),
            egui::StrokeKind::Inside,
        );
        {
            mask::overlay(
                &painter,
                color,
                doc,
                slot,
                &state.mask,
                &canvas_from_work,
                edit.stroke.as_ref(),
            );
            if let Some(brush) = brush {
                painter.add(brush);
            }
        }
        if let Some(layer) = doc
            .layers
            .iter()
            .find(|l| Some(l.id) == state.selected_layer)
        {
            let paths = match &layer.effect {
                LoopAnimEffect::Flow(p) => Some(&p.paths),
                LoopAnimEffect::Sway(p) => Some(&p.roots),
                _ => None,
            };
            if let Some(paths) = paths {
                let committed = line_overlay_style(ui.visuals(), overlay_colors, false);
                for path in paths {
                    paint_line_path(&painter, &canvas_from_work, path, &committed);
                }
                let draft = line_overlay_style(ui.visuals(), overlay_colors, true);
                paint_line_path(&painter, &canvas_from_work, &state.path, &draft);
            }
            if let LoopAnimEffect::Ripple(p) = &layer.effect {
                for point in &p.centers {
                    painter.circle_stroke(
                        canvas_from_work.point(*point),
                        RIPPLE_HANDLE_RADIUS,
                        (2., color),
                    );
                }
            }
        }
    }
}

fn footer(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    now: Instant,
    can_reset: bool,
    reset: &mut bool,
    can_export: bool,
    export: &mut bool,
) -> bool {
    let mut changed = false;
    ui.spacing_mut().slider_width = ((ui.available_width() - 280.) * 0.5).clamp(40., 120.);
    let camera_active = doc.active_camera().is_some();
    ui.horizontal(|ui| {
        if ui
            .button(if matches!(state.playback, Playback::Playing { .. }) {
                "停止"
            } else {
                "再生"
            })
            .clicked()
        {
            state.playback.toggle(now, doc.period_s);
        }
        let mut phase = state.playback.phase(now, doc.period_s);
        if ui
            .add(
                PanelSlider::new(&mut phase, 0.0..=0.9999)
                    .text("位置")
                    .show_value(false),
            )
            .changed()
        {
            state.playback = Playback::Paused(phase);
        }
        changed |= numeric_slider(
            ui,
            PanelSlider::new(&mut doc.period_s, limits::PERIOD.min..=limits::PERIOD.max)
                .text("1 ループ (秒)")
                .step_by(0.1),
        )
        .changed();
    });
    ui.horizontal(|ui| {
        if let Some(camera) = doc.active_camera() {
            state.aspect = camera.aspect;
        }
        if labeled_choice(
            ui,
            "縦横比",
            &mut state.aspect,
            &AspectRatio::ALL.map(|a| (a, a.label())),
        ) {
            if let Some(camera) = doc.camera.as_mut().filter(|_| camera_active) {
                camera.aspect = state.aspect;
                camera.start = camera.start.constrained(doc.work_size, camera.aspect);
                camera.middle = camera.middle.constrained(doc.work_size, camera.aspect);
                changed = true;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(format!(
            "{}×{}・{:.1} 秒",
            doc.work_size[0], doc.work_size[1], doc.period_s
        ));
        *export = ui
            .add_enabled(can_export, egui::Button::new("書き出し..."))
            .clicked();
        *reset = ui
            .add_enabled(can_reset, egui::Button::new("作業をリセット"))
            .clicked();
        ui.weak("自動保存");
    });
    changed
}

#[derive(Clone, Copy)]
struct ModalLayout {
    canvas: egui::Rect,
    header: egui::Rect,
    status: egui::Rect,
    body: egui::Rect,
    footer: egui::Rect,
}
impl ModalLayout {
    fn new(screen: egui::Rect, row_height: f32, spacing: f32) -> Self {
        let screen = screen.shrink(8.0);
        let footer_height = row_height * 3.0 + spacing * 2.0;
        let footer = egui::Rect::from_min_max(
            egui::pos2(screen.left(), screen.bottom() - footer_height),
            screen.max,
        );
        let right = egui::Rect::from_min_max(
            egui::pos2(
                screen.right() - 326.0_f32.min(screen.width() * 0.62),
                screen.top(),
            ),
            egui::pos2(screen.right(), footer.top() - spacing),
        );
        let header = egui::Rect::from_min_size(right.min, egui::vec2(right.width(), row_height));
        let status = egui::Rect::from_min_size(
            egui::pos2(right.left(), header.bottom() + spacing),
            egui::vec2(right.width(), row_height),
        );
        let body = egui::Rect::from_min_max(
            egui::pos2(right.left(), status.bottom() + spacing),
            right.max,
        );
        let canvas = egui::Rect::from_min_max(
            screen.min,
            egui::pos2(right.left() - spacing, right.bottom()),
        );
        Self {
            canvas,
            header,
            status,
            body,
            footer,
        }
    }
}

#[derive(Clone, Copy)]
enum ModalKeyInput {
    WidgetOwned,
    Playback { pressed: bool, released: bool },
}

fn modal_key_input(ctx: &egui::Context) -> ModalKeyInput {
    // Retain ownership before widgets draw: Escape can clear focus at begin_pass,
    // and tracking the number's lost focus will then retire its IME contract.
    if crate::keyboard_input::popup_owns_keyboard(ctx) || text_input_owns(ctx) {
        ModalKeyInput::WidgetOwned
    } else {
        let (pressed, released) = space_edges(ctx);
        ModalKeyInput::Playback { pressed, released }
    }
}

fn canvas_shortcuts(
    ctx: &egui::Context,
    session: &mut Session,
    keymap: &crate::keymap::Keymap,
) -> Result<(), String> {
    use crate::keymap::{EditHistoryKey, KeyAction as A};
    if crate::keyboard_input::popup_owns_keyboard(ctx) || text_input_owns(ctx) {
        return Ok(());
    }
    let LoopAnimPhase::Editing(edit) = &mut session.phase else {
        return Ok(());
    };
    let state = &mut session.ui;
    let slot = state.selected_layer.map_or(SlotId::Freeze, SlotId::Layer);
    // The unfinished polygon owns its vertex key before tool/document keys.
    if canvas_input_owner(&edit.doc, state) == InputOwner::Mask
        && let Some(key) = crate::mask_edit::mask_polygon_vertex_undo_key(
            state.mask.tool,
            state.mask.polygon.len(),
        )
    {
        let owner = crate::keyboard_input::cached_keyboard_owner(ctx)
            .unwrap_or(crate::keyboard_input::KeyboardOwner::Modal);
        if let Some(permit) = owner.edit_history_key_permit(ctx.viewport_id(), false, false)
            && keymap.consume_edit_history_key(ctx, permit, key)
        {
            state.mask.polygon.pop();
            return Ok(());
        }
    }
    for (tool, action, _) in mask::TOOLS {
        if keymap.consume_action_no_repeat(ctx, action) {
            let cleanup = crate::mask_edit::mask_tool_switch_cleanup(state.mask.tool, tool);
            edit.apply_mask_cleanup(&mut state.mask, cleanup);
            state.mask.tool = tool;
            let id = state.selected_layer;
            set_canvas_target(edit, state, id, CanvasMode::Range);
        }
    }
    keymap.consume_action_no_repeat(ctx, A::LaShowMask);
    for (action, paint) in [(A::LaPaintAdd, true), (A::LaPaintErase, false)] {
        if keymap.consume_action_no_repeat(ctx, action) {
            set_mask_paint(state, paint, &mut |state, id, mode| {
                set_canvas_target(edit, state, id, mode)
            });
        }
    }
    if edit.stroke.is_none() && state.view_drag.is_none() && !ctx.input(|i| i.pointer.any_down()) {
        if keymap.consume_action_no_repeat(ctx, A::LaConfirmPolygon)
            && canvas_input_owner(&edit.doc, state) == InputOwner::Mask
            && crate::mask_edit::mask_polygon_confirm_allowed(
                state.mask.tool,
                state.mask.polygon.len(),
            )
            && mask::mask_ref(&edit.doc, slot)
                .and_then(|m| mask::effective_target(m, state.mask.target))
                .is_some()
        {
            let points = std::mem::take(&mut state.mask.polygon);
            edit.apply_mask_operation(slot, &mut state.mask, mask::Operation::Polygon(points))?;
        }
        if keymap.consume_action_no_repeat(ctx, A::LaDeleteShape)
            && canvas_input_owner(&edit.doc, state) == InputOwner::Mask
        {
            let mut next = (*edit.doc).clone();
            if mask::delete_shape(&mut next, slot, &mut state.mask) {
                edit.adopt(next, false)?;
            }
        }
        let owner = crate::keyboard_input::cached_keyboard_owner(ctx)
            .unwrap_or(crate::keyboard_input::KeyboardOwner::Modal);
        if let Some(permit) = owner.edit_history_key_permit(ctx.viewport_id(), false, false) {
            // Redo first: Ctrl+Shift+Z must not be taken by the Undo chord.
            if keymap.consume_edit_history_key(ctx, permit, EditHistoryKey::MetaRedo) {
                edit.apply_mask_cleanup(
                    &mut state.mask,
                    crate::mask_edit::mask_interruption_cleanup(false),
                );
                let previous_index = edit
                    .doc
                    .layers
                    .iter()
                    .position(|l| Some(l.id) == state.selected_layer);
                if edit.history.redo(&mut edit.doc) {
                    edit.history_ui_boundary(state, previous_index);
                    edit.changed()?;
                }
            } else if keymap.consume_edit_history_key(
                ctx,
                permit,
                EditHistoryKey::Action(A::UndoLastAction),
            ) {
                edit.apply_mask_cleanup(
                    &mut state.mask,
                    crate::mask_edit::mask_interruption_cleanup(false),
                );
                let previous_index = edit
                    .doc
                    .layers
                    .iter()
                    .position(|l| Some(l.id) == state.selected_layer);
                if edit.history.undo(&mut edit.doc) {
                    edit.history_ui_boundary(state, previous_index);
                    edit.changed()?;
                }
            }
        }
    }
    if !fixed_key_overridden(keymap, crate::keymap::KeyName::Esc)
        && local_pressed(ctx, egui::Key::Escape, false)
        && crate::keyboard_input::app_escape_allowed(ctx)
    {
        if edit.cancel_stroke(&mut state.mask) {
            // Only an explicit mid-stroke Escape discards work. Adopted doc,
            // revision, history and an older committed preview stay intact.
            crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
        } else if state.canvas_mode == CanvasMode::Effect
            && (!state.path.is_empty() || line_press_captured(state))
            && edit.doc.layers.iter().any(|layer| {
                Some(layer.id) == state.selected_layer
                    && matches!(
                        layer.effect,
                        LoopAnimEffect::Flow(_) | LoopAnimEffect::Sway(_)
                    )
            })
        {
            cancel_line_draft(state);
            crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
        } else if !state.mask.polygon.is_empty() {
            state.mask.polygon.clear();
            crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
        } else if state.mask.selected_shape.take().is_some() {
            crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
        }
    }
    Ok(())
}

fn fixed_key_overridden(keymap: &crate::keymap::Keymap, key: crate::keymap::KeyName) -> bool {
    use crate::keymap::{Chord, KeyAction as A};
    mask::TOOLS
        .iter()
        .map(|(_, a, _)| *a)
        .chain([
            A::LaShowMask,
            A::LaPaintAdd,
            A::LaPaintErase,
            A::LaConfirmPolygon,
            A::LaDeleteShape,
            A::LaScrubZoomHold,
        ])
        .any(|a| keymap.effective_chords(a).contains(&Chord::key(key)))
        || (key != crate::keymap::KeyName::Space
            && keymap
                .effective_chords(A::LaSpacePan)
                .contains(&Chord::key(key)))
}

#[derive(Clone, Copy)]
enum ModalAction {
    None,
    DiscardDraft,
    AskReset,
    AskExport,
    CloseExportDone,
    Reset,
    CancelReset,
}

/// Popups registered by own_popup are same-order children of this modal layer.
/// Standalone control fixtures use the production layer instead of Background.
fn modal_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("loop_anim_modal"))
}

fn reserve_panel_scrollbar(ui: &mut egui::Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_allocated_width = scroll
        .floating_allocated_width
        .max(scroll.bar_inner_margin + scroll.bar_width);
}

#[cfg(test)]
fn record_panel_scroll(
    ui: &egui::Ui,
    scroll: &egui::scroll_area::ScrollAreaOutput<egui::Rect>,
    bounds: egui::Rect,
) {
    crate::test_ui::scroll_layout::ScrollGutter::assert_reserved_width(&ui.spacing().scroll);
    let gutter = crate::test_ui::scroll_layout::ScrollGutter::from_output(ui.ctx(), scroll);
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("loop_anim_panel_scroll_layout"),
            (
                crate::test_ui::scroll_layout::ScrollLayout::from_output(scroll),
                bounds,
                gutter,
            ),
        )
    });
}

fn modal_header(ui: &mut egui::Ui, show_close: bool) -> Option<egui::Response> {
    ui.horizontal(|ui| {
        ui.heading(LOOP_ANIM_TITLE);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            show_close.then(|| ui.button("×"))
        })
        .inner
    })
    .inner
}

// Both phases use the same layout and scroll identity. Pending widgets receive
// disposable document/UI copies and a target callback that cannot mutate edit.
fn editing_panel_and_footer(
    ui: &mut egui::Ui,
    layout: ModalLayout,
    edit: &mut Editing,
    next: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    now: Instant,
    panel_wheel: PanelWheelInput,
    subject_available: bool,
    enabled: bool,
    palette: Option<&mut crate::app::LocalAdjustMaskColorPreset>,
) -> (
    bool,
    Option<crate::loop_anim::presets::PresetKind>,
    Option<MaskJobRequest>,
    ModalAction,
) {
    let mut changed = false;
    let mut preset_request = None;
    let mut mask_request = None;
    let mut action = ModalAction::None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            ui.allocate_ui_with_layout(
                layout.body.size(),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    reserve_panel_scrollbar(ui);
                    let _scroll = egui::ScrollArea::vertical()
                        .scroll_source(panel_wheel.scroll_source())
                        .id_salt("loop_anim_effects")
                        .max_height(layout.body.height())
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            editing_controls(ui, |ui| {
                                changed |= ui
                                    .add_enabled_ui(edit.stroke.is_none(), |ui| {
                                        preset_request = stage_d::preset_menu(ui);
                                        let warnings =
                                            edit.uploads.target().map(|s| s.warnings.clone());
                                        let stroke_idle = edit.stroke.is_none();
                                        let changed = panel_body_with_palette(
                                            ui,
                                            next,
                                            state,
                                            warnings.as_ref(),
                                            &mut |state, id, mode| {
                                                if enabled {
                                                    set_canvas_target(edit, state, id, mode);
                                                }
                                            },
                                            palette,
                                            &mut |ui, mask_ui, kind| {
                                                if kind == MaskJobKind::Regions {
                                                    numeric_slider(
                                                        ui,
                                                        PanelSlider::new(
                                                            &mut mask_ui.region_color_tolerance,
                                                            4.0..=120.0,
                                                        )
                                                        .text("領域の色差の許容値"),
                                                    );
                                                    numeric_slider(
                                                        ui,
                                                        PanelSlider::new(
                                                            &mut mask_ui.region_min_area,
                                                            1..=2048,
                                                        )
                                                        .text("領域の最小面積"),
                                                    );
                                                }
                                                let available = kind != MaskJobKind::Subject
                                                    || subject_available;
                                                let enabled = stroke_idle && available;
                                                let label = match kind {
                                                    MaskJobKind::Subject => "被写体を選ぶ",
                                                    MaskJobKind::Regions => "領域を分ける",
                                                };
                                                if ui
                                                    .add_enabled(enabled, egui::Button::new(label))
                                                    .clicked()
                                                {
                                                    mask_request = Some(MaskJobRequest::new(kind));
                                                }
                                                if !available {
                                                    ui.weak(
                                                "被写体の選択には編集用の追加ファイルが必要です",
                                            );
                                                }
                                            },
                                        );
                                        changed
                                    })
                                    .inner;
                            });
                            #[cfg(test)]
                            {
                                ui.max_rect().union(ui.min_rect())
                            }
                        });
                    #[cfg(test)]
                    record_panel_scroll(ui, &_scroll, layout.body);
                },
            );
        });
    });
    ui.painter().hline(
        layout.footer.x_range(),
        layout.footer.top(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.footer), |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            let mut reset = false;
            let mut export = false;
            changed |= footer(
                ui,
                next,
                state,
                now,
                edit.stroke.is_none(),
                &mut reset,
                edit.can_export(),
                &mut export,
            );
            if reset {
                action = ModalAction::AskReset;
            }
            if export {
                action = ModalAction::AskExport;
            }
        });
    });
    (changed, preset_request, mask_request, action)
}

fn confirmation_dialog(
    ctx: &egui::Context,
    message: &str,
    accept: &str,
    cancel: &str,
) -> Option<bool> {
    ctx.input_mut(|i| {
        i.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Enter,
                    ..
                }
            )
        })
    });
    crate::keyboard_input::claim_local_key(ctx, egui::Key::Enter, false);
    let mut choice = None;
    let modal = steady_modal(ctx, egui::Id::unique("loop_anim_confirmation"))
        .frame(egui::Frame::window(&ctx.global_style()))
        .show(ctx, |ui| {
            ui.set_max_width((ctx.content_rect().width() - 48.).clamp(1., 440.));
            ui.horizontal(|ui| {
                ui.strong("確認");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        choice = Some(false);
                    }
                });
            });
            ui.label(message);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(accept)).clicked() {
                    choice = Some(true);
                }
                if ui.add(egui::Button::new(cancel)).clicked() {
                    choice = Some(false);
                }
            });
        });
    #[cfg(test)]
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("loop_confirmation_rect"),
            modal.response.rect,
        )
    });
    let _ = modal;
    // Deliberately ignore backdrop clicks and ModalResponse::should_close:
    // existing phase key handling owns Escape, and Enter never confirms.
    choice
}

#[cfg(test)]
fn draw_session_with_input(
    ctx: &egui::Context,
    session: &mut Session,
    now: Instant,
    keymap: &crate::keymap::Keymap,
    render: Option<&egui_wgpu::RenderState>,
    subject_available: bool,
    overlay_colors: crate::app::LocalAdjustMaskPreviewColors,
) -> Result<(bool, Option<MaskJobRequest>, ModalAction), String> {
    draw_session_with_palette(
        ctx,
        session,
        now,
        keymap,
        render,
        subject_available,
        overlay_colors,
        None,
    )
}

fn draw_session_with_palette(
    ctx: &egui::Context,
    session: &mut Session,
    now: Instant,
    keymap: &crate::keymap::Keymap,
    render: Option<&egui_wgpu::RenderState>,
    subject_available: bool,
    overlay_colors: crate::app::LocalAdjustMaskPreviewColors,
    mut palette: Option<&mut crate::app::LocalAdjustMaskColorPreset>,
) -> Result<(bool, Option<MaskJobRequest>, ModalAction), String> {
    let panel_wheel = panel_wheel_input(ctx);
    let mask_pending = matches!(session.phase, LoopAnimPhase::MaskJobPending { .. });
    if mask_pending {
        // A modal mask job has no popup owner, including independent popup Areas
        // retained from the preceding editing pass. Close only that owner's ID.
        end_panel_wheel_owner(ctx);
    }
    // Closing the popup does not change the immutable pass-start Escape owner.
    // This modal boundary takes cancellation before disabled controls can claim
    // that delivery for a popup which is no longer allowed to draw.
    let pending_escape =
        mask_pending && !text_input_owns(ctx) && local_pressed(ctx, egui::Key::Escape, false);
    if pending_escape {
        crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
    }
    if !ctx.input(|input| input.focused) {
        session.ui.short_space = None;
    }
    // Claim before drawing: egui otherwise turns a focused button's Space
    // press (including repeats) into a click before the short-press owner runs.
    let widget_owned = crate::keyboard_input::popup_owns_keyboard(ctx) || text_input_owns(ctx);
    let shortcut_failure = canvas_shortcuts(ctx, session, keymap).err();
    let canvas_owns = matches!(&session.phase, LoopAnimPhase::Editing(_));
    if !canvas_owns {
        session.ui.mask.pointer.observe_position(ctx);
    }
    let export_dialog = matches!(session.phase, LoopAnimPhase::ExportDialog { .. });
    let mut keys = if widget_owned || export_dialog {
        ModalKeyInput::WidgetOwned
    } else if canvas_owns && fixed_key_overridden(keymap, crate::keymap::KeyName::Space) {
        space_edges(ctx); // claim any remaining release/repeat, no playback
        ModalKeyInput::Playback {
            pressed: false,
            released: false,
        }
    } else {
        modal_key_input(ctx)
    };
    if canvas_owns
        && let ModalKeyInput::Playback {
            pressed: true,
            released,
        } = keys
    {
        if session.ui.view_drag.is_none() {
            session.ui.short_space = Some((now, ctx.input(|i| i.pointer.interact_pos())));
        }
        keys = ModalKeyInput::Playback {
            pressed: false,
            released,
        };
    }
    if !widget_owned && canvas_owns && fixed_key_overridden(keymap, crate::keymap::KeyName::Esc) {
        crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
    }
    let mut close = false;
    let mut mask_request = None;
    let mut action = ModalAction::None;
    let mut failure = shortcut_failure;
    let layer = modal_layer();
    egui::Area::new(layer.id)
        .order(layer.order)
        .fixed_pos(ctx.content_rect().min)
        .movable(false)
        .show(ctx, |ui| {
            let screen = ctx.content_rect();
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.painter()
                .rect_filled(screen, 0.0, ui.visuals().window_fill());
            let row_height = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&egui::TextStyle::Heading));
            let layout = ModalLayout::new(screen, row_height, ui.spacing().item_spacing.y);
            ui.scope_builder(egui::UiBuilder::new().max_rect(layout.header), |ui| {
                let show_close = matches!(
                    session.phase,
                    LoopAnimPhase::Editing(_) | LoopAnimPhase::ExportDone { .. }
                );
                if modal_header(ui, show_close).is_some_and(|response| response.clicked()) {
                    if matches!(session.phase, LoopAnimPhase::ExportDone { .. }) {
                        action = ModalAction::CloseExportDone;
                    } else {
                        close = true;
                    }
                }
            });
            match &mut session.phase {
                LoopAnimPhase::Editing(edit) => {
                    if render.is_none() && !ctx.input(|i| i.focused) {
                        edit.apply_mask_cleanup(
                            &mut session.ui.mask,
                            crate::mask_edit::mask_interruption_cleanup(false),
                        );
                    }
                    let mask_before = session.ui.mask.clone();
                    // Widgets read a cheap copy of the adopted doc; they never
                    // clone or borrow the live stroke work document.
                    let mut next = (*edit.doc).clone();
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
                        editing_status(
                            ui,
                            edit.worker.is_busy() || !edit.uploads.is_current(edit.revision),
                            &edit.notice,
                        );
                    });
                    let (changed, mut preset_request, panel_request, panel_action) =
                        editing_panel_and_footer(
                            ui,
                            layout,
                            edit,
                            &mut next,
                            &mut session.ui,
                            now,
                            panel_wheel,
                            subject_available,
                            true,
                            palette.as_deref_mut(),
                        );
                    mask_request = panel_request;
                    action = panel_action;
                    edit.mask_ui_changed(&mut session.ui, &mask_before);
                    if changed && edit.stroke.is_none() {
                        let grouped = ctx.input(|i| i.pointer.primary_down());
                        edit.retire_removed_mask_target(&mut session.ui, &next);
                        if let Err(message) = edit.adopt(next, grouped) {
                            failure = Some(message);
                        }
                    }
                    if let Some(preset) = preset_request.take() {
                        match edit.apply_builtin_preset(&mut session.ui, preset, subject_available)
                        {
                            Ok(stage_d::PresetAdoption::Adopted(request)) => mask_request = request,
                            Ok(stage_d::PresetAdoption::Rejected) => {}
                            Err(message) => failure = Some(message),
                        }
                        ctx.request_repaint();
                    }
                    let phase = session.ui.playback.phase(now, edit.doc.period_s);
                    finish_panel_wheel_input(ctx, panel_wheel);
                    if mask_request.is_some() || render.is_some() {
                        // A newly accepted modal job must not receive later canvas
                        // input before App installs its phase (including presets).
                        let input = if mask_request.is_some() {
                            session.ui.mask.pointer.observe_position(ctx);
                            None
                        } else {
                            render.map(|render| (keymap, render))
                        };
                        if let Err(message) = two_view_canvas(
                            ui,
                            layout.canvas,
                            edit,
                            &mut session.ui,
                            phase,
                            session.export_options.format,
                            input,
                            palette.as_deref().map_or(overlay_colors, |p| p.colors()),
                        ) {
                            failure = Some(message);
                        }
                    }
                    if matches!(session.ui.playback, Playback::Playing { .. }) {
                        ctx.request_repaint();
                    }
                }
                LoopAnimPhase::ExportDialog {
                    edit,
                    dialog,
                    frozen_phase,
                } => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.canvas), |ui| {
                        exporting::paint_frozen_canvas(
                            ui,
                            edit,
                            &session.ui,
                            *frozen_phase,
                            dialog.options().canvas_size(&edit.doc),
                        )
                    });
                }
                LoopAnimPhase::Exporting {
                    edit,
                    operation,
                    frozen_phase,
                } => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.canvas), |ui| {
                        exporting::paint_frozen_canvas(
                            ui,
                            edit,
                            &session.ui,
                            *frozen_phase,
                            operation.options.canvas_size(&edit.doc),
                        );
                    });
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                        let label = ui.label(if operation.stopping {
                            "処理が終わるのを待っています..."
                        } else {
                            "書き出しています..."
                        });
                        ui.add(
                            egui::ProgressBar::new(
                                operation.completed as f32 / operation.total.max(1) as f32,
                            )
                            .show_percentage(),
                        )
                        .labelled_by(label.id);
                        ui.label(format!(
                            "{} / {}・{:.0} 秒",
                            operation.completed,
                            operation.total,
                            now.saturating_duration_since(operation.started)
                                .as_secs_f64()
                        ));
                        if ui
                            .add_enabled(!operation.stopping, egui::Button::new("キャンセル"))
                            .clicked()
                        {
                            operation.cancel();
                        }
                    });
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                LoopAnimPhase::ExportDone {
                    edit,
                    summary,
                    frozen_phase,
                } => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.canvas), |ui| {
                        exporting::paint_frozen_canvas(
                            ui,
                            edit,
                            &session.ui,
                            *frozen_phase,
                            summary.size,
                        )
                    });
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                        reserve_panel_scrollbar(ui);
                        let _scroll = egui::ScrollArea::vertical()
                            .scroll_source(panel_wheel.scroll_source())
                            .max_height(layout.body.height())
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.label("書き出しました");
                                ui.label(summary.path.to_string_lossy());
                                ui.label(format!("{}×{}", summary.size[0], summary.size[1]));
                                if let Some(bytes) = summary.bytes {
                                    ui.label(format!("{:.1} MB", bytes as f64 / 1_000_000.));
                                }
                                if !summary.notice.is_empty() {
                                    ui.label(&summary.notice);
                                }
                                for warning in &summary.warnings {
                                    ui.label(warning);
                                }
                                #[cfg(test)]
                                {
                                    ui.max_rect().union(ui.min_rect())
                                }
                            });
                        #[cfg(test)]
                        record_panel_scroll(ui, &_scroll, layout.body);
                    });
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.footer), |ui| {
                        if ui.button("閉じる").clicked() {
                            action = ModalAction::CloseExportDone;
                        }
                    });
                }
                LoopAnimPhase::Reading { .. } => {
                    ui.label("構成を読んでいます...");
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                LoopAnimPhase::ChooseDraft { .. } => {}
                LoopAnimPhase::ConfirmReset(edit) => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
                        editing_status(
                            ui,
                            edit.worker.is_busy() || !edit.uploads.is_current(edit.revision),
                            &edit.notice,
                        );
                    });
                    let mut next = (*edit.doc).clone();
                    let mut state = session.ui.clone();
                    let _ = editing_panel_and_footer(
                        ui,
                        layout,
                        edit,
                        &mut next,
                        &mut state,
                        now,
                        panel_wheel,
                        subject_available,
                        false,
                        palette.as_deref_mut(),
                    );
                    let phase = session.ui.playback.phase(now, edit.doc.period_s);
                    let _ = two_view_canvas(
                        ui,
                        layout.canvas,
                        edit,
                        &mut state,
                        phase,
                        session.export_options.format,
                        None,
                        overlay_colors,
                    );
                    if matches!(session.ui.playback, Playback::Playing { .. }) {
                        ctx.request_repaint();
                    }
                }
                LoopAnimPhase::Loading(Loading::Source { .. })
                | LoopAnimPhase::Loading(Loading::Upload { .. }) => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.canvas), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(ui.available_height() * 0.25);
                            ui.spinner();
                            ui.label("画像を準備しています...");
                            if ui.button("キャンセル").clicked() {
                                close = true;
                            }
                        });
                    });
                }
                LoopAnimPhase::MaskJobPending {
                    edit, kind, job, ..
                } => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
                        mask_job_status(ui, *kind, job);
                    });
                    let mut next = (*edit.doc).clone();
                    let mut state = session.ui.clone();
                    let _ = editing_panel_and_footer(
                        ui,
                        layout,
                        edit,
                        &mut next,
                        &mut state,
                        now,
                        panel_wheel,
                        subject_available,
                        false,
                        palette.as_deref_mut(),
                    );
                    let phase = session.ui.playback.phase(now, edit.doc.period_s);
                    // This path only paints; even its hover regions cannot edit.
                    let _ = two_view_canvas(
                        ui,
                        layout.canvas,
                        edit,
                        &mut session.ui,
                        phase,
                        session.export_options.format,
                        None,
                        overlay_colors,
                    );
                    if matches!(session.ui.playback, Playback::Playing { .. }) {
                        ctx.request_repaint();
                    }
                }
                LoopAnimPhase::Loading(Loading::Failed(message)) => {
                    ui.label(message.as_str());
                }
            }
        });
    let confirmation = match &session.phase {
        LoopAnimPhase::ConfirmReset(_) => Some(("作業をリセットします。ループアニメーションの画面を閉じるまでは、「元に戻す」でリセットの前に戻せます。".to_owned(),"リセット","キャンセル")),
        LoopAnimPhase::ChooseDraft {reason,..} => Some((format!("作業中の構成を使えません ({reason})。作業中の構成を捨てて、新しく始めますか"),"捨てて新しく始める","やめる")),
        _ => None,
    };
    if let Some((message, accept, cancel)) = &confirmation {
        if let Some(accepted) = confirmation_dialog(ctx, message, accept, cancel) {
            if matches!(session.phase, LoopAnimPhase::ChooseDraft { .. }) {
                if accepted {
                    action = ModalAction::DiscardDraft;
                } else {
                    close = true;
                }
            } else {
                action = if accepted {
                    ModalAction::Reset
                } else {
                    ModalAction::CancelReset
                };
            }
        }
    }
    if !canvas_owns {
        finish_panel_wheel_input(ctx, panel_wheel);
    }
    if mask_pending || confirmation.is_some() {
        // Discard only this viewport's smoothing tail carried into the next
        // pass. Current deltas and events remain, with no recipient among the
        // disabled controls and paint-only canvases during this modal job.
        ctx.input_mut_for(ctx.viewport_id(), |input| input.discard_pending_scroll());
    }
    if let Some(message) = failure {
        // Preserve the adopted doc for the single close/autosave owner.
        ctx.request_repaint();
        return Err(message);
    }
    if export_dialog {
        session.ui.short_space = None;
        return Ok((false, None, action));
    }
    let period = match &session.phase {
        LoopAnimPhase::Editing(edit) => Some(edit.doc.period_s),
        _ => None,
    };
    let escape_close = handle_modal_keys(ctx, &mut session.ui, period, now, keys);
    if let LoopAnimPhase::MaskJobPending { job, .. } = &session.phase {
        session.ui.short_space = None;
        if escape_close || pending_escape {
            job.cancel();
        }
        Ok((false, None, action))
    } else if let LoopAnimPhase::Exporting { operation, .. } = &mut session.phase {
        session.ui.short_space = None;
        if escape_close {
            operation.cancel();
        }
        Ok((false, None, action))
    } else if matches!(session.phase, LoopAnimPhase::ExportDone { .. }) {
        if escape_close {
            action = ModalAction::CloseExportDone;
        }
        Ok((false, None, action))
    } else if matches!(session.phase, LoopAnimPhase::ConfirmReset(_)) {
        if escape_close {
            action = ModalAction::CancelReset;
        }
        Ok((close, None, action))
    } else {
        Ok((close | escape_close, mask_request, action))
    }
}

fn handle_modal_keys(
    ctx: &egui::Context,
    state: &mut LoopAnimUiState,
    period: Option<f32>,
    now: Instant,
    keys: ModalKeyInput,
) -> bool {
    if matches!(keys, ModalKeyInput::WidgetOwned)
        || crate::keyboard_input::popup_owns_keyboard(ctx)
        || text_input_owns(ctx)
    {
        state.short_space = None;
        // Widgets have already handled cancellation. Claim the remaining native
        // copy too, so the same Escape cannot reach a later application handler.
        if !crate::ime_focus::ime_input_active(ctx) && local_pressed(ctx, egui::Key::Escape, true) {
            crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
        }
        return false;
    }
    let mut close = false;
    if local_pressed(ctx, egui::Key::Escape, true) && crate::keyboard_input::app_escape_allowed(ctx)
    {
        close = local_pressed(ctx, egui::Key::Escape, false);
        crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
    }
    let ModalKeyInput::Playback { pressed, released } = keys else {
        unreachable!("widget-owned keys returned above")
    };
    if period.is_none() {
        state.short_space = None;
        return close;
    }
    let pointer = ctx.input(|input| input.pointer.interact_pos());
    if pressed && state.view_drag.is_none() {
        state.short_space = Some((now, pointer));
    }
    if released {
        if let Some((started, origin)) = state.short_space.take() {
            let dragged = origin
                .zip(pointer)
                .is_some_and(|(a, b)| a.distance(b) > 5.0);
            if now.duration_since(started).as_secs_f32() <= 0.5 && !dragged {
                if let Some(period) = period {
                    state.playback.toggle(now, period);
                    ctx.request_repaint();
                }
            }
        }
    }
    close
}

fn text_input_owns(ctx: &egui::Context) -> bool {
    crate::ime_focus::ime_input_active(ctx)
        || crate::ime_focus::focused_text_input(ctx).is_some()
        || crate::ime_focus::recovering_text_input(ctx).is_some()
}

fn local_pressed(ctx: &egui::Context, key: egui::Key, repeats: bool) -> bool {
    if ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Key { key: pressed, pressed: true, repeat, modifiers, .. } if *pressed == key && modifiers.is_none() && (repeats || !repeat)))) { return true; }
    #[cfg(windows)]
    if let Some(key) = crate::keymap::KeyName::from_egui(key) {
        return crate::key_input::pressed_key_down(ctx.viewport_id(), |edge| {
            edge.virtual_key == key.to_vk()
                && !edge.ctrl
                && !edge.shift
                && !edge.alt
                && (repeats || !edge.repeat)
        });
    }
    false
}

fn space_edges(ctx: &egui::Context) -> (bool, bool) {
    let mut pressed = false;
    let mut released = false;
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: egui::Key::Space,
                pressed: down,
                repeat,
                modifiers,
                ..
            } = event
            {
                if modifiers.is_none() {
                    pressed |= *down && !repeat;
                    released |= !down;
                    return false;
                }
            }
            true
        })
    });
    #[cfg(windows)]
    {
        let native = crate::key_input::consume_key_edges(ctx.viewport_id(), |edge| {
            edge.virtual_key == 0x20 && !edge.ctrl && !edge.shift && !edge.alt
        });
        pressed |= native.0;
        released |= native.1;
    }
    (pressed, released)
}

#[cfg(test)]
mod canvas_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod mask_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod c2_tests;

#[cfg(test)]
mod export_tests;
#[cfg(test)]
mod reopen_tests;

#[cfg(test)]
mod stage_d_fix3_tests;
#[cfg(test)]
mod stage_d_fix5_tests;
#[cfg(test)]
mod stage_d_tests;

#[cfg(test)]
mod stage_d_mask_tests;

#[cfg(test)]
mod clear_fixed_tests;

#[cfg(test)]
mod preview_size_tests;

#[cfg(test)]
mod numeric_pair_tests;

#[cfg(test)]
mod mask_progress_tests;

#[cfg(test)]
mod fixed_rows_tests;
