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
    let (result, queries, logs) = run_specs_result(
        specs,
        ModelKind::UpscaleRealEsrganAnime6B.into(),
        Completion::Success,
    );
    let (image, timings) = result.unwrap();
    (image, timings, queries, logs)
}

#[derive(Clone, Copy)]
enum Completion {
    Success,
    Cancel,
    Error,
    FirstSuspectOnly,
    RoughOnly,
    LineArtBlack,
}

fn pipeline_input(completion: Completion) -> image::DynamicImage {
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(40, 24, |x, _| {
        let value = if matches!(completion, Completion::LineArtBlack) && x % 16 == 0 {
            0
        } else {
            255
        };
        image::Rgb([value; 3])
    }))
}

fn run_specs_result(
    specs: &[TileSpec],
    model: UpscaleModelRef,
    completion: Completion,
) -> (
    Result<(UpscaledImage, UpscaleTimings), AiError>,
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
            super::super::runtime::directml::DeviceQueryResult::Hresult(0)
        })));
    });
    let _fixture = QueryFixture;
    let input = pipeline_input(completion);
    let start = std::time::Instant::now();
    let cancel = Arc::new(AtomicBool::new(false));
    let (result, logs) = crate::logger::capture_for_test(|| {
        run_tiled_pipeline(
            &input,
            &cancel,
            model,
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
                if idx + 1 == count {
                    match completion {
                        Completion::Success
                        | Completion::FirstSuspectOnly
                        | Completion::RoughOnly
                        | Completion::LineArtBlack => {}
                        Completion::Cancel => cancel.store(true, Ordering::Relaxed),
                        Completion::Error => {
                            return Err(AiError::ImageProcessing("injected".into()));
                        }
                    }
                }
                let spec = specs[idx];
                let value = if idx == 0 && matches!(completion, Completion::FirstSuspectOnly) {
                    200.0
                } else if spec.corrupt || matches!(completion, Completion::LineArtBlack) {
                    0.0
                } else {
                    255.0
                };
                let data: Vec<f32> = (0..3 * cw * ch)
                    .map(|i| {
                        if matches!(completion, Completion::RoughOnly) {
                            if (i % cw) % 2 == 0 { 255.0 } else { 186.8 }
                        } else {
                            value
                        }
                    })
                    .collect();
                let message = if spec.route == "trt" {
                    TileMessage::Raw {
                        data: data.into_iter().map(|v| v / 255.0).collect(),
                        shape: vec![1, 3, ch as i64, cw as i64],
                        crop_w: cw,
                        crop_h: ch,
                    }
                } else {
                    TileMessage::Converted(TileOutput {
                        data,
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
    let targets = queries.borrow().clone();
    (result, targets, logs)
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
            .as_str()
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
    assert!(logs.iter().any(|line| {
        line.contains(
            crate::safe_format!(
                "suspect_session={}, device_removed_reason={}",
                String::from("#7 run=12"),
                String::from("not_queried(no_directml_target)")
            )
            .as_str(),
        )
    }));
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
    assert!(logs.iter().any(|line| {
        line.contains(
            crate::safe_format!(
                "suspect_session={}, device_removed_reason={}",
                String::from("trt"),
                String::from("not_queried(trt)")
            )
            .as_str(),
        )
    }));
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
        assert!(suspect_line.contains(
            crate::safe_format!("suspect_session={},", String::from("#7 run=41")).as_str()
        ));
        assert!(logs.iter().any(|line| {
            line.contains("[AI] Upscale complete:") && line.contains("session=#8 runs=1..1,")
        }));
    }
}

struct OfferFixture;
impl Drop for OfferFixture {
    fn drop(&mut self) {
        super::super::failure_notice::TEST_OFFER.with(|slot| {
            slot.replace(None);
        });
    }
}

#[test]
fn ai_1201_pipeline_notice_only_first_successful_builtin_failure() {
    use super::super::failure_notice::{Environment, NoticeState, TEST_OFFER};
    use crate::ai::model_catalog::UserModelId;
    let state = Rc::new(NoticeState::default());
    state.install(&egui::Context::default());
    let observed = state.clone();
    let environment_queries = Rc::new(RefCell::new(0));
    let queries = environment_queries.clone();
    let provenance = Rc::new(RefCell::new(Vec::new()));
    let captured = provenance.clone();
    TEST_OFFER.with(|slot| {
        slot.replace(Some(Box::new(move |summary, model, scale, w, h| {
            captured
                .borrow_mut()
                .push((summary.first_suspect, summary.device_query));
            observed.offer_sync(summary, model, scale, w, h, || {
                *queries.borrow_mut() += 1;
                Environment::default()
            });
        })));
    });
    let _fixture = OfferFixture;
    let tile = TileSpec {
        route: "dml",
        corrupt: true,
        serial: Some(7),
        run: 41,
        target: Some(RegistrationRoute::Selected(2)),
    };
    let specs = [tile, TileSpec { run: 42, ..tile }];
    let builtin = ModelKind::UpscaleRealEsrganAnime6B.into();
    let normal = [TileSpec {
        corrupt: false,
        ..tile
    }; 2];
    assert!(
        run_specs_result(&normal, builtin, Completion::Success)
            .0
            .is_ok()
    );
    assert!(state.report.get().is_none());
    assert_eq!(*environment_queries.borrow(), 0);
    for completion in [Completion::Cancel, Completion::Error] {
        assert!(run_specs_result(&specs, builtin, completion).0.is_err());
        assert!(state.report.get().is_none());
    }
    assert_eq!(
        provenance.borrow().len(),
        1,
        "failed pipeline must never offer"
    );
    let user = UpscaleModelRef::User(UserModelId([1; 16]));
    assert!(
        run_specs_result(&specs, user, Completion::Success)
            .0
            .is_ok()
    );
    assert!(state.report.get().is_none());
    assert_eq!(*environment_queries.borrow(), 0);
    for expected_queries in [1, 1] {
        let (result, device_queries, _) = run_specs_result(&specs, builtin, Completion::Success);
        let (image, timings) = result.unwrap();
        assert_eq!(device_queries, [RegistrationRoute::Selected(2)]);
        assert_eq!(timings.output_check.clear_failure_tiles, 2);
        assert_eq!(image.image, unchecked_reference(0.0));
        assert_eq!(*environment_queries.borrow(), expected_queries);
        assert!(state.report.get().is_some());
    }
    let last = *provenance.borrow().last().unwrap();
    assert_eq!(
        last.0,
        Some(FirstSuspectProvenance::Local {
            route: LocalInferenceRoute::DirectMl,
            serial: Some(7),
            run: 41,
            target: RegistrationRoute::Selected(2),
        })
    );
    assert_eq!(
        last.1,
        Some(super::super::runtime::directml::DeviceQueryResult::Hresult(
            0
        ))
    );
}

#[test]
fn ai_1201_pipeline_mangajanai_rough_only_does_not_create_report() {
    use super::super::failure_notice::{Environment, NoticeState, TEST_OFFER};
    use crate::ai::model_catalog::UserModelId;
    let mut cases = vec![
        (
            UpscaleModelRef::Builtin(ModelKind::UpscaleRealEsrganX4Plus),
            true,
            true,
        ),
        (UpscaleModelRef::User(UserModelId([1; 16])), true, false),
    ];
    cases.extend(
        crate::mangajanai_addon::MODELS
            .iter()
            .map(|entry| (UpscaleModelRef::Builtin(entry.kind), false, false)),
    );
    let tile = TileSpec {
        route: "dml",
        corrupt: false,
        serial: Some(7),
        run: 41,
        target: Some(RegistrationRoute::Selected(2)),
    };
    let specs = [tile, TileSpec { run: 42, ..tile }];
    let mut diagnostic_values = None;
    let mut pixels = None;
    for (model, clear, report_expected) in cases {
        let state = Rc::new(NoticeState::default());
        state.install(&egui::Context::default());
        let observed = state.clone();
        let environment_queries = Rc::new(RefCell::new(0));
        let queries = environment_queries.clone();
        TEST_OFFER.with(|slot| {
            slot.replace(Some(Box::new(move |summary, model, scale, w, h| {
                observed.offer_sync(summary, model, scale, w, h, || {
                    *queries.borrow_mut() += 1;
                    Environment::default()
                });
            })));
        });
        let _fixture = OfferFixture;
        let (result, device_queries, logs) = run_specs_result(&specs, model, Completion::RoughOnly);
        let (image, timings) = result.unwrap();
        let summary = timings.output_check;
        assert_eq!(summary.suspect, summary.tiles);
        assert_eq!(
            summary.clear_failure_tiles,
            if clear { summary.tiles } else { 0 },
            "{model:?}"
        );
        assert!(summary.max_cell_diff < 60.0);
        assert!(summary.max_out_rough > 48.0);
        assert_eq!(summary.paired_in_rough, 0.0);
        assert_eq!(state.report.get().is_some(), report_expected, "{model:?}");
        assert_eq!(*environment_queries.borrow(), usize::from(report_expected));
        // Suspect diagnostics and the existing device query are model independent.
        assert_eq!(device_queries, [RegistrationRoute::Selected(2)]);
        assert_eq!(suspect_lines(&logs), 1);
        let measured = (
            summary.suspect,
            summary.max_cell_diff,
            summary.max_out_rough,
            summary.paired_in_rough,
            summary.nan,
        );
        if let Some(expected) = diagnostic_values {
            assert_eq!(measured, expected);
        }
        diagnostic_values = Some(measured);
        if let Some(expected) = &pixels {
            assert_eq!(&image.image, expected);
        }
        pixels = Some(image.image);
    }
}

#[test]
fn ai_1201_pipeline_line_art_black_uses_model_roughness_limit() {
    use super::super::failure_notice::{Environment, NoticeState, TEST_OFFER};

    let input = pipeline_input(Completion::LineArtBlack).to_rgb8();
    let tiles = compute_tiles(input.width(), input.height(), 36, TILE_OVERLAP);
    assert_eq!(tiles.len(), 2);
    // Validate every tile, not only the roughness paired with the request's
    // maximum output roughness. Black output leaves only cell/NaN detection.
    for (index, tile) in tiles.iter().enumerate() {
        let output = TileOutput {
            data: vec![0.0; (3 * tile.w * tile.h * 4) as usize],
            width: tile.w * 2,
            height: tile.h * 2,
        };
        let measured = output_check::check(
            &input,
            tile,
            &output,
            2,
            &mut output_check::Scratch::default(),
        );
        let mut summary = OutputCheckSummary::default();
        summary.record(
            index,
            measured,
            output_check::ClearFailureRules::for_model(ModelKind::UpscaleRealEsrganX4Plus.into()),
        );
        assert!(
            summary.paired_in_rough > 24.0 && summary.paired_in_rough <= 40.0,
            "tile {index}: {summary:?}"
        );
        assert!(summary.max_cell_diff > 60.0);
        assert_eq!(summary.max_out_rough, 0.0);
        assert_eq!(summary.nan, 0);
    }

    let mut cases = vec![
        (ModelKind::UpscaleRealEsrganAnime6B, false),
        (ModelKind::UpscaleRealEsrganX4Plus, true),
    ];
    cases.extend(
        crate::mangajanai_addon::MODELS
            .iter()
            .map(|entry| (entry.kind, true)),
    );
    let first = TileSpec {
        route: "dml",
        corrupt: true,
        serial: Some(7),
        run: 41,
        target: Some(RegistrationRoute::Selected(2)),
    };
    let specs = [first, TileSpec { run: 42, ..first }];
    let mut diagnostic_values = None;
    for (model, report_expected) in cases {
        let state = Rc::new(NoticeState::default());
        state.install(&egui::Context::default());
        let observed = state.clone();
        let environment_queries = Rc::new(RefCell::new(0));
        let queries = environment_queries.clone();
        TEST_OFFER.with(|slot| {
            slot.replace(Some(Box::new(move |summary, model, scale, w, h| {
                observed.offer_sync(summary, model, scale, w, h, || {
                    *queries.borrow_mut() += 1;
                    Environment::default()
                });
            })));
        });
        let _fixture = OfferFixture;
        let (result, device_queries, logs) =
            run_specs_result(&specs, model.into(), Completion::LineArtBlack);
        let (image, timings) = result.unwrap();
        let summary = timings.output_check;
        assert_eq!(summary.tiles, tiles.len());
        assert_eq!(summary.suspect, summary.tiles);
        assert_eq!(
            summary.clear_failure_tiles,
            if report_expected { summary.tiles } else { 0 },
            "{model:?}"
        );
        assert_eq!(state.report.get().is_some(), report_expected, "{model:?}");
        assert_eq!(*environment_queries.borrow(), usize::from(report_expected));
        assert_eq!(device_queries, [RegistrationRoute::Selected(2)]);
        assert_eq!(suspect_lines(&logs), 1);
        assert_eq!(image.image, unchecked_reference(0.0));
        let measured = (
            summary.suspect,
            summary.first_tile,
            summary.max_cell_diff,
            summary.max_out_rough,
            summary.paired_in_rough,
            summary.nan,
            summary.first_suspect,
            summary.device_query,
        );
        if let Some(expected) = diagnostic_values {
            assert_eq!(measured, expected, "{model:?}");
        }
        diagnostic_values = Some(measured);
    }
}

#[test]
fn ai_1201_first_suspect_provenance_is_not_first_clear_or_last_session() {
    use super::super::failure_notice::TEST_OFFER;
    let captured = Rc::new(RefCell::new(None));
    let observed = captured.clone();
    TEST_OFFER.with(|slot| {
        slot.replace(Some(Box::new(move |summary, _, _, _, _| {
            observed.replace(Some(summary.clone()));
        })));
    });
    let _fixture = OfferFixture;
    let first = TileSpec {
        route: "dml",
        corrupt: false,
        serial: Some(7),
        run: 41,
        target: Some(RegistrationRoute::Selected(2)),
    };
    let second = TileSpec {
        route: "trt_fallback_dml",
        corrupt: true,
        serial: Some(8),
        run: 1,
        target: Some(RegistrationRoute::OrtDefault),
    };
    let (result, queries, _) = run_specs_result(
        &[first, second],
        ModelKind::UpscaleRealEsrganAnime6B.into(),
        Completion::FirstSuspectOnly,
    );
    assert!(result.is_ok());
    let summary = captured.borrow().clone().unwrap();
    assert!(summary.is_clear_failure());
    assert_eq!((summary.suspect, summary.clear_failure_tiles), (2, 1));
    assert_eq!(summary.session_serial, Some(8));
    assert_eq!(queries, [RegistrationRoute::Selected(2)]);
    assert_eq!(
        summary.first_suspect,
        Some(FirstSuspectProvenance::Local {
            route: LocalInferenceRoute::DirectMl,
            serial: Some(7),
            run: 41,
            target: RegistrationRoute::Selected(2),
        })
    );
}
