use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use egui_kittest::kittest::NodeT;
use std::path::PathBuf;

// Panel-only fixtures have no Editing/GPU payloads. Product panels supply the
// transition callback that owns those payloads; event tests use that same path.
pub(super) fn panel_target(state: &mut LoopAnimUiState, layer: Option<u32>, mode: CanvasMode) {
    state.canvas_mode = if state.selected_layer != layer {
        CanvasMode::Effect
    } else {
        mode
    };
    state.selected_layer = layer;
}

pub(super) fn state() -> LoopAnimUiState {
    LoopAnimUiState {
        selected_layer: Some(1),
        camera_settings_open: false,
        pending_settings_scroll: None,
        playback: Playback::Paused(0.0),
        aspect: AspectRatio::Source,
        canvas_mode: CanvasMode::Effect,
        zoom: 1.0,
        pan: egui::Vec2::ZERO,
        path: Vec::new(),
        line_input: None,
        ripple_drag: None,
        short_space: None,
        mask: MaskUi::default(),
        view_drag: None,
    }
}

pub(super) fn modal_text_shapes(ctx: &egui::Context) -> Vec<egui::epaint::TextShape> {
    fn collect(shape: &egui::Shape, out: &mut Vec<egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.clone()),
            egui::Shape::Vec(children) => {
                for child in children {
                    collect(child, out);
                }
            }
            _ => {}
        }
    }
    ctx.graphics(|graphics| {
        let mut out = Vec::new();
        if let Some(list) = graphics.get(modal_layer()) {
            for clipped in list.all_entries() {
                collect(&clipped.shape, &mut out);
            }
        }
        out
    })
}

#[test]
fn line_overlay_styles_distinguish_draft_committed_and_last_point() {
    for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
        for preset in crate::app::LocalAdjustMaskColorPreset::ALL {
            let draft = line_overlay_style(&visuals, preset.colors(), true);
            let committed = line_overlay_style(&visuals, preset.colors(), false);
            assert!(draft.stroke.width > committed.stroke.width);
            assert_ne!(draft.stroke.color, committed.stroke.color);
            assert_eq!(draft.stroke.color.a(), 255);
            assert!(committed.stroke.color.a() < draft.stroke.color.a());
            assert!(draft.last_radius > draft.point_radius);
            assert!(draft.point_radius > committed.point_radius);
            for style in [&draft, &committed] {
                assert!(style.halos[0].width > style.halos[1].width);
                assert!(style.halos[1].width > style.stroke.width);
                assert_ne!(style.halos[0].color, style.halos[1].color);
            }
        }
    }
}

#[test]
fn line_controls_precede_effect_parameters_and_show_draft_guidance() {
    use egui_kittest::kittest::Queryable;
    for kind in [EffectKind::Flow, EffectKind::Sway] {
        let mut parameter_top: Option<f32> = None;
        for points in [0, 1, 3] {
            let mut doc = document();
            doc.layers.truncate(1);
            doc.layers[0].effect = kind.effect();
            doc.layers[0].name = kind.label().into();
            let mut state = state();
            state.path = vec![[0.2, 0.3], [0.4, 0.5], [0.7, 0.6]][..points].to_vec();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(326., 2200.))
                .build_ui_state(
                    |ui, (doc, state)| {
                        panel_body(ui, doc, state, None);
                    },
                    (doc, state),
                );
            h.run();
            let top = |label: &str| h.get_by_label(label).rect().top();
            let place = top("画面で線を置く");
            let count = top(&format!("入力中の点: {points}"));
            let confirm = top("線を確定");
            let clear = top("線を消す");
            assert!(place < count && count < confirm && confirm < clear);
            let first = h
                .get_all_by_label(if kind == EffectKind::Flow {
                    "1 周期で流れる距離"
                } else {
                    "強さ"
                })
                .map(|n| n.rect().top())
                .fold(f32::INFINITY, f32::min);
            assert!(first.is_finite());
            if let Some(previous) = parameter_top {
                assert!((first - previous).abs() < 0.01);
            }
            parameter_top = Some(first);
            for label in [
                "1 ループの回数",
                if kind == EffectKind::Flow {
                    "1 周期で流れる距離"
                } else {
                    "強さ"
                },
            ] {
                let nodes = h.get_all_by_label(label).collect::<Vec<_>>();
                assert!(
                    !nodes.is_empty(),
                    "effect parameter {label} must be present"
                );
                for node in nodes {
                    assert!(
                        clear < node.rect().top(),
                        "line controls must precede {label}"
                    );
                }
            }
            let (hint, fill) = line_draft_presentation(&h.ctx.global_style().visuals, points);
            assert_eq!(fill.is_some(), points >= limits::MIN_PATH_POINTS);
            if let Some(fill) = fill {
                assert_eq!(fill, h.ctx.global_style().visuals.selection.bg_fill);
            }
            assert_eq!(
                h.get_by_label("線を確定").accesskit_node().is_disabled(),
                points < limits::MIN_PATH_POINTS
            );
            h.get_by_label(hint);
            for absent in [
                "確定済みの線だけを反映します",
                "もう1点置くと確定できます",
                "確定でプレビューに反映します",
            ] {
                if absent != hint {
                    assert!(h.query_by_label(absent).is_none());
                }
            }
            assert_eq!(
                h.get_by_label("入力中の線をやめる")
                    .accesskit_node()
                    .is_disabled(),
                points == 0
            );
            assert!(h.get_by_label("線を消す").accesskit_node().is_disabled());
            let cancel = top("入力中の線をやめる");
            assert!(confirm < cancel && cancel < clear);
        }
    }
}

#[test]
fn canvas_mode_buttons_sections_accessibility_and_tool_selection() {
    use egui_kittest::kittest::Queryable;
    for kind in EffectKind::ALL {
        let mut doc = document();
        doc.layers.truncate(1);
        doc.layers[0].effect = kind.effect();
        doc.layers[0].mask.source = local_adjust_core::LocalMask::RasterVector(
            local_adjust_core::RasterVectorMask::empty(64, 64),
        );
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(400., 2200.))
            .build_ui_state(
                |ui, (doc, state)| {
                    panel_body(ui, doc, state, None);
                },
                (doc, state()),
            );
        h.run();
        let point = matches!(
            kind,
            EffectKind::Flow | EffectKind::Sway | EffectKind::Ripple
        );
        let effect_label = if kind == EffectKind::Ripple {
            "画面で中心を置く"
        } else {
            "画面で線を置く"
        };
        assert_eq!(h.query_by_label(effect_label).is_some(), point);
        assert_eq!(h.query_by_label("画面で範囲を描く").is_some(), point);
        if !point {
            continue;
        }
        assert!(
            h.get_by_label(effect_label).rect().bottom()
                < h.get_by_label("動かす範囲").rect().top()
        );
        assert!(
            h.get_by_label("画面で範囲を描く").rect().top()
                >= h.get_by_label("動かす範囲").rect().bottom()
        );
        for (mode, label) in [
            (CanvasMode::Range, "画面で範囲を描く"),
            (CanvasMode::Effect, effect_label),
        ] {
            h.get_by_label(label).click();
            h.run();
            assert_eq!(h.state().1.canvas_mode, mode);
            for (button, selected) in [
                (effect_label, mode == CanvasMode::Effect),
                ("画面で範囲を描く", mode == CanvasMode::Range),
            ] {
                let node = h.get_by_label(button);
                assert_eq!(node.accesskit_node().role(), egui::accesskit::Role::Button);
                assert_eq!(
                    node.accesskit_node().toggled(),
                    Some(if selected {
                        egui::accesskit::Toggled::True
                    } else {
                        egui::accesskit::Toggled::False
                    })
                );
            }
        }
        h.get_by_label("筆").click();
        h.run();
        assert_eq!(h.state().1.canvas_mode, CanvasMode::Range);
        assert_eq!(
            h.get_by_label("画面で範囲を描く")
                .accesskit_node()
                .toggled(),
            Some(egui::accesskit::Toggled::True)
        );
        let freeze = h.state().0.layers[0].mask.clone();
        h.state_mut().0.freeze = Some(freeze);
        h.state_mut().1.selected_layer = None;
        h.run();
        for label in ["画面で線を置く", "画面で中心を置く", "画面で範囲を描く"]
        {
            assert!(h.query_by_label(label).is_none());
        }
    }
}

#[test]
fn two_view_effect_guidance_keeps_space_in_both_modes() {
    use egui_kittest::kittest::Queryable;
    let path_hint = "編集の画面でクリックして点、ドラッグして両端を置き、ダブルクリックか「線を確定」で決めます。";
    let ripple_hint = "編集の画面でクリックして中心を置き、中心をドラッグして動かします。";
    for kind in EffectKind::ALL {
        for mode in [CanvasMode::Effect, CanvasMode::Range] {
            let mut doc = document();
            doc.layers.truncate(1);
            doc.layers[0].effect = kind.effect();
            let mut state = state();
            state.canvas_mode = mode;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(400., 2200.))
                .build_ui_state(
                    |ui, (doc, state)| {
                        panel_body(ui, doc, state, None);
                    },
                    (doc, state),
                );
            h.run();
            let path = matches!(kind, EffectKind::Flow | EffectKind::Sway);
            let ripple = kind == EffectKind::Ripple;
            assert_eq!(
                h.query_by_label(path_hint).is_some(),
                path,
                "{kind:?} {mode:?}"
            );
            assert_eq!(
                h.query_by_label(ripple_hint).is_some(),
                ripple,
                "{kind:?} {mode:?}"
            );
            if path || ripple {
                let hint = h
                    .get_by_label(if path { path_hint } else { ripple_hint })
                    .rect();
                let button = h
                    .get_by_label(if path {
                        "画面で線を置く"
                    } else {
                        "画面で中心を置く"
                    })
                    .rect();
                assert!(hint.top() >= button.bottom());
                assert!(hint.bottom() <= h.get_by_label("動かす範囲").rect().top());
            }
        }
    }
}

