//! Inspect cropped tiles on the blender, without changing pixels.
use super::super::runtime::directml::RegistrationRoute;
use super::super::{ModelKind, model_catalog::UpscaleModelRef};
use super::{TileOutput, TileRect};

const CELL_SIZE: usize = 8;
const CELL_DIFF_THRESHOLD: f64 = 40.0;
const ROUGHNESS_THRESHOLD: f64 = 24.0;
const ROUGHNESS_RATIO: f64 = 2.5;
const ROUGHNESS_OFFSET: f64 = 4.0;
const CLEAR_NAN_DENOMINATOR: u64 = 20;
const CLEAR_CELL_DIFF_THRESHOLD: f64 = 60.0;
const CLEAR_INPUT_ROUGHNESS_LIMIT: f64 = 40.0;
const CLEAR_ANIME6B_INPUT_ROUGHNESS_LIMIT: f64 = 24.0;
const CLEAR_ROUGHNESS_THRESHOLD: f64 = 48.0;
const CLEAR_ROUGHNESS_RATIO: f64 = 3.0;
const CLEAR_ROUGHNESS_OFFSET: f64 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ClearFailureRules {
    input_roughness_limit: f64,
    use_rough: bool,
}

impl ClearFailureRules {
    pub(super) fn for_model(model: UpscaleModelRef) -> Self {
        match model {
            UpscaleModelRef::Builtin(ModelKind::UpscaleRealEsrganAnime6B) => Self {
                input_roughness_limit: CLEAR_ANIME6B_INPUT_ROUGHNESS_LIMIT,
                use_rough: true,
            },
            UpscaleModelRef::Builtin(kind) if kind.is_mangajanai() => Self {
                input_roughness_limit: CLEAR_INPUT_ROUGHNESS_LIMIT,
                use_rough: false,
            },
            _ => Self {
                input_roughness_limit: CLEAR_INPUT_ROUGHNESS_LIMIT,
                use_rough: true,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TileCheck {
    cell_diff: f64,
    out_rough: f64,
    in_rough: f64,
    nan: u64,
    values: u64,
}

impl TileCheck {
    fn clear_failure(self, rules: ClearFailureRules) -> bool {
        self.nan > self.values / CLEAR_NAN_DENOMINATOR
            || (self.cell_diff > CLEAR_CELL_DIFF_THRESHOLD
                && self.in_rough <= rules.input_roughness_limit)
            || (rules.use_rough
                && self.out_rough > CLEAR_ROUGHNESS_THRESHOLD
                && self.out_rough > CLEAR_ROUGHNESS_RATIO * self.in_rough + CLEAR_ROUGHNESS_OFFSET)
    }

    fn suspect(self) -> bool {
        self.nan > 0
            || self.cell_diff > CELL_DIFF_THRESHOLD
            || (self.out_rough > ROUGHNESS_THRESHOLD
                && self.out_rough > ROUGHNESS_RATIO * self.in_rough + ROUGHNESS_OFFSET)
    }
}

#[derive(Default)]
pub(super) struct Scratch {
    cells: Vec<[f64; 2]>,
}

fn luminance(r: f64, g: f64, b: f64) -> f64 {
    0.299 * r + 0.587 * g + 0.114 * b
}

pub(super) fn check(
    input: &image::RgbImage,
    tile: &TileRect,
    output: &TileOutput,
    scale: u32,
    scratch: &mut Scratch,
) -> TileCheck {
    let (w, h) = (tile.w as usize, tile.h as usize);
    let cols = w.div_ceil(CELL_SIZE);
    scratch.cells.resize(cols * h.div_ceil(CELL_SIZE), [0.0; 2]);
    scratch.cells.fill([0.0; 2]);
    let mut result = TileCheck::default();
    for y in 0..h {
        let mut previous = 0.0;
        for x in 0..w {
            let p = input.get_pixel(tile.x + x as u32, tile.y + y as u32).0;
            let value = luminance(p[0] as f64, p[1] as f64, p[2] as f64);
            scratch.cells[y / CELL_SIZE * cols + x / CELL_SIZE][0] += value;
            if x > 0 {
                result.in_rough += (value - previous).abs();
            }
            previous = value;
        }
    }
    let (ow, oh) = (output.width as usize, output.height as usize);
    let plane = ow * oh;
    result.values = output.data.len() as u64;
    let cell = CELL_SIZE * scale as usize;
    for y in 0..oh {
        let mut previous = 0.0;
        for x in 0..ow {
            let i = y * ow + x;
            let rgb = [
                output.data[i],
                output.data[plane + i],
                output.data[2 * plane + i],
            ];
            result.nan += rgb.iter().filter(|v| v.is_nan()).count() as u64;
            // NaNs are counted above; use zero only for diagnostic arithmetic.
            let value = luminance(
                if rgb[0].is_nan() { 0.0 } else { rgb[0] as f64 },
                if rgb[1].is_nan() { 0.0 } else { rgb[1] as f64 },
                if rgb[2].is_nan() { 0.0 } else { rgb[2] as f64 },
            );
            scratch.cells[y / cell * cols + x / cell][1] += value;
            if x > 0 {
                result.out_rough += (value - previous).abs();
            }
            previous = value;
        }
    }
    for (i, sums) in scratch.cells.iter().enumerate() {
        let cw = CELL_SIZE.min(w - (i % cols) * CELL_SIZE);
        let ch = CELL_SIZE.min(h - (i / cols) * CELL_SIZE);
        let count = (cw * ch) as f64;
        result.cell_diff += (sums[0] / count - sums[1] / (count * (scale as f64).powi(2))).abs();
    }
    result.cell_diff /= scratch.cells.len().max(1) as f64;
    result.in_rough /= (w.saturating_sub(1) * h).max(1) as f64;
    result.out_rough /= (ow.saturating_sub(1) * oh).max(1) as f64;
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalInferenceRoute {
    DirectMl,
    TrtFallbackDirectMl,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FirstSuspectProvenance {
    TensorRt,
    Local {
        route: LocalInferenceRoute,
        serial: Option<u64>,
        run: u64,
        target: RegistrationRoute,
    },
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct OutputCheckSummary {
    pub tiles: usize,
    pub suspect: usize,
    pub clear_failure_tiles: usize,
    pub first_tile: Option<usize>,
    pub max_cell_diff: f64,
    pub max_out_rough: f64,
    pub paired_in_rough: f64,
    pub nan: u64,
    pub route: &'static str,
    pub session_serial: Option<u64>,
    pub first_run: u64,
    pub last_run: u64,
    /// First suspect tile's identity, formatted once after the tile loop.
    pub suspect_session: Option<String>,
    pub device_removed_reason: Option<String>,
    #[serde(skip)]
    pub query_target: Option<RegistrationRoute>,
    #[serde(skip)]
    pub(crate) first_suspect: Option<FirstSuspectProvenance>,
    #[serde(skip)]
    pub(crate) device_query: Option<super::super::runtime::directml::DeviceQueryResult>,
}

impl OutputCheckSummary {
    pub(crate) fn is_clear_failure(&self) -> bool {
        self.tiles > 0 && self.clear_failure_tiles >= self.tiles.div_ceil(2)
    }

    pub(super) fn record(&mut self, index: usize, value: TileCheck, rules: ClearFailureRules) {
        self.tiles += 1;
        self.clear_failure_tiles += usize::from(value.clear_failure(rules));
        if value.suspect() {
            self.suspect += 1;
            self.first_tile.get_or_insert(index);
        }
        self.max_cell_diff = self.max_cell_diff.max(value.cell_diff);
        if value.out_rough >= self.max_out_rough {
            self.max_out_rough = value.out_rough;
            self.paired_in_rough = value.in_rough;
        }
        self.nan += value.nan;
    }

    /// Collect provenance; return whether the caller should query DirectML.
    pub(super) fn finish(&mut self, timings: &[super::TileTiming]) -> bool {
        for timing in timings {
            // Preserve the fallback label for the rest of the request.
            if self.route != "trt_fallback_dml" {
                self.route = timing.route;
            }
            if let Some(serial) = timing.session_serial {
                if self.session_serial != Some(serial) {
                    self.session_serial = Some(serial);
                    self.first_run = timing.session_run;
                }
                self.last_run = timing.session_run;
            }
        }
        if self.suspect == 0 {
            return false;
        }
        // If sessions/targets were mixed, diagnose the session that produced
        // the first suspect tile, never a later session or process-global route.
        let first = &timings[self.first_tile.unwrap()];
        self.first_suspect = Some(if first.route == "trt" {
            FirstSuspectProvenance::TensorRt
        } else {
            FirstSuspectProvenance::Local {
                route: match first.route {
                    "dml" => LocalInferenceRoute::DirectMl,
                    "trt_fallback_dml" => LocalInferenceRoute::TrtFallbackDirectMl,
                    _ => LocalInferenceRoute::Unknown,
                },
                serial: first.session_serial,
                run: first.session_run,
                target: first.session_target.unwrap_or(RegistrationRoute::None),
            }
        });
        self.suspect_session = Some(if first.route == "trt" {
            "trt".into()
        } else if let Some(serial) = first.session_serial {
            format!("#{serial} run={}", first.session_run)
        } else {
            "unknown".into()
        });
        if first.route == "trt" {
            self.device_removed_reason = Some("not_queried(trt)".into());
            self.device_query = Some(
                super::super::runtime::directml::DeviceQueryResult::NotQueried(
                    super::super::runtime::directml::DeviceQuerySkip::TensorRt,
                ),
            );
        } else {
            let target = first.session_target.unwrap_or(RegistrationRoute::None);
            if let Some(reason) = super::super::runtime::directml::non_directml_query_reason(target)
            {
                self.device_removed_reason = Some(reason.into());
                self.device_query = Some(
                    super::super::runtime::directml::DeviceQueryResult::NotQueried(
                        if target == RegistrationRoute::Cpu {
                            super::super::runtime::directml::DeviceQuerySkip::Cpu
                        } else {
                            super::super::runtime::directml::DeviceQuerySkip::NoDirectMlTarget
                        },
                    ),
                );
            } else {
                self.query_target = Some(target);
                return true;
            }
        }
        false
    }

    fn session(&self) -> mimageviewer_safe_log::SafeText {
        match self.session_serial {
            Some(serial) => {
                crate::safe_format!("#{serial} runs={}..{}", self.first_run, self.last_run)
            }
            None if self.route == "trt" => crate::safe_format!("trt"),
            None => crate::safe_format!("unknown"),
        }
    }

    pub(super) fn complete_line(&self, scale: u32, model: &str) -> mimageviewer_safe_log::SafeText {
        crate::safe_format!(
            "[AI] Upscale complete: {} tiles, {}x scale, route={}, session={}, output_check: suspect={}/{} clear={}/{} max_cell_diff={:.1} max_rough={:.1}/{:.1} nan={} model={}",
            self.tiles,
            scale,
            self.route,
            self.session(),
            self.suspect,
            self.tiles,
            self.clear_failure_tiles,
            self.tiles,
            self.max_cell_diff,
            self.max_out_rough,
            self.paired_in_rough,
            self.nan,
            model
        )
    }

    pub(super) fn suspect_line(&self, model: &str) -> Option<mimageviewer_safe_log::SafeText> {
        self.device_removed_reason.as_ref().map(|reason| {
            let session = match self.first_suspect {
                Some(FirstSuspectProvenance::TensorRt) => crate::safe_format!("trt"),
                Some(FirstSuspectProvenance::Local { serial: Some(serial), run, .. }) => crate::safe_format!("#{serial} run={run}"),
                Some(FirstSuspectProvenance::Local { serial: None, .. }) => crate::safe_format!("unknown"),
                None => crate::safe_format!("{}", self.suspect_session.as_deref().unwrap_or("unknown")),
            };
            let reason = self.device_query.map_or_else(
                || crate::safe_format!("{reason}"),
                super::super::runtime::directml::device_query_log,
            );
            crate::safe_format!(
            "[AI] ai_output_suspect: model={}, route={}, tiles={}/{} clear={}/{} first_tile={}, max_cell_diff={:.1}, max_rough={:.1}/{:.1}, nan={}, session={}, suspect_session={}, device_removed_reason={}",
            model, self.route, self.suspect, self.tiles, self.clear_failure_tiles, self.tiles,
            self.first_tile.unwrap_or(0),
            self.max_cell_diff, self.max_out_rough, self.paired_in_rough, self.nan,
            self.session(), session, reason
        )})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard_rules() -> ClearFailureRules {
        ClearFailureRules::for_model(ModelKind::UpscaleRealEsrganX4Plus.into())
    }

    fn manga_rules() -> ClearFailureRules {
        ClearFailureRules::for_model(ModelKind::UpscaleMangaJaNai2x1200p.into())
    }

    fn all_rules() -> [ClearFailureRules; 3] {
        [
            standard_rules(),
            manga_rules(),
            ClearFailureRules::for_model(ModelKind::UpscaleRealEsrganAnime6B.into()),
        ]
    }

    #[test]
    fn ai_1201_clear_rules_cover_every_upscale_and_denoise_model() {
        use crate::ai::model_catalog::{BUILTIN_MODELS, UserModelId};
        let expected = [
            (ModelKind::UpscaleRealEsrganX4Plus, 40.0, true),
            (ModelKind::UpscaleRealEsrganAnime6B, 24.0, true),
            (ModelKind::UpscaleRealEsrGeneralV3, 40.0, true),
            (ModelKind::UpscaleRealCugan4x, 40.0, true),
            (ModelKind::UpscaleNmkdSiax4x, 40.0, true),
            (ModelKind::UpscaleNomosUni2x, 40.0, true),
            (ModelKind::DenoiseRealplksr, 40.0, true),
        ];
        assert_eq!(expected.len(), BUILTIN_MODELS.len());
        for entry in BUILTIN_MODELS {
            assert!(expected.iter().any(|&(kind, _, _)| kind == entry.kind));
        }
        for (model, limit, use_rough) in expected {
            assert_eq!(
                ClearFailureRules::for_model(model.into()),
                ClearFailureRules {
                    input_roughness_limit: limit,
                    use_rough,
                },
                "{model:?}"
            );
        }
        for entry in crate::mangajanai_addon::MODELS {
            assert_eq!(
                ClearFailureRules::for_model(entry.kind.into()),
                ClearFailureRules {
                    input_roughness_limit: 40.0,
                    use_rough: false,
                },
                "{:?}",
                entry.kind
            );
        }
        assert_eq!(
            ClearFailureRules::for_model(UpscaleModelRef::User(UserModelId([1; 16]))),
            standard_rules()
        );
    }

    fn fixture(
        w: u32,
        h: u32,
        scale: u32,
        pixel: impl Fn(u32, u32) -> [u8; 3],
    ) -> (image::RgbImage, TileRect, TileOutput) {
        // Offset and surrounding pixels ensure only the actual tile is inspected.
        let input = image::RgbImage::from_fn(w + 3, h + 2, |x, y| image::Rgb(pixel(x, y)));
        let tile = TileRect { x: 3, y: 2, w, h };
        let mut output = TileOutput {
            data: vec![0.0; (w * h * scale * scale * 3) as usize],
            width: w * scale,
            height: h * scale,
        };
        let plane = (output.width * output.height) as usize;
        for y in 0..output.height {
            for x in 0..output.width {
                let p = input.get_pixel(tile.x + x / scale, tile.y + y / scale).0;
                for c in 0..3 {
                    output.data[c * plane + (y * output.width + x) as usize] = p[c] as f32;
                }
            }
        }
        (input, tile, output)
    }

    #[test]
    fn ai_1128_nearest_neighbour() {
        for scale in [2, 4] {
            let (input, tile, output) =
                fixture(24, 16, scale, |x, y| [(x * 7) as u8, (y * 9) as u8, 100]);
            let value = check(&input, &tile, &output, scale, &mut Scratch::default());
            assert!(!value.suspect());
            assert!(value.cell_diff < 1e-8);
        }
    }

    #[test]
    fn ai_1128_halftone_to_grey() {
        let (input, tile, mut output) = fixture(24, 16, 4, |x, y| {
            [if (x + y) % 2 == 0 { 255 } else { 0 }; 3]
        });
        output.data.fill(127.5);
        let value = check(&input, &tile, &output, 4, &mut Scratch::default());
        assert!(!value.suspect());
        assert!(value.cell_diff < 1e-8);
    }

    #[test]
    fn ai_1128_white_to_uniform_noise() {
        let (input, tile, mut output) = fixture(16, 16, 4, |_, _| [255; 3]);
        let mut state = 42_u32;
        for value in &mut output.data {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *value = (state & 255) as f32;
        }
        let value = check(&input, &tile, &output, 4, &mut Scratch::default());
        assert!(value.suspect());
        assert!(value.cell_diff > CELL_DIFF_THRESHOLD);
        assert!(value.out_rough > ROUGHNESS_THRESHOLD);
    }

    #[test]
    fn ai_1128_white_to_black() {
        let (input, tile, mut output) = fixture(16, 16, 2, |_, _| [255; 3]);
        output.data.fill(0.0);
        let value = check(&input, &tile, &output, 2, &mut Scratch::default());
        assert!(value.suspect());
        assert!((value.cell_diff - 255.0).abs() < 1e-8);
    }

    #[test]
    fn ai_1201_nan_fraction_through_check() {
        for scale in [1, 2, 4] {
            let (input, tile, mut output) = fixture(5, 4, scale, |_, _| [0; 3]);
            let count = output.data.len();
            assert_eq!(count % 20, 0);
            let five_percent = count / 20;
            output.data[..five_percent].fill(f32::NAN);
            let measured = check(&input, &tile, &output, scale, &mut Scratch::default());
            assert_eq!(measured.values, count as u64);
            assert_eq!(measured.nan, five_percent as u64);
            for rules in all_rules() {
                assert!(!measured.clear_failure(rules), "exactly 5%: {measured:?}");
            }
            output.data[five_percent] = f32::NAN;
            let measured = check(&input, &tile, &output, scale, &mut Scratch::default());
            assert_eq!(measured.values, count as u64);
            assert_eq!(measured.nan, five_percent as u64 + 1);
            for rules in all_rules() {
                assert!(
                    measured.clear_failure(rules),
                    "one value over 5%: {measured:?}"
                );
            }
        }
    }

    #[test]
    fn ai_1128_one_nan() {
        let (input, tile, mut output) = fixture(16, 16, 2, |_, _| [100; 3]);
        output.data[9] = f32::NAN;
        let value = check(&input, &tile, &output, 2, &mut Scratch::default());
        assert!(value.suspect());
        assert_eq!(value.nan, 1);
    }

    #[test]
    fn ai_1128_remainder_cells_and_scale_one() {
        let mut scratch = Scratch::default();
        for (w, h) in [(17, 11), (1, 1), (1, 9), (9, 1)] {
            for scale in [1, 2, 4] {
                let (input, tile, output) =
                    fixture(w, h, scale, |x, y| [(x * 7) as u8, (y * 9) as u8, 100]);
                let value = check(&input, &tile, &output, scale, &mut scratch);
                assert!(!value.suspect());
                assert!(value.cell_diff < 1e-8);
            }
        }
    }

    #[test]
    fn ai_1128_log_formats() {
        let summary = OutputCheckSummary {
            tiles: 12,
            suspect: 12,
            first_tile: Some(0),
            max_cell_diff: 87.3,
            max_out_rough: 84.0,
            paired_in_rough: 3.1,
            nan: 0,
            route: "dml",
            session_serial: Some(3),
            first_run: 41,
            last_run: 52,
            suspect_session: Some("#3 run=41".into()),
            device_removed_reason: Some("0x887A0006 DXGI_ERROR_DEVICE_HUNG".into()),
            first_suspect: Some(FirstSuspectProvenance::Local {
                route: LocalInferenceRoute::DirectMl,
                serial: Some(3),
                run: 41,
                target: RegistrationRoute::None,
            }),
            device_query: Some(
                super::super::super::runtime::directml::DeviceQueryResult::Hresult(
                    0x887A0006_u32 as i32,
                ),
            ),
            query_target: None,
            clear_failure_tiles: 12,
            ..Default::default()
        };
        assert_eq!(
            summary.complete_line(4, "MangaJaNai").as_str(),
            "[AI] Upscale complete: 12 tiles, 4x scale, route=dml, session=#3 runs=41..52, output_check: suspect=12/12 clear=12/12 max_cell_diff=87.3 max_rough=84.0/3.1 nan=0 model=MangaJaNai"
        );
        assert_eq!(
            summary.suspect_line("MangaJaNai").unwrap().as_str(),
            "[AI] ai_output_suspect: model=MangaJaNai, route=dml, tiles=12/12 clear=12/12 first_tile=0, max_cell_diff=87.3, max_rough=84.0/3.1, nan=0, session=#3 runs=41..52, suspect_session=#3 run=41, device_removed_reason=0x887A0006 DXGI_ERROR_DEVICE_HUNG"
        );
    }

    #[test]
    fn ai_1128_model_names_are_single_tokens() {
        use crate::ai::model_catalog::{UpscaleModelRef, UserModelId};
        for kind in [
            UpscaleModelRef::Builtin(crate::ai::ModelKind::UpscaleRealEsrganAnime6B),
            UpscaleModelRef::User(UserModelId([1; 16])),
        ] {
            let model = kind.log_label();
            assert!(!model.chars().any(|c| c == ',' || c.is_whitespace()));
            let summary = OutputCheckSummary {
                device_removed_reason: Some("not_queried(cpu)".into()),
                ..Default::default()
            };
            let complete = summary.complete_line(2, &model);
            let suspect = summary.suspect_line(&model).unwrap();
            match kind {
                UpscaleModelRef::Builtin(kind) => {
                    assert!(
                        complete
                            .as_str()
                            .contains(&format!("model={}", kind.as_str()))
                    );
                    assert!(
                        suspect
                            .as_str()
                            .contains(&format!("model={},", kind.as_str()))
                    );
                }
                UpscaleModelRef::User(_) => {
                    for line in [complete, suspect] {
                        assert!(line.as_str().contains("model=<s "));
                        assert!(!line.as_str().contains(&*model));
                    }
                }
            }
        }
    }

    #[test]
    fn ai_1201_clear_is_subset_of_diagnostic() {
        let mut seed = 1201_u64;
        for _ in 0..100_000 {
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let value = TileCheck {
                cell_diff: (next() % 25600) as f64 / 100.0,
                out_rough: (next() % 25600) as f64 / 100.0,
                in_rough: (next() % 25600) as f64 / 100.0,
                nan: next() % 101,
                values: 100,
            };
            for rules in all_rules() {
                assert!(!value.clear_failure(rules) || value.suspect());
            }
        }
    }

    #[test]
    fn ai_1201_clear_boundaries() {
        let nan = TileCheck {
            nan: 5,
            values: 100,
            ..Default::default()
        };
        assert!(!nan.clear_failure(standard_rules()));
        assert!(TileCheck { nan: 6, ..nan }.clear_failure(standard_rules()));
        assert!(
            !TileCheck {
                nan: 1,
                values: 20,
                ..Default::default()
            }
            .clear_failure(standard_rules())
        );
        assert!(
            TileCheck {
                nan: 1,
                values: 19,
                ..Default::default()
            }
            .clear_failure(standard_rules())
        );
        for rules in all_rules() {
            let cell = TileCheck {
                cell_diff: 60.0,
                in_rough: rules.input_roughness_limit,
                ..Default::default()
            };
            assert!(!cell.clear_failure(rules));
            assert!(
                TileCheck {
                    cell_diff: 60.01,
                    ..cell
                }
                .clear_failure(rules)
            );
            assert!(
                !TileCheck {
                    cell_diff: 200.0,
                    in_rough: rules.input_roughness_limit + 0.01,
                    ..cell
                }
                .clear_failure(rules)
            );
        }
        let nmkd = TileCheck {
            cell_diff: 2.3,
            out_rough: 34.1,
            in_rough: 6.1,
            ..Default::default()
        };
        assert!(nmkd.suspect());
        assert!(!nmkd.clear_failure(standard_rules()));
        for (clear, tiles, expected) in [
            (0, 0, false),
            (1, 1, true),
            (1, 2, true),
            (1, 3, false),
            (2, 3, true),
        ] {
            assert_eq!(
                OutputCheckSummary {
                    tiles,
                    clear_failure_tiles: clear,
                    ..Default::default()
                }
                .is_clear_failure(),
                expected
            );
        }
    }

    #[test]
    fn ai_1201_line_art_corruption_remains_detected_for_manga_and_x4plus() {
        for scale in [1, 2, 4] {
            for noise in [false, true] {
                let (input, tile, mut output) =
                    fixture(72, 48, scale, |x, _| [if x % 18 == 0 { 0 } else { 255 }; 3]);
                if noise {
                    let mut seed = 1201_u32;
                    for value in &mut output.data {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        *value = (seed & 255) as f32;
                    }
                } else {
                    output.data.fill(0.0);
                }
                let measured = check(&input, &tile, &output, scale, &mut Scratch::default());
                assert!((25.0..=30.0).contains(&measured.in_rough), "{measured:?}");
                assert!(measured.cell_diff > 60.0, "{measured:?}");
                for rules in [manga_rules(), standard_rules()] {
                    assert!(
                        measured.clear_failure(rules),
                        "noise={noise}, {rules:?}: {measured:?}"
                    );
                    let mut summary = OutputCheckSummary::default();
                    summary.record(0, measured, rules);
                    assert!(summary.is_clear_failure());
                }
            }
        }
    }

    #[test]
    fn ai_1201_anime6b_alone_excludes_cell_failure_at_input_roughness_32() {
        let (input, tile, mut output) =
            fixture(256, 8, 2, |x, _| [if x % 16 == 0 { 0 } else { 255 }; 3]);
        output.data.fill(0.0);
        let measured = check(&input, &tile, &output, 2, &mut Scratch::default());
        assert!((measured.in_rough - 32.0).abs() < 1e-8, "{measured:?}");
        assert!(measured.cell_diff > 60.0);
        assert_eq!(measured.out_rough, 0.0);
        assert_eq!(measured.nan, 0);
        assert!(!measured.clear_failure(ClearFailureRules::for_model(
            ModelKind::UpscaleRealEsrganAnime6B.into()
        )));
        assert!(measured.clear_failure(standard_rules()));
        assert!(measured.clear_failure(manga_rules()));
    }

    #[test]
    fn ai_1201_clear_rules_rough_boundaries() {
        for rules in all_rules() {
            let rough = TileCheck {
                out_rough: 48.0,
                ..Default::default()
            };
            assert!(!rough.clear_failure(rules));
            assert_eq!(
                TileCheck {
                    out_rough: 48.01,
                    ..rough
                }
                .clear_failure(rules),
                rules.use_rough
            );
            assert!(
                !TileCheck {
                    out_rough: 68.0,
                    in_rough: 20.0,
                    ..rough
                }
                .clear_failure(rules)
            );
            assert_eq!(
                TileCheck {
                    out_rough: 68.01,
                    in_rough: 20.0,
                    ..rough
                }
                .clear_failure(rules),
                rules.use_rough
            );
        }
    }

    #[test]
    fn ai_1201_mangajanai_excludes_only_rough_failure() {
        let value = TileCheck {
            cell_diff: 32.2,
            out_rough: 68.2,
            in_rough: 0.0,
            nan: 0,
            values: 100,
        };
        assert!(value.suspect());
        assert!(value.clear_failure(standard_rules()));
        assert!(!value.clear_failure(manga_rules()));
        for rules in all_rules() {
            let mut summary = OutputCheckSummary::default();
            summary.record(0, value, rules);
            assert_eq!(summary.clear_failure_tiles, usize::from(rules.use_rough));
            assert_eq!(summary.suspect, 1);
            assert_eq!(summary.max_cell_diff, 32.2);
            assert_eq!(summary.max_out_rough, 68.2);
            assert_eq!(summary.paired_in_rough, 0.0);
        }
    }

    #[test]
    fn ai_1201_mangajanai_white_noise_black_and_nan_still_fail() {
        for corruption in 0..3 {
            let (input, tile, mut output) = fixture(16, 16, 4, |_, _| [255; 3]);
            match corruption {
                0 => {
                    let mut seed = 1201_u32;
                    for value in &mut output.data {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        *value = (seed & 255) as f32;
                    }
                }
                1 => output.data.fill(0.0),
                _ => {
                    let nan_count = output.data.len() / 20 + 1;
                    output.data[..nan_count].fill(f32::NAN);
                }
            }
            let value = check(&input, &tile, &output, 4, &mut Scratch::default());
            assert!(
                value.clear_failure(manga_rules()),
                "corruption={corruption}: {value:?}"
            );
            let mut summary = OutputCheckSummary::default();
            summary.record(0, value, manga_rules());
            assert!(summary.is_clear_failure());
        }
    }

    #[test]
    fn ai_1201_corrupt_outputs_for_white_photo_and_manga() {
        for input_kind in 0..3 {
            for output_kind in 0..3 {
                let (input, tile, mut output) = fixture(64, 48, 4, |x, y| {
                    let value = match input_kind {
                        0 => 255,
                        1 => 90 + ((x + y) / 8) as u8,
                        _ => {
                            if x % 32 == 0 || y % 24 == 0 {
                                30
                            } else {
                                220
                            }
                        }
                    };
                    [value; 3]
                });
                let mut seed = 1201_u32;
                let mut next = || {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    (seed & 255) as f32
                };
                let plane = (output.width * output.height) as usize;
                for i in 0..plane {
                    let grey = if next() < 128.0 { 0.0 } else { 255.0 };
                    for c in 0..3 {
                        output.data[c * plane + i] = match output_kind {
                            0 => next(),
                            1 => grey,
                            _ => 0.0,
                        };
                    }
                }
                let value = check(&input, &tile, &output, 4, &mut Scratch::default());
                assert!(
                    value.clear_failure(standard_rules()),
                    "input={input_kind} output={output_kind}: {value:?}"
                );
                let mut summary = OutputCheckSummary::default();
                summary.record(0, value, standard_rules());
                assert_eq!(summary.clear_failure_tiles, 1);
                assert!(summary.is_clear_failure());
            }
        }
    }

    #[test]
    #[ignore = "diagnostic cost measurement: 256px input, 4x output, 50 iterations"]
    fn ai_1128_measure_output_check() {
        let (input, tile, output) = fixture(256, 256, 4, |x, y| [x as u8, y as u8, 100]);
        let mut scratch = Scratch::default();
        let start = std::time::Instant::now();
        for _ in 0..50 {
            std::hint::black_box(check(&input, &tile, &output, 4, &mut scratch));
        }
        eprintln!(
            "ai_1128_output_check mean_ms_per_tile={:.3}",
            start.elapsed().as_secs_f64() * 1000.0 / 50.0
        );
    }
}
