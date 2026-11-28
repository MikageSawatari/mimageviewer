//! mIV: per-frame ROOT paint diagnostics (§1.827 measurement).
//!
//! Off unless the app enables it (only while its perf log is on). eframe records
//! the time it spends after `App::ui` returns, and the painter records its GPU
//! stages, for the ROOT viewport only. An optional observer receives the same
//! stages for every viewport. Nothing here changes what is drawn.

use std::sync::Mutex;
#[cfg(feature = "winit")]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// CPU wall time around one paint's GPU API stages, in milliseconds.
/// These durations do not measure GPU completion.
#[derive(Clone, Copy, Debug, Default)]
pub struct PaintStages {
    pub textures_ms: f64,
    pub buffers_ms: f64,
    pub acquire_ms: f64,
    pub encode_ms: f64,
    pub submit_ms: f64,
    pub release_ms: f64,
    pub present_ms: f64,
    pub meshes: usize,
    pub vertices: usize,
    pub indices: usize,
    pub delta_set: usize,
    pub delta_free: usize,
    pub delta_bytes: usize,
    pub presented: bool,
}

/// One viewport paint, including paints that returned before presentation.
#[cfg(feature = "winit")]
#[derive(Clone, Copy, Debug)]
pub struct ViewportPaint {
    pub viewport_id: egui::ViewportId,
    pub stages: PaintStages,
}

#[cfg(feature = "winit")]
struct ViewportPaintObserver {
    enabled: fn() -> bool,
    painted: fn(ViewportPaint),
}

#[cfg(feature = "winit")]
static VIEWPORT_PAINT_OBSERVER: OnceLock<ViewportPaintObserver> = OnceLock::new();

/// Install process-wide lightweight diagnostics once; returns false if already installed.
/// The enabled predicate runs before clocks or metadata collection. One callback runs
/// after the paint, outside renderer locks. It must not reenter App/UI or submit work.
#[cfg(feature = "winit")]
pub fn install_viewport_paint_observer(enabled: fn() -> bool, painted: fn(ViewportPaint)) -> bool {
    VIEWPORT_PAINT_OBSERVER
        .set(ViewportPaintObserver { enabled, painted })
        .is_ok()
}

/// eframe's ROOT pass after the app returned, in milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct RootPass {
    /// `integration.update` as a whole: every egui pass of this operation (incl. retries
    /// and building AccessKit) with the app's logic and UI inside. Not separable here.
    pub run_ui_ms: f64,
    pub finalize_ms: f64,
    /// Platform output, including handing the AccessKit update to the OS adapter.
    pub platform_ms: f64,
    pub tessellate_ms: f64,
    pub paint_ms: f64,
    pub viewport_out_ms: f64,
    pub accesskit_nodes: Option<usize>,
    pub shapes: usize,
    pub clipped_primitives: usize,
    pub paint: Option<PaintStages>,
    pub end: Option<Instant>,
}

static PAINT: Mutex<Option<PaintStages>> = Mutex::new(None);
static ROOT: Mutex<Option<RootPass>> = Mutex::new(None);
static ROOT_BEGIN: Mutex<Option<Instant>> = Mutex::new(None);
/// True only between `begin_root_pass` and `finish_root_pass` of one eframe ROOT operation.
static ROOT_ACTIVE: AtomicBool = AtomicBool::new(false);

/// One eframe ROOT operation being recorded. Every exit closes it: `finish` publishes
/// the record; dropping it unfinished (a logic-only pass, an early return) discards it.
#[must_use]
pub struct RootPassScope {
    finished: bool,
}

/// Start one ROOT operation's record; drops any paint record not owned by it.
pub fn begin_root_pass(at: Instant) -> RootPassScope {
    *PAINT.lock().unwrap() = None;
    *ROOT_BEGIN.lock().unwrap() = Some(at);
    ROOT_ACTIVE.store(true, Ordering::Relaxed);
    RootPassScope { finished: false }
}

impl RootPassScope {
    /// Close the operation: attach its own paint record (None when it did not paint).
    pub fn finish(mut self, mut pass: RootPass) {
        self.finished = true;
        ROOT_ACTIVE.store(false, Ordering::Relaxed);
        pass.paint = PAINT.lock().unwrap().take();
        *ROOT.lock().unwrap() = Some(pass);
    }
}

