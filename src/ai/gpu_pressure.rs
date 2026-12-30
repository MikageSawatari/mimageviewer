//! Process-local, observational GPU pressure monitoring. Never changes inference.
use std::sync::{
    Arc, Condvar, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use super::runtime::directml::{self, AdapterDisplayState, AdapterKind};
use crate::gpu_info::DxgiVideoMemorySnapshot;

// Feedback toasts are drawn at 18 pt without wrapping; keep this short enough to
// fit a narrow window (test below). The advice lives in the manual.
const PRESSURE_NOTICE: &str = "GPU メモリが足りず、AI 処理が遅くなっています";
const INTERVAL: Duration = Duration::from_secs(1);
const GRACE: Duration = Duration::from_secs(3);
static MONITOR: OnceLock<PressureMonitor> = OnceLock::new();
static REPAINT: OnceLock<egui::Context> = OnceLock::new();
static NOTICE_SHOWN: AtomicBool = AtomicBool::new(false);

fn global() -> &'static PressureMonitor {
    MONITOR.get_or_init(|| PressureMonitor::new(sample_selected_gpu, INTERVAL, GRACE, repaint))
}

/// Install once from ROOT update. No DXGI, monitor lock, or worker starts here.
pub(crate) fn install_repaint(ctx: &egui::Context) {
    if REPAINT.get().is_none() {
        let _ = REPAINT.set(ctx.clone());
    }
}

