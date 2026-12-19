use super::*;

#[test]
fn deleted_freeze_with_stale_gpu_and_disabled_camera_match_absent() {
    crate::test_gpu_group::assert_gpu_test_group();
    let mut gpu = OffscreenGpu::new();
    let source = image(false);
    let mut doc = make_doc(vec![EffectKind::Turbulence.effect()]);
    let mut resources = install(&gpu, &source, &doc, 1.);
    let mut freeze = resources.uniforms.get(&SlotId::Layer(0)).unwrap().clone();
    freeze.effect = None;
    freeze.mask_constant = Some(1.);
    Arc::make_mut(&mut resources)
        .upload_unit(
            &gpu.device,
            &gpu.queue,
            UploadUnit::LayerUniforms(SlotId::Freeze),
            &DerivedData::LayerUniforms(freeze),
        )
        .unwrap();
    doc.freeze = Some(AnimMask::default());
    doc.freeze_enabled = true;
    doc.freeze = None;
    let mut camera = CameraMotion::new(AspectRatio::Source);
    camera.middle = CameraPose::new(1.2, [0.5, 0.5]);
    doc.camera = Some(camera);
    doc.camera_enabled = false;
    let mut absent = doc.clone();
    absent.freeze = None;
    absent.camera = None;
    let baseline = export(&gpu, install(&gpu, &source, &absent, 1.))
        .render(&absent, 0.3, FULL)
        .unwrap();
    assert_eq!(camera_crop(&doc, 0.3, FULL), FULL);
    let shown = preview(&mut gpu, resources.clone(), &doc, 0.3, FULL);
    for (a, b) in shown.iter().zip(baseline.chunks_exact(4)) {
        assert_rgba(*a, b.try_into().unwrap());
    }
    assert_eq!(
        export(&gpu, resources.clone())
            .render(&doc, 0.3, FULL)
            .unwrap(),
        baseline
    );
    doc.freeze = Some(AnimMask::default());
    doc.freeze_enabled = false;
    let shown = preview(&mut gpu, resources.clone(), &doc, 0.3, FULL);
    for (actual, expected) in shown.iter().zip(baseline.chunks_exact(4)) {
        assert_rgba(*actual, expected.try_into().unwrap());
    }
    assert_eq!(
        export(&gpu, resources).render(&doc, 0.3, FULL).unwrap(),
        baseline
    );
    let options = LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Source);
    assert_eq!(
        options.available_size(&doc),
        options.available_size(&absent)
    );
}

fn masked_resources(
    gpu: &OffscreenGpu,
    source: &egui::ColorImage,
    doc: &mut LoopAnimDoc,
    diagonal: bool,
) -> Arc<LoopAnimGpuSet> {
    let alpha: Vec<f32> = (0..4096)
        .map(|i| {
            if if diagonal {
                i % 64 + i / 64 < 64
            } else {
                i % 64 < 32
            } {
                1.
            } else {
                0.
            }
        })
        .collect();
    install_mask(gpu, source, doc, alpha)
}

fn install_mask(
    gpu: &OffscreenGpu,
    source: &egui::ColorImage,
    doc: &mut LoopAnimDoc,
    alpha: Vec<f32>,
) -> Arc<LoopAnimGpuSet> {
    let size = source.resolution().map(|v| v as u32);
    doc.layers[0].mask.source =
        local_adjust_core::LocalMask::Raster(local_adjust_core::RasterMask {
            width: size[0] as usize,
            height: size[1] as usize,
            alpha: Arc::new(alpha.clone()),
        });
    doc.layers[0].mask.feather_px = 0.;
    let slot = SlotId::Layer(doc.layers[0].id);
    let mut target = snapshot(doc, 1.);
    let DerivedData::LayerUniforms(u) = Arc::make_mut(
        target
            .units
            .get_mut(&UploadUnit::LayerUniforms(slot))
            .unwrap(),
    ) else {
        unreachable!()
    };
    u.mask_constant = None;
    u.enabled = doc.layers[0].enabled;
    target.units.insert(
        UploadUnit::Mask(slot),
        Arc::new(DerivedData::Mask {
            size,
            upload: alpha.iter().map(|v| (v * 255.) as u8).collect(),
            alpha,
        }),
    );
    let mut resources = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, source).unwrap();
    resources.ensure_layout(&gpu.device, &gpu.queue, &target);
    for (unit, data) in target.units {
        resources
            .upload_unit(&gpu.device, &gpu.queue, unit, &data)
            .unwrap();
    }
    Arc::new(resources)
}

