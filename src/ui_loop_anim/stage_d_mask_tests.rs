use super::*;

mod gpu_tests {
    use super::*;
    use crate::loop_anim::presets::PresetKind;
    use crate::ui_loop_anim::canvas_tests::gpu_tests::{editing, render_state};
    use std::sync::{atomic::AtomicBool, mpsc};

    #[test]
    fn stage_d_every_preset_selects_the_target_of_its_new_mask() {
        use crate::app::LocalAdjustMaskEditTarget as Target;
        let render = render_state();
        let ctx = egui::Context::default();
        for preset in PresetKind::ALL {
            for previous in [
                Target::None,
                Target::Base,
                Target::OverrideAdd,
                Target::OverrideSubtract,
            ] {
                let mut edit = editing(
                    &render,
                    &ctx,
                    crate::loop_anim::store::test_doc(std::path::Path::new("C:/stage-d.png")),
                    egui::ColorImage::filled([8, 8], egui::Color32::WHITE),
                );
                let mut ui = super::super::tests::state();
                ui.mask.target = previous;
                edit.apply_builtin_preset(&mut ui, preset, false).unwrap();
                let expected = match preset {
                    PresetKind::WaterSurface => Target::Base,
                    PresetKind::SlowZoom => previous,
                    _ => Target::None,
                };
                assert_eq!(ui.mask.target, expected, "{preset:?}, {previous:?}");
            }
        }
    }

    #[test]
    fn stage_d_breath_preset_selects_original_range_for_every_previous_target() {
        use crate::app::LocalAdjustMaskEditTarget as Target;
        let render = render_state();
        let ctx = egui::Context::default();
        for available in [false, true] {
            for previous in [
                Target::Base,
                Target::None,
                Target::OverrideAdd,
                Target::OverrideSubtract,
            ] {
                let original =
                    crate::loop_anim::store::test_doc(std::path::Path::new("C:/stage-d.png"));
                let mut edit = editing(
                    &render,
                    &ctx,
                    original,
                    egui::ColorImage::new([8, 8], vec![egui::Color32::WHITE; 64]),
                );
                let mut ui = super::super::tests::state();
                ui.mask.target = previous;
                let stage_d::PresetAdoption::Adopted(request) = edit
                    .apply_builtin_preset(&mut ui, PresetKind::Breath, available)
                    .unwrap()
                else {
                    panic!("preset must be adopted")
                };
                assert_eq!(request.is_some(), available);
                assert_eq!(ui.mask.target, Target::None);
                let slot = SlotId::Layer(ui.selected_layer.unwrap());
                let mask = mask::mask_ref(&edit.doc, slot).unwrap();
                assert!(matches!(mask.source, local_adjust_core::LocalMask::Full));
                assert!(mask::effective_target(mask, ui.mask.target).is_none());
            }
        }
    }

    #[test]
    fn stage_d_water_preset_accepts_canvas_brush_on_both_layers() {
        let _input = crate::key_input::lock_test_input();
        let render = render_state();
        let ctx = egui::Context::default();
        let mut doc = crate::loop_anim::store::test_doc(std::path::Path::new("C:/stage-d.png"));
        doc.work_size = [64, 48];
        doc.basis.composed_size = doc.work_size;
        let mut edit = editing(
            &render,
            &ctx,
            doc,
            egui::ColorImage::new([64, 48], vec![egui::Color32::WHITE; 64 * 48]),
        );
        let mut ui = super::super::tests::state();
        ui.canvas_mode = CanvasMode::Range;
        edit.apply_builtin_preset(&mut ui, PresetKind::WaterSurface, false)
            .unwrap();
        assert_eq!(canvas_input_owner(&edit.doc, &ui), InputOwner::Mask);
        assert!(ui.mask.paint);
        assert_eq!(ui.mask.tool, crate::app::LocalAdjustMaskTool::Brush);
        let ids = [
            ui.selected_layer.unwrap(),
            edit.doc.layers.last().unwrap().id,
        ];
        assert_ne!(ids[0], ids[1]);
        for id in ids {
            let mode = ui.canvas_mode;
            set_canvas_target(&mut edit, &mut ui, Some(id), mode);
            assert_eq!(canvas_input_owner(&edit.doc, &ui), InputOwner::Mask);
            let slot = SlotId::Layer(id);
            let before = mask::mask_ref(&edit.doc, slot).unwrap().clone();
            let area = crate::ui_loop_anim::canvas_tests::gpu_tests::area();
            let transform = CanvasTransform::fit(area.shrink(8.), [64, 48], ui.zoom, ui.pan);
            let start = transform.point([0.25, 0.4]);
            let end = transform.point([0.65, 0.6]);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![],
                vec![egui::Event::PointerMoved(start), button(start, true)],
                vec![egui::Event::PointerMoved(end), button(end, false)],
            ] {
                ctx.run_ui(
                    egui::RawInput {
                        focused: true,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1280., 800.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui_canvas| {
                        ui_canvas.scope_builder(
                            egui::UiBuilder::new().max_rect(area),
                            |ui_canvas| {
                                canvas(
                                    ui_canvas,
                                    &mut edit,
                                    &mut ui,
                                    0.,
                                    &crate::keymap::Keymap::default(),
                                    &render,
                                    ExportFormat::Mp4,
                                    crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                                )
                                .unwrap();
                            },
                        );
                    },
                )
                .drop_without_applying_deltas();
            }
            assert!(edit.stroke.is_none());
            assert_ne!(mask::mask_ref(&edit.doc, slot).unwrap(), &before);
            let evaluated = local_adjust_core::evaluate_mask_before_expand_rect(
                edit.mask_image.as_ref().as_ref(),
                &mask::mask_ref(&edit.doc, slot).unwrap().as_spec(),
                local_adjust_core::MaskRect::full(64, 48),
            )
            .unwrap();
            assert!(evaluated.iter().any(|alpha| *alpha > 0.));
        }
    }

