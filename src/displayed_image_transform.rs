use eframe::egui;

use crate::fullscreen_specified_scale::{
    FullscreenFitInput, apply_specified_scale_limits, resolve_specified_scale,
};
use crate::rotation_db::Rotation;
use crate::settings::FullscreenFitMode;

const EPSILON: f32 = 1.0e-6;

/// この矩形に何を貼るのかを、矩形を作る側が宣言する。
///
/// `Texels` は **リサンプラが選んだ整数サイズのテクスチャをそのまま貼る**場所。矩形が
/// 物理ピクセル格子からずれていると egui/wgpu がもう一度バイリニアを掛け、Lanczos の
/// 結果がボケる (backlog §1.0e)。だから縮小時は原点もサイズも寄せる。
///
/// `Proportional` はナビゲータの縮図のように、**主表示の矩形を比例縮小した位置関係
/// そのものが情報**である場所。ここを寄せると、画面の可視範囲を示す枠が主表示と
/// 食い違う。貼るのもリサンプラの出力ではない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RectPixelFit {
    Texels,
    Proportional,
}
const PHYSICAL_SCALE_INTEGER_EPSILON: f32 = 1.0e-4;
/// 整数サイズとみなす許容誤差。
///
/// f32 の倍率が持つ相対誤差 (2^-24 ≈ 6e-8) は **積 = 出力サイズ** に比例して効くので、
/// この幅が意味を持つのは出力が `1e-3 / 2^-24` ≈ 16,777 物理ピクセルまで。表示先の
/// 物理サイズが上限である限り安全で、ソース側の辺長がいくら大きくても関係しない。
const PHYSICAL_PIXEL_EXTENT_EPSILON: f64 = 1.0e-3;
/// 半画素ちょうどの境界を、f32 の誤差で取り違えないための幅。
///
/// 連結読みと見開きは「中心から半分の長さを引いた位置」に端を置く。長さが奇数物理 px なら
/// この端は**ちょうど半画素**で、数学的には境界の上に乗る。f32 でそこへ辿り着くまでの
/// 積和は数千 px の座標で 1e-4 程度ずれるため、素の比較では隣り合う段が別々の向きへ倒れ、
/// 見える間隔が 1 物理 px ばらつく (v3.5.0 レビュー R01)。境界の近くを必ず同じ向きへ倒す。
///
/// 1e-2 なのは、描かれる範囲 (現在の段の近く、およそ 1e5 px まで) の f32 刻み 7.8e-3 を
/// 上回るため。丸めの閾値が 0.5 から 0.49 へずれるが、位置の誤差は 1/100 px で見えない。
/// これより遠い段は刻みがさらに粗くなるが、そこは描かれない。
const PHYSICAL_PIXEL_TIE_EPSILON: f32 = 1.0e-2;
/// A cursor mapping span smaller than one logical point cannot provide a stable pair of distinct
/// pointer positions. Fall back to the full pan band before either axis becomes sub-point thin.
const MIN_Z_AIM_MAPPING_SPAN_POINTS: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FullscreenFitScaleLimits {
    pub(crate) no_upscale: bool,
    pub(crate) no_downscale: bool,
    pub(crate) pixels_per_point: f32,
}

impl Default for FullscreenFitScaleLimits {
    fn default() -> Self {
        Self {
            no_upscale: false,
            no_downscale: false,
            pixels_per_point: 1.0,
        }
    }
}

impl FullscreenFitScaleLimits {
    pub(crate) fn active(self) -> bool {
        self.no_upscale || self.no_downscale
    }

