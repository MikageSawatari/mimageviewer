//! Animation canvas adapter using the released editor's shared input decisions.
use super::*;
use crate::app::{LocalAdjustMaskEditTarget as Target, LocalAdjustMaskTool as Tool};
use crate::mask_edit::*;
use local_adjust_core::{LocalAdjustmentLayer, LocalMask, MaskRect};

#[derive(Clone)]
pub(super) struct MaskUi {
    pub active: bool,
    pub show: bool,
    pub tool: Tool,
    pub target: Target,
    pub paint: bool,
    pub radius: f32,
    pub line_width: f32,
    pub tolerance: f32,
    pub include_boundary: bool,
    pub edge: f32,
    pub ink: f32,
    pub boundary_gap: f32,
    pub gap: f32,
    pub snap: f32,
    pub bucket_source: crate::mask_db::BucketSource,
    pub bucket_region: crate::mask_db::BucketRegion,
    pub leak_stop: f32,
    pub outset: f32,
    pub gap_tolerance: f32,
    pub region_color_tolerance: f32,
    pub region_min_area: usize,
    pub selected_shape: Option<usize>,
    pub polygon: Vec<[f32; 2]>,
    pub(super) pointer: PointerOwner,
}
impl Default for MaskUi {
    fn default() -> Self {
        Self {
            active: false,
            show: true,
            tool: Tool::Brush,
            target: Target::None,
            paint: true,
            radius: 36.,
            line_width: 24.,
            tolerance: 48.,
            include_boundary: false,
            edge: 42.,
            ink: 32.,
            boundary_gap: 2.,
            gap: 10.,
            snap: 16.,
            bucket_source: crate::mask_db::BucketSource::ImageColor,
            bucket_region: crate::mask_db::BucketRegion::Connected,
            leak_stop: 0.,
            outset: 1.,
            gap_tolerance: 10.,
            region_color_tolerance: 42.,
            region_min_area: 64,
            selected_shape: None,
            polygon: Vec::new(),
            pointer: Default::default(),
        }
    }
}

const POINTER_BUTTONS: [egui::PointerButton; 2] =
    [egui::PointerButton::Primary, egui::PointerButton::Middle];

#[derive(Clone)]
pub(super) struct PointerOwner {
    frame: Option<u64>,
    captures: [Option<PointerCapture>; 2],
    focused: bool,
}
impl Default for PointerOwner {
    fn default() -> Self {
        Self {
            frame: None,
            captures: [None, None],
            focused: true,
        }
    }
}
#[derive(Clone)]
struct PointerCapture {
    slot: SlotId,
    tool: Tool,
    target: Target,
    mask_active: bool,
    position: egui::Pos2,
    modifiers: egui::Modifiers,
}
impl PointerOwner {
    pub(super) fn processed(&self, frame: u64) -> bool {
        self.frame == Some(frame)
    }
    pub(super) fn cancel(&mut self) {
        self.captures = [None, None];
    }
}

pub(super) struct PointerSample {
    pub button: egui::PointerButton,
    pub input: crate::app::canvas_gesture::CanvasPointerInput,
    // The click attached to this exact release, adjudicated by egui.
    pub click_count: Option<u32>,
}
impl PointerSample {
    fn new(
        button: egui::PointerButton,
        input: crate::app::canvas_gesture::CanvasPointerInput,
    ) -> Self {
        Self {
            button,
            input,
            click_count: None,
        }
    }
}

