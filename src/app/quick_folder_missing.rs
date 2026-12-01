//! A missing A/B location keeps its remembered target until the confirmed load adopts.

use super::*;

#[derive(Clone, Debug)]
pub(crate) struct QuickFolderMissingPrompt {
    pub(crate) slot: QuickFolderSlotId,
    pub(crate) remembered: PathBuf,
    pub(crate) parent: PathBuf,
    switch_sequence: u64,
    active_slot: Option<QuickFolderSlotId>,
    location: Option<FolderNavHistoryTarget>,
    surface_generation: u64,
    main_context: ViewerContextId,
    remote_acquisition_sequence: Option<u64>,
}

impl App {
    pub(crate) fn prompt_quick_folder_missing(
        &mut self,
        slot: QuickFolderSlotId,
        remembered: PathBuf,
        parent: PathBuf,
    ) {
        // The button has already retired earlier requests and advanced the switch epoch.
        self.quick_folder_missing_prompt = Some(Box::new(QuickFolderMissingPrompt {
            slot,
            remembered,
            parent,
            switch_sequence: self.quick_folder_switch_sequence,
            active_slot: self.active_quick_folder_slot,
            location: self.folder_nav_current_target(),
            surface_generation: self.top_level_grid_view.generation(),
            main_context: self.viewer_context_main(),
            remote_acquisition_sequence: self
                .remote_session_handle()
                .map(|handle| handle.snapshot().acquisition_sequence),
        }));
    }

    fn quick_folder_missing_prompt_is_current(&self, prompt: &QuickFolderMissingPrompt) -> bool {
        !self.remote_session_blocks_local_control()
            && self.quick_folder_switch_sequence == prompt.switch_sequence
            && self.active_quick_folder_slot == prompt.active_slot
            && self.folder_nav_current_target() == prompt.location
            && self.top_level_grid_view.generation() == prompt.surface_generation
            && self.viewer_context_main() == prompt.main_context
            && self
                .remote_session_handle()
                .map(|handle| handle.snapshot().acquisition_sequence)
                == prompt.remote_acquisition_sequence
    }

    pub(crate) fn discard_stale_quick_folder_missing_prompt(&mut self) {
        if self
            .quick_folder_missing_prompt
            .as_ref()
            .is_some_and(|prompt| !self.quick_folder_missing_prompt_is_current(prompt))
        {
            self.quick_folder_missing_prompt = None;
            crate::logger::log("[quick-folder] closed stale missing-location prompt");
        }
    }

    pub(crate) fn resolve_quick_folder_missing_prompt(&mut self, move_to_parent: bool) -> bool {
        let Some(prompt) = self.quick_folder_missing_prompt.take() else {
            return false;
        };
        if !move_to_parent {
            return false;
        }
        if !self.quick_folder_missing_prompt_is_current(&prompt)
            || self
                .quick_folder_target(prompt.slot)
                .is_none_or(|target| !crate::folder_tree::path_eq(target, &prompt.remembered))
        {
            crate::logger::log("[quick-folder] rejected stale missing-location confirmation");
            return false;
        }
        // Capture the new request's source only after the one existing retirement boundary.
        self.retire_main_list_requests_for_surface_switch();
        self.start_physical_history_transition(
            PhysicalHistoryIntent::QuickFolder {
                slot: prompt.slot,
                expected_remembered: Some(prompt.remembered),
            },
            prompt.parent,
            StartupListIntent::ExplicitList,
        )
    }
}
