use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

fn fixture(content: bool) -> LoopAnimDoc {
    let mut doc = super::tests::document();
    doc.layers.clear();
    doc.work_size = [8, 8];
    doc.basis.composed_size = [8, 8];
    let mut raster = local_adjust_core::RasterVectorMask::empty(8, 8);
    if content {
        raster.alpha_mut()[0] = 1.;
    }
    doc.freeze = Some(AnimMask {
        source: local_adjust_core::LocalMask::RasterVector(raster),
        ..Default::default()
    });
    doc.camera = Some(CameraMotion {
        aspect: AspectRatio::Source,
        start: CameraPose::default(),
        middle: CameraPose {
            zoom: if content { 1. / 0.9 } else { 1. },
            center: [0.5, 0.5],
        },
    });
    doc
}

#[test]
fn clear_fixed_extreme_camera_parameters_save_at_noncentral_positions() {
    for (size, aspect) in [
        ([2560, 1], AspectRatio::Portrait),
        ([1, 2560], AspectRatio::Wide),
        ([1200, 800], AspectRatio::Square),
    ] {
        for center in [[0., 0.5], [1., 0.5], [0.5, 0.], [0.5, 1.], [0.2, 0.8]] {
            let mut doc = fixture(false);
            doc.work_size = size;
            doc.basis.composed_size = size;
            doc.freeze = None;
            doc.camera = Some(CameraMotion {
                aspect,
                start: CameraPose::new(1., center).constrained(size, aspect),
                middle: CameraPose::new(1.1, center).constrained(size, aspect),
            });
            for pose in [doc.camera.unwrap().start, doc.camera.unwrap().middle] {
                let rect = camera_frame(size, aspect, pose);
                assert!(rect.min.into_iter().all(|v| v >= 0.));
                assert!(rect.max.into_iter().all(|v| v <= 1.));
            }
            doc.validate().unwrap();
            let json = doc.to_draft_json().unwrap();
            assert_eq!(
                LoopAnimDoc::from_draft_json(&json, doc.source.clone()).unwrap(),
                doc
            );
        }
    }
}

#[test]
fn clear_fixed_recipe_and_draft_restore_camera_owned_aspect_over_runtime_preference() {
    let mut doc = fixture(false);
    // Source and Wide are geometrically indistinguishable here. Only the
    // explicitly persisted aspect can recover the author's Wide selection.
    doc.work_size = [1600, 900];
    doc.basis.composed_size = doc.work_size;
    doc.freeze = None;
    doc.camera = Some(CameraMotion::new(AspectRatio::Wide));
    let draft =
        LoopAnimDoc::from_draft_json(&doc.to_draft_json().unwrap(), doc.source.clone()).unwrap();
    let export = LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Wide);
    let recipe = LoopAnimRecipe {
        v: 1,
        doc,
        export: export.clone(),
    };
    let reopened = LoopAnimRecipe::from_json(&recipe.to_json().unwrap()).unwrap();
    let mut conflicting = export;
    conflicting.aspect = AspectRatio::Source;
    assert_eq!(
        exporting::fit_options(&draft, conflicting.clone()).aspect,
        AspectRatio::Wide
    );
    assert_eq!(
        exporting::fit_options(&reopened.doc, conflicting).aspect,
        AspectRatio::Wide
    );
    assert_eq!(reopened.doc.camera.unwrap().aspect, AspectRatio::Wide);
    assert_eq!(reopened.doc.camera.unwrap().start, CameraPose::default());
}

mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;
    use crate::loop_anim::{
        autosave::LoopAnimAutosave, draft_writer::LoopAnimDraftProcessOwner, store,
    };

    #[derive(Debug)]
    struct InputFrameTrace {
        frame: u64,
        pass: u64,
        release_input: bool,
        undo_input: bool,
        revision_before: u64,
        revision_after: u64,
        releases: Vec<super::super::canvas_input::TestRelease>,
    }

    struct Driver {
        app: crate::app::AppTestEnvForTest,
        close: bool,
        consumed_space: bool,
        now: Instant,
        poll_jobs: bool,
        discard_after_canvas: bool,
        input_trace: Option<Vec<InputFrameTrace>>,
    }
    type Harness = egui_kittest::Harness<'static, Driver>;

    fn reset_confirmation_fixture(light: bool) -> Harness {
        let render = render_state();
        let mut h = harness(&render, fixture(true));
        crate::os_theme::apply_resolved(
            &h.ctx,
            if light {
                crate::os_theme::ResolvedTheme::Light
            } else {
                crate::os_theme::ResolvedTheme::Dark
            },
        );
        h.run_steps(3);
        click(&mut h, "作業をリセット");
        h.run_steps(4);
        h
    }

    #[test]
    fn reset_confirmation_preserves_two_views_and_blocks_background() {
        let mut h = reset_confirmation_fixture(false);
        let views = super::super::mask_progress_tests::recorded_views(&h.ctx);
        assert_eq!(
            views.iter().map(|(view, _)| *view).collect::<Vec<_>>(),
            [CanvasView::Edit, CanvasView::Preview]
        );
        let rect = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_confirmation_rect")))
            .unwrap();
        assert!(rect.center().distance(h.ctx.content_rect().center()) < 4.);
        for label in [
            "作業をリセットします。ループアニメーションの画面を閉じるまでは、「元に戻す」でリセットの前に戻せます。",
            "リセット",
            "キャンセル",
        ] {
            assert!(rect.contains_rect(h.get_by_label(label).rect()));
        }
        let doc = edit(h.state()).doc.clone();
        let state = session(h.state()).ui.clone();
        for label in ["動かさない範囲を使用", "作業をリセット", "書き出し..."]
        {
            assert!(h.get_by_label(label).accesskit_node().is_disabled());
            let pos = h.get_by_label(label).rect().center();
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                h.run_steps(1);
            }
        }
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: egui::pos2(30., 150.),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(1);
        }
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        h.key_press(egui::Key::Space);
        h.run_steps(3);
        assert!(h.state().consumed_space);
        assert!(matches!(
            session(h.state()).phase,
            LoopAnimPhase::ConfirmReset(_)
        ));
        assert_eq!(*edit(h.state()).doc, *doc);
        let after = &session(h.state()).ui;
        assert_eq!(
            (
                after.selected_layer,
                after.canvas_mode,
                after.zoom,
                after.pan,
                &after.path
            ),
            (
                state.selected_layer,
                state.canvas_mode,
                state.zoom,
                state.pan,
                &state.path
            )
        );
        click(&mut h, "キャンセル");
        assert!(matches!(
            session(h.state()).phase,
            LoopAnimPhase::Editing(_)
        ));
    }

    #[test]
    fn loop_anim_confirm_reset_dark() {
        let mut h = reset_confirmation_fixture(false);
        h.snapshot("loop_anim_confirm_reset_dark");
    }

    #[test]
    fn loop_anim_confirm_reset_light() {
        let mut h = reset_confirmation_fixture(true);
        h.snapshot("loop_anim_confirm_reset_light");
    }
    fn harness(render: &egui_wgpu::RenderState, doc: LoopAnimDoc) -> Harness {
        let mut app = super::super::tests::app();
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let ctx = egui::Context::default();
        let mut ui = super::super::tests::state();
        ui.camera_settings_open = true;
        ui.selected_layer = None;
        app.loop_anim = Some(LoopAnimSession(Box::new(Session {
            underlay: doc.underlay,
            phase: LoopAnimPhase::Editing(editing(
                render,
                &ctx,
                doc.clone(),
                egui::ColorImage::new(
                    doc.work_size.map(|v| v as usize),
                    vec![egui::Color32::WHITE; (doc.work_size[0] * doc.work_size[1]) as usize],
                ),
            )),
            ui,
            uploaded_frame: None,
            autosave: None,
            origin: LoopAnimOrigin::New,
            export_options: Default::default(),
        })));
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
            .with_step_dt(1.0 / 60.0)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093., 614.))
            .build_ui_state(
                move |ui, d: &mut Driver| {
                    // App normally establishes this owner for every pass.
                    // This fixture calls draw_session directly, like canvas_tests::frame,
                    // so it must supply the same gate before any KeyHold is read.
                    crate::keyboard_input::cache_keyboard_owner(
                        ui.ctx(),
                        crate::keyboard_input::KeyboardOwner::Modal,
                    );
                    let space = ui.input(|i| {
                        i.events.iter().any(|e| {
                            matches!(
                                e,
                                egui::Event::Key {
                                    key: egui::Key::Space,
                                    ..
                                }
                            )
                        })
                    });
                    d.now += std::time::Duration::from_secs_f64(1.0 / 60.0);
                    let mut s = d.app.loop_anim.take().unwrap();
                    let trace_input = d.input_trace.is_some();
                    let (release_input, undo_input, revision_before) = if trace_input {
                        super::super::canvas_input::begin_test_releases(ui.ctx());
                        let flags = ui.input(|i| {
                            (
                                i.events.iter().any(|e| {
                                    matches!(
                                        e,
                                        egui::Event::PointerButton {
                                            button: egui::PointerButton::Primary,
                                            pressed: false,
                                            ..
                                        }
                                    )
                                }),
                                i.events.iter().any(|e| {
                                    matches!(e, egui::Event::Key {
                                key: egui::Key::Z, pressed: true, modifiers, .. } if modifiers.ctrl)
                                }),
                            )
                        });
                        let LoopAnimPhase::Editing(e) = &s.0.phase else {
                            panic!("input trace requires Editing")
                        };
                        (flags.0, flags.1, e.revision)
                    } else {
                        (false, false, 0)
                    };
                    if d.poll_jobs {
                        if let LoopAnimPhase::Editing(e) = &mut s.0.phase {
                            e.poll(ui.ctx(), &render, &mut s.0.uploaded_frame).unwrap();
                        }
                    }
                    let keymap = d.app.keymap.clone();
                    let (close, job, action) = draw_session_with_palette(
                        ui.ctx(),
                        &mut s.0,
                        d.now,
                        &keymap,
                        Some(&render),
                        false,
                        crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                        Some(&mut d.app.local_adjust_mask_color_preset),
                    )
                    .unwrap();
                    if let Some(trace) = &mut d.input_trace {
                        let LoopAnimPhase::Editing(e) = &s.0.phase else {
                            panic!("input trace requires Editing")
                        };
                        trace.push(InputFrameTrace {
                            frame: ui.ctx().cumulative_frame_nr(),
                            pass: ui.ctx().cumulative_pass_nr(),
                            release_input,
                            undo_input,
                            revision_before,
                            revision_after: e.revision,
                            releases: super::super::canvas_input::take_test_releases(ui.ctx()),
                        });
                    }
                    if std::mem::take(&mut d.discard_after_canvas) {
                        ui.ctx().request_discard(
                            "test: observe dispatched release across layout passes",
                        );
                    }
                    assert!(job.is_none());
                    d.close |= close;
                    d.consumed_space |= space
                        && !ui.input(|i| {
                            i.events.iter().any(|e| {
                                matches!(
                                    e,
                                    egui::Event::Key {
                                        key: egui::Key::Space,
                                        ..
                                    }
                                )
                            })
                        });
                    d.app
                        .apply_loop_anim_modal_action(&mut s.0, action, ui.ctx());
                    if d.poll_jobs {
                        d.app.handle_loop_anim_export_dialog(&mut s.0, ui.ctx());
                    }
                    d.app.loop_anim = Some(s);
                },
                Driver {
                    app,
                    close: false,
                    consumed_space: false,
                    now: Instant::now(),
                    poll_jobs: false,
                    discard_after_canvas: false,
                    input_trace: None,
                },
            )
    }
    fn session(d: &Driver) -> &Session {
        &d.app.loop_anim.as_ref().unwrap().0
    }
    fn session_mut(d: &mut Driver) -> &mut Session {
        &mut d.app.loop_anim.as_mut().unwrap().0
    }
    fn edit(d: &Driver) -> &Editing {
        match &session(d).phase {
            LoopAnimPhase::Editing(e) | LoopAnimPhase::ConfirmReset(e) => e,
            _ => panic!("adopted edit"),
        }
    }
    fn edit_mut(d: &mut Driver) -> &mut Editing {
        match &mut session_mut(d).phase {
            LoopAnimPhase::Editing(e) | LoopAnimPhase::ConfirmReset(e) => e,
            _ => panic!("adopted edit"),
        }
    }
    fn click(h: &mut Harness, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(3);
    }

    fn edge(h: &mut Harness, key: egui::Key, down: bool, modifiers: egui::Modifiers) {
        if key == egui::Key::Space {
            h.state_mut().consumed_space = false;
        }
        h.input_mut().events = vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: down,
            repeat: false,
            modifiers,
        }];
        h.run_steps(1);
    }
    fn history(h: &mut Harness, redo: bool) {
        let previous_revision = edit(h.state()).revision;
        edge(
            h,
            egui::Key::Z,
            true,
            if redo {
                egui::Modifiers {
                    ctrl: true,
                    shift: true,
                    ..egui::Modifiers::NONE
                }
            } else {
                egui::Modifiers::CTRL
            },
        );
        edge(h, egui::Key::Z, false, egui::Modifiers::NONE);
        h.run_steps(2);
        let e = edit_mut(h.state_mut());
        if e.revision != previous_revision {
            // Verify the actual shortcut also re-requested the restored doc,
            // rather than only moving the history cursor or updating UI state.
            let deadline = Instant::now() + std::time::Duration::from_secs(30);
            loop {
                if let Some(result) = e.worker.poll(e.revision) {
                    assert_eq!(result.unwrap().revision, e.revision);
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "history derivation did not finish"
                );
                std::thread::yield_now();
            }
        }
    }

    fn aspect(h: &mut Harness, ratio: AspectRatio) {
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "縦横比")
            .click();
        h.run_steps(3);
        click(h, ratio.label());
    }
    fn camera_number(h: &mut Harness, index: usize, text: &str) {
        if let Some(open) = h.query_by_label("カメラ") {
            open.scroll_to_me();
            drop(open);
            h.run_steps(12);
            click(h, "カメラ");
            h.run_steps(12);
        }
        let group = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_camera_rect")))
            .unwrap();
        let node = h
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .filter(|n| group.contains_rect(n.rect()))
            .nth(index)
            .expect("camera numeric editor");
        node.scroll_to_me();
        drop(node);
        h.run_steps(12);
        let group = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_camera_rect")))
            .unwrap();
        let node = h
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .filter(|n| group.contains_rect(n.rect()))
            .nth(index)
            .unwrap();
        let bounds = h
            .ctx
            .data(|d| {
                d.get_temp::<(
                    crate::test_ui::scroll_layout::ScrollLayout,
                    egui::Rect,
                    crate::test_ui::scroll_layout::ScrollGutter,
                )>(egui::Id::unique("loop_anim_panel_scroll_layout"))
            })
            .unwrap()
            .0
            .inner;
        assert!(
            bounds.expand(1.).contains_rect(node.rect()),
            "camera editor must be visible before click"
        );
        node.click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(text.into()));
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    }

    #[test]
    fn shared_app_palette_reaches_next_edit_callback() {
        let render = render_state();
        let mut doc = super::super::tests::document();
        doc.layers.truncate(1);
        let mut h = harness(&render, doc);
        h.set_size(egui::vec2(1093., 900.));
        h.run_steps(3);
        click(&mut h, "流れ");
        h.get_by_label("2").scroll_to_me();
        h.run_steps(12);
        click(&mut h, "2");
        h.run_steps(3);
        let preset = h.state().app.local_adjust_mask_color_preset;
        assert_eq!(preset, crate::app::LocalAdjustMaskColorPreset::ALL[1]);
        let colors = h
            .ctx
            .data(|d| {
                d.get_temp::<crate::app::LocalAdjustMaskPreviewColors>(egui::Id::unique(
                    "loop_overlay_colors",
                ))
            })
            .unwrap();
        assert_eq!(colors.base_rgb, preset.colors().base_rgb);
        assert_eq!(colors.boundary_rgb, preset.colors().boundary_rgb);
    }

    #[test]
    fn settings_remain_exclusive_after_camera_delete_undo_redo() {
        let render = render_state();
        let mut doc = super::super::tests::document();
        doc.layers.truncate(1);
        doc.freeze = Some(initial_freeze(doc.work_size));
        doc.camera = Some(CameraMotion::new(AspectRatio::Source));
        let mut h = harness(&render, doc);
        h.set_size(egui::vec2(1093., 900.));
        h.run_steps(3);
        let check = |h: &Harness| {
            assert_eq!(
                [
                    "「カメラ」の設定",
                    "「流れ」の設定",
                    "「動かさない範囲」の設定"
                ]
                .iter()
                .filter(|label| h.query_by_label(**label).is_some())
                .count(),
                1
            );
        };
        check(&h);
        click(&mut h, "流れ");
        check(&h);
        click(&mut h, "カメラ");
        check(&h);
        click(&mut h, "カメラを削除");
        check(&h);
        history(&mut h, false);
        check(&h);
        history(&mut h, true);
        check(&h);
    }

    #[test]
    fn two_view_first_click_after_effect_button_and_after_line_confirmation() {
        let render = render_state();
        for kind in [EffectKind::Flow, EffectKind::Sway, EffectKind::Ripple] {
            let mut doc = super::super::tests::document();
            doc.layers.truncate(1);
            doc.layers[0].effect = kind.effect();
            doc.layers[0].name = kind.label().into();
            let mut h = harness(&render, doc);
            h.set_size(egui::vec2(1093., 900.));
            h.run_steps(3);
            click(&mut h, kind.label());
            click(&mut h, "画面で範囲を描く");
            click(
                &mut h,
                if kind == EffectKind::Ripple {
                    "画面で中心を置く"
                } else {
                    "画面で線を置く"
                },
            );
            let canvas_click = |h: &mut Harness, uv: egui::Vec2| {
                let paint = h
                    .ctx
                    .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
                    .unwrap();
                let position = paint.min + paint.size() * uv;
                for pressed in [true, false] {
                    h.event(egui::Event::PointerMoved(position));
                    h.event(egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                    h.run_steps(1);
                }
            };
            let centers = match &edit(h.state()).doc.layers[0].effect {
                LoopAnimEffect::Ripple(p) => p.centers.len(),
                _ => 0,
            };
            canvas_click(&mut h, egui::vec2(0.3, 0.3));
            if kind == EffectKind::Ripple {
                let LoopAnimEffect::Ripple(p) = &edit(h.state()).doc.layers[0].effect else {
                    unreachable!()
                };
                assert_eq!(p.centers.len(), centers + 1);
            } else {
                assert_eq!(session(h.state()).ui.path.len(), 1);
                canvas_click(&mut h, egui::vec2(0.65, 0.45));
                click(&mut h, "線を確定");
                assert!(session(h.state()).ui.path.is_empty());
                canvas_click(&mut h, egui::vec2(0.4, 0.6));
                assert_eq!(session(h.state()).ui.path.len(), 1);
            }
        }
    }

    #[test]
    fn line_press_survives_view_changes_and_classifies_duration_and_motion() {
        let render = render_state();
        for case in 0..6 {
            let mut doc = super::super::tests::document();
            doc.layers.truncate(1);
            doc.work_size = [128, 64];
            doc.basis.composed_size = doc.work_size;
            let mut h = harness(&render, doc);
            h.set_size(egui::vec2(1093., 900.));
            h.run_steps(3);
            click(&mut h, "流れ");
            let paint = |h: &Harness| {
                h.ctx
                    .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
                    .unwrap()
            };
            let original = paint(&h);
            let start = if case == 3 {
                egui::pos2(original.left() - 2., original.center().y)
            } else {
                original.min + original.size() * egui::vec2(0.3, 0.3)
            };
            let button = |h: &mut Harness, pos, pressed, which| {
                h.event(egui::Event::PointerMoved(pos));
                h.event(egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: which,
                    modifiers: egui::Modifiers::NONE,
                });
                h.run_steps(1);
            };
            let primary = egui::PointerButton::Primary;
            let middle = egui::PointerButton::Middle;
            let a = original.center();
            if case == 5 {
                // Let the "流れ" button click age out, so A starts a fresh
                // click sequence (otherwise the third release counts as 3).
                h.run_steps(30);
                button(&mut h, a, true, primary);
                button(&mut h, a, false, primary);
            }
            button(&mut h, start, true, primary);
            let mut end = start;
            match case {
                0 => {
                    h.run_steps(62);
                } // one second, with no movement
                1 => {
                    let delta = h.ctx.options(|o| o.input_options.max_click_dist) + 2.;
                    h.event(egui::Event::PointerMoved(start + egui::vec2(delta, 0.)));
                    h.run_steps(1);
                }
                2 | 3 => {
                    h.event(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0., 300.),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    });
                    h.run_steps(1);
                    assert!(session(h.state()).ui.zoom > 1.);
                    end = start + egui::vec2(30., 20.);
                }
                4 => {
                    button(&mut h, start, true, middle);
                    end = start + egui::vec2(30., 20.);
                    h.event(egui::Event::PointerMoved(end));
                    h.run_steps(1);
                    assert!(session(h.state()).ui.pan.length() > 1.);
                }
                5 => end = a + egui::vec2(1., 0.),
                _ => unreachable!(),
            }
            let final_paint = paint(&h);
            button(&mut h, end, false, primary);
            if case == 4 {
                button(&mut h, end, false, middle);
            }
            let path = &session(h.state()).ui.path;
            assert_eq!(
                path.len(),
                if case == 0 || case == 3 {
                    1
                } else if case == 5 {
                    3
                } else {
                    2
                }
            );
            if case == 2 || case == 4 {
                assert!((path[0][0] - 0.3).abs() < 1e-5 && (path[0][1] - 0.3).abs() < 1e-5);
            }
            let uv = (end - final_paint.min) / final_paint.size();
            let last = path.last().unwrap();
            assert!((last[0] - uv.x).abs() < 1e-5 && (last[1] - uv.y).abs() < 1e-5);
            if case == 1 {
                assert_eq!(path[0], path[1]);
            }
            if case == 5 {
                super::super::canvas_input::begin_test_releases(&h.ctx);
                button(&mut h, a, true, primary);
                h.state_mut().discard_after_canvas = true;
                button(&mut h, a, false, primary);
                assert_eq!(
                    super::super::canvas_input::take_test_releases(&h.ctx),
                    [super::super::canvas_input::TestRelease {
                        button: primary,
                        click_count: Some(2),
                        dragged: false,
                    }],
                    "fixture must reproduce egui's cross-drag double-click"
                );
                assert_eq!(
                    session(h.state()).ui.path.len(),
                    4,
                    "drag must separate the two clicks"
                );
                let LoopAnimEffect::Flow(p) = &edit(h.state()).doc.layers[0].effect else {
                    unreachable!()
                };
                assert!(p.paths.is_empty());
                // egui now calls this count 3, but the line's own sequence
                // sees the second click after a drag and must confirm four points.
                button(&mut h, a, true, primary);
                button(&mut h, a, false, primary);
                assert!(session(h.state()).ui.path.is_empty());
                let LoopAnimEffect::Flow(p) = &edit(h.state()).doc.layers[0].effect else {
                    unreachable!()
                };
                assert_eq!(p.paths.len(), 1);
                let start_uv = (start - original.min) / original.size();
                let end_uv = (end - original.min) / original.size();
                let expected = [
                    [0.5, 0.5],
                    [start_uv.x, start_uv.y],
                    [end_uv.x, end_uv.y],
                    [0.5, 0.5],
                ];
                assert_eq!(p.paths[0].len(), expected.len());
                for (actual, expected) in p.paths[0].iter().zip(expected) {
                    assert!(
                        (actual[0] - expected[0]).abs() < 1e-5
                            && (actual[1] - expected[1]).abs() < 1e-5
                    );
                }
            }
        }
    }

    fn line_input_harness(render: &egui_wgpu::RenderState) -> Harness {
        let mut doc = super::super::tests::document();
        doc.layers.truncate(1);
        doc.work_size = [128, 64];
        doc.basis.composed_size = doc.work_size;
        let mut h = harness(render, doc);
        h.set_size(egui::vec2(1093., 900.));
        h.run_steps(3);
        click(&mut h, "流れ");
        h.ctx.options_mut(|o| {
            o.input_options.max_double_click_delay = 0.3;
            o.input_options.max_click_duration = 0.8;
        });
        h
    }

    fn timed_line_clicks(h: &mut Harness, clicks: &[(egui::Pos2, f64, f64)]) {
        // Harness::event queues one frame per event. Write RawInput directly
        // so every press/release below is dispatched in the SAME frame.
        let input = h.input_mut();
        input.time = Some(5.);
        input.input_clock = Some(5.);
        input.events.clear();
        for &(pos, press, release) in clicks {
            for (pressed, time) in [(true, press), (false, release)] {
                input.events.push(egui::Event::PointerButtonTime {
                    button: egui::PointerButton::Primary,
                    pressed,
                    time,
                });
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        h.run_steps(1);
    }

    #[test]
    fn line_clicks_batched_in_one_frame_use_each_release_edge_time() {
        let render = render_state();
        for interval in [1.0, 0.2] {
            let mut h = line_input_harness(&render);
            let paint = h
                .ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
                .unwrap();
            // A distinct existing point makes double-click confirmation valid.
            session_mut(h.state_mut()).ui.path.push([0.2, 0.2]);
            super::super::canvas_input::begin_test_releases(&h.ctx);
            timed_line_clicks(
                &mut h,
                &[
                    (paint.center(), 1., 1.05),
                    (paint.center(), 1. + interval, 1.05 + interval),
                ],
            );
            let releases = super::super::canvas_input::take_test_releases(&h.ctx);
            assert_eq!(releases.len(), 2, "both releases must reach the line owner");
            let LoopAnimEffect::Flow(p) = &edit(h.state()).doc.layers[0].effect else {
                unreachable!()
            };
            if interval > 0.3 {
                assert_eq!(session(h.state()).ui.path.len(), 3);
                assert!(p.paths.is_empty());
            } else {
                assert!(session(h.state()).ui.path.is_empty());
                assert_eq!(p.paths.len(), 1);
                assert_eq!(p.paths[0].len(), 2);
            }
        }
    }

    #[test]
    fn line_long_hold_starts_a_new_click_sequence_even_with_long_double_delay() {
        let render = render_state();
        let mut h = line_input_harness(&render);
        // Windows can allow double-click intervals longer than a click's hold.
        h.ctx
            .options_mut(|o| o.input_options.max_double_click_delay = 2.);
        let pos = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
            .unwrap()
            .center();
        timed_line_clicks(&mut h, &[(pos, 1., 1.05), (pos, 1.1, 2.1)]);
        assert_eq!(session(h.state()).ui.path.len(), 2);
        let click = session(h.state()).ui.line_input.as_ref().unwrap();
        assert!(
            click.time.input.is_some(),
            "hold duration must use edge times too"
        );
        let LoopAnimEffect::Flow(p) = &edit(h.state()).doc.layers[0].effect else {
            unreachable!()
        };
        assert!(p.paths.is_empty());
    }

    #[test]
    fn line_view_operations_break_click_sequence_without_losing_draft_points() {
        let render = render_state();
        for wheel in [true, false] {
            let mut h = line_input_harness(&render);
            let pos = h
                .ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
                .unwrap()
                .center();
            let button = |h: &mut Harness, pos, button, pressed| {
                h.input_mut().events = vec![egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }];
                h.run_steps(1);
            };
            for pressed in [true, false] {
                button(&mut h, pos, egui::PointerButton::Primary, pressed);
            }
            assert!(session(h.state()).ui.line_input.is_some());
            if wheel {
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., 100.),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
                h.run_steps(1);
                assert!(session(h.state()).ui.zoom > 1.);
            } else {
                button(&mut h, pos, egui::PointerButton::Middle, true);
                h.event(egui::Event::PointerMoved(pos + egui::vec2(12., 0.)));
                h.run_steps(1);
                button(
                    &mut h,
                    pos + egui::vec2(12., 0.),
                    egui::PointerButton::Middle,
                    false,
                );
                assert!(session(h.state()).ui.pan.length() > 1.);
            }
            assert!(session(h.state()).ui.line_input.is_none());
            for pressed in [true, false] {
                button(&mut h, pos, egui::PointerButton::Primary, pressed);
            }
            assert_eq!(session(h.state()).ui.path.len(), 2);
            let LoopAnimEffect::Flow(p) = &edit(h.state()).doc.layers[0].effect else {
                unreachable!()
            };
            assert!(p.paths.is_empty());
        }
    }

    #[test]
    fn line_margin_click_does_not_pair_with_nearby_image_click() {
        let render = render_state();
        let mut h = line_input_harness(&render);
        let paint = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
            .unwrap();
        let outside = egui::pos2(paint.left() - 1., paint.center().y);
        let inside = egui::pos2(paint.left() + 1., paint.center().y);
        assert!(outside.distance(inside) < h.ctx.options(|o| o.input_options.max_click_dist));
        timed_line_clicks(&mut h, &[(outside, 1., 1.05), (inside, 1.1, 1.15)]);
        assert_eq!(session(h.state()).ui.path.len(), 1);
        let LoopAnimEffect::Flow(p) = &edit(h.state()).doc.layers[0].effect else {
            unreachable!()
        };
        assert!(p.paths.is_empty());
    }

    #[test]
    fn layer_preset_switches_from_camera_to_new_layer_settings() {
        let render = render_state();
        let mut h = harness(&render, fixture(false));
        h.set_size(egui::vec2(1093., 900.));
        h.run_steps(3);
        assert!(session(h.state()).ui.camera_settings_open);
        click(&mut h, "プリセット");
        click(&mut h, "手描き風の線");
        assert!(!session(h.state()).ui.camera_settings_open);
        let id = session(h.state()).ui.selected_layer.unwrap();
        let name = edit(h.state())
            .doc
            .layers
            .iter()
            .find(|l| l.id == id)
            .unwrap()
            .name
            .clone();
        h.get_by_label(&format!("「{name}」の設定"));
        assert!(h.query_by_label("「カメラ」の設定").is_none());
        click(&mut h, "カメラ");
        click(&mut h, "プリセット");
        click(&mut h, "ゆっくり寄る");
        assert!(session(h.state()).ui.camera_settings_open);
    }

    #[test]
    fn undo_with_same_frame_release_retires_line_and_brush_capture() {
        let render = render_state();
        // Queued events run one frame each. Also cover a genuinely batched line
        // release+Undo. A brush stroke intentionally blocks Undo until release.
        for (brush, batched) in [(false, false), (true, false), (false, true)] {
            let mut doc = super::super::tests::document();
            doc.layers.truncate(1);
            if brush {
                doc.layers[0].mask = initial_freeze(doc.work_size);
            }
            let mut h = harness(&render, doc);
            h.set_size(egui::vec2(1093., 900.));
            h.run_steps(3);
            click(&mut h, "流れ");
            if brush {
                click(&mut h, "画面で範囲を描く");
            }
            let before = edit(h.state()).doc.clone();
            let mut next = (*before).clone();
            next.period_s += 1.;
            edit_mut(h.state_mut()).adopt(next, false).unwrap();
            h.run_steps(2);
            let expected = if brush {
                edit(h.state()).doc.clone()
            } else {
                before
            };
            let pos = h
                .ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
                .unwrap()
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            h.event(egui::Event::PointerMoved(pos));
            h.event(button(true));
            h.run_steps(1);
            assert_eq!(edit(h.state()).stroke.is_some(), brush);
            h.state_mut().input_trace = Some(Vec::new());
            if batched {
                h.input_mut().events = vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    button(false),
                    egui::Event::Key {
                        key: egui::Key::Z,
                        physical_key: Some(egui::Key::Z),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL,
                    },
                    egui::Event::Key {
                        key: egui::Key::Z,
                        physical_key: Some(egui::Key::Z),
                        pressed: false,
                        repeat: false,
                        modifiers: egui::Modifiers::CTRL,
                    },
                ];
            } else {
                h.event(button(false));
                h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::Z);
            }
            if batched {
                h.run_steps(1);
                h.input_mut()
                    .events
                    .push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
                h.run_steps(2);
            } else {
                h.run_steps(3);
            }
            let trace = h.state_mut().input_trace.take().unwrap();
            eprintln!("brush={brush}, batched={batched}: {trace:#?}");
            let applied = trace
                .iter()
                .position(|f| f.undo_input && f.revision_after > f.revision_before)
                .unwrap_or_else(|| {
                    panic!("Undo must be applied: brush={brush}, batched={batched}, {trace:#?}")
                });
            let history = &trace[applied];
            if batched {
                assert!(
                    history.release_input,
                    "release and Undo must enter the same frame: {trace:#?}"
                );
                assert!(
                    trace.iter().all(|f| f.releases.is_empty()),
                    "batched line release must be retired: {trace:#?}"
                );
            } else {
                let released = trace
                    .iter()
                    .position(|f| !f.releases.is_empty())
                    .unwrap_or_else(|| {
                        panic!("queued release must dispatch: brush={brush}, {trace:#?}")
                    });
                assert!(trace[released].release_input, "brush={brush}, {trace:#?}");
                assert!(
                    trace[released].frame < history.frame,
                    "queued release must precede Undo: {trace:#?}"
                );
                assert!(
                    trace[released].pass < history.pass,
                    "brush={brush}, {trace:#?}"
                );
            }
            assert!(
                trace[applied..].iter().all(|f| f.releases.is_empty()),
                "no old release may be dispatched after Undo: brush={brush}, batched={batched}, {trace:#?}"
            );
            // Subsequent pointer movement and idle passes must not resurrect
            // a point or stroke after the history boundary.
            h.event(egui::Event::PointerMoved(pos + egui::vec2(10., 10.)));
            h.run_steps(3);
            assert_eq!(
                edit(h.state()).doc,
                expected,
                "brush={brush}, batched={batched}"
            );
            assert!(
                edit(h.state()).stroke.is_none(),
                "brush={brush}, batched={batched}"
            );
            assert!(
                session(h.state()).ui.path.is_empty(),
                "brush={brush}, batched={batched}"
            );
            assert!(
                session(h.state()).ui.line_input.is_none(),
                "brush={brush}, batched={batched}"
            );
        }
    }

    #[test]
    fn two_view_line_drags_add_only_valid_endpoints_with_capacity_limit() {
        let render = render_state();
        for kind in [EffectKind::Flow, EffectKind::Sway] {
            for case in 0..5 {
                let mut doc = super::super::tests::document();
                doc.layers.truncate(1);
                doc.work_size = [128, 64];
                doc.basis.composed_size = doc.work_size;
                doc.layers[0].effect = kind.effect();
                doc.layers[0].name = kind.label().into();
                let mut h = harness(&render, doc);
                h.set_size(egui::vec2(1093., 900.));
                h.run_steps(3);
                click(&mut h, kind.label());
                let paint = h
                    .ctx
                    .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
                    .unwrap();
                let start = if case == 2 {
                    paint.min - egui::vec2(2., 0.)
                } else {
                    paint.min + paint.size() * egui::vec2(0.3, 0.3)
                };
                let end = match case {
                    0 => {
                        start
                            + egui::vec2(h.ctx.options(|o| o.input_options.max_click_dist) + 2., 0.)
                    }
                    3 => paint.max + egui::vec2(2., 0.),
                    _ => paint.min + paint.size() * egui::vec2(0.7, 0.7),
                };
                if case == 4 {
                    session_mut(h.state_mut()).ui.path =
                        vec![[0.2, 0.2]; limits::MAX_PATH_POINTS - 1];
                }
                let before = edit(h.state()).doc.clone();
                let revision = edit(h.state()).revision;
                let button = |pos, pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                h.event(egui::Event::PointerMoved(start));
                h.event(button(start, true));
                h.run_steps(1);
                h.event(egui::Event::PointerMoved(start.lerp(end, 0.5)));
                h.run_steps(1);
                assert_eq!(
                    session(h.state()).ui.path.len(),
                    if case == 4 {
                        limits::MAX_PATH_POINTS - 1
                    } else {
                        0
                    }
                );
                h.event(egui::Event::PointerMoved(end));
                h.event(button(end, false));
                h.run_steps(1);
                let path = &session(h.state()).ui.path;
                assert_eq!(
                    path.len(),
                    if case == 4 {
                        limits::MAX_PATH_POINTS
                    } else if case == 2 || case == 3 {
                        1
                    } else {
                        2
                    }
                );
                if case != 4 {
                    let valid: Vec<_> = [start, end]
                        .into_iter()
                        .filter_map(|p| {
                            let uv = (p - paint.min) / paint.size();
                            (uv.x >= 0. && uv.x <= 1. && uv.y >= 0. && uv.y <= 1.)
                                .then_some([uv.x, uv.y])
                        })
                        .collect();
                    for (point, expected) in path.iter().zip(valid) {
                        assert!(
                            (point[0] - expected[0]).abs() < 1e-5
                                && (point[1] - expected[1]).abs() < 1e-5
                        );
                    }
                }
                assert_eq!(edit(h.state()).doc, before);
                assert_eq!(edit(h.state()).revision, revision);
                if case == 1 {
                    // A fresh click still appends one; the second click at the
                    // same position finalizes the draft without another point.
                    h.run_steps(30);
                    let pos = paint.center();
                    for count in [1, 2] {
                        h.event(button(pos, true));
                        h.run_steps(1);
                        h.event(button(pos, false));
                        h.run_steps(1);
                        assert_eq!(
                            session(h.state()).ui.path.len(),
                            if count == 1 { 3 } else { 0 }
                        );
                    }
                    // The third nearby click begins a new line, even when egui
                    // reports it as a triple-click in its global history.
                    super::super::canvas_input::begin_test_releases(&h.ctx);
                    h.event(button(pos, true));
                    h.run_steps(1);
                    h.event(button(pos, false));
                    h.run_steps(1);
                    assert_eq!(
                        super::super::canvas_input::take_test_releases(&h.ctx),
                        [super::super::canvas_input::TestRelease {
                            button: egui::PointerButton::Primary,
                            click_count: Some(3),
                            dragged: false
                        }]
                    );
                    assert_eq!(session(h.state()).ui.path.len(), 1);
                }
            }
        }
    }

    #[test]
    fn clear_fixed_initial_camera_parameters_survive_real_aspect_and_slider_input() {
        let render = render_state();
        for (size, target) in [
            ([1200, 800], AspectRatio::Square),
            ([1000, 1000], AspectRatio::FourFive),
        ] {
            let mut doc = fixture(false);
            doc.work_size = size;
            doc.basis.composed_size = size;
            doc.freeze = None;
            doc.camera = None;
            let mut h = harness(&render, doc);
            h.run_steps(3);
            click(&mut h, "カメラを追加");
            aspect(&mut h, target);
            aspect(&mut h, AspectRatio::Source);
            aspect(&mut h, target);
            assert_eq!(edit(h.state()).doc.camera, Some(CameraMotion::new(target)));
            for base in [0, 3] {
                camera_number(&mut h, base, "1.2");
                camera_number(&mut h, base + 1, "0.4");
                camera_number(&mut h, base + 2, "0.45");
                let camera = edit(h.state()).doc.camera.unwrap();
                let pose = if base == 0 {
                    camera.start
                } else {
                    camera.middle
                };
                assert_eq!(pose.zoom, 1.2);
                assert_eq!(pose.center, [0.4, 0.45]);
                validate_camera_ui(h.state());
                camera_number(&mut h, base, "1.0");
                camera_number(&mut h, base + 1, "0.5");
                camera_number(&mut h, base + 2, "0.5");
            }
            assert_eq!(edit(h.state()).doc.camera, Some(CameraMotion::new(target)));
            validate_camera_ui(h.state());
            click(&mut h, "カメラを削除");
            assert!(matches!(
                session(h.state()).phase,
                LoopAnimPhase::Editing(_)
            ));
            assert!(
                edit(h.state()).doc.camera.is_none(),
                "returning real inputs to the initial values must not ask for deletion confirmation"
            );
        }
    }

    #[test]
    fn clear_fixed_aspect_change_constrains_stored_camera_poses_and_history_restores_them() {
        let render = render_state();
        let mut doc = fixture(false);
        doc.work_size = [16, 9];
        doc.basis.composed_size = doc.work_size;
        doc.freeze = None;
        doc.camera = None;
        let mut h = harness(&render, doc);
        h.run_steps(3);
        aspect(&mut h, AspectRatio::Portrait);
        click(&mut h, "カメラを追加");
        camera_number(&mut h, 0, "1.2");
        camera_number(&mut h, 1, "0.2");
        camera_number(&mut h, 3, "1.1");
        camera_number(&mut h, 4, "0.25");
        let before = edit(h.state()).doc.camera.unwrap();
        assert_eq!(before.start.center[0], 0.2);
        assert_eq!(before.middle.center[0], 0.25);
        validate_camera_ui(h.state());
        aspect(&mut h, AspectRatio::Source);
        let after = edit(h.state()).doc.camera.unwrap();
        assert_eq!(after.aspect, AspectRatio::Source);
        for (old, new) in [(before.start, after.start), (before.middle, after.middle)] {
            assert_eq!(new.zoom, old.zoom);
            assert!(
                new.center[0] > old.center[0],
                "the old center no longer fits the wider frame"
            );
            assert_eq!(new, new.constrained([16, 9], AspectRatio::Source));
        }
        validate_camera_ui(h.state());
        history(&mut h, false);
        assert_eq!(edit(h.state()).doc.camera, Some(before));
        validate_camera_ui(h.state());
        history(&mut h, true);
        assert_eq!(edit(h.state()).doc.camera, Some(after));
        validate_camera_ui(h.state());
    }

    fn preset(h: &mut Harness) {
        click(h, "プリセット");
        click(h, "ゆっくり寄る");
    }
    #[test]
    fn clear_fixed_camera_aspect_roundtrip_preserves_initial_parameters_and_1280_candidate() {
        let render = render_state();
        let mut doc = fixture(false);
        doc.work_size = [1280, 416];
        doc.basis.composed_size = doc.work_size;
        doc.freeze = None;
        doc.camera = None;
        let mut h = harness(&render, doc);
        h.run_steps(3);
        aspect(&mut h, AspectRatio::Portrait);
        click(&mut h, "カメラを追加");
        let initial = edit(h.state()).doc.camera.unwrap();
        assert_eq!(initial, CameraMotion::new(AspectRatio::Portrait));
        aspect(&mut h, AspectRatio::Source);
        let source = edit(h.state()).doc.clone();
        assert_eq!(source.camera, Some(CameraMotion::new(AspectRatio::Source)));
        let options =
            LoopAnimExportOptions::for_document(&source, ExportFormat::Mp4, AspectRatio::Source);
        assert!(options.long_edge_candidates(&source).contains(&1280));
        validate_camera_ui(h.state());
        history(&mut h, false);
        assert_eq!(session(h.state()).ui.aspect, AspectRatio::Portrait);
        assert_eq!(edit(h.state()).doc.camera, Some(initial));
        validate_camera_ui(h.state());
        history(&mut h, true);
        assert_eq!(session(h.state()).ui.aspect, AspectRatio::Source);
        assert_eq!(edit(h.state()).doc, source);
        validate_camera_ui(h.state());
        click(&mut h, "カメラを削除");
        assert!(matches!(
            session(h.state()).phase,
            LoopAnimPhase::Editing(_)
        ));
        assert!(
            edit(h.state()).doc.camera.is_none(),
            "initial parameters delete without confirmation"
        );
    }

    #[test]
    fn clear_fixed_unrelated_undo_preserves_explicit_near_and_equal_wide_aspect() {
        let render = render_state();
        for size in [[1127, 634], [16, 9]] {
            let mut doc = fixture(false);
            doc.work_size = size;
            doc.basis.composed_size = size;
            doc.freeze = None;
            doc.camera = None;
            let mut h = harness(&render, doc);
            h.run_steps(3);
            aspect(&mut h, AspectRatio::Wide);
            click(&mut h, "カメラを追加");
            // The footer's period is the final numeric editor; changing it
            // creates an unrelated history entry through the real widgets.
            let period = h
                .get_all_by_role(egui::accesskit::Role::SpinButton)
                .last()
                .unwrap();
            period.click();
            h.run_steps(2);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.event(egui::Event::Text("4.0".into()));
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
            assert_eq!(edit(h.state()).doc.period_s, 4.);
            history(&mut h, false);
            assert_eq!(edit(h.state()).doc.period_s, 3.);
            assert_eq!(session(h.state()).ui.aspect, AspectRatio::Wide);
            click(&mut h, "カメラを削除");
            assert!(matches!(
                session(h.state()).phase,
                LoopAnimPhase::Editing(_)
            ));
            assert!(
                edit(h.state()).doc.camera.is_none(),
                "unchanged camera needs no confirmation"
            );
        }
    }

    #[test]
    fn clear_fixed_explicit_wide_export_cancel_keeps_next_source_preference() {
        let render = render_state();
        let mut doc = fixture(false);
        doc.work_size = [16, 9];
        doc.basis.composed_size = doc.work_size;
        doc.freeze = None;
        doc.camera = None;
        let mut h = harness(&render, doc);
        h.state_mut().poll_jobs = true;
        h.state_mut().app.wgpu_render_state = Some(render.clone());
        h.run_steps(3);
        aspect(&mut h, AspectRatio::Wide);
        click(&mut h, "カメラを追加");
        // Use actual shortcut edges without the history helper, because this
        // driver polls and uploads the requested result as App normally does.
        click(&mut h, "カメラを削除");
        edge(&mut h, egui::Key::Z, true, egui::Modifiers::CTRL);
        edge(&mut h, egui::Key::Z, false, egui::Modifiers::NONE);
        assert_eq!(session(h.state()).ui.aspect, AspectRatio::Wide);
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        while !edit(h.state()).can_export() {
            h.run_steps(1);
            assert!(Instant::now() < deadline);
        }
        click(&mut h, "書き出し...");
        assert!(matches!(
            session(h.state()).phase,
            LoopAnimPhase::ExportDialog { .. }
        ));
        click(&mut h, "キャンセル");
        assert_eq!(
            h.state()
                .app
                .loop_anim_last_export_options
                .as_ref()
                .unwrap()
                .aspect,
            AspectRatio::Wide
        );
        let mut next = fixture(false);
        next.camera = None;
        next.freeze = None;
        next.work_size = [8, 8];
        let options = exporting::fit_options(
            &next,
            h.state().app.loop_anim_last_export_options.clone().unwrap(),
        );
        assert_eq!(options.aspect, AspectRatio::Wide);
    }

    fn validate_camera_ui(d: &Driver) {
        let s = session(d);
        let doc = &edit(d).doc;
        if let Some(camera) = doc.camera {
            assert_eq!(
                s.ui.aspect, camera.aspect,
                "the document owns the authoring aspect"
            );
        }
        doc.validate().unwrap();
        doc.to_draft_json().unwrap();
        let options = LoopAnimExportOptions::for_document(doc, ExportFormat::Mp4, s.ui.aspect);
        options.validate(doc).unwrap();
    }
    #[test]
    fn clear_fixed_real_history_camera_aspect_and_zoom_remain_saveable_after_delete_reset_and_preset()
     {
        let render = render_state();
        let mut doc = fixture(false);
        doc.work_size = [16, 9];
        doc.basis.composed_size = [16, 9];
        doc.freeze = None;
        doc.camera = None;
        let mut h = harness(&render, doc);
        h.run_steps(3);
        preset(&mut h);
        let camera = edit(h.state()).doc.camera.unwrap();
        click(&mut h, "カメラを削除");
        aspect(&mut h, AspectRatio::Square);
        history(&mut h, false);
        assert_eq!(edit(h.state()).doc.camera, Some(camera));
        validate_camera_ui(h.state());
        history(&mut h, true);
        assert!(edit(h.state()).doc.camera.is_none());
        history(&mut h, false);
        validate_camera_ui(h.state());
        // Edit only the start frame through its actual numeric widget.
        camera_number(&mut h, 0, "1.1");
        assert_ne!(edit(h.state()).doc.camera.unwrap().start, camera.start);
        assert_eq!(edit(h.state()).doc.camera.unwrap().middle, camera.middle);
        validate_camera_ui(h.state());
        aspect(&mut h, AspectRatio::Square);
        validate_camera_ui(h.state());
        history(&mut h, false);
        validate_camera_ui(h.state());
        history(&mut h, true);
        validate_camera_ui(h.state());
        let before_reset = edit(h.state()).doc.clone();
        click(&mut h, "作業をリセット");
        click(&mut h, "リセット");
        aspect(&mut h, AspectRatio::Wide);
        history(&mut h, false);
        assert_eq!(edit(h.state()).doc, before_reset);
        validate_camera_ui(h.state());
        let before_preset = edit(h.state()).doc.clone();
        preset(&mut h);
        history(&mut h, false);
        assert_eq!(edit(h.state()).doc, before_preset);
        validate_camera_ui(h.state());
        history(&mut h, true);
        validate_camera_ui(h.state());
    }
    #[test]
    fn fixed_delete_is_immediate_and_undo_restores_configuration() {
        let render = render_state();
        let before = fixture(true);
        let mut h = harness(&render, before.clone());
        h.run_steps(3);
        click(&mut h, "動かさない範囲を削除");
        assert!(matches!(
            session(h.state()).phase,
            LoopAnimPhase::Editing(_)
        ));
        assert!(edit(h.state()).doc.freeze.is_none());
        history(&mut h, false);
        assert_eq!(*edit(h.state()).doc, before);
        click(&mut h, "カメラを削除");
        assert!(edit(h.state()).doc.camera.is_none());
        history(&mut h, false);
        assert_eq!(*edit(h.state()).doc, before);
    }
    fn editing_snapshot(range: bool, name: &str) {
        let render = render_state();
        let mut doc = super::super::tests::document();
        doc.layers.truncate(1);
        doc.work_size = [64, 48];
        doc.basis.composed_size = doc.work_size;
        let mut h = harness(&render, doc);
        h.set_size(egui::vec2(1093., 900.));
        let ctx = h.ctx.clone();
        let session = session_mut(h.state_mut());
        let LoopAnimPhase::Editing(edit) = &mut session.phase else {
            panic!()
        };
        set_canvas_target(edit, &mut session.ui, Some(1), CanvasMode::Effect);
        if range {
            set_canvas_target(edit, &mut session.ui, Some(1), CanvasMode::Range);
        }
        crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Dark);
        h.run_steps(12);
        h.snapshot(name);
    }
    #[test]
    fn loop_anim_editing_flow_effect_dark() {
        editing_snapshot(false, "loop_anim_editing_flow_effect_dark");
    }
    #[test]
    fn loop_anim_editing_flow_range_dark() {
        editing_snapshot(true, "loop_anim_editing_flow_range_dark");
    }

    #[test]
    fn line_draft_cancel_button_and_escape_preserve_committed_lines_and_history() {
        let render = render_state();
        for kind in [EffectKind::Flow, EffectKind::Sway] {
            for escape in [false, true] {
                let mut doc = super::super::tests::document();
                doc.layers.truncate(1);
                doc.work_size = [64, 48];
                doc.basis.composed_size = doc.work_size;
                doc.layers[0].name = kind.label().into();
                doc.layers[0].effect = kind.effect();
                let path = vec![[0.2, 0.2], [0.8, 0.4]];
                match &mut doc.layers[0].effect {
                    LoopAnimEffect::Flow(p) => p.paths.push(path),
                    LoopAnimEffect::Sway(p) => p.roots.push(path),
                    _ => unreachable!(),
                }
                let mut h = harness(&render, doc);
                h.set_size(egui::vec2(1093., 1000.));
                h.run_steps(3);
                click(&mut h, kind.label());
                assert!(
                    h.get_by_label("入力中の線をやめる")
                        .accesskit_node()
                        .is_disabled()
                );
                let before = edit(h.state()).doc.clone();
                let revision = edit(h.state()).revision;
                let ui = &mut session_mut(h.state_mut()).ui;
                ui.path = vec![[0.2, 0.7], [0.5, 0.8]];
                ui.line_input = Some(LineClick {
                    time: 0.0.into(),
                    position: egui::Pos2::ZERO,
                });
                // A line's Esc must not fall through to mask cancellation.
                ui.mask.polygon = vec![[1., 1.], [2., 2.]];
                ui.mask.selected_shape = Some(0);
                h.run_steps(3);
                if escape {
                    edge(&mut h, egui::Key::Escape, true, egui::Modifiers::NONE);
                    edge(&mut h, egui::Key::Escape, false, egui::Modifiers::NONE);
                } else {
                    click(&mut h, "入力中の線をやめる");
                }
                h.run_steps(3);
                let s = session(h.state());
                assert!(s.ui.path.is_empty());
                assert!(s.ui.line_input.is_none());
                assert_eq!(s.ui.mask.polygon.len(), 2);
                assert_eq!(s.ui.mask.selected_shape, Some(0));
                assert!(matches!(&s.phase, LoopAnimPhase::Editing(_)));
                assert!(!h.state().close, "draft Esc must not close the modal");
                assert_eq!(edit(h.state()).doc, before);
                assert_eq!(edit(h.state()).revision, revision);
                assert!(
                    h.get_by_label("入力中の線をやめる")
                        .accesskit_node()
                        .is_disabled()
                );
                let mut probe = before;
                assert!(!edit_mut(h.state_mut()).history.undo(&mut probe));
            }
        }
    }

    #[test]
    fn line_escape_retires_drag_capture_before_release_and_preserves_middle_pan() {
        let render = render_state();
        for kind in [EffectKind::Flow, EffectKind::Sway] {
            for existing_point in [false, true] {
                for middle_pan in [false, true] {
                    let mut doc = super::super::tests::document();
                    doc.layers.truncate(1);
                    doc.work_size = [64, 48];
                    doc.basis.composed_size = doc.work_size;
                    doc.layers[0].name = kind.label().into();
                    doc.layers[0].effect = kind.effect();
                    let committed = vec![[0.2, 0.2], [0.8, 0.4]];
                    match &mut doc.layers[0].effect {
                        LoopAnimEffect::Flow(p) => p.paths.push(committed),
                        LoopAnimEffect::Sway(p) => p.roots.push(committed),
                        _ => unreachable!(),
                    }
                    let mut h = harness(&render, doc);
                    h.set_size(egui::vec2(1093., 1000.));
                    h.run_steps(3);
                    click(&mut h, kind.label());
                    let before = edit(h.state()).doc.clone();
                    let revision = edit(h.state()).revision;
                    let paint = h
                        .ctx
                        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
                        .unwrap();
                    let primary = egui::PointerButton::Primary;
                    let middle = egui::PointerButton::Middle;
                    let button = |h: &mut Harness, pos, button, pressed| {
                        h.input_mut().events = vec![egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        }];
                        h.run_steps(1);
                    };
                    let movement = |h: &mut Harness, pos| {
                        h.input_mut().events = vec![egui::Event::PointerMoved(pos)];
                        h.run_steps(1);
                    };
                    if existing_point {
                        let pos = paint.min + paint.size() * egui::vec2(0.2, 0.7);
                        button(&mut h, pos, primary, true);
                        button(&mut h, pos, primary, false);
                    }
                    assert_eq!(
                        session(h.state()).ui.path.len(),
                        usize::from(existing_point)
                    );
                    let start = paint.center();
                    let end = start + egui::vec2(30., 20.);
                    // Each edge/move/Esc/release is a separate real input frame.
                    button(&mut h, start, primary, true);
                    movement(&mut h, end);
                    assert!(line_press_captured(&session(h.state()).ui));
                    if middle_pan {
                        button(&mut h, end, middle, true);
                    }
                    edge(&mut h, egui::Key::Escape, true, egui::Modifiers::NONE);
                    edge(&mut h, egui::Key::Escape, false, egui::Modifiers::NONE);
                    let ui = &session(h.state()).ui;
                    assert!(ui.path.is_empty() && ui.line_input.is_none());
                    assert!(!ui.mask.pointer.captured(primary));
                    assert_eq!(ui.mask.pointer.captured(middle), middle_pan);
                    assert!(!h.state().close);
                    button(&mut h, end, primary, false);
                    if middle_pan {
                        let pan = session(h.state()).ui.pan;
                        movement(&mut h, end + egui::vec2(15., 0.));
                        assert!(session(h.state()).ui.pan.x > pan.x + 10.);
                        button(&mut h, end + egui::vec2(15., 0.), middle, false);
                        assert!(session(h.state()).ui.view_drag.is_none());
                    }
                    h.run_steps(3);
                    assert!(session(h.state()).ui.path.is_empty());
                    assert!(matches!(
                        &session(h.state()).phase,
                        LoopAnimPhase::Editing(_)
                    ));
                    assert_eq!(edit(h.state()).doc, before);
                    assert_eq!(edit(h.state()).revision, revision);
                    assert!(!h.state().close);
                    if middle_pan {
                        // A middle-only pan with no draft still falls through to
                        // the existing modal Esc, rather than becoming a line.
                        button(&mut h, start, middle, true);
                        edge(&mut h, egui::Key::Escape, true, egui::Modifiers::NONE);
                        assert!(h.state().close);
                        assert!(session(h.state()).ui.mask.pointer.captured(middle));
                        edge(&mut h, egui::Key::Escape, false, egui::Modifiers::NONE);
                        button(&mut h, start, middle, false);
                    }
                }
            }
        }
    }

    #[test]
    fn line_draft_escape_does_not_retire_primary_space_pan_capture() {
        let render = render_state();
        let mut h = line_input_harness(&render);
        session_mut(h.state_mut()).ui.path = vec![[0.2, 0.3]];
        let start = h
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_edit_paint")))
            .unwrap()
            .center();
        // Windows KeyHold uses physical levels, not egui's key_down set.
        // Mirror a real held Space through the same timeline as canvas_tests.
        #[cfg(windows)]
        {
            use crate::key_input::{
                SyntheticKeyCommand, SyntheticModifiers, SyntheticNavigationKey,
            };
            let now = Instant::now();
            crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::down(
                now,
                SyntheticNavigationKey::Space,
                SyntheticModifiers::default(),
            ));
            crate::key_input::advance_test_synthetic_input(now);
            assert!(crate::key_input::physical_key_down(
                crate::key_input::PhysicalKeySlot::new(0x20, false)
            ));
        }
        edge(&mut h, egui::Key::Space, true, egui::Modifiers::NONE);
        assert!(crate::keyboard_input::focused_key_state_permit(&h.ctx).is_some());
        h.input_mut().events = vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }];
        h.run_steps(1);
        assert!(matches!(
            session(h.state()).ui.view_drag,
            Some(ViewDrag::Pan { .. })
        ));
        assert!(!line_press_captured(&session(h.state()).ui));
        assert!(session(h.state()).ui.short_space.is_none());
        edge(&mut h, egui::Key::Escape, true, egui::Modifiers::NONE);
        edge(&mut h, egui::Key::Escape, false, egui::Modifiers::NONE);
        assert!(session(h.state()).ui.path.is_empty());
        assert!(
            session(h.state())
                .ui
                .mask
                .pointer
                .captured(egui::PointerButton::Primary)
        );
        assert!(!h.state().close);
        let end = start + egui::vec2(20., 10.);
        h.input_mut().events = vec![egui::Event::PointerMoved(end)];
        h.run_steps(1);
        assert!(session(h.state()).ui.pan.x > 10.);
        h.input_mut().events = vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }];
        h.run_steps(1);
        #[cfg(windows)]
        {
            use crate::key_input::{SyntheticKeyCommand, SyntheticNavigationKey};
            let now = Instant::now();
            crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::up(
                now,
                SyntheticNavigationKey::Space,
            ));
            crate::key_input::advance_test_synthetic_input(now);
        }
        edge(&mut h, egui::Key::Space, false, egui::Modifiers::NONE);
        assert!(session(h.state()).ui.path.is_empty());
        assert!(session(h.state()).ui.view_drag.is_none());
    }

    fn line_draft_snapshot(state: usize, name: &str) {
        let render = render_state();
        let mut doc = super::super::tests::document();
        doc.layers.truncate(1);
        doc.work_size = [64, 48];
        doc.basis.composed_size = doc.work_size;
        let LoopAnimEffect::Flow(p) = &mut doc.layers[0].effect else {
            unreachable!()
        };
        if state > 0 {
            p.paths = vec![vec![[0.15, 0.25], [0.4, 0.2], [0.8, 0.35]]];
        }
        if state == 2 {
            p.paths.push(vec![[0.2, 0.65], [0.5, 0.8], [0.8, 0.6]]);
        }
        let mut h = harness(&render, doc);
        h.set_size(egui::vec2(1093., 1000.));
        crate::os_theme::apply_resolved(&h.ctx, crate::os_theme::ResolvedTheme::Dark);
        h.run_steps(3);
        click(&mut h, "流れ");
        if state == 1 {
            session_mut(h.state_mut()).ui.path = vec![[0.2, 0.65], [0.5, 0.8], [0.8, 0.6]];
        }
        h.run_steps(12);
        h.get_by_label(if state == 1 {
            "入力中の点: 3"
        } else {
            "入力中の点: 0"
        });
        h.get_by_label("線を確定");
        assert_eq!(
            h.get_by_label("入力中の線をやめる")
                .accesskit_node()
                .is_disabled(),
            state != 1
        );
        h.snapshot(name);
    }

    #[test]
    fn loop_anim_line_draft_flow_dark() {
        line_draft_snapshot(1, "loop_anim_line_draft_flow_dark");
    }

    #[test]
    fn loop_anim_lines_committed_flow_dark() {
        line_draft_snapshot(2, "loop_anim_lines_committed_flow_dark");
    }

    #[test]
    fn loop_anim_line_empty_flow_dark() {
        line_draft_snapshot(0, "loop_anim_line_empty_flow_dark");
    }

    #[test]
    fn disabled_clear_lines_preserves_redo_history() {
        let render = render_state();
        let mut h = line_input_harness(&render);
        let before = edit(h.state()).doc.clone();
        let mut next = (*before).clone();
        next.period_s += 1.;
        edit_mut(h.state_mut()).adopt(next.clone(), false).unwrap();
        history(&mut h, false);
        assert_eq!(edit(h.state()).doc, before);
        let revision = edit(h.state()).revision;
        let button = h.get_by_label("線を消す");
        assert!(button.accesskit_node().is_disabled());
        let pos = button.rect().center();
        drop(button);
        for pressed in [true, false] {
            h.input_mut().events = vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }];
            h.run_steps(1);
        }
        assert_eq!(edit(h.state()).revision, revision);
        assert_eq!(edit(h.state()).doc, before);
        history(&mut h, true);
        assert_eq!(*edit(h.state()).doc, next);
    }

    #[test]
    fn settings_selection_and_camera_open_scroll_heading_into_view_at_200_percent() {
        let render = render_state();
        let mut doc = fixture(false);
        doc.layers = super::super::tests::document().layers;
        doc.layers.truncate(1);
        doc.layers[0].name = "効果1".into();
        let mut h = harness(&render, doc);
        h.set_size(egui::vec2(546.5, 307.));
        h.run_steps(12);
        h.get_by_label("効果1").scroll_to_me();
        h.run_steps(12);
        click(&mut h, "効果1");
        h.run_steps(12);
        let check = |h: &Harness, label: &str| {
            let bounds = h
                .ctx
                .data(|d| {
                    d.get_temp::<(
                        crate::test_ui::scroll_layout::ScrollLayout,
                        egui::Rect,
                        crate::test_ui::scroll_layout::ScrollGutter,
                    )>(egui::Id::unique("loop_anim_panel_scroll_layout"))
                })
                .unwrap()
                .0
                .inner;
            assert!(
                bounds
                    .expand(1.)
                    .contains_rect(h.get_by_label(label).rect()),
                "{label} must be visible"
            );
        };
        check(&h, "「効果1」の設定");
        h.get_by_label("カメラ").scroll_to_me();
        h.run_steps(12);
        click(&mut h, "カメラ");
        h.get_by_label("カメラ").scroll_to_me();
        h.run_steps(12);
        click(&mut h, "カメラ");
        h.run_steps(12);
        check(&h, "「カメラ」の設定");
    }
}
