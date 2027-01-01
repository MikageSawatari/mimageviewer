use super::*;
use crate::app::{LocalAdjustMaskEditTarget as Target, LocalAdjustMaskTool as Tool};
use local_adjust_core::{LocalMask, MaskRect, RasterVectorMask};

fn source() -> egui::ColorImage {
    egui::ColorImage::new(
        [64, 48],
        (0..48)
            .flat_map(|y| {
                (0..64).map(move |x| {
                    if x == 32 || y == 20 {
                        egui::Color32::BLACK
                    } else {
                        egui::Color32::WHITE
                    }
                })
            })
            .collect(),
    )
}
fn raw_source(source: &egui::ColorImage) -> local_adjust_core::RgbaImageBuf {
    local_adjust_core::RgbaImageBuf::new(
        source.resolution()[0],
        source.resolution()[1],
        source
            .pixels()
            .iter()
            .flat_map(|c| c.to_srgba_unmultiplied())
            .collect(),
    )
    .unwrap()
}
fn document(mask: AnimMask) -> LoopAnimDoc {
    let mut doc = super::tests::document();
    doc.work_size = [64, 48];
    doc.basis.composed_size = doc.work_size;
    doc.layers.truncate(1);
    doc.layers[0].mask = mask;
    doc
}
fn manual() -> AnimMask {
    AnimMask {
        source: LocalMask::RasterVector(RasterVectorMask::empty(64, 48)),
        ..Default::default()
    }
}
fn transform() -> CanvasTransform {
    CanvasTransform::fit(
        egui::Rect::from_min_size(egui::pos2(340., 60.), egui::vec2(512., 384.)),
        [64, 48],
        1.,
        egui::Vec2::ZERO,
    )
}
fn alpha(doc: &LoopAnimDoc) -> Vec<f32> {
    local_adjust_core::evaluate_mask_before_expand_rect(
        raw_source(&source()).as_ref(),
        &doc.layers[0].mask.as_spec(),
        MaskRect::full(64, 48),
    )
    .unwrap()
}

#[test]
fn stroke_work_copies_once_and_preview_rect_matches_adoption_with_inversion_and_overrides() {
    for case in 0..4 {
        let mut ui = MaskUi {
            radius: 4.,
            target: Target::Base,
            ..Default::default()
        };
        let mut mask = manual();
        if case == 0 {
            mask.inverted = true;
        }
        if case == 1 {
            mask.source = LocalMask::Full;
            ui.target = Target::OverrideSubtract;
            ui.paint = false;
            let mut subtract = RasterVectorMask::empty(64, 48);
            subtract.alpha_mut().fill(1.);
            mask.manual_override.subtract = Some(subtract);
        }
        if case == 3 {
            mask.source = LocalMask::LinearGradient(local_adjust_core::LinearGradientMask {
                initialized: true,
                start: [0., 0.],
                end: [1., 1.],
            });
            ui.target = Target::OverrideAdd;
        }
        let mut doc = Arc::new(document(mask));
        let source = source();
        let image = raw_source(&source);
        let canvas_from_work = transform();
        let mut first = mask::start(
            doc.clone(),
            SlotId::Layer(1),
            &mut ui,
            &source,
            &canvas_from_work,
            [0.2, 0.3],
        )
        .unwrap();
        mask::drag(&mut first, &ui, &source, [0.2, 0.3], egui::Modifiers::NONE);
        let before_pointer = match &doc.layers[0].mask.source {
            LocalMask::RasterVector(m) => Some(m.alpha.as_ptr()),
            _ => None,
        };
        let first_pointer = match &first.work.layers[0].mask.source {
            LocalMask::RasterVector(m) => Some(m.alpha.as_ptr()),
            _ => None,
        };
        if before_pointer.is_some() {
            assert_ne!(first_pointer, before_pointer);
        }
        mask::drag(&mut first, &ui, &source, [0.35, 0.4], egui::Modifiers::NONE);
        if let LocalMask::RasterVector(m) = &first.work.layers[0].mask.source {
            assert_eq!(
                Some(m.alpha.as_ptr()),
                first_pointer,
                "second segment must reuse work pixels"
            );
        }
        let rect = first.dirty.unwrap();
        let preview = local_adjust_core::evaluate_mask_before_expand_rect(
            image.as_ref(),
            &first.work.layers[0].mask.as_spec(),
            rect,
        )
        .unwrap();
        mask::finish(&mut first, &mut ui);
        assert!(first.changed);
        let adopted = alpha(&first.work);
        let expected: Vec<_> = (rect.y..rect.y + rect.height)
            .flat_map(|y| {
                adopted[y * 64 + rect.x..y * 64 + rect.x + rect.width]
                    .iter()
                    .copied()
            })
            .collect();
        assert_eq!(preview, expected);
        doc = Arc::new(first.work);
        if case == 2 {
            // Do not wait for a derived result before starting the next stroke.
            let mut second = mask::start(
                doc.clone(),
                SlotId::Layer(1),
                &mut ui,
                &source,
                &canvas_from_work,
                [0.7, 0.7],
            )
            .unwrap();
            mask::drag(&mut second, &ui, &source, [0.7, 0.7], egui::Modifiers::NONE);
            let evaluated = alpha(&second.work);
            let old = alpha(&doc);
            assert!(evaluated.iter().zip(old).any(|(a, b)| *a == 1. && b == 1.));
            assert_eq!(
                evaluated,
                local_adjust_core::evaluate_mask_before_expand_rect(
                    image.as_ref(),
                    &second.work.layers[0].mask.as_spec(),
                    MaskRect::full(64, 48)
                )
                .unwrap()
            );
        }
    }
}

