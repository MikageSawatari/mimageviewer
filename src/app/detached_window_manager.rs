use std::collections::HashMap;
#[cfg(test)]
use std::collections::HashSet;

use super::ActionSurface;
#[cfg(windows)]
use super::DetachedRightDragViewerIdentity;
use super::external_open::MainReturn;
#[cfg(windows)]
use crate::ring_shortcut::RightDragCommand;

#[cfg(windows)]
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetachedWindowState {
    Opening,
    Active,
    Parked,
    ParkedLive,
    Resuming,
    Closing,
}

/// Stable ownership identity of one detached viewport/session.
///
/// The OS HWND may be recreated while this lease remains live, so it is deliberately
/// separate from [`DetachedHostClaim`].
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct DetachedSessionLease {
    pub(crate) window_id: u64,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DetachedWindowPurpose {
    #[default]
    Normal,
    /// Shared external-view purpose for both --view and browser integration.
    /// Placement is a request creation value, not a different window purpose.
    BrowserView,
}

/// Whether creation supplied a position, independent of the position eventually used.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetachedPlacementOrigin {
    Saved,
    Requested,
}

/// Exact identity of one OS-host incarnation owned by a detached session lease.
///
/// `HWND` values can be reused by Windows. The manager-issued incarnation prevents an
/// old asynchronous prepare effect from becoming valid again after clear/recreate.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DetachedHostClaim {
    pub(crate) lease: DetachedSessionLease,
    pub(crate) incarnation: u64,
    pub(crate) hwnd: u64,
}

/// Root-side visibility, maximization and focus are committed together only after
/// this host has received its physical placement.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ShowRequest {
    pub(crate) maximized: Option<bool>,
    pub(crate) focus: bool,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlacementOutcome {
    Exact,
    Mismatch,
}

/// Backend geometry is a change notification, never the persisted placement.
/// Focus/title changes deliberately do not cause an HWND sample.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GeometryNotification {
    outer: Option<egui::Rect>,
    inner: Option<egui::Rect>,
    native_pixels_per_point: Option<f32>,
    pub(super) minimized: bool,
    maximized: bool,
}

#[cfg(windows)]
impl GeometryNotification {
    pub(super) fn from_viewport(viewport: &egui::ViewportInfo) -> Option<Self> {
        (viewport.outer_rect.is_some() || viewport.minimized == Some(true)).then_some(Self {
            outer: viewport.outer_rect,
            inner: viewport.inner_rect,
            native_pixels_per_point: viewport.native_pixels_per_point,
            minimized: viewport.minimized.unwrap_or(false),
            maximized: viewport.maximized.unwrap_or(false),
        })
    }
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostPlacement {
    Unplaced {
        show_request: Option<ShowRequest>,
        awaiting_unzoom: bool,
        pending_mode: Option<bool>,
    },
    Placed {
        incarnation: u64,
        outcome: PlacementOutcome,
        pending_mode: Option<bool>,
    },
}

#[cfg(windows)]
impl HostPlacement {
    fn pending_mode(&self) -> Option<bool> {
        match self {
            Self::Unplaced { pending_mode, .. } | Self::Placed { pending_mode, .. } => {
                *pending_mode
            }
        }
    }

    fn pending_mode_mut(&mut self) -> &mut Option<bool> {
        match self {
            Self::Unplaced { pending_mode, .. } | Self::Placed { pending_mode, .. } => pending_mode,
        }
    }
}

#[cfg(windows)]
impl Default for HostPlacement {
    fn default() -> Self {
        Self::Unplaced {
            show_request: None,
            awaiting_unzoom: false,
            pending_mode: None,
        }
    }
}

/// Progress of a right-drag command recognized by a passive detached window.
/// The command remains owned by that window until its viewer bundle is mounted.
#[cfg(windows)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IdentifiedRightDragCommand {
    pub(crate) command: RightDragCommand,
    pub(crate) viewer_identity: DetachedRightDragViewerIdentity,
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PendingDetachedCommand<T> {
    Recognized { command: T },
    Activating { command: T, command_activation: u64 },
    PendingExecution { command: T },
}

#[cfg(windows)]
pub(crate) type PendingRightDragCommand = PendingDetachedCommand<IdentifiedRightDragCommand>;
#[cfg(windows)]
pub(crate) type PendingPageOverviewCommand =
    PendingDetachedCommand<super::detached_page_overview::IdentifiedPageOverviewCommand>;

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DetachedWindowCommand {
    RightDrag(IdentifiedRightDragCommand),
    PageOverview(super::detached_page_overview::IdentifiedPageOverviewCommand),
}

#[cfg(windows)]
impl From<IdentifiedRightDragCommand> for DetachedWindowCommand {
    fn from(command: IdentifiedRightDragCommand) -> Self {
        Self::RightDrag(command)
    }
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DetachedActivationIntent {
    ActivateOnly,
    Discrete(super::detached_activation::DetachedActivationRequest),
    RightDrag(PendingRightDragCommand),
    PageOverview(PendingPageOverviewCommand),
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetachedActivationDispatch {
    pub(crate) window_id: u64,
    pub(crate) command: Option<DetachedWindowCommand>,
    pub(crate) command_activation: Option<u64>,
    pub(crate) activation: Option<super::detached_activation::DetachedActivationRequest>,
}

#[cfg(windows)]
#[derive(Debug, Clone)]
pub(crate) struct DetachedTrimBBoxEntry {
    pub(crate) item_key: String,
    pub(crate) bbox: Option<egui::Rect>,
}

#[cfg(windows)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum DetachedNativeHost {
    #[default]
    Absent,
    Backend(eframe::native_window_input::NativeWindowAllocationWitness),
    #[cfg(test)]
    Fixture(u64),
}

#[cfg(windows)]
impl DetachedNativeHost {
    fn cached_hwnd(&self) -> u64 {
        match self {
            Self::Absent => 0,
            Self::Backend(owner) => owner
                .allocation()
                .windows_hwnd
                .map(|hwnd| hwnd as u64)
                .unwrap_or(0),
            #[cfg(test)]
            Self::Fixture(hwnd) => *hwnd,
        }
    }

    fn is_current(&self) -> bool {
        match self {
            Self::Absent => false,
            Self::Backend(owner) => owner.is_alive(),
            #[cfg(test)]
            Self::Fixture(hwnd) => *hwnd != 0,
        }
    }
}

#[cfg(windows)]
#[derive(Debug, Clone)]
pub(crate) enum DetachedInitialOpenTerminal {
    ListInMain {
        authority: Box<super::archive_root_list_fallback::RootListAuthority>,
        path: std::path::PathBuf,
    },
}

#[cfg(windows)]
#[derive(Debug, Clone)]
pub(crate) struct DetachedWindowRuntime {
    pub(crate) window_id: u64,
    purpose: DetachedWindowPurpose,
    main_return: MainReturn,
    placement_origin: DetachedPlacementOrigin,
    pub(crate) state: DetachedWindowState,
    native_host: DetachedNativeHost,
    pub(crate) host_incarnation: u64,
    viewport_binding: Option<super::viewport_retirement::ViewportCommandBinding>,
    pub(crate) placement: Option<crate::detached_window_geometry::PhysicalWindowPlacement>,
    pub(crate) builder_placement_latch:
        Option<crate::detached_window_geometry::PhysicalWindowPlacement>,
    pub(crate) host_placement: HostPlacement,
    last_geometry_notification: Option<GeometryNotification>,
    pub(crate) trim_bboxes: std::collections::HashMap<usize, DetachedTrimBBoxEntry>,
    pub(crate) linked: bool,
    pub(crate) activation_intent: Option<DetachedActivationIntent>,
    initial_open_terminal: Option<DetachedInitialOpenTerminal>,
}

#[cfg(windows)]
impl DetachedWindowRuntime {
    /// Current backend allocation only; a retained old Window Arc is not authority.
    pub(crate) fn hwnd(&self) -> u64 {
        if self.native_host.is_current() {
            self.native_host.cached_hwnd()
        } else {
            0
        }
    }

    pub(crate) fn purpose(&self) -> DetachedWindowPurpose {
        self.purpose
    }

    pub(crate) fn main_return(&self) -> MainReturn {
        self.main_return
    }

    pub(crate) fn placement_origin(&self) -> DetachedPlacementOrigin {
        self.placement_origin
    }