fn repaint() {
    if let Some(ctx) = REPAINT.get() {
        // Only ROOT polls for the process-wide toast; its existing delivery
        // chooses the window. There is no pressure row to repaint elsewhere.
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// UI read only. Reading before the first inference never starts monitoring.
fn gpu_memory_pressured() -> bool {
    #[cfg(test)]
    if let Some(value) = PRESSURE_OVERRIDE.with(|slot| slot.get()) {
        return value;
    }
    MONITOR
        .get()
        .is_some_and(|monitor| monitor.0.pressured.load(Ordering::Acquire))
}

/// Called only by ROOT update; the mark belongs to the process, not an App/viewer.
pub(crate) fn take_pressure_notice() -> Option<&'static str> {
    if !gpu_memory_pressured() {
        return None;
    }
    #[cfg(test)]
    if let Some(shown) = NOTICE_OVERRIDE.with(|slot| {
        let shown = slot.get()?;
        slot.set(Some(true));
        Some(shown)
    }) {
        return (!shown).then_some(PRESSURE_NOTICE);
    }
    (!NOTICE_SHOWN.swap(true, Ordering::AcqRel)).then_some(PRESSURE_NOTICE)
}

#[derive(Clone, Copy, Debug)]
enum Sample {
    Memory {
        snapshot: DxgiVideoMemorySnapshot,
        dedicated: u64,
    },
    Integrated,
}

fn sample_selected_gpu() -> Result<Sample, String> {
    if matches!(directml::directml_adapter_display(), AdapterDisplayState::Ready(info) if info.kind == AdapterKind::Integrated)
    {
        return Ok(Sample::Integrated);
    }
    let (luid, dedicated) = directml::selected_adapter_for_pressure()
        .ok()
        .flatten()
        .ok_or_else(|| "selected DirectML GPU LUID unavailable".to_owned())?;
    let snapshot = crate::gpu_info::query_dxgi_video_memory_snapshot_for_luid(luid)
        .ok_or_else(|| "DXGI QueryVideoMemoryInfo failed for selected DirectML GPU".to_owned())?;
    Ok(Sample::Memory {
        snapshot,
        dedicated,
    })
}

#[derive(Clone, Copy, Debug, Default)]
struct Decision {
    baseline_nonlocal: Option<u64>,
    last: Option<(DxgiVideoMemorySnapshot, u64)>,
    high: u8,
    low: u8,
    pressured: bool,
}

impl Decision {
    /// Pure transition, with injected time/sample. None means a failed/missing
    /// sample, which leaves the decision and consecutive counts unchanged.
    fn advance(
        mut self,
        now: Instant,
        idle_since: Option<Instant>,
        grace: Duration,
        sample: Option<Sample>,
    ) -> Self {
        if idle_since.is_some_and(|idle| now.saturating_duration_since(idle) >= grace) {
            self.pressured = false;
            return self;
        }
        match sample {
            Some(Sample::Integrated) => {
                self.high = 0;
                self.low = 0;
                self.pressured = false;
            }
            Some(Sample::Memory {
                snapshot,
                dedicated,
            }) => {
                let baseline = *self
                    .baseline_nonlocal
                    .get_or_insert(snapshot.nonlocal_current_usage_bytes);
                self.last = Some((snapshot, dedicated));
                // 95% is near the process's LOCAL budget; +1 GiB of NON_LOCAL
                // suggests spill beyond the initial shared usage. Two consecutive
                // 1-second samples filter spikes in either direction. No 8 GB
                // hardware record exists: tune these estimates using transition
                // logs, never use them to change tiles, prefetch or inference.
                let high = u128::from(snapshot.local_current_usage_bytes)
                    >= u128::from(snapshot.local_budget_bytes) * 95 / 100
                    || u128::from(snapshot.nonlocal_current_usage_bytes)
                        >= u128::from(baseline) + (1u128 << 30);
                if high {
                    self.high = self.high.saturating_add(1);
                    self.low = 0;
                    if self.high >= 2 {
                        self.pressured = true;
                    }
                } else {
                    self.low = self.low.saturating_add(1);
                    self.high = 0;
                    if self.low >= 2 {
                        self.pressured = false;
                    }
                }
            }
            None => {}
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Worker {
    Stopped,
    Running,
    Disabled,
}

struct State {
    active: usize,
    worker: Worker,
    idle_since: Option<Instant>,
    #[cfg(test)]
    starts: usize,
    #[cfg(test)]
    exits: usize,
}

struct Inner {
    state: Mutex<State>,
    changed: Condvar,
    pressured: AtomicBool,
    sample: Box<dyn Fn() -> Result<Sample, String> + Send + Sync>,
    on_change: Box<dyn Fn() + Send + Sync>,
    interval: Duration,
    grace: Duration,
    #[cfg(test)]
    exited: std::sync::mpsc::Sender<()>,
    #[cfg(test)]
    exit_notifications: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Inner {
    // Monitoring is observational. A poisoned monitor mutex must never turn a
    // guard's construction or Drop into a panic on the inference thread.
    fn lock_state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

#[derive(Clone)]
struct PressureMonitor(Arc<Inner>);

impl PressureMonitor {
    fn new(
        sample: impl Fn() -> Result<Sample, String> + Send + Sync + 'static,
        interval: Duration,
        grace: Duration,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        #[cfg(test)]
        let (exited, exit_notifications) = std::sync::mpsc::channel();
        Self(Arc::new(Inner {
            state: Mutex::new(State {
                active: 0,
                worker: Worker::Stopped,
                idle_since: None,
                #[cfg(test)]
                starts: 0,
                #[cfg(test)]
                exits: 0,
            }),
            changed: Condvar::new(),
            pressured: AtomicBool::new(false),
            sample: Box::new(sample),
            on_change: Box::new(on_change),
            interval,
            grace,
            #[cfg(test)]
            exited,
            #[cfg(test)]
            exit_notifications: Mutex::new(exit_notifications),
        }))
    }

    fn acquire(&self) -> GpuInferenceGuard {
        let mut state = self.0.lock_state();
        state.active += 1;
        if state.active == 1 {
            state.idle_since = None;
            if state.worker == Worker::Stopped {
                state.worker = Worker::Running;
                let inner = self.0.clone();
                #[cfg(test)]
                let exited = self.0.exited.clone();
                match std::thread::Builder::new()
                    .name("gpu-pressure".into())
                    .spawn(move || {
                        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            run(Arc::clone(&inner));
                        }))
                        .is_err()
                        {
                            let mut state = inner.lock_state();
                            state.worker = Worker::Disabled;
                            inner.pressured.store(false, Ordering::Release);
                            #[cfg(test)]
                            {
                                state.exits += 1;
                            }
                            drop(state);
                            inner.changed.notify_all();
                            // Rare failure: disable permanently and log once.
                            // Do not call the failed callback or publish a toast.
                            crate::logger::log(
                                "[GPU pressure] monitor disabled: worker panicked".to_owned(),
                            );
                        }
                        drop(inner);
                        // Sent after run and any panic cleanup release resources.
                        #[cfg(test)]
                        let _ = exited.send(());
                    }) {
                    Ok(_) => {
                        #[cfg(test)]
                        {
                            state.starts += 1;
                        }
                    }
                    Err(error) => {
                        // Permanent for this monitor; do not retry spawning.
                        state.worker = Worker::Disabled;
                        crate::logger::log(format!("[GPU pressure] monitor disabled: {error}"));
                    }
                }
            }
        }
        self.0.changed.notify_all();
        GpuInferenceGuard(self.0.clone())
    }
}

/// One lightweight mutex acquisition; no query, session load, or UI wait.
pub(crate) struct GpuInferenceGuard(Arc<Inner>);

impl GpuInferenceGuard {
    pub(crate) fn for_session(
        providers: super::runtime::SessionExecutionProviders,
    ) -> Option<Self> {
        (providers == super::runtime::SessionExecutionProviders::DirectMl).then(Self::new)
    }

    pub(crate) fn new() -> Self {
        #[cfg(test)]
        if let Some(monitor) = MONITOR_OVERRIDE.with(|slot| slot.borrow().clone()) {
            return monitor.acquire();
        }
        global().acquire()
    }
}

impl Drop for GpuInferenceGuard {
    fn drop(&mut self) {
        let mut state = self.0.lock_state();
        state.active -= 1;
        if state.active == 0 {
            state.idle_since = Some(Instant::now());
        }
        self.0.changed.notify_all();
    }
}

fn publish(inner: &Inner, previous: bool, decision: Decision) {
    if previous == decision.pressured {
        return;
    }
    inner.pressured.store(decision.pressured, Ordering::Release);
    let kind = if decision.pressured {
        "pressure_enter"
    } else {
        "pressure_exit"
    };
    if let Some((snapshot, dedicated)) = decision.last {
        let mib = 1024 * 1024;
        let values = [
            (
                "local_current_mib",
                snapshot.local_current_usage_bytes / mib,
            ),
            ("local_budget_mib", snapshot.local_budget_bytes / mib),
            (
                "nonlocal_current_mib",
                snapshot.nonlocal_current_usage_bytes / mib,
            ),
            (
                "baseline_nonlocal_mib",
                decision.baseline_nonlocal.unwrap_or(0) / mib,
            ),
            ("dedicated_mib", dedicated / mib),
        ];
        crate::logger::log(format!(
            "[GPU pressure] {kind} LOCAL CurrentUsage={} MiB Budget={} MiB NON_LOCAL CurrentUsage={} MiB start={} MiB dedicated={} MiB",
            values[0].1, values[1].1, values[2].1, values[3].1, values[4].1
        ));
        if crate::perf::is_enabled() {
            let fields = values.map(|(key, value)| (key, serde_json::Value::from(value)));
            crate::perf::event("gpu_memory", kind, None, 0, &fields);
        }
    }
    (inner.on_change)();
}

fn run(inner: Arc<Inner>) {
    let mut decision = Decision::default();
    let mut next_sample = Instant::now();
    let mut failed = false;
    let mut state = inner.lock_state();
    loop {
        let now = Instant::now();
        if state.active == 0 {
            let idle = state.idle_since.expect("last guard records idle time");
            let remaining = inner
                .grace
                .saturating_sub(now.saturating_duration_since(idle));
            if remaining.is_zero() {
                if decision.pressured && !failed {
                    // One final snapshot for the exit log, after the grace, not
                    // periodic sampling of an idle process. Selection/DXGI stay
                    // outside the guard mutex. A resumed guard keeps this worker.
                    drop(state);
                    if let Some(Sample::Memory {
                        snapshot,
                        dedicated,
                    }) = read_sample(&inner, &mut failed)
                    {
                        decision.last = Some((snapshot, dedicated));
                    }
                    state = inner.lock_state();
                    if state.active != 0 || state.idle_since != Some(idle) {
                        continue;
                    }
                }
                let previous = decision.pressured;
                decision = decision.advance(Instant::now(), Some(idle), inner.grace, None);
                // Retire publication before releasing the living mark. A new
                // guard cannot race an old worker's exit against its new result.
                // Logging/repaint must not make another inference wait on this
                // mutex (egui's input lock can be busy for a whole UI pass).
                drop(state);
                publish(&inner, previous, decision);
                state = inner.lock_state();
                if state.active != 0 || state.idle_since != Some(idle) {
                    // Resumed after the grace had expired, during publication.
                    // Reuse the still-living thread with a fresh start sample.
                    decision = Decision::default();
                    next_sample = Instant::now();
                    continue;
                }
                state.worker = if failed {
                    Worker::Disabled
                } else {
                    Worker::Stopped
                };
                #[cfg(test)]
                {
                    state.exits += 1;
                }
                inner.changed.notify_all();
                return;
            }
            state = inner
                .changed
                .wait_timeout(state, remaining)
                .unwrap_or_else(|error| error.into_inner())
                .0;
        } else if failed {
            // A query failure is terminal for this process's monitor. Keep the
            // last decision until guard lifetime/grace ends; no query retry.
            state = inner
                .changed
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        } else if now >= next_sample {
            drop(state); // Never hold the guard's mutex during DXGI/selection.
            let sample = read_sample(&inner, &mut failed);
            let previous = decision.pressured;
            decision = decision.advance(Instant::now(), None, inner.grace, sample);
            publish(&inner, previous, decision);
            next_sample = Instant::now() + inner.interval;
            state = inner.lock_state();
        } else {
            state = inner
                .changed
                .wait_timeout(state, next_sample.saturating_duration_since(now))
                .unwrap_or_else(|error| error.into_inner())
                .0;
        }
    }
}

fn read_sample(inner: &Inner, failed: &mut bool) -> Option<Sample> {
    match (inner.sample)() {
        Ok(sample) => Some(sample),
        Err(error) => {
            crate::logger::log(format!("[GPU pressure] monitor disabled: {error}"));
            *failed = true;
            None
        }
    }
}

#[cfg(test)]
thread_local! {
    static MONITOR_OVERRIDE: std::cell::RefCell<Option<PressureMonitor>> = const { std::cell::RefCell::new(None) };
    static PRESSURE_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static NOTICE_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Isolate inference tests from DXGI while observing actual monitor starts.
/// Tile inference runs on the caller; only blending uses a separate thread.
#[cfg(test)]
pub(crate) fn with_test_monitor<R>(f: impl FnOnce() -> R) -> (R, usize) {
    struct Restore(Option<PressureMonitor>);
    impl Drop for Restore {
        fn drop(&mut self) {
            MONITOR_OVERRIDE.with(|slot| {
                slot.replace(self.0.take());
            });
        }
    }
    let monitor = PressureMonitor::new(
        || Ok(Sample::Integrated),
        Duration::from_millis(10),
        Duration::from_millis(40),
        || {},
    );
    let _restore = Restore(MONITOR_OVERRIDE.with(|slot| slot.replace(Some(monitor.clone()))));
    let result = f();
    let starts = {
        let state = monitor.0.lock_state();
        assert_eq!(
            state.active, 0,
            "test must return after its inference guards drop"
        );
        state.starts
    };
    // Keep the fake monitor's workers inside the fixture's lifetime as well.
    for _ in 0..starts {
        monitor
            .0
            .exit_notifications
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .recv_timeout(Duration::from_secs(3))
            .expect("fake monitor did not exit");
    }
    (result, starts)
}

#[cfg(test)]
fn with_test_pressure<R>(pressured: bool, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PRESSURE_OVERRIDE.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(PRESSURE_OVERRIDE.with(|slot| slot.replace(Some(pressured))));
    f()
}

#[cfg(test)]
fn with_test_notice<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            NOTICE_OVERRIDE.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(NOTICE_OVERRIDE.with(|slot| slot.replace(Some(false))));
    f()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn gpu_pressure_session_provider_gates_cpu_tensorrt_and_directml_monitor_start() {
        for backend in [
            super::super::AiBackend::Cpu,
            super::super::AiBackend::TensorRt,
            super::super::AiBackend::DirectMl,
        ] {
            let expected = backend == super::super::AiBackend::DirectMl;
            let ((), starts) = with_test_monitor(|| {
                let providers =
                    super::super::runtime::SessionExecutionProviders::from_registered_backend(
                        backend,
                    );
                let inference = GpuInferenceGuard::for_session(providers);
                assert_eq!(inference.is_some(), expected);
                drop(inference);
            });
            assert_eq!(starts, usize::from(expected), "{backend:?}");
        }
    }

    fn memory(local: u64, nonlocal: u64) -> Sample {
        Sample::Memory {
            snapshot: DxgiVideoMemorySnapshot {
                local_budget_bytes: 1000,
                local_current_usage_bytes: local,
                local_available_for_reservation_bytes: 0,
                local_current_reservation_bytes: 0,
                nonlocal_budget_bytes: 8 << 30,
                nonlocal_current_usage_bytes: nonlocal,
                nonlocal_available_for_reservation_bytes: 0,
                nonlocal_current_reservation_bytes: 0,
            },
            dedicated: 8 << 30,
        }
    }

    fn step(state: Decision, now: Instant, sample: Sample) -> Decision {
        state.advance(now, None, GRACE, Some(sample))
    }

    #[test]
    fn gpu_pressure_two_consecutive_samples_enter_and_exit_at_budget_boundary() {
        let now = Instant::now();
        let mut state = step(Decision::default(), now, memory(950, 0));
        assert!(!state.pressured);
        state = step(state, now + INTERVAL, memory(949, 0));
        state = step(state, now + INTERVAL * 2, memory(950, 0));
        assert!(
            !state.pressured,
            "isolated high samples must not accumulate"
        );
        state = step(state, now + INTERVAL * 3, memory(950, 0));
        assert!(state.pressured);
        state = step(state, now + INTERVAL * 4, memory(949, 0));
        assert!(state.pressured);
        state = step(state, now + INTERVAL * 5, memory(950, 0));
        state = step(state, now + INTERVAL * 6, memory(949, 0));
        assert!(state.pressured, "isolated low samples must not accumulate");
        state = step(state, now + INTERVAL * 7, memory(949, 0));
        assert!(!state.pressured);
    }

    #[test]
    fn gpu_pressure_nonlocal_delta_uses_first_sample_across_idle_grace() {
        let now = Instant::now();
        let baseline = 200 << 20;
        let mut state = step(Decision::default(), now, memory(0, baseline));
        state = step(state, now + INTERVAL, memory(0, baseline + (1 << 30) - 1));
        assert!(!state.pressured);
        state = state.advance(now + INTERVAL * 2, Some(now + INTERVAL), GRACE, None);
        assert_eq!(state.baseline_nonlocal, Some(baseline));
        state = step(state, now + INTERVAL * 2, memory(0, baseline + (1 << 30)));
        assert!(!state.pressured);
        state = step(state, now + INTERVAL * 3, memory(0, baseline + (1 << 30)));
        assert!(state.pressured);
        state = state.advance(now + INTERVAL * 5, Some(now + INTERVAL * 3), GRACE, None);
        assert!(state.pressured, "grace does not clear pressure early");
        state = state.advance(now + INTERVAL * 6, Some(now + INTERVAL * 3), GRACE, None);
        assert!(!state.pressured);
        let restarted = step(
            Decision::default(),
            now + INTERVAL * 7,
            memory(0, baseline + (1 << 30)),
        );
        assert!(!restarted.pressured, "a new worker takes a new baseline");
        assert_eq!(restarted.baseline_nonlocal, Some(baseline + (1 << 30)));
    }

    #[test]
    fn gpu_pressure_integrated_suppresses_pressure_and_failed_sample_preserves_decision() {
        let now = Instant::now();
        let one = step(Decision::default(), now, memory(1000, 0));
        let failed = one.advance(now + INTERVAL, None, GRACE, None);
        assert_eq!((failed.pressured, failed.high, failed.low), (false, 1, 0));
        let pressured = step(failed, now + INTERVAL * 2, memory(1000, 0));
        assert!(pressured.pressured);
        assert!(
            pressured
                .advance(now + INTERVAL * 3, None, GRACE, None)
                .pressured
        );
        let integrated = step(pressured, now + INTERVAL * 4, Sample::Integrated);
        assert!(!integrated.pressured);
        assert!(!step(integrated, now + INTERVAL * 5, Sample::Integrated).pressured);
        assert!(!step(Decision::default(), now, Sample::Integrated).pressured);
    }

    fn monitor() -> PressureMonitor {
        PressureMonitor::new(
            || Ok(memory(0, 0)),
            Duration::from_millis(10),
            Duration::from_millis(40),
            || {},
        )
    }

    fn wait_returned(monitor: &PressureMonitor) {
        monitor
            .0
            .exit_notifications
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .recv_timeout(Duration::from_secs(3))
            .expect("monitor did not return from run before the deadline");
    }

    fn wait_exits(monitor: &PressureMonitor, exits: usize) {
        wait_returned(monitor);
        let state = monitor.0.lock_state();
        assert_eq!(state.exits, exits);
        assert_eq!(state.active, 0);
        assert_ne!(state.worker, Worker::Running);
        assert!(!monitor.0.pressured.load(Ordering::Acquire));
    }

    #[test]
    fn gpu_pressure_three_overlapping_guards_share_one_worker_exit_and_restart_once() {
        let monitor = monitor();
        let first = monitor.acquire();
        let second = monitor.acquire();
        let third = monitor.acquire();
        {
            let state = monitor.0.lock_state();
            assert_eq!((state.active, state.starts, state.exits), (3, 1, 0));
            assert_eq!(state.worker, Worker::Running);
        }
        drop(first);
        drop(second);
        assert_eq!(monitor.0.lock_state().active, 1);
        drop(third);
        wait_exits(&monitor, 1);
        let fourth = monitor.acquire();
        let fifth = monitor.acquire();
        {
            let state = monitor.0.lock_state();
            assert_eq!((state.active, state.starts, state.exits), (2, 2, 1));
        }
        drop(fourth);
        drop(fifth);
        wait_exits(&monitor, 2);
    }

    #[test]
    fn gpu_pressure_guards_drop_on_error_cancellation_and_unwind() {
        let monitor = monitor();
        let fail = || -> Result<(), &str> {
            let _guard = monitor.acquire();
            Err::<(), _>("inference error")?;
            Ok(())
        };
        assert_eq!(fail(), Err("inference error"));
        assert_eq!(monitor.0.lock_state().active, 0);
        wait_exits(&monitor, 1);
        let monitor = self::monitor();
        let cancelled = || -> Option<()> {
            let _guard = monitor.acquire();
            None::<()>?;
            Some(())
        };
        assert_eq!(cancelled(), None);
        assert_eq!(monitor.0.lock_state().active, 0);
        wait_exits(&monitor, 1);
        let monitor = self::monitor();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = monitor.acquire();
            panic!("fake inference panic");
        }));
        assert!(result.is_err());
        assert_eq!(monitor.0.lock_state().active, 0);
        wait_exits(&monitor, 1);
    }

    #[test]
    fn gpu_pressure_query_failure_disables_sampling_without_retry_or_new_worker() {
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let (sent, received) = std::sync::mpsc::channel();
        let monitor = PressureMonitor::new(
            move || {
                observed.fetch_add(1, Ordering::SeqCst);
                sent.send(()).unwrap();
                Err("fake DXGI failure".into())
            },
            Duration::from_millis(10),
            Duration::from_millis(40),
            || {},
        );
        let guard = monitor.acquire();
        received.recv_timeout(Duration::from_secs(3)).unwrap();
        drop(guard);
        wait_exits(&monitor, 1);
        let guard = monitor.acquire();
        assert_eq!(monitor.0.lock_state().worker, Worker::Disabled);
        drop(guard);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(monitor.0.lock_state().starts, 1);
    }

    #[test]
    fn gpu_pressure_sampler_panic_disables_monitor_and_poison_never_panics_inference_guards() {
        // Match existing catch_unwind fixtures: leave the process-wide panic
        // hook alone. The product log hook is installed by run(), not lib tests.
        for poison in [false, true] {
            let owner = Arc::new(OnceLock::<std::sync::Weak<Inner>>::new());
            let sample_owner = owner.clone();
            let calls = Arc::new(AtomicUsize::new(0));
            let sampled = calls.clone();
            let notifications = Arc::new(AtomicUsize::new(0));
            let notified = notifications.clone();
            let monitor = PressureMonitor::new(
                move || {
                    sampled.fetch_add(1, Ordering::SeqCst);
                    let inner = sample_owner.get().unwrap().upgrade().unwrap();
                    let _held = poison.then(|| inner.lock_state());
                    panic!("GPU pressure sample fixture unwind");
                },
                Duration::from_millis(10),
                Duration::from_millis(40),
                move || {
                    notified.fetch_add(1, Ordering::SeqCst);
                },
            );
            assert!(owner.set(Arc::downgrade(&monitor.0)).is_ok());
            // Exercise cleanup of an already-published pressure flag as well.
            monitor.0.pressured.store(true, Ordering::Release);
            let inference = monitor.acquire();
            wait_returned(&monitor);
            assert_eq!(monitor.0.state.is_poisoned(), poison);
            assert_eq!(monitor.0.lock_state().worker, Worker::Disabled);
            assert!(!monitor.0.pressured.load(Ordering::Acquire));
            assert_eq!(notifications.load(Ordering::SeqCst), 0);
            let inference_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let overlapping = monitor.acquire();
                drop(inference);
                drop(overlapping);
                let restarted = monitor.acquire();
                drop(restarted);
            }));
            assert!(
                inference_result.is_ok(),
                "monitor failure escaped into inference"
            );
            let state = monitor.0.lock_state();
            assert_eq!((state.active, state.starts, state.exits), (0, 1, 1));
            assert_eq!(state.worker, Worker::Disabled);
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn gpu_pressure_repaint_callback_panic_clears_published_pressure_without_retry() {
        let calls = Arc::new(AtomicUsize::new(0));
        let notified = calls.clone();
        let monitor = PressureMonitor::new(
            || Ok(memory(950, 0)),
            Duration::from_millis(10),
            Duration::from_millis(40),
            move || {
                notified.fetch_add(1, Ordering::SeqCst);
                panic!("GPU pressure callback fixture unwind");
            },
        );
        let inference = monitor.acquire();
        wait_returned(&monitor);
        assert_eq!(monitor.0.lock_state().worker, Worker::Disabled);
        assert!(!monitor.0.pressured.load(Ordering::Acquire));
        drop(inference);
        drop(monitor.acquire());
        let state = monitor.0.lock_state();
        assert_eq!((state.active, state.starts, state.exits), (0, 1, 1));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn gpu_pressure_worker_preserves_baseline_when_guard_resumes_during_grace() {
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let (sampled, samples) = std::sync::mpsc::channel();
        let (changed, changes) = std::sync::mpsc::channel();
        let monitor = PressureMonitor::new(
            move || {
                let index = observed.fetch_add(1, Ordering::SeqCst);
                sampled.send(index).unwrap();
                Ok(memory(0, if index == 0 { 0 } else { 1 << 30 }))
            },
            Duration::from_millis(20),
            Duration::from_millis(200),
            move || {
                let _ = changed.send(());
            },
        );
        let first = monitor.acquire();
        assert_eq!(samples.recv_timeout(Duration::from_secs(3)).unwrap(), 0);
        drop(first);
        let resumed = monitor.acquire();
        changes.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(monitor.0.pressured.load(Ordering::Acquire));
        assert_eq!(monitor.0.lock_state().starts, 1);
        drop(resumed);
        wait_exits(&monitor, 1);
        changes.recv_timeout(Duration::from_secs(3)).unwrap();
    }

    #[test]
    fn gpu_pressure_notice_fits_a_narrow_window_without_wrapping() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut width = 0.0;
        for _ in 0..2 {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                let galley = ui.painter().layout_no_wrap(
                    PRESSURE_NOTICE.to_owned(),
                    egui::FontId::proportional(18.0),
                    egui::Color32::WHITE,
                );
                width = galley.size().x;
            })
            .drop_without_applying_deltas();
        }
        // Same font and 16 pt side padding as the feedback toast drawer.
        assert!(width > 0.0 && width + 32.0 <= 640.0, "{width}");
    }

    #[test]
    fn gpu_pressure_warning_toast_is_once_per_process_mark_across_apps_and_reentry() {
        with_test_notice(|| {
            let ctx = egui::Context::default();
            let mut first = crate::app::final_prepare::tests::app(&ctx);
            first.settings.fullscreen_processing_status_visible = false;
            with_test_pressure(false, || first.poll_gpu_pressure_notice());
            assert!(first.feedback_toasts_for_test.is_empty());
            with_test_pressure(true, || {
                first.poll_gpu_pressure_notice();
                first.poll_gpu_pressure_notice();
            });
            with_test_pressure(false, || first.poll_gpu_pressure_notice());
            with_test_pressure(true, || first.poll_gpu_pressure_notice());
            assert_eq!(
                first.feedback_toasts_for_test,
                vec![(
                    PRESSURE_NOTICE.to_owned(),
                    crate::feedback::FeedbackKind::Warning
                )]
            );
            drop(first); // App fixtures own the shared data-dir lock.
            let mut second = crate::app::final_prepare::tests::app(&ctx);
            with_test_pressure(true, || second.poll_gpu_pressure_notice());
            assert!(second.feedback_toasts_for_test.is_empty());
        });
    }
}
