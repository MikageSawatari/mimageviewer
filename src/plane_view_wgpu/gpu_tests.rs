//! Real shared shader, two material groups and private frame uniforms, without a window.
use super::*;
use crate::displayed_image_transform::*;
use crate::egui037_stage4_gpu_tests::OffscreenGpu;
use crate::plane_view::*;

fn full_uv() -> Rect {
    Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.))
}
fn transform(canvas: Rect, ppp: f32) -> DisplayedImageTransform {
    DisplayedImageTransform::resolve(DisplayedImageTransformInput {
        mirror_x: false,
        page_idx: 0,
        viewport_rect: canvas,
        source_size: Vec2::new(64., 48.),
        texture_size: Vec2::new(64., 48.),
        rotation: crate::rotation_db::Rotation::None,
        free_rotation_rad: 0.,
        content_bbox: None,
        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
            crate::settings::FullscreenFitMode::Page,
        ),
        fit_scale_limits: Default::default(),
        pixels_per_point: ppp,
        placement: ResolvedDisplayPlacement::Normal {
            zoom_pan: Some((2., Vec2::ZERO)),
        },
        pixel_fit: RectPixelFit::Proportional,
    })
    .unwrap()
}
fn material(
    gpu: &OffscreenGpu,
    cache: &mut PlaneRendererCache,
    id: u64,
    alpha: bool,
) -> Arc<PlaneMaterial> {
    let source = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("plane test ramp"),
        size: wgpu::Extent3d {
            width: 64,
            height: 48,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bytes: Vec<u8> = (0..48)
        .flat_map(|y| {
            (0..64).flat_map(move |x| {
                if alpha {
                    [0, 0, 0, 0]
                } else {
                    [x * 3, y * 4, 50, 255]
                }
            })
        })
        .collect();
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &source,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(256),
            rows_per_image: Some(48),
        },
        source.size(),
    );
    let copy = cache
        .copy(
            &gpu.device,
            &gpu.queue,
            egui::TextureId::Managed(id),
            &source,
            false,
        )
        .unwrap();
    PlaneMaterial::with_description(
        copy,
        PlaneMaterialDescription {
            source_size: [64, 48],
            texture_size: Vec2::new(64., 48.),
            coverage: full_uv(),
            sampler_roi: full_uv(),
            display_basis: crate::material_display_basis::MaterialDisplayBasis::from_sampler(
                [64, 48],
                crate::source_coverage::SourceCoverage::FullSource,
            ),
            material_kind: crate::gpu_lanczos::FullscreenPageMaterialKind::Complete,
        },
    )
}
fn request(
    gpu: &OffscreenGpu,
    cache: &mut PlaneRendererCache,
    material: Arc<PlaneMaterial>,
    canvas: Rect,
    ppp: f32,
    lens: PlaneLensKind,
    strength: f32,
) -> PlaneFrameRequest {
    let t = transform(canvas, ppp);
    request_for_transform(
        gpu,
        cache,
        material,
        &t,
        canvas,
        Vec2::splat(0.5),
        lens,
        strength,
    )
}
fn request_for_transform(
    gpu: &OffscreenGpu,
    cache: &mut PlaneRendererCache,
    material: Arc<PlaneMaterial>,
    t: &DisplayedImageTransform,
    canvas: Rect,
    center: Vec2,
    lens: PlaneLensKind,
    strength: f32,
) -> PlaneFrameRequest {
    let ppp = t.pixels_per_point;
    let (params, k_fill) = PlaneRenderParams::screen_with_fill_mode(
        t,
        canvas,
        center,
        strength,
        lens,
        PlaneTilt::default(),
        material.description,
        &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::WHITE),
        egui::Color32::from_rgb(13, 23, 37),
        PlaneFillMode::Auto,
    );
    let snapshot = Arc::new(PlaneFrameSnapshot::new(
        &gpu.device,
        &cache.pipeline(&gpu.device, wgpu::TextureFormat::Rgba8Unorm),
        crate::app::ViewerContextId::for_test(917),
        PlaneViewAnchor {
            fs_idx: 0,
            items_generation: 1,
            unit: PlaneUnitIdentity::Single {
                item: crate::item_identity::ItemId::NONE,
                slice: crate::page_split::PageSlice::Full,
            },
        },
        material,
        None,
        params,
        k_fill,
    ));
    PlaneFrameRequest {
        size: resolve_plane_output_size(
            canvas.size() * ppp,
            PlaneOutputChoice::Canvas,
            &gpu.device.limits(),
        ),
        snapshot,
        device: gpu.device.clone(),
        queue: gpu.queue.clone(),
        pipeline: cache.pipeline(&gpu.device, wgpu::TextureFormat::Rgba8Unorm),
    }
}

fn set_tilt(
    request: &mut PlaneFrameRequest,
    transform: &DisplayedImageTransform,
    canvas: Rect,
    lens: PlaneLensKind,
    strength: f32,
    tilt: PlaneTilt,
) {
    let old = &request.snapshot;
    let (params, k_fill) = PlaneRenderParams::screen_with_fill_mode(
        transform,
        canvas,
        Vec2::splat(0.5),
        strength,
        lens,
        tilt,
        old.material.description,
        &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::WHITE),
        egui::Color32::from_rgb(13, 23, 37),
        PlaneFillMode::Locked(old.k_fill),
    );
    request.snapshot = Arc::new(PlaneFrameSnapshot {
        context: old.context,
        anchor: old.anchor,
        material: old.material.clone(),
        second_material: old.second_material.clone(),
        material_bind: old.material_bind.clone(),
        params,
        k_fill,
    });
}

/// Independent f64 forward-board homography inverted as a 2x2 system. This does not
/// reuse the product's normal/dot/t inverse or its f32 inverse-trigonometric path.
fn equisolid_forward_board_reference(params: PlaneRenderParams, p: egui::Pos2) -> [f64; 2] {
    let canvas = params.values[0];
    let lens = params.values[1];
    let center = [
        f64::from(canvas[0]) + f64::from(lens[0]) * f64::from(canvas[2]),
        f64::from(canvas[1]) + f64::from(lens[1]) * f64::from(canvas[3]),
    ];
    let v = [f64::from(p.x) - center[0], f64::from(p.y) - center[1]];
    let radius = 0.5 * f64::from(canvas[2].min(canvas[3]));
    let k = f64::from(params.values[2][0]);
    let kr = k * v[0].hypot(v[1]) / radius;
    let squared = kr * kr;
    let w = (1. - 0.25 * squared).sqrt() / (1. - 0.5 * squared);
    let offset = [v[0] * w, v[1] * w];
    let focal = f64::from(params.values[2][1]);
    let nx = params.values[13].map(f64::from);
    let ny = params.values[14].map(f64::from);
    let a = focal * nx[0] - offset[0] * nx[2];
    let b = focal * ny[0] - offset[0] * ny[2];
    let c = focal * nx[1] - offset[1] * nx[2];
    let d = focal * ny[1] - offset[1] * ny[2];
    let det = a * d - b * c;
    let x = focal * (offset[0] * d - b * offset[1]) / det;
    let y = focal * (a * offset[1] - offset[0] * c) / det;
    assert!(
        focal + nx[2] * x + ny[2] * y > 0.,
        "the reference point must be in front of the camera"
    );
    [center[0] + x, center[1] + y]
}

#[test]
fn plane_tilt_equisolid_yaw100_edge_uses_closed_form_before_projective_division() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let material = material(&gpu, &mut cache, 950, false);
    let canvas = Rect::from_min_size(egui::pos2(23., 41.), Vec2::new(48., 36.));
    let transform = transform(canvas, 1.);
    let lens = PlaneLensKind::EquisolidAngle;
    let tilt = PlaneTilt::from_rotation_vector([0., 100_f32.to_radians(), 0.]);
    let mut request = request_for_transform(
        &gpu,
        &mut cache,
        material,
        &transform,
        canvas,
        Vec2::splat(0.5),
        lens,
        0.75,
    );
    set_tilt(&mut request, &transform, canvas, lens, 0.75, tilt);
    let p = canvas.min + Vec2::new(28.5, 3.5);
    let reference = equisolid_forward_board_reference(request.snapshot.params, p);
    let paint = transform.paint_rect;
    assert!(
        reference[0] < f64::from(paint.left()),
        "the independently inverted board maps this ray outside its left edge: {reference:?}, {paint:?}"
    );
    assert!(reference[1] > f64::from(paint.top()) && reference[1] < f64::from(paint.bottom()));
    let (point, valid) = camera_sample(
        p,
        canvas,
        Vec2::splat(0.5),
        request.snapshot.params.values[2][0],
        lens,
        tilt,
    );
    assert!(valid && point.is_finite());
    assert!(
        (f64::from(point.x) - reference[0]).abs() < 0.001
            && (f64::from(point.y) - reference[1]).abs() < 0.001,
        "stabilized inverse {point:?} must match the independent forward homography {reference:?}"
    );
    assert!(
        texture_point(point, &transform, full_uv(), full_uv()).is_none(),
        "CPU {point:?}, independent {reference:?}"
    );
    let rgba = request.render().unwrap();
    let [width, _] = request.size;
    let pixel = &rgba[((3 * width + 28) * 4) as usize..((3 * width + 28) * 4 + 4) as usize];
    assert_eq!(
        pixel,
        &[13, 23, 37, 255],
        "CPU {point:?}, independent {reference:?}, paint {paint:?}"
    );
}