    fn new(
        window_id: u64,
        linked: bool,
        purpose: DetachedWindowPurpose,
        main_return: MainReturn,
        placement_origin: DetachedPlacementOrigin,
    ) -> Self {
        Self {
            window_id,
            purpose,
            main_return,
            placement_origin,
            state: DetachedWindowState::Opening,
            native_host: DetachedNativeHost::Absent,
            host_incarnation: 0,
            viewport_binding: None,
            placement: None,
            builder_placement_latch: None,
            host_placement: HostPlacement::default(),
            last_geometry_notification: None,
            trim_bboxes: std::collections::HashMap::new(),
            linked,
            activation_intent: None,
            initial_open_terminal: None,
        }
    }
}

/// Detached window lifecycle state owned independently from the rest of `App`.
///
/// `App` remains responsible for cross-cutting orchestration (settings persistence,
/// media presenter changes, and logging), while runtime state transitions, HWND
/// registration and surface ownership live here.
pub(crate) struct DetachedWindowManager {
    runtimes: HashMap<u64, DetachedWindowRuntime>,
    next_host_incarnation: u64,
    #[cfg(test)]
    live_hwnds_for_test: HashSet<u64>,
    #[cfg(test)]
    pub(super) lifecycle_history_for_test: Vec<DetachedWindowTestEvent>,
    last_input_surface: ActionSurface,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DetachedWindowTestEvent {
    Transition(RuntimeTransition),
    HostRegistered { window_id: u64, incarnation: u64 },
    HostRetired { window_id: u64, incarnation: u64 },
    ShowRequested { window_id: u64, focus: bool },
}

impl Drop for DetachedWindowManager {
    fn drop(&mut self) {
        for runtime in self.runtimes.values_mut() {
            if let Some(binding) = runtime.viewport_binding.take() {
                crate::key_input::retire_native_detached_input_target(binding.registration());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RuntimeTransition {
    pub(super) window_id: u64,
    pub(super) from: DetachedWindowState,
    pub(super) to: DetachedWindowState,
    pub(super) hwnd: u64,
    pub(super) linked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DetachedWindowCreationConflict {
    pub(crate) window_id: u64,
    pub(crate) existing: (DetachedWindowPurpose, MainReturn, DetachedPlacementOrigin),
    pub(crate) requested: (DetachedWindowPurpose, MainReturn, DetachedPlacementOrigin),
}

impl DetachedWindowManager {
    pub(super) fn deliver_initial_open_terminal(
        &mut self,
        lease: DetachedSessionLease,
        terminal: DetachedInitialOpenTerminal,
    ) {
        self.runtimes
            .get_mut(&lease.window_id)
            .expect("initial open owns a window runtime")
            .initial_open_terminal = Some(terminal);
    }

    pub(super) fn take_initial_open_terminal(
        &mut self,
        lease: DetachedSessionLease,
    ) -> Option<DetachedInitialOpenTerminal> {
        self.runtimes
            .get_mut(&lease.window_id)?
            .initial_open_terminal
            .take()
    }

    pub(super) fn discard_initial_open_terminal(&mut self, window_id: u64) {
        if let Some(runtime) = self.runtimes.get_mut(&window_id) {
            runtime.initial_open_terminal = None;
        }
    }

    pub(super) fn new() -> Self {
        Self {
            runtimes: HashMap::new(),
            next_host_incarnation: 0,
            #[cfg(test)]
            live_hwnds_for_test: HashSet::new(),
            #[cfg(test)]
            lifecycle_history_for_test: Vec::new(),
            last_input_surface: ActionSurface::MainWindow,
        }
    }

    fn entry_mut(&mut self, window_id: u64, default_linked: bool) -> &mut DetachedWindowRuntime {
        self.runtimes.entry(window_id).or_insert_with(|| {
            DetachedWindowRuntime::new(
                window_id,
                default_linked,
                DetachedWindowPurpose::Normal,
                MainReturn::Keep,
                DetachedPlacementOrigin::Saved,
            )
        })
    }

    /// Purpose belongs to creation, never to host replacement, park or F11.
    pub(super) fn create_with_purpose(
        &mut self,
        window_id: u64,
        linked: bool,
        purpose: DetachedWindowPurpose,
        main_return: MainReturn,
        placement_origin: DetachedPlacementOrigin,
    ) -> Result<(), DetachedWindowCreationConflict> {
        use std::collections::hash_map::Entry;
        match self.runtimes.entry(window_id) {
            Entry::Occupied(entry) => {
                let runtime = entry.get();
                if (
                    runtime.purpose,
                    runtime.main_return,
                    runtime.placement_origin,
                ) != (purpose, main_return, placement_origin)
                {
                    return Err(DetachedWindowCreationConflict {
                        window_id,
                        existing: (
                            runtime.purpose,
                            runtime.main_return,
                            runtime.placement_origin,
                        ),
                        requested: (purpose, main_return, placement_origin),
                    });
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(DetachedWindowRuntime::new(
                    window_id,
                    linked,
                    purpose,
                    main_return,
                    placement_origin,
                ));
            }
        }
        Ok(())
    }

    /// Adoption moves the sole return responsibility; the window's purpose stays fixed.
    pub(super) fn relinquish_main_return(&mut self) -> Option<MainReturn> {
        let mut inherited = None;
        for runtime in self.runtimes.values_mut() {
            if runtime.main_return != MainReturn::Keep {
                debug_assert!(inherited.is_none(), "multiple external return owners");
                inherited = Some(runtime.main_return);
                runtime.main_return = MainReturn::Keep;
            }
        }
        inherited
    }

    pub(super) fn runtime(&self, window_id: u64) -> Option<&DetachedWindowRuntime> {
        self.runtimes.get(&window_id)
    }

    /// Bind the real Context registration, together with its command sink.
    /// No registration is created for an owner that has not shown a viewport.
    pub(super) fn capture_viewport_registration(
        &mut self,
        window_id: u64,
        context: &egui::Context,
    ) {
        let viewport_id = super::App::detached_image_window_viewport_id(window_id);
        let Some(binding) =
            super::viewport_retirement::ViewportCommandBinding::capture(context, viewport_id)
        else {
            return;
        };
        if let Some(runtime) = self.runtimes.get_mut(&window_id) {
            let registration = binding.registration();
            if let Some(previous) = runtime.viewport_binding.replace(binding)
                && previous.registration() != registration
            {
                crate::key_input::retire_native_detached_input_target(previous.registration());
            }
        }
    }

    /// Move approval before the existing owner removes its runtime or binding.
    pub(super) fn transfer_viewport_retirement(&mut self, window_id: u64) {
        if let Some(binding) = self
            .runtimes
            .get_mut(&window_id)
            .and_then(|runtime| runtime.viewport_binding.take())
        {
            crate::key_input::retire_native_detached_input_target(binding.registration());
            binding.transfer_retirement();
        }
    }

    pub(super) fn placement(
        &self,
        window_id: u64,
    ) -> Option<crate::detached_window_geometry::PhysicalWindowPlacement> {
        self.runtime(window_id)
            .and_then(|runtime| runtime.placement)
    }

    pub(super) fn set_placement(
        &mut self,
        window_id: u64,
        placement: crate::detached_window_geometry::PhysicalWindowPlacement,
        default_linked: bool,
    ) -> Option<crate::detached_window_geometry::PhysicalWindowPlacement> {
        let runtime = self.entry_mut(window_id, default_linked);
        let previous = runtime.placement;
        runtime.placement = Some(placement);
        previous
    }

    pub(super) fn trim_bbox(
        &self,
        window_id: u64,
        idx: usize,
        item_key: &str,
    ) -> Option<Option<egui::Rect>> {
        self.runtime(window_id)
            .and_then(|runtime| runtime.trim_bboxes.get(&idx))
            .filter(|entry| entry.item_key == item_key)
            .map(|entry| entry.bbox)
    }

    pub(super) fn set_trim_bbox(
        &mut self,
        window_id: u64,
        idx: usize,
        item_key: String,
        bbox: Option<egui::Rect>,
        default_linked: bool,
    ) {
        self.entry_mut(window_id, default_linked)
            .trim_bboxes
            .insert(idx, DetachedTrimBBoxEntry { item_key, bbox });
    }

    pub(super) fn builder_placement_latch(
        &self,
        window_id: u64,
    ) -> Option<crate::detached_window_geometry::PhysicalWindowPlacement> {
        self.runtime(window_id)
            .and_then(|runtime| runtime.builder_placement_latch)
    }

    pub(super) fn set_builder_placement_latch(
        &mut self,
        window_id: u64,
        placement: crate::detached_window_geometry::PhysicalWindowPlacement,
        default_linked: bool,
    ) -> Option<crate::detached_window_geometry::PhysicalWindowPlacement> {
        let runtime = self.entry_mut(window_id, default_linked);
        let previous = runtime.builder_placement_latch;
        runtime.builder_placement_latch = Some(placement);
        previous
    }

    pub(super) fn hwnd_raw(&self, window_id: u64) -> Option<u64> {
        self.runtime(window_id)
            .map(|runtime| runtime.hwnd())
            .filter(|hwnd| *hwnd != 0)
    }

    pub(super) fn host_placement(&self, window_id: u64) -> Option<HostPlacement> {
        let runtime = self.runtime(window_id)?;
        Some(match runtime.host_placement {
            HostPlacement::Placed { incarnation, .. }
                if runtime.hwnd() == 0 || incarnation != runtime.host_incarnation =>
            {
                HostPlacement::default()
            }
            placement => placement,
        })
    }

    /// The last command in this root output transaction owns the mode until
    /// native observation agrees or the backend has consumed the transaction.
    /// This metadata boundary deliberately performs no native liveness query.
    pub(super) fn note_mode_command(&mut self, window_id: u64, maximized: bool) -> bool {
        let Some(runtime) = self.runtimes.get_mut(&window_id) else {
            return false;
        };
        if runtime.state == DetachedWindowState::Closing {
            return false;
        }
        *runtime.host_placement.pending_mode_mut() = Some(maximized);
        runtime.last_geometry_notification = None;
        true
    }

    pub(super) fn pending_mode(&self, window_id: u64) -> Option<bool> {
        let runtime = self.runtime(window_id)?;
        if runtime.state == DetachedWindowState::Closing {
            return None;
        }
        self.host_placement(window_id)?.pending_mode()
    }

    pub(super) fn resolve_host_mode(&mut self, window_id: u64, zoomed: bool) -> bool {
        let Some(pending) = self.pending_mode(window_id) else {
            return zoomed;
        };
        if zoomed == pending {
            *self
                .runtimes
                .get_mut(&window_id)
                .unwrap()
                .host_placement
                .pending_mode_mut() = None;
        }
        pending
    }

    /// A native lifecycle delivery follows backend output processing without
    /// necessarily passing through another root input. Retire only its host.
    pub(super) fn retire_mode_command_after_output(&mut self, window_id: u64) {
        if let Some(runtime) = self.runtimes.get_mut(&window_id)
            && runtime.host_placement.pending_mode_mut().take().is_some()
        {
            runtime.last_geometry_notification = None;
        }
    }

    /// Called once by the root raw-input hook after previous output has reached
    /// the backend, before any full/logic-only or repeated/discard logic pass.
    pub(super) fn retire_mode_commands_before_root_pass(&mut self) {
        for runtime in self.runtimes.values_mut() {
            if runtime.host_placement.pending_mode_mut().take().is_some() {
                runtime.last_geometry_notification = None;
            }
        }
    }

    pub(super) fn geometry_notification_changed(
        &self,
        window_id: u64,
        notification: GeometryNotification,
    ) -> bool {
        self.runtime(window_id)
            .is_some_and(|runtime| runtime.last_geometry_notification != Some(notification))
    }

    pub(super) fn record_geometry_notification(
        &mut self,
        window_id: u64,
        notification: GeometryNotification,
    ) {
        if let Some(runtime) = self.runtimes.get_mut(&window_id) {
            runtime.last_geometry_notification = Some(notification);
        }
    }

    pub(super) fn invalidate_geometry_notification(&mut self, window_id: u64) {
        if let Some(runtime) = self.runtimes.get_mut(&window_id) {
            runtime.last_geometry_notification = None;
        }
    }

    /// Returns a request only when it can be dispatched immediately. Missing
    /// runtimes retain their existing caller-owned dispatch path.
    pub(super) fn request_show(
        &mut self,
        window_id: u64,
        request: ShowRequest,
    ) -> Option<ShowRequest> {
        #[cfg(test)]
        self.lifecycle_history_for_test
            .push(DetachedWindowTestEvent::ShowRequested {
                window_id,
                focus: request.focus,
            });
        let Some(placement) = self.host_placement(window_id) else {
            return Some(request);
        };
        match placement {
            HostPlacement::Placed { .. } => Some(request),
            HostPlacement::Unplaced {
                show_request,
                awaiting_unzoom,
                pending_mode,
            } => {
                // A later focus-only request must not erase an earlier maximize
                // intent while placement is waiting for the host to unzoom.
                let combined = ShowRequest {
                    maximized: request
                        .maximized
                        .or(show_request.and_then(|old| old.maximized)),
                    focus: request.focus || show_request.is_some_and(|old| old.focus),
                };
                self.runtimes.get_mut(&window_id).unwrap().host_placement =
                    HostPlacement::Unplaced {
                        show_request: Some(combined),
                        awaiting_unzoom,
                        pending_mode,
                    };
                None
            }
        }
    }

    pub(super) fn clear_show_request(&mut self, window_id: u64) {
        if let Some(runtime) = self.runtimes.get_mut(&window_id) {
            if let HostPlacement::Unplaced { show_request, .. } = &mut runtime.host_placement {
                *show_request = None;
            }
        }
    }

    /// A newly accepted foreground owner supersedes only the old focus intent,
    /// retaining visibility, maximization and host placement work.
    pub(super) fn relinquish_pending_show_focus(&mut self, window_id: u64) {
        if let Some(runtime) = self.runtimes.get_mut(&window_id)
            && let HostPlacement::Unplaced {
                show_request: Some(request),
                ..
            } = &mut runtime.host_placement
        {
            request.focus = false;
        }
    }

    /// Re-enter the same typed placement owner for an intentional geometry
    /// transition, preserving a root-side request already waiting on this host.
    pub(super) fn mark_host_unplaced(&mut self, window_id: u64, awaiting_unzoom: bool) {
        if let Some(runtime) = self.runtimes.get_mut(&window_id) {
            runtime.last_geometry_notification = None;
            let pending_mode = runtime.host_placement.pending_mode();
            let show_request = match runtime.host_placement {
                HostPlacement::Unplaced { show_request, .. } => show_request,
                HostPlacement::Placed { .. } => None,
            };
            runtime.host_placement = HostPlacement::Unplaced {
                show_request,
                awaiting_unzoom,
                pending_mode,
            };
        }
    }

    /// A stale apply completion cannot mark a replacement host placed or take
    /// its pending visibility request. Mismatch still permits visibility.
    pub(super) fn mark_host_placed(
        &mut self,
        claim: DetachedHostClaim,
        outcome: PlacementOutcome,
    ) -> Option<ShowRequest> {
        if !self.host_claim_is_alive(claim) {
            return None;
        }
        let runtime = self.runtimes.get_mut(&claim.lease.window_id)?;
        let pending_mode = runtime.host_placement.pending_mode();
        let show_request = match runtime.host_placement {
            HostPlacement::Unplaced { show_request, .. } => show_request,
            HostPlacement::Placed { .. } => None,
        };
        runtime.host_placement = HostPlacement::Placed {
            incarnation: claim.incarnation,
            outcome,
            pending_mode,
        };
        show_request
    }

    pub(super) fn hwnd_is_alive(&self, hwnd: u64) -> bool {
        #[cfg(test)]
        return self.live_hwnds_for_test.contains(&hwnd);
        #[cfg(not(test))]
        crate::video::native_window::is_window_alive(hwnd)
    }

    pub(super) fn hwnd_alive(&self, window_id: u64) -> Option<u64> {
        let hwnd = self.hwnd_raw(window_id)?;
        self.hwnd_is_alive(hwnd).then_some(hwnd)
    }

    pub(super) fn host_claim_alive(&self, window_id: u64) -> Option<DetachedHostClaim> {
        let runtime = self.runtime(window_id)?;
        if runtime.state == DetachedWindowState::Closing
            || runtime.hwnd() == 0
            || runtime.host_incarnation == 0
            || !self.hwnd_is_alive(runtime.hwnd())
        {
            return None;
        }
        Some(DetachedHostClaim {
            lease: DetachedSessionLease { window_id },
            incarnation: runtime.host_incarnation,
            hwnd: runtime.hwnd(),
        })
    }

    pub(super) fn host_claim_is_alive(&self, claim: DetachedHostClaim) -> bool {
        self.runtime(claim.lease.window_id).is_some_and(|runtime| {
            runtime.state != DetachedWindowState::Closing
                && runtime.hwnd() == claim.hwnd
                && runtime.host_incarnation == claim.incarnation
                && self.hwnd_is_alive(runtime.hwnd())
        })
    }

    pub(super) fn clear_hwnd(&mut self, window_id: u64) -> Option<u64> {
        let runtime = self.runtimes.get_mut(&window_id)?;
        let hwnd = runtime.native_host.cached_hwnd();
        runtime.native_host = DetachedNativeHost::Absent;
        runtime.host_placement = HostPlacement::default();
        runtime.last_geometry_notification = None;
        #[cfg(test)]
        if hwnd != 0 {
            self.lifecycle_history_for_test
                .push(DetachedWindowTestEvent::HostRetired {
                    window_id,
                    incarnation: runtime.host_incarnation,
                });
        }
        (hwnd != 0).then_some(hwnd)
    }

    pub(super) fn clear_hwnd_if_dead(&mut self, window_id: u64) -> Option<u64> {
        let runtime = self.runtime(window_id)?;
        let hwnd = runtime.native_host.cached_hwnd();
        if hwnd == 0 || (runtime.native_host.is_current() && self.hwnd_is_alive(hwnd)) {
            None
        } else {
            self.clear_hwnd(window_id)
        }
    }

    pub(super) fn has_native_allocation(
        &self,
        window_id: u64,
        owner: &eframe::native_window_input::NativeWindowAllocationWitness,
    ) -> bool {
        self.runtime(window_id).is_some_and(|runtime|
            matches!(&runtime.native_host, DetachedNativeHost::Backend(current) if current == owner && current.is_alive()))
    }

    pub(super) fn set_native_allocation(
        &mut self,
        window_id: u64,
        owner: eframe::native_window_input::NativeWindowAllocationWitness,
        default_linked: bool,
    ) -> Option<u64> {
        self.set_native_host(
            window_id,
            DetachedNativeHost::Backend(owner),
            default_linked,
        )
    }

    #[cfg(test)]
    pub(super) fn set_hwnd(
        &mut self,
        window_id: u64,
        hwnd: u64,
        default_linked: bool,
    ) -> Option<u64> {
        self.set_native_host(window_id, DetachedNativeHost::Fixture(hwnd), default_linked)
    }

    fn set_native_host(
        &mut self,
        window_id: u64,
        host: DetachedNativeHost,
        default_linked: bool,
    ) -> Option<u64> {
        if host.cached_hwnd() == 0 {
            return self.clear_hwnd(window_id);
        }
        let needs_new_incarnation = self
            .runtime(window_id)
            .is_none_or(|runtime| runtime.native_host != host || runtime.host_incarnation == 0);
        let new_incarnation = needs_new_incarnation.then(|| {
            self.next_host_incarnation = self.next_host_incarnation.wrapping_add(1).max(1);
            self.next_host_incarnation
        });
        let runtime = self.entry_mut(window_id, default_linked);
        let previous =
            (runtime.native_host.cached_hwnd() != 0).then_some(runtime.native_host.cached_hwnd());
        #[cfg(test)]
        let previous_incarnation = runtime.host_incarnation;
        runtime.native_host = host;
        if let Some(incarnation) = new_incarnation {
            runtime.last_geometry_notification = None;
            if runtime.host_incarnation != 0 {
                // A callback can issue a new command after clear_hwnd and
                // before its replacement host is adopted. Only that command
                // survives adoption; direct host replacement discards it.
                let pending_mode = if previous.is_none() {
                    runtime.host_placement.pending_mode()
                } else {
                    None
                };
                runtime.host_placement = HostPlacement::default();
                *runtime.host_placement.pending_mode_mut() = pending_mode;
            }
            runtime.host_incarnation = incarnation;
            #[cfg(test)]
            {
                if previous.is_some() {
                    self.lifecycle_history_for_test
                        .push(DetachedWindowTestEvent::HostRetired {
                            window_id,
                            incarnation: previous_incarnation,
                        });
                }
                self.lifecycle_history_for_test
                    .push(DetachedWindowTestEvent::HostRegistered {
                        window_id,
                        incarnation,
                    });
            }
        }
        previous
    }

    #[cfg(test)]
    pub(super) fn registered_hwnds(&self) -> HashSet<u64> {
        self.runtimes
            .values()
            .map(|runtime| runtime.hwnd())
            .filter(|hwnd| *hwnd != 0)
            .collect()
    }

    pub(super) fn transition_state(
        &mut self,
        window_id: u64,
        new_state: DetachedWindowState,
        default_linked: bool,
    ) -> RuntimeTransition {
        let runtime = self.entry_mut(window_id, default_linked);
        if matches!(
            new_state,
            DetachedWindowState::Closing
                | DetachedWindowState::Parked
                | DetachedWindowState::ParkedLive
        ) {
            runtime.initial_open_terminal = None;
        }
        let transition = RuntimeTransition {
            window_id: runtime.window_id,
            from: runtime.state,
            to: new_state,
            hwnd: runtime.hwnd(),
            linked: runtime.linked,
        };
        if new_state == DetachedWindowState::Closing {
            // Commands end with this runtime, while an undrained ActivateOnly still
            // participates in activation arbitration until its owner is removed.
            match runtime.activation_intent.take() {
                Some(DetachedActivationIntent::Discrete(request)) => {
                    request.log("discard", super::DetachedActivationDecision::CloseOwned);
                }
                Some(
                    DetachedActivationIntent::RightDrag(_)
                    | DetachedActivationIntent::PageOverview(_),
                ) => {}
                Some(DetachedActivationIntent::ActivateOnly) => {
                    runtime.activation_intent = Some(DetachedActivationIntent::ActivateOnly);
                }
                None => {}
            }
        }
        runtime.state = new_state;
        #[cfg(test)]
        self.lifecycle_history_for_test
            .push(DetachedWindowTestEvent::Transition(transition));
        transition
    }

    pub(super) fn state(&self, window_id: u64) -> Option<DetachedWindowState> {
        self.runtime(window_id).map(|runtime| runtime.state)
    }

    /// Returns whether `window_id` still names a reusable detached-window lease.
    ///
    /// A terminally retired lease has no runtime. `Closing` is terminal too, even
    /// before its runtime is removed, so neither case may be recycled for a new
    /// viewport incarnation.
    pub(super) fn reusable_session_lease(&self, window_id: u64) -> bool {
        self.runtime(window_id)
            .is_some_and(|runtime| runtime.state != DetachedWindowState::Closing)
    }

    pub(super) fn set_linked(
        &mut self,
        window_id: u64,
        linked: bool,
        default_linked: bool,
    ) -> bool {
        let runtime = self.entry_mut(window_id, default_linked);
        let previous = runtime.linked;
        runtime.linked = linked;
        previous
    }

    pub(super) fn queue_deferred_activation(
        &mut self,
        window_id: u64,
        default_linked: bool,
    ) -> (bool, DetachedWindowState) {
        let runtime = self.entry_mut(window_id, default_linked);
        let was_pending = runtime.activation_intent.is_some();
        if runtime.activation_intent.is_none() {
            runtime.activation_intent = Some(DetachedActivationIntent::ActivateOnly);
        }
        (was_pending, runtime.state)
    }

    pub(super) fn pending_activation_is_activate_only(&self, window_id: u64) -> bool {
        self.runtime(window_id).is_some_and(|runtime| {
            matches!(
                runtime.activation_intent,
                Some(
                    DetachedActivationIntent::ActivateOnly | DetachedActivationIntent::Discrete(_)
                )
            )
        })
    }

    /// A discrete request may use only an already-owned runtime. In particular,
    /// a stale native event must never recreate a retired detached context.
    pub(super) fn queue_discrete_activation(
        &mut self,
        request: super::detached_activation::DetachedActivationRequest,
    ) -> bool {
        let Some(runtime) = self.runtimes.get_mut(&request.window_id) else {
            return false;
        };
        if runtime.state == DetachedWindowState::Closing
            || !matches!(
                runtime.activation_intent,
                None | Some(DetachedActivationIntent::ActivateOnly)
            )
        {
            return false;
        }
        runtime.activation_intent = Some(DetachedActivationIntent::Discrete(request));
        true
    }

    /// Read-only arbitration probe used before a test-script activation joins the
    /// production intent queue. Closing and in-flight right-drag states count too:
    /// none of them may be overtaken by an automation request.
    pub(super) fn has_activation_intent(&self) -> bool {
        self.runtimes
            .values()
            .any(|runtime| runtime.activation_intent.is_some())
    }

    pub(super) fn queue_right_drag_command(
        &mut self,
        window_id: u64,
        command: IdentifiedRightDragCommand,
        default_linked: bool,
    ) -> (bool, DetachedWindowState) {
        let runtime = self.entry_mut(window_id, default_linked);
        let accepted = matches!(
            runtime.activation_intent,
            None | Some(
                DetachedActivationIntent::ActivateOnly | DetachedActivationIntent::Discrete(_)
            )
        );
        if accepted {
            if let Some(DetachedActivationIntent::Discrete(request)) =
                runtime.activation_intent.as_ref()
            {
                request.log("discard", super::DetachedActivationDecision::CommandOwned);
            }
            runtime.activation_intent = Some(DetachedActivationIntent::RightDrag(
                PendingRightDragCommand::Recognized { command },
            ));
        }
        (accepted, runtime.state)
    }

    #[cfg(test)]
    pub(super) fn deferred_activation_pending(&self, window_id: u64) -> bool {
        self.runtime(window_id)
            .is_some_and(|runtime| runtime.activation_intent.is_some())
    }

    #[cfg(test)]
    pub(super) fn activation_intent(&self, window_id: u64) -> Option<&DetachedActivationIntent> {
        self.runtime(window_id)
            .and_then(|runtime| runtime.activation_intent.as_ref())
    }

    pub(super) fn take_pending_deferred_activation(
        &mut self,
    ) -> Option<DetachedActivationDispatch> {
        let mut ids = self
            .runtimes
            .iter()
            .filter(|(_, runtime)| {
                runtime.state != DetachedWindowState::Closing
                    && matches!(
                        runtime.activation_intent,
                        Some(DetachedActivationIntent::ActivateOnly)
                            | Some(DetachedActivationIntent::Discrete(_))
                            | Some(DetachedActivationIntent::RightDrag(
                                PendingRightDragCommand::Recognized { .. }
                            ))
                            | Some(DetachedActivationIntent::PageOverview(
                                PendingPageOverviewCommand::Recognized { .. }
                            ))
                    )
            })
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        let id = ids.into_iter().next()?;
        let runtime = self.runtimes.get_mut(&id)?;
        static NEXT_COMMAND_ACTIVATION: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let mut command_activation = None;
        let (command, activation) = match runtime.activation_intent.take()? {
            DetachedActivationIntent::ActivateOnly => (None, None),
            DetachedActivationIntent::Discrete(request) => (None, Some(request)),
            DetachedActivationIntent::RightDrag(PendingRightDragCommand::Recognized {
                command,
            }) => {
                let activation =
                    NEXT_COMMAND_ACTIVATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                command_activation = Some(activation);
                runtime.activation_intent = Some(DetachedActivationIntent::RightDrag(
                    PendingRightDragCommand::Activating {
                        command: command.clone(),
                        command_activation: activation,
                    },
                ));
                (Some(DetachedWindowCommand::RightDrag(command)), None)
            }
            DetachedActivationIntent::PageOverview(PendingPageOverviewCommand::Recognized {
                command,
            }) => {
                let activation =
                    NEXT_COMMAND_ACTIVATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                command_activation = Some(activation);
                runtime.activation_intent = Some(DetachedActivationIntent::PageOverview(
                    PendingPageOverviewCommand::Activating {
                        command: command.clone(),
                        command_activation: activation,
                    },
                ));
                (Some(DetachedWindowCommand::PageOverview(command)), None)
            }
            other => {
                runtime.activation_intent = Some(other);
                return None;
            }
        };
        Some(DetachedActivationDispatch {
            window_id: id,
            command,
            command_activation,
            activation,
        })
    }

    /// One runtime owns either activation-only, a right-drag command, or a bounded
    /// overview batch. Repeated wheel/column input joins that batch without a second owner.
    pub(super) fn queue_page_overview_command(
        &mut self,
        window_id: u64,
        command: super::page_overview::PageOverviewCommand,
        activate: bool,
        default_linked: bool,
    ) -> bool {
        use super::detached_page_overview::IdentifiedPageOverviewCommand;
        let runtime = self.entry_mut(window_id, default_linked);
        if runtime.state == DetachedWindowState::Closing {
            return false;
        }
        if let Some(DetachedActivationIntent::Discrete(request)) =
            runtime.activation_intent.as_ref()
        {
            request.log("discard", super::DetachedActivationDecision::CommandOwned);
        }
        match runtime.activation_intent.as_mut() {
            Some(DetachedActivationIntent::PageOverview(pending)) => {
                match pending {
                    PendingPageOverviewCommand::Recognized { command: batch }
                    | PendingPageOverviewCommand::PendingExecution { command: batch } => {
                        batch.push(command)
                    }
                    // The synchronous activation dispatch already owns its exact payload.
                    PendingPageOverviewCommand::Activating { .. } => false,
                }
            }
            None
            | Some(
                DetachedActivationIntent::ActivateOnly | DetachedActivationIntent::Discrete(_),
            ) => {
                let batch = IdentifiedPageOverviewCommand::new(command);
                runtime.activation_intent =
                    Some(DetachedActivationIntent::PageOverview(if activate {
                        PendingPageOverviewCommand::Recognized { command: batch }
                    } else {
                        PendingPageOverviewCommand::PendingExecution { command: batch }
                    }));
                true
            }
            Some(DetachedActivationIntent::RightDrag(_)) => false,
        }
    }

    pub(super) fn pending_page_overview_execution_window_ids(&self) -> Vec<u64> {
        self.runtimes
            .iter()
            .filter_map(|(&id, runtime)| {
                matches!(
                    runtime.activation_intent,
                    Some(DetachedActivationIntent::PageOverview(
                        PendingPageOverviewCommand::PendingExecution { .. }
                    ))
                )
                .then_some(id)
            })
            .collect()
    }

    pub(super) fn take_pending_page_overview_execution(
        &mut self,
        window_id: u64,
    ) -> Option<super::detached_page_overview::IdentifiedPageOverviewCommand> {
        let runtime = self.runtimes.get_mut(&window_id)?;
        match runtime.activation_intent.take()? {
            DetachedActivationIntent::PageOverview(
                PendingPageOverviewCommand::PendingExecution { command },
            ) => Some(command),
            other => {
                runtime.activation_intent = Some(other);
                None
            }
        }
    }

    /// Only the continuation for this exact activation can advance its command.
    pub(super) fn complete_activating_detached_command(
        &mut self,
        window_id: u64,
        command_activation: u64,
    ) -> bool {
        let Some(runtime) = self.runtimes.get_mut(&window_id) else {
            return false;
        };
        let Some(intent) = runtime.activation_intent.take() else {
            return false;
        };
        let next = match intent {
            DetachedActivationIntent::RightDrag(PendingRightDragCommand::Activating {
                command,
                command_activation: expected,
            }) if expected == command_activation => {
                DetachedActivationIntent::RightDrag(PendingRightDragCommand::PendingExecution {
                    command,
                })
            }
            DetachedActivationIntent::PageOverview(PendingPageOverviewCommand::Activating {
                command,
                command_activation: expected,
            }) if expected == command_activation => DetachedActivationIntent::PageOverview(
                PendingPageOverviewCommand::PendingExecution { command },
            ),
            other => {
                runtime.activation_intent = Some(other);
                return false;
            }
        };
        runtime.activation_intent = Some(next);
        true
    }

    pub(super) fn activating_detached_command_matches(
        &self,
        window_id: u64,
        command_activation: u64,
    ) -> bool {
        self.runtimes.get(&window_id).is_some_and(|runtime| matches!(runtime.activation_intent.as_ref(),
            Some(DetachedActivationIntent::RightDrag(PendingRightDragCommand::Activating { command_activation: expected, .. })) |
            Some(DetachedActivationIntent::PageOverview(PendingPageOverviewCommand::Activating { command_activation: expected, .. })) if *expected == command_activation))
    }

    pub(super) fn activating_detached_commands(&self) -> Vec<(u64, u64)> {
        self.runtimes
            .iter()
            .filter_map(
                |(&window_id, runtime)| match runtime.activation_intent.as_ref() {
                    Some(DetachedActivationIntent::RightDrag(
                        PendingRightDragCommand::Activating {
                            command_activation, ..
                        },
                    ))
                    | Some(DetachedActivationIntent::PageOverview(
                        PendingPageOverviewCommand::Activating {
                            command_activation, ..
                        },
                    )) => Some((window_id, *command_activation)),
                    _ => None,
                },
            )
            .collect()
    }

    /// Cancellation must not discard a replacement or already executable operation.
    pub(super) fn discard_activating_detached_command(
        &mut self,
        window_id: u64,
        command_activation: u64,
    ) -> bool {
        let Some(runtime) = self.runtimes.get_mut(&window_id) else {
            return false;
        };
        if matches!(runtime.activation_intent.as_ref(),
            Some(DetachedActivationIntent::RightDrag(PendingRightDragCommand::Activating { command_activation: expected, .. })) |
            Some(DetachedActivationIntent::PageOverview(PendingPageOverviewCommand::Activating { command_activation: expected, .. })) if *expected == command_activation)
        {
            runtime.activation_intent = None;
            true
        } else {
            false
        }
    }

    /// Activation failure/modal/terminal retirement drops the single command owner.
    #[cfg(test)]
    pub(super) fn discard_detached_command(&mut self, window_id: u64) -> bool {
        self.runtimes
            .get_mut(&window_id)
            .is_some_and(|runtime| runtime.activation_intent.take().is_some())
    }

    pub(super) fn discard_page_overview_command(&mut self, window_id: u64) -> bool {
        let Some(runtime) = self.runtimes.get_mut(&window_id) else {
            return false;
        };
        if matches!(
            runtime.activation_intent,
            Some(DetachedActivationIntent::PageOverview(_))
        ) {
            runtime.activation_intent = None;
            true
        } else {
            false
        }
    }

    pub(super) fn take_pending_right_drag_execution(
        &mut self,
        window_id: u64,
    ) -> Option<IdentifiedRightDragCommand> {
        let runtime = self.runtimes.get_mut(&window_id)?;
        let pending = runtime.activation_intent.take()?;
        match pending {
            DetachedActivationIntent::RightDrag(PendingRightDragCommand::PendingExecution {
                command,
            }) => Some(command),
            other => {
                runtime.activation_intent = Some(other);
                None
            }
        }
    }

    pub(super) fn pending_right_drag_execution_window_ids(&self) -> Vec<u64> {
        self.runtimes
            .iter()
            .filter_map(|(&id, runtime)| {
                matches!(
                    runtime.activation_intent,
                    Some(DetachedActivationIntent::RightDrag(
                        PendingRightDragCommand::PendingExecution { .. }
                    ))
                )
                .then_some(id)
            })
            .collect()
    }

    pub(super) fn discard_right_drag_command(
        &mut self,
        window_id: u64,
    ) -> Option<PendingRightDragCommand> {
        let runtime = self.runtimes.get_mut(&window_id)?;
        let pending = runtime.activation_intent.take()?;
        match pending {
            DetachedActivationIntent::RightDrag(command) => Some(command),
            other => {
                runtime.activation_intent = Some(other);
                None
            }
        }
    }

    pub(super) fn remove(&mut self, window_id: u64) -> Option<DetachedWindowRuntime> {
        let mut runtime = self.runtimes.remove(&window_id)?;
        #[cfg(test)]
        if runtime.native_host.cached_hwnd() != 0 {
            self.lifecycle_history_for_test
                .push(DetachedWindowTestEvent::HostRetired {
                    window_id,
                    incarnation: runtime.host_incarnation,
                });
        }
        if let Some(binding) = runtime.viewport_binding.as_ref() {
            crate::key_input::retire_native_detached_input_target(binding.registration());
        }
        if matches!(
            runtime.activation_intent,
            Some(DetachedActivationIntent::Discrete(_))
        ) && let Some(DetachedActivationIntent::Discrete(request)) =
            runtime.activation_intent.take()
        {
            request.log(
                "discard",
                super::DetachedActivationDecision::RetiredRegistration,
            );
        }
        Some(runtime)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.runtimes.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.runtimes.len()
    }

    pub(super) fn ids(&self) -> Vec<u64> {
        self.runtimes.keys().copied().collect()
    }

    #[cfg(test)]
    pub(super) fn state_count(&self, state: DetachedWindowState) -> usize {
        self.runtimes
            .values()
            .filter(|runtime| runtime.state == state)
            .count()
    }

    pub(super) fn note_input_surface(&mut self, surface: ActionSurface) {
        self.last_input_surface = surface;
    }

    /// 直近に**実際に配った**面。描画側はこれを見る。
    ///
    /// `resolve_input_surface` を描画時に呼び直すと、その時点で mount されている
    /// projection によって答えが変わる。前面が別ウィンドウでも、メインウィンドウの
    /// 描画パスは root projection (fullscreen_idx=None) で判定するので「自分が面だ」と
    /// 答え、**両方の窓に overlay が出る** (2026-08-29 実機報告)。配った側が記録した
    /// 1 つの答えを共有する。
    pub(super) fn dispatched_input_surface(&self) -> ActionSurface {
        self.last_input_surface
    }

    pub(super) fn resolve_input_surface(
        &self,
        detached_viewer_active: bool,
        main_hwnd: Option<u64>,
        foreground_app_hwnd: Option<u64>,
        viewer_available: bool,
    ) -> ActionSurface {
        if !detached_viewer_active || !viewer_available {
            return if viewer_available {
                ActionSurface::Viewer
            } else {
                ActionSurface::MainWindow
            };
        }

        match foreground_app_hwnd {
            Some(foreground) if main_hwnd == Some(foreground) => ActionSurface::MainWindow,
            Some(_) => ActionSurface::Viewer,
            None => self.last_input_surface,
        }
    }

    #[cfg(test)]
    pub(super) fn set_live_hwnds_for_test<I>(&mut self, hwnds: I)
    where
        I: IntoIterator<Item = u64>,
    {
        self.live_hwnds_for_test = hwnds.into_iter().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retained_input_target(
        context: &egui::Context,
        window_id: u64,
    ) -> (
        crate::key_input::NativeDetachedInputTarget,
        std::sync::Weak<()>,
    ) {
        let viewport = super::super::App::detached_image_window_viewport_id(window_id);
        context.set_embed_viewports(false);
        context.show_viewport_deferred(viewport, Default::default(), |_, _| {});
        let retained = std::sync::Arc::new(());
        let weak = std::sync::Arc::downgrade(&retained);
        let captured_context = context.clone();
        (
            crate::key_input::NativeDetachedInputTarget {
                registration: context.viewport_registration(viewport).unwrap(),
                kind: crate::key_input::NativeDetachedInputTargetKind::Parked,
                availability: crate::key_input::NativeTargetAvailability::Enabled,
                sink: std::sync::Arc::new(move |_| {
                    let _ = (&retained, &captured_context);
                }),
            },
            weak,
        )
    }

    #[test]
    fn terminal_transfer_and_manager_drop_retire_only_their_exact_input_registration() {
        let _input = crate::key_input::lock_test_input();
        let first_ctx = egui::Context::default();
        let sibling_ctx = egui::Context::default();
        let (first_target, first_retained) = retained_input_target(&first_ctx, 81);
        let (sibling_target, sibling_retained) = retained_input_target(&sibling_ctx, 82);
        let mut first = DetachedWindowManager::new();
        let mut sibling = DetachedWindowManager::new();
        first.transition_state(81, DetachedWindowState::Parked, false);
        sibling.transition_state(82, DetachedWindowState::Parked, false);
        first.capture_viewport_registration(81, &first_ctx);
        sibling.capture_viewport_registration(82, &sibling_ctx);
        crate::key_input::set_native_detached_input_targets(vec![first_target, sibling_target]);
        first.transfer_viewport_retirement(81);
        assert!(first_retained.upgrade().is_none());
        assert!(sibling_retained.upgrade().is_some());
        first.remove(81);
        drop(first);
        assert!(sibling_retained.upgrade().is_some());
        drop(sibling);
        assert!(sibling_retained.upgrade().is_none());
    }

    #[test]
    fn runtime_remove_retires_input_even_without_prior_retirement_transfer() {
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        let (target, retained) = retained_input_target(&ctx, 83);
        let mut manager = DetachedWindowManager::new();
        manager.transition_state(83, DetachedWindowState::Parked, false);
        manager.capture_viewport_registration(83, &ctx);
        crate::key_input::set_native_detached_input_targets(vec![target]);
        let runtime = manager.remove(83).unwrap();
        assert!(retained.upgrade().is_none());
        assert!(
            runtime.viewport_binding.is_some(),
            "existing retirement authority is still available to teardown"
        );
    }

    #[test]
    fn capture_replacement_retires_old_registration_but_same_registration_keeps_input() {
        let _input = crate::key_input::lock_test_input();
        let old_ctx = egui::Context::default();
        let next_ctx = egui::Context::default();
        let (old_target, old_retained) = retained_input_target(&old_ctx, 84);
        let (next_target, next_retained) = retained_input_target(&next_ctx, 84);
        assert_ne!(old_target.registration, next_target.registration);
        let mut manager = DetachedWindowManager::new();
        manager.transition_state(84, DetachedWindowState::Parked, false);
        manager.capture_viewport_registration(84, &old_ctx);
        crate::key_input::set_native_detached_input_targets(vec![old_target, next_target]);
        manager.capture_viewport_registration(84, &old_ctx);
        assert!(old_retained.upgrade().is_some());
        manager.capture_viewport_registration(84, &next_ctx);
        assert!(old_retained.upgrade().is_none());
        assert!(next_retained.upgrade().is_some());
        drop(manager);
        assert!(next_retained.upgrade().is_none());
    }

    fn short_click_command() -> RightDragCommand {
        RightDragCommand::ViewerShortRightClick {
            context: crate::ring_shortcut::RightDragContext::ImageFullscreen,
            pos: egui::pos2(12.0, 34.0),
        }
    }

    fn identified(command: RightDragCommand) -> IdentifiedRightDragCommand {
        IdentifiedRightDragCommand {
            command,
            viewer_identity: DetachedRightDragViewerIdentity::ItemsGeneration(17),
        }
    }

    #[test]
    fn activate_only_intent_keeps_plain_deferred_activation_behavior() {
        let mut manager = DetachedWindowManager::new();
        assert_eq!(manager.queue_deferred_activation(7, false).0, false);
        assert!(manager.has_activation_intent());
        assert!(matches!(
            manager.activation_intent(7),
            Some(DetachedActivationIntent::ActivateOnly)
        ));

        let dispatch = manager
            .take_pending_deferred_activation()
            .expect("plain activation dispatch");
        assert_eq!(dispatch.window_id, 7);
        assert!(dispatch.command.is_none());
        assert!(manager.activation_intent(7).is_none());
        assert!(!manager.has_activation_intent());
    }

    #[test]
    fn discrete_activation_keeps_ownership_metadata_without_recreating_retired_runtime() {
        use crate::app::detached_activation::{
            DetachedActivationRequest, DetachedActivationSource,
        };
        let request = DetachedActivationRequest {
            window_id: 77,
            registration: None,
            context_id: None,
            source: DetachedActivationSource::ClientClick,
            expected_state: super::super::DetachedActivationTargetState::Parked,
            allocation: None,
        };
        let mut manager = DetachedWindowManager::new();
        assert!(!manager.queue_discrete_activation(request.clone()));
        assert!(manager.runtime(77).is_none());
        manager.transition_state(77, DetachedWindowState::Parked, false);
        assert!(manager.queue_discrete_activation(request.clone()));
        assert!(!manager.queue_discrete_activation(request.clone()));
        let dispatch = manager.take_pending_deferred_activation().unwrap();
        assert_eq!(dispatch.activation, Some(request.clone()));
        assert!(dispatch.command.is_none());

        assert!(manager.queue_discrete_activation(request));
        assert!(
            manager
                .queue_right_drag_command(77, identified(short_click_command()), false)
                .0
        );
        let dispatch = manager.take_pending_deferred_activation().unwrap();
        assert!(
            dispatch.activation.is_none(),
            "recognized commands keep priority over a plain activation"
        );
        assert!(matches!(
            dispatch.command,
            Some(DetachedWindowCommand::RightDrag(_))
        ));
    }

    #[test]
    fn activation_arbitration_observes_an_intent_owned_by_a_closing_runtime() {
        let mut manager = DetachedWindowManager::new();
        manager.queue_deferred_activation(8, false);
        manager.transition_state(8, DetachedWindowState::Closing, false);

        assert!(manager.has_activation_intent());
        assert!(manager.take_pending_deferred_activation().is_none());
        assert!(
            manager.has_activation_intent(),
            "a closing runtime still owns its undrained intent"
        );
    }

    #[test]
    fn right_drag_intent_enforces_recognized_activating_pending_execution_order() {
        let mut manager = DetachedWindowManager::new();
        let command = identified(short_click_command());
        assert!(
            manager
                .queue_right_drag_command(9, command.clone(), false)
                .0
        );
        assert!(manager.has_activation_intent());
        assert!(matches!(
            manager.activation_intent(9),
            Some(DetachedActivationIntent::RightDrag(
                PendingRightDragCommand::Recognized { .. }
            ))
        ));
        assert!(!manager.complete_activating_detached_command(9, u64::MAX));
        assert!(matches!(
            manager.activation_intent(9),
            Some(DetachedActivationIntent::RightDrag(
                PendingRightDragCommand::Recognized { .. }
            ))
        ));

        let dispatch = manager
            .take_pending_deferred_activation()
            .expect("recognized dispatch");
        assert_eq!(
            dispatch.command,
            Some(DetachedWindowCommand::RightDrag(command.clone()))
        );
        assert!(matches!(
            manager.activation_intent(9),
            Some(DetachedActivationIntent::RightDrag(
                PendingRightDragCommand::Activating { .. }
            ))
        ));
        let activation = dispatch.command_activation.unwrap();
        assert!(!manager.complete_activating_detached_command(9, activation.wrapping_add(1)));
        assert!(!manager.complete_activating_detached_command(10, activation));
        assert!(manager.complete_activating_detached_command(9, activation));
        assert!(!manager.complete_activating_detached_command(9, activation));
        assert!(manager.has_activation_intent());
        assert!(matches!(
            manager.activation_intent(9),
            Some(DetachedActivationIntent::RightDrag(
                PendingRightDragCommand::PendingExecution { .. }
            ))
        ));
        assert_eq!(manager.take_pending_right_drag_execution(9), Some(command));
        assert!(manager.activation_intent(9).is_none());
        assert!(!manager.has_activation_intent());
    }

    fn overview_scroll(delta: isize) -> super::super::page_overview::PageOverviewCommand {
        super::super::page_overview::PageOverviewCommand::ScrollRows {
            stamp: crate::page_overview::PageOverviewStamp {
                context_serial: 17,
                items_generation: 18,
                reader_order_revision: 19,
                incarnation: 20,
            },
            delta,
        }
    }

    #[test]
    fn overview_pointer_joins_native_activation_and_executes_exactly_once() {
        let mut manager = DetachedWindowManager::new();
        manager.transition_state(30, DetachedWindowState::Parked, false);
        manager.queue_deferred_activation(30, false);
        assert!(manager.pending_activation_is_activate_only(30));
        assert!(manager.queue_page_overview_command(30, overview_scroll(2), true, false));
        assert!(!manager.pending_activation_is_activate_only(30));
        assert!(manager.queue_page_overview_command(30, overview_scroll(3), true, false));
        let dispatch = manager
            .take_pending_deferred_activation()
            .expect("overview activation");
        let command = dispatch
            .command
            .expect("typed command survives native ActivateOnly");
        assert!(
            matches!(&command, DetachedWindowCommand::PageOverview(batch)
            if batch.commands() == &[overview_scroll(5)])
        );
        assert!(manager.take_pending_deferred_activation().is_none());
        assert!(manager.take_pending_page_overview_execution(30).is_none());
        assert!(
            manager.complete_activating_detached_command(30, dispatch.command_activation.unwrap())
        );
        assert_eq!(
            manager.pending_page_overview_execution_window_ids(),
            vec![30]
        );
        assert_eq!(
            manager
                .take_pending_page_overview_execution(30)
                .unwrap()
                .commands(),
            &[overview_scroll(5)]
        );
        assert!(manager.take_pending_page_overview_execution(30).is_none());
        assert!(!manager.has_activation_intent());
    }

    #[test]
    fn overview_already_active_input_never_dispatches_a_second_activation() {
        let mut manager = DetachedWindowManager::new();
        manager.transition_state(31, DetachedWindowState::Active, false);
        assert!(manager.queue_page_overview_command(31, overview_scroll(1), false, false));
        assert!(manager.take_pending_deferred_activation().is_none());
        assert!(manager.queue_page_overview_command(31, overview_scroll(2), false, false));
        assert_eq!(
            manager
                .take_pending_page_overview_execution(31)
                .unwrap()
                .commands(),
            &[overview_scroll(3)]
        );
        assert!(manager.take_pending_deferred_activation().is_none());
    }

    #[test]
    fn closing_discards_commands_in_each_phase_without_changing_activate_only_arbitration() {
        for overview in [false, true] {
            for phase in 0..3 {
                let mut manager = DetachedWindowManager::new();
                if overview {
                    assert!(manager.queue_page_overview_command(
                        36,
                        overview_scroll(1),
                        true,
                        false
                    ));
                } else {
                    assert!(
                        manager
                            .queue_right_drag_command(36, identified(short_click_command()), false)
                            .0
                    );
                }
                if phase > 0 {
                    let dispatch = manager.take_pending_deferred_activation().unwrap();
                    if phase == 2 {
                        assert!(manager.complete_activating_detached_command(
                            36,
                            dispatch.command_activation.unwrap()
                        ));
                    }
                }
                manager.transition_state(36, DetachedWindowState::Closing, false);
                assert!(manager.activation_intent(36).is_none());
                assert!(manager.take_pending_deferred_activation().is_none());
                assert!(manager.take_pending_page_overview_execution(36).is_none());
                assert!(manager.take_pending_right_drag_execution(36).is_none());
            }
        }
    }

    #[test]
    fn overview_and_right_drag_share_one_exclusive_runtime_owner() {
        let mut manager = DetachedWindowManager::new();
        manager.queue_right_drag_command(32, identified(short_click_command()), false);
        assert!(!manager.queue_page_overview_command(32, overview_scroll(1), true, false));
        assert!(!manager.discard_page_overview_command(32));
        assert!(matches!(
            manager.activation_intent(32),
            Some(DetachedActivationIntent::RightDrag(_))
        ));
        manager.discard_detached_command(32);
        assert!(manager.queue_page_overview_command(32, overview_scroll(1), true, false));
        assert!(
            !manager
                .queue_right_drag_command(32, identified(short_click_command()), false)
                .0
        );
        assert!(matches!(
            manager.activation_intent(32),
            Some(DetachedActivationIntent::PageOverview(_))
        ));
    }

    #[test]
    fn overview_stale_pending_execution_is_discarded_without_activation_or_replay() {
        let mut manager = DetachedWindowManager::new();
        assert!(manager.queue_page_overview_command(33, overview_scroll(1), false, false));
        assert!(manager.discard_page_overview_command(33));
        assert!(!manager.discard_page_overview_command(33));
        assert!(manager.take_pending_page_overview_execution(33).is_none());
        assert!(manager.take_pending_deferred_activation().is_none());
        manager.transition_state(33, DetachedWindowState::Closing, false);
        assert!(!manager.queue_page_overview_command(33, overview_scroll(1), true, false));
    }

    #[test]
    fn overview_wrong_activation_payload_does_not_advance_the_intent() {
        let mut manager = DetachedWindowManager::new();
        assert!(manager.queue_page_overview_command(34, overview_scroll(1), true, false));
        let dispatch = manager.take_pending_deferred_activation().unwrap();
        // Completion carries only the request identity: the payload cannot be
        // substituted by a caller. A different payload has a different owner/token.
        assert!(manager.queue_page_overview_command(35, overview_scroll(2), true, false));
        let wrong = manager.take_pending_deferred_activation().unwrap();
        assert_ne!(dispatch.command, wrong.command);
        let expected = dispatch.command_activation.unwrap();
        let wrong_token = wrong.command_activation.unwrap();
        assert_ne!(expected, wrong_token);
        assert!(!manager.complete_activating_detached_command(34, wrong_token));
        assert!(!manager.complete_activating_detached_command(35, expected));
        assert!(manager.take_pending_page_overview_execution(34).is_none());
        assert!(manager.take_pending_page_overview_execution(35).is_none());
        assert!(!manager.queue_page_overview_command(34, overview_scroll(2), true, false));
        assert!(manager.complete_activating_detached_command(34, expected));
        assert!(!manager.complete_activating_detached_command(34, expected));
        assert_eq!(
            manager
                .take_pending_page_overview_execution(34)
                .unwrap()
                .commands(),
            &[overview_scroll(1)]
        );
        // Reusing the same window for another payload does not revive the old request.
        assert!(manager.queue_page_overview_command(34, overview_scroll(3), true, false));
        let replacement = manager.take_pending_deferred_activation().unwrap();
        assert_eq!(replacement.window_id, 34);
        let replacement_token = replacement.command_activation.unwrap();
        assert_ne!(replacement_token, expected);
        assert!(!manager.complete_activating_detached_command(34, expected));
        assert!(manager.take_pending_page_overview_execution(34).is_none());
        assert!(manager.complete_activating_detached_command(34, replacement_token));
        assert_eq!(
            manager
                .take_pending_page_overview_execution(34)
                .unwrap()
                .commands(),
            &[overview_scroll(3)]
        );
    }

    #[test]
    fn detached_input_surface_prefers_foreground_then_last_touched() {
        let mut manager = DetachedWindowManager::new();
        assert_eq!(
            manager.resolve_input_surface(true, Some(10), Some(10), true),
            ActionSurface::MainWindow
        );
        assert_eq!(
            manager.resolve_input_surface(true, Some(10), Some(20), true),
            ActionSurface::Viewer
        );

        manager.note_input_surface(ActionSurface::Viewer);
        assert_eq!(
            manager.resolve_input_surface(true, Some(10), None, true),
            ActionSurface::Viewer
        );
    }

    #[test]
    fn single_surface_ignores_stale_last_touched_value() {
        let mut manager = DetachedWindowManager::new();
        manager.note_input_surface(ActionSurface::Viewer);
        assert_eq!(
            manager.resolve_input_surface(false, Some(10), Some(10), false),
            ActionSurface::MainWindow
        );
        assert_eq!(
            manager.resolve_input_surface(false, Some(10), Some(10), true),
            ActionSurface::Viewer
        );
    }

    #[test]
    fn reusable_session_lease_requires_a_live_non_closing_runtime() {
        const WINDOW_ID: u64 = 7;

        let mut manager = DetachedWindowManager::new();
        assert!(!manager.reusable_session_lease(WINDOW_ID));

        manager.transition_state(WINDOW_ID, DetachedWindowState::Opening, false);
        assert!(manager.reusable_session_lease(WINDOW_ID));

        manager.transition_state(WINDOW_ID, DetachedWindowState::Parked, false);
        assert!(manager.reusable_session_lease(WINDOW_ID));

        manager.transition_state(WINDOW_ID, DetachedWindowState::Closing, false);
        assert!(!manager.reusable_session_lease(WINDOW_ID));

        manager.remove(WINDOW_ID);
        assert!(!manager.reusable_session_lease(WINDOW_ID));
    }

    #[test]
    fn mode_commands_require_existing_non_closing_runtime() {
        let mut manager = DetachedWindowManager::new();
        assert!(!manager.note_mode_command(7, true));
        assert!(manager.runtime(7).is_none());
        assert_eq!(manager.pending_mode(7), None);
        assert!(manager.resolve_host_mode(7, true));

        manager.transition_state(7, DetachedWindowState::Opening, false);
        assert!(manager.note_mode_command(7, true));
        assert_eq!(manager.pending_mode(7), Some(true));
        manager.set_hwnd(7, 0x7000, false);
        // No fake native liveness is registered: metadata tracking must not
        // perform an IsWindow query on every root pass or command observation.
        assert!(manager.note_mode_command(7, true));
        assert!(manager.resolve_host_mode(7, false));
        manager.transition_state(7, DetachedWindowState::Closing, false);
        assert!(!manager.note_mode_command(7, false));
        assert_eq!(manager.pending_mode(7), None);
        assert!(!manager.resolve_host_mode(7, false));
    }

    #[test]
    fn pending_mode_survives_show_placement_and_unplacement() {
        let mut manager = DetachedWindowManager::new();
        manager.set_live_hwnds_for_test([0x7000]);
        manager.set_hwnd(7, 0x7000, false);
        let pending = true;
        assert!(manager.note_mode_command(7, pending));
        let request = ShowRequest {
            maximized: Some(true),
            focus: true,
        };
        assert_eq!(manager.request_show(7, request), None);
        assert_eq!(manager.pending_mode(7), Some(pending));
        let claim = manager.host_claim_alive(7).unwrap();
        assert_eq!(
            manager.mark_host_placed(claim, PlacementOutcome::Exact),
            Some(request)
        );
        assert_eq!(manager.pending_mode(7), Some(pending));
        assert_eq!(manager.request_show(7, request), Some(request));
        manager.mark_host_unplaced(7, true);
        assert_eq!(manager.request_show(7, request), None);
        manager.clear_show_request(7);
        manager.set_hwnd(7, 0x7000, false);
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Unplaced {
                show_request: None,
                awaiting_unzoom: true,
                pending_mode: Some(pending),
            })
        );
        manager.mark_host_placed(claim, PlacementOutcome::Mismatch);
        assert_eq!(manager.pending_mode(7), Some(pending));
    }

    #[test]
    fn host_replacement_clear_and_runtime_removal_discard_pending_mode() {
        let mut manager = DetachedWindowManager::new();
        manager.set_hwnd(7, 0x7000, false);
        assert!(manager.note_mode_command(7, true));
        manager.set_hwnd(7, 0x8000, false);
        assert_eq!(manager.pending_mode(7), None);
        assert_eq!(manager.host_placement(7), Some(HostPlacement::default()));

        assert!(manager.note_mode_command(7, false));
        manager.clear_hwnd(7);
        assert_eq!(manager.pending_mode(7), None);
        manager.set_hwnd(7, 0x8000, false);
        assert_eq!(manager.pending_mode(7), None);
        assert!(manager.note_mode_command(7, true));
        manager.remove(7);
        manager.set_hwnd(7, 0x8000, false);
        assert_eq!(manager.pending_mode(7), None);
    }

    #[test]
    fn mode_command_before_initial_host_adoption_survives_registration() {
        let mut manager = DetachedWindowManager::new();
        manager.transition_state(7, DetachedWindowState::Opening, false);
        let request = ShowRequest {
            maximized: Some(true),
            focus: true,
        };
        manager.request_show(7, request);
        assert!(manager.note_mode_command(7, true));
        assert_eq!(manager.pending_mode(7), Some(true));
        assert!(manager.resolve_host_mode(7, false));

        manager.set_hwnd(7, 0x7000, false);
        assert_eq!(manager.pending_mode(7), Some(true));
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Unplaced {
                show_request: Some(request),
                awaiting_unzoom: false,
                pending_mode: Some(true),
            })
        );
        assert!(manager.resolve_host_mode(7, false));
    }

    #[test]
    fn new_mode_command_after_clear_survives_recreated_host_adoption() {
        let mut manager = DetachedWindowManager::new();
        manager.set_hwnd(7, 0x7000, false);
        let first_incarnation = manager.runtime(7).unwrap().host_incarnation;
        assert!(manager.note_mode_command(7, false));
        manager.clear_hwnd(7);
        assert_eq!(manager.pending_mode(7), None);
        assert!(manager.note_mode_command(7, true));
        assert_eq!(manager.pending_mode(7), Some(true));
        manager.request_show(
            7,
            ShowRequest {
                maximized: Some(true),
                focus: true,
            },
        );
        manager.mark_host_unplaced(7, true);

        manager.set_hwnd(7, 0x8000, false);
        assert_ne!(
            manager.runtime(7).unwrap().host_incarnation,
            first_incarnation
        );
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Unplaced {
                show_request: None,
                awaiting_unzoom: false,
                pending_mode: Some(true),
            }),
            "recreated adoption preserves only the new command, retaining existing placement reset semantics"
        );
        assert!(manager.resolve_host_mode(7, false));
        manager.clear_hwnd(7);
        assert_eq!(manager.pending_mode(7), None);
    }

    #[test]
    fn latest_mode_command_wins_until_matching_native_fact() {
        let mut manager = DetachedWindowManager::new();
        manager.set_hwnd(7, 0x7000, false);
        manager.set_hwnd(8, 0x8000, false);
        manager.note_mode_command(8, true);
        let sibling = manager.host_placement(8);
        assert!(manager.note_mode_command(7, true));
        assert!(manager.resolve_host_mode(7, false));
        assert!(manager.note_mode_command(7, false));
        assert!(!manager.resolve_host_mode(7, true));
        assert_eq!(manager.pending_mode(7), Some(false));
        assert!(!manager.resolve_host_mode(7, false));
        assert_eq!(manager.pending_mode(7), None);
        assert!(manager.resolve_host_mode(7, true));
        assert_eq!(manager.host_placement(8), sibling);

        manager.note_mode_command(7, true);
        assert!(manager.resolve_host_mode(7, true));
        assert_eq!(manager.pending_mode(7), None);
    }

    #[test]
    fn mode_commands_retire_at_root_output_boundary_and_invalidate_geometry() {
        let mut manager = DetachedWindowManager::new();
        let notification = GeometryNotification::from_viewport(&egui::ViewportInfo {
            outer_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 720.0),
            )),
            ..Default::default()
        })
        .unwrap();
        for id in [7, 8, 9, 10] {
            manager.set_hwnd(id, id * 0x1000, false);
            manager.record_geometry_notification(id, notification);
        }
        manager.note_mode_command(7, true);
        assert!(manager.geometry_notification_changed(7, notification));
        assert!(!manager.geometry_notification_changed(8, notification));
        manager.note_mode_command(8, false);
        manager.note_mode_command(10, true);
        manager.record_geometry_notification(7, notification);
        manager.record_geometry_notification(8, notification);
        manager.record_geometry_notification(10, notification);

