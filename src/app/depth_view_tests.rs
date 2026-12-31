//! Context/state/handler regressions. No application window or real model is opened.
use super::*;
use crate::depth_parallax::{DepthEntryBlock, DepthViewState};
use crate::fs_exclusive_view::{ExclusiveViewKind, FsExclusiveView};

#[cfg(windows)]
mod gpu_tests {
    use super::*;

    #[test]
    fn browser818_presentation_replacement_retires_old_depth_without_starting_new_depth_or_upscale()
    {
        for ready in [false, true] {
            let ctx = egui::Context::default();
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            let render = isolate_depth_renderer(&mut app);
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.detached_viewer_enabled = true;
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
            app.begin_mounted_detached_session_for_test(818_410, DetachedSource::Image);
            let own = tracked_depth(&mut app, ready);
            let mut sibling_evidence = None;
            let sibling = app.build_window_context_for_test(818_411, |owner| {
                sibling_evidence = Some(tracked_depth(owner, !ready));
            });
            let sibling_evidence = sibling_evidence.unwrap();
            let placement = app.default_detached_viewer_window_placement();
            let adoption = ViewerOpenAdoption::requested(ViewerOpenRequest::new(
                ViewerOpenIntent::ExternalView {
                    placement: Some(placement),
                    main_return: crate::app::external_open::MainReturn::Keep,
                },
            ));
            app.open_fullscreen_with_adoption(2, HistoryTrigger::UserChosen, None, adoption);
            assert!(app.browser_linked_viewer_session());
            assert_ne!(app.detached_viewer_window_id(), Some(818_410));
            assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
            app.sync_upscale_from_preset(2);
            assert!(!app.ai_upscale_enabled);
            assert!(app.ai_upscale_pending.is_empty());
            assert_depth_retired_with_sibling_slot(&render, &own, &sibling_evidence);
            app.with_viewer_context(sibling, |owner| {
                assert_depth_owner_live(owner, &sibling_evidence)
            })
            .unwrap();
        }
    }
}

#[test]
fn depth_wait_status_is_shared_with_panel_and_its_gate_never_owns_lifetime() {
    use crate::ai::runtime::AiRuntimeInitSnapshot;
    use crate::app::depth_view::{DepthWaitStatus, depth_wait_status};
    use crate::depth_parallax::{DepthSourcePhase, DepthSourceWait};
    let mut app = setup_app_for_test();
    depth(&mut app);
    let key = crate::depth_estimation::DepthSourceKey {
        texture_id: egui::TextureId::Managed(781),
    };
    let start = std::time::Instant::now();
    for reason in [
        DepthSourceWait::TexturePending,
        DepthSourceWait::NativeOnly,
        DepthSourceWait::AnnotationBake,
        DepthSourceWait::OriginalHold,
    ] {
        let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
            unreachable!()
        };
        state.wait_started_at = start;
        state.wait_for_source(reason);
        assert_eq!(
            state.wait_started_at, start,
            "NotYet must not restart a continuous wait"
        );
        for runtime in [
            AiRuntimeInitSnapshot::Dormant,
            AiRuntimeInitSnapshot::Initializing,
        ] {
            let status = depth_wait_status(&app.fs_exclusive_view, &runtime).unwrap();
            assert_eq!(status, DepthWaitStatus::PreparingModel);
            assert_eq!(status.overlay_text(), "3D 写真のモデルを準備中…");
            assert!(!status.visible_at(start, start + std::time::Duration::from_millis(149)));
            assert!(status.visible_at(start, start + std::time::Duration::from_millis(150)));
            assert!(!status.visible_at(start, start - std::time::Duration::from_millis(1)));
        }
        assert_eq!(
            app.depth_panel_status(),
            app.depth_wait_status().unwrap().panel_text()
        );
    }
    app.ai_runtime_init =
        crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("UI status fixture");
    assert_eq!(app.depth_wait_status(), Some(DepthWaitStatus::Calculating));
    assert_eq!(app.depth_panel_status(), "奥行きを計算中");
    assert_eq!(
        app.depth_wait_status().unwrap().overlay_text(),
        "奥行きを計算中…"
    );
    for failed in [false, true] {
        let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
            unreachable!()
        };
        state.source = if failed {
            DepthSourcePhase::Failed {
                key,
                reason: "reason".into(),
            }
        } else {
            DepthSourcePhase::Ready { key }
        };
        for runtime in [
            AiRuntimeInitSnapshot::Dormant,
            AiRuntimeInitSnapshot::Initializing,
        ] {
            assert_eq!(depth_wait_status(&app.fs_exclusive_view, &runtime), None);
        }
        assert_eq!(
            app.depth_panel_status(),
            if failed {
                "失敗しました (reason)"
            } else {
                ""
            }
        );
    }
    for target in [
        FsExclusiveView::None,
        FsExclusiveView::Panorama(crate::panorama::PanoramaState::new(
            0.0,
            0.0,
            crate::panorama::PanoProjection::Perspective,
        )),
    ] {
        app.set_fs_exclusive_view(target, "depth_wait_status_non_depth");
        assert!(app.depth_wait_status().is_none());
        assert!(app.depth_panel_status().is_empty());
    }
}

#[test]
fn depth_wait_clock_survives_readback_estimation_and_resets_only_after_terminal() {
    use crate::depth_parallax::{DepthSourcePhase, DepthSourceWait};
    let render = renderer();
    let mut app = setup_app_for_test();
    let mut state = DepthViewState::new(app.edit_request_owner_context());
    let old = std::time::Instant::now() - std::time::Duration::from_secs(2);
    state.wait_started_at = old;
    let texture = render.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth-wait-clock"),
        size: wgpu::Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let key = crate::depth_estimation::DepthSourceKey {
        texture_id: egui::TextureId::Managed(782),
    };
    state
        .select_source(&render.device, &render.queue, &texture, key)
        .unwrap();
    assert!(matches!(state.source, DepthSourcePhase::ReadingBack { .. }));
    assert_eq!(state.wait_started_at, old);
    app.set_fs_exclusive_view(
        FsExclusiveView::Depth(Box::new(state)),
        "depth_wait_readback",
    );
    assert!(app.depth_wait_status().is_some());
    let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
        unreachable!()
    };
    let map = crate::depth_estimation::DepthMap {
        key,
        width: 2,
        height: 2,
        values: vec![half::f16::from_f32(0.5); 4],
        median: 0.5,
    };
    state.source = DepthSourcePhase::Estimating {
        key,
        pending: crate::depth_estimation::DepthPending::completed_for_test(state.context, 80, map),
    };
    assert_eq!(state.wait_started_at, old);
    assert!(app.depth_wait_status().is_some());
    let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
        unreachable!()
    };
    state.wait_for_source(DepthSourceWait::NativeOnly);
    assert_eq!(state.wait_started_at, old);
    let next_key = crate::depth_estimation::DepthSourceKey {
        texture_id: egui::TextureId::Managed(783),
    };
    state
        .select_source(&render.device, &render.queue, &texture, next_key)
        .unwrap();
    assert_eq!(
        state.wait_started_at, old,
        "new key during pending remains one busy presentation"
    );
    state.source = DepthSourcePhase::Ready { key: next_key };
    state.wait_for_source(DepthSourceWait::TexturePending);
    assert!(state.wait_started_at > old);
    state.wait_started_at = old;
    for failed in [false, true] {
        state.source = if failed {
            DepthSourcePhase::Failed {
                key: next_key,
                reason: "fixture".into(),
            }
        } else {
            DepthSourcePhase::Ready { key: next_key }
        };
        state
            .select_source(&render.device, &render.queue, &texture, key)
            .unwrap();
        assert!(state.wait_started_at > old);
        state.wait_started_at = old;
        state
            .select_source(&render.device, &render.queue, &texture, key)
            .unwrap();
        assert_eq!(
            state.wait_started_at, old,
            "same-key pass never restarts the gate"
        );
    }
}

#[cfg(windows)]
fn renderer() -> egui_wgpu::RenderState {
    crate::test_gpu_group::assert_gpu_test_group();
    static RENDERER: std::sync::OnceLock<egui_wgpu::RenderState> = std::sync::OnceLock::new();
    RENDERER
        .get_or_init(|| {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
            descriptor.backends = crate::wgpu_backend_policy::GpuBackendRequest::Auto.backends();
            descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
            let instance = wgpu::Instance::new(descriptor);
            let adapter =
                pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
            let (device, queue) =
                pollster::block_on(adapter.request_device(&Default::default())).unwrap();
            let target_format = wgpu::TextureFormat::Rgba8Unorm;
            let renderer = egui_wgpu::Renderer::new(&device, target_format, Default::default());
            egui_wgpu::RenderState {
                instance,
                adapter,
                available_adapters: Vec::new(),
                device,
                queue,
                target_format,
                renderer: Arc::new(egui::epaint::mutex::RwLock::new(renderer)),
            }
        })
        .clone()
}

fn install_still(app: &mut App, ctx: &egui::Context, idx: usize, size: [usize; 2]) {
    let pixels = Arc::new(egui::ColorImage::filled(size, egui::Color32::WHITE));
    let tex = ctx.load_texture(
        format!("depth_test_{idx}"),
        (*pixels).clone(),
        Default::default(),
    );
    app.fs_cache.insert(
        idx,
        FsCacheEntry::Static {
            pdf_metadata: None,
            preview: None,
            pdf_rerender_failures: Vec::new(),
            tex,
            pixels,
            source_dims: Some(size),
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
}

pub(super) fn install_pages(app: &mut App, ctx: &egui::Context) {
    app.items = vec![
        GridItem::Image("depth-first.jpg".into()),
        GridItem::Video("depth-video.mp4".into()),
        GridItem::Image("depth-panorama.jpg".into()),
        GridItem::Image("depth-last.jpg".into()),
    ];
    app.image_metas = vec![None; app.items.len()];
    app.thumbnails = (0..app.items.len())
        .map(|_| ThumbnailState::Pending)
        .collect();
    app.rebuild_visible_indices();
    app.fullscreen_idx = Some(0);
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.reading_flow = crate::settings::ReadingFlow::Paged;
    #[cfg(windows)]
    {
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.wgpu_render_state = Some(renderer());
    }
    install_still(app, ctx, 0, [2, 3]);
    install_still(app, ctx, 2, [2, 1]);
    install_still(app, ctx, 3, [2, 3]);
}

fn depth(app: &mut App) {
    let state = DepthViewState::new(app.edit_request_owner_context());
    app.set_fs_exclusive_view(FsExclusiveView::Depth(Box::new(state)), "depth_test_on");
}

#[cfg(windows)]
struct DepthOwnerEvidence {
    cancel: Option<Arc<AtomicBool>>,
    resource_id: Option<u64>,
}

#[cfg(windows)]
fn isolate_depth_renderer(app: &mut App) -> egui_wgpu::RenderState {
    let mut render = app.wgpu_render_state.clone().unwrap();
    // Share the device, but never callback slots between independently running tests.
    render.renderer = Arc::new(egui::epaint::mutex::RwLock::new(egui_wgpu::Renderer::new(
        &render.device,
        render.target_format,
        Default::default(),
    )));
    app.wgpu_render_state = Some(render.clone());
    render
}

/// Exercise pending cancellation and published GPU ownership in separate, valid phases.
#[cfg(windows)]
fn tracked_depth(app: &mut App, ready: bool) -> DepthOwnerEvidence {
    let render = app.wgpu_render_state.clone().unwrap();
    let context = app.edit_request_owner_context();
    let key = crate::depth_estimation::DepthSourceKey {
        texture_id: egui::TextureId::Managed(88_071),
    };
    let map = crate::depth_estimation::DepthMap {
        key,
        width: 2,
        height: 2,
        values: vec![half::f16::from_f32(0.5); 4],
        median: 0.5,
    };
    let mut state = DepthViewState::new(context);
    state.attach_renderer(&render);
    let evidence = if ready {
        let source = render.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth-owner-retirement-source"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        state.lru.insert(
            key,
            Arc::new(
                crate::depth_parallax_wgpu::DepthTexture::upload(
                    &render.device,
                    &render.queue,
                    map,
                )
                .unwrap(),
            ),
        );
        state
            .select_source(&render.device, &render.queue, &source, key)
            .unwrap();
        let resource_id = state.ready().unwrap().resource_id;
        state.publish(&mut render.renderer.write().callback_resources);
        DepthOwnerEvidence {
            cancel: None,
            resource_id: Some(resource_id),
        }
    } else {
        let pending =
            crate::depth_estimation::DepthPending::completed_for_test(context, 70_311, map);
        let cancel = pending.cancellation_token_for_test();
        assert!(!cancel.load(Ordering::Acquire));
        state.source = crate::depth_parallax::DepthSourcePhase::Estimating { key, pending };
        DepthOwnerEvidence {
            cancel: Some(cancel),
            resource_id: None,
        }
    };
    app.set_fs_exclusive_view(FsExclusiveView::Depth(Box::new(state)), "depth_owner_test");
    evidence
}

#[cfg(windows)]
pub(super) fn install_ready_depth_for_export(app: &mut App) {
    isolate_depth_renderer(app);
    tracked_depth(app, true);
}

#[cfg(windows)]
pub(crate) fn record_ready_display(app: &App, ctx: &egui::Context) {
    use crate::displayed_image_transform::{
        DisplayedImageTransform, DisplayedImageTransformInput, FullscreenFitScaleLimits,
        RectPixelFit, ResolvedDisplayPlacement,
    };
    let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else {
        panic!("ready depth")
    };
    let transform = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
        mirror_x: false,
        page_idx: app.fullscreen_idx.unwrap(),
        viewport_rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.)),
        source_size: egui::vec2(200., 300.),
        texture_size: egui::vec2(200., 300.),
        rotation: crate::rotation_db::Rotation::None,
        free_rotation_rad: 0.,
        content_bbox: None,
        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
            crate::settings::FullscreenFitMode::Page,
        ),
        fit_scale_limits: FullscreenFitScaleLimits::default(),
        pixels_per_point: 1.,
        placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
        pixel_fit: RectPixelFit::Texels,
    })
    .unwrap();
    super::depth_export::record_display(
        ctx,
        app.edit_request_owner_context(),
        state.ready().unwrap().resource_id,
        app.items_generation,
        &transform,
        &crate::ui_fullscreen::FsBgStyle::Solid(egui::Color32::BLACK),
    );
}