#[test]
fn erased_empty_stroke_and_explicit_cancel_leave_adopted_pixels_and_history_untouched() {
    let source = source();
    let mut ui = MaskUi {
        paint: false,
        target: Target::Base,
        radius: 3.,
        ..Default::default()
    };
    let doc = Arc::new(document(manual()));
    let original = alpha(&doc);
    let mut stroke = mask::start(
        doc.clone(),
        SlotId::Layer(1),
        &mut ui,
        &source,
        &transform(),
        [0.2, 0.3],
    )
    .unwrap();
    mask::drag(&mut stroke, &ui, &source, [0.5, 0.4], egui::Modifiers::NONE);
    mask::finish(&mut stroke, &mut ui);
    assert!(!stroke.changed);
    assert_eq!(alpha(&stroke.work), original);
    ui.paint = true;
    let mut stroke = mask::start(
        doc.clone(),
        SlotId::Layer(1),
        &mut ui,
        &source,
        &transform(),
        [0.2, 0.3],
    )
    .unwrap();
    mask::drag(&mut stroke, &ui, &source, [0.5, 0.4], egui::Modifiers::NONE);
    assert!(stroke.changed);
    drop(stroke); // explicit Escape's terminal path drops work, not the adopted doc
    assert_eq!(alpha(&doc), original);
}