        // Logic and discard passes inside one output transaction retain the
        // command until the next root raw-input hook calls the boundary.
        assert!(manager.resolve_host_mode(7, false));
        assert!(manager.resolve_host_mode(7, false));
        assert_eq!(manager.pending_mode(7), Some(true));
        assert!(!manager.geometry_notification_changed(7, notification));
        assert!(manager.pending_mode(8).is_some());
        assert!(!manager.geometry_notification_changed(8, notification));
        assert!(!manager.geometry_notification_changed(9, notification));
        assert!(!manager.resolve_host_mode(8, false));
        assert_eq!(manager.pending_mode(8), None);

        // The next root output boundary retires even an unmatched command.
        manager.retire_mode_commands_before_root_pass();
        assert_eq!(manager.pending_mode(7), None);
        assert_eq!(manager.pending_mode(10), None);
        assert!(manager.geometry_notification_changed(7, notification));
        assert!(manager.geometry_notification_changed(10, notification));
        assert!(!manager.resolve_host_mode(7, false));
        assert!(!manager.geometry_notification_changed(8, notification));
        assert!(!manager.geometry_notification_changed(9, notification));

        manager.record_geometry_notification(7, notification);
        manager.retire_mode_commands_before_root_pass();
        assert!(!manager.geometry_notification_changed(7, notification));
    }

