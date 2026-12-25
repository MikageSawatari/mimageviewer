use super::*;

// Observe the same submissions that are handed to egui_wgpu, including their
// view and phase (Callback's boxed payload is intentionally opaque to callers).
#[derive(Clone, Default)]
struct ViewTrace {
    pass: u64,
    views: Vec<(CanvasView, f32)>,
}
pub(super) fn record_view(ctx: &egui::Context, view: CanvasView, phase: f32) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        let trace =
            data.get_temp_mut_or_default::<ViewTrace>(egui::Id::unique("mask_progress_views"));
        if trace.pass != pass {
            trace.pass = pass;
            trace.views.clear();
        }
        trace.views.push((view, phase));
    });
}

pub(super) fn recorded_views(ctx: &egui::Context) -> Vec<(CanvasView, f32)> {
    ctx.data(|data| data.get_temp::<ViewTrace>(egui::Id::unique("mask_progress_views")))
        .unwrap_or_default()
        .views
}

mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;
    use crate::test_ui::scroll_layout::{ScrollGutter, ScrollLayout};
    use crate::ui_helpers::panel_slider::{
        PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
    };
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::sync::{atomic::AtomicBool, mpsc};
    use std::time::Duration;

    const NOTICE: &str = "残しておくお知らせ";
    struct Driver {
        session: Session,
        now: Instant,
        request: Option<MaskJobRequest>,
        layout: Option<ModalLayout>,
        sliders: Vec<PanelSliderRecord>,
        // Graphics are drained when the pass ends: capture them inside it.
        texts: Vec<egui::epaint::TextShape>,
        callbacks: usize,
        popup_drawn: bool,
    }
    type Harness = egui_kittest::Harness<'static, Driver>;

    fn edit(s: &Session) -> &Editing {
        match &s.phase {
            LoopAnimPhase::Editing(edit) | LoopAnimPhase::MaskJobPending { edit, .. } => edit,
            _ => panic!("unexpected phase"),
        }
    }
    fn job(s: &Session) -> &MaskJob {
        let LoopAnimPhase::MaskJobPending { job, .. } = &s.phase else {
            panic!("pending")
        };
        job
    }
    fn pending(
        s: &mut Session,
        kind: MaskJobKind,
    ) -> mpsc::Sender<Result<local_adjust_core::LocalMask, String>> {
        let LoopAnimPhase::Editing(edit) = std::mem::replace(
            &mut s.phase,
            LoopAnimPhase::Loading(Loading::Failed(String::new())),
        ) else {
            panic!("editing")
        };
        let (tx, rx) = mpsc::channel();
        s.phase = LoopAnimPhase::MaskJobPending {
            edit,
            kind,
            history: MaskJobHistory::Record,
            slot: SlotId::Layer(1),
            lease: None,
            job: MaskJob::controlled(rx, Arc::new(AtomicBool::new(false))),
        };
        tx
    }
    fn harness(
        render: &egui_wgpu::RenderState,
        kind: MaskJobKind,
        size: egui::Vec2,
        scale: f32,
    ) -> Harness {
        harness_with_step_dt(render, kind, size, scale, 0.25)
    }
    fn harness_with_step_dt(
        render: &egui_wgpu::RenderState,
        kind: MaskJobKind,
        size: egui::Vec2,
        scale: f32,
        step_dt: f32,
    ) -> Harness {
        harness_for_slot(render, kind, size, scale, step_dt, false)
    }
    fn harness_for_slot(
        render: &egui_wgpu::RenderState,
        kind: MaskJobKind,
        size: egui::Vec2,
        scale: f32,
        step_dt: f32,
        freeze: bool,
    ) -> Harness {
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let ctx = egui::Context::default();
        let mut doc = super::super::tests::document();
        doc.work_size = [64, 48];
        doc.basis.composed_size = doc.work_size;
        doc.layers.truncate(1);
        doc.layers[0].name = "対象".into();
        doc.layers[0].effect = EffectKind::Ripple.effect();
        doc.layers[0].mask.source = match kind {
            MaskJobKind::Subject => {
                local_adjust_core::LocalMask::Subject(local_adjust_core::SubjectMask::empty(64, 48))
            }
            MaskJobKind::Regions => local_adjust_core::LocalMask::Segmentation(
                local_adjust_core::RegionMask::empty(64, 48),
            ),
        };
        if freeze {
            doc.freeze = Some(doc.layers[0].mask.clone());
            doc.layers.clear();
        }
        let mut state = super::super::tests::state();
        if freeze {
            state.selected_layer = None;
        }
        let mut edit = editing(
            render,
            &ctx,
            doc,
            egui::ColorImage::filled([64, 48], egui::Color32::from_rgb(31, 117, 201)),
        );
        edit.notice = NOTICE.into();
        let s = Session {
            phase: LoopAnimPhase::Editing(edit),
            ui: state,
            underlay: [0; 3],
            uploaded_frame: None,
            autosave: None,
            origin: LoopAnimOrigin::New,
            export_options: Default::default(),
        };
        // Fresh font/mesh renderer per harness, sharing the callbacks' GPU device.
        let mut paint_state = render.clone();
        paint_state.renderer =
            Arc::new(egui::epaint::mutex::RwLock::new(egui_wgpu::Renderer::new(
                &render.device,
                render.target_format,
                egui_wgpu::RendererOptions::PREDICTABLE,
            )));
        let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(paint_state);
        let render = render.clone();
        crate::test_ui::builder()
            .renderer(renderer)
            .with_step_dt(step_dt)
            .with_size(size)
            .with_pixels_per_point(scale)
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::keyboard_input::install_pass_input_ownership_policy(ctx);
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            })
            .build_ui_state(
                move |ui, d: &mut Driver| {
                    let row = ui
                        .spacing()
                        .interact_size
                        .y
                        .max(ui.text_style_height(&egui::TextStyle::Heading));
                    d.layout = Some(ModalLayout::new(
                        ui.ctx().content_rect(),
                        row,
                        ui.spacing().item_spacing.y,
                    ));
                    begin_panel_slider_recording();
                    let (close, request, action) = draw_session_with_input(
                        ui.ctx(),
                        &mut d.session,
                        d.now,
                        &crate::keymap::Keymap::default(),
                        Some(&render),
                        true,
                        crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                    )
                    .unwrap();
                    assert!(!close);
                    assert!(matches!(action, ModalAction::None));
                    d.request = request;
                    d.sliders = take_panel_slider_records();
                    d.texts = super::super::tests::modal_text_shapes(ui.ctx());
                    d.callbacks = callback_count(ui.ctx());
                    d.popup_drawn = ui.ctx().any_popup_open();
                },
                Driver {
                    session: s,
                    now: Instant::now(),
                    request: None,
                    layout: None,
                    sliders: Vec::new(),
                    texts: Vec::new(),
                    callbacks: 0,
                    popup_drawn: false,
                },
            )
    }
    fn trace(h: &Harness) -> Vec<(CanvasView, f32)> {
        h.ctx
            .data(|data| data.get_temp::<ViewTrace>(egui::Id::unique("mask_progress_views")))
            .unwrap()
            .views
    }
    fn callback_count(ctx: &egui::Context) -> usize {
        fn count(shape: &egui::Shape) -> usize {
            match shape {
                egui::Shape::Callback(_) => 1,
                egui::Shape::Vec(v) => v.iter().map(count).sum(),
                _ => 0,
            }
        }
        ctx.graphics(|g| {
            g.get(modal_layer())
                .unwrap()
                .all_entries()
                .map(|s| count(&s.shape))
                .sum()
        })
    }
    fn assert_two_views(h: &Harness) {
        let trace = trace(h);
        assert_eq!(
            trace.iter().map(|v| v.0).collect::<Vec<_>>(),
            [CanvasView::Edit, CanvasView::Preview]
        );
        assert_eq!(h.state().callbacks, 2);
        // Pending work retains the operation heading; only input is disabled.
        let session = &h.state().session;
        let heading = editing_heading(&edit(session).doc, &session.ui);
        assert!(h.state().texts.iter().any(|t| t.galley.job.text == heading));
        assert!(
            h.state()
                .texts
                .clone()
                .iter()
                .any(|t| t.galley.job.text == "プレビュー")
        );
    }
    fn pointer(h: &mut Harness, p: egui::Pos2, down: bool) {
        h.event(egui::Event::PointerMoved(p));
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: down,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(1);
    }
    fn click(h: &mut Harness, p: egui::Pos2) {
        pointer(h, p, true);
        pointer(h, p, false);
    }
    fn wheel(h: &mut Harness, p: egui::Pos2, shift: bool) {
        h.event(egui::Event::PointerMoved(p));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., -80.),
            modifiers: if shift {
                egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::NONE
            },
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(2);
    }
    fn assert_unchanged(s: &Session, doc: &Arc<LoopAnimDoc>, ui: &LoopAnimUiState) {
        assert_eq!(&edit(s).doc, doc);
        assert_eq!(s.ui.selected_layer, ui.selected_layer);
        assert_eq!(s.ui.canvas_mode, ui.canvas_mode);
        assert_eq!(s.ui.mask.radius, ui.mask.radius);
        assert_eq!(s.ui.mask.tool, ui.mask.tool);
        assert_eq!(s.ui.mask.target, ui.mask.target);
        assert_eq!(
            s.ui.mask.region_color_tolerance,
            ui.mask.region_color_tolerance
        );
        assert_eq!(s.ui.mask.region_min_area, ui.mask.region_min_area);
        assert_eq!(s.ui.aspect, ui.aspect);
        assert_eq!(s.ui.zoom, ui.zoom);
        assert_eq!(s.ui.pan, ui.pan);
        assert_eq!(s.ui.path, ui.path);
        match (&s.ui.playback, &ui.playback) {
            (Playback::Paused(a), Playback::Paused(b)) => assert_eq!(a, b),
            (
                Playback::Playing {
                    started: a,
                    position: p,
                },
                Playback::Playing {
                    started: b,
                    position: q,
                },
            ) => {
                assert_eq!(a, b);
                assert_eq!(p, q);
            }
            _ => panic!("playback changed"),
        }
        assert!(edit(s).stroke.is_none());
        assert!(s.ui.view_drag.is_none() && s.ui.ripple_drag.is_none());
    }
    fn scroll(h: &Harness) -> ScrollLayout {
        h.ctx
            .data(|data| {
                data.get_temp::<(ScrollLayout, egui::Rect, ScrollGutter)>(egui::Id::unique(
                    "loop_anim_panel_scroll_layout",
                ))
            })
            .unwrap()
            .0
    }

    fn line_notch() -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0., -1.),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }
    }

    // Harness::event processes each queued event in a separate frame. These
    // regressions require the entire ordered batch in ONE RawInput delivery.
    fn release_with_canvas_batch(h: &mut Harness, button: egui::Pos2) {
        let layout = h.state().layout.unwrap();
        let s = &h.state().session;
        let (canvas, _) = canvas_views(
            &h.ctx,
            layout.canvas,
            s.ui.aspect.ratio(edit(s).doc.work_size) > 1.,
        );
        let p = canvas.center();
        assert!(h.input_mut().events.is_empty());
        h.input_mut().events.extend([
            egui::Event::PointerMoved(button),
            egui::Event::PointerButton {
                pos: button,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            line_notch(),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0., 1.),
                modifiers: egui::Modifiers::SHIFT,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ]);
        h.step();
    }

    #[test]
    fn mask_progress_button_acceptance_rejects_same_frame_canvas_batch() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for kind in [MaskJobKind::Subject, MaskJobKind::Regions] {
            let mut h = harness(&render, kind, egui::vec2(1280., 2400.), 1.);
            h.state_mut().session.ui.canvas_mode = CanvasMode::Range;
            h.state_mut().session.ui.mask.target =
                crate::app::LocalAdjustMaskEditTarget::OverrideAdd;
            h.run_steps(3);
            let label = if kind == MaskJobKind::Subject {
                "被写体を選ぶ"
            } else {
                "領域を分ける"
            };
            let p = h.get_by_label(label).rect().center();
            pointer(&mut h, p, true);
            let before = h.state().session.ui.clone();
            let doc = edit(&h.state().session).doc.clone();
            release_with_canvas_batch(&mut h, p);
            assert_eq!(h.state().request, Some(MaskJobRequest::new(kind)));
            assert_unchanged(&h.state().session, &doc, &before);
            assert_two_views(&h);
            let _tx = pending(&mut h.state_mut().session, kind);
            h.step();
            assert!(h.state().request.is_none());
        }
    }

    #[test]
    fn mask_progress_preset_acceptance_rejects_same_frame_canvas_batch() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut h = harness(&render, MaskJobKind::Subject, egui::vec2(1093., 614.), 1.);
        h.run_steps(3);
        let p = h.get_by_label("プリセット").rect().center();
        click(&mut h, p);
        h.run_steps(3);
        let preset = crate::loop_anim::presets::PresetKind::Breath;
        let p = h.get_by_label(preset.label()).rect().center();
        pointer(&mut h, p, true);
        let mut expected_ui = h.state().session.ui.clone();
        let expected = crate::loop_anim::presets::apply_preset(
            &edit(&h.state().session).doc,
            preset,
            expected_ui.aspect,
        )
        .unwrap();
        expected_ui.selected_layer = expected.selected_layer;
        expected_ui.canvas_mode = CanvasMode::Effect;
        expected_ui.mask.target = crate::app::LocalAdjustMaskEditTarget::None;
        expected_ui.path.clear();
        release_with_canvas_batch(&mut h, p);
        assert_eq!(h.state().request, Some(MaskJobRequest::preset_subject()));
        assert_unchanged(&h.state().session, &Arc::new(expected.doc), &expected_ui);
        assert_two_views(&h);
        let _tx = pending(&mut h.state_mut().session, MaskJobKind::Subject);
        h.step();
        assert!(h.state().request.is_none());
    }

    #[test]
    fn mask_progress_line_tail_is_discarded_before_return_but_new_notch_scrolls() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut h = harness_with_step_dt(
            &render,
            MaskJobKind::Regions,
            egui::vec2(1093., 614.),
            1.,
            1. / 60.,
        );
        h.run_steps(3);
        let before = scroll(&h);
        assert!(before.content.y > before.inner.height());
        let tx = pending(&mut h.state_mut().session, MaskJobKind::Regions);
        h.input_mut().events.extend([
            egui::Event::PointerMoved(before.inner.center()),
            line_notch(),
        ]);
        h.step();
        assert_eq!(scroll(&h).offset, before.offset);
        // Finish immediately; do not let the smoothing tail expire on its own.
        tx.send(Err("controlled failure".into())).unwrap();
        assert!(h.state_mut().session.poll_mask_job().is_some());
        for _ in 0..6 {
            h.step();
            assert_eq!(scroll(&h).offset, before.offset);
        }
        h.input_mut().events.push(line_notch());
        h.step();
        let first = scroll(&h).offset.y;
        assert!(
            first > before.offset.y,
            "fresh input after return must work"
        );
        h.run_steps(3);
        assert!(
            scroll(&h).offset.y > first,
            "positive control: live Line smoothing tail"
        );
    }

    #[test]
    fn mask_progress_return_first_pass_preserves_new_line_notch() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for with_tail in [false, true] {
            let mut h = harness_with_step_dt(
                &render,
                MaskJobKind::Regions,
                egui::vec2(1093., 614.),
                1.,
                1. / 60.,
            );
            h.run_steps(3);
            let before = scroll(&h);
            assert!(before.content.y > before.inner.height());
            let tx = pending(&mut h.state_mut().session, MaskJobKind::Regions);
            h.input_mut()
                .events
                .push(egui::Event::PointerMoved(before.inner.center()));
            if with_tail {
                h.input_mut().events.push(line_notch());
            }
            h.step();
            assert_eq!(scroll(&h).offset, before.offset);
            tx.send(Err("controlled failure".into())).unwrap();
            assert!(h.state_mut().session.poll_mask_job().is_some());
            assert!(matches!(h.state().session.phase, LoopAnimPhase::Editing(_)));
            // No idle pass between returning and the new owner's first notch.
            // Use RawInput directly so the delivery is this very next pass.
            assert!(h.input_mut().events.is_empty());
            h.input_mut().events.push(line_notch());
            h.step();
            assert!(
                scroll(&h).offset.y > before.offset.y,
                "first-pass notch after return was lost, previous tail={with_tail}"
            );
        }
    }

    #[test]
    fn mask_progress_closes_retained_popup_and_first_escape_cancels() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for label in ["プリセット", "縦横比"] {
            for escape_on_entry in [false, true] {
                let mut h = harness(&render, MaskJobKind::Subject, egui::vec2(1093., 614.), 1.);
                h.run_steps(3);
                let p = if label == "縦横比" {
                    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
                        .rect()
                        .center()
                } else {
                    h.get_by_label(label).rect().center()
                };
                click(&mut h, p);
                h.run_steps(3);
                assert!(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_some());
                assert!(h.state().popup_drawn);
                let _tx = pending(&mut h.state_mut().session, MaskJobKind::Subject);
                if escape_on_entry {
                    h.input_mut().events.push(egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: Some(egui::Key::Escape),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                h.step();
                assert!(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_none());
                assert!(
                    !h.state().popup_drawn,
                    "disabled controls must not draw a popup Area"
                );
                let option = if label == "プリセット" {
                    crate::loop_anim::presets::PresetKind::Breath.label()
                } else {
                    AspectRatio::Square.label()
                };
                assert!(h.query_all_by_label(option).next().is_none());
                if !escape_on_entry {
                    assert!(!job(&h.state().session).cancelled());
                    h.key_press(egui::Key::Escape);
                    h.run_steps(1);
                }
                assert!(job(&h.state().session).cancelled());
            }
        }
    }

    #[test]
    fn mask_progress_pending_and_accepting_frame_submit_two_views() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for kind in [MaskJobKind::Subject, MaskJobKind::Regions] {
            let mut h = harness(&render, kind, egui::vec2(1280., 2400.), 1.);
            h.run_steps(3);
            let label = if kind == MaskJobKind::Subject {
                "被写体を選ぶ"
            } else {
                "領域を分ける"
            };
            let p = h.get_by_label(label).rect().center();
            pointer(&mut h, p, true);
            pointer(&mut h, p, false);
            assert_eq!(h.state().request.unwrap().kind, kind);
            assert_two_views(&h); // draw_session has accepted, App has not installed phase yet
            let tx = pending(&mut h.state_mut().session, kind);
            let started = h.state().now;
            h.state_mut().session.ui.playback = Playback::Playing {
                started,
                position: 0.125,
            };
            h.run_steps(1);
            assert_two_views(&h);
            assert!(h.get_by_label(label).accesskit_node().is_disabled());
            let first = trace(&h)[1].1;
            h.state_mut().now += Duration::from_millis(500);
            h.run_steps(1);
            assert_two_views(&h);
            assert_ne!(first, trace(&h)[1].1, "preview keeps playing while modal");
            assert!(!job(&h.state().session).cancelled());
            drop(tx);
        }
    }

    #[test]
    fn mask_progress_canvas_panel_and_footer_reject_edits() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for playing in [false, true] {
            let mut h = harness(&render, MaskJobKind::Regions, egui::vec2(1280., 2400.), 1.);
            let LoopAnimPhase::Editing(editing_state) = &mut h.state_mut().session.phase else {
                panic!("editing")
            };
            let doc = Arc::make_mut(&mut editing_state.doc);
            let mut other = doc.layers[0].clone();
            other.id = 2;
            other.name = "別の効果".into();
            doc.layers.push(other);
            // Disabled footer also discards its unconditional camera/aspect sync.
            doc.camera = Some(CameraMotion::new(AspectRatio::Portrait));
            let started = h.state().now;
            if playing {
                h.state_mut().session.ui.playback = Playback::Playing {
                    started,
                    position: 0.25,
                };
            }
            h.state_mut().session.ui.canvas_mode = CanvasMode::Range;
            let tx = pending(&mut h.state_mut().session, MaskJobKind::Regions);
            h.run_steps(3);
            let before = h.state().session.ui.clone();
            let doc = edit(&h.state().session).doc.clone();
            let layout = h.state().layout.unwrap();
            let (edit_rect, preview_rect) = canvas_views(&h.ctx, layout.canvas, true);
            for p in [edit_rect.center(), preview_rect.center()] {
                pointer(&mut h, p, true);
                h.event(egui::Event::PointerMoved(p + egui::vec2(20., 12.)));
                h.run_steps(1);
                pointer(&mut h, p + egui::vec2(20., 12.), false);
                wheel(&mut h, p, false);
                wheel(&mut h, p, true);
                assert_unchanged(&h.state().session, &doc, &before);
            }
            for label in [
                "プリセット",
                "領域を分ける",
                "対象",
                "別の効果",
                "画面で中心を置く",
                "画面で範囲を描く",
                if playing { "停止" } else { "再生" },
                "縦横比",
                "書き出し...",
                "作業をリセット",
            ] {
                let nodes: Vec<_> = h.get_all_by_label(label).collect();
                assert!(!nodes.is_empty(), "missing disabled control: {label}");
                let points: Vec<_> = nodes.iter().map(|n| n.rect().center()).collect();
                assert!(
                    nodes.iter().all(|n| n.accesskit_node().is_disabled()),
                    "{label}"
                );
                drop(nodes);
                for p in points {
                    click(&mut h, p);
                }
                assert_unchanged(&h.state().session, &doc, &before);
            }
            assert!(!h.state().sliders.is_empty());
            let rails: Vec<_> = h.state().sliders.iter().map(|r| r.rail_rect).collect();
            for rail in rails {
                pointer(&mut h, rail.left_center(), true);
                h.event(egui::Event::PointerMoved(rail.right_center()));
                h.run_steps(1);
                pointer(&mut h, rail.right_center(), false);
            }
            h.key_press(egui::Key::Space);
            h.run_steps(2);
            assert_unchanged(&h.state().session, &doc, &before);
            assert!(!job(&h.state().session).cancelled());
            assert!(h.query_all_by_label("×").next().is_none());
            drop(tx);
        }
    }

    #[test]
    fn mask_progress_preset_accepting_frame_submits_two_views() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut h = harness(&render, MaskJobKind::Subject, egui::vec2(1093., 614.), 1.);
        h.run_steps(3);
        let p = h.get_by_label("プリセット").rect().center();
        click(&mut h, p);
        h.run_steps(3);
        let p = h
            .get_by_label(crate::loop_anim::presets::PresetKind::Breath.label())
            .rect()
            .center();
        click(&mut h, p);
        let request = h.state().request.expect("preset mask request");
        assert_eq!(request.kind, MaskJobKind::Subject);
        assert_eq!(request.history, MaskJobHistory::ExtendPreset);
        assert_two_views(&h);
        assert!(edit(&h.state().session).stroke.is_none());
    }

    #[test]
    fn mask_progress_status_prioritizes_progress_fits_band_and_cancels() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for scale in [1., 2.] {
            for kind in [MaskJobKind::Subject, MaskJobKind::Regions] {
                let mut h = harness(
                    &render,
                    kind,
                    egui::vec2(1093. / scale, 614. / scale),
                    scale,
                );
                h.run_steps(3);
                let status_before = h.state().layout.unwrap().status;
                assert!(
                    h.state()
                        .texts
                        .clone()
                        .iter()
                        .any(|t| t.galley.job.text == NOTICE)
                );
                let tx = pending(&mut h.state_mut().session, kind);
                h.run_steps(3);
                // Area fades in: geometry and colours are checked after animation_time.
                h.run_steps(40);
                let band = h.state().layout.unwrap().status;
                assert_eq!(band, status_before);
                assert_eq!(band.width(), 326.);
                let spinners: Vec<_> = h
                    .get_all_by_role(egui::accesskit::Role::ProgressIndicator)
                    .collect();
                assert_eq!(spinners.len(), 1);
                assert!(band.expand(0.01).contains_rect(spinners[0].rect()));
                drop(spinners);
                let cancel = h.get_by_label("キャンセル");
                assert!(band.expand(0.01).contains_rect(cancel.rect()));
                let p = cancel.rect().center();
                for expected in [kind.label(), "処理が終わるのを待っています…"] {
                    let texts = h.state().texts.clone();
                    assert!(!texts.iter().any(|t| t.galley.job.text == NOTICE));
                    let t = texts
                        .iter()
                        .find(|t| t.galley.job.text == expected)
                        .expect("progress text");
                    assert!(
                        band.expand(0.01)
                            .contains_rect(egui::Rect::from_min_size(t.pos, t.galley.size()))
                    );
                    let t = texts
                        .iter()
                        .find(|t| t.galley.job.text == "キャンセル")
                        .unwrap();
                    assert!(
                        band.expand(0.01)
                            .contains_rect(egui::Rect::from_min_size(t.pos, t.galley.size()))
                    );
                    if expected == kind.label() {
                        click(&mut h, p);
                        h.run_steps(2);
                    }
                }
                assert!(job(&h.state().session).cancelled());
                assert!(h.get_by_label("キャンセル").accesskit_node().is_disabled());
                assert_eq!(edit(&h.state().session).notice, NOTICE);
                drop(tx);
            }
        }
    }

    #[test]
    fn mask_progress_escape_cancels_without_closing() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut h = harness(&render, MaskJobKind::Subject, egui::vec2(1093., 614.), 1.);
        let tx = pending(&mut h.state_mut().session, MaskJobKind::Subject);
        h.run_steps(3);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(job(&h.state().session).cancelled());
        assert!(h.get_by_label("キャンセル").accesskit_node().is_disabled());
        drop(tx);
    }

    #[test]
    fn mask_progress_scroll_position_survives_pending_and_return() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut h = harness(&render, MaskJobKind::Regions, egui::vec2(1093., 614.), 1.);
        h.run_steps(3);
        let p = scroll(&h).inner.center();
        for _ in 0..3 {
            wheel(&mut h, p, false);
        }
        h.run_steps(40);
        let before = scroll(&h);
        assert!(
            before.offset.y > 0.,
            "positive control: panel really scrolled"
        );
        let tx = pending(&mut h.state_mut().session, MaskJobKind::Regions);
        h.run_steps(3);
        assert_eq!(scroll(&h).offset, before.offset);
        assert_eq!(scroll(&h).inner, before.inner);
        wheel(&mut h, p, false);
        h.run_steps(40);
        assert_eq!(scroll(&h).offset, before.offset, "only cancel/Esc accepted");
        tx.send(Err("controlled failure".into())).unwrap();
        assert!(h.state_mut().session.poll_mask_job().is_some());
        h.run_steps(3);
        assert_eq!(scroll(&h).offset, before.offset);
    }

    #[test]
    fn mask_job_actions_stay_inside_selected_settings_group() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        for freeze in [false, true] {
            for kind in [MaskJobKind::Subject, MaskJobKind::Regions] {
                let mut h =
                    harness_for_slot(&render, kind, egui::vec2(1280., 2400.), 1., 0.25, freeze);
                h.run_steps(3);
                let group = h
                    .ctx
                    .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_settings_rect")))
                    .unwrap();
                let label = if kind == MaskJobKind::Subject {
                    "被写体を選ぶ"
                } else {
                    "領域を分ける"
                };
                let button = h.get_by_label(label).rect();
                assert!(group.contains_rect(button), "{label}, freeze={freeze}");
                assert!(button.bottom() < h.get_by_label("反転").rect().top());
                if kind == MaskJobKind::Regions {
                    for label in ["領域の色差の許容値", "領域の最小面積"] {
                        let nodes = h.get_all_by_label(label).collect::<Vec<_>>();
                        assert!(!nodes.is_empty());
                        assert!(nodes.iter().all(|n| group.contains_rect(n.rect())));
                    }
                }
                pointer(&mut h, button.center(), true);
                pointer(&mut h, button.center(), false);
                assert_eq!(h.state().request, Some(MaskJobRequest::new(kind)));
            }
        }
    }

    #[test]
    fn loop_anim_subject_mask_actions_inside_settings_dark() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let mut h = harness(&render, MaskJobKind::Subject, egui::vec2(1093., 900.), 1.);
        h.run_steps(3);
        let group = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_settings_rect")))
            .unwrap();
        assert!(group.contains_rect(h.get_by_label("被写体を選ぶ").rect()));
        h.snapshot("loop_anim_subject_mask_actions_inside_settings_dark");
    }

    #[test]
    fn mask_progress_snapshot_pending_notice_dark() {
        let render = render_state();
        let mut h = harness(&render, MaskJobKind::Subject, egui::vec2(1093., 614.), 1.);
        let tx = pending(&mut h.state_mut().session, MaskJobKind::Subject);
        h.run_steps(45);
        assert_two_views(&h);
        h.snapshot("loop_anim_mask_progress_pending_notice_dark");
        drop(tx);
    }
}
