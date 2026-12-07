//! Value-only spread geometry shared by ordinary paint and PlaneView.
use egui::{Pos2, Rect, Vec2};

use crate::displayed_image_transform::{
    DisplayedImageTransform, DisplayedImageTransformInput, FullscreenFitScaleLimits, RectPixelFit,
    ResolvedDisplayPlacement,
};
use crate::plane_view_wgpu::PlaneMaterialDescription;
use crate::settings::{FullscreenFitMode, FullscreenSpecifiedScale};

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpreadPageInput {
    pub transform: DisplayedImageTransformInput,
    /// Unrotated layout basis of this material, independently of the unit's basis.
    pub layout_size: Vec2,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpreadGeometryInput {
    /// Display-oriented layout dimensions selected before thumbnail fallback.
    pub layout_sizes: [Vec2; 2],
    pub content: [Option<Rect>; 2],
    pub pages: [Option<SpreadPageInput>; 2],
    pub viewport: Rect,
    pub pixels_per_point: f32,
    pub fit_mode: FullscreenFitMode,
    pub specified: FullscreenSpecifiedScale,
    pub specified_max: u32,
    pub limits: FullscreenFitScaleLimits,
    /// Already quantized setting in logical points; independent of normal zoom.
    pub gap: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpreadPagePlacement {
    pub rects: crate::ui_fullscreen::SpreadPageDrawRects,
    pub offsets: (Vec2, Vec2),
    pub unit: Option<Rect>,
    pub pages: [Option<DisplayedImageTransform>; 2],
    /// Actual inner paint edges after joint alignment (not the provisional layout spine).
    pub spine: (f32, f32),
    #[cfg(test)]
    pub fit_scale: f32,
    #[cfg(test)]
    pub gap: f32,
}

pub(crate) fn resolve_spread_page_transforms(
    input: SpreadGeometryInput,
    placement: ResolvedDisplayPlacement,
    pixel_fit: RectPixelFit,
) -> Option<SpreadPagePlacement> {
    let (geometry, fit) = crate::ui_fullscreen::canonical_demand::spread_auto_layout(
        input.layout_sizes,
        input.content,
        input.fit_mode,
        input.specified,
        input.specified_max,
        input.viewport,
        input.gap,
        input.limits,
    )?;
    let (zoom_pan, scale_gap) = match placement {
        ResolvedDisplayPlacement::Normal { zoom_pan }
        | ResolvedDisplayPlacement::SingletonSpread { zoom_pan, .. } => (zoom_pan, false),
        ResolvedDisplayPlacement::Z {
            active, zoom_pan, ..
        } => (zoom_pan, active),
    };
    let (zoom, pan) = zoom_pan.unwrap_or((1., Vec2::ZERO));
    let scale = fit.scale * zoom;
    let gap = if scale_gap {
        match pixel_fit {
            RectPixelFit::Texels => fit.gap * (scale / fit.scale.max(f32::EPSILON)),
            RectPixelFit::Proportional => fit.gap * zoom,
        }
    } else {
        fit.gap
    };
    let center = input.viewport.center() + pan - geometry.content_center_offset * scale;
    let full = Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.));
    let rects = crate::ui_fullscreen::layout_spread_page_rects_with_pixel_fit(
        center,
        geometry,
        scale,
        gap,
        input.pixels_per_point,
        input.content[0].unwrap_or(full),
        input.content[1].unwrap_or(full),
        input.content.iter().any(Option::is_some),
        pixel_fit,
    );
    let frames = [rects.left_rect, rects.right_rect];
    let mut pages = [None, None];
    for slot in 0..2 {
        pages[slot] = input.pages[slot].and_then(|page| {
            crate::ui_fullscreen::canonical_demand::spread_page_transform(
                DisplayedImageTransformInput {
                    pixel_fit,
                    placement,
                    viewport_rect: input.viewport,
                    pixels_per_point: input.pixels_per_point,
                    content_bbox: input.content[slot],
                    ..page.transform
                },
                page.layout_size,
                frames[slot],
            )
        });
    }
    let mut offsets = (Vec2::ZERO, Vec2::ZERO);
    let mut unit = None;
    let mut spine = (
        rects.spine.0 - rects.spine.1 * 0.5,
        rects.spine.0 + rects.spine.1 * 0.5,
    );
    if let [Some(left), Some(right)] = pages {
        offsets = crate::ui_fullscreen::align_spread_pages_for_gap_with_pixel_fit(
            &left,
            &right,
            (gap.max(0.) * input.pixels_per_point).round(),
            input.pixels_per_point,
            pixel_fit,
        );
        let left = left.translated_by(offsets.0);
        let right = right.translated_by(offsets.1);
        spine = (left.paint_rect.right(), right.paint_rect.left());
        unit = Some(left.paint_rect.union(right.paint_rect));
        pages = [Some(left), Some(right)];
    }
    Some(SpreadPagePlacement {
        rects,
        offsets,
        unit,
        pages,
        spine,
        #[cfg(test)]
        fit_scale: fit.scale,
        #[cfg(test)]
        gap,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaneSpreadQComposition {
    Joined,
    Only(usize),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaneSpreadCoverInput {
    pub geometry: SpreadGeometryInput,
    pub materials: [PlaneMaterialDescription; 2],
    pub composition: PlaneSpreadQComposition,
}

fn corners(rect: Rect) -> [Pos2; 4] {
    [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
}

impl PlaneSpreadCoverInput {
    /// Freeze Q topology before any zoom or snapping, including the left tie-break.
    pub(crate) fn new(
        geometry: SpreadGeometryInput,
        materials: [PlaneMaterialDescription; 2],
    ) -> Option<Self> {
        let mut input = Self {
            geometry,
            materials,
            composition: PlaneSpreadQComposition::Only(0),
        };
        let placement = input.resolve(1., Vec2::ZERO, RectPixelFit::Proportional)?;
        let support = [input.unscaled_support(0)?, input.unscaled_support(1)?];
        let pages = [placement.pages[0]?, placement.pages[1]?];
        let reaches_inner_source_edge = |slot: usize| {
            let material = materials[slot];
            let source = Rect::from_min_max(
                material.coverage.min
                    + material.coverage.size() * material.sampler_roi.min.to_vec2(),
                material.coverage.min
                    + material.coverage.size() * material.sampler_roi.max.to_vec2(),
            )
            .intersect(material.coverage);
            // No crop endpoint or screen-space tolerance: Texels may move the crop past it.
            let displayed = crate::displayed_image_transform::rotate_bbox_to_display(
                source,
                pages[slot].rotation,
            );
            source.is_finite()
                && source.is_positive()
                && if slot == 0 {
                    displayed.right() >= 1.
                } else {
                    displayed.left() <= 0.
                }
        };
        input.composition = if reaches_inner_source_edge(0)
            && reaches_inner_source_edge(1)
            && support[0].1.max(support[1].1) < support[0].2.min(support[1].2)
        {
            PlaneSpreadQComposition::Joined
        } else if support[1].0 > support[0].0 {
            PlaneSpreadQComposition::Only(1)
        } else {
            PlaneSpreadQComposition::Only(0)
        };
        Some(input)
    }

    /// Compare areas in the layout basis, before shared fit/zoom and without screen-position
    /// subtraction. Equal areas must choose left even when a canvas/gap moves their origins.
    fn unscaled_support(self, slot: usize) -> Option<(f64, f64, f64)> {
        let page = self.geometry.pages[slot]?;
        let rotated = |size: Vec2| match page.transform.rotation {
            crate::rotation_db::Rotation::Cw90 | crate::rotation_db::Rotation::Cw270 => {
                [f64::from(size.y), f64::from(size.x)]
            }
            _ => [f64::from(size.x), f64::from(size.y)],
        };
        let basis = self.geometry.layout_sizes[slot];
        let match_height = if self.geometry.fit_mode == FullscreenFitMode::Original {
            1.
        } else {
            f64::from(
                self.geometry.layout_sizes[0]
                    .y
                    .max(self.geometry.layout_sizes[1].y)
                    .max(1.),
            ) / f64::from(basis.y.max(1.))
        };
        let frame = [
            f64::from(basis.x) * match_height,
            f64::from(basis.y) * match_height,
        ];
        let layout = rotated(page.layout_size);
        let layout_scale = (frame[0] / layout[0].max(1.)).min(frame[1] / layout[1].max(1.));
        let texture = rotated(page.transform.texture_size);
        let contain =
            ((layout[0] * layout_scale) / texture[0]).min((layout[1] * layout_scale) / texture[1]);
        let material = self.materials[slot];
        let material_source = Rect::from_min_max(
            material.coverage.min + material.coverage.size() * material.sampler_roi.min.to_vec2(),
            material.coverage.min + material.coverage.size() * material.sampler_roi.max.to_vec2(),
        );
        let source_support = self.geometry.content[slot]
            .unwrap_or(Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)))
            .intersect(material.coverage)
            .intersect(material_source);
        if !source_support.is_positive() {
            return Some((0., f64::INFINITY, f64::NEG_INFINITY));
        }
        let display_support = crate::displayed_image_transform::rotate_bbox_to_display(
            source_support,
            page.transform.rotation,
        );
        Some((
            f64::from(source_support.width())
                * f64::from(source_support.height())
                * texture[0]
                * texture[1]
                * contain
                * contain,
            (f64::from(display_support.top()) - 0.5) * texture[1] * contain,
            (f64::from(display_support.bottom()) - 0.5) * texture[1] * contain,
        ))
    }

    pub(crate) fn resolve(
        self,
        zoom: f32,
        pan: Vec2,
        pixel_fit: RectPixelFit,
    ) -> Option<SpreadPagePlacement> {
        resolve_spread_page_transforms(
            self.geometry,
            ResolvedDisplayPlacement::Normal {
                zoom_pan: Some((zoom, pan)),
            },
            pixel_fit,
        )
    }

    fn supports(self, placement: SpreadPagePlacement) -> Option<[Option<Rect>; 2]> {
        Some([
            super::plane_effective_quad(&placement.pages[0]?, self.materials[0])
                .map(|q| Rect::from_points(&q)),
            super::plane_effective_quad(&placement.pages[1]?, self.materials[1])
                .map(|q| Rect::from_points(&q)),
        ])
    }

    pub(crate) fn quad(self, zoom: f32, pan: Vec2, pixel_fit: RectPixelFit) -> Option<[Pos2; 4]> {
        let placement = self.resolve(zoom, pan, pixel_fit)?;
        let support = self.supports(placement)?;
        let rect = match self.composition {
            PlaneSpreadQComposition::Joined => {
                let [left, right] = [support[0]?, support[1]?];
                Rect::from_min_max(
                    egui::pos2(left.left(), left.top().max(right.top())),
                    egui::pos2(right.right(), left.bottom().min(right.bottom())),
                )
            }
            PlaneSpreadQComposition::Only(slot) => support[slot]?,
        };
        rect.is_positive().then(|| corners(rect))
    }

    /// Affine coordinates exist throughout the canvas, even outside material support. The gap
    /// owns a screen-space distance from its center, which must remain fixed while zoom changes.
    pub(crate) fn zoom_about(
        self,
        zoom: f32,
        pan: Vec2,
        next_zoom: f32,
        center: Pos2,
    ) -> Option<Vec2> {
        let current = self.resolve(zoom, pan, RectPixelFit::Proportional)?;
        let next = self.resolve(next_zoom, pan, RectPixelFit::Proportional)?;
        let current_gap_center = (current.spine.0 + current.spine.1) * 0.5;
        let next_gap_center = (next.spine.0 + next.spine.1) * 0.5;
        let x = if center.x < current.spine.0 {
            next.spine.0 + (center.x - current.spine.0) * (next_zoom / zoom)
        } else if center.x > current.spine.1 {
            next.spine.1 + (center.x - current.spine.1) * (next_zoom / zoom)
        } else {
            next_gap_center + center.x - current_gap_center
        };
        let origin = self.geometry.viewport.center() + pan;
        let y = origin.y + (center.y - origin.y) * (next_zoom / zoom);
        Some(pan + (center - egui::pos2(x, y)))
    }
}
