//! 最後段 crop preview / export crop のページ単位設定。
//!
//! Crop は補正レイヤーや隠蔽加工の内部画像サイズを変えず、表示・コピー・書き出しの
//! 最後にだけ source image coordinate の矩形で切り出す。
//!
//! 矩形は、それを作成したラスタの `source_size` と組にして保存する。同じ PDF ページの
//! 再レンダや AI アップスケールで手元のラスタ寸法が変わっても、適用時はこの基準寸法から
//! 対象ラスタへ変換し、選択領域の意味を維持する。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct CropRect {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CropAspectMode {
    #[default]
    Free,
    Keep,
    Square,
    Ratio4x3,
    Ratio3x4,
    /// 4:5。SNS フィードの縦長投稿でよく使われる。
    Ratio4x5,
    Ratio16x9,
    /// 1.91:1。SNS の横長フィード / リンクカードでよく使われる。
    Ratio191x100,
    Ratio9x16,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct CropSettings {
    pub rect: CropRect,
    #[serde(default)]
    pub aspect_mode: CropAspectMode,
    /// `rect` を作成したラスタのピクセル寸法。
    ///
    /// v2.13.0 以前の DB / sidecar / metadata transfer には存在しないため、`None` は
    /// legacy 行を表す。最初に利用可能なラスタ寸法を採用した時点で書き戻す。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_size: Option<[usize; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropHandle {
    Body,
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

impl CropAspectMode {
    /// ドロップダウン表示順。自由 / 現在比率 のあと、固定比率は横長 → 縦長の順に並べる
    /// (1.91:1 → 16:9 → 4:3 → 1:1 → 4:5 → 3:4 → 9:16)。
    pub const ALL: [Self; 9] = [
        Self::Free,
        Self::Keep,
        Self::Ratio191x100,
        Self::Ratio16x9,
        Self::Ratio4x3,
        Self::Square,
        Self::Ratio4x5,
        Self::Ratio3x4,
        Self::Ratio9x16,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "自由",
            Self::Keep => "現在比率",
            Self::Square => "1:1",
            Self::Ratio4x3 => "4:3",
            Self::Ratio3x4 => "3:4",
            Self::Ratio4x5 => "4:5 (SNS縦長)",
            Self::Ratio16x9 => "16:9",
            Self::Ratio191x100 => "1.91:1 (SNS横長)",
            Self::Ratio9x16 => "9:16",
        }
    }

    pub fn stable_key(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Keep => "keep",
            Self::Square => "square",
            Self::Ratio4x3 => "4x3",
            Self::Ratio3x4 => "3x4",
            Self::Ratio4x5 => "4x5",
            Self::Ratio16x9 => "16x9",
            Self::Ratio191x100 => "191x100",
            Self::Ratio9x16 => "9x16",
        }
    }

    pub fn from_stable_key(key: &str) -> Self {
        Self::from_stable_key_checked(key).unwrap_or(Self::Free)
    }

    fn from_stable_key_checked(key: &str) -> Option<Self> {
        match key {
            "free" => Some(Self::Free),
            "keep" => Some(Self::Keep),
            "square" => Some(Self::Square),
            "4x3" => Some(Self::Ratio4x3),
            "3x4" => Some(Self::Ratio3x4),
            "4x5" => Some(Self::Ratio4x5),
            "16x9" => Some(Self::Ratio16x9),
            "191x100" => Some(Self::Ratio191x100),
            "9x16" => Some(Self::Ratio9x16),
            _ => None,
        }
    }

    pub fn aspect_ratio(self) -> Option<f32> {
        match self {
            Self::Free | Self::Keep => None,
            Self::Square => Some(1.0),
            Self::Ratio4x3 => Some(4.0 / 3.0),
            Self::Ratio3x4 => Some(3.0 / 4.0),
            Self::Ratio4x5 => Some(4.0 / 5.0),
            Self::Ratio16x9 => Some(16.0 / 9.0),
            Self::Ratio191x100 => Some(1.91),
            Self::Ratio9x16 => Some(9.0 / 16.0),
        }
    }
}

impl CropRect {
    pub fn full(width: usize, height: usize) -> Self {
        Self {
            min_x: 0.0,
            min_y: 0.0,
            max_x: width.max(1) as f32,
            max_y: height.max(1) as f32,
        }
    }

    pub fn width(self) -> f32 {
        (self.max_x - self.min_x).max(1.0)
    }

    pub fn height(self) -> f32 {
        (self.max_y - self.min_y).max(1.0)
    }

    pub fn is_full(self, width: usize, height: usize) -> bool {
        let full = Self::full(width, height);
        let crop = self.sanitized(width, height);
        (crop.min_x - full.min_x).abs() < 0.5
            && (crop.min_y - full.min_y).abs() < 0.5
            && (crop.max_x - full.max_x).abs() < 0.5
            && (crop.max_y - full.max_y).abs() < 0.5
    }

