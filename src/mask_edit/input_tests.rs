//! Expectations transcribed from the released adjustment branches at 930b6f90f,
//! before extracting input decisions. These do not use the animation dispatcher.

use super::*;
use LocalAdjustMaskTool as T;
use MaskPressAction as A;
use MaskPressProbe as P;

const TOOLS: [T; 12] = [
    T::Select,
    T::Brush,
    T::Bucket,
    T::EdgeBrush,
    T::GapFillBrush,
    T::Lasso,
    T::Polygon,
    T::Line,
    T::VertLine,
    T::HorizLine,
    T::Rect,
    T::Ellipse,
];

fn resolved(tool: T, has_target: bool) -> MaskPressInput {
    let mut input = MaskPressInput::new(tool, has_target);
    input.mask_gradient = Some(false);
    input.effect_range_creation = Some(false);
    input.tilt_shift_handle = Some(false);
    input.effect_gradient_handle = Some(false);
    input.effect_center = Some(false);
    input.shape = Some(MaskShapeHit::Miss);
    input.source = Some(MaskSourcePress::None);
    input
}

#[test]
fn press_app_picks_precede_all_mask_and_effect_handles_in_released_order() {
    // pointer: repair -> selective hue -> RGB -> mask gradient (not shape).
    for tool in TOOLS {
        for has_target in [false, true] {
            for bits in 0..8 {
                let mut input = resolved(tool, has_target);
                input.repair_pick = bits & 4 != 0;
                input.selective_color_pick = bits & 2 != 0;
                input.rgb_pick = bits & 1 != 0;
                input.mask_gradient = Some(true);
                input.effect_handles = true;
                input.effect_range_creation = Some(true);
                input.shape = Some(MaskShapeHit::Handle);
                let expected = match bits {
                    4..=7 => A::RepairPick,
                    2..=3 => A::SelectiveColorPick,
                    1 => A::RgbPick,
                    _ => A::MaskGradient,
                };
                assert_eq!(
                    mask_press_action(&input),
                    expected,
                    "{tool:?} target={has_target} picks={bits}"
                );
            }
        }
    }
}

#[test]
fn press_requests_only_the_next_hit_test_and_stops_at_the_first_hit() {
    // Original pointer order, including the effect range-creation check.
    let rows = [
        (P::MaskGradient, A::MaskGradient),
        (P::EffectRangeCreation, A::EffectRangeCreation),
        (P::TiltShiftHandle, A::TiltShiftHandle),
        (P::EffectGradientHandle, A::EffectGradientHandle),
        (P::EffectCenter, A::EffectCenter),
    ];
    for tool in TOOLS {
        let mut input = MaskPressInput::new(tool, true);
        input.effect_handles = true;
        for (probe, hit_action) in rows {
            assert_eq!(mask_press_action(&input), A::Probe(probe), "{tool:?}");
            let field = match probe {
                P::MaskGradient => &mut input.mask_gradient,
                P::EffectRangeCreation => &mut input.effect_range_creation,
                P::TiltShiftHandle => &mut input.tilt_shift_handle,
                P::EffectGradientHandle => &mut input.effect_gradient_handle,
                P::EffectCenter => &mut input.effect_center,
                _ => unreachable!(),
            };
            *field = Some(true);
            assert_eq!(mask_press_action(&input), hit_action, "{tool:?}");
            match probe {
                P::MaskGradient => input.mask_gradient = Some(false),
                P::EffectRangeCreation => input.effect_range_creation = Some(false),
                P::TiltShiftHandle => input.tilt_shift_handle = Some(false),
                P::EffectGradientHandle => input.effect_gradient_handle = Some(false),
                P::EffectCenter => input.effect_center = Some(false),
                _ => unreachable!(),
            }
        }
        assert_eq!(
            mask_press_action(&input),
            if tool == T::Bucket {
                A::Bucket
            } else {
                A::Probe(P::Shape)
            }
        );
        input.has_target = false;
        assert_eq!(mask_press_action(&input), A::Probe(P::Source));
    }
}

#[test]
fn hidden_effect_handles_are_not_probed_and_bucket_precedes_vector_hit_testing() {
    for tool in TOOLS {
        let mut input = MaskPressInput::new(tool, true);
        input.mask_gradient = Some(false);
        // Effect probes remain unknown. Hidden handles must not request them.
        assert_eq!(
            mask_press_action(&input),
            if tool == T::Bucket {
                A::Bucket
            } else {
                A::Probe(P::Shape)
            }
        );
        input.shape = Some(MaskShapeHit::Handle);
        assert_eq!(
            mask_press_action(&input),
            if tool == T::Bucket {
                A::Bucket
            } else {
                A::DragShape
            }
        );
        input.effect_handles = true;
        assert_eq!(mask_press_action(&input), A::Probe(P::EffectRangeCreation));
    }
}

