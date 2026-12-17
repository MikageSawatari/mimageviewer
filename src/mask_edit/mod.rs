//! 補正レイヤーとループアニメーションで共有する、App 非依存の f32 alpha マスク編集。
//!
//! ラスターの筆・塗りつぶし・形態処理、編集対象の選択と準備、図形の変換を扱う。
//! `input` はキャンバス入力の純粋な判断を持つ。App の入出力、編集セッション、
//! 保存と Undo は呼び出し側が所有する。

use std::sync::Arc;

mod input;
pub(crate) use input::*;

use eframe::egui;

use crate::app::{LocalAdjustMaskEditTarget, LocalAdjustMaskTool};

const LOCAL_ADJUST_EDGE_BRUSH_INCLUDE_BOUNDARY_RADIUS: isize = 2;

pub(crate) fn effective_local_mask_edit_target(
    layer: &local_adjust_core::LocalAdjustmentLayer,
    selected: LocalAdjustMaskEditTarget,
) -> Option<LocalAdjustMaskEditTarget> {
    match &layer.mask {
        local_adjust_core::LocalMask::Raster(_) | local_adjust_core::LocalMask::RasterVector(_) => {
            Some(LocalAdjustMaskEditTarget::Base)
        }
        local_adjust_core::LocalMask::Full => (selected
            == LocalAdjustMaskEditTarget::OverrideSubtract)
            .then_some(LocalAdjustMaskEditTarget::OverrideSubtract),
        _ => matches!(
            selected,
            LocalAdjustMaskEditTarget::OverrideAdd | LocalAdjustMaskEditTarget::OverrideSubtract
        )
        .then_some(selected),
    }
}

pub(crate) fn local_mask_override_slot_mut(
    layer: &mut local_adjust_core::LocalAdjustmentLayer,
    target: LocalAdjustMaskEditTarget,
) -> Option<&mut Option<local_adjust_core::RasterVectorMask>> {
    match target {
        LocalAdjustMaskEditTarget::OverrideAdd => Some(&mut layer.manual_override.add),
        LocalAdjustMaskEditTarget::OverrideSubtract => Some(&mut layer.manual_override.subtract),
        _ => None,
    }
}

fn local_adjust_raster_vector_has_content(mask: &local_adjust_core::RasterVectorMask) -> bool {
    mask.alpha.iter().any(|a| *a > 0.0) || !mask.shapes.is_empty()
}

pub(crate) fn local_adjust_morph_alpha_1px(
    src: &[f32],
    width: usize,
    height: usize,
    dilate: bool,
) -> Vec<f32> {
    if width == 0 || height == 0 || src.len() < width.saturating_mul(height) {
        return src.to_vec();
    }
    let mut out = vec![0.0; src.len()];
    for y in 0..height {
        for x in 0..width {
            let mut value = if dilate { 0.0_f32 } else { 1.0_f32 };
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    let sample = src[yy * width + xx].clamp(0.0, 1.0);
                    if dilate {
                        value = value.max(sample);
                    } else {
                        value = value.min(sample);
                    }
                }
            }
            out[y * width + x] = value;
        }
    }
    out
}

pub(crate) fn flood_fill_local_adjust_alpha_mask(
    alpha: &mut local_adjust_core::MaskAlpha,
    source: &egui::ColorImage,
    seed_x: usize,
    seed_y: usize,
    fill: crate::mask_db::BucketFill,
    bucket_source: crate::mask_db::BucketSource,
    shapes: &[local_adjust_core::MaskShape],
) -> crate::mask_db::BucketFillOutcome {
    let [width, height] = source.resolution();
    let expected_len = width.saturating_mul(height);
    if width == 0
        || height == 0
        || seed_x >= width
        || seed_y >= height
        || alpha.len() < expected_len
    {
        return crate::mask_db::BucketFillOutcome::Invalid;
    }
    // Reject matching seeds before bitmap allocation, full shape composition,
    // or copy-on-write of the original alpha plane.
    if bucket_source == crate::mask_db::BucketSource::DrawnMask
        && local_adjust_core::rasterized_shapes_value_at(
            alpha[seed_y * width + seed_x] >= 0.5,
            width,
            height,
            shapes,
            seed_x,
            seed_y,
        ) == fill.value
    {
        return crate::mask_db::BucketFillOutcome::SeedAlreadyValue;
    }
    let mut bitmap: Vec<bool> = alpha[..expected_len]
        .iter()
        .map(|value| *value >= 0.5)
        .collect();
    let outcome = match bucket_source {
        crate::mask_db::BucketSource::ImageColor => {
            crate::mask_db::flood_fill_bitmap_mask(&mut bitmap, source, seed_x, seed_y, fill)
        }
        crate::mask_db::BucketSource::DrawnMask => {
            let mut composite = bitmap.clone();
            local_adjust_core::rasterize_shapes_into_bitmap(
                &mut composite,
                source.resolution()[0],
                source.resolution()[1],
                shapes,
            );
            crate::mask_db::flood_fill_composite_mask(
                &mut bitmap,
                composite,
                source.resolution(),
                seed_x,
                seed_y,
                fill,
            )
        }
    };
    if outcome != crate::mask_db::BucketFillOutcome::Filled {
        return outcome;
    }
    let alpha = std::sync::Arc::make_mut(alpha);
    for (alpha, value) in alpha[..expected_len].iter_mut().zip(bitmap) {
        *alpha = if value { 1.0 } else { 0.0 };
    }
    outcome
}

/// [`local_adjust_prepare_target_raster_vector_mask`] が文書へ何をしたか。
///
/// 3 つに分けているのは、**取り消してよい書き込みとそうでない書き込みがある**ため。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalAdjustMaskPreparation {
    /// 既にあるマスクをそのまま貸した。文書は無傷。
    Untouched,
    /// 既存のマスクを整えた (Raster から RasterVector への昇格 / 画像サイズへのリサイズ)。
    /// 内容を保つ正規化なので、編集が効かなくても残してよい。
    Normalized,
    /// 空のスロットを新しく作った。**編集が効かなければ取り消す** (作成前は `None`
    /// だったので、捨てても利用者のマスクは失われない)。
    Created,
}

/// [`local_adjust_prepare_target_raster_vector_mask`] の結果。
///
/// `preparation` は「この呼び出しが文書へ何を書いたか」。編集を諦めるときも、これを
/// [`crate::ui_adjustment_panel::LocalAdjustCanvasEdit::prepared_only`] へ載せて返さないと書き込みが宙に浮く。
pub(crate) struct LocalAdjustPreparedMask<'a> {
    pub(crate) mask: &'a mut local_adjust_core::RasterVectorMask,
    pub(crate) preparation: LocalAdjustMaskPreparation,
}

