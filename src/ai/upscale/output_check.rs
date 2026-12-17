//! Diagnostic only: inspect cropped tiles on the blender, without changing pixels.
use super::super::runtime::directml::RegistrationRoute;
use super::{TileOutput, TileRect};

const CELL_SIZE: usize = 8;
const CELL_DIFF_THRESHOLD: f64 = 40.0;
const ROUGHNESS_THRESHOLD: f64 = 24.0;
const ROUGHNESS_RATIO: f64 = 2.5;
const ROUGHNESS_OFFSET: f64 = 4.0;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TileCheck {
    cell_diff: f64,
    out_rough: f64,
    in_rough: f64,
    nan: u64,
}

impl TileCheck {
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

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct OutputCheckSummary {
    pub tiles: usize,
    pub suspect: usize,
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
}

impl OutputCheckSummary {
    pub(super) fn record(&mut self, index: usize, value: TileCheck) {
        self.tiles += 1;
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
        self.suspect_session = Some(if first.route == "trt" {
            "trt".into()
        } else if let Some(serial) = first.session_serial {
            format!("#{serial} run={}", first.session_run)
        } else {
            "unknown".into()
        });
        if first.route == "trt" {
            self.device_removed_reason = Some("not_queried(trt)".into());
        } else {
            let target = first.session_target.unwrap_or(RegistrationRoute::None);
            if let Some(reason) = super::super::runtime::directml::non_directml_query_reason(target)
            {
                self.device_removed_reason = Some(reason.into());
            } else {
                self.query_target = Some(target);
                return true;
            }
        }
        false
    }

    fn session(&self) -> String {
        match self.session_serial {
            Some(serial) => format!("#{serial} runs={}..{}", self.first_run, self.last_run),
            None if self.route == "trt" => "trt".into(),
            None => "unknown".into(),
        }
    }

    pub(super) fn complete_line(&self, scale: u32, model: &str) -> String {
        format!(
            "[AI] Upscale complete: {} tiles, {}x scale, route={}, session={}, output_check: suspect={}/{} max_cell_diff={:.1} max_rough={:.1}/{:.1} nan={} model={}",
            self.tiles,
            scale,
            self.route,
            self.session(),
            self.suspect,
            self.tiles,
            self.max_cell_diff,
            self.max_out_rough,
            self.paired_in_rough,
            self.nan,
            model
        )
    }

    pub(super) fn suspect_line(&self, model: &str) -> Option<String> {
        self.device_removed_reason.as_ref().map(|reason| format!(
            "[AI] ai_output_suspect: model={}, route={}, tiles={}/{} first_tile={}, max_cell_diff={:.1}, max_rough={:.1}/{:.1}, nan={}, session={}, suspect_session={}, device_removed_reason={}",
            model, self.route, self.suspect, self.tiles, self.first_tile.unwrap_or(0),
            self.max_cell_diff, self.max_out_rough, self.paired_in_rough, self.nan,
            self.session(), self.suspect_session.as_deref().unwrap_or("unknown"), reason
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            query_target: None,
        };
        assert_eq!(
            summary.complete_line(4, "MangaJaNai"),
            "[AI] Upscale complete: 12 tiles, 4x scale, route=dml, session=#3 runs=41..52, output_check: suspect=12/12 max_cell_diff=87.3 max_rough=84.0/3.1 nan=0 model=MangaJaNai"
        );
        assert_eq!(
            summary.suspect_line("MangaJaNai").unwrap(),
            "[AI] ai_output_suspect: model=MangaJaNai, route=dml, tiles=12/12 first_tile=0, max_cell_diff=87.3, max_rough=84.0/3.1, nan=0, session=#3 runs=41..52, suspect_session=#3 run=41, device_removed_reason=0x887A0006 DXGI_ERROR_DEVICE_HUNG"
        );
    }

    #[test]
    fn ai_1128_model_names_are_single_tokens() {
        use crate::ai::model_catalog::{UpscaleModelRef, UserModelId};
        for kind in [
            UpscaleModelRef::Builtin(crate::ai::ModelKind::UpscaleRealEsrganAnime6B),
            UpscaleModelRef::User(UserModelId([1; 16])),
        ] {
            let model = kind.as_saved();
            assert!(!model.chars().any(|c| c == ',' || c.is_whitespace()));
            let summary = OutputCheckSummary {
                device_removed_reason: Some("not_queried(cpu)".into()),
                ..Default::default()
            };
            assert!(
                summary
                    .complete_line(2, &model)
                    .contains(&format!("model={model}"))
            );
            assert!(
                summary
                    .suspect_line(&model)
                    .unwrap()
                    .contains(&format!("model={model},"))
            );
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
