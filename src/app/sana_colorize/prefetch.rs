//! Value-only projection of the shared AI prefetch window.
use super::*;

impl App {
    pub(crate) fn ai_colorize_processing_label(&self) -> &'static str {
        if self
            .ai_colorize_display_unit_pages()
            .into_iter()
            .any(|idx| {
                self.ai_colorize_display_pending(idx)
                    && self
                        .effective_params(idx)
                        .colorize
                        .method
                        .ai_model()
                        .and_then(|model| self.sana_colorize.service_for(model))
                        .is_some_and(|service| service.is_loading_sessions())
            })
        {
            "AI 着色の準備中"
        } else {
            "AI 着色中"
        }
    }

    fn ai_colorize_prefetch_page_state(&self, idx: usize) -> Option<FsPrefetchPageState> {
        if !self.ai_colorize_applies_to_page(idx) {
            return Some(FsPrefetchPageState::Ready);
        }
        let model = self.effective_params(idx).colorize.method.ai_model()?;
        if self.ai_colorize_availability_for(model).kind != AiColorizeAvailabilityKind::Ready {
            // A page that cannot run this model is not outstanding work.
            return None;
        }
        let candidates = self.ai_colorize_entry_candidates(idx);
        let Some((_, entry)) = candidates
            .iter()
            .flatten()
            .find(|(_, entry)| entry.complete)
            .or_else(|| candidates.iter().flatten().next())
        else {
            return Some(FsPrefetchPageState::Missing);
        };
        match &entry.ai_colorize {
            EntryAiColorize::Applied(_) | EntryAiColorize::NotApplicable if entry.complete => {
                Some(FsPrefetchPageState::Ready)
            }
            EntryAiColorize::Pending { .. } => Some(FsPrefetchPageState::Active),
            // Failures are terminal and do not represent outstanding prefetch work.
            EntryAiColorize::Failed { .. } => None,
            _ => Some(FsPrefetchPageState::Missing),
        }
    }

    pub(crate) fn ai_colorize_prefetch_indicator(
        &self,
        fs_idx: usize,
        plan: &AiPrefetchPlan,
    ) -> Option<FsPrefetchIndicator> {
        if !self.ai_colorize_applies_to_page(fs_idx)
            || self
                .effective_params(fs_idx)
                .colorize
                .method
                .ai_model()
                .is_none_or(|model| {
                    self.ai_colorize_availability_for(model).kind
                        != AiColorizeAvailabilityKind::Ready
                })
            || self.ai_colorize_prefetch_page_state(fs_idx) == Some(FsPrefetchPageState::Active)
        {
            return None;
        }
        build_fs_prefetch_indicator(
            plan.current_position,
            false,
            plan.targets.iter().filter_map(|&(pos, idx)| {
                self.ai_colorize_prefetch_page_state(idx)
                    .map(|state| (pos, state))
            }),
        )
    }
}

#[cfg(test)]
mod tests;
