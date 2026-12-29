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
pub struct UseTracker {
    #[cfg(test)]
    started: std::sync::atomic::AtomicUsize,
    state: Mutex<State>,
    changed: Condvar,
}
#[must_use]
pub struct UseLease(Arc<UseTracker>);
#[must_use]
pub struct JobHold(Arc<UseTracker>);
impl Drop for JobHold {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.holds -= 1;
        if state.holds == 0 && state.active == 0 && state.last_end.is_none() {
            state.early = false;
        }
        self.0.changed.notify_one();
    }
}
impl Drop for UseLease {
    fn drop(&mut self) {
        self.0.end(Instant::now());
    }
}
impl UseTracker {
    pub fn hold(self: &Arc<Self>) -> JobHold {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).holds += 1;
        JobHold(Arc::clone(self))
    }
    #[cfg(test)]
    pub(crate) fn hold_count_for_test(&self) -> usize {
        self.state.lock().unwrap().holds
    }

    pub fn begin(self: &Arc<Self>) -> UseLease {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).active += 1;
        UseLease(Arc::clone(self))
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
        state.last_end = Some(state.last_end.map_or(now, |last_end| last_end.max(now)));
        self.changed.notify_one();
    }
    pub(crate) fn wake(&self) {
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
pub(crate) fn start<T: Send + Sync + 'static>(
    owner: Weak<T>,
    tracker: Arc<UseTracker>,
    thread_name: &str,
    log_prefix: &str,
    release: impl Fn(&T, &'static str) -> bool + Send + 'static,
) {
    #[cfg(test)]
    tracker
        .started
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let Err(error) = std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || run(owner, tracker, release, Instant::now, || {}))
    {
        crate::logger::log(format!(
            "{log_prefix} idle release thread spawn failed: {error}"
        ));
    }
}
fn run<T>(
    owner: Weak<T>,
    tracker: Arc<UseTracker>,
    release: impl Fn(&T, &'static str) -> bool,
    clock: impl Fn() -> Instant,
    mut before_wait: impl FnMut(),
) {
    loop {
        let reason = {
            let mut state = tracker.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if owner.strong_count() == 0 {
                    return;
                }
                let now = clock();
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
        release_once(owner.as_ref(), &tracker, reason, &release, &clock);
        // The last owner may wake this tracker from Drop.
        drop(owner);
    }
}

fn release_once<T>(
    owner: &T,
    tracker: &UseTracker,
    reason: &'static str,
    release: impl FnOnce(&T, &'static str) -> bool,
    now: impl FnOnce() -> Instant,
) {
    if release(owner, reason) {
        let mut state = tracker.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.active == 0 && state.holds == 0 && state.last_end.is_none() {
            state.last_end = Some(now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_1308_sleeping_thread_keeps_neither_owner_nor_runtime_alive() {
        let runtime = Arc::new(crate::ai::runtime::AiRuntime::empty_for_test());
        let runtime_weak = Arc::downgrade(&runtime);
        let owner = crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime);
        let weak = Arc::downgrade(&owner);
        let tracker = owner.trt_worker_lifecycle().ai_use_tracker();
        let thread_tracker = Arc::clone(&tracker);
        let thread_owner = weak.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            run(
                thread_owner,
                thread_tracker,
                |_, _| false,
                Instant::now,
                || {
                    let _ = tx.send(());
                },
            )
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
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
        let tracker = Arc::new(UseTracker::default());
        drop(tracker.begin());
        assert!(tracker.consume_release_for_test());
        let hold = tracker.hold();
        assert!(tracker.still_idle());
        drop(hold);
        assert!(tracker.still_idle());
        assert!(!tracker.consume_release_for_test());
    }
}

#[cfg(test)]
mod video_tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::mpsc;

    #[test]
    fn video_idle_1311_overlapping_and_consecutive_uses() {
        let tracker = Arc::new(UseTracker::default());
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
        let end = now + IDLE;
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), end),
            Decision::Sleep(Some(end + IDLE))
        );
        let Decision::Release(reason) = decide(&mut tracker.state.lock().unwrap(), end + IDLE)
        else {
            panic!("release due");
        };
        let calls = Cell::new(0);
        release_once(
            &(),
            &tracker,
            reason,
            |_, _| {
                calls.set(calls.get() + 1);
                false
            },
            || end + IDLE,
        );
        assert_eq!(calls.get(), 1);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), end + IDLE),
            Decision::Sleep(None)
        );

        drop(tracker.begin());
        let end = end + IDLE;
        tracker.state.lock().unwrap().last_end = Some(end);
        let next = tracker.begin();
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), end + IDLE),
            Decision::Sleep(None)
        );
        drop(next);
        let end = end + IDLE;
        tracker.state.lock().unwrap().last_end = Some(end);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), end),
            Decision::Sleep(Some(end + IDLE))
        );
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), end + IDLE),
            Decision::Release("idle_5min")
        );
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), end + IDLE),
            Decision::Sleep(None)
        );
    }

    #[test]
    fn video_idle_1311_late_return_never_moves_the_deadline_back() {
        let tracker = UseTracker::default();
        tracker.state.lock().unwrap().active = 2;
        let earlier = Instant::now();
        let later = earlier + Duration::from_secs(1);
        tracker.end(later);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), later),
            Decision::Sleep(None)
        );
        tracker.end(earlier);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), earlier + IDLE),
            Decision::Sleep(Some(later + IDLE))
        );
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), later + IDLE),
            Decision::Release("idle_5min")
        );
    }

    #[test]
    fn video_idle_1311_retries_only_while_surfaces_remain() {
        let tracker = Arc::new(UseTracker::default());
        let now = Instant::now();
        drop(tracker.begin());
        tracker.state.lock().unwrap().last_end = Some(now);
        let calls = Cell::new(0);
        let release = |_: &(), reason| {
            assert_eq!(reason, "idle_5min");
            calls.set(calls.get() + 1);
            calls.get() == 1
        };
        for at in [now + IDLE, now + IDLE + IDLE] {
            let Decision::Release(reason) = decide(&mut tracker.state.lock().unwrap(), at) else {
                panic!("release due at {at:?}");
            };
            release_once(&(), &tracker, reason, &release, || at);
            if calls.get() == 1 {
                assert_eq!(
                    decide(&mut tracker.state.lock().unwrap(), at),
                    Decision::Sleep(Some(at + IDLE))
                );
            }
        }
        assert_eq!(calls.get(), 2);
        assert_eq!(
            decide(&mut tracker.state.lock().unwrap(), now + IDLE * 3),
            Decision::Sleep(None)
        );
    }

    #[test]
    fn video_idle_1311_new_use_during_release_or_retry_uses_last_return() {
        for return_before_completion in [true, false] {
            let tracker = Arc::new(UseTracker::default());
            let now = Instant::now();
            drop(tracker.begin());
            tracker.state.lock().unwrap().last_end = Some(now);
            let at = now + IDLE;
            let Decision::Release(reason) = decide(&mut tracker.state.lock().unwrap(), at) else {
                panic!("release due");
            };
            let release_end = at + Duration::from_secs(2);
            let ended = if return_before_completion {
                at + Duration::from_secs(1)
            } else {
                at + IDLE + Duration::from_secs(1)
            };
            let mut active = None;
            release_once(
                &(),
                &tracker,
                reason,
                |_, _| {
                    let lease = tracker.begin();
                    if return_before_completion {
                        drop(lease);
                        tracker.state.lock().unwrap().last_end = Some(ended);
                    } else {
                        active = Some(lease);
                    }
                    true
                },
                || release_end,
            );
            if !return_before_completion {
                assert_eq!(tracker.state.lock().unwrap().last_end, None);
                assert_eq!(
                    decide(&mut tracker.state.lock().unwrap(), at + IDLE),
                    Decision::Sleep(None)
                );
                drop(active.take());
                tracker.state.lock().unwrap().last_end = Some(ended);
            }
            assert_eq!(
                decide(&mut tracker.state.lock().unwrap(), ended.max(release_end)),
                Decision::Sleep(Some(ended + IDLE))
            );
            let due = ended + IDLE;
            let Decision::Release(reason) = decide(&mut tracker.state.lock().unwrap(), due) else {
                panic!("release due after last return");
            };
            release_once(&(), &tracker, reason, |_, _| true, || due);
            let next = tracker.begin();
            assert_eq!(
                decide(&mut tracker.state.lock().unwrap(), due + IDLE),
                Decision::Sleep(None)
            );
            drop(next);
            let ended = due + IDLE;
            tracker.state.lock().unwrap().last_end = Some(ended);
            assert_eq!(
                decide(&mut tracker.state.lock().unwrap(), ended),
                Decision::Sleep(Some(ended + IDLE))
            );
            assert_eq!(
                decide(&mut tracker.state.lock().unwrap(), ended + IDLE),
                Decision::Release("idle_5min")
            );
        }
    }

    #[test]
    fn video_idle_1311_ai_and_video_trackers_are_independent() {
        let ai = Arc::new(crate::ai::idle_release::AiUseTracker::default());
        let video = Arc::new(UseTracker::default());
        let ai_lease = ai.begin();
        drop(video.begin());
        assert!(video.consume_release_for_test());
        assert!(!ai.consume_release_for_test());
        let video_lease = video.begin();
        drop(ai_lease);
        assert!(ai.consume_release_for_test());
        assert!(!video.consume_release_for_test());
        drop(video_lease);
    }

    #[test]
    fn video_idle_1311_release_thread_can_drop_last_owner() {
        struct Owner(Arc<UseTracker>);
        impl Drop for Owner {
            fn drop(&mut self) {
                self.0.wake();
            }
        }
        let tracker = Arc::new(UseTracker::default());
        let owner = Arc::new(Owner(Arc::clone(&tracker)));
        let weak = Arc::downgrade(&owner);
        let thread_owner = weak.clone();
        let thread_tracker = Arc::clone(&tracker);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        drop(tracker.begin());
        let ended = Instant::now();
        tracker.state.lock().unwrap().last_end = Some(ended);
        let thread = std::thread::spawn(move || {
            run(
                thread_owner,
                thread_tracker,
                |_, _| {
                    entered_tx.send(()).unwrap();
                    resume_rx.recv().unwrap();
                    true
                },
                || ended + IDLE,
                || {},
            );
            done_tx.send(()).unwrap();
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(owner);
        resume_tx.send(()).unwrap();
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        thread.join().unwrap();
        assert!(weak.upgrade().is_none());
    }
}
