//! Compare Photoshop's exported pixel values with the built-in PSD/PSB decoder.
use image::{Rgba, RgbaImage};
use mimageviewer::editor_file::{Error, inspect};
use std::{fs, io::BufReader, path::Path, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy)]
enum Rule {
    Exact(u8),
    Alpha(u8),
    Cmyk,
    Reference,
    Lab,
    Unsupported,
    NoComposite,
    TooLarge,
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    version: u16,
    mode: u16,
    depth: u16,
    alpha: bool,
    icc: bool,
    dims: [u32; 2],
    rule: Rule,
}

use Rule::*;
const fn small(
    name: &'static str,
    mode: u16,
    depth: u16,
    alpha: bool,
    icc: bool,
    rule: Rule,
) -> Case {
    Case {
        name,
        version: 1,
        mode,
        depth,
        alpha,
        icc,
        dims: [601, 400],
        rule,
    }
}
const fn large(name: &'static str, dims: [u32; 2], rule: Rule) -> Case {
    Case {
        version: 2,
        dims,
        ..small(name, 3, 8, false, true, rule)
    }
}

const SMALL: &[Case] = &[
    small("rgb8", 3, 8, false, true, Exact(0)),
    small("rgb8_layers", 3, 8, false, true, Exact(0)),
    small("rgb8_alpha", 3, 8, true, true, Alpha(2)),
    small("rgb8_selection", 3, 8, false, true, Exact(0)),
    small("rgb8_alpha_selection", 3, 8, true, true, Alpha(2)),
    small("rgb8_adobergb", 3, 8, false, true, Exact(0)),
    small("gray8", 1, 8, false, true, Exact(0)),
    small("gray8_alpha", 1, 8, true, true, Alpha(2)),
    small("bitmap1", 0, 1, false, false, Exact(0)),
    small("indexed8", 2, 8, false, true, Exact(0)),
    small("rgb16", 3, 16, false, true, Exact(1)),
    small("rgb16_alpha", 3, 16, true, true, Alpha(2)),
    small("rgb32", 3, 32, false, true, Exact(2)),
    small("rgb32_alpha", 3, 32, true, true, Alpha(3)),
    small("cmyk8", 4, 8, false, true, Cmyk),
    small("cmyk16", 4, 16, false, true, Cmyk),
    small("cmyk8_noicc", 4, 8, false, false, Reference),
    small("lab8", 9, 8, false, false, Lab),
    small("lab16", 9, 16, false, false, Lab),
    small("multichannel", 7, 8, false, false, Unsupported),
    small("no_compat", 3, 8, false, true, NoComposite),
    Case {
        version: 2,
        ..small("psb_rgb16_alpha", 3, 16, true, true, Alpha(2))
    },
];
const LARGE: &[Case] = &[
    large("psb_wide", [32000, 600], Exact(0)),
    large("psb_big", [12000, 9000], Exact(0)),
    large("psb_over", [13000, 11000], TooLarge),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    Fail,
    Reference,
    Remake,
    Missing,
}
impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Self::Pass => "合格",
            Self::Fail => "不合格",
            Self::Reference => "参考",
            Self::Remake => "見本の作り直し",
            Self::Missing => "無し",
        }
    }
}

struct Row {
    verdict: Verdict,
    structure: String,
    ms: String,
    details: String,
}
impl Row {
    fn new() -> Self {
        Self {
            verdict: Verdict::Remake,
            structure: "-".into(),
            ms: "-".into(),
            details: String::new(),
        }
    }
    fn finish(mut self, verdict: Verdict, details: impl Into<String>) -> Self {
        self.verdict = verdict;
        self.details = details.into();
        self
    }
}