/// 編集対象の RasterVector マスクを用意して貸す。**この関数は文書を書き換える**
/// (空スロットの作成 / Raster から RasterVector への昇格 / 画像サイズへのリサイズ)。
///
/// `None` を返すときは 1 バイトも書いていない。これは呼び出し側が
/// [`crate::ui_adjustment_panel::LocalAdjustCanvasEdit::Untouched`] を返せる根拠なので、崩さないこと。
pub(crate) fn local_adjust_prepare_target_raster_vector_mask<'a>(
    layer: &'a mut local_adjust_core::LocalAdjustmentLayer,
    target: LocalAdjustMaskEditTarget,
    image_dims: (usize, usize),
    create: bool,
) -> Option<LocalAdjustPreparedMask<'a>> {
    let (width, height) = (image_dims.0.max(1), image_dims.1.max(1));
    let mut preparation = LocalAdjustMaskPreparation::Untouched;
    if target == LocalAdjustMaskEditTarget::Base
        && matches!(layer.mask, local_adjust_core::LocalMask::Raster(_))
    {
        let old = std::mem::replace(&mut layer.mask, local_adjust_core::LocalMask::Full);
        if let local_adjust_core::LocalMask::Raster(mask) = old {
            layer.mask =
                local_adjust_core::LocalMask::RasterVector(local_adjust_core::RasterVectorMask {
                    width: mask.width,
                    height: mask.height,
                    alpha: mask.alpha,
                    shapes: Vec::new(),
                });
            preparation = LocalAdjustMaskPreparation::Normalized;
        }
    }

    match target {
        LocalAdjustMaskEditTarget::Base => match &mut layer.mask {
            local_adjust_core::LocalMask::RasterVector(mask) => {
                if !mask.matches_dims(width, height) {
                    mask.resize_to(width, height);
                    preparation = LocalAdjustMaskPreparation::Normalized;
                }
                Some(LocalAdjustPreparedMask { mask, preparation })
            }
            _ => None,
        },
        LocalAdjustMaskEditTarget::OverrideAdd | LocalAdjustMaskEditTarget::OverrideSubtract => {
            let slot = local_mask_override_slot_mut(layer, target)?;
            match slot {
                Some(mask) => {
                    if !mask.matches_dims(width, height) {
                        mask.resize_to(width, height);
                        preparation = LocalAdjustMaskPreparation::Normalized;
                    }
                    Some(LocalAdjustPreparedMask { mask, preparation })
                }
                None if create => {
                    *slot = Some(local_adjust_core::RasterVectorMask::empty(width, height));
                    Some(LocalAdjustPreparedMask {
                        mask: slot.as_mut().unwrap(),
                        preparation: LocalAdjustMaskPreparation::Created,
                    })
                }
                None => None,
            }
        }
        LocalAdjustMaskEditTarget::None => None,
    }
}

pub(crate) fn mask_detect_local_target_size(
    layer: &local_adjust_core::LocalAdjustmentLayer,
    target: LocalAdjustMaskEditTarget,
) -> Option<[usize; 2]> {
    if target == LocalAdjustMaskEditTarget::Base {
        if let local_adjust_core::LocalMask::Raster(mask) = &layer.mask {
            return Some([mask.width, mask.height]);
        }
    }
    local_adjust_target_raster_vector_mask_ref(layer, target).map(|mask| [mask.width, mask.height])
}

pub(crate) fn local_adjust_target_raster_vector_mask_ref(
    layer: &local_adjust_core::LocalAdjustmentLayer,
    target: LocalAdjustMaskEditTarget,
) -> Option<&local_adjust_core::RasterVectorMask> {
    match target {
        LocalAdjustMaskEditTarget::Base => match &layer.mask {
            local_adjust_core::LocalMask::RasterVector(mask) => Some(mask),
            _ => None,
        },
        LocalAdjustMaskEditTarget::OverrideAdd => layer.manual_override.add.as_ref(),
        LocalAdjustMaskEditTarget::OverrideSubtract => layer.manual_override.subtract.as_ref(),
        LocalAdjustMaskEditTarget::None => None,
    }
}

/// 共有所有の文書のうち 1 レイヤーを圧縮する。**落とすものがあるときだけ複製する。**
///
/// 判定せずに `Arc::make_mut` を呼ぶと、落とすものが無い通常のケース (= 図形も筆も
/// 中身を残して終わったとき) でも原寸マスクを 1 枚複製することになる。文書はマップが
/// 常に 1 つ握っているので、`make_mut` は必ず実複製になる点に注意。
pub(crate) fn compact_local_adjust_manual_override_in(
    layers: &mut local_adjust_core::LocalAdjustmentLayers,
    layer_idx: usize,
) {
    if !layers
        .get(layer_idx)
        .is_some_and(local_adjust_manual_override_is_compactable)
    {
        return;
    }
    if let Some(layer) = Arc::make_mut(layers).get_mut(layer_idx) {
        compact_local_adjust_manual_override(layer);
    }
}

/// [`compact_local_adjust_manual_override`] が実際に何かを落とすか。
///
/// 両者が食い違うと「圧縮したのに複製していない」= 文書が黙って共有されたまま
/// 書き換わる、または「複製したのに落とすものが無い」= 無駄な複製になる。
/// 一致することは `compaction_predicate_agrees_with_the_operation` が検査する。
pub(crate) fn local_adjust_manual_override_is_compactable(
    layer: &local_adjust_core::LocalAdjustmentLayer,
) -> bool {
    [&layer.manual_override.add, &layer.manual_override.subtract]
        .into_iter()
        .any(|slot| {
            slot.as_ref()
                .is_some_and(|mask| !local_adjust_raster_vector_has_content(mask))
        })
}

pub(crate) fn compact_local_adjust_manual_override(
    layer: &mut local_adjust_core::LocalAdjustmentLayer,
) {
    if layer
        .manual_override
        .add
        .as_ref()
        .is_some_and(|mask| !local_adjust_raster_vector_has_content(mask))
    {
        layer.manual_override.add = None;
    }
    if layer
        .manual_override
        .subtract
        .as_ref()
        .is_some_and(|mask| !local_adjust_raster_vector_has_content(mask))
    {
        layer.manual_override.subtract = None;
    }
}

pub(crate) fn local_adjust_norm_to_pixel(
    norm: [f32; 2],
    width: usize,
    height: usize,
) -> (f32, f32) {
    (
        norm[0].clamp(0.0, 1.0) * width.saturating_sub(1) as f32,
        norm[1].clamp(0.0, 1.0) * height.saturating_sub(1) as f32,
    )
}

