//! Exercise the real continuous paint and pixel-operation preparation boundaries.
use super::*;
use crate::ai::sana_colorize::service::{SanaColorizeService, TicketState, test_ticket_for_test};
use crate::app::sana_colorize::EntryAiColorize;
use std::sync::Arc;

fn fixture(
    ctx: &egui::Context,
) -> (
    crate::app::AppTestEnvForTest,
    Arc<SanaColorizeService>,
    crate::app::FinalCompositeKey,
) {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    app.wgpu_render_state = None;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let (service, ticket) = test_ticket_for_test(TicketState::Waiting);
    // The service is shared by App; the ticket remains the independent fixture slot.
    app.install_ai_colorize_service_for_draw_test(Arc::clone(&service));
    let mut current = None;
    for idx in 0..app.items.len() {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.method = crate::colorize::ColorizeMethod::Ai;
        params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
        app.adjustment_page_params.insert(idx, params);
        let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY));
        let texture = ctx.load_texture(
            format!("ai_colorize_draw_{idx}"),
            pixels.clone(),
            egui::TextureOptions::LINEAR,
        );
        app.bind_display_texture_identity(&texture, app.item_id(idx));
        let key = app.final_composite_key_for_pixels(
            app.current_edit_result_key(idx),
            pixels.resolution(),
            app.effective_params(idx),
        );
        let mut entry = crate::app::FinalCompositeEntry::raster(
            None,
            pixels.resolution(),
            pixels.clone(),
            texture,
            egui::TextureOptions::LINEAR,
            true,
        );
        entry.ai_colorize = crate::final_composite::AiColorizeOutcome::Pending {
            ticket: ticket.clone(),
            base: pixels,
        }
        .into();
        app.final_composite_cache.insert(key, entry);
        if idx == 0 {
            current = Some(key);
        }
    }
    (app, service, current.unwrap())
}

#[test]
fn ai_colorize_pending_actual_continuous_draw_records_its_viewport() {
    let ctx = egui::Context::default();
    let (mut app, _service, key) = fixture(&ctx);
    app.reading_flow = ReadingFlow::Vertical;
    let _ = page_turn_submission_tests::frame(&ctx, |ui, ctx| {
        let rect = ui.max_rect();
        app.draw_fs_continuous_reading(ui, ctx, rect, 0, false, FsPageTurnDecision::normal());
    });
    let EntryAiColorize::Pending {
        last_drawn,
        last_paint,
        ..
    } = &app.final_composite_cache[&key].ai_colorize
    else {
        panic!("continuous display retains Pending");
    };
    assert!(last_paint.get().is_some());
    let (viewport, drawn) = last_drawn
        .get()
        .expect("actual continuous paint records its entry");
    assert_eq!(viewport, app.page_turn_destination().viewport);
    assert!(ctx.cumulative_frame_nr_for(viewport).saturating_sub(drawn) <= 1);
    assert!(app.fullscreen_page_layout.page_by_idx(0).is_some());
}

#[test]
fn ai_colorize_capture_and_current_depth_wait_for_terminal_display_pixels() {
    let ctx = egui::Context::default();
    let (mut app, _service, key) = fixture(&ctx);
    let (_, depth) = app.resolve_fs_processed_payload_and_depth(&ctx, 0, false);
    assert!(matches!(
        depth,
        crate::depth_parallax::DepthSourceMaterial::NotYet(_)
    ));
    assert!(matches!(
        app.prepare_capture_pixel_job_with_output_crop_state(&ctx, 0, None, true)
            .unwrap(),
        CapturePixelJobPreparation::WaitingForSource
    ));
    assert!(
        matches!(app.prepare_capture_pixel_job(&ctx, 0), Err(message) if message.contains("完了後に再実行"))
    );
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
        crate::final_composite::AiColorizeOutcome::Failed("terminal fixture".into()).into();
    let (_, depth) = app.resolve_fs_processed_payload_and_depth(&ctx, 0, false);
    assert!(matches!(
        depth,
        crate::depth_parallax::DepthSourceMaterial::Ready { .. }
    ));
    assert!(matches!(
        app.prepare_capture_pixel_job_with_output_crop_state(&ctx, 0, None, true)
            .unwrap(),
        CapturePixelJobPreparation::Ready(_)
    ));
}
