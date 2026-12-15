//! Windows-font regression against the released 0.37 glyph placement.
//!
//! FontDefinitions and tweaks come from the production installer. The test-only
//! cmap copies force each sample through its intended face even when an earlier
//! face also covers it (notably Japanese fonts covering `這`). All glyph IDs,
//! outlines, metrics and tweaks remain those of the installed Windows fonts.

use super::*;
use egui::epaint::text::{Fonts, Glyph, TextOptions};

// Preserve the original PPP=2 coverage. The PPP=1 search marker's printed
// 16.9136pt size and its 174x132-cell calculation differ by one f32 ULP; keep
// both so rounding at different cell origins cannot conceal this regression.
const SEARCH_MARKER_FONT_SIZE: f32 = (132.0_f32 - 8.0) * 0.62 * 0.22;
const PLACEMENT_CASES: &[(f32, &[f32])] = &[
    (1.0, &[16.9136, SEARCH_MARKER_FONT_SIZE]),
    (2.0, &[14.0, 32.0, 64.0]),
];
const SAMPLE_FAMILY: &str = "miv-placement-regression";
const SAMPLES: &[(char, &str)] = &[
    ('今', "primary"),
    ('あ', "japanese"),
    ('✉', "text_symbols"),
    // Segoe UI Historic face 0 contains Old Italic A (U+10300). Its cmap does
    // not contain the former Linear B U+10000 sample on the checked Windows font.
    ('𐌀', "historic"),
    ('♡', "symbols"),
    ('测', "cjk_sc"),
    ('這', "cjk_tc"),
    ('한', "korean"),
    ('💗', "emoji"),
    ('📌', "emoji"),
    ('📁', "emoji"),
    ('𝓈', "math"),
];

#[derive(Clone, Copy)]
struct LegacyMetrics {
    ascent: f32,
    row_height: f32,
    center_y: f32,
}

// These inputs and formulas are independently copied from 278789bcf's
// ui_fonts.rs. Do not call production alignment helpers here: changing their
// target, clamp, or outline/COLR measurement must not also change the oracle.
fn legacy_center(data: &egui::FontData, samples: &[char]) -> Option<f32> {
    let face = ttf_parser::Face::parse(data.font.as_ref().as_ref(), data.index).unwrap();
    let mut centers = samples
        .iter()
        .filter_map(|&sample| {
            let id = face.glyph_index(sample)?;
            if let Some(rect) = face.glyph_bounding_box(id) {
                return Some(
                    (f32::from(rect.y_min) + f32::from(rect.y_max)) * 0.5
                        / f32::from(face.units_per_em()),
                );
            }
            let image = face.glyph_raster_image(id, face.units_per_em())?;
            Some(
                (f32::from(image.y) + f32::from(image.height) * 0.5)
                    / f32::from(image.pixels_per_em),
            )
        })
        .collect::<Vec<_>>();
    centers.sort_by(f32::total_cmp);
    let mid = centers.len() / 2;
    if centers.is_empty() {
        None
    } else if centers.len() % 2 == 0 {
        Some((centers[mid - 1] + centers[mid]) * 0.5)
    } else {
        Some(centers[mid])
    }
}

fn legacy_metrics(data: &egui::FontData) -> LegacyMetrics {
    let face = ttf_parser::Face::parse(data.font.as_ref().as_ref(), data.index).unwrap();
    let em = f32::from(face.units_per_em());
    let ascent = f32::from(face.ascender()) / em;
    let descent = f32::from(face.descender()) / em;
    LegacyMetrics {
        ascent,
        row_height: ascent - descent + f32::from(face.line_gap()) / em,
        center_y: legacy_center(data, &['今', 'あ', 'A', 'a', '0'])
            .unwrap_or((ascent + descent) * 0.5),
    }
}

fn legacy_centering(target: LegacyMetrics) -> f32 {
    (0.5 * target.row_height - (target.ascent - target.center_y)).clamp(-0.24, 0.24)
}