#[test]
fn plane_tilt_gpu_all_pixels_match_two_stage_cpu_including_backfaces_and_edge_on() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let material = material(&gpu, &mut cache, 948, false);
    let mut poses = vec![
        PlaneTilt::default(),
        PlaneTilt {
            q: [0., 0., 1., 0.],
        },
        PlaneTilt {
            q: [0., 1., 0., 0.],
        },
        PlaneTilt::from_rotation_vector([0.3, 0.5, -0.2]),
        PlaneTilt::from_rotation_vector([0.005_f32.to_radians(), 0., 0.]),
    ];
    for degrees in [45_f32, 89., 90., 91., 100., 180., 270.] {
        poses.push(PlaneTilt::from_rotation_vector([
            0.,
            degrees.to_radians(),
            0.,
        ]));
    }
    poses.push(PlaneTilt::from_rotation_vector([
        270_f32.to_radians(),
        0.,
        0.,
    ]));
    for lens in PlaneLensKind::ALL {
        for density in [1., 1.5] {
            let canvas = Rect::from_min_size(egui::pos2(23., 41.), Vec2::new(48., 36.));
            let transform = transform(canvas, density);
            for strength in [0., 0.75] {
                for tilt in &poses {
                    let mut request = request_for_transform(
                        &gpu,
                        &mut cache,
                        material.clone(),
                        &transform,
                        canvas,
                        Vec2::splat(0.5),
                        lens,
                        strength,
                    );
                    set_tilt(&mut request, &transform, canvas, lens, strength, *tilt);
                    let rgba = request.render().unwrap();
                    let [width, height] = request.size;
                    for y in 0..height {
                        for x in 0..width {
                            let p = canvas.min * density
                                + Vec2::new(
                                    (x as f32 + 0.5) * canvas.width() * density / width as f32,
                                    (y as f32 + 0.5) * canvas.height() * density / height as f32,
                                );
                            let (q, valid) = camera_sample(
                                p,
                                canvas * density,
                                Vec2::splat(0.5),
                                request.snapshot.params.values[2][0],
                                lens,
                                *tilt,
                            );
                            assert!(
                                q.is_finite(),
                                "masked rays must remain finite before derivatives"
                            );
                            let uv = valid
                                .then(|| {
                                    texture_point(q / density, &transform, full_uv(), full_uv())
                                })
                                .flatten();
                            let pixel = &rgba[((y * width + x) * 4) as usize
                                ..((y * width + x) * 4 + 4) as usize];
                            // CPU/WGSL f32 may choose opposite sides within 1/64 physical pixel of a material edge.
                            let bounds = transform.paint_rect;
                            let local = q / density;
                            let edge_distance = [
                                (local.x - bounds.left()).abs(),
                                (local.x - bounds.right()).abs(),
                                (local.y - bounds.top()).abs(),
                                (local.y - bounds.bottom()).abs(),
                            ]
                            .into_iter()
                            .fold(f32::INFINITY, f32::min)
                                * density;
                            if valid && edge_distance <= 1. / 64. {
                                continue;
                            }
                            if uv.is_some() {
                                assert!(
                                    pixel[2].abs_diff(50) <= 1,
                                    "{lens:?}, {tilt:?}, {density}, {strength}, ({x},{y}), {pixel:?}"
                                );
                            } else {
                                assert_eq!(
                                    pixel,
                                    &[13, 23, 37, 255],
                                    "{lens:?}, {tilt:?}, density {density}, strength {strength}, ({x},{y}), CPU {q:?}, valid {valid}, paint {bounds:?}, edge distance {edge_distance}"
                                );
                            }
                            assert_eq!(pixel[3], 255);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn plane_tilt_snapshot_matrix_preserves_screen_copy_and_export_pixels() {
    let mut gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let material = material(&gpu, &mut cache, 949, false);
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(128., 96.));
    let transform = transform(canvas, 1.);
    for tilt in [
        PlaneTilt::from_rotation_vector([0.3, 0.5, -0.2]),
        PlaneTilt {
            q: [0., 0., 1., 0.],
        },
        PlaneTilt {
            q: [0., 1., 0., 0.],
        },
        PlaneTilt::from_rotation_vector([0., 90_f32.to_radians(), 0.]),
    ] {
        for lens in PlaneLensKind::ALL {
            for strength in [0., 0.75] {
                let mut request = request_for_transform(
                    &gpu,
                    &mut cache,
                    material.clone(),
                    &transform,
                    canvas,
                    Vec2::splat(0.5),
                    lens,
                    strength,
                );
                set_tilt(&mut request, &transform, canvas, lens, strength, tilt);
                let job = crate::egui037_stage4_gpu_tests::callback(
                    canvas,
                    PlaneShaderCallback::new(
                        &gpu.device,
                        request.pipeline.clone(),
                        request.snapshot.clone(),
                    ),
                );
                let screen: Vec<u8> = gpu
                    .render(&[job], [128, 96], [13, 23, 37, 255])
                    .into_iter()
                    .flatten()
                    .collect();
                assert_eq!(screen, request.render().unwrap());
                for scale in [
                    crate::export_dialog::ExportScale::Full,
                    crate::export_dialog::ExportScale::Half,
                ] {
                    let output = request.with_choice(PlaneOutputChoice::Export(scale));
                    assert!(Arc::ptr_eq(&request.snapshot, &output.snapshot));
                    let params = output.snapshot.params.for_output(output.size);
                    for column in 13..16 {
                        assert_eq!(
                            params.values[column],
                            request.snapshot.params.values[column]
                        );
                    }
                    assert_eq!(
                        params.values[2][0..3],
                        request.snapshot.params.values[2][0..3]
                    );
                    let pixels = output.render().unwrap();
                    if output.size == request.size {
                        assert_eq!(pixels, screen);
                    }
                    if tilt.matrix()[2][2].abs() <= 1.0e-6 {
                        assert!(pixels.chunks_exact(4).all(|p| p == [13, 23, 37, 255]));
                    }
                }
            }
        }
    }
}
#[test]
fn plane_export_gpu_matches_cpu_camera_at_multiple_origins_dpi_and_output_sizes() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let material = material(&gpu, &mut cache, 917, false);
    for lens in PlaneLensKind::ALL {
        for ppp in [1., 1.5] {
            let canvas = Rect::from_min_size(egui::pos2(23., 41.), Vec2::new(128., 96.));
            for choice in [
                PlaneOutputChoice::Canvas,
                PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Full),
                PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Half),
                PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Quarter),
                PlaneOutputChoice::Export(crate::export_dialog::ExportScale::LongEdge(100)),
            ] {
                let screen_request =
                    request(&gpu, &mut cache, material.clone(), canvas, ppp, lens, 0.7);
                let request = screen_request.with_choice(choice);
                assert!(Arc::ptr_eq(&screen_request.snapshot, &request.snapshot));
                assert!(request.snapshot.params.values[2][0] > 0.);
                assert_eq!(
                    request.snapshot.params.for_output(request.size).values[2][0],
                    request.snapshot.params.values[2][0],
                    "output resizing keeps the displayed coefficient"
                );
                let rgba = request.render().unwrap();
                let [w, h] = request.size;
                for (x, y) in [
                    (w / 2, h / 2),
                    (w / 3, h / 3),
                    (w * 2 / 3, h * 2 / 3),
                    (0, 0),
                ] {
                    let p = canvas.min * ppp
                        + Vec2::new(
                            (x as f32 + 0.5) * canvas.width() * ppp / w as f32,
                            (y as f32 + 0.5) * canvas.height() * ppp / h as f32,
                        );
                    let expected = camera_point(
                        p,
                        canvas * ppp,
                        Vec2::splat(0.5),
                        request.snapshot.params.values[2][0],
                        lens,
                        PlaneTilt::default(),
                    )
                    .and_then(|q| {
                        texture_point(q / ppp, &transform(canvas, ppp), full_uv(), full_uv())
                    });
                    let pixel = &rgba[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
                    match expected {
                        Some(uv) => {
                            let r = ((uv.x * 64. - 0.5).clamp(0., 63.) * 3.).round() as u8;
                            let g = ((uv.y * 48. - 0.5).clamp(0., 47.) * 4.).round() as u8;
                            assert!(
                                pixel[0].abs_diff(r) <= 4 && pixel[1].abs_diff(g) <= 4,
                                "{lens:?} {ppp} {choice:?} ({x},{y}) {pixel:?} != {r},{g}"
                            );
                            assert_eq!(pixel[3], 255);
                        }
                        None => assert_eq!(pixel, &[13, 23, 37, 255]),
                    }
                }
            }
        }
    }
}
#[test]
fn plane_gpu_pipeline_formats_and_sibling_callback_uniforms_are_independent() {
    let mut gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let sibling_material = material(&gpu, &mut cache, 919, true);
    let material = material(&gpu, &mut cache, 918, false);
    let rgba = cache.pipeline(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
    let bgra = cache.pipeline(&gpu.device, wgpu::TextureFormat::Bgra8Unorm);
    assert_eq!(bgra.format, wgpu::TextureFormat::Bgra8Unorm);
    assert!(!Arc::ptr_eq(&rgba, &bgra));
    assert!(Arc::ptr_eq(
        &rgba,
        &cache.pipeline(&gpu.device, wgpu::TextureFormat::Rgba8Unorm)
    ));
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(128., 96.));
    let a = request(
        &gpu,
        &mut cache,
        material.clone(),
        canvas,
        1.,
        PlaneLensKind::Equidistant,
        0.2,
    );
    let mut b = request(
        &gpu,
        &mut cache,
        sibling_material,
        canvas,
        1.,
        PlaneLensKind::Stereographic,
        1.,
    );
    let old = &b.snapshot;
    b.snapshot = Arc::new(PlaneFrameSnapshot {
        context: crate::app::ViewerContextId::for_test(918),
        anchor: old.anchor,
        material: old.material.clone(),
        second_material: old.second_material.clone(),
        material_bind: old.material_bind.clone(),
        params: old.params,
        k_fill: old.k_fill,
    });
    let device = gpu.device.clone();
    let make = |r: &PlaneFrameRequest| {
        crate::egui037_stage4_gpu_tests::callback(
            canvas,
            PlaneShaderCallback::new(&device, rgba.clone(), r.snapshot.clone()),
        )
    };
    let job_a = make(&a);
    let job_b = make(&b);
    let expected = gpu.render(&[job_a], [128, 96], [13, 23, 37, 255]);
    let actual = gpu.render(&[job_b, make(&a)], [128, 96], [13, 23, 37, 255]);
    assert_eq!(
        actual, expected,
        "later callback writes cannot replace its sibling's uniform"
    );
}

#[test]
fn plane_locked_snapshot_preserves_displayed_fill_and_gpu_pixels_for_copy_and_export() {
    let mut gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let material = material(&gpu, &mut cache, 942, false);
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(128., 96.));
    for lens in PlaneLensKind::ALL {
        let original = transform(canvas, 1.);
        let (_, fixed) = PlaneRenderParams::screen_with_fill_mode(
            &original,
            canvas,
            Vec2::splat(0.5),
            0.75,
            lens,
            PlaneTilt::default(),
            material.description,
            &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::WHITE),
            egui::Color32::from_rgb(13, 23, 37),
            PlaneFillMode::Auto,
        );
        assert!(fixed > 0.);
        let shrunk = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
            mirror_x: false,
            page_idx: 0,
            viewport_rect: canvas,
            source_size: Vec2::new(64., 48.),
            texture_size: Vec2::new(64., 48.),
            rotation: crate::rotation_db::Rotation::None,
            free_rotation_rad: 0.,
            content_bbox: None,
            fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                crate::settings::FullscreenFitMode::Page,
            ),
            fit_scale_limits: Default::default(),
            pixels_per_point: 1.,
            placement: ResolvedDisplayPlacement::Normal {
                zoom_pan: Some((0.5, Vec2::ZERO)),
            },
            pixel_fit: RectPixelFit::Proportional,
        })
        .unwrap();
        let auto = PlaneRenderParams::screen(
            &shrunk,
            canvas,
            Vec2::splat(0.5),
            0.75,
            lens,
            PlaneTilt::default(),
            material.description,
            &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::WHITE),
            egui::Color32::from_rgb(13, 23, 37),
        );
        assert_eq!(auto.values[2][0], 0.);
        let (params, k_fill) = PlaneRenderParams::screen_with_fill_mode(
            &shrunk,
            canvas,
            Vec2::splat(0.5),
            0.75,
            lens,
            PlaneTilt::default(),
            material.description,
            &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::WHITE),
            egui::Color32::from_rgb(13, 23, 37),
            PlaneFillMode::Locked(fixed),
        );
        assert_eq!(k_fill, fixed);
        assert_eq!(params.values[2][0], 0.75 * fixed);
        let mut screen = request_for_transform(
            &gpu,
            &mut cache,
            material.clone(),
            &shrunk,
            canvas,
            Vec2::splat(0.5),
            lens,
            0.75,
        );
        screen.snapshot = Arc::new(PlaneFrameSnapshot {
            context: screen.snapshot.context,
            anchor: screen.snapshot.anchor,
            material: material.clone(),
            second_material: None,
            material_bind: screen.snapshot.material_bind.clone(),
            params,
            k_fill,
        });
        let callback = crate::egui037_stage4_gpu_tests::callback(
            canvas,
            PlaneShaderCallback::new(
                &gpu.device,
                screen.pipeline.clone(),
                screen.snapshot.clone(),
            ),
        );
        let screenshot: Vec<u8> = gpu
            .render(&[callback], [128, 96], [13, 23, 37, 255])
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(
            screenshot,
            screen.render().unwrap(),
            "screen and copied canvas keep the same locked k"
        );
        for choice in [
            PlaneOutputChoice::Canvas,
            PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Full),
            PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Half),
        ] {
            let output = screen.with_choice(choice);
            assert!(Arc::ptr_eq(&screen.snapshot, &output.snapshot));
            assert_eq!(output.snapshot.k_fill, fixed);
            assert_eq!(
                output.snapshot.params.for_output(output.size).values[2][0],
                0.75 * fixed
            );
            let rgba = output.render().unwrap();
            let [w, h] = output.size;
            for (x, y) in [(w / 2, h / 2), (w / 3, h / 3), (0, 0)] {
                let p = egui::pos2(
                    (x as f32 + 0.5) * 128. / w as f32,
                    (y as f32 + 0.5) * 96. / h as f32,
                );
                let uv = camera_point(
                    p,
                    canvas,
                    Vec2::splat(0.5),
                    params.values[2][0],
                    lens,
                    PlaneTilt::default(),
                )
                .and_then(|q| texture_point(q, &shrunk, full_uv(), full_uv()));
                let pixel = &rgba[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
                match uv {
                    Some(uv) => {
                        let r = ((uv.x * 64. - 0.5).clamp(0., 63.) * 3.).round() as u8;
                        let g = ((uv.y * 48. - 0.5).clamp(0., 47.) * 4.).round() as u8;
                        assert!(pixel[0].abs_diff(r) <= 4 && pixel[1].abs_diff(g) <= 4);
                    }
                    None => assert_eq!(pixel, &[13, 23, 37, 255]),
                }
            }
        }
    }
}