    #[test]
    fn stage_d_breath_subject_completion_is_part_of_the_single_preset_undo() {
        let render = render_state();
        for (outcome, previous_target) in
            ["success", "cancelled", "failed"]
                .into_iter()
                .flat_map(|outcome| {
                    use crate::app::LocalAdjustMaskEditTarget as Target;
                    [
                        Target::Base,
                        Target::None,
                        Target::OverrideAdd,
                        Target::OverrideSubtract,
                    ]
                    .into_iter()
                    .map(move |target| (outcome, target))
                })
        {
            let ctx = egui::Context::default();
            let original =
                crate::loop_anim::store::test_doc(std::path::Path::new("C:/stage-d.png"));
            let mut edit = editing(
                &render,
                &ctx,
                original.clone(),
                egui::ColorImage::new([8, 8], vec![egui::Color32::WHITE; 64]),
            );
            let mut ui = super::super::tests::state();
            ui.mask.target = previous_target;
            let stage_d::PresetAdoption::Adopted(Some(request)) = edit
                .apply_builtin_preset(&mut ui, PresetKind::Breath, true)
                .unwrap()
            else {
                panic!("preset requests subject inference")
            };
            assert_eq!(request.history, jobs::MaskJobHistory::ExtendPreset);
            assert_eq!(ui.mask.target, crate::app::LocalAdjustMaskEditTarget::None);
            let id = ui.selected_layer.unwrap();
            let added = edit.doc.clone();
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(outcome == "cancelled"));
            let mut s = Session {
                phase: LoopAnimPhase::MaskJobPending {
                    kind: MaskJobKind::Subject,
                    history: jobs::MaskJobHistory::ExtendPreset,
                    job: jobs::MaskJob::controlled(rx, cancel.clone()),
                    lease: None,
                    edit,
                    slot: SlotId::Layer(id),
                },
                ui,
                underlay: [0; 3],
                uploaded_frame: None,
                autosave: None,
                origin: LoopAnimOrigin::New,
                export_options: Default::default(),
            };
            let generated = if outcome == "failed" {
                Err("controlled inference failure".into())
            } else {
                let mut mask = local_adjust_core::SubjectMask::empty(8, 8);
                mask.alpha_mut().fill(0.5);
                Ok(local_adjust_core::LocalMask::Subject(mask))
            };
            tx.send(generated).unwrap();
            let error = s.poll_mask_job();
            assert_eq!(error.is_some(), outcome == "failed");
            assert_eq!(
                s.ui.mask.target,
                crate::app::LocalAdjustMaskEditTarget::None
            );
            let LoopAnimPhase::Editing(edit) = &mut s.phase else {
                unreachable!()
            };
            let completed = edit.doc.clone();
            if outcome == "success" {
                assert_ne!(edit.doc.layers[0].mask, added.layers[0].mask);
                assert_eq!(edit.revision, 2);
                assert_eq!(
                    edit.notice,
                    "プリセット「呼吸する」を入れました: ぷるぷる。今の効果に足しました"
                );
            } else {
                assert_eq!(edit.doc, added);
                assert_eq!(edit.revision, 1);
                assert_eq!(
                    edit.notice,
                    if outcome == "cancelled" {
                        "マスクの処理をキャンセルしました"
                    } else {
                        "controlled inference failure"
                    }
                );
            }
            assert!(edit.history.undo(&mut edit.doc));
            assert_eq!(*edit.doc, original);
            assert!(
                !edit.history.undo(&mut edit.doc),
                "only the preset is one Undo step"
            );
            assert!(edit.history.redo(&mut edit.doc));
            assert_eq!(edit.doc, completed);
            assert!(!edit.history.redo(&mut edit.doc));
        }
    }
}