    pub(crate) fn apply(self, mut scale: f32) -> f32 {
        let original_scale = physical_pixel_scale(self.pixels_per_point);
        if self.no_upscale {
            scale = scale.min(original_scale);
        }
        if self.no_downscale {
            scale = scale.max(original_scale);
        }
        scale
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ResolvedDisplayPlacement {
    Normal {
        zoom_pan: Option<(f32, egui::Vec2)>,
    },
    Z {
        active: bool,
        factor: f32,
        zoom_pan: Option<(f32, egui::Vec2)>,
        singleton_side: SingletonSpreadPlacement,
        singleton_gap: f32,
    },
    SingletonSpread {
        side: SingletonSpreadPlacement,
        gap: f32,
        zoom_pan: Option<(f32, egui::Vec2)>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SingletonSpreadPlacement {
    #[default]
    Center,
    Left,
    Right,
    /// A forced real singleton occupies the left slot; its right slot paints white.
    LeftWhite,
    /// A forced real singleton occupies the right slot; its left slot paints white.
    RightWhite,
}

impl SingletonSpreadPlacement {
    pub(crate) const fn side(self) -> Self {
        match self {
            Self::LeftWhite => Self::Left,
            Self::RightWhite => Self::Right,
            other => other,
        }
    }

    pub(crate) const fn has_white_companion(self) -> bool {
        matches!(self, Self::LeftWhite | Self::RightWhite)
    }

    pub(crate) const fn with_white_companion(self) -> Self {
        match self.side() {
            Self::Left => Self::LeftWhite,
            Self::Right => Self::RightWhite,
            _ => Self::Center,
        }
    }
}

impl ResolvedDisplayPlacement {
    fn zoom_pan(self) -> Option<(f32, egui::Vec2)> {
        match self {
            Self::Normal { zoom_pan }
            | Self::Z { zoom_pan, .. }
            | Self::SingletonSpread { zoom_pan, .. } => zoom_pan,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DisplayedImageTransformInput {
    pub(crate) page_idx: usize,
    pub(crate) viewport_rect: egui::Rect,
    pub(crate) source_size: egui::Vec2,
    pub(crate) texture_size: egui::Vec2,
    pub(crate) rotation: Rotation,
    pub(crate) mirror_x: bool,
    pub(crate) free_rotation_rad: f32,
    pub(crate) content_bbox: Option<egui::Rect>,
    pub(crate) fit_mode: FullscreenFitInput,
    pub(crate) fit_scale_limits: FullscreenFitScaleLimits,
    pub(crate) pixels_per_point: f32,
    pub(crate) placement: ResolvedDisplayPlacement,
    /// この矩形に貼るものの種類。詳細は [`RectPixelFit`]。
    pub(crate) pixel_fit: RectPixelFit,
}

impl DisplayedImageTransformInput {
    pub(crate) fn without_page(self) -> DisplayedImageGeometryInput {
        DisplayedImageGeometryInput {
            viewport_rect: self.viewport_rect,
            source_size: self.source_size,
            texture_size: self.texture_size,
            rotation: self.rotation,
            mirror_x: self.mirror_x,
            free_rotation_rad: self.free_rotation_rad,
            content_bbox: self.content_bbox,
            fit_mode: self.fit_mode,
            fit_scale_limits: self.fit_scale_limits,
            pixels_per_point: self.pixels_per_point,
            placement: self.placement,
            pixel_fit: self.pixel_fit,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DisplayedImageGeometryInput {
    pub(crate) viewport_rect: egui::Rect,
    pub(crate) source_size: egui::Vec2,
    pub(crate) texture_size: egui::Vec2,
    pub(crate) rotation: Rotation,
    pub(crate) mirror_x: bool,
    pub(crate) free_rotation_rad: f32,
    pub(crate) content_bbox: Option<egui::Rect>,
    pub(crate) fit_mode: FullscreenFitInput,
    pub(crate) fit_scale_limits: FullscreenFitScaleLimits,
    pub(crate) pixels_per_point: f32,
    pub(crate) placement: ResolvedDisplayPlacement,
    pub(crate) pixel_fit: RectPixelFit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)]
pub(crate) struct DisplayedImageGeometry {
    pub(crate) source_size: egui::Vec2,
    pub(crate) texture_size: egui::Vec2,
    pub(crate) viewport_rect: egui::Rect,
    /// 回転後の表示寸法を fit した、trim 前の画像全体矩形。
    pub(crate) full_image_rect: egui::Rect,
    /// Stable full-page fit frame before sampler aspect containment / physical pixel snapping.
    /// SpecifiedScale demand and captured layout use this A/O-derived extent; a rounded
    /// AI/PDF raster may only alter the contained paint rectangle.
    pub(crate) layout_full_image_rect: egui::Rect,
    /// Fit placement before sampler containment and physical pixel snapping.
    pub(crate) placement_frame: egui::Rect,
    /// 実際に texture を paint する矩形。表示 trim 時は bbox 部分だけになる。
    pub(crate) paint_rect: egui::Rect,
    /// ポインタ判定の broad phase。自由回転時は paint quad の AABB。
    pub(crate) hit_rect: egui::Rect,
    pub(crate) uv_rect: egui::Rect,
    pub(crate) rotation: Rotation,
    pub(crate) mirror_x: bool,
    pub(crate) free_rotation_rad: f32,
    /// 要求された表示 trim。回転中は現行仕様どおり UV crop には適用しない。
    pub(crate) content_bbox: Option<egui::Rect>,
    pub(crate) fit_mode: FullscreenFitMode,
    pub(crate) fit_input: FullscreenFitInput,
    pub(crate) fit_scale_limits: FullscreenFitScaleLimits,
    pub(crate) placement: ResolvedDisplayPlacement,
    /// texture の回転後表示ピクセル 1px あたりの画面スケール。
    pub(crate) total_scale: f32,
    /// 構築時の `pixels_per_point`。**部分矩形を渡すときに呼び出し側から受け取らない。**
    /// 矩形を寄せた格子と、後から可視領域を寄せる格子が同じ値から出ることが不変条件で、
    /// 引数で受け取ると別の pass の ppp を渡せてしまう (寄せた意味が消える)。
    pub(crate) pixels_per_point: f32,
    /// 構築時の [`RectPixelFit`]。可視領域を格子へ寄せるかどうかもこれで決まる。
    pub(crate) pixel_fit: RectPixelFit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)]
pub(crate) struct DisplayedImageTransform {
    pub(crate) page_idx: usize,
    geometry: DisplayedImageGeometry,
}

impl std::ops::Deref for DisplayedImageTransform {
    type Target = DisplayedImageGeometry;

    fn deref(&self) -> &Self::Target {
        &self.geometry
    }
}

/// The final screen-space quad occupied by the painted image.
///
/// `local_size` stays in the unrotated page coordinate system. Repeating image
/// underlays use it for page-local UVs while the four positions rotate together
/// with the image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ImagePaintQuad {
    pub(crate) positions: [egui::Pos2; 4],
    pub(crate) local_size: egui::Vec2,
}

impl ImagePaintQuad {
    pub(crate) fn from_rect(
        rect: egui::Rect,
        rotation_center: egui::Pos2,
        free_rotation_rad: f32,
        display_mirror: Option<DisplayMirrorAxis>,
    ) -> Self {
        let mut positions = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ];
        for position in &mut positions {
            let mirrored = display_mirror.map_or(*position, |mirror| mirror.map(*position));
            *position = rotate_about(mirrored, rotation_center, free_rotation_rad);
        }
        Self {
            positions,
            local_size: rect.size(),
        }
    }
}

/// Explicit screen-space mirror for APIs without a geometry owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DisplayMirrorAxis {
    pub(crate) axis_x: f32,
}

impl DisplayMirrorAxis {
    pub(crate) fn for_paint_rect(mirror_x: bool, paint_rect: egui::Rect) -> Option<Self> {
        mirror_x.then_some(Self {
            axis_x: paint_rect.center().x,
        })
    }

    pub(crate) fn map(self, point: egui::Pos2) -> egui::Pos2 {
        egui::pos2(2.0 * self.axis_x - point.x, point.y)
    }
}

impl DisplayedImageGeometry {
    pub(crate) fn display_mirror(&self) -> Option<DisplayMirrorAxis> {
        DisplayMirrorAxis::for_paint_rect(self.mirror_x, self.paint_rect)
    }

    pub(crate) fn with_display_mirror(mut self, mirror_x: bool) -> Self {
        self.mirror_x = mirror_x;
        self
    }

    pub(crate) fn resolve(input: DisplayedImageGeometryInput) -> Option<Self> {
        if !rect_is_valid(input.viewport_rect)
            || !size_is_valid(input.source_size)
            || !size_is_valid(input.texture_size)
        {
            return None;
        }
        let display_size = match input.fit_mode {
            FullscreenFitInput::SpecifiedScale { basis, .. }
            | FullscreenFitInput::CanonicalPage { basis } => {
                let basis = crate::fullscreen_specified_scale::FullscreenFitBasis::new(
                    basis.aspect_size,
                    basis.original_size,
                )?;
                rotated_size(basis.normalized_original_size(), input.rotation)
            }
            FullscreenFitInput::Legacy(FullscreenFitMode::SpecifiedScale) => return None,
            FullscreenFitInput::Legacy(_) => rotated_size(input.texture_size, input.rotation),
            FullscreenFitInput::SourceLayout {
                mode: FullscreenFitMode::SpecifiedScale,
                ..
            } => return None,
            FullscreenFitInput::SourceLayout { basis, .. } => {
                if !size_is_valid(basis.layout_size) || !size_is_valid(basis.reference_size) {
                    return None;
                }
                rotated_size(basis.normalized_size(), input.rotation)
            }
            FullscreenFitInput::Raster {
                mode: FullscreenFitMode::SpecifiedScale,
                ..
            } => return None,
            FullscreenFitInput::Raster { original, .. } => {
                let original = original.as_vec2();
                if !size_is_valid(original) {
                    return None;
                }
                rotated_size(original, input.rotation)
            }
        };
        let fit_bbox = effective_bbox(input.free_rotation_rad, input.content_bbox)
            .map(|bbox| rotate_bbox_to_display(bbox, input.rotation));
        let bbox_fit = fit_bbox.map(|bbox| {
            let width = (bbox.width() * display_size.x).max(1.0);
            let height = (bbox.height() * display_size.y).max(1.0);
            let center = egui::vec2(
                (bbox.center().x - 0.5) * display_size.x,
                (bbox.center().y - 0.5) * display_size.y,
            );
            (width, height, center)
        });
        let mut singleton = match input.placement {
            ResolvedDisplayPlacement::SingletonSpread { side, gap, .. }
                if side != SingletonSpreadPlacement::Center =>
            {
                Some((side, gap.max(0.0), false))
            }
            ResolvedDisplayPlacement::Z {
                singleton_side,
                singleton_gap,
                ..
            } if singleton_side != SingletonSpreadPlacement::Center => {
                Some((singleton_side, singleton_gap.max(0.0), true))
            }
            _ => None,
        };
        let (fit_scale, content_center, visible_width) = match (input.fit_mode.mode(), bbox_fit) {
            (FullscreenFitMode::Width, Some((width, _, center))) => {
                let scale = singleton.map_or(input.viewport_rect.width() / width, |(_, gap, _)| {
                    (input.viewport_rect.width() - gap).max(1.0) / (width * 2.0)
                });
                (scale, center, width)
            }
            (FullscreenFitMode::Width, None) => {
                let scale = singleton.map_or(
                    input.viewport_rect.width() / display_size.x,
                    |(_, gap, _)| {
                        (input.viewport_rect.width() - gap).max(1.0) / (display_size.x * 2.0)
                    },
                );
                (scale, egui::Vec2::ZERO, display_size.x)
            }
            (FullscreenFitMode::Height, Some((_, height, center))) => (
                input.viewport_rect.height() / height,
                center,
                bbox_fit.map_or(display_size.x, |(width, _, _)| width),
            ),
            (FullscreenFitMode::Height, None) => (
                input.viewport_rect.height() / display_size.y,
                egui::Vec2::ZERO,
                display_size.x,
            ),
            (FullscreenFitMode::Original, Some((_, _, center))) => (
                physical_pixel_scale(input.pixels_per_point),
                center,
                bbox_fit.map_or(display_size.x, |(width, _, _)| width),
            ),
            (FullscreenFitMode::Original, None) => (
                physical_pixel_scale(input.pixels_per_point),
                egui::Vec2::ZERO,
                display_size.x,
            ),
            (_, Some((width, height, center))) => {
                let width_fit = singleton
                    .map_or(input.viewport_rect.width() / width, |(_, gap, _)| {
                        (input.viewport_rect.width() - gap).max(1.0) / (width * 2.0)
                    });
                (
                    width_fit.min(input.viewport_rect.height() / height),
                    center,
                    width,
                )
            }
            (_, None) => {
                let width_fit = singleton.map_or(
                    input.viewport_rect.width() / display_size.x,
                    |(_, gap, _)| {
                        (input.viewport_rect.width() - gap).max(1.0) / (display_size.x * 2.0)
                    },
                );
                (
                    width_fit.min(input.viewport_rect.height() / display_size.y),
                    egui::Vec2::ZERO,
                    display_size.x,
                )
            }
        };
        let fit_scale = match input.fit_mode {
            FullscreenFitInput::SpecifiedScale {
                size, max_tenths, ..
            } if size.width.active().is_none()
                && size.height.active().is_none()
                && singleton.is_none() =>
            {
                // Page has no minimum one-point width for a real single page. Spread's
                // legacy one-point minimum is composition-specific, including gap=0.
                apply_specified_scale_limits(fit_scale, input.fit_scale_limits, max_tenths)
            }
            FullscreenFitInput::SpecifiedScale {
                size, max_tenths, ..
            } => {
                let (width, height, _) =
                    bbox_fit.unwrap_or((display_size.x, display_size.y, egui::Vec2::ZERO));
                let resolved = resolve_specified_scale(
                    input.viewport_rect.size(),
                    egui::vec2(width * if singleton.is_some() { 2.0 } else { 1.0 }, height),
                    singleton.map_or(0.0, |(_, gap, _)| gap),
                    size,
                    input.fit_scale_limits,
                    max_tenths,
                )?;
                if let Some((_, gap, _)) = singleton.as_mut() {
                    *gap = resolved.gap;
                }
                resolved.scale
            }
            FullscreenFitInput::Legacy(_)
            | FullscreenFitInput::Raster { .. }
            | FullscreenFitInput::SourceLayout { .. } => input.fit_scale_limits.apply(fit_scale),
            FullscreenFitInput::CanonicalPage { .. } => fit_scale,
        };
        let (total_scale, base_center) = match input.placement.zoom_pan() {
            Some((zoom, pan)) => (fit_scale * zoom, input.viewport_rect.center() + pan),
            None => (fit_scale, input.viewport_rect.center()),
        };
        if !total_scale.is_finite() || total_scale <= 0.0 {
            return None;
        }
        let slot_offset = singleton.map_or(0.0, |(side, gap, scale_gap_with_zoom)| {
            let gap = if scale_gap_with_zoom {
                input
                    .placement
                    .zoom_pan()
                    .map_or(gap, |(zoom, _)| gap * zoom)
            } else {
                gap
            };
            let magnitude = (visible_width * total_scale + gap) * 0.5;
            match side.side() {
                SingletonSpreadPlacement::Left | SingletonSpreadPlacement::LeftWhite => -magnitude,
                SingletonSpreadPlacement::Right | SingletonSpreadPlacement::RightWhite => magnitude,
                SingletonSpreadPlacement::Center => 0.0,
            }
        });
        let center = base_center + egui::vec2(slot_offset, 0.0) - content_center * total_scale;
        let full_image_rect = egui::Rect::from_center_size(center, display_size * total_scale);
        if matches!(
            input.fit_mode,
            FullscreenFitInput::SpecifiedScale { .. }
                | FullscreenFitInput::CanonicalPage { .. }
                | FullscreenFitInput::Raster { .. }
        ) {
            Self::from_layout_rect(input, full_image_rect)
        } else {
            Self::from_resolved_rect(input, full_image_rect)
        }
    }

    /// Bind a stable full-page layout frame to the sampler raster, without stretching.
    /// The frame belongs to the fit/composition owner and survives raster aspect rounding.
    pub(crate) fn from_layout_rect(
        input: DisplayedImageGeometryInput,
        layout_full_image_rect: egui::Rect,
    ) -> Option<Self> {
        if !rect_is_valid(layout_full_image_rect) || !size_is_valid(input.texture_size) {
            return None;
        }
        let texture_display = rotated_size(input.texture_size, input.rotation);
        let contain = (layout_full_image_rect.width() / texture_display.x)
            .min(layout_full_image_rect.height() / texture_display.y);
        let full_image_rect = egui::Rect::from_center_size(
            layout_full_image_rect.center(),
            texture_display * contain,
        );
        let mut geometry = Self::from_resolved_rect(input, full_image_rect)?;
        geometry.layout_full_image_rect = layout_full_image_rect;
        geometry.placement_frame = layout_full_image_rect;
        Some(geometry)
    }

    /// 見開き・連結読みのレイアウトが先に確定させた画像全体矩形から transform を構築する。
    pub(crate) fn from_resolved_rect(
        input: DisplayedImageGeometryInput,
        full_image_rect: egui::Rect,
    ) -> Option<Self> {
        if !rect_is_valid(input.viewport_rect)
            || !rect_is_valid(full_image_rect)
            || !size_is_valid(input.source_size)
            || !size_is_valid(input.texture_size)
        {
            return None;
        }
        let display_size = rotated_size(input.texture_size, input.rotation);
        let scale_x = full_image_rect.width() / display_size.x;
        let scale_y = full_image_rect.height() / display_size.y;
        let total_scale = (scale_x + scale_y) * 0.5;
        if !total_scale.is_finite() || total_scale <= 0.0 {
            return None;
        }
        let placement_frame = full_image_rect;
        let full_image_rect = match input.pixel_fit {
            RectPixelFit::Texels => snap_rect_to_physical_pixels(
                full_image_rect,
                display_size,
                total_scale,
                input.pixels_per_point,
            ),
            RectPixelFit::Proportional => full_image_rect,
        };
        // 描画位置は表示空間、UV は元画像空間。**同じ矩形を両方に使わない**のが、
        // 回転時に部分矩形を丸ごと捨てていた原因だった。
        let (paint_rect, uv_rect) = effective_bbox(input.free_rotation_rad, input.content_bbox)
            .map(|source_bbox| {
                let display_bbox = rotate_bbox_to_display(source_bbox, input.rotation);
                // **貼り先と UV は同じ矩形から導く。** 寄せた表示矩形から UV を作り直さないと、
                // 1 テクセル分だけ拡大縮小が入り、寄せた意味が無くなる。
                let display_bbox = match input.pixel_fit {
                    RectPixelFit::Texels => quantize_display_bbox_to_paint_pixels(
                        display_bbox,
                        full_image_rect,
                        input.pixels_per_point,
                    ),
                    RectPixelFit::Proportional => display_bbox,
                };
                (
                    normalized_sub_rect(full_image_rect, display_bbox),
                    rotate_bbox_to_source(display_bbox, input.rotation),
                )
            })
            .unwrap_or((full_image_rect, full_uv_rect()));
        let hit_rect = rotated_rect_aabb(
            paint_rect,
            full_image_rect.center(),
            input.free_rotation_rad,
        )
        .intersect(input.viewport_rect);
        Some(Self {
            source_size: input.source_size,
            texture_size: input.texture_size,
            viewport_rect: input.viewport_rect,
            full_image_rect,
            layout_full_image_rect: full_image_rect,
            placement_frame,
            paint_rect,
            hit_rect,
            uv_rect,
            rotation: input.rotation,
            mirror_x: input.mirror_x,
            free_rotation_rad: input.free_rotation_rad,
            content_bbox: input.content_bbox,
            fit_mode: input.fit_mode.mode(),
            fit_input: input.fit_mode,
            fit_scale_limits: input.fit_scale_limits,
            placement: input.placement,
            total_scale,
            pixels_per_point: input.pixels_per_point,
            pixel_fit: input.pixel_fit,
        })
    }

    /// Sampler containment must not change the placement frame used for material adoption.
    pub(crate) fn with_placement_frame(mut self, frame: egui::Rect) -> Self {
        self.placement_frame = frame;
        self
    }

    /// 貼り先を **平行移動だけ** する。倍率・UV・寸法は動かさない。
    ///
    /// 見開きは左右のページを独立に物理ピクセルへ寄せるので、レイアウトが空けた間隔が
    /// 最終矩形では保たれない (§1.154: 1px 設定が縮小時に 2px になる)。寄せた後の整数幅が
    /// 分かってから、1 つの所有者が両方を置き直すためにこれを使う。
    ///
    /// **`from_resolved_rect` へ通し直さないこと。** あの関数は寄せ済みの矩形から倍率を
    /// 導き直すので冪等ではなく、通すたびに 1px 縮む (§1.0e で確認済み)。
    ///
    /// `offset` は**物理ピクセルの整数倍**を渡す。半端な移動は、§1.0e で揃えた
    /// 「整数サイズのテクスチャを整数位置へ貼る」を崩す。
    pub(crate) fn translated_by(self, offset: egui::Vec2) -> Self {
        let full_image_rect = self.full_image_rect.translate(offset);
        let paint_rect = self.paint_rect.translate(offset);
        // hit_rect は clip 済みなので平行移動では作り直せない。構築時と同じ式で組み直す。
        let hit_rect =
            rotated_rect_aabb(paint_rect, full_image_rect.center(), self.free_rotation_rad)
                .intersect(self.viewport_rect);
        Self {
            full_image_rect,
            layout_full_image_rect: self.layout_full_image_rect.translate(offset),
            placement_frame: self.placement_frame.translate(offset),
            paint_rect,
            hit_rect,
            ..self
        }
    }

    /// 貼り先の矩形と、そこへ貼るテクスチャを作るときの倍率。
    ///
    /// **2 つで 1 つの答え。** リサンプラは倍率から整数サイズのテクスチャを作り、
    /// その結果をこの矩形へ貼る。片方をここから取り、もう片方を呼び出し側で計算すると、
    /// 整数サイズのテクスチャを小数サイズの矩形へ貼ることになり、egui/wgpu が
    /// **もう一度バイリニアで貼り直す**ので Lanczos の結果がボケる (backlog §1.0e)。
    /// 対で返すのは、呼び出し側がその 2 つを別々に綴れないようにするため —
    /// 実際に detached の焼き込み 2 か所が、矩形は transform から取りながら倍率だけ
    /// 自前の `min()` で計算していた。
    pub(crate) fn paint_geometry(&self) -> (egui::Rect, f32) {
        (self.full_image_rect, self.total_scale)
    }

    pub(crate) fn screen_to_source(&self, screen: egui::Pos2) -> egui::Pos2 {
        let p = self.screen_to_source_normalized(screen);
        egui::pos2(p.x * self.source_size.x, p.y * self.source_size.y)
    }

    #[allow(dead_code)]
    pub(crate) fn source_to_screen(&self, source: egui::Pos2) -> egui::Pos2 {
        self.source_normalized_to_screen(egui::pos2(
            source.x / self.source_size.x.max(EPSILON),
            source.y / self.source_size.y.max(EPSILON),
        ))
    }

    pub(crate) fn screen_to_source_normalized(&self, screen: egui::Pos2) -> egui::Pos2 {
        let p = rotate_about(
            screen,
            self.full_image_rect.center(),
            -self.free_rotation_rad,
        );
        let p = self.display_mirror().map_or(p, |mirror| mirror.map(p));
        let u = (p.x - self.full_image_rect.left()) / self.full_image_rect.width().max(EPSILON);
        let v = (p.y - self.full_image_rect.top()) / self.full_image_rect.height().max(EPSILON);
        let (s, t) = inverse_uv(self.rotation, u, v);
        egui::pos2(s, t)
    }

    pub(crate) fn source_normalized_to_screen(&self, source: egui::Pos2) -> egui::Pos2 {
        let (u, v) = forward_uv(self.rotation, source.x, source.y);
        let p = egui::pos2(
            self.full_image_rect.left() + u * self.full_image_rect.width(),
            self.full_image_rect.top() + v * self.full_image_rect.height(),
        );
        let p = self.display_mirror().map_or(p, |mirror| mirror.map(p));
        rotate_about(p, self.full_image_rect.center(), self.free_rotation_rad)
    }

    /// Returns the shared fullscreen pan that places `source` at the viewport center.
    ///
    /// The resolved transform already owns every fit, trim, and rotation decision. Changing
    /// pan only translates that resolved geometry, so the inverse is the current pan plus the
    /// screen-space delta from the source point to the viewport center.
    pub(crate) fn pan_to_center_source_normalized(
        &self,
        source: egui::Pos2,
        current_pan: egui::Vec2,
    ) -> egui::Vec2 {
        current_pan + (self.viewport_rect.center() - self.source_normalized_to_screen(source))
    }

    pub(crate) fn contains_screen(&self, screen: egui::Pos2) -> bool {
        self.viewport_rect.contains(screen)
            && self.hit_rect.contains(screen)
            && self
                .uv_rect
                .contains(self.screen_to_source_normalized(screen))
    }

    pub(crate) fn screen_px_per_source_px(&self, source_size: egui::Vec2) -> f32 {
        let display_size = rotated_size(source_size, self.rotation);
        let sx = self.full_image_rect.width() / display_size.x.max(EPSILON);
        let sy = self.full_image_rect.height() / display_size.y.max(EPSILON);
        (sx + sy) * 0.5
    }

    /// Returns the source UV rectangle that is both inside the active display trim
    /// and visible through the current viewport/paint clip. Free rotation can make
    /// the exact visible source shape non-rectangular, so the smallest axis-aligned
    /// source rectangle containing that polygon is returned.
    pub(crate) fn visible_source_uv_rect(&self, clip_rect: egui::Rect) -> Option<egui::Rect> {
        let clip_rect = self.viewport_rect.intersect(clip_rect);
        if !rect_is_valid(clip_rect) {
            return None;
        }
        let source_corners = [
            self.uv_rect.left_top(),
            self.uv_rect.right_top(),
            self.uv_rect.right_bottom(),
            self.uv_rect.left_bottom(),
        ];
        let mut visible_polygon = source_corners
            .into_iter()
            .map(|source| self.source_normalized_to_screen(source))
            .collect::<Vec<_>>();
        for edge in 0..4 {
            visible_polygon = clip_polygon_to_rect_edge(&visible_polygon, clip_rect, edge);
            if visible_polygon.is_empty() {
                return None;
            }
        }

        let mut min = egui::pos2(f32::INFINITY, f32::INFINITY);
        let mut max = egui::pos2(f32::NEG_INFINITY, f32::NEG_INFINITY);
        for screen in visible_polygon {
            let source = self.screen_to_source_normalized(screen);
            min.x = min.x.min(source.x);
            min.y = min.y.min(source.y);
            max.x = max.x.max(source.x);
            max.y = max.y.max(source.y);
        }
        let visible = egui::Rect::from_min_max(min, max).intersect(self.uv_rect);
        rect_is_valid(visible).then_some(visible)
    }

    /// 可視領域だけをリサンプルして貼るときの、**読む範囲と出力テクセル数の対**。
    ///
    /// **2 つで 1 つの答え。** 出力テクセル数をリサンプラ側で「元画像の長さ × 倍率」から
    /// 出し直すと、貼り先と最大 1px 食い違う。倍率はスカラなので、全体矩形を画素へ
    /// 寄せたときの端数を持てないためである。全体が `W` 物理 px に寄っていて部分が `k` px
    /// のとき、再計算は `k × (D·s / W)` になり、`D·s` と `W` の差 (最大 0.5px) が `k/W` 倍
    /// されて効く。`k` が `W` に近いほど 0.5px 側へ寄り、`physical_pixel_extent` の
    /// floor に落ちて `k-1` になる。だから**貼り先を決めたここが、そのまま出力テクセル数も
    /// 返す** (backlog §1.161)。
    ///
    /// 範囲は `full_image_rect` と同じ格子へ寄せる。寄せないと clip 由来の辺だけが
    /// 小数のまま残り、整数サイズの出力を小数位置へ貼ることになる。
    pub(crate) fn visible_region_request(
        &self,
        clip_rect: egui::Rect,
    ) -> Option<VisibleRegionRequest> {
        let visible = self.visible_source_uv_rect(clip_rect)?;
        let display = rotate_bbox_to_display(visible, self.rotation);
        let display = match self.pixel_fit {
            RectPixelFit::Texels => quantize_display_bbox_to_paint_pixels(
                display,
                self.full_image_rect,
                self.pixels_per_point,
            ),
            RectPixelFit::Proportional => display,
        };
        let pixels_per_point = normalized_pixels_per_point(self.pixels_per_point);
        let extent = |fraction: f32, full_len: f32| {
            let px = (fraction * full_len * pixels_per_point).round();
            px.is_finite().then(|| (px.max(1.0)) as u32)
        };
        let target_display = [
            extent(display.width(), self.full_image_rect.width())?,
            extent(display.height(), self.full_image_rect.height())?,
        ];
        Some(VisibleRegionRequest {
            source_uv_rect: rotate_bbox_to_source(display, self.rotation),
            // リサンプラは元テクスチャの軸で数える。表示は回転後の軸なので戻す。
            target_size: unrotated_size_px(target_display, self.rotation),
        })
    }

    /// Keep the partial material's actual screen span paired with its source
    /// window. Canonical page geometry may use a completely different pixel
    /// density than the crop sampler (including independent resize rounding).
    pub(crate) fn visible_region_request_for_coverage(
        &self,
        clip_rect: egui::Rect,
        coverage: egui::Rect,
    ) -> Option<VisibleRegionRequest> {
        let request = self.visible_region_request(clip_rect)?;
        if coverage == full_uv_rect() {
            return Some(request);
        }
        let source_uv_rect = request.source_uv_rect.intersect(coverage);
        if !rect_is_valid(source_uv_rect) {
            return None;
        }
        let display = rotate_bbox_to_display(source_uv_rect, self.rotation);
        let ppp = normalized_pixels_per_point(self.pixels_per_point);
        let extent = |fraction: f32, full_len: f32| {
            let pixels = (fraction * full_len * ppp).round();
            pixels.is_finite().then(|| pixels.max(1.0) as u32)
        };
        Some(VisibleRegionRequest {
            source_uv_rect,
            target_size: unrotated_size_px(
                [
                    extent(display.width(), self.full_image_rect.width())?,
                    extent(display.height(), self.full_image_rect.height())?,
                ],
                self.rotation,
            ),
        })
    }

    pub(crate) fn paint_texture(
        &self,
        painter: &egui::Painter,
        texture_id: egui::TextureId,
        tint: egui::Color32,
    ) {
        let display_uvs = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let positions = self.paint_quad().positions;
        let mut mesh = egui::Mesh::with_texture(texture_id);
        for (index, (u, v)) in display_uvs.into_iter().enumerate() {
            let (source_u, source_v) = inverse_uv(self.rotation, u, v);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: positions[index],
                uv: egui::pos2(
                    self.uv_rect.left() + source_u * self.uv_rect.width(),
                    self.uv_rect.top() + source_v * self.uv_rect.height(),
                ),
                color: tint,
            });
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        painter.add(egui::Shape::mesh(mesh));
    }

    /// Return the same final quad used by [`Self::paint_texture`]. Image-local
    /// underlays must use this instead of the axis-aligned hit rectangle.
    pub(crate) fn paint_quad(&self) -> ImagePaintQuad {
        ImagePaintQuad::from_rect(
            self.paint_rect,
            self.full_image_rect.center(),
            self.free_rotation_rad,
            self.display_mirror(),
        )
    }
}

impl DisplayedImageTransform {
    pub(crate) fn with_display_mirror(mut self, mirror_x: bool) -> Self {
        self.geometry = self.geometry.with_display_mirror(mirror_x);
        self
    }

    pub(crate) fn from_geometry(page_idx: usize, geometry: DisplayedImageGeometry) -> Self {
        Self { page_idx, geometry }
    }

    pub(crate) fn resolve(input: DisplayedImageTransformInput) -> Option<Self> {
        let page_idx = input.page_idx;
        DisplayedImageGeometry::resolve(input.without_page())
            .map(|geometry| Self { page_idx, geometry })
    }

    pub(crate) fn from_resolved_rect(
        input: DisplayedImageTransformInput,
        full_image_rect: egui::Rect,
    ) -> Option<Self> {
        let page_idx = input.page_idx;
        DisplayedImageGeometry::from_resolved_rect(input.without_page(), full_image_rect)
            .map(|geometry| Self { page_idx, geometry })
    }

    #[cfg(test)]
    pub(crate) fn from_layout_rect(
        input: DisplayedImageTransformInput,
        layout_full_image_rect: egui::Rect,
    ) -> Option<Self> {
        let page_idx = input.page_idx;
        DisplayedImageGeometry::from_layout_rect(input.without_page(), layout_full_image_rect)
            .map(|geometry| Self { page_idx, geometry })
    }

    pub(crate) fn translated_by(self, offset: egui::Vec2) -> Self {
        Self {
            page_idx: self.page_idx,
            geometry: self.geometry.translated_by(offset),
        }
    }

    pub(crate) fn with_coordinate_source_size(mut self, source_size: egui::Vec2) -> Self {
        self.geometry.source_size = source_size;
        self
    }
}

/// 可視領域リサンプルの要求。**片方だけ取り出して使わない。**
///
/// 由来は [`DisplayedImageTransform::visible_region_request`]。読む範囲と出力テクセル数を
/// 別々の所有者が決めると、整数サイズのテクスチャが小数サイズの貼り先へ載って
/// egui/wgpu がもう一度 Linear を掛ける (backlog §1.0e / §1.161)。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VisibleRegionRequest {
    /// リサンプラが読む元画像の範囲 (0..1、元画像空間)。
    pub(crate) source_uv_rect: egui::Rect,
    /// その範囲の出力テクセル数 (元テクスチャの軸)。**貼り先の物理ピクセル数と同じ。**
    pub(crate) target_size: [u32; 2],
}

impl VisibleRegionRequest {
    /// 全体をそのまま貼る場所 (transform を通らない detached の backstop など) 用。
    pub(crate) fn full(target_size: [u32; 2]) -> Self {
        Self {
            source_uv_rect: full_uv_rect(),
            target_size,
        }
    }
}

/// [`rotated_size`] の逆。回転後の表示軸で数えた寸法を、元テクスチャの軸へ戻す。
fn unrotated_size_px(size: [u32; 2], rotation: Rotation) -> [u32; 2] {
    match rotation {
        Rotation::Cw90 | Rotation::Cw270 => [size[1], size[0]],
        Rotation::None | Rotation::Cw180 => size,
    }
}

/// One mapping boundary for partial source material and a native ROI within it.
/// Coverage is immutable material provenance; the requested source region is
/// display trim/split. Neither changes the full-image fit frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SourceRegionTextureQuad {
    pub(crate) positions: [egui::Pos2; 4],
    pub(crate) uv: [egui::Pos2; 4],
    #[cfg(test)]
    pub(crate) source_uv_rect: egui::Rect,
}

pub(crate) fn source_region_texture_quad(
    full_image_rect: egui::Rect,
    rotation: Rotation,
    free_rotation_rad: f32,
    display_mirror: Option<DisplayMirrorAxis>,
    coverage: egui::Rect,
    requested: egui::Rect,
    native_sampler_roi: Option<egui::Rect>,
) -> Option<SourceRegionTextureQuad> {
    if !rect_is_valid(full_image_rect)
        || !rect_is_valid(coverage)
        || !rect_is_valid(requested)
        || !free_rotation_rad.is_finite()
    {
        return None;
    }
    let sampler_roi = native_sampler_roi.unwrap_or_else(full_uv_rect);
    if !rect_is_valid(sampler_roi) {
        return None;
    }
    let material_source = normalized_sub_rect(coverage, sampler_roi);
    let source_uv_rect = requested.intersect(coverage).intersect(material_source);
    if !rect_is_valid(source_uv_rect) {
        return None;
    }
    let corners = [
        source_uv_rect.left_top(),
        source_uv_rect.right_top(),
        source_uv_rect.right_bottom(),
        source_uv_rect.left_bottom(),
    ];
    let positions = corners.map(|source| {
        let (u, v) = forward_uv(rotation, source.x, source.y);
        let position = egui::pos2(
            full_image_rect.left() + u * full_image_rect.width(),
            full_image_rect.top() + v * full_image_rect.height(),
        );
        let position = display_mirror.map_or(position, |mirror| mirror.map(position));
        rotate_about(position, full_image_rect.center(), free_rotation_rad)
    });
    let uv = corners.map(|source| {
        egui::pos2(
            ((source.x - material_source.min.x) / material_source.width()).clamp(0.0, 1.0),
            ((source.y - material_source.min.y) / material_source.height()).clamp(0.0, 1.0),
        )
    });
    Some(SourceRegionTextureQuad {
        positions,
        uv,
        #[cfg(test)]
        source_uv_rect,
    })
}

impl DisplayedImageGeometry {
    pub(crate) fn material_quad(
        &self,
        coverage: egui::Rect,
        native_sampler_roi: Option<egui::Rect>,
    ) -> Option<SourceRegionTextureQuad> {
        source_region_texture_quad(
            self.full_image_rect,
            self.rotation,
            self.free_rotation_rad,
            self.display_mirror(),
            coverage,
            self.uv_rect,
            native_sampler_roi,
        )
    }

    pub(crate) fn paint_material_texture(
        &self,
        painter: &egui::Painter,
        texture_id: egui::TextureId,
        coverage: egui::Rect,
        native_sampler_roi: Option<egui::Rect>,
        tint: egui::Color32,
    ) {
        paint_source_coverage_texture(
            painter,
            texture_id,
            self.full_image_rect,
            self.rotation,
            self.free_rotation_rad,
            self.display_mirror(),
            coverage,
            self.uv_rect,
            native_sampler_roi,
            tint,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_source_coverage_texture(
    painter: &egui::Painter,
    texture_id: egui::TextureId,
    full_image_rect: egui::Rect,
    rotation: Rotation,
    free_rotation_rad: f32,
    display_mirror: Option<DisplayMirrorAxis>,
    coverage: egui::Rect,
    requested: egui::Rect,
    native_sampler_roi: Option<egui::Rect>,
    tint: egui::Color32,
) {
    let Some(quad) = source_region_texture_quad(
        full_image_rect,
        rotation,
        free_rotation_rad,
        display_mirror,
        coverage,
        requested,
        native_sampler_roi,
    ) else {
        return;
    };
    let mut mesh = egui::Mesh::with_texture(texture_id);
    mesh.vertices
        .extend(
            quad.positions
                .into_iter()
                .zip(quad.uv)
                .map(|(pos, uv)| egui::epaint::Vertex {
                    pos,
                    uv,
                    color: tint,
                }),
        );
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DisplayedPage {
    pub(crate) transform: DisplayedImageTransform,
    occurrence: crate::ui_fullscreen::SpreadPageOccurrence,
    /// Fixed, physically quantized gap and screen side used by the layout producer.
    pub(crate) spread_gap: Option<(SingletonSpreadPlacement, f32)>,
}

impl DisplayedPage {
    pub(crate) fn new(transform: DisplayedImageTransform) -> Self {
        let page_idx = transform.page_idx;
        Self {
            transform,
            spread_gap: None,
            occurrence: crate::ui_fullscreen::SpreadPageOccurrence {
                idx: page_idx,
                role: crate::ui_fullscreen::SpreadPageRole::Navigation,
                navigation_anchor_idx: page_idx,
            },
        }
    }

    pub(crate) fn with_occurrence(
        transform: DisplayedImageTransform,
        occurrence: crate::ui_fullscreen::SpreadPageOccurrence,
    ) -> Self {
        debug_assert_eq!(transform.page_idx, occurrence.idx);
        Self {
            transform,
            occurrence,
            spread_gap: None,
        }
    }

    pub(crate) fn page_idx(self) -> usize {
        self.transform.page_idx
    }

    pub(crate) fn occurrence(self) -> crate::ui_fullscreen::SpreadPageOccurrence {
        self.occurrence
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FullscreenPageLayoutKind {
    #[default]
    Empty,
    Single,
    Spread,
    Continuous,
}

/// 1 フレームで実際に描画されたページ列と、その screen/source transform。
///
/// ページは画面上の描画順で保持する。gap はどのページにも属さず、gap が 0 の共有境界は
/// 先に描画されたページへ決定論的に割り当てる。
#[derive(Clone, Debug, Default)]
pub(crate) struct FullscreenPageLayout {
    kind: FullscreenPageLayoutKind,
    pages: Vec<DisplayedPage>,
    pub(crate) drawn_unit: Option<crate::ui_fullscreen::in_page_scroll::FsDrawnUnitStamp>,
    pub(crate) continuous_boundary: Option<
        std::sync::Arc<
            crate::ui_fullscreen::operation_script_page_state::ContinuousReadingBoundarySnapshot,
        >,
    >,
    /// Accepted material geometry, paired with the displayed page rather than viewer state.
    pub(crate) plane_cover: Option<Box<PlaneCoverRecord>>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaneSingleCoverRecord {
    pub(crate) anchor: crate::plane_view::PlaneViewAnchor,
    pub(crate) input: DisplayedImageTransformInput,
    pub(crate) layout_source_size: Option<egui::Vec2>,
    pub(crate) material: crate::plane_view_wgpu::PlaneMaterialDescription,
}

/// Only material-side values survive the paint boundary. Rotation, trim, fitting and viewport
/// are supplied by the current pass before predicting any input.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaneSpreadPageRecord {
    pub(crate) layout_size: egui::Vec2,
    pub(crate) source_size: egui::Vec2,
    pub(crate) material: crate::plane_view_wgpu::PlaneMaterialDescription,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaneSpreadCoverRecord {
    pub(crate) anchor: crate::plane_view::PlaneViewAnchor,
    /// Unrotated selected layout candidates, retained even if paint fell back to thumbnails.
    pub(crate) layout_sizes: [egui::Vec2; 2],
    pub(crate) pages: [PlaneSpreadPageRecord; 2],
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum PlaneCoverRecord {
    Single(PlaneSingleCoverRecord),
    Spread(PlaneSpreadCoverRecord),
}

impl PlaneCoverRecord {
    pub(crate) fn anchor(self) -> crate::plane_view::PlaneViewAnchor {
        match self {
            Self::Single(record) => record.anchor,
            Self::Spread(record) => record.anchor,
        }
    }
}

impl FullscreenPageLayout {
    pub(crate) fn begin(&mut self, kind: FullscreenPageLayoutKind) {
        self.pages.clear();
        self.drawn_unit = None;
        self.continuous_boundary = None;
        self.plane_cover = None;
        self.kind = kind;
    }

    pub(crate) fn clear(&mut self) {
        self.begin(FullscreenPageLayoutKind::Empty);
    }

    /// Publish one completed paint and its accepted material at the same boundary.
    pub(crate) fn publish_single(
        &mut self,
        transform: DisplayedImageTransform,
        plane_cover: Option<PlaneCoverRecord>,
    ) {
        debug_assert!(plane_cover.is_none_or(|record| matches!(record,
            PlaneCoverRecord::Single(record) if record.input.page_idx == transform.page_idx)));
        self.begin(FullscreenPageLayoutKind::Single);
        self.push(transform);
        // One small allocation per published pass keeps the inline layout small (App size test).
        self.plane_cover = plane_cover.map(Box::new);
    }

    pub(crate) fn push(&mut self, transform: DisplayedImageTransform) {
        self.plane_cover = None;
        self.pages.push(DisplayedPage::new(transform));
    }

    pub(crate) fn push_occurrence(
        &mut self,
        transform: DisplayedImageTransform,
        occurrence: crate::ui_fullscreen::SpreadPageOccurrence,
    ) {
        self.plane_cover = None;
        self.pages
            .push(DisplayedPage::with_occurrence(transform, occurrence));
    }

    pub(crate) fn push_spread_occurrence(
        &mut self,
        transform: DisplayedImageTransform,
        occurrence: crate::ui_fullscreen::SpreadPageOccurrence,
        side: SingletonSpreadPlacement,
        gap: f32,
    ) {
        self.plane_cover = None;
        let mut page = DisplayedPage::with_occurrence(transform, occurrence);
        page.spread_gap = Some((side, gap));
        self.pages.push(page);
    }

    /// Rebind a paged layout to the role-aware composition that produced it.
    /// Index and screen order must already match; this method never changes geometry.
    pub(crate) fn rebind_occurrences(
        &mut self,
        occurrences: &[crate::ui_fullscreen::SpreadPageOccurrence],
    ) -> bool {
        if self.pages.len() != occurrences.len()
            || self
                .pages
                .iter()
                .zip(occurrences)
                .any(|(page, occurrence)| page.page_idx() != occurrence.idx)
        {
            return false;
        }
        for (page, occurrence) in self.pages.iter_mut().zip(occurrences) {
            page.occurrence = *occurrence;
        }
        true
    }

    pub(crate) fn hit_test(&self, pos: egui::Pos2) -> Option<&DisplayedPage> {
        self.pages
            .iter()
            .find(|page| page.transform.contains_screen(pos))
    }

    /// `pos` を含むページ。無ければ、`pos` を中心とする `window_size` 四方の窓と重なる
    /// ページのうち `pos` にいちばん近いものを返す。
    ///
    /// ルーペのように「カーソルが画像の外へ出ても、拡大窓に画像が残っている間は対象を
    /// 保ちたい」処理のための拡張。窓と重ならなくなれば `None` を返すので、拡大するものが
    /// 無い状態で対象を持ち続けることはない。`window_size` が 0 なら `hit_test` と同じ。
    pub(crate) fn hit_test_or_nearest_in_window(
        &self,
        pos: egui::Pos2,
        window_size: f32,
    ) -> Option<&DisplayedPage> {
        if let Some(page) = self.hit_test(pos) {
            return Some(page);
        }
        let window = egui::Rect::from_center_size(pos, egui::Vec2::splat(window_size.max(0.0)));
        self.pages
            .iter()
            .filter_map(|page| {
                let rect = page
                    .transform
                    .hit_rect
                    .intersect(page.transform.viewport_rect);
                (rect.is_positive() && rect.intersects(window))
                    .then(|| (page, rect.distance_sq_to_pos(pos)))
            })
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(page, _)| page)
    }

    /// 直近のフレームで**実際に描いたページ**の index。
    ///
    /// 「いま画面に出ているのはどれか」の読み取り専用の正本。見開きなら 2 枚、連結読みなら
    /// 可視ユニットのぶんだけ入る。アニメーションの次コマ期限をここから集めることで、
    /// 現在ページ以外のコマ送りが止まるのを防ぐ (§1.157、Codex Sol の指摘 1)。
    pub(crate) fn displayed_pages(&self) -> impl Iterator<Item = &DisplayedPage> {
        self.pages.iter()
    }

    pub(crate) fn page_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.pages.iter().map(|page| page.transform.page_idx)
    }

    pub(crate) fn navigation_page_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.pages.iter().filter_map(|page| {
            (page.occurrence.role == crate::ui_fullscreen::SpreadPageRole::Navigation)
                .then_some(page.transform.page_idx)
        })
    }

    pub(crate) fn page_by_idx(&self, page_idx: usize) -> Option<&DisplayedPage> {
        self.pages.iter().find(|page| page.page_idx() == page_idx)
    }

    pub(crate) fn page_by_occurrence(
        &self,
        occurrence: crate::ui_fullscreen::SpreadPageOccurrence,
    ) -> Option<&DisplayedPage> {
        self.pages.iter().find(|page| page.occurrence == occurrence)
    }

    /// Find a displayed source within one navigation unit. Continuous final-cover display can
    /// show source index 0 twice at once (the first unit and the last unit's supplement), so the
    /// source index alone is not enough to select the geometry that belongs to the current unit.
    pub(crate) fn page_by_idx_for_navigation_anchor(
        &self,
        page_idx: usize,
        navigation_anchor_idx: usize,
    ) -> Option<&DisplayedPage> {
        self.pages.iter().find(|page| {
            page.page_idx() == page_idx
                && page.occurrence.navigation_anchor_idx == navigation_anchor_idx
        })
    }

    pub(crate) fn kind(&self) -> FullscreenPageLayoutKind {
        self.kind
    }

    pub(crate) fn single_page(&self) -> Option<&DisplayedPage> {
        if self.kind != FullscreenPageLayoutKind::Single || self.pages.len() != 1 {
            return None;
        }
        self.pages.first()
    }

    pub(crate) fn spread_pair(&self) -> Option<(usize, usize)> {
        if self.kind != FullscreenPageLayoutKind::Spread || self.pages.len() != 2 {
            return None;
        }
        Some((self.pages[0].page_idx(), self.pages[1].page_idx()))
    }

    pub(crate) fn spread_occurrences(
        &self,
    ) -> Option<[crate::ui_fullscreen::SpreadPageOccurrence; 2]> {
        if self.kind != FullscreenPageLayoutKind::Spread || self.pages.len() != 2 {
            return None;
        }
        Some([self.pages[0].occurrence(), self.pages[1].occurrence()])
    }

    pub(crate) fn navigation_spread_pair(&self) -> Option<(usize, usize)> {
        if self.kind != FullscreenPageLayoutKind::Spread {
            return None;
        }
        let pages = self.navigation_page_indices().collect::<Vec<_>>();
        (pages.len() == 2).then(|| (pages[0], pages[1]))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ZTransformInput {
    pub(crate) image: DisplayedImageTransformInput,
    pub(crate) active: bool,
    pub(crate) factor: f32,
    pub(crate) cursor: egui::Pos2,
    pub(crate) pan_band: egui::Rect,
}

/// Screen-space basis shared by Z cursor mapping and aim-frame drawing.
///
/// Resolve this once per Z transform with the caller's actual draw scale. Keeping that content
/// rect and its cursor-mapping intersection in one value prevents the two consumers from deriving
/// different geometry; `content_fit` may exceed contain for spread Width/Height/Original modes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ZAimBasis {
    view_rect: egui::Rect,
    content_rect: egui::Rect,
    cursor_mapping_rect: egui::Rect,
    content_fit: f32,
}

impl ZAimBasis {
    pub(crate) fn resolve(
        view_rect: egui::Rect,
        pan_band: egui::Rect,
        content_size: egui::Vec2,
        content_fit: f32,
    ) -> Self {
        if !rect_is_valid(view_rect)
            || !size_is_valid(content_size)
            || !content_fit.is_finite()
            || content_fit <= 0.0
        {
            return Self {
                view_rect,
                content_rect: view_rect,
                cursor_mapping_rect: pan_band,
                content_fit: 1.0,
            };
        }

        let content_half_size = content_size * (content_fit * 0.5);
        let content_rect = egui::Rect::from_min_max(
            view_rect.center() - content_half_size,
            view_rect.center() + content_half_size,
        );
        let intersection = content_rect.intersect(pan_band);
        let cursor_mapping_rect = if rect_is_valid(intersection)
            && intersection.width() >= MIN_Z_AIM_MAPPING_SPAN_POINTS
            && intersection.height() >= MIN_Z_AIM_MAPPING_SPAN_POINTS
        {
            intersection
        } else {
            pan_band
        };

        Self {
            view_rect,
            content_rect,
            cursor_mapping_rect,
            content_fit,
        }
    }

    pub(crate) fn content_rect(self) -> egui::Rect {
        self.content_rect
    }

    pub(crate) fn content_fit(self) -> f32 {
        self.content_fit
    }

    #[cfg(test)]
    pub(crate) fn cursor_mapping_rect(self) -> egui::Rect {
        self.cursor_mapping_rect
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ResolvedZTransform {
    pub(crate) transform: DisplayedImageTransform,
    pub(crate) factor: f32,
    pub(crate) aim_frame: Option<egui::Rect>,
    pub(crate) full_image_zoom: f32,
}

impl ResolvedZTransform {
    pub(crate) fn resolve(mut input: ZTransformInput) -> Option<Self> {
        let (singleton_side, singleton_gap) = match input.image.placement {
            ResolvedDisplayPlacement::Z {
                singleton_side,
                singleton_gap,
                ..
            } => (singleton_side, singleton_gap.max(0.0)),
            _ => (SingletonSpreadPlacement::Center, 0.0),
        };
        input.image.fit_mode = input.image.fit_mode.for_single_page_z();
        input.image.fit_scale_limits = FullscreenFitScaleLimits::default();
        input.image.free_rotation_rad = 0.0;
        // **Z の矩形は中間枠であって貼り先ではない。** 描く経路はこれを layout として受け取り、
        // テクスチャに合わせ直してから寄せる。ここでも寄せると「中間で 1 回・最終で 1 回」の
        // 二重丸めになり、理想フィットより 1 物理ピクセルほど小さくなる (backlog §1.0h)。
        //
        // 呼び出し側の指定ではなくここで固定するのは、上の 3 つと同じ理由 — Z の入力として
        // 意味を持たない値だから。照準枠・factor・full_image_zoom は viewport と content から
        // 決まるので、この宣言では動かない。
        input.image.pixel_fit = RectPixelFit::Proportional;
        let display_size = rotated_size(
            match input.image.fit_mode {
                FullscreenFitInput::CanonicalPage { basis } => basis.normalized_original_size(),
                FullscreenFitInput::Raster { original, .. } => original.as_vec2(),
                FullscreenFitInput::SourceLayout { basis, .. } => basis.normalized_size(),
                _ => input.image.texture_size,
            },
            input.image.rotation,
        );
        let bbox = effective_bbox(0.0, input.image.content_bbox)
            .map(|bbox| rotate_bbox_to_display(bbox, input.image.rotation));
        let (content_min, content_size) = bbox
            .map(|bbox| {
                (
                    egui::vec2(bbox.min.x * display_size.x, bbox.min.y * display_size.y),
                    egui::vec2(
                        (bbox.width() * display_size.x).max(1.0),
                        (bbox.height() * display_size.y).max(1.0),
                    ),
                )
            })
            .unwrap_or((egui::Vec2::ZERO, display_size));
        let view = input.image.viewport_rect.size();
        if singleton_side != SingletonSpreadPlacement::Center {
            return Self::resolve_singleton_spread(
                input,
                singleton_side,
                singleton_gap,
                display_size,
                content_size,
                view,
            );
        }
        let cover = (view.x / content_size.x).max(view.y / content_size.y);
        let contain = (view.x / content_size.x).min(view.y / content_size.y);
        let factor_min = if cover > 0.0 {
            (contain / cover).min(1.0)
        } else {
            1.0
        };
        let factor = input.factor.clamp(factor_min, 16.0);
        let aim_basis = ZAimBasis::resolve(
            input.image.viewport_rect,
            input.pan_band,
            content_size,
            contain,
        );
        let cursor_image = z_cursor_image_px(&aim_basis, content_min, content_size, input.cursor);
        let (zoom_pan, full_image_zoom, aim_frame) = if input.active {
            let (zoom_full, pan_full) = z_cover_zoom_pan(
                view,
                display_size,
                content_min,
                content_size,
                factor,
                cursor_image,
            );
            let resolved = if bbox.is_some() {
                z_bbox_zoom_pan_from_full(
                    zoom_full,
                    pan_full,
                    view,
                    display_size,
                    content_min,
                    content_size,
                )
            } else {
                (zoom_full, pan_full)
            };
            (Some(resolved), zoom_full, None)
        } else {
            (
                None,
                1.0,
                Some(z_aim_frame_rect(
                    &aim_basis,
                    content_min,
                    content_size,
                    factor,
                    cursor_image,
                )),
            )
        };
        input.image.placement = ResolvedDisplayPlacement::Z {
            active: input.active,
            factor,
            zoom_pan,
            singleton_side: SingletonSpreadPlacement::Center,
            singleton_gap: 0.0,
        };
        Some(Self {
            transform: DisplayedImageTransform::resolve(input.image)?,
            factor,
            aim_frame,
            full_image_zoom,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_singleton_spread(
        mut input: ZTransformInput,
        singleton_side: SingletonSpreadPlacement,
        singleton_gap: f32,
        display_size: egui::Vec2,
        content_size: egui::Vec2,
        view: egui::Vec2,
    ) -> Option<Self> {
        if !size_is_valid(view) || !size_is_valid(display_size) || !size_is_valid(content_size) {
            return None;
        }
        let contain = ((view.x - singleton_gap).max(1.0) / (content_size.x * 2.0))
            .min(view.y / content_size.y)
            .max(f32::EPSILON);
        let gap_in_content = singleton_gap / contain;
        let composite = egui::vec2(content_size.x * 2.0 + gap_in_content, content_size.y);
        let single_page_w = content_size.x;
        let factor_min = if view.x > 0.0 {
            (1.2 * single_page_w * contain / view.x).min(1.0)
        } else {
            1.0
        };
        let factor = input.factor.clamp(factor_min, 16.0);
        let aim_basis = ZAimBasis::resolve(
            input.image.viewport_rect,
            input.pan_band,
            composite,
            contain,
        );
        let cursor_comp = z_cursor_image_px(&aim_basis, egui::Vec2::ZERO, composite, input.cursor);
        let target_visible_width =
            (1.2 * single_page_w.max(1.0) / factor.max(f32::EPSILON)).max(1.0);
        let total = (view.x / target_visible_width).max(contain);
        let visible = egui::vec2(
            (view.x / total).min(composite.x),
            (view.y / total).min(composite.y),
        );
        let center_comp = egui::vec2(
            cursor_comp.x.clamp(
                visible.x * 0.5,
                (composite.x - visible.x * 0.5).max(visible.x * 0.5),
            ),
            cursor_comp.y.clamp(
                visible.y * 0.5,
                (composite.y - visible.y * 0.5).max(visible.y * 0.5),
            ),
        );
        let zoom = total / contain;
        let pan = (composite * 0.5 - center_comp) * total;
        let (zoom_pan, aim_frame) = if input.active {
            (Some((zoom, pan)), None)
        } else {
            let frame_min = aim_basis.content_rect().min
                + egui::vec2(
                    center_comp.x - visible.x * 0.5,
                    center_comp.y - visible.y * 0.5,
                ) * aim_basis.content_fit();
            (
                None,
                Some(egui::Rect::from_min_size(
                    frame_min,
                    visible * aim_basis.content_fit(),
                )),
            )
        };
        input.image.placement = ResolvedDisplayPlacement::Z {
            active: input.active,
            factor,
            zoom_pan,
            singleton_side,
            singleton_gap,
        };
        let page_fit = (view.x / display_size.x).min(view.y / display_size.y);
        let full_image_zoom = if page_fit > 0.0 {
            total / page_fit
        } else {
            1.0
        };
        Some(Self {
            transform: DisplayedImageTransform::resolve(input.image)?,
            factor,
            aim_frame,
            full_image_zoom,
        })
    }
}

pub(crate) fn physical_pixel_scale(pixels_per_point: f32) -> f32 {
    1.0 / normalized_pixels_per_point(pixels_per_point)
}

/// 点座標を物理ピクセル格子へ寄せる。
///
/// **境界の .5 は必ず同じ向き (+∞ 側) へ倒す。** `f32::round` は 0 から遠い側へ倒すので、
/// 原点をまたぐと `-500.5 → -501` / `+500.5 → +501` となり、**整数ピクセルの平行移動と
/// 丸めが可換でなくなる**。連結読みはユニットごとに原点を寄せてから間隔を積むので、
/// スクロールで座標の符号が変わった瞬間だけ隣り合うユニットの隙間が 1 物理 px 太る
/// (gap 0 の密着も外れる。v3.5.0 レビュー F12)。`(x + 0.5).floor()` は任意の整数 n について
/// `floor(x + n + 0.5) == floor(x + 0.5) + n` を満たすので、この可換性が成り立つ。
///
/// 境界のすぐ近くは [`PHYSICAL_PIXEL_TIE_EPSILON`] の幅で同じ向きへ倒す。奇数長のユニットは
/// 端がちょうど半画素になり、素の比較だと f32 の誤差で段ごとに向きが割れるため。
///
/// 正の値では `round` とほぼ同じ結果になるため、寄せ幅そのものは変わらない。
pub(crate) fn quantize_points_to_physical_pixels(points: f32, pixels_per_point: f32) -> f32 {
    let pixels_per_point = normalized_pixels_per_point(pixels_per_point);
    let pixels = points * pixels_per_point;
    if !pixels.is_finite() {
        return points;
    }
    (pixels + 0.5 + PHYSICAL_PIXEL_TIE_EPSILON).floor() / pixels_per_point
}

/// 画像 1 枚が実際に占める物理ピクセル数。
///
/// **リサンプラの出力サイズと描画矩形のサイズは、この 1 つの答えを共有する。**
/// 別々に綴ると整数サイズのテクスチャを小数サイズの矩形へ貼ることになり、
/// egui/wgpu が **もう一度バイリニアで貼り直す**ので Lanczos の結果がボケる
/// (backlog §1.0e、利用者報告 2026-08-29。他ビューア 5 本のシャープさ 104.6 に対し
/// mIV は 61.5 だった)。
///
/// 整数から 1e-3 以内なら丸め、それ以外は切り捨てる。単純な `floor` にできないのは、
/// f32 の倍率が `1440/1600` を 0.899999976 にするため — `floor(1600 * s)` が 1439、
/// `floor(1120 * s)` が 1007 と **両軸とも 1px 小さくなり**、1440x1008 へ引き伸ばされて
/// 全面がボケる。切り捨て側を残すのは、本当に端数がある倍率で 1px はみ出さないため。
pub(crate) fn physical_pixel_extent(source_len: f32, physical_scale: f32) -> u32 {
    let exact = f64::from(source_len) * f64::from(physical_scale);
    if !exact.is_finite() {
        return 1;
    }
    let nearest = exact.round();
    let resolved = if (exact - nearest).abs() <= PHYSICAL_PIXEL_EXTENT_EPSILON {
        nearest
    } else {
        exact.floor()
    };
    (resolved.max(1.0) as u32).max(1)
}

pub(crate) fn physical_scale_is_near_integer(logical_scale: f32, pixels_per_point: f32) -> bool {
    let physical_scale = logical_scale * normalized_pixels_per_point(pixels_per_point);
    if !physical_scale.is_finite() || physical_scale <= 0.0 {
        return false;
    }
    let nearest = physical_scale.round();
    nearest >= 1.0
        && (physical_scale - nearest).abs() <= PHYSICAL_SCALE_INTEGER_EPSILON * nearest.max(1.0)
}

fn normalized_pixels_per_point(pixels_per_point: f32) -> f32 {
    if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    }
}

/// 描画矩形を物理ピクセルへ寄せる。**原点もサイズも、倍率で分岐せず必ず寄せる。**
///
/// リサンプラは整数サイズのテクスチャを作るので、貼り先が小数サイズのままだと
/// egui/wgpu がもう一度バイリニアを掛け、Lanczos の結果がボケる (backlog §1.0e)。
/// サイズは [`physical_pixel_extent`] で決める — リサンプラの出力サイズと**同じ関数**なので、
/// 2 か所で丸めが割れることがない。
///
/// **かつては倍率で 3 分岐していた** (縮小=原点とサイズ / 整数倍拡大=原点だけ /
/// 端数の拡大=何もしない)。どちらの例外も成り立っていなかった:
///
/// - 端数の拡大を素通ししていたのは「出力サイズが可視領域から決まるので全体矩形を
///   寄せても一致しない」ため。だが一致しない理由は寄せが**害だから**ではなく
///   **足りないから**で、素通しでは全面表示 (可視領域 = 画像全体) すら合わない。
///   ppp 1.25 の論理 0.9 倍は物理 1.125 倍なので、ウィンドウよりわずかに小さい画像を
///   出すだけでここへ来る (backlog §1.161)。
/// - 整数倍拡大で「サイズは元から整数」としていたのも近似でしかない。整数判定は
///   相対 1e-4 の許容を持つので、大きな画像では辺が 1px 以上ずれたまま素通りする。
///
/// 足りない分 — 可視領域の出力テクセル数 — は
/// [`DisplayedImageTransform::visible_region_request`] が対で持つ。
///
/// 通常は [`DisplayedImageTransform`] 側 (`RectPixelFit`) が呼ぶ。手で矩形を組んで
/// リサンプラ出力を貼る場所 (detached の keepalive backstop など) は transform を
/// 持たないので、そこだけがこの関数を直接呼ぶ。
///
/// **倍率での分岐を戻さないこと。** 「寄せた後だから整数に揃っているはず」と前提する側が
/// 別に同じ分岐を書くと、揃っていない矩形を揃っている前提で動かして壊す
/// (§1.154 の 1 度目の修正が実際にそれで、端数のある拡大の見開きで間隔を崩した)。

pub(crate) fn snap_rect_to_physical_pixels(
    rect: egui::Rect,
    display_size: egui::Vec2,
    logical_scale: f32,
    pixels_per_point: f32,
) -> egui::Rect {
    let physical_scale = logical_scale * normalized_pixels_per_point(pixels_per_point);
    // 倍率が壊れているときは触らない。ここで寄せると `physical_pixel_extent` が
    // 下限の 1px を返し、矩形を潰す。
    if !(physical_scale.is_finite() && physical_scale > 0.0) {
        return rect;
    }
    let pixels_per_point = normalized_pixels_per_point(pixels_per_point);
    let snapped_min = egui::pos2(
        quantize_points_to_physical_pixels(rect.min.x, pixels_per_point),
        quantize_points_to_physical_pixels(rect.min.y, pixels_per_point),
    );
    let size = egui::vec2(
        physical_pixel_extent(display_size.x, physical_scale) as f32 / pixels_per_point,
        physical_pixel_extent(display_size.y, physical_scale) as f32 / pixels_per_point,
    );
    egui::Rect::from_min_size(snapped_min, size)
}

fn size_is_valid(size: egui::Vec2) -> bool {
    size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0
}

fn rect_is_valid(rect: egui::Rect) -> bool {
    rect.min.x.is_finite()
        && rect.min.y.is_finite()
        && rect.max.x.is_finite()
        && rect.max.y.is_finite()
        && rect.width() > 0.0
        && rect.height() > 0.0
}

fn clip_polygon_to_rect_edge(
    polygon: &[egui::Pos2],
    clip: egui::Rect,
    edge: usize,
) -> Vec<egui::Pos2> {
    if polygon.is_empty() {
        return Vec::new();
    }
    let inside = |point: egui::Pos2| match edge {
        0 => point.x >= clip.left(),
        1 => point.x <= clip.right(),
        2 => point.y >= clip.top(),
        _ => point.y <= clip.bottom(),
    };
    let intersection = |start: egui::Pos2, end: egui::Pos2| {
        let delta = end - start;
        let t = match edge {
            0 => (clip.left() - start.x) / delta.x,
            1 => (clip.right() - start.x) / delta.x,
            2 => (clip.top() - start.y) / delta.y,
            _ => (clip.bottom() - start.y) / delta.y,
        }
        .clamp(0.0, 1.0);
        start + delta * t
    };

    let mut output = Vec::with_capacity(polygon.len() + 2);
    let mut previous = *polygon.last().unwrap();
    let mut previous_inside = inside(previous);
    for &current in polygon {
        let current_inside = inside(current);
        if current_inside {
            if !previous_inside {
                output.push(intersection(previous, current));
            }
            output.push(current);
        } else if previous_inside {
            output.push(intersection(previous, current));
        }
        previous = current;
        previous_inside = current_inside;
    }
    output
}

fn rotated_size(size: egui::Vec2, rotation: Rotation) -> egui::Vec2 {
    match rotation {
        Rotation::Cw90 | Rotation::Cw270 => egui::vec2(size.y, size.x),
        Rotation::None | Rotation::Cw180 => size,
    }
}

/// 使える部分矩形か。**自由回転中だけ降ろす。**
///
/// 保存回転では降ろさない。以前は回転していれば無条件に捨てていたが、それは
/// `content_bbox` を fit 計算では表示空間、UV では元画像空間として二重に扱っていた
/// ためで、矩形自体は回転しても使える。空間を分けたので保存回転は扱える
/// ([rotate_bbox_to_display])。自由回転は、傾けた矩形の外接が広がる分の拡大量を
/// 解けないので従来どおり降ろす。
pub(crate) fn effective_bbox(
    free_rotation_rad: f32,
    content_bbox: Option<egui::Rect>,
) -> Option<egui::Rect> {
    content_bbox.filter(|_| !free_rotation_is_applied(free_rotation_rad))
}

/// 元画像空間の正規化部分矩形を、保存回転を反映した表示空間へ写す。
///
/// `content_bbox` は**元画像の画素から作られる** (`margin_fit::detect_content_bbox` は
/// 回転を知らない)。一方 `full_image_rect` と `display_size` は回転後の寸法なので、
/// 描画位置と fit にはこちらを使う。UV は元画像空間のまま渡す。
/// 写像は screen ↔ source と同じ [`forward_uv`] を使う (別の式を書かない)。
/// 表示空間の trim 矩形を、**出力テクスチャのテクセル境界へ寄せる**。
///
/// これが無いと、trim の端は任意の小数比なので `paint_rect` の辺も小数になる。すると
///
/// - 見開きの間隔を設定どおりにするには小数の平行移動が要り、動かした瞬間に**テクセルが
///   画素中心から外れて二度目の線形補間が起きる** (§1.0e が避けたもの)
/// - 逆に整数しか動かさないと、間隔が端数のまま残ってページごとに太さが変わる (§1.154)
///
/// どちらも「trim の端が画素境界に無い」ことが根で、両立させるには端を寄せるしかない。
/// 寄せる量は 1 出力画素未満なので、切り取り位置としては見えない。
///
/// **倍率で分岐しない。** `full_image_rect` は [`snap_rect_to_physical_pixels`] が必ず
/// 画素境界へ乗せてから渡ってくるので、寄せ先の格子はどの倍率でも存在する。かつて
/// 端数のある拡大だけ素通ししていたが、それは全体矩形が寄っていなかった時代の条件で、
/// 残すと trim 時だけ辺が小数に戻る (backlog §1.161)。
fn quantize_display_bbox_to_paint_pixels(
    bbox: egui::Rect,
    full_image_rect: egui::Rect,
    pixels_per_point: f32,
) -> egui::Rect {
    let pixels_per_point = normalized_pixels_per_point(pixels_per_point);
    let width_px = full_image_rect.width() * pixels_per_point;
    let height_px = full_image_rect.height() * pixels_per_point;
    if !(width_px.is_finite() && height_px.is_finite() && width_px >= 1.0 && height_px >= 1.0) {
        return bbox;
    }
    let axis = |min: f32, max: f32, len_px: f32| {
        let (lo, hi) = quantized_band_px(len_px, min, max);
        (lo / len_px, hi / len_px)
    };
    let (min_x, max_x) = axis(bbox.min.x, bbox.max.x, width_px);
    let (min_y, max_y) = axis(bbox.min.y, bbox.max.y, height_px);
    egui::Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
}

/// 全体矩形の 1 辺の中で、trim 後の可視帯が占める**物理ピクセルの範囲**。
///
/// **レイアウトと transform の唯一の共通入口。** 場所を空ける側と実際に描く側が別々の式で
/// 長さを出すと、その差だけ連結読みの unit 間の間隔がばらつく (backlog §1.159)。
/// 返すのは辺の先頭からの画素数で、`(lo, hi)` はどちらも整数。
pub(crate) fn quantized_band_px(len_px: f32, min: f32, max: f32) -> (f32, f32) {
    let mut lo = (min * len_px).round().clamp(0.0, len_px);
    let mut hi = (max * len_px).round().clamp(0.0, len_px);
    // 丸めて潰れたら 1 画素だけ残す。空の矩形を返すと描画も hit-test も消える。
    if hi <= lo {
        if lo >= len_px {
            lo = len_px - 1.0;
            hi = len_px;
        } else {
            hi = lo + 1.0;
        }
    }
    (lo, hi)
}

/// 元テクスチャの 1 辺と倍率から、貼り先の可視帯を物理ピクセルで数える。
///
/// [`quantized_band_px`] と [`physical_pixel_extent`] を transform と同じ順で通す。
/// レイアウトが「この unit は何画素ぶんの場所を取るか」を決めるときの入口
/// (backlog §1.159)。`source_len` は**回転後の表示軸**で数えた長さ。
pub(crate) fn visible_paint_band_px(
    source_len: f32,
    physical_scale: f32,
    min: f32,
    max: f32,
) -> (f32, f32) {
    let full_px = physical_pixel_extent(source_len, physical_scale) as f32;
    quantized_band_px(full_px, min, max)
}

/// [`rotate_bbox_to_display`] の逆。寄せた表示空間の矩形を、UV に使う元画像空間へ戻す。
fn rotate_bbox_to_source(bbox: egui::Rect, rotation: Rotation) -> egui::Rect {
    let (ax, ay) = inverse_uv(rotation, bbox.min.x, bbox.min.y);
    let (bx, by) = inverse_uv(rotation, bbox.max.x, bbox.max.y);
    egui::Rect::from_min_max(
        egui::pos2(ax.min(bx), ay.min(by)),
        egui::pos2(ax.max(bx), ay.max(by)),
    )
}

pub(crate) fn rotate_bbox_to_display(bbox: egui::Rect, rotation: Rotation) -> egui::Rect {
    let (ax, ay) = forward_uv(rotation, bbox.min.x, bbox.min.y);
    let (bx, by) = forward_uv(rotation, bbox.max.x, bbox.max.y);
    egui::Rect::from_min_max(
        egui::pos2(ax.min(bx), ay.min(by)),
        egui::pos2(ax.max(bx), ay.max(by)),
    )
}

fn full_uv_rect() -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
}

fn normalized_sub_rect(rect: egui::Rect, uv: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(
            rect.left() + rect.width() * uv.min.x,
            rect.top() + rect.height() * uv.min.y,
        ),
        egui::pos2(
            rect.left() + rect.width() * uv.max.x,
            rect.top() + rect.height() * uv.max.y,
        ),
    )
}

pub(crate) fn forward_uv(rotation: Rotation, s: f32, t: f32) -> (f32, f32) {
    match rotation {
        Rotation::None => (s, t),
        Rotation::Cw90 => (1.0 - t, s),
        Rotation::Cw180 => (1.0 - s, 1.0 - t),
        Rotation::Cw270 => (t, 1.0 - s),
    }
}

pub(crate) fn inverse_uv(rotation: Rotation, u: f32, v: f32) -> (f32, f32) {
    match rotation {
        Rotation::None => (u, v),
        Rotation::Cw90 => (v, 1.0 - u),
        Rotation::Cw180 => (1.0 - u, 1.0 - v),
        Rotation::Cw270 => (1.0 - v, u),
    }
}

#[cfg(test)]
mod bbox_space_tests {
    use super::*;

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> egui::Rect {
        egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
    }

    fn about(a: egui::Rect, b: egui::Rect) {
        for (l, r) in [
            (a.min.x, b.min.x),
            (a.min.y, b.min.y),
            (a.max.x, b.max.x),
            (a.max.y, b.max.y),
        ] {
            assert!((l - r).abs() < 1e-5, "{a:?} != {b:?}");
        }
    }

    /// 元画像の左上寄りの矩形が、回転ごとに表示空間のどこへ行くか。
    #[test]
    fn a_source_rect_lands_where_the_rotation_puts_it() {
        let source = rect(0.0, 0.0, 0.25, 0.5);
        about(
            rotate_bbox_to_display(source, Rotation::None),
            rect(0.0, 0.0, 0.25, 0.5),
        );
        // 時計回り 90 度: 上辺が右辺へ。元の「上寄り」は表示では「右寄り」。
        about(
            rotate_bbox_to_display(source, Rotation::Cw90),
            rect(0.5, 0.0, 1.0, 0.25),
        );
        about(
            rotate_bbox_to_display(source, Rotation::Cw180),
            rect(0.75, 0.5, 1.0, 1.0),
        );
        about(
            rotate_bbox_to_display(source, Rotation::Cw270),
            rect(0.0, 0.75, 0.5, 1.0),
        );
    }

    /// 90 / 270 度では縦横が入れ替わる。入れ替えを忘れると fit が縦横取り違える。
    #[test]
    fn the_quarter_turns_swap_width_and_height() {
        let source = rect(0.1, 0.2, 0.4, 0.9);
        for rotation in [Rotation::Cw90, Rotation::Cw270] {
            let display = rotate_bbox_to_display(source, rotation);
            assert!((display.width() - source.height()).abs() < 1e-5);
            assert!((display.height() - source.width()).abs() < 1e-5);
        }
        for rotation in [Rotation::None, Rotation::Cw180] {
            let display = rotate_bbox_to_display(source, rotation);
            assert!((display.width() - source.width()).abs() < 1e-5);
            assert!((display.height() - source.height()).abs() < 1e-5);
        }
    }

    /// 表示空間へ写した矩形の中心を戻すと、元の中心に一致する。
    /// `screen_to_source_normalized` と同じ `inverse_uv` を通る経路の裏取り。
    #[test]
    fn mapping_back_returns_the_source_centre() {
        let source = rect(0.2, 0.05, 0.6, 0.35);
        for rotation in [
            Rotation::None,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ] {
            let display = rotate_bbox_to_display(source, rotation);
            let (s, t) = inverse_uv(rotation, display.center().x, display.center().y);
            assert!((s - source.center().x).abs() < 1e-5, "{rotation:?}");
            assert!((t - source.center().y).abs() < 1e-5, "{rotation:?}");
        }
    }

    /// 部分矩形が降りるのは自由回転中だけ。保存回転では残る。
    #[test]
    fn only_free_rotation_drops_the_bbox() {
        let bbox = Some(rect(0.1, 0.1, 0.9, 0.9));
        assert_eq!(effective_bbox(0.0, bbox), bbox);
        assert_eq!(effective_bbox(0.2, bbox), None);
        assert_eq!(effective_bbox(0.0, None), None);
    }
}

/// Match the paint quad's no-rotation threshold at input boundaries.
pub(crate) fn free_rotation_is_applied(theta: f32) -> bool {
    !(theta.abs() <= EPSILON)
}

fn rotate_about(point: egui::Pos2, center: egui::Pos2, theta: f32) -> egui::Pos2 {
    if !free_rotation_is_applied(theta) {
        return point;
    }
    let (sin, cos) = theta.sin_cos();
    let d = point - center;
    center + egui::vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
}

fn rotated_rect_aabb(rect: egui::Rect, center: egui::Pos2, theta: f32) -> egui::Rect {
    if !free_rotation_is_applied(theta) {
        return rect;
    }
    let mut min = egui::pos2(f32::INFINITY, f32::INFINITY);
    let mut max = egui::pos2(f32::NEG_INFINITY, f32::NEG_INFINITY);
    for corner in [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ] {
        let p = rotate_about(corner, center, theta);
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    }
    egui::Rect::from_min_max(min, max)
}

/// Map a screen cursor through the content-rect/pan-band intersection resolved in `ZAimBasis`.
/// The same basis must be passed to `z_aim_frame_rect` when drawing the corresponding frame.
pub(crate) fn z_cursor_image_px(
    basis: &ZAimBasis,
    content_min: egui::Vec2,
    content_size: egui::Vec2,
    cursor: egui::Pos2,
) -> egui::Vec2 {
    let band = basis.cursor_mapping_rect;
    let nx = ((cursor.x - band.left()) / band.width().max(1.0)).clamp(0.0, 1.0);
    let ny = ((cursor.y - band.top()) / band.height().max(1.0)).clamp(0.0, 1.0);
    content_min + egui::vec2(nx * content_size.x, ny * content_size.y)
}

pub(crate) fn z_visible_source(
    view: egui::Vec2,
    content_size: egui::Vec2,
    factor: f32,
    cursor: egui::Vec2,
) -> (egui::Vec2, egui::Vec2) {
    let cover = (view.x / content_size.x.max(1.0)).max(view.y / content_size.y.max(1.0));
    let contain = (view.x / content_size.x.max(1.0)).min(view.y / content_size.y.max(1.0));
    let total = (cover * factor).max(contain).max(f32::EPSILON);
    let visible = egui::vec2(
        (view.x / total).min(content_size.x),
        (view.y / total).min(content_size.y),
    );
    let center = egui::vec2(
        cursor.x.clamp(
            visible.x * 0.5,
            (content_size.x - visible.x * 0.5).max(visible.x * 0.5),
        ),
        cursor.y.clamp(
            visible.y * 0.5,
            (content_size.y - visible.y * 0.5).max(visible.y * 0.5),
        ),
    );
    (visible, center)
}

pub(crate) fn z_cover_zoom_pan(
    view: egui::Vec2,
    display_size: egui::Vec2,
    content_min: egui::Vec2,
    content_size: egui::Vec2,
    factor: f32,
    cursor: egui::Vec2,
) -> (f32, egui::Vec2) {
    if !size_is_valid(view) || !size_is_valid(display_size) || !size_is_valid(content_size) {
        return (1.0, egui::Vec2::ZERO);
    }
    let page_fit = (view.x / display_size.x).min(view.y / display_size.y);
    let cover = (view.x / content_size.x).max(view.y / content_size.y);
    let contain = (view.x / content_size.x).min(view.y / content_size.y);
    let total = (cover * factor).max(contain);
    let zoom = if page_fit > 0.0 {
        total / page_fit
    } else {
        1.0
    };
    let (_, center) = z_visible_source(view, content_size, factor, cursor - content_min);
    let pan = (display_size * 0.5 - (content_min + center)) * total;
    (zoom, pan)
}

pub(crate) fn z_bbox_zoom_pan_from_full(
    zoom_full: f32,
    pan_full: egui::Vec2,
    view: egui::Vec2,
    display_size: egui::Vec2,
    content_min: egui::Vec2,
    content_size: egui::Vec2,
) -> (f32, egui::Vec2) {
    let page_fit = (view.x / display_size.x.max(1.0)).min(view.y / display_size.y.max(1.0));
    let contain = (view.x / content_size.x.max(1.0)).min(view.y / content_size.y.max(1.0));
    let total = zoom_full * page_fit;
    let zoom = if contain > 0.0 {
        total / contain
    } else {
        zoom_full
    };
    let pan = pan_full + (content_min + content_size * 0.5 - display_size * 0.5) * total;
    (zoom, pan)
}

pub(crate) fn z_aim_frame_rect(
    basis: &ZAimBasis,
    content_min: egui::Vec2,
    content_size: egui::Vec2,
    factor: f32,
    cursor: egui::Vec2,
) -> egui::Rect {
    if !size_is_valid(content_size) {
        return basis.content_rect;
    }
    let content_rect = basis.content_rect;
    let fit = basis.content_fit;
    let (visible, center) = z_visible_source(
        basis.view_rect.size(),
        content_size,
        factor,
        cursor - content_min,
    );
    egui::Rect::from_min_size(
        egui::pos2(
            content_rect.left() + (center.x - visible.x * 0.5) * fit,
            content_rect.top() + (center.y - visible.y * 0.5) * fit,
        ),
        visible * fit,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{
        FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS, SpecifiedScaleAxis,
        SpecifiedScaleAxisSetting,
    };

    #[test]
    fn raster_fit_retains_gpu_original_basis_separate_from_canonical_coordinates_and_sampler() {
        let original = crate::page_dims::DisplayOriginalDimensions::new(8192, 6144);
        for mode in [
            FullscreenFitMode::Page,
            FullscreenFitMode::Width,
            FullscreenFitMode::Height,
            FullscreenFitMode::Original,
        ] {
            for ppp in [1.25, 1.375, 1.5] {
                for (no_upscale, no_downscale) in [(false, false), (true, false), (false, true)] {
                    for rotation in [
                        Rotation::None,
                        Rotation::Cw90,
                        Rotation::Cw180,
                        Rotation::Cw270,
                    ] {
                        let mut value = input(mode, rotation, None);
                        value.source_size = egui::vec2(20000.0, 15000.0);
                        value.texture_size = original.as_vec2();
                        value.pixels_per_point = ppp;
                        value.fit_scale_limits = FullscreenFitScaleLimits {
                            no_upscale,
                            no_downscale,
                            pixels_per_point: ppp,
                        };
                        let expected = DisplayedImageTransform::resolve(value).unwrap();
                        value.texture_size = egui::vec2(4096.0, 3072.0);
                        value.fit_mode = value.fit_mode.with_original_display_dimensions(original);
                        let held = DisplayedImageTransform::resolve(value).unwrap();
                        rect_close(held.full_image_rect, expected.full_image_rect);
                        rect_close(held.paint_rect, expected.paint_rect);
                        assert_eq!(held.source_size, egui::vec2(20000.0, 15000.0));
                        assert_eq!(held.texture_size, egui::vec2(4096.0, 3072.0));
                        assert_eq!(held.fit_input.original_display_dimensions(), Some(original));
                        pos_close(
                            held.source_to_screen(egui::pos2(12345.0, 6789.0)),
                            expected.source_to_screen(egui::pos2(12345.0, 6789.0)),
                        );
                        if mode == FullscreenFitMode::Original && !no_upscale && !no_downscale {
                            let size = rotated_size(original.as_vec2(), rotation);
                            close(
                                held.full_image_rect.width() * ppp,
                                physical_pixel_extent(size.x, 1.35) as f32,
                            );
                            close(
                                held.full_image_rect.height() * ppp,
                                physical_pixel_extent(size.y, 1.35) as f32,
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn coverage_quad_retains_full_fit_and_source_mapping_for_every_display_mode() {
        let coverage = egui::Rect::from_min_max(
            egui::pos2(101.0 / 1200.0, 37.0 / 800.0),
            egui::pos2(903.0 / 1200.0, 709.0 / 800.0),
        );
        for fit in [
            FullscreenFitMode::Page,
            FullscreenFitMode::Width,
            FullscreenFitMode::Height,
            FullscreenFitMode::Original,
            FullscreenFitMode::SpecifiedScale,
        ] {
            for rotation in [
                Rotation::None,
                Rotation::Cw90,
                Rotation::Cw180,
                Rotation::Cw270,
            ] {
                for free in [0.0, 0.217] {
                    for requested in [
                        None,
                        Some(egui::Rect::from_min_max(
                            egui::pos2(0.2, 0.15),
                            egui::pos2(0.9, 0.85),
                        )),
                        Some(egui::Rect::from_min_max(
                            egui::Pos2::ZERO,
                            egui::pos2(0.5, 1.0),
                        )),
                        Some(egui::Rect::from_min_max(
                            egui::pos2(0.5, 0.0),
                            egui::pos2(1.0, 1.0),
                        )),
                    ] {
                        let mut value = input(FullscreenFitMode::Page, rotation, requested);
                        value.free_rotation_rad = free;
                        value.pixels_per_point = 1.375;
                        value.fit_mode = if fit == FullscreenFitMode::SpecifiedScale {
                            specified_input(
                                value.source_size,
                                crate::settings::FullscreenSpecifiedScale::default(),
                            )
                            .fit_mode
                        } else {
                            FullscreenFitInput::legacy(fit)
                        };
                        let transform = DisplayedImageTransform::resolve(value).unwrap();
                        let frame = transform.paint_quad();
                        let quad = transform.material_quad(coverage, None).unwrap();
                        assert_eq!(transform.paint_quad(), frame);
                        assert_eq!(quad.source_uv_rect, coverage.intersect(transform.uv_rect));
                        for (position, uv) in quad.positions.into_iter().zip(quad.uv) {
                            let source = egui::pos2(
                                coverage.left() + uv.x * coverage.width(),
                                coverage.top() + uv.y * coverage.height(),
                            );
                            pos_close(position, transform.source_normalized_to_screen(source));
                            pos_close(transform.screen_to_source_normalized(position), source);
                            assert!(full_uv_rect().contains(uv));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn coverage_quad_composes_native_sampler_roi_and_rejects_empty_intersection() {
        let coverage = egui::Rect::from_min_max(egui::pos2(0.2, 0.1), egui::pos2(0.8, 0.9));
        let roi = egui::Rect::from_min_max(egui::pos2(0.25, 0.125), egui::pos2(0.75, 0.875));
        let transform =
            DisplayedImageTransform::resolve(input(FullscreenFitMode::Page, Rotation::Cw270, None))
                .unwrap();
        let quad = transform.material_quad(coverage, Some(roi)).unwrap();
        rect_close(
            quad.source_uv_rect,
            egui::Rect::from_min_max(egui::pos2(0.35, 0.2), egui::pos2(0.65, 0.8)),
        );
        assert_eq!(
            quad.uv,
            [
                egui::pos2(0.0, 0.0),
                egui::pos2(1.0, 0.0),
                egui::pos2(1.0, 1.0),
                egui::pos2(0.0, 1.0)
            ]
        );
        let outside = egui::Rect::from_min_max(egui::pos2(0.9, 0.0), egui::pos2(1.0, 1.0));
        assert!(
            source_region_texture_quad(
                transform.full_image_rect,
                transform.rotation,
                0.0,
                None,
                coverage,
                outside,
                None
            )
            .is_none()
        );
    }

    fn input(
        fit_mode: FullscreenFitMode,
        rotation: Rotation,
        content_bbox: Option<egui::Rect>,
    ) -> DisplayedImageTransformInput {
        DisplayedImageTransformInput {
            mirror_x: false,
            pixel_fit: RectPixelFit::Texels,
            page_idx: 7,
            viewport_rect: egui::Rect::from_min_size(
                egui::pos2(20.0, 30.0),
                egui::vec2(900.0, 700.0),
            ),
            source_size: egui::vec2(1200.0, 800.0),
            texture_size: egui::vec2(2400.0, 1600.0),
            rotation,
            free_rotation_rad: 0.0,
            content_bbox,
            fit_mode: FullscreenFitInput::legacy(fit_mode),
            fit_scale_limits: FullscreenFitScaleLimits::default(),
            pixels_per_point: 1.0,
            placement: ResolvedDisplayPlacement::Normal {
                zoom_pan: Some((1.35, egui::vec2(23.0, -17.0))),
            },
        }
    }

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.01);
    }

    fn rect_close(a: egui::Rect, b: egui::Rect) {
        close(a.left(), b.left());
        close(a.top(), b.top());
        close(a.right(), b.right());
        close(a.bottom(), b.bottom());
    }

    fn pos_close(a: egui::Pos2, b: egui::Pos2) {
        close(a.x, b.x);
        close(a.y, b.y);
    }

    fn page_transform(page_idx: usize, rect: egui::Rect) -> DisplayedImageTransform {
        DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                pixel_fit: RectPixelFit::Texels,
                page_idx,
                viewport_rect: egui::Rect::from_min_max(
                    egui::pos2(-1000.0, -1000.0),
                    egui::pos2(1000.0, 1000.0),
                ),
                source_size: rect.size(),
                texture_size: rect.size(),
                rotation: Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            },
            rect,
        )
        .unwrap()
    }

    fn page_layout(
        kind: FullscreenPageLayoutKind,
        pages: &[(usize, egui::Rect)],
    ) -> FullscreenPageLayout {
        let mut layout = FullscreenPageLayout::default();
        layout.begin(kind);
        for &(idx, rect) in pages {
            layout.push(page_transform(idx, rect));
        }
        layout
    }

    #[test]
    fn single_page_layout_hits_only_the_displayed_page() {
        let rect = egui::Rect::from_min_max(egui::pos2(20.0, 30.0), egui::pos2(220.0, 330.0));
        let layout = page_layout(FullscreenPageLayoutKind::Single, &[(7, rect)]);

        assert_eq!(
            layout.hit_test(rect.center()).map(|page| page.page_idx()),
            Some(7)
        );
        assert!(layout.hit_test(egui::pos2(10.0, 10.0)).is_none());
    }

    /// ルーペは端の画素を見るためにカーソルを画像の外へ少し出す使い方をする。拡大窓に
    /// 画像が残っている間は対象ページを保ち、何も拡大するものが無くなったら手放す。
    #[test]
    fn nearest_page_lookup_keeps_the_page_while_the_window_still_covers_it() {
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(300.0, 400.0));
        let layout = page_layout(FullscreenPageLayoutKind::Single, &[(7, rect)]);
        let window = 100.0;

        let inside = layout
            .hit_test_or_nearest_in_window(rect.center(), window)
            .map(|page| page.page_idx());
        assert_eq!(inside, Some(7));

        // 左へ 30pt はみ出した位置。窓 (半幅 50pt) はまだ画像に届いている。
        let just_outside = layout
            .hit_test_or_nearest_in_window(egui::pos2(70.0, 250.0), window)
            .map(|page| page.page_idx());
        assert_eq!(just_outside, Some(7));

        // 半幅を超えて離れると拡大するものが無いので手放す。
        assert!(
            layout
                .hit_test_or_nearest_in_window(egui::pos2(40.0, 250.0), window)
                .is_none()
        );

        // 窓を 0 にすれば従来の hit_test と同じ。
        assert!(
            layout
                .hit_test_or_nearest_in_window(egui::pos2(70.0, 250.0), 0.0)
                .is_none()
        );
    }

    #[test]
    fn nearest_page_lookup_picks_the_closer_side_of_a_spread() {
        let left = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(200.0, 400.0));
        let right = egui::Rect::from_min_max(egui::pos2(260.0, 100.0), egui::pos2(460.0, 400.0));
        let layout = page_layout(FullscreenPageLayoutKind::Spread, &[(3, left), (4, right)]);

        // 左右どちらの窓にも入る谷間で、近い側を選ぶ。
        assert_eq!(
            layout
                .hit_test_or_nearest_in_window(egui::pos2(215.0, 250.0), 100.0)
                .map(|page| page.page_idx()),
            Some(3)
        );
        assert_eq!(
            layout
                .hit_test_or_nearest_in_window(egui::pos2(245.0, 250.0), 100.0)
                .map(|page| page.page_idx()),
            Some(4)
        );
    }

    #[test]
    fn continuous_layout_hits_cursor_page_in_vertical_and_horizontal_flows() {
        let vertical = page_layout(
            FullscreenPageLayoutKind::Continuous,
            &[
                (
                    10,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(80.0, 90.0)),
                ),
                (
                    11,
                    egui::Rect::from_min_max(egui::pos2(0.0, 110.0), egui::pos2(80.0, 200.0)),
                ),
            ],
        );
        assert_eq!(
            vertical
                .hit_test(egui::pos2(40.0, 45.0))
                .map(|p| p.page_idx()),
            Some(10)
        );
        assert_eq!(
            vertical
                .hit_test(egui::pos2(40.0, 155.0))
                .map(|p| p.page_idx()),
            Some(11)
        );
        assert_eq!(vertical.page_by_idx(11).map(|p| p.page_idx()), Some(11));
        assert!(vertical.page_by_idx(99).is_none());

        let horizontal = page_layout(
            FullscreenPageLayoutKind::Continuous,
            &[
                (
                    20,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(90.0, 80.0)),
                ),
                (
                    21,
                    egui::Rect::from_min_max(egui::pos2(110.0, 0.0), egui::pos2(200.0, 80.0)),
                ),
            ],
        );
        assert_eq!(
            horizontal
                .hit_test(egui::pos2(45.0, 40.0))
                .map(|p| p.page_idx()),
            Some(20)
        );
        assert_eq!(
            horizontal
                .hit_test(egui::pos2(155.0, 40.0))
                .map(|p| p.page_idx()),
            Some(21)
        );
    }

    #[test]
    fn repeated_cover_source_is_addressed_by_navigation_occurrence() {
        let first_rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(80.0, 100.0));
        let final_rect = egui::Rect::from_min_max(egui::pos2(0.0, 220.0), egui::pos2(80.0, 320.0));
        let mut layout = FullscreenPageLayout::default();
        layout.begin(FullscreenPageLayoutKind::Continuous);
        layout.push_occurrence(
            page_transform(0, first_rect),
            crate::ui_fullscreen::SpreadPageOccurrence::navigation(0, 0),
        );
        layout.push_occurrence(
            page_transform(0, final_rect),
            crate::ui_fullscreen::SpreadPageOccurrence::final_cover_supplement(0, 3),
        );

        assert_eq!(
            layout
                .page_by_idx_for_navigation_anchor(0, 0)
                .map(|page| page.transform.paint_rect),
            Some(first_rect)
        );
        assert_eq!(
            layout
                .page_by_idx_for_navigation_anchor(0, 3)
                .map(|page| page.transform.paint_rect),
            Some(final_rect)
        );
        assert_eq!(
            layout
                .hit_test(final_rect.center())
                .map(|page| page.occurrence()),
            Some(crate::ui_fullscreen::SpreadPageOccurrence::final_cover_supplement(0, 3))
        );
    }

    #[test]
    fn spread_layout_hits_physical_left_and_right_pages_for_ltr_and_rtl() {
        let left = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(95.0, 100.0));
        let right = egui::Rect::from_min_max(egui::pos2(105.0, 0.0), egui::pos2(200.0, 100.0));
        for (left_idx, right_idx) in [(30, 31), (31, 30)] {
            let layout = page_layout(
                FullscreenPageLayoutKind::Spread,
                &[(left_idx, left), (right_idx, right)],
            );
            assert_eq!(
                layout.hit_test(left.center()).map(|p| p.page_idx()),
                Some(left_idx)
            );
            assert_eq!(
                layout.hit_test(right.center()).map(|p| p.page_idx()),
                Some(right_idx)
            );
            assert_eq!(layout.spread_pair(), Some((left_idx, right_idx)));
        }
    }

    #[test]
    fn page_gap_is_not_hit_and_zero_gap_boundary_uses_first_page() {
        let left = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(90.0, 100.0));
        let right = egui::Rect::from_min_max(egui::pos2(110.0, 0.0), egui::pos2(200.0, 100.0));
        let with_gap = page_layout(FullscreenPageLayoutKind::Spread, &[(1, left), (2, right)]);
        assert!(with_gap.hit_test(egui::pos2(100.0, 50.0)).is_none());

        let touching_right =
            egui::Rect::from_min_max(egui::pos2(90.0, 0.0), egui::pos2(180.0, 100.0));
        let touching = page_layout(
            FullscreenPageLayoutKind::Spread,
            &[(1, left), (2, touching_right)],
        );
        assert_eq!(
            touching
                .hit_test(egui::pos2(90.0, 50.0))
                .map(|p| p.page_idx()),
            Some(1)
        );
    }

    #[test]
    fn screen_source_screen_round_trips_all_rotations() {
        for rotation in [
            Rotation::None,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ] {
            for free_rotation_rad in [0.0, 0.31, -0.57] {
                let mut value = input(FullscreenFitMode::Page, rotation, None);
                value.free_rotation_rad = free_rotation_rad;
                let transform = DisplayedImageTransform::resolve(value).unwrap();
                for source in [
                    egui::pos2(0.0, 0.0),
                    egui::pos2(1200.0, 800.0),
                    egui::pos2(317.0, 629.0),
                    egui::pos2(1199.0, 1.0),
                ] {
                    let screen = transform.source_to_screen(source);
                    let restored = transform.screen_to_source(screen);
                    close(source.x, restored.x);
                    close(source.y, restored.y);
                }
            }
        }
    }

    #[test]
    fn image_paint_quad_uses_the_trimmed_rect_for_every_saved_rotation() {
        let trim = egui::Rect::from_min_max(egui::pos2(0.15, 0.20), egui::pos2(0.85, 0.75));
        for rotation in [
            Rotation::None,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ] {
            let transform = DisplayedImageTransform::resolve(input(
                FullscreenFitMode::Page,
                rotation,
                Some(trim),
            ))
            .unwrap();
            let quad = transform.paint_quad();
            assert_eq!(quad.local_size, transform.paint_rect.size());
            for (actual, expected) in quad.positions.into_iter().zip([
                transform.paint_rect.left_top(),
                transform.paint_rect.right_top(),
                transform.paint_rect.right_bottom(),
                transform.paint_rect.left_bottom(),
            ]) {
                pos_close(actual, expected);
            }
        }
    }

    #[test]
    fn image_paint_quad_rotates_page_local_corners_instead_of_using_the_aabb() {
        let mut value = input(FullscreenFitMode::Page, Rotation::None, None);
        value.free_rotation_rad = 0.37;
        let transform = DisplayedImageTransform::resolve(value).unwrap();
        let quad = transform.paint_quad();
        let expected = [
            transform.paint_rect.left_top(),
            transform.paint_rect.right_top(),
            transform.paint_rect.right_bottom(),
            transform.paint_rect.left_bottom(),
        ]
        .map(|position| {
            rotate_about(
                position,
                transform.full_image_rect.center(),
                transform.free_rotation_rad,
            )
        });
        for (actual, expected) in quad.positions.into_iter().zip(expected) {
            pos_close(actual, expected);
        }
        assert!(
            quad.positions
                .into_iter()
                .all(|position| position != transform.hit_rect.left_top())
        );
        assert_eq!(quad.local_size, transform.paint_rect.size());
    }

    #[test]
    fn fit_rotation_and_trim_share_paint_and_hit_geometry() {
        let trim = egui::Rect::from_min_max(egui::pos2(0.15, 0.20), egui::pos2(0.85, 0.75));
        for fit_mode in [
            FullscreenFitMode::Page,
            FullscreenFitMode::MarginFit,
            FullscreenFitMode::Width,
            FullscreenFitMode::Height,
            FullscreenFitMode::Original,
        ] {
            for rotation in [
                Rotation::None,
                Rotation::Cw90,
                Rotation::Cw180,
                Rotation::Cw270,
            ] {
                for content_bbox in [None, Some(trim)] {
                    let transform =
                        DisplayedImageTransform::resolve(input(fit_mode, rotation, content_bbox))
                            .unwrap();
                    rect_close(
                        transform.hit_rect,
                        transform.paint_rect.intersect(transform.viewport_rect),
                    );
                    // 部分矩形は元画像空間なので、**回転しても同じものが UV になる**。
                    // 以前はここで回転時だけ全体へ倒していたが、それは fit 計算と UV で
                    // 同じ矩形を別の空間として使っていたことの辻褄合わせだった。
                    let expected_uv = content_bbox.unwrap_or_else(full_uv_rect);
                    rect_close(transform.uv_rect, expected_uv);
                    let center_source =
                        transform.screen_to_source_normalized(transform.paint_rect.center());
                    close(center_source.x, expected_uv.center().x);
                    close(center_source.y, expected_uv.center().y);
                }
            }
        }
    }

    #[test]
    fn visible_source_rect_intersects_trim_and_viewport() {
        let trim = egui::Rect::from_min_max(egui::pos2(0.20, 0.10), egui::pos2(0.90, 0.80));
        let transform = DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                pixel_fit: RectPixelFit::Texels,
                page_idx: 7,
                viewport_rect: egui::Rect::from_min_max(
                    egui::pos2(25.0, 10.0),
                    egui::pos2(75.0, 90.0),
                ),
                source_size: egui::vec2(100.0, 100.0),
                texture_size: egui::vec2(100.0, 100.0),
                rotation: Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: Some(trim),
                fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            },
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0)),
        )
        .unwrap();

        let visible = transform
            .visible_source_uv_rect(egui::Rect::from_min_max(
                egui::pos2(0.0, 20.0),
                egui::pos2(60.0, 70.0),
            ))
            .unwrap();
        rect_close(
            visible,
            egui::Rect::from_min_max(egui::pos2(0.25, 0.20), egui::pos2(0.60, 0.70)),
        );
    }

    #[test]
    fn visible_source_rect_tracks_orthogonal_rotation() {
        let transform = DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                pixel_fit: RectPixelFit::Texels,
                page_idx: 7,
                viewport_rect: egui::Rect::from_min_max(
                    egui::pos2(0.0, 0.0),
                    egui::pos2(100.0, 200.0),
                ),
                source_size: egui::vec2(200.0, 100.0),
                texture_size: egui::vec2(200.0, 100.0),
                rotation: Rotation::Cw90,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            },
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 200.0)),
        )
        .unwrap();

        let visible = transform
            .visible_source_uv_rect(egui::Rect::from_min_max(
                egui::pos2(0.0, 50.0),
                egui::pos2(50.0, 150.0),
            ))
            .unwrap();
        rect_close(
            visible,
            egui::Rect::from_min_max(egui::pos2(0.25, 0.50), egui::pos2(0.75, 1.0)),
        );
    }

    fn assert_pan_inverse_round_trip(mut value: DisplayedImageTransformInput, target: egui::Pos2) {
        let start_pan = egui::vec2(81.0, -47.0);
        let zoom = 3.25;
        value.placement = ResolvedDisplayPlacement::Normal {
            zoom_pan: Some((zoom, start_pan)),
        };
        let transform = DisplayedImageTransform::resolve(value).unwrap();
        let centered_pan = transform.pan_to_center_source_normalized(target, start_pan);

        value.placement = ResolvedDisplayPlacement::Normal {
            zoom_pan: Some((zoom, centered_pan)),
        };
        let centered = DisplayedImageTransform::resolve(value).unwrap();
        let visible = centered
            .visible_source_uv_rect(value.viewport_rect)
            .unwrap();
        close(visible.center().x, target.x);
        close(visible.center().y, target.y);
    }

    #[test]
    fn pan_inverse_round_trips_single_rotation_and_trim() {
        assert_pan_inverse_round_trip(
            input(FullscreenFitMode::Page, Rotation::None, None),
            egui::pos2(0.43, 0.58),
        );
        assert_pan_inverse_round_trip(
            input(FullscreenFitMode::Page, Rotation::Cw90, None),
            egui::pos2(0.61, 0.47),
        );

        let trim = egui::Rect::from_min_max(egui::pos2(0.18, 0.12), egui::pos2(0.86, 0.91));
        assert_pan_inverse_round_trip(
            input(FullscreenFitMode::Page, Rotation::None, Some(trim)),
            egui::pos2(0.52, 0.55),
        );
    }

    #[test]
    fn pan_inverse_round_trips_spread_page_with_shared_pan() {
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));
        let left_rect =
            egui::Rect::from_min_max(egui::pos2(-1100.0, -600.0), egui::pos2(400.0, 1200.0));
        let right_rect =
            egui::Rect::from_min_max(egui::pos2(420.0, -600.0), egui::pos2(1920.0, 1200.0));
        let start_pan = egui::vec2(43.0, -29.0);
        let page_input = |page_idx| DisplayedImageTransformInput {
            mirror_x: false,
            pixel_fit: RectPixelFit::Texels,
            page_idx,
            viewport_rect: viewport,
            source_size: egui::vec2(1000.0, 1200.0),
            texture_size: egui::vec2(1000.0, 1200.0),
            rotation: Rotation::None,
            free_rotation_rad: 0.0,
            content_bbox: None,
            fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
            fit_scale_limits: FullscreenFitScaleLimits::default(),
            pixels_per_point: 1.0,
            placement: ResolvedDisplayPlacement::Normal {
                zoom_pan: Some((3.0, start_pan)),
            },
        };
        let right = DisplayedImageTransform::from_resolved_rect(page_input(2), right_rect).unwrap();
        let target = egui::pos2(0.35, 0.45);
        let centered_pan = right.pan_to_center_source_normalized(target, start_pan);
        let translation = centered_pan - start_pan;

        let mut centered_layout = FullscreenPageLayout::default();
        centered_layout.begin(FullscreenPageLayoutKind::Spread);
        for (page_idx, rect) in [(1, left_rect), (2, right_rect)] {
            centered_layout.push(
                DisplayedImageTransform::from_resolved_rect(
                    page_input(page_idx),
                    rect.translate(translation),
                )
                .unwrap(),
            );
        }
        let visible = centered_layout
            .page_by_idx(2)
            .unwrap()
            .transform
            .visible_source_uv_rect(viewport)
            .unwrap();
        close(visible.center().x, target.x);
        close(visible.center().y, target.y);
    }

    /// Z の矩形は**中間枠**なので、呼び出し側が `Texels` を渡しても寄せない。
    ///
    /// 描く経路 (`draw_fs_image`) がこれを layout として受け取り、テクスチャに合わせ直して
    /// から寄せる。ここでも寄せると「中間で 1 回・最終で 1 回」の二重丸めになり、理想フィット
    /// より 1 物理ピクセルほど小さくなる (backlog §1.0h、Codex 指摘 2026-08-30)。
    ///
    /// 縮小で端数が出る組み合わせを選んである。`Texels` に戻すと幅が 791.63 から 791 へ
    /// 落ちるので落ちる。
    #[test]
    fn the_z_rectangle_is_a_layout_frame_and_is_never_snapped() {
        let source = egui::vec2(1249.0, 2272.0);
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2560.0, 1440.0));
        let resolved = ResolvedZTransform::resolve(ZTransformInput {
            pan_band: viewport,
            cursor: viewport.center(),
            factor: 1.0,
            // 照準側 (非 active)。矩形が画像全体そのものになるので寄せの有無が直接出る。
            active: false,
            image: DisplayedImageTransformInput {
                mirror_x: false,
                // 呼び出し側が寄せろと言っても、Z は中間枠なので従わない。
                pixel_fit: RectPixelFit::Texels,
                page_idx: 0,
                viewport_rect: viewport,
                source_size: source,
                texture_size: source,
                rotation: Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            },
        })
        .unwrap();

        let ideal = (viewport.width() / source.x).min(viewport.height() / source.y);
        let rect = resolved.transform.full_image_rect;
        assert!(
            (rect.width() - source.x * ideal).abs() < 1.0e-3,
            "理想フィットのままであること: {} vs {}",
            rect.width(),
            source.x * ideal
        );
        assert!(
            (rect.width() - rect.width().round()).abs() > 0.1,
            "この組み合わせで端数が出ないなら、寄せの有無を区別できていない ({})",
            rect.width()
        );
    }

    #[test]
    fn z_transform_is_the_geometry_used_for_inverse_mapping() {
        let base = input(FullscreenFitMode::Page, Rotation::None, None);
        let resolved = ResolvedZTransform::resolve(ZTransformInput {
            pan_band: base.viewport_rect,
            cursor: egui::pos2(790.0, 280.0),
            factor: 2.4,
            active: true,
            image: base,
        })
        .unwrap();
        let transform = resolved.transform;
        assert!(matches!(
            transform.placement,
            ResolvedDisplayPlacement::Z { active: true, factor, .. }
                if (factor - resolved.factor).abs() < EPSILON
        ));
        let source = egui::pos2(930.0, 260.0);
        let screen = transform.source_to_screen(source);
        let loupe_source = transform.screen_to_source(screen);
        close(source.x, loupe_source.x);
        close(source.y, loupe_source.y);
    }

    #[test]
    fn z_singleton_spread_uses_the_combined_virtual_canvas_and_scales_its_gap() {
        for singleton_side in [
            SingletonSpreadPlacement::Left,
            SingletonSpreadPlacement::Right,
        ] {
            for active in [false, true] {
                let mut base = input(FullscreenFitMode::Page, Rotation::None, None);
                base.viewport_rect =
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));
                base.source_size = egui::vec2(400.0, 600.0);
                base.texture_size = base.source_size;
                base.placement = ResolvedDisplayPlacement::Z {
                    active,
                    factor: 2.0,
                    zoom_pan: None,
                    singleton_side,
                    singleton_gap: 20.0,
                };
                let resolved = ResolvedZTransform::resolve(ZTransformInput {
                    pan_band: base.viewport_rect,
                    cursor: base.viewport_rect.center(),
                    factor: 2.0,
                    active,
                    image: base,
                })
                .unwrap();
                let transform = resolved.transform;
                let ResolvedDisplayPlacement::Z {
                    zoom_pan,
                    singleton_side: resolved_side,
                    singleton_gap,
                    ..
                } = transform.placement
                else {
                    panic!("placed singleton Z transform must retain its virtual-canvas owner");
                };
                assert_eq!(resolved_side, singleton_side);
                close(singleton_gap, 20.0);
                if active {
                    let (zoom, pan) = zoom_pan.expect("active Z owns zoom/pan");
                    assert_eq!(pan, egui::Vec2::ZERO);
                    assert!(zoom > 1.0);
                    let inner_edge =
                        match singleton_side.side() {
                            SingletonSpreadPlacement::Left
                            | SingletonSpreadPlacement::LeftWhite => transform.paint_rect.right(),
                            SingletonSpreadPlacement::Right
                            | SingletonSpreadPlacement::RightWhite => transform.paint_rect.left(),
                            SingletonSpreadPlacement::Center => unreachable!(),
                        };
                    let expected = base.viewport_rect.center().x
                        + match singleton_side.side() {
                            SingletonSpreadPlacement::Left
                            | SingletonSpreadPlacement::LeftWhite => -singleton_gap * zoom * 0.5,
                            SingletonSpreadPlacement::Right
                            | SingletonSpreadPlacement::RightWhite => singleton_gap * zoom * 0.5,
                            SingletonSpreadPlacement::Center => 0.0,
                        };
                    close(inner_edge, expected);
                    assert!(
                        transform.paint_rect.width() > base.viewport_rect.width() * 0.5,
                        "active Z must zoom the combined canvas rather than retain the endpoint fit"
                    );
                    assert!(resolved.aim_frame.is_none());
                } else {
                    assert!(zoom_pan.is_none());
                    assert!(resolved.aim_frame.is_some());
                    let inner_edge =
                        match singleton_side.side() {
                            SingletonSpreadPlacement::Left
                            | SingletonSpreadPlacement::LeftWhite => transform.paint_rect.right(),
                            SingletonSpreadPlacement::Right
                            | SingletonSpreadPlacement::RightWhite => transform.paint_rect.left(),
                            SingletonSpreadPlacement::Center => unreachable!(),
                        };
                    let expected = base.viewport_rect.center().x
                        + match singleton_side.side() {
                            SingletonSpreadPlacement::Left
                            | SingletonSpreadPlacement::LeftWhite => -singleton_gap * 0.5,
                            SingletonSpreadPlacement::Right
                            | SingletonSpreadPlacement::RightWhite => singleton_gap * 0.5,
                            SingletonSpreadPlacement::Center => 0.0,
                        };
                    close(inner_edge, expected);
                }
            }
        }
    }

    #[test]
    fn z_singleton_spread_round_trips_rotated_trimmed_source_coordinates() {
        let trim = egui::Rect::from_min_max(egui::pos2(0.12, 0.18), egui::pos2(0.88, 0.91));
        for singleton_side in [
            SingletonSpreadPlacement::Left,
            SingletonSpreadPlacement::Right,
        ] {
            for active in [false, true] {
                let mut base = input(FullscreenFitMode::Page, Rotation::Cw90, Some(trim));
                base.viewport_rect =
                    egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(1100.0, 700.0));
                base.placement = ResolvedDisplayPlacement::Z {
                    active,
                    factor: 2.4,
                    zoom_pan: None,
                    singleton_side,
                    singleton_gap: 24.0,
                };
                let resolved = ResolvedZTransform::resolve(ZTransformInput {
                    pan_band: base.viewport_rect.shrink2(egui::vec2(30.0, 50.0)),
                    cursor: base.viewport_rect.center() + egui::vec2(80.0, -45.0),
                    factor: 2.4,
                    active,
                    image: base,
                })
                .unwrap();
                let transform = resolved.transform;
                for source in [
                    egui::pos2(300.0, 240.0),
                    egui::pos2(760.0, 540.0),
                    egui::pos2(1040.0, 700.0),
                ] {
                    let screen = transform.source_to_screen(source);
                    let restored = transform.screen_to_source(screen);
                    close(source.x, restored.x);
                    close(source.y, restored.y);
                }
            }
        }
    }

    #[test]
    fn singleton_spread_fit_modes_share_a_centered_two_slot_canvas() {
        for pixels_per_point in [1.0, 1.5, 2.0] {
            for fit_mode in [
                FullscreenFitMode::Page,
                FullscreenFitMode::Width,
                FullscreenFitMode::Height,
                FullscreenFitMode::Original,
            ] {
                let mut base = input(fit_mode, Rotation::None, None);
                base.viewport_rect =
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));
                base.source_size = egui::vec2(400.0, 600.0);
                base.texture_size = base.source_size;
                base.pixels_per_point = pixels_per_point;
                let resolve = |side| {
                    let mut placed = base;
                    placed.placement = ResolvedDisplayPlacement::SingletonSpread {
                        side,
                        gap: 20.0,
                        zoom_pan: None,
                    };
                    DisplayedImageTransform::resolve(placed).unwrap()
                };
                let left = resolve(SingletonSpreadPlacement::Left);
                let right = resolve(SingletonSpreadPlacement::Right);

                close(left.paint_rect.width(), right.paint_rect.width());
                close(left.paint_rect.height(), right.paint_rect.height());
                close(
                    left.paint_rect.right(),
                    base.viewport_rect.center().x - 10.0,
                );
                close(
                    right.paint_rect.left(),
                    base.viewport_rect.center().x + 10.0,
                );
                assert_eq!(left.page_idx, right.page_idx);
            }
        }
    }

    #[test]
    fn z_aim_shared_basis_covers_trimmed_and_rotated_content() {
        let trim = egui::Rect::from_min_max(egui::pos2(0.25, 0.0), egui::pos2(0.75, 1.0));
        for (rotation, content_bbox) in [(Rotation::None, Some(trim)), (Rotation::Cw90, None)] {
            let base = input(FullscreenFitMode::Page, rotation, content_bbox);
            let display_size = rotated_size(base.texture_size, rotation);
            let bbox = effective_bbox(0.0, content_bbox)
                .map(|bbox| rotate_bbox_to_display(bbox, rotation));
            let content_size = bbox
                .map(|bbox| {
                    egui::vec2(
                        (bbox.width() * display_size.x).max(1.0),
                        (bbox.height() * display_size.y).max(1.0),
                    )
                })
                .unwrap_or(display_size);
            let pan_band = base.viewport_rect.shrink2(egui::vec2(0.0, 60.0));
            let content_fit = (base.viewport_rect.width() / content_size.x)
                .min(base.viewport_rect.height() / content_size.y);
            let basis = ZAimBasis::resolve(base.viewport_rect, pan_band, content_size, content_fit);
            let cursor = basis.cursor_mapping_rect().left_center();
            let resolved = ResolvedZTransform::resolve(ZTransformInput {
                image: base,
                active: false,
                factor: 2.0,
                cursor,
                pan_band,
            })
            .unwrap();
            let frame = resolved.aim_frame.unwrap();

            close(frame.left(), basis.content_rect().left());
        }
    }

    #[test]
    fn non_page_fit_and_trim_editor_mapping_matches_paint_transform() {
        let trim = egui::Rect::from_min_max(egui::pos2(0.20, 0.10), egui::pos2(0.80, 0.90));
        for fit_mode in [
            FullscreenFitMode::Width,
            FullscreenFitMode::Height,
            FullscreenFitMode::Original,
            FullscreenFitMode::MarginFit,
        ] {
            let transform =
                DisplayedImageTransform::resolve(input(fit_mode, Rotation::None, Some(trim)))
                    .unwrap();
            for source_norm in [trim.min, trim.center(), trim.max, egui::pos2(0.37, 0.64)] {
                let screen = transform.source_normalized_to_screen(source_norm);
                let editor_norm = transform.screen_to_source_normalized(screen);
                close(source_norm.x, editor_norm.x);
                close(source_norm.y, editor_norm.y);
            }
            assert!(transform.contains_screen(transform.paint_rect.center()));
        }
    }

    fn specified_input(
        original: egui::Vec2,
        size: crate::settings::FullscreenSpecifiedScale,
    ) -> DisplayedImageTransformInput {
        let mut value = input(FullscreenFitMode::Page, Rotation::None, None);
        value.source_size = original;
        value.texture_size = original;
        value.viewport_rect =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
        value.fit_mode = FullscreenFitInput::SpecifiedScale {
            size,
            basis: crate::fullscreen_specified_scale::FullscreenFitBasis::new(original, original)
                .unwrap(),
            max_tenths: FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS,
        };
        value.placement = ResolvedDisplayPlacement::Normal { zoom_pan: None };
        value.pixel_fit = RectPixelFit::Proportional;
        value
    }

    #[test]
    fn specified_geometry_stays_at_pre_ai_original_after_texture_adoption() {
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        let trim = egui::Rect::from_min_max(egui::pos2(0.0, 0.25), egui::pos2(1.0, 0.75));
        for (up, down, expected_height) in [
            (false, false, 800.0),
            (true, false, 400.0),
            (false, true, 800.0),
            (true, true, 400.0),
        ] {
            let mut before = specified_input(
                egui::vec2(800.0, 800.0),
                FullscreenSpecifiedScale {
                    width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(
                        800,
                    )),
                    height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(
                        800,
                    )),
                },
            );
            before.content_bbox = Some(trim);
            before.fit_scale_limits.no_upscale = up;
            before.fit_scale_limits.no_downscale = down;
            let initial = DisplayedImageTransform::resolve(before).unwrap();
            let mut after = before;
            after.texture_size *= 4.0;
            let adopted = DisplayedImageTransform::resolve(after).unwrap();
            close(initial.paint_rect.height(), expected_height);
            assert_eq!(initial.full_image_rect, adopted.full_image_rect);
            assert_eq!(initial.paint_rect, adopted.paint_rect);
            assert_eq!(initial.hit_rect, adopted.hit_rect);
            assert_eq!(initial.uv_rect, adopted.uv_rect);
            assert_eq!(initial.fit_input, adopted.fit_input);
            let uv = egui::pos2(0.37, 0.64);
            let round_trip =
                adopted.screen_to_source_normalized(adopted.source_normalized_to_screen(uv));
            close(round_trip.x, uv.x);
            close(round_trip.y, uv.y);
        }
    }

    #[test]
    fn specified_fit_frame_survives_rounded_ai_and_pdf_sampling_aspects() {
        use crate::settings::FullscreenSpecifiedScale;
        for rotation in [Rotation::None, Rotation::Cw90, Rotation::Cw270] {
            for trim in [
                None,
                Some(egui::Rect::from_min_max(
                    egui::pos2(0.1, 0.2),
                    egui::pos2(0.9, 0.8),
                )),
            ] {
                let mut original = specified_input(
                    egui::vec2(1000.0, 2000.0),
                    FullscreenSpecifiedScale::default(),
                );
                original.rotation = rotation;
                original.content_bbox = trim;
                let initial = DisplayedImageTransform::resolve(original).unwrap();
                for raster in [
                    egui::vec2(4001.0, 8000.0),
                    egui::vec2(4000.0, 8001.0),
                    egui::vec2(4096.0, 8193.0),
                    egui::vec2(2704.0, 5407.0),
                ] {
                    let mut adopted = original;
                    adopted.texture_size = raster;
                    let sampled = DisplayedImageTransform::resolve(adopted).unwrap();
                    assert_eq!(
                        sampled.layout_full_image_rect,
                        initial.layout_full_image_rect
                    );
                    assert_eq!(sampled.fit_input, initial.fit_input);
                    // Paint/hit/UV follow the isotropic contained raster, not the tiny
                    // letterbox margins of the independent canonical fit frame.
                    assert!(
                        sampled
                            .layout_full_image_rect
                            .expand(0.001)
                            .contains_rect(sampled.full_image_rect)
                    );
                    close(
                        sampled.full_image_rect.width() / sampled.full_image_rect.height(),
                        rotated_size(raster, rotation).x / rotated_size(raster, rotation).y,
                    );
                    let uv = egui::pos2(0.37, 0.64);
                    let screen = sampled.source_normalized_to_screen(uv);
                    let round_trip = sampled.screen_to_source_normalized(screen);
                    close(round_trip.x, uv.x);
                    close(round_trip.y, uv.y);
                    assert!(sampled.contains_screen(sampled.paint_rect.center()));
                    let shift = egui::vec2(10.0, -20.0);
                    let shifted = sampled.translated_by(shift);
                    assert_eq!(
                        shifted.layout_full_image_rect,
                        sampled.layout_full_image_rect.translate(shift)
                    );
                    assert_eq!(
                        shifted.full_image_rect,
                        sampled.full_image_rect.translate(shift)
                    );
                }
            }
        }
    }

    #[test]
    fn specified_composition_fit_frame_is_captured_before_sampler_containment() {
        use crate::settings::FullscreenSpecifiedScale;
        let mut value = specified_input(
            egui::vec2(1000.0, 2000.0),
            FullscreenSpecifiedScale::default(),
        );
        let frame = egui::Rect::from_min_size(egui::pos2(200.0, 40.0), egui::vec2(320.0, 640.0));
        value.texture_size = egui::vec2(4001.0, 8000.0);
        let geometry = DisplayedImageTransform::from_layout_rect(value, frame).unwrap();
        assert_eq!(geometry.layout_full_image_rect, frame);
        assert!(frame.expand(0.001).contains_rect(geometry.full_image_rect));
        assert_ne!(geometry.full_image_rect.size(), frame.size());
        // Replaying a stored descriptor at this frame has no dependency on live settings.
        let replay =
            DisplayedImageTransform::from_layout_rect(value, geometry.layout_full_image_rect)
                .unwrap();
        assert_eq!(
            replay.layout_full_image_rect,
            geometry.layout_full_image_rect
        );
        assert_eq!(replay.paint_rect, geometry.paint_rect);
    }

    #[test]
    fn configured_cap_changes_auto_fit_without_affecting_legacy_page() {
        use crate::settings::FullscreenSpecifiedScale;
        for size in [
            FullscreenSpecifiedScale::default(),
            FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(1)),
                height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::LogicalPixels(1)),
            },
        ] {
            for max_tenths in [10, 35, 50, 127, 200] {
                let mut value = specified_input(egui::vec2(10.0, 20.0), size);
                if let FullscreenFitInput::SpecifiedScale {
                    max_tenths: cap, ..
                } = &mut value.fit_mode
                {
                    *cap = max_tenths;
                }
                value.pixels_per_point = 1.25;
                value.fit_scale_limits.pixels_per_point = 1.25;
                let fitted = DisplayedImageTransform::resolve(value).unwrap();
                close(
                    fitted.layout_full_image_rect.height(),
                    20.0 * (max_tenths as f32 / 10.0) / 1.25,
                );
                let legacy = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
                    mirror_x: false,
                    fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                    ..value
                })
                .unwrap();
                close(legacy.layout_full_image_rect.height(), 800.0);
            }
        }
    }

    #[test]
    fn captured_specified_descriptor_retains_its_cap_after_live_policy_changes() {
        use crate::settings::FullscreenSpecifiedScale;
        let mut value =
            specified_input(egui::vec2(10.0, 20.0), FullscreenSpecifiedScale::default());
        let FullscreenFitInput::SpecifiedScale { size, basis, .. } = value.fit_mode else {
            unreachable!()
        };
        value.fit_mode =
            FullscreenFitInput::from_mode(FullscreenFitMode::SpecifiedScale, size, basis, 35);
        let captured = DisplayedImageTransform::resolve(value).unwrap();
        let mut live = value;
        live.fit_mode =
            FullscreenFitInput::from_mode(FullscreenFitMode::SpecifiedScale, size, basis, 127);
        let changed = DisplayedImageTransform::resolve(live).unwrap();
        close(captured.layout_full_image_rect.height(), 70.0);
        close(changed.layout_full_image_rect.height(), 254.0);
        value.fit_mode = captured.fit_input;
        let replay = DisplayedImageTransform::resolve(value).unwrap();
        assert_eq!(captured.fit_input, replay.fit_input);
        assert_eq!(
            captured.layout_full_image_rect,
            replay.layout_full_image_rect
        );
        assert_eq!(captured.paint_rect, replay.paint_rect);
    }

    #[test]
    fn specified_cap_is_before_manual_zoom_and_rotation_swaps_axes_once() {
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        let mut tiny = specified_input(egui::vec2(10.0, 20.0), FullscreenSpecifiedScale::default());
        if let FullscreenFitInput::SpecifiedScale { max_tenths, .. } = &mut tiny.fit_mode {
            *max_tenths = 35;
        }
        tiny.placement = ResolvedDisplayPlacement::Normal {
            zoom_pan: Some((2.0, egui::Vec2::ZERO)),
        };
        let enlarged = DisplayedImageTransform::resolve(tiny).unwrap();
        close(enlarged.full_image_rect.height(), 140.0);
        close(enlarged.total_scale, 7.0);
        for rotation in [Rotation::Cw90, Rotation::Cw270] {
            let mut rotated = specified_input(
                egui::vec2(1000.0, 2000.0),
                FullscreenSpecifiedScale {
                    width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(
                        800,
                    )),
                    height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(
                        800,
                    )),
                },
            );
            rotated.rotation = rotation;
            let geometry = DisplayedImageTransform::resolve(rotated).unwrap();
            close(geometry.full_image_rect.height(), 800.0);
            close(geometry.full_image_rect.width(), 1600.0);
        }
    }

    #[test]
    fn specified_singleton_fits_the_whole_canvas_and_reduces_effective_gap() {
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        let mut value = specified_input(
            egui::vec2(1000.0, 2000.0),
            FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(800)),
                height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
            },
        );
        value.placement = ResolvedDisplayPlacement::SingletonSpread {
            side: SingletonSpreadPlacement::Left,
            gap: 40.0,
            zoom_pan: None,
        };
        let geometry = DisplayedImageTransform::resolve(value).unwrap();
        close(geometry.full_image_rect.width(), 380.0);
        close(
            geometry.full_image_rect.right(),
            value.viewport_rect.center().x - 20.0,
        );
        value.fit_mode = FullscreenFitInput::SpecifiedScale {
            size: FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(1)),
                height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
            },
            basis: crate::fullscreen_specified_scale::FullscreenFitBasis::new(
                value.source_size,
                value.source_size,
            )
            .unwrap(),
            max_tenths: FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS,
        };
        let geometry = DisplayedImageTransform::resolve(value).unwrap();
        close(geometry.full_image_rect.width(), 0.5);
        close(
            geometry.full_image_rect.right(),
            value.viewport_rect.center().x,
        );
    }

    #[test]
    fn specified_single_z_forces_unlimited_page_and_restores_normal_fit_on_exit() {
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        let mut value = specified_input(
            egui::vec2(1000.0, 1000.0),
            FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
                height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(100)),
            },
        );
        value.fit_scale_limits.no_upscale = true;
        value.fit_scale_limits.no_downscale = true;
        let normal = DisplayedImageTransform::resolve(value).unwrap();
        close(normal.full_image_rect.height(), 1000.0);
        for active in [false, true] {
            let resolved = ResolvedZTransform::resolve(ZTransformInput {
                image: value,
                active,
                factor: 1.0,
                cursor: value.viewport_rect.center(),
                pan_band: value.viewport_rect,
            })
            .unwrap();
            assert_eq!(resolved.transform.fit_mode, FullscreenFitMode::Page);
            assert_eq!(
                resolved.transform.fit_input,
                value.fit_mode.for_single_page_z()
            );
            assert!(!resolved.transform.fit_scale_limits.active());
            close(
                resolved.transform.full_image_rect.height(),
                if active { 1000.0 } else { 800.0 },
            );
        }
        let restored = DisplayedImageTransform::resolve(value).unwrap();
        assert_eq!(normal.full_image_rect, restored.full_image_rect);
        assert_eq!(normal.fit_input, restored.fit_input);
    }

    #[test]
    fn specified_single_z_canonical_basis_ignores_rounded_raster_and_limits() {
        use crate::fullscreen_specified_scale::FullscreenFitBasis;
        use crate::pdf_loader::PdfPageContentType;
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        let basis = FullscreenFitBasis::from_pdf(
            egui::vec2(600000.0, 800000.0),
            PdfPageContentType::Vector,
        )
        .unwrap();
        for rotation in [Rotation::None, Rotation::Cw90, Rotation::Cw270] {
            for pixels_per_point in [1.0, 1.25, 1.5, 2.0] {
                for active in [false, true] {
                    let mut value = specified_input(
                        basis.normalized_original_size(),
                        FullscreenSpecifiedScale {
                            width: SpecifiedScaleAxisSetting::disabled(
                                SpecifiedScaleAxis::PercentTenths(800),
                            ),
                            height: SpecifiedScaleAxisSetting::enabled(
                                SpecifiedScaleAxis::LogicalPixels(100),
                            ),
                        },
                    );
                    value.fit_mode = FullscreenFitInput::SpecifiedScale {
                        size: FullscreenSpecifiedScale {
                            width: SpecifiedScaleAxisSetting::disabled(
                                SpecifiedScaleAxis::PercentTenths(800),
                            ),
                            height: SpecifiedScaleAxisSetting::enabled(
                                SpecifiedScaleAxis::LogicalPixels(100),
                            ),
                        },
                        basis,
                        max_tenths: FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS,
                    };
                    value.rotation = rotation;
                    value.pixels_per_point = pixels_per_point;
                    value.fit_scale_limits = FullscreenFitScaleLimits {
                        no_upscale: true,
                        no_downscale: true,
                        pixels_per_point,
                    };
                    let z_input = |image: DisplayedImageTransformInput| ZTransformInput {
                        image,
                        active,
                        factor: 1.2,
                        cursor: image.viewport_rect.center(),
                        pan_band: image.viewport_rect,
                    };
                    let initial = ResolvedZTransform::resolve(z_input(value)).unwrap();
                    assert_eq!(
                        initial.transform.fit_input,
                        FullscreenFitInput::CanonicalPage { basis }
                    );
                    assert!(!initial.transform.fit_scale_limits.active());
                    for raster in [
                        egui::vec2(4055.0, 5407.0),
                        egui::vec2(5354.0, 7138.0),
                        egui::vec2(6145.0, 8192.0),
                    ] {
                        let mut adopted = value;
                        adopted.source_size = raster;
                        adopted.texture_size = raster;
                        let next = ResolvedZTransform::resolve(z_input(adopted)).unwrap();
                        assert_eq!(
                            next.transform.layout_full_image_rect,
                            initial.transform.layout_full_image_rect
                        );
                        assert_eq!(next.aim_frame, initial.aim_frame);
                        close(next.full_image_zoom, initial.full_image_zoom);
                        close(next.factor, initial.factor);
                        assert!(
                            next.transform
                                .layout_full_image_rect
                                .expand(0.001)
                                .contains_rect(next.transform.full_image_rect)
                        );
                    }
                    // With unchanged factor, a changed viewport must legitimately update demand.
                    let mut resized = value;
                    resized.viewport_rect =
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1500.0, 1200.0));
                    let larger = ResolvedZTransform::resolve(z_input(resized)).unwrap();
                    close(
                        larger.transform.layout_full_image_rect.width(),
                        initial.transform.layout_full_image_rect.width() * 1.5,
                    );
                    close(
                        larger.transform.layout_full_image_rect.height(),
                        initial.transform.layout_full_image_rect.height() * 1.5,
                    );
                }
            }
        }
    }

    #[test]
    fn specified_single_z_ignores_configured_cap_in_aim_or_confirmed_geometry() {
        use crate::settings::FullscreenSpecifiedScale;
        for active in [false, true] {
            let mut value =
                specified_input(egui::vec2(10.0, 20.0), FullscreenSpecifiedScale::default());
            if let FullscreenFitInput::SpecifiedScale { max_tenths, .. } = &mut value.fit_mode {
                *max_tenths = 10;
            }
            value.fit_scale_limits.no_upscale = true;
            value.fit_scale_limits.no_downscale = true;
            let result = ResolvedZTransform::resolve(ZTransformInput {
                image: value,
                active,
                factor: 1.0,
                cursor: value.viewport_rect.center(),
                pan_band: value.viewport_rect,
            })
            .unwrap();
            close(
                result.transform.layout_full_image_rect.height(),
                if active { 2000.0 } else { 800.0 },
            );
            assert!(result.transform.layout_full_image_rect.height() / 20.0 > 5.0);
            assert!(!result.transform.fit_scale_limits.active());
        }
    }

    #[test]
    fn specified_both_disabled_keeps_real_single_page_subpoint_formula() {
        use crate::settings::FullscreenSpecifiedScale;
        let mut value = specified_input(
            egui::vec2(2000.0, 1000.0),
            FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
                height: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
            },
        );
        value.viewport_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(0.5, 0.8));
        let specified = DisplayedImageTransform::resolve(value).unwrap();
        let legacy = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
            mirror_x: false,
            fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
            ..value
        })
        .unwrap();
        assert_eq!(specified.layout_full_image_rect, legacy.full_image_rect);
        close(specified.layout_full_image_rect.width(), 0.5);
        close(specified.layout_full_image_rect.height(), 0.25);
        // A virtual two-slot canvas retains its own legacy minimum width at gap=0.
        value.placement = ResolvedDisplayPlacement::SingletonSpread {
            side: SingletonSpreadPlacement::Left,
            gap: 0.0,
            zoom_pan: None,
        };
        let singleton = DisplayedImageTransform::resolve(value).unwrap();
        close(singleton.layout_full_image_rect.width(), 0.5);
        close(singleton.layout_full_image_rect.height(), 0.25);
    }

    #[test]
    fn specified_free_rotation_disables_trim_without_fitting_a_new_aabb() {
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        let mut value = specified_input(
            egui::vec2(1000.0, 2000.0),
            FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
                height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(800)),
            },
        );
        value.content_bbox = Some(egui::Rect::from_min_max(
            egui::pos2(0.1, 0.2),
            egui::pos2(0.9, 0.8),
        ));
        value.free_rotation_rad = std::f32::consts::FRAC_PI_2;
        let rotated = DisplayedImageTransform::resolve(value).unwrap();
        close(rotated.layout_full_image_rect.width(), 400.0);
        close(rotated.layout_full_image_rect.height(), 800.0);
        assert_eq!(rotated.uv_rect, full_uv_rect());
        assert_eq!(rotated.paint_rect, rotated.full_image_rect);
        assert_eq!(
            rotated.hit_rect,
            rotated_rect_aabb(
                rotated.paint_rect,
                rotated.full_image_rect.center(),
                value.free_rotation_rad
            )
            .intersect(value.viewport_rect)
        );
    }

    #[test]
    fn specified_pdf_geometry_uses_metadata_original_even_after_raster_source_adoption() {
        use crate::fullscreen_specified_scale::FullscreenFitBasis;
        use crate::pdf_loader::PdfPageContentType;
        use crate::settings::{FullscreenSpecifiedScale, SpecifiedScaleAxis};
        let basis = FullscreenFitBasis::from_pdf(
            egui::vec2(100000.0, 100000.0),
            PdfPageContentType::Vector,
        )
        .unwrap();
        let mut value = specified_input(
            basis.normalized_original_size(),
            FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
                height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(100)),
            },
        );
        value.fit_mode = FullscreenFitInput::SpecifiedScale {
            size: FullscreenSpecifiedScale {
                width: SpecifiedScaleAxisSetting::disabled(SpecifiedScaleAxis::PercentTenths(800)),
                height: SpecifiedScaleAxisSetting::enabled(SpecifiedScaleAxis::LogicalPixels(100)),
            },
            basis,
            max_tenths: FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS,
        };
        value.fit_scale_limits.no_downscale = true;
        value.placement = ResolvedDisplayPlacement::Normal {
            zoom_pan: Some((1.2, egui::Vec2::ZERO)),
        };
        let initial = DisplayedImageTransform::resolve(value).unwrap();
        close(initial.layout_full_image_rect.width(), 4915.2);
        for raster_edge in [5407.0, 7138.0, 8192.0] {
            let mut adopted = value;
            adopted.source_size = egui::Vec2::splat(raster_edge);
            adopted.texture_size = adopted.source_size;
            let next = DisplayedImageTransform::resolve(adopted).unwrap();
            assert_eq!(next.layout_full_image_rect, initial.layout_full_image_rect);
            close(next.layout_full_image_rect.width(), 4915.2);
            close((next.layout_full_image_rect.width() * 1.10).ceil(), 5407.0);
        }
    }

    #[test]
    fn scale_limits_are_part_of_the_resolved_geometry() {
        let mut no_up = input(FullscreenFitMode::Page, Rotation::None, None);
        no_up.viewport_rect =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(5000.0, 4000.0));
        no_up.fit_scale_limits.no_upscale = true;
        no_up.placement = ResolvedDisplayPlacement::Normal { zoom_pan: None };
        let no_up = DisplayedImageTransform::resolve(no_up).unwrap();
        close(no_up.total_scale, 1.0);

        let mut no_down = input(FullscreenFitMode::Page, Rotation::None, None);
        no_down.viewport_rect =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
        no_down.fit_scale_limits.no_downscale = true;
        no_down.placement = ResolvedDisplayPlacement::Normal { zoom_pan: None };
        let no_down = DisplayedImageTransform::resolve(no_down).unwrap();
        close(no_down.total_scale, 1.0);
    }

    #[test]
    fn original_and_scale_limits_use_physical_pixel_baseline() {
        for pixels_per_point in [1.25, 1.5] {
            let mut original = input(FullscreenFitMode::Original, Rotation::None, None);
            original.pixels_per_point = pixels_per_point;
            original.fit_scale_limits.pixels_per_point = pixels_per_point;
            original.placement = ResolvedDisplayPlacement::Normal { zoom_pan: None };
            let original = DisplayedImageTransform::resolve(original).unwrap();
            close(original.total_scale, 1.0 / pixels_per_point);

            let mut no_up = input(FullscreenFitMode::Page, Rotation::None, None);
            no_up.viewport_rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(5000.0, 4000.0));
            no_up.pixels_per_point = pixels_per_point;
            no_up.fit_scale_limits = FullscreenFitScaleLimits {
                no_upscale: true,
                no_downscale: false,
                pixels_per_point,
            };
            no_up.placement = ResolvedDisplayPlacement::Normal { zoom_pan: None };
            let no_up = DisplayedImageTransform::resolve(no_up).unwrap();
            close(no_up.total_scale, 1.0 / pixels_per_point);

            let mut no_down = input(FullscreenFitMode::Page, Rotation::None, None);
            no_down.viewport_rect =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
            no_down.pixels_per_point = pixels_per_point;
            no_down.fit_scale_limits = FullscreenFitScaleLimits {
                no_upscale: false,
                no_downscale: true,
                pixels_per_point,
            };
            no_down.placement = ResolvedDisplayPlacement::Normal { zoom_pan: None };
            let no_down = DisplayedImageTransform::resolve(no_down).unwrap();
            close(no_down.total_scale, 1.0 / pixels_per_point);
        }
    }

    #[test]
    fn integer_physical_scale_snaps_origin_without_rounding_size() {
        let pixels_per_point = 1.25;
        let texture_size = egui::vec2(101.0, 99.0);
        let transform = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
            mirror_x: false,
            pixel_fit: RectPixelFit::Texels,
            page_idx: 0,
            viewport_rect: egui::Rect::from_center_size(
                egui::pos2(100.0, 100.0),
                egui::vec2(200.0, 200.0),
            ),
            source_size: texture_size,
            texture_size,
            rotation: Rotation::None,
            free_rotation_rad: 0.0,
            content_bbox: None,
            fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Original),
            fit_scale_limits: FullscreenFitScaleLimits {
                pixels_per_point,
                ..FullscreenFitScaleLimits::default()
            },
            pixels_per_point,
            placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
        })
        .unwrap();

        close(
            transform.full_image_rect.min.x * pixels_per_point % 1.0,
            0.0,
        );
        close(
            transform.full_image_rect.min.y * pixels_per_point % 1.0,
            0.0,
        );
        close(
            transform.full_image_rect.width() * pixels_per_point,
            texture_size.x,
        );
        close(
            transform.full_image_rect.height() * pixels_per_point,
            texture_size.y,
        );
    }

    /// 端数のある拡大も、原点とサイズが物理ピクセルへ乗る。
    ///
    /// **以前はここが「寄せないこと」を仕様として固定していた**
    /// (`non_integer_physical_scale_keeps_unsnapped_origin`)。物理倍率 1.3 の貼り先が
    /// 小数のままなら、可視領域リサンプラの整数出力へ二度目の Linear が掛かる
    /// (backlog §1.161)。直っていない挙動を固定していた側を入れ替えた。
    #[test]
    fn a_fractional_upscale_snaps_the_paint_rect_like_every_other_scale() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.25, 0.75), egui::vec2(130.0, 130.0));
        let transform = DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                pixel_fit: RectPixelFit::Texels,
                page_idx: 0,
                viewport_rect: egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 500.0),
                ),
                source_size: egui::vec2(100.0, 100.0),
                texture_size: egui::vec2(100.0, 100.0),
                rotation: Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: FullscreenFitInput::legacy(FullscreenFitMode::Page),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            },
            rect,
        )
        .unwrap();

        // 原点は画素境界へ、辺は `physical_pixel_extent` の整数へ。
        rect_close(
            transform.full_image_rect,
            egui::Rect::from_min_size(egui::pos2(0.0, 1.0), egui::vec2(130.0, 130.0)),
        );
    }

    /// 貼り先の物理ピクセル数と、可視領域の出力テクセル数が**必ず**一致する。
    ///
    /// 端数倍率の拡大でここが割れていた (backlog §1.161)。ppp 1.25 の論理 0.9 倍は物理
    /// 1.125 倍なので、ウィンドウよりわずかに小さい画像を出すだけで踏む。倍率・DPI・
    /// トリム・回転・可視範囲を掛けて走査し、**倍率で除外しない**。
    ///
    /// 貼り先は [`source_region_texture_quad`] と同じ式で組む。あちらは `full_image_rect`
    /// を線形に割って貼るので、ここも同じ割り方でなければ測る場所が変わる。
    #[test]
    fn every_visible_region_paints_an_integer_number_of_output_texels() {
        fn region_dest_rect(
            transform: &DisplayedImageTransform,
            source_uv_rect: egui::Rect,
        ) -> egui::Rect {
            let full = transform.full_image_rect;
            let display = rotate_bbox_to_display(source_uv_rect, transform.rotation);
            egui::Rect::from_min_max(
                egui::pos2(
                    full.left() + display.min.x * full.width(),
                    full.top() + display.min.y * full.height(),
                ),
                egui::pos2(
                    full.left() + display.max.x * full.width(),
                    full.top() + display.max.y * full.height(),
                ),
            )
        }

        let mut failures = Vec::new();
        let trim = egui::Rect::from_min_max(egui::pos2(0.0937, 0.1231), egui::pos2(0.8974, 0.9011));
        for &(tex_w, tex_h) in &[
            (1000.0_f32, 1600.0_f32),
            (1071.0, 1439.0),
            (5184.0, 3888.0),
            (101.0, 99.0),
        ] {
            for &pixels_per_point in &[1.0_f32, 1.25, 1.5, 1.75, 2.0] {
                for &zoom in &[0.5_f32, 0.9, 1.0, 1.13, 2.0, 3.7] {
                    for content_bbox in [None, Some(trim)] {
                        for rotation in [
                            Rotation::None,
                            Rotation::Cw90,
                            Rotation::Cw180,
                            Rotation::Cw270,
                        ] {
                            for &clip_fraction in &[1.0_f32, 0.61] {
                                let viewport = egui::Rect::from_min_size(
                                    egui::pos2(3.5, 7.25),
                                    egui::vec2(1706.0, 959.0),
                                );
                                let texture_size = egui::vec2(tex_w, tex_h);
                                let Some(transform) = DisplayedImageTransform::resolve(
                                    DisplayedImageTransformInput {
                                        mirror_x: false,
                                        pixel_fit: RectPixelFit::Texels,
                                        page_idx: 0,
                                        viewport_rect: viewport,
                                        source_size: texture_size,
                                        texture_size,
                                        rotation,
                                        free_rotation_rad: 0.0,
                                        content_bbox,
                                        fit_mode: FullscreenFitInput::legacy(
                                            FullscreenFitMode::Page,
                                        ),
                                        fit_scale_limits: FullscreenFitScaleLimits {
                                            pixels_per_point,
                                            ..FullscreenFitScaleLimits::default()
                                        },
                                        pixels_per_point,
                                        placement: ResolvedDisplayPlacement::Normal {
                                            zoom_pan: Some((zoom, egui::Vec2::ZERO)),
                                        },
                                    },
                                ) else {
                                    continue;
                                };
                                let physical = transform.total_scale * pixels_per_point;
                                let case = format!(
                                    "{tex_w}x{tex_h} ppp={pixels_per_point} zoom={zoom} trim={} rot={rotation:?} clip={clip_fraction} physical={physical}",
                                    content_bbox.is_some()
                                );
                                let on_grid = |value: f32| {
                                    let px = value * pixels_per_point;
                                    (px - px.round()).abs() < 1e-2
                                };
                                if !on_grid(transform.full_image_rect.min.x)
                                    || !on_grid(transform.full_image_rect.min.y)
                                {
                                    failures.push(format!(
                                        "{case}: 全体矩形の原点が画素境界に無い ({:?})",
                                        transform.full_image_rect.min
                                    ));
                                }
                                if !on_grid(transform.full_image_rect.width())
                                    || !on_grid(transform.full_image_rect.height())
                                {
                                    failures.push(format!(
                                        "{case}: 全体矩形の辺が整数テクセルでない ({:?})",
                                        transform.full_image_rect.size()
                                    ));
                                }
                                let clip = egui::Rect::from_center_size(
                                    viewport.center(),
                                    viewport.size() * clip_fraction,
                                );
                                let Some(request) = transform.visible_region_request(clip) else {
                                    continue;
                                };
                                let dest = region_dest_rect(&transform, request.source_uv_rect);
                                if !on_grid(dest.min.x) || !on_grid(dest.min.y) {
                                    failures.push(format!(
                                        "{case}: 可視領域の貼り先原点が画素境界に無い ({:?})",
                                        dest.min
                                    ));
                                }
                                // 出力は元テクスチャの軸で数える。表示軸へ戻して突き合わせる。
                                let target = rotated_size(
                                    egui::vec2(
                                        request.target_size[0] as f32,
                                        request.target_size[1] as f32,
                                    ),
                                    rotation,
                                );
                                let drawn = egui::vec2(
                                    dest.width() * pixels_per_point,
                                    dest.height() * pixels_per_point,
                                );
                                if (drawn.x - target.x).abs() >= 1e-2
                                    || (drawn.y - target.y).abs() >= 1e-2
                                {
                                    failures.push(format!(
                                        "{case}: 貼り先 {drawn:?} px に対し出力 {target:?} テクセル"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} 件失敗:\n{}",
            failures.len(),
            failures
                .iter()
                .take(12)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[test]
    fn page_wrapper_and_identity_free_geometry_resolve_to_the_same_result() {
        let page_input = input(
            FullscreenFitMode::Width,
            Rotation::Cw90,
            Some(egui::Rect::from_min_max(
                egui::pos2(0.1, 0.2),
                egui::pos2(0.85, 0.9),
            )),
        );
        let page = DisplayedImageTransform::resolve(page_input).unwrap();
        let geometry = DisplayedImageGeometry::resolve(page_input.without_page()).unwrap();

        assert_eq!(page.page_idx, 7);
        assert_eq!(format!("{:?}", page.geometry), format!("{:?}", geometry));
        let offset = egui::vec2(11.0, -6.0);
        let translated_page = page.translated_by(offset);
        let translated_geometry = geometry.translated_by(offset);
        assert_eq!(translated_page.page_idx, 7);
        assert_eq!(
            format!("{:?}", translated_page.geometry),
            format!("{:?}", translated_geometry)
        );

        let coordinate_size = egui::vec2(4096.0, 3072.0);
        let coordinate_override = page.with_coordinate_source_size(coordinate_size);
        assert_eq!(coordinate_override.page_idx, 7);
        assert_eq!(coordinate_override.source_size, coordinate_size);
        assert_eq!(coordinate_override.full_image_rect, page.full_image_rect);
        assert_eq!(coordinate_override.paint_rect, page.paint_rect);
        assert_eq!(coordinate_override.uv_rect, page.uv_rect);
        assert_eq!(coordinate_override.total_scale, page.total_scale);
    }
    fn display_mirror_1039_rect(
        rotation: Rotation,
        trim: Option<egui::Rect>,
        free: f32,
    ) -> DisplayedImageTransform {
        let mut value = input(FullscreenFitMode::Page, rotation, trim);
        value.viewport_rect =
            egui::Rect::from_min_max(egui::pos2(-1000.0, -1000.0), egui::pos2(2000.0, 2000.0));
        value.pixel_fit = RectPixelFit::Proportional;
        value.free_rotation_rad = free;
        DisplayedImageTransform::from_resolved_rect(
            value,
            egui::Rect::from_min_max(egui::pos2(100.0, 200.0), egui::pos2(500.0, 400.0)),
        )
        .unwrap()
    }

    #[test]
    fn display_mirror_1039_expected_coordinates_all_rotations_and_free_rotation() {
        let source = egui::pos2(0.2, 0.3);
        for (rotation, normal, mirrored, spun_normal, spun_mirrored) in [
            (
                Rotation::None,
                (180.0, 260.0),
                (420.0, 260.0),
                (340.0, 180.0),
                (340.0, 420.0),
            ),
            (
                Rotation::Cw90,
                (380.0, 240.0),
                (220.0, 240.0),
                (360.0, 380.0),
                (360.0, 220.0),
            ),
            (
                Rotation::Cw180,
                (420.0, 340.0),
                (180.0, 340.0),
                (260.0, 420.0),
                (260.0, 180.0),
            ),
            (
                Rotation::Cw270,
                (220.0, 360.0),
                (380.0, 360.0),
                (240.0, 220.0),
                (240.0, 380.0),
            ),
        ] {
            for (free, expected_normal, expected_mirror) in [
                (0.0, normal, mirrored),
                (std::f32::consts::FRAC_PI_2, spun_normal, spun_mirrored),
            ] {
                let original = display_mirror_1039_rect(rotation, None, free);
                // Free rotation suspends trim. A retained trim request must not
                // introduce a different mirror axis while freely rotating.
                if free != 0.0 {
                    let trim =
                        egui::Rect::from_min_max(egui::pos2(0.1, 0.15), egui::pos2(0.7, 0.8));
                    let trimmed = display_mirror_1039_rect(rotation, Some(trim), free)
                        .with_display_mirror(true);
                    pos_close(
                        trimmed.source_normalized_to_screen(source),
                        egui::pos2(expected_mirror.0, expected_mirror.1),
                    );
                    assert_eq!(trimmed.paint_rect, original.paint_rect);
                }
                for (mirror, expected) in [(false, expected_normal), (true, expected_mirror)] {
                    let actual = original.with_display_mirror(mirror);
                    let expected = egui::pos2(expected.0, expected.1);
                    pos_close(actual.source_normalized_to_screen(source), expected);
                    pos_close(actual.screen_to_source_normalized(expected), source);
                    assert_eq!(actual.paint_rect, original.paint_rect);
                    assert_eq!(actual.hit_rect, original.hit_rect);
                    assert_eq!(actual.placement, original.placement);
                    assert_eq!(actual.total_scale, original.total_scale);
                    assert_eq!(actual.fit_input, original.fit_input);
                }
            }
        }
    }

    #[test]
    fn display_mirror_1039_trim_split_and_translated_spread_use_current_paint_center() {
        let trim = egui::Rect::from_min_max(egui::pos2(0.1, 0.15), egui::pos2(0.7, 0.8));
        for (rotation, expected) in [
            (Rotation::None, (340.0, 260.0)),
            (Rotation::Cw90, (240.0, 240.0)),
            (Rotation::Cw180, (260.0, 340.0)),
            (Rotation::Cw270, (360.0, 360.0)),
        ] {
            let original = display_mirror_1039_rect(rotation, Some(trim), 0.0);
            let mirror = original.with_display_mirror(true);
            pos_close(
                mirror.source_normalized_to_screen(egui::pos2(0.2, 0.3)),
                egui::pos2(expected.0, expected.1),
            );
            assert_eq!(mirror.paint_rect, original.paint_rect);
            for offset in [egui::vec2(-333.0, 17.0), egui::vec2(233.0, -19.0)] {
                let moved = mirror.translated_by(offset);
                pos_close(
                    moved.source_normalized_to_screen(egui::pos2(0.2, 0.3)),
                    egui::pos2(expected.0, expected.1) + offset,
                );
                close(
                    moved.display_mirror().unwrap().axis_x,
                    moved.paint_rect.center().x,
                );
            }
        }
        for (split, expected) in [
            (
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(0.5, 1.0)),
                egui::pos2(220.0, 260.0),
            ),
            (
                egui::Rect::from_min_max(egui::pos2(0.5, 0.0), egui::pos2(1.0, 1.0)),
                egui::pos2(620.0, 260.0),
            ),
        ] {
            let page = display_mirror_1039_rect(Rotation::None, Some(split), 0.0)
                .with_display_mirror(true);
            pos_close(
                page.source_normalized_to_screen(egui::pos2(0.2, 0.3)),
                expected,
            );
            assert_eq!(page.uv_rect, split);
        }
    }

    #[test]
    fn display_mirror_1039_partial_coverage_and_clipped_roi_have_expected_positions() {
        let page = display_mirror_1039_rect(Rotation::None, None, 0.0).with_display_mirror(true);
        let coverage = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(0.25, 1.0));
        let quad = page.material_quad(coverage, None).unwrap();
        for (actual, expected) in quad.positions.into_iter().zip([
            egui::pos2(500.0, 200.0),
            egui::pos2(400.0, 200.0),
            egui::pos2(400.0, 400.0),
            egui::pos2(500.0, 400.0),
        ]) {
            pos_close(actual, expected);
        }
        assert_eq!(
            quad.uv,
            [
                egui::pos2(0.0, 0.0),
                egui::pos2(1.0, 0.0),
                egui::pos2(1.0, 1.0),
                egui::pos2(0.0, 1.0)
            ]
        );
        let clip = egui::Rect::from_min_max(egui::pos2(100.0, 200.0), egui::pos2(200.0, 400.0));
        let request = page.visible_region_request(clip).unwrap();
        rect_close(
            request.source_uv_rect,
            egui::Rect::from_min_max(egui::pos2(0.75, 0.0), egui::pos2(1.0, 1.0)),
        );
        assert_eq!(request.target_size, [100, 200]);
        let trim = egui::Rect::from_min_max(egui::pos2(0.1, 0.15), egui::pos2(0.7, 0.8));
        let page =
            display_mirror_1039_rect(Rotation::None, Some(trim), 0.0).with_display_mirror(true);
        let request = page
            .visible_region_request(egui::Rect::from_min_max(
                egui::pos2(140.0, 230.0),
                egui::pos2(220.0, 360.0),
            ))
            .unwrap();
        rect_close(
            request.source_uv_rect,
            egui::Rect::from_min_max(egui::pos2(0.5, 0.15), egui::pos2(0.7, 0.8)),
        );
        assert_eq!(request.target_size, [80, 130]);
    }
}