/// Ordered canvas transport for drawing, effect handles and view drags. The
/// transport alone retires captures; consumers finish only the current payload.
/// In particular, an old Cancel must not clear a later Press already parsed here.
pub(super) fn pointer_inputs(
    ctx: &egui::Context,
    ui: &mut MaskUi,
    slot: SlotId,
    enabled: bool,
    can_start: impl Fn(egui::PointerButton, egui::Pos2) -> bool,
) -> Vec<PointerSample> {
    use crate::app::canvas_gesture::CanvasPointerInput as I;
    let owner = &mut ui.pointer;
    let frame = ctx.cumulative_frame_nr();
    if owner.frame == Some(frame) {
        return Vec::new();
    }
    owner.frame = Some(frame);
    let events = ctx.input(|i| i.events.clone());
    let mut clicks = ctx.input(|i| {
        i.pointer
            .released_buttons_with_click_counts()
            .collect::<std::collections::VecDeque<_>>()
    });
    let mut focused = if events
        .iter()
        .any(|e| matches!(e, egui::Event::WindowFocused(_)))
    {
        owner.focused
    } else {
        ctx.input(|i| i.focused)
    };
    let mut out = Vec::new();
    for (button, capture) in POINTER_BUTTONS.into_iter().zip(&mut owner.captures) {
        if capture.as_ref().is_some_and(|c| {
            c.slot != slot
                || c.tool != ui.tool
                || c.target != ui.target
                || c.mask_active != ui.active
        }) || !enabled
            || !focused
        {
            if capture.take().is_some() {
                out.push(PointerSample::new(button, I::Cancel));
            }
        }
    }
    for event in events {
        let click_count = match &event {
            egui::Event::PointerButton {
                button,
                pressed: false,
                ..
            }
            | egui::Event::PointerButtonReleased { button, .. } => clicks
                .pop_front()
                .filter(|(b, _)| b == button)
                .and_then(|(_, click)| click.map(|(_, count)| count)),
            _ => None,
        };
        match event {
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            } if POINTER_BUTTONS.contains(&button) => {
                let index = POINTER_BUTTONS.iter().position(|b| *b == button).unwrap();
                let capture = &mut owner.captures[index];
                if pressed {
                    if enabled && focused && can_start(button, pos) {
                        *capture = Some(PointerCapture {
                            slot,
                            tool: ui.tool,
                            target: ui.target,
                            mask_active: ui.active,
                            position: pos,
                            modifiers,
                        });
                        out.push(PointerSample::new(button, I::Press(pos, modifiers)));
                    }
                } else if capture.take().is_some() {
                    out.push(PointerSample::new(button, I::Move(pos, modifiers)));
                    out.push(PointerSample {
                        button,
                        input: I::Release(pos, modifiers),
                        click_count,
                    });
                }
            }
            egui::Event::PointerMoved(pos) => {
                for (button, capture) in POINTER_BUTTONS.into_iter().zip(&mut owner.captures) {
                    if let Some(c) = capture {
                        c.position = pos;
                        out.push(PointerSample::new(button, I::Move(pos, c.modifiers)));
                    }
                }
            }
            egui::Event::ModifiersChanged(modifiers) => {
                for (button, capture) in POINTER_BUTTONS.into_iter().zip(&mut owner.captures) {
                    if let Some(c) = capture {
                        c.modifiers = modifiers;
                        out.push(PointerSample::new(button, I::Move(c.position, modifiers)));
                    }
                }
            }
            egui::Event::PointerButtonReleased { button, .. }
                if POINTER_BUTTONS.contains(&button) =>
            {
                let index = POINTER_BUTTONS.iter().position(|b| *b == button).unwrap();
                if owner.captures[index].take().is_some() {
                    out.push(PointerSample::new(button, I::Cancel));
                }
            }
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers,
            } if enabled && focused && can_start(egui::PointerButton::Primary, pos) => out.push(
                PointerSample::new(egui::PointerButton::Primary, I::Secondary(pos, modifiers)),
            ),
            egui::Event::WindowFocused(true) => focused = true,
            egui::Event::WindowFocused(false) | egui::Event::PointerGone => {
                if matches!(event, egui::Event::WindowFocused(false)) {
                    focused = false;
                }
                for (button, capture) in POINTER_BUTTONS.into_iter().zip(&mut owner.captures) {
                    if capture.take().is_some() {
                        out.push(PointerSample::new(button, I::Cancel));
                    }
                }
            }
            _ => {}
        }
    }
    // Frame-external focus/button loss is a terminal sample after all edges.
    // Never use "any release this frame" to retire the surviving capture.
    for (button, capture) in POINTER_BUTTONS.into_iter().zip(&mut owner.captures) {
        if (!ctx.input(|i| i.pointer.button_down(button)) || !focused) && capture.take().is_some() {
            out.push(PointerSample::new(button, I::Cancel));
        }
    }
    if out.is_empty() && enabled && focused {
        let modifiers = ctx.input(|i| i.modifiers);
        for (button, capture) in POINTER_BUTTONS.into_iter().zip(&mut owner.captures) {
            if let Some(c) = capture {
                c.modifiers = modifiers;
                out.push(PointerSample::new(button, I::Move(c.position, modifiers)));
            }
        }
        if out.is_empty() {
            out.push(PointerSample::new(
                egui::PointerButton::Primary,
                I::Hover(ctx.input(|i| i.pointer.hover_pos()), modifiers),
            ));
        }
    }
    owner.focused = focused;
    out
}

pub(super) fn mask_ref(doc: &LoopAnimDoc, slot: SlotId) -> Option<&AnimMask> {
    match slot {
        SlotId::Layer(id) => doc.layers.iter().find(|l| l.id == id).map(|l| &l.mask),
        SlotId::Freeze => doc.freeze.as_ref(),
    }
}
pub(super) fn mask_mut(doc: &mut LoopAnimDoc, slot: SlotId) -> Option<&mut AnimMask> {
    match slot {
        SlotId::Layer(id) => doc
            .layers
            .iter_mut()
            .find(|l| l.id == id)
            .map(|l| &mut l.mask),
        SlotId::Freeze => doc.freeze.as_mut(),
    }
}
pub(super) fn select_region(
    doc: &mut LoopAnimDoc,
    slot: SlotId,
    uv: [f32; 2],
    selected: bool,
) -> bool {
    let Some(AnimMask {
        source: LocalMask::Segmentation(mask),
        ..
    }) = mask_mut(doc, slot)
    else {
        return false;
    };
    let p = local_adjust_norm_to_pixel(uv, mask.width, mask.height);
    let x = p.0.round() as usize;
    let y = p.1.round() as usize;
    let Some(&label) = mask.labels.get(y * mask.width + x) else {
        return false;
    };
    if label == 0 {
        return false;
    }
    let Some(value) = mask.selected.get_mut(label as usize) else {
        return false;
    };
    if *value == selected {
        return false;
    }
    *value = selected;
    true
}
fn as_layer(mask: &AnimMask) -> LocalAdjustmentLayer {
    let mut layer = LocalAdjustmentLayer::new(
        "",
        mask.source.clone(),
        local_adjust_core::LocalEffect::None,
    );
    layer.manual_override = mask.manual_override.clone();
    layer
}
pub(super) fn effective_target(mask: &AnimMask, target: Target) -> Option<Target> {
    effective_local_mask_edit_target(&as_layer(mask), target)
}
// Move the Arc planes into the adapter and back. Cloning the adapter on every
// segment would force copy-on-write of an entire plane on every frame.
fn with_layer<R>(mask: &mut AnimMask, f: impl FnOnce(&mut LocalAdjustmentLayer) -> R) -> R {
    let mut layer = LocalAdjustmentLayer::new(
        "",
        std::mem::replace(&mut mask.source, LocalMask::Full),
        local_adjust_core::LocalEffect::None,
    );
    layer.manual_override = std::mem::take(&mut mask.manual_override);
    let result = f(&mut layer);
    mask.source = layer.mask;
    mask.manual_override = layer.manual_override;
    result
}
fn with_target(
    mask: &mut AnimMask,
    target: Target,
    dims: [u32; 2],
    create: bool,
    f: impl FnOnce(&mut local_adjust_core::RasterVectorMask) -> bool,
) -> Option<bool> {
    with_layer(mask, |layer| {
        let prepared = local_adjust_prepare_target_raster_vector_mask(
            layer,
            target,
            (dims[0] as usize, dims[1] as usize),
            create,
        )?;
        let LocalAdjustPreparedMask { mask, preparation } = prepared;
        let edited = f(mask);
        // Match LocalAdjustCanvasEdit::CreatedButUnused::resolve. Only a
        // slot created by this call can be removed after an ineffective edit;
        // normalization of an existing slot must remain in the document.
        if !edited && preparation == LocalAdjustMaskPreparation::Created {
            *local_mask_override_slot_mut(layer, target).expect("created override target") = None;
        }
        Some(edited)
    })
}
fn raster(mask: &AnimMask, target: Target) -> Option<&local_adjust_core::RasterVectorMask> {
    match target {
        Target::Base => {
            if let LocalMask::RasterVector(m) = &mask.source {
                Some(m)
            } else {
                None
            }
        }
        Target::OverrideAdd => mask.manual_override.add.as_ref(),
        Target::OverrideSubtract => mask.manual_override.subtract.as_ref(),
        Target::None => None,
    }
}