    pub fn sanitized(self, width: usize, height: usize) -> Self {
        let max_w = width.max(1) as f32;
        let max_h = height.max(1) as f32;
        let mut min_x = self.min_x.min(self.max_x).clamp(0.0, max_w - 1.0);
        let mut min_y = self.min_y.min(self.max_y).clamp(0.0, max_h - 1.0);
        let mut max_x = self.max_x.max(self.min_x).clamp(1.0, max_w);
        let mut max_y = self.max_y.max(self.min_y).clamp(1.0, max_h);
        if max_x - min_x < 1.0 {
            if max_x >= max_w {
                min_x = (max_w - 1.0).max(0.0);
                max_x = max_w;
            } else {
                max_x = (min_x + 1.0).min(max_w);
            }
        }
        if max_y - min_y < 1.0 {
            if max_y >= max_h {
                min_y = (max_h - 1.0).max(0.0);
                max_y = max_h;
            } else {
                max_y = (min_y + 1.0).min(max_h);
            }
        }
        Self {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    pub fn fit_to_aspect_around_center(
        self,
        aspect_ratio: f32,
        width: usize,
        height: usize,
    ) -> Self {
        let ratio = aspect_ratio.max(0.01);
        let max_w = width.max(1) as f32;
        let max_h = height.max(1) as f32;
        let base = self.sanitized(width, height);
        let center = [
            (base.min_x + base.max_x) * 0.5,
            (base.min_y + base.max_y) * 0.5,
        ];
        let mut crop_w = base.width().min(max_w);
        let mut crop_h = base.height().min(max_h);
        if crop_w / crop_h > ratio {
            crop_w = crop_h * ratio;
        } else {
            crop_h = crop_w / ratio;
        }
        if crop_w > max_w {
            crop_w = max_w;
            crop_h = (crop_w / ratio).min(max_h);
        }
        if crop_h > max_h {
            crop_h = max_h;
            crop_w = (crop_h * ratio).min(max_w);
        }
        let min_x = (center[0] - crop_w * 0.5).clamp(0.0, max_w - crop_w);
        let min_y = (center[1] - crop_h * 0.5).clamp(0.0, max_h - crop_h);
        Self {
            min_x,
            min_y,
            max_x: min_x + crop_w,
            max_y: min_y + crop_h,
        }
        .sanitized(width, height)
    }

    pub fn pixel_bounds(self, width: usize, height: usize) -> (usize, usize, usize, usize) {
        let crop = self.sanitized(width, height);
        let x0 = crop
            .min_x
            .floor()
            .clamp(0.0, width.saturating_sub(1) as f32) as usize;
        let y0 = crop
            .min_y
            .floor()
            .clamp(0.0, height.saturating_sub(1) as f32) as usize;
        let x1 = crop.max_x.ceil().clamp(1.0, width.max(1) as f32) as usize;
        let y1 = crop.max_y.ceil().clamp(1.0, height.max(1) as f32) as usize;
        (x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
    }

    pub fn to_screen_rect(self, image_rect: egui::Rect, width: usize, height: usize) -> egui::Rect {
        let crop = self.sanitized(width, height);
        let w = width.max(1) as f32;
        let h = height.max(1) as f32;
        egui::Rect::from_min_max(
            egui::pos2(
                image_rect.left() + image_rect.width() * crop.min_x / w,
                image_rect.top() + image_rect.height() * crop.min_y / h,
            ),
            egui::pos2(
                image_rect.left() + image_rect.width() * crop.max_x / w,
                image_rect.top() + image_rect.height() * crop.max_y / h,
            ),
        )
    }

    pub fn dragged(
        self,
        handle: CropHandle,
        delta_x: f32,
        delta_y: f32,
        width: usize,
        height: usize,
        aspect_ratio: Option<f32>,
    ) -> Self {
        if handle != CropHandle::Body
            && let Some(ratio) = aspect_ratio
        {
            return self.dragged_with_aspect(handle, delta_x, delta_y, width, height, ratio);
        }

        let mut next = self;
        match handle {
            CropHandle::Body => {
                let max_w = width.max(1) as f32;
                let max_h = height.max(1) as f32;
                let crop_w = next.width().min(max_w);
                let crop_h = next.height().min(max_h);
                next.min_x = (self.min_x + delta_x).clamp(0.0, max_w - crop_w);
                next.min_y = (self.min_y + delta_y).clamp(0.0, max_h - crop_h);
                next.max_x = next.min_x + crop_w;
                next.max_y = next.min_y + crop_h;
                return next.sanitized(width, height);
            }
            CropHandle::North => next.min_y += delta_y,
            CropHandle::South => next.max_y += delta_y,
            CropHandle::West => next.min_x += delta_x,
            CropHandle::East => next.max_x += delta_x,
            CropHandle::NorthWest => {
                next.min_x += delta_x;
                next.min_y += delta_y;
            }
            CropHandle::NorthEast => {
                next.max_x += delta_x;
                next.min_y += delta_y;
            }
            CropHandle::SouthWest => {
                next.min_x += delta_x;
                next.max_y += delta_y;
            }
            CropHandle::SouthEast => {
                next.max_x += delta_x;
                next.max_y += delta_y;
            }
        }
        next.sanitized(width, height)
    }

    fn dragged_with_aspect(
        self,
        handle: CropHandle,
        delta_x: f32,
        delta_y: f32,
        width: usize,
        height: usize,
        aspect_ratio: f32,
    ) -> Self {
        debug_assert_ne!(handle, CropHandle::Body);

        let max_w = width.max(1) as f32;
        let max_h = height.max(1) as f32;
        let ratio = aspect_ratio.max(0.01);
        let base = self.sanitized(width, height);
        let (desired_width, available_width) =
            aspect_drag_widths(base, handle, delta_x, delta_y, max_w, max_h, ratio);

        // A ratio-locked rectangle needs width >= 1 and height = width / ratio >= 1.
        // If even that cannot fit around the fixed anchor (possible only for tiny or
        // otherwise infeasible inputs), keep the existing sanitized rectangle rather
        // than moving the anchor or returning a sub-pixel crop.
        let min_width = ratio.max(1.0);
        if available_width < min_width {
            return base;
        }
        let crop_width = desired_width.max(min_width).min(available_width);
        let crop_height = crop_width / ratio;

        anchored_aspect_rect(base, handle, crop_width, crop_height).sanitized(width, height)
    }
}

fn aspect_drag_widths(
    base: CropRect,
    handle: CropHandle,
    delta_x: f32,
    delta_y: f32,
    max_w: f32,
    max_h: f32,
    ratio: f32,
) -> (f32, f32) {
    let center_x = (base.min_x + base.max_x) * 0.5;
    let center_y = (base.min_y + base.max_y) * 0.5;
    let centered_width_room = 2.0 * center_x.min(max_w - center_x);
    let centered_height_room = 2.0 * center_y.min(max_h - center_y);

    match handle {
        CropHandle::North => (
            (base.height() - delta_y) * ratio,
            (base.max_y * ratio).min(centered_width_room),
        ),
        CropHandle::South => (
            (base.height() + delta_y) * ratio,
            ((max_h - base.min_y) * ratio).min(centered_width_room),
        ),
        CropHandle::West => (
            base.width() - delta_x,
            base.max_x.min(centered_height_room * ratio),
        ),
        CropHandle::East => (
            base.width() + delta_x,
            (max_w - base.min_x).min(centered_height_room * ratio),
        ),
        // A corner takes the larger of the width implied by each pointer axis.
        // The constrained corner therefore follows both axes without moving its
        // opposite anchor; dragging inward shrinks once both axes ask it to.
        CropHandle::NorthWest => (
            (base.width() - delta_x).max((base.height() - delta_y) * ratio),
            base.max_x.min(base.max_y * ratio),
        ),
        CropHandle::NorthEast => (
            (base.width() + delta_x).max((base.height() - delta_y) * ratio),
            (max_w - base.min_x).min(base.max_y * ratio),
        ),
        CropHandle::SouthWest => (
            (base.width() - delta_x).max((base.height() + delta_y) * ratio),
            base.max_x.min((max_h - base.min_y) * ratio),
        ),
        CropHandle::SouthEast => (
            (base.width() + delta_x).max((base.height() + delta_y) * ratio),
            (max_w - base.min_x).min((max_h - base.min_y) * ratio),
        ),
        CropHandle::Body => unreachable!(),
    }
}

fn anchored_aspect_rect(
    base: CropRect,
    handle: CropHandle,
    crop_width: f32,
    crop_height: f32,
) -> CropRect {
    let center_x = (base.min_x + base.max_x) * 0.5;
    let center_y = (base.min_y + base.max_y) * 0.5;
    match handle {
        CropHandle::North => CropRect {
            min_x: center_x - crop_width * 0.5,
            min_y: base.max_y - crop_height,
            max_x: center_x + crop_width * 0.5,
            max_y: base.max_y,
        },
        CropHandle::South => CropRect {
            min_x: center_x - crop_width * 0.5,
            min_y: base.min_y,
            max_x: center_x + crop_width * 0.5,
            max_y: base.min_y + crop_height,
        },
        CropHandle::West => CropRect {
            min_x: base.max_x - crop_width,
            min_y: center_y - crop_height * 0.5,
            max_x: base.max_x,
            max_y: center_y + crop_height * 0.5,
        },
        CropHandle::East => CropRect {
            min_x: base.min_x,
            min_y: center_y - crop_height * 0.5,
            max_x: base.min_x + crop_width,
            max_y: center_y + crop_height * 0.5,
        },
        CropHandle::NorthWest => CropRect {
            min_x: base.max_x - crop_width,
            min_y: base.max_y - crop_height,
            max_x: base.max_x,
            max_y: base.max_y,
        },
        CropHandle::NorthEast => CropRect {
            min_x: base.min_x,
            min_y: base.max_y - crop_height,
            max_x: base.min_x + crop_width,
            max_y: base.max_y,
        },
        CropHandle::SouthWest => CropRect {
            min_x: base.max_x - crop_width,
            min_y: base.min_y,
            max_x: base.max_x,
            max_y: base.min_y + crop_height,
        },
        CropHandle::SouthEast => CropRect {
            min_x: base.min_x,
            min_y: base.min_y,
            max_x: base.min_x + crop_width,
            max_y: base.min_y + crop_height,
        },
        CropHandle::Body => unreachable!(),
    }
}

impl CropSettings {
    pub fn authored(rect: CropRect, aspect_mode: CropAspectMode, source_size: [usize; 2]) -> Self {
        let source_size = valid_size_or_one(source_size);
        Self {
            rect,
            aspect_mode,
            source_size: Some(source_size),
        }
        .sanitized(source_size[0], source_size[1])
    }

    /// legacy 設定へ最初の利用可能ラスタ寸法を採用する。既に有効な基準寸法があれば保つ。
    ///
    /// **矩形が収まらない寸法は採用しない。** 保存済みの矩形が `fallback_size` からはみ出す
    /// なら、その寸法は矩形を作ったラスタではないと確定できる (作成時に必ず clamp される
    /// ため)。ここで採用すると `sanitized` が矩形を切り落とし、それを永続化した時点で
    /// 元の選択領域が復元不能になる。PDF は低解像度ラスタが先に届いてから 4 倍の再レンダが
    /// 来るので、この順序は普通に起きる。採用を見送った設定は legacy のまま残り、次に
    /// 十分な大きさのラスタが来たときに採用される。
    pub fn with_legacy_source_size(self, fallback_size: [usize; 2]) -> Self {
        if self.valid_source_size().is_some() {
            return self;
        }
        let fallback_size = valid_size_or_one(fallback_size);
        if !self.rect_fits_within(fallback_size) {
            return self;
        }
        Self {
            rect: self.rect.sanitized(fallback_size[0], fallback_size[1]),
            aspect_mode: self.aspect_mode,
            source_size: Some(fallback_size),
        }
    }

    /// `rect` が `size` のラスタに収まるか (= その寸法が作成時の基準であり得るか)。
    fn rect_fits_within(self, size: [usize; 2]) -> bool {
        let [width, height] = valid_size_or_one(size);
        // 作成時は `sanitized` を通っているので、基準ラスタなら 0.5px の丸め以内に収まる。
        self.rect.max_x <= width as f32 + 0.5 && self.rect.max_y <= height as f32 + 0.5
    }

    pub fn valid_source_size(self) -> Option<[usize; 2]> {
        self.source_size.filter(|[width, height]| {
            *width > 0
                && *height > 0
                && i64::try_from(*width).is_ok()
                && i64::try_from(*height).is_ok()
        })
    }

    /// 保存済みの基準寸法から `target_size` のピクセル座標へ変換する。
    ///
    /// 戻り値も target 座標の自己記述設定なので、そのまま別ページへの貼り付け結果として
    /// 永続化できる。legacy 設定は target を最初の基準とみなす。
    pub fn scaled_to(self, target_size: [usize; 2]) -> Self {
        let target_size = valid_size_or_one(target_size);
        let source = self.with_legacy_source_size(target_size);
        let [source_w, source_h] = source.valid_source_size().unwrap_or(target_size);
        let source_rect = source.rect.sanitized(source_w, source_h);
        let sx = target_size[0] as f32 / source_w as f32;
        let sy = target_size[1] as f32 / source_h as f32;
        Self {
            rect: CropRect {
                min_x: source_rect.min_x * sx,
                min_y: source_rect.min_y * sy,
                max_x: source_rect.max_x * sx,
                max_y: source_rect.max_y * sy,
            }
            .sanitized(target_size[0], target_size[1]),
            aspect_mode: source.aspect_mode,
            source_size: Some(target_size),
        }
    }

    pub fn sanitized(self, width: usize, height: usize) -> Self {
        Self {
            rect: self.rect.sanitized(width, height),
            aspect_mode: self.aspect_mode,
            source_size: self.source_size,
        }
    }

    pub fn is_full(self, width: usize, height: usize) -> bool {
        self.rect.is_full(width, height)
    }
}

fn valid_size_or_one([width, height]: [usize; 2]) -> [usize; 2] {
    [width.max(1), height.max(1)]
}

pub fn crop_from_xywh_inputs(
    x: i32,
    y: i32,
    crop_w: i32,
    crop_h: i32,
    width: usize,
    height: usize,
    aspect_ratio: Option<f32>,
    prefer_height: bool,
) -> CropRect {
    let mut x = x.clamp(0, width.saturating_sub(1) as i32);
    let mut y = y.clamp(0, height.saturating_sub(1) as i32);
    let mut crop_w = crop_w.max(1).min(width.max(1) as i32);
    let mut crop_h = crop_h.max(1).min(height.max(1) as i32);
    if let Some(ratio) = aspect_ratio {
        let ratio = ratio.max(0.01);
        if prefer_height {
            crop_w = ((crop_h as f32 * ratio).round() as i32).max(1);
            if crop_w > width as i32 {
                crop_w = width as i32;
                crop_h = ((crop_w as f32 / ratio).round() as i32).max(1);
            }
        } else {
            crop_h = ((crop_w as f32 / ratio).round() as i32).max(1);
            if crop_h > height as i32 {
                crop_h = height as i32;
                crop_w = ((crop_h as f32 * ratio).round() as i32).max(1);
            }
        }
    }
    crop_w = crop_w.min(width.max(1) as i32);
    crop_h = crop_h.min(height.max(1) as i32);
    if x + crop_w > width as i32 {
        x = width as i32 - crop_w;
    }
    if y + crop_h > height as i32 {
        y = height as i32 - crop_h;
    }
    CropRect {
        min_x: x.max(0) as f32,
        min_y: y.max(0) as f32,
        max_x: (x + crop_w).max(1) as f32,
        max_y: (y + crop_h).max(1) as f32,
    }
    .sanitized(width, height)
}

/// Build a crop from the pressed point and the current pointer.
///
/// **`a` is the point the user pressed and it stays where it is**, ratio or no ratio.
/// This used to fit the two-point rectangle to the ratio *around its centre*, which moved
/// the pressed point out from under the cursor as soon as a ratio was locked, while
/// dragging an existing handle kept its opposite corner still. One gesture, two answers.
fn crop_from_points_with_aspect(
    a: [f32; 2],
    b: [f32; 2],
    width: usize,
    height: usize,
    aspect_ratio: f32,
) -> CropRect {
    let ratio = aspect_ratio.max(0.01);
    let max_w = width.max(1) as f32;
    let max_h = height.max(1) as f32;
    let anchor_x = a[0].clamp(0.0, max_w);
    let anchor_y = a[1].clamp(0.0, max_h);

    // The box lives in the pointer's quadrant, exactly as the unconstrained rectangle
    // does; a tie grows the same way `min`/`max` resolves it there. Which side it grows
    // on is also what decides how much room is left before the image edge.
    let grow_right = b[0] >= a[0];
    let grow_down = b[1] >= a[1];
    let room_x = if grow_right {
        max_w - anchor_x
    } else {
        anchor_x
    };
    let room_y = if grow_down {
        max_h - anchor_y
    } else {
        anchor_y
    };

    // The corner follows both axes and takes the larger width the two imply, the same rule
    // `aspect_drag_widths` uses for a corner handle.
    let desired_width = (b[0] - a[0]).abs().max((b[1] - a[1]).abs() * ratio);
    let available_width = room_x.min(room_y * ratio);
    // A ratio-locked rectangle needs width >= 1 and height = width / ratio >= 1.
    let min_width = ratio.max(1.0);
    let crop_width = desired_width.clamp(min_width, available_width.max(min_width));
    let crop_height = crop_width / ratio;

    // Pressing on the very edge and dragging off the image leaves less room than the
    // smallest legal rectangle. `sanitized` then pulls the box back inside, which is the
    // one case where the anchor moves -- there is nowhere else for it to go.
    let min_x = if grow_right {
        anchor_x
    } else {
        anchor_x - crop_width
    };
    let min_y = if grow_down {
        anchor_y
    } else {
        anchor_y - crop_height
    };
    CropRect {
        min_x,
        min_y,
        max_x: min_x + crop_width,
        max_y: min_y + crop_height,
    }
    .sanitized(width, height)
}

pub fn crop_from_points(
    a: [f32; 2],
    b: [f32; 2],
    width: usize,
    height: usize,
    aspect_ratio: Option<f32>,
) -> CropRect {
    if let Some(ratio) = aspect_ratio {
        return crop_from_points_with_aspect(a, b, width, height, ratio);
    }
    CropRect {
        min_x: a[0].min(b[0]),
        min_y: a[1].min(b[1]),
        max_x: a[0].max(b[0]),
        max_y: a[1].max(b[1]),
    }
    .sanitized(width, height)
}

pub fn crop_color_image(
    src: &egui::ColorImage,
    rect: CropRect,
) -> Result<egui::ColorImage, String> {
    let [width, height] = src.resolution();
    if width == 0 || height == 0 || src.pixels().len() != width * height {
        return Err("crop source image size is invalid".to_string());
    }
    let (x0, y0, crop_w, crop_h) = rect.pixel_bounds(width, height);
    let mut out = Vec::with_capacity(crop_w * crop_h);
    for y in y0..y0 + crop_h {
        let start = y * width + x0;
        out.extend_from_slice(&src.pixels()[start..start + crop_w]);
    }
    Ok(egui::ColorImage::new([crop_w, crop_h], out))
}

pub fn crop_mask(mask: &[bool], width: usize, height: usize, rect: CropRect) -> Option<Vec<bool>> {
    if width == 0 || height == 0 || mask.len() != width.checked_mul(height)? {
        return None;
    }
    let (x0, y0, crop_w, crop_h) = rect.pixel_bounds(width, height);
    let mut out = Vec::with_capacity(crop_w * crop_h);
    for y in y0..y0 + crop_h {
        let start = y * width + x0;
        out.extend_from_slice(&mask[start..start + crop_w]);
    }
    Some(out)
}

pub struct CropDb {
    conn: rusqlite::Connection,
}

impl CropDb {
    pub fn open() -> Result<Self, rusqlite::Error> {
        Self::open_at(&Self::db_path())
    }

    pub fn open_at(path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut conn = rusqlite::Connection::open(path)?;
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS export_crop_pages (
                page_path   TEXT PRIMARY KEY,
                min_x       REAL NOT NULL,
                min_y       REAL NOT NULL,
                max_x       REAL NOT NULL,
                max_y       REAL NOT NULL,
                aspect_mode TEXT NOT NULL DEFAULT 'free',
                source_width  INTEGER,
                source_height INTEGER,
                updated_at  INTEGER NOT NULL DEFAULT (unixepoch())
             );",
        )?;
        let columns = {
            let mut stmt = tx.prepare("PRAGMA table_info(export_crop_pages)")?;
            let rows = stmt.query_map([], |row| {
                let name: String = row.get(1)?;
                Ok(name)
            })?;
            let mut columns = HashSet::new();
            for name in rows {
                columns.insert(name?);
            }
            columns
        };
        // v2.13.0 以前のリリース済み schema は基準寸法を持たない。既存行は NULL のまま
        // 保持し、最初に利用可能なラスタを採用する遅延 migration へ渡す。
        if !columns.contains("source_width") {
            tx.execute(
                "ALTER TABLE export_crop_pages ADD COLUMN source_width INTEGER",
                [],
            )?;
        }
        if !columns.contains("source_height") {
            tx.execute(
                "ALTER TABLE export_crop_pages ADD COLUMN source_height INTEGER",
                [],
            )?;
        }
        tx.commit()?;
        Ok(Self { conn })
    }

    pub fn open_readonly(path: &Path) -> Result<Self, rusqlite::Error> {
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_URI
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(750))?;
        Ok(Self { conn })
    }

    pub fn db_path() -> PathBuf {
        crate::data_dir::get().join("export_crop.db")
    }

    pub fn get(&self, page_key: &str) -> Option<CropSettings> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT min_x, min_y, max_x, max_y, aspect_mode,
                        source_width, source_height
                 FROM export_crop_pages WHERE page_path = ?1",
            )
            .ok()?;
        stmt.query_row([page_key], |row| {
            let aspect: String = row.get(4)?;
            Ok(CropSettings {
                rect: CropRect {
                    min_x: row.get::<_, f32>(0)?,
                    min_y: row.get::<_, f32>(1)?,
                    max_x: row.get::<_, f32>(2)?,
                    max_y: row.get::<_, f32>(3)?,
                },
                aspect_mode: CropAspectMode::from_stable_key(&aspect),
                source_size: read_source_size(row, 5, 6)?,
            })
        })
        .ok()
    }

    pub(crate) fn get_checked(&self, page_key: &str) -> Result<Option<CropSettings>, String> {
        use rusqlite::OptionalExtension as _;
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT min_x, min_y, max_x, max_y, aspect_mode,
                        source_width, source_height
                 FROM export_crop_pages WHERE page_path = ?1",
            )
            .map_err(|error| error.to_string())?;
        stmt.query_row([page_key], |row| {
            let aspect: String = row.get(4)?;
            Ok(CropSettings {
                rect: CropRect {
                    min_x: row.get::<_, f32>(0)?,
                    min_y: row.get::<_, f32>(1)?,
                    max_x: row.get::<_, f32>(2)?,
                    max_y: row.get::<_, f32>(3)?,
                },
                aspect_mode: CropAspectMode::from_stable_key(&aspect),
                source_size: read_source_size(row, 5, 6)?,
            })
        })
        .optional()
        .map_err(|error| error.to_string())
    }

    /// 部分リセットで未選択行を再保存するための strict reader。
    ///
    /// 通常表示は将来版の未知キーを従来どおり Free として読める一方、bulk がそれを
    /// Free へ書き戻して不可逆に丸めないよう、未知キーだけは明示的な失敗にする。
    pub(crate) fn get_checked_strict(
        &self,
        page_key: &str,
    ) -> Result<Option<CropSettings>, String> {
        use rusqlite::OptionalExtension as _;
        type RawCropRow = (f32, f32, f32, f32, String, Option<i64>, Option<i64>);
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT min_x, min_y, max_x, max_y, aspect_mode,
                        source_width, source_height
                 FROM export_crop_pages WHERE page_path = ?1",
            )
            .map_err(|error| error.to_string())?;
        let raw: Option<RawCropRow> = stmt
            .query_row([page_key], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .optional()
            .map_err(|error| error.to_string())?;
        let Some((min_x, min_y, max_x, max_y, aspect, source_width, source_height)) = raw else {
            return Ok(None);
        };
        let aspect_mode = CropAspectMode::from_stable_key_checked(&aspect)
            .ok_or_else(|| format!("切り取りDBの比率キーが不明です: {aspect}"))?;
        let source_size = match (source_width, source_height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => {
                match (usize::try_from(width), usize::try_from(height)) {
                    (Ok(width), Ok(height)) => Some([width, height]),
                    _ => None,
                }
            }
            _ => None,
        };
        Ok(Some(CropSettings {
            rect: CropRect {
                min_x,
                min_y,
                max_x,
                max_y,
            },
            aspect_mode,
            source_size,
        }))
    }

    pub fn set(&self, page_key: &str, settings: CropSettings) -> Result<(), rusqlite::Error> {
        let _page_edit_write =
            crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(page_key);
        self.conn.execute(
            "INSERT INTO export_crop_pages
                (page_path, min_x, min_y, max_x, max_y, aspect_mode,
                 source_width, source_height, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, unixepoch())
             ON CONFLICT(page_path) DO UPDATE SET
                min_x = ?2,
                min_y = ?3,
                max_x = ?4,
                max_y = ?5,
                aspect_mode = ?6,
                source_width = ?7,
                source_height = ?8,
                updated_at = unixepoch()",
            rusqlite::params![
                page_key,
                settings.rect.min_x,
                settings.rect.min_y,
                settings.rect.max_x,
                settings.rect.max_y,
                settings.aspect_mode.stable_key(),
                settings
                    .valid_source_size()
                    .and_then(|size| i64::try_from(size[0]).ok()),
                settings
                    .valid_source_size()
                    .and_then(|size| i64::try_from(size[1]).ok()),
            ],
        )?;
        Ok(())
    }

    /// 読み取った legacy 行が残っている場合だけ、基準寸法を補う。
    /// 未知の比率キーは Free として読まれるが、元のキーを壊さないよう更新しない。
    pub(crate) fn adopt_source_size(
        &self,
        page_key: &str,
        read: CropSettings,
        adopted: CropSettings,
    ) -> Result<bool, rusqlite::Error> {
        if read.valid_source_size().is_some() {
            return Ok(false);
        }
        let Some([width, height]) = adopted.valid_source_size() else {
            return Ok(false);
        };
        let _page_edit_write =
            crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(page_key);
        // 条件には補正前の f32 をそのまま bind する。各書き手が bind した f32 と一致し、
        // adopted の sanitize による端の補正があっても、読んだ行だけを更新できる。
        let updated = self.conn.execute(
            "UPDATE export_crop_pages
             SET min_x = ?2, min_y = ?3, max_x = ?4, max_y = ?5,
                 source_width = ?6, source_height = ?7, updated_at = unixepoch()
             WHERE page_path = ?1
               AND (source_width IS NULL OR source_height IS NULL
                    OR source_width <= 0 OR source_height <= 0)
               AND min_x = ?8 AND min_y = ?9 AND max_x = ?10 AND max_y = ?11
               AND aspect_mode = ?12",
            rusqlite::params![
                page_key,
                adopted.rect.min_x,
                adopted.rect.min_y,
                adopted.rect.max_x,
                adopted.rect.max_y,
                width as i64,
                height as i64,
                read.rect.min_x,
                read.rect.min_y,
                read.rect.max_x,
                read.rect.max_y,
                read.aspect_mode.stable_key(),
            ],
        )?;
        Ok(updated == 1)
    }

    pub fn remove(&self, page_key: &str) -> Result<(), rusqlite::Error> {
        let _page_edit_write =
            crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin_for_key(page_key);
        self.conn.execute(
            "DELETE FROM export_crop_pages WHERE page_path = ?1",
            [page_key],
        )?;
        Ok(())
    }

    pub fn copy_entry_key(&self, from_key: &str, to_key: &str) -> Result<(), rusqlite::Error> {
        let _page_edit_write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
        if from_key == to_key {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO export_crop_pages
                (page_path, min_x, min_y, max_x, max_y, aspect_mode,
                 source_width, source_height, updated_at)
             SELECT ?2, min_x, min_y, max_x, max_y, aspect_mode,
                    source_width, source_height, unixepoch()
             FROM export_crop_pages WHERE page_path = ?1
             ON CONFLICT(page_path) DO UPDATE SET
                min_x = excluded.min_x,
                min_y = excluded.min_y,
                max_x = excluded.max_x,
                max_y = excluded.max_y,
                aspect_mode = excluded.aspect_mode,
                source_width = excluded.source_width,
                source_height = excluded.source_height,
                updated_at = unixepoch()",
            rusqlite::params![from_key, to_key],
        )?;
        Ok(())
    }

    pub fn move_entry_key(&self, from_key: &str, to_key: &str) -> Result<(), rusqlite::Error> {
        if from_key == to_key {
            return Ok(());
        }
        self.copy_entry_key(from_key, to_key)?;
        self.remove(from_key)
    }

    pub fn load_keys(&self, prefix: &str) -> HashSet<String> {
        self.load_by_prefix(prefix).into_keys().collect()
    }

    /// 親コンテナの編集バッジ集約用に、保存済み crop の全 page key を取得する。
    ///
    /// `load_keys("")` でも全件を表現できるが、起動時の全体索引には他の編集 DB と同じ
    /// 引数なし API を用意し、crop payload を読まず key 列だけを取得する。
    pub fn load_all_keys(&self) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        let Ok(mut stmt) = self
            .conn
            .prepare_cached("SELECT page_path FROM export_crop_pages")
        else {
            return keys;
        };
        let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
            return keys;
        };
        keys.extend(rows.flatten());
        keys
    }

    pub fn load_by_prefix(&self, prefix: &str) -> HashMap<String, CropSettings> {
        let mut map = HashMap::new();
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT page_path, min_x, min_y, max_x, max_y, aspect_mode,
                    source_width, source_height
             FROM export_crop_pages
             WHERE page_path LIKE ?1 ESCAPE '\\'",
        ) else {
            return map;
        };
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
            .replace('[', "\\[");
        let pattern = format!("{escaped}%");
        let Ok(rows) = stmt.query_map([&pattern], |row| {
            let aspect: String = row.get(5)?;
            Ok((
                row.get::<_, String>(0)?,
                CropSettings {
                    rect: CropRect {
                        min_x: row.get::<_, f32>(1)?,
                        min_y: row.get::<_, f32>(2)?,
                        max_x: row.get::<_, f32>(3)?,
                        max_y: row.get::<_, f32>(4)?,
                    },
                    aspect_mode: CropAspectMode::from_stable_key(&aspect),
                    source_size: read_source_size(row, 6, 7)?,
                },
            ))
        }) else {
            return map;
        };
        for (key, settings) in rows.flatten() {
            map.insert(key, settings);
        }
        map
    }

    /// 複数フォルダを横断する一覧向けに、指定キーだけを一括読込する。
    pub fn load_many(&self, page_keys: &[&str]) -> HashMap<String, CropSettings> {
        let mut map = HashMap::new();
        for chunk in page_keys.chunks(500) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT page_path, min_x, min_y, max_x, max_y, aspect_mode,
                        source_width, source_height
                 FROM export_crop_pages WHERE page_path IN ({placeholders})"
            );
            let Ok(mut stmt) = self.conn.prepare(&sql) else {
                continue;
            };
            let Ok(rows) =
                stmt.query_map(rusqlite::params_from_iter(chunk.iter().copied()), |row| {
                    let aspect: String = row.get(5)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        CropSettings {
                            rect: CropRect {
                                min_x: row.get::<_, f32>(1)?,
                                min_y: row.get::<_, f32>(2)?,
                                max_x: row.get::<_, f32>(3)?,
                                max_y: row.get::<_, f32>(4)?,
                            },
                            aspect_mode: CropAspectMode::from_stable_key(&aspect),
                            source_size: read_source_size(row, 6, 7)?,
                        },
                    ))
                })
            else {
                continue;
            };
            map.extend(rows.flatten());
        }
        map
    }
}