#[cfg(windows)]
fn assert_depth_owner_live(app: &App, evidence: &DepthOwnerEvidence) {
    let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else {
        panic!("sibling must retain its Depth owner");
    };
    if let Some(cancel) = &evidence.cancel {
        assert!(!cancel.load(Ordering::Acquire));
        assert!(matches!(
            &state.source,
            crate::depth_parallax::DepthSourcePhase::Estimating { pending, .. }
                if pending.request_id() == 70_311
        ));
    }
    if let Some(resource_id) = evidence.resource_id {
        assert_eq!(state.ready().unwrap().resource_id, resource_id);
        assert!(state.lru.resident_bytes() > 0);
    }
}

#[cfg(windows)]
fn assert_depth_retired_with_sibling_slot(
    render: &egui_wgpu::RenderState,
    retired: &DepthOwnerEvidence,
    sibling: &DepthOwnerEvidence,
) {
    if let Some(cancel) = &retired.cancel {
        assert!(cancel.load(Ordering::Acquire));
    }
    let renderer = render.renderer.read();
    let slot = renderer
        .callback_resources
        .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>();
    assert_eq!(slot.map(|slot| slot.0.resource_id), sibling.resource_id);
}

#[cfg(windows)]
#[test]
fn depth_actual_independent_activation_retires_own_request_or_slot_and_keeps_sibling() {
    for presentation in [
        ViewerPresentation::MainWindow,
        ViewerPresentation::Fullscreen,
        ViewerPresentation::DetachedWindow,
    ] {
        for ready in [false, true] {
            let ctx = egui::Context::default();
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            app.viewer_presentation = presentation;
            let render = isolate_depth_renderer(&mut app);
            let own = tracked_depth(&mut app, ready);
            let mut sibling_evidence = None;
            let sibling = app.build_window_context_for_test(70_312, |owner| {
                sibling_evidence = Some(tracked_depth(owner, !ready));
            });
            let sibling_evidence = sibling_evidence.unwrap();

            app.activate_mounted_as_independent_detached(70_313);

            assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
            assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
            assert_depth_retired_with_sibling_slot(&render, &own, &sibling_evidence);
            app.with_viewer_context(sibling, |owner| {
                assert_depth_owner_live(owner, &sibling_evidence);
            })
            .unwrap();
            assert_depth_retired_with_sibling_slot(&render, &own, &sibling_evidence);
        }
    }
}

#[cfg(windows)]
#[test]
fn depth_linked_independent_open_retires_before_publishing_the_new_session_flag() {
    for ready in [false, true] {
        let ctx = egui::Context::default();
        let mut app = setup_app_for_test();
        install_pages(&mut app, &ctx);
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.detached_viewer_independent_active = false;
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        let render = isolate_depth_renderer(&mut app);
        let own = tracked_depth(&mut app, ready);
        app.prepare_viewer_presentation_open(
            0,
            false,
            crate::app::ViewerOpenAdoption::ContextContinuation,
        );
        assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
        assert!(app.detached_viewer_independent_active);
        assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
        if let Some(cancel) = own.cancel {
            assert!(cancel.load(Ordering::Acquire));
        }
        assert!(
            render
                .renderer
                .read()
                .callback_resources
                .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                .is_none()
        );
    }
}

#[cfg(windows)]
#[test]
fn depth_linked_close_retires_request_or_gpu_slot_immediately() {
    for ready in [false, true] {
        let ctx = egui::Context::default();
        let mut app = setup_app_for_test();
        install_pages(&mut app, &ctx);
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.settings.detached_viewer_enabled = true;
        let render = isolate_depth_renderer(&mut app);
        let own = tracked_depth(&mut app, ready);
        app.close_fullscreen();
        assert!(app.fullscreen_idx.is_none());
        assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
        if let Some(cancel) = own.cancel {
            assert!(cancel.load(Ordering::Acquire));
        }
        assert!(
            render
                .renderer
                .read()
                .callback_resources
                .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                .is_none()
        );
    }
}

#[cfg(windows)]
#[test]
fn depth_actual_forks_retire_before_new_identity_and_keep_sibling_request_or_slot() {
    for presentation in [
        ViewerPresentation::MainWindow,
        ViewerPresentation::Fullscreen,
        ViewerPresentation::DetachedWindow,
    ] {
        for live in [false, true] {
            for ready in [false, true] {
                let ctx = egui::Context::default();
                let mut app = setup_app_for_test();
                install_pages(&mut app, &ctx);
                app.viewer_presentation = presentation;
                let folder = app.tmp.path().join("depth-owner-fork");
                app.current_folder = Some(folder.clone());
                app.items[0] = GridItem::Image(folder.join("page.jpg"));
                let main = app.viewer_context_main();
                let render = isolate_depth_renderer(&mut app);
                let own = tracked_depth(&mut app, ready);
                let mut sibling_evidence = None;
                let sibling = app.build_window_context_for_test(70_314, |owner| {
                    sibling_evidence = Some(tracked_depth(owner, !ready));
                });
                let sibling_evidence = sibling_evidence.unwrap();

                let child = if live {
                    app.bind_window(main, 70_315).unwrap();
                    app.fork_mounted_live_media_context(70_315)
                } else {
                    app.fork_materialized_still_context(&folder, 0)
                };

                assert_ne!(child, main);
                assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
                assert_depth_retired_with_sibling_slot(&render, &own, &sibling_evidence);
                app.with_viewer_context(child, |owner| {
                    assert!(matches!(owner.fs_exclusive_view, FsExclusiveView::None));
                })
                .unwrap();
                app.with_viewer_context(sibling, |owner| {
                    assert_depth_owner_live(owner, &sibling_evidence);
                })
                .unwrap();
                assert_depth_retired_with_sibling_slot(&render, &own, &sibling_evidence);
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn depth_fork_retirement_preserves_existing_panorama_state_and_intent_transfer() {
    for live in [false, true] {
        let ctx = egui::Context::default();
        let mut app = setup_app_for_test();
        install_pages(&mut app, &ctx);
        let folder = app.tmp.path().join("panorama-owner-fork");
        app.current_folder = Some(folder.clone());
        app.items[0] = GridItem::Image(folder.join("page.jpg"));
        app.panorama_intent.on = true;
        app.panorama_intent.projection = Some(crate::panorama::PanoProjection::Equidistant);
        let mut panorama = crate::panorama::PanoramaState::new(
            0.4,
            -0.2,
            crate::panorama::PanoProjection::Equidistant,
        );
        panorama.fov_y = 2.0;
        panorama.drag_active = true;
        panorama.last_pointer = Some(egui::pos2(11.0, 13.0));
        app.set_fs_exclusive_view(FsExclusiveView::Panorama(panorama), "panorama_fork_test");
        let main = app.viewer_context_main();
        let child = if live {
            app.bind_window(main, 70_316).unwrap();
            app.fork_mounted_live_media_context(70_316)
        } else {
            app.fork_materialized_still_context(&folder, 0)
        };
        assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
        assert!(!app.panorama_intent.on);
        app.with_viewer_context(child, |owner| {
            let panorama = owner.panorama_state().unwrap();
            assert_eq!(
                (panorama.yaw, panorama.pitch, panorama.fov_y),
                (0.4, -0.2, 2.0)
            );
            assert_eq!(
                panorama.projection,
                crate::panorama::PanoProjection::Equidistant
            );
            assert!(panorama.drag_active);
            assert_eq!(panorama.last_pointer, Some(egui::pos2(11.0, 13.0)));
            assert!(owner.panorama_intent.on);
            assert_eq!(
                owner.panorama_intent.projection,
                Some(crate::panorama::PanoProjection::Equidistant)
            );
        })
        .unwrap();
    }
}

#[test]
fn depth_replaces_active_or_inactive_panorama_and_clears_only_its_intent() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    for idx in [0, 2] {
        app.fullscreen_idx = Some(idx);
        app.panorama_intent.on = true;
        app.panorama_intent.projection = Some(crate::panorama::PanoProjection::Equidistant);
        app.set_fs_exclusive_view(
            FsExclusiveView::Panorama(crate::panorama::PanoramaState::new(
                0.25,
                -0.1,
                crate::panorama::PanoProjection::Equidistant,
            )),
            "panorama_test_on",
        );
        assert_eq!(app.is_panorama_mode_active(idx), idx == 2);
        depth(&mut app);
        assert!(app.panorama_state().is_none());
        assert!(!app.panorama_intent.on);
        assert_eq!(
            app.panorama_intent.projection,
            Some(crate::panorama::PanoProjection::Equidistant)
        );
        assert_eq!(
            app.fs_exclusive_view_active(idx),
            Some(ExclusiveViewKind::Depth)
        );
        app.toggle_panorama_mode(idx);
        app.reconcile_panorama_session_intent(idx);
        assert!(app.fs_exclusive_view.is_depth());
        assert!(!app.panorama_intent.on);
    }
    app.set_fs_exclusive_view(FsExclusiveView::None, "depth_test_off");
    app.fullscreen_idx = Some(2);
    app.reconcile_panorama_session_intent(2);
    assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
}

#[cfg(windows)]
#[test]
fn depth_continues_between_stills_but_video_cannot_resurrect_it() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    assert_eq!(app.depth_entry_allowed(0), Ok(()));
    depth(&mut app);
    for idx in [0, 2, 3] {
        app.fullscreen_idx = Some(idx);
        assert!(app.depth_view_may_continue(idx));
    }
    app.fullscreen_idx = Some(1);
    assert_eq!(app.depth_entry_allowed(1), Err(DepthEntryBlock::Video));
    assert!(!app.depth_view_may_continue(1));
    assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
    app.fullscreen_idx = Some(2);
    assert!(!app.depth_view_may_continue(2));
    app.reconcile_panorama_session_intent(2);
    assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
}

#[cfg(windows)]
#[test]
fn depth_missing_model_opens_setup_without_capturing_or_replacing_panorama() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    app.fullscreen_idx = Some(2);
    app.toggle_panorama_mode(2);
    assert!(app.panorama_intent.on);
    assert!(app.depth_setup.installed_model_path().is_none());
    app.toggle_depth_parallax(&ctx, 2);
    assert!(app.depth_setup.modal_open());
    assert!(app.panorama_state().is_some());
    assert!(app.panorama_intent.on);
    assert!(!app.fs_exclusive_view.is_depth());
    app.fullscreen_idx = Some(0);
    app.poll_depth_setup(&ctx);
    assert!(!app.fs_exclusive_view.is_depth());
}

#[cfg(windows)]
#[test]
fn depth_continuation_ends_for_animation_continuous_reading_and_closed_viewer() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    for case in ["animation", "continuous", "closed"] {
        install_pages(&mut app, &ctx);
        depth(&mut app);
        let expected = match case {
            "animation" => {
                if let Some(FsCacheEntry::Static { animation, .. }) = app.fs_cache.get_mut(&0) {
                    *animation = crate::fs_animation::StaticAnimationState::FirstFrameOnly(
                        crate::canonical_image_loader::CanonicalAnimatedFormat::Gif,
                    );
                }
                DepthEntryBlock::Animation
            }
            "continuous" => {
                app.reading_flow = crate::settings::ReadingFlow::Vertical;
                DepthEntryBlock::ContinuousReading
            }
            _ => {
                app.fullscreen_idx = None;
                DepthEntryBlock::NotImageViewer
            }
        };
        assert_eq!(app.depth_entry_allowed(0), Err(expected), "{case}");
        assert!(!app.depth_view_may_continue(0), "{case}");
        assert!(
            matches!(app.fs_exclusive_view, FsExclusiveView::None),
            "{case}"
        );
        install_pages(&mut app, &ctx);
        assert!(!app.depth_view_may_continue(0), "{case} must not resume");
    }
}

#[cfg(windows)]
#[test]
fn depth_rejects_spread_and_editing_at_the_shared_entry_boundary() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    app.erase_mode = true;
    assert_eq!(app.depth_entry_allowed(0), Err(DepthEntryBlock::Editing));
    app.erase_mode = false;
    app.items = vec![
        GridItem::Image("first.jpg".into()),
        GridItem::Image("second.jpg".into()),
    ];
    app.image_metas = vec![None; app.items.len()];
    app.thumbnails = (0..app.items.len())
        .map(|_| ThumbnailState::Pending)
        .collect();
    app.rebuild_visible_indices();
    install_still(&mut app, &ctx, 1, [2, 3]);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    assert!(matches!(
        app.resolve_visible_spread_pair(0),
        crate::ui_fullscreen::SpreadPair::Double { .. }
    ));
    depth(&mut app);
    assert_eq!(app.depth_entry_allowed(0), Err(DepthEntryBlock::Spread));
    assert!(!app.depth_view_may_continue(0));
    app.spread_mode = crate::settings::SpreadMode::Single;
    assert!(!app.depth_view_may_continue(0));
}

#[test]
fn depth_close_and_foreground_park_remove_the_context_owner() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    for in_window in [false, true] {
        install_pages(&mut app, &ctx);
        #[cfg(windows)]
        {
            app.viewer_presentation = if in_window {
                ViewerPresentation::MainWindow
            } else {
                ViewerPresentation::Fullscreen
            };
        }
        #[cfg(not(windows))]
        let _ = in_window;
        depth(&mut app);
        app.reset_detached_pause_foreground_modes(0);
        assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
        depth(&mut app);
        app.close_fullscreen();
        assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
        assert!(app.fullscreen_idx.is_none());
    }
}

#[cfg(windows)]
#[test]
fn depth_presentation_entry_continuation_and_commit_share_context_eligibility() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    let independent = app.build_window_context_for_test(70_320, |owner| {
        install_pages(owner, &ctx);
    });
    for context in [app.viewer_context_main(), independent] {
        app.with_viewer_context(context, |owner| {
            for source in [
                ViewerPresentation::MainWindow,
                ViewerPresentation::Fullscreen,
                ViewerPresentation::DetachedWindow,
            ] {
                for independent in [false, true] {
                    owner.viewer_presentation = source;
                    owner.detached_viewer_independent_active = independent;
                    assert_eq!(owner.depth_entry_allowed(0), Ok(()),
                        "context={context:?}, source={source:?}, independent={independent}");
                    depth(owner);
                    assert!(owner.depth_view_may_continue(0));
                    for target in [ViewerPresentation::MainWindow, ViewerPresentation::Fullscreen,
                        ViewerPresentation::DetachedWindow] {
                        for target_independent in [false, true] {
                            owner.viewer_presentation = source;
                            owner.detached_viewer_independent_active = independent;
                            depth(owner);
                            owner.feedback_toasts_for_test.clear();
                            owner.commit_viewer_session(target, target_independent, "depth_session_matrix");
                            assert_eq!(owner.viewer_presentation, target);
                            let continues = source == target
                                && independent == target_independent;
                            assert_eq!(owner.fs_exclusive_view.is_depth(), continues,
                                "context={context:?} ({source:?},{independent}) -> ({target:?},{target_independent})");
                            assert_eq!(owner.feedback_toasts_for_test.len(), usize::from(!continues));
                            if !continues {
                                assert!(owner.feedback_toasts_for_test[0].0.contains("D キー"));
                            }
                        }
                    }
                }
            }
            owner.set_fs_exclusive_view(FsExclusiveView::None, "depth_matrix_end");
        })
        .unwrap();
    }
}

