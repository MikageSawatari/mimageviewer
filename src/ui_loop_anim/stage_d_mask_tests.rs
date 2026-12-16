use super::*;

mod gpu_tests {
    use super::*;
    use crate::loop_anim::presets::{PresetKind, apply_preset};
    use crate::ui_loop_anim::canvas_tests::gpu_tests::{editing, render_state};
    use std::sync::{atomic::AtomicBool, mpsc};

    #[test]
    fn stage_d_breath_subject_completion_is_part_of_the_single_preset_undo() {
        let render = render_state();
        for outcome in ["success", "cancelled", "failed"] {
            let ctx = egui::Context::default();
            let original =
                crate::loop_anim::store::test_doc(std::path::Path::new("C:/stage-d.png"));
            let preset = apply_preset(&original, PresetKind::Breath, AspectRatio::Source).unwrap();
            let id = preset.selected_layer.unwrap();
            let mut edit = editing(
                &render,
                &ctx,
                original.clone(),
                egui::ColorImage::new([8, 8], vec![egui::Color32::WHITE; 64]),
            );
            edit.adopt(preset.doc, false).unwrap();
            let added = edit.doc.clone();
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(outcome == "cancelled"));
            let mut ui = super::super::tests::state();
            ui.selected_layer = Some(id);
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
            let LoopAnimPhase::Editing(edit) = &mut s.phase else {
                unreachable!()
            };
            let completed = edit.doc.clone();
            if outcome == "success" {
                assert_ne!(edit.doc.layers[0].mask, added.layers[0].mask);
                assert_eq!(edit.revision, 2);
                assert!(edit.notice.is_empty());
            } else {
                assert_eq!(edit.doc, added);
                assert_eq!(edit.revision, 1);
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