pub(crate) fn read_source_size(
    row: &rusqlite::Row<'_>,
    width_index: usize,
    height_index: usize,
) -> rusqlite::Result<Option<[usize; 2]>> {
    let width = row.get::<_, Option<i64>>(width_index)?;
    let height = row.get::<_, Option<i64>>(height_index)?;
    Ok(match (width, height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => {
            match (usize::try_from(width), usize::try_from(height)) {
                (Ok(width), Ok(height)) => Some([width, height]),
                _ => None,
            }
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAG_EPSILON: f32 = 0.001;
    const DRAG_RATIO: f32 = 3.0 / 4.0;

    fn drag_base() -> CropRect {
        CropRect {
            min_x: 100.0,
            min_y: 100.0,
            max_x: 400.0,
            max_y: 500.0,
        }
    }

    /// The pressed point is a corner of the result, whichever way the pointer went.
    ///
    /// The image is large enough that no direction runs out of room, so nothing but the
    /// anchoring rule can decide where the corner lands.
    #[test]
    fn a_ratio_locked_create_drag_keeps_the_pressed_point_still() {
        const RATIO: f32 = 3.0 / 2.0;
        let press = [500.0_f32, 500.0_f32];
        for (dx, dy) in [
            (240.0, 100.0),
            (-240.0, 100.0),
            (240.0, -100.0),
            (-240.0, -100.0),
        ] {
            let rect = crop_from_points(
                press,
                [press[0] + dx, press[1] + dy],
                1000,
                1000,
                Some(RATIO),
            );
            let corner_x = if dx >= 0.0 { rect.min_x } else { rect.max_x };
            let corner_y = if dy >= 0.0 { rect.min_y } else { rect.max_y };
            assert_close(corner_x, press[0]);
            assert_close(corner_y, press[1]);
            assert_close(rect.width() / rect.height(), RATIO);
        }
    }

    /// The corner follows both axes and takes the larger width the two imply, which is the
    /// rule a corner handle already uses. Dragging mostly downward must therefore be sized
    /// by the vertical distance, not the horizontal one.
    #[test]
    fn a_ratio_locked_create_drag_is_sized_by_the_axis_that_asks_for_more() {
        const RATIO: f32 = 3.0 / 2.0;
        let press = [100.0_f32, 100.0_f32];

        let wide = crop_from_points(
            press,
            [press[0] + 300.0, press[1] + 10.0],
            2000,
            2000,
            Some(RATIO),
        );
        assert_close(wide.width(), 300.0);

        let tall = crop_from_points(
            press,
            [press[0] + 10.0, press[1] + 300.0],
            2000,
            2000,
            Some(RATIO),
        );
        assert_close(tall.height(), 300.0);
        assert_close(tall.width(), 300.0 * RATIO);
    }

    /// Running into the image edge stops the box there instead of moving the anchor, the
    /// way a handle drag stops against its own limit.
    #[test]
    fn a_ratio_locked_create_drag_stops_at_the_edge_without_moving_the_anchor() {
        const RATIO: f32 = 1.0;
        // 80 px of room below the press, 900 to its right: the shorter axis is the limit.
        let press = [100.0_f32, 920.0_f32];
        let rect = crop_from_points(press, [900.0, 1000.0], 1000, 1000, Some(RATIO));

        assert_close(rect.min_x, press[0]);
        assert_close(rect.min_y, press[1]);
        assert_close(rect.height(), 80.0);
        assert_close(rect.width(), 80.0);
    }

    /// Without a ratio the two points are simply the opposite corners, unchanged.
    #[test]
    fn a_free_create_drag_still_spans_the_two_points() {
        let rect = crop_from_points([400.0, 300.0], [120.0, 380.0], 1000, 1000, None);
        assert_rect_close(
            rect,
            CropRect {
                min_x: 120.0,
                min_y: 300.0,
                max_x: 400.0,
                max_y: 380.0,
            },
        );
    }

    /// Switching the aspect mode on an existing rectangle still fits around its centre.
    ///
    /// The create drag stopped calling this, but the mode switch and the SNS split still
    /// do, and they want the rectangle to stay where it is rather than pinned to a corner.
    #[test]
    fn fitting_an_existing_rect_to_a_ratio_still_keeps_its_centre() {
        let base = CropRect {
            min_x: 100.0,
            min_y: 100.0,
            max_x: 500.0,
            max_y: 500.0,
        };
        let fitted = base.fit_to_aspect_around_center(2.0, 1000, 1000);
        assert_close(
            (fitted.min_x + fitted.max_x) * 0.5,
            (base.min_x + base.max_x) * 0.5,
        );
        assert_close(
            (fitted.min_y + fitted.max_y) * 0.5,
            (base.min_y + base.max_y) * 0.5,
        );
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!((actual - expected).abs() <= DRAG_EPSILON);
    }

    fn assert_rect_close(actual: CropRect, expected: CropRect) {
        assert_close(actual.min_x, expected.min_x);
        assert_close(actual.min_y, expected.min_y);
        assert_close(actual.max_x, expected.max_x);
        assert_close(actual.max_y, expected.max_y);
    }

    fn assert_ratio(rect: CropRect, ratio: f32) {
        assert_close(rect.width(), rect.height() * ratio);
    }

    fn assert_inside(rect: CropRect, image_size: [usize; 2]) {
        assert!(rect.min_x >= 0.0);
        assert!(rect.min_y >= 0.0);
        assert!(rect.max_x <= image_size[0].max(1) as f32);
        assert!(rect.max_y <= image_size[1].max(1) as f32);
    }

    fn assert_opposite_anchor(base: CropRect, actual: CropRect, handle: CropHandle) {
        let base_center_x = (base.min_x + base.max_x) * 0.5;
        let base_center_y = (base.min_y + base.max_y) * 0.5;
        let actual_center_x = (actual.min_x + actual.max_x) * 0.5;
        let actual_center_y = (actual.min_y + actual.max_y) * 0.5;
        match handle {
            CropHandle::NorthWest => {
                assert_close(actual.max_x, base.max_x);
                assert_close(actual.max_y, base.max_y);
            }
            CropHandle::North => {
                assert_close(actual.max_y, base.max_y);
                assert_close(actual_center_x, base_center_x);
            }
            CropHandle::NorthEast => {
                assert_close(actual.min_x, base.min_x);
                assert_close(actual.max_y, base.max_y);
            }
            CropHandle::East => {
                assert_close(actual.min_x, base.min_x);
                assert_close(actual_center_y, base_center_y);
            }
            CropHandle::SouthEast => {
                assert_close(actual.min_x, base.min_x);
                assert_close(actual.min_y, base.min_y);
            }
            CropHandle::South => {
                assert_close(actual.min_y, base.min_y);
                assert_close(actual_center_x, base_center_x);
            }
            CropHandle::SouthWest => {
                assert_close(actual.max_x, base.max_x);
                assert_close(actual.min_y, base.min_y);
            }
            CropHandle::West => {
                assert_close(actual.max_x, base.max_x);
                assert_close(actual_center_y, base_center_y);
            }
            CropHandle::Body => unreachable!(),
        }
    }

    #[test]
    fn aspect_mode_stable_key_round_trips_all_variants() {
        for mode in CropAspectMode::ALL {
            assert_eq!(
                CropAspectMode::from_stable_key(mode.stable_key()),
                mode,
                "stable_key round-trip failed for {mode:?}"
            );
        }
    }

    #[test]
    fn sns_aspect_ratios_have_expected_values() {
        assert_eq!(CropAspectMode::Ratio4x5.aspect_ratio(), Some(0.8));
        assert_eq!(CropAspectMode::Ratio191x100.aspect_ratio(), Some(1.91));
        // 縦長 (4:5) は < 1、横長 (1.91:1) は > 1。
        assert!(CropAspectMode::Ratio4x5.aspect_ratio().unwrap() < 1.0);
        assert!(CropAspectMode::Ratio191x100.aspect_ratio().unwrap() > 1.0);
    }

    #[test]
    fn fixed_aspect_drag_keeps_the_opposite_anchor_for_all_handles() {
        let base = drag_base();
        let image_size = [1000, 1000];
        let cases = [
            (CropHandle::NorthWest, -60.0, -80.0),
            (CropHandle::North, 0.0, -60.0),
            (CropHandle::NorthEast, 60.0, -80.0),
            (CropHandle::East, 60.0, 0.0),
            (CropHandle::SouthEast, 60.0, 80.0),
            (CropHandle::South, 0.0, 60.0),
            (CropHandle::SouthWest, -60.0, 80.0),
            (CropHandle::West, -60.0, 0.0),
        ];

        for (handle, delta_x, delta_y) in cases {
            let actual = base.dragged(
                handle,
                delta_x,
                delta_y,
                image_size[0],
                image_size[1],
                Some(DRAG_RATIO),
            );
            assert_opposite_anchor(base, actual, handle);
            assert_ratio(actual, DRAG_RATIO);
            assert_inside(actual, image_size);
            assert!(actual.width() > base.width() || actual.height() > base.height());
        }
    }

    #[test]
    fn fixed_aspect_edge_drag_reproduction_resizes_instead_of_translating() {
        let base = drag_base();
        let cases = [
            (
                CropHandle::East,
                60.0,
                0.0,
                CropRect {
                    min_x: 100.0,
                    min_y: 60.0,
                    max_x: 460.0,
                    max_y: 540.0,
                },
            ),
            (
                CropHandle::West,
                -60.0,
                0.0,
                CropRect {
                    min_x: 40.0,
                    min_y: 60.0,
                    max_x: 400.0,
                    max_y: 540.0,
                },
            ),
            (
                CropHandle::North,
                0.0,
                -60.0,
                CropRect {
                    min_x: 77.5,
                    min_y: 40.0,
                    max_x: 422.5,
                    max_y: 500.0,
                },
            ),
            (
                CropHandle::South,
                0.0,
                60.0,
                CropRect {
                    min_x: 77.5,
                    min_y: 100.0,
                    max_x: 422.5,
                    max_y: 560.0,
                },
            ),
        ];

        for (handle, delta_x, delta_y, expected) in cases {
            let actual = base.dragged(handle, delta_x, delta_y, 1000, 1000, Some(DRAG_RATIO));
            assert_rect_close(actual, expected);
            assert!(actual.width() != base.width() || actual.height() != base.height());
        }
    }

    #[test]
    fn fixed_aspect_corner_uses_the_larger_axis_candidate() {
        let base = drag_base();
        let expected_grown = CropRect {
            min_x: 100.0,
            min_y: 100.0,
            max_x: 460.0,
            max_y: 580.0,
        };
        let horizontal = base.dragged(
            CropHandle::SouthEast,
            60.0,
            0.0,
            1000,
            1000,
            Some(DRAG_RATIO),
        );
        let vertical = base.dragged(
            CropHandle::SouthEast,
            0.0,
            80.0,
            1000,
            1000,
            Some(DRAG_RATIO),
        );
        assert_rect_close(horizontal, expected_grown);
        assert_rect_close(vertical, expected_grown);

        let shrunk = base.dragged(
            CropHandle::SouthEast,
            -60.0,
            -80.0,
            1000,
            1000,
            Some(DRAG_RATIO),
        );
        assert_rect_close(
            shrunk,
            CropRect {
                min_x: 100.0,
                min_y: 100.0,
                max_x: 340.0,
                max_y: 420.0,
            },
        );
    }

    #[test]
    fn fixed_aspect_bounds_clamp_shrinks_without_moving_the_opposite_anchor() {
        let image_size = [600, 700];
        let base = CropRect {
            min_x: 150.0,
            min_y: 150.0,
            max_x: 450.0,
            max_y: 550.0,
        };
        let cases = [
            (CropHandle::NorthWest, -10_000.0, -10_000.0),
            (CropHandle::North, 0.0, -10_000.0),
            (CropHandle::NorthEast, 10_000.0, -10_000.0),
            (CropHandle::East, 10_000.0, 0.0),
            (CropHandle::SouthEast, 10_000.0, 10_000.0),
            (CropHandle::South, 0.0, 10_000.0),
            (CropHandle::SouthWest, -10_000.0, 10_000.0),
            (CropHandle::West, -10_000.0, 0.0),
        ];

        for (handle, delta_x, delta_y) in cases {
            let actual = base.dragged(
                handle,
                delta_x,
                delta_y,
                image_size[0],
                image_size[1],
                Some(DRAG_RATIO),
            );
            assert_opposite_anchor(base, actual, handle);
            assert_ratio(actual, DRAG_RATIO);
            assert_inside(actual, image_size);
            assert!(
                actual.min_x <= DRAG_EPSILON
                    || actual.min_y <= DRAG_EPSILON
                    || (actual.max_x - image_size[0] as f32).abs() <= DRAG_EPSILON
                    || (actual.max_y - image_size[1] as f32).abs() <= DRAG_EPSILON
            );
        }
    }

    #[test]
    fn free_aspect_drag_keeps_independent_edge_behavior() {
        let base = drag_base();
        let east = base.dragged(CropHandle::East, 60.0, 25.0, 1000, 1000, None);
        assert_rect_close(
            east,
            CropRect {
                min_x: 100.0,
                min_y: 100.0,
                max_x: 460.0,
                max_y: 500.0,
            },
        );

        let north_west = base.dragged(CropHandle::NorthWest, -20.0, -30.0, 1000, 1000, None);
        assert_rect_close(
            north_west,
            CropRect {
                min_x: 80.0,
                min_y: 70.0,
                max_x: 400.0,
                max_y: 500.0,
            },
        );
    }

    #[test]
    fn body_drag_still_ignores_aspect_and_clamps_without_resizing() {
        let base = drag_base();
        let actual = base.dragged(
            CropHandle::Body,
            10_000.0,
            -10_000.0,
            600,
            700,
            Some(DRAG_RATIO),
        );
        assert_rect_close(
            actual,
            CropRect {
                min_x: 300.0,
                min_y: 0.0,
                max_x: 600.0,
                max_y: 400.0,
            },
        );
    }

    #[test]
    fn crop_rect_sanitizes_to_image_bounds() {
        let rect = CropRect {
            min_x: 120.0,
            min_y: -10.0,
            max_x: -5.0,
            max_y: 200.0,
        }
        .sanitized(100, 80);

        assert_eq!(rect.min_x, 0.0);
        assert_eq!(rect.min_y, 0.0);
        assert_eq!(rect.max_x, 100.0);
        assert_eq!(rect.max_y, 80.0);
    }

    #[test]
    fn crop_color_image_returns_requested_region() {
        let pixels = (0..12)
            .map(|v| egui::Color32::from_rgba_unmultiplied(v, 0, 0, 255))
            .collect();
        let src = egui::ColorImage::new([4, 3], pixels);
        let out = crop_color_image(
            &src,
            CropRect {
                min_x: 1.0,
                min_y: 1.0,
                max_x: 4.0,
                max_y: 3.0,
            },
        )
        .unwrap();

        assert_eq!(out.resolution(), [3, 2]);
        let values: Vec<u8> = out.pixels().iter().map(|p| p.r()).collect();
        assert_eq!(values, vec![5, 6, 7, 9, 10, 11]);
    }

    #[test]
    fn crop_db_round_trips_page_settings() {
        let dir = tempfile::tempdir().unwrap();
        let db = CropDb::open_at(&dir.path().join("crop.db")).unwrap();
        let key = "c:/imgs/a.png";
        let settings = CropSettings {
            rect: CropRect {
                min_x: 10.0,
                min_y: 12.0,
                max_x: 90.0,
                max_y: 60.0,
            },
            aspect_mode: CropAspectMode::Ratio4x3,
            source_size: Some([100, 80]),
        };

        db.set(key, settings).unwrap();

        assert_eq!(db.get(key), Some(settings));
    }

    #[test]
    fn crop_db_load_all_keys_returns_every_page_without_prefix_filtering() {
        let dir = tempfile::tempdir().unwrap();
        let db = CropDb::open_at(&dir.path().join("crop.db")).unwrap();
        let settings = CropSettings::authored(
            CropRect {
                min_x: 1.0,
                min_y: 2.0,
                max_x: 30.0,
                max_y: 40.0,
            },
            CropAspectMode::Keep,
            [100, 100],
        );
        db.set("c:/first/a.jpg", settings).unwrap();
        db.set("d:/second/b.jpg", settings).unwrap();

        assert_eq!(
            db.load_all_keys(),
            BTreeSet::from(["c:/first/a.jpg".to_string(), "d:/second/b.jpg".to_string(),])
        );
    }

    #[test]
    fn edit_bundle_bulk_strict_reader_rejects_unknown_aspect_mode() {
        let dir = tempfile::tempdir().unwrap();
        let db = CropDb::open_at(&dir.path().join("crop.db")).unwrap();
        let key = "c:/imgs/future.png";
        db.set(
            key,
            CropSettings {
                rect: CropRect {
                    min_x: 1.0,
                    min_y: 2.0,
                    max_x: 30.0,
                    max_y: 40.0,
                },
                aspect_mode: CropAspectMode::Free,
                source_size: Some([100, 100]),
            },
        )
        .unwrap();
        db.conn
            .execute(
                "UPDATE export_crop_pages SET aspect_mode = 'future-ratio'
                 WHERE page_path = ?1",
                [key],
            )
            .unwrap();

        assert_eq!(
            db.get_checked(key).unwrap().unwrap().aspect_mode,
            CropAspectMode::Free,
            "通常readerの前方互換fallbackは保つ"
        );
        assert!(db.get_checked_strict(key).is_err());
    }

    #[test]
    fn crop_db_load_many_returns_only_requested_exact_keys() {
        let dir = tempfile::tempdir().unwrap();
        let db = CropDb::open_at(&dir.path().join("crop.db")).unwrap();
        let settings = CropSettings {
            rect: CropRect {
                min_x: 1.0,
                min_y: 2.0,
                max_x: 30.0,
                max_y: 40.0,
            },
            aspect_mode: CropAspectMode::Keep,
            source_size: Some([100, 100]),
        };
        db.set("c:/a.jpg", settings).unwrap();
        db.set("c:/b.jpg", settings).unwrap();
        let loaded = db.load_many(&["c:/b.jpg", "c:/missing.jpg"]);
        assert_eq!(loaded, HashMap::from([("c:/b.jpg".to_string(), settings)]));
    }

    #[test]
    fn crop_db_load_by_prefix_escapes_wildcards() {
        let dir = tempfile::tempdir().unwrap();
        let db = CropDb::open_at(&dir.path().join("crop.db")).unwrap();
        let settings = CropSettings {
            rect: CropRect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 10.0,
                max_y: 10.0,
            },
            aspect_mode: CropAspectMode::Free,
            source_size: Some([10, 10]),
        };
        db.set("c:/imgs/a_[one].png", settings).unwrap();
        db.set("c:/imgs/a_xone].png", settings).unwrap();

        let got = db.load_by_prefix("c:/imgs/a_[");

        assert_eq!(got.len(), 1);
        assert!(got.contains_key("c:/imgs/a_[one].png"));
    }

    #[test]
    fn crop_keeps_the_same_region_across_pdf_rerender_sizes() {
        let authored = CropSettings::authored(
            CropRect {
                min_x: 113.5,
                min_y: 173.0,
                max_x: 908.0,
                max_y: 1_384.0,
            },
            CropAspectMode::Free,
            [1_135, 1_730],
        );

        let rerendered = authored.scaled_to([4_540, 6_920]);

        assert_eq!(rerendered.source_size, Some([4_540, 6_920]));
        assert_eq!(rerendered.rect.min_x, 454.0);
        assert_eq!(rerendered.rect.min_y, 692.0);
        assert_eq!(rerendered.rect.max_x, 3_632.0);
        assert_eq!(rerendered.rect.max_y, 5_536.0);
        assert_eq!(
            rerendered.scaled_to([1_135, 1_730]).rect,
            authored.rect,
            "switching between the observed 4x PDF rasters must preserve the selected region"
        );
    }

    #[test]
    fn legacy_crop_does_not_adopt_a_raster_too_small_to_hold_it() {
        // 実ログの PDF page 0 は 1135x1730 の低解像度ラスタが先に届き、その後 4540x6920 の
        // 再レンダが来る。4540 基準で作られた legacy 矩形を先着の 1135 で採用してしまうと、
        // clamp で選択領域が切り落とされ、書き戻した時点で復元できなくなる。
        let legacy = CropSettings {
            rect: CropRect {
                min_x: 454.0,
                min_y: 692.0,
                max_x: 3_632.0,
                max_y: 5_536.0,
            },
            aspect_mode: CropAspectMode::Free,
            source_size: None,
        };

        let refused = legacy.with_legacy_source_size([1_135, 1_730]);
        assert_eq!(
            refused.source_size, None,
            "a raster smaller than the stored rect cannot be the authoring basis"
        );
        assert_eq!(
            refused.rect, legacy.rect,
            "refusing adoption must leave the stored rect untouched"
        );

        let adopted = refused.with_legacy_source_size([4_540, 6_920]);
        assert_eq!(adopted.source_size, Some([4_540, 6_920]));
        assert_eq!(adopted.rect, legacy.rect);
    }

    #[test]
    fn legacy_crop_adoption_matches_fractional_f32_from_old_and_current_writers() {
        for old_schema in [true, false] {
            for aspect_mode in [
                CropAspectMode::Free,
                CropAspectMode::Keep,
                CropAspectMode::Ratio4x3,
            ] {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("crop.db");
                let original = CropSettings {
                    rect: CropRect {
                        min_x: 0.1,
                        min_y: 7.7,
                        max_x: 113.37,
                        max_y: 90.2,
                    },
                    aspect_mode,
                    source_size: None,
                };
                if old_schema {
                    let legacy = rusqlite::Connection::open(&path).unwrap();
                    legacy
                        .execute_batch(
                            "CREATE TABLE export_crop_pages (
                            page_path TEXT PRIMARY KEY,
                            min_x REAL NOT NULL, min_y REAL NOT NULL,
                            max_x REAL NOT NULL, max_y REAL NOT NULL,
                            aspect_mode TEXT NOT NULL DEFAULT 'free',
                            updated_at INTEGER NOT NULL DEFAULT (unixepoch())
                         );",
                        )
                        .unwrap();
                    // v2.13.0 の set と同じく、座標を f32 のまま bind する。
                    legacy
                        .execute(
                            "INSERT INTO export_crop_pages
                            (page_path, min_x, min_y, max_x, max_y, aspect_mode)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                            rusqlite::params![
                                "page",
                                original.rect.min_x,
                                original.rect.min_y,
                                original.rect.max_x,
                                original.rect.max_y,
                                original.aspect_mode.stable_key(),
                            ],
                        )
                        .unwrap();
                }
                let db = CropDb::open_at(&path).unwrap();
                if !old_schema {
                    db.set("page", original).unwrap();
                }
                db.conn
                    .execute("UPDATE export_crop_pages SET updated_at = 1", [])
                    .unwrap();
                let read = db.get("page").unwrap();
                assert_eq!(read, original);
                let adopted = read.with_legacy_source_size([113, 100]);
                assert_ne!(
                    adopted.rect, read.rect,
                    "adoption sanitizes the 0.37px overhang"
                );
                assert!(db.adopt_source_size("page", read, adopted).unwrap());
                assert_eq!(db.get("page"), Some(adopted));
                let updated_at: i64 = db
                    .conn
                    .query_row("SELECT updated_at FROM export_crop_pages", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert!(updated_at > 1);
            }
        }
    }

    #[test]
    fn legacy_crop_adoption_rejected_updates_leave_the_entire_row_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let db = CropDb::open_at(&dir.path().join("crop.db")).unwrap();
        let original = CropSettings {
            rect: CropRect {
                min_x: 0.1,
                min_y: 7.7,
                max_x: 113.37,
                max_y: 90.2,
            },
            aspect_mode: CropAspectMode::Keep,
            source_size: None,
        };
        let adopted = original.with_legacy_source_size([200, 100]);
        let rows = || {
            db.conn
                .prepare("SELECT * FROM export_crop_pages")
                .unwrap()
                .query_map([], |row| {
                    (0..row.as_ref().column_count())
                        .map(|index| row.get::<_, rusqlite::types::Value>(index))
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        for case in [
            "missing",
            "min_x",
            "min_y",
            "max_x",
            "max_y",
            "aspect",
            "sized",
            "read_sized",
            "adopted_unsized",
            "unknown_aspect",
        ] {
            db.set("page", original).unwrap();
            let mut read = original;
            let mut candidate = adopted;
            match case {
                "missing" => db.remove("page").unwrap(),
                "min_x" => {
                    db.conn
                        .execute("UPDATE export_crop_pages SET min_x = 2", [])
                        .unwrap();
                }
                "min_y" => {
                    db.conn
                        .execute("UPDATE export_crop_pages SET min_y = 2", [])
                        .unwrap();
                }
                "max_x" => {
                    db.conn
                        .execute("UPDATE export_crop_pages SET max_x = 120", [])
                        .unwrap();
                }
                "max_y" => {
                    db.conn
                        .execute("UPDATE export_crop_pages SET max_y = 95", [])
                        .unwrap();
                }
                "aspect" => {
                    db.conn
                        .execute("UPDATE export_crop_pages SET aspect_mode = 'free'", [])
                        .unwrap();
                }
                "sized" => db.set("page", adopted).unwrap(),
                "read_sized" => read = adopted,
                "adopted_unsized" => candidate = original,
                "unknown_aspect" => {
                    db.conn
                        .execute(
                            "UPDATE export_crop_pages SET aspect_mode = 'future-ratio'",
                            [],
                        )
                        .unwrap();
                    read = db.get("page").unwrap();
                    assert_eq!(read.aspect_mode, CropAspectMode::Free);
                    candidate = read.with_legacy_source_size([200, 100]);
                }
                _ => unreachable!(),
            }
            db.conn
                .execute("UPDATE export_crop_pages SET updated_at = 1", [])
                .unwrap();
            let before = rows();
            assert!(
                !db.adopt_source_size("page", read, candidate).unwrap(),
                "{case}"
            );
            assert_eq!(
                rows(),
                before,
                "{case}: includes updated_at and the raw aspect key"
            );
        }
    }

    #[test]
    fn legacy_crop_adoption_accepts_missing_or_nonpositive_source_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let db = CropDb::open_at(&dir.path().join("crop.db")).unwrap();
        let original = CropSettings {
            rect: CropRect {
                min_x: 0.1,
                min_y: 0.1,
                max_x: 10.1,
                max_y: 20.1,
            },
            aspect_mode: CropAspectMode::Free,
            source_size: None,
        };
        for (width, height) in [
            (None, None),
            (None, Some(100)),
            (Some(100), None),
            (Some(0), Some(100)),
            (Some(100), Some(0)),
            (Some(-1), Some(100)),
            (Some(100), Some(-1)),
        ] {
            db.set("page", original).unwrap();
            db.conn
                .execute(
                    "UPDATE export_crop_pages SET source_width = ?1, source_height = ?2",
                    rusqlite::params![width, height],
                )
                .unwrap();
            let read = db.get("page").unwrap();
            assert_eq!(read.source_size, None);
            let adopted = read.with_legacy_source_size([100, 100]);
            assert!(db.adopt_source_size("page", read, adopted).unwrap());
            assert_eq!(db.get("page"), Some(adopted));
        }
    }

    #[test]
    fn legacy_db_row_is_preserved_then_adopts_first_raster_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crop.db");
        let legacy = rusqlite::Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE export_crop_pages (
                    page_path TEXT PRIMARY KEY,
                    min_x REAL NOT NULL, min_y REAL NOT NULL,
                    max_x REAL NOT NULL, max_y REAL NOT NULL,
                    aspect_mode TEXT NOT NULL DEFAULT 'free',
                    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
                 );
                 INSERT INTO export_crop_pages
                    (page_path, min_x, min_y, max_x, max_y, aspect_mode)
                 VALUES ('pdf::page_0', 100.0, 200.0, 900.0, 1400.0, 'keep');",
            )
            .unwrap();
        drop(legacy);

        let db = CropDb::open_at(&path).expect("released schema must migrate additively");
        let loaded = db.get("pdf::page_0").expect("legacy row must survive");
        assert_eq!(loaded.source_size, None);

        let adopted = loaded.with_legacy_source_size([1_135, 1_730]);
        db.set("pdf::page_0", adopted).unwrap();
        assert_eq!(
            db.get("pdf::page_0").unwrap().source_size,
            Some([1_135, 1_730]),
            "the first usable raster becomes the durable coordinate basis"
        );
    }
}