pub(super) enum Gesture {
    Brush {
        previous: [f32; 2],
        seed: Option<[u8; 3]>,
    },
    Lasso(Vec<[f32; 2]>),
    Shape {
        start: [f32; 2],
        end: [f32; 2],
    },
    Vector {
        index: usize,
        drag: crate::vector_edit::DragState,
    },
    Gradient(usize),
    GradientCreation {
        start: [f32; 2],
    },
}
pub(super) struct Stroke {
    pub before: Arc<LoopAnimDoc>,
    pub work: LoopAnimDoc,
    pub layer: SlotId,
    pub target: Option<Target>,
    pub(super) tool: Tool,
    pub(super) paint: bool,
    pub gesture: Gesture,
    pub changed: bool,
    pub dirty: Option<MaskRect>,
    pub stroke_preview: Option<Arc<StrokePreview>>,
}
// Match sample_local_adjust_rgb_with_radius(..., 0): the released edge
// brush and color picker round and use Color32's stored RGB channels.
pub(super) fn sample(source: &egui::ColorImage, uv: [f32; 2]) -> [u8; 3] {
    let p = local_adjust_norm_to_pixel(uv, source.size[0], source.size[1]);
    let c = source.pixels[p.1.round() as usize * source.size[0] + p.0.round() as usize];
    [c.r(), c.g(), c.b()]
}
fn pixel(uv: [f32; 2], size: [u32; 2]) -> [f32; 2] {
    let p = local_adjust_norm_to_pixel(uv, size[0] as usize, size[1] as usize);
    [p.0, p.1]
}
fn dirty_segment(a: [f32; 2], b: [f32; 2], size: [u32; 2], radius: f32) -> MaskRect {
    let a = pixel(a, size);
    let b = pixel(b, size);
    let x = (a[0].min(b[0]) - radius - 3.).floor().max(0.) as usize;
    let y = (a[1].min(b[1]) - radius - 3.).floor().max(0.) as usize;
    let right = (a[0].max(b[0]) + radius + 4.).ceil().min(size[0] as f32) as usize;
    let bottom = (a[1].max(b[1]) + radius + 4.).ceil().min(size[1] as f32) as usize;
    MaskRect {
        x,
        y,
        width: right.saturating_sub(x),
        height: bottom.saturating_sub(y),
    }
}
fn union(a: Option<MaskRect>, b: MaskRect) -> Option<MaskRect> {
    Some(if let Some(a) = a {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        MaskRect {
            x,
            y,
            width: (a.x + a.width).max(b.x + b.width) - x,
            height: (a.y + a.height).max(b.y + b.height) - y,
        }
    } else {
        b
    })
}
pub(super) fn brush_segment(
    stroke: &mut Stroke,
    ui: &MaskUi,
    source: &egui::ColorImage,
    to: [f32; 2],
    ctrl: bool,
) {
    let Gesture::Brush { previous, seed } = &mut stroke.gesture else {
        return;
    };
    let from = *previous;
    let size = stroke.work.work_size;
    let Some(mask) = mask_mut(&mut stroke.work, stroke.layer) else {
        return;
    };
    let Some(target) = stroke.target else {
        return;
    };
    let changed = with_target(mask, target, size, stroke.paint, |m| {
        let w = m.width;
        let h = m.height;
        let alpha = m.alpha_mut();
        match mask_brush_tool(stroke.tool, ctrl) {
            Tool::EdgeBrush => paint_local_adjust_alpha_edge_brush_line(
                alpha,
                source,
                from,
                to,
                ui.radius.max(1.),
                stroke.paint,
                *seed,
                ui.tolerance,
                (
                    ui.edge.clamp(0., 255.),
                    ui.ink.clamp(0., 255.),
                    ui.boundary_gap.clamp(0., 8.).round() as usize,
                ),
                ui.include_boundary,
            ),
            Tool::GapFillBrush => paint_local_adjust_alpha_gap_fill_line_bounded(
                alpha,
                w,
                h,
                from,
                to,
                ui.radius.max(1.),
                stroke.paint,
                ui.gap,
            ),
            _ => paint_local_adjust_alpha_line(
                alpha,
                w,
                h,
                from,
                to,
                ui.radius.max(1.),
                stroke.paint,
            ),
        }
    })
    .unwrap_or(false);
    if changed {
        stroke.changed = true;
        stroke.dirty = union(stroke.dirty, dirty_segment(from, to, size, ui.radius));
    }
    *previous = to;
}