#[test]
fn loop_anim_panel_reserves_full_floating_scrollbar_and_inner_margin() {
    let ctx = egui::Context::default();
    ctx.run_ui(Default::default(), |ui| {
        let scroll = &mut ui.spacing_mut().scroll;
        scroll.floating_allocated_width = 0.;
        scroll.bar_width = 10.;
        scroll.bar_inner_margin = 4.;
        reserve_panel_scrollbar(ui);
        crate::test_ui::scroll_layout::ScrollGutter::assert_reserved_width(&ui.spacing().scroll);
    })
    .drop_without_applying_deltas();
}

#[test]
fn two_view_split_canvas_uses_output_aspect_and_fits_without_overlap() {
    let canvas = egui::Rect::from_min_size(egui::pos2(20., 30.), egui::vec2(800., 600.));
    for size in [[640, 480], [480, 640], [640, 640]] {
        for aspect in AspectRatio::ALL {
            let landscape = aspect.ratio(size) > 1.;
            let (edit, preview) = split_canvas(canvas, landscape);
            assert_eq!(edit.size(), preview.size());
            assert!(canvas.contains_rect(edit) && canvas.contains_rect(preview));
            assert!(!edit.intersects(preview));
            if landscape {
                assert_eq!(edit.left(), preview.left());
                assert_eq!(preview.top() - edit.bottom(), 8.);
            } else {
                assert_eq!(edit.top(), preview.top());
                assert_eq!(preview.left() - edit.right(), 8.);
            }
        }
    }
}

#[test]
fn two_view_input_owner_covers_all_effect_kinds_and_fixed_range() {
    let mut doc = document();
    doc.layers.truncate(1);
    let mut ui = state();
    for kind in EffectKind::ALL {
        doc.layers[0].effect = kind.effect();
        ui.canvas_mode = CanvasMode::Effect;
        let expected = if matches!(
            kind,
            EffectKind::Flow | EffectKind::Sway | EffectKind::Ripple
        ) {
            InputOwner::Effect
        } else {
            InputOwner::Mask
        };
        assert_eq!(canvas_input_owner(&doc, &ui), expected, "{kind:?}");
        ui.canvas_mode = CanvasMode::Range;
        assert_eq!(canvas_input_owner(&doc, &ui), InputOwner::Mask);
    }
    ui.selected_layer = None;
    for freeze in [None, Some(initial_freeze(doc.work_size))] {
        doc.freeze = freeze;
        for mode in [CanvasMode::Effect, CanvasMode::Range] {
            ui.canvas_mode = mode;
            assert_eq!(canvas_input_owner(&doc, &ui), InputOwner::Mask);
        }
    }
}

pub(super) fn document() -> LoopAnimDoc {
    let mut doc = LoopAnimDoc::new(
        LoopAnimSource {
            source: CombineSourceRef::File {
                path: PathBuf::from("C:/test.png"),
            },
            composition_identity: None,
            annotation_space: None,
        },
        SourceBasis {
            composed_size: [2560, 1440],
            composed_hash: 0,
        },
        [2560, 1440],
        [0; 3],
    );
    for id in 1..=8 {
        doc.layers.push(LoopAnimLayer {
            id,
            name: "流れ".into(),
            enabled: true,
            effect: EffectKind::Flow.effect(),
            mask: AnimMask::default(),
        });
    }
    doc
}

fn pointer_input(position: egui::Pos2) -> CanvasInput {
    CanvasInput {
        pointer: Some(position),
        click_options: egui::InputOptions::default(),
        focused: true,
        ..Default::default()
    }
}

fn ripple_document() -> LoopAnimDoc {
    let mut doc = document();
    doc.layers.truncate(1);
    doc.layers[0].effect = EffectKind::Ripple.effect();
    doc
}

fn ripple_centers(doc: &LoopAnimDoc) -> &[[f32; 2]] {
    let LoopAnimEffect::Ripple(params) = &doc.layers[0].effect else {
        panic!("ripple fixture")
    };
    &params.centers
}

#[test]
fn ripple_handler_moves_the_default_center_in_work_coordinates_without_adding() {
    for zoom in [1.0, 3.0] {
        let mut doc = ripple_document();
        let mut state = state();
        let transform = CanvasTransform::fit(
            egui::Rect::from_min_size(egui::pos2(30.0, 50.0), egui::vec2(700.0, 500.0)),
            doc.work_size,
            zoom,
            egui::vec2(37.0, -19.0),
        );
        let grab_offset = egui::vec2(RIPPLE_HANDLE_RADIUS * 0.5, 0.0);
        let press = transform.point([0.5, 0.5]) + grab_offset;
        assert!(!handle_canvas_input(
            &mut doc,
            &mut state,
            &transform,
            CanvasInput {
                pressed_at: Some(press),
                held: true,
                ..pointer_input(press)
            }
        ));
        assert!(state.ripple_drag.is_some());
        assert_eq!(ripple_centers(&doc), [[0.5, 0.5]]);
        let target = [0.2, 0.7];
        let position = transform.point(target) + grab_offset;
        assert!(handle_canvas_input(
            &mut doc,
            &mut state,
            &transform,
            CanvasInput {
                held: true,
                ..pointer_input(position)
            }
        ));
        assert!(
            !handle_canvas_input(
                &mut doc,
                &mut state,
                &transform,
                CanvasInput {
                    pressed_at: Some(press),
                    held: true,
                    ..pointer_input(position)
                }
            ),
            "replaying a pass must retain the original grab without moving twice"
        );
        assert!(state.ripple_drag.is_some());
        handle_canvas_input(
            &mut doc,
            &mut state,
            &transform,
            CanvasInput {
                released: true,
                clicked: true,
                ..pointer_input(position)
            },
        );
        assert!(state.ripple_drag.is_none());
        assert_eq!(ripple_centers(&doc).len(), 1);
        for axis in 0..2 {
            assert!((ripple_centers(&doc)[0][axis] - target[axis]).abs() < 0.00001);
        }
        let position = transform.point(ripple_centers(&doc)[0]);
        assert!(!handle_canvas_input(
            &mut doc,
            &mut state,
            &transform,
            CanvasInput {
                pressed_at: Some(position),
                released: true,
                clicked: true,
                ..pointer_input(position)
            }
        ));
        assert_eq!(
            ripple_centers(&doc).len(),
            1,
            "clicking a handle must not add a center"
        );
    }
}

#[test]
fn ripple_handler_limits_addition_keeps_handles_movable_and_deletes_to_one() {
    let mut doc = ripple_document();
    let mut state = state();
    let transform = CanvasTransform::fit(
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0)),
        doc.work_size,
        1.0,
        egui::Vec2::ZERO,
    );
    for point in [[0.1, 0.1], [0.8, 0.2], [0.8, 0.8]] {
        let position = transform.point(point);
        assert!(handle_canvas_input(
            &mut doc,
            &mut state,
            &transform,
            CanvasInput {
                pressed_at: Some(position),
                released: true,
                clicked: true,
                ..pointer_input(position)
            }
        ));
    }
    assert_eq!(ripple_centers(&doc).len(), limits::MAX_CENTERS);
    let extra = transform.point([0.2, 0.8]);
    assert!(!handle_canvas_input(
        &mut doc,
        &mut state,
        &transform,
        CanvasInput {
            clicked: true,
            ..pointer_input(extra)
        }
    ));
    let press = transform.point([0.5, 0.5]);
    handle_canvas_input(
        &mut doc,
        &mut state,
        &transform,
        CanvasInput {
            pressed_at: Some(press),
            held: true,
            ..pointer_input(press)
        },
    );
    let outside = transform.point([-0.5, 2.0]);
    assert!(handle_canvas_input(
        &mut doc,
        &mut state,
        &transform,
        CanvasInput {
            held: true,
            ..pointer_input(outside)
        }
    ));
    handle_canvas_input(
        &mut doc,
        &mut state,
        &transform,
        CanvasInput {
            released: true,
            ..pointer_input(outside)
        },
    );
    assert_eq!(ripple_centers(&doc)[0], [0.0, 1.0]);
    let LoopAnimEffect::Ripple(params) = &mut doc.layers[0].effect else {
        unreachable!()
    };
    for remaining in [3, 2, 1] {
        assert!(remove_last_ripple_center(params));
        assert_eq!(params.centers.len(), remaining);
    }
    assert!(!remove_last_ripple_center(params));
    assert_eq!(
        params.centers,
        [[0.0, 1.0]],
        "a single off-center ripple remains possible"
    );
}