fn draw(
    gpu: &mut OffscreenGpu,
    preview: Arc<LoopAnimPreview>,
    doc: &LoopAnimDoc,
    colors: crate::app::LocalAdjustMaskPreviewColors,
    edge: u32,
    view: CanvasView,
) -> Vec<[u8; 4]> {
    let paint = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(edge as f32, edge as f32));
    gpu.render(
        &[callback(
            paint,
            LoopAnimShaderCallback {
                overlay_colors: colors,
                view,
                overlay: Some(SlotId::Layer(doc.layers[0].id)),
                preview,
                doc: Arc::new(doc.clone()),
                phase: 0.,
                paint,
                crop: FULL,
            },
        )],
        [edge, edge],
        [0; 4],
    )
}

#[test]
fn mask_overlay_palettes_boundary_physical_width_and_preview_export() {
    crate::test_gpu_group::assert_gpu_test_group();
    let mut gpu = OffscreenGpu::new();
    let source = image(false);
    let mut doc = make_doc(vec![EffectKind::Turbulence.effect()]);
    doc.layers[0].enabled = false;
    let resources = masked_resources(&gpu, &source, &mut doc, false);
    let preview = LoopAnimPreview::new(&gpu.device, resources.clone(), FORMAT);
    let baseline = export(&gpu, resources).render(&doc, 0., FULL).unwrap();
    let mut interiors = Vec::new();
    for preset in crate::app::LocalAdjustMaskColorPreset::ALL {
        let colors = preset.colors();
        let mut widths = Vec::new();
        for edge in [64, 128] {
            let shown = draw(
                &mut gpu,
                preview.clone(),
                &doc,
                colors,
                edge,
                CanvasView::Edit,
            );
            let n = edge as usize;
            let expected: [u8; 4] = std::array::from_fn(|c| {
                if c == 3 {
                    255
                } else {
                    (f32::from(source.pixels()[32 * 64 + 8].to_array()[c]) * (100. / 255.)
                        + f32::from(colors.base_rgb[c]) * (155. / 255.))
                        .round() as u8
                }
            });
            if edge == 64 {
                assert_rgba(shown[32 * n + 8], expected);
                assert_rgba(shown[32 * n + 56], source.pixels()[32 * 64 + 56].to_array());
                interiors.push(shown[32 * n + 8]);
            }
            let near_edge =
                |p: &[u8; 4]| (0..3).all(|c| p[c].abs_diff(colors.boundary_rgb[c]) <= 22);
            let width = (n / 2 - 3..n / 2 + 3)
                .filter(|x| near_edge(&shown[n / 2 * n + x]))
                .count();
            assert!((1..=3).contains(&width), "{preset:?} {edge}: {width}");
            widths.push(width);
            assert!((n / 2 - 2..n / 2 + 2).any(|x| near_edge(&shown[n / 2 * n + x])));
        }
        assert!(widths[0].abs_diff(widths[1]) <= 1);
        let shown = draw(
            &mut gpu,
            preview.clone(),
            &doc,
            colors,
            64,
            CanvasView::Preview,
        );
        for (actual, expected) in shown.iter().zip(baseline.chunks_exact(4)) {
            assert_rgba(*actual, expected.try_into().unwrap());
        }
        assert_eq!(
            baseline,
            export(&gpu, preview.gpu.clone())
                .render(&doc, 0., FULL)
                .unwrap()
        );
    }
    assert!(
        interiors[0] != interiors[1]
            && interiors[1] != interiors[2]
            && interiors[0] != interiors[2]
    );
}