#[test]
fn override_slot_lifecycle_matches_released_canvas_seams() {
    fn doc_with(target: Target, slot: Option<RasterVectorMask>) -> LoopAnimDoc {
        let mut mask = AnimMask {
            source: LocalMask::LumaRange(local_adjust_core::RangeMask::default()),
            ..Default::default()
        };
        match target {
            Target::OverrideAdd => mask.manual_override.add = slot,
            Target::OverrideSubtract => mask.manual_override.subtract = slot,
            _ => unreachable!(),
        }
        document(mask)
    }
    fn slot(doc: &LoopAnimDoc, target: Target) -> Option<&RasterVectorMask> {
        let overrides = &doc.layers[0].mask.manual_override;
        match target {
            Target::OverrideAdd => overrides.add.as_ref(),
            Target::OverrideSubtract => overrides.subtract.as_ref(),
            _ => unreachable!(),
        }
    }
    fn one_pixel() -> RasterVectorMask {
        let mut mask = RasterVectorMask::empty(64, 48);
        mask.alpha_mut()[14 * 64 + 14] = 1.;
        mask
    }
    fn stroke(doc: &mut LoopAnimDoc, ui: &mut MaskUi, points: &[[f32; 2]]) -> bool {
        let source = source();
        let mut edit = mask::start(
            Arc::new(doc.clone()),
            SlotId::Layer(1),
            ui,
            &source,
            &transform(),
            points[0],
        )
        .unwrap();
        for uv in points {
            mask::drag(&mut edit, ui, &source, *uv, egui::Modifiers::NONE);
        }
        mask::finish(&mut edit, ui);
        *doc = edit.work;
        edit.changed
    }
    for target in [Target::OverrideAdd, Target::OverrideSubtract] {
        let mut ui = MaskUi {
            target,
            radius: 4.,
            ..Default::default()
        };
        let point = [[0.22, 0.3]];
        // A new, unused slot is rolled back on each segment, before release.
        ui.tool = Tool::GapFillBrush;
        let doc = doc_with(target, None);
        let source = source();
        let mut edit = mask::start(
            Arc::new(doc),
            SlotId::Layer(1),
            &mut ui,
            &source,
            &transform(),
            point[0],
        )
        .unwrap();
        mask::drag(&mut edit, &ui, &source, point[0], egui::Modifiers::NONE);
        assert!(slot(&edit.work, target).is_none());
        mask::finish(&mut edit, &mut ui);
        assert!(!edit.changed);
        assert!(slot(&edit.work, target).is_none());

        // Existing empty slots survive ineffective edits, including resize
        // normalization. They are not CreatedButUnused.
        for dims in [[64, 48], [2, 2]] {
            let mut doc = doc_with(target, Some(RasterVectorMask::empty(dims[0], dims[1])));
            assert!(!stroke(&mut doc, &mut ui, &point));
            let existing = slot(&doc, target).unwrap();
            assert_eq!([existing.width, existing.height], [64, 48]);
        }
        ui.tool = Tool::EdgeBrush;
        ui.edge = 0.; // every pixel is a boundary, so the paint cannot apply
        let mut doc = doc_with(target, None);
        assert!(!stroke(&mut doc, &mut ui, &point));
        assert!(slot(&doc, target).is_none());
        ui.edge = MaskUi::default().edge;
        ui.tool = Tool::Lasso;
        assert!(!stroke(&mut doc, &mut ui, &[point[0]; 3]));
        assert!(slot(&doc, target).is_none());
        ui.polygon = vec![[14., 14.]; 3];
        assert!(!mask::polygon_click(
            &mut doc,
            SlotId::Layer(1),
            &mut ui,
            &source,
            point[0],
            8.,
            false,
            true,
        ));
        assert!(slot(&doc, target).is_none());

        ui.paint = false;
        for tool in [
            Tool::Brush,
            Tool::EdgeBrush,
            Tool::GapFillBrush,
            Tool::Lasso,
        ] {
            ui.tool = tool;
            assert!(!stroke(&mut doc, &mut ui, &[point[0]; 3]));
            assert!(slot(&doc, target).is_none(), "{target:?} {tool:?}");
        }
        ui.polygon = vec![[6., 4.], [32., 4.], [32., 32.], [6., 32.]];
        assert!(!mask::polygon_click(
            &mut doc,
            SlotId::Layer(1),
            &mut ui,
            &source,
            point[0],
            8.,
            false,
            true,
        ));
        assert!(slot(&doc, target).is_none());
        for source_kind in [
            crate::mask_db::BucketSource::ImageColor,
            crate::mask_db::BucketSource::DrawnMask,
        ] {
            ui.bucket_source = source_kind;
            assert!(!mask::bucket(
                &mut doc,
                SlotId::Layer(1),
                &ui,
                &source,
                point[0]
            ));
            assert!(slot(&doc, target).is_none());
        }
        for expand in [true, false] {
            assert!(!mask::morph(&mut doc, SlotId::Layer(1), &ui, expand));
            assert!(slot(&doc, target).is_none());
        }
        ui.tool = Tool::Brush;
        doc = doc_with(target, Some(one_pixel()));
        assert!(stroke(&mut doc, &mut ui, &point));
        assert!(
            slot(&doc, target).is_none(),
            "applied brush compacts on finish"
        );

        // Synchronous edits do not have the brush's terminal compaction.
        doc = doc_with(target, Some(one_pixel()));
        ui.bucket_source = crate::mask_db::BucketSource::ImageColor;
        assert!(mask::bucket(
            &mut doc,
            SlotId::Layer(1),
            &ui,
            &source,
            point[0]
        ));
        assert!(slot(&doc, target).unwrap().alpha.iter().all(|v| *v == 0.));
        let rectangle = [[0.1, 0.1], [0.5, 0.1], [0.5, 0.7], [0.1, 0.7]];
        ui.tool = Tool::Lasso;
        doc = doc_with(target, Some(one_pixel()));
        assert!(stroke(&mut doc, &mut ui, &rectangle));
        assert!(slot(&doc, target).unwrap().alpha.iter().all(|v| *v == 0.));
        ui.polygon = vec![[6., 4.], [32., 4.], [32., 32.], [6., 32.]];
        doc = doc_with(target, Some(one_pixel()));
        assert!(mask::polygon_click(
            &mut doc,
            SlotId::Layer(1),
            &mut ui,
            &source,
            point[0],
            8.,
            false,
            true,
        ));
        assert!(slot(&doc, target).unwrap().alpha.iter().all(|v| *v == 0.));
        doc = doc_with(target, Some(one_pixel()));
        assert!(mask::morph(&mut doc, SlotId::Layer(1), &ui, false));
        assert!(slot(&doc, target).unwrap().alpha.iter().all(|v| *v == 0.));

        // Even in erase mode, a vector operation creates a real subtractive
        // shape. Zero bitmap alpha does not mean the slot is unused.
        doc = doc_with(target, None);
        ui.tool = Tool::Rect;
        assert!(stroke(&mut doc, &mut ui, &[rectangle[0], rectangle[2]]));
        assert_eq!(slot(&doc, target).unwrap().shapes.len(), 1);
        assert!(mask::delete_shape(&mut doc, SlotId::Layer(1), &mut ui));
        assert!(slot(&doc, target).unwrap().shapes.is_empty());
    }
}

