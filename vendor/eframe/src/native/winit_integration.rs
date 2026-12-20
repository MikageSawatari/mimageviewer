use std::{sync::Arc, time::Instant};

use winit::{
    dpi::PhysicalSize,
    event_loop::ActiveEventLoop,
    window::{Window, WindowId},
};

use egui::ViewportId;
#[cfg(feature = "accesskit")]
use egui_winit::accesskit_winit;

/// Returns `true` if the window is invisible or minimized.
///
/// These windows don't receive `RedrawRequested` events on Windows,
/// so they need special handling to keep processing viewport commands.
pub fn is_invisible_or_minimized(window: &Window) -> bool {
    window.is_visible() == Some(false) || window.is_minimized() == Some(true)
}

/// On Mac, a minimized window uses up all CPU:
/// <https://github.com/emilk/egui/issues/325>
///
/// On Windows, an invisible window also uses up all CPU:
/// <https://github.com/emilk/egui/issues/7776>
pub fn sleep_if_invisible_or_minimized(window: Option<&Window>) {
    if window.is_some_and(is_invisible_or_minimized) {
        profiling::scope!("minimized_sleep");
        std::thread::sleep(core::time::Duration::from_millis(10));
    }
}

/// Preserve the old pass-window policy: absent native windows do not throttle.
/// Only a hidden/minimized pass needs to look for visible immediate descendants.
/// The adapter returns None for a viewport without a native window.
pub(super) fn pass_draws_visible_window<T>(
    viewports: &egui::OrderedViewportIdMap<T>,
    id: ViewportId,
    structure: impl Fn(&T) -> (egui::ViewportIdPair, egui::ViewportClass) + Copy,
    native_visible: impl Fn(&T) -> Option<bool> + Copy,
) -> bool {
    let Some(viewport) = viewports.get(&id) else { return true; };
    native_visible(viewport) != Some(false)
        || immediate_descendant_has_visible_window(viewports, id, structure, native_visible)
}

fn immediate_descendant_has_visible_window<T>(
    viewports: &egui::OrderedViewportIdMap<T>,
    id: ViewportId,
    structure: impl Fn(&T) -> (egui::ViewportIdPair, egui::ViewportClass) + Copy,
    native_visible: impl Fn(&T) -> Option<bool> + Copy,
) -> bool {
    viewports.values().any(|child| {
        let (ids, class) = structure(child);
        ids.this != id && ids.parent == id && class == egui::ViewportClass::Immediate
            && (native_visible(child) == Some(true)
                || immediate_descendant_has_visible_window(viewports, ids.this, structure, native_visible))
    })
}

pub(super) fn full_pass_should_sleep(draws_visible_window: bool) -> bool {
    !draws_visible_window
}

/// Full passes use the same native visibility answer as scheduling.
pub(super) fn sleep_after_full_pass(draws_visible_window: bool) {
    if full_pass_should_sleep(draws_visible_window) {
        profiling::scope!("minimized_sleep");
        std::thread::sleep(core::time::Duration::from_millis(10));
    }
}

/// Does the pass show an [`egui::EmbeddedView`] below egui's surface?
///
/// Such a view only shows if the surface keeps its alpha.
pub fn shows_views_below(platform_output: &egui::PlatformOutput) -> bool {
    platform_output
        .embedded_views
        .iter()
        .any(|view| view.side == egui::EmbeddedViewPlacement::Below)
}

/// What [`WinitApp::run_ui_and_paint`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassMode {
    /// Run [`crate::App::logic`] for root, and eligible root/deferred UI.
    /// Windows minimization does not skip requested UI; surface painting is
    /// qualified separately by visibility or an explicit paint request.
    Full,

    /// Run only [`crate::App::logic`]: no egui pass and no painting.
    ///
    /// Used when the window was asked to redraw, but the windowing system hasn't let it
    /// (e.g. a Wayland compositor withholding frame callbacks from a hidden window).
    LogicOnly,
}

/// Create an egui context, restoring it from storage if possible.
pub fn create_egui_context(storage: Option<&dyn crate::Storage>) -> egui::Context {
    profiling::function_scope!();

    pub const IS_DESKTOP: bool = cfg!(any(
        target_os = "freebsd",
        target_os = "linux",
        target_os = "macos",
        target_os = "openbsd",
        target_os = "windows",
    ));

    let egui_ctx = egui::Context::default();

    egui_ctx.set_embed_viewports(!IS_DESKTOP);

    egui_ctx.options_mut(|o| {
        // eframe supports multi-pass (Context::request_discard).
        #[expect(clippy::unwrap_used)]
        {
            o.max_passes = 2.try_into().unwrap();
        }
    });

    let memory = crate::native::epi_integration::load_egui_memory(storage).unwrap_or_default();
    egui_ctx.memory_mut(|mem| *mem = memory);

    egui_ctx
}