#[test]
fn ripple_handler_cancels_capture_on_selection_and_focus_changes() {
    for cancel in 0..2 {
        let mut doc = ripple_document();
        let mut state = state();
        let transform = CanvasTransform::fit(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0)),
            doc.work_size,
            1.0,
            egui::Vec2::ZERO,
        );
        let press = transform.point([0.5, 0.5]);
        handle_canvas_input(
            &mut doc,
            &mut state,
            &transform,
            CanvasInput {
                pressed_at: Some(press),
                held: true,
                ..pointer_input(press)
            },
        );
        assert!(state.ripple_drag.is_some());
        let mut input = CanvasInput {
            held: true,
            ..pointer_input(transform.point([0.7, 0.7]))
        };
        match cancel {
            0 => state.selected_layer = None,
            _ => input.focused = false,
        }
        assert!(!handle_canvas_input(
            &mut doc, &mut state, &transform, input
        ));
        assert!(state.ripple_drag.is_none());
        assert_eq!(ripple_centers(&doc), [[0.5, 0.5]]);
    }
}

#[test]
fn flow_and_sway_handlers_start_without_fixed_default_lines() {
    for kind in [EffectKind::Flow, EffectKind::Sway] {
        let mut doc = document();
        doc.layers.truncate(1);
        doc.layers[0].effect = kind.effect();
        let paths = |doc: &LoopAnimDoc| match &doc.layers[0].effect {
            LoopAnimEffect::Flow(params) => params.paths.clone(),
            LoopAnimEffect::Sway(params) => params.roots.clone(),
            _ => unreachable!(),
        };
        assert!(paths(&doc).is_empty());
        let mut state = state();
        let transform = CanvasTransform::fit(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0)),
            doc.work_size,
            1.0,
            egui::Vec2::ZERO,
        );
        // The second nearby line release confirms, independently of egui counts.
        for (index, point) in [[0.2, 0.3], [0.8, 0.7], [0.8, 0.7]].into_iter().enumerate() {
            let changed = handle_canvas_input(
                &mut doc,
                &mut state,
                &transform,
                CanvasInput {
                    clicked: true,
                    released: true,
                    time: index as f64 * 0.1,
                    ..pointer_input(transform.point(point))
                },
            );
            assert_eq!(changed, index == 2);
        }
        let result = paths(&doc);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].len(), 2);
        for (point, expected) in result[0].iter().zip([[0.2, 0.3], [0.8, 0.7]]) {
            for axis in 0..2 {
                assert!((point[axis] - expected[axis]).abs() < 1.0e-6);
            }
        }
        assert!(state.path.is_empty());
    }
}

#[test]
fn flow_and_sway_handlers_discard_single_point_and_zero_length_paths() {
    for kind in [EffectKind::Flow, EffectKind::Sway] {
        let mut doc = document();
        doc.layers.truncate(1);
        doc.layers[0].effect = kind.effect();
        let mut state = state();
        let transform = CanvasTransform::fit(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0)),
            doc.work_size,
            1.0,
            egui::Vec2::ZERO,
        );
        let position = transform.point([0.3, 0.4]);
        for _ in 0..limits::MAX_FLOW_PATHS + limits::MAX_ROOT_PATHS {
            for time in [0., 0.1] {
                assert!(!handle_canvas_input(
                    &mut doc,
                    &mut state,
                    &transform,
                    CanvasInput {
                        clicked: true,
                        released: true,
                        time,
                        ..pointer_input(position)
                    }
                ));
            }
            assert!(
                state.path.is_empty(),
                "invalid double-click must discard the draft"
            );
        }
        state.path = vec![[0.3, 0.4]; 3];
        assert!(!finish_path(&mut state, &mut doc));
        assert!(
            state.path.is_empty(),
            "explicit confirmation also rejects a zero-length path"
        );
        let paths = match &doc.layers[0].effect {
            LoopAnimEffect::Flow(params) => &params.paths,
            LoopAnimEffect::Sway(params) => &params.roots,
            _ => unreachable!(),
        };
        assert!(paths.is_empty(), "invalid paths must not consume a slot");
    }
}

#[test]
fn camera_pose_edits_and_aspect_changes_keep_frames_inside_without_inverse_zoom() {
    let below_one = f32::from_bits(1.0_f32.to_bits() - 1);
    let above_one = f32::from_bits(1.0_f32.to_bits() + 1);
    for size in [[2560, 1440], [1, 2560], [2560, 1]] {
        for aspect in AspectRatio::ALL {
            for target in AspectRatio::ALL {
                for zoom in [below_one, 1., above_one, limits::CAMERA_ZOOM.max] {
                    for center in [[0., 1.], [0.5, 0.5], [1., 0.]] {
                        let pose = CameraPose::new(zoom, center).constrained(size, aspect);
                        let changed = pose.constrained(size, target);
                        assert_eq!(changed.zoom, pose.zoom);
                        let frame = camera_frame(size, target, changed);
                        for axis in 0..2 {
                            assert!(frame.min[axis].is_finite() && frame.max[axis].is_finite());
                            assert!(frame.min[axis] >= 0. && frame.max[axis] <= 1.);
                            assert!(frame.min[axis] <= frame.max[axis]);
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn app() -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    app.items = vec![
        GridItem::Image(PathBuf::from("C:/test.png")),
        GridItem::Image(PathBuf::from("C:/other.png")),
    ];
    app.visible_indices = vec![0, 1];
    app.items_generation = 1;
    app.move_grid_cursor(Some(0), crate::app::GridCursorIntent::Automatic);
    app
}

#[test]
fn loop_anim_admission_counts_every_selected_item_without_expanding_stacks() {
    let mut app = app();
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(0));
    app.checked.insert(1);
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(1));
    app.checked.insert(0);
    assert!(app.loop_anim_target(Some(0), false).is_err());
    app.checked.clear();
    assert!(app.loop_anim_target(Some(0), true).is_err());
    for item in [
        GridItem::Video(PathBuf::from("C:/test.mp4")),
        GridItem::Folder(PathBuf::from("C:/folder")),
        GridItem::Audio(PathBuf::from("C:/test.mp3")),
        GridItem::Stack {
            key: "test".into(),
            representative: PathBuf::from("C:/test.png"),
            count: 2,
        },
    ] {
        app.items[0] = item;
        assert!(app.loop_anim_target(Some(0), false).is_err());
    }
    app.items[0] = GridItem::PdfPage {
        pdf_path: PathBuf::from("C:/book.pdf"),
        page_num: 0,
        content_type: None,
    };
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(0));
    app.items[0] = GridItem::ZipImage {
        zip_path: PathBuf::from("C:/book.zip"),
        entry_name: "page.png".into(),
    };
    assert_eq!(app.loop_anim_target(Some(0), false), Ok(0));
    app.fs_cache.insert(
        0,
        crate::fs_animation::FsCacheEntry::Animated {
            frames: Vec::new(),
            frame_pixels: Vec::new(),
            current_frame: 0,
            playback: crate::fs_animation::AnimationPlayback::Paused,
            stream: None,
            source_dims: None,
            load_seq: 0,
        },
    );
    assert!(
        app.loop_anim_disabled_reason(Some(0), false)
            .unwrap()
            .contains("アニメーション")
    );
}

#[test]
fn loop_anim_modal_registers_both_admission_gates_and_remote_drops_session() {
    let mut app = app();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    app.loop_anim = Some(LoopAnimSession(Box::new(Session {
        phase: LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ui: state(),
        underlay: [0; 3],
        uploaded_frame: None,
        autosave: None,
        origin: LoopAnimOrigin::New,
        export_options: Default::default(),
    })));
    assert!(app.common_modal_dialog_open());
    assert_eq!(app.modal_dialog_block_reason(), Some("loop_anim"));
    assert!(app.document_open_modal_admission_blocked());
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "loop-anim-test".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    assert_eq!(acquired.status, mimageviewer_ipc::SessionStatus::Active);
    app.poll_remote_session(&ctx);
    assert!(app.loop_anim.is_none());
    // The animation owner is gone, while Remote intentionally retains the
    // global local-input gate for the lifetime of its control session.
    assert!(app.common_modal_dialog_open());
    assert_eq!(app.modal_dialog_block_reason(), Some("remote_session"));
    assert!(!app.document_open_modal_admission_blocked());
    assert!(app.remote_session_blocks_local_control());
    assert!(
        app.loop_anim_disabled_reason(Some(0), false)
            .unwrap()
            .contains("リモート接続中")
    );
    handle.local_disconnect();
    app.poll_remote_session(&ctx);
    assert_eq!(
        handle.snapshot().phase,
        crate::remote_ipc::session::RemoteControlPhase::Local
    );
    assert!(app.loop_anim.is_none());
    assert!(!app.common_modal_dialog_open());
    assert!(!app.document_open_modal_admission_blocked());
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn loop_anim_canvas_points_roundtrip_after_zoom_and_pan() {
    let rect = egui::Rect::from_min_size(egui::pos2(30.0, 50.0), egui::vec2(700.0, 500.0));
    let transform = CanvasTransform::fit(rect, [2560, 1440], 2.5, egui::vec2(37.0, -19.0));
    for p in [[0.0, 0.0], [1.0, 1.0], [0.37, 0.81]] {
        let result = transform.inverse(transform.point(p)).unwrap();
        assert!((result[0] - p[0]).abs() < 0.00001);
        assert!((result[1] - p[1]).abs() < 0.00001);
    }
    assert!(
        transform
            .inverse(transform.origin - egui::vec2(1.0, 1.0))
            .is_none()
    );
}

#[test]
fn loop_anim_fixed_header_footer_and_scroll_body_fit_small_screen() {
    for scale in [1.0, 2.0] {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollGutter, ScrollLayout};
        use std::sync::Mutex;
        let observed = Arc::new(Mutex::new(None));
        let result = observed.clone();
        let mut doc = document();
        let mut state = state();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0 / scale, 614.0 / scale))
            .with_pixels_per_point(scale)
            .build_ui(move |ui| {
                let screen = ui.ctx().content_rect();
                let row = ui
                    .spacing()
                    .interact_size
                    .y
                    .max(ui.text_style_height(&egui::TextStyle::Heading));
                let layout = ModalLayout::new(screen, row, ui.spacing().item_spacing.y);
                let header = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(layout.header), |ui| {
                        let close = modal_header(ui, true).unwrap();
                        assert!(
                            (close.rect.right() - layout.header.right()).abs()
                                <= 1.0 / ui.ctx().pixels_per_point()
                        );
                        assert!(layout.header.expand(1.0).contains_rect(close.rect));
                    })
                    .response
                    .rect;
                let status = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
                        editing_status(
                            ui,
                            true,
                            "マスクは変わりませんでした。長い通知の全文はホバーで表示します",
                        );
                    })
                    .response
                    .rect;
                assert!(layout.status.expand(1.0).contains_rect(status));
                let footer = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(layout.footer), |ui| {
                        footer(
                            ui,
                            &mut doc,
                            &mut state,
                            Instant::now(),
                            true,
                            &mut false,
                            true,
                            &mut false,
                        )
                    })
                    .response
                    .rect;
                let scroll = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
                        ui.allocate_ui_with_layout(
                            layout.body.size(),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                reserve_panel_scrollbar(ui);
                                let scroll = egui::ScrollArea::vertical()
                                    .id_salt("loop_anim_effects")
                                    .max_height(layout.body.height())
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        panel_body(ui, &mut doc, &mut state, None);
                                        ui.max_rect().union(ui.min_rect())
                                    });
                                scroll
                            },
                        )
                        .inner
                    })
                    .inner;
                *result.lock().unwrap() = Some((
                    header,
                    layout.status,
                    footer,
                    ScrollLayout::from_output(&scroll),
                    layout.body,
                    ScrollGutter::from_output(ui.ctx(), &scroll),
                ));
            });
        harness.run();
        let (header, status, footer, scroll, body, gutter) = observed.lock().unwrap().unwrap();
        gutter.assert_no_overlap(harness.ctx.pixels_per_point());
        let bounds = harness.ctx.content_rect().expand(1.0);
        assert!(bounds.contains_rect(header), "header clipped: {header:?}");
        assert!(bounds.contains_rect(footer), "footer clipped: {footer:?}");
        assert!(bounds.contains_rect(status));
        assert!(header.bottom() <= status.top());
        assert!(status.bottom() <= body.top());
        assert!(body.bottom() <= footer.top() + 1.0);
        scroll.assert_height(
            HeightExpectation::Scrolls,
            bounds,
            harness.ctx.pixels_per_point(),
        );
        harness.event(egui::Event::PointerMoved(scroll.inner.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -4000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(40);
        let (after_header, after_status, after_footer, after, _, gutter) =
            observed.lock().unwrap().unwrap();
        gutter.assert_no_overlap(harness.ctx.pixels_per_point());
        after.assert_scrolled_to_end(scroll, harness.ctx.pixels_per_point());
        assert_eq!(header, after_header);
        assert_eq!(status, after_status);
        assert_eq!(footer, after_footer);
    }
}

