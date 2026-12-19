use super::*;

// Every test below sends egui events through canvas/canvas_shortcuts. Tool-specific
// dispatch belongs to product code, including in the released-canvas comparison.
pub(super) mod gpu_tests {
    use super::*;
    use crate::app::{LocalAdjustMaskEditTarget as Target, LocalAdjustMaskTool as Tool};
    use local_adjust_core::{LocalMask, MaskRect, RasterVectorMask};
    include!("two_view_input_tests.rs");

    pub(in crate::ui_loop_anim) fn render_state() -> egui_wgpu::RenderState {
        crate::test_gpu_group::assert_gpu_test_group();
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = if cfg!(windows) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::PRIMARY
        };
        descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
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
    }

    pub(in crate::ui_loop_anim) fn editing(
        render: &egui_wgpu::RenderState,
        ctx: &egui::Context,
        doc: LoopAnimDoc,
        source: egui::ColorImage,
    ) -> Editing {
        let source = Arc::new(source);
        let mask_image = Arc::new(
            local_adjust_core::RgbaImageBuf::new(
                source.resolution()[0],
                source.resolution()[1],
                source
                    .pixels()
                    .iter()
                    .flat_map(|p| p.to_srgba_unmultiplied())
                    .collect(),
            )
            .unwrap(),
        );
        let gpu = Arc::new(LoopAnimGpuSet::new(&render.device, &render.queue, &source).unwrap());
        Editing {
            doc: Arc::new(doc),
            revision: 0,
            worker: DeriveWorker::new(mask_image.clone(), ctx.clone()).unwrap(),
            uploads: Default::default(),
            preview: LoopAnimPreview::new(&render.device, gpu.clone(), render.target_format),
            gpu,
            source,
            mask_image,
            history: Default::default(),
            stroke: None,
            pending_previews: BTreeMap::new(),
            parameter_before: None,
            notice: String::new(),
            synced_rects: Vec::new(),
        }
    }

    fn manual() -> AnimMask {
        AnimMask {
            source: LocalMask::RasterVector(RasterVectorMask::empty(64, 48)),
            feather_px: 0.,
            ..Default::default()
        }
    }
    fn fixture(
        render: &egui_wgpu::RenderState,
        ctx: &egui::Context,
        mask: AnimMask,
        tool: Tool,
    ) -> Session {
        let mut doc = super::super::tests::document();
        doc.layers.truncate(1);
        doc.work_size = [64, 48];
        doc.basis.composed_size = doc.work_size;
        doc.layers[0].mask = mask;
        let mut state = super::super::tests::state();
        state.canvas_mode = CanvasMode::Range;
        state.mask = MaskUi {
            tool,
            radius: 2.,
            ..Default::default()
        };
        Session {
            phase: LoopAnimPhase::Editing(editing(
                render,
                ctx,
                doc,
                egui::ColorImage::new(
                    [64, 48],
                    vec![egui::Color32::from_rgb(31, 117, 201); 64 * 48],
                ),
            )),
            ui: state,
            underlay: [0; 3],
            uploaded_frame: None,
            autosave: None,
            origin: LoopAnimOrigin::New,
            export_options: Default::default(),
        }
    }
    fn edit(session: &Session) -> &Editing {
        let LoopAnimPhase::Editing(edit) = &session.phase else {
            panic!("editing")
        };
        edit
    }
    fn edit_mut(session: &mut Session) -> &mut Editing {
        let LoopAnimPhase::Editing(edit) = &mut session.phase else {
            panic!("editing")
        };
        edit
    }
    pub(in crate::ui_loop_anim) fn area() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(332., 52.), egui::vec2(528., 400.))
    }
    fn transform() -> CanvasTransform {
        CanvasTransform::fit(area().shrink(8.), [64, 48], 1., egui::Vec2::ZERO)
    }
    fn button(uv: [f32; 2], pressed: bool, button: egui::PointerButton) -> egui::Event {
        egui::Event::PointerButton {
            pos: transform().point(uv),
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
    fn press(uv: [f32; 2]) -> egui::Event {
        button(uv, true, egui::PointerButton::Primary)
    }
    fn release(uv: [f32; 2]) -> egui::Event {
        button(uv, false, egui::PointerButton::Primary)
    }
    fn movement(uv: [f32; 2]) -> egui::Event {
        egui::Event::PointerMoved(transform().point(uv))
    }
    fn key(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            })
            .collect()
    }
    // Windows KeyHold reads the physical level, rather than egui's key list.
    // Mirror the scripted Space edges into the existing fake keyboard only.
    fn space_level(events: &[egui::Event]) {
        #[cfg(windows)]
        if let Some((pressed, modifiers)) = events.iter().rev().find_map(|event| match event {
            egui::Event::Key {
                key: egui::Key::Space,
                pressed,
                modifiers,
                ..
            } => Some((*pressed, *modifiers)),
            _ => None,
        }) {
            use crate::key_input::{
                SyntheticKeyCommand, SyntheticModifiers, SyntheticNavigationKey,
            };
            let now = Instant::now();
            crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::cancel_all(now));
            if pressed {
                crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::down(
                    now,
                    SyntheticNavigationKey::Space,
                    SyntheticModifiers {
                        ctrl: modifiers.ctrl,
                        shift: modifiers.shift,
                        alt: modifiers.alt,
                    },
                ));
            }
            crate::key_input::advance_test_synthetic_input(now);
            assert_eq!(
                crate::key_input::physical_key_down(crate::key_input::PhysicalKeySlot::new(
                    0x20, false,
                )),
                pressed,
                "scripted Space must reach the physical level used by LaSpacePan",
            );
        }
        #[cfg(not(windows))]
        let _ = events;
    }
    fn frame(
        ctx: &egui::Context,
        render: &egui_wgpu::RenderState,
        session: &mut Session,
        events: Vec<egui::Event>,
    ) {
        frame_input(
            ctx,
            render,
            session,
            egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 800.),
                )),
                events,
                ..Default::default()
            },
        );
    }
    fn frame_input(
        ctx: &egui::Context,
        render: &egui_wgpu::RenderState,
        session: &mut Session,
        input: egui::RawInput,
    ) {
        frame_input_with_keymap(
            ctx,
            render,
            session,
            input,
            &crate::keymap::Keymap::default(),
        );
    }
    fn frame_input_with_keymap(
        ctx: &egui::Context,
        render: &egui_wgpu::RenderState,
        session: &mut Session,
        input: egui::RawInput,
        keymap: &crate::keymap::Keymap,
    ) {
        space_level(&input.events);
        ctx.run_ui(input, |ui| {
            crate::keyboard_input::cache_keyboard_owner(
                ui.ctx(),
                crate::keyboard_input::KeyboardOwner::Modal,
            );
            canvas_shortcuts(ui.ctx(), session, keymap).unwrap();
            let LoopAnimPhase::Editing(edit) = &mut session.phase else {
                panic!("editing")
            };
            ui.scope_builder(egui::UiBuilder::new().max_rect(area()), |ui| {
                canvas(
                    ui,
                    edit,
                    &mut session.ui,
                    0.,
                    keymap,
                    render,
                    ExportFormat::Mp4,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
            });
        })
        .drop_without_applying_deltas();
    }
    fn drag(ctx: &egui::Context, render: &egui_wgpu::RenderState, session: &mut Session) {
        frame(
            ctx,
            render,
            session,
            vec![movement([0.2, 0.3]), press([0.2, 0.3])],
        );
        frame(
            ctx,
            render,
            session,
            vec![movement([0.7, 0.7]), release([0.7, 0.7])],
        );
    }
    fn alpha(edit: &Editing) -> Vec<u8> {
        local_adjust_core::evaluate_mask_before_expand_rect(
            edit.mask_image.as_ref().as_ref(),
            &edit.doc.layers[0].mask.as_spec(),
            MaskRect::full(64, 48),
        )
        .unwrap()
        .into_iter()
        .map(|v| (v.clamp(0., 1.) * 255.).round() as u8)
        .collect()
    }
    fn read_alpha(render: &egui_wgpu::RenderState, preview: &StrokePreview) -> Vec<u8> {
        let texture = preview.texture_for_test();
        let size = texture.size();
        let stride = size.width.div_ceil(256) * 256;
        let buffer = render.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(stride * size.height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = render.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(size.height),
                },
            },
            size,
        );
        render.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            tx.send(r).unwrap();
        });
        render
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_secs(30)),
            })
            .unwrap();
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .unwrap();
        let mapped = buffer.slice(..).get_mapped_range().unwrap();
        let out = mapped
            .chunks_exact(stride as usize)
            .flat_map(|r| r[..size.width as usize].iter().copied())
            .collect();
        drop(mapped);
        buffer.unmap();
        out
    }

    fn widgets(ui: &mut egui::Ui, session: &mut Session, render: &egui_wgpu::RenderState) {
        crate::keyboard_input::cache_keyboard_owner(
            ui.ctx(),
            crate::keyboard_input::KeyboardOwner::Modal,
        );
        canvas_shortcuts(ui.ctx(), session, &crate::keymap::Keymap::default()).unwrap();
        let LoopAnimPhase::Editing(edit) = &mut session.phase else {
            panic!()
        };
        let before = session.ui.mask.clone();
        let mut next = (*edit.doc).clone();
        let changed = ui
            .scope_builder(
                egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320., 614.),
                )),
                |ui| {
                    mask::tool_panel_with_target(
                        ui,
                        &mut next,
                        &mut session.ui,
                        &mut |state, id, mode| set_canvas_target(edit, state, id, mode),
                    )
                },
            )
            .inner;
        edit.mask_ui_changed(&mut session.ui, &before);
        if changed {
            edit.adopt(next, ui.ctx().input(|i| i.pointer.primary_down()))
                .unwrap();
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(area()), |ui| {
            canvas(
                ui,
                edit,
                &mut session.ui,
                0.,
                &crate::keymap::Keymap::default(),
                render,
                ExportFormat::Mp4,
                crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
            )
            .unwrap();
        });
    }

    #[test]
    fn target_switch_widget_clears_shape_before_actual_delete_and_drag() {
        use egui_kittest::kittest::Queryable;
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut mask = manual();
        mask.source = LocalMask::ColorRange(Default::default());
        let shape = |center| {
            let mut m = RasterVectorMask::empty(64, 48);
            m.shapes.push(local_adjust_core::MaskShape::Rect {
                op: local_adjust_core::ShapeOp::Add,
                center,
                half_w: 4.,
                half_h: 4.,
                rotation_rad: 0.,
            });
            m
        };
        mask.manual_override.add = Some(shape([15., 15.]));
        mask.manual_override.subtract = Some(shape([48., 32.]));
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, mask, Tool::Select);
        s.ui.mask.target = Target::OverrideAdd;
        s.ui.mask.selected_shape = Some(0);
        let renderer = render.clone();
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1280., 800.))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(move |ui, s: &mut Session| widgets(ui, s, &renderer), s);
        harness.run();
        harness.get_by_label("削除を編集").click();
        harness.run();
        assert_eq!(harness.state().ui.mask.target, Target::OverrideSubtract);
        assert!(harness.state().ui.mask.selected_shape.is_none());
        harness.key_press(egui::Key::Delete);
        harness.run();
        let before = edit(harness.state()).doc.clone();
        let ctx = harness.ctx.clone();
        frame(
            &ctx,
            &render,
            harness.state_mut(),
            vec![
                movement([0.2, 0.2]),
                press([0.2, 0.2]),
                movement([0.3, 0.3]),
                release([0.3, 0.3]),
            ],
        );
        assert_eq!(&*edit(harness.state()).doc, &*before);
    }

    #[test]
    fn effect_mode_transition_discards_outline_and_blocks_delete_and_confirm() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut mask = manual();
        if let LocalMask::RasterVector(m) = &mut mask.source {
            m.shapes.push(local_adjust_core::MaskShape::Rect {
                op: local_adjust_core::ShapeOp::Add,
                center: [15., 15.],
                half_w: 4.,
                half_h: 4.,
                rotation_rad: 0.,
            });
        }
        let mut s = fixture(&render, &ctx, mask, Tool::Polygon);
        s.ui.mask.selected_shape = Some(0);
        s.ui.mask.polygon = vec![[4., 4.], [32., 4.], [32., 32.]];
        let before = edit(&s).doc.clone();
        let renderer = render.clone();
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1280., 800.))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(move |ui, s: &mut Session| widgets(ui, s, &renderer), s);
        harness.run();
        let s = harness.state_mut();
        let LoopAnimPhase::Editing(editing) = &mut s.phase else {
            panic!()
        };
        set_canvas_target(editing, &mut s.ui, Some(1), CanvasMode::Effect);
        harness.run();
        assert_eq!(harness.state().ui.canvas_mode, CanvasMode::Effect);
        assert!(harness.state().ui.mask.polygon.is_empty());
        assert!(harness.state().ui.mask.selected_shape.is_none());
        harness.key_press(egui::Key::Delete);
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert_eq!(&*edit(harness.state()).doc, &*before);
    }

    #[test]
    fn region_base_widget_exposes_paint_and_erase_like_released_editor() {
        use egui_kittest::kittest::Queryable;
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let s = fixture(
            &render,
            &ctx,
            AnimMask {
                source: LocalMask::Segmentation(local_adjust_core::RegionMask::empty(64, 48)),
                ..manual()
            },
            Tool::Bucket,
        );
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1280., 800.))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(move |ui, s: &mut Session| widgets(ui, s, &render), s);
        harness.run();
        harness.get_by_label("消す").click();
        harness.run();
        assert!(!harness.state().ui.mask.paint);
        harness.get_by_label("塗る").click();
        harness.run();
        assert!(harness.state().ui.mask.paint);
    }

    #[test]
    fn actual_canvas_effect_handle_final_move_and_release_are_one_history_step() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        s.ui.canvas_mode = CanvasMode::Effect;
        let LoopAnimEffect::Ripple(mut ripple) = EffectKind::Ripple.effect() else {
            panic!()
        };
        ripple.centers = vec![[0.2, 0.3]];
        let initial = ripple.clone();
        Arc::make_mut(&mut edit_mut(&mut s).doc).layers[0].effect = LoopAnimEffect::Ripple(ripple);
        frame(&ctx, &render, &mut s, vec![]);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.2, 0.3]), press([0.2, 0.3])],
        );
        frame(&ctx, &render, &mut s, vec![movement([0.4, 0.4])]);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.7, 0.7]), release([0.7, 0.7])],
        );
        let final_effect = edit(&s).doc.layers[0].effect.clone();
        assert_ne!(final_effect, LoopAnimEffect::Ripple(initial.clone()));
        let e = edit_mut(&mut s);
        assert!(e.history.undo(&mut e.doc));
        assert_eq!(e.doc.layers[0].effect, LoopAnimEffect::Ripple(initial));
        assert!(!e.history.undo(&mut e.doc));
        assert!(e.history.redo(&mut e.doc));
        assert_eq!(e.doc.layers[0].effect, final_effect);
    }

    #[test]
    fn actual_canvas_previews_are_released_before_remote_tail_retains_gpu() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        drag(&ctx, &render, &mut s);
        let previous = Arc::downgrade(&edit(&s).pending_previews[&SlotId::Layer(1)].1);
        let (terminal, cancel) = edit_mut(&mut s).worker.hold_for_test();
        let mut app = super::super::tests::app();
        app.loop_anim = Some(LoopAnimSession(Box::new(s)));
        app.close_loop_anim(LoopAnimCloseReason::RemoteAcquired);
        assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(previous.upgrade().is_none());
        let tail = app.loop_anim_tail.as_ref().unwrap();
        let e = edit(&tail.0);
        assert_eq!(e.stroke_vram_bytes(), 0);
        assert_eq!(
            tail.0.vram_bytes(),
            e.gpu.resident_bytes() + e.preview.draw_bytes()
        );
        terminal();
        app.poll_loop_anim_tail(&ctx);
        assert!(app.loop_anim_tail.is_none());
    }

    #[test]
    fn loop_anim_numeric_pair_1031_actual_canvas_handles_stop_at_sibling() {
        use local_adjust_core::{PairEndpoint, RadialGradientMask, radial_mask_edit_range};
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for y in [false, true] {
            for lower in [false, true] {
                let ctx = egui::Context::default();
                let original = RadialGradientMask {
                    initialized: true,
                    center: [0.3, 0.3],
                    inner_radius: 0.1,
                    inner_radius_y: 0.1,
                    outer_radius: 0.3,
                    outer_radius_y: 0.3,
                };
                let mut s = fixture(
                    &render,
                    &ctx,
                    AnimMask {
                        source: LocalMask::RadialGradient(original.clone()),
                        ..manual()
                    },
                    Tool::Brush,
                );
                let axis = usize::from(y);
                let mut start = original.center;
                start[axis] += if lower { 0.1 } else { 0.3 };
                let mut end = original.center;
                end[axis] += if lower { 0.5 } else { 0. };
                frame(&ctx, &render, &mut s, vec![movement(start), press(start)]);
                assert!(matches!(
                    edit(&s).stroke.as_ref().unwrap().gesture,
                    mask::Gesture::Gradient(_)
                ));
                frame(&ctx, &render, &mut s, vec![movement(end), release(end)]);
                let LocalMask::RadialGradient(result) = &edit(&s).doc.layers[0].mask.source else {
                    panic!()
                };
                let range = unit_mask_edit_range(radial_mask_edit_range(
                    if lower { 0.3 } else { 0.1 },
                    if lower {
                        PairEndpoint::Lower
                    } else {
                        PairEndpoint::Upper
                    },
                ))
                .unwrap();
                let mut expected = original;
                match (y, lower) {
                    (false, true) => expected.inner_radius = *range.end(),
                    (true, true) => expected.inner_radius_y = *range.end(),
                    (false, false) => expected.outer_radius = *range.start(),
                    (true, false) => expected.outer_radius_y = *range.start(),
                }
                assert_eq!(result, &expected);
            }
        }
    }

    #[test]
    fn actual_canvas_picker_and_gradient_handles_precede_bucket_and_polygon() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for tool in [Tool::Bucket, Tool::Polygon] {
            let ctx = egui::Context::default();
            let mut s = fixture(
                &render,
                &ctx,
                AnimMask {
                    source: LocalMask::ColorRange(Default::default()),
                    ..manual()
                },
                tool,
            );
            frame(
                &ctx,
                &render,
                &mut s,
                vec![movement([0.3, 0.5]), press([0.3, 0.5]), release([0.3, 0.5])],
            );
            let LocalMask::ColorRange(mask) = &edit(&s).doc.layers[0].mask.source else {
                panic!()
            };
            assert!(mask.initialized);
            assert_eq!(mask.target_rgb, [31, 117, 201]);
            assert!(s.ui.mask.polygon.is_empty());
            for radial in [false, true] {
                let ctx = egui::Context::default();
                let source = if radial {
                    LocalMask::RadialGradient(local_adjust_core::RadialGradientMask {
                        initialized: true,
                        center: [0.3, 0.5],
                        inner_radius: 0.1,
                        inner_radius_y: 0.1,
                        outer_radius: 0.3,
                        outer_radius_y: 0.3,
                    })
                } else {
                    LocalMask::LinearGradient(local_adjust_core::LinearGradientMask {
                        initialized: true,
                        start: [0.1, 0.2],
                        end: [0.6, 0.5],
                    })
                };
                let mut s = fixture(&render, &ctx, AnimMask { source, ..manual() }, tool);
                frame(
                    &ctx,
                    &render,
                    &mut s,
                    vec![movement([0.6, 0.5]), press([0.6, 0.5])],
                );
                assert!(matches!(
                    edit(&s).stroke.as_ref().unwrap().gesture,
                    mask::Gesture::Gradient(_)
                ));
                frame(
                    &ctx,
                    &render,
                    &mut s,
                    vec![movement([0.8, 0.5]), release([0.8, 0.5])],
                );
                assert!(s.ui.mask.polygon.is_empty());
                match &edit(&s).doc.layers[0].mask.source {
                    LocalMask::LinearGradient(m) => assert!((m.end[0] - 0.8).abs() < 1e-5),
                    LocalMask::RadialGradient(m) => assert!((m.outer_radius - 0.5).abs() < 1e-5),
                    _ => panic!(),
                }
                let e = edit_mut(&mut s);
                assert!(e.history.undo(&mut e.doc));
                assert!(!e.history.undo(&mut e.doc));
            }
        }
    }

    #[test]
    fn actual_canvas_polygon_ctrl_z_pops_vertex_before_document_history() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        drag(&ctx, &render, &mut s);
        s.ui.mask.tool = Tool::Polygon;
        for p in [[0.1, 0.1], [0.7, 0.1], [0.7, 0.7]] {
            frame(
                &ctx,
                &render,
                &mut s,
                vec![movement(p), press(p), release(p)],
            );
        }
        assert_eq!(s.ui.mask.polygon.len(), 3);
        let before = edit(&s).doc.clone();
        frame(
            &ctx,
            &render,
            &mut s,
            key(egui::Key::Z, egui::Modifiers::CTRL),
        );
        assert_eq!(s.ui.mask.polygon.len(), 2);
        assert!(Arc::ptr_eq(&before, &edit(&s).doc));
        assert!(edit(&s).pending_previews.contains_key(&SlotId::Layer(1)));
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.8, 0.8]), press([0.8, 0.8])],
        );
        assert_eq!(s.ui.mask.polygon.len(), 3);
        frame(
            &ctx,
            &render,
            &mut s,
            key(egui::Key::Z, egui::Modifiers::CTRL),
        );
        assert_eq!(s.ui.mask.polygon.len(), 2);
        assert!(Arc::ptr_eq(&before, &edit(&s).doc));
    }

    #[test]
    fn actual_canvas_paint_shortcut_keeps_captured_brush_mode_until_release() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.2, 0.3]), press([0.2, 0.3])],
        );
        frame(
            &ctx,
            &render,
            &mut s,
            key(egui::Key::F, egui::Modifiers::NONE),
        );
        assert!(!s.ui.mask.paint);
        assert!(edit(&s).stroke.is_some());
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.7, 0.7]), release([0.7, 0.7])],
        );
        let pixel = (0.7_f32 * 47.).round() as usize * 64 + (0.7_f32 * 63.).round() as usize;
        assert!(alpha(edit(&s))[pixel] > 0);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![press([0.7, 0.7]), release([0.7, 0.7])],
        );
        assert_eq!(alpha(edit(&s))[pixel], 0);
    }

    #[test]
    fn actual_canvas_ctrl_edge_brush_uses_the_shared_normal_brush_decision() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut samples = Vec::new();
        for ctrl in [false, true] {
            let ctx = egui::Context::default();
            let mut s = fixture(&render, &ctx, manual(), Tool::EdgeBrush);
            let image = egui::ColorImage::new(
                [64, 48],
                (0..64 * 48)
                    .map(|i| {
                        if (31..=33).contains(&(i % 64)) {
                            egui::Color32::BLACK
                        } else {
                            egui::Color32::WHITE
                        }
                    })
                    .collect(),
            );
            let doc = (*edit(&s).doc).clone();
            s.phase = LoopAnimPhase::Editing(editing(&render, &ctx, doc, image));
            s.ui.mask.radius = 8.;
            let modifiers = egui::Modifiers {
                ctrl,
                ..Default::default()
            };
            let mut events = vec![
                egui::Event::ModifiersChanged(modifiers),
                movement([0.4, 0.5]),
                press([0.4, 0.5]),
                release([0.4, 0.5]),
            ];
            for event in &mut events {
                if let egui::Event::PointerButton { modifiers: m, .. } = event {
                    *m = modifiers;
                }
            }
            frame(&ctx, &render, &mut s, events);
            samples.push(alpha(edit(&s))[24 * 64 + 32]);
        }
        assert_eq!(samples, [0, 255]);
    }

    #[test]
    fn actual_canvas_interruptions_discard_construction_but_commit_brush() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for tool in [Tool::Lasso, Tool::Rect, Tool::Brush] {
            for terminal in [
                egui::Event::PointerGone,
                egui::Event::WindowFocused(false),
                egui::Event::PointerButtonReleased {
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                },
                key(egui::Key::P, egui::Modifiers::NONE).remove(0),
            ] {
                let ctx = egui::Context::default();
                let mut s = fixture(&render, &ctx, manual(), tool);
                frame(
                    &ctx,
                    &render,
                    &mut s,
                    vec![movement([0.2, 0.3]), press([0.2, 0.3])],
                );
                frame(
                    &ctx,
                    &render,
                    &mut s,
                    vec![movement([0.7, 0.3]), movement([0.7, 0.7])],
                );
                frame(&ctx, &render, &mut s, vec![terminal]);
                let e = edit(&s);
                let LocalMask::RasterVector(m) = &e.doc.layers[0].mask.source else {
                    panic!()
                };
                assert!(m.shapes.is_empty(), "{tool:?}");
                assert_eq!(
                    m.alpha.iter().any(|&v| v > 0.),
                    tool == Tool::Brush,
                    "{tool:?}"
                );
                assert!(e.stroke.is_none());
            }
        }
    }

    fn assert_stroke_after_old_terminal(cancel: bool) {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for tool in [Tool::Brush, Tool::Lasso, Tool::Rect] {
            let ctx = egui::Context::default();
            let control_ctx = egui::Context::default();
            let mut s = fixture(&render, &ctx, manual(), tool);
            let mut control = fixture(&render, &control_ctx, manual(), tool);
            let a = [0.1, 0.15];
            let b = [0.25, 0.15];
            let c = [0.25, 0.4];
            let next_start = [0.55, 0.2];
            let next_middle = [0.8, 0.25];
            let next_end = [0.7, 0.8];
            for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                frame(ctx, &render, s, vec![movement(a), press(a)]);
                frame(ctx, &render, s, vec![movement(b)]);
            }
            let terminal = if cancel {
                egui::Event::PointerButtonReleased {
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }
            } else {
                release(c)
            };
            frame(
                &ctx,
                &render,
                &mut s,
                vec![terminal.clone(), movement(next_start), press(next_start)],
            );
            // Reference sequence differs only in frame batching. Both sequences
            // enter the production canvas; the test never dispatches tools.
            frame(&control_ctx, &render, &mut control, vec![terminal]);
            frame(
                &control_ctx,
                &render,
                &mut control,
                vec![movement(next_start), press(next_start)],
            );
            assert!(
                edit(&s).stroke.is_some(),
                "{tool:?} cancel={cancel}: fresh press survives old terminal"
            );
            assert_eq!(edit(&s).doc, edit(&control).doc, "{tool:?} old payload");
            let before_next = edit(&s).doc.clone();
            for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                frame(ctx, &render, s, vec![movement(next_middle)]);
                assert!(
                    edit(s).stroke.is_some(),
                    "{tool:?}: next-frame move keeps the fresh stroke"
                );
                frame(ctx, &render, s, vec![movement(next_end), release(next_end)]);
                assert!(edit(s).stroke.is_none());
            }
            assert_ne!(edit(&s).doc, before_next, "{tool:?}: fresh stroke commits");
            assert_eq!(
                edit(&s).doc,
                edit(&control).doc,
                "{tool:?} cancel={cancel}: full mask matches unbatched input"
            );
            assert_eq!(alpha(edit(&s)), alpha(edit(&control)));
            let e = edit_mut(&mut s);
            assert!(e.history.undo(&mut e.doc));
            assert_eq!(
                e.doc, before_next,
                "{tool:?}: fresh stroke is one undo step"
            );
            if tool == Tool::Brush || !cancel {
                assert!(e.history.undo(&mut e.doc));
            }
            assert!(
                !e.history.undo(&mut e.doc),
                "{tool:?}: no phantom terminal history"
            );
        }
    }

    #[test]
    fn actual_canvas_release_then_press_keeps_each_stroke_and_capture() {
        assert_stroke_after_old_terminal(false);
    }

    #[test]
    fn actual_canvas_positionless_cancel_then_press_keeps_each_stroke_and_capture() {
        assert_stroke_after_old_terminal(true);
    }

    #[test]
    fn actual_canvas_old_terminal_keeps_the_next_ripple_handle_drag() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for cancel in [false, true] {
            let ctx = egui::Context::default();
            let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
            s.ui.canvas_mode = CanvasMode::Effect;
            let LoopAnimEffect::Ripple(mut ripple) = EffectKind::Ripple.effect() else {
                panic!()
            };
            ripple.centers = vec![[0.2, 0.3], [0.7, 0.3]];
            let initial = ripple.clone();
            Arc::make_mut(&mut edit_mut(&mut s).doc).layers[0].effect =
                LoopAnimEffect::Ripple(ripple);
            frame(&ctx, &render, &mut s, vec![]);
            frame(
                &ctx,
                &render,
                &mut s,
                vec![movement([0.2, 0.3]), press([0.2, 0.3])],
            );
            frame(&ctx, &render, &mut s, vec![movement([0.3, 0.4])]);
            let terminal = if cancel {
                egui::Event::PointerButtonReleased {
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }
            } else {
                release([0.3, 0.4])
            };
            frame(
                &ctx,
                &render,
                &mut s,
                vec![terminal, movement([0.7, 0.3]), press([0.7, 0.3])],
            );
            assert_eq!(s.ui.ripple_drag.as_ref().unwrap().index, 1);
            frame(
                &ctx,
                &render,
                &mut s,
                vec![movement([0.8, 0.6]), release([0.8, 0.6])],
            );
            assert!(s.ui.ripple_drag.is_none());
            let LoopAnimEffect::Ripple(p) = &edit(&s).doc.layers[0].effect else {
                panic!()
            };
            for (actual, expected) in p.centers.iter().zip([[0.3, 0.4], [0.8, 0.6]]) {
                for axis in 0..2 {
                    assert!((actual[axis] - expected[axis]).abs() < 1e-5);
                }
            }
            let e = edit_mut(&mut s);
            assert!(e.history.undo(&mut e.doc));
            assert!(e.history.undo(&mut e.doc));
            assert_eq!(e.doc.layers[0].effect, LoopAnimEffect::Ripple(initial));
            assert!(!e.history.undo(&mut e.doc));
        }
    }

    #[test]
    fn actual_canvas_effect_click_uses_its_release_not_the_next_press() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        s.ui.canvas_mode = CanvasMode::Effect;
        Arc::make_mut(&mut edit_mut(&mut s).doc).layers[0].effect = EffectKind::Flow.effect();
        frame(&ctx, &render, &mut s, vec![]);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![
                movement([0.2, 0.2]),
                press([0.2, 0.2]),
                release([0.2, 0.2]),
                movement([0.7, 0.7]),
                press([0.7, 0.7]),
            ],
        );
        assert_eq!(s.ui.path.len(), 1);
        assert!(
            (egui::vec2(s.ui.path[0][0], s.ui.path[0][1]) - egui::vec2(0.2, 0.2)).length() < 1e-5
        );
        frame(&ctx, &render, &mut s, vec![release([0.7, 0.7])]);
        assert_eq!(s.ui.path.len(), 2);
        assert!(
            (egui::vec2(s.ui.path[1][0], s.ui.path[1][1]) - egui::vec2(0.7, 0.7)).length() < 1e-5
        );
    }

    #[test]
    fn actual_canvas_old_terminal_keeps_the_next_pan_or_zoom() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let modes = [
            (egui::PointerButton::Primary, false),
            (egui::PointerButton::Middle, false),
            #[cfg(windows)]
            (egui::PointerButton::Primary, true),
        ];
        for (button_kind, scrub) in modes {
            for cancel in [false, true] {
                #[cfg(windows)]
                crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
                let ctx = egui::Context::default();
                let control_ctx = egui::Context::default();
                let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
                let mut control = fixture(&render, &control_ctx, manual(), Tool::Brush);
                let modifiers = if scrub {
                    egui::Modifiers::CTRL
                } else {
                    egui::Modifiers::NONE
                };
                let edge = |uv, down| {
                    let mut event = button(uv, down, button_kind);
                    if let egui::Event::PointerButton { modifiers: m, .. } = &mut event {
                        *m = modifiers;
                    }
                    event
                };
                for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                    if button_kind == egui::PointerButton::Primary {
                        let modifiers = if scrub {
                            egui::Modifiers::CTRL
                        } else {
                            egui::Modifiers::NONE
                        };
                        frame(
                            ctx,
                            &render,
                            s,
                            vec![key(egui::Key::Space, modifiers).remove(0)],
                        );
                    }
                    frame(
                        ctx,
                        &render,
                        s,
                        vec![movement([0.2, 0.3]), edge([0.2, 0.3], true)],
                    );
                    frame(ctx, &render, s, vec![movement([0.3, 0.4])]);
                    assert!(s.ui.view_drag.is_some());
                }
                let terminal = if cancel {
                    egui::Event::PointerButtonReleased {
                        button: button_kind,
                        modifiers,
                    }
                } else {
                    edge([0.3, 0.4], false)
                };
                frame(
                    &ctx,
                    &render,
                    &mut s,
                    vec![
                        terminal.clone(),
                        movement([0.5, 0.5]),
                        edge([0.5, 0.5], true),
                    ],
                );
                frame(&control_ctx, &render, &mut control, vec![terminal]);
                frame(
                    &control_ctx,
                    &render,
                    &mut control,
                    vec![movement([0.5, 0.5]), edge([0.5, 0.5], true)],
                );
                assert!(
                    s.ui.view_drag.is_some(),
                    "{button_kind:?} scrub={scrub} cancel={cancel}"
                );
                let before_pan = s.ui.pan;
                let before_zoom = s.ui.zoom;
                for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                    frame(ctx, &render, s, vec![movement([0.6, 0.65])]);
                    assert!(s.ui.view_drag.is_some());
                    frame(ctx, &render, s, vec![edge([0.6, 0.65], false)]);
                    assert!(s.ui.view_drag.is_none());
                    assert!(edit(s).stroke.is_none());
                    assert!(alpha(edit(s)).iter().all(|&v| v == 0));
                }
                assert!((s.ui.pan - control.ui.pan).length() < 1e-4);
                assert!((s.ui.zoom - control.ui.zoom).abs() < 1e-5);
                if scrub {
                    assert!(s.ui.zoom > before_zoom);
                } else {
                    assert!((s.ui.pan - before_pan).length() > 1.);
                }
            }
        }
    }

    #[cfg(windows)]
    fn assert_rebound_view_hold_physical_twins(scrub: bool, enter: bool) {
        use crate::key_input::{
            PhysicalKeySlot, SyntheticKeyCommand, SyntheticModifiers,
            SyntheticNavigationKey as Native,
        };
        use crate::keymap::{Chord, KeyAction, KeyName, Keymap};
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let twins = if enter {
            [
                (
                    "Enter",
                    KeyName::Enter,
                    Native::Enter,
                    PhysicalKeySlot::new(0x0D, false),
                ),
                (
                    "NumpadEnter",
                    KeyName::NumpadEnter,
                    Native::NumpadEnter,
                    PhysicalKeySlot::new(0x0D, true),
                ),
            ]
        } else {
            [
                (
                    "2",
                    KeyName::Num2,
                    Native::Num2,
                    PhysicalKeySlot::new(0x32, false),
                ),
                (
                    "Numpad2",
                    KeyName::Numpad2,
                    Native::Numpad2,
                    PhysicalKeySlot::new(0x62, false),
                ),
            ]
        };
        let logical = if enter {
            egui::Key::Enter
        } else {
            egui::Key::Num2
        };
        let modifiers = if scrub {
            egui::Modifiers::CTRL
        } else {
            egui::Modifiers::NONE
        };
        for &(binding, name, _, _) in &twins {
            let binding = if scrub {
                format!("Ctrl+{binding}")
            } else {
                binding.into()
            };
            let (pan_binding, scrub_binding) = if scrub {
                ("none", binding.as_str())
            } else {
                (binding.as_str(), "none")
            };
            let keymap = Keymap::from_ini_str(&format!(
                "[LocalAdjust]\nLaSpacePan = {pan_binding}\nLaScrubZoomHold = {scrub_binding}\n"
            ));
            let action = if scrub {
                KeyAction::LaScrubZoomHold
            } else {
                KeyAction::LaSpacePan
            };
            assert_eq!(
                keymap.effective_chords(action),
                [Chord::new(scrub, false, false, name)]
            );
            for &(_, physical_name, physical, slot) in &twins {
                // Both edge positions have the same frame-level native hold.
                // The folded egui Key must neither create nor overwrite it.
                for logical_first in [false, true] {
                    crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
                    let now = Instant::now();
                    crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::down(
                        now,
                        physical,
                        SyntheticModifiers {
                            ctrl: scrub,
                            ..Default::default()
                        },
                    ));
                    crate::key_input::advance_test_synthetic_input(now);
                    crate::key_input::set_test_frame_for_viewport(
                        egui::ViewportId::ROOT,
                        Vec::new(),
                    );
                    if enter {
                        crate::key_input::set_test_return_key_state(
                            egui::ViewportId::ROOT,
                            physical_name == KeyName::Enter,
                            physical_name == KeyName::NumpadEnter,
                        );
                    }
                    assert!(crate::key_input::physical_key_down(slot));
                    for &(_, _, _, other) in &twins {
                        assert_eq!(crate::key_input::physical_key_down(other), other == slot);
                    }
                    let ctx = egui::Context::default();
                    let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
                    let mut down = press([0.3, 0.3]);
                    let mut up = release([0.7, 0.6]);
                    for event in [&mut down, &mut up] {
                        if let egui::Event::PointerButton { modifiers: m, .. } = event {
                            *m = modifiers;
                        }
                    }
                    let folded = key(logical, modifiers).remove(0);
                    let mut events = vec![movement([0.3, 0.3])];
                    events.extend(if logical_first {
                        [folded, down]
                    } else {
                        [down, folded]
                    });
                    let run = |s: &mut Session, mut events: Vec<egui::Event>| {
                        events.insert(0, egui::Event::ModifiersChanged(modifiers));
                        frame_input_with_keymap(
                            &ctx,
                            &render,
                            s,
                            egui::RawInput {
                                focused: true,
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(1280., 800.),
                                )),
                                events,
                                ..Default::default()
                            },
                            &keymap,
                        );
                    };
                    run(&mut s, events);
                    let expected = name == physical_name;
                    assert_eq!(
                        s.ui.view_drag.is_some(),
                        expected,
                        "binding={binding} physical={physical_name:?} logical_first={logical_first}"
                    );
                    assert_eq!(edit(&s).stroke.is_some(), !expected);
                    if expected {
                        assert_eq!(matches!(s.ui.view_drag, Some(ViewDrag::Zoom { .. })), scrub);
                    }
                    run(&mut s, vec![movement([0.7, 0.6]), up]);
                    assert!(s.ui.view_drag.is_none());
                    assert!(edit(&s).stroke.is_none());
                    assert_eq!(alpha(edit(&s)).iter().any(|&a| a != 0), !expected);
                    if expected {
                        if scrub {
                            assert!(s.ui.zoom > 1.);
                        } else {
                            assert!(s.ui.pan.length() > 1.);
                        }
                    } else {
                        assert_eq!(s.ui.pan, egui::Vec2::ZERO);
                        assert_eq!(s.ui.zoom, 1.);
                    }
                    let e = edit_mut(&mut s);
                    assert_eq!(e.history.undo(&mut e.doc), !expected);
                    assert!(!e.history.undo(&mut e.doc));
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn actual_canvas_rebound_pan_distinguishes_top_row_and_keypad_digits() {
        assert_rebound_view_hold_physical_twins(false, false);
    }
    #[cfg(windows)]
    #[test]
    fn actual_canvas_rebound_scrub_distinguishes_top_row_and_keypad_digits() {
        assert_rebound_view_hold_physical_twins(true, false);
    }
    #[cfg(windows)]
    #[test]
    fn actual_canvas_rebound_pan_distinguishes_main_and_keypad_enter() {
        assert_rebound_view_hold_physical_twins(false, true);
    }

    #[derive(Clone, Copy, Debug)]
    enum ViewBeforeStroke {
        MiddlePan,
        SpacePan,
        WheelZoom,
        WheelAfterPress,
    }

    fn screen_button(pos: egui::Pos2, down: bool, button: egui::PointerButton) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed: down,
            modifiers: egui::Modifiers::NONE,
        }
    }
    fn wheel_points(delta: f32) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., delta),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }
    }
    fn assert_view_and_press_batches(change: ViewBeforeStroke) {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for tool in [Tool::Brush, Tool::Lasso, Tool::Rect] {
            #[cfg(windows)]
            crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
            let ctx = egui::Context::default();
            let control_ctx = egui::Context::default();
            let mut s = fixture(&render, &ctx, manual(), tool);
            let mut control = fixture(&render, &control_ctx, manual(), tool);
            let zoom = if matches!(change, ViewBeforeStroke::WheelAfterPress) {
                1.
            } else {
                0.5
            };
            s.ui.zoom = zoom;
            control.ui.zoom = zoom;
            let before = CanvasTransform::fit(area().shrink(8.), [64, 48], zoom, egui::Vec2::ZERO);
            let pan = egui::vec2(120., 0.);
            let (after_zoom, after_pan) = match change {
                ViewBeforeStroke::MiddlePan | ViewBeforeStroke::SpacePan => (zoom, pan),
                ViewBeforeStroke::WheelZoom => (1., egui::Vec2::ZERO),
                ViewBeforeStroke::WheelAfterPress => (0.5, egui::Vec2::ZERO),
            };
            let after = CanvasTransform::fit(area().shrink(8.), [64, 48], after_zoom, after_pan);
            let start = if matches!(change, ViewBeforeStroke::WheelAfterPress) {
                let p = before.point([0.85, 0.2]);
                assert!(
                    after.inverse(p).is_none(),
                    "later wheel must not reject an earlier press"
                );
                p
            } else {
                let p = after.point([0.85, 0.2]);
                assert!(
                    before.inverse(p).is_none(),
                    "fixture must start outside the old image"
                );
                assert!(after.inverse(p).is_some());
                p
            };
            assert!(area().contains(start));
            let center = before.rect().center();
            let pan_button = if matches!(change, ViewBeforeStroke::MiddlePan) {
                egui::PointerButton::Middle
            } else {
                egui::PointerButton::Primary
            };
            for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                frame(ctx, &render, s, vec![egui::Event::PointerMoved(center)]);
                if matches!(change, ViewBeforeStroke::SpacePan) {
                    frame(
                        ctx,
                        &render,
                        s,
                        vec![key(egui::Key::Space, egui::Modifiers::NONE).remove(0)],
                    );
                }
                if matches!(
                    change,
                    ViewBeforeStroke::MiddlePan | ViewBeforeStroke::SpacePan
                ) {
                    frame(
                        ctx,
                        &render,
                        s,
                        vec![screen_button(center, true, pan_button)],
                    );
                    assert!(s.ui.view_drag.is_some());
                }
            }
            if matches!(change, ViewBeforeStroke::SpacePan) {
                // The fake physical keyboard is process-global: finish both
                // moves while held, then release the hold in its own frame.
                for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                    frame(
                        ctx,
                        &render,
                        s,
                        vec![egui::Event::PointerMoved(center + pan)],
                    );
                }
                for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                    frame(
                        ctx,
                        &render,
                        s,
                        vec![key(egui::Key::Space, egui::Modifiers::NONE).remove(1)],
                    );
                }
            }
            let press_events = vec![
                egui::Event::PointerMoved(start),
                screen_button(start, true, egui::PointerButton::Primary),
            ];
            let view_events = match change {
                ViewBeforeStroke::MiddlePan | ViewBeforeStroke::SpacePan => {
                    let end = center + pan;
                    vec![
                        egui::Event::PointerMoved(end),
                        screen_button(end, false, pan_button),
                    ]
                }
                ViewBeforeStroke::WheelZoom => vec![wheel_points(std::f32::consts::LN_2 / 0.002)],
                ViewBeforeStroke::WheelAfterPress => {
                    vec![wheel_points(-std::f32::consts::LN_2 / 0.002)]
                }
            };
            let batches = if matches!(change, ViewBeforeStroke::WheelAfterPress) {
                [press_events, view_events]
            } else {
                [view_events, press_events]
            };
            frame(
                &ctx,
                &render,
                &mut s,
                batches.iter().flatten().cloned().collect(),
            );
            for events in batches {
                frame(&control_ctx, &render, &mut control, events);
            }
            assert!(
                edit(&s).stroke.is_some(),
                "{change:?} {tool:?}: current transform accepts press and capture"
            );
            assert!(s.ui.view_drag.is_none());
            assert!((s.ui.zoom - control.ui.zoom).abs() < 1e-5);
            assert!((s.ui.pan - control.ui.pan).length() < 1e-5);
            for (ctx, s) in [(&ctx, &mut s), (&control_ctx, &mut control)] {
                let middle = after.point([0.6, 0.5]);
                frame(ctx, &render, s, vec![egui::Event::PointerMoved(middle)]);
                assert!(edit(s).stroke.is_some());
                let end = after.point([0.9, 0.8]);
                frame(
                    ctx,
                    &render,
                    s,
                    vec![
                        egui::Event::PointerMoved(end),
                        screen_button(end, false, egui::PointerButton::Primary),
                    ],
                );
                assert!(edit(s).stroke.is_none());
            }
            assert_eq!(
                edit(&s).doc,
                edit(&control).doc,
                "{change:?} {tool:?}: whole document"
            );
            assert_eq!(
                alpha(edit(&s)),
                alpha(edit(&control)),
                "{change:?} {tool:?}: evaluated mask"
            );
            assert!(alpha(edit(&s)).iter().any(|&a| a != 0));
            let mut counts = Vec::new();
            for s in [&mut s, &mut control] {
                let e = edit_mut(s);
                let mut count = 0;
                while e.history.undo(&mut e.doc) {
                    count += 1;
                }
                counts.push(count);
                assert!(alpha(e).iter().all(|&a| a == 0));
            }
            assert_eq!(
                counts,
                [1, 1],
                "{change:?} {tool:?}: one stroke and no view history"
            );
        }
    }

    #[test]
    fn actual_canvas_middle_pan_then_press_uses_current_image_and_capture() {
        assert_view_and_press_batches(ViewBeforeStroke::MiddlePan);
    }
    #[test]
    fn actual_canvas_space_pan_then_press_uses_current_image_and_capture() {
        assert_view_and_press_batches(ViewBeforeStroke::SpacePan);
    }
    #[test]
    fn actual_canvas_wheel_zoom_then_press_matches_separate_frames() {
        assert_view_and_press_batches(ViewBeforeStroke::WheelZoom);
    }
    #[test]
    fn actual_canvas_press_before_wheel_zoom_keeps_its_original_admission() {
        assert_view_and_press_batches(ViewBeforeStroke::WheelAfterPress);
    }

    #[test]
    fn actual_canvas_press_outside_moved_image_never_captures_a_later_move() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for batched in [false, true] {
            let ctx = egui::Context::default();
            let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
            s.ui.zoom = 0.5;
            let before = CanvasTransform::fit(area().shrink(8.), [64, 48], 0.5, egui::Vec2::ZERO);
            let after =
                CanvasTransform::fit(area().shrink(8.), [64, 48], 0.5, egui::vec2(120., 0.));
            let center = before.rect().center();
            frame(
                &ctx,
                &render,
                &mut s,
                vec![
                    egui::Event::PointerMoved(center),
                    screen_button(center, true, egui::PointerButton::Middle),
                ],
            );
            let start = before.point([0.1, 0.3]);
            assert!(after.inverse(start).is_none());
            let change = vec![
                egui::Event::PointerMoved(center + egui::vec2(120., 0.)),
                screen_button(
                    center + egui::vec2(120., 0.),
                    false,
                    egui::PointerButton::Middle,
                ),
            ];
            let press = vec![
                egui::Event::PointerMoved(start),
                screen_button(start, true, egui::PointerButton::Primary),
            ];
            if batched {
                frame(&ctx, &render, &mut s, [change, press].concat());
            } else {
                frame(&ctx, &render, &mut s, change);
                frame(&ctx, &render, &mut s, press);
            }
            assert!(edit(&s).stroke.is_none());
            let end = after.point([0.6, 0.6]);
            frame(
                &ctx,
                &render,
                &mut s,
                vec![
                    egui::Event::PointerMoved(end),
                    screen_button(end, false, egui::PointerButton::Primary),
                ],
            );
            assert!(alpha(edit(&s)).iter().all(|&a| a == 0));
            let e = edit_mut(&mut s);
            assert!(!e.history.undo(&mut e.doc));
        }
    }

    #[test]
    fn actual_canvas_frame_external_focus_or_button_loss_interrupts_current_payload() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for focus_lost in [false, true] {
            for tool in [Tool::Brush, Tool::Lasso, Tool::Rect] {
                let ctx = egui::Context::default();
                let mut s = fixture(&render, &ctx, manual(), tool);
                frame(
                    &ctx,
                    &render,
                    &mut s,
                    vec![movement([0.2, 0.3]), press([0.2, 0.3])],
                );
                frame(
                    &ctx,
                    &render,
                    &mut s,
                    vec![movement([0.7, 0.3]), movement([0.7, 0.7])],
                );
                assert!(edit(&s).stroke.is_some());
                if !focus_lost {
                    // Model an externally withdrawn physical hold, without a
                    // release/focus event or a fabricated release coordinate.
                    ctx.input_mut(|i| i.pointer = Default::default());
                }
                frame_input(
                    &ctx,
                    &render,
                    &mut s,
                    egui::RawInput {
                        focused: !focus_lost,
                        ..Default::default()
                    },
                );
                assert!(
                    edit(&s).stroke.is_none(),
                    "{tool:?} focus_lost={focus_lost}"
                );
                let LocalMask::RasterVector(mask) = &edit(&s).doc.layers[0].mask.source else {
                    panic!()
                };
                assert!(mask.shapes.is_empty());
                assert_eq!(mask.alpha.iter().any(|&a| a != 0.), tool == Tool::Brush);
            }
        }
    }

    #[test]
    fn actual_canvas_unions_all_moves_before_one_dirty_upload() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![
                movement([0.1, 0.2]),
                press([0.1, 0.2]),
                movement([0.3, 0.3]),
                movement([0.5, 0.6]),
                movement([0.8, 0.7]),
                release([0.8, 0.7]),
            ],
        );
        let e = edit(&s);
        assert_eq!(e.synced_rects.len(), 1);
        assert!(e.synced_rects[0].width > 40);
        let p = &e.pending_previews[&SlotId::Layer(1)].1;
        assert_eq!(read_alpha(&render, p), alpha(e));
    }

    #[test]
    fn actual_canvas_space_pan_uses_press_origin_and_stops_when_chord_is_released() {
        let _input = crate::key_input::lock_test_input();
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        frame(&ctx, &render, &mut s, vec![movement([0.1, 0.1])]);
        let mut space = key(egui::Key::Space, egui::Modifiers::NONE);
        frame(&ctx, &render, &mut s, vec![space.remove(0)]);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.6, 0.5]), press([0.6, 0.5])],
        );
        assert_eq!(s.ui.pan, egui::Vec2::ZERO);
        assert!(edit(&s).stroke.is_none());
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.7, 0.7]), release([0.7, 0.7])],
        );
        let expected = transform().point([0.7, 0.7]) - transform().point([0.6, 0.5]);
        assert!((s.ui.pan - expected).length() < 1e-3);
        assert!(s.ui.view_drag.is_none());
        frame(&ctx, &render, &mut s, vec![space.remove(0)]);
        let mut space = key(egui::Key::Space, egui::Modifiers::NONE);
        frame(&ctx, &render, &mut s, vec![space.remove(0)]);
        frame(&ctx, &render, &mut s, vec![press([0.4, 0.4])]);
        let before = s.ui.pan;
        frame(&ctx, &render, &mut s, vec![space.remove(0)]);
        frame(&ctx, &render, &mut s, vec![movement([0.8, 0.8])]);
        assert_eq!(s.ui.pan, before);
        assert!(edit(&s).stroke.is_none());
        frame(&ctx, &render, &mut s, vec![release([0.8, 0.8])]);
        assert!(s.ui.view_drag.is_none());
        assert!(alpha(edit(&s)).iter().all(|&v| v == 0));
    }

    #[test]
    fn actual_modal_same_frame_space_pan_and_release_never_arms_playback() {
        let _input = crate::key_input::lock_test_input();
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
        let mut canvas_rect = screen;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let row = ui
                    .spacing()
                    .interact_size
                    .y
                    .max(ui.text_style_height(&egui::TextStyle::Heading));
                canvas_rect = ModalLayout::new(screen, row, ui.spacing().item_spacing.y).canvas;
                draw_session_with_input(
                    ui.ctx(),
                    &mut s,
                    Instant::now(),
                    &crate::keymap::Keymap::default(),
                    Some(&render),
                    false,
                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                )
                .unwrap();
            },
        )
        .drop_without_applying_deltas();
        let start = canvas_views(
            &ctx,
            canvas_rect,
            s.ui.aspect.ratio(edit(&s).doc.work_size) > 1.,
        )
        .0
        .center();
        let end = start + egui::vec2(60., 30.);
        let events = vec![
            egui::Event::PointerMoved(start),
            egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerMoved(end),
            egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        // The released transport dispatches Press -> Move -> final Move ->
        // Release even in one frame (app/canvas_gesture.rs). Held Space owns
        // every sample; this is a real pan, not a short playback press.
        for events in [
            vec![key(egui::Key::Space, egui::Modifiers::NONE).remove(0)],
            events,
            vec![key(egui::Key::Space, egui::Modifiers::NONE).remove(1)],
        ] {
            space_level(&events);
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    crate::keyboard_input::cache_keyboard_owner(
                        ui.ctx(),
                        crate::keyboard_input::KeyboardOwner::Modal,
                    );
                    draw_session_with_input(
                        ui.ctx(),
                        &mut s,
                        Instant::now(),
                        &crate::keymap::Keymap::default(),
                        Some(&render),
                        false,
                        crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                    )
                    .unwrap();
                },
            )
            .drop_without_applying_deltas();
        }
        assert!((s.ui.pan - egui::vec2(60., 30.)).length() < 1e-3);
        assert!(s.ui.short_space.is_none());
        assert!(matches!(s.ui.playback, Playback::Paused(_)));
        assert!(alpha(edit(&s)).iter().all(|&v| v == 0));
    }

    #[test]
    fn actual_canvas_preview_starts_from_before_and_nonstroke_edits_retire_it() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut mask = manual();
        mask.inverted = true;
        if let LocalMask::RasterVector(m) = &mut mask.source {
            m.alpha_mut()[4 * 64 + 55] = 0.75;
        }
        let mut s = fixture(&render, &ctx, mask, Tool::Brush);
        drag(&ctx, &render, &mut s);
        assert_eq!(
            read_alpha(&render, &edit(&s).pending_previews[&SlotId::Layer(1)].1),
            alpha(edit(&s))
        );
        let old = Arc::downgrade(&edit(&s).pending_previews[&SlotId::Layer(1)].1);
        // This is the same adoption seam used by bucket, polygon, inversion and AI.
        let mut next = (*edit(&s).doc).clone();
        next.layers[0].mask.inverted = false;
        edit_mut(&mut s).adopt(next, false).unwrap();
        assert!(edit(&s).pending_previews.is_empty());
        assert!(edit(&s).preview.stroke_previews().next().is_none());
        assert!(old.upgrade().is_none());
        frame(
            &ctx,
            &render,
            &mut s,
            vec![
                movement([0.15, 0.75]),
                press([0.15, 0.75]),
                release([0.15, 0.75]),
            ],
        );
        assert_eq!(
            read_alpha(&render, &edit(&s).pending_previews[&SlotId::Layer(1)].1),
            alpha(edit(&s))
        );
        // A second stroke before any worker result must preserve both older regions.
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.8, 0.2]), press([0.8, 0.2]), release([0.8, 0.2])],
        );
        assert_eq!(
            read_alpha(&render, &edit(&s).pending_previews[&SlotId::Layer(1)].1),
            alpha(edit(&s))
        );
    }

    #[test]
    fn actual_canvas_preview_keeps_before_feather_outside_the_dirty_rectangle() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut mask = manual();
        mask.feather_px = 3.;
        if let LocalMask::RasterVector(m) = &mut mask.source {
            for y in 4..10 {
                for x in 45..51 {
                    m.alpha_mut()[y * 64 + x] = 1.;
                }
            }
        }
        let mut s = fixture(&render, &ctx, mask, Tool::Brush);
        let before = local_adjust_core::evaluate_mask(
            edit(&s).mask_image.as_ref().as_ref(),
            &edit(&s).doc.layers[0].mask.as_spec(),
        )
        .unwrap();
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.2, 0.7]), press([0.2, 0.7])],
        );
        let e = edit(&s);
        let stroke = e.stroke.as_ref().unwrap();
        let rect = e.synced_rects[0];
        let dirty = local_adjust_core::evaluate_mask_before_expand_rect(
            e.mask_image.as_ref().as_ref(),
            &stroke.work.layers[0].mask.as_spec(),
            rect,
        )
        .unwrap();
        let actual = read_alpha(&render, stroke.stroke_preview.as_ref().unwrap());
        for y in 0..48 {
            for x in 0..64 {
                let expected = if x >= rect.x
                    && x < rect.x + rect.width
                    && y >= rect.y
                    && y < rect.y + rect.height
                {
                    dirty[(y - rect.y) * rect.width + x - rect.x]
                } else {
                    before[y * 64 + x]
                };
                assert_eq!(
                    actual[y * 64 + x],
                    (expected.clamp(0., 1.) * 255.).round() as u8,
                    "{x},{y}"
                );
            }
        }
    }

    #[test]
    fn actual_canvas_preview_accounting_and_escape_drop_only_live_work() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        drag(&ctx, &render, &mut s);
        assert_eq!(edit(&s).stroke_vram_bytes(), 64 * 48);
        let previous = Arc::downgrade(&edit(&s).pending_previews[&SlotId::Layer(1)].1);
        frame(
            &ctx,
            &render,
            &mut s,
            vec![movement([0.8, 0.2]), press([0.8, 0.2])],
        );
        let live = Arc::downgrade(
            edit(&s)
                .stroke
                .as_ref()
                .unwrap()
                .stroke_preview
                .as_ref()
                .unwrap(),
        );
        assert_eq!(edit(&s).stroke_vram_bytes(), 2 * 64 * 48);
        frame(
            &ctx,
            &render,
            &mut s,
            key(egui::Key::Escape, egui::Modifiers::NONE),
        );
        assert!(live.upgrade().is_none());
        assert!(previous.upgrade().is_some());
        assert_eq!(edit(&s).stroke_vram_bytes(), 64 * 48);
        // Count textures retained solely by the draw owner, without double-counting aliases.
        edit_mut(&mut s).pending_previews.clear();
        assert_eq!(edit(&s).stroke_vram_bytes(), 64 * 48);
        edit_mut(&mut s).refresh_previews();
        assert_eq!(edit(&s).stroke_vram_bytes(), 0);
        assert!(previous.upgrade().is_none());
    }

    #[test]
    fn actual_canvas_undo_redo_reconciles_selected_slot_and_transient_ui() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        let mut next = (*edit(&s).doc).clone();
        let mut layer = next.layers[0].clone();
        layer.id = 99;
        next.layers.push(layer);
        edit_mut(&mut s).adopt(next, false).unwrap();
        s.ui.selected_layer = Some(99);
        s.ui.mask.selected_shape = Some(5);
        s.ui.mask.polygon = vec![[2., 2.], [4., 4.]];
        s.ui.path.push([0.2, 0.2]);
        frame(
            &ctx,
            &render,
            &mut s,
            key(egui::Key::Z, egui::Modifiers::CTRL),
        );
        assert_eq!(s.ui.selected_layer, Some(1));
        assert_eq!(s.ui.canvas_mode, CanvasMode::Effect);
        assert!(s.ui.mask.polygon.is_empty());
        assert!(s.ui.mask.selected_shape.is_none());
        assert!(s.ui.path.is_empty());
        frame(
            &ctx,
            &render,
            &mut s,
            key(egui::Key::Y, egui::Modifiers::CTRL),
        );
        assert_eq!(edit(&s).doc.layers.len(), 2);
        assert!(s.ui.mask.polygon.is_empty());
        assert!(s.ui.mask.selected_shape.is_none());
    }

    #[test]
    fn successful_mask_job_clears_previous_cancel_or_failure_notice() {
        let render = render_state();
        let ctx = egui::Context::default();
        let mut s = fixture(&render, &ctx, manual(), Tool::Brush);
        edit_mut(&mut s).notice = "previous failure".into();
        let LoopAnimPhase::Editing(edit) = std::mem::replace(
            &mut s.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ) else {
            panic!()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(LocalMask::Full)).unwrap();
        s.phase = LoopAnimPhase::MaskJobPending {
            kind: MaskJobKind::Regions,
            history: jobs::MaskJobHistory::Record,
            job: jobs::MaskJob::controlled(rx, Arc::new(std::sync::atomic::AtomicBool::new(false))),
            lease: None,
            edit,
            slot: SlotId::Layer(1),
        };
        assert!(s.poll_mask_job().is_none());
        assert!(self::edit(&s).notice.is_empty());
    }
}