#[cfg(windows)]
#[test]
fn depth_presentation_toast_uses_effective_reentry_key_or_button() {
    let mut app = setup_app_for_test();
    for (ini, hint) in [
        ("", "D キーでもう一度使えます"),
        (
            "[FsImage]\nFsDepthParallax = F13\n",
            "F13 キーでもう一度使えます",
        ),
        (
            "[FsImage]\nFsDepthParallax = none\n",
            "上部の 3D ボタンでもう一度使えます",
        ),
    ] {
        app.keymap = crate::keymap::Keymap::from_ini_str(ini);
        for (from, to) in [
            (
                ViewerPresentation::MainWindow,
                ViewerPresentation::Fullscreen,
            ),
            (
                ViewerPresentation::Fullscreen,
                ViewerPresentation::MainWindow,
            ),
            (
                ViewerPresentation::MainWindow,
                ViewerPresentation::DetachedWindow,
            ),
            (
                ViewerPresentation::Fullscreen,
                ViewerPresentation::DetachedWindow,
            ),
            (
                ViewerPresentation::DetachedWindow,
                ViewerPresentation::MainWindow,
            ),
            (
                ViewerPresentation::DetachedWindow,
                ViewerPresentation::Fullscreen,
            ),
        ] {
            app.viewer_presentation = from;
            depth(&mut app);
            app.feedback_toasts_for_test.clear();
            app.commit_viewer_presentation(to, "depth_reentry_hint");
            assert!(!app.fs_exclusive_view.is_depth());
            assert_eq!(app.feedback_toasts_for_test.len(), 1);
            assert!(app.feedback_toasts_for_test[0].0.ends_with(hint), "{ini}");
        }
    }
}

#[cfg(windows)]
#[test]
fn depth_same_presentation_preserves_request_lru_and_slot() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    let render = isolate_depth_renderer(&mut app);
    for presentation in [
        ViewerPresentation::MainWindow,
        ViewerPresentation::Fullscreen,
        ViewerPresentation::DetachedWindow,
    ] {
        for ready in [false, true] {
            app.viewer_presentation = presentation;
            app.set_fs_exclusive_view(FsExclusiveView::None, "depth_same_presentation_setup");
            let evidence = tracked_depth(&mut app, ready);
            let started = match &app.fs_exclusive_view {
                FsExclusiveView::Depth(state) => state.started_at,
                _ => unreachable!(),
            };
            app.feedback_toasts_for_test.clear();
            app.commit_viewer_presentation(presentation, "depth_same_presentation");
            assert_depth_owner_live(&app, &evidence);
            let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else {
                unreachable!();
            };
            assert_eq!(state.started_at, started);
            assert!(app.feedback_toasts_for_test.is_empty());
            assert_eq!(
                render
                    .renderer
                    .read()
                    .callback_resources
                    .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                    .map(|slot| slot.0.resource_id),
                evidence.resource_id
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn depth_linked_f11_keeps_readback_estimation_and_ready_owners_in_both_directions() {
    std::thread::spawn(|| {
        use crate::depth_parallax::DepthSourcePhase;
        let _input = crate::key_input::lock_test_input();
        for phase in ["reading", "estimating", "ready"] {
            let mut app = setup_app_for_test();
            let mut viewer = super::depth_main_window_tests::RootDepthViewer::linked(&mut app);
            viewer.ready(&mut app);
            viewer.frame(&mut app, vec![]);
            let child = viewer.child_viewport();
            let render = app.wgpu_render_state.clone().unwrap();
            let source = app.ensure_final_composite_material(&viewer.ctx, 0).unwrap();
            let key = crate::depth_estimation::DepthSourceKey {
                texture_id: source.source_texture().id(),
            };
            let backing = render
                .renderer
                .read()
                .texture(&key.texture_id)
                .unwrap()
                .texture
                .clone()
                .unwrap();
            let mut cancel = None;
            if phase != "ready" {
                let FsExclusiveView::Depth(old) = &app.fs_exclusive_view else {
                    unreachable!()
                };
                let cached = old.ready().unwrap().depth.clone();
                let mut state = DepthViewState::new(app.edit_request_owner_context());
                state.attach_renderer(&render);
                state.lru.insert(
                    crate::depth_estimation::DepthSourceKey {
                        texture_id: egui::TextureId::Managed(88_901),
                    },
                    cached,
                );
                state
                    .select_source(&render.device, &render.queue, &backing, key)
                    .unwrap();
                if phase == "estimating" {
                    let pending = crate::depth_estimation::DepthPending::completed_for_test(
                        state.context,
                        88_902,
                        crate::depth_estimation::DepthMap {
                            key,
                            width: 4,
                            height: 6,
                            values: vec![half::f16::from_f32(0.5); 24],
                            median: 0.5,
                        },
                    );
                    cancel = Some(pending.cancellation_token_for_test());
                    state.source = DepthSourcePhase::Estimating { key, pending };
                }
                app.set_fs_exclusive_view(
                    FsExclusiveView::Depth(Box::new(state)),
                    "linked_f11_pending",
                );
            }
            let FsExclusiveView::Depth(before) = &app.fs_exclusive_view else {
                unreachable!()
            };
            let started = before.started_at;
            let bytes = before.lru.resident_bytes();
            let ready_id = before.ready().map(|r| r.resource_id);
            app.window_visible = false; // No worker/model; only exercise the real F11 input owner.
            for borderless in [false, true] {
                app.detached_viewer_borderless_fullscreen = borderless;
                app.detached_viewer_borderless_transition = None;
                viewer.frame(
                    &mut app,
                    [true, false]
                        .map(|pressed| egui::Event::Key {
                            key: egui::Key::F11,
                            physical_key: Some(egui::Key::F11),
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        })
                        .to_vec(),
                );
                assert!(app.detached_viewer_borderless_transition.is_some());
                assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
                let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else {
                    panic!("F11 retired {phase}");
                };
                assert_eq!(state.started_at, started);
                assert_eq!(state.lru.resident_bytes(), bytes);
                assert_eq!(state.ready().map(|r| r.resource_id), ready_id);
                assert_eq!(
                    matches!(state.source, DepthSourcePhase::ReadingBack { .. }),
                    phase == "reading"
                );
                assert_eq!(
                    matches!(state.source, DepthSourcePhase::Estimating { .. }),
                    phase == "estimating"
                );
                if let Some(cancel) = &cancel {
                    assert!(!cancel.load(Ordering::Acquire));
                }
                assert_eq!(
                    render
                        .renderer
                        .read()
                        .callback_resources
                        .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                        .map(|r| r.0.resource_id),
                    ready_id
                );
            }
            // Complete pending GPU maps after both F11 requests. The same owner must adopt.
            render
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                })
                .unwrap();
            let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
                unreachable!()
            };
            let context = state.context;
            state.advance(
                &render.device,
                &render.queue,
                &viewer.ctx,
                child,
                |submitted, _, _| {
                    assert_eq!(submitted, key);
                    Ok(crate::depth_estimation::DepthPending::completed_for_test(
                        context,
                        88_903,
                        crate::depth_estimation::DepthMap {
                            key,
                            width: 4,
                            height: 6,
                            values: vec![half::f16::from_f32(0.5); 24],
                            median: 0.5,
                        },
                    ))
                },
            );
            assert!(
                matches!(state.source, DepthSourcePhase::Ready { .. }),
                "{phase} result adopted after F11"
            );
            app.detached_viewer_borderless_transition = None; // Native window application is outside headless tests.
            app.window_visible = true;
            viewer.size = egui::vec2(820., 600.);
            viewer.frame(&mut app, vec![]);
            assert_eq!(
                viewer.callbacks(),
                vec![
                    app.fullscreen_page_layout
                        .single_page()
                        .unwrap()
                        .transform
                        .paint_rect
                ]
            );
        }
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn depth_actual_still_window_toggle_retires_before_the_next_presentation() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    app.settings.video_in_window_mode = false;
    app.native_video_in_window_active = false;
    depth(&mut app);
    app.toggle_still_window_mode();
    assert_eq!(app.viewer_presentation, ViewerPresentation::MainWindow);
    assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
    assert_eq!(app.depth_entry_allowed(0), Ok(()));
    depth(&mut app);
    app.toggle_still_window_mode();
    assert_eq!(app.viewer_presentation, ViewerPresentation::Fullscreen);
    assert!(!app.depth_view_may_continue(0));
    assert!(app.fullscreen_idx.is_some());
}

#[cfg(windows)]
#[test]
fn depth_f11_d_reentry_rejects_old_readback_and_estimation_after_new_slot_is_published() {
    use crate::depth_estimation::{DepthMap, DepthPending, DepthSourceKey};
    use crate::depth_parallax::DepthSourcePhase;
    let _input_guard = crate::key_input::lock_test_input();
    for start in [
        ViewerPresentation::MainWindow,
        ViewerPresentation::Fullscreen,
    ] {
        for estimating in [false, true] {
            let ctx = egui::Context::default();
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            let render = isolate_depth_renderer(&mut app);
            app.viewer_presentation = start;
            app.settings.video_in_window_mode = start == ViewerPresentation::MainWindow;
            app.native_video_in_window_active = start == ViewerPresentation::MainWindow;
            let model_path = app.tmp.path().join("unused-depth-model.onnx");
            app.depth_setup
                .set_status_for_test(crate::addon::AddonStatus::Valid {
                    model_id: "depth-reentry-fixture".into(),
                    bytes: 1,
                    model_path,
                    mmproj_path: None,
                });
            let source = render.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth-reentry-source"),
                size: wgpu::Extent3d {
                    width: 2,
                    height: 2,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let key = DepthSourceKey {
                texture_id: egui::TextureId::Managed(88_072),
            };
            let map = || DepthMap {
                key,
                width: 2,
                height: 2,
                values: vec![half::f16::from_f32(0.5); 4],
                median: 0.5,
            };
            // Give the outgoing owner cached data as well as pending work.
            let mut old = DepthViewState::new(app.edit_request_owner_context());
            old.attach_renderer(&render);
            old.lru.insert(
                DepthSourceKey {
                    texture_id: egui::TextureId::Managed(88_073),
                },
                Arc::new(
                    crate::depth_parallax_wgpu::DepthTexture::upload(
                        &render.device,
                        &render.queue,
                        map(),
                    )
                    .unwrap(),
                ),
            );
            old.select_source(&render.device, &render.queue, &source, key)
                .unwrap();
            assert!(matches!(old.source, DepthSourcePhase::ReadingBack { .. }));
            let (pending, complete_old) = DepthPending::deferred_for_test(old.context, 70_321, key);
            let cancel = pending.cancellation_token_for_test();
            if estimating {
                old.source = DepthSourcePhase::Estimating { key, pending };
            } else {
                drop(pending); // ReadingBack owns only its GPU map callbacks.
            }
            assert!(old.lru.resident_bytes() > 0);
            app.set_fs_exclusive_view(FsExclusiveView::Depth(Box::new(old)), "depth_reentry_old");
            depth_key_frame(
                &mut app,
                &ctx,
                &[(egui::Key::F11, true), (egui::Key::F11, false)],
            );
            assert_ne!(app.viewer_presentation, start);
            assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
            assert!(cancel.load(Ordering::Acquire));
            assert!(
                render
                    .renderer
                    .read()
                    .callback_resources
                    .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                    .is_none()
            );
            depth_key_frame(
                &mut app,
                &ctx,
                &[(egui::Key::D, true), (egui::Key::D, false)],
            );
            let FsExclusiveView::Depth(new) = &mut app.fs_exclusive_view else {
                panic!("D must reenter in either presentation");
            };
            assert_eq!(
                new.lru.resident_bytes(),
                0,
                "presentation switch must drop the outgoing LRU"
            );
            assert!(matches!(
                new.source,
                DepthSourcePhase::WaitingForStableTexture
            ));
            assert!(new.ready().is_none());
            // Same context and same source key: only the fresh request receiver may publish.
            new.select_source(&render.device, &render.queue, &source, key)
                .unwrap();
            new.source = DepthSourcePhase::Estimating {
                key,
                pending: DepthPending::completed_for_test(new.context, 70_322, map()),
            };
            new.advance(
                &render.device,
                &render.queue,
                &ctx,
                egui::ViewportId::ROOT,
                |_, _, _| panic!("fresh estimation already submitted"),
            );
            let current = new.ready().expect("fresh result adopted");
            new.publish(&mut render.renderer.write().callback_resources);
            // The old estimate arrives after the new owner/slot exists. A retired
            // receiver cannot deliver it. Pending GPU maps also finish only now.
            assert!(!complete_old(map()));
            render
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                })
                .unwrap();
            new.advance(
                &render.device,
                &render.queue,
                &ctx,
                egui::ViewportId::ROOT,
                |_, _, _| panic!("old readback must never submit through new owner"),
            );
            assert_eq!(new.ready().unwrap().resource_id, current.resource_id);
            assert_eq!(new.context, current.context);
            assert_eq!(new.lru.resident_bytes(), current.depth.byte_size());
            assert_eq!(
                render
                    .renderer
                    .read()
                    .callback_resources
                    .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                    .unwrap()
                    .0
                    .resource_id,
                current.resource_id
            );
        }
    }
    crate::key_input::clear_test_frame();
}

#[cfg(windows)]
#[test]
fn depth_actual_f12_both_directions_end_depth_and_offer_reentry() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    for presentation in [
        ViewerPresentation::MainWindow,
        ViewerPresentation::Fullscreen,
    ] {
        install_pages(&mut app, &ctx);
        app.viewer_presentation = presentation;
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.video_in_window_mode = presentation == ViewerPresentation::MainWindow;
        app.native_video_in_window_active = app.settings.video_in_window_mode;
        depth(&mut app);
        app.feedback_toasts_for_test.clear();
        app.toggle_detached_viewer_mode();
        assert!(app.settings.detached_viewer_enabled);
        assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
        assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
        assert!(!app.depth_view_may_continue(0));
        assert_eq!(app.fs_exclusive_view_active(0), None);
        assert_eq!(app.feedback_toasts_for_test.len(), 1, "F12 publishes once");
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            "別ウィンドウモード ON (3D 写真を終了しました: 表示を切り替えました。D キーでもう一度使えます)"
        );
        assert_eq!(
            app.depth_entry_allowed(0),
            Ok(()),
            "linked F12 accepts reentry"
        );
        depth(&mut app);
        app.feedback_toasts_for_test.clear();
        app.toggle_detached_viewer_mode();
        assert!(!app.settings.detached_viewer_enabled);
        assert_eq!(app.viewer_presentation, presentation);
        assert!(!app.depth_view_may_continue(0));
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            "別ウィンドウモード OFF (3D 写真を終了しました: 表示を切り替えました。D キーでもう一度使えます)"
        );
    }
}