pub(crate) fn paint_local_adjust_alpha_line(
    alpha: &mut [f32],
    width: usize,
    height: usize,
    from_norm: [f32; 2],
    to_norm: [f32; 2],
    radius: f32,
    paint: bool,
) -> bool {
    if width == 0 || height == 0 || alpha.len() < width.saturating_mul(height) {
        return false;
    }
    let from = local_adjust_norm_to_pixel(from_norm, width, height);
    let to = local_adjust_norm_to_pixel(to_norm, width, height);
    let radius = radius.max(1.0);
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let dist = (dx * dx + dy * dy).sqrt();
    let steps = (dist / (radius * 0.5)).ceil().max(1.0) as usize;
    let value = if paint { 1.0 } else { 0.0 };
    let mut changed = false;

    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let cx = from.0 + dx * t;
        let cy = from.1 + dy * t;
        let x0 = ((cx - radius).floor().max(0.0).min(width as f32)) as usize;
        let y0 = ((cy - radius).floor().max(0.0).min(height as f32)) as usize;
        let x1 = ((cx + radius).ceil().max(0.0).min(width as f32)) as usize;
        let y1 = ((cy + radius).ceil().max(0.0).min(height as f32)) as usize;
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let radius_sq = radius * radius;
        for py in y0..y1 {
            for px in x0..x1 {
                let ddx = px as f32 + 0.5 - cx;
                let ddy = py as f32 + 0.5 - cy;
                if ddx * ddx + ddy * ddy <= radius_sq {
                    let idx = py * width + px;
                    if (alpha[idx] - value).abs() > f32::EPSILON {
                        alpha[idx] = value;
                        changed = true;
                    }
                }
            }
        }
    }

    changed
}

fn local_adjust_luma_at(image: &egui::ColorImage, x: usize, y: usize) -> f32 {
    let idx = y.saturating_mul(image.resolution()[0]).saturating_add(x);
    let color = image
        .pixels()
        .get(idx)
        .copied()
        .unwrap_or(egui::Color32::BLACK);
    color.r() as f32 * 0.299 + color.g() as f32 * 0.587 + color.b() as f32 * 0.114
}

fn local_adjust_luma_offset(
    image: &egui::ColorImage,
    x: usize,
    y: usize,
    dx: isize,
    dy: isize,
) -> Option<f32> {
    let nx = x as isize + dx;
    let ny = y as isize + dy;
    if nx < 0
        || ny < 0
        || nx >= image.resolution()[0] as isize
        || ny >= image.resolution()[1] as isize
    {
        return None;
    }
    Some(local_adjust_luma_at(image, nx as usize, ny as usize))
}

fn local_adjust_edge_strength_at(image: &egui::ColorImage, x: usize, y: usize) -> f32 {
    let width = image.resolution()[0];
    let height = image.resolution()[1];
    let xm = x.saturating_sub(1);
    let xp = (x + 1).min(width.saturating_sub(1));
    let ym = y.saturating_sub(1);
    let yp = (y + 1).min(height.saturating_sub(1));
    let left = local_adjust_luma_at(image, xm, y);
    let right = local_adjust_luma_at(image, xp, y);
    let top = local_adjust_luma_at(image, x, ym);
    let bottom = local_adjust_luma_at(image, x, yp);
    ((right - left).powi(2) + (bottom - top).powi(2)).sqrt()
}

fn local_adjust_line_interior_strength_at(image: &egui::ColorImage, x: usize, y: usize) -> f32 {
    if image.resolution()[0] == 0 || image.resolution()[1] == 0 {
        return 0.0;
    }
    let center = local_adjust_luma_at(image, x, y);
    let radius = 3_isize;
    let mut best = 0.0_f32;
    for (dx, dy) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
        let Some(a) = local_adjust_luma_offset(image, x, y, dx * radius, dy * radius) else {
            continue;
        };
        let Some(b) = local_adjust_luma_offset(image, x, y, -dx * radius, -dy * radius) else {
            continue;
        };
        let dark_line = (a - center).min(b - center);
        let bright_line = (center - a).min(center - b);
        best = best.max(dark_line.max(bright_line).max(0.0));
    }
    best
}

fn local_adjust_raw_boundary_pixel_at(
    image: &egui::ColorImage,
    x: usize,
    y: usize,
    edge_threshold: f32,
    ink_threshold: f32,
) -> bool {
    local_adjust_edge_strength_at(image, x, y) >= edge_threshold
        || local_adjust_line_interior_strength_at(image, x, y) >= ink_threshold
}

fn local_adjust_nearest_boundary_distance(
    image: &egui::ColorImage,
    x: usize,
    y: usize,
    dx: isize,
    dy: isize,
    edge_threshold: f32,
    ink_threshold: f32,
    max_distance: usize,
) -> Option<usize> {
    for step in 1..=max_distance {
        let nx = x as isize + dx * step as isize;
        let ny = y as isize + dy * step as isize;
        if nx < 0
            || ny < 0
            || nx >= image.resolution()[0] as isize
            || ny >= image.resolution()[1] as isize
        {
            return None;
        }
        if local_adjust_raw_boundary_pixel_at(
            image,
            nx as usize,
            ny as usize,
            edge_threshold,
            ink_threshold,
        ) {
            return Some(step);
        }
    }
    None
}

fn local_adjust_boundary_gap_bridge_at(
    image: &egui::ColorImage,
    x: usize,
    y: usize,
    edge_threshold: f32,
    ink_threshold: f32,
    max_gap: usize,
) -> bool {
    for ((dx0, dy0), (dx1, dy1)) in [
        ((-1, 0), (1, 0)),
        ((0, -1), (0, 1)),
        ((-1, -1), (1, 1)),
        ((-1, 1), (1, -1)),
    ] {
        let a = local_adjust_nearest_boundary_distance(
            image,
            x,
            y,
            dx0,
            dy0,
            edge_threshold,
            ink_threshold,
            max_gap,
        );
        let b = local_adjust_nearest_boundary_distance(
            image,
            x,
            y,
            dx1,
            dy1,
            edge_threshold,
            ink_threshold,
            max_gap,
        );
        if let (Some(a), Some(b)) = (a, b)
            && a + b <= max_gap + 1
        {
            return true;
        }
    }
    false
}

pub(crate) fn local_adjust_boundary_pixel_at(
    image: &egui::ColorImage,
    x: usize,
    y: usize,
    edge_threshold: f32,
    ink_threshold: f32,
    gap_px: usize,
) -> bool {
    local_adjust_raw_boundary_pixel_at(image, x, y, edge_threshold, ink_threshold)
        || (gap_px > 0
            && local_adjust_boundary_gap_bridge_at(
                image,
                x,
                y,
                edge_threshold,
                ink_threshold,
                gap_px,
            ))
}

