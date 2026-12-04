//! CPU slot ownership after the shared camera inverse (test reference).
use super::texture_point;
use crate::displayed_image_transform::DisplayedImageTransform;
use crate::plane_view_wgpu::PlaneMaterialDescription;
use egui::{Pos2, Rect};

#[derive(Debug, PartialEq)]
pub(crate) enum PlaneSamplePoint {
    Page { slot: usize, uv: Pos2 },
    White,
}

pub(crate) fn sample_point(
    q: Pos2,
    pages: &[(&DisplayedImageTransform, PlaneMaterialDescription)],
    spine_left: Option<f32>,
    white: Option<Rect>,
) -> Option<PlaneSamplePoint> {
    for (slot, (transform, description)) in pages.iter().enumerate() {
        if spine_left.is_some_and(|edge| if slot == 0 { q.x >= edge } else { q.x < edge }) {
            continue;
        }
        if let Some(uv) = texture_point(q, transform, description.coverage, description.sampler_roi)
        {
            return Some(PlaneSamplePoint::Page { slot, uv });
        }
    }
    white
        .filter(|rect| rect.contains(q))
        .map(|_| PlaneSamplePoint::White)
}