#[test]
fn mask_overlay_review_pngs_when_requested() {
    crate::test_gpu_group::assert_gpu_test_group();
    let Some(dir) = std::env::var_os("LOOP_ANIM_REVIEW_PNG_DIR") else {
        return;
    };
    let mut gpu = OffscreenGpu::new();
    std::fs::create_dir_all(&dir).unwrap();
    // Work pixels equal output pixels, so the soft circle has a 12px feather.
    let alpha: Vec<f32> = (0..512 * 512)
        .map(|i| {
            let x = (i % 512) as f32 + 0.5;
            let y = (i / 512) as f32 + 0.5;
            let distance = ((x - 142.).powi(2) + (y - 256.).powi(2)).sqrt();
            let t = ((distance - 88.) / 12.).clamp(0., 1.);
            let circle = 1. - t * t * (3. - 2. * t);
            let rectangle: f32 = if (310. ..450.).contains(&x) && (156. ..356.).contains(&y) {
                1.
            } else {
                0.
            };
            circle.max(rectangle)
        })
        .collect();
    for background in ["light", "dark", "color"] {
        let pixels = (0..512 * 512)
            .map(|i| {
                let x = (i % 512) as f32 / 511.;
                let y = (i / 512) as f32 / 511.;
                let stripe = if (i % 512 + i / 512 / 2) % 60 < 30 {
                    0.04
                } else {
                    -0.04
                };
                let rgb = match background {
                    "light" => [0.78 + 0.18 * x, 0.79 + 0.15 * y, 0.86 - 0.1 * y],
                    "dark" => [0.03 + 0.12 * x, 0.05 + 0.12 * y, 0.1 + 0.12 * x],
                    _ => std::array::from_fn(|c| {
                        0.5 + 0.4 * (std::f32::consts::TAU * (x + c as f32 / 3.)).cos()
                    }),
                };
                let rgb = rgb.map(|v| ((v + stripe).clamp(0., 1.) * 255.).round() as u8);
                egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2])
            })
            .collect();
        let source = egui::ColorImage::new([512, 512], pixels);
        let mut doc = make_doc(vec![EffectKind::Turbulence.effect()]);
        doc.work_size = [512, 512];
        let resources = install_mask(&gpu, &source, &mut doc, alpha.clone());
        let preview = LoopAnimPreview::new(&gpu.device, resources, FORMAT);
        for (preset, name) in crate::app::LocalAdjustMaskColorPreset::ALL
            .into_iter()
            .zip(["pink_cyan", "cyan_orange", "yellow_violet"])
        {
            let shown = draw(
                &mut gpu,
                preview.clone(),
                &doc,
                preset.colors(),
                512,
                CanvasView::Edit,
            );
            image::RgbaImage::from_raw(512, 512, shown.into_iter().flatten().collect())
                .unwrap()
                .save(
                    std::path::Path::new(&dir)
                        .join(format!("mask_overlay_{background}_{name}.png")),
                )
                .unwrap();
        }
    }
}

#[test]
fn mask_edge_logical_width_scales_for_sharp_and_feathered_masks() {
    crate::test_gpu_group::assert_gpu_test_group();
    let mut gpu = OffscreenGpu::new();
    let source = egui::ColorImage::filled([64, 64], egui::Color32::BLACK);
    for feather in [false, true] {
        let mut doc = make_doc(vec![EffectKind::Turbulence.effect()]);
        let alpha = (0..4096)
            .map(|i| {
                if feather {
                    ((32. - (i % 64) as f32 - 0.5) / 8. + 0.5).clamp(0., 1.)
                } else if i % 64 < 32 {
                    1.
                } else {
                    0.
                }
            })
            .collect();
        let resources = install_mask(&gpu, &source, &mut doc, alpha);
        let preview = LoopAnimPreview::new(&gpu.device, resources, FORMAT);
        let mut widths = Vec::new();
        for scale in [1., 2.] {
            let paint = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.));
            let edge = (64. * scale) as u32;
            let pixels = gpu.render_scaled(
                &[callback(
                    paint,
                    LoopAnimShaderCallback {
                        overlay_colors: crate::app::LocalAdjustMaskPreviewColors {
                            base_rgb: [0; 3],
                            edit_rgb: [0; 3],
                            boundary_rgb: [255; 3],
                        },
                        view: CanvasView::Edit,
                        overlay: Some(SlotId::Layer(doc.layers[0].id)),
                        preview: preview.clone(),
                        doc: Arc::new(doc.clone()),
                        phase: 0.,
                        paint,
                        crop: FULL,
                    },
                )],
                [edge, edge],
                [0; 4],
                scale,
            );
            let n = edge as usize;
            widths.push(
                pixels[n * (n / 2)..n * (n / 2 + 1)]
                    .iter()
                    .filter(|pixel| pixel[0] > 128)
                    .count(),
            );
        }
        assert!(
            (1..=3).contains(&widths[0]),
            "feather={feather}, widths={widths:?}"
        );
        assert!(
            widths[1].abs_diff(widths[0] * 2) <= 1,
            "feather={feather}, widths={widths:?}"
        );
    }
}
