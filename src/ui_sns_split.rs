use crate::app::{App, SnsSplitDrag};
use crate::displayed_image_transform::DisplayedImageTransform;
use crate::export_crop::{CropHandle, CropRect};
use crate::gpu_lanczos::FullscreenPaintPayload;
use crate::keymap::KeyAction;
use crate::sns_split::{
    MAX_COUNT, MAX_SEAM_PERMILLE, MIN_COUNT, SnsFrameRatio, SnsSplitLayout, SnsTarget,
};
use crate::ui_erase::EditActionBodyOutcome;

const PANEL_W: f32 = 264.0;
const PANEL_MARGIN: f32 = 14.0;
const PANEL_TOP: f32 = 72.0;
const PREVIEW_H: f32 = 96.0;
const MIN_PREVIEW_SEAM: f32 = 1.0;
const DEFAULT_CUSTOM_SEAM_PERMILLE: u16 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SnsSplitSeamChoice {
    None,
    Preset17,
    Custom,
}

impl SnsSplitSeamChoice {
    fn from_permille(seam_permille: u16) -> Self {
        match seam_permille {
            0 => Self::None,
            17 => Self::Preset17,
            _ => Self::Custom,
        }
    }
}

pub(crate) const SNS_SPLIT_ROTATION_DISABLED_REASON: &str =
    "回転しているページでは使えません。回転をリセットしてから実行してください";
pub(crate) const SNS_SPLIT_EXPORT_BUTTON_GUIDANCE: &str =
    "SNS 分割の書き出しはパネルの「分割して書き出す」から実行してください";
const SNS_SPLIT_TOO_SMALL_REASON: &str =
    "画像が小さすぎるため、選択した枚数を配置できません。書き出しには進めません。";
const SNS_SPLIT_INSTAGRAM_RATIO_REASON: &str = "Instagram はこの比率を切り取ります。枚数を減らすか、枠の比率を 3:4 〜 1.91:1 に収めるか、投稿先を X にしてください";

/// `label_width_at_max` is the measured width at 22pt. Reserve room for
/// the frame stroke and the 1pt shadow on both sides of the centered label.
fn sns_split_number_font_size(frame_width: f32, label_width_at_max: f32) -> Option<f32> {
    if !frame_width.is_finite()
        || !label_width_at_max.is_finite()
        || label_width_at_max <= 0.0
        || frame_width < 8.0 + label_width_at_max * 9.0 / 22.0
    {
        return None;
    }
    Some((22.0 * (frame_width - 8.0) / label_width_at_max).clamp(9.0, 22.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnsSplitEntryError {
    Rotated,
    ImageLoading,
    RawDevelopmentPending,
    NavigationPending,
    OtherEditToolActive,
}

impl SnsSplitEntryError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Rotated => SNS_SPLIT_ROTATION_DISABLED_REASON,
            Self::RawDevelopmentPending => "RAW の現像が終わると編集できます",
            Self::ImageLoading => "[SNS 分割] 画像読み込み待ち",
            Self::OtherEditToolActive => "編集中のツールを終了してから実行してください",
            Self::NavigationPending => {
                crate::app::page_edit_admission::PAGE_EDIT_NAVIGATION_PENDING_NOTICE
            }
        }
    }
}

pub(crate) fn sns_split_rotation_disabled_reason(
    rotation: crate::rotation_db::Rotation,
    free_rotation_rad: f32,
) -> Option<&'static str> {
    (!rotation.is_none() || free_rotation_rad != 0.0).then_some(SNS_SPLIT_ROTATION_DISABLED_REASON)
}

pub(crate) fn sns_split_disabled_reason(
    edit_tool_disabled_reason: Option<&'static str>,
    rotation: crate::rotation_db::Rotation,
    free_rotation_rad: f32,
) -> Option<&'static str> {
    edit_tool_disabled_reason
        .or_else(|| sns_split_rotation_disabled_reason(rotation, free_rotation_rad))
}

fn sns_split_instagram_ratio_is_out_of_range(
    layout: SnsSplitLayout,
    image_size: [usize; 2],
) -> bool {
    if layout.target != SnsTarget::Instagram {
        return false;
    }
    layout.frames().iter().any(|frame| {
        let (_, _, width, height) = frame.pixel_bounds(image_size[0], image_size[1]);
        let width = width as u128;
        let height = height as u128;
        width * 4 < height * 3 || width * 100 > height * 191
    })
}

fn sns_split_export_disabled_reason(
    layout: SnsSplitLayout,
    image_size: [usize; 2],
) -> Option<&'static str> {
    if !layout.fits(image_size) {
        Some(SNS_SPLIT_TOO_SMALL_REASON)
    } else if sns_split_instagram_ratio_is_out_of_range(layout, image_size) {
        Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON)
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SnsSplitPanelSummary {
    dimensions: String,
    warning: Option<&'static str>,
}

impl SnsSplitPanelSummary {
    fn from_layout(layout: SnsSplitLayout, image_size: [usize; 2]) -> Self {
        let frames = layout.frames();
        let frame = frames[0];
        let (_, _, width, height) = frame.pixel_bounds(image_size[0], image_size[1]);
        let aspect = width as f64 / height.max(1) as f64;
        Self {
            dimensions: format!("1 枚 {width} x {height} ({aspect:.2})"),
            warning: sns_split_export_disabled_reason(layout, image_size),
        }
    }
}

fn sns_split_target_description(target: SnsTarget) -> String {
    let (seam_numerator, seam_denominator) = target.seam_ratio_parts();
    if seam_numerator == 0 {
        "継ぎ目の既定は「なし」".to_string()
    } else {
        let seam_percent = seam_numerator as f64 * 100.0 / seam_denominator as f64;
        format!("継ぎ目の既定は枠幅の{seam_percent:.1}%")
    }
}

fn sns_frame_ratio_from_key(key: Option<&str>) -> SnsFrameRatio {
    SnsFrameRatio::from_stable_key(key.unwrap_or_default())
}

fn stable_axis_origin(center: f32, occupied: usize, available: usize) -> usize {
    let occupied = occupied.clamp(1, available.max(1));
    let max_origin = available.max(1) - occupied;
    let desired = center.floor() as f64 - (occupied / 2) as f64;
    desired.round().clamp(0.0, max_origin as f64) as usize
}

fn stable_axis_room(center: f32, available: usize) -> usize {
    let available = available.max(1);
    let center_cell = (center.floor() as i64).clamp(0, available.saturating_sub(1) as i64) as usize;
    let reaches_left = center_cell.saturating_mul(2).saturating_add(1);
    let reaches_right = available.saturating_sub(center_cell).saturating_mul(2);
    reaches_left.min(reaches_right).clamp(1, available)
}

fn stable_centered_rect(
    group: CropRect,
    width: f32,
    height: f32,
    image_size: [usize; 2],
) -> CropRect {
    let base = group.sanitized(image_size[0], image_size[1]);
    let image_width = image_size[0].max(1);
    let image_height = image_size[1].max(1);
    let width = width.round().clamp(1.0, image_width as f32) as usize;
    let height = height.round().clamp(1.0, image_height as f32) as usize;
    let min_x = stable_axis_origin((base.min_x + base.max_x) * 0.5, width, image_width);
    let min_y = stable_axis_origin((base.min_y + base.max_y) * 0.5, height, image_height);
    CropRect {
        min_x: min_x as f32,
        min_y: min_y as f32,
        max_x: min_x.saturating_add(width) as f32,
        max_y: min_y.saturating_add(height) as f32,
    }
}

fn group_with_aspect_preserving_width(
    group: CropRect,
    group_aspect: f32,
    image_size: [usize; 2],
) -> CropRect {
    let base = group.sanitized(image_size[0], image_size[1]);
    let center_x = (base.min_x + base.max_x) * 0.5;
    let center_y = (base.min_y + base.max_y) * 0.5;
    let horizontal_room = stable_axis_room(center_x, image_size[0]) as f32;
    let vertical_room = stable_axis_room(center_y, image_size[1]) as f32;
    let aspect = group_aspect.max(0.01);
    let width = base
        .width()
        .min(horizontal_room)
        .min(vertical_room * aspect)
        .max(1.0);
    let height = (width / aspect).max(1.0);

    stable_centered_rect(base, width, height, image_size)
}

fn group_with_aspect_preserving_fit_fraction(
    group: CropRect,
    previous_group_aspect: f32,
    next_group_aspect: f32,
    image_size: [usize; 2],
) -> CropRect {
    let base = group.sanitized(image_size[0], image_size[1]);
    let center_x = (base.min_x + base.max_x) * 0.5;
    let center_y = (base.min_y + base.max_y) * 0.5;
    // stable_centered_rect と同じ離散中心セルから収容可能幅を求める。生の
    // 半ピクセル中心や単純な 2 * min(room) は、奇数幅を経由した往復で
    // 1px を失い、奇数サイズの画像では逆に最大幅を過小評価する。
    let horizontal_room = stable_axis_room(center_x, image_size[0]) as f32;
    let vertical_room = stable_axis_room(center_y, image_size[1]) as f32;
    let previous_aspect = previous_group_aspect.max(0.01);
    let next_aspect = next_group_aspect.max(0.01);
    // CropRect と枠境界は整数ピクセルへスナップされる。占有率の分母も実際に
    // 表現できる最大整数幅へ揃え、理論値の端数を毎フレーム引き直さない。
    let previous_max_width = horizontal_room
        .min(vertical_room * previous_aspect)
        .round()
        .max(1.0);
    let fit_fraction = (base.width() / previous_max_width).clamp(0.0, 1.0);
    let next_max_width = horizontal_room
        .min(vertical_room * next_aspect)
        .round()
        .max(1.0);
    let width = (next_max_width * fit_fraction).max(1.0);
    let height = (width / next_aspect).max(1.0);

    stable_centered_rect(base, width, height, image_size)
}

#[derive(Clone, Copy)]
enum SnsSplitVerticalAnchor {
    Center,
    Min,
    Max,
}

/// 理論上の group aspect を整数化したあと、いちばん細い実枠がプリセット比率へ最も
/// 近くなる整数高さへ揃える。割り切れない横幅でも 3:4 プリセット自身が
/// Instagram の 0.75 下限を丸め誤差だけで外れないよう、判定と同じ実枠を正にする。
fn snap_fixed_frame_height(
    layout: SnsSplitLayout,
    frame_ratio: SnsFrameRatio,
    image_size: [usize; 2],
    anchor: SnsSplitVerticalAnchor,
) -> SnsSplitLayout {
    let Some((ratio_width, ratio_height)) = frame_ratio.frame_ratio_parts() else {
        return layout;
    };
    let narrowest_frame_width = layout
        .frames()
        .iter()
        .map(|frame| frame.pixel_bounds(image_size[0], image_size[1]).2)
        .min()
        .unwrap_or(1);
    // 固定プリセットはすべて 3:4 以上だが、最近傍への整数丸めだけで実枠が
    // 0.75 未満になる場合がある (3k+2 px の 3:4 や極小の 4:5)。幅は保ち、
    // Instagram 下限を満たす最大整数高さへ内側から制限する。
    let height_numerator = narrowest_frame_width as u128 * ratio_height;
    let nearest_height = (height_numerator + ratio_width / 2) / ratio_width;
    let instagram_safe_height = narrowest_frame_width as u128 * 4 / 3;
    let desired_height = nearest_height
        .min(instagram_safe_height)
        .max(1)
        .min(usize::MAX as u128) as usize;
    let image_height = image_size[1].max(1) as f32;
    let group = layout.group.sanitized(image_size[0], image_size[1]);
    let (min_y, max_y) = match anchor {
        SnsSplitVerticalAnchor::Center => {
            let center = (group.min_y + group.max_y) * 0.5;
            // オフセンター配置では画像全高ではなく、この中心セルを保ったまま
            // 収められる高さが上限。丸めで 1px 超えた高さを後段の clamp に
            // 任せると中心セルがずれ、トポロジー往復のたびに寸法もずれる。
            let vertical_room = stable_axis_room(center, image_size[1]);
            let height = desired_height.min(vertical_room);
            let min_y = stable_axis_origin(center, height, image_size[1].max(1));
            (min_y as f32, min_y.saturating_add(height) as f32)
        }
        SnsSplitVerticalAnchor::Min => {
            let height = (desired_height as f32).min(image_height - group.min_y);
            (group.min_y, group.min_y + height)
        }
        SnsSplitVerticalAnchor::Max => {
            let height = (desired_height as f32).min(group.max_y);
            (group.max_y - height, group.max_y)
        }
    };

    SnsSplitLayout {
        group: CropRect {
            min_y,
            max_y,
            ..group
        },
        ..layout
    }
    .clamped(image_size)
}

fn transition_sns_frame_ratio(
    previous_layout: SnsSplitLayout,
    next_layout: SnsSplitLayout,
    previous_frame_ratio: SnsFrameRatio,
    next_frame_ratio: SnsFrameRatio,
    image_size: [usize; 2],
) -> SnsSplitLayout {
    let Some(next_group_aspect) =
        next_frame_ratio.group_aspect(next_layout.count, next_layout.seam_permille)
    else {
        return next_layout.clamped(image_size);
    };
    let previous_group_aspect =
        previous_frame_ratio.group_aspect(previous_layout.count, previous_layout.seam_permille);
    let group = if let Some(previous_group_aspect) = previous_group_aspect {
        group_with_aspect_preserving_fit_fraction(
            previous_layout.group,
            previous_group_aspect,
            next_group_aspect,
            image_size,
        )
    } else {
        group_with_aspect_preserving_width(previous_layout.group, next_group_aspect, image_size)
    };
    let layout = SnsSplitLayout {
        group,
        ..next_layout
    }
    .clamped(image_size);
    snap_fixed_frame_height(
        layout,
        next_frame_ratio,
        image_size,
        SnsSplitVerticalAnchor::Center,
    )
}