pub(crate) fn local_adjust_boundary_strength_at(
    image: &egui::ColorImage,
    x: usize,
    y: usize,
) -> f32 {
    local_adjust_edge_strength_at(image, x, y)
        .max(local_adjust_line_interior_strength_at(image, x, y))
}

pub(crate) fn local_adjust_snap_point_to_edge(
    source: &egui::ColorImage,
    point: [f32; 2],
    radius: f32,
    edge_threshold: f32,
    ink_threshold: f32,
    gap_px: usize,
) -> [f32; 2] {
    let [width, height] = source.resolution();
    if width == 0 || height == 0 {
        return point;
    }
    let radius = radius.max(1.0);
    let min_x = (point[0] - radius).floor().max(0.0) as usize;
    let max_x = (point[0] + radius)
        .ceil()
        .min(width.saturating_sub(1) as f32) as usize;
    let min_y = (point[1] - radius).floor().max(0.0) as usize;
    let max_y = (point[1] + radius)
        .ceil()
        .min(height.saturating_sub(1) as f32) as usize;
    let radius_sq = radius * radius;
    let mut best = None;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - point[0];
            let dy = y as f32 + 0.5 - point[1];
            if dx * dx + dy * dy > radius_sq {
                continue;
            }
            if !local_adjust_boundary_pixel_at(source, x, y, edge_threshold, ink_threshold, gap_px)
            {
                continue;
            }
            let strength = local_adjust_boundary_strength_at(source, x, y);
            let distance = (dx * dx + dy * dy).sqrt();
            let normalized_distance = distance / radius;
            let score = strength / (1.0 + normalized_distance * 3.0);
            if best
                .map(|(_, _, best_score): (usize, usize, f32)| score > best_score)
                .unwrap_or(true)
            {
                best = Some((x, y, score));
            }
        }
    }
    best.map(|(x, y, _)| [x as f32 + 0.5, y as f32 + 0.5])
        .unwrap_or(point)
}

pub(crate) fn local_adjust_polygon_candidate_point(
    norm: [f32; 2],
    image_dims: (usize, usize),
    source: Option<&egui::ColorImage>,
    scale: f32,
    ctrl_held: bool,
    snap_radius: f32,
    edge_threshold: f32,
    ink_threshold: f32,
    gap_px: usize,
) -> ([f32; 2], [f32; 2], bool) {
    let raw = local_adjust_norm_to_pixel(norm, image_dims.0, image_dims.1);
    let raw_point = [raw.0, raw.1];
    let Some(source) = source else {
        return (raw_point, raw_point, false);
    };
    if !ctrl_held || source.resolution() != [image_dims.0, image_dims.1] {
        return (raw_point, raw_point, false);
    }
    let snap_radius_image = snap_radius.max(2.0) / scale.max(0.001);
    let snapped = local_adjust_snap_point_to_edge(
        source,
        raw_point,
        snap_radius_image,
        edge_threshold,
        ink_threshold,
        gap_px,
    );
    (snapped, raw_point, true)
}

fn local_adjust_edge_brush_pixel_allowed(
    image: &egui::ColorImage,
    x: usize,
    y: usize,
    seed: [u8; 3],
    tolerance: i16,
    edge_threshold: f32,
    ink_threshold: f32,
    gap_px: usize,
) -> bool {
    let idx = y.saturating_mul(image.resolution()[0]).saturating_add(x);
    let color = image
        .pixels()
        .get(idx)
        .copied()
        .unwrap_or(egui::Color32::BLACK);
    let rgb = [color.r(), color.g(), color.b()];
    let max_delta = seed
        .iter()
        .zip(rgb)
        .map(|(&a, b)| (a as i16 - b as i16).abs())
        .max()
        .unwrap_or(0);
    max_delta <= tolerance
        && !local_adjust_boundary_pixel_at(image, x, y, edge_threshold, ink_threshold, gap_px)
}

fn include_local_adjust_adjacent_boundary_pixels(
    image: &egui::ColorImage,
    targets: &mut Vec<usize>,
    target_map: &mut [bool],
    bounds: (usize, usize, usize, usize),
    bw: usize,
    center: [f32; 2],
    radius_sq: f32,
    thresholds: (f32, f32, usize),
) {
    if bw == 0 {
        return;
    }
    let (min_x, max_x, min_y, max_y) = bounds;
    let (edge_threshold, ink_threshold, gap_px) = thresholds;
    let initial_len = targets.len();
    let include_radius = LOCAL_ADJUST_EDGE_BRUSH_INCLUDE_BOUNDARY_RADIUS;
    let include_radius_sq = include_radius * include_radius;
    for i in 0..initial_len {
        let src_idx = targets[i];
        let x = src_idx % image.resolution()[0];
        let y = src_idx / image.resolution()[0];
        for dy in -include_radius..=include_radius {
            for dx in -include_radius..=include_radius {
                if dx == 0 && dy == 0 {
                    continue;
                }
                if dx * dx + dy * dy > include_radius_sq {
                    continue;
                }
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx < min_x as isize
                    || ny < min_y as isize
                    || nx > max_x as isize
                    || ny > max_y as isize
                {
                    continue;
                }
                let nx = nx as usize;
                let ny = ny as usize;
                let local_idx = (ny - min_y) * bw + (nx - min_x);
                if target_map.get(local_idx).copied().unwrap_or(false) {
                    continue;
                }
                let brush_dx = nx as f32 + 0.5 - center[0];
                let brush_dy = ny as f32 + 0.5 - center[1];
                if brush_dx * brush_dx + brush_dy * brush_dy > radius_sq {
                    continue;
                }
                if local_adjust_boundary_pixel_at(
                    image,
                    nx,
                    ny,
                    edge_threshold,
                    ink_threshold,
                    gap_px,
                ) {
                    target_map[local_idx] = true;
                    targets.push(ny * image.resolution()[0] + nx);
                }
            }
        }
    }
}

