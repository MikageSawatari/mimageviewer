//! CPU pipeline fixtures; no ORT environment and no real GPU query.
use super::super::runtime::directml::{OUTPUT_CHECK_DEVICE_QUERY, RegistrationRoute};
use super::*;
use std::cell::RefCell;
use std::rc::Rc;

struct QueryFixture;
impl Drop for QueryFixture {
    fn drop(&mut self) {
        OUTPUT_CHECK_DEVICE_QUERY.with(|slot| {
            slot.replace(None);
        });
    }
}

#[derive(Clone, Copy)]
struct TileSpec {
    route: &'static str,
    corrupt: bool,
    serial: Option<u64>,
    run: u64,
    target: Option<RegistrationRoute>,
}

fn run_specs(
    specs: &[TileSpec],
) -> (
    UpscaledImage,
    UpscaleTimings,
    Vec<RegistrationRoute>,
    Vec<String>,
) {
    let queries = Rc::new(RefCell::new(Vec::new()));
    let counter = queries.clone();
    let caller = std::thread::current().id();
    OUTPUT_CHECK_DEVICE_QUERY.with(|slot| {
        slot.replace(Some(Box::new(move |target| {
            assert_eq!(std::thread::current().id(), caller);
            counter.borrow_mut().push(target);
            "0x00000000 S_OK".into()
        })));
    });
    let _fixture = QueryFixture;
    let input =
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(40, 24, image::Rgb([255; 3])));
    let start = std::time::Instant::now();
    let (result, logs) = crate::logger::capture_for_test(|| {
        run_tiled_pipeline(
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
                route: specs[0].route,
                scale_detect_ms: 0.0,
                scale_detect_hit: true,
            },
            false,
            None,
            |_, cw, ch, idx, count, _| {
                assert_eq!(count, specs.len());
                let spec = specs[idx];
                let value = if spec.corrupt { 0.0 } else { 255.0 };
                let message = if spec.route == "trt" {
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
                        route: spec.route,
                        session_serial: spec.serial,
                        session_run: spec.run,
                        session_target: spec.target,
                        ..Default::default()
                    },
                ))
            },
            |_, _| {},
        )
    });
    let (result, timings) = result.unwrap();
    let targets = queries.borrow().clone();
    (result, timings, targets, logs)
}

fn run(
    corrupt: bool,
    route: &'static str,
    directml: bool,
) -> (
    UpscaledImage,
    UpscaleTimings,
    Vec<RegistrationRoute>,
    Vec<String>,
) {
    let first = TileSpec {
        route,
        corrupt,
        serial: (route != "trt").then_some(7),
        run: 41,
        target: (route != "trt").then_some(if directml {
            RegistrationRoute::Selected(2)
        } else {
            RegistrationRoute::Cpu
        }),
    };
    run_specs(&[
        first,
        TileSpec {
            route: if route == "trt_fallback_dml" {
                "dml"
            } else {
                route
            },
            run: 42,
            ..first
        },
    ])
}

fn suspect_lines(logs: &[String]) -> usize {
    logs.iter()
        .filter(|line| line.contains("[AI] ai_output_suspect:"))
        .count()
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
    let (image, timings, queries, logs) = run(false, "dml", true);
    let summary = &timings.output_check;
    assert!(summary.tiles > 1);
    assert_eq!(summary.suspect, 0);
    assert!(
        summary
            .complete_line(2, "fixture")
            .contains(&format!("suspect=0/{}", summary.tiles))
    );
    assert!(summary.suspect_line("fixture").is_none());
    assert_eq!(suspect_lines(&logs), 0);
    assert!(queries.is_empty());
    assert_eq!(image.image, unchecked_reference(255.0));
}

#[test]
fn ai_1128_pipeline_corrupt_queries_once_and_keeps_result() {
    for route in ["dml", "trt_fallback_dml"] {
        let (image, timings, queries, logs) = run(true, route, true);
        let summary = &timings.output_check;
        assert_eq!(summary.suspect, summary.tiles);
        assert_eq!(summary.first_tile, Some(0));
        assert_eq!(summary.route, route);
        assert_eq!(summary.session_serial, Some(7));
        assert_eq!(summary.first_run, 41);
        assert_eq!(summary.last_run, 40 + summary.tiles as u64);
        assert_eq!(suspect_lines(&logs), 1);
        assert_eq!(queries, [RegistrationRoute::Selected(2)]);
        assert_eq!(image.image, unchecked_reference(0.0));
        assert!(image.used_upscale);
    }
}

