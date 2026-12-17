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
    let crop = AspectRatio::Source.crop(doc.work_size);
    doc.camera = Some(CameraMotion {
        start: crop,
        middle: if content {
            NormalizedRect {
                min: [0.05, 0.05],
                max: [0.95, 0.95],
            }
        } else {
            crop
        },
    });
    doc
}

struct PanelState {
    doc: LoopAnimDoc,
    ui: LoopAnimUiState,
    request: Option<FixedTarget>,
    changed: bool,
}

fn uncheck(doc: LoopAnimDoc, target: FixedTarget) -> PanelState {
    uncheck_at_aspect(doc, target, AspectRatio::Source)
}

fn uncheck_at_aspect(doc: LoopAnimDoc, target: FixedTarget, aspect: AspectRatio) -> PanelState {
    let mut state = super::tests::state();
    state.aspect = aspect;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093., 1200.))
        .build_ui_state(
            |ui, state: &mut PanelState| {
                let (changed, request) = panel_body(ui, &mut state.doc, &mut state.ui, None);
                state.changed |= changed;
                if request.is_some() {
                    state.request = request;
                }
            },
            PanelState {
                doc,
                ui: state,
                request: None,
                changed: false,
            },
        );
    h.run_steps(3);
    h.get_by_label(match target {
        FixedTarget::Freeze => "動かさない範囲を使用",
        FixedTarget::Camera => "カメラ",
    })
    .click();
    h.run_steps(3);
    h.into_state()
}

#[test]
fn clear_fixed_camera_initial_value_uses_the_current_non_source_aspect() {
    let mut doc = fixture(false);
    doc.work_size = [8, 4];
    doc.freeze = None;
    let crop = AspectRatio::Square.crop(doc.work_size);
    assert_ne!(crop, NormalizedRect::FULL);
    doc.camera = Some(CameraMotion {
        start: crop,
        middle: crop,
    });
    let state = uncheck_at_aspect(doc, FixedTarget::Camera, AspectRatio::Square);
    assert!(state.changed);
    assert!(state.request.is_none());
    assert!(state.doc.camera.is_none());
}

#[test]
fn clear_fixed_initial_values_uncheck_without_confirmation_through_panel() {
    for target in [FixedTarget::Freeze, FixedTarget::Camera] {
        let state = uncheck(fixture(false), target);
        assert!(state.changed);
        assert!(state.request.is_none());
        match target {
            FixedTarget::Freeze => assert!(state.doc.freeze.is_none()),
            FixedTarget::Camera => assert!(state.doc.camera.is_none()),
        }
    }
}

#[test]
fn clear_fixed_content_uncheck_requests_confirmation_without_editing_document() {
    for target in [FixedTarget::Freeze, FixedTarget::Camera] {
        let before = fixture(true);
        let state = uncheck(before.clone(), target);
        assert_eq!(state.doc, before);
        assert!(!state.changed);
        assert_eq!(state.request, Some(target));
        // The next panel pass reads the still-present setting, so the checkbox
        // remains on until ClearFixed is actually accepted.
    }
}

#[test]
fn clear_fixed_empty_pixels_with_other_mask_content_still_require_confirmation() {
    for kind in 0..5 {
        let mut before = fixture(false);
        let mask = before.freeze.as_mut().unwrap();
        match kind {
            0 => mask.inverted = true,
            1 => mask.feather_px += 1.,
            2 => mask.expand_px = 1.,
            3 => mask.manual_override.add = Some(local_adjust_core::RasterVectorMask::empty(8, 8)),
            _ => {
                let local_adjust_core::LocalMask::RasterVector(raster) = &mut mask.source else {
                    unreachable!()
                };
                raster.shapes.push(local_adjust_core::MaskShape::Rect {
                    op: local_adjust_core::ShapeOp::Add,
                    center: [4., 4.],
                    half_w: 1.,
                    half_h: 1.,
                    rotation_rad: 0.,
                });
            }
        }
        let state = uncheck(before.clone(), FixedTarget::Freeze);
        assert_eq!(
            state.request,
            Some(FixedTarget::Freeze),
            "mask content kind {kind}"
        );
        assert!(!state.changed);
        assert_eq!(state.doc, before);
    }
}