pub(crate) fn paint_local_adjust_edge_brush_stamp(
    alpha: &mut [f32],
    image: &egui::ColorImage,
    center: [f32; 2],
    radius: f32,
    paint: bool,
    seed: [u8; 3],
    tolerance: i16,
    thresholds: (f32, f32, usize),
    include_boundary: bool,
) -> bool {
    let (width, height) = (image.resolution()[0], image.resolution()[1]);
    if width == 0 || height == 0 || alpha.len() < width.saturating_mul(height) {
        return false;
    }
    let (edge_threshold, ink_threshold, gap_px) = thresholds;
    let min_x = (center[0] - radius).floor().max(0.0) as usize;
    let max_x = (center[0] + radius).ceil().min(width as f32 - 1.0) as usize;
    let min_y = (center[1] - radius).floor().max(0.0) as usize;
    let max_y = (center[1] + radius).ceil().min(height as f32 - 1.0) as usize;
    let radius_sq = radius * radius;
    let start_x = center[0].floor().clamp(min_x as f32, max_x as f32) as usize;
    let start_y = center[1].floor().clamp(min_y as f32, max_y as f32) as usize;
    if !local_adjust_edge_brush_pixel_allowed(
        image,
        start_x,
        start_y,
        seed,
        tolerance,
        edge_threshold,
        ink_threshold,
        gap_px,
    ) {
        return false;
    }

    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;
    let mut visited = vec![false; bw.saturating_mul(bh)];
    let mut target_map = vec![false; bw.saturating_mul(bh)];
    let mut queue = vec![(start_x, start_y)];
    visited[(start_y - min_y) * bw + (start_x - min_x)] = true;
    let mut targets = Vec::new();
    while let Some((x, y)) = queue.pop() {
        let dx = x as f32 + 0.5 - center[0];
        let dy = y as f32 + 0.5 - center[1];
        if dx * dx + dy * dy > radius_sq {
            continue;
        }
        if !local_adjust_edge_brush_pixel_allowed(
            image,
            x,
            y,
            seed,
            tolerance,
            edge_threshold,
            ink_threshold,
            gap_px,
        ) {
            continue;
        }
        targets.push(y * width + x);
        target_map[(y - min_y) * bw + (x - min_x)] = true;
        for (nx, ny) in [
            (x.saturating_sub(1), y),
            ((x + 1).min(max_x), y),
            (x, y.saturating_sub(1)),
            (x, (y + 1).min(max_y)),
        ] {
            if nx < min_x || nx > max_x || ny < min_y || ny > max_y {
                continue;
            }
            let local_idx = (ny - min_y) * bw + (nx - min_x);
            if !visited[local_idx] {
                visited[local_idx] = true;
                queue.push((nx, ny));
            }
        }
    }
    if targets.is_empty() {
        return false;
    }
    if include_boundary {
        include_local_adjust_adjacent_boundary_pixels(
            image,
            &mut targets,
            &mut target_map,
            (min_x, max_x, min_y, max_y),
            bw,
            center,
            radius_sq,
            thresholds,
        );
    }

    let value = if paint { 1.0 } else { 0.0 };
    let mut changed = false;
    for idx in targets {
        if let Some(alpha) = alpha.get_mut(idx) {
            // 代入してから差を見ると、EPSILON 未満の差を「変えていない」と報告しながら
            // 書き込みだけが残る。closure が `Untouched` を返す根拠が崩れるので、
            // **書く前に**判定する (通常筆と多角形は元からこの順)。
            if (value - *alpha).abs() <= f32::EPSILON {
                continue;
            }
            *alpha = value;
            changed = true;
        }
    }
    changed
}

pub(crate) fn paint_local_adjust_alpha_edge_brush_line(
    alpha: &mut [f32],
    image: &egui::ColorImage,
    from_norm: [f32; 2],
    to_norm: [f32; 2],
    radius: f32,
    paint: bool,
    seed: Option<[u8; 3]>,
    tolerance: f32,
    thresholds: (f32, f32, usize),
    include_boundary: bool,
) -> bool {
    let Some(seed) = seed else {
        return false;
    };
    let (width, height) = (image.resolution()[0], image.resolution()[1]);
    if width == 0 || height == 0 || alpha.len() < width.saturating_mul(height) {
        return false;
    }
    let from = local_adjust_norm_to_pixel(from_norm, width, height);
    let to = local_adjust_norm_to_pixel(to_norm, width, height);
    let radius = radius.max(1.0);
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let dist = (dx * dx + dy * dy).sqrt();
    let steps = (dist / (radius * 0.5)).ceil().max(1.0) as usize;
    let tolerance = tolerance.clamp(0.0, 255.0).round() as i16;
    let mut changed = false;
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let center = [from.0 + dx * t, from.1 + dy * t];
        changed |= paint_local_adjust_edge_brush_stamp(
            alpha,
            image,
            center,
            radius,
            paint,
            seed,
            tolerance,
            thresholds,
            include_boundary,
        );
    }
    changed
}

fn local_adjust_nearest_mask_distance(
    alpha: &[f32],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    dx: isize,
    dy: isize,
    max_distance: usize,
) -> Option<usize> {
    for step in 1..=max_distance {
        let nx = x as isize + dx * step as isize;
        let ny = y as isize + dy * step as isize;
        if nx < 0 || ny < 0 || nx >= width as isize || ny >= height as isize {
            return None;
        }
        let idx = ny as usize * width + nx as usize;
        if alpha.get(idx).copied().unwrap_or(0.0) > 0.5 {
            return Some(step);
        }
    }
    None
}

fn local_adjust_gap_between_masked_pixels(
    alpha: &[f32],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    max_gap: usize,
) -> bool {
    if width == 0 || height == 0 || max_gap == 0 {
        return false;
    }
    let left = local_adjust_nearest_mask_distance(alpha, width, height, x, y, -1, 0, max_gap);
    let right = local_adjust_nearest_mask_distance(alpha, width, height, x, y, 1, 0, max_gap);
    if let (Some(l), Some(r)) = (left, right)
        && l + r <= max_gap + 1
    {
        return true;
    }
    let up = local_adjust_nearest_mask_distance(alpha, width, height, x, y, 0, -1, max_gap);
    let down = local_adjust_nearest_mask_distance(alpha, width, height, x, y, 0, 1, max_gap);
    if let (Some(u), Some(d)) = (up, down)
        && u + d <= max_gap + 1
    {
        return true;
    }
    false
}

fn paint_local_adjust_gap_fill_stamp(
    alpha: &mut [f32],
    src: &[f32],
    width: usize,
    height: usize,
    center: [f32; 2],
    radius: f32,
    gap: usize,
) -> bool {
    if width == 0 || height == 0 || alpha.len() < width.saturating_mul(height) {
        return false;
    }
    let min_x = (center[0] - radius).floor().max(0.0) as usize;
    let max_x = (center[0] + radius).ceil().min(width as f32 - 1.0) as usize;
    let min_y = (center[1] - radius).floor().max(0.0) as usize;
    let max_y = (center[1] + radius).ceil().min(height as f32 - 1.0) as usize;
    let radius_sq = radius * radius;
    let mut changed = false;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - center[0];
            let dy = y as f32 + 0.5 - center[1];
            if dx * dx + dy * dy > radius_sq {
                continue;
            }
            let idx = y * width + x;
            if src.get(idx).copied().unwrap_or(0.0) > 0.5 {
                continue;
            }
            if local_adjust_gap_between_masked_pixels(src, width, height, x, y, gap)
                && (1.0 - alpha[idx]).abs() > f32::EPSILON
            {
                // 境界筆と同じ理由で、書く前に差を判定する。
                alpha[idx] = 1.0;
                changed = true;
            }
        }
    }
    changed
}

