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
pub(in crate::app) fn new_material_supersedes_held(
    new: &EntryAiColorize,
    held_ai_applied: bool,
) -> bool {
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
        self.ai_colorize_entry_candidates(idx)
            .into_iter()
            .flatten()
            .next()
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

    pub(crate) fn passthrough_ai_colorize_result(
        &self,
        idx: usize,
    ) -> Option<Arc<AiColorizeResult>> {
        let entry = self.reusable_ai_colorize_entry(idx)?;
        match &entry.ai_colorize {
            EntryAiColorize::Applied(result) => Some(Arc::clone(result)),
            _ => None,
        }
    }

    /// Proxy pixels, Reuse and the continuous waiting display share one admission
    /// and identity boundary. This lookup does not make an old full output current.
    fn reusable_ai_colorize_entry(&self, idx: usize) -> Option<&FinalCompositeEntry> {
        let params = self.effective_params(idx);
        if self.post_filter_bypassed
            || !params.colorize.is_enabled()
            || !params.colorize.method.is_ai()
            || self
                .ai_colorize_availability_for(params.colorize.method.ai_model().expect("AI model"))
                .kind
                != AiColorizeAvailabilityKind::Ready
        {
            return None;
        }
        let conditions = AiColorizeConditions::from_params(params);
        let applied = |entry: &FinalCompositeEntry| {
            entry.complete
                && entry.ai_colorize_conditions == conditions
                && matches!(entry.ai_colorize, EntryAiColorize::Applied(_))
        };
        let exact = self
            .ai_colorize_entry_candidates(idx)
            .into_iter()
            .flatten()
            .find(|(_, entry)| applied(entry));
        let edit_key = self.current_edit_result_key(idx);
        let (_, entry) = exact.or_else(|| {
            if !self.ai_colorize_applies_to_page(idx) {
                return None;
            }
            self.final_composite_cache
                .iter()
                .filter(|(key, entry)| {
                    key.edit_key == edit_key
                        && applied(entry)
                        && self.display_texture_matches_page(&entry.texture, idx)
                        && self
                            .final_ai_key_for_pixels(edit_key, entry.source_size, params)
                            .map_or(0, |ai| ai.bg)
                            == key.bg
                        && key.bg <= u8::from(self.fs_transparent_bg_mode == 1)
                })
                .min_by_key(|(key, _)| (key.params_hash, key.bg))
                .map(|(key, entry)| (*key, entry))
        })?;
        Some(entry)
    }

    /// A catalog row written before source dimensions were stored would lay its
    /// stand-in out at thumbnail size. While the previous full output is still
    /// held, treat such a row as having no usable stand-in: that output already
    /// carries the page size and stays on screen until the rebuild replaces it.
    pub(crate) fn continuous_waiting_material_replaces_proxy(&self, idx: usize) -> bool {
        matches!(
            self.thumbnails.get(idx),
            Some(ThumbnailState::Loaded {
                source_dims: None,
                ..
            })
        ) && self.continuous_waiting_colorize_material(idx).is_some()
    }

    /// Display only while another continuous page owns the processing slot.
    /// Never observe this material as a processed transition or completion.
    pub(crate) fn continuous_waiting_colorize_material(
        &self,
        idx: usize,
    ) -> Option<crate::gpu_lanczos::FullscreenPaintResource> {
        if !self.colorize_display_requires_final_effect(idx) {
            return None;
        }
        let entry = self.reusable_ai_colorize_entry(idx)?;
        if !entry.colorize_input_only {
            return None;
        }
        Some(
            self.fs_resource_for_accepted_texture(
                idx,
                entry.texture.clone(),
                crate::source_coverage::SourceCoverage::FullSource,
                entry.display_basis,
            )
            .with_page_material_kind(crate::gpu_lanczos::FullscreenPageMaterialKind::Provisional),
        )
    }
}

#[cfg(test)]
mod tests;