fn gradient_points(mask: &AnimMask) -> Vec<[f32; 2]> {
    match &mask.source {
        LocalMask::LinearGradient(m) if m.initialized => vec![m.start, m.end],
        LocalMask::RadialGradient(m) if m.initialized => vec![
            m.center,
            [m.center[0] + m.inner_radius.max(0.), m.center[1]],
            [m.center[0], m.center[1] + m.inner_radius_y.max(0.)],
            [
                m.center[0] + m.outer_radius.max(m.inner_radius),
                m.center[1],
            ],
            [
                m.center[0],
                m.center[1] + m.outer_radius_y.max(m.inner_radius_y),
            ],
        ],
        _ => Vec::new(),
    }
}
pub(super) struct Press {
    pub action: MaskPressAction,
    target: Option<Target>,
    gradient: Option<usize>,
    shape: Option<(usize, crate::vector_edit::HoverTarget)>,
}

pub(super) fn resolve_press(
    doc: &LoopAnimDoc,
    slot: SlotId,
    ui: &MaskUi,
    transform: &CanvasTransform,
    uv: [f32; 2],
) -> Press {
    let mask = mask_ref(doc, slot);
    let target = mask.and_then(|mask| effective_target(mask, ui.target));
    let mut input = MaskPressInput::new(ui.tool, target.is_some());
    // Animation has no adjustment-effect picks/handles.
    input.repair_pick = false;
    input.selective_color_pick = false;
    input.rgb_pick = false;
    input.effect_handles = false;
    input.effect_range_creation = Some(false);
    input.tilt_shift_handle = Some(false);
    input.effect_gradient_handle = Some(false);
    input.effect_center = Some(false);
    let mut gradient = None;
    let mut shape = None;
    loop {
        let action = mask_press_action(&input);
        let MaskPressAction::Probe(probe) = action else {
            return Press {
                action,
                target,
                gradient,
                shape,
            };
        };
        match probe {
            MaskPressProbe::MaskGradient => {
                gradient = mask.and_then(|mask| gradient_hit(mask, transform, uv));
                input.mask_gradient = Some(gradient.is_some());
            }
            MaskPressProbe::Shape => {
                shape = mask.zip(target).and_then(|(mask, target)| {
                    shape_hit(
                        mask,
                        target,
                        ui.selected_shape,
                        transform,
                        uv,
                        doc.work_size,
                    )
                });
                input.shape = Some(match shape {
                    None => MaskShapeHit::Miss,
                    Some((_, crate::vector_edit::HoverTarget::Body)) => MaskShapeHit::Body,
                    Some(_) => MaskShapeHit::Handle,
                });
            }
            MaskPressProbe::Source => {
                input.source =
                    Some(mask.map_or(MaskSourcePress::None, |m| mask_source_press(&m.source)));
            }
            MaskPressProbe::EffectRangeCreation
            | MaskPressProbe::TiltShiftHandle
            | MaskPressProbe::EffectGradientHandle
            | MaskPressProbe::EffectCenter => unreachable!("no effect handles"),
        }
    }
}

fn gradient_hit(mask: &AnimMask, transform: &CanvasTransform, uv: [f32; 2]) -> Option<usize> {
    let handles = gradient_points(mask);
    let order: &[usize] = match &mask.source {
        LocalMask::LinearGradient(m) if m.initialized => &[1, 0],
        LocalMask::RadialGradient(m) if m.initialized => &[3, 4, 1, 2, 0],
        _ => &[],
    };
    let pos = transform.point(uv);
    order.iter().copied().find(|&i| {
        handles
            .get(i)
            .is_some_and(|p| transform.point(*p).distance(pos) <= 14.)
    })
}

fn shape_hit(
    mask: &AnimMask,
    target: Target,
    selected: Option<usize>,
    transform: &CanvasTransform,
    uv: [f32; 2],
    size: [u32; 2],
) -> Option<(usize, crate::vector_edit::HoverTarget)> {
    let mask = raster(mask, target)?;
    let p = pixel(uv, size);
    let scale = transform.size.x / size[0] as f32;
    if let Some(i) = selected
        && let Some(s) = mask.shapes.get(i)
    {
        let layout = crate::vector_edit::compute_handle_layout(
            &local_adjust_shape_to_vector_shape(*s),
            scale,
        );
        if let Some(h) = crate::vector_edit::hit_test(&layout, (p[0], p[1]), scale)
            && !matches!(h, crate::vector_edit::HoverTarget::Body)
        {
            return Some((i, h));
        }
    }
    mask.shapes.iter().enumerate().rev().find_map(|(i, s)| {
        let layout = crate::vector_edit::compute_handle_layout(
            &local_adjust_shape_to_vector_shape(*s),
            scale,
        );
        local_adjust_point_in_vector_body((p[0], p[1]), &layout.body_corners)
            .then_some((i, crate::vector_edit::HoverTarget::Body))
    })
}

pub(super) fn cursor(
    doc: &LoopAnimDoc,
    slot: SlotId,
    ui: &MaskUi,
    transform: &CanvasTransform,
    uv: [f32; 2],
    stroke: Option<&Stroke>,
    pressed: bool,
) -> egui::CursorIcon {
    if let Some(stroke) = stroke {
        match &stroke.gesture {
            Gesture::Vector { .. } if !pressed => return egui::CursorIcon::Grabbing,
            Gesture::Gradient(_) => return egui::CursorIcon::Grabbing,
            Gesture::GradientCreation { .. }
            | Gesture::Brush { .. }
            | Gesture::Lasso(_)
            | Gesture::Shape { .. } => return egui::CursorIcon::Crosshair,
            _ => {}
        }
    }
    let Some(mask) = mask_ref(doc, slot) else {
        return egui::CursorIcon::Default;
    };
    if let Some(target) = effective_target(mask, ui.target)
        && (ui.tool == Tool::Select
            || (pressed && stroke.is_some_and(|s| matches!(s.gesture, Gesture::Vector { .. }))))
        && let Some((i, handle)) = shape_hit(
            mask,
            target,
            ui.selected_shape,
            transform,
            uv,
            doc.work_size,
        )
        && let Some(shape) = raster(mask, target).and_then(|m| m.shapes.get(i))
    {
        return crate::vector_edit::cursor_icon_for(
            handle,
            &local_adjust_shape_to_vector_shape(*shape),
        );
    }
    if gradient_hit(mask, transform, uv).is_some() {
        return egui::CursorIcon::Grab;
    }
    if effective_target(mask, ui.target).is_some()
        || mask_source_press(&mask.source) != MaskSourcePress::None
    {
        return egui::CursorIcon::Crosshair;
    }
    egui::CursorIcon::Default
}