/// The custom even `eframe` uses with the [`winit`] event loop.
#[derive(Debug)]
pub enum UserEvent {
    /// A repaint is requested.
    RequestRepaint {
        /// What to repaint.
        viewport_id: ViewportId,

        /// When to repaint.
        when: Instant,

        /// What the cumulative pass number was when the repaint was _requested_.
        cumulative_pass_nr: u64,
    },

    /// A request related to [`accesskit`](https://accesskit.dev/).
    #[cfg(feature = "accesskit")]
    AccessKitActionRequest(accesskit_winit::Event),
}

#[cfg(feature = "accesskit")]
impl From<accesskit_winit::Event> for UserEvent {
    fn from(inner: accesskit_winit::Event) -> Self {
        Self::AccessKitActionRequest(inner)
    }
}

pub trait WinitApp {
    fn egui_ctx(&self) -> Option<&egui::Context>;

    fn window(&self, window_id: WindowId) -> Option<Arc<Window>>;

    /// Whether this pass avoids hidden-window throttling/sleep. A missing pass
    /// HWND keeps the legacy unthrottled policy; missing descendant HWNDs do not
    /// count as visible windows.
    fn pass_draws_visible_window(&self, window_id: WindowId) -> bool;

    fn window_id_from_viewport_id(&self, id: ViewportId) -> Option<WindowId>;

    /// The render target currently owned by window_id.
    ///
    /// Backends with explicit surface lifecycle tracking should override this.
    /// The fallback still gives the scheduler a per-window viewport identity and
    /// current client size, which keeps legacy backends source-compatible.
    fn render_target(&self, window_id: WindowId) -> Option<RenderTarget> {
        let window = self.window(window_id)?;
        Some(RenderTarget {
            window_id,
            viewport_id: ViewportId::from_hash_of(window_id),
            surface_generation: 0,
            size: window.inner_size(),
        })
    }

    fn save(&mut self);

    fn save_and_destroy(&mut self);

    fn run_ui_and_paint(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        mode: PassMode,
    ) -> crate::Result<EventResult>;

    fn suspended(&mut self, event_loop: &ActiveEventLoop) -> crate::Result<EventResult>;

    fn resumed(&mut self, event_loop: &ActiveEventLoop) -> crate::Result<EventResult>;

    fn device_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        device_id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) -> crate::Result<EventResult>;

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: winit::event::WindowEvent,
    ) -> crate::Result<EventResult>;

    #[cfg(feature = "accesskit")]
    fn on_accesskit_event(&mut self, event: accesskit_winit::Event) -> crate::Result<EventResult>;
}

/// Identity of the surface that a scheduled frame is allowed to render into.
///
/// Keeping this metadata beside each dirty window prevents a resize or viewport
/// recreation in one context from publishing stale work into another context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderTarget {
    pub window_id: WindowId,
    pub viewport_id: ViewportId,
    pub surface_generation: u64,
    pub size: PhysicalSize<u32>,
}

/// Why a producer asked for a frame without normal event-loop coalescing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepaintNowReason {
    Bootstrap,
    AccessKit,
    InteractiveResize,
}

/// A typed immediate repaint request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepaintNowRequest {
    pub window_id: WindowId,
    pub reason: RepaintNowReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventResult {
    Wait,

    /// Compatibility result for backends that have not attached provenance yet.
    ///
    /// The event-owning wrapper must convert known producers to
    /// `RepaintNowWithReason` before scheduling or painting.
    #[allow(dead_code)]
    // Constructed by the legacy glow backend, which may be feature-disabled.
    RepaintNow(WindowId),

    /// A repaint request whose event provenance has been preserved.
    ///
    /// Only `InteractiveResize` may paint during message dispatch. Bootstrap
    /// and AccessKit requests are drained by the outer render phase.
    RepaintNowWithReason(RepaintNowRequest),

    /// Queues a repaint for once the event loop handles its next redraw. Exists
    /// so that multiple input events can be handled in one frame. Does not
    /// cause any delay like `RepaintNow`.
    RepaintNext(WindowId),

    RepaintAt(WindowId, Instant),

    /// Causes a save of the client state when the persistence feature is enabled.
    Save,

    /// Starts the process of ending eframe execution whilst allowing for proper
    /// clean up of resources.
    ///
    /// # Warning
    /// This event **must** occur before [`Exit`] to correctly exit eframe code.
    /// If in doubt, return this event.
    ///
    /// [`Exit`]: [EventResult::Exit]
    CloseRequested,

    /// The event loop will exit, now.
    /// The correct circumstance to return this event is in response to a winit "Destroyed" event.
    ///
    /// # Warning
    /// The [`CloseRequested`] **must** occur before this event to ensure that winit
    /// is able to remove any open windows. Otherwise the window(s) will remain open
    /// until the program terminates.
    ///
    /// [`CloseRequested`]: EventResult::CloseRequested
    Exit,
}

impl EventResult {
    pub fn repaint_now(window_id: WindowId, reason: RepaintNowReason) -> Self {
        Self::RepaintNowWithReason(RepaintNowRequest { window_id, reason })
    }