#[test]
fn loop_anim_focused_slider_rail_keeps_modal_escape_and_space() {
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    let now = Instant::now();
    let mut state = state();
    let mut value = 0.5_f32;
    let key = |key| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for step in 0..3 {
        let mut closed = false;
        let events = match step {
            1 => vec![
                key(egui::Key::Space),
                egui::Event::Key {
                    key: egui::Key::Space,
                    physical_key: Some(egui::Key::Space),
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            2 => vec![key(egui::Key::Escape)],
            _ => Vec::new(),
        };
        let _ = crate::test_ui::headless_paint_output(ctx.run_ui(
            egui::RawInput {
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let keys = modal_key_input(ui.ctx());
                let response = numeric_slider(ui, PanelSlider::new(&mut value, 0.0..=1.0));
                if step == 0 {
                    // Before any number edit, Slider's returned id is its rail.
                    response.request_focus();
                }
                assert!(crate::ime_focus::focused_text_input(ui.ctx()).is_none());
                closed = handle_modal_keys(ui.ctx(), &mut state, Some(3.0), now, keys);
            },
        ));
        assert_eq!(closed, step == 2);
        if step == 1 {
            assert!(matches!(state.playback, Playback::Playing { .. }));
        }
    }
}

#[test]
fn loop_anim_numeric_editing_owns_escape_and_space_until_editing_ends() {
    use crate::ui_helpers::panel_slider::{
        PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
    };
    use egui_kittest::kittest::Queryable;

    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    struct NumericState {
        doc: LoopAnimDoc,
        ui: LoopAnimUiState,
        records: Vec<PanelSliderRecord>,
        closed: bool,
        forwarded_spaces: usize,
    }
    for label in ["強さ", "1 ループの回数", "描き直しの枚数", "1 ループ (秒)"] {
        let mut doc = document();
        doc.layers.truncate(1);
        doc.layers[0].effect = if label == "描き直しの枚数" {
            EffectKind::LineBoil.effect()
        } else {
            EffectKind::Turbulence.effect()
        };
        let epoch = Instant::now();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .with_size(egui::vec2(1100.0, 650.0))
            .build_ui_state(
                move |ui, data: &mut NumericState| {
                    let now = epoch
                        + std::time::Duration::from_millis(ui.ctx().cumulative_frame_nr() * 10);
                    let pending_spaces = ui.ctx().input(|input| {
                        input
                            .events
                            .iter()
                            .filter(|event| {
                                matches!(
                                    event,
                                    egui::Event::Key {
                                        key: egui::Key::Space,
                                        ..
                                    }
                                )
                            })
                            .count()
                    });
                    let keys = modal_key_input(ui.ctx());
                    if matches!(keys, ModalKeyInput::WidgetOwned) && pending_spaces > 0 {
                        let remaining = ui.ctx().input(|input| {
                            input
                                .events
                                .iter()
                                .filter(|event| {
                                    matches!(
                                        event,
                                        egui::Event::Key {
                                            key: egui::Key::Space,
                                            ..
                                        }
                                    )
                                })
                                .count()
                        });
                        assert_eq!(
                            remaining, pending_spaces,
                            "numeric editing must receive Space"
                        );
                        data.forwarded_spaces += remaining;
                    }
                    begin_panel_slider_recording();
                    let layer = &mut data.doc.layers[0];
                    effect_controls(ui, &mut layer.effect, &mut layer.mask, data.doc.period_s);
                    footer(
                        ui,
                        &mut data.doc,
                        &mut data.ui,
                        now,
                        true,
                        &mut false,
                        true,
                        &mut false,
                    );
                    data.records = take_panel_slider_records();
                    data.closed |= handle_modal_keys(
                        ui.ctx(),
                        &mut data.ui,
                        Some(data.doc.period_s),
                        now,
                        keys,
                    );
                },
                NumericState {
                    doc,
                    ui: state(),
                    records: Vec::new(),
                    closed: false,
                    forwarded_spaces: 0,
                },
            );
        harness.run_steps(3);
        let record = harness
            .state()
            .records
            .iter()
            .find(|record| record.label == label)
            .unwrap()
            .clone();
        {
            let editors: Vec<_> = harness
                .get_all_by_role(egui::accesskit::Role::SpinButton)
                .filter(|node| {
                    record.rect.expand(1.0).contains(node.rect().center())
                        && node.rect().left() >= record.rail_rect.right() - 1.0
                        && node.rect().bottom() > record.rail_rect.top()
                        && node.rect().top() < record.rail_rect.bottom()
                })
                .collect();
            assert_eq!(editors.len(), 1, "one number field for {label}");
            editors[0].click();
        }
        harness.run_steps(2);
        assert!(
            crate::ime_focus::focused_text_input(&harness.ctx).is_some(),
            "{label}"
        );
        harness.event(egui::Event::Text("invalid".into()));
        harness.run_steps(1);
        harness.key_press(egui::Key::Space);
        harness.run_steps(2);
        assert!(harness.state().forwarded_spaces > 0, "{label}");
        assert!(
            matches!(harness.state().ui.playback, Playback::Paused(_)),
            "{label}"
        );
        assert!(harness.state().ui.short_space.is_none());
        assert!(!harness.state().closed);
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        assert!(
            !harness.state().closed,
            "Escape must only end {label} editing"
        );
        assert!(harness.ctx.memory(|memory| memory.focused()).is_none());
        let current = harness
            .state()
            .records
            .iter()
            .find(|current| current.id == record.id)
            .unwrap();
        assert_eq!(
            current.value, record.value,
            "invalid numeric draft must be cancelled"
        );
        // Once numeric editing has ended, the same handlers retain modal keys.
        harness.key_press(egui::Key::Space);
        harness.run_steps(2);
        assert!(
            matches!(harness.state().ui.playback, Playback::Playing { .. }),
            "{label}"
        );
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        assert!(
            harness.state().closed,
            "Escape closes outside {label} editing"
        );
    }
}

#[test]
fn loop_anim_fixed_space_consumes_both_edges_and_ignores_repeat() {
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let event = |pressed, repeat| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: Some(egui::Key::Space),
        pressed,
        repeat,
        modifiers: egui::Modifiers::NONE,
    };
    // egui computes repeat from keys_down, overwriting the incoming flag.
    // Establish a held Space before delivering its repeat and release.
    ctx.begin_pass(egui::RawInput {
        events: vec![event(true, false)],
        ..Default::default()
    });
    assert_eq!(space_edges(&ctx), (true, false));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    ctx.begin_pass(egui::RawInput {
        events: vec![event(true, true), event(false, false)],
        ..Default::default()
    });
    assert_eq!(space_edges(&ctx), (false, true));
    assert!(!ctx.input(|input| input.events.iter().any(|event| matches!(
        event,
        egui::Event::Key {
            key: egui::Key::Space,
            ..
        }
    ))));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
    ctx.begin_pass(egui::RawInput {
        events: vec![event(true, false), event(false, false)],
        ..Default::default()
    });
    assert_eq!(space_edges(&ctx), (true, true));
    let _ = crate::test_ui::headless_paint_output(ctx.end_pass());
}

#[test]
fn loop_anim_space_press_and_repeat_do_not_click_a_focused_control() {
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0));
    let mut clicked = false;
    let mut captured = (false, false);
    for step in 0..4 {
        let (pressed, repeat) = match step {
            2 => (true, true),
            3 => (false, false),
            _ => (true, false),
        };
        let events = if step == 0 {
            Vec::new()
        } else {
            vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: Some(egui::Key::Space),
                pressed,
                repeat,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        #[cfg(windows)]
        crate::key_input::set_test_routed_frame(if step == 0 {
            Vec::new()
        } else {
            vec![crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 0,
                source_viewport: egui::ViewportId::ROOT,
                virtual_key: 0x20,
                scan_code: 0,
                extended: false,
                pressed,
                repeat,
                ctrl: false,
                shift: false,
                alt: false,
            }]
        });
        let _ = crate::test_ui::headless_paint_output(ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                captured = space_edges(ui.ctx());
                let response = ui.button("再生");
                response.request_focus();
                clicked |= response.clicked();
            },
        ));
        assert!(
            !clicked,
            "Space must belong to the short-press owner, step {step}"
        );
        assert_eq!(
            captured,
            match step {
                1 => (true, false),
                3 => (false, true),
                _ => (false, false),
            }
        );
        #[cfg(windows)]
        assert!(!crate::key_input::pressed_key_down(
            egui::ViewportId::ROOT,
            |edge| edge.virtual_key == 0x20
        ));
    }
}

