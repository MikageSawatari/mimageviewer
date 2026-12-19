//! GPU-only checks of the production WGSL, including wider-neighborhood oracles.
use super::*;

fn solid(color: [u8; 4]) -> egui::ColorImage {
    egui::ColorImage::filled(
        [64, 64],
        egui::Color32::from_rgba_premultiplied(color[0], color[1], color[2], color[3]),
    )
}

fn stage_d_effects() -> Vec<LoopAnimEffect> {
    let mut effects: Vec<_> = [
        EffectKind::Flicker,
        EffectKind::Sparkle,
        EffectKind::LightSweep,
        EffectKind::HueCycle,
        EffectKind::Particles,
    ]
    .into_iter()
    .map(EffectKind::effect)
    .collect();
    if let LoopAnimEffect::Flicker(p) = &mut effects[0] {
        p.cycles = 1;
    }
    if let LoopAnimEffect::Sparkle(p) = &mut effects[1] {
        p.threshold = 0.6;
        p.grain = 0.04;
        p.length = 0.04;
    }
    if let LoopAnimEffect::Particles(p) = &mut effects[4] {
        p.size = 0.04;
        p.density = 256.;
    }
    if let LoopAnimEffect::HueCycle(p) = &mut effects[3] {
        p.cycles = 1;
    }
    effects
}

// This is the same shader, resources, uniform packing and readback path. Tests
// may expose a helper or expand its neighborhood; no CPU renderer is maintained.
fn shader_renderer(
    gpu: &OffscreenGpu,
    resources: Arc<LoopAnimGpuSet>,
    shader: String,
) -> LoopAnimFrameRenderer {
    let mut renderer = export(gpu, resources);
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("stage D GPU probe"),
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
    let bindings = layout(&gpu.device);
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bindings)],
            immediate_size: 0,
        });
    renderer.draw.pipeline = gpu
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
    renderer
}

fn probe_shader(body: &str) -> String {
    format!(
        "{}\n@fragment fn fs_main(v: Vertex) -> @location(0) vec4<f32> {{ {} }}",
        SHADER.split("@fragment fn fs_main").next().unwrap(),
        body
    )
}

#[test]
fn flicker_sine_pulse_and_underlay_are_encoded_srgb() {
    let gpu = OffscreenGpu::new();
    let source = solid([32, 48, 64, 128]);
    for waveform in [FlickerWaveform::Sine, FlickerWaveform::Pulse] {
        let doc = make_doc(vec![LoopAnimEffect::Flicker(FlickerParams {
            strength: 0.5,
            waveform,
            cycles: 1,
        })]);
        let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
        // At a quarter turn both waveforms peak at 1; underlay is applied first.
        let result = renderer.render(&doc, 0.25, FULL).unwrap();
        let expected = std::array::from_fn(|c| {
            if c == 3 {
                255
            } else {
                ((f32::from([32_u8, 48, 64][c]) + f32::from(doc.underlay[c]) * (127. / 255.)) * 1.5)
                    .round() as u8
            }
        });
        assert_rgba(pixel(&result, 32, 32), expected);
        let trough = renderer.render(&doc, 0.75, FULL).unwrap();
        let gain = if waveform == FlickerWaveform::Sine {
            0.5
        } else {
            1.
        };
        let expected = std::array::from_fn(|c| {
            if c == 3 {
                255
            } else {
                ((f32::from([32_u8, 48, 64][c]) + f32::from(doc.underlay[c]) * (127. / 255.))
                    * gain)
                    .round() as u8
            }
        });
        assert_rgba(pixel(&trough, 32, 32), expected);
    }
}

#[test]
fn sweep_screen_add_formula_and_diagonal_endpoints() {
    let gpu = OffscreenGpu::new();
    let source = solid([64, 96, 128, 255]);
    for blend in [LightSweepBlend::Screen, LightSweepBlend::Add] {
        for angle in [0., std::f32::consts::FRAC_PI_4, -2.3] {
            let doc = make_doc(vec![LoopAnimEffect::LightSweep(LightSweepParams {
                angle,
                width: 0.4,
                softness: 0.06,
                strength: 0.5,
                color: [255, 0, 0],
                blend,
                cycles: 1,
            })]);
            let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
            let center = renderer.render(&doc, 0.5, FULL).unwrap();
            assert_rgba(
                pixel(&center, 32, 32),
                [
                    if blend == LightSweepBlend::Screen {
                        160
                    } else {
                        192
                    },
                    96,
                    128,
                    255,
                ],
            );
            for phase in [0., 1. - 0.000001, 1.] {
                let endpoint = renderer.render(&doc, phase, FULL).unwrap();
                assert!(endpoint.chunks_exact(4).all(|p| p == [64, 96, 128, 255]));
            }
        }
    }
}