    /// Attach provenance to a legacy backend's RepaintNow result.
    ///
    /// The wrapper calls this only while it still owns the originating event;
    /// no timing, geometry comparison, focus, or detached predicate is used.
    pub fn with_repaint_now_reason(self, reason: RepaintNowReason) -> Self {
        match self {
            Self::RepaintNow(window_id) => Self::repaint_now(window_id, reason),
            _ => self,
        }
    }
}

#[cfg(feature = "accesskit")]
pub(crate) fn on_accesskit_window_event(
    egui_winit: &mut egui_winit::State,
    window_id: WindowId,
    event: &accesskit_winit::WindowEvent,
) -> EventResult {
    match event {
        accesskit_winit::WindowEvent::InitialTreeRequested => {
            egui_winit.egui_ctx().enable_accesskit();
            // Because we can't provide the initial tree synchronously
            // (because that would require the activation handler to access
            // the same mutable state as the winit event handler), some
            // AccessKit platform adapters will use a placeholder tree
            // until we send the first tree update. To minimize the possible
            // bad effects of that workaround, repaint and send the tree
            // immediately.
            EventResult::repaint_now(window_id, RepaintNowReason::AccessKit)
        }
        accesskit_winit::WindowEvent::ActionRequested(request) => {
            egui_winit.on_accesskit_action_request(request.clone());
            // As a form of user input, accessibility actions should cause
            // a repaint, but not until the next regular frame.
            EventResult::RepaintNext(window_id)
        }
        accesskit_winit::WindowEvent::AccessibilityDeactivated => {
            egui_winit.egui_ctx().disable_accesskit();
            // Disabling AccessKit support should have no visible effect,
            // so there's no need to repaint.
            EventResult::Wait
        }
    }
}

#[cfg(test)]
mod section1119_tests {
    use super::*;
    use egui::{ViewportClass, ViewportIdPair};

    struct NativeViewport {
        ids: ViewportIdPair,
        class: ViewportClass,
        // None means no HWND, independent of metadata visibility.
        native: Option<(bool, bool)>,
        metadata: egui::ViewportInfo,
    }

    #[test]
    fn section1119_pass_tree_uses_native_immediate_descendants() {
        let root = ViewportId::ROOT;
        let child = ViewportId::from_hash_of("child");
        let grandchild = ViewportId::from_hash_of("grandchild");
        let deferred = ViewportId::from_hash_of("deferred");
        let deferred_child = ViewportId::from_hash_of("deferred-child");
        let mut tree = egui::OrderedViewportIdMap::default();
        for (id, parent, class, native) in [
            (root, root, ViewportClass::Root, Some((true, true))),
            (child, root, ViewportClass::Immediate, Some((false, false))),
            (grandchild, child, ViewportClass::Immediate, Some((true, false))),
            (deferred, root, ViewportClass::Deferred, Some((false, false))),
            (deferred_child, deferred, ViewportClass::Immediate, Some((true, false))),
        ] {
            tree.insert(id, NativeViewport {
                ids: ViewportIdPair { this: id, parent }, class, native,
                metadata: egui::ViewportInfo { minimized: Some(false), occluded: Some(false), ..Default::default() },
            });
        }
        let describe = |vp: &NativeViewport| (vp.ids, vp.class);
        let reads = std::cell::RefCell::new(Vec::new());
        let native = |vp: &NativeViewport| {
            reads.borrow_mut().push(vp.ids.this);
            vp.native.map(|(visible, minimized)| visible && !minimized)
        };
        assert!(pass_draws_visible_window(&tree, root, describe, native)); // immediate grandchild
        assert_eq!(reads.borrow().iter().filter(|id| **id == root).count(), 1);
        assert!(!reads.borrow().contains(&deferred));
        assert!(!reads.borrow().contains(&deferred_child));
        reads.borrow_mut().clear();
        tree.remove(&grandchild);
        assert!(!pass_draws_visible_window(&tree, root, describe, native)); // deferred branch excluded
        assert!(pass_draws_visible_window(&tree, deferred, describe, native));
        assert_eq!(tree[&child].metadata.visible(), Some(true));
        tree.get_mut(&child).unwrap().native = None;
        assert!(!pass_draws_visible_window(&tree, root, describe, native)); // no HWND
        tree.get_mut(&child).unwrap().native = Some((true, false));
        assert!(pass_draws_visible_window(&tree, root, describe, native));
        tree.remove(&child);
        assert!(!pass_draws_visible_window(&tree, root, describe, native)); // last visible child retired
        tree.get_mut(&root).unwrap().native = None;
        assert!(pass_draws_visible_window(&tree, root, describe, native)); // absent pass HWND is unthrottled
        assert!(!full_pass_should_sleep(pass_draws_visible_window(&tree, root, describe, native)));
        tree.remove(&root);
        assert!(pass_draws_visible_window(&tree, root, describe, native)); // absent pass mapping too
        assert!(!full_pass_should_sleep(pass_draws_visible_window(&tree, root, describe, native)));
    }
}