#[test]
fn ai_1128_pipeline_trt_and_cpu_do_not_query() {
    for (route, reason) in [("trt", "not_queried(trt)"), ("dml", "not_queried(cpu)")] {
        let (image, timings, queries, logs) = run(true, route, false);
        assert!(queries.is_empty());
        assert_eq!(suspect_lines(&logs), 1);
        assert_eq!(
            timings.output_check.device_removed_reason.as_deref(),
            Some(reason)
        );
        assert_eq!(image.image, unchecked_reference(0.0));
    }
}

#[test]
fn ai_1128_pipeline_in_process_trt_has_no_directml_target() {
    // The in-process TRT/bench path has a local serial, but no DML registration.
    let tile = TileSpec {
        route: "dml",
        corrupt: true,
        serial: Some(7),
        run: 12,
        target: Some(RegistrationRoute::None),
    };
    let (_, timings, queries, logs) = run_specs(&[tile, TileSpec { run: 13, ..tile }]);
    assert!(queries.is_empty());
    assert_eq!(suspect_lines(&logs), 1);
    assert_eq!(
        timings.output_check.device_removed_reason.as_deref(),
        Some("not_queried(no_directml_target)")
    );
    assert!(logs.iter().any(|line| line.contains(
        "suspect_session=#7 run=12, device_removed_reason=not_queried(no_directml_target)"
    )));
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

#[test]
fn ai_1128_pipeline_trt_then_dml_queries_first_suspect_target() {
    let trt = TileSpec {
        route: "trt",
        corrupt: false,
        serial: None,
        run: 0,
        target: None,
    };
    let dml = TileSpec {
        route: "trt_fallback_dml",
        corrupt: true,
        serial: Some(9),
        run: 5,
        target: Some(RegistrationRoute::OrtDefault),
    };
    let (_, timings, queries, logs) = run_specs(&[trt, dml]);
    let summary = timings.output_check;
    assert_eq!(summary.route, "trt_fallback_dml");
    assert_eq!(summary.session_serial, Some(9));
    assert_eq!((summary.first_run, summary.last_run), (5, 5));
    assert_eq!(summary.first_tile, Some(1));
    assert_eq!(queries, [RegistrationRoute::OrtDefault]);
    assert_eq!(suspect_lines(&logs), 1);
}

#[test]
fn ai_1128_pipeline_only_trt_corrupt_before_dml_does_not_query() {
    let trt = TileSpec {
        route: "trt",
        corrupt: true,
        serial: None,
        run: 0,
        target: None,
    };
    let dml = TileSpec {
        route: "trt_fallback_dml",
        corrupt: false,
        serial: Some(9),
        run: 5,
        target: Some(RegistrationRoute::Selected(2)),
    };
    let (_, timings, queries, logs) = run_specs(&[trt, dml]);
    let summary = timings.output_check;
    assert_eq!(summary.route, "trt_fallback_dml");
    assert_eq!(summary.session_serial, Some(9));
    assert_eq!((summary.first_run, summary.last_run), (5, 5));
    assert_eq!(summary.first_tile, Some(0));
    assert_eq!(
        summary.device_removed_reason.as_deref(),
        Some("not_queried(trt)")
    );
    assert!(queries.is_empty());
    assert_eq!(suspect_lines(&logs), 1);
    assert!(
        logs.iter().any(
            |line| line.contains("suspect_session=trt, device_removed_reason=not_queried(trt)")
        )
    );
}

#[test]
fn ai_1128_pipeline_mixed_local_targets_query_first_suspect_session() {
    for (first, second) in [
        (
            RegistrationRoute::Selected(2),
            RegistrationRoute::OrtDefault,
        ),
        (
            RegistrationRoute::OrtDefault,
            RegistrationRoute::Selected(2),
        ),
    ] {
        let a = TileSpec {
            route: "dml",
            corrupt: true,
            serial: Some(7),
            run: 41,
            target: Some(first),
        };
        let b = TileSpec {
            serial: Some(8),
            run: 1,
            target: Some(second),
            ..a
        };
        let (_, timings, queries, logs) = run_specs(&[a, b]);
        assert_eq!(queries, [first]);
        assert_eq!(timings.output_check.query_target, Some(first));
        assert_eq!(timings.output_check.suspect, 2);
        assert_eq!(suspect_lines(&logs), 1);
        // Both tiles are corrupt: #7 owns the query; completion retains #8.
        let suspect_line = logs
            .iter()
            .find(|line| line.contains("[AI] ai_output_suspect:"))
            .unwrap();
        assert!(suspect_line.contains("suspect_session=#7 run=41,"));
        assert!(logs.iter().any(|line| {
            line.contains("[AI] Upscale complete:") && line.contains("session=#8 runs=1..1,")
        }));
    }
}
