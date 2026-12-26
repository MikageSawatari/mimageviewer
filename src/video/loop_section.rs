//! A selected repeat interval belongs to the player, not to its last decoded PTS.

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LoopSection {
    pub start: f64,
    pub end: Option<f64>,
}

#[derive(Debug, Default)]
pub(crate) struct LoopSectionState {
    pub section: Option<LoopSection>,
    pub requested: Option<f64>,
}

impl LoopSectionState {
    pub fn relocate(&mut self, target: f64) {
        self.requested = Some(target);
        if self.section.is_some_and(|section| section.start != target) {
            self.section = None;
        }
    }

    pub fn clear_section(&mut self) {
        self.section = None;
    }

    pub fn frame_step(&mut self) {
        *self = Self::default();
    }

    pub fn selection_position(&self, base: f64, interrupted: bool) -> f64 {
        if interrupted {
            base
        } else {
            self.requested.map_or(base, |target| base.max(target))
        }
    }

    pub fn resolve(&mut self, starts: &[f64], base: f64, interrupted: bool) -> LoopSection {
        // Retire the failed request once; later ticks retain the newly selected interval.
        if interrupted && self.requested.take().is_some() {
            self.section = None;
        }
        if let Some(section) = self.section {
            if (section.start == 0.0 || starts.contains(&section.start))
                && section.end == crate::settings::first_boundary_after(starts, section.start)
            {
                return section;
            }
        }
        let start = crate::settings::start_at(starts, base).unwrap_or(0.0);
        let section = LoopSection {
            start,
            end: crate::settings::first_boundary_after(starts, start),
        };
        self.section = Some(section);
        section
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requested_position_preserves_two_early_returns_and_close_markers() {
        let mut state = LoopSectionState::default();
        let starts = [10.0, 10.01, 20.0];
        state.relocate(10.01);
        for _ in 0..2 {
            let base = state.selection_position(10.0097, false);
            assert_eq!(state.resolve(&starts, base, false).start, 10.01);
            state.relocate(10.01);
        }
        state.relocate(10.0);
        assert_eq!(state.resolve(&starts, 10.0, false).start, 10.0);
    }

    #[test]
    fn edits_disable_and_frame_step_reselect_without_touching_sibling() {
        let mut state = LoopSectionState::default();
        let mut sibling = LoopSectionState::default();
        assert_eq!(sibling.resolve(&[5.0, 15.0], 6.0, false).start, 5.0);
        state.relocate(12.0);
        assert_eq!(state.resolve(&[10.0, 20.0], 12.0, false).start, 10.0);
        assert_eq!(state.resolve(&[10.0, 11.0, 20.0], 12.0, false).start, 11.0);
        assert_eq!(state.resolve(&[20.0], 12.0, false).start, 0.0);
        state.clear_section();
        assert_eq!(state.resolve(&[10.0, 20.0], 22.0, false).start, 20.0);
        state.frame_step();
        assert_eq!(state.requested, None);
        assert_eq!(state.resolve(&[10.0, 20.0], 9.9997, false).start, 0.0);
        assert_eq!(sibling.section.unwrap().start, 5.0);
    }

    #[test]
    fn interrupted_request_does_not_select_a_future_interval() {
        let mut state = LoopSectionState::default();
        state.relocate(20.0);
        assert_eq!(state.selection_position(9.9997, true), 9.9997);
    }

    #[test]
    fn interrupted_request_reselects_once_then_keeps_the_new_section() {
        let mut state = LoopSectionState::default();
        let starts = [0.0, 10.0, 20.0];
        state.relocate(10.0);
        assert_eq!(state.resolve(&starts, 10.0, false).start, 10.0);
        assert_eq!(state.resolve(&starts, 5.0, true).start, 0.0);
        assert_eq!(state.requested, None);
        // The interrupted serial stays visible, but no request remains to retire.
        assert_eq!(state.resolve(&starts, 15.0, true).start, 0.0);
    }
}