#[test]
fn canvas_mode_switch_preserves_range_control_positions() {
    use egui_kittest::kittest::Queryable;
    for kind in [EffectKind::Flow, EffectKind::Sway, EffectKind::Ripple] {
        let mut doc = document();
        doc.layers.truncate(1);
        doc.layers[0].effect = kind.effect();
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(400., 2200.))
            .build_ui_state(
                |ui, (doc, state)| {
                    panel_body(ui, doc, state, None);
                },
                (doc, state()),
            );
        h.run();
        let positions = [
            h.get_by_label("動かす範囲").rect(),
            h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "マスクの種類")
                .rect(),
        ];
        h.get_by_label("画面で範囲を描く").click();
        h.run();
        assert_eq!(h.state().1.canvas_mode, CanvasMode::Range);
        assert_eq!(
            positions,
            [
                h.get_by_label("動かす範囲").rect(),
                h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "マスクの種類")
                    .rect()
            ]
        );
        h.get_by_label(if kind == EffectKind::Ripple {
            "画面で中心を置く"
        } else {
            "画面で線を置く"
        })
        .click();
        h.run();
        assert_eq!(h.state().1.canvas_mode, CanvasMode::Effect);
        assert_eq!(
            positions,
            [
                h.get_by_label("動かす範囲").rect(),
                h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "マスクの種類")
                    .rect()
            ]
        );
    }
}

#[test]
fn confirmation_dialog_centers_message_buttons_ignores_backdrop_and_enter() {
    use egui_kittest::kittest::Queryable;
    let message = "作業中の構成を捨てて、新しく始めますか";
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093., 614.))
        .build_ui_state(
            |ui, choice| {
                if let Some(c) =
                    confirmation_dialog(ui.ctx(), message, "捨てて新しく始める", "やめる")
                {
                    *choice = Some(c);
                }
            },
            None::<bool>,
        );
    h.run_steps(4);
    let rect = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_confirmation_rect")))
        .unwrap();
    assert!(rect.center().distance(h.ctx.content_rect().center()) < 4.);
    for label in [message, "捨てて新しく始める", "やめる"] {
        assert!(rect.contains_rect(h.get_by_label(label).rect()));
    }
    assert!(h.get_by_label("やめる").rect().top() - h.get_by_label(message).rect().bottom() < 20.);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: egui::pos2(10., 10.),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(1);
    }
    for modifiers in [
        egui::Modifiers::NONE,
        egui::Modifiers::SHIFT,
        egui::Modifiers::CTRL,
    ] {
        let id = unsafe {
            egui::Id::from_high_entropy_bits(
                (u128::from(h.get_by_label("捨てて新しく始める").accesskit_node().id()) >> 64)
                    as u64,
            )
        };
        h.ctx.memory_mut(|m| m.request_focus(id));
        for repeat in [false, true] {
            h.event(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat,
                modifiers,
            });
            h.run();
            assert_eq!(*h.state(), None);
        }
    }
    h.get_by_label("捨てて新しく始める").click();
    h.run();
    assert_eq!(*h.state(), Some(true));
    h.get_by_label("やめる").click();
    h.run();
    assert_eq!(*h.state(), Some(false));
    *h.state_mut() = None;
    h.get_by_label("×").click();
    h.run();
    assert_eq!(*h.state(), Some(false));
}

#[test]
fn settings_scroll_is_owned_consumed_once_and_only_moves_when_hidden() {
    use egui_kittest::kittest::Queryable;
    struct Fixture {
        doc: LoopAnimDoc,
        state: LoopAnimUiState,
        requests: Vec<bool>,
        offset: f32,
    }
    let mut doc = document();
    doc.layers.truncate(2);
    doc.layers[0].name = "A".into();
    doc.layers[1].name = "B".into();
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(500., 900.))
        .build_ui_state(
            |ui, f: &mut Fixture| {
                let out = egui::ScrollArea::vertical().show(ui, |ui| {
                    stage_d::preset_menu(ui);
                    panel_body(ui, &mut f.doc, &mut f.state, None);
                });
                f.offset = out.state.clamped_offset().y;
                f.requests.extend(
                    ui.ctx()
                        .data(|d| {
                            d.get_temp::<Vec<bool>>(egui::Id::unique("loop_settings_scroll_trace"))
                        })
                        .unwrap_or_default(),
                );
            },
            Fixture {
                doc,
                state: state(),
                requests: Vec::new(),
                offset: 0.,
            },
        );
    h.run();
    h.state_mut().requests.clear();
    h.get_by_label("B").click();
    h.run();
    assert_eq!(h.state().requests, [false]);
    assert_eq!(h.state().offset, 0.);
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label("プリセット").rect())
    );
    h.state_mut().requests.clear();
    h.get_by_label("B").click();
    h.run();
    assert_eq!(h.state().requests, [false]);
    h.state_mut().requests.clear();
    h.get_by_label("カメラを追加").click();
    h.run();
    assert_eq!(h.state().requests.len(), 1);
    h.state_mut().requests.clear();
    h.get_by_label("カメラ").click();
    h.run();
    assert_eq!(h.state().requests.len(), 1);
    h.state_mut().requests.clear();
    h.get_by_label("カメラ").click();
    h.run();
    assert_eq!(h.state().requests.len(), 1);
    h.state_mut().requests.clear();
    h.run_steps(4);
    assert!(h.state().requests.is_empty());
    h.set_size(egui::vec2(500., 300.));
    h.run();
    h.state_mut().requests.clear();
    h.event(egui::Event::PointerMoved(egui::pos2(250., 140.)));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0., -300.),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    h.run_steps(12);
    assert!(h.state().offset > 0.);
    assert!(h.state().requests.is_empty());
    let f = h.state_mut();
    f.doc.layers.clear();
    f.doc.camera = None;
    f.state.selected_layer = None;
    f.state.pending_settings_scroll = None;
    h.set_size(egui::vec2(500., 900.));
    h.run();
    h.state_mut().requests.clear();
    h.get_by_label("動かさない範囲を追加").click();
    h.run();
    assert_eq!(h.state().requests.len(), 1);
    assert!(h.state().state.pending_settings_scroll.is_none());
    h.state_mut().requests.clear();
    h.run_steps(4);
    assert!(h.state().requests.is_empty());
    // A request with no corresponding heading is still taken.
    let f = h.state_mut();
    f.doc.freeze = None;
    f.state.pending_settings_scroll = Some(SettingsScrollTarget::Camera);
    h.run();
    assert!(h.state().state.pending_settings_scroll.is_none());
}

