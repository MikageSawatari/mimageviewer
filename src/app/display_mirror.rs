use super::*;

/// 操作の入口だけを記録する。表示可否や配送先の判断には使わない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DisplayMirrorSource {
    NativeHudMenu,
    EguiHudMenu,
    NativeContextMenu,
    EguiContextMenu,
    Key,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayMirrorNotification {
    Published,
    NoFullscreenIndex,
    NotImageOrVideo,
    WindowedPresentation,
}

/// One-shot grid provenance, including the admitted transition into a viewer.
/// The existing open intent carries this through startup/decoder/host waits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FsGridOpenIntent {
    #[default]
    None,
    Grid,
    ViewerEntry,
}

impl From<bool> for FsGridOpenIntent {
    fn from(from_grid: bool) -> Self {
        if from_grid { Self::Grid } else { Self::None }
    }
}

impl FsGridOpenIntent {
    pub(crate) fn is_from_grid(self) -> bool {
        self != Self::None
    }

    pub(crate) fn admit_viewer_entry(self, previously_browsing: bool) -> Self {
        match (self.is_from_grid(), previously_browsing) {
            (false, _) => Self::None,
            (true, false) => Self::ViewerEntry,
            (true, true) => Self::Grid,
        }
    }

    pub(crate) fn is_viewer_entry(self) -> bool {
        self == Self::ViewerEntry
    }
}

/// An admitted media open owns its origin until it is loaded or discarded.
/// Never restore this intent to the App's unaccepted next-open slot.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeferredMediaOpen {
    pub(crate) idx: usize,
    pub(crate) open_intent: FsGridOpenIntent,
}

#[cfg(windows)]
impl DeferredMediaOpen {
    pub(crate) fn new(idx: usize, open_intent: FsGridOpenIntent) -> Self {
        Self { idx, open_intent }
    }

    pub(crate) fn remap(self, remap: impl FnOnce(usize) -> Option<usize>) -> Option<Self> {
        remap(self.idx).map(|idx| Self { idx, ..self })
    }
}

impl App {
    pub(super) fn main_window_is_browsing(&self) -> bool {
        #[cfg(windows)]
        {
            self.with_viewer_context_ref(self.viewer_context_main(), |owner| {
                owner.fullscreen_idx().is_some()
                    && owner.presentation() != ViewerPresentation::DetachedWindow
                    && owner
                        .fullscreen_idx()
                        .and_then(|idx| owner.items().get(idx))
                        .is_some_and(|item| {
                            item.has_page_data() || matches!(item, GridItem::Video(_))
                        })
            })
            .unwrap_or(false)
        }
        #[cfg(not(windows))]
        {
            self.fullscreen_idx
                .and_then(|idx| self.items.get(idx))
                .is_some_and(|item| item.has_page_data() || matches!(item, GridItem::Video(_)))
        }
    }

    #[cfg(windows)]
    pub(crate) fn sync_all_native_display_mirror(&mut self) {
        let requested = self.display_mirror.0;
        for id in self.viewer_context_ids() {
            let _ = self.with_viewer_context(id, |app| {
                for entry in app.fs_cache.values() {
                    if let FsCacheEntry::Video { player, .. } = entry {
                        player.set_native_video_display_mirror(requested);
                    }
                }
                if let Some(pending) = &app.native_video_source_swap_pending {
                    pending.native_output.set_video_display_mirror(requested);
                }
            });
        }
    }

    /// Facts belong to the currently projected owner; global edit drafts only belong to
    /// the foreground context. Passive images retain their capture-time mirror instead.
    pub(crate) fn display_mirror_effective_for_view(&self) -> bool {
        let exclusive = self.fs_exclusive_view.is_depth()
            || self.fs_exclusive_view.is_plane_view()
            || self
                .fullscreen_idx
                .is_some_and(|idx| self.fs_exclusive_view_active(idx).is_some());
        self.display_mirror.effective(
            self.page_edit_tools_owned_by_projected_context() && self.page_edit_tool_owns_canvas(),
            exclusive,
            self.page_edit_tools_owned_by_projected_context()
                && self.compare_view_mode != CompareViewMode::Off,
        )
    }

    pub(crate) fn toggle_display_mirror(
        &mut self,
        ctx: &egui::Context,
        source: DisplayMirrorSource,
    ) {
        self.display_mirror.0 = !self.display_mirror.0;
        #[cfg(windows)]
        self.sync_all_native_display_mirror();
        let notification = self.display_mirror_notification();
        crate::log!(
            "[display-mirror] source={source:?} enabled={} notification={notification:?} fullscreen_idx={:?} presentation={:?}",
            self.display_mirror.0,
            self.fullscreen_idx,
            self.viewer_presentation,
        );
        if notification == DisplayMirrorNotification::Published {
            self.show_feedback_toast(if self.display_mirror.0 {
                "左右反転: オン".to_owned()
            } else {
                "左右反転: オフ".to_owned()
            });
        }
        let viewports = ctx.input(|input| input.raw.viewports.keys().copied().collect::<Vec<_>>());
        for viewport in viewports {
            ctx.request_repaint_of(viewport);
        }
    }

    fn display_mirror_notification_visible(&self) -> bool {
        self.display_mirror_notification() == DisplayMirrorNotification::Published
    }

    fn display_mirror_notification(&self) -> DisplayMirrorNotification {
        if self.fullscreen_idx.is_none() {
            return DisplayMirrorNotification::NoFullscreenIndex;
        }
        if !self
            .fullscreen_idx
            .and_then(|idx| self.items.get(idx))
            .is_some_and(|item| item.has_page_data() || matches!(item, GridItem::Video(_)))
        {
            return DisplayMirrorNotification::NotImageOrVideo;
        }
        #[cfg(windows)]
        if self.detached_viewer_window_id().is_some() {
            return DisplayMirrorNotification::Published;
        }
        if self.viewer_presentation != ViewerPresentation::MainWindow {
            DisplayMirrorNotification::Published
        } else {
            DisplayMirrorNotification::WindowedPresentation
        }
    }

    pub(super) fn notify_display_mirror_on_viewer_entry(&mut self, new_grid_entry: bool) {
        if new_grid_entry && self.display_mirror.0 && self.display_mirror_notification_visible() {
            self.show_feedback_toast("左右反転で表示しています".to_owned());
        }
    }
}