#[cfg(windows)]
#[test]
fn depth_f12_without_depth_preserves_plain_mode_notifications() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    for presentation in [
        ViewerPresentation::MainWindow,
        ViewerPresentation::Fullscreen,
    ] {
        install_pages(&mut app, &ctx);
        app.viewer_presentation = presentation;
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.video_in_window_mode = presentation == ViewerPresentation::MainWindow;
        app.native_video_in_window_active = app.settings.video_in_window_mode;
        for enabled in [true, false] {
            app.feedback_toasts_for_test.clear();
            app.toggle_detached_viewer_mode();
            let expected = if enabled {
                "別ウィンドウモード ON"
            } else {
                "別ウィンドウモード OFF"
            };
            assert_eq!(app.settings.detached_viewer_enabled, enabled);
            assert_eq!(app.feedback_toasts_for_test.len(), 1);
            assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, expected);
        }
    }
}

#[cfg(windows)]
#[test]
fn depth_media_main_hint_combines_feedback_without_changing_its_surface() {
    let mut app = setup_app_for_test();
    let base =
        "メインウィンドウ表示に切り替えました。グリッドから開き直すと別ウィンドウで再生されます";
    for reason in [
        None,
        Some("3D 写真を終了しました: メインウィンドウの画像表示で使えます".to_owned()),
    ] {
        app.feedback_toasts_for_test.clear();
        app.show_media_window_main_hint_toast_with_depth_feedback(reason.clone());
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
        assert_eq!(
            app.feedback_toasts_for_test[0].1,
            crate::feedback::FeedbackKind::Warning
        );
        let expected =
            reason.map_or_else(|| base.to_owned(), |reason| format!("{base} ({reason})"));
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, expected);
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().2, 3.5);
        assert_eq!(app.fs_feedback_toast_surface, Some(ActionSurface::Viewer));
    }
}

#[cfg(windows)]
pub(super) fn depth_key_frame(app: &mut App, ctx: &egui::Context, keys: &[(egui::Key, bool)]) {
    ctx.begin_pass(egui::RawInput {
        events: keys
            .iter()
            .map(|&(key, pressed)| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect(),
        ..Default::default()
    });
    let idx = app.fullscreen_idx.unwrap();
    let _ = app.handle_fs_key_input(ctx, idx, false);
    ctx.end_pass().drop_without_applying_deltas();
}

#[cfg(windows)]
#[test]
fn depth_actual_z_d_keys_preserve_committed_zoom_through_idle_and_blocked_input() {
    let _input_guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    let model_path = app.tmp.path().join("unused-depth-model.onnx");
    app.depth_setup
        .set_status_for_test(crate::addon::AddonStatus::Valid {
            model_id: "depth-key-fixture".to_owned(),
            bytes: 1,
            model_path,
            mmproj_path: None,
        });
    app.fs_zoom_factor = 2.75;
    depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, true)]);
    assert!(app.fs_zoom_aiming);
    depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, false)]);
    assert!(app.fs_zoom_active);
    assert!(!app.fs_zoom_aiming);

    depth_key_frame(
        &mut app,
        &ctx,
        &[(egui::Key::D, true), (egui::Key::D, false)],
    );
    assert!(app.fs_exclusive_view.is_depth());
    assert!(app.fs_zoom_active);
    assert_eq!(app.fs_zoom_factor, 2.75);
    depth_key_frame(&mut app, &ctx, &[]);
    assert!(
        app.fs_zoom_active,
        "idle Depth input must preserve committed 2D zoom"
    );
    depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, true)]);
    assert!(
        app.fs_zoom_active,
        "blocked Z must not toggle the suspended zoom"
    );
    assert!(!app.fs_zoom_aiming);
    depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, false)]);
    assert!(app.fs_zoom_active);
    assert_eq!(app.fs_zoom_factor, 2.75);
    depth_key_frame(
        &mut app,
        &ctx,
        &[(egui::Key::D, true), (egui::Key::D, false)],
    );
    assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
    assert!(app.fs_zoom_active);
    assert!(!app.fs_zoom_aiming);
    assert_eq!(app.fs_zoom_factor, 2.75);

    // Panorama keeps its released contract: entering it clears committed zoom.
    app.fullscreen_idx = Some(2);
    depth_key_frame(
        &mut app,
        &ctx,
        &[(egui::Key::V, true), (egui::Key::V, false)],
    );
    assert!(app.panorama_state().is_some());
    depth_key_frame(&mut app, &ctx, &[]);
    assert!(!app.fs_zoom_active);
    assert_eq!(app.fs_zoom_factor, 2.75);
    crate::key_input::clear_test_frame();
}

#[cfg(windows)]
#[test]
fn depth_actual_touch_page_navigation_ignores_suspended_committed_z_zoom() {
    // The immediate renderer is thread-local: drive the real child viewer without
    // opening a native window or leaving a backend callback on a test-pool thread.
    std::thread::spawn(|| {
        let _input_guard = crate::key_input::lock_test_input();
        let mut destinations = Vec::new();
        for committed_zoom in [false, true] {
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
            let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let child_events = events.clone();
            let child_passes = std::rc::Rc::new(std::cell::Cell::new(0));
            let observed = child_passes.clone();
            let viewport_rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                observed.set(observed.get() + 1);
                let input_events = std::mem::take(&mut *child_events.borrow_mut());
                ctx.run_ui(
                    egui::RawInput {
                        viewport_id: viewport.ids.this,
                        screen_rect: Some(viewport_rect),
                        time: Some(observed.get() as f64 / 60.0),
                        events: input_events,
                        viewports: [
                            (
                                egui::ViewportId::ROOT,
                                egui::ViewportInfo {
                                    focused: Some(false),
                                    ..Default::default()
                                },
                            ),
                            (
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    focused: Some(true),
                                    inner_rect: Some(viewport_rect),
                                    native_pixels_per_point: Some(1.0),
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                    |ui| (viewport.viewport_ui_cb)(ui),
                )
                .drop_without_applying_deltas();
            });
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            app.items[1] = GridItem::Image("depth-touch-next.jpg".into());
            install_still(&mut app, &ctx, 1, [2, 3]);
            app.window_visible = false; // No depth worker/model during this input test.
            app.settings.video_in_window_mode = false;
            app.settings.detached_viewer_enabled = false;
            app.settings.touch_still_chrome_learned = true;
            let model_path = app.tmp.path().join("unused-depth-model.onnx");
            app.depth_setup
                .set_status_for_test(crate::addon::AddonStatus::Valid {
                    model_id: "depth-touch-fixture".to_owned(),
                    bytes: 1,
                    model_path,
                    mmproj_path: None,
                });
            app.fs_zoom_factor = 2.75;
            if committed_zoom {
                depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, true)]);
                assert!(app.fs_zoom_aiming);
                depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, false)]);
                assert!(app.fs_zoom_active);
                assert!(!app.fs_zoom_aiming);
            }
            depth_key_frame(
                &mut app,
                &ctx,
                &[(egui::Key::D, true), (egui::Key::D, false)],
            );
            // Hide the actual Depth panel through its key handler so that the
            // page-side tap is centered vertically and clear of panel widgets.
            depth_key_frame(
                &mut app,
                &ctx,
                &[(egui::Key::I, true), (egui::Key::I, false)],
            );
            assert!(matches!(
                &app.fs_exclusive_view,
                FsExclusiveView::Depth(_) if app.settings.depth_parallax.panel_hidden
            ));
            let render_frame = |app: &mut App| {
                app.frame_counter += 1;
                ctx.run_pass(
                    egui::RawInput {
                        screen_rect: Some(viewport_rect),
                        ..Default::default()
                    },
                    |ctx| ctx.root_ui(|root_ui| app.render_fullscreen_viewport(root_ui)),
                )
                .drop_without_applying_deltas();
            };
            render_frame(&mut app);
            assert_eq!(app.fullscreen_idx, Some(0));
            for phase in [egui::TouchPhase::Start, egui::TouchPhase::End] {
                assert_eq!(
                    app.fs_zoom_owner(),
                    crate::ui_fullscreen::FsZoomOwner::Image
                );
                assert_eq!(
                    app.fs_exclusive_view_active(0),
                    Some(ExclusiveViewKind::Depth)
                );
                let pos = egui::pos2(900.0, 400.0);
                // Match egui-winit's ordered synthetic-pointer signature. Raw
                // Touch alone leaves correlation pending and cannot authorize a tap.
                events.borrow_mut().push(egui::Event::Touch {
                    device_id: egui::TouchDeviceId(88_072),
                    id: egui::TouchId(1),
                    phase,
                    pos,
                    force: None,
                });
                if phase == egui::TouchPhase::Start {
                    events.borrow_mut().push(egui::Event::PointerMoved(pos));
                }
                events.borrow_mut().push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: phase == egui::TouchPhase::Start,
                    modifiers: egui::Modifiers::NONE,
                });
                if phase == egui::TouchPhase::End {
                    events.borrow_mut().push(egui::Event::PointerGone);
                }
                render_frame(&mut app);
                assert!(
                    events.borrow().is_empty(),
                    "child viewport must receive the touch batch"
                );
                assert_eq!(app.fs_zoom_active, committed_zoom);
                assert_eq!(app.fs_zoom_factor, 2.75);
            }
            assert!(
                child_passes.get() >= 3,
                "the actual child viewer UI must run"
            );
            assert_eq!(
                app.fullscreen_idx,
                Some(1),
                "raw touch must reach PageSide navigation with committed_zoom={committed_zoom}"
            );
            assert!(app.fs_exclusive_view.is_depth());
            assert_eq!(
                app.fs_zoom_owner(),
                crate::ui_fullscreen::FsZoomOwner::Image
            );
            destinations.push(app.items[app.fullscreen_idx.unwrap()].clone());
            depth_key_frame(
                &mut app,
                &ctx,
                &[(egui::Key::D, true), (egui::Key::D, false)],
            );
            assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
            assert_eq!(app.fs_zoom_active, committed_zoom);
            assert!(!app.fs_zoom_aiming);
            assert_eq!(app.fs_zoom_factor, 2.75);
            assert_eq!(
                app.fs_zoom_owner(),
                if committed_zoom {
                    crate::ui_fullscreen::FsZoomOwner::ZoomMode
                } else {
                    crate::ui_fullscreen::FsZoomOwner::Image
                }
            );
            crate::key_input::clear_test_frame();
        }
        assert_eq!(
            destinations[0],
            GridItem::Image("depth-touch-next.jpg".into())
        );
        assert_eq!(destinations[1], destinations[0]);
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn depth_actual_viewer_pass_retires_video_spread_continuous_and_late_animation() {
    // egui's immediate renderer is thread-local. Keep this test's backend callback
    // on its own thread and execute real viewer UI passes without creating a window.
    std::thread::spawn(|| {
        let _input_guard = crate::key_input::lock_test_input();
        for case in ["video", "spread", "continuous", "late_animation"] {
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
            let child_passes = std::rc::Rc::new(std::cell::Cell::new(0));
            let observed = child_passes.clone();
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                observed.set(observed.get() + 1);
                ctx.run_ui(
                    egui::RawInput {
                        viewport_id: viewport.ids.this,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(820.0, 600.0),
                        )),
                        viewports: [
                            (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                            (
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    focused: Some(true),
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                    |ui| (viewport.viewport_ui_cb)(ui),
                )
                .drop_without_applying_deltas();
            });
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            // Do not initialize a worker/model while testing presentation routing.
            app.window_visible = false;
            app.settings.video_in_window_mode = false;
            app.settings.detached_viewer_enabled = false;
            app.native_video_in_window_active = false;
            depth(&mut app);
            match case {
                "video" => app.fullscreen_idx = Some(1),
                "spread" => {
                    app.items[1] = GridItem::Image("depth-spread-second.jpg".into());
                    install_still(&mut app, &ctx, 1, [2, 3]);
                    app.spread_mode = crate::settings::SpreadMode::Ltr;
                    assert!(matches!(
                        app.resolve_visible_spread_pair(0),
                        crate::ui_fullscreen::SpreadPair::Double { .. }
                    ));
                }
                "continuous" => app.reading_flow = crate::settings::ReadingFlow::Vertical,
                _ => {
                    let Some(FsCacheEntry::Static { animation, .. }) = app.fs_cache.get_mut(&0)
                    else {
                        panic!("still fixture");
                    };
                    *animation = crate::fs_animation::StaticAnimationState::FirstFrameOnly(
                        crate::canonical_image_loader::CanonicalAnimatedFormat::Gif,
                    );
                }
            }
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(820.0, 600.0),
                )),
                ..Default::default()
            };
            ctx.run_pass(input(), |ctx| {
                ctx.root_ui(|root_ui| app.render_fullscreen_viewport(root_ui));
            })
            .drop_without_applying_deltas();
            assert!(
                matches!(app.fs_exclusive_view, FsExclusiveView::None),
                "{case}"
            );

            app.fullscreen_idx = Some(3);
            app.spread_mode = crate::settings::SpreadMode::Single;
            app.reading_flow = crate::settings::ReadingFlow::Paged;
            ctx.run_pass(input(), |ctx| {
                ctx.root_ui(|root_ui| app.render_fullscreen_viewport(root_ui));
            })
            .drop_without_applying_deltas();
            assert!(
                child_passes.get() > 0,
                "{case}: the actual child viewer UI must run"
            );
            assert!(
                matches!(app.fs_exclusive_view, FsExclusiveView::None),
                "{case}: still return"
            );
            assert_eq!(app.fs_exclusive_view_active(3), None, "{case}");
        }
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

#[test]
fn depth_i_and_tab_toggle_only_the_depth_panel_through_the_shared_key_handler() {
    let _input_guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    depth(&mut app);
    app.settings.depth_parallax.panel_collapsed = true;
    let side_panel_mode = app.settings.fullscreen_side_panel_mode;
    for (key, visible) in [(egui::Key::I, false), (egui::Key::Tab, true)] {
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
        let _ = app.handle_fs_key_input(&ctx, 0, false);
        ctx.end_pass().drop_without_applying_deltas();
        assert!(
            app.fs_exclusive_view.is_depth(),
            "metadata key must keep the depth owner"
        );
        assert_eq!(
            !app.settings.depth_parallax.panel_hidden, visible,
            "{key:?}"
        );
        assert!(app.settings.depth_parallax.panel_collapsed);
        assert_eq!(app.settings.fullscreen_side_panel_mode, side_panel_mode);
        assert!(!app.show_metadata_panel);
    }
    crate::key_input::clear_test_frame();
}

