use super::*;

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
    doc.layers[0].mask.source =
        local_adjust_core::LocalMask::Raster(local_adjust_core::RasterMask {
            width: 64,
            height: 64,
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
            size: SIZE,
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
    let pixels = (0..64)
        .flat_map(|y| {
            (0..64).map(move |x| {
                let stripe = if (x + y / 2) % 12 < 6 { 20 } else { 0 };
                egui::Color32::from_rgb(
                    (60 + x * 2 + stripe) as u8,
                    (45 + y * 2 + stripe) as u8,
                    (100 + x + stripe) as u8,
                )
            })
        })
        .collect();
    let source = egui::ColorImage::new([64, 64], pixels);
    let mut doc = make_doc(vec![EffectKind::Turbulence.effect()]);
    let resources = masked_resources(&gpu, &source, &mut doc, true);
    let preview = LoopAnimPreview::new(&gpu.device, resources, FORMAT);
    std::fs::create_dir_all(&dir).unwrap();
    for (preset, name) in crate::app::LocalAdjustMaskColorPreset::ALL
        .into_iter()
        .zip([
            "mask_overlay_pink_cyan.png",
            "mask_overlay_cyan_orange.png",
            "mask_overlay_yellow_violet.png",
        ])
    {
        let shown = draw(
            &mut gpu,
            preview.clone(),
            &doc,
            preset.colors(),
            512,
            CanvasView::Edit,
        );
        let bytes = shown.into_iter().flatten().collect();
        image::RgbaImage::from_raw(512, 512, bytes)
            .unwrap()
            .save(std::path::Path::new(&dir).join(name))
            .unwrap();
    }
}