pub(crate) fn paint_local_adjust_alpha_gap_fill_line(
    alpha: &mut [f32],
    width: usize,
    height: usize,
    from_norm: [f32; 2],
    to_norm: [f32; 2],
    radius: f32,
    paint: bool,
    gap: f32,
) -> bool {
    if !paint {
        return paint_local_adjust_alpha_line(
            alpha, width, height, from_norm, to_norm, radius, false,
        );
    }
    if width == 0 || height == 0 || alpha.len() < width.saturating_mul(height) {
        return false;
    }
    let from = local_adjust_norm_to_pixel(from_norm, width, height);
    let to = local_adjust_norm_to_pixel(to_norm, width, height);
    let radius = radius.max(1.0);
    let gap = gap.round().clamp(1.0, 64.0) as usize;
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let dist = (dx * dx + dy * dy).sqrt();
    let steps = (dist / (radius * 0.5)).ceil().max(1.0) as usize;
    let src = alpha.to_vec();
    let mut changed = false;
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let center = [from.0 + dx * t, from.1 + dy * t];
        changed |=
            paint_local_adjust_gap_fill_stamp(alpha, &src, width, height, center, radius, gap);
    }
    changed
}

/// Animation's bounded scratch variant. The released canvas keeps its existing
/// entry point. Include the complete gap-search halo before cropping; stamps
/// still sample the immutable pre-segment plane, just like the original.
pub(crate) fn paint_local_adjust_alpha_gap_fill_line_bounded(
    alpha: &mut [f32],
    width: usize,
    height: usize,
    from_norm: [f32; 2],
    to_norm: [f32; 2],
    radius: f32,
    paint: bool,
    gap: f32,
) -> bool {
    if !paint {
        return paint_local_adjust_alpha_line(
            alpha, width, height, from_norm, to_norm, radius, false,
        );
    }
    if width == 0 || height == 0 || alpha.len() < width.saturating_mul(height) {
        return false;
    }
    let from = local_adjust_norm_to_pixel(from_norm, width, height);
    let to = local_adjust_norm_to_pixel(to_norm, width, height);
    let radius = radius.max(1.);
    let gap = gap.round().clamp(1., 64.) as usize;
    let halo = radius.ceil() + gap as f32 + 2.;
    let x = (from.0.min(to.0) - halo).floor().max(0.) as usize;
    let y = (from.1.min(to.1) - halo).floor().max(0.) as usize;
    let right = (from.0.max(to.0) + halo + 1.).ceil().min(width as f32) as usize;
    let bottom = (from.1.max(to.1) + halo + 1.).ceil().min(height as f32) as usize;
    let w = right - x;
    let h = bottom - y;
    let src: Vec<f32> = (y..bottom)
        .flat_map(|yy| alpha[yy * width + x..yy * width + right].iter().copied())
        .collect();
    let mut work = src.clone();
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let steps = ((dx * dx + dy * dy).sqrt() / (radius * 0.5)).ceil().max(1.) as usize;
    let mut changed = false;
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        changed |= paint_local_adjust_gap_fill_stamp(
            &mut work,
            &src,
            w,
            h,
            [from.0 + dx * t - x as f32, from.1 + dy * t - y as f32],
            radius,
            gap,
        );
    }
    if changed {
        for yy in 0..h {
            alpha[(y + yy) * width + x..(y + yy) * width + right]
                .copy_from_slice(&work[yy * w..(yy + 1) * w]);
        }
    }
    changed
}