#[cfg(test)]
pub(super) fn start(
    doc: Arc<LoopAnimDoc>,
    slot: SlotId,
    ui: &mut MaskUi,
    source: &egui::ColorImage,
    transform: &CanvasTransform,
    uv: [f32; 2],
) -> Option<Stroke> {
    let press = resolve_press(&doc, slot, ui, transform, uv);
    start_resolved(doc, slot, ui, source, transform, uv, press)
}

pub(super) fn start_resolved(
    doc: Arc<LoopAnimDoc>,
    slot: SlotId,
    ui: &mut MaskUi,
    source: &egui::ColorImage,
    _transform: &CanvasTransform,
    uv: [f32; 2],
    press: Press,
) -> Option<Stroke> {
    let mask = mask_ref(&doc, slot)?;
    let gesture = match press.action {
        MaskPressAction::MaskGradient => Gesture::Gradient(press.gradient?),
        MaskPressAction::Source(
            MaskSourcePress::LinearCreation | MaskSourcePress::RadialCreation,
        ) => Gesture::GradientCreation { start: uv },
        MaskPressAction::DragShape => {
            let (index, handle) = press.shape?;
            let shape = raster(mask, press.target?)?.shapes[index];
            ui.selected_shape = Some(index);
            let p = pixel(uv, doc.work_size);
            Gesture::Vector {
                index,
                drag: crate::vector_edit::begin_drag(
                    handle,
                    index,
                    local_adjust_shape_to_vector_shape(shape),
                    (p[0], p[1]),
                ),
            }
        }
        MaskPressAction::DeselectShape => {
            ui.selected_shape = None;
            return None;
        }
        MaskPressAction::Tool(MaskToolStart::Brush) => Gesture::Brush {
            previous: uv,
            seed: (ui.tool == Tool::EdgeBrush).then(|| sample(source, uv)),
        },
        MaskPressAction::Tool(MaskToolStart::Lasso) => {
            Gesture::Lasso(vec![pixel(uv, doc.work_size)])
        }
        MaskPressAction::Tool(MaskToolStart::Shape) => Gesture::Shape { start: uv, end: uv },
        _ => return None,
    };
    Some(Stroke {
        work: (*doc).clone(),
        before: doc,
        layer: slot,
        target: press.target,
        tool: ui.tool,
        paint: ui.paint,
        gesture,
        changed: false,
        dirty: None,
        stroke_preview: None,
    })
}

