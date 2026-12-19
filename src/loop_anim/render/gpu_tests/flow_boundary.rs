use super::*;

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
