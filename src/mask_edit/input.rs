//! Canvas input decisions shared by mask editors.
//!
//! Priority follows the released adjustment canvas (930b6f90f). Hit tests are
//! requested lazily: an earlier owner must not evaluate later geometry/picks.
//! Coordinates, keyboard ownership, snapshots and mutation stay with the caller.

use crate::app::{LocalAdjustMaskEditTarget, LocalAdjustMaskTool};
use crate::keymap::EditHistoryKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskPressProbe {
    MaskGradient,
    EffectRangeCreation,
    TiltShiftHandle,
    EffectGradientHandle,
    EffectCenter,
    Shape,
    Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskShapeHit {
    Miss,
    Body,
    Handle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskSourcePress {
    None,
    ColorPick,
    Region,
    LinearCreation,
    RadialCreation,
}

pub(crate) fn mask_gradient_creation_pending(mask: &local_adjust_core::LocalMask) -> bool {
    match mask {
        local_adjust_core::LocalMask::LinearGradient(mask) => !mask.initialized,
        local_adjust_core::LocalMask::RadialGradient(mask) => !mask.initialized,
        _ => false,
    }
}

pub(crate) fn mask_source_press(mask: &local_adjust_core::LocalMask) -> MaskSourcePress {
    use local_adjust_core::LocalMask;
    match mask {
        LocalMask::ColorRange(_) => MaskSourcePress::ColorPick,
        LocalMask::Segmentation(_) => MaskSourcePress::Region,
        LocalMask::LinearGradient(mask) if !mask.initialized => MaskSourcePress::LinearCreation,
        LocalMask::RadialGradient(mask) if !mask.initialized => MaskSourcePress::RadialCreation,
        _ => MaskSourcePress::None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskToolStart {
    None,
    Brush,
    Lasso,
    Polygon,
    Shape,
}

pub(crate) fn mask_tool_start(tool: LocalAdjustMaskTool) -> MaskToolStart {
    use LocalAdjustMaskTool::*;
    match tool {
        Select | Bucket => MaskToolStart::None,
        Brush | EdgeBrush | GapFillBrush => MaskToolStart::Brush,
        Lasso => MaskToolStart::Lasso,
        Polygon => MaskToolStart::Polygon,
        Line | VertLine | HorizLine | Rect | Ellipse => MaskToolStart::Shape,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskPressAction {
    Probe(MaskPressProbe),
    RepairPick,
    SelectiveColorPick,
    RgbPick,
    MaskGradient,
    EffectRangeCreation,
    TiltShiftHandle,
    EffectGradientHandle,
    EffectCenter,
    Bucket,
    DragShape,
    DeselectShape,
    Tool(MaskToolStart),
    Source(MaskSourcePress),
}

/// `None` on a probe means it has not been evaluated during this press.
pub(crate) struct MaskPressInput {
    pub tool: LocalAdjustMaskTool,
    pub has_target: bool,
    pub repair_pick: bool,
    pub selective_color_pick: bool,
    pub rgb_pick: bool,
    pub effect_handles: bool,
    pub mask_gradient: Option<bool>,
    pub effect_range_creation: Option<bool>,
    pub tilt_shift_handle: Option<bool>,
    pub effect_gradient_handle: Option<bool>,
    pub effect_center: Option<bool>,
    pub shape: Option<MaskShapeHit>,
    pub source: Option<MaskSourcePress>,
}

impl MaskPressInput {
    pub(crate) fn new(tool: LocalAdjustMaskTool, has_target: bool) -> Self {
        Self {
            tool,
            has_target,
            repair_pick: false,
            selective_color_pick: false,
            rgb_pick: false,
            effect_handles: false,
            mask_gradient: None,
            effect_range_creation: None,
            tilt_shift_handle: None,
            effect_gradient_handle: None,
            effect_center: None,
            shape: None,
            source: None,
        }
    }
}

pub(crate) fn mask_press_action(input: &MaskPressInput) -> MaskPressAction {
    use MaskPressAction as A;
    use MaskPressProbe as P;
    for (active, action) in [
        (input.repair_pick, A::RepairPick),
        (input.selective_color_pick, A::SelectiveColorPick),
        (input.rgb_pick, A::RgbPick),
    ] {
        if active {
            return action;
        }
    }
    for (enabled, hit, probe, action) in [
        (true, input.mask_gradient, P::MaskGradient, A::MaskGradient),
        (
            input.effect_handles,
            input.effect_range_creation,
            P::EffectRangeCreation,
            A::EffectRangeCreation,
        ),
        (
            input.effect_handles,
            input.tilt_shift_handle,
            P::TiltShiftHandle,
            A::TiltShiftHandle,
        ),
        (
            input.effect_handles,
            input.effect_gradient_handle,
            P::EffectGradientHandle,
            A::EffectGradientHandle,
        ),
        (
            input.effect_handles,
            input.effect_center,
            P::EffectCenter,
            A::EffectCenter,
        ),
    ] {
        if !enabled {
            continue;
        }
        match hit {
            None => return A::Probe(probe),
            Some(true) => return action,
            Some(false) => {}
        }
    }
    if input.has_target {
        if input.tool == LocalAdjustMaskTool::Bucket {
            return A::Bucket;
        }
        match input.shape {
            None => A::Probe(P::Shape),
            Some(MaskShapeHit::Handle) => A::DragShape,
            Some(MaskShapeHit::Body) if input.tool == LocalAdjustMaskTool::Select => A::DragShape,
            Some(MaskShapeHit::Miss) if input.tool == LocalAdjustMaskTool::Select => {
                A::DeselectShape
            }
            _ => A::Tool(mask_tool_start(input.tool)),
        }
    } else {
        input.source.map(A::Source).unwrap_or(A::Probe(P::Source))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MaskSwitchCleanup {
    pub commit: bool,
    pub clear_selection: bool,
    pub clear_points_and_shape_endpoints: bool,
}

pub(crate) fn mask_target_switch_cleanup(
    previous: LocalAdjustMaskEditTarget,
    next: LocalAdjustMaskEditTarget,
) -> MaskSwitchCleanup {
    let changed = previous != next;
    MaskSwitchCleanup {
        commit: changed,
        clear_selection: changed,
        ..Default::default()
    }
}

pub(crate) fn mask_tool_switch_cleanup(
    previous: LocalAdjustMaskTool,
    next: LocalAdjustMaskTool,
) -> MaskSwitchCleanup {
    let changed = previous != next;
    MaskSwitchCleanup {
        commit: changed,
        clear_points_and_shape_endpoints: changed,
        ..Default::default()
    }
}

pub(crate) fn mask_space_pan_allowed(
    brush: bool,
    vector_drag: bool,
    gradient_drag: bool,
    shape_start: bool,
    has_points: bool,
) -> bool {
    !(brush || vector_drag || gradient_drag || shape_start || has_points)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskPointerCapture {
    None,
    Brush,
    Gradient,
}

pub(crate) fn mask_pointer_capture(brush: bool, gradient: bool) -> MaskPointerCapture {
    if brush {
        MaskPointerCapture::Brush
    } else if gradient {
        MaskPointerCapture::Gradient
    } else {
        MaskPointerCapture::None
    }
}

/// Only effect handles can start outside the image; active App picks inhibit them.
pub(crate) fn mask_outside_effect_handle_press(
    pressed: bool,
    selective_pick: bool,
    rgb_pick: bool,
    repair_pick: bool,
) -> bool {
    pressed && !selective_pick && !rgb_pick && !repair_pick
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskContinuation {
    None,
    ShapeDrag,
    Lasso,
    ShapeCreation,
}

pub(crate) fn mask_continuation(
    tool: LocalAdjustMaskTool,
    has_target: bool,
    vector_drag: bool,
    down: bool,
    pressed: bool,
    has_points: bool,
    shape_start: bool,
) -> MaskContinuation {
    if vector_drag && down {
        return MaskContinuation::ShapeDrag;
    }
    if has_target && down && !pressed {
        if tool == LocalAdjustMaskTool::Lasso && has_points {
            return MaskContinuation::Lasso;
        }
        if mask_tool_start(tool) == MaskToolStart::Shape && shape_start {
            return MaskContinuation::ShapeCreation;
        }
    }
    MaskContinuation::None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskGestureFinish {
    ShapeDrag,
    TakeLasso,
    TakeShapeEndpoints,
    PersistBrushAndGradient,
}

pub(crate) fn mask_gesture_finish(
    tool: LocalAdjustMaskTool,
    vector_drag: bool,
    has_target: bool,
) -> MaskGestureFinish {
    if vector_drag {
        return MaskGestureFinish::ShapeDrag;
    }
    if has_target {
        match mask_tool_start(tool) {
            MaskToolStart::Lasso => return MaskGestureFinish::TakeLasso,
            MaskToolStart::Shape => return MaskGestureFinish::TakeShapeEndpoints,
            _ => {}
        }
    }
    MaskGestureFinish::PersistBrushAndGradient
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskGestureEnd {
    Released,
    Interrupted,
}

/// Interruption commits applied edits, but never fills an unfinished outline.
pub(crate) fn mask_gesture_end(
    tool: LocalAdjustMaskTool,
    vector_drag: bool,
    has_target: bool,
    end: MaskGestureEnd,
) -> MaskGestureFinish {
    mask_gesture_finish(
        tool,
        vector_drag,
        has_target && end == MaskGestureEnd::Released,
    )
}

/// Folding an editor/history boundary additionally retires its selection.
pub(crate) fn mask_interruption_cleanup(clear_selection: bool) -> MaskSwitchCleanup {
    MaskSwitchCleanup {
        commit: true,
        clear_selection,
        clear_points_and_shape_endpoints: true,
    }
}

pub(crate) fn mask_polygon_secondary_press(tool: LocalAdjustMaskTool, secondary: bool) -> bool {
    secondary && tool == LocalAdjustMaskTool::Polygon
}

pub(crate) fn mask_polygon_can_fill(point_count: usize) -> bool {
    point_count >= 3
}

pub(crate) fn mask_polygon_confirm_allowed(tool: LocalAdjustMaskTool, point_count: usize) -> bool {
    tool == LocalAdjustMaskTool::Polygon && mask_polygon_can_fill(point_count)
}

pub(crate) fn mask_brush_tool(tool: LocalAdjustMaskTool, ctrl: bool) -> LocalAdjustMaskTool {
    if tool == LocalAdjustMaskTool::EdgeBrush && ctrl {
        LocalAdjustMaskTool::Brush
    } else {
        tool
    }
}

/// Only an unfinished polygon owns vertex undo. Keyboard permits, key consumption
/// and the application-wide document history remain with the caller.
pub(crate) fn mask_polygon_vertex_undo_key(
    tool: LocalAdjustMaskTool,
    point_count: usize,
) -> Option<EditHistoryKey> {
    (tool == LocalAdjustMaskTool::Polygon && point_count != 0)
        .then_some(EditHistoryKey::PolygonVertexUndo)
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