fn fit_sns_split_to_full_image(
    layout: SnsSplitLayout,
    frame_ratio: SnsFrameRatio,
    image_size: [usize; 2],
) -> SnsSplitLayout {
    let full = CropRect::full(image_size[0], image_size[1]);
    let group =
        if let Some(group_aspect) = frame_ratio.group_aspect(layout.count, layout.seam_permille) {
            full.fit_to_aspect_around_center(group_aspect, image_size[0], image_size[1])
        } else {
            full
        };
    let layout = SnsSplitLayout { group, ..layout }.clamped(image_size);
    snap_fixed_frame_height(
        layout,
        frame_ratio,
        image_size,
        SnsSplitVerticalAnchor::Center,
    )
}

fn drag_sns_split_layout(
    base: SnsSplitLayout,
    handle: CropHandle,
    delta_x: f32,
    delta_y: f32,
    image_size: [usize; 2],
    frame_ratio: SnsFrameRatio,
) -> SnsSplitLayout {
    let group = base.group.dragged(
        handle,
        delta_x,
        delta_y,
        image_size[0],
        image_size[1],
        frame_ratio.group_aspect(base.count, base.seam_permille),
    );
    let layout = SnsSplitLayout { group, ..base }.clamped(image_size);
    let anchor = match handle {
        CropHandle::North | CropHandle::NorthWest | CropHandle::NorthEast => {
            SnsSplitVerticalAnchor::Max
        }
        CropHandle::South | CropHandle::SouthWest | CropHandle::SouthEast => {
            SnsSplitVerticalAnchor::Min
        }
        CropHandle::West | CropHandle::East | CropHandle::Body => SnsSplitVerticalAnchor::Center,
    };
    snap_fixed_frame_height(layout, frame_ratio, image_size, anchor)
}

fn sns_split_preview_rects(
    bounds: egui::Rect,
    frames: &[CropRect],
    seam_ratio: f32,
) -> Vec<egui::Rect> {
    let Some(frame) = frames.first().copied() else {
        return Vec::new();
    };
    let count = frames.len() as f32;
    let frame_aspect = {
        let aspect = frame.width() / frame.height();
        if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        }
    };
    let seam_ratio = if seam_ratio.is_finite() {
        seam_ratio.max(0.0)
    } else {
        0.0
    };
    let divisor = count + (count - 1.0) * seam_ratio;
    let bounds_width = bounds.width().max(0.0);
    let minimum_seam = if seam_ratio > 0.0 {
        MIN_PREVIEW_SEAM
    } else {
        0.0
    };
    let ratio_limited_width = bounds_width / divisor;
    let minimum_seam_limited_width = (bounds_width - (count - 1.0) * minimum_seam).max(0.0) / count;
    let frame_width = ratio_limited_width
        .min(minimum_seam_limited_width)
        .min(bounds.height().max(0.0) * frame_aspect);
    let frame_height = frame_width / frame_aspect;
    let seam_width = if seam_ratio > 0.0 {
        (frame_width * seam_ratio).max(MIN_PREVIEW_SEAM)
    } else {
        0.0
    };
    let step = frame_width + seam_width;
    let total_width = frame_width + step * (count - 1.0);
    let origin = egui::pos2(
        bounds.center().x - total_width * 0.5,
        bounds.center().y - frame_height * 0.5,
    );

    (0..frames.len())
        .map(|index| {
            egui::Rect::from_min_size(
                origin + egui::vec2(step * index as f32, 0.0),
                egui::vec2(frame_width, frame_height),
            )
        })
        .collect()
}

