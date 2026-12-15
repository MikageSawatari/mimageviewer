use super::*;

#[test]
fn colorize_mono_worker_and_summary_results_publish_their_residual_to_the_entry() {
    let ctx = egui::Context::default();
    for use_summary in [true, false] {
        let mut app = tests::phase_c_support::setup_app();
        app.items.push(GridItem::Image(PathBuf::from(
            r"G:\colorize-mono-test\entry.png",
        )));
        app.thumbnails.push(ThumbnailState::Pending);
        app.settings.global_preset.colorize.mode = crate::colorize::ColorizeMode::MonochromeOnly;
        app.settings.global_preset.colorize.method = crate::colorize::ColorizeMethod::Ai;
        app.settings.global_preset.brightness = if use_summary { 0.0 } else { 11.0 };
        let source = Arc::new(egui::ColorImage::new(
            [16, 16],
            (0..256)
                .map(|i| {
                    egui::Color32::from_rgb(
                        i as u8,
                        ((i * 67) % 256) as u8,
                        ((i * 113) % 256) as u8,
                    )
                })
                .collect(),
        ));
        let edit_key = app.current_edit_result_key(0);
        app.edit_result_cache
            .insert(edit_key, EditResultEntry::raster(source.clone(), None));
        let params = app.effective_params(0).clone();
        let mut plan = build_final_composite_plan_without_ai(&params, None);
        plan.smart_sharpen = 0;
        let expected = if use_summary {
            app.colorize_mono_summary_cache.insert(
                0,
                ColorizeMonoSummary {
                    edit_key,
                    p95_residual: 12.4,
                },
            );
            let decision = app
                .known_monochrome_only_decision(0, &params)
                .expect("current summary decision");
            plan.colorize_applicable_override = Some(decision);
            decision
        } else {
            let adjusted = crate::adjustment::apply_adjustments_fast(&source, &params);
            ColorizeApplicability::monochrome(
                crate::colorize::near_monochrome_p95_residual(&adjusted),
                params.colorize.mono_tolerance,
            )
        };
        let result = execute_final_composite(source.clone(), plan, &AtomicBool::new(false));
        let FinalCompositeResult::Ready { timing, .. } = &result else {
            panic!("uncancelled result");
        };
        let expected_stats = timing.colorize_stats.expect("measured even without perf");
        let key = app.final_composite_key_for_pixels(edit_key, source.resolution(), &params);
        let (tx, rx) = mpsc::channel();
        assert!(tx.send(result).is_ok());
        let items_generation = app.items_generation;
        app.final_effect_pending.insert(
            key,
            FinalEffectPending {
                ai_colorize_finish: None,
                ai_colorize_priority: None,
                diagnostic: None,
                pdf_metadata: None,
                canonical_dims: None,
                source_size: source.resolution(),
                cancel: Arc::new(AtomicBool::new(false)),
                state: FinalEffectState::Computing(FinalEffectReceiver::Legacy(rx)),
                items_generation,
                output_complete: true,
                ai_applied: None,
                nearest_sampler: false,
                origin: FinalEffectOrigin::LegacyDisplay,
                gpu_diagnostics: Default::default(),
            },
        );
        app.poll_final_effects(&ctx);
        let entry = app
            .final_composite_cache
            .get(&key)
            .expect("worker result adopted");
        assert_eq!(
            entry.colorize_applicability,
            Some(expected),
            "summary={use_summary}"
        );
        assert_eq!(app.current_colorize_applicability(0), Some(expected));
        assert_eq!(entry.colorize_stats, Some(expected_stats));
        assert_eq!(app.current_colorize_stats(0), Some(expected_stats));
    }
}
