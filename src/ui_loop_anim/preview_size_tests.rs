use super::*;

mod gpu_tests {
    use super::super::canvas_tests::gpu_tests::{editing, render_state};
    use super::*;
    use crate::depth_export::DepthExportJob;
    use crate::loop_anim::export::LoopAnimExportOutcome;

    fn callback_rects(ctx: &egui::Context) -> Vec<egui::Rect> {
        fn collect(shape: &egui::Shape, rects: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Vec(children) => {
                    for child in children {
                        collect(child, rects);
                    }
                }
                egui::Shape::Callback(callback) => rects.push(callback.rect),
                _ => {}
            }
        }
        ctx.graphics(|graphics| {
            let mut rects = Vec::new();
            if let Some(list) = graphics.get(modal_layer()) {
                for clipped in list.all_entries() {
                    collect(&clipped.shape, &mut rects);
                }
            }
            rects
        })
    }

    #[test]
    fn fixed_export_phases_preview_selected_output_size_instead_of_available_size() {
        let render = render_state();
        let app = super::super::tests::app();
        #[cfg(windows)]
        crate::key_input::arm_test_synthetic_input(0xE1094, egui::ViewportId::ROOT);
        for phase in ["dialog", "exporting", "done"] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut doc = crate::loop_anim::store::test_doc(&app.tmp.path().join("source.png"));
            doc.work_size = [1000, 5];
            doc.basis.composed_size = doc.work_size;
            doc.camera = Some(CameraMotion::new(AspectRatio::Source));
            let options =
                LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Source);
            assert_eq!(options.long_edge, 720);
            options.validate(&doc).unwrap();
            let output = options.canvas_size(&doc);
            assert_eq!(output, [720, 4]);
            let available = options.preview_size(&doc);
            assert_eq!(available, [1000, 4]);
            assert_ne!(available[0] * output[1], output[0] * available[1]);
            let edit = editing(
                &render,
                &ctx,
                doc.clone(),
                egui::ColorImage::new([1000, 5], vec![egui::Color32::WHITE; 5000]),
            );
            let phase = match phase {
                "dialog" => LoopAnimPhase::ExportDialog {
                    frozen_phase: 0.375,
                    edit,
                    dialog: export_dialog::Dialog::new(
                        &doc,
                        options.clone(),
                        app.tmp.path().join("source.png"),
                        None,
                        app.tmp.path().join("books"),
                    ),
                },
                "exporting" => {
                    let (job, _terminal, _cancel) =
                        DepthExportJob::<LoopAnimExportOutcome>::controlled_typed_for_test();
                    LoopAnimPhase::Exporting {
                        frozen_phase: 0.375,
                        edit,
                        operation: exporting::Operation {
                            job: job.into(),
                            allocation_bytes: crate::loop_anim::export::allocation_bytes(output),
                            options: options.clone(),
                            completed: 0,
                            total: 60,
                            stopping: false,
                            started: Instant::now(),
                            _lease: Arc::new(app.local_ai_activity_lease()),
                        },
                    }
                }
                "done" => LoopAnimPhase::ExportDone {
                    frozen_phase: 0.375,
                    edit,
                    summary: exporting::Summary {
                        path: app.tmp.path().join("output.mp4"),
                        size: output,
                        bytes: Some(1),
                        warnings: Vec::new(),
                        notice: String::new(),
                    },
                },
                _ => unreachable!(),
            };
            let mut session = Session {
                phase,
                ui: super::super::tests::state(),
                underlay: doc.underlay,
                uploaded_frame: None,
                autosave: None,
                origin: LoopAnimOrigin::New,
                export_options: options,
            };
            let started = Instant::now();
            session.ui.playback = Playback::Playing {
                started,
                position: 0.1,
            };
            let mut rects = Vec::new();
            // Area's first pass measures its size with an invisible painter
            // (callbacks become Noop). Keep the same Context/session and inspect
            // the following visible pass, as other modal fixtures warm up first.
            for pass in 0..3 {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1093., 614.),
                        )),
                        focused: true,
                        ..Default::default()
                    },
                    |ui| {
                        let (close, job, _) = draw_session_with_input(
                            ui.ctx(),
                            &mut session,
                            started + std::time::Duration::from_millis(pass * 1375),
                            &app.keymap,
                            Some(&render),
                            false,
                            crate::app::LocalAdjustMaskColorPreset::PinkCyan.colors(),
                        )
                        .unwrap();
                        assert!(!close && job.is_none());
                        assert_eq!(
                            ui.ctx().data(|data| data.get_temp::<f32>(egui::Id::unique(
                                "loop_anim_frozen_canvas_phase"
                            ))),
                            Some(0.375)
                        );
                        if pass == 1 {
                            rects = callback_rects(ui.ctx());
                            assert!(
                                super::super::tests::modal_text_shapes(ui.ctx()).iter().all(
                                    |text| {
                                        !matches!(
                                            text.galley.job.text.as_str(),
                                            "編集" | "プレビュー"
                                        )
                                    }
                                ),
                                "frozen child phases must not have two-view headings"
                            );
                        }
                    },
                )
                .drop_without_applying_deltas();
            }
            assert_eq!(rects.len(), 1, "one production preview callback");
            let shown = rects[0];
            let output_ratio = output[0] as f32 / output[1] as f32;
            // The callback rect is laid out in f32 logical points. This only
            // allows geometry arithmetic roundoff; the old 250:1 is far away
            // from the selected 180:1 output tested here.
            assert!((shown.width() / shown.height() - output_ratio).abs() < 0.01);
        }
    }
}