#[test]
fn depth_panel_toggle_clears_stale_bounds_on_hide_and_show_and_ignores_non_depth() {
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    let before = crate::settings::save_generation();
    app.toggle_depth_panel(&ctx);
    assert!(!app.settings.depth_parallax.panel_hidden);
    assert_eq!(crate::settings::save_generation(), before);
    depth(&mut app);
    for hidden in [true, false] {
        ctx.data_mut(|data| data.insert_temp(app.depth_panel_rect_id(), egui::Rect::EVERYTHING));
        app.toggle_depth_panel(&ctx);
        assert_eq!(app.settings.depth_parallax.panel_hidden, hidden);
        assert!(app.visible_depth_panel_rect(&ctx).is_none());
        assert!(
            ctx.data(|data| data.get_temp::<egui::Rect>(app.depth_panel_rect_id()))
                .is_none()
        );
    }
    assert_eq!(crate::settings::save_generation(), before + 2);
}

#[cfg(windows)]
#[test]
fn depth_panel_preferences_survive_d_exit_and_reentry_without_startup_toast() {
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    let model_path = app.tmp.path().join("unused-depth.onnx");
    app.depth_setup
        .set_status_for_test(crate::addon::AddonStatus::Valid {
            model_id: "collapsed-fixture".into(),
            bytes: 1,
            model_path,
            mmproj_path: None,
        });
    for hidden in [true, false] {
        for collapsed in [true, false] {
            app.settings.depth_parallax.panel_hidden = hidden;
            app.settings.depth_parallax.panel_collapsed = collapsed;
            app.feedback_toasts_for_test.clear();
            let before = crate::settings::save_generation();
            for active in [true, false, true, false] {
                depth_key_frame(
                    &mut app,
                    &ctx,
                    &[(egui::Key::D, true), (egui::Key::D, false)],
                );
                assert_eq!(app.fs_exclusive_view.is_depth(), active);
                assert_eq!(app.settings.depth_parallax.panel_hidden, hidden);
                assert_eq!(app.settings.depth_parallax.panel_collapsed, collapsed);
                let output = ctx.run_ui(egui::RawInput::default(), |_| {
                    let panel = app.draw_depth_panel(&ctx, 0);
                    assert_eq!(panel.is_some(), active && !hidden);
                });
                output.drop_without_applying_deltas();
            }
            assert!(app.feedback_toasts_for_test.is_empty());
            assert_eq!(crate::settings::save_generation(), before);
        }
    }
    crate::key_input::clear_test_frame();
}

#[cfg(windows)]
#[test]
fn depth_panel_footer_uses_live_keymap_through_app_draw() {
    fn collect_text(shape: &egui::Shape, texts: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text(shape, texts);
                }
            }
            _ => {}
        }
    }

    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    depth(&mut app);
    // Keep the same App and panel alive while changing the keymap: the footer
    // must be regenerated on drawing, rather than cached when Depth opens.
    for (ini, expected) in [
        ("", Some("I / Tab: パネルを隠す・出す")),
        (
            "[FsCommon]\nFsToggleMetadata = F13\n",
            Some("F13: パネルを隠す・出す"),
        ),
        (
            "[FsCommon]\nFsToggleMetadata = F13\nFsToggleMetadata.2 = F14\n",
            Some("F13 / F14: パネルを隠す・出す"),
        ),
        (
            "[FsCommon]\nFsToggleMetadata = Ctrl+Shift+Alt+F13\nFsToggleMetadata.2 = F14\nFsToggleMetadata.3 = F15\n",
            Some("Ctrl+Shift+Alt+F13 / F14 / F15: パネルを隠す・出す"),
        ),
        ("[FsCommon]\nFsToggleMetadata = none\n", None),
    ] {
        app.keymap = crate::keymap::Keymap::from_ini_str(ini);
        assert!(app.keymap.warnings().is_empty(), "{ini}");
        let mut texts = Vec::new();
        // Area uses the first pass to measure its initial size.
        for _ in 0..3 {
            let output = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1093.0, 614.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    assert!(
                        !app.draw_depth_panel(ctx, 0)
                            .is_some_and(|panel| panel.export_requested)
                    );
                },
            );
            texts.clear();
            for shape in &output.shapes {
                collect_text(&shape.shape, &mut texts);
            }
            output.drop_without_applying_deltas();
        }
        let hints: Vec<_> = texts
            .iter()
            .filter(|text| text.ends_with(": パネルを隠す・出す"))
            .map(String::as_str)
            .collect();
        assert_eq!(hints, expected.into_iter().collect::<Vec<_>>(), "{ini}");
        assert_eq!(
            texts
                .iter()
                .filter(|text| text.as_str() == "左 Ctrl+クリック: その場所の深さで止める")
                .count(),
            1,
            "the mouse guidance must remain visible even when the key is unbound: {ini}"
        );
    }
}

#[cfg(windows)]
#[test]
fn depth_panel_hide_toast_uses_all_chords_and_bar_hint_once_and_show_is_silent_through_key_and_ring()
 {
    use crate::ring_shortcut::{RingActionId, RingShortcutContext};
    let _input_guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    depth(&mut app);
    app.settings.depth_parallax.panel_collapsed = true;
    let side_panel_mode = app.settings.fullscreen_side_panel_mode;
    for (ini, keys, hint) in [
        ("", vec![egui::Key::I, egui::Key::Tab], "I / Tab"),
        (
            "[FsCommon]\nFsToggleMetadata = F13\n",
            vec![egui::Key::F13],
            "F13",
        ),
        (
            "[FsCommon]\nFsToggleMetadata = F13\nFsToggleMetadata.2 = F14\n",
            vec![egui::Key::F13, egui::Key::F14],
            "F13 / F14",
        ),
        (
            "[FsCommon]\nFsToggleMetadata = Ctrl+Shift+Alt+F13\nFsToggleMetadata.2 = F14\nFsToggleMetadata.3 = F15\n",
            vec![egui::Key::F14, egui::Key::F15],
            "Ctrl+Shift+Alt+F13 / F14 / F15",
        ),
        ("[FsCommon]\nFsToggleMetadata = none\n", vec![], ""),
    ] {
        app.keymap = crate::keymap::Keymap::from_ini_str(ini);
        assert!(app.keymap.warnings().is_empty(), "{ini}");
        let message = if hint.is_empty() {
            "3D 写真のパネルを隠しました。上部バーのボタンでもう一度表示します".to_owned()
        } else {
            format!("3D 写真のパネルを隠しました。{hint} か上部バーのボタンでもう一度表示します")
        };
        if hint.is_empty() {
            app.feedback_toasts_for_test.clear();
            for key in [egui::Key::I, egui::Key::Tab, egui::Key::F13, egui::Key::F14] {
                depth_key_frame(&mut app, &ctx, &[(key, true)]);
                depth_key_frame(&mut app, &ctx, &[(key, false)]);
                assert!(matches!(&app.fs_exclusive_view, FsExclusiveView::Depth(_)
                    if !app.settings.depth_parallax.panel_hidden));
                assert!(app.feedback_toasts_for_test.is_empty());
            }
        }
        // Every bound chord and the ring reach the shared owner. With no bound
        // chord the ring must still hide/show, without inventing a keyboard hint.
        for key in keys.into_iter().map(Some).chain(std::iter::once(None)) {
            app.feedback_toasts_for_test.clear();
            for cycle in 1..=2 {
                for visible in [false, true] {
                    if let Some(key) = key {
                        depth_key_frame(&mut app, &ctx, &[(key, true)]);
                        depth_key_frame(&mut app, &ctx, &[(key, false)]);
                    } else {
                        app.apply_ring_action(
                            &ctx,
                            RingShortcutContext::ImageFullscreen,
                            RingActionId::ImageToggleMetadata,
                            "depth_panel_hint_test",
                        )
                        .navigation;
                    }
                    assert!(
                        app.fs_exclusive_view.is_depth(),
                        "panel toggle must preserve the Depth owner"
                    );
                    assert_eq!(
                        !app.settings.depth_parallax.panel_hidden, visible,
                        "{ini}, {key:?}"
                    );
                    assert!(app.settings.depth_parallax.panel_collapsed);
                    assert_eq!(
                        app.feedback_toasts_for_test.len(),
                        cycle,
                        "exactly one notification per hide, none on show: {ini}, {key:?}"
                    );
                    assert!(
                        app.feedback_toasts_for_test
                            .iter()
                            .all(|(text, _)| text == &message),
                        "{ini}, {key:?}: {:?}",
                        app.feedback_toasts_for_test
                    );
                    assert_eq!(app.settings.fullscreen_side_panel_mode, side_panel_mode);
                    assert!(!app.show_metadata_panel);
                }
            }
        }
    }
    crate::key_input::clear_test_frame();
}

#[cfg(windows)]
#[test]
fn depth_exclusive_owner_survives_sibling_open_close_without_cross_context_reset() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    let main = app.edit_request_owner_context();
    depth(&mut app);
    let sibling = app.build_window_context_for_test(70_311, |sibling| {
        sibling.items = vec![GridItem::Image("sibling.jpg".into())];
        sibling.fullscreen_idx = Some(0);
        sibling.set_fs_exclusive_view(
            FsExclusiveView::Panorama(crate::panorama::PanoramaState::new(
                0.4,
                0.1,
                crate::panorama::PanoProjection::Stereographic,
            )),
            "depth_test_sibling_panorama",
        );
    });
    app.with_viewer_context(sibling, |sibling| {
        assert_ne!(sibling.edit_request_owner_context(), main);
        assert!(sibling.panorama_state().is_some());
        assert!(!sibling.fs_exclusive_view.is_depth());
        sibling.set_fs_exclusive_view(FsExclusiveView::None, "depth_test_sibling_off");
    })
    .unwrap();
    assert_eq!(app.edit_request_owner_context(), main);
    assert!(app.fs_exclusive_view.is_depth());
    app.with_viewer_context(sibling, |sibling| {
        assert!(matches!(sibling.fs_exclusive_view, FsExclusiveView::None));
    })
    .unwrap();
    assert!(app.depth_view_may_continue(0));
}

#[test]
fn depth_toggle_off_uses_effective_key_and_keeps_unassigned_d_inactive() {
    let _input_guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    app.keymap = crate::keymap::Keymap::from_ini_str("[FsImage]\nFsDepthParallax = F13\n");
    for (key, stays_on) in [(egui::Key::D, true), (egui::Key::F13, false)] {
        depth(&mut app);
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
        let _ = app.handle_fs_key_input(&ctx, 0, false);
        ctx.end_pass().drop_without_applying_deltas();
        assert_eq!(app.fs_exclusive_view.is_depth(), stays_on, "{key:?}");
    }
    crate::key_input::clear_test_frame();
}

#[test]
fn depth_native_color_readback_and_lru_are_registered_then_retired_from_vram_accounting() {
    let mut app = setup_app_for_test();
    let render = renderer();
    let source = render.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth-accounting-source"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut state = DepthViewState::new(app.edit_request_owner_context());
    state.attach_renderer(&render);
    state
        .select_source(
            &render.device,
            &render.queue,
            &source,
            crate::depth_estimation::DepthSourceKey {
                texture_id: egui::TextureId::Managed(88001),
            },
        )
        .unwrap();
    let bytes = state.resident_bytes();
    assert!(bytes > 4 * 4 * 4);
    app.set_fs_exclusive_view(FsExclusiveView::Depth(Box::new(state)), "depth_accounting");
    let recorded = app.vram_accounting_snapshot().subsystems_json()["depth_parallax"]["bytes"]
        .as_u64()
        .unwrap();
    assert_eq!(recorded, bytes.div_ceil(4) * 4);
    app.set_fs_exclusive_view(FsExclusiveView::None, "depth_accounting_off");
    assert_eq!(
        app.vram_accounting_snapshot().subsystems_json()["depth_parallax"]["bytes"],
        0
    );
}

#[test]
fn depth_ring_dispatch_preserves_transforms_and_conflicting_modes() {
    use crate::ring_shortcut::{RingActionId, RingShortcutContext};
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    depth(&mut app);
    app.fs_zoom = 2.5;
    app.fs_pan = egui::vec2(11.0, 13.0);
    let modes_before = (
        app.slideshow_playing,
        app.fs_pixel_grid_enabled,
        app.fs_zoom_mode_engaged(),
    );
    for action in [
        RingActionId::ImageZoomMode,
        RingActionId::ImagePixelGrid,
        RingActionId::ImageComparePin,
        RingActionId::ImageFitModeCycle,
    ] {
        app.apply_ring_action(
            &ctx,
            RingShortcutContext::ImageFullscreen,
            action,
            "depth_ring_test",
        )
        .navigation;
        assert_eq!(
            (
                app.slideshow_playing,
                app.fs_pixel_grid_enabled,
                app.fs_zoom_mode_engaged()
            ),
            modes_before
        );
        assert_eq!(app.compare_view_mode, CompareViewMode::Off);
        assert_eq!((app.fs_zoom, app.fs_pan), (2.5, egui::vec2(11.0, 13.0)));
        assert!(app.fs_exclusive_view.is_depth());
    }
    // Slideshow is now compatible with Depth; the other conflicting modes
    // above retain their existing suppression and every transform is preserved.
    for playing in [true, false] {
        app.apply_ring_action(
            &ctx,
            RingShortcutContext::ImageFullscreen,
            RingActionId::ImageSlideshow,
            "depth_ring_test",
        )
        .navigation;
        assert_eq!(app.slideshow_playing, playing);
        assert_eq!(app.fs_pixel_grid_enabled, modes_before.1);
        assert_eq!(app.fs_zoom_mode_engaged(), modes_before.2);
        assert_eq!((app.fs_zoom, app.fs_pan), (2.5, egui::vec2(11.0, 13.0)));
        assert!(app.fs_exclusive_view.is_depth());
    }
    let side_mode = app.settings.fullscreen_side_panel_mode;
    app.apply_ring_action(
        &ctx,
        RingShortcutContext::ImageFullscreen,
        RingActionId::ImageToggleMetadata,
        "depth_ring_panel",
    )
    .navigation;
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::Depth(_) if app.settings.depth_parallax.panel_hidden)
    );
    assert_eq!(app.settings.fullscreen_side_panel_mode, side_mode);
}