#[test]
fn hue_preserves_luminance_neutrals_and_optional_chroma_norm() {
    let gpu = OffscreenGpu::new();
    // At a quarter turn, [150,120,110] produces chroma scale .989485:
    // both variants round to [141,119,150]. This input stays inside RGB and
    // gives scale 1.035705: [8,121,220] versus [5,122,224].
    let base = [220, 60, 200, 255];
    let source = solid(base);
    let mut outputs = Vec::new();
    for preserve_saturation in [false, true] {
        let doc = make_doc(vec![LoopAnimEffect::HueCycle(HueCycleParams {
            mode: HueCycleMode::Full,
            amount: 1.,
            preserve_saturation,
            cycles: 1,
        })]);
        let renderer = export(&gpu, install(&gpu, &source, &doc, 1.));
        let bytes = renderer.render(&doc, 0.25, FULL).unwrap();
        let c = pixel(&bytes, 32, 32);
        let luma = |rgb: [u8; 4]| {
            0.2126 * f32::from(rgb[0]) + 0.7152 * f32::from(rgb[1]) + 0.0722 * f32::from(rgb[2])
        };
        assert!((luma(c) - luma(base)).abs() < 1.);
        if preserve_saturation {
            let chroma = |rgb: [u8; 4]| {
                rgb[..3]
                    .iter()
                    .map(|v| (f32::from(*v) - luma(rgb)).powi(2))
                    .sum::<f32>()
                    .sqrt()
            };
            assert!((chroma(c) - chroma(base)).abs() < 1.5);
        }
        outputs.push(c);
        let gray = solid([120, 120, 120, 255]);
        let neutral = export(&gpu, install(&gpu, &gray, &doc, 1.));
        assert_rgba(
            pixel(&neutral.render(&doc, 0.371, FULL).unwrap(), 32, 32),
            [120, 120, 120, 255],
        );
    }
    assert_ne!(outputs[0], outputs[1]);
}

#[test]
fn stage_d_masks_freeze_loops_and_preview_export_bytes() {
    let mut gpu = OffscreenGpu::new();
    assert_eq!(FRAME_BYTES, 1424);
    assert_eq!((FRAME_BYTES - 9 * 16) / 8, 160);
    assert!(FRAME_BYTES <= u64::from(gpu.device.limits().max_uniform_buffer_binding_size));
    let source = solid([210, 190, 140, 255]);
    for effect in stage_d_effects() {
        let doc = make_doc(vec![effect]);
        let resources = install(&gpu, &source, &doc, 1.);
        let renderer = export(&gpu, resources.clone());
        let first = renderer.render(&doc, 0., FULL).unwrap();
        assert_eq!(first, renderer.render(&doc, 1., FULL).unwrap());
        let near_end = renderer.render(&doc, 1. - 0.000001, FULL).unwrap();
        for (a, b) in first.chunks_exact(4).zip(near_end.chunks_exact(4)) {
            assert_rgba(a.try_into().unwrap(), b.try_into().unwrap());
        }
        let result = renderer.render(&doc, 0.25, FULL).unwrap();
        assert_ne!(result, bytemuck::cast_slice::<_, u8>(source.pixels()));
        let shown = preview(&mut gpu, resources.clone(), &doc, 0.25, FULL);
        assert_eq!(result, bytemuck::cast_slice::<_, u8>(&shown));

        let mut frozen = (*resources).clone();
        let mut freeze = frozen.uniforms[&SlotId::Layer(0)].clone();
        freeze.effect = None;
        freeze.mask_constant = Some(1.);
        frozen.uniforms.insert(SlotId::Freeze, freeze);
        assert_eq!(
            result,
            export(&gpu, Arc::new(frozen))
                .render(&doc, 0.25, FULL)
                .unwrap()
        );

        let mut spatial = snapshot(&doc, 1.);
        let mask: Vec<u8> = (0..4096)
            .map(|i| if i % 64 < 32 { 0 } else { 255 })
            .collect();
        spatial.units.insert(
            UploadUnit::Mask(SlotId::Layer(0)),
            Arc::new(DerivedData::Mask {
                size: SIZE,
                alpha: mask.iter().map(|v| f32::from(*v) / 255.).collect(),
                upload: mask,
            }),
        );
        let mut set = LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &source).unwrap();
        set.ensure_layout(&gpu.device, &gpu.queue, &spatial);
        for (unit, data) in spatial.units {
            set.upload_unit(&gpu.device, &gpu.queue, unit, &data)
                .unwrap();
        }
        let masked = export(&gpu, Arc::new(set));
        for phase in [0., 0.25, 0.731, 0.99999] {
            let output = masked.render(&doc, phase, FULL).unwrap();
            for y in 0..64 {
                for x in 0..31 {
                    assert_eq!(pixel(&output, x, y), [210, 190, 140, 255]);
                }
            }
        }
    }
}