fn legacy_factor(name: &str, data: &egui::FontData, target: LegacyMetrics) -> f32 {
    let (samples, scale, row_alignment, missing) = match name {
        "primary" => return 0.0,
        "japanese" => (&['今', 'あ'][..], 1.0, true, 0.0),
        "text_symbols" => return -0.20,
        "historic" => return 0.04,
        "symbols" => return 0.05,
        "math" => (&['𝓈', '𝒸', '𝓇', '𝑒', '𝒶', '𝓂'][..], 0.98, false, -0.12),
        "emoji" => (&['🐾', '🧠', '🍧', '💗'][..], 0.90, false, -0.12),
        "cjk_sc" => (
            &['这', '哪', '衣', '约', '轮', '苏', '恶', '觉'][..],
            1.0,
            true,
            0.0,
        ),
        "cjk_tc" => (
            &['這', '哪', '衣', '約', '輪', '蘇', '惡', '覺'][..],
            1.0,
            true,
            0.0,
        ),
        "korean" => (&['한', '글', '가', '나', '다', '라'][..], 1.0, true, 0.0),
        _ => panic!("unaccounted legacy face {name}"),
    };
    let Some(center) = legacy_center(data, samples) else {
        return missing;
    };
    if row_alignment {
        let metrics = legacy_metrics(data);
        if name == "japanese" {
            // row_alignment_factor in 278789bcf used this flat operation order
            // for the selected primary's next-priority Japanese face.
            let visual_center =
                0.5 * target.row_height + metrics.ascent - 0.5 * metrics.row_height - center;
            return ((target.ascent - target.center_y) - visual_center).clamp(-0.24, 0.24);
        }
        let visual_center =
            0.5 * target.row_height + scale * (metrics.ascent - 0.5 * metrics.row_height - center);
        ((target.ascent - target.center_y - visual_center) / scale).clamp(-0.24, 0.24)
    } else {
        (center - target.center_y / scale).clamp(-0.24, 0.24)
    }
}

fn round_ui(value: f32) -> f32 {
    (value / egui::emath::GUI_ROUNDING).round() * egui::emath::GUI_ROUNDING
}

fn round_pixel(value: f32, pixels_per_point: f32) -> f32 {
    (value * pixels_per_point).round() / pixels_per_point
}