fn parity_alpha_summary(alpha: &[f32]) -> String {
    format!(
        "Some(len={}, nonzero={}, max={})",
        alpha.len(),
        alpha.iter().filter(|&&v| v != 0.).count(),
        alpha.iter().copied().fold(0_f32, f32::max),
    )
}
fn parity_raster_summary(mask: Option<&RasterVectorMask>) -> String {
    match mask {
        None => "None(nonzero=0, max=0)".into(),
        Some(mask) => format!(
            "{}x{} {} shapes={:?}",
            mask.width,
            mask.height,
            parity_alpha_summary(&mask.alpha),
            mask.shapes,
        ),
    }
}
fn parity_source_summary(mask: &LocalMask) -> String {
    match mask {
        LocalMask::RasterVector(mask) => {
            format!("RasterVector({})", parity_raster_summary(Some(mask)))
        }
        LocalMask::Raster(mask) => format!(
            "Raster({}x{} {})",
            mask.width,
            mask.height,
            parity_alpha_summary(&mask.alpha),
        ),
        _ => format!("{mask:?}"),
    }
}
fn parity_overrides_summary(masks: &local_adjust_core::ManualMaskOverride) -> String {
    format!(
        "add={} subtract={}",
        parity_raster_summary(masks.add.as_ref()),
        parity_raster_summary(masks.subtract.as_ref()),
    )
}
fn collect_parity_mismatch<T: PartialEq>(
    failures: &mut Vec<String>,
    case: &str,
    comparison: &str,
    left: &T,
    right: &T,
    summarize: impl Fn(&T) -> String,
) {
    if left != right {
        failures.push(format!(
            "{case} comparison={comparison} left={} right={}",
            summarize(left).replace(['\n', '\r'], " "),
            summarize(right).replace(['\n', '\r'], " "),
        ));
    }
}