#[test]
fn vector_handles_bodies_misses_and_tool_starts_match_released_table() {
    // Bucket returns before shape hit; any other tool can drag a handle.
    // Only Select drags bodies or deselects on a miss.
    let rows = [
        (T::Select, MaskToolStart::None),
        (T::Bucket, MaskToolStart::None),
        (T::Brush, MaskToolStart::Brush),
        (T::EdgeBrush, MaskToolStart::Brush),
        (T::GapFillBrush, MaskToolStart::Brush),
        (T::Lasso, MaskToolStart::Lasso),
        (T::Polygon, MaskToolStart::Polygon),
        (T::Line, MaskToolStart::Shape),
        (T::VertLine, MaskToolStart::Shape),
        (T::HorizLine, MaskToolStart::Shape),
        (T::Rect, MaskToolStart::Shape),
        (T::Ellipse, MaskToolStart::Shape),
    ];
    for (tool, start) in rows {
        assert_eq!(mask_tool_start(tool), start);
        for hit in [MaskShapeHit::Miss, MaskShapeHit::Body, MaskShapeHit::Handle] {
            let mut input = resolved(tool, true);
            input.shape = Some(hit);
            let expected = match (tool, hit) {
                (T::Bucket, _) => A::Bucket,
                (_, MaskShapeHit::Handle) | (T::Select, MaskShapeHit::Body) => A::DragShape,
                (T::Select, MaskShapeHit::Miss) => A::DeselectShape,
                _ => A::Tool(start),
            };
            assert_eq!(mask_press_action(&input), expected, "{tool:?} {hit:?}");
        }
    }
}

#[test]
fn no_edit_target_uses_color_region_or_gradient_creation_independently_of_tool() {
    use local_adjust_core::{LinearGradientMask, LocalMask, RadialGradientMask};
    let rows = [
        (LocalMask::Full, MaskSourcePress::None, false),
        (
            LocalMask::ColorRange(Default::default()),
            MaskSourcePress::ColorPick,
            false,
        ),
        (
            LocalMask::Segmentation(local_adjust_core::RegionMask::empty(1, 1)),
            MaskSourcePress::Region,
            false,
        ),
        (
            LocalMask::LinearGradient(Default::default()),
            MaskSourcePress::LinearCreation,
            true,
        ),
        (
            LocalMask::RadialGradient(Default::default()),
            MaskSourcePress::RadialCreation,
            true,
        ),
        (
            LocalMask::LinearGradient(LinearGradientMask {
                initialized: true,
                ..Default::default()
            }),
            MaskSourcePress::None,
            false,
        ),
        (
            LocalMask::RadialGradient(RadialGradientMask {
                initialized: true,
                ..Default::default()
            }),
            MaskSourcePress::None,
            false,
        ),
    ];
    for (mask, expected, creation_pending) in rows {
        assert_eq!(mask_source_press(&mask), expected);
        assert_eq!(mask_gradient_creation_pending(&mask), creation_pending);
        for tool in TOOLS {
            let mut input = resolved(tool, false);
            input.source = Some(mask_source_press(&mask));
            // No shape probe is allowed without a target, even for Select.
            input.shape = None;
            assert_eq!(
                mask_press_action(&input),
                A::Source(expected),
                "{tool:?} {mask:?}"
            );
        }
    }
}

#[test]
fn target_and_tool_switch_cleanup_preserves_their_different_released_semantics() {
    use LocalAdjustMaskEditTarget as Target;
    for previous in [
        Target::None,
        Target::Base,
        Target::OverrideAdd,
        Target::OverrideSubtract,
    ] {
        for next in [
            Target::None,
            Target::Base,
            Target::OverrideAdd,
            Target::OverrideSubtract,
        ] {
            assert_eq!(
                mask_target_switch_cleanup(previous, next),
                MaskSwitchCleanup {
                    commit: previous != next,
                    clear_selection: previous != next,
                    clear_points_and_shape_endpoints: false,
                }
            );
        }
    }
    for previous in TOOLS {
        for next in TOOLS {
            assert_eq!(
                mask_tool_switch_cleanup(previous, next),
                MaskSwitchCleanup {
                    commit: previous != next,
                    clear_selection: false,
                    clear_points_and_shape_endpoints: previous != next,
                }
            );
        }
    }
}

