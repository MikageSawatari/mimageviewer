use super::*;
use egui_kittest::kittest::Queryable;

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
        assert!(state.request.is_some());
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
        assert!(state.request.is_some(), "mask content kind {kind}");
        assert!(!state.changed);
        assert_eq!(state.doc, before);
    }
}

mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;
    use crate::loop_anim::{
        autosave::LoopAnimAutosave, draft_writer::LoopAnimDraftProcessOwner, store,
    };

    fn session(render: &egui_wgpu::RenderState, ctx: &egui::Context, doc: LoopAnimDoc) -> Session {
        Session {
            underlay: doc.underlay,
            phase: LoopAnimPhase::Editing(editing(
                render,
                ctx,
                doc,
                egui::ColorImage::new([8, 8], vec![egui::Color32::WHITE; 64]),
            )),
            ui: super::super::tests::state(),
            uploaded_frame: None,
            autosave: None,
            origin: LoopAnimOrigin::New,
            export_options: Default::default(),
        }
    }
    fn ask(
        app: &mut App,
        render: &egui_wgpu::RenderState,
        ctx: &egui::Context,
        doc: LoopAnimDoc,
        target: FixedTarget,
    ) -> Session {
        let panel = uncheck(doc.clone(), target);
        assert_eq!(panel.doc, doc);
        assert!(!panel.changed);
        let target = panel
            .request
            .expect("content must request the child screen");
        let mut s = session(render, ctx, doc);
        app.apply_loop_anim_modal_action(&mut s, ModalAction::AskClearFixed(target), ctx);
        assert!(matches!(s.phase, LoopAnimPhase::ConfirmClearFixed { .. }));
        s
    }
    fn edit(s: &mut Session) -> &mut Editing {
        match &mut s.phase {
            LoopAnimPhase::Editing(edit) | LoopAnimPhase::ConfirmClearFixed { edit, .. } => edit,
            _ => panic!("expected adopted edit"),
        }
    }
    struct ChildState {
        s: Session,
        action: ModalAction,
        close: bool,
    }
    fn child(
        render: &egui_wgpu::RenderState,
        s: Session,
        size: egui::Vec2,
        button: Option<&str>,
        key: Option<egui::Key>,
    ) -> ChildState {
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        let render = render.clone();
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(size)
            .build_ui_state(
                move |ui, state: &mut ChildState| {
                    let (close, job, action) = draw_session_with_input(
                        ui.ctx(),
                        &mut state.s,
                        Instant::now(),
                        &crate::keymap::Keymap::default(),
                        Some(&render),
                        false,
                    )
                    .unwrap();
                    assert!(job.is_none());
                    state.close |= close;
                    if !matches!(action, ModalAction::None) {
                        state.action = action;
                    }
                },
                ChildState {
                    s,
                    action: ModalAction::None,
                    close: false,
                },
            );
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
                "{label} clipped"
            );
        }
        if let Some(button) = button {
            h.get_by_label(button).click();
        }
        if let Some(key) = key {
            h.key_press(key);
        }
        h.run_steps(3);
        h.into_state()
    }

    #[test]
    fn clear_fixed_real_confirmation_delete_adopts_one_undo_and_initial_delete_also_adopts() {
        let render = render_state();
        let mut app = super::super::tests::app();
        for target in [FixedTarget::Freeze, FixedTarget::Camera] {
            let ctx = egui::Context::default();
            let before = fixture(true);
            let s = ask(&mut app, &render, &ctx, before.clone(), target);
            let mut child = child(&render, s, egui::vec2(1093., 614.), Some("消す"), None);
            assert!(!child.close);
            assert!(matches!(child.action, ModalAction::ClearFixed));
            app.apply_loop_anim_modal_action(&mut child.s, child.action, &ctx);
            let e = edit(&mut child.s);
            match target {
                FixedTarget::Freeze => assert!(e.doc.freeze.is_none()),
                FixedTarget::Camera => assert!(e.doc.camera.is_none()),
            }
            assert_eq!(e.revision, 1);
            assert!(e.history.undo(&mut e.doc));
            assert_eq!(*e.doc, before);
            assert!(!e.history.undo(&mut e.doc));
            assert!(e.history.redo(&mut e.doc));
            let before = fixture(false);
            let panel = uncheck(before.clone(), target);
            let mut s = session(&render, &ctx, before.clone());
            edit(&mut s).adopt(panel.doc, false).unwrap();
            assert_eq!(edit(&mut s).revision, 1);
            let e = edit(&mut s);
            assert!(e.history.undo(&mut e.doc));
            assert_eq!(*e.doc, before);
        }
    }

    #[test]
    fn clear_fixed_cancel_button_title_cross_escape_and_space_preserve_document_and_history() {
        let render = render_state();
        let mut app = super::super::tests::app();
        for target in [FixedTarget::Freeze, FixedTarget::Camera] {
            for (button, key, cancel) in [
                (Some("やめる"), None, true),
                (Some("×"), None, true),
                (None, Some(egui::Key::Escape), true),
                (None, Some(egui::Key::Space), false),
                (None, Some(egui::Key::Enter), false),
            ] {
                let ctx = egui::Context::default();
                let before = fixture(true);
                let s = ask(&mut app, &render, &ctx, before.clone(), target);
                let mut child = child(&render, s, egui::vec2(546.5, 307.), button, key);
                assert!(!child.close, "child input must not close its parent");
                assert!(matches!(child.s.ui.playback, Playback::Paused(_)));
                if cancel {
                    assert!(matches!(child.action, ModalAction::CancelClearFixed));
                    app.apply_loop_anim_modal_action(&mut child.s, child.action, &ctx);
                    assert!(matches!(child.s.phase, LoopAnimPhase::Editing(_)));
                } else {
                    assert!(matches!(child.action, ModalAction::None));
                }
                let e = edit(&mut child.s);
                assert_eq!(*e.doc, before);
                assert_eq!(e.revision, 0);
                assert!(!e.history.undo(&mut e.doc));
                if cancel {
                    let panel = uncheck((*e.doc).clone(), target);
                    assert!(panel.request.is_some(), "cancel left the checkbox checked");
                    assert_eq!(panel.doc, before);
                }
            }
        }
    }

    #[test]
    fn clear_fixed_active_stroke_cannot_open_confirmation() {
        let render = render_state();
        let mut app = super::super::tests::app();
        let ctx = egui::Context::default();
        let before = fixture(true);
        let mut s = session(&render, &ctx, before.clone());
        let transform = CanvasTransform::fit(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100., 100.)),
            before.work_size,
            1.,
            egui::Vec2::ZERO,
        );
        let e = edit(&mut s);
        e.stroke = mask::start(
            e.doc.clone(),
            SlotId::Freeze,
            &mut MaskUi::default(),
            &e.source,
            &transform,
            [0.5, 0.5],
        );
        assert!(e.stroke.is_some());
        app.apply_loop_anim_modal_action(
            &mut s,
            ModalAction::AskClearFixed(FixedTarget::Freeze),
            &ctx,
        );
        assert!(matches!(s.phase, LoopAnimPhase::Editing(_)));
        assert!(edit(&mut s).stroke.is_some());
        assert_eq!(*edit(&mut s).doc, before);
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
                let mut app = super::super::tests::app();
                let mut doc = super::super::c2_tests::prepare_file(&mut app);
                let settings = fixture(true);
                doc.freeze = settings.freeze;
                doc.camera = settings.camera;
                let key = opening::source_key(&doc.source);
                let data = crate::data_dir::get();
                let mut owner = LoopAnimDraftProcessOwner::start(data.clone()).unwrap();
                app.loop_anim_draft_writer = Some(owner.client());
                let ctx = egui::Context::default();
                let mut s = ask(&mut app, &render, &ctx, doc.clone(), target);
                // A previously adopted edit is dirty when the child opens.
                let mut changed = doc.clone();
                changed.period_s = 4.;
                edit(&mut s).adopt(changed.clone(), false).unwrap();
                s.autosave = Some(LoopAnimAutosave::new(key.clone(), 0));
                app.loop_anim = Some(LoopAnimSession(Box::new(s)));
                app.close_loop_anim(reason);
                assert!(app.loop_anim.is_none());
                owner.shutdown_and_join();
                assert!(owner.client().errors().is_empty());
                assert_eq!(
                    store::read_draft(&data, &key, changed.source.clone()).unwrap(),
                    Some(changed)
                );
                let deadline = Instant::now() + std::time::Duration::from_secs(30);
                while app.loop_anim_tail.is_some() {
                    app.poll_loop_anim_tail(&ctx);
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
            }
        }
    }
}