fn read_png(path: &Path) -> Result<RgbaImage> {
    let mut decoder = png::Decoder::new_with_limits(
        BufReader::new(fs::File::open(path)?),
        png::Limits {
            bytes: 1024 * 1024 * 1024,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info()?;
    let mut raw = vec![0; reader.output_buffer_size().ok_or("PNG too large")?];
    let frame = reader.next_frame(&mut raw)?;
    let channels = frame.color_type.samples();
    let bytes = match frame.bit_depth {
        png::BitDepth::Eight => 1,
        png::BitDepth::Sixteen => 2,
        _ => return Err("unexpected PNG depth".into()),
    };
    raw.truncate(frame.buffer_size());
    if channels == 4 && bytes == 1 {
        return RgbaImage::from_raw(frame.width, frame.height, raw)
            .ok_or("invalid PNG size".into());
    }
    let mut rgba = RgbaImage::new(frame.width, frame.height);
    for (out, pixel) in rgba.pixels_mut().zip(raw.chunks_exact(channels * bytes)) {
        let sample = |c: usize| -> u8 {
            if bytes == 1 {
                pixel[c]
            } else {
                // Same round-to-nearest formula as PSD's sample().
                ((u32::from(u16::from_be_bytes([pixel[c * 2], pixel[c * 2 + 1]])) * 255 + 32767)
                    / 65535) as u8
            }
        };
        *out = Rgba(match channels {
            1 => [sample(0), sample(0), sample(0), 255],
            2 => [sample(0), sample(0), sample(0), sample(1)],
            3 => [sample(0), sample(1), sample(2), 255],
            _ => [sample(0), sample(1), sample(2), sample(3)],
        });
    }
    Ok(rgba)
}

#[derive(Default)]
struct Stats {
    max: u8,
    sum: u64,
    count: u64,
    different: u64,
    pixels: u64,
}
impl Stats {
    fn add(&mut self, diffs: [u8; 3]) {
        let max = *diffs.iter().max().unwrap();
        self.max = self.max.max(max);
        self.sum += diffs.iter().map(|&v| u64::from(v)).sum::<u64>();
        self.count += 3;
        self.different += u64::from(max != 0);
        self.pixels += 1;
    }
    fn mean(&self) -> f64 {
        self.sum as f64 / self.count.max(1) as f64
    }
    fn describe(&self) -> String {
        if self.pixels == 0 {
            return "no pixels".into();
        }
        format!(
            "max {} / mean {:.4} / changed {:.3}% ({} px)",
            self.max,
            self.mean(),
            100. * self.different as f64 / self.pixels as f64,
            self.pixels
        )
    }
}

fn composite(c: u8, a: u8, bg: u8) -> u8 {
    ((u32::from(c) * u32::from(a) + u32::from(bg) * u32::from(255 - a) + 127) / 255) as u8
}
fn pixel_diff(a: Rgba<u8>, b: Rgba<u8>, bg: Option<u8>) -> [u8; 3] {
    std::array::from_fn(|c| match bg {
        Some(bg) => composite(a[c], a[3], bg).abs_diff(composite(b[c], b[3], bg)),
        None => a[c].abs_diff(b[c]),
    })
}

struct Comparison {
    colors: [Stats; 3],
    interior: Stats,
    alpha_max: u8,
    opaque: bool,
}
fn compare_pixels(a: &RgbaImage, b: &RgbaImage, alpha: bool, lab: bool) -> Comparison {
    let mut result = Comparison {
        colors: Default::default(),
        interior: Stats::default(),
        alpha_max: 0,
        opaque: true,
    };
    for (&a, &b) in a.pixels().zip(b.pixels()) {
        result.alpha_max = result.alpha_max.max(a[3].abs_diff(b[3]));
        result.opaque &= a[3] == 255 && b[3] == 255;
        if alpha {
            for (stats, bg) in result.colors.iter_mut().zip([0, 128, 255]) {
                stats.add(pixel_diff(a, b, Some(bg)));
            }
        } else {
            let diffs = pixel_diff(a, b, None);
            result.colors[0].add(diffs);
            if lab && b.0[..3].iter().all(|&v| v != 0 && v != 255) {
                result.interior.add(diffs);
            }
        }
    }
    result
}

fn write_diff(dir: &Path, name: &str, a: &RgbaImage, b: &RgbaImage, alpha: bool) -> Result<()> {
    let mut diff = RgbaImage::new(a.width(), a.height());
    for ((out, &a), &b) in diff.pixels_mut().zip(a.pixels()).zip(b.pixels()) {
        let mut d = pixel_diff(a, b, if alpha { Some(0) } else { None });
        if alpha {
            for bg in [128, 255] {
                let other = pixel_diff(a, b, Some(bg));
                for c in 0..3 {
                    d[c] = d[c].max(other[c]);
                }
            }
        }
        let da = a[3].abs_diff(b[3]);
        *out = Rgba([
            d[0].max(da).saturating_mul(20),
            d[1].max(da).saturating_mul(20),
            d[2].max(da).saturating_mul(20),
            255,
        ]);
    }
    fs::create_dir_all(dir.join("diff"))?;
    diff.save(dir.join("diff").join(format!("{name}.png")))?;
    Ok(())
}

fn run_case(dir: &Path, case: Case) -> Row {
    let mut row = Row::new();
    let ext = if case.version == 2 { "psb" } else { "psd" };
    let path = dir.join(format!("{}.{ext}", case.name));
    if !path.exists() {
        return row.finish(Verdict::Missing, "PSD/PSB missing");
    }
    let h = match inspect::structure(&path) {
        Ok(h) => h,
        Err(e) => return row.finish(Verdict::Remake, e.to_string()),
    };
    row.structure = format!(
        "v{} ch{} mode{} {}bit {}x{} merged={} alpha={} ICC={} compression={} {} B",
        h.version,
        h.channels,
        h.mode,
        h.depth,
        h.dimensions[0],
        h.dimensions[1],
        h.has_real_merged_data,
        h.alpha,
        h.icc,
        h.compression,
        h.file_len
    );
    let merged = !matches!(case.rule, NoComposite);
    if (
        h.version,
        h.mode,
        h.depth,
        h.alpha,
        h.icc,
        h.dimensions,
        h.has_real_merged_data,
    ) != (
        case.version,
        case.mode,
        case.depth,
        case.alpha,
        case.icc,
        case.dims,
        merged,
    ) {
        return row.finish(
            Verdict::Remake,
            format!(
                "expected v{} mode{} {}bit {:?} merged={} alpha={} ICC={}",
                case.version, case.mode, case.depth, case.dims, merged, case.alpha, case.icc
            ),
        );
    }
    let start = Instant::now();
    let decoded = inspect::builtin(&path);
    row.ms = format!("{:.2}", start.elapsed().as_secs_f64() * 1000.);
    if matches!(case.rule, Unsupported | NoComposite | TooLarge) {
        let builtin_ok = match case.rule {
            Unsupported => decoded.is_err(),
            NoComposite => matches!(decoded, Err(Error::NoComposite)),
            TooLarge => matches!(decoded, Err(Error::TooLarge)),
            _ => unreachable!(),
        };
        let description = match decoded {
            Ok(_) => "success".into(),
            Err(e) => e.to_string(),
        };
        let preview = inspect::preview(&path);
        let original = preview
            .as_ref()
            .ok()
            .and_then(|r| r.preview)
            .and_then(|p| p.original);
        let pass = builtin_ok && (matches!(case.rule, Unsupported) || original == Some(case.dims));
        return row.finish(
            if pass { Verdict::Pass } else { Verdict::Fail },
            format!(
                "builtin {description}; preview {}",
                match preview {
                    Ok(_) => format!("yes, original {original:?}"),
                    Err(e) => format!("no ({e})"),
                }
            ),
        );
    }
    let a = match decoded {
        Ok(r) => r.image.into_rgba8(),
        Err(e) => return row.finish(Verdict::Fail, e.to_string()),
    };
    if [a.width(), a.height()] != case.dims {
        return row.finish(
            Verdict::Fail,
            format!("builtin dimensions {:?}", a.dimensions()),
        );
    }
    let reference = dir.join(format!("{}.png", case.name));
    let load_reference = |path: &Path| -> std::result::Result<RgbaImage, (Verdict, String)> {
        if !path.exists() {
            return Err((Verdict::Missing, format!("{} missing", path.display())));
        }
        let b = read_png(path).map_err(|e| (Verdict::Remake, e.to_string()))?;
        if b.dimensions() != a.dimensions() {
            return Err((
                Verdict::Fail,
                format!("PNG dimensions {:?}", b.dimensions()),
            ));
        }
        Ok(b)
    };
    let b = match load_reference(&reference) {
        Ok(b) => b,
        Err((v, message)) => return row.finish(v, message),
    };
    let stats = compare_pixels(&a, &b, case.alpha, matches!(case.rule, Lab));
    let color = &stats.colors[0];
    let mut details = format!("{}; alpha max {}", color.describe(), stats.alpha_max);
    let mut verdict = match case.rule {
        Exact(max) => {
            if stats.opaque && color.max <= max {
                Verdict::Pass
            } else {
                Verdict::Fail
            }
        }
        Alpha(max) => {
            details = format!(
                "black: {}; gray: {}; white: {}; alpha max {}",
                stats.colors[0].describe(),
                stats.colors[1].describe(),
                stats.colors[2].describe(),
                stats.alpha_max
            );
            if stats.alpha_max <= u8::from(case.depth == 32)
                && stats.colors.iter().all(|s| s.max <= max)
            {
                Verdict::Pass
            } else {
                Verdict::Fail
            }
        }
        Lab => {
            details.push_str(&format!("; non-clipped: {}", stats.interior.describe()));
            let fits = |s: &Stats| s.pixels > 0 && s.mean() <= 1. && s.max <= 3;
            if stats.opaque && (fits(color) || fits(&stats.interior)) {
                Verdict::Pass
            } else {
                Verdict::Fail
            }
        }
        Reference => {
            if stats.opaque {
                Verdict::Reference
            } else {
                Verdict::Fail
            }
        }
        Cmyk => {
            // Release the first reference before reading the second.
            let first_mean = color.mean();
            let first_opaque = stats.opaque;
            drop(b);
            let perceptual = dir.join(format!("{}_perceptual.png", case.name));
            let other = match load_reference(&perceptual) {
                Ok(b) => b,
                Err((v, message)) => return row.finish(v, message),
            };
            let second = compare_pixels(&a, &other, false, false);
            details = format!(
                "relative+BPC: {}; perceptual: {}; opaque={}",
                color.describe(),
                second.colors[0].describe(),
                first_opaque && second.opaque
            );
            let verdict = if !first_opaque || !second.opaque {
                Verdict::Fail
            } else if first_mean.min(second.colors[0].mean()) <= 3. {
                Verdict::Pass
            } else {
                Verdict::Reference
            };
            if verdict != Verdict::Pass {
                let result = if first_mean <= second.colors[0].mean() {
                    drop(other);
                    read_png(&reference).and_then(|b| write_diff(dir, case.name, &a, &b, false))
                } else {
                    write_diff(dir, case.name, &a, &other, false)
                };
                if let Err(e) = result {
                    return row.finish(Verdict::Fail, format!("{details}; diff: {e}"));
                }
            }
            return row.finish(verdict, details);
        }
        _ => unreachable!(),
    };
    if !case.alpha {
        details.push_str(&format!("; opaque={}", stats.opaque));
    }
    if matches!(verdict, Verdict::Fail | Verdict::Reference) {
        if let Err(e) = write_diff(dir, case.name, &a, &b, case.alpha) {
            verdict = Verdict::Fail;
            details.push_str(&format!("; diff: {e}"));
        }
    }
    row.finish(verdict, details)
}

fn exit_code(verdicts: &[Verdict]) -> i32 {
    if verdicts.contains(&Verdict::Fail) {
        1
    } else if verdicts
        .iter()
        .any(|v| matches!(v, Verdict::Missing | Verdict::Remake))
    {
        2
    } else {
        0
    }
}

fn compare(dir: &Path, cases: &[Case], report: Option<&Path>) -> Result<i32> {
    let mut markdown = String::from(
        "| name | 判定 | structure | builtin ms | details |\n| --- | --- | --- | ---: | --- |\n",
    );
    print!("{markdown}");
    let mut verdicts = Vec::new();
    for &case in cases {
        let row = run_case(dir, case);
        let line = format!(
            "| {} | {} | {} | {} | {} |\n",
            case.name,
            row.verdict.label(),
            row.structure,
            row.ms,
            row.details.replace('|', "\\|").replace(['\r', '\n'], " ")
        );
        print!("{line}");
        markdown.push_str(&line);
        verdicts.push(row.verdict);
    }
    if let Some(path) = report {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, markdown)?;
    }
    Ok(exit_code(&verdicts))
}

// Tiny raw, planar PSD fixtures. The layer section includes a layer record
// and one zero-sized channel per layer, with an explicit signed layer count.
fn fixture(
    dir: &Path,
    case: Case,
    planes: &[u8],
    layer_count: i16,
    merged: bool,
    png: Option<&RgbaImage>,
) -> Result<()> {
    fn section(out: &mut Vec<u8>, bytes: &[u8]) {
        out.extend((bytes.len() as u32).to_be_bytes());
        out.extend(bytes);
    }
    let channels = planes.len() as u16 / 2;
    let mut psd = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
    psd.extend(channels.to_be_bytes());
    psd.extend(1u32.to_be_bytes());
    psd.extend(2u32.to_be_bytes());
    psd.extend(case.depth.to_be_bytes());
    psd.extend(case.mode.to_be_bytes());
    section(&mut psd, &[]);
    let mut res = b"8BIM".to_vec();
    res.extend(1057u16.to_be_bytes());
    res.extend([0, 0]);
    let mut version = vec![0, 0, 0, 1, u8::from(merged)];
    version.extend([0; 8]);
    version.extend(1u32.to_be_bytes());
    section(&mut res, &version);
    res.push(0); // even padding
    if !merged {
        let mut jpeg = Vec::new();
        let thumb = image::RgbImage::from_pixel(2, 1, image::Rgb([200, 120, 40]));
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&thumb)?;
        let mut thumbnail = Vec::new();
        for value in [1u32, 2, 1, 8, 8, jpeg.len() as u32] {
            thumbnail.extend(value.to_be_bytes());
        }
        thumbnail.extend(24u16.to_be_bytes());
        thumbnail.extend(1u16.to_be_bytes());
        thumbnail.extend(jpeg);
        res.extend(b"8BIM");
        res.extend(1036u16.to_be_bytes());
        res.extend([0, 0]);
        section(&mut res, &thumbnail);
        if thumbnail.len() % 2 != 0 {
            res.push(0);
        }
    }
    section(&mut psd, &res);
    let mut layer = Vec::new();
    if layer_count != 0 {
        let mut info = layer_count.to_be_bytes().to_vec();
        for _ in 0..layer_count.unsigned_abs() {
            info.extend([0; 16]); // bounds
            info.extend(1u16.to_be_bytes()); // channels
            info.extend(0i16.to_be_bytes());
            info.extend(2u32.to_be_bytes());
            info.extend(b"8BIMnorm");
            info.extend([255, 0, 0, 0]);
            let mut extra = vec![0; 8];
            extra.extend([1, b'L', 0, 0]);
            section(&mut info, &extra);
        }
        for _ in 0..layer_count.unsigned_abs() {
            info.extend([0, 0]);
        }
        section(&mut layer, &info);
        section(&mut layer, &[]);
    }
    section(&mut psd, &layer);
    psd.extend([0, 0]);
    psd.extend(planes);
    fs::write(dir.join(format!("{}.psd", case.name)), psd)?;
    if let Some(png) = png {
        png.save(dir.join(format!("{}.png", case.name)))?;
    }
    Ok(())
}

