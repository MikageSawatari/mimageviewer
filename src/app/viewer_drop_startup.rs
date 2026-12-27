//! Viewer drops refuse immediately when preparation is interrupted.
use super::*;

/// The target may disappear while its parent listing is being read. The scan policy goes
/// with the listing: a stale one would send the empty result back for another scan.
pub(super) fn discard_missing_viewer_drop_target(result: &mut StartupOpenPathResolveResult) {
    if super::viewer_drop_open::resolve_viewer_drop_path(&result.requested).is_err() {
        result.resolved = None;
        result.direct_media = None;
        result.folder_scan = None;
        result.scan_policy = None;
        result.scan_policy_mixed = false;
    }
}

impl App {
    pub(super) fn cancel_blocked_viewer_drop_startup(&mut self, ctx: &egui::Context) -> bool {
        let viewer_drop = self
            .startup_open_path_resolve_pending
            .as_ref()
            .and_then(|pending| pending.owner.viewer_open_adoption().request())
            .is_some_and(|request| matches!(request.intent, ViewerOpenIntent::ViewerDrop));
        if !viewer_drop {
            return false;
        }
        let Err(reason) = self.viewer_drop_open_admission(ctx) else {
            return false;
        };
        let mut pending = self.startup_open_path_resolve_pending.take().unwrap();
        let held = pending.held_resolve_for_activation_admission.take();
        let elapsed = pending.elapsed();
        drop(pending); // Drops the receiver and cancels the worker before restoring its predecessor.
        self.resume_activation_held_open(held, elapsed);
        self.notify_viewer_drop(reason);
        true
    }

    pub(super) fn viewer_drop_startup_refusal(
        &self,
        owner: &StartupOpenPathOwner,
        result: &StartupOpenPathResolveResult,
        ctx: &egui::Context,
    ) -> Option<String> {
        let ViewerOpenIntent::ViewerDrop = owner.viewer_open_adoption().request()?.intent else {
            return None;
        };
        self.viewer_drop_open_admission(ctx).err().or_else(|| {
            result
                .resolved
                .is_none()
                .then(|| "ファイルが見つかりません".into())
        })
    }
}