#[test]
fn camera_zoom_focus_round_trips_preserve_bits_and_report_no_change() {
    use egui_kittest::kittest::Queryable;
    for enter in [false, true] {
        for field in 0..3 {
            let original = CameraPose {
                zoom: 1. / 0.9,
                center: [0.456789, 0.47654321],
            };
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(400., 200.))
                .build_ui_state(
                    |ui, (pose, changed)| {
                        *changed |=
                            camera_frame_controls(ui, pose, [1200, 800], AspectRatio::Source);
                    },
                    (original, false),
                );
            h.run();
            h.get_all_by_role(egui::accesskit::Role::SpinButton)
                .nth(field)
                .unwrap()
                .click();
            h.run();
            if enter {
                h.key_press(egui::Key::Enter);
            } else {
                for pressed in [true, false] {
                    h.event(egui::Event::PointerButton {
                        pos: egui::pos2(390., 190.),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            h.run_steps(3);
            assert_eq!(h.state().0.zoom.to_bits(), original.zoom.to_bits());
            assert_eq!(
                h.state().0.center.map(f32::to_bits),
                original.center.map(f32::to_bits)
            );
            assert!(!h.state().1);
        }
    }
}

#[test]
fn editing_heading_uses_only_canvas_operation() {
    let mut doc = document();
    doc.layers.truncate(1);
    let mut state = state();
    for kind in EffectKind::ALL {
        doc.layers[0].effect = kind.effect();
        for enabled in [false, true] {
            doc.layers[0].enabled = enabled;
            for mode in [CanvasMode::Effect, CanvasMode::Range] {
                state.canvas_mode = mode;
                let expected = match (mode, kind) {
                    (CanvasMode::Effect, EffectKind::Flow | EffectKind::Sway) => "編集: 線を置く",
                    (CanvasMode::Effect, EffectKind::Ripple) => "編集: 中心を置く",
                    _ => "編集: 範囲を編集",
                };
                assert_eq!(
                    editing_heading(&doc, &state),
                    expected,
                    "{kind:?} {mode:?} enabled={enabled}"
                );
            }
        }
    }
    state.selected_layer = None;
    for mode in [CanvasMode::Effect, CanvasMode::Range] {
        state.canvas_mode = mode;
        doc.freeze = Some(initial_freeze([4, 4]));
        assert_eq!(editing_heading(&doc, &state), "編集: 範囲を編集");
        doc.freeze = None;
        assert_eq!(editing_heading(&doc, &state), "編集: 範囲を編集");
    }
}

#[test]
fn range_heading_ignores_mask_kind_target_and_enabled_state() {
    use crate::app::LocalAdjustMaskEditTarget as T;
    use local_adjust_core::{ColorRangeMask, LocalMask, RangeMask, RasterVectorMask, RegionMask};
    let mut full_with_subtract = AnimMask::default();
    let mut subtract = RasterVectorMask::empty(4, 4);
    subtract.alpha_mut()[0] = 1.;
    full_with_subtract.manual_override.subtract = Some(subtract);
    let masks = [
        initial_freeze([4, 4]),
        AnimMask::default(),
        AnimMask {
            inverted: true,
            ..AnimMask::default()
        },
        full_with_subtract,
        AnimMask {
            source: LocalMask::ColorRange(ColorRangeMask::default()),
            ..AnimMask::default()
        },
        AnimMask {
            source: LocalMask::Segmentation(RegionMask::empty(4, 4)),
            ..AnimMask::default()
        },
        AnimMask {
            source: LocalMask::LumaRange(RangeMask::default()),
            ..AnimMask::default()
        },
        AnimMask {
            source: LocalMask::LinearGradient(Default::default()),
            ..AnimMask::default()
        },
    ];
    let mut doc = document();
    doc.layers.truncate(1);
    let mut state = state();
    state.canvas_mode = CanvasMode::Range;
    for (index, mask) in masks.iter().enumerate() {
        doc.layers[0].mask = mask.clone();
        doc.freeze = Some(mask.clone());
        for enabled in [false, true] {
            doc.layers[0].enabled = enabled;
            doc.freeze_enabled = enabled;
            for target in [T::None, T::Base, T::OverrideAdd, T::OverrideSubtract] {
                state.mask.target = target;
                for selected in [Some(1), None] {
                    state.selected_layer = selected;
                    assert_eq!(
                        editing_heading(&doc, &state),
                        "編集: 範囲を編集",
                        "mask {index}, enabled={enabled}, target={target:?}, selected={selected:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn disabled_panel_retains_pending_settings_scroll_until_enabled_draw() {
    let mut state = state();
    state.pending_settings_scroll = Some(SettingsScrollTarget::Selection);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(500., 1200.))
        .build_ui_state(
            |ui, (doc, state, enabled)| {
                ui.add_enabled_ui(*enabled, |ui| {
                    panel_body(ui, doc, state, None);
                });
            },
            (document(), state, false),
        );
    h.run();
    assert_eq!(
        h.state().1.pending_settings_scroll,
        Some(SettingsScrollTarget::Selection)
    );
    h.state_mut().2 = true;
    h.run();
    assert!(h.state().1.pending_settings_scroll.is_none());
}

#[test]
fn camera_zoom_deleting_last_digit_applies_real_edit_and_restores_export_candidate() {
    use egui_kittest::kittest::Queryable;
    for enter in [false, true] {
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(400., 200.))
            .build_ui_state(
                |ui, pose| {
                    camera_frame_controls(ui, pose, [1536, 864], AspectRatio::Source);
                },
                CameraPose::default(),
            );
        h.run();
        h.get_all_by_role(egui::accesskit::Role::SpinButton)
            .next()
            .unwrap()
            .click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text("1.2001".into()));
        h.run();
        assert_eq!(h.state().zoom.to_bits(), 1.2001_f32.to_bits());
        let mut doc = document();
        doc.layers.clear();
        doc.work_size = [1536, 864];
        doc.basis.composed_size = doc.work_size;
        doc.camera = Some(CameraMotion {
            aspect: AspectRatio::Source,
            start: *h.state(),
            middle: CameraPose::default(),
        });
        let options =
            LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Source);
        assert!(!options.long_edge_candidates(&doc).contains(&1280));
        h.key_press(egui::Key::Backspace);
        h.run();
        assert_eq!(h.state().zoom.to_bits(), 1.2_f32.to_bits());
        if enter {
            h.key_press(egui::Key::Enter);
        } else {
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos: egui::pos2(390., 190.),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        h.run_steps(3);
        assert_eq!(h.state().zoom.to_bits(), 1.2_f32.to_bits());
        doc.camera.as_mut().unwrap().start = *h.state();
        assert!(options.long_edge_candidates(&doc).contains(&1280));
    }
}

#[test]
fn camera_zoom_retyping_displayed_precision_applies_real_edit() {
    use egui_kittest::kittest::Queryable;
    for original in [1.2001_f32, 1.2003_f32] {
        for enter in [false, true] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(400., 200.))
                .build_ui_state(
                    |ui, (pose, changed)| {
                        *changed |=
                            camera_frame_controls(ui, pose, [1536, 864], AspectRatio::Source);
                    },
                    (CameraPose::new(original, [0.5, 0.5]), false),
                );
            h.run();
            h.get_all_by_role(egui::accesskit::Role::SpinButton)
                .next()
                .unwrap()
                .click();
            h.run();
            assert_eq!(h.state().0.zoom.to_bits(), original.to_bits());
            assert!(!h.state().1);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.event(egui::Event::Text("1.200".into()));
            h.run();
            // Replacing the displayed text is a real edit, even though the
            // replacement has the same three digits as the original display.
            assert_eq!(h.state().0.zoom.to_bits(), 1.2_f32.to_bits());
            assert!(h.state().1);
            if enter {
                h.key_press(egui::Key::Enter);
            } else {
                for pressed in [true, false] {
                    h.event(egui::Event::PointerButton {
                        pos: egui::pos2(390., 190.),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            h.run_steps(3);
            assert_eq!(h.state().0.zoom.to_bits(), 1.2_f32.to_bits());
        }
    }
}

struct CameraPanelFixture {
    doc: std::sync::Arc<LoopAnimDoc>,
    ui: LoopAnimUiState,
    history: crate::loop_anim::history::History,
    records: Vec<crate::ui_helpers::panel_slider::PanelSliderRecord>,
}

fn camera_panel_fixture() -> egui_kittest::Harness<'static, CameraPanelFixture> {
    let mut doc = document();
    doc.layers.clear();
    doc.work_size = [1200, 800];
    doc.camera = Some(CameraMotion {
        aspect: AspectRatio::Source,
        start: CameraPose::new(1.3, [0.61, 0.39]),
        middle: CameraPose::new(1.3, [0.61, 0.39]),
    });
    let mut ui = state();
    ui.camera_settings_open = true;
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(500., 1000.))
        .build_ui_state(
            |ui, f: &mut CameraPanelFixture| {
                crate::ui_helpers::panel_slider::begin_panel_slider_recording();
                let mut next = (*f.doc).clone();
                if panel_body(ui, &mut next, &mut f.ui, None) {
                    f.history.record(f.doc.clone(), &next);
                    f.doc = std::sync::Arc::new(next);
                }
                f.records = crate::ui_helpers::panel_slider::take_panel_slider_records();
            },
            CameraPanelFixture {
                doc: std::sync::Arc::new(doc),
                ui,
                history: Default::default(),
                records: Vec::new(),
            },
        )
}

fn camera_panel_pose(f: &CameraPanelFixture, middle: bool) -> CameraPose {
    let camera = f.doc.camera.unwrap();
    if middle { camera.middle } else { camera.start }
}

fn focus_camera_zoom(h: &mut egui_kittest::Harness<'_, CameraPanelFixture>, middle: bool) {
    use egui_kittest::kittest::Queryable;
    h.get_all_by_role(egui::accesskit::Role::SpinButton)
        .nth(if middle { 3 } else { 0 })
        .unwrap()
        .click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
}

fn assert_camera_panel_pose(f: &CameraPanelFixture, middle: bool, expected: CameraPose) {
    assert_eq!(
        camera_pose_bits(camera_panel_pose(f, middle)),
        camera_pose_bits(expected)
    );
    for (label, value) in [
        ("位置 X", expected.center[0]),
        ("位置 Y", expected.center[1]),
    ] {
        let record = f
            .records
            .iter()
            .filter(|r| r.label == label)
            .nth(usize::from(middle))
            .unwrap();
        assert_eq!((record.value as f32).to_bits(), value.to_bits());
    }
}

#[test]
fn camera_zoom_text_preserves_base_center_per_character_in_both_panel_frames() {
    use egui_kittest::kittest::Queryable;
    for middle in [false, true] {
        let mut h = camera_panel_fixture();
        h.run();
        focus_camera_zoom(&mut h, middle);
        for (character, zoom) in [("1", 1.), (".", 1.), ("2", 1.2), ("5", 1.25)] {
            h.event(egui::Event::Text(character.into()));
            // Inspect the input frame itself, before any settling/repaint frame
            // can replace the X/Y knob records with corrected display values.
            h.step();
            let expected =
                CameraPose::new(zoom, [0.61, 0.39]).constrained([1200, 800], AspectRatio::Source);
            assert_camera_panel_pose(h.state(), middle, expected);
            assert_eq!(
                camera_panel_pose(h.state(), !middle),
                CameraPose::new(1.3, [0.61, 0.39])
            );
        }
        h.key_press(egui::Key::Backspace);
        h.step();
        assert_camera_panel_pose(
            h.state(),
            middle,
            CameraPose::new(1.2, [0.61, 0.39]).constrained([1200, 800], AspectRatio::Source),
        );
        h.event(egui::Event::Text("5".into()));
        h.step();
        let expected = camera_panel_pose(h.state(), middle);
        // Hide the settings through the real add/selection route, without Enter.
        h.get_by_label("動かさない範囲を追加").click();
        h.run_steps(3);
        assert_eq!(camera_panel_pose(h.state(), middle), expected);
        h.get_by_label("カメラ").click();
        h.run();
        assert_camera_panel_pose(h.state(), middle, expected);
        focus_camera_zoom(&mut h, middle);
        h.event(egui::Event::Text("1.3".into()));
        h.step();
        assert_camera_panel_pose(h.state(), middle, CameraPose::new(1.3, expected.center));
    }
}

#[test]
fn camera_zoom_text_keeps_base_center_when_a_click_in_the_number_shares_its_pass() {
    use egui_kittest::kittest::Queryable;
    for middle in [false, true] {
        let mut h = camera_panel_fixture();
        h.run();
        focus_camera_zoom(&mut h, middle);
        for character in ["1", "."] {
            h.event(egui::Event::Text(character.into()));
            h.step();
        }
        let rect = h
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .nth(if middle { 3 } else { 0 })
            .unwrap()
            .rect();
        let end = rect.right_center() - egui::vec2(2., 0.);
        h.event(egui::Event::PointerMoved(end));
        h.step();
        let button = |pressed| egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // One RawInput: place the text cursor at the end, then type.
        h.input_mut()
            .events
            .extend([button(true), button(false), egui::Event::Text("2".into())]);
        h.step();
        assert_camera_panel_pose(
            h.state(),
            middle,
            CameraPose::new(1.2, [0.61, 0.39]).constrained([1200, 800], AspectRatio::Source),
        );
    }
}

#[test]
fn camera_zoom_text_blur_and_history_change_start_a_new_center_base() {
    use egui_kittest::kittest::Queryable;
    for middle in [false, true] {
        for undo in [false, true] {
            let mut h = camera_panel_fixture();
            h.run();
            focus_camera_zoom(&mut h, middle);
            h.event(egui::Event::Text("1.25".into()));
            h.run();
            if undo {
                h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                h.event(egui::Event::Text("1".into()));
                h.run();
                // Real document history replacement while the text field stays focused.
                let f = h.state_mut();
                assert!(f.history.undo(&mut f.doc));
                h.run();
            } else {
                h.key_press(egui::Key::Enter);
                h.run();
                focus_camera_zoom(&mut h, middle);
            }
            let base = camera_panel_pose(h.state(), middle).center;
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.event(egui::Event::Text("1.3".into()));
            h.run();
            h.run_steps(1);
            assert_camera_panel_pose(
                h.state(),
                middle,
                CameraPose::new(1.3, base).constrained([1200, 800], AspectRatio::Source),
            );
            // Other numeric fields still expose their current constrained values.
            assert!(h.get_all_by_role(egui::accesskit::Role::SpinButton).count() >= 6);
        }
    }
}

#[test]
fn camera_zoom_text_does_not_adopt_sibling_writes_as_its_last_written_pose() {
    use egui::accesskit::{Action, ActionData, ActionRequest, Role};
    use egui_kittest::kittest::Queryable;
    for middle in [false, true] {
        for (field, value) in [(1, 0.45), (2, 0.55)] {
            let mut h = camera_panel_fixture();
            h.run();
            focus_camera_zoom(&mut h, middle);
            h.event(egui::Event::Text("1.25".into()));
            h.run();
            let focused = h.ctx.memory(|memory| memory.focused()).unwrap();
            let (sibling, sibling_tree) = h
                .get_all_by_role(Role::SpinButton)
                .nth(if middle { 3 + field } else { field })
                .unwrap()
                .accesskit_node()
                .locate();
            // Change zoom and a sibling in the same draw. The accessibility
            // action does not transfer focus from the zoom text editor.
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.step();
            // Harness::event queues each event for its own frame. Supply these
            // two events in one RawInput to exercise the same panel draw.
            h.input_mut().events.extend([
                egui::Event::Text("1.3".into()),
                egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::SetValue,
                    target_tree: sibling_tree,
                    target_node: sibling,
                    data: Some(ActionData::NumericValue(value)),
                }),
            ]);
            h.step();
            assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(focused));
            let current = camera_panel_pose(h.state(), middle);
            assert_camera_panel_pose(h.state(), middle, current);
            let base = current.center;
            assert_eq!(base[field - 1].to_bits(), (value as f32).to_bits());
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.event(egui::Event::Text("1.28".into()));
            h.step();
            assert_camera_panel_pose(
                h.state(),
                middle,
                CameraPose::new(1.28, base).constrained([1200, 800], AspectRatio::Source),
            );
        }
    }
}

#[test]
fn camera_zoom_text_uses_current_aspect_even_when_pose_bits_did_not_change() {
    for middle in [false, true] {
        let mut h = camera_panel_fixture();
        h.run();
        focus_camera_zoom(&mut h, middle);
        h.event(egui::Event::Text("1".into()));
        h.run();
        let before = camera_panel_pose(h.state(), middle);
        std::sync::Arc::make_mut(&mut h.state_mut().doc)
            .camera
            .as_mut()
            .unwrap()
            .aspect = AspectRatio::Square;
        h.run();
        assert_eq!(camera_panel_pose(h.state(), middle), before);
        for c in [".", "2", "5"] {
            h.event(egui::Event::Text(c.into()));
            h.run();
        }
        h.run_steps(1);
        assert_camera_panel_pose(
            h.state(),
            middle,
            CameraPose::new(1.25, [0.61, 0.39]).constrained([1200, 800], AspectRatio::Square),
        );
    }
}

#[test]
fn camera_zoom_rail_and_number_drags_keep_incremental_center_clamping() {
    use egui_kittest::kittest::Queryable;
    for middle in [false, true] {
        for number_drag in [false, true] {
            let mut h = camera_panel_fixture();
            h.run();
            if !number_drag {
                // A rail press may coincide with the number losing text focus.
                focus_camera_zoom(&mut h, middle);
                h.event(egui::Event::Text("1.25".into()));
                h.run();
            }
            let before = camera_panel_pose(h.state(), middle);
            let rail = h
                .state()
                .records
                .iter()
                .filter(|r| r.label == "拡大率")
                .nth(usize::from(middle))
                .unwrap()
                .rail_rect;
            let start = if number_drag {
                h.get_all_by_role(egui::accesskit::Role::SpinButton)
                    .nth(if middle { 3 } else { 0 })
                    .unwrap()
                    .rect()
                    .center()
            } else {
                rail.center()
            };
            h.event(egui::Event::PointerMoved(start));
            h.event(egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            h.run();
            if !number_drag {
                let pose = camera_panel_pose(h.state(), middle);
                assert_eq!(
                    pose,
                    CameraPose::new(pose.zoom, before.center)
                        .constrained([1200, 800], AspectRatio::Source)
                );
            }
            // First move far enough left to reach minimum zoom, then right again.
            let left = start - egui::vec2(1000., 0.);
            h.event(egui::Event::PointerMoved(left));
            h.run();
            assert_eq!(camera_panel_pose(h.state(), middle).zoom, 1.);
            let base = camera_panel_pose(h.state(), middle).center;
            assert_eq!(base, [0.5, 0.5]);
            let right = if number_drag {
                start + egui::vec2(1000., 0.)
            } else {
                rail.right_center()
            };
            h.event(egui::Event::PointerMoved(right));
            h.run();
            h.run_steps(1);
            let pose = camera_panel_pose(h.state(), middle);
            assert!(pose.zoom > 1.);
            assert_camera_panel_pose(h.state(), middle, CameraPose::new(pose.zoom, base));
            h.event(egui::Event::PointerButton {
                pos: right,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            h.run();
        }
    }
}

fn focus_camera_position(
    h: &mut egui_kittest::Harness<'_, CameraPanelFixture>,
    middle: bool,
    axis: usize,
) {
    use egui_kittest::kittest::Queryable;
    h.get_all_by_role(egui::accesskit::Role::SpinButton)
        .nth(usize::from(middle) * 3 + 1 + axis)
        .unwrap()
        .click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
}

fn camera_position_display(
    h: &egui_kittest::Harness<'_, CameraPanelFixture>,
    middle: bool,
    axis: usize,
) -> String {
    use egui_kittest::kittest::Queryable;
    h.get_all_by_role(egui::accesskit::Role::SpinButton)
        .nth(usize::from(middle) * 3 + 1 + axis)
        .unwrap()
        .accesskit_node()
        .value()
        .unwrap()
}

fn assert_camera_position_committed(
    h: &egui_kittest::Harness<'_, CameraPanelFixture>,
    middle: bool,
    axis: usize,
    expected: CameraPose,
) {
    assert_camera_panel_pose(h.state(), middle, expected);
    let displayed: f32 = camera_position_display(h, middle, axis).parse().unwrap();
    // The normal auto-decimal display may round the stored f32.
    assert!((displayed - expected.center[axis]).abs() <= 0.0001);
}

#[test]
fn camera_position_text_preserves_each_character_and_commits_on_enter_or_blur() {
    use egui_kittest::kittest::Queryable;
    for middle in [false, true] {
        for axis in 0..2 {
            for blur in [false, true] {
                let mut h = camera_panel_fixture();
                h.run();
                let original = camera_panel_pose(h.state(), middle);
                focus_camera_position(&mut h, middle, axis);
                for (character, text, value) in [("0", "0", 0.), (".", "0.", 0.), ("7", "0.7", 0.7)]
                {
                    h.event(egui::Event::Text(character.into()));
                    let mut expected = original;
                    expected.center[axis] = value;
                    let expected = expected.constrained([1200, 800], AspectRatio::Source);
                    // Both the input pass and the following pass must retain raw text.
                    for _ in 0..2 {
                        h.step();
                        assert_eq!(camera_position_display(&h, middle, axis), text);
                        assert_camera_panel_pose(h.state(), middle, expected);
                        assert_eq!(camera_panel_pose(h.state(), !middle), original);
                    }
                }
                let expected = camera_panel_pose(h.state(), middle);
                if blur {
                    h.get_all_by_role(egui::accesskit::Role::SpinButton)
                        .nth(usize::from(middle) * 3 + 2 - axis)
                        .unwrap()
                        .click();
                } else {
                    h.key_press(egui::Key::Enter);
                }
                h.run_steps(3);
                assert_camera_position_committed(&h, middle, axis, expected);
            }
        }
    }
}

#[test]
fn camera_position_text_accepts_in_range_values_and_backspace_retyping() {
    for middle in [false, true] {
        for axis in 0..2 {
            for target in ["0.5", "0.45"] {
                let mut h = camera_panel_fixture();
                h.run();
                let original = camera_panel_pose(h.state(), middle);
                focus_camera_position(&mut h, middle, axis);
                let mut text = String::new();
                for character in target.chars() {
                    text.push(character);
                    h.event(egui::Event::Text(character.to_string()));
                    let mut expected = original;
                    expected.center[axis] = text.parse().unwrap();
                    let expected = expected.constrained([1200, 800], AspectRatio::Source);
                    for _ in 0..2 {
                        h.step();
                        assert_eq!(camera_position_display(&h, middle, axis), text);
                        assert_camera_panel_pose(h.state(), middle, expected);
                    }
                }
                for _ in 0..target.len() {
                    h.key_press(egui::Key::Backspace);
                    text.pop();
                    for _ in 0..2 {
                        h.step();
                        assert_eq!(camera_position_display(&h, middle, axis), text);
                        let pose = camera_panel_pose(h.state(), middle);
                        assert_eq!(pose, pose.constrained([1200, 800], AspectRatio::Source));
                    }
                }
                for character in target.chars() {
                    text.push(character);
                    h.event(egui::Event::Text(character.to_string()));
                    let mut expected = original;
                    expected.center[axis] = text.parse().unwrap();
                    let expected = expected.constrained([1200, 800], AspectRatio::Source);
                    for _ in 0..2 {
                        h.step();
                        assert_eq!(camera_position_display(&h, middle, axis), text);
                        assert_camera_panel_pose(h.state(), middle, expected);
                    }
                }
                let mut expected = original;
                expected.center[axis] = target.parse().unwrap();
                h.key_press(egui::Key::Enter);
                h.run_steps(3);
                assert_camera_position_committed(&h, middle, axis, expected);
            }
        }
    }
}

#[test]
fn camera_position_text_external_undo_or_aspect_change_replaces_stale_text() {
    for middle in [false, true] {
        for axis in 0..2 {
            for undo in [false, true] {
                let mut h = camera_panel_fixture();
                if !undo {
                    let camera = std::sync::Arc::make_mut(&mut h.state_mut().doc)
                        .camera
                        .as_mut()
                        .unwrap();
                    camera.aspect = if axis == 0 {
                        AspectRatio::Square
                    } else {
                        AspectRatio::Wide
                    };
                }
                h.run();
                focus_camera_position(&mut h, middle, axis);
                h.event(egui::Event::Text("0.7".into()));
                h.run();
                assert_eq!(camera_position_display(&h, middle, axis), "0.7");
                let before = camera_panel_pose(h.state(), middle);
                if undo {
                    let f = h.state_mut();
                    assert!(f.history.undo(&mut f.doc));
                } else {
                    // Same document replacement as the aspect choice owner: the
                    // new aspect constrains both poses before the panel draws.
                    let doc = std::sync::Arc::make_mut(&mut h.state_mut().doc);
                    let camera = doc.camera.as_mut().unwrap();
                    camera.aspect = AspectRatio::Source;
                    camera.start = camera.start.constrained(doc.work_size, camera.aspect);
                    camera.middle = camera.middle.constrained(doc.work_size, camera.aspect);
                }
                let expected = camera_panel_pose(h.state(), middle);
                assert_ne!(
                    before.center[axis].to_bits(),
                    expected.center[axis].to_bits()
                );
                for _ in 0..2 {
                    h.step();
                    assert_ne!(camera_position_display(&h, middle, axis), "0.7");
                    assert_camera_position_committed(&h, middle, axis, expected);
                }
                h.key_press(egui::Key::Enter);
                h.run_steps(3);
                assert_camera_position_committed(&h, middle, axis, expected);
            }
        }
    }
}

#[test]
fn camera_position_text_rail_and_number_drags_stop_at_center_bounds() {
    use egui_kittest::kittest::Queryable;
    for middle in [false, true] {
        for axis in 0..2 {
            for number_drag in [false, true] {
                let mut h = camera_panel_fixture();
                h.run();
                let original = camera_panel_pose(h.state(), middle);
                let range = original.center_ranges([1200, 800], AspectRatio::Source)[axis].clone();
                let rail = h
                    .state()
                    .records
                    .iter()
                    .filter(|r| r.label == if axis == 0 { "位置 X" } else { "位置 Y" })
                    .nth(usize::from(middle))
                    .unwrap()
                    .rail_rect;
                let start = if number_drag {
                    h.get_all_by_role(egui::accesskit::Role::SpinButton)
                        .nth(usize::from(middle) * 3 + 1 + axis)
                        .unwrap()
                        .rect()
                        .center()
                } else {
                    rail.center()
                };
                h.event(egui::Event::PointerMoved(start));
                h.event(egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
                h.run();
                for (offset, bound) in [(-1000., *range.start()), (1000., *range.end())] {
                    h.event(egui::Event::PointerMoved(start + egui::vec2(offset, 0.)));
                    h.run();
                    let mut expected = original;
                    expected.center[axis] = bound;
                    assert_camera_panel_pose(h.state(), middle, expected);
                    assert_eq!(camera_panel_pose(h.state(), !middle), original);
                }
                h.event(egui::Event::PointerButton {
                    pos: start + egui::vec2(1000., 0.),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                });
                h.run();
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn confirmation_claims_modified_native_enter_only_for_its_viewport() {
    use crate::key_input::{KeyEdge, KeyOperationId};
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let root = egui::ViewportId::ROOT;
    let sibling = egui::ViewportId::from_hash_of("confirmation-enter-sibling");
    let vk = crate::keymap::KeyName::from_egui(egui::Key::Enter)
        .unwrap()
        .to_vk();
    for (ctrl, shift, alt) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, true, false),
    ] {
        for repeat in [false, true] {
            let edge = |viewport, virtual_key, extended| KeyEdge {
                operation_id: KeyOperationId::unassigned(),
                source_hwnd: 0,
                source_viewport: viewport,
                virtual_key,
                scan_code: 0,
                extended,
                pressed: true,
                repeat,
                ctrl,
                shift,
                alt,
            };
            ctx.run_ui(Default::default(), |ui| {
                crate::key_input::set_test_routed_frame(vec![
                    edge(root, vk, false),
                    edge(root, vk, true),
                    edge(root, 0x41, false),
                    edge(sibling, vk, false),
                ]);
                assert!(crate::key_input::pressed_key_down(root, |e| e.virtual_key == vk));
                assert_eq!(
                    confirmation_dialog(ui.ctx(), "確認", "リセット", "キャンセル"),
                    None
                );
                assert!(!crate::key_input::pressed_key_down(root, |e| e.virtual_key == vk));
                assert!(crate::key_input::pressed_key_down(root, |e| e.virtual_key == 0x41));
                assert!(crate::key_input::pressed_key_down(sibling, |e| e
                    .virtual_key
                    == vk));
            })
            .drop_without_applying_deltas();
        }
    }
}