fn selftest(dir: &Path) -> Result<i32> {
    fs::create_dir_all(dir)?;
    let rgb = Case {
        dims: [2, 1],
        ..small("self_rgb", 3, 8, false, false, Exact(0))
    };
    let alpha = Case {
        alpha: true,
        name: "self_alpha",
        rule: Alpha(2),
        ..rgb
    };
    let cmyk = Case {
        name: "self_cmyk",
        mode: 4,
        ..rgb
    };
    let no_compat = Case {
        name: "self_no_compat",
        rule: NoComposite,
        ..rgb
    };
    let rgb_png = RgbaImage::from_raw(2, 1, vec![12, 34, 56, 255, 0, 255, 128, 255]).unwrap();
    let alpha_png = RgbaImage::from_raw(2, 1, vec![0, 128, 255, 128, 0, 0, 0, 0]).unwrap();
    let cmyk_png = RgbaImage::from_raw(2, 1, vec![128, 64, 0, 255, 255, 0, 128, 255]).unwrap();
    fixture(
        dir,
        rgb,
        &[12, 0, 34, 255, 56, 128],
        0,
        true,
        Some(&rgb_png),
    )?;
    fixture(
        dir,
        alpha,
        &[127, 255, 191, 255, 255, 255, 128, 0],
        -1,
        true,
        Some(&alpha_png),
    )?;
    fixture(
        dir,
        cmyk,
        &[255, 255, 128, 0, 0, 128, 128, 255],
        0,
        true,
        Some(&cmyk_png),
    )?;
    fixture(dir, no_compat, &[255; 6], 2, false, None)?;
    let check = |case, expected| {
        let row = run_case(dir, case);
        println!("{}: {} ({})", case.name, row.verdict.label(), row.details);
        row.verdict == expected
    };
    let mut success = check(rgb, Verdict::Pass)
        & check(alpha, Verdict::Pass)
        & check(cmyk, Verdict::Pass)
        & check(no_compat, Verdict::Pass);
    let mut wrong = rgb_png.clone();
    wrong.get_pixel_mut(0, 0)[0] += 1;
    wrong.save(dir.join("self_rgb.png"))?;
    success &= check(rgb, Verdict::Fail);
    let mut wrong = alpha_png.clone();
    wrong.get_pixel_mut(0, 0)[3] += 1;
    wrong.save(dir.join("self_alpha.png"))?;
    success &= check(alpha, Verdict::Fail);
    RgbaImage::new(1, 1).save(dir.join("self_rgb.png"))?;
    success &= check(rgb, Verdict::Fail);
    rgb_png.save(dir.join("self_rgb.png"))?;
    alpha_png.save(dir.join("self_alpha.png"))?;
    success &= check(Case { depth: 16, ..rgb }, Verdict::Remake);
    success &= check(
        Case {
            name: "self_missing",
            ..rgb
        },
        Verdict::Missing,
    );
    success &= exit_code(&[Verdict::Pass, Verdict::Reference]) == 0
        && exit_code(&[Verdict::Remake, Verdict::Missing]) == 2
        && exit_code(&[Verdict::Missing, Verdict::Fail]) == 1;
    Ok(if success { 0 } else { 1 })
}

