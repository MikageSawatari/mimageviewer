//! Pixel identity and the existing old-colour holding mechanisms.
use super::*;

pub(in crate::app) fn same_ai_colorize_result(
    left: &Option<Arc<AiColorizeResult>>,
    right: &Option<Arc<AiColorizeResult>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => Arc::ptr_eq(left, right),
        _ => false,
    }
}

/// A held colour remains visible until the replacement has finished or stopped.
fn new_material_supersedes_held(new: &EntryAiColorize, held_ai_applied: bool) -> bool {
    !held_ai_applied || !matches!(new, EntryAiColorize::Pending { .. })
}

impl App {
    pub(crate) fn material_ai_colorize_applied(
        &self,
        idx: usize,
        texture: egui::TextureId,
    ) -> bool {
        self.final_composite_cache.iter().any(|(key, entry)| {
            key.edit_key.idx == idx
                && matches!(entry.ai_colorize, EntryAiColorize::Applied(_))
                && (entry.texture.id() == texture
                    || self.comic_cache.get(&idx).is_some_and(|comic| {
                        comic.texture.id() == texture && Arc::ptr_eq(&comic.base, &entry.pixels)
                    }))
        }) || self
            .passthrough_rendition_cache
            .entries
            .values()
            .any(|entry| entry.texture.id() == texture && entry.ai_colorize_result.is_some())
    }

    pub(crate) fn final_material_supersedes_held(&self, idx: usize, held_ai_applied: bool) -> bool {
        let edit_key = self.current_edit_result_key(idx);
        self.final_composite_cache
            .iter()
            .find(|(key, entry)| {
                key.edit_key == edit_key
                    && **key
                        == self.final_composite_key_for_pixels(
                            edit_key,
                            entry.source_size,
                            self.effective_params(idx),
                        )
                    && self.display_texture_matches_page(&entry.texture, idx)
            })
            .is_none_or(|(_, entry)| {
                new_material_supersedes_held(&entry.ai_colorize, held_ai_applied)
            })
    }

    pub(in crate::app) fn release_continuous_transition_for_final(
        &mut self,
        key: FinalCompositeKey,
    ) {
        let Some(entry) = self.final_composite_cache.get(&key) else {
            return;
        };
        if entry.complete
            && self
                .continuous_page_transitions
                .get(&key.edit_key.idx)
                .is_none_or(|held| {
                    new_material_supersedes_held(&entry.ai_colorize, held.ai_applied)
                })
        {
            self.continuous_page_transitions.remove(&key.edit_key.idx);
        }
    }

    pub(crate) fn select_continuous_processed_material(
        &self,
        idx: usize,
        new: Option<crate::gpu_lanczos::FullscreenPaintResource>,
    ) -> Option<crate::gpu_lanczos::FullscreenPaintResource> {
        let held = self.continuous_page_transition_texture(idx);
        if self
            .continuous_page_transitions
            .get(&idx)
            .is_some_and(|held| !self.final_material_supersedes_held(idx, held.ai_applied))
        {
            return held.or(new);
        }
        new.or(held)
    }

    pub(in crate::app) fn passthrough_ai_colorize_result(
        &self,
        idx: usize,
    ) -> Option<Arc<AiColorizeResult>> {
        let params = self.effective_params(idx);
        if self.post_filter_bypassed
            || !params.colorize.is_enabled()
            || params.colorize.method != crate::colorize::ColorizeMethod::Ai
            || self.ai_colorize_availability().kind != AiColorizeAvailabilityKind::Ready
        {
            return None;
        }
        let (_, entry) = self.exact_complete_final_composite_entry(idx)?;
        match &entry.ai_colorize {
            EntryAiColorize::Applied(result) => Some(Arc::clone(result)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