#[test]
fn plane_checker_underlay_is_frozen_in_canvas_coordinates_at_double_output() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let material = material(&gpu, &mut cache, 925, true);
    let canvas = Rect::from_min_size(egui::pos2(31., 47.), Vec2::new(128., 96.));
    let mut request = request(
        &gpu,
        &mut cache,
        material,
        canvas,
        1.,
        PlaneLensKind::Equidistant,
        0.1,
    );
    let old = &request.snapshot;
    let mut params = old.params;
    params.values[9][3] = 1.;
    params.values[10] = [31., 47., 8., 8.];
    request.snapshot = Arc::new(PlaneFrameSnapshot {
        context: old.context,
        anchor: old.anchor,
        material: old.material.clone(),
        second_material: old.second_material.clone(),
        material_bind: old.material_bind.clone(),
        params,
        k_fill: old.k_fill,
    });
    for choice in [
        PlaneOutputChoice::Canvas,
        PlaneOutputChoice::Export(crate::export_dialog::ExportScale::Full),
    ] {
        let r = request.with_choice(choice);
        let bytes = r.render().unwrap();
        let [w, h] = r.size;
        for (nx, ny) in [(0.4, 0.4), (0.5, 0.4), (0.6, 0.6)] {
            let x = (nx * w as f32) as u32;
            let y = (ny * h as f32) as u32;
            let cx = (x as f32 + 0.5) * 128. / w as f32;
            let cy = (y as f32 + 0.5) * 96. / h as f32;
            let gray = if ((cx / 8.).floor() as u32 + (cy / 8.).floor() as u32) % 2 == 0 {
                224
            } else {
                176
            };
            assert_eq!(
                &bytes[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize],
                &[gray, gray, gray, 255]
            );
        }
    }
}
#[test]
fn plane_material_metadata_reuses_copy_and_three_retained_generations_count_once() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let baseline = resident_bytes();
    let mut all = Vec::new();
    let mut weak = Vec::new();
    let mut bytes = 0;
    for id in 0..3 {
        let first = material(&gpu, &mut cache, 920 + id, false);
        bytes += first.copy.gpu._color.byte_size();
        let mut description = first.description;
        description.coverage = Rect::from_min_max(egui::pos2(0.25, 0.), egui::pos2(0.75, 1.));
        let updated = PlaneMaterial::with_description(first.copy.clone(), description);
        assert!(Arc::ptr_eq(&first.copy, &updated.copy));
        assert_ne!(first.description, updated.description);
        weak.push(Arc::downgrade(&first.copy));
        all.push((first, updated));
    }
    assert_eq!(resident_bytes(), baseline + bytes);
    drop(all);
    assert!(weak.iter().all(|p| p.upgrade().is_none()));
    assert_eq!(resident_bytes(), baseline);
}