impl Drop for RootPassScope {
    fn drop(&mut self) {
        if !self.finished {
            ROOT_ACTIVE.store(false, Ordering::Relaxed);
            *PAINT.lock().unwrap() = None;
        }
    }
}

/// Whether the painter may record its stages (inside a recorded ROOT operation).
pub fn root_pass_active() -> bool {
    ROOT_ACTIVE.load(Ordering::Relaxed)
}

/// Used by the painter (and the app's tests); ignored outside a recorded ROOT operation.
pub fn record_root_paint(stages: PaintStages) {
    if root_pass_active() {
        *PAINT.lock().unwrap() = Some(stages);
    }
}

/// The previous completed ROOT pass (taken once).
pub fn take_root_pass() -> Option<RootPass> {
    ROOT.lock().unwrap().take()
}

/// When eframe entered the ROOT operation that is running now. The gap from the
/// previous operation's end is the time between ROOT operations (event wait, other
/// viewports, logic-only passes), not purely the event-loop wait.
pub fn root_pass_begin() -> Option<Instant> {
    *ROOT_BEGIN.lock().unwrap()
}

/// Stage clock used inside the painter.
pub struct PaintClock {
    last: Instant,
    pub stages: PaintStages,
    record_root: bool,
    #[cfg(feature = "winit")]
    viewport_id: egui::ViewportId,
    #[cfg(feature = "winit")]
    observer: Option<&'static ViewportPaintObserver>,
}

impl PaintClock {
    pub fn start(
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &epaint::textures::TexturesDelta,
    ) -> Self {
        let mut stages = PaintStages::default();
        for primitive in clipped_primitives {
            if let epaint::Primitive::Mesh(mesh) = &primitive.primitive {
                stages.meshes += 1;
                stages.vertices += mesh.vertices.len();
                stages.indices += mesh.indices.len();
            }
        }
        stages.delta_set = textures_delta
            .set
            .iter()
            .map(|(_, deltas)| deltas.len())
            .sum();
        stages.delta_free = textures_delta.free.len();
        stages.delta_bytes = textures_delta
            .set
            .iter()
            .flat_map(|(_, deltas)| deltas.iter())
            .map(|delta| delta.image.bytes_per_pixel() * delta.image.width() * delta.image.height())
            .sum();
        Self {
            last: Instant::now(),
            stages,
            record_root: true,
            #[cfg(feature = "winit")]
            viewport_id: egui::ViewportId::ROOT,
            #[cfg(feature = "winit")]
            observer: None,
        }
    }

    /// Reuse one clock for ROOT diagnostics and the optional viewport observer.
    /// With both disabled, no clock is read and no paint metadata is traversed.
    #[cfg(feature = "winit")]
    pub(crate) fn start_viewport(
        viewport_id: egui::ViewportId,
        clipped_primitives: &[epaint::ClippedPrimitive],
        textures_delta: &epaint::textures::TexturesDelta,
    ) -> Option<Self> {
        let observer = VIEWPORT_PAINT_OBSERVER
            .get()
            .filter(|observer| (observer.enabled)());
        let record_root = viewport_id == egui::ViewportId::ROOT && root_pass_active();
        if !record_root && observer.is_none() {
            return None;
        }
        let mut clock = Self::start(clipped_primitives, textures_delta);
        clock.record_root = record_root;
        clock.viewport_id = viewport_id;
        clock.observer = observer;
        Some(clock)
    }

    pub fn lap(&mut self) -> f64 {
        let now = Instant::now();
        let ms = now.duration_since(self.last).as_secs_f64() * 1000.0;
        self.last = now;
        ms
    }
}

impl Drop for PaintClock {
    fn drop(&mut self) {
        if self.record_root {
            record_root_paint(self.stages);
        }
        #[cfg(feature = "winit")]
        if let Some(observer) = self.observer {
            (observer.painted)(ViewportPaint {
                viewport_id: self.viewport_id,
                stages: self.stages,
            });
        }
    }
}