#[test]
fn clear_fixed_initial_camera_generation_recrop_and_slider_return_are_exact() {
    for (size, aspect) in [
        ([1200, 800], AspectRatio::Square),
        ([1000, 1000], AspectRatio::FourFive),
    ] {
        let crop = aspect.crop(size);
        let initial = initial_camera(size, aspect);
        assert_eq!(initial.start, camera_frame_at(crop, 1., [0.5, 0.5]));
        let mut recropped = initial_camera(size, AspectRatio::Source).start;
        recrop_camera_frame(&mut recropped, AspectRatio::Source.crop(size), crop);
        assert_eq!(recropped, initial.start);
        let mut doc = fixture(false);
        doc.work_size = size;
        doc.freeze = None;
        doc.camera = Some(CameraMotion {
            start: recropped,
            middle: camera_frame_at(crop, 1., [0.5, 0.5]),
        });
        let state = uncheck_at_aspect(doc, FixedTarget::Camera, aspect);
        assert!(state.request.is_none());
        assert!(state.doc.camera.is_none());
    }
}

#[test]
fn clear_fixed_extreme_camera_frames_save_at_noncentral_positions() {
    for (size, aspect) in [
        ([2560, 1], AspectRatio::Portrait),
        ([1, 2560], AspectRatio::Wide),
        ([1200, 800], AspectRatio::Square),
    ] {
        let crop = aspect.crop(size);
        for center in [[0., 0.5], [1., 0.5], [0.5, 0.], [0.5, 1.], [0.2, 0.8]] {
            let mut doc = fixture(false);
            doc.work_size = size;
            doc.basis.composed_size = size;
            doc.freeze = None;
            doc.camera = Some(CameraMotion {
                start: camera_frame_at(crop, 1., center),
                middle: camera_frame_at(crop, 1.1, center),
            });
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
fn clear_fixed_recipe_and_draft_export_restore_share_camera_candidate_selection() {
    let mut doc = fixture(false);
    doc.work_size = [1127, 634];
    doc.basis.composed_size = doc.work_size;
    doc.freeze = None;
    doc.camera = Some(initial_camera(doc.work_size, AspectRatio::Wide));
    let draft =
        LoopAnimDoc::from_draft_json(&doc.to_draft_json().unwrap(), doc.source.clone()).unwrap();
    let export = LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Wide);
    let recipe = LoopAnimRecipe {
        v: 1,
        doc,
        export: export.clone(),
    };
    let reopened = LoopAnimRecipe::from_json(&recipe.to_json().unwrap()).unwrap();
    // Adoption uses this same fitting function both with draft defaults and
    // with the output recipe's recorded preferences.
    assert_eq!(
        exporting::fit_options(&draft, export).aspect,
        AspectRatio::Wide
    );
    assert_eq!(
        exporting::fit_options(&reopened.doc, reopened.export).aspect,
        AspectRatio::Wide
    );
}

mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;
    use crate::loop_anim::{
        autosave::LoopAnimAutosave, draft_writer::LoopAnimDraftProcessOwner, store,
    };

    struct Driver {
        app: crate::app::AppTestEnvForTest,
        close: bool,
        consumed_space: bool,
        now: Instant,
        poll_jobs: bool,
    }
    type Harness = egui_kittest::Harness<'static, Driver>;
    fn harness(render: &egui_wgpu::RenderState, doc: LoopAnimDoc) -> Harness {
        let mut app = super::super::tests::app();
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let ctx = egui::Context::default();
        let mut ui = super::super::tests::state();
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
        let render = render.clone();
        crate::test_ui::builder()
            .with_step_dt(1.0 / 60.0)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093., 614.))
            .build_ui_state(
                move |ui, d: &mut Driver| {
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
                    if d.poll_jobs {
                        if let LoopAnimPhase::Editing(e) = &mut s.0.phase {
                            e.poll(ui.ctx(), &render, &mut s.0.uploaded_frame).unwrap();
                        }
                    }
                    let (close, job, action) = draw_session_with_input(
                        ui.ctx(),
                        &mut s.0,
                        d.now,
                        &d.app.keymap,
                        Some(&render),
                        false,
                    )
                    .unwrap();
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
            LoopAnimPhase::Editing(e)
            | LoopAnimPhase::ConfirmReset(e)
            | LoopAnimPhase::ConfirmClearFixed { edit: e, .. } => e,
            _ => panic!("adopted edit"),
        }
    }
    fn edit_mut(d: &mut Driver) -> &mut Editing {
        match &mut session_mut(d).phase {
            LoopAnimPhase::Editing(e)
            | LoopAnimPhase::ConfirmReset(e)
            | LoopAnimPhase::ConfirmClearFixed { edit: e, .. } => e,
            _ => panic!("adopted edit"),
        }
    }
    fn click(h: &mut Harness, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(3);
    }
    fn ask(h: &mut Harness, target: FixedTarget) {
        click(
            h,
            match target {
                FixedTarget::Freeze => "動かさない範囲を使用",
                FixedTarget::Camera => "カメラ",
            },
        );
        assert!(
            matches!(session(h.state()).phase,LoopAnimPhase::ConfirmClearFixed {target:t,..} if t==target)
        );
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
    fn assert_other(doc: &LoopAnimDoc, before: &LoopAnimDoc, target: FixedTarget) {
        match target {
            FixedTarget::Freeze => assert_eq!(doc.camera, before.camera),
            FixedTarget::Camera => assert_eq!(doc.freeze, before.freeze),
        }
    }
    #[test]
    fn clear_fixed_real_confirmation_delete_adopts_one_undo_and_initial_delete_also_adopts() {
        let render = render_state();
        for content in [true, false] {
            for target in [FixedTarget::Freeze, FixedTarget::Camera] {
                let before = fixture(content);
                let mut h = harness(&render, before.clone());
                h.run_steps(3);
                if content {
                    ask(&mut h, target);
                    assert_eq!(edit(h.state()).revision, 0);
                    click(&mut h, "消す");
                } else {
                    click(
                        &mut h,
                        match target {
                            FixedTarget::Freeze => "動かさない範囲を使用",
                            FixedTarget::Camera => "カメラ",
                        },
                    );
                }
                assert!(matches!(
                    session(h.state()).phase,
                    LoopAnimPhase::Editing(_)
                ));
                let deleted = edit(h.state()).doc.clone();
                match target {
                    FixedTarget::Freeze => assert!(deleted.freeze.is_none()),
                    FixedTarget::Camera => assert!(deleted.camera.is_none()),
                }
                assert_other(&deleted, &before, target);
                assert_eq!(edit(h.state()).revision, 1);
                history(&mut h, false);
                assert_eq!(*edit(h.state()).doc, before);
                assert_eq!(edit(h.state()).revision, 2);
                history(&mut h, false);
                assert_eq!(edit(h.state()).revision, 2, "only one undo entry");
                history(&mut h, true);
                assert_eq!(edit(h.state()).doc, deleted);
                assert_eq!(edit(h.state()).revision, 3);
            }
        }
    }
    #[test]
    fn clear_fixed_cancel_button_title_cross_escape_and_space_preserve_document_and_history() {
        let render = render_state();
        for target in [FixedTarget::Freeze, FixedTarget::Camera] {
            for button in ["やめる", "×", "Esc"] {
                let before = fixture(true);
                let mut h = harness(&render, before.clone());
                h.run_steps(3);
                ask(&mut h, target);
                for size in [egui::vec2(1093., 614.), egui::vec2(546.5, 307.)] {
                    h.set_size(size);
                    h.run_steps(3);
                    let bounds = h.ctx.content_rect();
                    for label in [
                        "この設定を消します。よろしいですか？",
                        "消す",
                        "やめる",
                        "×",
                    ] {
                        assert!(
                            bounds
                                .expand(1.)
                                .contains_rect(h.get_by_label(label).rect()),
                            "{label} clipped at {size:?}"
                        );
                    }
                }
                if button == "Esc" {
                    edge(&mut h, egui::Key::Escape, true, egui::Modifiers::NONE);
                    edge(&mut h, egui::Key::Escape, false, egui::Modifiers::NONE);
                } else {
                    click(&mut h, button);
                }
                assert!(!h.state().close);
                assert!(matches!(
                    session(h.state()).phase,
                    LoopAnimPhase::Editing(_)
                ));
                assert_eq!(*edit(h.state()).doc, before);
                assert_eq!(edit(h.state()).revision, 0);
                history(&mut h, false);
                assert_eq!(edit(h.state()).revision, 0);
            }
        }
    }
    #[test]
    fn clear_fixed_enter_does_not_confirm_or_close_the_child() {
        let render = render_state();
        for target in [FixedTarget::Freeze, FixedTarget::Camera] {
            let before = fixture(true);
            let mut h = harness(&render, before.clone());
            h.run_steps(3);
            ask(&mut h, target);
            edge(&mut h, egui::Key::Enter, true, egui::Modifiers::NONE);
            edge(&mut h, egui::Key::Enter, false, egui::Modifiers::NONE);
            assert!(matches!(
                session(h.state()).phase,
                LoopAnimPhase::ConfirmClearFixed { .. }
            ));
            assert_eq!(*edit(h.state()).doc, before);
            assert_eq!(edit(h.state()).revision, 0);
            assert!(!h.state().close);
        }
    }

    #[test]
    fn clear_fixed_space_press_cannot_cross_clear_or_reset_child_into_playback() {
        let render = render_state();
        for reset in [false, true] {
            for button in if reset {
                vec!["キャンセル", "リセット", "×", "Esc"]
            } else {
                vec!["やめる", "消す", "×", "Esc"]
            } {
                let mut h = harness(&render, fixture(true));
                h.run_steps(3);
                if reset {
                    click(&mut h, "作業をリセット");
                } else {
                    ask(&mut h, FixedTarget::Freeze);
                }
                // Remove button focus through an actual background pointer click.
                h.input_mut().events = vec![egui::Event::PointerButton {
                    pos: egui::pos2(30., 30.),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }];
                h.run_steps(1);
                h.input_mut().events = vec![egui::Event::PointerButton {
                    pos: egui::pos2(30., 30.),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }];
                h.run_steps(1);
                edge(&mut h, egui::Key::Space, true, egui::Modifiers::NONE);
                assert!(
                    h.state().consumed_space,
                    "child consumes the actual Space event"
                );
                if button == "Esc" {
                    edge(&mut h, egui::Key::Escape, true, egui::Modifiers::NONE);
                    edge(&mut h, egui::Key::Escape, false, egui::Modifiers::NONE);
                } else {
                    click(&mut h, button);
                }
                edge(&mut h, egui::Key::Space, false, egui::Modifiers::NONE);
                assert!(h.state().consumed_space);
                assert!(!h.state().close);
                assert!(matches!(
                    session(h.state()).ui.playback,
                    Playback::Paused(_)
                ));
            }
        }
    }
    #[test]
    fn clear_fixed_freeze_delete_discards_only_its_selected_unconfirmed_input_before_real_undo() {
        let render = render_state();
        for content in [true, false] {
            for selected in [true, false] {
                let mut doc = fixture(content);
                let layer = super::super::tests::document().layers.remove(0);
                doc.layers.push(layer);
                let before = doc.clone();
                let mut h = harness(&render, doc);
                h.run_steps(3);
                {
                    let s = session_mut(h.state_mut());
                    s.ui.selected_layer = if selected { None } else { Some(1) };
                    s.ui.mask.active = true;
                    s.ui.mask.tool = crate::app::LocalAdjustMaskTool::Polygon;
                    s.ui.mask.polygon = vec![[1., 1.], [2., 2.]];
                    s.ui.mask.selected_shape = Some(0);
                }
                click(&mut h, "動かさない範囲を使用");
                if content {
                    click(&mut h, "消す");
                }
                if selected {
                    assert!(session(h.state()).ui.mask.polygon.is_empty());
                    assert!(session(h.state()).ui.mask.selected_shape.is_none());
                    history(&mut h, false);
                    assert_eq!(*edit(h.state()).doc, before);
                } else {
                    assert_eq!(session(h.state()).ui.mask.polygon.len(), 2);
                    assert_eq!(session(h.state()).ui.mask.selected_shape, Some(0));
                }
            }
        }
    }
    fn aspect(h: &mut Harness, ratio: AspectRatio) {
        click(h, "縦横比");
        click(h, ratio.label());
    }
    fn preset(h: &mut Harness) {
        click(h, "プリセット");
        click(h, "ゆっくり寄る");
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
            click(&mut h, "カメラ");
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
            click(&mut h, "カメラ");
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
        click(&mut h, "カメラ");
        // Use actual shortcut edges without the history helper, because this
        // driver polls and uploads the requested result as App normally does.
        click(&mut h, "カメラ");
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
        ask(&mut h, FixedTarget::Camera);
        click(&mut h, "消す");
        aspect(&mut h, AspectRatio::Square);
        history(&mut h, false);
        assert_eq!(edit(h.state()).doc.camera, Some(camera));
        validate_camera_ui(h.state());
        history(&mut h, true);
        assert!(edit(h.state()).doc.camera.is_none());
        history(&mut h, false);
        validate_camera_ui(h.state());
        // Edit only the start frame through its actual numeric widget.
        h.get_all_by_role(egui::accesskit::Role::SpinButton)
            .next()
            .unwrap()
            .click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text("1.1".into()));
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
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
    fn clear_fixed_cancel_keeps_selected_freeze_unconfirmed_polygon() {
        let render = render_state();
        let mut h = harness(&render, fixture(true));
        h.run_steps(3);
        {
            let s = session_mut(h.state_mut());
            s.ui.mask.active = true;
            s.ui.mask.tool = crate::app::LocalAdjustMaskTool::Polygon;
            s.ui.mask.polygon = vec![[1., 1.], [2., 2.]];
            s.ui.mask.selected_shape = Some(0);
        }
        ask(&mut h, FixedTarget::Freeze);
        click(&mut h, "やめる");
        assert_eq!(session(h.state()).ui.mask.polygon.len(), 2);
        assert_eq!(session(h.state()).ui.mask.selected_shape, Some(0));
    }
    #[test]
    fn clear_fixed_active_stroke_cannot_open_confirmation() {
        let render = render_state();
        let mut h = harness(&render, fixture(true));
        h.run_steps(3);
        session_mut(h.state_mut()).ui.mask.active = true;
        h.input_mut().events = vec![
            egui::Event::PointerMoved(egui::pos2(350., 250.)),
            egui::Event::PointerButton {
                pos: egui::pos2(350., 250.),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        h.run_steps(2);
        assert!(edit(h.state()).stroke.is_some());
        assert!(
            h.get_by_label("動かさない範囲を使用")
                .accesskit_node()
                .is_disabled()
        );
        let ctx = h.ctx.clone();
        let d = h.state_mut();
        let mut s = d.app.loop_anim.take().unwrap();
        d.app.apply_loop_anim_modal_action(
            &mut s.0,
            ModalAction::AskClearFixed(FixedTarget::Freeze),
            &ctx,
        );
        d.app.loop_anim = Some(s);
        assert!(matches!(
            session(h.state()).phase,
            LoopAnimPhase::Editing(_)
        ));
        assert!(edit(h.state()).stroke.is_some());
    }

    #[test]
    fn clear_fixed_confirmation_user_exit_and_remote_close_flush_the_unchanged_settings() {
        let render = render_state();
        for target in [FixedTarget::Freeze, FixedTarget::Camera] {
            for reason in [
                LoopAnimCloseReason::User,
                LoopAnimCloseReason::AppExit,
                LoopAnimCloseReason::RemoteAcquired,
            ] {
                let mut h = harness(&render, fixture(true));
                let mut doc = super::super::c2_tests::prepare_file(&mut h.state_mut().app);
                let settings = fixture(true);
                doc.freeze = settings.freeze;
                doc.camera = settings.camera;
                doc.period_s = 4.;
                edit_mut(h.state_mut()).adopt(doc.clone(), false).unwrap();
                let key = opening::source_key(&doc.source);
                let data = crate::data_dir::get();
                let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
                h.state_mut().app.loop_anim_draft_writer = Some(owner.client());
                session_mut(h.state_mut()).autosave = Some(LoopAnimAutosave::new(key.clone(), 0));
                h.run_steps(3);
                ask(&mut h, target);
                h.state_mut().app.close_loop_anim(reason);
                owner.shutdown_and_join();
                assert!(owner.client().errors().is_empty());
                assert_eq!(
                    store::read_draft(&data, &key, doc.source.clone()).unwrap(),
                    Some(doc)
                );
                let deadline = Instant::now() + std::time::Duration::from_secs(30);
                while h.state().app.loop_anim_tail.is_some() {
                    let ctx = h.ctx.clone();
                    h.state_mut().app.poll_loop_anim_tail(&ctx);
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
            }
        }
    }
}
