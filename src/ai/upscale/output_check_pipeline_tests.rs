//! CPU pipeline fixtures; no ORT environment and no real GPU query.
use super::super::runtime::directml::OUTPUT_CHECK_DEVICE_QUERY;
use super::*;
use std::cell::Cell;
use std::rc::Rc;

struct QueryFixture;
impl Drop for QueryFixture {
    fn drop(&mut self) {
        OUTPUT_CHECK_DEVICE_QUERY.with(|slot| {
            slot.replace(None);
        });
    }
}

fn run(
    corrupt: bool,
    route: &'static str,
    directml: bool,
) -> (UpscaledImage, UpscaleTimings, usize) {
    let queries = Rc::new(Cell::new(0));
    let counter = queries.clone();
    let caller = std::thread::current().id();
    OUTPUT_CHECK_DEVICE_QUERY.with(|slot| {
        slot.replace(Some(Box::new(move || {
            assert_eq!(std::thread::current().id(), caller);
            counter.set(counter.get() + 1);
            "0x00000000 S_OK".into()
        })));
    });
    let _fixture = QueryFixture;
    let input =
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(40, 24, image::Rgb([255; 3])));
    let start = std::time::Instant::now();
    let (result, timings) = run_tiled_pipeline(
        &input,
        &Arc::new(AtomicBool::new(false)),
        ModelKind::UpscaleRealEsrganAnime6B,
        2,
        36,
        None,
        None,
        PipelinePrep {
            t_all: start,
            t_prep: start,
            route,
            scale_detect_ms: 0.0,
            scale_detect_hit: true,
        },
        false,
        None,
        |_, cw, ch, idx, _, _| {
            let value = if corrupt { 0.0 } else { 255.0 };
            let message = if route == "trt" {
                TileMessage::Raw {
                    data: vec![value / 255.0; 3 * cw * ch],
                    shape: vec![1, 3, ch as i64, cw as i64],
                    crop_w: cw,
                    crop_h: ch,
                }
            } else {
                TileMessage::Converted(TileOutput {
                    data: vec![value; 3 * cw * ch],
                    width: cw as u32,
                    height: ch as u32,
                })
            };
            Ok((
                message,
                TileTiming {
                    route: if route == "trt_fallback_dml" && idx > 0 {
                        "dml"
                    } else {
                        route
                    },
                    session_serial: (route != "trt").then_some(7),
                    session_run: idx as u64 + 41,
                    session_directml: directml,
                    ..Default::default()
                },
            ))
        },
        |_, _| {},
    )
    .unwrap();
    (result, timings, queries.get())
}

/// The existing blend/finalize path, explicitly without any output inspection.
fn unchecked_reference(value: f32) -> egui::ColorImage {
    let mut r = vec![0.0; 80 * 48];
    let mut g = r.clone();
    let mut b = r.clone();
    let mut weights = r.clone();
    for tile in compute_tiles(40, 24, 36, TILE_OVERLAP) {
        let output = TileOutput {
            data: vec![value; (3 * tile.w * tile.h * 4) as usize],
            width: tile.w * 2,
            height: tile.h * 2,
        };
        parallel::blend_tile(
            None,
            &mut r,
            &mut g,
            &mut b,
            &mut weights,
            80,
            48,
            &output,
            &tile,
            2,
            40,
            24,
            80,
            48,
        );
    }
    egui::ColorImage::new(
        [80, 48],
        parallel::finalize(None, &r, &g, &b, &weights, None, 80, 48),
    )
}

#[test]
fn ai_1128_pipeline_normal_no_suspect_line() {
    let (image, timings, queries) = run(false, "dml", true);
    let summary = &timings.output_check;
    assert!(summary.tiles > 1);
    assert_eq!(summary.suspect, 0);
    assert!(
        summary
            .complete_line(2)
            .contains(&format!("suspect=0/{}", summary.tiles))
    );
    assert!(summary.suspect_line("fixture").is_none());
    assert_eq!(queries, 0);
    assert_eq!(image.image, unchecked_reference(255.0));
}

#[test]
fn ai_1128_pipeline_corrupt_queries_once_and_keeps_result() {
    for route in ["dml", "trt_fallback_dml"] {
        let (image, timings, queries) = run(true, route, true);
        let summary = &timings.output_check;
        assert_eq!(summary.suspect, summary.tiles);
        assert_eq!(summary.first_tile, Some(0));
        assert_eq!(summary.route, route);
        assert_eq!(summary.session_serial, Some(7));
        assert_eq!(summary.first_run, 41);
        assert_eq!(summary.last_run, 40 + summary.tiles as u64);
        let lines: Vec<_> = summary.suspect_line("fixture").into_iter().collect();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].matches("[AI] ai_output_suspect:").count(), 1);
        assert_eq!(queries, 1);
        assert_eq!(image.image, unchecked_reference(0.0));
        assert!(image.used_upscale);
    }
}

#[test]
fn ai_1128_pipeline_trt_and_cpu_do_not_query() {
    for (route, reason) in [("trt", "not_queried(trt)"), ("dml", "not_queried(cpu)")] {
        let (image, timings, queries) = run(true, route, false);
        assert_eq!(queries, 0);
        assert_eq!(
            timings.output_check.device_removed_reason.as_deref(),
            Some(reason)
        );
        assert_eq!(image.image, unchecked_reference(0.0));
    }
}

#[test]
fn ai_1128_timing_excludes_blender_check() {
    let mut timing = TileTiming {
        route: "dml",
        session_run_ms: 3.0,
        ..Default::default()
    };
    let before = timing.accounted_ms();
    timing.output_check_ms = 1000.0;
    assert_eq!(timing.accounted_ms(), before);
}
