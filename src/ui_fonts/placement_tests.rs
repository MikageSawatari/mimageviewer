//! Windows-font regression of the actual 0.38 mixed-face glyph placement.
//!
//! FontDefinitions and tweaks come from the production installer. The test-only
//! cmap copies force each sample through its intended face even when an earlier
//! face also covers it (notably Japanese fonts covering `這`). All glyph IDs,
//! outlines, metrics and tweaks remain those of the installed Windows fonts.

use super::*;
use egui::epaint::text::{Fonts, Glyph, TextOptions};

const PIXELS_PER_POINT: f32 = 2.0;
const LOGICAL_FONT_SIZE: f32 = 14.0;
const SAMPLE_FAMILY: &str = "miv-placement-regression";
const SAMPLES: &[(char, &str)] = &[
    ('今', "primary"),
    ('测', "cjk_sc"),
    ('這', "cjk_tc"),
    ('한', "korean"),
    ('💗', "emoji"),
    ('𝓈', "math"),
];

fn physical_center_tolerance(is_color: bool, scale: f32) -> f32 {
    // Bounds in physical pixels, from epaint 0.38's actual rounding stages:
    // * Raster bounds: outline control_box().expand(), or COLR's alpha crop,
    //   rounds the two opposite edges outward by <1px each. Their midpoint
    //   moves by at most 0.5px per face: 2 * 0.5px for fallback versus 今.
    // * styled_metrics rounds the fallback tweak to GUI_ROUNDING (1/32pt):
    //   <= GUI_ROUNDING/2 * ppp. The primary 今 has no tweak.
    // * text_layout's ascent/row/baseline rounding is shared and cancels.
    // * tessellate_glyphs snaps the final fallback UV top-left: <=0.5px.
    //   今's untweaked outline UV offset and baseline are already whole pixels
    //   (asserted below), so its final snap adds zero, not another 0.5px.
    // * allocate_bitmap only divides integer raster dimensions by ppp; atlas
    //   placement adds no vertical-position rounding.
    // * COLR's normalized center was measured at 128ppem. Its <=0.5px crop
    //   midpoint error scales to <=0.5 * requested_ppem / 128 here.
    // Thus ppp=2 gives 1.53125px for outlines and 1.6296875px for scale=.9
    // COLR. Representative-glyph variation and hinting changes are not extra
    // allowances; a glyph outside this rounding budget must still fail.
    let raster_edges = 2.0 * 0.5;
    let tweak_rounding = 0.5 * egui::emath::GUI_ROUNDING * PIXELS_PER_POINT;
    let final_snap = 0.5;
    let measurement = if is_color {
        0.5 * LOGICAL_FONT_SIZE * scale * PIXELS_PER_POINT / COLOR_CENTER_MEASUREMENT_PPEM
    } else {
        0.0
    };
    raster_edges + tweak_rounding + final_snap + measurement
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
    for &(_, name) in SAMPLES.iter().skip(1) {
        let fallback = USER_TEXT_FALLBACKS
            .iter()
            .find(|font| font.name == name)
            .unwrap();
        if font_missing(std::path::Path::new(fallback.path), label) {
            return;
        }
    }

    let mut definitions = mimageviewer_font_definitions_for(&settings);
    let primary_name = match settings.selection {
        crate::settings::UiFontSelection::Face { .. } => "ui_primary",
        _ => "japanese",
    };
    let mut family = Vec::new();
    for &(sample, name) in SAMPLES {
        let source_name = if name == "primary" {
            primary_name
        } else {
            name
        };
        let source = definitions.font_data.get(source_name).unwrap_or_else(|| {
            panic!("{label}: production installer did not register {source_name}")
        });
        let data = with_only_sample(source, sample);
        let test_name = format!("placement-{name}");
        definitions
            .font_data
            .insert(test_name.clone(), Arc::new(data));
        family.push(test_name);
    }
    // Prove that every sample really comes from the intended face, rather than
    // merely observing a successful layout through some earlier fallback.
    for (&(sample, expected), actual_name) in SAMPLES.iter().zip(&family) {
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
    let family_id = egui::FontFamily::Name(Arc::from(SAMPLE_FAMILY));
    definitions.families.insert(family_id.clone(), family);
    let mut fonts = Fonts::new(TextOptions::default(), definitions);
    let text: String = SAMPLES.iter().map(|(sample, _)| *sample).collect();
    let galley = fonts
        .with_pixels_per_point(PIXELS_PER_POINT)
        .layout_no_wrap(
            text,
            egui::FontId::new(LOGICAL_FONT_SIZE, family_id),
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
    let japanese = &row.glyphs[0];
    assert_eq!(japanese.chr, '今');
    assert!(!japanese.is_color);
    let reference_top = (japanese.pos.y + japanese.uv_rect.offset.y) * PIXELS_PER_POINT;
    assert_eq!(
        reference_top,
        reference_top.round(),
        "{label}: primary snap must be exact"
    );
    let reference_center = rendered_rect(japanese, PIXELS_PER_POINT).center().y;
    let mut failures = Vec::new();
    let mut measurements = Vec::new();
    for (glyph, &(sample, name)) in row.glyphs.iter().zip(SAMPLES) {
        if glyph.chr != sample || glyph.pos.y != japanese.pos.y {
            failures.push(format!(
                "{name} {sample:?}: wrong sample or primary baseline: {glyph:?}"
            ));
        }
        if glyph.uv_rect.is_nothing() {
            failures.push(format!("{name} {sample:?}: missing raster"));
            continue;
        }
        let rect = rendered_rect(glyph, PIXELS_PER_POINT);
        let difference = (rect.center().y - reference_center) * PIXELS_PER_POINT;
        let scale = USER_TEXT_FALLBACKS
            .iter()
            .find(|font| font.name == name)
            .map_or(1.0, |font| font.scale);
        let tolerance = physical_center_tolerance(glyph.is_color, scale);
        let measured = format!(
            "{name} {sample:?}: delta={difference}px, budget={tolerance}px, rect={rect:?}, glyph={glyph:?}"
        );
        if !difference.is_finite() || difference.abs() > tolerance {
            failures.push(measured.clone());
        }
        measurements.push(measured);
    }
    assert!(
        failures.is_empty(),
        "{label}: placement failures:\n{}\nAll glyphs (ppp={PIXELS_PER_POINT}, reference={reference_center}):\n{}",
        failures.join("\n"),
        measurements.join("\n")
    );
}

#[test]
fn colr_centers_follow_the_painted_raster_instead_of_the_base_outline() {
    let path = std::path::Path::new(r"C:\Windows\Fonts\seguiemj.ttf");
    if font_missing(path, "COLR center") {
        return;
    }
    let data = FontFile::load(path, 0).unwrap();
    let face = ttf_parser::Face::parse(data.bytes(), 0).unwrap();
    let fallback = USER_TEXT_FALLBACKS
        .iter()
        .find(|font| font.name == "emoji")
        .unwrap();
    let samples = ['🐾', '🧠', '🍧', '💗'];
    let mut definitions = egui::FontDefinitions::empty();
    definitions
        .font_data
        .insert("emoji".into(), Arc::new(data.font.clone()));
    definitions
        .families
        .insert(egui::FontFamily::Proportional, vec!["emoji".into()]);
    let mut fonts = Fonts::new(TextOptions::default(), definitions);
    let ppem = LOGICAL_FONT_SIZE * fallback.scale * PIXELS_PER_POINT;
    let galley = fonts.with_pixels_per_point(1.0).layout_no_wrap(
        samples.iter().collect(),
        egui::FontId::proportional(ppem),
        egui::Color32::WHITE,
    );
    let mut failures = Vec::new();
    for sample in samples {
        assert!(
            face.is_color_glyph(face.glyph_index(sample).unwrap()),
            "{sample:?} must use COLR"
        );
        let glyph = galley
            .rows
            .iter()
            .flat_map(|row| &row.row.glyphs)
            .find(|glyph| glyph.chr == sample)
            .unwrap();
        assert!(
            glyph.is_color && !glyph.uv_rect.is_nothing(),
            "{sample:?} must have painted color pixels"
        );
        let measured = font_center_y_for_samples(&data, &[sample]).unwrap();
        // No tweaks or tessellation in this comparison: only the independent
        // crop-midpoint rounding at the two raster sizes remains.
        let residual = measured * ppem + glyph.uv_rect.offset.y + 0.5 * glyph.uv_rect.size.y;
        let budget = 0.5 + 0.5 * ppem / COLOR_CENTER_MEASUREMENT_PPEM;
        if residual.abs() > budget {
            failures.push(format!(
                "{sample:?}: raster center error={residual}px, budget={budget}px"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "COLR center errors:\n{}",
        failures.join("\n")
    );
}

#[test]
fn mathematical_samples_keep_the_non_colr_outline_measurement() {
    let path = std::path::Path::new(r"C:\Windows\Fonts\cambria.ttc");
    if font_missing(path, "math center") {
        return;
    }
    let data = FontFile::load(path, 0).unwrap();
    let face = ttf_parser::Face::parse(data.bytes(), 0).unwrap();
    for sample in ['𝓈', '𝒸', '𝓇', '𝑒', '𝒶', '𝓂'] {
        let id = face.glyph_index(sample).unwrap();
        assert!(!face.is_color_glyph(id));
        let rect = face.glyph_bounding_box(id).unwrap();
        let expected = (f32::from(rect.y_min) + f32::from(rect.y_max))
            / (2.0 * f32::from(face.units_per_em()));
        assert_eq!(font_center_y_for_samples(&data, &[sample]), Some(expected));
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
fn windows_default_primary_fallback_rasters_share_visual_center() {
    assert_mixed_face_placement("default", crate::settings::UiFontSettings::default());
}

#[test]
fn windows_meiryo_primary_fallback_rasters_share_visual_center() {
    if let Some(settings) = custom_settings(r"C:\Windows\Fonts\meiryo.ttc", "Meiryo", "Meiryo") {
        assert_mixed_face_placement("Meiryo", settings);
    }
}

#[test]
fn windows_meiryo_bold_primary_fallback_rasters_share_visual_center() {
    if let Some(settings) =
        custom_settings(r"C:\Windows\Fonts\meiryob.ttc", "Meiryo", "Meiryo Bold")
    {
        assert_mixed_face_placement("Meiryo Bold", settings);
    }
}

#[test]
fn windows_biz_udpgothic_primary_fallback_rasters_share_visual_center() {
    if let Some(settings) = custom_settings(
        r"C:\Windows\Fonts\BIZ-UDGothicR.ttc",
        "BIZ UDPGothic",
        "BIZ UDPGothic",
    ) {
        assert_mixed_face_placement("BIZ UDPGothic", settings);
    }
}
