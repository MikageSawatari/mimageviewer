//! ROOT-owned animation modal. Source I/O and derivation run on workers.
use crate::app::App;
use crate::grid_item::GridItem;
use crate::image_combine::CombineSourceRef;
use crate::loop_anim::{derive::*, model::*, render::*, source};
use crate::ui_helpers::PanelSlider;
use eframe::egui;
use std::sync::Arc;
use std::time::Instant;

pub(crate) struct LoopAnimSession(Box<Session>);

struct Session {
    phase: LoopAnimPhase,
    ui: LoopAnimUiState,
    underlay: [u8; 3],
    uploaded_frame: Option<u64>,
}

enum LoopAnimPhase {
    Loading {
        source: LoopAnimSource,
        job: source::SourceJob,
    },
    Upload {
        source: LoopAnimSource,
        prepared: source::PreparedSource,
    },
    Editing(Editing),
    Failed(String),
}

struct Editing {
    doc: Arc<LoopAnimDoc>,
    revision: u64,
    worker: DeriveWorker,
    uploads: UploadState,
    gpu: Arc<LoopAnimGpuSet>,
    preview: Arc<LoopAnimPreview>,
}

struct LoopAnimUiState {
    selected: Option<u32>,
    playback: Playback,
    aspect: AspectRatio,
    export_view: bool,
    zoom: f32,
    pan: egui::Vec2,
    path: Vec<[f32; 2]>,
    ripple_drag: Option<RippleCenterDrag>,
    short_space: Option<(Instant, Option<egui::Pos2>)>,
}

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
    held: bool,
    released: bool,
    clicked: bool,
    double_clicked: bool,
    focused: bool,
}

impl LoopAnimUiState {
    fn select_layer(&mut self, id: Option<u32>) {
        self.selected = id;
        self.path.clear();
        self.ripple_drag = None;
    }
}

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
    fn loop_anim_target(
        &self,
        clicked: Option<usize>,
        background: bool,
    ) -> Result<usize, &'static str> {
        if self.remote_session_blocks_local_control() {
            return Err("リモート接続中は使えません");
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
        let passwords = self.pdf_passwords.snapshot_for_paths(
            match &source {
                CombineSourceRef::PdfPage { pdf_path, .. } => Some(pdf_path.as_path()),
                _ => None,
            },
            self.current_folder.as_deref(),
            self.pdf_current_password.as_deref(),
        );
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
        let job = match source::spawn(
            source.clone(),
            long_edge,
            crate::raw::RawDecodeContext::new(
                self.raw_develop_executor.clone(),
                self.settings.raw_brightness,
            ),
            passwords,
            ctx.clone(),
            self.input_seq,
        ) {
            Ok(job) => job,
            Err(message) => {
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
        self.loop_anim = Some(LoopAnimSession(Box::new(Session {
            phase: LoopAnimPhase::Loading { source, job },
            ui: LoopAnimUiState {
                selected: None,
                playback: Playback::Paused(0.0),
                aspect: AspectRatio::Source,
                export_view: false,
                zoom: 1.0,
                pan: egui::Vec2::ZERO,
                path: Vec::new(),
                ripple_drag: None,
                short_space: None,
            },
            underlay: self.settings.fullscreen_image_margin_color,
            uploaded_frame: None,
        })));
        ctx.request_repaint();
    }

    pub(crate) fn close_loop_anim(&mut self, reason: LoopAnimCloseReason) {
        if self.loop_anim.take().is_some() && matches!(reason, LoopAnimCloseReason::RemoteAcquired)
        {
            self.show_feedback_warning(
                "リモート接続が始まったため、ループアニメーションを閉じました".into(),
            );
        }
    }

    pub(crate) fn loop_anim_vram_bytes(&self) -> u64 {
        match self.loop_anim.as_ref().map(|s| &s.0.phase) {
            Some(LoopAnimPhase::Editing(edit)) => {
                edit.gpu.resident_bytes() + edit.preview.uniform_bytes()
            }
            _ => 0,
        }
    }

    pub(crate) fn draw_loop_anim(&mut self, ctx: &egui::Context) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let Some(mut session) = self.loop_anim.take() else {
            return;
        };
        let now = Instant::now();
        let began = now;
        session.0.poll(ctx, self.wgpu_render_state.as_ref());
        let failed = match &session.0.phase {
            LoopAnimPhase::Failed(message) => Some(message.clone()),
            _ => None,
        };
        let close = draw_session(ctx, &mut session.0, now);
        self.loop_anim = Some(session);
        if let Some(message) = failed {
            crate::logger::log(format!("loop_anim: {message}"));
            self.show_feedback_error(message);
            self.close_loop_anim(LoopAnimCloseReason::LoadFailed);
        } else if close {
            self.close_loop_anim(LoopAnimCloseReason::User);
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
    fn poll(&mut self, ctx: &egui::Context, render: Option<&egui_wgpu::RenderState>) {
        if let LoopAnimPhase::Loading { source, job } = &self.phase {
            match job.rx.try_recv() {
                Ok(Ok(prepared)) => {
                    self.phase = LoopAnimPhase::Upload {
                        source: source.clone(),
                        prepared,
                    }
                }
                Ok(Err(message)) => self.phase = LoopAnimPhase::Failed(message),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.phase = LoopAnimPhase::Failed("画像の準備が中断されました".into())
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (),
            }
        }
        let frame = ctx.cumulative_frame_nr();
        let Some(render) = render else {
            self.phase = LoopAnimPhase::Failed("GPU の描画を利用できません".into());
            return;
        };
        if let LoopAnimPhase::Upload { source, prepared } = &self.phase {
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
                let doc = Arc::new(LoopAnimDoc {
                    source: source.clone(),
                    basis: prepared.basis,
                    work_size: [prepared.image.size[0] as u32, prepared.image.size[1] as u32],
                    period_s: limits::PERIOD.default,
                    underlay: self.underlay,
                    layers: Vec::new(),
                    freeze: None,
                    camera: None,
                });
                let mut worker = DeriveWorker::new(prepared.mask_image.clone(), ctx.clone())
                    .map_err(|e| e.to_string())?;
                worker.request(0, doc.clone())?;
                let preview =
                    LoopAnimPreview::new(&render.device, gpu.clone(), render.target_format);
                Ok::<_, String>(Editing {
                    doc,
                    revision: 0,
                    worker,
                    uploads: UploadState::default(),
                    gpu,
                    preview,
                })
            })();
            self.phase = match result {
                Ok(edit) => LoopAnimPhase::Editing(edit),
                Err(message) => LoopAnimPhase::Failed(message),
            };
            self.uploaded_frame = Some(frame);
            ctx.request_repaint();
            return;
        }
        if let LoopAnimPhase::Editing(edit) = &mut self.phase {
            if let Err(message) = edit.poll(ctx, render, &mut self.uploaded_frame) {
                self.phase = LoopAnimPhase::Failed(message);
            }
        }
    }
}

