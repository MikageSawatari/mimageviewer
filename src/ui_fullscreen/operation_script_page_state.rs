//! Read manual navigation or the last completed continuous paint. Never
//! hydrate metadata, rebuild topology, or change Native demand eligibility.
use super::*;

/// Constant-size viewer inputs identifying the last painted screen. Page-side
/// changes are intentionally observed by the next paint, not polled here.
#[derive(Clone, Debug, PartialEq)]
struct ContinuousBoundaryInputs {
    anchor: Option<usize>,
    slice: crate::page_split::PageSlice,
    scroll: f32,
    zoom: f32,
    pan: egui::Vec2,
    free_rotation: f32,
}

#[derive(Clone, Debug)]
pub(super) struct ContinuousBoundaryOwner {
    context: crate::app::ViewerContextId,
    generation: u64,
    flow: ReadingFlow,
    sequence_revision: u64,
    nav: Arc<Vec<usize>>,
}

/// One completed paint, retired by FullscreenPageLayout::begin/clear. The nav
/// shares its existing allocation; pages contains only this unit's one/two slots.
#[derive(Clone, Debug)]
pub(crate) struct ContinuousReadingBoundarySnapshot {
    ctx: egui::Context,
    viewport: egui::ViewportId,
    viewport_input: (egui::Rect, f32),
    inputs: ContinuousBoundaryInputs,
    owner: ContinuousBoundaryOwner,
    pages: Vec<usize>,
    position: usize,
    count: usize,
    at_start: bool,
    at_end: bool,
}

#[cfg(test)]
impl ContinuousReadingBoundarySnapshot {
    /// The navigation allocation is shared with its existing owner. The only
    /// additional variable storage belongs to the displayed unit, not the book.
    pub(super) fn owned_storage_bytes_for_test(&self) -> usize {
        std::mem::size_of_val(self) + self.pages.capacity() * std::mem::size_of::<usize>()
    }

    pub(super) fn scroll_edges_for_test(&self) -> (bool, bool) {
        (self.at_start, self.at_end)
    }

    pub(super) fn unit_position_for_test(&self) -> (usize, usize) {
        (self.position, self.count)
    }
}

impl App {
    fn continuous_boundary_inputs(&self) -> ContinuousBoundaryInputs {
        ContinuousBoundaryInputs {
            anchor: self.fullscreen_idx,
            slice: self.fullscreen_page_slice,
            scroll: self.fs_vertical_scroll,
            zoom: self.fs_zoom,
            pan: self.fs_pan,
            free_rotation: self.fs_free_rotation,
        }
    }

    /// Freeze only the layout's owner, not its page-side inputs.
    pub(super) fn capture_continuous_boundary_owner(&self) -> Option<ContinuousBoundaryOwner> {
        if !self.settings.operation_script_enabled
            || self.viewer_navigation_caches.source != Some(self.viewer_navigation_source())
        {
            return None;
        }
        Some(ContinuousBoundaryOwner {
            context: self.edit_request_owner_context(),
            generation: self.items_generation,
            flow: self.reading_flow,
            sequence_revision: self.slideshow_sequence_revision,
            nav: Arc::clone(self.viewer_navigation_caches.still_image_indices.as_ref()?),
        })
    }

    fn continuous_boundary_owner_is_current(&self, owner: &ContinuousBoundaryOwner) -> bool {
        owner.context == self.edit_request_owner_context()
            && owner.generation == self.items_generation
            && owner.flow == self.reading_flow
            && owner.sequence_revision == self.slideshow_sequence_revision
            && self.viewer_navigation_caches.source == Some(self.viewer_navigation_source())
            && self
                .viewer_navigation_caches
                .still_image_indices
                .as_ref()
                .is_some_and(|nav| Arc::ptr_eq(nav, &owner.nav))
    }

    /// Called once after the ordinary nearest-unit reanchor. All arguments are
    /// already resolved by paint; no book-sized inputs are collected or compared.
    pub(super) fn record_continuous_boundary(
        &mut self,
        ctx: &egui::Context,
        owner: ContinuousBoundaryOwner,
        unit: &ContinuousReadingUnitSpec,
        position: usize,
        count: usize,
        at_start: bool,
        at_end: bool,
    ) {
        if !self.continuous_boundary_owner_is_current(&owner) || unit.presentation.is_empty() {
            return;
        }
        self.fullscreen_page_layout.continuous_boundary =
            Some(Arc::new(ContinuousReadingBoundarySnapshot {
                ctx: ctx.clone(),
                viewport: ctx.viewport_id(),
                viewport_input: ctx.input(|input| (input.content_rect(), input.pixels_per_point)),
                inputs: self.continuous_boundary_inputs(),
                owner,
                pages: unit.presentation.iter().map(|page| page.idx).collect(),
                position,
                count,
                at_start,
                at_end,
            }));
    }