#[cfg(windows)]
#[test]
fn depth_background_cycle_key_and_ring_preserve_owner_and_alpha_rules() {
    use crate::ring_shortcut::{RingActionId, RingShortcutContext};
    let _input_guard = crate::key_input::lock_test_input();
    for ring in [false, true] {
        for ai in [false, true] {
            let ctx = egui::Context::default();
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            depth(&mut app);
            app.ai_upscale_enabled = ai;
            let started = match &app.fs_exclusive_view {
                FsExclusiveView::Depth(state) => state.started_at,
                _ => unreachable!(),
            };
            let cycle = |app: &mut App| {
                if ring {
                    app.apply_ring_action(
                        &ctx,
                        RingShortcutContext::ImageFullscreen,
                        RingActionId::ImageBackgroundCycle,
                        "depth_background_test",
                    )
                    .navigation;
                } else {
                    let modifiers = egui::Modifiers::SHIFT;
                    ctx.begin_pass(egui::RawInput {
                        events: vec![egui::Event::Key {
                            key: egui::Key::B,
                            physical_key: Some(egui::Key::B),
                            pressed: true,
                            repeat: false,
                            modifiers,
                        }],
                        ..Default::default()
                    });
                    let _ = app.handle_fs_key_input(&ctx, 0, false);
                    ctx.end_pass().drop_without_applying_deltas();
                }
            };
            // Opaque source: both entry points keep the existing guidance.
            cycle(&mut app);
            assert_eq!(app.fs_transparent_bg_mode, 0);
            assert_eq!(
                app.fs_feedback_toast.as_ref().unwrap().0,
                "透過画像ではないため背景は切り替えできません"
            );
            let Some(FsCacheEntry::Static { pixels, .. }) = app.fs_cache.get_mut(&0) else {
                unreachable!()
            };
            *pixels = Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::TRANSPARENT));
            let modulo = if ai { 2 } else { 3 };
            for step in 1..=6 {
                cycle(&mut app);
                assert_eq!(
                    app.fs_transparent_bg_mode,
                    step % modulo,
                    "ring={ring}, ai={ai}"
                );
                let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else {
                    panic!("background cycling must not end Depth")
                };
                assert_eq!(state.started_at, started);
                assert!(app.depth_view_may_continue(0));
            }
        }
    }
    crate::key_input::clear_test_frame();
}

#[cfg(windows)]
#[test]
fn depth_background_change_preserves_panorama_key_suppression_and_existing_ring_behavior() {
    use crate::ring_shortcut::{RingActionId, RingShortcutContext};
    let _input_guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    app.fullscreen_idx = Some(2);
    let Some(FsCacheEntry::Static { pixels, .. }) = app.fs_cache.get_mut(&2) else {
        unreachable!()
    };
    *pixels = Arc::new(egui::ColorImage::filled([2, 1], egui::Color32::TRANSPARENT));
    app.set_fs_exclusive_view(
        FsExclusiveView::Panorama(crate::panorama::PanoramaState::new(
            0.0,
            0.0,
            crate::panorama::PanoProjection::Perspective,
        )),
        "background_panorama_test",
    );
    assert!(app.is_panorama_mode_active(2));
    let modifiers = egui::Modifiers::SHIFT;
    ctx.begin_pass(egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::B,
            physical_key: Some(egui::Key::B),
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..Default::default()
    });
    let _ = app.handle_fs_key_input(&ctx, 2, false);
    ctx.end_pass().drop_without_applying_deltas();
    assert_eq!(app.fs_transparent_bg_mode, 0);
    // Baseline 58816f030 never blocked Panorama's direct ring dispatch.
    app.apply_ring_action(
        &ctx,
        RingShortcutContext::ImageFullscreen,
        RingActionId::ImageBackgroundCycle,
        "background_panorama_test",
    )
    .navigation;
    assert_eq!(app.fs_transparent_bg_mode, 1);
    assert!(app.is_panorama_mode_active(2));
    crate::key_input::clear_test_frame();
}

#[test]
fn depth_new_managed_texture_owns_the_wake_for_backend_registration_without_pointer_input() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    app.window_visible = true;
    depth(&mut app);
    let render = app.wgpu_render_state.clone().unwrap();
    let mut idle_delay = std::time::Duration::ZERO;
    for _ in 0..8 {
        let output = ctx.run_pass(Default::default(), |_| {});
        idle_delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        output.drop_without_applying_deltas();
    }
    assert_ne!(
        idle_delay,
        std::time::Duration::ZERO,
        "fixture must have settled before publication"
    );
    let texture = ctx.load_texture(
        "depth-new-managed",
        egui::ColorImage::filled([2, 3], egui::Color32::WHITE),
        Default::default(),
    );
    assert!(render.renderer.read().texture(&texture.id()).is_none());
    let output = ctx.run_pass(Default::default(), |ctx| {
        app.advance_depth_source(
            ctx,
            crate::depth_parallax::DepthSourceMaterial::Ready {
                texture: texture.clone(),
            },
        );
    });
    assert_eq!(
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
        std::time::Duration::ZERO
    );
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::Depth(state) if state.wait_reason == crate::depth_parallax::DepthSourceWait::TexturePending)
    );
    for (id, deltas) in &output.textures_delta.set {
        for delta in deltas {
            render
                .renderer
                .write()
                .update_texture(&render.device, &render.queue, *id, delta);
        }
    }
    output.drop_without_applying_deltas();
    let backing = render
        .renderer
        .read()
        .texture(&texture.id())
        .unwrap()
        .texture
        .clone()
        .unwrap();
    let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
        unreachable!()
    };
    state
        .select_source(
            &render.device,
            &render.queue,
            &backing,
            crate::depth_estimation::DepthSourceKey {
                texture_id: texture.id(),
            },
        )
        .unwrap();
    assert!(matches!(
        state.source,
        crate::depth_parallax::DepthSourcePhase::ReadingBack { .. }
    ));
}

/// Run the real child-viewer UI without installing a native viewport backend.
/// Its managed source stays unregistered until a test explicitly registers it,
/// so source preparation cannot start a readback or a real depth worker.
#[cfg(windows)]
struct DepthWaitViewerFixture {
    ctx: egui::Context,
    minimized: std::rc::Rc<std::cell::Cell<bool>>,
    shapes: std::rc::Rc<std::cell::RefCell<Vec<egui::epaint::ClippedShape>>>,
    passes: std::rc::Rc<std::cell::Cell<usize>>,
}

#[cfg(windows)]
impl DepthWaitViewerFixture {
    fn new(app: &mut App) -> Self {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        let minimized = std::rc::Rc::new(std::cell::Cell::new(false));
        let shapes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let passes = std::rc::Rc::new(std::cell::Cell::new(0));
        let observed_minimized = minimized.clone();
        let observed_shapes = shapes.clone();
        let observed_passes = passes.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            observed_passes.set(observed_passes.get() + 1);
            let output = ctx.run_ui(
                egui::RawInput {
                    viewport_id: viewport.ids.this,
                    screen_rect: Some(Self::rect()),
                    viewports: [
                        (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                        (
                            viewport.ids.this,
                            egui::ViewportInfo {
                                parent: Some(egui::ViewportId::ROOT),
                                focused: Some(true),
                                minimized: Some(observed_minimized.get()),
                                ..Default::default()
                            },
                        ),
                    ]
                    .into_iter()
                    .collect(),
                    ..Default::default()
                },
                |ui| (viewport.viewport_ui_cb)(ui),
            );
            observed_shapes.borrow_mut().extend(output.shapes.clone());
            output.drop_without_applying_deltas();
        });
        install_pages(app, &ctx);
        crate::app::source_texture_test_support::seed(app, &ctx, 0);
        isolate_depth_renderer(app);
        app.window_visible = true;
        app.settings.video_in_window_mode = false;
        app.settings.detached_viewer_enabled = false;
        app.native_video_in_window_active = false;
        app.ai_runtime_init =
            crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("no runtime in UI fixture");
        depth(app);
        Self {
            ctx,
            minimized,
            shapes,
            passes,
        }
    }

    fn rect() -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0))
    }

    fn frame(&self, app: &mut App) {
        self.shapes.borrow_mut().clear();
        let previous_passes = self.passes.get();
        app.frame_counter += 1;
        self.ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(Self::rect()),
                    ..Default::default()
                },
                |ctx| ctx.root_ui(|ui| app.render_fullscreen_viewport(ui)),
            )
            .drop_without_applying_deltas();
        assert!(
            self.passes.get() > previous_passes,
            "the actual child-viewer pass must run"
        );
    }

    fn text_rects(&self, expected: &str) -> Vec<egui::Rect> {
        fn collect(shape: &egui::Shape, expected: &str, result: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == expected => {
                    result.push(egui::Rect::from_min_size(text.pos, text.galley.size()));
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, expected, result);
                    }
                }
                _ => {}
            }
        }
        let mut result = Vec::new();
        for shape in self.shapes.borrow().iter() {
            collect(&shape.shape, expected, &mut result);
        }
        result
    }

    fn assert_wait_box(&self, caption: &str) -> egui::Rect {
        fn collect(shape: &egui::Shape, target: egui::Rect, result: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Rect(rect) if rect.rect.contains_rect(target) => {
                    result.push(rect.rect);
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, target, result);
                    }
                }
                _ => {}
            }
        }
        let caption_rects = self.text_rects(caption);
        let caption_rect = *caption_rects.first().expect("wait cancellation caption");
        let mut boxes = Vec::new();
        for shape in self.shapes.borrow().iter() {
            collect(&shape.shape, caption_rect, &mut boxes);
        }
        boxes
            .into_iter()
            .find(|rect| {
                Self::rect().contains_rect(*rect)
                    && rect.width() < Self::rect().width() * 0.75
                    && rect.height() < Self::rect().height() * 0.5
            })
            .expect("the actual painter must emit a bounded box around the wait caption")
    }

    fn source_key_and_register_backing(
        &self,
        app: &mut App,
    ) -> crate::depth_estimation::DepthSourceKey {
        let source = app
            .ensure_final_composite_material(&self.ctx, 0)
            .expect("canonical final source");
        let tex = source.source_texture();
        let Some(FsCacheEntry::Static { pixels, .. }) = app.fs_cache.get(&0) else {
            panic!("still fixture");
        };
        let render = app.wgpu_render_state.as_ref().unwrap();
        render.renderer.write().update_texture(
            &render.device,
            &render.queue,
            tex.id(),
            &egui::epaint::ImageDelta::full((**pixels).clone(), Default::default()),
        );
        crate::depth_estimation::DepthSourceKey {
            texture_id: tex.id(),
        }
    }
}

#[cfg(windows)]
fn set_depth_wait_age(app: &mut App, age: std::time::Duration) {
    let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
        panic!("depth fixture");
    };
    state.wait_started_at = std::time::Instant::now() - age;
}

#[cfg(windows)]
#[test]
fn depth_background_cycle_actual_viewer_updates_underlay_and_retires_replaced_material() {
    use crate::ring_shortcut::{RingActionId, RingShortcutContext};
    std::thread::spawn(|| {
        let _input_guard = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        let viewer = DepthWaitViewerFixture::new(&mut app);
        let Some(FsCacheEntry::Static { pixels, .. }) = app.fs_cache.get_mut(&0) else {
            unreachable!()
        };
        *pixels = Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::TRANSPARENT));
        let key = viewer.source_key_and_register_backing(&mut app);
        let render = app.wgpu_render_state.clone().unwrap();
        let backing = render.renderer.read().texture(&key.texture_id).unwrap().texture.clone().unwrap();
        let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
            unreachable!()
        };
        let map = crate::depth_estimation::DepthMap {
            key, width: 2, height: 3,
            values: vec![half::f16::from_f32(0.5); 6], median: 0.5,
        };
        state.lru.insert(key, Arc::new(crate::depth_parallax_wgpu::DepthTexture::upload(
            &render.device, &render.queue, map,
        ).unwrap()));
        state.select_source(&render.device, &render.queue, &backing, key).unwrap();
        let resource_id = state.ready().unwrap().resource_id;
        let cycle = |app: &mut App| {
            app.apply_ring_action(&viewer.ctx, RingShortcutContext::ImageFullscreen,
                RingActionId::ImageBackgroundCycle, "depth_background_actual_viewer").navigation;
        };
        for mode in [0, 1, 2, 0] {
            assert_eq!(app.fs_transparent_bg_mode, mode);
            viewer.frame(&mut app);
            let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else {
                panic!("background cycling ended Depth")
            };
            assert_eq!(state.ready().unwrap().resource_id, resource_id);
            let quad = app.fullscreen_page_layout.single_page().unwrap().transform.paint_quad();
            let shapes = viewer.shapes.borrow();
            assert!(shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Callback(_))),
                "the actual viewer must submit the depth callback");
            if mode == 2 {
                let checker = app.fs_checker_texture.as_ref().unwrap().id();
                assert!(shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh)
                    if mesh.texture_id == checker && mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>() == quad.positions)));
            } else {
                let color = if mode == 1 { egui::Color32::WHITE } else { egui::Color32::BLACK };
                assert!(shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Path(path)
                    if path.fill == color && path.points == quad.positions)));
            }
            drop(shapes);
            cycle(&mut app);
        }
        // Supply a real final-AI output shape without running an inference model.
        // Merely setting the legacy flag leaves the no-effect source shared.
        app.ai_upscale_enabled = true;
        app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
        let params = crate::adjustment::AdjustParams {
            upscale_model: Some("realesr_general_v3".into()),
            ..Default::default()
        };
        app.adjustment_page_params.insert(0, params.clone());
        app.clear_adjustment_caches(0);
        let ai_key = app.final_ai_key_for_pixels(app.current_edit_result_key(0), [2, 3], &params).unwrap();
        assert_eq!(ai_key.bg, 1);
        let ai_pixels = Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE));
        app.final_ai_cache.insert(ai_key, FinalAiEntry {
    sana_input: None,
    info: Default::default(),
            diagnostic_metadata: None, canonical_dims: None, source_size: [2, 3],
            pixels: ai_pixels.clone(), used_upscale: true,
        });
        let baked = app.ensure_final_composite_material(&viewer.ctx, 0).unwrap();
        let baked_key = crate::depth_estimation::DepthSourceKey { texture_id: baked.source_texture().id() };
        assert_ne!(baked_key, key);
        render.renderer.write().update_texture(&render.device, &render.queue, baked_key.texture_id,
            &egui::epaint::ImageDelta::full((*ai_pixels).clone(), Default::default()));
        let baked_backing = render.renderer.read().texture(&baked_key.texture_id).unwrap().texture.clone().unwrap();
        let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else { unreachable!() };
        state.lru.insert(baked_key, Arc::new(crate::depth_parallax_wgpu::DepthTexture::upload(
            &render.device, &render.queue, crate::depth_estimation::DepthMap {
                key: baked_key, width: 4, height: 6, values: vec![half::f16::from_f32(0.5); 24], median: 0.5,
            },
        ).unwrap()));
        state.select_source(&render.device, &render.queue, &baked_backing, baked_key).unwrap();
        let baked_resource_id = state.ready().unwrap().resource_id;
        viewer.frame(&mut app);
        assert!(matches!(&app.fs_exclusive_view, FsExclusiveView::Depth(state)
            if state.ready().unwrap().key == baked_key));
        assert!(!app.final_composite_cache.is_empty());
        cycle(&mut app);
        assert!(app.final_composite_cache.is_empty());
        assert!(app.final_ai_cache.is_empty());
        viewer.frame(&mut app);
        assert!(app.fs_exclusive_view.is_depth());
        let replacement = app.ensure_final_composite_material(&viewer.ctx, 0).unwrap();
        assert_ne!(replacement.source_texture().id(), baked_key.texture_id);
        let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else { unreachable!() };
        if let Some(ready) = state.ready() {
            // A failed lazy runtime may select a stable no-AI fallback from the LRU.
            assert_eq!(ready.key.texture_id, replacement.source_texture().id());
            assert_ne!(ready.resource_id, baked_resource_id);
        } else {
            assert!(!viewer.shapes.borrow().iter().any(|shape| matches!(&shape.shape, egui::Shape::Callback(_))),
                "a replaced source must not paint the old depth resource");
        }
        let renderer = render.renderer.read();
        let slot = renderer.callback_resources.get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>();
        assert_ne!(slot.map(|slot| slot.0.resource_id), Some(baked_resource_id));
        crate::key_input::clear_test_frame();
    }).join().unwrap();
}