impl Editing {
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
        Ok(())
    }
}

fn rect_array(rect: NormalizedRect) -> [f32; 4] {
    [rect.min[0], rect.min[1], rect.max[0], rect.max[1]]
}

fn own_popup(ctx: &egui::Context, response: &egui::Response, open: bool) {
    if open {
        let id = response.id.with("popup");
        if crate::keyboard_input::popup_owned_escape_at_pass_start(ctx, id)
            && crate::keyboard_input::popup_escape_pressed(ctx)
        {
            egui::Popup::close_id(ctx, id);
            crate::keyboard_input::claim_popup_escape(ctx);
        }
        ctx.set_sublayer(
            response.layer_id,
            egui::LayerId::new(egui::Order::Foreground, id),
        );
        crate::wheel_input::consume_raw_wheel_input(ctx);
    }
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

fn cycles(ui: &mut egui::Ui, value: &mut u32, period: f32) -> bool {
    let changed = numeric_slider(
        ui,
        PanelSlider::new(value, limits::CYCLES.min as u32..=limits::CYCLES.max as u32)
            .text("1 ループの回数"),
    )
    .changed();
    ui.label(format!(
        "1 ループに {} 回 ({:.2} 秒ごと)",
        *value,
        period / *value as f32
    ));
    changed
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
                "実際の切り替え {:.2} 枚/秒",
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
            ui.label("キャンバスで根元の線を指定してください");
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
                changed |= knob(ui, "角度 (ラジアン)", value, ANGLE);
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
            ui.label("キャンバスのクリックで中心を追加します (最大 4 点)");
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
            ui.label("キャンバスで流れの線を指定してください");
            changed |= knob(ui, "1 周期で流れる距離", &mut p.distance, FLOW_DISTANCE);
            changed |= cycles(ui, &mut p.cycles, period);
            changed |= choice(
                ui,
                "混ぜ方",
                &mut p.blend,
                &[
                    (FlowBlend::Smooth, "なめらか"),
                    (FlowBlend::Patchy, "まだら"),
                ],
            );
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

fn mask_controls(ui: &mut egui::Ui, mask: &mut AnimMask) -> bool {
    use local_adjust_core::{LinearGradientMask, LocalMask, RadialGradientMask, RangeMask};
    let mut kind = match mask.source {
        LocalMask::Full => 0,
        LocalMask::LinearGradient(_) => 1,
        LocalMask::RadialGradient(_) => 2,
        LocalMask::LumaRange(_) => 3,
        _ => 0,
    };
    let mut changed = false;
    if choice(
        ui,
        "マスクの種類",
        &mut kind,
        &[(0, "全体"), (1, "線形"), (2, "円形"), (3, "輝度")],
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
            changed |= knob(ui, "内側の横半径", &mut p.inner_radius, limits::UNIT);
            changed |= knob(ui, "内側の縦半径", &mut p.inner_radius_y, limits::UNIT);
            changed |= knob(ui, "外側の横半径", &mut p.outer_radius, limits::UNIT);
            changed |= knob(ui, "外側の縦半径", &mut p.outer_radius_y, limits::UNIT);
            p.outer_radius = p.outer_radius.max(p.inner_radius);
            p.outer_radius_y = p.outer_radius_y.max(p.inner_radius_y);
        }
        LocalMask::LumaRange(p) => {
            changed |= knob(ui, "明るさの下限", &mut p.min, limits::UNIT);
            changed |= knob(ui, "明るさの上限", &mut p.max, limits::UNIT);
            changed |= knob(ui, "明るさの幅のぼかし", &mut p.feather, limits::UNIT);
            p.max = p.max.max(p.min);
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

fn camera_frame_controls(
    ui: &mut egui::Ui,
    frame: &mut NormalizedRect,
    crop: NormalizedRect,
) -> bool {
    let base = crop.size();
    let extent = frame.size();
    let mut zoom = (base[0] / extent[0]).clamp(limits::CAMERA_ZOOM.min, limits::CAMERA_ZOOM.max);
    let mut center = [
        (frame.min[0] + frame.max[0]) * 0.5,
        (frame.min[1] + frame.max[1]) * 0.5,
    ];
    let mut changed = knob(ui, "拡大率", &mut zoom, limits::CAMERA_ZOOM);
    changed |= knob(ui, "位置 X", &mut center[0], limits::UNIT);
    changed |= knob(ui, "位置 Y", &mut center[1], limits::UNIT);
    if changed {
        *frame = camera_frame_at(crop, zoom, center);
    }
    changed
}

fn camera_frame_at(crop: NormalizedRect, zoom: f32, center: [f32; 2]) -> NormalizedRect {
    let zoom = zoom.clamp(limits::CAMERA_ZOOM.min, limits::CAMERA_ZOOM.max);
    // Roundoff must never make an extent exceed the image, which would invert
    // the center's clamp bounds. Both camera editing and aspect changes use this.
    let size = crop.size().map(|edge| (edge / zoom).clamp(0.0, 1.0));
    let mut frame = crop;
    for axis in 0..2 {
        let half = size[axis] * 0.5;
        let center = center[axis].clamp(half, 1.0 - half);
        frame.min[axis] = center - half;
        frame.max[axis] = center + half;
    }
    frame
}

fn recrop_camera_frame(frame: &mut NormalizedRect, old_crop: NormalizedRect, crop: NormalizedRect) {
    let zoom = (old_crop.size()[0] / frame.size()[0])
        .clamp(limits::CAMERA_ZOOM.min, limits::CAMERA_ZOOM.max);
    let center = [
        (frame.min[0] + frame.max[0]) * 0.5,
        (frame.min[1] + frame.max[1]) * 0.5,
    ];
    *frame = camera_frame_at(crop, zoom, center);
}

fn finish_path(ui_state: &mut LoopAnimUiState, doc: &mut LoopAnimDoc) -> bool {
    if ui_state.path.len() < limits::MIN_PATH_POINTS
        || !ui_state.path.windows(2).any(|pair| pair[0] != pair[1])
    {
        ui_state.path.clear();
        return false;
    }
    let Some(layer) = doc
        .layers
        .iter_mut()
        .find(|layer| Some(layer.id) == ui_state.selected)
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

fn panel_body(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    warnings: Option<&DeriveWarnings>,
) -> bool {
    let mut changed = false;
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
                if let LoopAnimEffect::Flow(p) = &mut effect {
                    p.seed = id;
                }
                doc.layers.push(LoopAnimLayer {
                    id,
                    name: kind.label().into(),
                    enabled: true,
                    effect,
                    mask: AnimMask::default(),
                });
                state.select_layer(Some(id));
                changed = true;
                ui.close();
            }
        }
    });
    own_popup(ui.ctx(), &menu.response, menu.inner.is_some());
    let mut remove = None;
    for layer in &mut doc.layers {
        ui.push_id(layer.id, |ui| {
            ui.horizontal(|ui| {
                let enabled = ui.checkbox(&mut layer.enabled, "");
                crate::ui_helpers::set_accessibility_label_with(&enabled, || {
                    format!("{}の効果を表示", layer.name)
                });
                changed |= enabled.changed();
                if ui
                    .selectable_label(state.selected == Some(layer.id), &layer.name)
                    .clicked()
                {
                    state.select_layer(Some(layer.id));
                }
                if ui.small_button("削除").clicked() {
                    remove = Some(layer.id);
                }
            })
        });
    }
    if let Some(id) = remove {
        doc.layers.retain(|layer| layer.id != id);
        if state.selected == Some(id) {
            state.select_layer(doc.layers.last().map(|layer| layer.id));
        }
        changed = true;
    }
    ui.separator();
    let mut camera_on = doc.camera.is_some();
    if ui.checkbox(&mut camera_on, "カメラ").changed() {
        let crop = state.aspect.crop(doc.work_size);
        doc.camera = camera_on.then_some(CameraMotion {
            start: crop,
            middle: crop,
        });
        changed = true;
    }
    if let Some(camera) = &mut doc.camera {
        let crop = state.aspect.crop(doc.work_size);
        ui.push_id("camera_start", |ui| {
            ui.label("始まりの枠");
            changed |= camera_frame_controls(ui, &mut camera.start, crop);
        });
        ui.push_id("camera_middle", |ui| {
            ui.label("途中の枠");
            changed |= camera_frame_controls(ui, &mut camera.middle, crop);
        });
    }
    ui.separator();
    let mut confirm_path = false;
    if let Some(layer) = doc
        .layers
        .iter_mut()
        .find(|layer| Some(layer.id) == state.selected)
    {
        ui.push_id(layer.id, |ui| {
            ui.heading(layer.effect.kind().label());
            changed |= effect_controls(ui, &mut layer.effect, &mut layer.mask, doc.period_s);
            if matches!(
                &layer.effect,
                LoopAnimEffect::Flow(_) | LoopAnimEffect::Sway(_)
            ) {
                ui.label(format!("入力中の点: {}", state.path.len()));
                if ui
                    .add_enabled(
                        state.path.len() >= limits::MIN_PATH_POINTS,
                        egui::Button::new("線を確定"),
                    )
                    .clicked()
                {
                    confirm_path = true;
                }
                if ui.button("線を消す").clicked() {
                    match &mut layer.effect {
                        LoopAnimEffect::Flow(p) => p.paths.clear(),
                        LoopAnimEffect::Sway(p) => p.roots.clear(),
                        _ => (),
                    }
                    state.path.clear();
                    changed = true;
                }
            }
            ui.separator();
            ui.label("動かす範囲");
            changed |= mask_controls(ui, &mut layer.mask);
        });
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
    if state.export_view || !input.focused {
        state.ripple_drag = None;
        return false;
    }
    let Some(layer) = doc
        .layers
        .iter_mut()
        .find(|layer| Some(layer.id) == state.selected)
    else {
        state.ripple_drag = None;
        return false;
    };
    let mut changed = false;
    if let LoopAnimEffect::Ripple(params) = &mut layer.effect {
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
    if input.clicked && !input.double_clicked {
        if let Some(point) = input.pointer.and_then(|p| transform.inverse(p)) {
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
    if input.double_clicked {
        changed |= finish_path(state, doc);
    }
    changed
}

fn canvas(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    preview: Arc<LoopAnimPreview>,
    state: &mut LoopAnimUiState,
    phase: f32,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
    let mut changed = false;
    if !state.export_view {
        if response.dragged_by(egui::PointerButton::Middle) {
            state.pan += response.drag_delta();
        }
        if response.hovered() && !crate::keyboard_input::popup_owns_keyboard(ui.ctx()) {
            let wheel_options = ui.ctx().options(|o| o.input_options);
            let wheel = ui
                .ctx()
                .input(|input| crate::wheel_input::remaining_wheel_delta(input, wheel_options).y);
            if wheel != 0.0 {
                state.zoom = (state.zoom * (wheel * 0.002).exp()).clamp(0.1, 16.0);
                crate::wheel_input::consume_raw_wheel_input(ui.ctx());
            }
        }
    }
    let transform = CanvasTransform::fit(rect.shrink(8.0), doc.work_size, state.zoom, state.pan);
    let primary = egui::PointerButton::Primary;
    let clicked = response.clicked_by(primary);
    let double_clicked = response.double_clicked_by(primary);
    let drag_stopped = response.drag_stopped_by(primary);
    let pointer = response.interact_pointer_pos();
    let input = ui.ctx().input(|input| CanvasInput {
        pointer: pointer.or(input.pointer.interact_pos()),
        pressed_at: (input.pointer.button_pressed(primary)
            && (response.is_pointer_button_down_on() || clicked || drag_stopped))
            .then(|| input.pointer.press_origin())
            .flatten()
            .filter(|position| rect.contains(*position)),
        held: input.pointer.button_down(primary),
        released: input.pointer.button_released(primary),
        clicked,
        double_clicked,
        focused: input.focused,
    });
    changed |= handle_canvas_input(doc, state, &transform, input);
    let crop = rect_array(state.aspect.crop(doc.work_size));
    let frame = camera_crop(doc, phase, crop);
    let paint = if state.export_view {
        let source = doc.work_size;
        let size = [
            ((frame[2] - frame[0]) * source[0] as f32).max(1.0) as u32,
            ((frame[3] - frame[1]) * source[1] as f32).max(1.0) as u32,
        ];
        CanvasTransform::fit(rect.shrink(8.0), size, 1.0, egui::Vec2::ZERO).rect()
    } else {
        transform.rect()
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.add(egui_wgpu::Callback::new_paint_callback(
        paint.intersect(rect),
        LoopAnimShaderCallback {
            preview,
            doc: Arc::new(doc.clone()),
            phase,
            paint,
            crop: if state.export_view {
                frame
            } else {
                [0.0, 0.0, 1.0, 1.0]
            },
        },
    ));
    if !state.export_view {
        let color = ui.visuals().selection.stroke.color;
        painter.rect_stroke(
            egui::Rect::from_min_max(
                transform.point([frame[0], frame[1]]),
                transform.point([frame[2], frame[3]]),
            ),
            0.0,
            (1.0, color),
            egui::StrokeKind::Inside,
        );
        if let Some(layer) = doc
            .layers
            .iter_mut()
            .find(|layer| Some(layer.id) == state.selected)
        {
            let paths = match &layer.effect {
                LoopAnimEffect::Flow(p) => Some(&p.paths),
                LoopAnimEffect::Sway(p) => Some(&p.roots),
                _ => None,
            };
            for path in paths
                .into_iter()
                .flatten()
                .chain(std::iter::once(&state.path))
            {
                for pair in path.windows(2) {
                    painter.line_segment(
                        [transform.point(pair[0]), transform.point(pair[1])],
                        (2.0, color),
                    );
                }
                for point in path {
                    painter.circle_filled(transform.point(*point), 3.0, color);
                }
            }
            if let LoopAnimEffect::Ripple(p) = &layer.effect {
                for point in &p.centers {
                    painter.circle_stroke(
                        transform.point(*point),
                        RIPPLE_HANDLE_RADIUS,
                        (2.0, color),
                    );
                }
            }
        }
    }
    changed
}

fn footer(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
    now: Instant,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let label = if matches!(state.playback, Playback::Playing { .. }) {
            "停止"
        } else {
            "再生"
        };
        if ui.button(label).clicked() {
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
        ui.label(format!(
            "{}×{}・{:.1} 秒",
            doc.work_size[0], doc.work_size[1], doc.period_s
        ));
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut state.export_view, "書き出しの枠で見る");
        let old_crop = state.aspect.crop(doc.work_size);
        if choice(
            ui,
            "縦横比",
            &mut state.aspect,
            &AspectRatio::ALL.map(|a| (a, a.label())),
        ) {
            if let Some(camera) = &mut doc.camera {
                let crop = state.aspect.crop(doc.work_size);
                for frame in [&mut camera.start, &mut camera.middle] {
                    recrop_camera_frame(frame, old_crop, crop);
                }
                changed = true;
            }
        }
        ui.weak("元の画像を使用しています。編集内容の保存はありません");
    });
    changed
}

#[derive(Clone, Copy)]
struct ModalLayout {
    canvas: egui::Rect,
    header: egui::Rect,
    body: egui::Rect,
    footer: egui::Rect,
}
impl ModalLayout {
    fn new(screen: egui::Rect, row_height: f32, spacing: f32) -> Self {
        let screen = screen.shrink(8.0);
        let footer_height = row_height * 2.0 + spacing;
        let footer = egui::Rect::from_min_max(
            egui::pos2(screen.left(), screen.bottom() - footer_height),
            screen.max,
        );
        let right = egui::Rect::from_min_max(
            egui::pos2(screen.right() - 326.0, screen.top()),
            egui::pos2(screen.right(), footer.top() - spacing),
        );
        let header = egui::Rect::from_min_size(right.min, egui::vec2(right.width(), row_height));
        let body = egui::Rect::from_min_max(
            egui::pos2(right.left(), header.bottom() + spacing),
            right.max,
        );
        let canvas = egui::Rect::from_min_max(
            screen.min,
            egui::pos2(right.left() - spacing, right.bottom()),
        );
        Self {
            canvas,
            header,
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

fn draw_session(ctx: &egui::Context, session: &mut Session, now: Instant) -> bool {
    if !ctx.input(|input| input.focused) {
        session.ui.short_space = None;
    }
    // Claim before drawing: egui otherwise turns a focused button's Space
    // press (including repeats) into a click before the short-press owner runs.
    let keys = modal_key_input(ctx);
    let mut close = false;
    let mut changed = false;
    let mut failure = None;
    egui::Area::new(egui::Id::unique("loop_anim_modal"))
        .order(egui::Order::Foreground)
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
                ui.horizontal(|ui| {
                    ui.heading("ループアニメーション");
                    if ui.button("×").clicked() {
                        close = true;
                    }
                });
            });
            match &mut session.phase {
                LoopAnimPhase::Editing(edit) => {
                    let mut next = (*edit.doc).clone();
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                        ui.allocate_ui_with_layout(
                            layout.body.size(),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                egui::ScrollArea::vertical()
                                    .id_salt("loop_anim_effects")
                                    .max_height(layout.body.height())
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if edit.worker.is_busy()
                                            || !edit.uploads.is_current(edit.revision)
                                        {
                                            ui.weak("効果を準備しています...");
                                        }
                                        changed |= panel_body(
                                            ui,
                                            &mut next,
                                            &mut session.ui,
                                            edit.uploads.target().map(|s| &s.warnings),
                                        );
                                    });
                            },
                        );
                    });
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.footer), |ui| {
                        changed |= footer(ui, &mut next, &mut session.ui, now);
                    });
                    let phase = session.ui.playback.phase(now, next.period_s);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.canvas), |ui| {
                        changed |=
                            canvas(ui, &mut next, edit.preview.clone(), &mut session.ui, phase);
                    });
                    if matches!(session.ui.playback, Playback::Playing { .. }) {
                        ctx.request_repaint();
                    }
                    if changed {
                        edit.doc = Arc::new(next);
                        if let Err(message) = edit.changed() {
                            failure = Some(message);
                        }
                    }
                }
                LoopAnimPhase::Loading { .. } | LoopAnimPhase::Upload { .. } => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(layout.canvas), |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.spinner();
                            ui.label("画像を準備しています...");
                        });
                    });
                }
                LoopAnimPhase::Failed(message) => {
                    ui.label(message.as_str());
                }
            }
        });
    if let Some(message) = failure {
        session.phase = LoopAnimPhase::Failed(message);
        ctx.request_repaint();
    }
    let period = match &session.phase {
        LoopAnimPhase::Editing(edit) => Some(edit.doc.period_s),
        _ => None,
    };
    close | handle_modal_keys(ctx, &mut session.ui, period, now, keys)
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
        close = true;
        crate::keyboard_input::claim_local_key(ctx, egui::Key::Escape, true);
    }
    let ModalKeyInput::Playback { pressed, released } = keys else {
        unreachable!("widget-owned keys returned above")
    };
    let pointer = ctx.input(|input| input.pointer.interact_pos());
    if pressed {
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
mod tests;