fn physical_placement_tolerance(pixels_per_point: f32) -> (f32, f32) {
    // StyledMetrics in both versions rounds ascent, descent and line gap to
    // q=GUI_ROUNDING. B037-Ap=(Af+Df-Lf-Ap-Dp+Lp)/2 has six q/2 errors,
    // each halved: at most 1.5q points. The independently rounded old/new
    // y_offset_in_points add at most q, giving 2.5q before pixel snapping.
    let before_snap = 2.5 * egui::emath::GUI_ROUNDING * pixels_per_point;
    // BOTH versions snap the baseline, add the glyph UV offset, then snap
    // the quad top. Plan A puts B037-Ap into that offset; this changes its
    // phase relative to the first snap. Even exact raw equality can thus
    // yield a one-pixel difference. Bound the old/new baseline snaps by
    // 2*0.5px and the old/new quad snaps by another 2*0.5px separately.
    // This conservative raw+2px budget is 2.15625px at PPP=2; it does not
    // claim that egui 0.38 removed baseline snapping. Raster/hinting/COLR
    // crop bounds cancel here because both predictions reuse the same raster.
    (before_snap, before_snap + 2.0)
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

/// Append a Unicode cmap containing exactly one original character-to-glyph
/// mapping. Redirect only this face's cmap directory record; TTC offsets are
/// absolute file offsets, so the collection and all other tables stay intact.
/// The cmap table checksum is updated too. These bytes never leave this test.
fn with_only_sample(source: &egui::FontData, sample: char) -> egui::FontData {
    let source_bytes = source.font.as_ref().as_ref();
    let glyph_id = ttf_parser::Face::parse(source_bytes, source.index)
        .unwrap()
        .glyph_index(sample)
        .unwrap_or_else(|| panic!("face {} does not contain {sample:?}", source.index));
    let face_offset = if source_bytes.starts_with(b"ttcf") {
        assert!(source.index < read_u32(source_bytes, 8));
        read_u32(source_bytes, 12 + source.index as usize * 4) as usize
    } else {
        assert_eq!(source.index, 0);
        0
    };
    let cmap_record = (0..read_u16(source_bytes, face_offset + 4) as usize)
        .map(|table| face_offset + 12 + table * 16)
        .find(|&offset| &source_bytes[offset..offset + 4] == b"cmap")
        .expect("Windows face must have a cmap table");

    // cmap header + one Windows full-Unicode encoding record + format 12.
    // A format-12 group maps this one scalar to its unchanged original glyph ID.
    let mut cmap = Vec::with_capacity(40);
    for value in [0_u16, 1, 3, 10] {
        cmap.extend_from_slice(&value.to_be_bytes());
    }
    cmap.extend_from_slice(&12_u32.to_be_bytes());
    for value in [12_u16, 0] {
        cmap.extend_from_slice(&value.to_be_bytes());
    }
    for value in [
        28_u32,
        0,
        1,
        sample as u32,
        sample as u32,
        u32::from(glyph_id.0),
    ] {
        cmap.extend_from_slice(&value.to_be_bytes());
    }
    assert_eq!(cmap.len(), 40);
    let checksum = cmap.chunks_exact(4).fold(0_u32, |sum, word| {
        sum.wrapping_add(u32::from_be_bytes(word.try_into().unwrap()))
    });
    let mut bytes = source_bytes.to_vec();
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let cmap_offset = u32::try_from(bytes.len()).unwrap();
    bytes.extend_from_slice(&cmap);
    for (field, value) in [(4, checksum), (8, cmap_offset), (12, cmap.len() as u32)] {
        bytes[cmap_record + field..cmap_record + field + 4].copy_from_slice(&value.to_be_bytes());
    }

    let face = ttf_parser::Face::parse(&bytes, source.index).unwrap();
    assert_eq!(face.glyph_index(sample), Some(glyph_id));
    for &(other, _) in SAMPLES {
        if other != sample {
            assert_eq!(
                face.glyph_index(other),
                None,
                "unexpected route for {other:?}"
            );
        }
    }
    let mut data = source.clone();
    data.font = Arc::new(bytes);
    data
}

fn font_missing(path: &std::path::Path, label: &str) -> bool {
    if path.is_file() {
        false
    } else {
        eprintln!(
            "SKIP {label}: required Windows font is not installed: {}",
            path.display()
        );
        true
    }
}

/// Match text_layout::tessellate_glyphs, including the final physical-pixel snap.
/// This measures the real raster quad, not the line box or the derived formula.
fn rendered_rect(glyph: &Glyph, pixels_per_point: f32) -> egui::Rect {
    assert!(
        !glyph.uv_rect.is_nothing(),
        "missing raster for {:?}",
        glyph.chr
    );
    let top_left = glyph.pos + glyph.uv_rect.offset;
    let snapped = egui::pos2(
        (top_left.x * pixels_per_point).round() / pixels_per_point,
        (top_left.y * pixels_per_point).round() / pixels_per_point,
    );
    egui::Rect::from_min_size(snapped, glyph.uv_rect.size)
}

fn assert_mixed_face_placement(label: &str, settings: crate::settings::UiFontSettings) {
    let custom = matches!(
        &settings.selection,
        crate::settings::UiFontSelection::Face { .. }
    );
    if let crate::settings::UiFontSelection::Face { path, .. } = &settings.selection
        && font_missing(path, label)
    {
        return;
    }
    if !JAPANESE_FONT_PATHS
        .iter()
        .any(|path| std::path::Path::new(path).is_file())
    {
        eprintln!("SKIP {label}: none of the default Japanese Windows fonts is installed");
        return;
    }
    for &(_, name) in SAMPLES.iter().skip(2) {
        let fallback = USER_TEXT_FALLBACKS
            .iter()
            .find(|font| font.name == name)
            .unwrap();
        if font_missing(std::path::Path::new(fallback.path), label) {
            return;
        }
    }

    let installed = mimageviewer_font_definitions_for(&settings);
    let primary_name = if custom { "ui_primary" } else { "japanese" };
    // Check every sample against its real cmap before editing any test-only
    // cmap or laying out text. Report all missing glyphs together, so a bad
    // representative cannot hide the remaining coverage prerequisites.
    let mut missing_samples = Vec::new();
    for &(sample, name) in SAMPLES {
        let source_name = if name == "primary" {
            primary_name
        } else {
            name
        };
        let data = installed.font_data.get(source_name).unwrap_or_else(|| {
            panic!("{label}: production installer did not register {source_name}")
        });
        let face = ttf_parser::Face::parse(data.font.as_ref().as_ref(), data.index).unwrap();
        if face.glyph_index(sample).is_none() {
            missing_samples.push(format!(
                "{source_name} face {} does not contain {sample:?} (U+{:04X})",
                data.index, sample as u32
            ));
        }
    }
    assert!(
        missing_samples.is_empty(),
        "{label}: sample cmap coverage failures:\n{}",
        missing_samples.join("\n")
    );
    let target = legacy_metrics(&installed.font_data[primary_name]);
    let default_target = legacy_metrics(&installed.font_data["japanese"]);
    let toolbar_factor = if custom {
        legacy_centering(target) - legacy_centering(default_target)
    } else {
        0.0
    };
    let mut failures = Vec::new();
    let mut measurements = Vec::new();
    let toolbar_id = egui::FontFamily::Name(Arc::from(TOOLBAR_TEXT_FAMILY_NAME));
    let toolbar_names = &installed.families[&toolbar_id];
    for (toolbar, natural) in [(false, false), (true, false), (true, true)] {
        let mut definitions = installed.clone();
        let mut family = Vec::new();
        let mut selected_samples = Vec::new();
        let mut expectations = Vec::new();
        for &(sample, name) in SAMPLES {
            let source_name = if natural {
                toolbar_names
                    .iter()
                    .find(|name| {
                        let data = &installed.font_data[*name];
                        ttf_parser::Face::parse(data.font.as_ref().as_ref(), data.index)
                            .unwrap()
                            .glyph_index(sample)
                            .is_some()
                    })
                    .unwrap_or_else(|| panic!("{label}: toolbar does not cover {sample:?}"))
                    .as_str()
            } else {
                match (name, toolbar) {
                    ("primary", false) => primary_name,
                    ("primary", true) if custom => "ui_primary_toolbar",
                    ("primary", true) | ("japanese", true) => "japanese_toolbar",
                    _ => name,
                }
            };
            let name = if natural {
                match source_name {
                    "ui_primary_toolbar" => "primary",
                    "japanese_toolbar" => "japanese",
                    other => other,
                }
            } else {
                name
            };
            if natural && sample == '📌' {
                assert_eq!(
                    source_name, "emoji",
                    "{label}: toolbar pin must use Segoe UI Emoji"
                );
            }
            selected_samples.push((sample, name));
            let source = installed.font_data.get(source_name).unwrap_or_else(|| {
                panic!("{label}: production installer did not register {source_name}")
            });
            let scale = match name {
                "math" => 0.98,
                "emoji" => 0.90,
                "historic" | "symbols" => 0.96,
                _ => 1.0,
            };
            assert_eq!(source.tweak.scale, scale, "{label}: {name} legacy scale");
            let mut factor = if name == "japanese" && !custom {
                0.0
            } else {
                legacy_factor(name, source, target)
            };
            let points = if toolbar && matches!(name, "primary" | "japanese") {
                factor += toolbar_factor / scale;
                3.5 + settings.vertical_adjust
            } else {
                0.0
            };
            expectations.push((factor, points, source.tweak.clone()));
            if !natural {
                let test_name = format!("placement-{name}-{}", sample as u32);
                definitions.font_data.insert(
                    test_name.clone(),
                    Arc::new(with_only_sample(source, sample)),
                );
                family.push(test_name);
            }
        }
        // Test-only cmap routing leaves glyph IDs, metrics and raster data intact.
        for (&(sample, expected), actual_name) in selected_samples.iter().zip(&family) {
            let route = family.iter().find(|name| {
                let data = &definitions.font_data[*name];
                ttf_parser::Face::parse(data.font.as_ref().as_ref(), data.index)
                    .unwrap()
                    .glyph_index(sample)
                    .is_some()
            });
            assert_eq!(
                route,
                Some(actual_name),
                "{label}: {sample:?} must use {expected}"
            );
        }
        let family_id = if natural {
            toolbar_id.clone()
        } else {
            let family_id = egui::FontFamily::Name(Arc::from(SAMPLE_FAMILY));
            definitions.families.insert(family_id.clone(), family);
            family_id
        };
        let mut fonts = Fonts::new(TextOptions::default(), definitions);
        for &(pixels_per_point, sizes) in PLACEMENT_CASES {
            let (raw_budget, quad_budget) = physical_placement_tolerance(pixels_per_point);
            for &size in sizes {
                let text: String = SAMPLES.iter().map(|(sample, _)| *sample).collect();
                let galley = fonts
                    .with_pixels_per_point(pixels_per_point)
                    .layout_no_wrap(
                        text,
                        egui::FontId::new(size, family_id.clone()),
                        egui::Color32::WHITE,
                    );
                assert_eq!(
                    galley.rows.len(),
                    1,
                    "{label}: all samples must share one row"
                );
                let row = &galley.rows[0].row;
                assert_eq!(
                    row.glyphs.len(),
                    SAMPLES.len(),
                    "{label}: no sample may be missing"
                );
                for ((glyph, &(sample, name)), (old_factor, old_points, tweak)) in
                    row.glyphs.iter().zip(&selected_samples).zip(&expectations)
                {
                    if glyph.chr != sample || glyph.uv_rect.is_nothing() {
                        failures.push(format!("{label} toolbar={toolbar} natural={natural} ppp={pixels_per_point} size={size} {name} {sample:?}: missing/wrong raster {glyph:?}"));
                        continue;
                    }
                    // Original epaint-0.37.0/src/text/text_layout.rs:1100-1115:
                    // face ascent + valign row gap + half explicit
                    // line-height gap + half primary/face-height gap, then pixel round.
                    // layout_no_wrap uses TextFormat's default valign=BOTTOM (1).
                    // Keep 0.37's left-to-right operation order exactly. Summing
                    // the valign and explicit-height gaps first changes rounding.
                    let old_baseline = glyph.font_face_ascent
                        + 1.0 * (row.size.y - glyph.line_height)
                        + 0.5 * (glyph.line_height - glyph.font_height)
                        + 0.5 * (glyph.font_height - glyph.font_face_height);
                    let new_baseline = glyph.font_ascent
                        + 1.0 * (row.size.y - glyph.line_height)
                        + 0.5 * (glyph.line_height - glyph.font_height);
                    let is_primary = name == "primary" || (name == "japanese" && !custom);
                    let old_offset = round_ui(size * tweak.scale * *old_factor + *old_points);
                    let new_offset =
                        round_ui(size * tweak.scale * tweak.y_offset_factor + tweak.y_offset);
                    let raw_delta = ((new_baseline + new_offset) - (old_baseline + old_offset))
                        * pixels_per_point;
                    // Undo the installed Plan A UV offset, then apply the
                    // independent old calibration to the same glyph raster.
                    // When equal, preserve the exact UV value instead of adding
                    // an avoidable subtract-and-readd f32 rounding artifact.
                    let old_uv_offset = if new_offset == old_offset {
                        glyph.uv_rect.offset.y
                    } else {
                        glyph.uv_rect.offset.y - new_offset + old_offset
                    };
                    let expected_top = round_pixel(
                        round_pixel(old_baseline, pixels_per_point) + old_uv_offset,
                        pixels_per_point,
                    );
                    let actual = rendered_rect(glyph, pixels_per_point);
                    let quad_delta = (actual.top() - expected_top) * pixels_per_point;
                    let measured = format!(
                        "{label} toolbar={toolbar} natural={natural} ppp={pixels_per_point} size={size} {name} {sample:?}: raw_delta={raw_delta}px budget={raw_budget}px, quad_delta={quad_delta}px budget={quad_budget}px, old_top={expected_top}, actual={actual:?}, old_factor={old_factor}, old_points={old_points}, old_baseline={old_baseline}, new_baseline={new_baseline}, old_offset={old_offset}, new_offset={new_offset}, tweak={tweak:?}, glyph={glyph:?}"
                    );
                    if !raw_delta.is_finite()
                        || raw_delta.abs() > raw_budget
                        || !quad_delta.is_finite()
                        || quad_delta.abs() > quad_budget
                        || tweak.y_offset != *old_points
                        || (is_primary && old_baseline != new_baseline)
                        || glyph.pos.y != round_pixel(new_baseline, pixels_per_point)
                    {
                        failures.push(measured.clone());
                    }
                    measurements.push(measured);
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{label}: legacy placement failures:\n{}\nAll glyphs (PPP=1 search marker and PPP=2 original sizes):\n{}",
        failures.join("\n"),
        measurements.join("\n")
    );
}

#[test]
fn colr_and_math_alignment_centers_keep_the_037_outline_precedence() {
    for (path, samples) in [
        (
            r"C:\Windows\Fonts\seguiemj.ttf",
            &['🐾', '🧠', '🍧', '💗'][..],
        ),
        (
            r"C:\Windows\Fonts\cambria.ttc",
            &['𝓈', '𝒸', '𝓇', '𝑒', '𝒶', '𝓂'][..],
        ),
    ] {
        let path = std::path::Path::new(path);
        if font_missing(path, "legacy outline center") {
            continue;
        }
        let data = FontFile::load(path, 0).unwrap();
        let face = ttf_parser::Face::parse(data.bytes(), 0).unwrap();
        let mut failures = Vec::new();
        for &sample in samples {
            let id = face.glyph_index(sample).unwrap();
            // 0.37 did not require every sample to have an outline. It used
            // the raster-image bounds next, or omitted an unmeasurable sample.
            let expected = face
                .glyph_bounding_box(id)
                .map(|rect| {
                    (f32::from(rect.y_min) + f32::from(rect.y_max)) * 0.5
                        / f32::from(face.units_per_em())
                })
                .or_else(|| {
                    face.glyph_raster_image(id, face.units_per_em())
                        .map(|image| {
                            (f32::from(image.y) + f32::from(image.height) * 0.5)
                                / f32::from(image.pixels_per_em)
                        })
                });
            let actual = font_center_y_for_samples(&data, &[sample]);
            if actual != expected {
                failures.push(format!(
                    "{sample:?}: expected legacy center={expected:?}, actual={actual:?}"
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{}: {}",
            path.display(),
            failures.join("\n")
        );
    }
}

fn custom_settings(
    path: &str,
    family: &str,
    label: &str,
) -> Option<crate::settings::UiFontSettings> {
    let path = std::path::PathBuf::from(path);
    if font_missing(&path, label) {
        return None;
    }
    let mut database = fontdb::Database::new();
    database.load_font_file(&path).unwrap();
    let face_index = database
        .faces()
        .find(|face| {
            face.style == fontdb::Style::Normal
                && face
                    .families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
        .unwrap_or_else(|| panic!("{label}: collection does not contain upright {family}"))
        .index;
    Some(crate::settings::UiFontSettings {
        selection: crate::settings::UiFontSelection::Face {
            path,
            face_index,
            display_name: label.into(),
            post_script_name: String::new(),
        },
        vertical_adjust: 0.0,
    })
}

#[test]
fn windows_default_primary_and_toolbar_preserve_037_fallback_placement() {
    assert_mixed_face_placement("default", crate::settings::UiFontSettings::default());
}

#[test]
fn windows_meiryo_primary_and_toolbar_preserve_037_fallback_placement() {
    if let Some(settings) = custom_settings(r"C:\Windows\Fonts\meiryo.ttc", "Meiryo", "Meiryo") {
        assert_mixed_face_placement("Meiryo", settings);
    }
}

#[test]
fn windows_meiryo_bold_primary_and_toolbar_preserve_037_fallback_placement() {
    if let Some(settings) =
        custom_settings(r"C:\Windows\Fonts\meiryob.ttc", "Meiryo", "Meiryo Bold")
    {
        assert_mixed_face_placement("Meiryo Bold", settings);
    }
}

#[test]
fn windows_biz_udpgothic_primary_and_toolbar_preserve_037_fallback_placement() {
    if let Some(settings) = custom_settings(
        r"C:\Windows\Fonts\BIZ-UDGothicR.ttc",
        "BIZ UDPGothic",
        "BIZ UDPGothic",
    ) {
        assert_mixed_face_placement("BIZ UDPGothic", settings);
    }
}

#[test]
fn windows_manual_toolbar_adjustment_preserves_037_fallback_placement() {
    if let Some(mut settings) =
        custom_settings(r"C:\Windows\Fonts\meiryo.ttc", "Meiryo", "Meiryo adjusted")
    {
        settings.vertical_adjust = 1.25;
        assert_mixed_face_placement("Meiryo adjusted", settings);
    }
}