    #[test]
    fn native_lifecycle_boundary_retires_only_its_host_and_invalidates_observation() {
        let mut manager = DetachedWindowManager::new();
        let notification = GeometryNotification::from_viewport(&egui::ViewportInfo {
            outer_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 720.0),
            )),
            ..Default::default()
        })
        .unwrap();
        for id in [7, 8, 9] {
            manager.set_hwnd(id, id * 0x1000, false);
            manager.note_mode_command(id, id != 8);
            manager.record_geometry_notification(id, notification);
        }
        let sibling = manager.host_placement(8);
        manager.retire_mode_command_after_output(7);
        assert_eq!(manager.pending_mode(7), None);
        assert!(!manager.resolve_host_mode(7, false));
        assert!(manager.geometry_notification_changed(7, notification));
        assert_eq!(manager.host_placement(8), sibling);
        assert!(!manager.geometry_notification_changed(8, notification));
        assert_eq!(manager.pending_mode(9), Some(true));
        manager.record_geometry_notification(7, notification);
        manager.retire_mode_command_after_output(7);
        assert!(!manager.geometry_notification_changed(7, notification));
        manager.retire_mode_command_after_output(10);
        assert!(manager.runtime(10).is_none());
    }

    #[test]
    fn unplaced_host_retains_and_merges_show_until_physical_placement() {
        let mut manager = DetachedWindowManager::new();
        manager.transition_state(7, DetachedWindowState::Opening, false);
        let maximize = ShowRequest {
            maximized: Some(true),
            focus: false,
        };
        let focus = ShowRequest {
            maximized: None,
            focus: true,
        };
        assert_eq!(manager.request_show(7, maximize), None);
        assert_eq!(manager.request_show(7, focus), None);
        let combined = ShowRequest {
            maximized: Some(true),
            focus: true,
        };
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Unplaced {
                show_request: Some(combined),
                awaiting_unzoom: false,
                pending_mode: None,
            })
        );

        manager.set_live_hwnds_for_test([0x7000]);
        manager.set_hwnd(7, 0x7000, false);
        let claim = manager.host_claim_alive(7).unwrap();
        assert_eq!(
            manager.mark_host_placed(claim, PlacementOutcome::Exact),
            Some(combined)
        );
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Placed {
                incarnation: claim.incarnation,
                outcome: PlacementOutcome::Exact,
                pending_mode: None,
            })
        );
        assert_eq!(manager.request_show(7, focus), Some(focus));
        assert_eq!(
            manager.mark_host_placed(claim, PlacementOutcome::Exact),
            None
        );
        assert_eq!(manager.request_show(999, focus), Some(focus));
        assert!(
            manager.runtime(999).is_none(),
            "missing runtime must not create a pending owner"
        );
    }

    #[test]
    fn geometry_notifications_are_scoped_to_host_incarnation_and_leave_siblings_unchanged() {
        let mut manager = DetachedWindowManager::new();
        manager.set_live_hwnds_for_test([0x7000, 0x8000]);
        manager.set_hwnd(7, 0x7000, false);
        manager.set_hwnd(8, 0x8000, false);
        let info = egui::ViewportInfo {
            outer_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 720.0),
            )),
            ..Default::default()
        };
        let notification = GeometryNotification::from_viewport(&info).unwrap();
        for id in [7, 8] {
            assert!(manager.geometry_notification_changed(id, notification));
            manager.record_geometry_notification(id, notification);
        }
        manager.set_hwnd(7, 0x7000, false);
        assert!(!manager.geometry_notification_changed(7, notification));
        manager.invalidate_geometry_notification(7);
        assert!(manager.geometry_notification_changed(7, notification));
        assert!(!manager.geometry_notification_changed(8, notification));
        manager.record_geometry_notification(7, notification);
        manager.clear_hwnd(7);
        manager.set_hwnd(7, 0x7000, false);
        assert!(manager.geometry_notification_changed(7, notification));
        assert!(!manager.geometry_notification_changed(8, notification));
    }

    #[test]
    fn hide_cancels_pending_show_without_losing_unzoom_wait() {
        let mut manager = DetachedWindowManager::new();
        manager.set_live_hwnds_for_test([0x7000]);
        manager.set_hwnd(7, 0x7000, false);
        manager.mark_host_unplaced(7, true);
        manager.request_show(
            7,
            ShowRequest {
                maximized: Some(true),
                focus: true,
            },
        );
        manager.clear_show_request(7);
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Unplaced {
                show_request: None,
                awaiting_unzoom: true,
                pending_mode: None,
            })
        );
        let claim = manager.host_claim_alive(7).unwrap();
        assert_eq!(
            manager.mark_host_placed(claim, PlacementOutcome::Exact),
            None
        );
    }

    #[test]
    fn host_replacement_discards_old_show_and_rejects_old_placement_completion() {
        let mut manager = DetachedWindowManager::new();
        manager.set_live_hwnds_for_test([0x7000, 0x8000]);
        manager.set_hwnd(7, 0x7000, false);
        let old = manager.host_claim_alive(7).unwrap();
        let request = ShowRequest {
            maximized: Some(true),
            focus: true,
        };
        manager.request_show(7, request);
        manager.set_hwnd(7, 0x8000, false);
        assert_eq!(manager.host_placement(7), Some(HostPlacement::default()));
        manager.request_show(7, request);
        assert_eq!(manager.mark_host_placed(old, PlacementOutcome::Exact), None);
        let current = manager.host_claim_alive(7).unwrap();
        assert_eq!(
            manager.mark_host_placed(current, PlacementOutcome::Mismatch),
            Some(request)
        );
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Placed {
                incarnation: current.incarnation,
                outcome: PlacementOutcome::Mismatch,
                pending_mode: None,
            })
        );
        assert_eq!(
            manager.request_show(7, request),
            Some(request),
            "mismatch must still allow visibility"
        );
    }

    #[test]
    fn duplicate_registration_preserves_placement_and_clear_reuse_requires_new_apply() {
        let mut manager = DetachedWindowManager::new();
        manager.set_live_hwnds_for_test([0x7000]);
        manager.set_hwnd(7, 0x7000, false);
        let first = manager.host_claim_alive(7).unwrap();
        manager.mark_host_placed(first, PlacementOutcome::Exact);
        let placed = manager.host_placement(7);
        manager.set_hwnd(7, 0x7000, false);
        assert_eq!(manager.host_placement(7), placed);

        manager.mark_host_unplaced(7, true);
        let request = ShowRequest {
            maximized: Some(false),
            focus: true,
        };
        manager.request_show(7, request);
        manager.set_hwnd(7, 0x7000, false);
        assert_eq!(
            manager.host_placement(7),
            Some(HostPlacement::Unplaced {
                show_request: Some(request),
                awaiting_unzoom: true,
                pending_mode: None,
            })
        );
        manager.clear_hwnd(7);
        manager.set_hwnd(7, 0x7000, false);
        let second = manager.host_claim_alive(7).unwrap();
        assert_ne!(first.incarnation, second.incarnation);
        assert_eq!(manager.host_placement(7), Some(HostPlacement::default()));
        assert_eq!(
            manager.mark_host_placed(first, PlacementOutcome::Exact),
            None
        );
        assert_eq!(manager.host_placement(7), Some(HostPlacement::default()));
    }

    #[test]
    fn placement_requests_and_completion_do_not_change_sibling_runtime() {
        let mut manager = DetachedWindowManager::new();
        manager.set_live_hwnds_for_test([0x7000, 0x8000]);
        manager.set_hwnd(7, 0x7000, false);
        manager.set_hwnd(8, 0x8000, false);
        let request = ShowRequest {
            maximized: Some(true),
            focus: true,
        };
        manager.request_show(8, request);
        manager.mark_host_unplaced(8, true);
        let sibling = manager.host_placement(8);
        let first = manager.host_claim_alive(7).unwrap();
        manager.mark_host_placed(first, PlacementOutcome::Exact);
        manager.clear_hwnd(7);
        assert_eq!(manager.host_placement(8), sibling);
        assert_eq!(
            manager.mark_host_placed(
                manager.host_claim_alive(8).unwrap(),
                PlacementOutcome::Exact
            ),
            Some(request)
        );
    }

    #[test]
    fn host_claim_incarnation_rejects_clear_reuse_and_closing_runtime() {
        const WINDOW_ID: u64 = 7;
        const HWND: u64 = 0x7000;

        let mut manager = DetachedWindowManager::new();
        manager.set_live_hwnds_for_test([HWND]);
        assert_eq!(manager.set_hwnd(WINDOW_ID, HWND, false), None);
        let first = manager
            .host_claim_alive(WINDOW_ID)
            .expect("first live host claim");

        assert_eq!(manager.set_hwnd(WINDOW_ID, HWND, false), Some(HWND));
        assert_eq!(
            manager.host_claim_alive(WINDOW_ID),
            Some(first),
            "duplicate observation of the same live HWND must keep its incarnation"
        );

        assert_eq!(manager.clear_hwnd(WINDOW_ID), Some(HWND));
        assert_eq!(manager.set_hwnd(WINDOW_ID, HWND, false), None);
        let recreated = manager
            .host_claim_alive(WINDOW_ID)
            .expect("recreated live host claim");
        assert_ne!(recreated.incarnation, first.incarnation);
        assert!(!manager.host_claim_is_alive(first));
        assert!(manager.host_claim_is_alive(recreated));

        manager.transition_state(WINDOW_ID, DetachedWindowState::Closing, false);
        assert_eq!(manager.host_claim_alive(WINDOW_ID), None);
        assert!(!manager.host_claim_is_alive(recreated));

        manager.remove(WINDOW_ID);
        assert_eq!(manager.set_hwnd(WINDOW_ID, HWND, false), None);
        let reused_window_id = manager
            .host_claim_alive(WINDOW_ID)
            .expect("host claim after runtime recreation");
        assert_ne!(reused_window_id.incarnation, recreated.incarnation);
        assert!(!manager.host_claim_is_alive(recreated));
    }
}
