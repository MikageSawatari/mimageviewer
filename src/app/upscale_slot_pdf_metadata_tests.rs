//! Exercise accepted PDF render metadata and retained readoption without PDFium or a GPU.
use super::tests::phase_c_support::setup_app;
use super::*;
use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};

#[test]
fn upscale_slot_static_pdf_metadata_round_trips_exact_selection_dims_without_rerender() {
    for (name, content_type, points, expected) in [
        (
            "raster",
            crate::pdf_loader::PdfPageContentType::Raster { w: 12000, h: 18000 },
            crate::pdf_loader::PdfPageSizePoints {
                width: 612.0,
                height: 792.0,
            },
            [12000, 18000],
        ),
        (
            "vector",
            crate::pdf_loader::PdfPageContentType::Vector,
            // Catalog rounds the width to 72.120 pt, which would select 301 px.
            // The accepted exact render metadata must instead retain 300 px.
            crate::pdf_loader::PdfPageSizePoints {
                width: 72.1199,
                height: 144.0,
            },
            [300, 600],
        ),
    ] {
        let mut app = setup_app();
        let source_path = app.tmp.path().join(format!("{name}.pdf"));
        app.settings.ai_feature_mode = crate::settings::AiFeatureMode::Disabled;
        app.settings.global_preset.upscale_model = None;
        app.settings.retained_final_ai_cache_max_entries = 8;
        app.settings.retained_final_ai_cache_max_mib = 8;
        app.items = vec![GridItem::PdfPage {
            pdf_path: source_path,
            page_num: 0,
            content_type: None,
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.fullscreen_idx = Some(0);
        assert!(app.fs_pending.is_empty());
        let generation = app.items_generation;
        assert!(app.enqueue_fs_upload_result_for_generation(
            generation,
            0,
            FsLoadResult::StaticPdf {
                ci: egui::ColorImage::filled([8, 8], egui::Color32::WHITE),
                source_dims: [256, 256],
                page_size_points: points,
                content_type,
            },
            0,
            FsLoadPurpose::for_page(true),
            None,
        ));
        app.poll_prefetch(&egui::Context::default(), PollPrefetchOrigin::TopLevel);
        assert_eq!(
            app.page_dims_cache
                .get_pdf_selection(app.items_generation, 0),
            Some(expected)
        );
        let accepted = app.current_pdf_page_metadata_snapshot(0).unwrap();
        assert_eq!(accepted.selection_dims, Some(expected));
        assert_eq!(accepted.content_type, content_type);
        assert!(app.fs_pending.is_empty());
        assert!(app.fs_upload_backlog.is_empty());

        app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
        app.settings.global_preset.upscale_model = Some("select:1".to_owned());
        app.upscale_selection.publish([
            Some(UpscaleSelectSlot {
                name: "size".to_owned(),
                rule: UpscaleSelectRule::Size {
                    metric: SelectionSizeMetric::LongEdge,
                    threshold: 1024,
                    at_least: None,
                    below: None,
                },
            }),
            None,
            None,
            None,
            None,
        ]);
        let params = app.effective_params(0).clone();
        let admitted = app.admit_display_upscale(0, &params).unwrap();
        assert_eq!(admitted.canonical_dims, Some(expected));
        let key = app
            .final_ai_key_for_pixels(app.current_edit_result_key(0), [8, 8], &params)
            .unwrap();
        let retained_key = app.retained_final_ai_key_for(0, key, [8, 8]).unwrap();
        let pixels = Arc::new(egui::ColorImage::filled([8, 8], egui::Color32::WHITE));
        assert!(app.insert_retained_pdf_final_ai(0, retained_key, pixels));
        let retained_pdf_key = app.retained_pdf_page_key_for(0).unwrap();
        assert_eq!(
            app.retained_pdf_page_cache[&retained_pdf_key]
                .metadata
                .unwrap()
                .selection_dims,
            Some(expected)
        );

        app.bump_items_generation();
        app.page_dims_cache.clear();
        app.fs_cache.clear();
        app.thumbnails.clear();
        if let GridItem::PdfPage { content_type, .. } = &mut app.items[0] {
            *content_type = None;
        }
        assert!(app.admit_display_upscale(0, &params).is_none());
        app.adopt_retained_pdf_page_metadata(0);
        let restored = app.current_pdf_page_metadata_snapshot(0).unwrap();
        assert_eq!(restored.layout_dims, accepted.layout_dims);
        assert_eq!(restored.content_type, accepted.content_type);
        assert_eq!(restored.selection_dims, Some(expected));
        assert_eq!(
            app.admit_display_upscale(0, &params)
                .unwrap()
                .canonical_dims,
            Some(expected)
        );
        assert!(app.fs_cache.is_empty() && app.thumbnails.is_empty());
        assert!(app.fs_pending.is_empty());
        assert!(app.fs_upload_backlog.is_empty());
    }
}