#[test]
fn plane_gpu_copy_rejects_unsupported_formats() {
    let gpu = OffscreenGpu::new();
    let source = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("plane invalid color"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    assert!(
        PlaneRendererCache::default()
            .copy(
                &gpu.device,
                &gpu.queue,
                egui::TextureId::Managed(930),
                &source,
                false
            )
            .is_err()
    );
}

#[test]
fn plane_gpu_partial_material_roi_trim_and_quarter_rotation_match_cpu() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let base = material(&gpu, &mut cache, 931, false);
    let mut description = base.description;
    description.coverage = Rect::from_min_max(egui::pos2(0.25, 0.), egui::pos2(0.75, 1.));
    description.sampler_roi = Rect::from_min_max(egui::pos2(0.1, 0.1), egui::pos2(0.9, 0.9));
    let material = PlaneMaterial::with_description(base.copy.clone(), description);
    let canvas = Rect::from_min_size(egui::pos2(19., 29.), Vec2::new(128., 96.));
    for rotation in [
        crate::rotation_db::Rotation::None,
        crate::rotation_db::Rotation::Cw90,
    ] {
        let t = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
            mirror_x: false,
            page_idx: 0,
            viewport_rect: canvas,
            source_size: Vec2::new(64., 48.),
            texture_size: Vec2::new(64., 48.),
            rotation,
            free_rotation_rad: 0.2,
            content_bbox: Some(Rect::from_min_max(
                egui::pos2(0.1, 0.2),
                egui::pos2(0.8, 0.9),
            )),
            fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                crate::settings::FullscreenFitMode::Page,
            ),
            fit_scale_limits: Default::default(),
            pixels_per_point: 1.,
            placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            pixel_fit: RectPixelFit::Proportional,
        })
        .unwrap();
        let mut r = request(
            &gpu,
            &mut cache,
            material.clone(),
            canvas,
            1.,
            PlaneLensKind::Equidistant,
            0.2,
        );
        let (params, k_fill) = PlaneRenderParams::screen_with_fill_mode(
            &t,
            canvas,
            Vec2::splat(0.5),
            0.2,
            PlaneLensKind::Equidistant,
            PlaneTilt::default(),
            description,
            &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::WHITE),
            egui::Color32::from_rgb(13, 23, 37),
            PlaneFillMode::Auto,
        );
        r.snapshot = Arc::new(PlaneFrameSnapshot {
            context: r.snapshot.context,
            anchor: r.snapshot.anchor,
            material: material.clone(),
            second_material: None,
            material_bind: r.snapshot.material_bind.clone(),
            params,
            k_fill,
        });
        let bytes = r.render().unwrap();
        for (x, y) in [(64, 48), (48, 35), (80, 60), (5, 5)] {
            let p = canvas.min + Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let uv = camera_point(
                p,
                canvas,
                Vec2::splat(0.5),
                r.snapshot.params.values[2][0],
                PlaneLensKind::Equidistant,
                PlaneTilt::default(),
            )
            .and_then(|q| texture_point(q, &t, description.coverage, description.sampler_roi));
            let i = ((y * 128 + x) * 4) as usize;
            if let Some(uv) = uv {
                let red = ((uv.x * 64. - 0.5).clamp(0., 63.) * 3.).round() as u8;
                let green = ((uv.y * 48. - 0.5).clamp(0., 47.) * 4.).round() as u8;
                assert!(bytes[i].abs_diff(red) <= 4 && bytes[i + 1].abs_diff(green) <= 4);
            } else {
                assert_eq!(&bytes[i..i + 4], &[13, 23, 37, 255]);
            }
        }
    }
}

