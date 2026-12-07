//! Normal-image paint facts and the short, entry-owned colour transition.
use super::*;
use crate::displayed_image_transform::DisplayedImageTransform;
use crate::gpu_lanczos::{FullscreenPaintPayload, LanczosOutput};

const FADE_SECONDS: f32 = 0.375;

/// View conditions only: neither the managed nor Native texture identity is a
/// draw condition. Replacing white/black pixels with colour preserves this key.
#[derive(Clone, Copy, PartialEq)]
struct AiColorizeDrawRequest {
    transform: DisplayedImageTransform,
    clip: egui::Rect,
    native_size: Option<[usize; 2]>,
    native_region: Option<egui::Rect>,
    post_filter: crate::adjustment::PostFilter,
    smoothing: u32,
    anime_limit: crate::settings::AnimeUpscaleSourceLimit,
}

#[derive(Clone, Copy)]
pub(crate) struct AiColorizeLastPaint {
    request: AiColorizeDrawRequest,
    native_output_id: Option<egui::TextureId>,
    anchor: Option<usize>,
    flow: crate::settings::ReadingFlow,
    scroll: f32,
}

pub(crate) struct AiColorizeFade {
    pub(crate) texture: egui::TextureHandle,
    pub(crate) scaled_output: Option<Arc<LanczosOutput>>,
    draw_request: AiColorizeDrawRequest,
    started_at: Instant,
    ended: Cell<bool>,
}

impl AiColorizeFade {
    fn expired_at(&self, now: Instant) -> bool {
        self.ended.get()
            || now.saturating_duration_since(self.started_at).as_secs_f32() >= FADE_SECONDS
    }
}

impl App {
    /// Called only immediately after a normal single/spread/continuous page is
    /// actually painted, never by ensure, offer, receipt, or auxiliary views.
    pub(crate) fn paint_ai_colorize_normal_overlay(
        &self,
        idx: usize,
        resource: &FullscreenPaintPayload,
        transform: &DisplayedImageTransform,
        painter: &egui::Painter,
        ordinary: bool,
    ) {
        if !ordinary
            || !matches!(self.compare_view_mode, crate::app::CompareViewMode::Off)
            || self.fs_display_stage(
                idx,
                self.original_preview_active_for_frame(painter.ctx(), idx),
            ) != crate::ui_fullscreen::FsDisplayStage::Final
            || !painter
                .clip_rect()
                .intersect(transform.hit_rect)
                .is_positive()
        {
            return;
        }
        let viewport = painter.ctx().viewport_id();
        // Cached painters and not-yet-created/retired destinations do not prove
        // a live paint. The frame query asserts when the registration is absent.
        if painter.ctx().viewport_registration(viewport).is_none() {
            return;
        }
        let edit_key = self.current_edit_result_key(idx);
        let source_id = resource.source_texture_id();
        if self
            .fs_holdover_tex
            .as_deref()
            .is_some_and(|held| held.page_for_texture_id(source_id).is_some())
            || self
                .continuous_page_transitions
                .get(&idx)
                .is_some_and(|held| held.texture.source_texture_id() == source_id)
        {
            return;
        }
        let Some((_, entry)) = self.final_composite_cache.iter().find(|(key, entry)| {
            key.edit_key == edit_key
                && entry.texture.id() == source_id
                && **key
                    == self.final_composite_key_for_pixels(
                        edit_key,
                        entry.source_size,
                        self.effective_params(idx),
                    )
        }) else {
            return;
        };
        let request = AiColorizeDrawRequest {
            transform: *transform,
            clip: painter.clip_rect(),
            native_size: resource.lanczos_output().map(|output| output.size()),
            native_region: resource.visible_source_uv_rect(),
            post_filter: if self.post_filter_bypassed {
                crate::adjustment::PostFilter::None
            } else {
                self.effective_params(idx).post_filter
            },
            smoothing: self.settings.downscale_smoothing_percent,
            anime_limit: self.settings.anime_upscale_source_limit,
        };
        if let EntryAiColorize::Pending {
            last_drawn,
            last_paint,
            ..
        } = &entry.ai_colorize
        {
            last_drawn.set(Some((
                viewport,
                painter.ctx().cumulative_frame_nr_for(viewport),
            )));
            last_paint.set(Some(AiColorizeLastPaint {
                request,
                native_output_id: resource.lanczos_output().map(|output| output.texture_id()),
                anchor: self.fullscreen_idx,
                flow: self.reading_flow,
                scroll: self.fs_vertical_scroll,
            }));
        }
        let Some(fade) = entry.ai_colorize_fade.as_ref() else {
            return;
        };
        let now = Instant::now();
        if fade.expired_at(now) {
            return;
        }
        if fade.draw_request != request {
            fade.ended.set(true);
            return;
        }
        let remaining =
            1.0 - now.saturating_duration_since(fade.started_at).as_secs_f32() / FADE_SECONDS;
        let tint =
            egui::Color32::from_white_alpha((255.0 * remaining.clamp(0.0, 1.0)).round() as u8);
        if let Some(output) = &fade.scaled_output {
            transform.paint_material_texture(
                painter,
                output.texture_id(),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                output.visible_source_uv_rect(),
                tint,
            );
            crate::gpu_lanczos::retain_owner_for_fullscreen_paint_batch(
                painter,
                Arc::clone(output),
            );
        } else {
            transform.paint_texture(painter, fade.texture.id(), tint);
        }
        painter
            .ctx()
            .request_repaint_of(self.page_turn_destination().viewport);
    }