#[test]
fn sparkle_threshold_color_pulse_and_finite_length_are_gpu_sampled() {
    let gpu = OffscreenGpu::new();
    let doc = make_doc(vec![EffectKind::Sparkle.effect()]);
    let body = r#"
        var l=frame.layers[0]; l.params=vec4(.5,64.,.6,1.);
        let cell=vec2<i32>(0); let seed=seed_u32(l.field.yz);
        let point=vec2(cell_random(cell,seed,0u),cell_random(cell,seed,1u))*64.;
        l.time.z=.5-cell_random(cell,seed,2u);
        if v.position.x<16. {return vec4(sparkle(l,point/64.),1.);}
        if v.position.x<32. {l.field.x=1.;return vec4(sparkle(l,point/64.),1.);}
        if v.position.x<48. {return vec4(sparkle(l,(point+vec2(1.01,0.))/64.),1.);}
        l.time.z=-cell_random(cell,seed,2u);return vec4(sparkle(l,point/64.),1.);
    "#;
    let source = solid([255, 192, 128, 255]);
    let renderer = shader_renderer(&gpu, install(&gpu, &source, &doc, 1.), probe_shader(body));
    let output = renderer.render(&doc, 0., FULL).unwrap();
    assert_rgba(pixel(&output, 8, 32), [128, 128, 128, 255]);
    assert_rgba(pixel(&output, 24, 32), [128, 96, 64, 255]);
    assert_eq!(pixel(&output, 40, 32), [0, 0, 0, 255]);
    assert_eq!(pixel(&output, 56, 32), [0, 0, 0, 255]);
    // Opaque dark material fails regardless of the underlay; transparent
    // material uses the underlay for both its threshold and Source color.
    let mut doc = doc;
    doc.underlay = [255, 192, 128];
    let dark = solid([0, 0, 0, 255]);
    let renderer = shader_renderer(&gpu, install(&gpu, &dark, &doc, 1.), probe_shader(body));
    assert!(
        renderer
            .render(&doc, 0., FULL)
            .unwrap()
            .chunks_exact(4)
            .all(|p| p == [0, 0, 0, 255])
    );
    let transparent = solid([0, 0, 0, 0]);
    let renderer = shader_renderer(
        &gpu,
        install(&gpu, &transparent, &doc, 1.),
        probe_shader(body),
    );
    let output = renderer.render(&doc, 0., FULL).unwrap();
    assert_rgba(pixel(&output, 24, 32), [128, 96, 64, 255]);
}

#[test]
fn sparkle_and_particle_three_by_three_cover_tile_borders() {
    let gpu = OffscreenGpu::new();
    let source = solid([180, 180, 180, 255]);
    let mut effects = stage_d_effects();
    let sparkle = effects.remove(1);
    let mut cases = vec![sparkle];
    for kind in [ParticleKind::Rain, ParticleKind::Snow, ParticleKind::Light] {
        cases.push(LoopAnimEffect::Particles(ParticlesParams {
            kind,
            density: 256.,
            size: 0.05,
            distance: 0.5,
            angle: std::f32::consts::FRAC_PI_4,
            sway: 0.25,
            color: [240, 250, 255],
            opacity: 1.,
            cycles: 3,
            seed: u32::MAX,
        }));
    }
    let wide = SHADER
        .replace("for(var y=-1;y<=1;y+=1)", "for(var y=-2;y<=2;y+=1)")
        .replace("for(var x=-1;x<=1;x+=1)", "for(var x=-2;x<=2;x+=1)");
    assert_ne!(wide, SHADER);
    for effect in cases {
        let doc = make_doc(vec![effect]);
        let resources = install(&gpu, &source, &doc, 1.);
        let renderer = export(&gpu, resources.clone());
        let wider = shader_renderer(&gpu, resources, wide.clone());
        for phase in [0., 0.137, 0.5, 0.731, 0.99999] {
            assert_eq!(
                renderer.render(&doc, phase, FULL).unwrap(),
                wider.render(&doc, phase, FULL).unwrap()
            );
        }
    }
}

