use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};
const IDLE: Duration = Duration::from_secs(300);
#[derive(Default)]
struct State {
    active: usize,
    holds: usize,
    last_end: Option<Instant>,
    early: bool,
}
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Sleep(Option<Instant>),
    Release(&'static str),
}
fn decide(state: &mut State, now: Instant) -> Decision {
    if state.active > 0 || state.holds > 0 || state.last_end.is_none() {
        return Decision::Sleep(None);
    }
    let deadline = state.last_end.unwrap() + IDLE;
    if !state.early && now < deadline {
        return Decision::Sleep(Some(deadline));
    }
    let reason = if state.early { "tray" } else { "idle_5min" };
    state.last_end = None;
    state.early = false;
    Decision::Release(reason)
}
#[derive(Default)]
pub struct AiUseTracker {
    #[cfg(test)]
    started: std::sync::atomic::AtomicUsize,
    state: Mutex<State>,
    changed: Condvar,
}
#[must_use]
pub struct AiUse(Arc<AiUseTracker>);
#[must_use]
pub struct AiJobHold(Arc<AiUseTracker>);
impl Drop for AiJobHold {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.holds -= 1;
        if state.holds == 0 && state.active == 0 && state.last_end.is_none() {
            state.early = false;
        }
        self.0.changed.notify_one();
    }
}
impl Drop for AiUse {
    fn drop(&mut self) {
        self.0.end(Instant::now());
    }
}
impl AiUseTracker {
    pub fn hold(self: &Arc<Self>) -> AiJobHold {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).holds += 1;
        AiJobHold(Arc::clone(self))
    }
    #[cfg(test)]
    pub(crate) fn hold_count_for_test(&self) -> usize {
        self.state.lock().unwrap().holds
    }

    pub fn begin(self: &Arc<Self>) -> AiUse {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).active += 1;
        AiUse(Arc::clone(self))
    }
    pub fn request_early_release(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.active == 0 && state.holds == 0 && state.last_end.is_none() {
            return;
        }
        state.early = true;
        self.changed.notify_one();
    }
    pub fn still_idle(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        // A hold started after the decision may reload its first item. Counting
        // it here would strand remaining resources with no last_end deadline.
        state.active == 0 && state.last_end.is_none()
    }
    fn end(&self, now: Instant) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active -= 1;
        state.last_end = Some(now);
        self.changed.notify_one();
    }
    pub(super) fn wake(&self) {
        let _state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.changed.notify_one();
    }
    #[cfg(test)]
    pub(crate) fn started_count_for_test(&self) -> usize {
        self.started.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(test)]
    pub(crate) fn early_requested_for_test(&self) -> bool {
        self.state.lock().unwrap().early
    }
    #[cfg(test)]
    pub(crate) fn active_count_for_test(&self) -> usize {
        self.state.lock().unwrap().active
    }
    #[cfg(test)]
    pub(crate) fn consume_release_for_test(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        let now = state.last_end.unwrap_or_else(Instant::now) + IDLE;
        matches!(decide(&mut state, now), Decision::Release(_))
    }
}
pub(super) fn start(owner: Weak<super::runtime::AiRuntimeInitOwner>, tracker: Arc<AiUseTracker>) {
    #[cfg(test)]
    tracker
        .started
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let Err(error) = std::thread::Builder::new()
        .name("ai-idle-release".into())
        .spawn(move || run(owner, tracker, || {}))
    {
        crate::logger::log(format!("[AI] idle release thread spawn failed: {error}"));
    }
}
fn run(
    owner: Weak<super::runtime::AiRuntimeInitOwner>,
    tracker: Arc<AiUseTracker>,
    mut before_wait: impl FnMut(),
) {
    loop {
        let reason = {
            let mut state = tracker.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if owner.strong_count() == 0 {
                    return;
                }
                let now = Instant::now();
                match decide(&mut state, now) {
                    Decision::Release(reason) => break reason,
                    Decision::Sleep(None) => {
                        before_wait();
                        state = tracker
                            .changed
                            .wait(state)
                            .unwrap_or_else(|e| e.into_inner());
                    }
                    Decision::Sleep(Some(deadline)) => {
                        before_wait();
                        state = tracker
                            .changed
                            .wait_timeout(state, deadline.saturating_duration_since(now))
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                    }
                }
            }
        };
        let Some(owner) = owner.upgrade() else {
            return;
        };
        let (models, external, trt_worker) = owner.release_idle_resources();
        if !models.is_empty() || external > 0 || trt_worker {
            crate::logger::log(format!(
                "[AI] idle release: reason={reason} models={models:?} external={external} trt_worker={trt_worker}"
            ));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_1308_sleeping_thread_keeps_neither_owner_nor_runtime_alive() {
        let runtime = Arc::new(super::super::runtime::AiRuntime::empty_for_test());
        let runtime_weak = Arc::downgrade(&runtime);
        let owner = super::super::runtime::AiRuntimeInitOwner::ready_for_test(runtime);
        let weak = Arc::downgrade(&owner);
        let tracker = owner.trt_worker_lifecycle().ai_use_tracker();
        let thread_tracker = Arc::clone(&tracker);
        let thread_owner = weak.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            run(thread_owner, thread_tracker, || {
                let _ = tx.send(());
            })
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(tracker.state.lock().unwrap());
        drop(owner);
        assert!(weak.upgrade().is_none());
        assert!(runtime_weak.upgrade().is_none());
        thread.join().unwrap();
    }
    #[test]
    fn idle_1308_deadline_exact_and_before_then_sleep() {
        let now = Instant::now();
        let mut state = State {
            last_end: Some(now),
            ..State::default()
        };
        assert_eq!(
            decide(&mut state, now + IDLE - Duration::from_nanos(1)),
            Decision::Sleep(Some(now + IDLE))
        );
        assert_eq!(
            decide(&mut state, now + IDLE),
            Decision::Release("idle_5min")
        );
        assert_eq!(decide(&mut state, now + IDLE), Decision::Sleep(None));
    }
    #[test]
    fn idle_1308_overlapping_uses_count_from_last_return() {
        let tracker = Arc::new(AiUseTracker::default());
        let now = Instant::now();
        let first = tracker.begin();
        let second = tracker.begin();
        drop(first);
        tracker.state.lock().unwrap().last_end = Some(now);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), now + IDLE),
            Decision::Sleep(None)
        );
        drop(second);
        tracker.state.lock().unwrap().last_end = Some(now + IDLE);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), now + IDLE),
            Decision::Sleep(Some(now + IDLE + IDLE))
        );
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), now + IDLE + IDLE),
            Decision::Release("idle_5min")
        );
    }
    #[test]
    fn idle_1308_tray_waits_for_last_return() {
        let tracker = Arc::new(AiUseTracker::default());
        let first = tracker.begin();
        let second = tracker.begin();
        tracker.request_early_release();
        drop(first);
        assert!(!tracker.consume_release_for_test());
        drop(second);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), Instant::now()),
            Decision::Release("tray")
        );
        assert!(tracker.still_idle());
    }
    #[test]
    fn idle_1308_unused_and_released_tray_does_not_affect_next_use() {
        let tracker = Arc::new(AiUseTracker::default());
        for _ in 0..2 {
            tracker.request_early_release();
            assert!(!tracker.state.lock().unwrap().early);
            drop(tracker.begin());
            let end = tracker.state.lock().unwrap().last_end.unwrap();
            assert_eq!(
                decide(&mut tracker.state.lock().unwrap(), end),
                Decision::Sleep(Some(end + IDLE))
            );
            assert_eq!(
                decide(&mut tracker.state.lock().unwrap(), end + IDLE),
                Decision::Release("idle_5min")
            );
        }
    }
    #[test]
    fn idle_1308_new_external_or_worker_use_invalidates_old_decision() {
        let tracker = Arc::new(AiUseTracker::default());
        for _ in 0..2 {
            drop(tracker.begin());
            assert!(tracker.consume_release_for_test());
            assert!(tracker.still_idle());
            drop(tracker.begin());
            assert!(!tracker.still_idle());
        }
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;
    #[test]
    fn idle_1308_hold_blocks_due_release_without_extending_deadline() {
        let tracker = Arc::new(AiUseTracker::default());
        drop(tracker.begin());
        let ended = tracker.state.lock().unwrap().last_end.unwrap();
        let hold = tracker.hold();
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), ended + IDLE),
            Decision::Sleep(None)
        );
        drop(hold);
        assert_eq!(tracker.state.lock().unwrap().last_end, Some(ended));
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), ended + IDLE),
            Decision::Release("idle_5min")
        );
    }
    #[test]
    fn idle_1308_hold_uses_last_inference_end_not_job_end() {
        let tracker = Arc::new(AiUseTracker::default());
        let hold = tracker.hold();
        drop(tracker.begin());
        let ended = tracker.state.lock().unwrap().last_end.unwrap();
        drop(hold);
        assert_eq!(tracker.state.lock().unwrap().last_end, Some(ended));
        assert_eq!(
            decide(
                &mut tracker.state.lock().unwrap(),
                ended + IDLE - Duration::from_nanos(1)
            ),
            Decision::Sleep(Some(ended + IDLE))
        );
    }
    #[test]
    fn idle_1308_tray_during_overlapping_holds_releases_once_after_last_hold() {
        let tracker = Arc::new(AiUseTracker::default());
        drop(tracker.begin());
        let first = tracker.hold();
        let last = tracker.hold();
        tracker.request_early_release();
        drop(first);
        assert!(!tracker.consume_release_for_test());
        drop(last);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), Instant::now()),
            Decision::Release("tray")
        );
        assert!(!tracker.consume_release_for_test());
    }
    #[test]
    fn idle_1308_unused_holds_clear_tray_without_marking_ai_used() {
        let tracker = Arc::new(AiUseTracker::default());
        let hold = tracker.hold();
        tracker.request_early_release();
        assert!(tracker.early_requested_for_test());
        drop(hold);
        assert!(!tracker.early_requested_for_test());
        assert!(!tracker.consume_release_for_test());
        drop(tracker.begin());
        let ended = tracker.state.lock().unwrap().last_end.unwrap();
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), ended),
            Decision::Sleep(Some(ended + IDLE))
        );
    }
    #[test]
    fn idle_1308_hold_started_after_decision_does_not_stop_remaining_release() {
        let tracker = Arc::new(AiUseTracker::default());
        drop(tracker.begin());
        assert!(tracker.consume_release_for_test());
        let hold = tracker.hold();
        assert!(tracker.still_idle());
        drop(hold);
        assert!(tracker.still_idle());
        assert!(!tracker.consume_release_for_test());
    }
}
