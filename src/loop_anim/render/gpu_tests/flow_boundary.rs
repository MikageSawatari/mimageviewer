use super::*;

#[test]
fn flow_never_pulls_frozen_colors_into_moving_background() {
    assert_flow_source_permissions(true, false);
}

#[test]
fn flow_never_pulls_colors_from_outside_its_layer_mask() {
    assert_flow_source_permissions(false, false);
}

#[test]
fn flow_uses_unshifted_color_when_both_source_positions_are_forbidden() {
    assert_flow_source_permissions(false, true);
}

fn assert_flow_source_permissions(freeze: bool, isolated_pixel: bool) {
    crate::test_gpu_group::assert_gpu_test_group();
    let mut gpu = OffscreenGpu::new();
    let source = egui::ColorImage::new(
        [64, 64],
        (0..4096)
            .map(|i| {
                if i % 64 < 32 {
                    egui::Color32::RED
                } else {
                    egui::Color32::BLUE
                }
            })
            .collect(),
    );
    let mut doc = make_doc(vec![EffectKind::Flow.effect()]);
    let LoopAnimEffect::Flow(p) = &mut doc.layers[0].effect else {
        unreachable!()
    };
    p.paths = vec![vec![[0.1, 0.5], [0.9, 0.5]]];
    p.distance = 0.25;
    p.cycles = 1;
    p.blend = FlowBlend::Smooth;
    let field = crate::loop_anim::derive::build_flow_field(
        SIZE,
        &p.paths,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    let alpha: Vec<f32> = (0..4096)
        .map(|i| {
            let allowed = if isolated_pixel {
                i % 64 == 35
            } else {
                (i % 64 < 32) == freeze
            };
            if allowed { 1. } else { 0. }
        })
        .collect();
    let mask = AnimMask {
        source: local_adjust_core::LocalMask::Raster(local_adjust_core::RasterMask {
            width: 64,
            height: 64,
            alpha: Arc::new(alpha.clone()),
        }),
        feather_px: 0.,
        ..Default::default()
    };
    let slot = if freeze {
        doc.freeze = Some(mask);
        doc.freeze_enabled = true;
        SlotId::Freeze
    } else {
        doc.layers[0].mask = mask;
        SlotId::Layer(0)
    };
    let mut target = snapshot(&doc, 1.);
    target
        .units
        .insert(UploadUnit::FlowField(SlotId::Layer(0)), Arc::new(field));
    let DerivedData::LayerUniforms(mut uniforms) = target.units
        [&UploadUnit::LayerUniforms(SlotId::Layer(0))]
        .as_ref()
        .clone()
    else {
        unreachable!()
    };
    uniforms.mask_constant = None;
    if freeze {
        uniforms.effect = None;
    }
    target.units.insert(
        UploadUnit::LayerUniforms(slot),
        Arc::new(DerivedData::LayerUniforms(uniforms)),
    );
    target.units.insert(
        UploadUnit::Mask(slot),
        Arc::new(DerivedData::Mask {
            size: SIZE,
            upload: alpha.iter().map(|a| (a * 255.) as u8).collect(),
            alpha,
        }),
    );
    let mut set = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap();
    set.ensure_layout(&gpu.device, &gpu.queue, &target);
    for (unit, data) in target.units {
        set.upload_unit(&gpu.device, &gpu.queue, unit, &data)
            .unwrap();
    }
    let resources = Arc::new(set);
    let renderer = export(&gpu, resources.clone());
    // 16px per cycle and eighth-cycle steps give integer-pixel offsets, so
    // bilinear interpolation of the source/mask boundary cannot hide a leak.
    // Before the fix, at phase=.25, x=35 reads blue q1=x=39 and red q2=x=31 with
    // weights .5/.5: red=127.5. Both new permissions reject the red sample.
    let flow = crate::loop_anim::timing::flow_phases(0.25, 0.);
    assert_eq!(
        crate::loop_anim::timing::flow_sample_weights(
            flow,
            1.,
            if freeze { [1., 0.] } else { [1., 1.] },
            if isolated_pixel {
                [0., 0.]
            } else if freeze {
                [1., 1.]
            } else {
                [1., 0.]
            }
        ),
        if isolated_pixel {
            [0., 0., 1.]
        } else {
            [0.5, 0., 0.5]
        }
    );
    for frame in 0..8 {
        let phase = frame as f32 / 8.;
        let result = renderer.render(&doc, phase, FULL).unwrap();
        let shown = preview(&mut gpu, resources.clone(), &doc, phase, FULL);
        for y in 0..64 {
            for x in 0..64 {
                let exported = pixel(&result, x, y);
                assert_rgba(shown[y * 64 + x], exported);
                if x >= 35 {
                    assert!(
                        exported[0] <= 2 && exported[2] >= 253,
                        "forbidden color: freeze={freeze}, phase={phase}, ({x},{y})={exported:?}"
                    );
                } else if x < 32 {
                    assert_rgba(exported, [255, 0, 0, 255]);
                }
            }
        }
    }
}

// Diagnostic fixture: one straight line excludes nearest-line transitions in
// the field, while the blue texture and upper-half mask reach the right edge.
#[test]
fn flow_patchy_edge_boundary_review_pngs_when_requested() {
    crate::test_gpu_group::assert_gpu_test_group();
    let gpu = OffscreenGpu::new();
    let size = [512, 512];
    let pixels = (0..512 * 512)
        .map(|i| {
            let x = (i % 512) as f32 / 511.;
            let y = (i / 512) as f32 / 511.;
            let wave = (x * 170. + y * 20.).sin() * 35.;
            egui::Color32::from_rgb(
                (40. + wave) as u8,
                (110. + wave + 30. * y) as u8,
                (180. + wave) as u8,
            )
        })
        .collect();
    let source = egui::ColorImage::new([512, 512], pixels);
    let mut doc = make_doc(vec![EffectKind::Flow.effect()]);
    doc.work_size = size;
    doc.basis.composed_size = size;
    let LoopAnimEffect::Flow(p) = &mut doc.layers[0].effect else {
        unreachable!()
    };
    p.paths = vec![vec![[0.1, 0.25], [0.99, 0.25]]];
    p.distance = 0.080;
    p.blend = FlowBlend::Patchy;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let field = crate::loop_anim::derive::build_flow_field(size, &p.paths, &cancel).unwrap();
    let DerivedData::FlowField { vectors, .. } = &field else {
        unreachable!()
    };
    assert!(
        vectors
            .iter()
            .all(|v| (v[0] - 1.).abs() < 1e-5 && v[1].abs() < 1e-5),
        "one straight line must not introduce a flow-field seam"
    );
    let mut target = snapshot(&doc, 1.);
    target
        .units
        .insert(UploadUnit::FlowField(SlotId::Layer(0)), Arc::new(field));
    let alpha: Vec<f32> = (0..512 * 512)
        .map(|i| ((270. - (i / 512) as f32) / 12.).clamp(0., 1.))
        .collect();
    let DerivedData::LayerUniforms(u) = Arc::make_mut(
        target
            .units
            .get_mut(&UploadUnit::LayerUniforms(SlotId::Layer(0)))
            .unwrap(),
    ) else {
        unreachable!()
    };
    u.mask_constant = None;
    target.units.insert(
        UploadUnit::Mask(SlotId::Layer(0)),
        Arc::new(DerivedData::Mask {
            size,
            upload: alpha.iter().map(|v| (v * 255.) as u8).collect(),
            alpha,
        }),
    );
    let mut resources = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap();
    resources.ensure_layout(&gpu.device, &gpu.queue, &target);
    for (unit, data) in target.units {
        resources
            .upload_unit(&gpu.device, &gpu.queue, unit, &data)
            .unwrap();
    }
    let mut renderer = LoopAnimFrameRenderer::new(
        gpu.device.clone(),
        gpu.queue.clone(),
        Arc::new(resources),
        size,
    )
    .unwrap();
    let dir = std::env::var_os("LOOP_ANIM_REVIEW_PNG_DIR");
    if let Some(dir) = &dir {
        std::fs::create_dir_all(dir).unwrap();
    }
    for (index, phase) in [0., 0.125, 0.25, 0.375, 0.5, 0.75].into_iter().enumerate() {
        let bytes = renderer.render(&doc, phase, FULL).unwrap();
        // Average horizontal red-channel differences in the sea. Report the
        // largest excess over neighbouring columns, not a guessed seam location.
        let differences: Vec<f32> = (1..512)
            .map(|x| {
                (40..210)
                    .map(|y| {
                        let at = (y * 512 + x) * 4;
                        (bytes[at] as f32 - bytes[at - 4] as f32).abs()
                    })
                    .sum::<f32>()
                    / 170.
            })
            .collect();
        let (column, excess) = (3..507)
            .map(|i| {
                let surrounding = (differences[i - 2]
                    + differences[i - 1]
                    + differences[i + 1]
                    + differences[i + 2])
                    / 4.;
                (i + 1, differences[i] - surrounding)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        eprintln!(
            "flow phase={phase}: largest column excess x={column} ({:.2}%), excess={excess:.3}",
            column as f32 / 512. * 100.
        );
        eprintln!(
            "column jump candidate (excess > 12 red levels): {}",
            excess > 12.
        );
        assert!(excess.is_finite());
        if let Some(dir) = &dir {
            image::RgbaImage::from_raw(512, 512, bytes)
                .unwrap()
                .save(std::path::Path::new(dir).join(format!("flow_patchy_edge_phase_{index}.png")))
                .unwrap();
            std::fs::write(
                std::path::Path::new(dir)
                    .join(format!("flow_patchy_edge_phase_{index}_columns.csv")),
                differences
                    .iter()
                    .enumerate()
                    .map(|(i, v)| format!("{},{}\n", i + 1, v))
                    .collect::<String>(),
            )
            .unwrap();
        }
    }
    assert_eta_continuity_for_seeds(
        &gpu,
        &mut renderer,
        &doc,
        dir.as_deref().map(std::path::Path::new),
    );
    if let Some(dir) = &dir {
        write_flow_stages(&gpu, &mut renderer, &doc, std::path::Path::new(dir));
    }
}

fn flow_stage_shader(source: &str, expression: &str) -> String {
    let accumulate = "total+=weight; flow_color+=weight*c;";
    assert!(source.contains(accumulate));
    if expression.is_empty() {
        source.to_owned()
    } else {
        source.replace(accumulate, &format!("{accumulate} return {expression};"))
    }
}

fn assert_eta_continuity_for_seeds(
    gpu: &OffscreenGpu,
    renderer: &mut LoopAnimFrameRenderer,
    doc: &LoopAnimDoc,
    dir: Option<&std::path::Path>,
) {
    // The product shader computes eta; only the fragment output is replaced.
    // Run even without an output directory. Do not judge the striped final color.
    let shader = flow_stage_shader(SHADER, "vec4(vec3(eta),1.)");
    let eta_pipeline = pipeline_with_source(
        &gpu.device,
        &layout(&gpu.device),
        wgpu::TextureFormat::Rgba8Unorm,
        &shader,
    );
    let product_pipeline = std::mem::replace(&mut renderer.draw.pipeline, eta_pipeline);
    let slot = SlotId::Layer(doc.layers[0].id);
    let original = renderer.gpu.uniforms[&slot].clone();
    let mut patterns = Vec::new();
    for seed in [0, 17, 1023] {
        let mut seeded = doc.clone();
        let LoopAnimEffect::Flow(p) = &mut seeded.layers[0].effect else {
            unreachable!()
        };
        p.seed = seed;
        // This fixture gives the renderer sole ownership of its GPU set.
        // frame_bytes reads its CPU uniforms on every render, so keep the
        // derived effect in step with the document instead of changing only it.
        Arc::get_mut(&mut renderer.gpu)
            .unwrap()
            .uniforms
            .get_mut(&slot)
            .unwrap()
            .effect = Some(seeded.layers[0].effect.clone());
        let bytes = renderer.render(&seeded, 0.25, FULL).unwrap();
        let value = |x: usize, y: usize| bytes[(y * 512 + x) * 4];
        let mut horizontal = 0;
        let mut vertical = 0;
        for y in 64..250 {
            for x in 0..512 {
                if x > 0 {
                    horizontal = horizontal.max(value(x, y).abs_diff(value(x - 1, y)));
                }
                if y > 64 {
                    vertical = vertical.max(value(x, y).abs_diff(value(x, y - 1)));
                }
            }
        }
        eprintln!("eta seed={seed}: max horizontal={horizontal}, vertical={vertical} (u8)");
        let pattern: Vec<u8> = (64..250)
            .flat_map(|y| (0..512).map(move |x| (x, y)))
            .map(|(x, y)| value(x, y))
            .collect();
        let column_range = (0..512)
            .map(|x| {
                let (lo, hi) = (64..250)
                    .map(|y| value(x, y))
                    .fold((u8::MAX, 0), |(lo, hi), v| (lo.min(v), hi.max(v)));
                hi - lo
            })
            .max()
            .unwrap();
        assert!(
            column_range > 64,
            "eta must vary within columns: seed={seed}, range={column_range}"
        );
        patterns.push(pattern);

        if let Some(dir) = dir {
            let prefix = format!("flow_patchy_mask_eta_seed_{seed}");
            image::RgbaImage::from_raw(512, 512, bytes.clone())
                .unwrap()
                .save(dir.join(format!("{prefix}.png")))
                .unwrap();
            let mut csv = String::from("x,y,eta_u8\n");
            for y in 64..250 {
                for x in 0..512 {
                    csv.push_str(&format!("{x},{y},{}\n", value(x, y)));
                }
            }
            std::fs::write(dir.join(format!("{prefix}.csv")), csv).unwrap();
        }
        // Requester measured 184 before the fix, versus <=6 in connected areas.
        // 16 tolerates normal smooth variation/UNORM8 quantization, not the seam.
        assert!(
            horizontal <= 16 && vertical <= 16,
            "eta discontinuity seed={seed}: horizontal={horizontal}, vertical={vertical}"
        );
    }
    for a in 0..patterns.len() {
        for b in a + 1..patterns.len() {
            let mean = patterns[a]
                .iter()
                .zip(&patterns[b])
                .map(|(x, y)| f32::from(x.abs_diff(*y)))
                .sum::<f32>()
                / patterns[a].len() as f32;
            assert!(
                mean > 8.,
                "eta seeds must change the pattern: {a}/{b}, mean={mean}"
            );
        }
    }
    // Probe actual WGSL cell_random at cell.y==seed, not a CPU copy. The old
    // symmetric XOR made all these matched rows identical for stream zero.
    let row_shader = flow_stage_shader(
        SHADER,
        "vec4(cell_random(vec2<i32>(i32(floor(v.position.x)),i32(l.params.z)),u32(l.params.z),0u),cell_random(vec2<i32>(i32(floor(v.position.x)),i32(l.params.z)),u32(l.params.z)^1u,0u),0.,1.)",
    );
    renderer.draw.pipeline = pipeline_with_source(
        &gpu.device,
        &layout(&gpu.device),
        wgpu::TextureFormat::Rgba8Unorm,
        &row_shader,
    );
    let mut seed_rows: Vec<(u32, Vec<u8>)> = Vec::new();
    for seed in [0, 11, 17, 1023] {
        let mut seeded = doc.clone();
        let LoopAnimEffect::Flow(p) = &mut seeded.layers[0].effect else {
            unreachable!()
        };
        p.seed = seed;
        Arc::get_mut(&mut renderer.gpu)
            .unwrap()
            .uniforms
            .get_mut(&slot)
            .unwrap()
            .effect = Some(seeded.layers[0].effect.clone());
        let bytes = renderer.render(&seeded, 0.25, FULL).unwrap();
        let row: Vec<u8> = (0..512).map(|x| bytes[(64 * 512 + x) * 4]).collect();
        let same_row_other_seed_mean = (0..512)
            .map(|x| {
                let i = (64 * 512 + x) * 4;
                f32::from(bytes[i].abs_diff(bytes[i + 1]))
            })
            .sum::<f32>()
            / 512.;
        assert!(
            same_row_other_seed_mean > 8.,
            "seed={seed}: same row must respond to a different seed"
        );
        for (previous_seed, previous) in &seed_rows {
            let mean = row
                .iter()
                .zip(previous)
                .map(|(a, b)| f32::from(a.abs_diff(*b)))
                .sum::<f32>()
                / 512.;
            assert!(
                mean > 8.,
                "cell.y==seed rows cancel: {previous_seed}/{seed}, mean={mean}"
            );
        }
        seed_rows.push((seed, row));
    }
    Arc::get_mut(&mut renderer.gpu)
        .unwrap()
        .uniforms
        .insert(slot, original);
    renderer.draw.pipeline = product_pipeline;
}

fn write_flow_stages(
    gpu: &OffscreenGpu,
    renderer: &mut LoopAnimFrameRenderer,
    doc: &LoopAnimDoc,
    dir: &std::path::Path,
) {
    let baseline = renderer.render(doc, 0.25, FULL).unwrap();
    // Replace only test shader source, never the product shader or its uniforms.
    // Full-mask is equivalent to a single active mask of one; smooth is the
    // FlowBlend::Smooth branch (eta=0). All other source/field/layout data match.
    let stages = [
        ("eta", "vec4(vec3(eta),1.)"),
        ("weight", "vec4(vec3(weight),1.)"),
        ("total", "vec4(vec3(total),1.)"),
        ("phase_weights", "vec4(f1,w1,f2,w2)"),
        ("sample_1", "vec4(p-delta-direction*(f1-.5),0.,1.)"),
        ("sample_2", "vec4(p-delta-direction*(f2-.5),0.,1.)"),
        ("color", ""),
    ];
    std::fs::write(dir.join("flow_stage_layout.txt"),
        "source=512x512; work=composed=512x512; field=512x512; mask=512x512; crop=0,0,1,1; single flow layer; phase=.25; rows=64..250; PNG/CSV channels are UNORM8 (divide by 255). phase_weights alpha=w2. sample positions are clipped to [0,1] by UNORM8, but are in range around x=448.\n").unwrap();
    for variant in ["patchy_mask", "smooth_mask", "patchy_full"] {
        let mut source = SHADER.to_owned();
        if variant == "smooth_mask" {
            source = source.replace("eta=.5+.5*noise2(p*8.,l.params.z);", "eta=0.;");
        }
        if variant == "patchy_full" {
            source = source.replace(
                "let weight=moving*mask_at(l.header.y,l.header.z,p);",
                "let weight=1.;",
            );
            source = source.replace(
                "let permission=flow_sample_permission(layer,center);",
                "let permission=1.;",
            );
        }
        for (stage, expression) in stages {
            let shader = flow_stage_shader(&source, expression);
            renderer.draw.pipeline = pipeline_with_source(
                &gpu.device,
                &layout(&gpu.device),
                wgpu::TextureFormat::Rgba8Unorm,
                &shader,
            );
            let bytes = renderer.render(doc, 0.25, FULL).unwrap();
            if variant == "patchy_mask" && stage == "color" {
                assert_eq!(
                    bytes, baseline,
                    "diagnostic color must match product output"
                );
            }
            let prefix = format!("flow_{variant}_stage_{stage}");
            image::RgbaImage::from_raw(512, 512, bytes.clone())
                .unwrap()
                .save(dir.join(format!("{prefix}.png")))
                .unwrap();
            let mut csv = String::from("x,y,r_u8,g_u8,b_u8,a_u8\n");
            for y in 64..250 {
                for x in 0..512 {
                    let i = (y * 512 + x) * 4;
                    csv.push_str(&format!(
                        "{x},{y},{},{},{},{}\n",
                        bytes[i],
                        bytes[i + 1],
                        bytes[i + 2],
                        bytes[i + 3]
                    ));
                }
            }
            std::fs::write(dir.join(format!("{prefix}.csv")), csv).unwrap();
        }
    }
}

struct LargeFlowFixture {
    doc: LoopAnimDoc,
    gpu: Arc<LoopAnimGpuSet>,
    permission: Vec<f32>,
    colors: Vec<[f32; 4]>,
}

fn large_flow_fixture(gpu: &OffscreenGpu, band: bool) -> LargeFlowFixture {
    let edge = 1280;
    let colors: Vec<_> = (0..edge)
        .map(|x| {
            if if band {
                (615..665).contains(&x)
            } else {
                x >= 640
            } {
                egui::Color32::BLUE
            } else {
                egui::Color32::RED
            }
        })
        .collect();
    let source = egui::ColorImage::new([edge, edge], colors.repeat(edge));
    let mut doc = make_doc(vec![EffectKind::Flow.effect()]);
    doc.work_size = [1280, 1280];
    doc.basis.composed_size = doc.work_size;
    doc.period_s = 3.;
    let LoopAnimEffect::Flow(p) = &mut doc.layers[0].effect else {
        unreachable!()
    };
    p.paths = vec![vec![[0.1, 0.5], [0.9, 0.5]]];
    p.distance = 0.125;
    p.cycles = 2;
    p.blend = FlowBlend::Smooth;
    let raw: Vec<f32> = (0..edge * edge)
        .map(|i| {
            if if band {
                (615..665).contains(&(i % edge))
            } else {
                i % edge < 640
            } {
                1.
            } else {
                0.
            }
        })
        .collect();
    let mask = AnimMask {
        source: local_adjust_core::LocalMask::Raster(local_adjust_core::RasterMask {
            width: edge,
            height: edge,
            alpha: Arc::new(raw),
        }),
        feather_px: if band { 12. } else { 0. },
        ..Default::default()
    };
    let image = local_adjust_core::RgbaImageBuf::new(
        edge,
        edge,
        source.pixels().iter().flat_map(|p| p.to_array()).collect(),
    )
    .unwrap();
    // Use the same mask evaluation/UNORM rounding as derive::evaluate_anim_mask.
    let alpha = local_adjust_core::evaluate_mask_with_cancel(image.as_ref(), &mask.as_spec(), None)
        .unwrap();
    let upload: Vec<u8> = alpha
        .iter()
        .map(|a| (a.clamp(0., 1.) * 255.).round() as u8)
        .collect();
    let permission = upload[640 * edge..641 * edge]
        .iter()
        .map(|&a| {
            if band {
                a as f32 / 255.
            } else {
                1. - a as f32 / 255.
            }
        })
        .collect();
    let slot = if band {
        doc.layers[0].mask = mask;
        SlotId::Layer(0)
    } else {
        doc.freeze = Some(mask);
        doc.freeze_enabled = true;
        SlotId::Freeze
    };
    // snapshot's constant rightward field is the field of this straight line.
    let mut target = snapshot(&doc, 1.);
    let DerivedData::LayerUniforms(mut uniform) = target.units
        [&UploadUnit::LayerUniforms(SlotId::Layer(0))]
        .as_ref()
        .clone()
    else {
        unreachable!()
    };
    uniform.mask_constant = None;
    if !band {
        uniform.effect = None;
    }
    target.units.insert(
        UploadUnit::LayerUniforms(slot),
        Arc::new(DerivedData::LayerUniforms(uniform)),
    );
    target.units.insert(
        UploadUnit::Mask(slot),
        Arc::new(DerivedData::Mask {
            size: doc.work_size,
            alpha,
            upload,
        }),
    );
    let mut set = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap();
    set.ensure_layout(&gpu.device, &gpu.queue, &target);
    for (unit, data) in target.units {
        set.upload_unit(&gpu.device, &gpu.queue, unit, &data)
            .unwrap();
    }
    LargeFlowFixture {
        doc,
        gpu: Arc::new(set),
        permission,
        colors: colors
            .iter()
            .map(|c| c.to_array().map(|v| v as f32 / 255.))
            .collect(),
    }
}

fn large_flow_cpu_color(f: &LargeFlowFixture, phase: f32, x: usize) -> [u8; 4] {
    use crate::loop_anim::timing::{flow_phase_color, flow_phases, flow_source_sample};
    let phases = flow_phases(crate::loop_anim::timing::cycle_phase(phase, 2), 0.);
    let base = f.colors[x];
    let destination = f.permission[x];
    let mut flow = [0.; 4];
    for i in 0..2 {
        let at = (x as f32 - 160. * (phases.phase[i] - 0.5)).clamp(0., 1279.);
        let left = at.floor() as usize;
        let right = (left + 1).min(1279);
        let mix = at.fract();
        let sample = flow_source_sample(
            [
                f.colors[left],
                f.colors[right],
                f.colors[left],
                f.colors[right],
            ],
            [1. - mix, mix, 0., 0.],
            [
                f.permission[left],
                f.permission[right],
                f.permission[left],
                f.permission[right],
            ],
        );
        let color = flow_phase_color(sample, destination, base);
        for c in 0..4 {
            flow[c] += phases.weight[i] * color[c];
        }
    }
    std::array::from_fn(|c| {
        ((1. - destination) * base[c] + destination * flow[c])
            .mul_add(255., 0.)
            .round() as u8
    })
}

#[test]
fn flow_fractional_samples_do_not_pull_frozen_red_at_frames_9_10_11() {
    crate::test_gpu_group::assert_gpu_test_group();
    let gpu = OffscreenGpu::new();
    let f = large_flow_fixture(&gpu, false);
    let renderer = LoopAnimFrameRenderer::new(
        gpu.device.clone(),
        gpu.queue.clone(),
        f.gpu.clone(),
        [1280, 1280],
    )
    .unwrap();
    for frame in [9, 10, 11] {
        let phase = crate::loop_anim::timing::frame_phase(frame, 90);
        let result = renderer.render(&f.doc, phase, FULL).unwrap();
        for y in [1, 640, 1278] {
            for x in 643..1280 {
                let pixel: [u8; 4] = result[(y * 1280 + x) * 4..(y * 1280 + x + 1) * 4]
                    .try_into()
                    .unwrap();
                assert!(
                    pixel[0] <= 2 && pixel[2] >= 253,
                    "frame={frame}, ({x},{y})={pixel:?}"
                );
                if y == 640 && x == 675 {
                    assert_rgba(pixel, large_flow_cpu_color(&f, phase, x));
                }
            }
        }
    }
}

#[test]
fn flow_feathered_50px_band_stays_blue_and_changes_continuously() {
    crate::test_gpu_group::assert_gpu_test_group();
    let gpu = OffscreenGpu::new();
    let f = large_flow_fixture(&gpu, true);
    let renderer = LoopAnimFrameRenderer::new(
        gpu.device.clone(),
        gpu.queue.clone(),
        f.gpu.clone(),
        [1280, 1280],
    )
    .unwrap();
    let mut previous: Option<[u8; 4]> = None;
    // Includes the exact 30fps frames 10,11,12,13 and quarter-frame intervals.
    for tick in 0..=12 {
        let phase = crate::loop_anim::timing::phase((10. + tick as f64 / 4.) / 90.);
        let result = renderer.render(&f.doc, phase, FULL).unwrap();
        let at = (640 * 1280 + 640) * 4;
        let pixel: [u8; 4] = result[at..at + 4].try_into().unwrap();
        assert!(
            pixel[0] <= 32 && pixel[2] >= 223,
            "tick={tick}, pixel={pixel:?}"
        );
        assert_rgba(pixel, large_flow_cpu_color(&f, phase, 640));
        if let Some(previous) = previous {
            assert!(
                pixel
                    .iter()
                    .zip(previous)
                    .all(|(&a, b)| a.abs_diff(b) <= 12),
                "tick={tick}, {previous:?} -> {pixel:?}"
            );
        }
        previous = Some(pixel);
    }
}

#[test]
fn flow_uniform_half_permission_preserves_phase_motion_strength() {
    crate::test_gpu_group::assert_gpu_test_group();
    let gpu = OffscreenGpu::new();
    let source = image(true);
    let doc = make_doc(vec![EffectKind::Flow.effect()]);
    let full = export(&gpu, install(&gpu, &source, &doc, 1.));
    let half = export(&gpu, install(&gpu, &source, &doc, 0.5));
    for phase in [0.1, 0.2, 0.37] {
        let a = full.render(&doc, phase, FULL).unwrap();
        let b = half.render(&doc, phase, FULL).unwrap();
        for (i, pixel) in b.chunks_exact(4).enumerate() {
            let original = source.pixels()[i].to_array();
            let expected = std::array::from_fn(|c| {
                ((original[c] as f32 + a[i * 4 + c] as f32) * 0.5).round() as u8
            });
            assert_rgba(pixel.try_into().unwrap(), expected);
        }
    }
}