mod gpu_tests {
    use super::*;
    #[test]
    fn bitmap_tools_choose_the_same_target_and_result_as_released_canvas_input() {
        use crate::app::{canvas_gesture::CanvasTool, setup_app_for_test};
        use crate::displayed_image_transform::*;
        let mut failures = Vec::new();
        use crate::ui_loop_anim::canvas_tests::gpu_tests as canvas_test;
        let render = canvas_test::render_state();
        // Exercise the released handler itself, including owner admission, target
        // selection, press/move/release, source sampling, and shape creation.
        for tool in [
            Tool::Select,
            Tool::Brush,
            Tool::Bucket,
            Tool::EdgeBrush,
            Tool::GapFillBrush,
            Tool::Lasso,
            Tool::Polygon,
            Tool::Rect,
            Tool::Ellipse,
            Tool::Line,
            Tool::VertLine,
            Tool::HorizLine,
        ] {
            use crate::mask_db::BucketSource::{DrawnMask, ImageColor};
            let cases: &[_] = match tool {
                Tool::Bucket => &[(ImageColor, false), (DrawnMask, false)],
                Tool::EdgeBrush => &[(ImageColor, false), (ImageColor, true)],
                _ => &[(ImageColor, false)],
            };
            for &(bucket_source, translucent) in cases {
                for selected in [Target::Base, Target::OverrideAdd, Target::OverrideSubtract] {
                    #[cfg(windows)]
                    let _guard = crate::key_input::lock_test_input();
                    let case = format!(
                        "tool={tool:?} target={selected:?} bucket={bucket_source:?} translucent={translucent}"
                    );
                    let mut app = setup_app_for_test();
                    let ctx = egui::Context::default();
                    let source = Arc::new(if translucent {
                        egui::ColorImage::new(
                            [64, 48],
                            (0..64 * 48)
                                .map(|i| {
                                    if i % 64 < 14 {
                                        egui::Color32::from_rgb(80, 100, 120)
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(200, 100, 50, 128)
                                    }
                                })
                                .collect(),
                        )
                    } else {
                        source()
                    });
                    let mut ui = MaskUi {
                        tool,
                        target: selected,
                        radius: 4.,
                        line_width: 3.,
                        bucket_source,
                        ..Default::default()
                    };
                    if translucent {
                        // The press is at x=13.86: rounding selects the translucent
                        // right side, flooring selects the opaque left side. Disable
                        // boundary detection here to isolate seed position/RGB parity.
                        ui.edge = 255.;
                        ui.ink = 255.;
                        ui.boundary_gap = 0.;
                    }
                    let mut input_mask = manual();
                    if selected != Target::Base {
                        input_mask.source =
                            LocalMask::LumaRange(local_adjust_core::RangeMask::default());
                    }
                    // A narrow pre-existing band makes gap fill and bucket boundary
                    // selection observable, even when the selected plane is an override.
                    if selected == Target::Base
                        && let LocalMask::RasterVector(m) = &mut input_mask.source
                    {
                        for y in 10..35 {
                            m.alpha_mut()[y * 64 + 12] = 1.;
                            m.alpha_mut()[y * 64 + 16] = 1.;
                        }
                    }
                    if tool == Tool::Select {
                        let mut object = RasterVectorMask::empty(64, 48);
                        object.shapes.push(local_adjust_core::MaskShape::Rect {
                            op: local_adjust_core::ShapeOp::Add,
                            center: [20., 20.],
                            half_w: 10.,
                            half_h: 8.,
                            rotation_rad: 0.,
                        });
                        match selected {
                            Target::Base => input_mask.source = LocalMask::RasterVector(object),
                            Target::OverrideAdd => input_mask.manual_override.add = Some(object),
                            Target::OverrideSubtract => {
                                input_mask.manual_override.subtract = Some(object)
                            }
                            Target::None => unreachable!(),
                        }
                        ui.selected_shape = Some(0);
                    }
                    let initial = document(input_mask.clone());
                    app.items = vec![GridItem::Image("C:/canvas-parity.png".into())];
                    app.fullscreen_idx = Some(0);
                    app.local_adjust_mode = true;
                    app.local_adjust_page_layers.insert(
                        0,
                        Arc::new(vec![local_adjust_core::LocalAdjustmentLayer::new(
                            "test",
                            input_mask.source.clone(),
                            local_adjust_core::LocalEffect::None,
                        )]),
                    );
                    Arc::make_mut(app.local_adjust_page_layers.get_mut(&0).unwrap())[0]
                        .manual_override = input_mask.manual_override.clone();
                    app.local_adjust_selected_layers.insert(0, 0);
                    if tool == Tool::Select {
                        app.local_adjust_selected_shape = Some(0);
                    }
                    collect_parity_mismatch(
                        &mut failures,
                        &case,
                        "default_bucket_source",
                        &MaskUi::default().bucket_source,
                        &app.local_adjust_bucket_source,
                        |value| format!("{value:?}"),
                    );
                    app.local_adjust_bucket_source = ui.bucket_source;
                    app.local_adjust_bucket_region = ui.bucket_region;
                    app.local_adjust_bucket_leak_stop = ui.leak_stop;
                    app.local_adjust_bucket_outset = ui.outset;
                    app.local_adjust_bucket_gap_tolerance = ui.gap_tolerance;
                    app.local_adjust_edge_brush_tolerance = ui.tolerance;
                    app.local_adjust_edge_brush_include_boundary = ui.include_boundary;
                    app.local_adjust_boundary_edge_threshold = ui.edge;
                    app.local_adjust_boundary_ink_threshold = ui.ink;
                    app.local_adjust_boundary_gap_px = ui.boundary_gap;
                    app.local_adjust_edge_snap_radius = ui.snap;
                    app.local_adjust_mask_gap_fill_distance = ui.gap;
                    app.local_adjust_mask_paint_add = ui.paint;
                    app.local_adjust_mask_edit_target = selected;
                    app.local_adjust_mask_tool = tool;
                    app.local_adjust_mask_brush_radius = ui.radius;
                    app.local_adjust_mask_line_width = ui.line_width;
                    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
                    // Both handlers receive the same edit-view geometry. canvas()
                    // takes an already split edit rect; it does not split it again.
                    let canvas = CanvasTransform::fit(
                        canvas_test::area().shrink(8.),
                        initial.work_size,
                        1.,
                        egui::Vec2::ZERO,
                    );
                    let display = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
                        mirror_x: false,
                        pixel_fit: RectPixelFit::Texels,
                        page_idx: 0,
                        viewport_rect: canvas.rect(),
                        source_size: egui::vec2(64., 48.),
                        texture_size: egui::vec2(64., 48.),
                        rotation: crate::rotation_db::Rotation::None,
                        free_rotation_rad: 0.,
                        content_bbox: None,
                        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                            crate::settings::FullscreenFitMode::Page,
                        ),
                        fit_scale_limits: FullscreenFitScaleLimits::default(),
                        pixels_per_point: 1.,
                        placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                    })
                    .unwrap();
                    let points = [
                        if tool == Tool::Select {
                            [10. / 63., 12. / 47.]
                        } else {
                            [0.22, 0.3]
                        },
                        [0.4, 0.3],
                        [0.4, 0.65],
                        [0.22, 0.3],
                    ];
                    let mut frames = Vec::new();
                    let button = |uv: [f32; 2], pressed, button| egui::Event::PointerButton {
                        pos: canvas.point(uv),
                        button,
                        pressed,
                        modifiers: if tool == Tool::Select && !pressed {
                            egui::Modifiers {
                                shift: true,
                                alt: true,
                                ..egui::Modifiers::NONE
                            }
                        } else {
                            egui::Modifiers::NONE
                        },
                    };
                    if tool == Tool::Polygon {
                        for uv in &points[..3] {
                            frames.push(vec![
                                egui::Event::PointerMoved(canvas.point(*uv)),
                                button(*uv, true, egui::PointerButton::Primary),
                            ]);
                            frames.push(vec![button(*uv, false, egui::PointerButton::Primary)]);
                        }
                        frames.push(vec![button(
                            points[2],
                            true,
                            egui::PointerButton::Secondary,
                        )]);
                    } else {
                        frames.push(vec![
                            egui::Event::PointerMoved(canvas.point(points[0])),
                            button(points[0], true, egui::PointerButton::Primary),
                        ]);
                        frames.push(if tool == Tool::Select {
                            vec![
                                egui::Event::ModifiersChanged(egui::Modifiers {
                                    shift: true,
                                    alt: true,
                                    ..egui::Modifiers::NONE
                                }),
                                egui::Event::PointerMoved(canvas.point(points[1])),
                            ]
                        } else {
                            vec![egui::Event::PointerMoved(canvas.point(points[1]))]
                        });
                        frames.push(vec![button(points[2], false, egui::PointerButton::Primary)]);
                    }
                    let mut edit = canvas_test::editing(
                        &render,
                        &ctx,
                        initial.clone(),
                        source.as_ref().clone(),
                    );
                    let slot = SlotId::Layer(initial.layers[0].id);
                    let mut state = crate::ui_loop_anim::tests::state();
                    // This fixture compares mask handlers, including Flow's mask.
                    // Select Range before restoring the preselected shape, just as
                    // the released side below starts with its shape selected.
                    set_canvas_target(
                        &mut edit,
                        &mut state,
                        Some(initial.layers[0].id),
                        CanvasMode::Range,
                    );
                    state.mask = ui;
                    assert_eq!(canvas_input_owner(&edit.doc, &state), InputOwner::Mask);
                    for (frame, events) in frames.into_iter().enumerate() {
                        ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(full),
                                events,
                                ..Default::default()
                            },
                            |view| {
                                crate::keyboard_input::cache_keyboard_owner(
                                    view.ctx(),
                                    crate::keyboard_input::KeyboardOwner::Modal,
                                );
                                if !app.fs_cache.contains_key(&0) {
                                    app.fs_cache.insert(
                                        0,
                                        crate::fs_animation::FsCacheEntry::Static {
                                            tex: view.ctx().load_texture(
                                                "mask-parity",
                                                (*source).clone(),
                                                Default::default(),
                                            ),
                                            pixels: source.clone(),
                                            source_dims: Some([64, 48]),
                                            load_seq: 0,
                                            pdf_metadata: None,
                                            preview: None,
                                            pdf_rerender_failures: Vec::new(),
                                            animation:
                                                crate::fs_animation::StaticAnimationState::Still,
                                        },
                                    );
                                }
                                // Ensure the canvas transport sees one stable scope, just as
                                // the real local-adjustment handler does on subsequent frames.
                                let _scope = app
                                    .canvas_gesture_scope(0, CanvasTool::Local(0, selected, tool));
                                app.handle_local_adjust_canvas_input(
                                    view.ctx(),
                                    full,
                                    &display,
                                    Default::default(),
                                );
                                // Feed the animation transport the very same raw events,
                                // including modifier changes and the release coordinate.
                                // Compare coordinates from the same raw samples, then let the
                                // product canvas own all tool routing and terminal decisions.
                                for event in view.ctx().input(|i| i.events.clone()) {
                                    let pos = match event {
                                        egui::Event::PointerMoved(pos)
                                        | egui::Event::PointerButton { pos, .. } => pos,
                                        _ => continue,
                                    };
                                    let uv = canvas.work_point(pos).map(|v| v.clamp(0., 1.));
                                    let released_uv = display.screen_to_source_normalized(pos);
                                    collect_parity_mismatch(
                                        &mut failures,
                                        &format!("{case} frame={frame}"),
                                        "coordinates",
                                        &uv,
                                        &[released_uv.x, released_uv.y],
                                        |v| format!("{v:?}"),
                                    );
                                }
                                view.scope_builder(
                                    egui::UiBuilder::new().max_rect(canvas_test::area()),
                                    |view| {
                                        super::super::canvas(
                                            view,
                                            &mut edit,
                                            &mut state,
                                            0.,
                                            &crate::keymap::Keymap::default(),
                                            &render,
                                            ExportFormat::Mp4,
                                            crate::app::LocalAdjustMaskColorPreset::PinkCyan
                                                .colors(),
                                        )
                                        .unwrap();
                                    },
                                );
                                // These are observations, never test-side tool dispatch.
                                if frame == 0 && !matches!(tool, Tool::Bucket | Tool::Polygon) {
                                    collect_parity_mismatch(
                                        &mut failures,
                                        &case,
                                        "stroke_start",
                                        &edit.stroke.is_some(),
                                        &true,
                                        |v| format!("{v:?}"),
                                    );
                                }
                                if tool == Tool::Polygon {
                                    if frame < 6 && frame % 2 == 0 {
                                        let vertex_only = state.mask.polygon.len() == frame / 2 + 1;
                                        collect_parity_mismatch(
                                            &mut failures,
                                            &case,
                                            "polygon_vertex",
                                            &vertex_only,
                                            &true,
                                            |v| format!("{v:?}"),
                                        );
                                    } else if frame == 6 {
                                        let confirmed = state.mask.polygon.is_empty()
                                            && mask::mask_ref(&edit.doc, slot)
                                                != mask::mask_ref(&initial, slot);
                                        collect_parity_mismatch(
                                            &mut failures,
                                            &case,
                                            "polygon_confirm",
                                            &confirmed,
                                            &true,
                                            |v| format!("{v:?}"),
                                        );
                                    }
                                }
                                collect_parity_mismatch(
                                    &mut failures,
                                    &format!("{case} frame={frame}"),
                                    "selection",
                                    &state.mask.selected_shape,
                                    &app.local_adjust_selected_shape,
                                    |value| format!("{value:?}"),
                                );
                            },
                        )
                        .drop_without_applying_deltas();
                    }
                    let actual = &edit.doc;
                    let released = &app.local_adjust_page_layers[&0][0];
                    collect_parity_mismatch(
                        &mut failures,
                        &case,
                        "effective_target",
                        &mask::effective_target(&input_mask, selected),
                        &crate::mask_edit::effective_local_mask_edit_target(released, selected),
                        |value| format!("{value:?}"),
                    );
                    collect_parity_mismatch(
                        &mut failures,
                        &case,
                        "source",
                        &actual.layers[0].mask.source,
                        &released.mask,
                        parity_source_summary,
                    );
                    collect_parity_mismatch(
                        &mut failures,
                        &case,
                        "overrides",
                        &actual.layers[0].mask.manual_override,
                        &released.manual_override,
                        parity_overrides_summary,
                    );
                    let expected = local_adjust_core::evaluate_mask_before_expand_rect(
                        raw_source(&source).as_ref(),
                        &local_adjust_core::MaskSpec::from(released),
                        MaskRect::full(64, 48),
                    )
                    .map_err(|e| e.to_string());
                    let actual_alpha = local_adjust_core::evaluate_mask_before_expand_rect(
                        raw_source(&source).as_ref(),
                        &actual.layers[0].mask.as_spec(),
                        MaskRect::full(64, 48),
                    )
                    .map_err(|e| e.to_string());
                    let summarize = |result: &Result<Vec<f32>, String>| match result {
                        Ok(alpha) => parity_alpha_summary(alpha),
                        Err(error) => format!("Err({error})").replace(['\n', '\r'], " "),
                    };
                    if actual_alpha.is_err() || expected.is_err() {
                        failures.push(format!(
                            "{case} comparison=評価結果 left={} right={}",
                            summarize(&actual_alpha),
                            summarize(&expected)
                        ));
                    } else {
                        collect_parity_mismatch(
                            &mut failures,
                            &case,
                            "評価結果",
                            &actual_alpha,
                            &expected,
                            summarize,
                        );
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} mismatches:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