#[test]
fn particles_are_premultiplied_over_and_color_layers_follow_ui_order() {
    let gpu = OffscreenGpu::new();
    let doc = make_doc(vec![EffectKind::Particles.effect()]);
    // Probe one particle through its lifetime. Isolate its cell/index in the
    // test shader so random neighbours cannot change the compositing oracle.
    let body = r#"
        var l=frame.layers[0]; l.params=vec4(.001,10.,0.,64.);
        l.field=vec4(1.,0.,4.,1.); l.aux=vec4(1.,0.,0.,.5);
        let seed=seed_u32(l.centers[0].xw); let cell=vec2<i32>(0);
        let particle_seed=hash_u32(seed);
        let offset=cell_random(cell,particle_seed,0u);
        let age=floor(v.position.x/16.)*.25;
        l.centers[0].y=1.;l.centers[0].z=age-offset+1.;
        let birth_seed=hash_u32(particle_seed);
        let point=vec2(cell_random(cell,birth_seed,1u),cell_random(cell,birth_seed,2u))*64.+vec2(10.*age,0.);
        return vec4(particle_over(vec3(0.,0.,1.),l,point/64.,1.),1.);
    "#;
    let source = solid([0, 0, 0, 255]);
    let isolated = probe_shader(body)
        .replace("for(var y=-1;y<=1;y+=1)", "for(var y=0;y<=0;y+=1)")
        .replace("for(var x=-1;x<=1;x+=1)", "for(var x=0;x<=0;x+=1)")
        .replace("let neighbor=cell+vec2(x,y);", "let neighbor=vec2<i32>(0);")
        .replace("for(var i=0u;i<4u;i+=1u)", "for(var i=0u;i<1u;i+=1u)");
    let renderer = shader_renderer(&gpu, install(&gpu, &source, &doc, 1.), isolated);
    let output = renderer.render(&doc, 0., FULL).unwrap();
    assert_rgba(pixel(&output, 8, 32), [0, 0, 255, 255]);
    assert_rgba(pixel(&output, 24, 32), [64, 0, 191, 255]);
    assert_rgba(pixel(&output, 40, 32), [128, 0, 128, 255]);
    assert_rgba(pixel(&output, 56, 32), [64, 0, 191, 255]);

    let sweep = LoopAnimEffect::LightSweep(LightSweepParams {
        angle: 0.,
        width: 0.4,
        softness: 0.,
        strength: 0.5,
        color: [255, 0, 0],
        blend: LightSweepBlend::Add,
        cycles: 1,
    });
    let flicker = LoopAnimEffect::Flicker(FlickerParams {
        strength: 0.5,
        waveform: FlickerWaveform::Sine,
        cycles: 1,
    });
    let source = solid([64, 64, 64, 255]);
    // At phase .5 sine is zero; use a 2-cycle sweep and phase .25 instead.
    let mut sweep = sweep;
    if let LoopAnimEffect::LightSweep(p) = &mut sweep {
        p.cycles = 2;
    }
    for (effects, expected) in [
        (vec![flicker.clone(), sweep.clone()], [255, 96, 96, 255]),
        (vec![sweep, flicker], [224, 96, 96, 255]),
    ] {
        let doc = make_doc(effects);
        let result = export(&gpu, install(&gpu, &source, &doc, 1.))
            .render(&doc, 0.25, FULL)
            .unwrap();
        assert_rgba(pixel(&result, 32, 32), expected);
    }

    let particle = stage_d_effects().pop().unwrap();
    let light = EffectKind::Flicker.effect();
    let first = make_doc(vec![particle.clone(), light.clone()]);
    let second = make_doc(vec![light, particle]);
    let first_result = export(&gpu, install(&gpu, &source, &first, 1.))
        .render(&first, 0.137, FULL)
        .unwrap();
    let second_result = export(&gpu, install(&gpu, &source, &second, 1.))
        .render(&second, 0.137, FULL)
        .unwrap();
    // Particles always sit above color/light, regardless of interleaved rows.
    assert_eq!(first_result, second_result);
}