fn sns_split_frame_uvs(frames: &[CropRect], image_size: [usize; 2]) -> Vec<egui::Rect> {
    let width = image_size[0].max(1) as f32;
    let height = image_size[1].max(1) as f32;
    let normalized = |value: f32, extent: f32| {
        if value.is_finite() {
            (value / extent).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };

    frames
        .iter()
        .map(|frame| {
            egui::Rect::from_min_max(
                egui::pos2(
                    normalized(frame.min_x, width),
                    normalized(frame.min_y, height),
                ),
                egui::pos2(
                    normalized(frame.max_x, width),
                    normalized(frame.max_y, height),
                ),
            )
        })
        .collect()
}

fn draw_sns_split_preview(
    ui: &mut egui::Ui,
    layout: SnsSplitLayout,
    image_size: [usize; 2],
    texture: Option<&FullscreenPaintPayload>,
) {
    let frames = layout.frames();
    let (bounds, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.0), PREVIEW_H),
        egui::Sense::hover(),
    );
    let paint_rects = sns_split_preview_rects(bounds, &frames, layout.seam_ratio());
    let uv_rects = sns_split_frame_uvs(&frames, image_size);
    let painter = ui.painter_at(bounds);
    painter.rect_filled(
        bounds,
        4.0,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 150),
    );

    for (paint_rect, uv_rect) in paint_rects.into_iter().zip(uv_rects) {
        if let Some(texture) = texture {
            paint_sns_split_preview_frame(&painter, texture, paint_rect, uv_rect);
        } else {
            painter.rect_filled(
                paint_rect,
                1.0,
                egui::Color32::from_rgba_unmultiplied(100, 110, 120, 90),
            );
            painter.rect_stroke(
                paint_rect,
                1.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(135)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

fn paint_sns_split_preview_frame(
    painter: &egui::Painter,
    material: &FullscreenPaintPayload,
    paint_rect: egui::Rect,
    source_uv_rect: egui::Rect,
) {
    // Each preview frame is a window into the same full source. Reconstruct
    // that frame before mapping the material's coverage; fitting the cropped
    // sampler to this rectangle would move/stretch the available pixels.
    let full_size = paint_rect.size() / source_uv_rect.size();
    let full_rect = egui::Rect::from_min_size(
        paint_rect.min - source_uv_rect.min.to_vec2() * full_size,
        full_size,
    );
    material.paint_source_region(
        painter,
        full_rect,
        crate::rotation_db::Rotation::None,
        0.0,
        None,
        source_uv_rect,
        egui::Color32::WHITE,
    );
    material.retain_native_output_for_paint(painter);
}

fn sns_split_panel_outer_height(full_rect: egui::Rect, panel_pos: egui::Pos2) -> f32 {
    // 隠蔽加工・消しゴムと同じく、ウィンドウ下端まで伸ばす。上限を置くと、本文が
    // それより高い環境で「分割して書き出す」がスクロールの外に出る (実機報告
    // 2026-09-01: 430px 上限でボタンが見えなかった)。下限は、極端に低いウィンドウでも
    // ヘッダーと本文の先頭が読める高さ。
    (full_rect.bottom() - panel_pos.y - PANEL_MARGIN).max(240.0)
}

fn clamp_pos_to_rect(pos: egui::Pos2, rect: egui::Rect) -> egui::Pos2 {
    egui::pos2(
        pos.x.clamp(rect.left(), rect.right()),
        pos.y.clamp(rect.top(), rect.bottom()),
    )
}

fn screen_to_image(
    transform: &DisplayedImageTransform,
    image_size: [usize; 2],
    pos: egui::Pos2,
) -> [f32; 2] {
    let point = transform.screen_to_source_normalized(pos);
    [
        (point.x * image_size[0].max(1) as f32).clamp(0.0, image_size[0].max(1) as f32),
        (point.y * image_size[1].max(1) as f32).clamp(0.0, image_size[1].max(1) as f32),
    ]
}

fn image_to_screen(
    transform: &DisplayedImageTransform,
    image_size: [usize; 2],
    point: [f32; 2],
) -> egui::Pos2 {
    transform.source_normalized_to_screen(egui::pos2(
        point[0] / image_size[0].max(1) as f32,
        point[1] / image_size[1].max(1) as f32,
    ))
}

fn rect_corners(
    transform: &DisplayedImageTransform,
    image_size: [usize; 2],
    rect: CropRect,
) -> [egui::Pos2; 4] {
    [
        image_to_screen(transform, image_size, [rect.min_x, rect.min_y]),
        image_to_screen(transform, image_size, [rect.max_x, rect.min_y]),
        image_to_screen(transform, image_size, [rect.max_x, rect.max_y]),
        image_to_screen(transform, image_size, [rect.min_x, rect.max_y]),
    ]
}

fn handle_points(
    transform: &DisplayedImageTransform,
    image_size: [usize; 2],
    rect: CropRect,
) -> [(CropHandle, egui::Pos2); 8] {
    let center_x = (rect.min_x + rect.max_x) * 0.5;
    let center_y = (rect.min_y + rect.max_y) * 0.5;
    [
        (
            CropHandle::NorthWest,
            image_to_screen(transform, image_size, [rect.min_x, rect.min_y]),
        ),
        (
            CropHandle::North,
            image_to_screen(transform, image_size, [center_x, rect.min_y]),
        ),
        (
            CropHandle::NorthEast,
            image_to_screen(transform, image_size, [rect.max_x, rect.min_y]),
        ),
        (
            CropHandle::East,
            image_to_screen(transform, image_size, [rect.max_x, center_y]),
        ),
        (
            CropHandle::SouthEast,
            image_to_screen(transform, image_size, [rect.max_x, rect.max_y]),
        ),
        (
            CropHandle::South,
            image_to_screen(transform, image_size, [center_x, rect.max_y]),
        ),
        (
            CropHandle::SouthWest,
            image_to_screen(transform, image_size, [rect.min_x, rect.max_y]),
        ),
        (
            CropHandle::West,
            image_to_screen(transform, image_size, [rect.min_x, center_y]),
        ),
    ]
}

fn handle_cursor(handle: CropHandle) -> egui::CursorIcon {
    match handle {
        CropHandle::North | CropHandle::South => egui::CursorIcon::ResizeVertical,
        CropHandle::East | CropHandle::West => egui::CursorIcon::ResizeHorizontal,
        CropHandle::NorthWest | CropHandle::SouthEast => egui::CursorIcon::ResizeNwSe,
        CropHandle::NorthEast | CropHandle::SouthWest => egui::CursorIcon::ResizeNeSw,
        CropHandle::Body => egui::CursorIcon::Grab,
    }
}

fn paint_polygon(painter: &egui::Painter, points: Vec<egui::Pos2>, color: egui::Color32) {
    painter.add(egui::Shape::convex_polygon(
        points,
        color,
        egui::Stroke::NONE,
    ));
}

fn paint_outside_extent(
    painter: &egui::Painter,
    transform: &DisplayedImageTransform,
    image_size: [usize; 2],
    extent: CropRect,
    color: egui::Color32,
) {
    let full = rect_corners(
        transform,
        image_size,
        CropRect::full(image_size[0], image_size[1]),
    );
    let extent = rect_corners(transform, image_size, extent);
    for points in [
        vec![full[0], full[1], extent[1], extent[0]],
        vec![full[1], full[2], extent[2], extent[1]],
        vec![full[2], full[3], extent[3], extent[2]],
        vec![full[3], full[0], extent[0], extent[3]],
    ] {
        paint_polygon(painter, points, color);
    }
}

fn paint_seams(
    painter: &egui::Painter,
    transform: &DisplayedImageTransform,
    image_size: [usize; 2],
    frames: &[CropRect],
    color: egui::Color32,
) {
    for pair in frames.windows(2) {
        if pair[1].min_x <= pair[0].max_x {
            continue;
        }
        let seam = CropRect {
            min_x: pair[0].max_x,
            min_y: pair[0].min_y,
            max_x: pair[1].min_x,
            max_y: pair[0].max_y,
        };
        paint_polygon(
            painter,
            rect_corners(transform, image_size, seam).to_vec(),
            color,
        );
    }
}

impl App {
    pub(crate) fn finish_sns_split_drag(&mut self, end: crate::ui_crop::OverlayDragEnd) -> bool {
        let Some(drag) = self.sns_split_drag.as_ref() else {
            return false;
        };
        if !self.page_edit_owner_is_current(&drag.owner) {
            return false;
        }
        let drag = self.sns_split_drag.take().unwrap();
        if end.finish() == crate::ui_crop::OverlayDragFinish::Cancel
            && drag.owner.items_generation == self.items_generation
        {
            self.sns_split = Some(drag.base);
        }
        true
    }

    pub(crate) fn service_sns_split_drag(
        &mut self,
        ctx: &egui::Context,
        front: &crate::ui_fullscreen::FsFrontPointerFrameInput,
    ) {
        // The structural owner cancels all owning contexts before its worker can proceed.
        if self.book_structural_op.is_some() {
            return;
        }
        if let Some(drag) = self.sns_split_drag.as_ref() {
            let end = if self
                .fullscreen_idx
                .is_none_or(|idx| !drag.owner.slots.contains(&idx))
                || drag.owner.items_generation != self.items_generation
            {
                Some(crate::ui_crop::OverlayDragEnd::OwnerChanged)
            } else {
                crate::ui_crop::overlay_drag_end(ctx, front, drag.press_frame)
            };
            if let Some(end) = end {
                self.finish_sns_split_drag(end);
            }
        }
    }

    pub(crate) fn sns_split_panel_rect(&self, full_rect: egui::Rect) -> egui::Rect {
        let pos = egui::pos2(full_rect.left() + PANEL_MARGIN, full_rect.top() + PANEL_TOP);
        let height = sns_split_panel_outer_height(full_rect, pos);
        egui::Rect::from_min_size(pos, egui::vec2(PANEL_W, height))
    }

    pub(crate) fn sns_split_rotation_error(&mut self, fs_idx: usize) -> Option<SnsSplitEntryError> {
        let rotation = self.get_rotation(fs_idx);
        sns_split_rotation_disabled_reason(rotation, self.fs_free_rotation)
            .map(|_| SnsSplitEntryError::Rotated)
    }

    pub(crate) fn enter_sns_split_mode(&mut self, fs_idx: usize) -> Result<(), SnsSplitEntryError> {
        if !self.page_edit_tool_entry_allowed(crate::app::PageEditTool::SnsSplit) {
            return Err(SnsSplitEntryError::OtherEditToolActive);
        }
        if !self.page_edit_mode_navigation_entry_allowed() {
            return Err(SnsSplitEntryError::NavigationPending);
        }
        let (raw_target_idx, _) = self.plan_page_edit_pivot(fs_idx);
        if !self.raw_edit_target_entry_allowed(raw_target_idx) {
            return Err(SnsSplitEntryError::RawDevelopmentPending);
        }
        if self.sns_split.is_some() {
            if let Some(error) = self.sns_split_rotation_error(fs_idx) {
                return Err(error);
            }
            return Ok(());
        }
        let (target_idx, pivot) = self.plan_page_edit_pivot(fs_idx);
        self.cancel_prepared_edit_for_entry(target_idx);
        if let Some(error) = self.sns_split_rotation_error(target_idx) {
            return Err(error);
        }
        let Some(source_size) = self.fs_page_coordinate_source_size(target_idx) else {
            return Err(SnsSplitEntryError::ImageLoading);
        };
        self.cancel_original_material_entry_intents(None);
        let image_size = [
            source_size.x.round().max(1.0) as usize,
            source_size.y.round().max(1.0) as usize,
        ];
        let target = SnsTarget::from_stable_key(
            self.settings
                .sns_split_target
                .as_deref()
                .unwrap_or(SnsTarget::X.stable_key()),
        );
        let count = self.settings.sns_split_count.clamp(MIN_COUNT, MAX_COUNT);
        let frame_ratio = sns_frame_ratio_from_key(self.settings.sns_split_frame_ratio.as_deref());
        let layout = SnsSplitLayout::centered_max(target, count, image_size)
            .with_seam_permille(self.settings.sns_split_seam_permille, image_size);
        let layout = fit_sns_split_to_full_image(layout, frame_ratio, image_size);

        if let Some(pivot) = pivot {
            self.sns_split_spread_ctx = Some(pivot);
            self.enter_page_edit_single_view(target_idx);
        }
        self.finish_sns_split_drag(crate::ui_crop::OverlayDragEnd::ModeExit);
        self.stop_projected_slideshow_playback();
        self.sns_split = Some(layout);
        Ok(())
    }

    pub(crate) fn reset_sns_split_mode(&mut self) {
        self.leave_sns_split_mode(crate::ui_crop::OverlayDragEnd::ModeExit);
    }

    pub(crate) fn complete_sns_split_mode(&mut self) {
        self.leave_sns_split_mode(crate::ui_crop::OverlayDragEnd::Execute);
    }

    fn leave_sns_split_mode(&mut self, end: crate::ui_crop::OverlayDragEnd) {
        self.finish_sns_split_drag(end);
        self.cancel_original_material_entry_intents(None);
        self.sns_split = None;
        let pivot = self.sns_split_spread_ctx.take();
        self.leave_page_edit_single_view(pivot);
    }

    /// Execute a resolved Press action. Input ownership and key consumption stay in the handler.
    pub(crate) fn apply_sns_split_key_action(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        action: KeyAction,
    ) -> EditActionBodyOutcome {
        match action {
            KeyAction::SnsSplitExecute => {
                self.execute_sns_split_export(ctx, fs_idx);
            }
            KeyAction::FsExport => {
                // Ctrl+E は通常のエクスポート操作のままにし、open_export_dialog の
                // 編集モード guard からパネルボタンを案内する。利用者が専用操作へ
                // 同じキーを割り当てた場合は、上の SnsSplitExecute を優先する。
                self.open_export_dialog_for_current(ctx, fs_idx);
            }
            _ => return EditActionBodyOutcome::NotForScreen,
        }
        EditActionBodyOutcome::Continue
    }

    pub(crate) fn handle_sns_split_keys(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) -> crate::ui_fullscreen::FsKeyAction {
        if self.book_structural_op.is_some() {
            return Default::default();
        }
        let action = crate::ui_fullscreen::FsKeyAction {
            #[cfg(windows)]
            detached_close_owner: None,
            script_slot: None,
            page_transition: Default::default(),
            close: false,
            close_to_page_list: false,
            page_nav: crate::ui_fullscreen::FsPageNavRequest::default(),
            ctrl_nav: None,
            book_nav: None,
            mouse_nav: None,
            jump_to: None,
            music_ctrl_wheel_gate_reached: false,
        };
        if let Some(error) = self.sns_split_rotation_error(fs_idx) {
            self.reset_sns_split_mode();
            self.show_feedback_error(error.message().to_string());
            return action;
        }
        if !self.ime_input_active(ctx) && self.consume_context_shortcuts_help_key(ctx) {
            self.show_context_shortcuts_help = true;
            return action;
        }
        if self
            .keyboard_owner_for_pass(ctx)
            .fullscreen_raw_key_permit()
            .is_some_and(|permit| {
                crate::keyboard_input::consume_fullscreen_raw_key(
                    ctx,
                    permit,
                    egui::Modifiers::NONE,
                    egui::Key::Escape,
                )
            })
        {
            if !self.finish_sns_split_drag(crate::ui_crop::OverlayDragEnd::Escape) {
                self.reset_sns_split_mode();
            }
            return action;
        }
        self.service_sns_split_drag(ctx, &Default::default());
        if self.keymap.consume_action(ctx, KeyAction::SnsSplitExecute) {
            self.apply_sns_split_key_action(ctx, fs_idx, KeyAction::SnsSplitExecute);
        } else if self.keymap.consume_action(ctx, KeyAction::FsExport) {
            self.apply_sns_split_key_action(ctx, fs_idx, KeyAction::FsExport);
        }
        action
    }

    fn execute_sns_split_export(&mut self, ctx: &egui::Context, fs_idx: usize) -> bool {
        if self.book_structural_op.is_some() {
            return false;
        }
        self.finish_sns_split_drag(crate::ui_crop::OverlayDragEnd::Execute);
        let Some(layout) = self.sns_split else {
            return false;
        };
        if let Some(error) = self.sns_split_rotation_error(fs_idx) {
            self.reset_sns_split_mode();
            self.show_feedback_error(error.message().to_string());
            return false;
        }
        let Some(source_size) = self.fs_page_coordinate_source_size(fs_idx) else {
            // キー入力に対して何も起きないと、利用者は原因を知る手段が無い。
            // open_export_dialog 側の失敗経路と同じく理由を出す。
            self.show_feedback_warning("ページの寸法をまだ取得できていません".to_string());
            return false;
        };
        let image_size = [
            source_size.x.round().max(1.0) as usize,
            source_size.y.round().max(1.0) as usize,
        ];
        if let Some(reason) = sns_split_export_disabled_reason(layout, image_size) {
            // パネルにも理由は出ているが、キーを押して無反応にはしない。
            self.show_feedback_warning(reason.to_string());
            return false;
        }

        let frames = layout.frames();
        self.open_export_dialog_for_sns_split(ctx, fs_idx, frames, image_size)
    }

    pub(crate) fn draw_sns_split_panel(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        full_rect: egui::Rect,
        image_size: Option<[usize; 2]>,
        preview_texture: Option<&FullscreenPaintPayload>,
    ) {
        if self.sns_split.is_none() {
            return;
        }
        let panel_rect = self.sns_split_panel_rect(full_rect);
        let panel_pos = panel_rect.min;
        let panel_height = panel_rect.height();
        let mut close = false;
        let mut export_requested = false;

        let cvd_panel = egui::Area::new(egui::Id::unique("sns_split_panel"))
            .order(egui::Order::Foreground)
            .fixed_pos(panel_pos)
            .show(ctx, |ui| {
                crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
                if self.book_structural_op.is_some() {
                    ui.disable();
                }
                ui.interact(
                    egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(PANEL_W + 12.0, panel_height + 12.0),
                    ),
                    egui::Id::unique("sns_split_panel_click_sink"),
                    egui::Sense::click(),
                );
                egui::Frame::popup(ui.style())
                    .fill(egui::Color32::from_rgba_unmultiplied(20, 20, 20, 230))
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40),
                    ))
                    .corner_radius(6.0)
                    .show(ui, |ui| {
                        ui.set_min_width(PANEL_W);
                        ui.set_max_width(PANEL_W);
                        ui.set_max_height(panel_height);
                        crate::os_theme::apply_dark_ui(ui);

                        ui.horizontal(|ui| {
                            ui.heading("SNS 分割");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (close_rect, close_response) = ui.allocate_exact_size(
                                        egui::vec2(26.0, 22.0),
                                        egui::Sense::click(),
                                    );
                                    let background = if close_response.hovered() {
                                        egui::Color32::from_rgba_unmultiplied(220, 80, 80, 200)
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(80, 80, 80, 120)
                                    };
                                    ui.painter().rect_filled(close_rect, 4.0, background);
                                    crate::ui_fullscreen::draw_icons::draw_close_icon(
                                        ui.painter(),
                                        close_rect.center(),
                                        8.0,
                                    );
                                    if close_response.clicked() {
                                        close = true;
                                    }
                                    close_response.on_hover_text("閉じる (Esc)");
                                },
                            );
                        });
                        ui.separator();

                        // 短い viewport ではプレビュー追加後の本文が収まらないため、
                        // ヘッダーを残して本文だけをスクロールさせる。
                        let body_height =
                            (panel_rect.bottom() - ui.cursor().top() - 12.0).max(100.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(PANEL_W, body_height),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_min_width(PANEL_W);
                                ui.set_max_width(PANEL_W);
                                ui.set_min_height(body_height);
                                egui::ScrollArea::vertical()
                                    .scroll_source(egui::scroll_area::ScrollSource {
                                        drag: egui::scroll_area::DragScroll::Always,
                                        ..Default::default()
                                    })
                                    .id_salt("sns_split_panel_body")
                                    .max_height(body_height)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let Some(image_size) = image_size else {
                                            ui.add_enabled(
                                                false,
                                                egui::Button::new("画像読み込み待ち"),
                                            );
                                            ui.add_space(8.0);
                                            ui.label("投稿後の見え方");
                                            ui.add_space(3.0);
                                            if let Some(layout) = self.sns_split {
                                                draw_sns_split_preview(ui, layout, [1, 1], None);
                                            }
                                            ui.add_space(8.0);
                                            ui.add_enabled(
                                                false,
                                                egui::Button::new("分割して書き出す").min_size(
                                                    egui::vec2(ui.available_width(), 34.0),
                                                ),
                                            )
                                            .on_disabled_hover_text(
                                                "ページの寸法をまだ取得できていません",
                                            );
                                            return;
                                        };
                                        export_requested = self.draw_sns_split_controls(
                                            ui,
                                            image_size,
                                            preview_texture,
                                        );
                                    });
                            },
                        );
                    });
            });
        crate::cvd_sim::exclude_indicator_left_panel(ctx, cvd_panel.response.rect);

        if close {
            self.reset_sns_split_mode();
        } else if export_requested {
            self.execute_sns_split_export(ctx, fs_idx);
        }
    }

    fn draw_sns_split_controls(
        &mut self,
        ui: &mut egui::Ui,
        image_size: [usize; 2],
        preview_texture: Option<&FullscreenPaintPayload>,
    ) -> bool {
        let Some(mut layout) = self.sns_split else {
            return false;
        };
        let previous_layout = self
            .sns_split_drag
            .as_ref()
            .map_or(layout, |drag| drag.base);
        let mut frame_ratio =
            sns_frame_ratio_from_key(self.settings.sns_split_frame_ratio.as_deref());

        ui.label("投稿先");
        let mut target = layout.target;
        ui.horizontal(|ui| {
            for option in SnsTarget::ALL {
                ui.selectable_value(&mut target, option, option.label());
            }
        });
        ui.label(
            egui::RichText::new(sns_split_target_description(target))
                .small()
                .color(ui.visuals().weak_text_color()),
        );

        ui.add_space(6.0);
        let count_label = ui.label("枚数");
        let mut count = layout.count;
        let count_response = ui
            .horizontal(|ui| {
                let value_width = egui::WidgetText::from(format!("{MAX_COUNT} 枚"))
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        f32::INFINITY,
                        egui::FontSelection::Default,
                    )
                    .size()
                    .x;
                ui.spacing_mut().slider_width =
                    (ui.available_width() - value_width - ui.spacing().item_spacing.x).max(0.0);
                let response = ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(&mut count, MIN_COUNT..=MAX_COUNT)
                            .id_salt("sns_split_count")
                            .accessibility_label("枚数")
                            .step_by(1.0)
                            .show_value(false),
                    )
                    .labelled_by(count_label.id);
                ui.add(
                    egui::Label::new(format!("{count} 枚")).wrap_mode(egui::TextWrapMode::Extend),
                );
                response
            })
            .inner;

        let target_changed = target != layout.target;
        let count_changed = count != layout.count;
        let mut seam_permille = if target_changed {
            target.default_seam_permille()
        } else {
            layout.seam_permille
        };
        let mut persist_settings = target_changed
            || count_response.drag_stopped()
            || (count_response.changed() && !count_response.dragged());
        let seam_choice_id = ui.make_persistent_id("sns_split_seam_choice");
        let mut seam_choice = if target_changed {
            SnsSplitSeamChoice::from_permille(seam_permille)
        } else {
            ui.data(|data| data.get_temp::<SnsSplitSeamChoice>(seam_choice_id))
                .unwrap_or_else(|| SnsSplitSeamChoice::from_permille(seam_permille))
        };

        ui.add_space(6.0);
        let seam_label = ui.label("継ぎ目");
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(seam_choice == SnsSplitSeamChoice::None, "なし")
                .clicked()
                && seam_choice != SnsSplitSeamChoice::None
            {
                seam_choice = SnsSplitSeamChoice::None;
                seam_permille = 0;
                persist_settings = true;
            }
            if ui
                .selectable_label(seam_choice == SnsSplitSeamChoice::Preset17, "1.7%")
                .clicked()
                && seam_choice != SnsSplitSeamChoice::Preset17
            {
                seam_choice = SnsSplitSeamChoice::Preset17;
                seam_permille = 17;
                persist_settings = true;
            }
            if ui
                .selectable_label(seam_choice == SnsSplitSeamChoice::Custom, "任意")
                .clicked()
                && seam_choice != SnsSplitSeamChoice::Custom
            {
                seam_choice = SnsSplitSeamChoice::Custom;
                seam_permille = DEFAULT_CUSTOM_SEAM_PERMILLE;
                persist_settings = true;
            }
        });
        if seam_choice == SnsSplitSeamChoice::Custom {
            let mut seam_percent = f64::from(seam_permille) / 10.0;
            let response = ui
                .add(
                    egui::DragValue::new(&mut seam_percent)
                        .range(0.0..=10.0)
                        .speed(0.1)
                        .fixed_decimals(1)
                        .suffix("%"),
                )
                .labelled_by(seam_label.id);
            crate::ime_focus::track_drag_value_focus(&response);
            if response.changed() {
                seam_permille = (seam_percent * 10.0)
                    .round()
                    .clamp(0.0, f64::from(MAX_SEAM_PERMILLE))
                    as u16;
            }
            persist_settings |=
                response.drag_stopped() || (response.changed() && !response.dragged());
        }
        ui.data_mut(|data| data.insert_temp(seam_choice_id, seam_choice));

        ui.add_space(6.0);
        ui.label("枠の比率");
        let previous_frame_ratio = frame_ratio;
        ui.horizontal_wrapped(|ui| {
            for option in SnsFrameRatio::ALL {
                ui.selectable_value(&mut frame_ratio, option, option.label());
            }
        });
        let frame_ratio_changed = frame_ratio != previous_frame_ratio;
        persist_settings |= frame_ratio_changed;

        let seam_changed = seam_permille != layout.seam_permille;
        let topology_changed =
            target_changed || count_changed || seam_changed || frame_ratio_changed;
        if topology_changed {
            layout = previous_layout;
        }
        if target_changed {
            layout = layout.with_target(target, image_size);
        }
        if count_changed {
            layout = layout.with_count(count, image_size);
        }
        if seam_permille != layout.seam_permille {
            layout = layout.with_seam_permille(seam_permille, image_size);
        }
        if topology_changed && frame_ratio != SnsFrameRatio::Free {
            layout = transition_sns_frame_ratio(
                previous_layout,
                layout,
                previous_frame_ratio,
                frame_ratio,
                image_size,
            );
        }

        ui.add_space(6.0);
        let fit_full = ui
            .add_sized(
                [ui.available_width(), 28.0],
                egui::Button::new("画像全体に合わせる"),
            )
            .clicked();
        if fit_full {
            layout = fit_sns_split_to_full_image(layout, frame_ratio, image_size);
        }

        if topology_changed || fit_full {
            self.settings.sns_split_target = Some(layout.target.stable_key().to_string());
            self.settings.sns_split_count = layout.count;
            self.settings.sns_split_seam_permille = layout.seam_permille;
            self.settings.sns_split_frame_ratio = Some(frame_ratio.stable_key().to_string());
            self.finish_sns_split_drag(crate::ui_crop::OverlayDragEnd::SettingsChanged);
            self.sns_split = Some(layout);
        }
        if persist_settings {
            self.settings.save();
        }

        ui.add_space(8.0);
        ui.label("投稿後の見え方");
        ui.add_space(3.0);
        draw_sns_split_preview(ui, layout, image_size, preview_texture);

        ui.add_space(8.0);
        let summary = SnsSplitPanelSummary::from_layout(layout, image_size);
        ui.label(
            egui::RichText::new("枠の寸法（横/縦）")
                .small()
                .color(ui.visuals().weak_text_color()),
        );
        ui.label(summary.dimensions);
        if let Some(warning) = summary.warning {
            ui.add_space(4.0);
            ui.colored_label(egui::Color32::from_rgb(255, 180, 90), warning);
        }

        ui.add_space(8.0);
        let response = ui.add_enabled(
            summary.warning.is_none(),
            egui::Button::new("分割して書き出す").min_size(egui::vec2(ui.available_width(), 34.0)),
        );
        let response = if let Some(reason) = summary.warning {
            response.on_disabled_hover_text(reason)
        } else {
            response
        };
        response.clicked()
    }

    pub(crate) fn draw_sns_split_overlay(
        &mut self,
        ui: &mut egui::Ui,
        transform: &DisplayedImageTransform,
        image_size: [usize; 2],
        pointer_allowed: bool,
        overflow_pointer_input: crate::ui_fullscreen::FsFrontPointerFrameInput,
    ) -> bool {
        self.service_sns_split_drag(ui.ctx(), &overflow_pointer_input);
        let Some(layout) = self.sns_split else {
            return false;
        };
        let frames = layout.frames();
        let extent = layout.frames_extent();
        let painter = ui.painter().with_clip_rect(transform.viewport_rect);
        let mask_color = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 145);
        paint_outside_extent(&painter, transform, image_size, extent, mask_color);
        paint_seams(&painter, transform, image_size, &frames, mask_color);

        for (index, frame) in frames.iter().copied().enumerate() {
            let corners = rect_corners(transform, image_size, frame);
            let mut outline = corners.to_vec();
            outline.push(corners[0]);
            painter.add(egui::Shape::line(
                outline.clone(),
                egui::Stroke::new(3.0, egui::Color32::BLACK),
            ));
            painter.add(egui::Shape::line(
                outline,
                egui::Stroke::new(2.0, egui::Color32::from_rgb(120, 220, 255)),
            ));
            let center = egui::pos2(
                corners.iter().map(|point| point.x).sum::<f32>() * 0.25,
                corners.iter().map(|point| point.y).sum::<f32>() * 0.25,
            );
            let label = (index + 1).to_string();
            let label_width = painter
                .layout_no_wrap(
                    label.clone(),
                    egui::FontId::proportional(22.0),
                    egui::Color32::WHITE,
                )
                .size()
                .x;
            let frame_width = corners[0].distance(corners[1]);
            if let Some(font_size) = sns_split_number_font_size(frame_width, label_width) {
                painter.text(
                    center + egui::vec2(1.0, 1.0),
                    egui::Align2::CENTER_CENTER,
                    &label,
                    egui::FontId::proportional(font_size),
                    egui::Color32::BLACK,
                );
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    &label,
                    egui::FontId::proportional(font_size),
                    egui::Color32::WHITE,
                );
            }
        }

        let handle_bounds = transform.viewport_rect.shrink(14.0);
        let handles = handle_points(transform, image_size, layout.group);
        for (_, center) in handles {
            let center = clamp_pos_to_rect(center, handle_bounds);
            painter.circle_filled(center, 5.5, egui::Color32::from_rgb(190, 240, 255));
            painter.circle_stroke(
                center,
                5.5,
                egui::Stroke::new(1.5, egui::Color32::from_rgb(0, 35, 50)),
            );
        }

        if overflow_pointer_input.owns(egui::PointerButton::Primary) {
            return false;
        }
        if !pointer_allowed && self.sns_split_drag.is_none() {
            return false;
        }

        self.handle_sns_split_pointer(
            ui,
            transform,
            image_size,
            layout,
            handles,
            overflow_pointer_input,
        )
    }

    fn handle_sns_split_pointer(
        &mut self,
        ui: &mut egui::Ui,
        transform: &DisplayedImageTransform,
        image_size: [usize; 2],
        layout: SnsSplitLayout,
        handles: [(CropHandle, egui::Pos2); 8],
        front: crate::ui_fullscreen::FsFrontPointerFrameInput,
    ) -> bool {
        if self.book_structural_op.is_some() {
            return false;
        }
        self.service_sns_split_drag(ui.ctx(), &front);
        let frame_ratio = sns_frame_ratio_from_key(self.settings.sns_split_frame_ratio.as_deref());
        let (primary_pressed, primary_down, primary_released, press_origin, hover_pos, total_delta) =
            ui.input(|input| {
                (
                    input.pointer.primary_pressed(),
                    input.pointer.primary_down(),
                    !front.owns_release(egui::PointerButton::Primary)
                        && input.pointer.primary_released(),
                    input.pointer.press_origin(),
                    input.pointer.hover_pos(),
                    input.pointer.total_drag_delta().unwrap_or(egui::Vec2::ZERO),
                )
            });
        const HANDLE_HIT: f32 = 32.0;
        let target_at = |pos: egui::Pos2| -> Option<CropHandle> {
            for (handle, center) in handles {
                let center = clamp_pos_to_rect(center, transform.viewport_rect.shrink(14.0));
                if (pos - center).length() <= HANDLE_HIT {
                    return Some(handle);
                }
            }
            let image = screen_to_image(transform, image_size, pos);
            if image[0] >= layout.group.min_x
                && image[0] <= layout.group.max_x
                && image[1] >= layout.group.min_y
                && image[1] <= layout.group.max_y
            {
                Some(CropHandle::Body)
            } else {
                None
            }
        };

        if primary_pressed && self.sns_split_drag.is_none() {
            self.sns_split_drag = press_origin.and_then(|origin| {
                target_at(origin)
                    .zip(
                        self.fullscreen_idx
                            .and_then(|idx| self.capture_page_edit_owner(idx)),
                    )
                    .map(|(handle, owner)| SnsSplitDrag {
                        handle,
                        base: layout,
                        owner,
                        press_frame: ui.ctx().cumulative_frame_nr(),
                    })
            });
        }

        let mut used = false;
        if primary_down
            && let Some((base, handle)) = self
                .sns_split_drag
                .as_ref()
                .map(|drag| (drag.base, drag.handle))
        {
            let origin = press_origin.unwrap_or_else(|| transform.viewport_rect.center());
            let start = screen_to_image(transform, image_size, origin);
            let end = screen_to_image(transform, image_size, origin + total_delta);
            self.sns_split = Some(drag_sns_split_layout(
                base,
                handle,
                end[0] - start[0],
                end[1] - start[1],
                image_size,
                frame_ratio,
            ));
            ui.ctx().set_cursor_icon(if handle == CropHandle::Body {
                egui::CursorIcon::Grabbing
            } else {
                handle_cursor(handle)
            });
            used = true;
        }

        if primary_released {
            self.finish_sns_split_drag(crate::ui_crop::OverlayDragEnd::Released);
        }

        if !used
            && let Some(pos) = hover_pos
            && let Some(handle) = target_at(pos)
        {
            ui.ctx().set_cursor_icon(handle_cursor(handle));
            used = true;
        }

        used || self.sns_split_drag.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sns_split_drag_terminal_routes_restore_or_commit_the_whole_layout() {
        let _key_input_guard = crate::key_input::lock_test_input();
        for route in [
            "release",
            "missing_release",
            "escape",
            "focus",
            "right",
            "panel",
            "reset",
            "execute_shortcut",
            "execute_button",
            "execute_unready",
            "book_structure",
        ] {
            let mut app = crate::app::setup_app_for_test();
            let path = app.tmp.path().join("sns-drag.jpg");
            std::fs::write(&path, b"test").unwrap();
            app.items.push(crate::grid_item::GridItem::Image(path));
            app.fullscreen_idx = Some(0);
            app.settings.sns_split_frame_ratio = Some("free".into());
            let size = [1000, 800];
            let base = SnsSplitLayout {
                target: SnsTarget::X,
                count: 2,
                seam_permille: 17,
                group: CropRect {
                    min_x: 100.0,
                    min_y: 200.0,
                    max_x: 500.0,
                    max_y: 400.0,
                },
            };
            app.sns_split = Some(base);
            let ctx = egui::Context::default();
            app.keymap = crate::keymap::Keymap::from_ini_str("[SnsSplit]\nSnsSplitExecute = F13\n");
            let image = egui::ColorImage::filled(size, egui::Color32::WHITE);
            app.fs_cache.insert(
                0,
                crate::fs_animation::FsCacheEntry::Static {
                    pdf_metadata: None,
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    tex: ctx.load_texture("sns-execute", image.clone(), Default::default()),
                    pixels: std::sync::Arc::new(image),
                    source_dims: Some(size),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
            let transform = DisplayedImageTransform::resolve(
                crate::displayed_image_transform::DisplayedImageTransformInput {
                    mirror_x: false,
                    pixel_fit: crate::displayed_image_transform::RectPixelFit::Texels,
                    page_idx: 0,
                    viewport_rect: viewport,
                    source_size: egui::vec2(1000.0, 800.0),
                    texture_size: egui::vec2(1000.0, 800.0),
                    rotation: crate::rotation_db::Rotation::None,
                    free_rotation_rad: 0.0,
                    content_bbox: None,
                    fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                        crate::settings::FullscreenFitMode::Page,
                    ),
                    fit_scale_limits: Default::default(),
                    pixels_per_point: 1.0,
                    placement: crate::displayed_image_transform::ResolvedDisplayPlacement::Normal {
                        zoom_pan: None,
                    },
                },
            )
            .unwrap();
            let start = transform.source_normalized_to_screen(egui::pos2(0.3, 0.375));
            let end = start + egui::vec2(60.0, 40.0);
            let button = |button, pressed| egui::Event::PointerButton {
                pos: end,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let frame = |app: &mut App, events, allowed| {
                let _ = ctx
                    .run_pass(
                        egui::RawInput {
                            screen_rect: Some(viewport),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            ctx.root_ui(|root| {
                                egui::CentralPanel::default().show(root, |ui| {
                                    app.draw_sns_split_overlay(
                                        ui,
                                        &transform,
                                        size,
                                        allowed,
                                        Default::default(),
                                    );
                                });
                            });
                        },
                    )
                    .drop_without_applying_deltas();
            };
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(start),
                    egui::Event::PointerButton {
                        pos: start,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                true,
            );
            frame(
                &mut app,
                vec![egui::Event::PointerMoved(end)],
                route != "panel",
            );
            let draft = app.sns_split.unwrap();
            assert_ne!(
                draft, base,
                "the production pointer handler must update the layout"
            );
            match route {
                "release" | "panel" => frame(
                    &mut app,
                    vec![button(egui::PointerButton::Primary, false)],
                    route != "panel",
                ),
                "missing_release" => {
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::unique("overlay_test_primary_level"), false)
                    });
                    frame(&mut app, vec![], true);
                }
                "focus" => frame(&mut app, vec![egui::Event::WindowFocused(false)], true),
                "right" => frame(
                    &mut app,
                    vec![button(egui::PointerButton::Secondary, true)],
                    true,
                ),
                "escape" => {
                    let _ = ctx
                        .run_pass(
                            egui::RawInput {
                                events: vec![egui::Event::Key {
                                    key: egui::Key::Escape,
                                    physical_key: None,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: egui::Modifiers::NONE,
                                }],
                                ..Default::default()
                            },
                            |ctx| {
                                let action = app.handle_fs_key_input(ctx, 0, false);
                                assert!(!action.close);
                                app.draw_sns_split_panel(
                                    ctx,
                                    0,
                                    ctx.content_rect(),
                                    Some(size),
                                    None,
                                );
                            },
                        )
                        .drop_without_applying_deltas();
                }
                "reset" => app.reset_sns_split_mode(),
                "execute_shortcut" => {
                    ctx.begin_pass(egui::RawInput {
                        events: vec![egui::Event::Key {
                            key: egui::Key::F13,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    });
                    assert!(ctx.input(|input| input.pointer.primary_down()));
                    app.keyboard_owner_for_pass(&ctx);
                    app.handle_sns_split_keys(&ctx, 0);
                    let _ = ctx.end_pass().drop_without_applying_deltas();
                }
                "execute_button" => {
                    assert!(ctx.input(|input| input.pointer.primary_down()));
                    assert!(app.execute_sns_split_export(&ctx, 0));
                }
                "execute_unready" => {
                    app.fs_early_dims.insert(0, size);
                    app.fs_cache.clear();
                    assert!(!app.execute_sns_split_export(&ctx, 0));
                    assert!(app.export_dialog.is_none());
                }
                "book_structure" => {
                    let key = app.page_path_key(0).unwrap();
                    let crop_before = app.export_crop_db.as_ref().unwrap().get(&key);
                    let worker = app.hold_book_structure_for_test();
                    frame(
                        &mut app,
                        vec![button(egui::PointerButton::Primary, false)],
                        true,
                    );
                    assert!(!app.execute_sns_split_export(&ctx, 0));
                    app.poll_book_structural_op(&ctx);
                    assert_eq!(
                        app.sns_split,
                        Some(base),
                        "structural poll must cancel SNS draft"
                    );
                    assert!(app.sns_split_drag.is_none());
                    frame(
                        &mut app,
                        vec![button(egui::PointerButton::Primary, false)],
                        true,
                    );
                    frame(
                        &mut app,
                        vec![
                            egui::Event::PointerMoved(start),
                            egui::Event::PointerButton {
                                pos: start,
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        true,
                    );
                    frame(&mut app, vec![egui::Event::PointerMoved(end)], true);
                    assert_eq!(app.sns_split, Some(base));
                    assert!(
                        app.sns_split_drag.is_none(),
                        "new SNS input must stay blocked"
                    );
                    ctx.begin_pass(egui::RawInput {
                        events: vec![egui::Event::Key {
                            key: egui::Key::F13,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    });
                    app.keyboard_owner_for_pass(&ctx);
                    app.handle_sns_split_keys(&ctx, 0);
                    let _ = ctx.end_pass().drop_without_applying_deltas();
                    assert!(app.export_dialog.is_none());
                    let _ = ctx
                        .run_pass(
                            egui::RawInput {
                                screen_rect: Some(viewport),
                                ..Default::default()
                            },
                            |ctx| {
                                app.draw_sns_split_panel(ctx, 0, viewport, Some(size), None);
                            },
                        )
                        .drop_without_applying_deltas();
                    assert_eq!(app.sns_split, Some(base));
                    worker
                        .send(Err("synthetic structural completion".into()))
                        .unwrap();
                    app.poll_book_structural_op(&ctx);
                    assert!(app.book_structural_op.is_none());
                    frame(&mut app, vec![egui::Event::PointerMoved(end)], true);
                    frame(
                        &mut app,
                        vec![button(egui::PointerButton::Primary, false)],
                        true,
                    );
                    assert_eq!(app.export_crop_db.as_ref().unwrap().get(&key), crop_before);
                }
                _ => unreachable!(),
            }
            if matches!(route, "execute_shortcut" | "execute_button") {
                let dialog = app.export_dialog.as_ref().expect("export dialog must open");
                assert_eq!(dialog.sns_split_frames, draft.frames(), "route={route}");
                assert_eq!(dialog.sns_split_source_size, Some(size));
            }
            let expected = match route {
                "release" | "missing_release" | "panel" | "execute_unready" => Some(draft),
                "reset" | "execute_shortcut" | "execute_button" => None,
                _ => Some(base),
            };
            assert_eq!(app.sns_split, expected, "route={route}");
            assert!(app.sns_split_drag.is_none(), "route={route}");
        }
    }

    #[test]
    fn crop_coverage_sns_preview_samples_partial_and_native_material_at_the_original_frame_position()
     {
        use crate::gpu_lanczos::{FullscreenPaintResource, FullscreenPaintSourceGeneration};
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "sns-coverage",
            egui::ColorImage::filled([5, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let coverage = crate::source_coverage::SourceCoverage::Known(
            crate::source_coverage::EditPreviewGeometry::new(
                crate::page_dims::CanonicalPageDimensions::new(1000, 800),
                (1000, 800),
                (250, 200, 500, 400),
            )
            .unwrap(),
        );
        let crop = FullscreenPaintResource::resampleable(
            0,
            texture.clone(),
            FullscreenPaintSourceGeneration { items: 1, input: 0 },
        )
        .with_source_coverage(coverage);
        let native = crate::gpu_lanczos::test_native_resource_with_region(
            crop.clone(),
            [10, 8],
            egui::Rect::from_min_max(egui::pos2(0.25, 0.25), egui::pos2(0.75, 0.75)),
        );
        let frame = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(200.0, 160.0));
        let request = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(0.5, 1.0));
        for (resource, expected, expected_uv) in [
            (FullscreenPaintResource::direct(texture), frame, request),
            (
                crop,
                egui::Rect::from_min_max(egui::pos2(120.0, 70.0), egui::pos2(220.0, 150.0)),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(0.5, 1.0)),
            ),
            (
                native,
                egui::Rect::from_min_max(egui::pos2(170.0, 90.0), egui::pos2(220.0, 130.0)),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(0.5, 1.0)),
            ),
        ] {
            for material in [
                FullscreenPaintPayload::from(resource.clone()),
                FullscreenPaintPayload::PresentationMaterial(resource.capture_presentation(&ctx)),
            ] {
                let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                    egui::RawInput::default(),
                    |ctx| {
                        paint_sns_split_preview_frame(
                            &ctx.debug_painter(),
                            &material,
                            frame,
                            request,
                        );
                    },
                ));
                let mesh = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Mesh(mesh)
                            if mesh.texture_id == material.paint_texture_id() =>
                        {
                            Some(mesh)
                        }
                        _ => None,
                    })
                    .unwrap();
                let corners = |rect: egui::Rect| {
                    [
                        rect.left_top(),
                        rect.right_top(),
                        rect.right_bottom(),
                        rect.left_bottom(),
                    ]
                };
                assert_eq!(mesh.vertices.len(), 4);
                for ((vertex, position), uv) in mesh
                    .vertices
                    .iter()
                    .zip(corners(expected))
                    .zip(corners(expected_uv))
                {
                    assert!(
                        (vertex.pos - position).length() < 0.001,
                        "crop pixels must keep their full-source position"
                    );
                    assert!(
                        (vertex.uv - uv).length() < 0.00001,
                        "UV is relative to the actual crop/native sampler"
                    );
                }
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn crop_coverage_sns_preview_empty_frame_draws_no_material() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "sns-empty-coverage",
            egui::ColorImage::filled([5, 4], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let material: FullscreenPaintPayload =
            crate::gpu_lanczos::FullscreenPaintResource::direct(texture)
                .with_source_coverage(crate::source_coverage::SourceCoverage::Known(
                    crate::source_coverage::EditPreviewGeometry::new(
                        crate::page_dims::CanonicalPageDimensions::new(1000, 800),
                        (1000, 800),
                        (250, 200, 500, 400),
                    )
                    .unwrap(),
                ))
                .into();
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
                paint_sns_split_preview_frame(
                    &ctx.debug_painter(),
                    &material,
                    egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(200.0, 160.0)),
                    egui::Rect::from_min_max(egui::pos2(0.8, 0.0), egui::pos2(1.0, 1.0)),
                );
            }));
        assert!(output.shapes.iter().all(|shape| !matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if mesh.texture_id == material.paint_texture_id())));
        output.drop_without_applying_deltas();
    }

    #[test]
    fn the_panel_reaches_the_bottom_of_every_window_it_is_given() {
        // 実機報告 (2026-09-01): 上限 430px のせいで「分割して書き出す」がスクロールの
        // 外にあり、押すまでに一度スクロールが要った。隠蔽加工・消しゴムと同じく、
        // 使える高さを全部使う。
        for window_height in [720.0_f32, 1080.0, 1440.0, 2160.0] {
            let full_rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2560.0, window_height));
            let panel_pos =
                egui::pos2(full_rect.left() + PANEL_MARGIN, full_rect.top() + PANEL_TOP);
            let height = sns_split_panel_outer_height(full_rect, panel_pos);
            let bottom = panel_pos.y + height;
            assert!(
                (full_rect.bottom() - bottom - PANEL_MARGIN).abs() < 0.5,
                "{window_height}px の窓で下端まで伸びていない: 底 {bottom}",
            );
        }

        // 下端まで伸ばしても、極端に低い窓ではヘッダーと本文の先頭を残す。
        let squat = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2560.0, 200.0));
        let panel_pos = egui::pos2(squat.left() + PANEL_MARGIN, squat.top() + PANEL_TOP);
        assert_eq!(sns_split_panel_outer_height(squat, panel_pos), 240.0);
    }

    #[test]
    fn rotation_disabled_reason_covers_every_saved_and_free_rotation() {
        use crate::rotation_db::Rotation;

        assert_eq!(
            sns_split_rotation_disabled_reason(Rotation::None, 0.0),
            None
        );
        for rotation in [Rotation::Cw90, Rotation::Cw180, Rotation::Cw270] {
            assert_eq!(
                sns_split_rotation_disabled_reason(rotation, 0.0),
                Some(SNS_SPLIT_ROTATION_DISABLED_REASON)
            );
        }
        for free_rotation_rad in [0.25, -0.25, f32::MIN_POSITIVE] {
            assert_eq!(
                sns_split_rotation_disabled_reason(Rotation::None, free_rotation_rad),
                Some(SNS_SPLIT_ROTATION_DISABLED_REASON)
            );
        }
    }

    #[test]
    fn sns_split_disabled_reason_preserves_existing_edit_tool_priority() {
        use crate::rotation_db::Rotation;

        assert_eq!(
            sns_split_disabled_reason(Some("detached"), Rotation::Cw90, 0.0),
            Some("detached")
        );
        assert_eq!(
            sns_split_disabled_reason(None, Rotation::Cw180, 0.0),
            Some(SNS_SPLIT_ROTATION_DISABLED_REASON)
        );
    }

    #[test]
    fn sns_split_number_size_fits_one_and_two_digit_labels() {
        // Representative measured widths for "1" and "20" at 22pt.
        for label_width in [12.0, 25.0] {
            assert_eq!(sns_split_number_font_size(100.0, label_width), Some(22.0));
            let narrow_width = 8.0 + label_width * 12.0 / 22.0;
            let size = sns_split_number_font_size(narrow_width, label_width).unwrap();
            assert!((size - 12.0).abs() < 0.001);
            assert!(size * label_width / 22.0 <= narrow_width - 8.0 + 0.001);
            assert_eq!(
                sns_split_number_font_size(8.0 + label_width * 9.0 / 22.0, label_width),
                Some(9.0)
            );
            assert_eq!(
                sns_split_number_font_size(8.0 + label_width * 8.9 / 22.0, label_width),
                None
            );
        }
        assert_eq!(sns_split_number_font_size(0.0, 25.0), None);
    }

    #[test]
    fn sns_split_twenty_frame_preview_stays_inside_bounds_with_one_pixel_seams() {
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 20, [1536, 1024]);
        assert_eq!(layout.seam_permille, 17);
        let bounds =
            egui::Rect::from_min_size(egui::pos2(11.0, 17.0), egui::vec2(216.0, PREVIEW_H));
        let rects = sns_split_preview_rects(bounds, &layout.frames(), layout.seam_ratio());
        assert_eq!(rects.len(), 20);
        for rect in &rects {
            assert!(rect.width() > 0.0 && rect.height() > 0.0);
            assert!(bounds.expand(0.001).contains_rect(*rect));
        }
        for pair in rects.windows(2) {
            assert!((pair[1].left() - pair[0].right() - MIN_PREVIEW_SEAM).abs() < 0.001);
        }
    }

    #[test]
    fn preview_rects_match_count_size_minimum_seam_and_bounds() {
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 4, [2400, 1800]);
        let frames = layout.frames();
        let bounds =
            egui::Rect::from_min_size(egui::pos2(11.0, 17.0), egui::vec2(216.0, PREVIEW_H));
        let rects = sns_split_preview_rects(bounds, &frames, layout.seam_ratio());

        assert_eq!(rects.len(), frames.len());
        for rect in &rects[1..] {
            assert!((rect.width() - rects[0].width()).abs() < 0.001);
            assert!((rect.height() - rects[0].height()).abs() < 0.001);
        }
        for pair in rects.windows(2) {
            let gap = pair[1].left() - pair[0].right();
            let expected_gap = (pair[0].width() * layout.seam_ratio()).max(MIN_PREVIEW_SEAM);
            assert!((gap - expected_gap).abs() < 0.001);
            assert!(gap >= MIN_PREVIEW_SEAM - 0.001);
        }
        assert!(rects[0].left() >= bounds.left() - 0.001);
        assert!(rects.last().unwrap().right() <= bounds.right() + 0.001);
        assert!(rects[0].top() >= bounds.top() - 0.001);
        assert!(rects[0].bottom() <= bounds.bottom() + 0.001);
    }

    #[test]
    fn x_preview_uses_the_preset_ratio_above_the_minimum_seam() {
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 4, [2400, 1800]);
        let frames = layout.frames();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0));
        let rects = sns_split_preview_rects(bounds, &frames, layout.seam_ratio());

        for pair in rects.windows(2) {
            let gap = pair[1].left() - pair[0].right();
            assert!(gap > MIN_PREVIEW_SEAM);
            assert!((gap / pair[0].width() - layout.seam_ratio()).abs() < 0.0001);
        }
        assert!(rects[0].left() >= bounds.left() - 0.001);
        assert!(rects.last().unwrap().right() <= bounds.right() + 0.001);
    }

    #[test]
    fn instagram_preview_rects_have_zero_gap() {
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 3, [2400, 1800]);
        let frames = layout.frames();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(216.0, PREVIEW_H));
        let rects = sns_split_preview_rects(bounds, &frames, layout.seam_ratio());

        assert_eq!(rects.len(), 3);
        for pair in rects.windows(2) {
            assert!((pair[1].left() - pair[0].right()).abs() < 0.001);
        }
    }

    #[test]
    fn target_descriptions_explain_default_seam_without_a_connection_guarantee() {
        let x = sns_split_target_description(SnsTarget::X);
        let instagram = sns_split_target_description(SnsTarget::Instagram);

        assert_eq!(x, "継ぎ目の既定は枠幅の1.7%");
        assert_eq!(instagram, "継ぎ目の既定は「なし」");
        assert!(!x.contains("必ず"));
        assert!(!instagram.contains("必ず"));
    }

    #[test]
    fn preview_uvs_convert_source_frames_to_unit_rects() {
        let frames = [
            CropRect {
                min_x: 100.0,
                min_y: 50.0,
                max_x: 400.0,
                max_y: 450.0,
            },
            CropRect {
                min_x: 400.0,
                min_y: -10.0,
                max_x: 1100.0,
                max_y: 510.0,
            },
        ];

        let uvs = sns_split_frame_uvs(&frames, [1000, 500]);

        assert_eq!(
            uvs[0],
            egui::Rect::from_min_max(egui::pos2(0.1, 0.1), egui::pos2(0.4, 0.9))
        );
        assert_eq!(
            uvs[1],
            egui::Rect::from_min_max(egui::pos2(0.4, 0.0), egui::pos2(1.0, 1.0))
        );
    }

    #[test]
    fn target_and_count_controls_follow_geometry_contract() {
        let image_size = [8000, 6000];
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 2, image_size)
            .with_target(SnsTarget::Instagram, image_size)
            .with_count(4, image_size);

        assert_eq!(layout.target, SnsTarget::Instagram);
        assert_eq!(layout.frames().len(), 4);
        assert_eq!(layout.group, CropRect::full(image_size[0], image_size[1]));
        assert_eq!(layout.seam_permille, 0);
    }

    #[test]
    fn panel_controls_wire_choices_fit_and_custom_editor_to_live_state() {
        use egui_kittest::kittest::Queryable;
        use std::cell::RefCell;
        use std::rc::Rc;

        let image_size = [832, 1216];
        let mut app = crate::app::setup_app_for_test();
        app.settings.sns_split_target = Some("x".to_owned());
        app.settings.sns_split_count = 3;
        app.settings.sns_split_seam_permille = 17;
        app.settings.sns_split_frame_ratio = Some("free".to_owned());
        app.sns_split = Some(SnsSplitLayout::centered_max(SnsTarget::X, 3, image_size));
        let app = Rc::new(RefCell::new(app));
        let app_for_ui = Rc::clone(&app);
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(360.0, 700.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                egui::CentralPanel::default().show(root_ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(PANEL_W - 24.0, ui.available_height()),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_max_width(PANEL_W - 24.0);
                            assert!(ui.available_width() <= PANEL_W - 24.0 + 0.5);
                            let _ = app_for_ui
                                .borrow_mut()
                                .draw_sns_split_controls(ui, image_size, None);
                        },
                    );
                });
            });
        harness.run();

        let count_slider = harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, "枚数")
            .rect();
        assert!(count_slider.right() <= PANEL_W);
        assert!(count_slider.width() >= (PANEL_W - 24.0) * 0.7);
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::SpinButton, "枚数")
                .is_none()
        );
        assert!(harness.query_by_label("3 枚").is_some());
        let original_group = app.borrow().sns_split.unwrap().group;
        harness.hover_at(count_slider.center());
        harness.drag_at(count_slider.center());
        harness.run();
        harness.hover_at(count_slider.right_center());
        harness.run();
        assert_eq!(app.borrow().sns_split.unwrap().count, 20);
        assert_eq!(app.borrow().settings.sns_split_count, 20);
        assert_eq!(app.borrow().sns_split.unwrap().group, original_group);
        let count_value = harness.get_by_label("20 枚").rect();
        assert!(count_value.left() >= count_slider.right());
        assert!(count_value.right() <= PANEL_W);
        assert!(count_value.right() <= count_slider.left() + PANEL_W - 24.0 + 0.5);
        assert!((count_value.center().y - count_slider.center().y).abs() < 1.0);
        harness.drop_at(count_slider.right_center());
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, "枚数")
            .focus();
        harness.run();
        for expected in (3..20).rev() {
            harness.key_press(egui::Key::ArrowLeft);
            harness.run();
            assert_eq!(app.borrow().sns_split.unwrap().count, expected);
            assert_eq!(app.borrow().settings.sns_split_count, expected);
            assert!(harness.query_by_label(&format!("{expected} 枚")).is_some());
            assert!(
                harness
                    .query_by_role_and_label(egui::accesskit::Role::SpinButton, "枚数")
                    .is_none()
            );
        }
        assert_eq!(app.borrow().settings.sns_split_count, 3);

        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::SpinButton, "継ぎ目")
                .is_none(),
            "preset seams must not show the custom numeric editor"
        );
        harness.get_by_label("任意").click();
        harness.run();
        assert_eq!(app.borrow().sns_split.unwrap().seam_permille, 10);
        assert_eq!(app.borrow().settings.sns_split_seam_permille, 10);
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::SpinButton, "継ぎ目")
                .is_some(),
            "custom seam must show the numeric editor"
        );

        let spin_center = harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "継ぎ目")
            .rect()
            .center();
        harness.hover_at(spin_center);
        harness.drag_at(spin_center);
        harness.run();
        let preset_crossing = spin_center + egui::vec2(7.0, 0.0);
        harness.hover_at(preset_crossing);
        harness.run();
        assert_eq!(app.borrow().sns_split.unwrap().seam_permille, 17);
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::SpinButton, "継ぎ目")
                .is_some(),
            "custom editor must stay mounted while its drag crosses 1.7%"
        );
        let beyond_preset = spin_center + egui::vec2(8.0, 0.0);
        harness.hover_at(beyond_preset);
        harness.run();
        harness.drop_at(beyond_preset);
        harness.run();
        assert!(app.borrow().sns_split.unwrap().seam_permille > 17);
        assert_eq!(
            app.borrow().settings.sns_split_seam_permille,
            app.borrow().sns_split.unwrap().seam_permille
        );

        harness.get_by_label("Instagram").click();
        harness.run();
        assert_eq!(app.borrow().sns_split.unwrap().target, SnsTarget::Instagram);
        assert_eq!(app.borrow().sns_split.unwrap().seam_permille, 0);
        assert_eq!(
            app.borrow().settings.sns_split_target.as_deref(),
            Some("instagram")
        );
        assert_eq!(app.borrow().settings.sns_split_seam_permille, 0);
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::SpinButton, "継ぎ目")
                .is_none()
        );

        harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, "枚数")
            .focus();
        harness.run();
        harness.key_press(egui::Key::ArrowRight);
        harness.run();
        harness.get_by_label("1:1").click();
        harness.run();
        assert_eq!(app.borrow().settings.sns_split_count, 4);
        assert_eq!(
            app.borrow().settings.sns_split_frame_ratio.as_deref(),
            Some("1:1")
        );

        app.borrow_mut().sns_split.as_mut().unwrap().group = CropRect {
            min_x: 216.0,
            min_y: 558.0,
            max_x: 616.0,
            max_y: 658.0,
        };
        harness.run();
        harness.get_by_label("画像全体に合わせる").click();
        harness.run();
        let fitted = app.borrow().sns_split.unwrap();
        assert_eq!(fitted.group.width(), image_size[0] as f32);
        assert_eq!(
            [fitted.frames()[0].width(), fitted.group.height()],
            [208.0, 208.0]
        );
        assert!(harness.query_by_label("1 枚 208 x 208 (1.00)").is_some());
    }

    #[test]
    fn fixed_frame_ratio_changes_preserve_width_and_do_not_accumulate_shrinkage() {
        let image_size = [2000, 1600];
        let base = SnsSplitLayout {
            target: SnsTarget::X,
            count: 3,
            seam_permille: 17,
            group: CropRect {
                min_x: 200.0,
                min_y: 300.0,
                max_x: 1800.0,
                max_y: 1300.0,
            },
        }
        .clamped(image_size);
        let center_x = (base.group.min_x + base.group.max_x) * 0.5;

        let portrait = transition_sns_frame_ratio(
            base,
            base,
            SnsFrameRatio::Free,
            SnsFrameRatio::Ratio3x4,
            image_size,
        );
        let square = transition_sns_frame_ratio(
            portrait,
            portrait,
            SnsFrameRatio::Ratio3x4,
            SnsFrameRatio::Ratio1x1,
            image_size,
        );
        let portrait_again = transition_sns_frame_ratio(
            square,
            square,
            SnsFrameRatio::Ratio1x1,
            SnsFrameRatio::Ratio3x4,
            image_size,
        );

        for layout in [portrait, square, portrait_again] {
            assert_eq!(layout.group.width(), base.group.width());
            assert!(((layout.group.min_x + layout.group.max_x) * 0.5 - center_x).abs() < 0.01);
        }
        assert_eq!(portrait_again.group, portrait.group);
    }

    #[test]
    fn fixed_topology_round_trip_restores_height_limited_layout() {
        let image_size = [1000, 300];
        let ratio = SnsFrameRatio::Ratio3x4;
        let four = fit_sns_split_to_full_image(
            SnsSplitLayout::centered_max(SnsTarget::X, 4, image_size),
            ratio,
            image_size,
        );
        assert_eq!(four.group.height(), image_size[1] as f32);

        let three_geometry = four.with_count(3, image_size);
        let three = transition_sns_frame_ratio(four, three_geometry, ratio, ratio, image_size);
        assert_eq!(three.group.height(), image_size[1] as f32);
        assert!(three.group.width() < four.group.width());

        let four_geometry = three.with_count(4, image_size);
        let restored = transition_sns_frame_ratio(three, four_geometry, ratio, ratio, image_size);
        assert_eq!(
            [restored.group.width(), restored.group.height()],
            [four.group.width(), four.group.height()]
        );
        assert!((restored.group.min_x - four.group.min_x).abs() <= 1.0);
        assert!((restored.group.max_x - four.group.max_x).abs() <= 1.0);

        let mut repeated = restored;
        for _ in 0..20 {
            let three_geometry = repeated.with_count(3, image_size);
            let three =
                transition_sns_frame_ratio(repeated, three_geometry, ratio, ratio, image_size);
            let four_geometry = three.with_count(4, image_size);
            repeated = transition_sns_frame_ratio(three, four_geometry, ratio, ratio, image_size);
        }
        assert_eq!(repeated.group, restored.group);
    }

    #[test]
    fn fixed_square_high_seam_count_round_trip_is_stable() {
        let ratio = SnsFrameRatio::Ratio1x1;
        for image_size in [[1000, 300], [999, 301]] {
            let three = fit_sns_split_to_full_image(
                SnsSplitLayout::centered_max(SnsTarget::X, 3, image_size)
                    .with_seam_permille(100, image_size),
                ratio,
                image_size,
            );
            assert_eq!(three.group.height(), image_size[1] as f32);

            let mut repeated = three;
            let mut stable_four = None;
            for _ in 0..20 {
                let four_geometry = repeated.with_count(4, image_size);
                let four =
                    transition_sns_frame_ratio(repeated, four_geometry, ratio, ratio, image_size);
                let maximal_four = fit_sns_split_to_full_image(four_geometry, ratio, image_size);
                assert_eq!(
                    [four.group.width(), four.group.height()],
                    [maximal_four.group.width(), maximal_four.group.height()]
                );
                if let Some(stable_four) = stable_four {
                    assert_eq!(four.group, stable_four);
                } else {
                    stable_four = Some(four.group);
                }

                let three_geometry = four.with_count(3, image_size);
                repeated =
                    transition_sns_frame_ratio(four, three_geometry, ratio, ratio, image_size);
                assert_eq!(repeated.group, three.group);
            }
        }
    }

    #[test]
    fn stable_axis_room_matches_even_and_odd_pixel_centering() {
        assert_eq!(stable_axis_room(500.5, 1000), 1000);
        assert_eq!(stable_axis_room(499.5, 999), 999);
        assert_eq!(stable_axis_room(250.5, 1000), 501);
    }

    #[test]
    fn fixed_square_incremental_seam_round_trip_does_not_shrink() {
        let image_size = [1000, 300];
        let ratio = SnsFrameRatio::Ratio1x1;
        let initial = fit_sns_split_to_full_image(
            SnsSplitLayout::centered_max(SnsTarget::X, 3, image_size)
                .with_seam_permille(10, image_size),
            ratio,
            image_size,
        );
        let mut layout = initial;

        for seam_permille in 11..=100 {
            let geometry = layout.with_seam_permille(seam_permille, image_size);
            layout = transition_sns_frame_ratio(layout, geometry, ratio, ratio, image_size);
            assert_eq!(
                layout.group,
                fit_sns_split_to_full_image(geometry, ratio, image_size).group,
                "seam {seam_permille} must keep a maximally fitted crop"
            );
        }
        for seam_permille in (10..100).rev() {
            let geometry = layout.with_seam_permille(seam_permille, image_size);
            layout = transition_sns_frame_ratio(layout, geometry, ratio, ratio, image_size);
            assert_eq!(
                layout.group,
                fit_sns_split_to_full_image(geometry, ratio, image_size).group,
                "seam {seam_permille} must keep a maximally fitted crop"
            );
        }

        assert_eq!(layout.group, initial.group);
    }

    #[test]
    fn off_center_fixed_count_round_trip_stabilizes_after_integer_quantization() {
        let image_size = [1600, 269];
        let ratio = SnsFrameRatio::Ratio4x5;
        let initial = SnsSplitLayout {
            target: SnsTarget::X,
            count: 4,
            seam_permille: 89,
            group: CropRect {
                min_x: 488.0,
                min_y: 0.0,
                max_x: 1364.0,
                max_y: 256.0,
            },
        }
        .clamped(image_size);
        let center_cell = |layout: SnsSplitLayout| {
            [
                ((layout.group.min_x + layout.group.max_x) * 0.5).floor() as usize,
                ((layout.group.min_y + layout.group.max_y) * 0.5).floor() as usize,
            ]
        };
        let transition_count = |layout: SnsSplitLayout, count| {
            let geometry = layout.with_count(count, image_size);
            transition_sns_frame_ratio(layout, geometry, ratio, ratio, image_size)
        };

        let two = transition_count(initial, 2);
        let baseline = transition_count(two, 4);
        assert_eq!(center_cell(baseline), center_cell(initial));
        // The narrowest actual frame is 205px; its nearest 4:5 height is
        // 256px. Keep the full round-trip invariants below after this snap.
        assert_eq!(
            baseline
                .frames()
                .iter()
                .map(|frame| frame.width())
                .fold(f32::INFINITY, f32::min),
            205.0
        );
        assert_eq!(
            [baseline.group.width(), baseline.group.height()],
            [877.0, 256.0]
        );

        let mut repeated = baseline;
        for _ in 0..20 {
            let next_two = transition_count(repeated, 2);
            assert_eq!(next_two.group, two.group);
            repeated = transition_count(next_two, 4);
            assert_eq!(repeated.group, baseline.group);
            assert_eq!(center_cell(repeated), center_cell(initial));
        }
    }

    #[test]
    fn fit_to_full_image_is_exact_when_free_and_maximal_when_fixed() {
        let image_size = [832, 1216];
        let base = SnsSplitLayout::centered_max(SnsTarget::Instagram, 3, image_size);

        let free = fit_sns_split_to_full_image(base, SnsFrameRatio::Free, image_size);
        assert_eq!(free.group, CropRect::full(image_size[0], image_size[1]));

        let fixed = fit_sns_split_to_full_image(base, SnsFrameRatio::Ratio1x1, image_size);
        let expected_aspect = SnsFrameRatio::Ratio1x1
            .group_aspect(fixed.count, fixed.seam_permille)
            .unwrap();
        assert_eq!(fixed.group.width(), image_size[0] as f32);
        assert!((fixed.group.width() / fixed.group.height() - expected_aspect).abs() < 0.01);
        assert!(fixed.fits(image_size));

        let lower_boundary = fit_sns_split_to_full_image(base, SnsFrameRatio::Ratio3x4, image_size);
        let (_, _, frame_width, frame_height) =
            lower_boundary.frames()[0].pixel_bounds(image_size[0], image_size[1]);
        assert_eq!([frame_width, frame_height], [277, 369]);
        assert!(
            frame_width as u128 * 4 >= frame_height as u128 * 3,
            "integer snapping must not put the 3:4 preset below Instagram's lower boundary"
        );
    }

    #[test]
    fn fixed_presets_stay_inside_instagram_limit_after_integer_rounding() {
        let cases = [
            ([834, 1000], 3, SnsFrameRatio::Ratio3x4, [278, 370]),
            ([836, 1000], 3, SnsFrameRatio::Ratio3x4, [279, 370]),
            ([4, 3], 2, SnsFrameRatio::Ratio4x5, [2, 2]),
            (
                [12_582_916, 8_388_611],
                2,
                SnsFrameRatio::Ratio3x4,
                [6_291_458, 8_388_610],
            ),
        ];

        for (image_size, count, ratio, expected_frame_size) in cases {
            let layout = fit_sns_split_to_full_image(
                SnsSplitLayout::centered_max(SnsTarget::Instagram, count, image_size),
                ratio,
                image_size,
            );
            let (_, _, frame_width, frame_height) =
                layout.frames()[0].pixel_bounds(image_size[0], image_size[1]);

            assert_eq!([frame_width, frame_height], expected_frame_size);
            assert!(frame_width as u128 * 4 >= frame_height as u128 * 3);
            assert_eq!(sns_split_export_disabled_reason(layout, image_size), None);
        }
    }

    #[test]
    fn fixed_presets_pass_all_instagram_frames_for_every_count() {
        for count in crate::sns_split::MIN_COUNT..=crate::sns_split::MAX_COUNT {
            for ratio in [
                SnsFrameRatio::Ratio3x4,
                SnsFrameRatio::Ratio4x5,
                SnsFrameRatio::Ratio1x1,
            ] {
                for image_size in [
                    [836, 1000],
                    [832, 1216],
                    [1921, 1081],
                    [41, 100],
                    [1001, 37],
                ] {
                    let layout = fit_sns_split_to_full_image(
                        SnsSplitLayout::centered_max(SnsTarget::Instagram, count, image_size),
                        ratio,
                        image_size,
                    );
                    assert_eq!(
                        sns_split_export_disabled_reason(layout, image_size),
                        None,
                        "{image_size:?}, count={count}, {ratio:?}: {layout:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn fixed_frame_ratio_drag_preserves_aspect_and_p6_anchors_for_all_handles() {
        let image_size = [1000, 800];
        let base = SnsSplitLayout {
            target: SnsTarget::Instagram,
            count: 2,
            seam_permille: 0,
            group: CropRect {
                min_x: 200.0,
                min_y: 200.0,
                max_x: 600.0,
                max_y: 400.0,
            },
        }
        .clamped(image_size);
        let cases = [
            (CropHandle::North, 0.0, -50.0, 500.0),
            (CropHandle::South, 0.0, 50.0, 500.0),
            (CropHandle::West, -100.0, 0.0, 500.0),
            (CropHandle::East, 100.0, 0.0, 500.0),
            (CropHandle::NorthWest, -80.0, -20.0, 480.0),
            (CropHandle::NorthEast, 80.0, -20.0, 480.0),
            (CropHandle::SouthWest, -80.0, 20.0, 480.0),
            (CropHandle::SouthEast, 80.0, 20.0, 480.0),
        ];
        let base_center_x = (base.group.min_x + base.group.max_x) * 0.5;
        let base_center_y = (base.group.min_y + base.group.max_y) * 0.5;

        for (handle, delta_x, delta_y, expected_width) in cases {
            let next = drag_sns_split_layout(
                base,
                handle,
                delta_x,
                delta_y,
                image_size,
                SnsFrameRatio::Ratio1x1,
            );
            assert!(
                (next.group.width() / next.group.height() - 2.0).abs() < 0.001,
                "{handle:?} must preserve the two-frame group aspect: {:?}",
                next.group
            );
            assert_eq!(
                [next.group.width(), next.group.height()],
                [expected_width, expected_width / 2.0],
                "{handle:?} must apply both pointer axes through the fixed-aspect path"
            );
            assert!(next.fits(image_size), "{handle:?} must remain in bounds");

            let next_center_x = (next.group.min_x + next.group.max_x) * 0.5;
            let next_center_y = (next.group.min_y + next.group.max_y) * 0.5;
            match handle {
                CropHandle::North => {
                    assert_eq!(next.group.max_y, base.group.max_y);
                    assert_eq!(next_center_x, base_center_x);
                }
                CropHandle::South => {
                    assert_eq!(next.group.min_y, base.group.min_y);
                    assert_eq!(next_center_x, base_center_x);
                }
                CropHandle::West => {
                    assert_eq!(next.group.max_x, base.group.max_x);
                    assert_eq!(next_center_y, base_center_y);
                }
                CropHandle::East => {
                    assert_eq!(next.group.min_x, base.group.min_x);
                    assert_eq!(next_center_y, base_center_y);
                }
                CropHandle::NorthWest => {
                    assert_eq!(next.group.max_x, base.group.max_x);
                    assert_eq!(next.group.max_y, base.group.max_y);
                }
                CropHandle::NorthEast => {
                    assert_eq!(next.group.min_x, base.group.min_x);
                    assert_eq!(next.group.max_y, base.group.max_y);
                }
                CropHandle::SouthWest => {
                    assert_eq!(next.group.max_x, base.group.max_x);
                    assert_eq!(next.group.min_y, base.group.min_y);
                }
                CropHandle::SouthEast => {
                    assert_eq!(next.group.min_x, base.group.min_x);
                    assert_eq!(next.group.min_y, base.group.min_y);
                }
                CropHandle::Body => unreachable!(),
            }
        }
    }

    #[test]
    fn free_frame_ratio_keeps_independent_edge_dragging() {
        let image_size = [1000, 800];
        let base = SnsSplitLayout {
            target: SnsTarget::Instagram,
            count: 2,
            seam_permille: 0,
            group: CropRect {
                min_x: 200.0,
                min_y: 200.0,
                max_x: 600.0,
                max_y: 400.0,
            },
        }
        .clamped(image_size);

        let next = drag_sns_split_layout(
            base,
            CropHandle::East,
            80.0,
            50.0,
            image_size,
            SnsFrameRatio::Free,
        );

        assert_eq!(next.group.width(), 480.0);
        assert_eq!(next.group.height(), 200.0);
        assert_eq!(next.group.min_x, base.group.min_x);
    }

    #[test]
    fn panel_summary_reports_the_first_measured_frame_and_aspect() {
        let image_size = [832, 1216];
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 3, image_size)
            .with_seam_permille(0, image_size);
        let summary = SnsSplitPanelSummary::from_layout(layout, image_size);

        assert_eq!(summary.dimensions, "1 枚 277 x 1216 (0.23)");
        assert_eq!(summary.warning, None);
    }

    #[test]
    fn instagram_ratio_below_three_four_is_rejected() {
        let image_size = [598, 400];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 2, image_size);

        assert_eq!(
            sns_split_export_disabled_reason(layout, image_size),
            Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON)
        );
    }

    #[test]
    fn instagram_ratio_above_one_point_nine_one_is_rejected() {
        let image_size = [384, 100];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 2, image_size);

        assert_eq!(
            sns_split_export_disabled_reason(layout, image_size),
            Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON)
        );
    }

    #[test]
    fn instagram_three_four_boundary_is_allowed() {
        let image_size = [600, 400];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 2, image_size);

        assert_eq!(sns_split_export_disabled_reason(layout, image_size), None);
    }

    #[test]
    fn instagram_one_point_nine_one_boundary_is_allowed() {
        let image_size = [382, 100];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 2, image_size);

        assert_eq!(sns_split_export_disabled_reason(layout, image_size), None);
    }

    #[test]
    fn instagram_ratio_check_rejects_a_wider_middle_frame() {
        let image_size = [574, 100];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 3, image_size);
        let frames = layout.frames();

        assert_eq!(
            frames
                .iter()
                .map(|frame| frame.pixel_bounds(image_size[0], image_size[1]).2)
                .collect::<Vec<_>>(),
            vec![191, 192, 191]
        );
        assert_eq!(
            sns_split_export_disabled_reason(layout, image_size),
            Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON)
        );
    }

    #[test]
    fn instagram_ratio_check_rejects_a_narrower_middle_frame() {
        let image_size = [836, 372];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 3, image_size);
        let widths: Vec<_> = layout
            .frames()
            .iter()
            .map(|frame| frame.pixel_bounds(image_size[0], image_size[1]).2)
            .collect();
        assert_eq!(widths, [279, 278, 279]);
        assert_eq!(
            sns_split_export_disabled_reason(layout, image_size),
            Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON)
        );
    }

    #[test]
    fn x_allows_the_same_extreme_frame_ratios() {
        for image_size in [[598, 400], [384, 100]] {
            let layout = SnsSplitLayout::centered_max(SnsTarget::X, 2, image_size)
                .with_seam_permille(0, image_size);
            assert_eq!(
                sns_split_export_disabled_reason(layout, image_size),
                None,
                "X must remain the unrestricted escape path for {image_size:?}"
            );
        }
    }

    #[test]
    fn too_small_reason_keeps_priority_over_instagram_ratio() {
        let image_size = [3, 3];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 4, image_size);

        assert_eq!(
            sns_split_export_disabled_reason(layout, image_size),
            Some(SNS_SPLIT_TOO_SMALL_REASON)
        );
    }

    #[test]
    fn panel_summary_uses_the_shared_instagram_ratio_reason() {
        let image_size = [598, 400];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 2, image_size);
        let summary = SnsSplitPanelSummary::from_layout(layout, image_size);

        assert_eq!(summary.warning, Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON));
    }

    #[test]
    fn minimum_group_width_rejection_uses_the_shared_too_small_reason() {
        for target in SnsTarget::ALL {
            for width in [14, 15] {
                let image_size = [width, 1];
                let layout = SnsSplitLayout {
                    target,
                    count: 13,
                    seam_permille: 100,
                    group: CropRect::full(width, 1),
                }
                .clamped(image_size);
                let fits = width == 15;
                assert_eq!(layout.fits(image_size), fits);
                // Width 15 can place every frame, but some are 2x1: the
                // all-frame Instagram check must reject those wide frames.
                let expected_reason = if !fits {
                    Some(SNS_SPLIT_TOO_SMALL_REASON)
                } else if target == SnsTarget::Instagram {
                    Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON)
                } else {
                    None
                };
                assert_eq!(
                    sns_split_export_disabled_reason(layout, image_size),
                    expected_reason
                );
                assert_eq!(
                    SnsSplitPanelSummary::from_layout(layout, image_size).warning,
                    expected_reason
                );
            }
        }
    }

    #[test]
    fn panel_summary_blocks_export_when_frames_do_not_fit() {
        let image_size = [3, 3];
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 4, image_size);
        let summary = SnsSplitPanelSummary::from_layout(layout, image_size);

        assert!(summary.warning.is_some());
        assert!(summary.warning.unwrap().contains("書き出しには進めません"));
        assert_eq!(summary.dimensions, "1 枚 1 x 3 (0.33)");
    }

    #[test]
    fn execute_uses_the_shared_instagram_ratio_reason_and_keeps_the_mode() {
        let image_size = [598, 400];
        let layout = SnsSplitLayout::centered_max(SnsTarget::Instagram, 2, image_size);
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("instagram-ratio-not-loaded.png");
        app.items = vec![crate::grid_item::GridItem::Image(path)];
        app.fullscreen_idx = Some(0);
        app.fs_early_dims.insert(0, image_size);
        app.sns_split = Some(layout);

        let opened = app.execute_sns_split_export(&egui::Context::default(), 0);

        assert!(!opened);
        assert_eq!(app.sns_split, Some(layout));
        assert!(app.export_dialog.is_none());
        assert_eq!(
            app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
            Some(SNS_SPLIT_INSTAGRAM_RATIO_REASON)
        );
    }

    #[test]
    fn default_ctrl_e_uses_normal_export_guard_and_guides_to_panel_button() {
        let _key_input_guard = crate::key_input::lock_test_input();

        let image_size = [3, 3];
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 4, image_size);
        assert!(!layout.fits(image_size));
        let mut app = crate::app::setup_app_for_test();
        app.fullscreen_idx = Some(0);
        app.fs_early_dims.insert(0, image_size);
        app.sns_split = Some(layout);

        let ctx = egui::Context::default();
        let modifiers = egui::Modifiers::CTRL;
        ctx.begin_pass(egui::RawInput {
            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                .chain(vec![egui::Event::Key {
                    key: egui::Key::E,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }])
                .collect(),
            ..Default::default()
        });
        app.keyboard_owner_for_pass(&ctx);
        let _ = app.handle_sns_split_keys(&ctx, 0);
        assert!(
            !app.keymap.consume_action(&ctx, KeyAction::FsExport),
            "通常の Ctrl+E は SNS handler が export guard へ渡す"
        );
        let _ = ctx.end_pass().drop_without_applying_deltas();

        assert_eq!(app.sns_split, Some(layout));
        assert!(app.export_dialog.is_none());
        assert_eq!(
            app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
            Some(SNS_SPLIT_EXPORT_BUTTON_GUIDANCE)
        );
    }

    #[test]
    fn non_sns_export_guard_keeps_the_existing_edit_mode_message() {
        let mut app = crate::app::setup_app_for_test();
        app.export_crop_mode = true;

        app.open_export_dialog_for_current(&egui::Context::default(), 0);

        assert_eq!(
            app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
            Some("編集モードを閉じてからエクスポートしてください")
        );
        assert!(app.export_dialog.is_none());
    }

    #[test]
    fn execute_keeps_mode_when_export_snapshot_is_not_ready() {
        let image_size = [80, 120];
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 3, image_size);
        assert!(layout.fits(image_size));
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("not-loaded.png");
        app.items = vec![crate::grid_item::GridItem::Image(path)];
        app.fullscreen_idx = Some(0);
        app.fs_early_dims.insert(0, image_size);
        app.sns_split = Some(layout);

        let opened = app.execute_sns_split_export(&egui::Context::default(), 0);

        assert!(!opened);
        assert_eq!(app.sns_split, Some(layout));
        assert!(app.export_dialog.is_none());
    }

    #[test]
    fn export_preflight_exits_mode_if_rotation_changed_after_entry() {
        let image_size = [80, 120];
        let layout = SnsSplitLayout::centered_max(SnsTarget::X, 3, image_size);
        let mut app = crate::app::setup_app_for_test();
        app.fullscreen_idx = Some(0);
        app.sns_split = Some(layout);
        app.rotation_cache
            .insert(0, crate::rotation_db::Rotation::Cw180);

        let opened = app.execute_sns_split_export(&egui::Context::default(), 0);

        assert!(!opened);
        assert!(app.sns_split.is_none());
        assert!(app.export_dialog.is_none());
        assert_eq!(
            app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
            Some(SNS_SPLIT_ROTATION_DISABLED_REASON)
        );
    }

    #[test]
    fn custom_execute_shortcut_opens_numbered_single_page_export_from_spread() {
        let _key_input_guard = crate::key_input::lock_test_input();

        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let image_size = [80, 120];
        let left_path = app.tmp.path().join("sns-left.png");
        let right_path = app.tmp.path().join("sns-right.png");
        app.items = vec![
            crate::grid_item::GridItem::Image(left_path),
            crate::grid_item::GridItem::Image(right_path),
        ];
        app.visible_indices = vec![0, 1];
        app.thumbnails = vec![
            crate::grid_item::ThumbnailState::Pending,
            crate::grid_item::ThumbnailState::Pending,
        ];
        for (idx, color) in [(0, egui::Color32::RED), (1, egui::Color32::BLUE)] {
            let image = egui::ColorImage::filled(image_size, color);
            let texture = ctx.load_texture(
                format!("sns_split_export_{idx}"),
                image.clone(),
                egui::TextureOptions::LINEAR,
            );
            app.fs_cache.insert(
                idx,
                crate::fs_animation::FsCacheEntry::Static {
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex: texture,
                    pixels: std::sync::Arc::new(image),
                    source_dims: Some(image_size),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
        }
        app.fullscreen_idx = Some(0);
        app.spread_mode = crate::settings::SpreadMode::Ltr;
        app.settings.sns_split_target = Some(SnsTarget::X.stable_key().to_string());
        app.settings.sns_split_count = 3;
        let original_selection = [false, true, false, true, false];
        app.settings.export_batch_selection = original_selection;
        app.keymap = crate::keymap::Keymap::from_ini_str("[SnsSplit]\nSnsSplitExecute = F13\n");

        assert!(app.enter_sns_split_mode(0).is_ok());
        let expected_frames = app.sns_split.expect("SNS 分割が開始していない").frames();
        assert_eq!(expected_frames.len(), 3);
        assert_eq!(app.spread_mode, crate::settings::SpreadMode::Single);
        assert!(app.sns_split_spread_ctx.is_some());

        let modifiers = egui::Modifiers::NONE;
        ctx.begin_pass(egui::RawInput {
            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                .chain(vec![egui::Event::Key {
                    key: egui::Key::F13,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }])
                .collect(),
            ..Default::default()
        });
        app.keyboard_owner_for_pass(&ctx);
        let _ = app.handle_sns_split_keys(&ctx, 0);
        assert!(
            !app.keymap.consume_action(&ctx, KeyAction::SnsSplitExecute),
            "利用者が割り当てた SNS 分割実行キーは handler が消費する"
        );
        let _ = ctx.end_pass().drop_without_applying_deltas();

        assert!(app.sns_split.is_none());
        assert!(app.sns_split_spread_ctx.is_none());
        assert_eq!(app.spread_mode, crate::settings::SpreadMode::Ltr);
        let state = app.export_dialog.take().expect("export dialog should open");
        // 分割の書き出しは投稿用なので、既定で長辺を抑える (通常書き出しの既定は不変)。
        assert_eq!(
            state.scale,
            crate::export_dialog::ExportScale::LongEdge(
                crate::export_dialog::ExportScale::DEFAULT_LONG_EDGE
            )
        );
        assert_eq!(state.sns_split_frames, expected_frames);
        assert_eq!(state.selection, original_selection);
        match state.composite {
            crate::export_dialog::ExportComposite::Single(page) => {
                assert_eq!(page.predicted_size, image_size);
                assert!(matches!(
                    page.source,
                    crate::books::CompositeSource::File { ref path }
                        if path == &app.tmp.path().join("sns-left.png")
                ));
            }
            crate::export_dialog::ExportComposite::Spread { .. }
            | crate::export_dialog::ExportComposite::PlaneView(_) => {
                panic!("SNS 分割は編集対象の単ページだけを worker 合成へ渡す")
            }
        }
    }
}

#[cfg(test)]
mod panel_slider_g_tests {
    use super::*;
    use crate::ui_helpers::panel_slider::{
        begin_panel_slider_recording, take_panel_slider_records,
    };
    use egui_kittest::kittest::Queryable;

    #[test]
    fn panel_slider_g_sns_count_retains_hidden_editor_and_stable_identity() {
        let mut app = crate::app::setup_app_for_test();
        app.sns_split = Some(SnsSplitLayout::centered_max(SnsTarget::X, 3, [832, 1216]));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(400.0, 1000.0))
            .build_ui_state(
                |ui, state: &mut (crate::app::AppTestEnvForTest, bool, Option<egui::Id>)| {
                    begin_panel_slider_recording();
                    if state.1 {
                        ui.label("Conditional status");
                    }
                    state.0.draw_sns_split_controls(ui, [832, 1216], None);
                    let records = take_panel_slider_records();
                    let count = records.iter().find(|r| r.label == "枚数").unwrap();
                    assert!(count.reset_to.is_none());
                    if let Some(id) = state.2 {
                        assert_eq!(id, count.id);
                    }
                    state.2 = Some(count.id);
                },
                (app, false, None),
            );
        harness.run_steps(3);
        harness.state_mut().1 = true;
        harness.run_steps(2);
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::SpinButton, "枚数")
                .is_none()
        );
        // Released behavior has a rail and a separate count label, with no numeric editor.
        harness.get_by_role_and_label(egui::accesskit::Role::Slider, "枚数");
    }
}