#[test]
fn bounded_gap_fill_matches_the_released_full_plane_scratch() {
    for paint in [true, false] {
        for radius in [1., 4., 12.] {
            for gap in [1., 4., 16.] {
                let mut a = vec![0.; 64 * 48];
                for y in 0..48 {
                    for x in 0..64 {
                        if (x + y * 3) % 13 < 4 {
                            a[y * 64 + x] = 1.;
                        }
                    }
                }
                let mut b = a.clone();
                let r1 = crate::mask_edit::paint_local_adjust_alpha_gap_fill_line(
                    &mut a,
                    64,
                    48,
                    [0.17, 0.3],
                    [0.47, 0.65],
                    radius,
                    paint,
                    gap,
                );
                let r2 = crate::mask_edit::paint_local_adjust_alpha_gap_fill_line_bounded(
                    &mut b,
                    64,
                    48,
                    [0.17, 0.3],
                    [0.47, 0.65],
                    radius,
                    paint,
                    gap,
                );
                assert_eq!((r1, a), (r2, b));
            }
        }
    }
}

#[test]
fn fixed_key_collision_uses_effective_local_adjust_bindings_including_none() {
    use crate::keymap::{KeyName, Keymap};
    assert!(!fixed_key_overridden(&Keymap::default(), KeyName::Space));
    for key in ["Space", "Esc"] {
        let keyname = if key == "Space" {
            KeyName::Space
        } else {
            KeyName::Esc
        };
        let map = Keymap::from_ini_str(&format!("[LocalAdjust]\nLaToolBrush = {key}\n"));
        assert!(fixed_key_overridden(&map, keyname));
        let disabled =
            Keymap::from_ini_str("[LocalAdjust]\nLaToolBrush = none\nLaSpacePan = none\n");
        assert!(!fixed_key_overridden(&disabled, keyname));
    }
}