#[cfg(all(test, feature = "winit"))]
mod viewport_observer_tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static OBSERVATIONS: RefCell<Option<Vec<ViewportPaint>>> = const { RefCell::new(None) };
    }

    fn observation_enabled() -> bool {
        OBSERVATIONS.with(|events| events.borrow().is_some())
    }

    fn record_observation(paint: ViewportPaint) {
        OBSERVATIONS.with(|events| events.borrow_mut().as_mut().unwrap().push(paint));
    }

    #[test]
    fn viewport_paint_observer_gates_collection_and_keeps_nonroot_out_of_root_pass() {
        assert!(install_viewport_paint_observer(
            observation_enabled,
            record_observation,
        ));
        let child = egui::ViewportId::from_hash_of("observed child");
        let sibling = egui::ViewportId::from_hash_of("observed sibling");
        let mut delta = epaint::textures::TexturesDelta::default();
        delta.push(
            epaint::TextureId::Managed(91),
            epaint::ImageDelta::full(
                epaint::ColorImage::filled([2, 3], epaint::Color32::WHITE),
                epaint::textures::TextureOptions::NEAREST,
            ),
        );
        delta.free.insert(epaint::TextureId::Managed(92));
        assert!(PaintClock::start_viewport(child, &[], &delta).is_none());
        assert!(PaintClock::start_viewport(egui::ViewportId::ROOT, &[], &delta).is_none());

        OBSERVATIONS.with(|events| *events.borrow_mut() = Some(Vec::new()));
        let scope = begin_root_pass(Instant::now());
        for viewport_id in [child, sibling] {
            let mut clock = PaintClock::start_viewport(viewport_id, &[], &delta).unwrap();
            clock.stages.textures_ms = 1.0;
            clock.stages.buffers_ms = 2.0;
            clock.stages.acquire_ms = 3.0;
            clock.stages.encode_ms = 4.0;
            clock.stages.submit_ms = 5.0;
            clock.stages.release_ms = 6.0;
            clock.stages.present_ms = 7.0;
            clock.stages.presented = viewport_id == child;
        }
        scope.finish(RootPass::default());
        assert!(take_root_pass().unwrap().paint.is_none());
        OBSERVATIONS.with(|events| {
            let mut events = events.borrow_mut();
            let events = events.as_mut().unwrap();
            assert_eq!(events.len(), 2);
            for (paint, expected_id) in events.drain(..).zip([child, sibling]) {
                assert_eq!(paint.viewport_id, expected_id);
                assert_eq!(paint.stages.textures_ms, 1.0);
                assert_eq!(paint.stages.buffers_ms, 2.0);
                assert_eq!(paint.stages.acquire_ms, 3.0);
                assert_eq!(paint.stages.encode_ms, 4.0);
                assert_eq!(paint.stages.submit_ms, 5.0);
                assert_eq!(paint.stages.release_ms, 6.0);
                assert_eq!(paint.stages.present_ms, 7.0);
                assert_eq!(paint.stages.delta_set, 1);
                assert_eq!(paint.stages.delta_free, 1);
                assert_eq!(paint.stages.delta_bytes, 24);
                assert_eq!(paint.stages.presented, expected_id == child);
            }
        });

        // The same clock continues to publish ROOT's existing record as well.
        let scope = begin_root_pass(Instant::now());
        {
            let mut clock =
                PaintClock::start_viewport(egui::ViewportId::ROOT, &[], &delta).unwrap();
            clock.stages.presented = true;
        }
        scope.finish(RootPass::default());
        assert!(take_root_pass().unwrap().paint.unwrap().presented);
        OBSERVATIONS.with(|events| {
            let events = events.borrow_mut().take().unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].viewport_id, egui::ViewportId::ROOT);
            assert!(events[0].stages.presented);
        });

        // Disabling the observer leaves ROOT diagnostics usable on their own.
        let scope = begin_root_pass(Instant::now());
        assert!(PaintClock::start_viewport(child, &[], &delta).is_none());
        drop(PaintClock::start_viewport(egui::ViewportId::ROOT, &[], &delta).unwrap());
        scope.finish(RootPass::default());
        assert_eq!(take_root_pass().unwrap().paint.unwrap().delta_bytes, 24);
        assert!(PaintClock::start_viewport(child, &[], &delta).is_none());
        delta.clear();
    }
}