#[test]
fn two_view_callbacks_isolate_effect_camera_and_overlay_in_one_frame() {
    let mut gpu = OffscreenGpu::new();
    let source = image(false);
    // Include committed coverage, a disabled layer, an empty mask and an
    // in-progress brush over a committed empty mask.
    for (enabled, committed, transient) in [
        (true, 1., None),
        (false, 1., None),
        (true, 0., None),
        (true, 0., Some(0.5)),
        (false, 0., Some(0.5)),
    ] {
        let mut doc = make_doc(stage_d_effects());
        let pose = CameraPose {
            zoom: limits::CAMERA_ZOOM.max,
            ..Default::default()
        };
        doc.camera = Some(CameraMotion {
            aspect: AspectRatio::Square,
            start: pose,
            middle: pose,
        });
        let crop = camera_crop(&doc, 0.137, FULL);
        assert_ne!(crop, FULL);
        for layer in &mut doc.layers {
            layer.enabled = enabled;
        }
        let mut resources = install(&gpu, &source, &doc, committed);
        for uniform in Arc::make_mut(&mut resources).uniforms.values_mut() {
            uniform.enabled = enabled;
        }
        let mut strokes = BTreeMap::new();
        if let Some(alpha) = transient {
            // The selected layer has a transient mask; other layers stay empty.
            let slot = SlotId::Layer(0);
            let stroke = StrokePreview::new(&gpu.device, &gpu.queue, &resources, slot);
            stroke.update(
                &gpu.queue,
                local_adjust_core::MaskRect::full(64, 64),
                &vec![alpha; 64 * 64],
            );
            strokes.insert(slot, stroke);
        }
        let preview = LoopAnimPreview::new(&gpu.device, resources.clone(), FORMAT)
            .with_editing(&gpu.device, strokes);
        assert_eq!(preview.draw_bytes(), DRAW_BYTES * 2);
        let edit_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.));
        let preview_rect = edit_rect.translate(egui::vec2(64., 0.));
        let job = |view, paint, overlay| {
            callback(
                paint,
                LoopAnimShaderCallback {
                    overlay_colors: crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                    view,
                    overlay,
                    preview: preview.clone(),
                    doc: Arc::new(doc.clone()),
                    phase: 0.137,
                    paint,
                    crop,
                },
            )
        };
        let shown = gpu.render(
            &[
                job(CanvasView::Edit, edit_rect, Some(SlotId::Layer(0))),
                job(CanvasView::Preview, preview_rect, None),
            ],
            [128, 64],
            [0, 0, 0, 255],
        );
        // A separate renderer/callback supplies the existing export appearance.
        // It is prepared in a different frame so cannot conceal buffer aliasing.
        let expected_preview = gpu.render(
            &[job(CanvasView::Preview, edit_rect, None)],
            SIZE,
            [0, 0, 0, 255],
        );
        let alpha = transient.unwrap_or(committed);
        for y in 0..64 {
            for x in 0..64 {
                let i = y * 64 + x;
                let original = source.pixels()[i].to_array();
                let expected = std::array::from_fn(|c| {
                    if c == 3 {
                        255
                    } else {
                        (f32::from(original[c]) * (1. - alpha * (155. / 255.))
                            + f32::from(
                                crate::app::LocalAdjustMaskColorPreset::PinkCyan
                                    .colors()
                                    .base_rgb[c],
                            ) * alpha
                                * (155. / 255.))
                            .round() as u8
                    }
                });
                assert_rgba(shown[y * 128 + x], expected);
                assert_rgba(shown[y * 128 + 64 + x], expected_preview[i]);
            }
        }
        let exported = export(&gpu, resources).render(&doc, 0.137, crop).unwrap();
        if transient.is_none() || !enabled {
            for (actual, expected) in expected_preview.iter().zip(exported.chunks_exact(4)) {
                assert_rgba(*actual, expected.try_into().unwrap());
            }
        } else {
            assert!(
                expected_preview
                    .iter()
                    .zip(exported.chunks_exact(4))
                    .any(|(a, b)| a.as_slice() != b),
                "in-progress brush must affect the preview"
            );
        }
        assert_ne!(
            expected_preview[0],
            source.pixels()[0].to_array(),
            "camera crop is applied"
        );
    }
}

