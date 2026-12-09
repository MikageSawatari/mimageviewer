//! One fixed per-output budget for obtaining a desktop-image frame.
//! Empty/pointer-only frames are owned frames too: release before waiting again.
use std::time::Duration;

pub(super) const OUTPUT_DEADLINE: Duration = Duration::from_millis(1000);
const MAX_WAIT_MS: u32 = 250;

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct WaitStats {
    pub waits: u64,
    pub empty_frames: u64,
    pub timeouts: u64,
}

pub(super) enum Acquisition<F> {
    Frame { last_present_time: i64, frame: F },
    Timeout,
}

pub(super) trait Source {
    /// A guard that releases on unwinding or after a subsequent read failure.
    type Frame;
    fn elapsed(&mut self) -> Duration;
    fn acquire(&mut self, wait_ms: u32) -> Result<Acquisition<Self::Frame>, String>;
    fn release(&mut self, frame: Self::Frame) -> Result<(), String>;
}

fn remaining_wait(elapsed: Duration) -> Result<u32, String> {
    let remaining = OUTPUT_DEADLINE
        .checked_sub(elapsed)
        .filter(|remaining| !remaining.is_zero())
        .ok_or_else(|| "Timed out waiting for a desktop-image capture frame".to_owned())?;
    // Integer milliseconds must not extend the one deadline. The last fraction
    // of a millisecond is a nonblocking acquire, followed by another clock check.
    Ok(remaining.as_millis().min(u128::from(MAX_WAIT_MS)) as u32)
}