/// Composite over white, then shrink: an embedded PSD thumbnail has no alpha.
fn on_white(image: &RgbaImage, [w, h]: [u32; 2]) -> RgbaImage {
    let mut flat = image.clone();
    for p in flat.pixels_mut() {
        *p = Rgba([
            composite(p[0], p[3], 255),
            composite(p[1], p[3], 255),
            composite(p[2], p[3], 255),
            255,
        ]);
    }
    image::imageops::resize(&flat, w, h, image::imageops::FilterType::Triangle)
}

/// Read-only survey of real files. File names are left out on purpose: the
/// table identifies each file only by its number, type and size.
/// With `dump`, the decoded pixels are also written there as `<number>.png`
/// so another local program can check them.
fn survey(dir: &Path, dump: Option<&Path>) -> Result<i32> {
    let mut files: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| mimageviewer::editor_format::is_editor_path(p))
        .collect();
    files.sort_by_key(|p| {
        (
            p.extension().map(|e| e.to_ascii_lowercase()),
            fs::metadata(p).map_or(0, |m| m.len()),
        )
    });
    println!("| # | ext | MB | structure | builtin | ms | alpha | embedded preview |");
    println!("| ---: | --- | ---: | --- | --- | ---: | --- | --- |");
    for (i, path) in files.iter().enumerate() {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let before = fs::metadata(path)?;
        let structure = match ext.as_str() {
            "psd" | "psb" => match inspect::structure(path) {
                Ok(h) => format!(
                    "v{} ch{} mode{} {}bit {}x{} merged={} alpha={} ICC={} compression={}",
                    h.version,
                    h.channels,
                    h.mode,
                    h.depth,
                    h.dimensions[0],
                    h.dimensions[1],
                    h.has_real_merged_data,
                    h.alpha,
                    h.icc,
                    h.compression
                ),
                Err(e) => e.to_string(),
            },
            "clip" => match inspect::clip_canvas(path) {
                Ok(((w, h, unit, dpi), db)) => format!(
                    "canvas {w}x{h} unit={unit} dpi={dpi} database={:.1} MB",
                    db as f64 / 1e6
                ),
                Err(e) => e.to_string(),
            },
            _ => "-".into(),
        };
        let start = Instant::now();
        let builtin = inspect::builtin(path);
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let (result, image) = match builtin {
            Ok(r) => {
                let notice = r
                    .preview
                    .map_or("no notice".into(), |p| format!("notice {:?}", p.original));
                let image = r.image.into_rgba8();
                (
                    format!("{}x{} {notice}", image.width(), image.height()),
                    Some(image),
                )
            }
            Err(e) => (e.to_string(), None),
        };
        if let (Some(dump), Some(image)) = (dump, &image) {
            image.save(dump.join(format!("{}.png", i + 1)))?;
        }
        let alpha = image.as_ref().map_or("-".into(), |image| {
            let total = image.pixels().len() as f64;
            let clear = image.pixels().filter(|p| p[3] == 0).count() as f64;
            let solid = image.pixels().filter(|p| p[3] == 255).count() as f64;
            format!(
                "clear {:.1}% / partial {:.1}%",
                100. * clear / total,
                100. * (total - clear - solid) / total
            )
        });
        let preview = match inspect::preview(path) {
            Ok(p) => {
                let p = p.image.into_rgba8();
                let compared = image.as_ref().map_or(String::new(), |image| {
                    let small = on_white(image, [p.width(), p.height()]);
                    let stats = &compare_pixels(&small, &p, false, false).colors[0];
                    format!("; vs builtin mean {:.2} max {}", stats.mean(), stats.max)
                });
                format!("{}x{}{compared}", p.width(), p.height())
            }
            Err(e) => e.to_string(),
        };
        let after = fs::metadata(path)?;
        if before.len() != after.len() || before.modified()? != after.modified()? {
            return Err("a surveyed file changed while it was read".into());
        }
        println!(
            "| {} | {ext} | {:.1} | {structure} | {result} | {ms:.0} | {alpha} | {preview} |",
            i + 1,
            before.len() as f64 / 1e6
        );
    }
    Ok(0)
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, dir] if cmd == "selftest" => selftest(Path::new(dir)),
        [cmd, dir] if cmd == "survey" => survey(Path::new(dir), None),
        [cmd, dir, dump] if cmd == "survey" => survey(Path::new(dir), Some(Path::new(dump))),
        [cmd, dir, flag, set, rest @ ..] if cmd == "compare" && flag == "--set" => {
            let cases = match set.as_str() {
                "small" => SMALL,
                "large" => LARGE,
                _ => usage(),
            };
            let report = match rest {
                [] => None,
                [flag, path] if flag == "--report" => Some(Path::new(path)),
                _ => usage(),
            };
            compare(Path::new(dir), cases, report)
        }
        _ => usage(),
    };
    std::process::exit(result.unwrap_or_else(|e| {
        eprintln!("{e}");
        1
    }));
}

fn usage() -> ! {
    eprintln!(
        "compare_editor_files compare <dir> --set small|large [--report <md>]\ncompare_editor_files selftest <dir>\ncompare_editor_files survey <dir> [<png dir>]"
    );
    std::process::exit(2);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jsx_contains_every_case_name() {
        let jsx = include_str!("../../scripts/compare-editor-files.jsx");
        for case in SMALL.iter().chain(LARGE) {
            assert!(jsx.contains(&format!("\"{}\"", case.name)), "{}", case.name);
        }
    }
}