#[test]
fn stage_d_seed_halves_are_finite_exact_and_change_gpu_patterns() {
    let gpu = OffscreenGpu::new();
    let source = solid([180, 180, 180, 255]);
    for kind in [EffectKind::Sparkle, EffectKind::Particles] {
        let mut patterns = Vec::new();
        for seed in [1, 2, 9, u32::MAX] {
            let mut effect = kind.effect();
            let (slots, seed_expression) = match &mut effect {
                LoopAnimEffect::Sparkle(p) => {
                    p.seed = seed;
                    p.threshold = 0.6;
                    p.grain = 0.08;
                    p.length = 0.08;
                    p.strength = 0.2;
                    ([17, 18], "seed_u32(frame.layers[0].field.yz)")
                }
                LoopAnimEffect::Particles(p) => {
                    p.seed = seed;
                    p.density = 256.;
                    p.size = 0.04;
                    p.distance = 0.05;
                    p.sway = 0.0;
                    ([24, 27], "seed_u32(frame.layers[0].centers[0].xw)")
                }
                _ => unreachable!(),
            };
            let doc = make_doc(vec![effect]);
            let resources = install(&gpu, &source, &doc, 1.);
            let packed = frame_bytes(
                &resources,
                &doc,
                0.137,
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.)),
                FULL,
            );
            for slot in slots {
                let offset = (20 + slot) * 4;
                let half = f32::from_le_bytes(packed[offset..offset + 4].try_into().unwrap());
                assert!(half == 0. || half.is_normal(), "{kind:?} seed={seed}");
                assert!((0.0..=65535.0).contains(&half));
            }
            let body = format!(
                "let seed={seed_expression}; return vec4<f32>(f32(seed&255u),f32((seed>>8u)&255u),f32((seed>>16u)&255u),f32(seed>>24u))/255.;"
            );
            let decoded = shader_renderer(&gpu, resources.clone(), probe_shader(&body))
                .render(&doc, 0.137, FULL)
                .unwrap();
            assert_eq!(pixel(&decoded, 32, 32), seed.to_le_bytes());
            let output = export(&gpu, resources).render(&doc, 0.137, FULL).unwrap();
            for previous in &patterns {
                assert_ne!(&output, previous, "{kind:?} seed={seed}: spatial pattern");
            }
            patterns.push(output);
        }
    }
}

#[test]
fn stage_d_particle_envelope_is_finite_at_lifetime_boundaries() {
    let gpu = OffscreenGpu::new();
    let doc = make_doc(vec![EffectKind::Particles.effect()]);
    let source = solid([0, 0, 0, 255]);
    let body = r#"
        let ages=array<f32,8>(0.,.0000001,.25,.5,.75,.9999999,1.,1.0000001);
        let a=ages[u32(v.position.x)/8u];
        let envelope=particle_envelope(a);
        if !(envelope>=0. && envelope<=1.) {return vec4(1.,0.,0.,1.);}
        return vec4(0.,envelope,0.,1.);
    "#;
    let output = shader_renderer(&gpu, install(&gpu, &source, &doc, 1.), probe_shader(body))
        .render(&doc, 0., FULL)
        .unwrap();
    assert!(
        output
            .chunks_exact(4)
            .all(|p| p[0] == 0 && p[2] == 0 && p[3] == 255)
    );
    for (x, expected) in [
        (4, 0),
        (12, 0),
        (20, 128),
        (28, 255),
        (36, 128),
        (44, 0),
        (52, 0),
        (60, 0),
    ] {
        assert_rgba(pixel(&output, x, 32), [0, expected, 0, 255]);
    }
}

#[test]
fn stage_d_sparkle_requested_length_clamps_only_rendered_support() {
    let gpu = OffscreenGpu::new();
    let source = solid([180, 180, 180, 255]);
    let mut effect = EffectKind::Sparkle.effect();
    let LoopAnimEffect::Sparkle(p) = &mut effect else {
        unreachable!()
    };
    p.grain = 0.02;
    p.length = 0.12;
    p.threshold = 0.6;
    let requested = make_doc(vec![effect.clone()]);
    let LoopAnimEffect::Sparkle(p) = &mut effect else {
        unreachable!()
    };
    p.length = p.grain;
    let limited = make_doc(vec![effect]);
    let full = export(&gpu, install(&gpu, &source, &requested, 1.));
    let capped = export(&gpu, install(&gpu, &source, &limited, 1.));
    let wide = SHADER
        .replace("for(var y=-1;y<=1;y+=1)", "for(var y=-2;y<=2;y+=1)")
        .replace("for(var x=-1;x<=1;x+=1)", "for(var x=-2;x<=2;x+=1)");
    let wider = shader_renderer(&gpu, install(&gpu, &source, &requested, 1.), wide);
    for phase in [0., 0.137, 0.5, 0.731, 0.99999] {
        let output = full.render(&requested, phase, FULL).unwrap();
        assert_eq!(output, capped.render(&limited, phase, FULL).unwrap());
        assert_eq!(output, wider.render(&requested, phase, FULL).unwrap());
    }
}