/// Only returns a guard for LastPresentTime != 0 within the fixed budget.
/// No fallback, duplication recreation, or new deadline after timeout/empty input.
/// The caller supplies the request predicate (not just a preparation generation)
/// independently from the replaceable DXGI source, before/after every wait.
pub(super) fn wait_for_desktop<S: Source>(
    source: &mut S,
    stats: &mut WaitStats,
    ensure_current: &dyn Fn() -> Result<(), String>,
) -> Result<S::Frame, String> {
    loop {
        ensure_current()?;
        let wait_ms = remaining_wait(source.elapsed())?;
        stats.waits += 1;
        match source.acquire(wait_ms)? {
            Acquisition::Timeout => stats.timeouts += 1,
            Acquisition::Frame {
                last_present_time,
                frame,
            } => {
                if last_present_time == 0 {
                    stats.empty_frames += 1;
                }
                // Cancellation/deadline can occur during AcquireNextFrame.
                // Even then the newly acquired frame must be released once.
                let current =
                    ensure_current().and_then(|()| remaining_wait(source.elapsed()).map(|_| ()));
                if let Err(error) = current {
                    let _ = source.release(frame);
                    return Err(error);
                }
                if last_present_time != 0 {
                    return Ok(frame);
                }
                source.release(frame)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
        rc::Rc,
    };

    enum Step {
        Frame {
            id: u8,
            at_ms: u64,
            present: i64,
            cancel: bool,
        },
        Timeout {
            at_ms: u64,
            cancel: bool,
        },
        Error(&'static str),
    }
    #[derive(Default)]
    struct Trace {
        held: Cell<bool>,
        released: RefCell<Vec<u8>>,
        read: RefCell<Vec<u8>>,
    }
    struct Guard {
        id: u8,
        trace: Rc<Trace>,
        held: bool,
    }
    impl Guard {
        fn release(&mut self) {
            assert!(self.held, "double release");
            self.held = false;
            assert!(self.trace.held.replace(false));
            self.trace.released.borrow_mut().push(self.id);
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            if self.held {
                self.release();
            }
        }
    }
    struct Fake {
        steps: VecDeque<Step>,
        now: Duration,
        cancelled: Rc<Cell<bool>>,
        trace: Rc<Trace>,
        waits: Vec<u32>,
        fail_release: bool,
    }
    impl Fake {
        fn new(steps: impl IntoIterator<Item = Step>) -> Self {
            Self {
                steps: steps.into_iter().collect(),
                now: Duration::ZERO,
                cancelled: Rc::default(),
                trace: Rc::default(),
                waits: vec![],
                fail_release: false,
            }
        }
        fn read_and_release(&mut self, frame: Guard, fail: bool) -> Result<u8, String> {
            self.trace.read.borrow_mut().push(frame.id);
            if fail {
                return Err("read failure".into());
            } // Guard's error-path Drop.
            let id = frame.id;
            self.release(frame)?;
            Ok(id)
        }
    }
    impl Source for Fake {
        type Frame = Guard;
        fn elapsed(&mut self) -> Duration {
            self.now
        }
        fn acquire(&mut self, wait_ms: u32) -> Result<Acquisition<Guard>, String> {
            assert!(!self.trace.held.get(), "next acquire before release");
            self.waits.push(wait_ms);
            match self.steps.pop_front().expect("unexpected acquire") {
                Step::Frame {
                    id,
                    at_ms,
                    present,
                    cancel,
                } => {
                    self.now = Duration::from_millis(at_ms);
                    self.cancelled.set(cancel);
                    self.trace.held.set(true);
                    Ok(Acquisition::Frame {
                        last_present_time: present,
                        frame: Guard {
                            id,
                            trace: self.trace.clone(),
                            held: true,
                        },
                    })
                }
                Step::Timeout { at_ms, cancel } => {
                    self.now = Duration::from_millis(at_ms);
                    self.cancelled.set(cancel);
                    Ok(Acquisition::Timeout)
                }
                Step::Error(error) => Err(error.into()),
            }
        }
        fn release(&mut self, mut frame: Guard) -> Result<(), String> {
            frame.release();
            if self.fail_release {
                Err("release failure".into())
            } else {
                Ok(())
            }
        }
    }
    fn wait(source: &mut Fake, stats: &mut WaitStats) -> Result<Guard, String> {
        let cancelled = source.cancelled.clone();
        wait_for_desktop(source, stats, &|| {
            if cancelled.get() {
                Err("cancelled".into())
            } else {
                Ok(())
            }
        })
    }
    fn frame(id: u8, at_ms: u64, present: i64) -> Step {
        Step::Frame {
            id,
            at_ms,
            present,
            cancel: false,
        }
    }
    fn timeout(at_ms: u64) -> Step {
        Step::Timeout {
            at_ms,
            cancel: false,
        }
    }

    #[test]
    fn empty_then_image_reads_only_the_image_and_releases_each_acquired_frame_once() {
        let mut source = Fake::new([frame(1, 1, 0), frame(2, 6, 42)]);
        let mut stats = WaitStats::default();
        let image = wait(&mut source, &mut stats).unwrap();
        assert_eq!(*source.trace.released.borrow(), [1]);
        assert_eq!(source.read_and_release(image, false).unwrap(), 2);
        assert_eq!(*source.trace.read.borrow(), [2]);
        assert_eq!(*source.trace.released.borrow(), [1, 2]);
        assert_eq!(
            stats,
            WaitStats {
                waits: 2,
                empty_frames: 1,
                timeouts: 0
            }
        );
    }

    #[test]
    fn empty_then_timeout_then_image_succeeds_without_restarting_the_budget() {
        let mut source = Fake::new([frame(1, 5, 0), timeout(255), frame(2, 260, 1)]);
        let mut stats = WaitStats::default();
        let image = wait(&mut source, &mut stats).unwrap();
        source.read_and_release(image, false).unwrap();
        assert_eq!(*source.trace.read.borrow(), [2]);
        assert_eq!(*source.trace.released.borrow(), [1, 2]);
        assert_eq!(
            stats,
            WaitStats {
                waits: 3,
                empty_frames: 1,
                timeouts: 1
            }
        );
    }

    #[test]
    fn only_empty_frames_or_timeouts_until_deadline_fail_without_reading_pixels() {
        for empty in [false, true] {
            let steps = (1..=4).map(|id| {
                if empty {
                    frame(id, id as u64 * 250, 0)
                } else {
                    timeout(id as u64 * 250)
                }
            });
            let mut source = Fake::new(steps);
            let mut stats = WaitStats::default();
            assert!(wait(&mut source, &mut stats).is_err());
            assert!(source.trace.read.borrow().is_empty());
            assert_eq!(
                *source.trace.released.borrow(),
                if empty { vec![1, 2, 3, 4] } else { vec![] }
            );
            assert_eq!(stats.waits, 4);
        }
    }

    #[test]
    fn cancellation_during_wait_releases_an_acquired_frame_and_does_not_wait_again() {
        for present in [None, Some(0), Some(1)] {
            let step = if let Some(present) = present {
                Step::Frame {
                    id: 1,
                    at_ms: 4,
                    present,
                    cancel: true,
                }
            } else {
                Step::Timeout {
                    at_ms: 250,
                    cancel: true,
                }
            };
            let mut source = Fake::new([step]);
            let mut stats = WaitStats::default();
            assert_eq!(
                wait(&mut source, &mut stats).err().as_deref(),
                Some("cancelled")
            );
            assert_eq!(stats.waits, 1);
            assert!(source.trace.read.borrow().is_empty());
            assert_eq!(
                *source.trace.released.borrow(),
                if present.is_some() { vec![1] } else { vec![] }
            );
        }
        let mut source = Fake::new([]);
        source.cancelled.set(true);
        let mut stats = WaitStats::default();
        assert_eq!(
            wait(&mut source, &mut stats).err().as_deref(),
            Some("cancelled")
        );
        assert_eq!(stats.waits, 0);
    }

    #[test]
    fn access_lost_is_immediate_and_does_not_reacquire_or_release_an_unacquired_frame() {
        let mut source = Fake::new([frame(1, 2, 0), Step::Error("ACCESS_LOST")]);
        let mut stats = WaitStats::default();
        assert_eq!(
            wait(&mut source, &mut stats).err().as_deref(),
            Some("ACCESS_LOST")
        );
        assert_eq!(stats.waits, 2);
        assert_eq!(*source.trace.released.borrow(), [1]);
        assert!(source.trace.read.borrow().is_empty());
    }

    #[test]
    fn remaining_budget_caps_each_wait_and_late_image_is_released_without_reading() {
        let mut source = Fake::new([timeout(850), frame(1, 1000, 7)]);
        let mut stats = WaitStats::default();
        assert!(wait(&mut source, &mut stats).is_err());
        assert_eq!(source.waits, [250, 150]);
        assert_eq!(*source.trace.released.borrow(), [1]);
        assert!(source.trace.read.borrow().is_empty());
        assert_eq!(remaining_wait(Duration::from_micros(999500)).unwrap(), 0);
    }

    #[test]
    fn read_failure_unwind_and_release_failure_never_release_twice() {
        let mut source = Fake::new([frame(1, 1, 1)]);
        let mut stats = WaitStats::default();
        let image = wait(&mut source, &mut stats).unwrap();
        assert!(source.read_and_release(image, true).is_err());
        assert_eq!(*source.trace.released.borrow(), [1]);
        let mut source = Fake::new([frame(1, 1, 1)]);
        let image = wait(&mut source, &mut WaitStats::default()).unwrap();
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let _held = image;
                panic!("read panic");
            }))
            .is_err()
        );
        assert_eq!(*source.trace.released.borrow(), [1]);
        let mut source = Fake::new([frame(1, 1, 0)]);
        source.fail_release = true;
        assert!(wait(&mut source, &mut WaitStats::default()).is_err());
        assert_eq!(*source.trace.released.borrow(), [1]);
        assert_eq!(source.waits.len(), 1);
    }
}