pub(crate) fn fill_local_adjust_alpha_polygon(
    alpha: &mut [f32],
    width: usize,
    height: usize,
    points: &[[f32; 2]],
    paint: bool,
) -> bool {
    if width == 0 || height == 0 || alpha.len() < width.saturating_mul(height) || points.len() < 3 {
        return false;
    }
    let value = if paint { 1.0 } else { 0.0 };
    let mut changed = false;
    let min_y = points
        .iter()
        .map(|p| p[1])
        .fold(f32::INFINITY, f32::min)
        .floor()
        .max(0.0) as usize;
    let max_y = points
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .min(height.saturating_sub(1) as f32) as usize;

    for y in min_y..=max_y {
        let scan_y = y as f32 + 0.5;
        let mut xs = Vec::new();
        for i in 0..points.len() {
            let p0 = points[i];
            let p1 = points[(i + 1) % points.len()];
            if (p0[1] <= scan_y && p1[1] > scan_y) || (p1[1] <= scan_y && p0[1] > scan_y) {
                let t = (scan_y - p0[1]) / (p1[1] - p0[1]);
                xs.push(p0[0] + t * (p1[0] - p0[0]));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in xs.chunks_exact(2) {
            let x0 = pair[0].floor().max(0.0) as usize;
            let x1 = pair[1].ceil().min(width as f32) as usize;
            for x in x0..x1 {
                let idx = y * width + x;
                if (alpha[idx] - value).abs() > f32::EPSILON {
                    alpha[idx] = value;
                    changed = true;
                }
            }
        }
    }
    changed
}

pub(crate) fn make_local_adjust_shape(
    tool: LocalAdjustMaskTool,
    start_norm: [f32; 2],
    end_norm: [f32; 2],
    line_width: f32,
    image_dims: (usize, usize),
    paint: bool,
) -> Option<local_adjust_core::MaskShape> {
    let (w, h) = (image_dims.0.max(1), image_dims.1.max(1));
    let start = local_adjust_norm_to_pixel(start_norm, w, h);
    let end = local_adjust_norm_to_pixel(end_norm, w, h);
    let op = if paint {
        local_adjust_core::ShapeOp::Add
    } else {
        local_adjust_core::ShapeOp::Subtract
    };
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    match tool {
        LocalAdjustMaskTool::Line => {
            if dx * dx + dy * dy <= 4.0 {
                return None;
            }
            Some(local_adjust_core::MaskShape::Line {
                op,
                kind: local_adjust_core::LineKind::Diagonal,
                p0: [start.0, start.1],
                p1: [end.0, end.1],
                thickness: line_width.max(1.0),
            })
        }
        LocalAdjustMaskTool::VertLine => {
            let lx = start.0.min(end.0);
            let rx = start.0.max(end.0);
            let thickness = (rx - lx).max(line_width.max(1.0));
            let cx = (lx + rx) * 0.5;
            Some(local_adjust_core::MaskShape::Line {
                op,
                kind: local_adjust_core::LineKind::Vertical,
                p0: [cx, 0.0],
                p1: [cx, h as f32],
                thickness,
            })
        }
        LocalAdjustMaskTool::HorizLine => {
            let ty = start.1.min(end.1);
            let by = start.1.max(end.1);
            let thickness = (by - ty).max(line_width.max(1.0));
            let cy = (ty + by) * 0.5;
            Some(local_adjust_core::MaskShape::Line {
                op,
                kind: local_adjust_core::LineKind::Horizontal,
                p0: [0.0, cy],
                p1: [w as f32, cy],
                thickness,
            })
        }
        LocalAdjustMaskTool::Rect => {
            if dx.abs() <= 1.0 || dy.abs() <= 1.0 {
                return None;
            }
            Some(local_adjust_core::MaskShape::Rect {
                op,
                center: [(start.0 + end.0) * 0.5, (start.1 + end.1) * 0.5],
                half_w: dx.abs() * 0.5,
                half_h: dy.abs() * 0.5,
                rotation_rad: 0.0,
            })
        }
        LocalAdjustMaskTool::Ellipse => {
            if dx.abs() <= 1.0 || dy.abs() <= 1.0 {
                return None;
            }
            Some(local_adjust_core::MaskShape::Ellipse {
                op,
                center: [(start.0 + end.0) * 0.5, (start.1 + end.1) * 0.5],
                rx: dx.abs() * 0.5,
                ry: dy.abs() * 0.5,
                rotation_rad: 0.0,
            })
        }
        _ => None,
    }
}

pub(crate) fn local_adjust_shape_op_to_vector(
    op: local_adjust_core::ShapeOp,
) -> crate::mask_db::ShapeOp {
    match op {
        local_adjust_core::ShapeOp::Add => crate::mask_db::ShapeOp::Add,
        local_adjust_core::ShapeOp::Subtract => crate::mask_db::ShapeOp::Subtract,
    }
}

fn vector_shape_op_to_local_adjust(op: crate::mask_db::ShapeOp) -> local_adjust_core::ShapeOp {
    match op {
        crate::mask_db::ShapeOp::Add => local_adjust_core::ShapeOp::Add,
        crate::mask_db::ShapeOp::Subtract => local_adjust_core::ShapeOp::Subtract,
    }
}

fn local_adjust_line_kind_to_vector(kind: local_adjust_core::LineKind) -> crate::mask_db::LineKind {
    match kind {
        local_adjust_core::LineKind::Vertical => crate::mask_db::LineKind::Vertical,
        local_adjust_core::LineKind::Horizontal => crate::mask_db::LineKind::Horizontal,
        local_adjust_core::LineKind::Diagonal => crate::mask_db::LineKind::Diagonal,
    }
}

fn vector_line_kind_to_local_adjust(kind: crate::mask_db::LineKind) -> local_adjust_core::LineKind {
    match kind {
        crate::mask_db::LineKind::Vertical => local_adjust_core::LineKind::Vertical,
        crate::mask_db::LineKind::Horizontal => local_adjust_core::LineKind::Horizontal,
        crate::mask_db::LineKind::Diagonal => local_adjust_core::LineKind::Diagonal,
    }
}

pub(crate) fn local_adjust_shape_to_vector_shape(
    shape: local_adjust_core::MaskShape,
) -> crate::mask_db::Shape {
    match shape {
        local_adjust_core::MaskShape::Line {
            op,
            kind,
            p0,
            p1,
            thickness,
        } => crate::mask_db::Shape::Line {
            op: local_adjust_shape_op_to_vector(op),
            kind: local_adjust_line_kind_to_vector(kind),
            p0: (p0[0], p0[1]),
            p1: (p1[0], p1[1]),
            thickness,
        },
        local_adjust_core::MaskShape::Rect {
            op,
            center,
            half_w,
            half_h,
            rotation_rad,
        } => crate::mask_db::Shape::Rect {
            op: local_adjust_shape_op_to_vector(op),
            center: (center[0], center[1]),
            half_w,
            half_h,
            rotation_rad,
        },
        local_adjust_core::MaskShape::Ellipse {
            op,
            center,
            rx,
            ry,
            rotation_rad,
        } => crate::mask_db::Shape::Ellipse {
            op: local_adjust_shape_op_to_vector(op),
            center: (center[0], center[1]),
            rx,
            ry,
            rotation_rad,
        },
    }
}

pub(crate) fn vector_shape_to_local_adjust_shape(
    shape: crate::mask_db::Shape,
) -> local_adjust_core::MaskShape {
    match shape {
        crate::mask_db::Shape::Line {
            op,
            kind,
            p0,
            p1,
            thickness,
        } => local_adjust_core::MaskShape::Line {
            op: vector_shape_op_to_local_adjust(op),
            kind: vector_line_kind_to_local_adjust(kind),
            p0: [p0.0, p0.1],
            p1: [p1.0, p1.1],
            thickness,
        },
        crate::mask_db::Shape::Rect {
            op,
            center,
            half_w,
            half_h,
            rotation_rad,
        } => local_adjust_core::MaskShape::Rect {
            op: vector_shape_op_to_local_adjust(op),
            center: [center.0, center.1],
            half_w,
            half_h,
            rotation_rad,
        },
        crate::mask_db::Shape::Ellipse {
            op,
            center,
            rx,
            ry,
            rotation_rad,
        } => local_adjust_core::MaskShape::Ellipse {
            op: vector_shape_op_to_local_adjust(op),
            center: [center.0, center.1],
            rx,
            ry,
            rotation_rad,
        },
    }
}

pub(crate) fn local_adjust_translate_shape(
    shape: local_adjust_core::MaskShape,
    dx: f32,
    dy: f32,
) -> local_adjust_core::MaskShape {
    match shape {
        local_adjust_core::MaskShape::Line {
            op,
            kind,
            p0,
            p1,
            thickness,
        } => local_adjust_core::MaskShape::Line {
            op,
            kind,
            p0: [p0[0] + dx, p0[1] + dy],
            p1: [p1[0] + dx, p1[1] + dy],
            thickness,
        },
        local_adjust_core::MaskShape::Rect {
            op,
            center,
            half_w,
            half_h,
            rotation_rad,
        } => local_adjust_core::MaskShape::Rect {
            op,
            center: [center[0] + dx, center[1] + dy],
            half_w,
            half_h,
            rotation_rad,
        },
        local_adjust_core::MaskShape::Ellipse {
            op,
            center,
            rx,
            ry,
            rotation_rad,
        } => local_adjust_core::MaskShape::Ellipse {
            op,
            center: [center[0] + dx, center[1] + dy],
            rx,
            ry,
            rotation_rad,
        },
    }
}

pub(crate) fn local_adjust_rotate_shape(
    shape: local_adjust_core::MaskShape,
    delta_rad: f32,
    snap_15deg: bool,
) -> local_adjust_core::MaskShape {
    let snap = |angle: f32| {
        if snap_15deg {
            let step = 15.0_f32.to_radians();
            (angle / step).round() * step
        } else {
            angle
        }
    };
    match shape {
        local_adjust_core::MaskShape::Line {
            op,
            kind,
            p0,
            p1,
            thickness,
        } => {
            let center = [(p0[0] + p1[0]) * 0.5, (p0[1] + p1[1]) * 0.5];
            let current = (p1[1] - p0[1]).atan2(p1[0] - p0[0]);
            let next = snap(current + delta_rad);
            let half_len =
                (((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt() * 0.5).max(0.5);
            let (s, c) = next.sin_cos();
            local_adjust_core::MaskShape::Line {
                op,
                kind,
                p0: [center[0] - c * half_len, center[1] - s * half_len],
                p1: [center[0] + c * half_len, center[1] + s * half_len],
                thickness,
            }
        }
        local_adjust_core::MaskShape::Rect {
            op,
            center,
            half_w,
            half_h,
            rotation_rad,
        } => local_adjust_core::MaskShape::Rect {
            op,
            center,
            half_w,
            half_h,
            rotation_rad: snap(rotation_rad + delta_rad),
        },
        local_adjust_core::MaskShape::Ellipse {
            op,
            center,
            rx,
            ry,
            rotation_rad,
        } => local_adjust_core::MaskShape::Ellipse {
            op,
            center,
            rx,
            ry,
            rotation_rad: snap(rotation_rad + delta_rad),
        },
    }
}

pub(crate) fn local_adjust_point_in_vector_body(p: (f32, f32), poly: &[(f32, f32); 4]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > p.1) != (yj > p.1) {
            let x_intersect = (xj - xi) * (p.1 - yi) / (yj - yi + 1e-9) + xi;
            if p.0 < x_intersect {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

pub(crate) fn selected_local_adjust_line_thickness(
    layer: &local_adjust_core::LocalAdjustmentLayer,
    target: LocalAdjustMaskEditTarget,
    selected_shape: Option<usize>,
) -> Option<f32> {
    let selected = selected_shape?;
    let mask = local_adjust_target_raster_vector_mask_ref(layer, target)?;
    match mask.shapes.get(selected)? {
        local_adjust_core::MaskShape::Line { thickness, .. } => Some(*thickness),
        _ => None,
    }
}

pub(crate) fn set_selected_local_adjust_line_thickness(
    layer: &mut local_adjust_core::LocalAdjustmentLayer,
    target: LocalAdjustMaskEditTarget,
    selected_shape: Option<usize>,
    thickness: f32,
    image_dims: (usize, usize),
) -> bool {
    let Some(selected) = selected_shape else {
        return false;
    };
    let Some(LocalAdjustPreparedMask { mask, .. }) =
        local_adjust_prepare_target_raster_vector_mask(layer, target, image_dims, false)
    else {
        return false;
    };
    let Some(local_adjust_core::MaskShape::Line {
        thickness: line_thickness,
        ..
    }) = mask.shapes.get_mut(selected)
    else {
        return false;
    };
    let next = thickness.max(1.0);
    if (*line_thickness - next).abs() <= f32::EPSILON {
        return false;
    }
    *line_thickness = next;
    true
}

pub(crate) fn local_adjust_rotated_corners(
    center: [f32; 2],
    half_w: f32,
    half_h: f32,
    rotation_rad: f32,
) -> [[f32; 2]; 4] {
    let (s, c) = rotation_rad.sin_cos();
    [
        [-half_w, -half_h],
        [half_w, -half_h],
        [half_w, half_h],
        [-half_w, half_h],
    ]
    .map(|p| {
        [
            center[0] + p[0] * c - p[1] * s,
            center[1] + p[0] * s + p[1] * c,
        ]
    })
}

fn local_adjust_inverse_rotate_point(p: [f32; 2], center: [f32; 2], rotation_rad: f32) -> [f32; 2] {
    let (s, c) = (-rotation_rad).sin_cos();
    let dx = p[0] - center[0];
    let dy = p[1] - center[1];
    [center[0] + dx * c - dy * s, center[1] + dx * s + dy * c]
}

pub(crate) fn local_adjust_shape_contains(
    shape: local_adjust_core::MaskShape,
    p: [f32; 2],
) -> bool {
    match shape {
        local_adjust_core::MaskShape::Line {
            p0, p1, thickness, ..
        } => {
            let corners = local_adjust_line_corners(p0, p1, thickness.max(1.0));
            local_adjust_point_in_polygon(p, &corners)
        }
        local_adjust_core::MaskShape::Rect {
            center,
            half_w,
            half_h,
            rotation_rad,
            ..
        } => {
            let local = local_adjust_inverse_rotate_point(p, center, rotation_rad);
            (local[0] - center[0]).abs() <= half_w && (local[1] - center[1]).abs() <= half_h
        }
        local_adjust_core::MaskShape::Ellipse {
            center,
            rx,
            ry,
            rotation_rad,
            ..
        } => {
            let local = local_adjust_inverse_rotate_point(p, center, rotation_rad);
            ((local[0] - center[0]) / rx).powi(2) + ((local[1] - center[1]) / ry).powi(2) <= 1.0
        }
    }
}

fn local_adjust_line_corners(p0: [f32; 2], p1: [f32; 2], thickness: f32) -> [[f32; 2]; 4] {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
    let nx = -dy / len;
    let ny = dx / len;
    let half = thickness * 0.5;
    [
        [p0[0] + nx * half, p0[1] + ny * half],
        [p1[0] + nx * half, p1[1] + ny * half],
        [p1[0] - nx * half, p1[1] - ny * half],
        [p0[0] - nx * half, p0[1] - ny * half],
    ]
}

fn local_adjust_point_in_polygon(p: [f32; 2], points: &[[f32; 2]]) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut prev = points.len() - 1;
    for i in 0..points.len() {
        let pi = points[i];
        let pj = points[prev];
        if (pi[1] > p[1]) != (pj[1] > p[1]) {
            let x = (pj[0] - pi[0]) * (p[1] - pi[1]) / (pj[1] - pi[1]) + pi[0];
            if p[0] < x {
                inside = !inside;
            }
        }
        prev = i;
    }
    inside
}