#[test]
fn space_pan_capture_and_outside_handle_press_match_released_gates() {
    for bits in 0..32 {
        assert_eq!(
            mask_space_pan_allowed(
                bits & 1 != 0,
                bits & 2 != 0,
                bits & 4 != 0,
                bits & 8 != 0,
                bits & 16 != 0
            ),
            bits == 0
        );
    }
    for (brush, gradient, expected) in [
        (false, false, MaskPointerCapture::None),
        (false, true, MaskPointerCapture::Gradient),
        (true, false, MaskPointerCapture::Brush),
        (true, true, MaskPointerCapture::Brush),
    ] {
        assert_eq!(mask_pointer_capture(brush, gradient), expected);
    }
    for bits in 0..16 {
        assert_eq!(
            mask_outside_effect_handle_press(
                bits & 1 != 0,
                bits & 2 != 0,
                bits & 4 != 0,
                bits & 8 != 0
            ),
            bits == 1
        );
    }
}

#[test]
fn continuation_and_release_preserve_vector_lasso_and_shape_priority() {
    for tool in TOOLS {
        for bits in 0..64 {
            let has_target = bits & 1 != 0;
            let vector = bits & 2 != 0;
            let down = bits & 4 != 0;
            let pressed = bits & 8 != 0;
            let points = bits & 16 != 0;
            let start = bits & 32 != 0;
            let shape_tool = matches!(
                tool,
                T::Line | T::VertLine | T::HorizLine | T::Rect | T::Ellipse
            );
            let expected = if vector && down {
                MaskContinuation::ShapeDrag
            } else if has_target && down && !pressed && tool == T::Lasso && points {
                MaskContinuation::Lasso
            } else if has_target && down && !pressed && shape_tool && start {
                MaskContinuation::ShapeCreation
            } else {
                MaskContinuation::None
            };
            assert_eq!(
                mask_continuation(tool, has_target, vector, down, pressed, points, start),
                expected,
                "{tool:?} bits={bits}"
            );
            let finish = if vector {
                MaskGestureFinish::ShapeDrag
            } else if has_target && tool == T::Lasso {
                MaskGestureFinish::TakeLasso
            } else if has_target && shape_tool {
                MaskGestureFinish::TakeShapeEndpoints
            } else {
                MaskGestureFinish::PersistBrushAndGradient
            };
            assert_eq!(mask_gesture_finish(tool, vector, has_target), finish);
        }
    }
}

#[test]
fn polygon_close_fill_and_ctrl_edge_brush_follow_released_conditions() {
    for tool in TOOLS {
        for count in 0..5 {
            assert_eq!(
                mask_polygon_confirm_allowed(tool, count),
                tool == T::Polygon && count >= 3
            );
        }
        for pressed in [false, true] {
            assert_eq!(
                mask_polygon_secondary_press(tool, pressed),
                tool == T::Polygon && pressed
            );
            assert_eq!(
                mask_brush_tool(tool, pressed),
                if tool == T::EdgeBrush && pressed {
                    T::Brush
                } else {
                    tool
                }
            );
        }
    }
    for (count, expected) in [(0, false), (1, false), (2, false), (3, true), (4, true)] {
        assert_eq!(mask_polygon_can_fill(count), expected);
    }
}

#[test]
fn polygon_vertex_undo_is_owned_only_with_pending_polygon_points() {
    for tool in TOOLS {
        for count in 0..4 {
            match mask_polygon_vertex_undo_key(tool, count) {
                Some(EditHistoryKey::PolygonVertexUndo) => assert!(tool == T::Polygon && count > 0),
                None => assert!(tool != T::Polygon || count == 0),
                other => panic!("unexpected vertex history probe: {other:?}"),
            }
        }
    }
}

#[test]
fn interrupted_gestures_keep_applied_edits_without_filling_outlines() {
    for tool in TOOLS {
        for vector in [false, true] {
            for target in [false, true] {
                assert_eq!(
                    mask_gesture_end(tool, vector, target, MaskGestureEnd::Released),
                    mask_gesture_finish(tool, vector, target)
                );
                assert_eq!(
                    mask_gesture_end(tool, vector, target, MaskGestureEnd::Interrupted),
                    if vector {
                        MaskGestureFinish::ShapeDrag
                    } else {
                        MaskGestureFinish::PersistBrushAndGradient
                    }
                );
            }
        }
    }
}

#[test]
fn interruption_and_fold_clear_unfinished_geometry_after_committing() {
    for clear_selection in [false, true] {
        assert_eq!(
            mask_interruption_cleanup(clear_selection),
            MaskSwitchCleanup {
                commit: true,
                clear_selection,
                clear_points_and_shape_endpoints: true,
            }
        );
    }
}