#[cfg(test)]
pub(super) fn drag(
    stroke: &mut Stroke,
    ui: &MaskUi,
    source: &egui::ColorImage,
    uv: [f32; 2],
    modifiers: egui::Modifiers,
) {
    drag_input(stroke, ui, source, uv, modifiers, true, false);
}
pub(super) fn drag_input(
    stroke: &mut Stroke,
    ui: &MaskUi,
    source: &egui::ColorImage,
    uv: [f32; 2],
    modifiers: egui::Modifiers,
    down: bool,
    pressed: bool,
) {
    let capture = mask_pointer_capture(
        matches!(stroke.gesture, Gesture::Brush { .. }),
        matches!(
            stroke.gesture,
            Gesture::Gradient(_) | Gesture::GradientCreation { .. }
        ),
    );
    let continuation = mask_continuation(
        stroke.tool,
        stroke.target.is_some(),
        matches!(stroke.gesture, Gesture::Vector { .. }),
        down,
        pressed,
        matches!(&stroke.gesture, Gesture::Lasso(points) if !points.is_empty()),
        matches!(stroke.gesture, Gesture::Shape { .. }),
    );
    if !down {
        return;
    }
    let size = stroke.work.work_size;
    if capture == MaskPointerCapture::Brush {
        brush_segment(stroke, ui, source, uv, modifiers.ctrl);
        return;
    }
    let Some(mask) = mask_mut(&mut stroke.work, stroke.layer) else {
        return;
    };
    match &mut stroke.gesture {
        Gesture::Lasso(points) if continuation == MaskContinuation::Lasso => {
            points.push(pixel(uv, size))
        }
        Gesture::Shape { end, .. } if continuation == MaskContinuation::ShapeCreation => *end = uv,
        Gesture::Vector { index, drag } => {
            let p = pixel(uv, size);
            let shape = vector_shape_to_local_adjust_shape(crate::vector_edit::apply_drag(
                drag,
                (p[0], p[1]),
                &modifiers,
            ));
            if let Some(target) = stroke.target {
                stroke.changed |= with_target(mask, target, size, false, |m| {
                    if let Some(s) = m.shapes.get_mut(*index)
                        && *s != shape
                    {
                        *s = shape;
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            }
        }
        Gesture::GradientCreation { start } => {
            let before = mask.source.clone();
            match &mut mask.source {
                LocalMask::LinearGradient(m) => {
                    m.initialized = true;
                    m.start = *start;
                    m.end = uv;
                }
                LocalMask::RadialGradient(m) => {
                    m.initialized = true;
                    m.center = *start;
                    let radius = (uv[0] - start[0]).hypot(uv[1] - start[1]).max(0.001);
                    let inner = (radius * 0.45).min(radius - 0.001).max(0.);
                    m.inner_radius = inner;
                    m.inner_radius_y = inner;
                    m.outer_radius = radius;
                    m.outer_radius_y = radius;
                }
                _ => {}
            }
            stroke.changed |= before != mask.source;
        }
        Gesture::Gradient(handle) => {
            let before = gradient_points(mask);
            match &mut mask.source {
                LocalMask::LinearGradient(m) => {
                    if *handle == 0 {
                        m.start = uv;
                    } else {
                        m.end = uv;
                    }
                }
                LocalMask::RadialGradient(m) => match *handle {
                    0 => m.center = uv,
                    1 => {
                        m.inner_radius = (uv[0] - m.center[0])
                            .abs()
                            .min((m.outer_radius - 0.001).max(0.))
                    }
                    2 => {
                        m.inner_radius_y = (uv[1] - m.center[1])
                            .abs()
                            .min((m.outer_radius_y - 0.001).max(0.))
                    }
                    3 => m.outer_radius = (uv[0] - m.center[0]).abs().max(m.inner_radius + 0.001),
                    _ => {
                        m.outer_radius_y = (uv[1] - m.center[1]).abs().max(m.inner_radius_y + 0.001)
                    }
                },
                _ => {}
            }
            stroke.changed |= before != gradient_points(mask);
        }
        Gesture::Brush { .. } => unreachable!(),
        Gesture::Lasso(_) | Gesture::Shape { .. } => {}
    }
    // Gradient/vector drags draw their handles immediately. Their full mask
    // evaluation belongs to the derivation worker after adoption.
}
#[cfg(test)]
pub(super) fn finish(stroke: &mut Stroke, ui: &mut MaskUi) {
    finish_at(stroke, ui, MaskGestureEnd::Released);
}
pub(super) fn finish_at(stroke: &mut Stroke, ui: &mut MaskUi, end: MaskGestureEnd) {
    let action = mask_gesture_end(
        stroke.tool,
        matches!(stroke.gesture, Gesture::Vector { .. }),
        stroke.target.is_some(),
        end,
    );
    let size = stroke.work.work_size;
    let Some(mask) = mask_mut(&mut stroke.work, stroke.layer) else {
        return;
    };
    let Some(target) = stroke.target else {
        return;
    };
    match &stroke.gesture {
        Gesture::Lasso(points)
            if action == MaskGestureFinish::TakeLasso && mask_polygon_can_fill(points.len()) =>
        {
            stroke.changed |= measure_edit("lasso", || {
                with_target(mask, target, size, ui.paint, |m| {
                    let (w, h) = (m.width, m.height);
                    fill_local_adjust_alpha_polygon(m.alpha_mut(), w, h, points, ui.paint)
                })
                .unwrap_or(false)
            });
        }
        Gesture::Shape { start, end } if action == MaskGestureFinish::TakeShapeEndpoints => {
            if let Some(shape) = make_local_adjust_shape(
                stroke.tool,
                *start,
                *end,
                ui.line_width,
                (size[0] as usize, size[1] as usize),
                ui.paint,
            ) {
                stroke.changed |= with_target(mask, target, size, true, |m| {
                    m.shapes.push(shape);
                    ui.selected_shape = m.shapes.len().checked_sub(1);
                    true
                })
                .unwrap_or(false);
            }
        }
        _ => {}
    }
    // The released canvas compacts only at these terminal paths, never after
    // every segment or every synchronous operation. A no-op brush retains an
    // existing empty slot; an applied erasing brush can remove the last pixel.
    if (matches!(stroke.gesture, Gesture::Brush { .. }) && stroke.changed)
        || matches!(stroke.gesture, Gesture::Vector { .. })
    {
        stroke.changed |= with_layer(mask, |layer| {
            let changed = local_adjust_manual_override_is_compactable(layer);
            if changed {
                compact_local_adjust_manual_override(layer);
            }
            changed
        });
    }
}
fn polygon_click_impl(
    doc: &mut LoopAnimDoc,
    slot: SlotId,
    ui: &mut MaskUi,
    source: &egui::ColorImage,
    uv: [f32; 2],
    scale: f32,
    ctrl: bool,
    confirm: bool,
) -> bool {
    let size = doc.work_size;
    if !confirm {
        let (p, _, _) = local_adjust_polygon_candidate_point(
            uv,
            (size[0] as usize, size[1] as usize),
            Some(source),
            scale,
            ctrl,
            ui.snap,
            ui.edge,
            ui.ink,
            ui.boundary_gap.round() as usize,
        );
        let points: Vec<_> = ui.polygon.iter().map(|p| (p[0], p[1])).collect();
        if !crate::manual_mask_tools::should_close_polygon(&points, (p[0], p[1]), scale) {
            ui.polygon.push(p);
            return false;
        }
    }
    let points = std::mem::take(&mut ui.polygon);
    let Some(mask) = mask_mut(doc, slot) else {
        return false;
    };
    let Some(target) = effective_target(mask, ui.target) else {
        return false;
    };
    with_target(mask, target, size, ui.paint, |m| {
        let (w, h) = (m.width, m.height);
        fill_local_adjust_alpha_polygon(m.alpha_mut(), w, h, &points, ui.paint)
    })
    .unwrap_or(false)
}
fn bucket_impl(
    doc: &mut LoopAnimDoc,
    slot: SlotId,
    ui: &MaskUi,
    source: &egui::ColorImage,
    uv: [f32; 2],
) -> bool {
    let size = doc.work_size;
    let p = pixel(uv, size);
    let Some(mask) = mask_mut(doc, slot) else {
        return false;
    };
    let Some(target) = effective_target(mask, ui.target) else {
        return false;
    };
    let fill = crate::mask_db::BucketFill {
        value: ui.paint,
        tolerance: ui.tolerance.round().clamp(0., 255.) as u8,
        region: ui.bucket_region,
        leak_stop: ui.leak_stop.max(0.),
        outset: ui.outset.max(0.),
        gap_tolerance: ui.gap_tolerance.clamp(0., 50.),
    };
    with_target(mask, target, size, ui.paint, |m| {
        flood_fill_local_adjust_alpha_mask(
            &mut m.alpha,
            source,
            p[0].floor() as usize,
            p[1].floor() as usize,
            fill,
            ui.bucket_source,
            &m.shapes,
        ) == crate::mask_db::BucketFillOutcome::Filled
    })
    .unwrap_or(false)
}
fn morph_impl(doc: &mut LoopAnimDoc, slot: SlotId, ui: &MaskUi, expand: bool) -> bool {
    let size = doc.work_size;
    let Some(mask) = mask_mut(doc, slot) else {
        return false;
    };
    let Some(target) = effective_target(mask, ui.target) else {
        return false;
    };
    with_target(mask, target, size, true, |m| {
        let next = local_adjust_morph_alpha_1px(&m.alpha, m.width, m.height, expand);
        if next == *m.alpha {
            false
        } else {
            m.alpha = Arc::new(next);
            true
        }
    })
    .unwrap_or(false)
}
pub(super) fn delete_shape(doc: &mut LoopAnimDoc, slot: SlotId, ui: &mut MaskUi) -> bool {
    let size = doc.work_size;
    let Some(i) = ui.selected_shape.take() else {
        return false;
    };
    let Some(mask) = mask_mut(doc, slot) else {
        return false;
    };
    let Some(target) = effective_target(mask, ui.target) else {
        return false;
    };
    with_target(mask, target, size, false, |m| {
        if i < m.shapes.len() {
            m.shapes.remove(i);
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}
pub(super) fn overlay(
    painter: &egui::Painter,
    color: egui::Color32,
    doc: &LoopAnimDoc,
    slot: SlotId,
    ui: &MaskUi,
    transform: &CanvasTransform,
    stroke: Option<&Stroke>,
) {
    let Some(mask) = mask_ref(doc, slot) else {
        return;
    };
    for p in gradient_points(mask) {
        painter.circle_stroke(transform.point(p), 5., (1.5, color));
    }
    let size = doc.work_size;
    let scale = transform.size.x / size[0] as f32;
    let to_screen = |p: (f32, f32)| {
        transform.point([
            p.0 / size[0].saturating_sub(1).max(1) as f32,
            p.1 / size[1].saturating_sub(1).max(1) as f32,
        ])
    };
    if let Some(target) = effective_target(mask, ui.target)
        && let Some(m) = raster(mask, target)
    {
        for (i, s) in m.shapes.iter().enumerate() {
            let shape = local_adjust_shape_to_vector_shape(*s);
            let layout = crate::vector_edit::compute_handle_layout(&shape, scale);
            if ui.selected_shape == Some(i) {
                crate::vector_edit::draw_handles(
                    painter,
                    &layout,
                    ui.selected_shape == Some(i),
                    None,
                    &to_screen,
                );
            } else {
                crate::vector_edit::draw_shape_outline(painter, &layout, shape.op(), &to_screen);
            }
        }
    }
    let points = match stroke.map(|s| &s.gesture) {
        Some(Gesture::Lasso(p)) => p.as_slice(),
        _ => ui.polygon.as_slice(),
    };
    for p in points.windows(2) {
        painter.line_segment(
            [to_screen((p[0][0], p[0][1])), to_screen((p[1][0], p[1][1]))],
            (1.5, color),
        );
    }
    if let Some(stroke) = stroke
        && let Gesture::Shape { start, end } = stroke.gesture
        && let Some(shape) = make_local_adjust_shape(
            stroke.tool,
            start,
            end,
            ui.line_width,
            (size[0] as usize, size[1] as usize),
            ui.paint,
        )
    {
        let shape = local_adjust_shape_to_vector_shape(shape);
        let layout = crate::vector_edit::compute_handle_layout(&shape, scale);
        crate::vector_edit::draw_shape_outline(painter, &layout, shape.op(), &to_screen);
    }
}

pub(super) const TOOLS: [(Tool, crate::keymap::KeyAction, &str); 12] = {
    use crate::keymap::KeyAction::*;
    [
        (Tool::Brush, LaToolBrush, "筆"),
        (Tool::Bucket, LaToolBucket, "バケツ"),
        (Tool::EdgeBrush, LaToolEdgeBrush, "境界筆"),
        (Tool::GapFillBrush, LaToolGapFill, "隙間補完"),
        (Tool::Lasso, LaToolLasso, "囲み"),
        (Tool::Polygon, LaToolPolygon, "多角形"),
        (Tool::Select, LaToolSelect, "選択"),
        (Tool::Line, LaToolLine, "直線"),
        (Tool::VertLine, LaToolVLine, "縦線"),
        (Tool::HorizLine, LaToolHLine, "横線"),
        (Tool::Rect, LaToolRect, "矩形"),
        (Tool::Ellipse, LaToolEllipse, "楕円"),
    ]
};

pub(super) fn tool_panel(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
) -> bool {
    let slot = state.selected.map_or(SlotId::Freeze, SlotId::Layer);
    ui.horizontal(|ui| {
        ui.checkbox(&mut state.mask.active, "マスクを編集");
        ui.checkbox(&mut state.mask.show, "マスクを表示");
    });
    let Some(mask) = mask_ref(doc, slot) else {
        return false;
    };
    let full = matches!(mask.source, LocalMask::Full);
    let manual = matches!(
        mask.source,
        LocalMask::Raster(_) | LocalMask::RasterVector(_)
    );
    if !manual {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut state.mask.target, Target::None, "元の範囲");
            if !full {
                ui.selectable_value(&mut state.mask.target, Target::OverrideAdd, "追加を編集");
            }
            ui.selectable_value(
                &mut state.mask.target,
                Target::OverrideSubtract,
                "削除を編集",
            );
        });
    }
    if effective_target(mask, state.mask.target).is_none() {
        if matches!(mask.source, LocalMask::Segmentation(_)) {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut state.mask.paint, true, "塗る");
                ui.selectable_value(&mut state.mask.paint, false, "消す");
            });
        }
        return false;
    }
    ui.horizontal_wrapped(|ui| {
        for (tool, _, label) in TOOLS {
            if ui
                .selectable_value(&mut state.mask.tool, tool, label)
                .changed()
            {
                state.mask.active = true;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.selectable_value(&mut state.mask.paint, true, "塗る");
        ui.selectable_value(&mut state.mask.paint, false, "消す");
    });
    if matches!(
        state.mask.tool,
        Tool::Brush | Tool::EdgeBrush | Tool::GapFillBrush
    ) {
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.radius, 1.0..=512.0).text("筆の半径"),
        );
    }
    if matches!(
        state.mask.tool,
        Tool::Line | Tool::VertLine | Tool::HorizLine
    ) {
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.line_width, 1.0..=512.0).text("線の太さ"),
        );
    }
    if matches!(state.mask.tool, Tool::EdgeBrush | Tool::Bucket) {
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.tolerance, 0.0..=255.0).text("色差の許容値"),
        );
    }
    if matches!(state.mask.tool, Tool::EdgeBrush | Tool::Polygon) {
        if state.mask.tool == Tool::EdgeBrush {
            ui.checkbox(&mut state.mask.include_boundary, "境界の線も含める");
        }
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.edge, 0.0..=255.0).text("境界の強さ"),
        );
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.ink, 0.0..=255.0).text("暗い線の強さ"),
        );
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.boundary_gap, 0.0..=8.0).text("境界の隙間"),
        );
        if state.mask.tool == Tool::Polygon {
            numeric_slider(
                ui,
                PanelSlider::new(&mut state.mask.snap, 2.0..=64.0).text("線へ吸着する範囲"),
            );
        }
    }
    if state.mask.tool == Tool::GapFillBrush {
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.gap, 1.0..=64.0).text("隙間の距離"),
        );
    }
    if state.mask.tool == Tool::Bucket {
        use crate::mask_db::{BucketRegion as R, BucketSource as S};
        choice(
            ui,
            "バケツの基準",
            &mut state.mask.bucket_source,
            &[(S::DrawnMask, "描いたマスク"), (S::ImageColor, "画像の色")],
        );
        choice(
            ui,
            "塗る範囲",
            &mut state.mask.bucket_region,
            &[
                (R::Whole, "全体"),
                (R::Connected, "隣接のみ"),
                (R::Rect, "長方形"),
                (R::Ellipse, "楕円"),
                (R::Circle, "円"),
            ],
        );
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.leak_stop, 0.0..=8.0).text("漏れ止め"),
        );
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.outset, 0.0..=8.0).text("はみ出し"),
        );
        numeric_slider(
            ui,
            PanelSlider::new(&mut state.mask.gap_tolerance, 0.0..=50.0).text("隙間の許容"),
        );
    }
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui.button("1px拡張").clicked() {
            changed |= morph(doc, slot, &state.mask, true);
        }
        if ui.button("1px縮小").clicked() {
            changed |= morph(doc, slot, &state.mask, false);
        }
    });
    changed
}

