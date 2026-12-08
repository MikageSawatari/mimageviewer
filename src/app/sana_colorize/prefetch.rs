//! Value-only projection of the existing final-composite prefetch window.
use super::*;

impl App {
    pub(crate) fn ai_colorize_processing_label(&self) -> &'static str {
        if self
            .sana_colorize
            .service
            .get()
            .and_then(|service| service.as_ref().ok())
            .is_some_and(|service| service.is_loading_sessions())
        {
            "AI 着色の準備中"
        } else {
            "AI 着色中"
        }
    }

    fn ai_colorize_prefetch_page_state(&self, idx: usize) -> FsPrefetchPageState {
        let params = self.effective_params(idx);
        if self.post_filter_bypassed
            || !params.colorize.is_enabled()
            || params.colorize.method != crate::colorize::ColorizeMethod::Ai
            || self.fs_entry_is_animated(idx)
        {
            return FsPrefetchPageState::Ready;
        }
        let candidates = self.ai_colorize_entry_candidates(idx);
        let Some((_, entry)) = candidates
            .iter()
            .flatten()
            .find(|(_, entry)| entry.complete)
            .or_else(|| candidates.iter().flatten().next())
        else {
            return FsPrefetchPageState::Missing;
        };
        match &entry.ai_colorize {
            EntryAiColorize::Applied(_) | EntryAiColorize::NotApplicable if entry.complete => {
                FsPrefetchPageState::Ready
            }
            EntryAiColorize::Pending { .. } => FsPrefetchPageState::Active,
            _ => FsPrefetchPageState::Missing,
        }
    }

    pub(crate) fn ai_colorize_prefetch_indicator(
        &mut self,
        fs_idx: usize,
    ) -> Option<FsPrefetchIndicator> {
        let params = self.effective_params(fs_idx);
        if self.post_filter_bypassed
            || !params.colorize.is_enabled()
            || params.colorize.method != crate::colorize::ColorizeMethod::Ai
            || self.fs_entry_is_animated(fs_idx)
            || self.ai_colorize_availability().kind != AiColorizeAvailabilityKind::Ready
            || self.ai_colorize_prefetch_page_state(fs_idx) == FsPrefetchPageState::Active
        {
            return None;
        }
        let (current_pos, targets) = if let Some(source) = self.page_turn_prefetch_targets(
            fs_idx,
            self.settings.prefetch_forward,
            self.settings.prefetch_back,
        ) {
            (source.current_position, source.targets)
        } else {
            let indices = self.collect_image_indices();
            let current_pos = indices.iter().position(|&idx| idx == fs_idx)?;
            let targets = interleaved_prefetch_positions(
                current_pos,
                indices.len(),
                self.settings.prefetch_forward,
                self.settings.prefetch_back,
            )
            .into_iter()
            .map(|pos| (pos, indices[pos]))
            .collect();
            (current_pos, targets)
        };
        build_fs_prefetch_indicator(
            current_pos,
            false,
            targets
                .into_iter()
                .map(|(pos, idx)| (pos, self.ai_colorize_prefetch_page_state(idx))),
        )
    }
}

#[cfg(test)]
mod tests;