    fn continuous_boundary_is_current(&self, saved: &ContinuousReadingBoundarySnapshot) -> bool {
        // input_for would create a missing viewport. Inspect only a live input
        // owner, never create one as a side effect of script collection.
        saved.viewport == self.fs_page_scroll_destination_viewport()
            && saved
                .ctx
                .input(|input| input.raw.viewports.contains_key(&saved.viewport))
            && saved.ctx.input_for(saved.viewport, |input| {
                (input.content_rect(), input.pixels_per_point)
            }) == saved.viewport_input
            && saved.inputs == self.continuous_boundary_inputs()
            && self.continuous_boundary_owner_is_current(&saved.owner)
    }

    fn operation_script_continuous_page_state(
        &self,
        idx: usize,
    ) -> (Option<Vec<usize>>, Option<bool>, Option<bool>) {
        let Some(saved) = self
            .fullscreen_page_layout
            .continuous_boundary
            .as_ref()
            .filter(|saved| {
                saved.inputs.anchor == Some(idx) && self.continuous_boundary_is_current(saved)
            })
        else {
            return (None, None, None);
        };
        (
            Some(saved.pages.clone()),
            Some(saved.position == 0 || saved.at_start),
            Some(saved.position + 1 == saved.count || saved.at_end),
        )
    }

    /// This is the Delta consumer's actual manual order (including audio),
    /// rather than the spread builder's narrower image/video navigation list.
    fn operation_script_delta_boundary(&self, idx: usize, direction: i32) -> bool {
        crate::ui_helpers::adjacent_page_navigation_idx_wrapping(
            &self.items,
            self.viewer_navigation_order(idx),
            idx,
            direction,
            false,
            false,
        )
        .is_none()
    }

    fn operation_script_manual_boundary(&self, idx: usize, direction: i32) -> Option<bool> {
        self.items.get(idx)?;
        if self.viewer_unit_mode().is_spread() {
            self.peek_spread_display_composition_for_anchor(idx)?;
            return match Self::spread_page_nav_from_position(
                &self.spread_display_units_cache.units,
                self.spread_display_units_cache.unit_position(idx),
                direction,
                false,
            ) {
                FsPageNav::Delta(_) => Some(self.operation_script_delta_boundary(idx, direction)),
                FsPageNav::Boundary { .. } => Some(true),
                _ => Some(false),
            };
        }
        if let Some(split_direction) = self.split_direction_now() {
            let nav = self.operation_script_navigation_indices();
            if !nav.contains(&idx) {
                return Some(self.operation_script_delta_boundary(idx, direction));
            }
            let split = self.peek_rotation(idx).and_then(|rotation| {
                match self.split_decision(idx, rotation) {
                    SplitDecision::DimensionsUnknown => None,
                    SplitDecision::Split { .. } => Some(true),
                    _ => Some(false),
                }
            });
            let neighbor = crate::ui_helpers::adjacent_idx_in_order(&nav, idx, direction).is_some();
            if neighbor {
                return Some(false);
            }
            let steps = crate::page_split::presentation_steps(&[idx], split_direction, |_, _| {
                split == Some(true)
            });
            let position =
                crate::page_split::current_step_position(&steps, idx, self.fullscreen_page_slice)?;
            return split.map(|_| {
                if direction > 0 {
                    crate::page_split::step_forward(&steps, position)
                        .destination()
                        .is_none()
                } else {
                    crate::page_split::step_backward(&steps, position)
                        .destination()
                        .is_none()
                }
            });
        }
        Some(self.operation_script_delta_boundary(idx, direction))
    }

    pub(super) fn operation_script_display_unit_indices(&self, idx: usize) -> Option<Vec<usize>> {
        self.items.get(idx)?;
        if self.continuous_reading_active_for_idx(idx) {
            return self.operation_script_continuous_page_state(idx).0;
        }
        self.peek_spread_display_composition_for_anchor(idx)
            .map(|composition| {
                composition
                    .pages_in_screen_order(self.viewer_unit_mode())
                    .iter()
                    .map(|page| page.idx)
                    .collect()
            })
    }

    pub(crate) fn operation_script_image_page_state(
        &self,
        idx: usize,
    ) -> (Option<Vec<usize>>, Option<bool>, Option<bool>) {
        if self.continuous_reading_active_for_idx(idx) {
            return self.operation_script_continuous_page_state(idx);
        }
        (
            self.operation_script_display_unit_indices(idx),
            self.operation_script_manual_boundary(idx, -1),
            self.operation_script_manual_boundary(idx, 1),
        )
    }
}