#[cfg(windows)]
#[test]
fn depth_wait_actual_viewer_box_obeys_delay_and_panel_visibility() {
    std::thread::spawn(|| {
        let _input_guard = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        let viewer = DepthWaitViewerFixture::new(&mut app);
        for panel_visible in [true, false] {
            app.settings.depth_parallax.panel_hidden = !panel_visible;
            let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
                panic!("depth fixture");
            };
            // A future fixture clock keeps slow CI/GPU setup from crossing the gate.
            state.wait_started_at = std::time::Instant::now() + std::time::Duration::from_secs(60);
            viewer.frame(&mut app);
            assert!(viewer.text_rects("D で取り消し").is_empty());
            set_depth_wait_age(&mut app, std::time::Duration::from_millis(151));
            viewer.frame(&mut app);
            let rect = viewer.assert_wait_box("D で取り消し");
            assert!(
                rect.top() >= 160.0
                    && rect.bottom() <= DepthWaitViewerFixture::rect().bottom() - 48.0
            );
            if panel_visible {
                let panel = viewer
                    .ctx
                    .data(|data| data.get_temp::<egui::Rect>(app.depth_panel_rect_id()))
                    .unwrap();
                assert!(
                    !rect.intersects(panel),
                    "wait box must avoid the current visible panel"
                );
            }
            assert!(app.fs_exclusive_view.is_depth());
        }
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn depth_wait_actual_viewer_caption_uses_effective_binding_and_hides_while_not_visible() {
    std::thread::spawn(|| {
        let _input_guard = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        let viewer = DepthWaitViewerFixture::new(&mut app);
        assert!(app.fs_exclusive_view.is_depth());
        app.settings.depth_parallax.panel_hidden = true;
        set_depth_wait_age(&mut app, std::time::Duration::from_secs(1));
        app.keymap = crate::keymap::Keymap::from_ini_str("[FsImage]\nFsDepthParallax = F13\n");
        viewer.frame(&mut app);
        viewer.assert_wait_box("F13 で取り消し");
        assert!(viewer.text_rects("D で取り消し").is_empty());
        let status = app.depth_wait_status().unwrap().overlay_text();
        assert!(!viewer.text_rects(status).is_empty());

        app.keymap = crate::keymap::Keymap::from_ini_str("[FsImage]\nFsDepthParallax = none\n");
        viewer.frame(&mut app);
        assert!(!viewer.text_rects(status).is_empty());
        assert!(viewer.text_rects("D で取り消し").is_empty());
        assert!(viewer.text_rects("F13 で取り消し").is_empty());
        app.window_visible = false;
        viewer.frame(&mut app);
        assert!(viewer.text_rects(status).is_empty());
        app.window_visible = true;
        viewer.minimized.set(true);
        viewer.frame(&mut app);
        assert!(viewer.text_rects(status).is_empty());
        viewer.minimized.set(false);
        viewer.frame(&mut app);
        assert!(!viewer.text_rects(status).is_empty());
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn depth_wait_actual_viewer_box_disappears_for_ready_failed_and_off() {
    std::thread::spawn(|| {
        let _input_guard = crate::key_input::lock_test_input();
        for terminal in ["ready", "failed", "off"] {
            let mut app = setup_app_for_test();
            let viewer = DepthWaitViewerFixture::new(&mut app);
            set_depth_wait_age(&mut app, std::time::Duration::from_secs(1));
            viewer.frame(&mut app);
            viewer.assert_wait_box("D で取り消し");
            if terminal == "off" {
                app.set_fs_exclusive_view(FsExclusiveView::None, "depth_wait_test_off");
            } else {
                let key = viewer.source_key_and_register_backing(&mut app);
                let render = app.wgpu_render_state.clone().unwrap();
                let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view else {
                    panic!("depth fixture");
                };
                state.source = if terminal == "ready" {
                    let backing = render.renderer.read().texture(&key.texture_id).unwrap().texture.clone().unwrap();
                    state.select_source(&render.device, &render.queue, &backing, key).unwrap();
                    let size = backing.size();
                    let map = crate::depth_estimation::DepthMap { key, width: size.width, height: size.height,
                        values: vec![half::f16::from_f32(0.5); (size.width * size.height) as usize], median: 0.5 };
                    crate::depth_parallax::DepthSourcePhase::Estimating { key,
                        pending: crate::depth_estimation::DepthPending::completed_for_test(state.context, 80, map) }
                } else {
                    crate::depth_parallax::DepthSourcePhase::Failed {
                        key,
                        reason: "fixture failure".to_owned(),
                    }
                };
            }
            viewer.frame(&mut app);
            assert!(viewer.text_rects("D で取り消し").is_empty(), "{terminal}");
            assert!(app.depth_wait_status().is_none(), "{terminal}");
            if terminal == "failed" {
                assert!(app.depth_panel_status().contains("fixture failure"));
                assert!(matches!(
                    &app.fs_exclusive_view,
                    FsExclusiveView::Depth(state)
                        if matches!(state.source, crate::depth_parallax::DepthSourcePhase::Failed { .. })
                ));
            } else if terminal == "ready" {
                assert!(matches!(&app.fs_exclusive_view, FsExclusiveView::Depth(state) if state.ready().is_some()),
                    "the real viewer advance must adopt and upload a depth result in this pass");
                assert!(matches!(
                    &app.fs_exclusive_view,
                    FsExclusiveView::Depth(state)
                        if matches!(state.source, crate::depth_parallax::DepthSourcePhase::Ready { .. })
                ));
            }
        }
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn depth_actual_mouse_clicks_wait_for_shared_transform_reset_before_navigation() {
    // The immediate renderer is thread-local: drive the real child viewer without
    // opening a native window or leaving a backend callback on a test-pool thread.
    std::thread::spawn(|| {
        let _input_guard = crate::key_input::lock_test_input();
        let mut destinations = Vec::new();
        // The ordinary 2D control uses the same physical clicks and transform.
        for (depth_enabled, committed_zoom, panel_visible) in [
            (false, false, false),
            (true, false, true),
            (true, true, true),
            (true, false, false),
            (true, true, false),
        ] {
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
            let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let child_events = events.clone();
            let responses = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let observed_responses = responses.clone();
            let child_passes = std::rc::Rc::new(std::cell::Cell::new(0));
            let observed = child_passes.clone();
            let child_time = std::rc::Rc::new(std::cell::Cell::new(0.0));
            let observed_time = child_time.clone();
            let click_count = std::rc::Rc::new(std::cell::Cell::new(0));
            let observed_click_count = click_count.clone();
            let viewport_rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0));
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                observed.set(observed.get() + 1);
                observed_time.set(observed_time.get() + 1.0 / 60.0);
                let input_events = std::mem::take(&mut *child_events.borrow_mut());
                ctx.run_ui(
                    egui::RawInput {
                        viewport_id: viewport.ids.this,
                        screen_rect: Some(viewport_rect),
                        time: Some(observed_time.get()),
                        events: input_events,
                        viewports: [
                            (
                                egui::ViewportId::ROOT,
                                egui::ViewportInfo {
                                    focused: Some(false),
                                    ..Default::default()
                                },
                            ),
                            (
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    focused: Some(true),
                                    inner_rect: Some(viewport_rect),
                                    native_pixels_per_point: Some(1.0),
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                    |ui| {
                        (viewport.viewport_ui_cb)(ui);
                        ctx.input(|input| {
                            for (button, click) in
                                input.pointer.released_buttons_with_click_counts()
                            {
                                if button == egui::PointerButton::Primary
                                    && let Some((_, count)) = click
                                {
                                    observed_click_count.set(count);
                                }
                            }
                        });
                        if let Some(response) = ctx.read_response(egui::Id::unique("fs_click")) {
                            observed_responses.borrow_mut().push(format!(
                                "pos={:?} clicked={} down={} hovered={} layer={:?}",
                                response.interact_pointer_pos(), response.clicked(),
                                response.is_pointer_button_down_on(), response.hovered(),
                                ctx.input(|i| i.pointer.hover_pos()).and_then(|pos| ctx.layer_id_at(pos))
                            ));
                        }
                    },
                )
                .drop_without_applying_deltas();
            });
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            app.items[1] = GridItem::Image("depth-mouse-next.jpg".into());
            install_still(&mut app, &ctx, 1, [2, 3]);
            app.window_visible = false; // No depth worker/model during this input test.
            app.settings.video_in_window_mode = false;
            app.settings.detached_viewer_enabled = false;
            app.settings.touch_still_chrome_learned = true;
            let model_path = app.tmp.path().join("unused-depth-model.onnx");
            app.depth_setup
                .set_status_for_test(crate::addon::AddonStatus::Valid {
                    model_id: "depth-mouse-fixture".to_owned(),
                    bytes: 1,
                    model_path,
                    mmproj_path: None,
                });
            app.fs_zoom_factor = 2.75;
            app.fs_zoom = 1.8;
            app.fs_pan = egui::vec2(24.0, -18.0);
            app.fs_free_rotation = 0.2;
            if committed_zoom {
                depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, true)]);
                assert!(app.fs_zoom_aiming);
                depth_key_frame(&mut app, &ctx, &[(egui::Key::Z, false)]);
                assert!(app.fs_zoom_active);
                assert!(!app.fs_zoom_aiming);
            }
            depth_key_frame(
                &mut app,
                &ctx,
                &[(egui::Key::D, true), (egui::Key::D, false)],
            );
            if !depth_enabled {
                depth_key_frame(
                    &mut app,
                    &ctx,
                    &[(egui::Key::D, true), (egui::Key::D, false)],
                );
            } else if !panel_visible {
                depth_key_frame(
                    &mut app,
                    &ctx,
                    &[(egui::Key::I, true), (egui::Key::I, false)],
                );
            }
            assert_eq!(app.fs_exclusive_view.is_depth(), depth_enabled);
            if app.fs_exclusive_view.is_depth() {
                assert_eq!(!app.settings.depth_parallax.panel_hidden, panel_visible);
            }
            let render_frame = |app: &mut App| {
                app.frame_counter += 1;
                ctx.run_pass(
                    egui::RawInput {
                        screen_rect: Some(viewport_rect),
                        ..Default::default()
                    },
                    |ctx| ctx.root_ui(|root_ui| app.render_fullscreen_viewport(root_ui)),
                )
                .drop_without_applying_deltas();
            };
            render_frame(&mut app);
            assert_eq!(app.fullscreen_idx, Some(0));
            // Model a settled, already focused viewer, as in the reported clicks.
            // Its initial focus-acquisition click is intentionally not navigation.
            app.fs_focus_regained_at = None;
            assert!(!app.fs_primary_suppression.is_active());
            // Reproduce the old test's right/left/left burst in both 2D and
            // Depth: the last release is a triple click, so it cannot reset.
            for (pos, expected_count) in [
                (egui::pos2(1100., 500.), 1),
                (egui::pos2(250., 500.), 1),
                (egui::pos2(250., 500.), 3),
            ] {
                events.borrow_mut().push(egui::Event::PointerMoved(pos));
                render_frame(&mut app);
                for pressed in [true, false] {
                    events.borrow_mut().push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                    render_frame(&mut app);
                }
                assert_eq!(click_count.get(), expected_count);
                assert_eq!(
                    (app.fs_zoom, app.fs_pan, app.fs_free_rotation),
                    (1.8, egui::vec2(24., -18.), 0.2),
                    "a single or triple click must not reset: Depth={depth_enabled}"
                );
                assert_eq!(app.fullscreen_idx, Some(0));
            }
            // A transformed Depth view shares 2D click ownership: neither side navigates.
            for (pos, expected) in [
                (egui::pos2(1100.0, 500.0), 0),
                (egui::pos2(250.0, 500.0), 0),
            ] {
                // Independent page-side clicks must not seed a triple click.
                // egui's triple-click test uses the last two release times, even
                // when the earlier of those clicks was at a different position.
                child_time.set(
                    child_time.get()
                        + ctx.options(|o| o.input_options.max_double_click_delay)
                        + 0.05,
                );
                events.borrow_mut().push(egui::Event::PointerMoved(pos));
                render_frame(&mut app);
                for pressed in [true, false] {
                    events.borrow_mut().extend([
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                    render_frame(&mut app);
                    assert!(
                        events.borrow().is_empty(),
                        "child viewer must consume mouse batch"
                    );
                    assert_eq!(app.fs_exclusive_view.is_depth(), depth_enabled);
                    assert_eq!(app.fs_zoom_active, committed_zoom);
                    assert_eq!(app.fs_zoom_factor, 2.75);
                }
                assert_eq!(
                    click_count.get(),
                    1,
                    "each page-side probe is a single click"
                );
                assert_eq!(app.fullscreen_idx, Some(expected), "mouse page-side click: Z={committed_zoom}, panel={panel_visible}, pos={pos:?}, responses={:?}", responses.borrow());
            }
            // The second click at the same left-side position resets the transform.
            let reset_pos = egui::pos2(250., 500.);
            for pressed in [true, false] {
                events.borrow_mut().push(egui::Event::PointerButton {
                    pos: reset_pos, button: egui::PointerButton::Primary, pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                render_frame(&mut app);
            }
            assert_eq!(
                click_count.get(),
                2,
                "the reset release must be an egui double click"
            );
            assert_eq!((app.fs_zoom, app.fs_pan, app.fs_free_rotation), (1., egui::Vec2::ZERO, 0.));
            assert_eq!(app.fullscreen_idx, Some(0));
            for (pos, expected) in [(egui::pos2(1100., 500.), 1), (reset_pos, 0)] {
                events.borrow_mut().push(egui::Event::PointerMoved(pos));
                render_frame(&mut app);
                for pressed in [true, false] {
                    events.borrow_mut().push(egui::Event::PointerButton {
                        pos, button: egui::PointerButton::Primary, pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                    render_frame(&mut app);
                }
                assert_eq!(app.fullscreen_idx, Some(expected));
            }
            assert!(
                child_passes.get() >= 3,
                "the actual child viewer UI must run"
            );
            assert_eq!(
                app.fullscreen_idx,
                Some(0),
                "raw mouse must reach PageSide navigation with committed_zoom={committed_zoom}"
            );
            assert_eq!(app.fs_exclusive_view.is_depth(), depth_enabled);
            assert_eq!(
                app.fs_zoom_owner(),
                crate::ui_fullscreen::FsZoomOwner::Image
            );
            destinations.push(app.items[app.fullscreen_idx.unwrap()].clone());
            if depth_enabled {
                depth_key_frame(
                    &mut app,
                    &ctx,
                    &[(egui::Key::D, true), (egui::Key::D, false)],
                );
            }
            assert!(matches!(app.fs_exclusive_view, FsExclusiveView::None));
            assert_eq!(app.fs_zoom_active, committed_zoom);
            assert!(!app.fs_zoom_aiming);
            assert_eq!(app.fs_zoom_factor, 2.75);
            assert_eq!(
                app.fs_zoom_owner(),
                if committed_zoom {
                    crate::ui_fullscreen::FsZoomOwner::ZoomMode
                } else {
                    crate::ui_fullscreen::FsZoomOwner::Image
                }
            );
            crate::key_input::clear_test_frame();
        }
        assert!(
            destinations
                .iter()
                .all(|destination| destination == &destinations[0])
        );
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn depth_other_window_entry_is_readonly_in_both_directions_and_scoped_mount_keeps_owner() {
    for main_owns in [true, false] {
        let ctx = egui::Context::default();
        let mut app = setup_app_for_test();
        install_pages(&mut app, &ctx);
        let main = app.viewer_context_main();
        let child =
            app.build_active_context_for_test(Some(70_340), DetachedSource::Image, |owner| {
                install_pages(owner, &ctx);
                owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                owner.detached_viewer_independent_active = true;
            });
        let (owner_id, rejected) = if main_owns {
            (main, child)
        } else {
            (child, main)
        };
        let evidence = app
            .with_viewer_context(owner_id, |owner| tracked_depth(owner, false))
            .unwrap();
        app.with_viewer_context(rejected, |owner| {
            let generation = owner.items_generation;
            let presentation = owner.viewer_presentation;
            assert_eq!(
                owner.depth_entry_allowed(0),
                Err(DepthEntryBlock::OtherWindow)
            );
            owner.toggle_depth_parallax(&ctx, 0);
            assert!(!owner.fs_exclusive_view.is_depth());
            assert!(!owner.depth_setup.dialog_open_for_test());
            assert_eq!(owner.items_generation, generation);
            assert_eq!(owner.viewer_presentation, presentation);
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert_eq!(
                owner.fs_feedback_toast.as_ref().unwrap().0,
                DepthEntryBlock::OtherWindow.message()
            );
        })
        .unwrap();
        app.with_viewer_context(owner_id, |owner| {
            assert_depth_owner_live(owner, &evidence);
            assert!(owner.depth_view_may_continue(0));
            owner.set_fs_exclusive_view(FsExclusiveView::None, "owner_finish");
        })
        .unwrap();
        assert!(evidence.cancel.unwrap().load(Ordering::Acquire));
        app.with_viewer_context(rejected, |owner| {
            assert_eq!(owner.depth_entry_allowed(0), Ok(()))
        })
        .unwrap();
    }
}

#[cfg(windows)]
#[test]
fn depth_independent_live_media_park_retires_request_and_slot_and_releases_entry() {
    for ready in [false, true] {
        let ctx = egui::Context::default();
        let mut app = setup_app_for_test();
        install_pages(&mut app, &ctx);
        let render = isolate_depth_renderer(&mut app);
        let mut evidence = None;
        let child =
            app.build_active_context_for_test(Some(70_341), DetachedSource::Video, |owner| {
                install_pages(owner, &ctx);
                owner.wgpu_render_state = Some(render.clone());
                owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                owner.detached_viewer_independent_active = true;
                let path = PathBuf::from("depth-park-live.mp4");
                owner.fs_cache.insert(
                    1,
                    FsCacheEntry::Video {
                        player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                            path, 3.0,
                        )),
                        load_seq: 0,
                    },
                );
                evidence = Some(tracked_depth(owner, ready));
            });
        assert!(app.park_active_detached_context_as_live_media(&ctx, "depth_test_live_park"));
        let evidence = evidence.unwrap();
        if let Some(cancel) = evidence.cancel {
            assert!(cancel.load(Ordering::Acquire));
        }
        assert!(
            render
                .renderer
                .read()
                .callback_resources
                .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                .is_none()
        );
        app.with_viewer_context(child, |owner| assert!(!owner.fs_exclusive_view.is_depth()))
            .unwrap();
        // The existing live-media park returns main to its grid. Open another
        // viewer before asking whether the retired context still blocks 3D.
        assert!(app.fullscreen_idx.is_none());
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.depth_entry_allowed(0), Ok(()));
    }
}

#[cfg(windows)]
#[test]
fn depth_independent_os_close_retires_request_and_slot_and_releases_entry() {
    for ready in [false, true] {
        let ctx = egui::Context::default();
        let mut app = setup_app_for_test();
        install_pages(&mut app, &ctx);
        let render = isolate_depth_renderer(&mut app);
        let mut evidence = None;
        app.build_active_context_for_test(Some(70_342), DetachedSource::Image, |owner| {
            install_pages(owner, &ctx);
            owner.wgpu_render_state = Some(render.clone());
            owner.viewer_presentation = ViewerPresentation::DetachedWindow;
            owner.detached_viewer_independent_active = true;
            evidence = Some(tracked_depth(owner, ready));
        });
        assert_eq!(
            app.accept_active_detached_window_close(&ctx, 70_342, "depth_test_close")
                .map(|(accepted, _)| accepted),
            Some(true)
        );
        if let Some(cancel) = evidence.unwrap().cancel {
            assert!(cancel.load(Ordering::Acquire));
        }
        assert!(
            render
                .renderer
                .read()
                .callback_resources
                .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                .is_none()
        );
        assert_eq!(app.depth_entry_allowed(0), Ok(()));
    }
}

#[cfg(windows)]
#[test]
fn depth_main_live_pass_handoff_retires_only_fullscreen_on_actual_still_and_media_activation() {
    for embedded in [false, true] {
        for ready in [false, true] {
            for media in [false, true] {
                let ctx = egui::Context::default();
                let mut app = setup_app_for_test();
                install_pages(&mut app, &ctx);
                app.viewer_presentation = if embedded {
                    ViewerPresentation::MainWindow
                } else {
                    ViewerPresentation::Fullscreen
                };
                app.native_video_in_window_active = embedded;
                let render = isolate_depth_renderer(&mut app);
                let child = app.push_window_context_for_test(&ctx, 70_350, |owner| {
                    install_pages(owner, &ctx);
                    owner.wgpu_render_state = Some(render.clone());
                    owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                    owner.detached_viewer_independent_active = true;
                    owner.native_video_in_window_active = false;
                    if media {
                        owner.fs_cache.insert(
                            1,
                            FsCacheEntry::Video {
                                player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                                    "activation.mp4".into(),
                                    3.0,
                                )),
                                load_seq: 0,
                            },
                        );
                    }
                });
                app.transition_detached_window_state(
                    70_350,
                    if media {
                        DetachedWindowState::ParkedLive
                    } else {
                        DetachedWindowState::Parked
                    },
                    "main_live_pass_fixture",
                );
                let evidence = tracked_depth(&mut app, ready);
                // A scoped inspection does not transfer display ownership.
                app.with_viewer_context(child, |_| {}).unwrap();
                assert_depth_owner_live(&app, &evidence);
                assert!(app.activate_detached_image_window_snapshot(&ctx, 70_350));
                assert_eq!(
                    app.fs_exclusive_view.is_depth(),
                    embedded,
                    "embedded={embedded} ready={ready} media={media}"
                );
                if embedded {
                    assert_depth_owner_live(&app, &evidence);
                } else {
                    if let Some(cancel) = &evidence.cancel {
                        assert!(cancel.load(Ordering::Acquire));
                    }
                    assert!(
                        render
                            .renderer
                            .read()
                            .callback_resources
                            .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                            .is_none()
                    );
                }
                app.depth_setup
                    .set_status_for_test(crate::addon::AddonStatus::Valid {
                        model_id: "activation-model".into(),
                        bytes: 1,
                        model_path: "activation.onnx".into(),
                        mmproj_path: None,
                    });
                app.with_viewer_context(child, |owner| {
                    assert_eq!(
                        owner.depth_entry_allowed(0),
                        if embedded {
                            Err(DepthEntryBlock::OtherWindow)
                        } else {
                            Ok(())
                        }
                    );
                    owner.toggle_depth_parallax(&ctx, 0);
                    assert_eq!(owner.fs_exclusive_view.is_depth(), !embedded);
                })
                .unwrap();
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn depth_main_live_pass_handoff_new_loading_owner_commits_but_aborted_build_keeps_depth() {
    for abort in [false, true] {
        let ctx = egui::Context::default();
        let mut app = setup_app_for_test();
        install_pages(&mut app, &ctx);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.native_video_in_window_active = false;
        let render = isolate_depth_renderer(&mut app);
        let evidence = tracked_depth(&mut app, false);
        let started = app.start_active_detached_loading_context(
            &ctx,
            None,
            DetachedSource::Book,
            "loading-book".into(),
            |_, _| {
                if abort {
                    DetachedLoadingContextInit::Abort("test_abort")
                } else {
                    DetachedLoadingContextInit::Continue
                }
            },
        );
        assert_eq!(started.is_none(), abort);
        assert_eq!(app.fs_exclusive_view.is_depth(), abort);
        assert_eq!(evidence.cancel.unwrap().load(Ordering::Acquire), !abort);
        assert!(
            render
                .renderer
                .read()
                .callback_resources
                .get::<crate::depth_parallax_wgpu::DepthRenderResourcesRef>()
                .is_none()
        );
    }
}

#[cfg(windows)]
#[test]
fn detached_snapshot_activation_handoff_switches_a_b_and_keeps_rejected_destination() {
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    install_pages(&mut app, &ctx);
    app.fullscreen_idx = None;
    let configure = |owner: &mut App| {
        install_pages(owner, &ctx);
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        owner.detached_viewer_independent_active = true;
    };
    let a = app.build_active_context_for_test(Some(70_360), DetachedSource::Image, configure);
    app.last_active_detached_window_id = Some(70_360);
    let b = app.push_window_context_for_test(&ctx, 70_361, configure);
    assert!(app.activate_detached_image_window_snapshot(&ctx, 70_361));
    assert_eq!(app.active_viewer_context_id(), Some(b));
    assert_eq!(
        app.detached_image_windows
            .iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        [70_360]
    );
    assert!(app.activate_detached_image_window_snapshot(&ctx, 70_360));
    assert_eq!(app.active_viewer_context_id(), Some(a));
    assert_eq!(
        app.detached_image_windows
            .iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        [70_361]
    );
    assert_eq!(
        app.detached_window_state(70_361),
        Some(DetachedWindowState::Parked)
    );
    let rejected = app.push_window_context_for_test(&ctx, 70_362, configure);
    app.retire_context(rejected, "test_snapshot_without_reopen_identity", |_| ())
        .unwrap();
    app.transition_detached_window_state(
        70_362,
        DetachedWindowState::Parked,
        "test_rejected_snapshot",
    );
    assert!(!app.activate_detached_image_window_snapshot(&ctx, 70_362));
    assert_eq!(app.active_viewer_context_id(), Some(a));
    assert_eq!(
        app.detached_image_windows
            .iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        [70_361, 70_362]
    );
    assert_eq!(
        app.detached_window_state(70_362),
        Some(DetachedWindowState::Parked)
    );
    assert_eq!(
        app.locate_window_context(70_360),
        Some((a, ContextResidence::AtRest))
    );
}

#[cfg(windows)]
mod left_panel_lock {
    mod gpu_tests {
        use super::super::*;

        #[test]
        fn depth_plane_left_lock_retained_open_survives_entry_multiple_frames_and_return() {
            let ctx = egui::Context::default();
            let mut app = setup_app_for_test();
            install_pages(&mut app, &ctx);
            app.settings.fullscreen_chrome_suppression.info = false;
            app.fs_info_panel.left_locked = true;
            for open in [
                crate::ui_helpers::MetadataPanelOpenState::ByPointer,
                crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle,
            ] {
                app.adjustment_mode = open;
                assert_eq!(app.plane_view_entry_allowed(0), Ok(()));
                let pose = crate::plane_view::PlaneViewPose {
                    anchor: app.plane_view_anchor(0),
                    strength: 0.5,
                    lens_center: egui::Vec2::splat(0.5),
                };
                app.set_fs_exclusive_view(
                    FsExclusiveView::PlaneView(crate::plane_view::PlaneViewState::new(pose)),
                    "left_lock_plane_entry_test",
                );
                for _ in 0..3 {
                    assert!(app.plane_view_may_continue(0));
                    assert!(!app.still_adjustment_blocks_actions());
                }
                app.set_fs_exclusive_view(FsExclusiveView::None, "left_lock_plane_return_test");
                assert!(app.still_left_panel_eligible(0, false));
                assert_eq!(app.adjustment_mode, open);
                assert!(app.fs_info_panel.left_locked);
                assert!(!app.still_adjustment_blocks_actions());
            }
        }
    }
}