    fn ai_colorize_paint_still_displays(&self, idx: usize, paint: AiColorizeLastPaint) -> bool {
        let Some(current) = self.fullscreen_idx else {
            return false;
        };
        if paint.flow != self.reading_flow {
            return false;
        }
        if self.reading_flow.is_paged() {
            self.current_final_prepare_occurrences(current)
                .map_or(idx == current, |pages| {
                    pages.iter().any(|page| page.idx == idx)
                })
        } else {
            // Changing anchor/scroll before the next draw retires the old visible
            // band. Unchanged paint geometry supplies its actual visible pages.
            paint.anchor == Some(current)
                && paint.scroll == self.fs_vertical_scroll
                && self
                    .fullscreen_page_layout
                    .page_by_idx(idx)
                    .is_some_and(|page| {
                        page.transform
                            .hit_rect
                            .intersect(paint.request.clip)
                            .is_positive()
                    })
        }
    }

    /// Transfer old pixels and the exact Native allocation out of their caches.
    /// The normal adopter immediately publishes the new entry under this key.
    pub(in crate::app) fn take_ai_colorize_fade(
        &mut self,
        ctx: &egui::Context,
        key: FinalCompositeKey,
        has_transparency: bool,
    ) -> Option<Box<AiColorizeFade>> {
        if has_transparency {
            return None;
        }
        let entry = self.final_composite_cache.get(&key)?;
        if entry.has_transparency {
            return None;
        }
        let EntryAiColorize::Pending {
            last_drawn,
            last_paint,
            ..
        } = &entry.ai_colorize
        else {
            return None;
        };
        let (viewport, drawn_frame) = last_drawn.get()?;
        let paint = last_paint.get()?;
        let current_viewport = self.page_turn_destination().viewport;
        if viewport != current_viewport || ctx.viewport_registration(current_viewport).is_none() {
            return None;
        }
        let frame = ctx.cumulative_frame_nr_for(current_viewport);
        if drawn_frame > frame
            || frame - drawn_frame > 1
            || !self.ai_colorize_paint_still_displays(key.edit_key.idx, paint)
        {
            return None;
        }
        let old = self.final_composite_cache.entries.remove(&key)?;
        let scaled_output = match paint.native_output_id {
            Some(output) => Some(self.fs_lanczos_cache.take_ai_colorize_output(
                key.edit_key.idx,
                old.texture.id(),
                output,
            )?),
            None => None,
        };
        Some(Box::new(AiColorizeFade {
            texture: old.texture,
            scaled_output,
            draw_request: paint.request,
            started_at: Instant::now(),
            ended: Cell::new(false),
        }))
    }

    pub(in crate::app) fn clean_ai_colorize_fades(&mut self, now: Instant) {
        for entry in self.final_composite_cache.values_mut() {
            if entry
                .ai_colorize_fade
                .as_ref()
                .is_some_and(|fade| fade.expired_at(now))
            {
                entry.ai_colorize_fade = None;
            }
        }
    }
}

#[cfg(test)]
mod tests;