#[test]
fn plane_gpu_fill_has_no_background_with_partial_trim_rotation_and_offcenter_lenses() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let base = material(&gpu, &mut cache, 933, false);
    let ppp = 1.25;
    for canvas_size in [Vec2::new(128., 72.), Vec2::new(72., 128.)] {
        let canvas = Rect::from_min_size(egui::pos2(19., 29.), canvas_size);
        for (source_size, rotation, angle, partial) in [
            (
                canvas_size,
                crate::rotation_db::Rotation::None,
                0.0_f32,
                false,
            ),
            (
                Vec2::new(48., 96.),
                crate::rotation_db::Rotation::Cw90,
                0.,
                true,
            ),
            (
                Vec2::new(160., 48.),
                crate::rotation_db::Rotation::None,
                17.,
                true,
            ),
            (
                Vec2::new(48., 96.),
                crate::rotation_db::Rotation::Cw90,
                17.,
                true,
            ),
        ] {
            let mut description = base.description;
            description.source_size = [source_size.x as usize, source_size.y as usize];
            description.texture_size = source_size;
            description.display_basis =
                crate::material_display_basis::MaterialDisplayBasis::from_sampler(
                    description.source_size,
                    crate::source_coverage::SourceCoverage::FullSource,
                );
            if partial {
                description.coverage =
                    Rect::from_min_max(egui::pos2(0.15, 0.1), egui::pos2(0.85, 0.9));
                description.sampler_roi =
                    Rect::from_min_max(egui::pos2(0.1, 0.05), egui::pos2(0.9, 0.95));
            }
            let material = PlaneMaterial::with_description(base.copy.clone(), description);
            let resolve = |zoom, pan, pixel_fit| {
                DisplayedImageTransform::resolve(DisplayedImageTransformInput {
                    mirror_x: false,
                    page_idx: 0,
                    viewport_rect: canvas,
                    source_size,
                    texture_size: source_size,
                    rotation,
                    free_rotation_rad: angle.to_radians(),
                    content_bbox: Some(Rect::from_min_max(
                        egui::pos2(0.2, 0.15),
                        egui::pos2(0.8, 0.85),
                    )),
                    fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                        crate::settings::FullscreenFitMode::Page,
                    ),
                    fit_scale_limits: Default::default(),
                    pixels_per_point: ppp,
                    placement: ResolvedDisplayPlacement::Normal {
                        zoom_pan: Some((zoom, pan)),
                    },
                    pixel_fit,
                })
                .unwrap()
            };
            let unit = resolve(1., Vec2::ZERO, RectPixelFit::Proportional);
            let quad = plane_effective_quad(&unit, description).unwrap();
            let x = quad[1] - quad[0];
            let y = quad[3] - quad[0];
            let x_axis = x.normalized();
            let y_axis = y.normalized();
            // Cover with four physical pixels to spare before testing the real Texels path.
            let cover_size = canvas.size() + Vec2::splat(8. / ppp);
            let cover_zoom = ((cover_size.x * x_axis.x.abs() + cover_size.y * x_axis.y.abs())
                / x.length())
            .max((cover_size.x * y_axis.x.abs() + cover_size.y * y_axis.y.abs()) / y.length());
            for center in [
                Vec2::splat(0.5),
                Vec2::new(0.04, 0.5),
                Vec2::new(0.04, 0.06),
                Vec2::ZERO,
            ] {
                let c = canvas.min + center * canvas.size();
                for scale in [1., 1.1, 2., 5.] {
                    let zoom = cover_zoom * scale;
                    let unpanned = resolve(zoom, Vec2::ZERO, RectPixelFit::Proportional);
                    let q = plane_effective_quad(&unpanned, description).unwrap();
                    let q_center = q[0] + (q[2] - q[0]) * 0.5;
                    let desired_center = c + (canvas.center() - c) * scale;
                    let t = resolve(zoom, desired_center - q_center, RectPixelFit::Texels);
                    for lens in PlaneLensKind::ALL {
                        let r = request_for_transform(
                            &gpu,
                            &mut cache,
                            material.clone(),
                            &t,
                            canvas,
                            center,
                            lens,
                            1.,
                        );
                        let k = r.snapshot.params.values[2][0];
                        assert!(
                            k > 0.,
                            "{canvas_size:?} {rotation:?} {angle} {scale} {center:?}"
                        );
                        let bytes = r.render().unwrap();
                        let [width, height] = r.size;
                        for py in 0..height {
                            for px in 0..width {
                                let p = canvas.min * ppp
                                    + Vec2::new(
                                        (px as f32 + 0.5) * canvas.width() * ppp / width as f32,
                                        (py as f32 + 0.5) * canvas.height() * ppp / height as f32,
                                    );
                                let q = camera_point(
                                    p,
                                    canvas * ppp,
                                    center,
                                    k,
                                    lens,
                                    PlaneTilt::default(),
                                )
                                .unwrap();
                                let uv = texture_point(
                                    q / ppp,
                                    &t,
                                    description.coverage,
                                    description.sampler_roi,
                                )
                                .expect("every pixel center stays in the effective material");
                                let i = ((py * width + px) * 4) as usize;
                                let red = ((uv.x * 64. - 0.5).clamp(0., 63.) * 3.).round() as u8;
                                let green = ((uv.y * 48. - 0.5).clamp(0., 47.) * 4.).round() as u8;
                                assert!(
                                    bytes[i].abs_diff(red) <= 4
                                        && bytes[i + 1].abs_diff(green) <= 4
                                        && bytes[i + 2].abs_diff(50) <= 1
                                        && bytes[i + 3] == 255,
                                    "{lens:?} {canvas_size:?} {rotation:?} {angle} {scale} {center:?} ({px},{py})"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn plane_gpu_extreme_aspects_use_drawn_quad_for_fill_and_identity() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let base = material(&gpu, &mut cache, 934, false);
    let canvas = Rect::from_min_size(egui::pos2(19., 29.), Vec2::new(160., 90.));
    let center = Vec2::splat(0.5);
    let anchor = PlaneViewAnchor {
        fs_idx: 0,
        items_generation: 1,
        unit: PlaneUnitIdentity::Single {
            item: crate::item_identity::ItemId::NONE,
            slice: crate::page_split::PageSlice::Full,
        },
    };
    for source_size in [
        Vec2::new(4096., 1.),
        Vec2::new(8192., 3.),
        Vec2::new(8192., 1.),
    ] {
        let mut description = base.description;
        description.source_size = [source_size.x as usize, source_size.y as usize];
        description.texture_size = source_size;
        description.display_basis =
            crate::material_display_basis::MaterialDisplayBasis::from_sampler(
                description.source_size,
                crate::source_coverage::SourceCoverage::FullSource,
            );
        let material = PlaneMaterial::with_description(base.copy.clone(), description);
        for ppp in [1., 1.25, 1.75] {
            for angle in [0.0_f32, std::f32::consts::FRAC_PI_2] {
                let cover = PlaneCoverInput::Single(PlaneSingleCoverInput {
                    transform: DisplayedImageTransformInput {
                        mirror_x: false,
                        page_idx: 0,
                        viewport_rect: canvas,
                        source_size,
                        texture_size: source_size,
                        rotation: crate::rotation_db::Rotation::None,
                        free_rotation_rad: angle,
                        content_bbox: None,
                        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                            crate::settings::FullscreenFitMode::Height,
                        ),
                        fit_scale_limits: Default::default(),
                        pixels_per_point: ppp,
                        placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                        pixel_fit: RectPixelFit::Texels,
                    },
                    layout_source_size: None,
                    material: description,
                });
                // The ordinary cover transition also handles these unsupported aspect ratios.
                let out = plane_view_wheel_transition(PlaneViewWheelInput {
                    current: None,
                    anchor,
                    zoom: 49.,
                    pan: Vec2::ZERO,
                    pointer: Some(canvas.center()),
                    canvas,
                    notches: 1.,
                    allowed: Ok(()),
                    step: crate::settings::FullscreenWheelZoomStep::Percent10,
                    tilt_is_identity: true,
                    tilt_drag_owned: false,
                    cover: Some(cover),
                });
                assert!(out.pose.is_some());
                let filled = cover
                    .resolve(out.zoom, out.pan, RectPixelFit::Texels)
                    .unwrap();
                let quad = plane_effective_quad(&filled, description).unwrap();
                // A later ordinary pan exposes the material edge, including very large offsets.
                let exposed_pan = out.pan + (canvas.center() - quad[0]);
                let exposed = cover
                    .resolve(out.zoom, exposed_pan, RectPixelFit::Texels)
                    .unwrap();
                for (t, should_cover) in [(filled, true), (exposed, false)] {
                    let q = plane_effective_quad(&t, description).unwrap();
                    let corners = [
                        canvas.left_top(),
                        canvas.right_top(),
                        canvas.right_bottom(),
                        canvas.left_bottom(),
                    ];
                    let actually_covers = corners.into_iter().all(|p| {
                        (0..4).all(|j| {
                            let a = q[j];
                            let b = q[(j + 1) % 4];
                            (f64::from(b.x) - f64::from(a.x)) * (f64::from(p.y) - f64::from(a.y))
                                - (f64::from(b.y) - f64::from(a.y))
                                    * (f64::from(p.x) - f64::from(a.x))
                                >= 0.
                        })
                    });
                    assert_eq!(
                        actually_covers, should_cover,
                        "{source_size:?} {ppp} {angle}"
                    );
                    for lens in PlaneLensKind::ALL {
                        let r = request_for_transform(
                            &gpu,
                            &mut cache,
                            material.clone(),
                            &t,
                            canvas,
                            center,
                            lens,
                            1.,
                        );
                        let k = r.snapshot.params.values[2][0];
                        let bytes = r.render().unwrap();
                        if actually_covers {
                            assert!(k > 0.);
                            let [width, height] = r.size;
                            for py in 0..height {
                                for px in 0..width {
                                    let p = canvas.min * ppp
                                        + Vec2::new(
                                            (px as f32 + 0.5) * canvas.width() * ppp / width as f32,
                                            (py as f32 + 0.5) * canvas.height() * ppp
                                                / height as f32,
                                        );
                                    let sample = camera_point(
                                        p,
                                        canvas * ppp,
                                        center,
                                        k,
                                        lens,
                                        PlaneTilt::default(),
                                    )
                                    .unwrap();
                                    assert!(
                                        texture_point(
                                            sample / ppp,
                                            &t,
                                            description.coverage,
                                            description.sampler_roi
                                        )
                                        .is_some()
                                    );
                                }
                            }
                            assert!(
                                bytes
                                    .chunks_exact(4)
                                    .all(|pixel| pixel[2].abs_diff(50) <= 1 && pixel[3] == 255)
                            );
                        } else {
                            assert_eq!(k, 0.);
                            let identity = request_for_transform(
                                &gpu,
                                &mut cache,
                                material.clone(),
                                &t,
                                canvas,
                                center,
                                lens,
                                0.,
                            );
                            assert_eq!(
                                bytes,
                                identity.render().unwrap(),
                                "outside support keeps the 2D pixels"
                            );
                            assert!(
                                bytes
                                    .chunks_exact(4)
                                    .any(|pixel| pixel == [13, 23, 37, 255])
                            );
                            assert!(
                                bytes
                                    .chunks_exact(4)
                                    .any(|pixel| pixel[2].abs_diff(50) <= 1)
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn plane_callback_and_output_request_keep_copy_alive_after_state_is_dropped() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let baseline = resident_bytes();
    let material = material(&gpu, &mut cache, 932, false);
    let bytes = material.copy.gpu._color.byte_size();
    let weak = Arc::downgrade(&material.copy);
    let r = request(
        &gpu,
        &mut cache,
        material.clone(),
        Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(128., 96.)),
        1.,
        PlaneLensKind::Equidistant,
        0.2,
    );
    let callback = PlaneShaderCallback::new(&gpu.device, r.pipeline.clone(), r.snapshot.clone());
    drop(material);
    assert_eq!(resident_bytes(), baseline + bytes);
    drop(r);
    assert!(weak.upgrade().is_some());
    drop(callback);
    assert!(weak.upgrade().is_none());
    assert_eq!(resident_bytes(), baseline);
}

fn spread_page_transform(rect: Rect, free_rotation_rad: f32) -> DisplayedImageTransform {
    DisplayedImageTransform::resolve(DisplayedImageTransformInput {
        mirror_x: false,
        page_idx: 0,
        viewport_rect: rect,
        source_size: Vec2::new(64., 48.),
        texture_size: Vec2::new(64., 48.),
        rotation: crate::rotation_db::Rotation::None,
        free_rotation_rad,
        content_bbox: None,
        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
            crate::settings::FullscreenFitMode::Page,
        ),
        fit_scale_limits: Default::default(),
        pixels_per_point: 1.,
        placement: ResolvedDisplayPlacement::Normal {
            zoom_pan: Some((1., Vec2::ZERO)),
        },
        pixel_fit: RectPixelFit::Proportional,
    })
    .unwrap()
}

fn replace_pair_snapshot(
    request: &mut PlaneFrameRequest,
    second: Option<Arc<PlaneMaterial>>,
    params: PlaneRenderParams,
    k_fill: f32,
) {
    let old = &request.snapshot;
    request.snapshot = Arc::new(PlaneFrameSnapshot::new(
        &request.device,
        &request.pipeline,
        old.context,
        old.anchor,
        old.material.clone(),
        second,
        params,
        k_fill,
    ));
}

#[test]
fn plane_spread_gpu_slots_match_cpu_across_spine_gap_and_output() {
    use crate::plane_view::spread_reference::{PlaneSamplePoint, sample_point};
    let mut gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let left_material = material(&gpu, &mut cache, 9440, false);
    let right_material = material(&gpu, &mut cache, 9441, true);
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(144., 96.));
    let left = spread_page_transform(
        Rect::from_min_size(egui::pos2(0., 24.), Vec2::new(64., 48.)),
        0.,
    );
    let right = spread_page_transform(
        Rect::from_min_size(egui::pos2(80., 24.), Vec2::new(64., 48.)),
        0.,
    );
    for lens in PlaneLensKind::ALL {
        for strength in [0., 0.7] {
            let mut r = request_for_transform(
                &gpu,
                &mut cache,
                left_material.clone(),
                &left,
                canvas,
                Vec2::splat(0.5),
                lens,
                strength,
            );
            let (mut right_params, _) = PlaneRenderParams::screen_with_fill_mode(
                &right,
                canvas,
                Vec2::splat(0.5),
                strength,
                lens,
                PlaneTilt::default(),
                right_material.description,
                &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::from_rgb(19, 211, 71)),
                egui::Color32::from_rgb(13, 23, 37),
                PlaneFillMode::Locked(0.3),
            );
            let mut params = r
                .snapshot
                .params
                .with_second_page(&right_params, left.paint_rect.right());
            params.values[2][0] = strength * 0.3;
            // Per-slot checker origin must be independent as well as per-slot color.
            right_params.values[10][0] += 7.;
            let params = params.with_second_page(&right_params, left.paint_rect.right());
            replace_pair_snapshot(&mut r, Some(right_material.clone()), params, 0.3);
            let bytes = r.render().unwrap();
            let mut counts = [0usize; 3];
            for y in 0..96u32 {
                for x in 0..144u32 {
                    let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                    let camera = camera_point_for_spread(
                        p,
                        canvas,
                        Vec2::splat(0.5),
                        strength * 0.3,
                        lens,
                        PlaneTilt::default(),
                    );
                    let point = camera.and_then(|q| {
                        sample_point(
                            q,
                            &[
                                (&left, left_material.description),
                                (&right, right_material.description),
                            ],
                            Some(left.paint_rect.right()),
                            None,
                        )
                    });
                    let actual =
                        &bytes[((y * 144 + x) * 4) as usize..((y * 144 + x) * 4 + 4) as usize];
                    match point {
                        Some(PlaneSamplePoint::Page { slot: 0, uv }) => {
                            counts[0] += 1;
                            let red = (uv.x * 64. - 0.5).clamp(0., 63.) * 3.;
                            let green = (uv.y * 48. - 0.5).clamp(0., 47.) * 4.;
                            assert!(
                                actual[0].abs_diff(red.round() as u8) <= 3
                                    && actual[1].abs_diff(green.round() as u8) <= 3,
                                "left {lens:?} {p:?}: {actual:?}, {uv:?}"
                            );
                            assert_eq!(actual[2], 50);
                        }
                        Some(PlaneSamplePoint::Page { slot: 1, .. }) => {
                            counts[1] += 1;
                            assert_eq!(
                                actual,
                                &[19, 211, 71, 255],
                                "right {lens:?} strength={strength} p={p:?} camera={camera:?}"
                            );
                        }
                        None => {
                            counts[2] += 1;
                            assert_eq!(
                                actual,
                                &[13, 23, 37, 255],
                                "outside {lens:?} strength={strength} p={p:?} camera={camera:?}"
                            );
                        }
                        _ => panic!("unexpected slot"),
                    }
                }
            }
            assert!(counts.into_iter().all(|n| n > 100));
            let callback = crate::egui037_stage4_gpu_tests::callback(
                canvas,
                PlaneShaderCallback::new(&gpu.device, r.pipeline.clone(), r.snapshot.clone()),
            );
            let screen: Vec<u8> = gpu
                .render(&[callback], [144, 96], [13, 23, 37, 255])
                .into_iter()
                .flatten()
                .collect();
            assert_eq!(
                screen, bytes,
                "screen and export must read snapshot's immutable pair"
            );
            let mut checkered = params;
            checkered.values[21][3] = 1.;
            checkered.values[22] = [right.paint_rect.min.x, right.paint_rect.min.y, 7., 5.];
            replace_pair_snapshot(&mut r, Some(right_material.clone()), checkered, 0.3);
            let checker_bytes = r.render().unwrap();
            for (x, y) in [(90u32, 32u32), (100, 40), (110, 55)] {
                let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                let q = camera_point_for_spread(
                    p,
                    canvas,
                    Vec2::splat(0.5),
                    strength * 0.3,
                    lens,
                    PlaneTilt::default(),
                )
                .unwrap();
                assert!(matches!(
                    sample_point(
                        q,
                        &[
                            (&left, left_material.description),
                            (&right, right_material.description)
                        ],
                        Some(left.paint_rect.right()),
                        None
                    ),
                    Some(PlaneSamplePoint::Page { slot: 1, .. })
                ));
                let cx = ((p.x - right.paint_rect.min.x) / 7.).floor() as i32;
                let cy = ((p.y - right.paint_rect.min.y) / 5.).floor() as i32;
                let gray = if (cx + cy).rem_euclid(2) == 0 {
                    224
                } else {
                    176
                };
                let i = ((y * 144 + x) * 4) as usize;
                assert_eq!(
                    &checker_bytes[i..i + 4],
                    &[gray, gray, gray, 255],
                    "right checker origin uses its own paint rect"
                );
            }
        }
    }
}

#[test]
fn plane_spread_gpu_shared_edge_uses_right_and_gradients_stay_slot_local() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let first = material(&gpu, &mut cache, 9442, false);
    let second = material(&gpu, &mut cache, 9443, false);
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(130., 96.));
    // Boundary lies in a 2x2 fragment quad, exactly at one pixel center.
    let left = spread_page_transform(
        Rect::from_min_size(egui::pos2(0.5, 24.), Vec2::new(64., 48.)),
        0.,
    );
    let right = spread_page_transform(
        Rect::from_min_size(egui::pos2(64.5, 24.), Vec2::new(64., 48.)),
        0.,
    );
    let mut l = request_for_transform(
        &gpu,
        &mut cache,
        first.clone(),
        &left,
        canvas,
        Vec2::splat(0.5),
        PlaneLensKind::Equidistant,
        0.,
    );
    let r = request_for_transform(
        &gpu,
        &mut cache,
        second.clone(),
        &right,
        canvas,
        Vec2::splat(0.5),
        PlaneLensKind::Equidistant,
        0.,
    );
    let standalone_left = l.render().unwrap();
    let standalone_right = r.render().unwrap();
    let params = l.snapshot.params.with_second_page(&r.snapshot.params, 64.5);
    replace_pair_snapshot(&mut l, Some(second), params, 0.);
    let joined = l.render().unwrap();
    for y in 26..70usize {
        for x in 61..68usize {
            let offset = (y * 130 + x) * 4;
            let expected = if x < 64 {
                &standalone_left
            } else {
                &standalone_right
            };
            assert_eq!(
                &joined[offset..offset + 4],
                &expected[offset..offset + 4],
                "2x2 spine derivative ({x},{y})"
            );
        }
    }
    assert!(
        joined[(48 * 130 + 64) * 4] < 3,
        "exact shared edge belongs to right page (UV 0)"
    );
}

#[test]
fn plane_single_gpu_white_companion_preserves_page_priority_and_disabled_slot() {
    use crate::plane_view::spread_reference::{PlaneSamplePoint, sample_point};
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let page = material(&gpu, &mut cache, 9444, false);
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(128., 96.));
    let t = spread_page_transform(
        Rect::from_min_size(egui::pos2(32., 24.), Vec2::new(64., 48.)),
        0.4,
    );
    let mut r = request_for_transform(
        &gpu,
        &mut cache,
        page.clone(),
        &t,
        canvas,
        Vec2::splat(0.5),
        PlaneLensKind::Equidistant,
        0.,
    );
    let before = r.render().unwrap();
    let mut unused = r.snapshot.params;
    unused.values[16] = [5000., 6000., 0.1, 0.1];
    // Disabled new slot and white preserve single-page output bit for bit.
    replace_pair_snapshot(&mut r, None, unused, 0.);
    assert_eq!(before, r.render().unwrap());
    let white = Rect::from_min_size(egui::pos2(64., 24.), Vec2::new(64., 48.));
    replace_pair_snapshot(&mut r, None, unused.with_white_companion(white), 0.);
    let bytes = r.render().unwrap();
    let mut counts = [0; 3];
    for y in 0..96u32 {
        for x in 0..128u32 {
            let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
            let i = ((y * 128 + x) * 4) as usize;
            match sample_point(p, &[(&t, page.description)], None, Some(white)) {
                Some(PlaneSamplePoint::Page { .. }) => {
                    counts[0] += 1;
                    assert_eq!(&bytes[i..i + 4], &before[i..i + 4]);
                }
                Some(PlaneSamplePoint::White) => {
                    counts[1] += 1;
                    assert_eq!(&bytes[i..i + 4], &[255; 4]);
                }
                None => {
                    counts[2] += 1;
                    assert_eq!(&bytes[i..i + 4], &[13, 23, 37, 255]);
                }
            }
        }
    }
    assert!(counts.into_iter().all(|n| n > 100));
}

#[test]
fn plane_spread_gpu_pair_snapshots_isolate_contexts_and_retain_three_generations_once() {
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let baseline = resident_bytes();
    let a = material(&gpu, &mut cache, 9445, false);
    let b = material(&gpu, &mut cache, 9446, true);
    let c = material(&gpu, &mut cache, 9447, false);
    let bytes = a.copy.gpu._color.byte_size()
        + b.copy.gpu._color.byte_size()
        + c.copy.gpu._color.byte_size();
    let weak = [
        Arc::downgrade(&a.copy),
        Arc::downgrade(&b.copy),
        Arc::downgrade(&c.copy),
    ];
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(128., 96.));
    let left = spread_page_transform(
        Rect::from_min_size(egui::pos2(0., 24.), Vec2::new(64., 48.)),
        0.,
    );
    let right = spread_page_transform(
        Rect::from_min_size(egui::pos2(64., 24.), Vec2::new(64., 48.)),
        0.,
    );
    let mut first = request_for_transform(
        &gpu,
        &mut cache,
        a.clone(),
        &left,
        canvas,
        Vec2::splat(0.5),
        PlaneLensKind::Equidistant,
        0.,
    );
    let second_page = request_for_transform(
        &gpu,
        &mut cache,
        b.clone(),
        &right,
        canvas,
        Vec2::splat(0.5),
        PlaneLensKind::Equidistant,
        0.,
    );
    let params = first
        .snapshot
        .params
        .with_second_page(&second_page.snapshot.params, 64.);
    replace_pair_snapshot(&mut first, Some(b.clone()), params, 0.);
    drop(second_page);
    let original = first.render().unwrap();
    let mut sibling = request_for_transform(
        &gpu,
        &mut cache,
        c.clone(),
        &left,
        canvas,
        Vec2::splat(0.5),
        PlaneLensKind::Equidistant,
        0.,
    );
    let mut reversed = params;
    reversed.values[21] = [0., 0., 0., 0.];
    replace_pair_snapshot(&mut sibling, Some(a.clone()), reversed, 0.);
    let old = &sibling.snapshot;
    sibling.snapshot = Arc::new(PlaneFrameSnapshot::new(
        &gpu.device,
        &sibling.pipeline,
        crate::app::ViewerContextId::for_test(945),
        old.anchor,
        old.material.clone(),
        old.second_material.clone(),
        old.params,
        old.k_fill,
    ));
    assert_ne!(sibling.render().unwrap(), original);
    assert_eq!(
        first.render().unwrap(),
        original,
        "sibling pair construction must not replace the first bind"
    );
    let retained = first.clone();
    drop(a);
    drop(b);
    drop(c);
    drop(first);
    assert_eq!(resident_bytes(), baseline + bytes);
    drop(sibling);
    assert!(weak[2].upgrade().is_none());
    assert!(
        weak[..2].iter().all(|w| w.upgrade().is_some()),
        "output request retains its pair after state exits"
    );
    drop(retained);
    assert!(weak.iter().all(|w| w.upgrade().is_none()));
    assert_eq!(resident_bytes(), baseline);
}

/// Independent, texture-free ownership reference for the two equisolid evaluations.
/// It intentionally does not include or rewrite PLANE_SHADER. Only the uniform prefix
/// and the mathematical camera/paint inverse are shared contracts.
fn equisolid_boundary_reference_pipeline(
    device: &wgpu::Device,
    base: &PlanePipeline,
    stable: bool,
) -> Arc<PlanePipeline> {
    let evaluation = if stable {
        r#"
    let squared=kr*kr;
    let sine=kr*sqrt(max(1.-0.25*squared,0.));
    let sigma=sine/max(r,1.e-6);
    let cosine=1.-0.5*squared;
"#
    } else {
        r#"
    let theta=2.*asin(clamp(0.5*kr,0.,1.));
    let sigma=sin(theta)/max(r,1.e-6);
    let cosine=cos(theta);
"#
    };
    let shader_source = format!(
        r#"
struct Vertex {{ @builtin(position) position:vec4<f32> }};
@vertex fn vs_main(@builtin(vertex_index) i:u32)->Vertex {{
    var points=array<vec2<f32>,3>(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.));
    var result:Vertex; result.position=vec4(points[i],0.,1.); return result;
}}
struct Params {{
    canvas:vec4<f32>, lens:vec4<f32>, camera:vec4<f32>, paint:vec4<f32>, frame:vec4<f32>,
    crop:vec4<f32>, coverage:vec4<f32>, material:vec4<f32>, mapping:vec4<f32>,
}};
@group(1) @binding(0) var<uniform> params:Params;
fn inside(p:vec2<f32>,lo:vec2<f32>,hi:vec2<f32>)->bool {{
    return all(p>=lo) && all(p<=hi);
}}
@fragment fn fs_main(vertex:Vertex)->@location(0) vec4<f32> {{
    let p=params.mapping.xy+vertex.position.xy*params.mapping.zw;
    let center=params.canvas.xy+params.lens.xy*params.canvas.zw;
    let radius=0.5*min(params.canvas.z,params.canvas.w);
    let u=(p-center)/radius; let r=length(u); let k=params.camera.x; let kr=k*r;
{evaluation}
    let direction=vec3(sigma*u,cosine);
    let t=1./max(direction.z,1.e-6);
    let v=max(t,0.)*direction-vec3(0.,0.,1.);
    let q=center+(radius/max(k,1.e-7))*v.xy;
    // Keep the paint inverse's f32 operations: identity frame and full crop are
    // asserted by the fixture, but rounding those operations away is not its contract.
    let delta=q-params.frame.xy;
    let local=vec2(params.frame.z*delta.x+params.frame.w*delta.y,
        -params.frame.w*delta.x+params.frame.z*delta.y);
    let in_uv=(params.frame.xy+local-params.paint.xy)/params.paint.zw;
    let source=mix(params.crop.xy,params.crop.zw,in_uv);
    let texture_uv=(source-params.material.xy)/params.material.zw;
    let owned=kr<=2. && direction.z>1.e-6 && inside(in_uv,vec2(0.),vec2(1.))
        && inside(source,params.coverage.xy,params.coverage.zw)
        && inside(texture_uv,vec2(0.),vec2(1.));
    // The real ramp's blue is uniformly 50; outside blue is 37. Compare ownership
    // exactly, independently of texture filtering or CPU transcendental precision.
    return vec4(0.,0.,select(37./255.,50./255.,owned),1.);
}}
"#
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("independent equisolid boundary reference"),
        source: wgpu::ShaderSource::Wgsl(shader_source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("independent equisolid boundary reference"),
        bind_group_layouts: &[Some(&base.material_layout), Some(&base.uniform_layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("independent equisolid boundary reference"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: base.format,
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
    Arc::new(PlanePipeline {
        format: base.format,
        pipeline,
        material_layout: base.material_layout.clone(),
        uniform_layout: base.uniform_layout.clone(),
    })
}

#[test]
fn plane_equisolid_gpu_boundary_contract_preserves_single_white_and_spread_evaluations() {
    use crate::plane_view::spread_reference::{PlaneSamplePoint, sample_point};
    let gpu = OffscreenGpu::new();
    let mut cache = PlaneRendererCache::default();
    let page = material(&gpu, &mut cache, 9448, false);
    let canvas = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(144., 96.));
    let left = spread_page_transform(
        Rect::from_min_size(egui::pos2(0., 24.), Vec2::new(64., 48.)),
        0.,
    );
    let dummy = spread_page_transform(
        Rect::from_min_size(egui::pos2(80., 24.), Vec2::new(64., 48.)),
        0.,
    );
    let center = Vec2::splat(0.5);
    let k = 0.209319979_f32;
    let lens = PlaneLensKind::EquisolidAngle;
    let tilt = PlaneTilt::default();
    let mut single = request_for_transform(
        &gpu,
        &mut cache,
        page.clone(),
        &left,
        canvas,
        center,
        lens,
        1.,
    );
    let mut params = single.snapshot.params;
    params.values[2][0] = k;
    assert_eq!(params.values[3], [0., 24., 64., 48.]);
    assert_eq!(params.values[4], [32., 48., 1., 0.]);
    assert_eq!(params.values[5], [0., 0., 1., 1.]);
    assert_eq!(params.values[6], [0., 0., 1., 1.]);
    assert_eq!(params.values[7], [0., 0., 1., 1.]);
    assert_eq!(params.values[2][2], 1.);
    assert_eq!(params.values[12][0], 0.);
    replace_pair_snapshot(&mut single, None, params, k);
    // White is real and enabled, but cannot own any canvas sample in this fixture.
    let offscreen_white = Rect::from_min_size(egui::pos2(10_000., 10_000.), Vec2::new(64., 48.));
    let mut white = single.clone();
    replace_pair_snapshot(
        &mut white,
        None,
        params.with_white_companion(offscreen_white),
        k,
    );
    let dummy_request = request_for_transform(
        &gpu,
        &mut cache,
        page.clone(),
        &dummy,
        canvas,
        center,
        lens,
        1.,
    );
    let mut spread = single.clone();
    replace_pair_snapshot(
        &mut spread,
        Some(page.clone()),
        params.with_second_page(&dummy_request.snapshot.params, left.paint_rect.right()),
        k,
    );
    assert_eq!(
        &single.snapshot.params.values[..16],
        &white.snapshot.params.values[..16]
    );
    assert_eq!(
        &single.snapshot.params.values[..16],
        &spread.snapshot.params.values[..16]
    );

    let probe = egui::pos2(23.5, 24.5);
    let single_q = camera_point(probe, canvas, center, k, lens, tilt).unwrap();
    let spread_q = camera_point_for_spread(probe, canvas, center, k, lens, tilt).unwrap();
    assert!(single_q.x < left.paint_rect.right() && spread_q.x < left.paint_rect.right());
    assert!(!dummy.paint_rect.contains(single_q) && !dummy.paint_rect.contains(spread_q));
    assert!(!offscreen_white.contains(single_q) && !offscreen_white.contains(spread_q));
    // This f32 example is deliberately at the strict edge: old trig evaluation is
    // just outside and the algebraic evaluation lands on the inclusive paint edge.
    // No epsilon, snapped coordinate or widened valid region is introduced.
    assert!(
        single_q.y < left.paint_rect.top(),
        "legacy CPU q={single_q:?}"
    );
    assert_eq!(spread_q.y, left.paint_rect.top());
    assert_eq!(
        sample_point(single_q, &[(&left, page.description)], None, None),
        None
    );
    assert!(matches!(
        sample_point(
            spread_q,
            &[(&left, page.description), (&dummy, page.description)],
            Some(left.paint_rect.right()),
            None
        ),
        Some(PlaneSamplePoint::Page { slot: 0, .. })
    ));
    assert_eq!(
        sample_point(
            single_q,
            &[(&left, page.description)],
            None,
            Some(offscreen_white)
        ),
        None
    );

    let single_pixels = single.render().unwrap();
    let white_pixels = white.render().unwrap();
    let spread_pixels = spread.render().unwrap();
    assert_eq!(
        single_pixels, white_pixels,
        "white decoration must not choose the spread camera"
    );
    let mut legacy_reference = single.clone();
    legacy_reference.pipeline =
        equisolid_boundary_reference_pipeline(&gpu.device, &single.pipeline, false);
    let mut stable_reference = single.clone();
    stable_reference.pipeline =
        equisolid_boundary_reference_pipeline(&gpu.device, &single.pipeline, true);
    let legacy_pixels = legacy_reference.render().unwrap();
    let stable_pixels = stable_reference.render().unwrap();
    for (x, y) in [(23u32, 24u32), (23, 23), (23, 25), (32, 48), (4, 4)] {
        let offset = ((y * 144 + x) * 4) as usize;
        assert_eq!(
            single_pixels[offset + 2],
            legacy_pixels[offset + 2],
            "single must use legacy GPU expression at ({x},{y})"
        );
        assert_eq!(
            white_pixels[offset + 2],
            legacy_pixels[offset + 2],
            "white must use legacy GPU expression at ({x},{y})"
        );
        assert_eq!(
            spread_pixels[offset + 2],
            stable_pixels[offset + 2],
            "spread must use stable GPU expression at ({x},{y})"
        );
        assert!(matches!(single_pixels[offset + 2], 37 | 50));
        assert!(matches!(spread_pixels[offset + 2], 37 | 50));
    }
    // Away from the boundary both types agree with strict CPU ownership. At the
    // edge each product path is checked against its own GPU expression above;
    // GPU trig approximations are not assumed to reproduce CPU f32 bits, nor is
    // a cross-type edge difference required on every adapter.
    for ((x, y), expected_blue) in [((32u32, 48u32), 50u8), ((4, 4), 37)] {
        let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
        for q in [
            camera_point(p, canvas, center, k, lens, tilt).unwrap(),
            camera_point_for_spread(p, canvas, center, k, lens, tilt).unwrap(),
        ] {
            let owned = sample_point(q, &[(&left, page.description)], None, None).is_some();
            assert_eq!(owned, expected_blue == 50);
        }
        let offset = ((y * 144 + x) * 4) as usize;
        assert_eq!(single_pixels[offset + 2], expected_blue);
        assert_eq!(white_pixels[offset + 2], expected_blue);
        assert_eq!(spread_pixels[offset + 2], expected_blue);
    }
}
