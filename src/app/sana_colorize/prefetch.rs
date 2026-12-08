//! Value-only projection of the shared AI prefetch window.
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
        &self,
        fs_idx: usize,
        plan: &AiPrefetchPlan,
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
        build_fs_prefetch_indicator(
            plan.current_position,
            false,
            plan.targets
                .iter()
                .map(|&(pos, idx)| (pos, self.ai_colorize_prefetch_page_state(idx))),
        )
    }
}

#[cfg(test)]
mod tests;