pub(super) enum Operation {
    Bucket([f32; 2]),
    Polygon(Vec<[f32; 2]>),
}

fn measure_edit(operation: &str, f: impl FnOnce() -> bool) -> bool {
    let started = Instant::now();
    let changed = f();
    if crate::perf::is_enabled() {
        crate::perf::event(
            "loop_anim",
            "mask_edit",
            None,
            0,
            &[
                ("operation", serde_json::json!(operation)),
                (
                    "ms",
                    serde_json::json!(started.elapsed().as_secs_f64() * 1000.),
                ),
                ("changed", serde_json::json!(changed)),
            ],
        );
    }
    changed
}

pub(super) fn bucket(
    doc: &mut LoopAnimDoc,
    slot: SlotId,
    ui: &MaskUi,
    source: &egui::ColorImage,
    uv: [f32; 2],
) -> bool {
    measure_edit("bucket", || bucket_impl(doc, slot, ui, source, uv))
}
pub(super) fn polygon_click(
    doc: &mut LoopAnimDoc,
    slot: SlotId,
    ui: &mut MaskUi,
    source: &egui::ColorImage,
    uv: [f32; 2],
    scale: f32,
    ctrl: bool,
    confirm: bool,
) -> bool {
    measure_edit("polygon", || {
        polygon_click_impl(doc, slot, ui, source, uv, scale, ctrl, confirm)
    })
}
pub(super) fn morph(doc: &mut LoopAnimDoc, slot: SlotId, ui: &MaskUi, expand: bool) -> bool {
    measure_edit(if expand { "expand_1px" } else { "shrink_1px" }, || {
        morph_impl(doc, slot, ui, expand)
    })
}

/// Only collect vertices on the UI thread; the closing click returns the one
/// polygon operation. Snapping inspects a bounded neighborhood of that click.
pub(super) fn polygon_vertex(
    ui: &mut MaskUi,
    source: &egui::ColorImage,
    uv: [f32; 2],
    scale: f32,
    ctrl: bool,
) -> Option<Operation> {
    let (p, _, _) = local_adjust_polygon_candidate_point(
        uv,
        (source.size[0], source.size[1]),
        Some(source),
        scale,
        ctrl,
        ui.snap,
        ui.edge,
        ui.ink,
        ui.boundary_gap.round() as usize,
    );
    let points: Vec<_> = ui.polygon.iter().map(|p| (p[0], p[1])).collect();
    if mask_polygon_can_fill(ui.polygon.len())
        && crate::manual_mask_tools::should_close_polygon(&points, (p[0], p[1]), scale)
    {
        Some(Operation::Polygon(std::mem::take(&mut ui.polygon)))
    } else {
        ui.polygon.push(p);
        None
    }
}