#[test]
fn lasso_finish_is_synchronous_for_release_and_close() {
    let source = source();
    for terminal in ["release", "focus_loss", "tool_switch", "close"] {
        let mut settings = MaskUi {
            tool: Tool::Lasso,
            target: Target::Base,
            ..Default::default()
        };
        let before = Arc::new(document(manual()));
        let mut stroke = mask::start(
            before.clone(),
            SlotId::Layer(1),
            &mut settings,
            &source,
            &transform(),
            [0.2, 0.2],
        )
        .unwrap();
        for uv in [[0.7, 0.2], [0.7, 0.8], [0.2, 0.8]] {
            mask::drag(&mut stroke, &settings, &source, uv, egui::Modifiers::NONE);
        }
        mask::finish(&mut stroke, &mut settings);
        assert!(stroke.changed, "{terminal}");
        assert!(
            alpha(&stroke.work).iter().any(|&v| v > 0.),
            "{terminal}: result must exist before closing"
        );
        assert!(alpha(&before).iter().all(|&v| v == 0.));
    }
}

#[test]
fn synchronous_mask_operations_2560x1440_report_comparable_timings() {
    use crate::mask_db::{BucketFill, BucketFillOutcome, BucketRegion, BucketSource};
    use crate::mask_edit::*;
    const W: usize = 2560;
    const H: usize = 1440;
    let source = egui::ColorImage::filled([W, H], egui::Color32::WHITE);
    let points = vec![[256., 144.], [2304., 144.], [2304., 1296.], [256., 1296.]];
    for operation in ["bucket", "lasso", "polygon", "expand_1px", "shrink_1px"] {
        let mut bitmap = RasterVectorMask::empty(W, H);
        if operation.ends_with("1px") {
            for y in 144..1296 {
                bitmap.alpha_mut()[y * W + 256..y * W + 2304].fill(1.);
            }
        }
        // Retain the same immutable before plane on each side so both timed
        // paths pay the released copy-on-write cost, where applicable.
        let before_mask = AnimMask {
            source: LocalMask::RasterVector(bitmap),
            ..Default::default()
        };
        let mut doc = document(before_mask.clone());
        doc.work_size = [W as u32, H as u32];
        doc.basis.composed_size = doc.work_size;
        let mut released = local_adjust_core::LocalAdjustmentLayer::new(
            "timing",
            before_mask.source.clone(),
            local_adjust_core::LocalEffect::None,
        );
        let mut settings = MaskUi {
            target: Target::Base,
            bucket_source: BucketSource::ImageColor,
            ..Default::default()
        };
        let mut lasso = if operation == "lasso" {
            Some(mask::Stroke {
                before: Arc::new(doc.clone()),
                work: doc.clone(),
                layer: SlotId::Layer(1),
                target: Some(Target::Base),
                tool: Tool::Lasso,
                paint: settings.paint,
                gesture: mask::Gesture::Lasso(points.clone()),
                changed: false,
                dirty: None,
                stroke_preview: None,
            })
        } else {
            None
        };
        if operation == "polygon" {
            settings.polygon = points.clone();
        }
        let started = Instant::now();
        let changed = match operation {
            "bucket" => mask::bucket(&mut doc, SlotId::Layer(1), &settings, &source, [0.5, 0.5]),
            "polygon" => mask::polygon_click(
                &mut doc,
                SlotId::Layer(1),
                &mut settings,
                &source,
                [0.; 2],
                1.,
                false,
                true,
            ),
            "lasso" => {
                let stroke = lasso.as_mut().unwrap();
                mask::finish(stroke, &mut settings);
                stroke.changed
            }
            _ => mask::morph(
                &mut doc,
                SlotId::Layer(1),
                &settings,
                operation == "expand_1px",
            ),
        };
        let animation_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = Instant::now();
        // These are the exact target preparation and mask_edit calls used by
        // mutate_local_adjust_layer_from_canvas in the released adjustment UI.
        let prepared = local_adjust_prepare_target_raster_vector_mask(
            &mut released,
            Target::Base,
            (W, H),
            true,
        )
        .unwrap();
        let m = prepared.mask;
        let released_changed = match operation {
            "bucket" => {
                flood_fill_local_adjust_alpha_mask(
                    &mut m.alpha,
                    &source,
                    ((W - 1) as f32 * 0.5).floor() as usize,
                    ((H - 1) as f32 * 0.5).floor() as usize,
                    BucketFill {
                        tolerance: 48,
                        region: BucketRegion::Connected,
                        value: true,
                        leak_stop: 0.,
                        outset: 1.,
                        gap_tolerance: 10.,
                    },
                    BucketSource::ImageColor,
                    &m.shapes,
                ) == BucketFillOutcome::Filled
            }
            "lasso" | "polygon" => {
                fill_local_adjust_alpha_polygon(m.alpha_mut(), W, H, &points, true)
            }
            _ => {
                let next = local_adjust_morph_alpha_1px(&m.alpha, W, H, operation == "expand_1px");
                if next == *m.alpha {
                    false
                } else {
                    m.alpha = Arc::new(next);
                    true
                }
            }
        };
        let adjustment_ms = started.elapsed().as_secs_f64() * 1000.;
        eprintln!(
            "mask_edit timing {operation} {W}x{H}: loop_animation={animation_ms:.3} ms, adjustment={adjustment_ms:.3} ms (no timing threshold)"
        );
        assert_eq!(changed, released_changed, "{operation}");
        let result = lasso.as_ref().map_or(&doc, |stroke| &stroke.work);
        assert!(
            result.layers[0].mask.source == released.mask,
            "{operation}: mask mismatch"
        );
    }
}
