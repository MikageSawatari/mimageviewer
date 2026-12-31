//! A single native acquisition lifetime. Cancellation invalidates its result,
//! while its permit remains held until the worker actually exits.
use super::{
    board_state::RequestId, capture_pixels::Desktop, prepare_worker::PreparationToken,
    service::BoardReply,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

#[derive(Default)]
pub(super) struct ReadGate(Arc<AtomicBool>);
pub(super) struct ReadPermit(Arc<AtomicBool>);
impl ReadGate {
    pub fn acquire(&self) -> Option<ReadPermit> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| ReadPermit(self.0.clone()))
    }
}
impl Drop for ReadPermit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
pub(super) enum ReadScope {
    Capture,
    /// The MenuSession is the sole strong owner. A worker must never keep the
    /// menu alive, including while a native AcquireNextFrame call is blocked.
    Menu(Weak<()>),
}

#[derive(Clone)]
pub(super) struct Completion {
    pub id: RequestId,
    pub token: PreparationToken,
    pub reply: BoardReply,
    pub scope: ReadScope,
    pub source: super::notices::NoticeSource,
    pub started: Option<Instant>,
}
impl Completion {
    pub fn is_menu(&self) -> bool {
        matches!(self.scope, ReadScope::Menu(_))
    }

    /// Used throughout native acquisition and at completion. Generation alone
    /// does not invalidate a released capture reservation or a closed menu.
    pub fn ensure_current(&self) -> Result<(), String> {
        self.token.ensure_current()?;
        let current = match &self.scope {
            ReadScope::Capture => self.token.capture_is_current(self.id),
            ReadScope::Menu(lifetime) => lifetime.upgrade().is_some(),
        };
        current
            .then_some(())
            .ok_or_else(|| "capture request invalidated".into())
    }

    /// Only a current completion enters the ordinary FIFO. The reply is Weak;
    /// neither a canceled read nor an exited board retains the desktop pixels.
    pub fn finish(&self, result: Result<Arc<Desktop>, String>) -> bool {
        if self.ensure_current().is_err() {
            // Retire only this acquisition. A canceled worker may finish while
            // a newer menu already owns the modal.
            return self.is_menu()
                && self
                    .reply
                    .enqueue(super::service::Input::MenuReadClosed(self.id));
        }
        self.reply
            .capture_read(self.id, self.is_menu(), self.started, self.source, result)
    }
}

pub(super) struct ReadJob {
    pub completion: Completion,
    _permit: ReadPermit,
}
impl ReadJob {
    pub fn new(completion: Completion, permit: ReadPermit) -> Self {
        Self {
            completion,
            _permit: permit,
        }
    }
    /// Fakes use the same completion boundary without invoking native capture.
    pub fn finish(self, result: Result<Arc<Desktop>, String>) -> bool {
        self.completion.finish(result)
    }
    pub fn run(
        self,
        read: impl FnOnce(&dyn Fn() -> Result<(), String>) -> Result<Arc<Desktop>, String>,
    ) {
        let timing = super::board_perf::Span::new(super::board_perf::Kind::CaptureAcquire);
        let caught = catch_unwind(AssertUnwindSafe(|| {
            let ensure_current = || self.completion.ensure_current();
            ensure_current()?;
            read(&ensure_current)
        }));
        let outcome = match &caught {
            Ok(Ok(_)) => "ok",
            Ok(Err(_)) => "error",
            Err(_) => "panic",
        };
        let result = caught.unwrap_or_else(|_| Err("screen acquisition panicked".into()));
        timing.finish(|| {
            vec![(
                "result",
                crate::perf_value!(if outcome == "ok" {
                    crate::safe_format!("ok")
                } else {
                    crate::safe_format!("{outcome}")
                }),
            )]
        });
        self.finish(result);
    }
    pub fn spawn(self) {
        self.spawn_with(|body| {
            std::thread::Builder::new()
                .name("ref-board-capture".into())
                .spawn(body)
                .map(|_detached| ())
        });
    }
    /// A failed spawner drops the body and permit, then uses the same terminal
    /// completion path. Logical cancellation never releases an active permit.
    pub fn spawn_with(self, spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>) {
        let failure = self.completion.clone();
        if let Err(error) = spawn(Box::new(move || {
            #[cfg(windows)]
            self.run(super::capture_acquire::acquire);
            #[cfg(not(windows))]
            self.run(|_| Err("screen acquisition is only available on Windows".into()));
        })) {
            failure.finish(Err(format!("screen reader startup: {error}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_board::{prepare_worker::PreparationControl, service::RefBoardService};

    fn completion(control: &PreparationControl) -> Completion {
        // The board has already exited. The weak reply cannot start native UI.
        Completion {
            id: RequestId(1),
            token: control.token(),
            reply: RefBoardService::inert().reply(),
            scope: ReadScope::Capture,
            source: super::super::notices::NoticeSource::Board,
            started: None,
        }
    }

    #[test]
    fn canceled_capture_retains_permit_until_worker_body_exits() {
        let control = PreparationControl::default();
        let gate = ReadGate::default();
        let job = ReadJob::new(completion(&control), gate.acquire().unwrap());
        control.cancel(false);
        assert!(gate.acquire().is_none());
        job.run(|_| panic!("canceled acquisition must not start"));
        assert!(gate.acquire().is_some());
    }

    #[test]
    fn stale_completion_drops_pixels_and_does_not_notify() {
        let control = PreparationControl::default();
        let completion = completion(&control);
        let pixels = Arc::new(Desktop {
            outputs: Vec::new(),
        });
        let weak = Arc::downgrade(&pixels);
        control.cancel(false);
        assert!(!completion.finish(Ok(pixels)));
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn capture_spawn_failure_drops_body_and_its_permit() {
        let control = PreparationControl::default();
        let gate = ReadGate::default();
        let job = ReadJob::new(completion(&control), gate.acquire().unwrap());
        job.spawn_with(|body| {
            assert!(gate.acquire().is_none());
            drop(body);
            Err(std::io::Error::other("fake spawn failure"))
        });
        assert!(gate.acquire().is_some());
    }

    #[test]
    fn released_capture_request_stops_before_read_without_canceling_a_new_reservation() {
        let control = PreparationControl::default();
        assert!(control.begin_capture(RequestId(1), |_| {}));
        let completion = completion(&control);
        control.release_clipboard(RequestId(1));
        assert!(control.begin_capture(RequestId(2), |_| {}));
        let token = control.token();
        let gate = ReadGate::default();
        let job = ReadJob::new(completion, gate.acquire().unwrap());
        assert!(gate.acquire().is_none());
        let entered = std::cell::Cell::new(false);
        job.run(|_| {
            entered.set(true);
            Err("unexpected read".into())
        });
        assert!(!entered.get());
        assert!(token.ensure_current().is_ok());
        assert!(token.capture_is_current(RequestId(2)));
        assert!(gate.acquire().is_some());
    }

    #[test]
    fn closed_menu_request_stops_before_read_without_canceling_an_existing_reservation() {
        let control = PreparationControl::default();
        assert!(control.begin_capture(RequestId(2), |_| {}));
        let mut completion = completion(&control);
        let lifetime = Arc::new(());
        completion.scope = ReadScope::Menu(Arc::downgrade(&lifetime));
        assert!(completion.ensure_current().is_ok());
        drop(lifetime);
        let next_menu = Arc::new(());
        let mut next = completion.clone();
        next.id = RequestId(3);
        next.scope = ReadScope::Menu(Arc::downgrade(&next_menu));
        assert!(next.ensure_current().is_ok());
        assert!(completion.ensure_current().is_err());
        let gate = ReadGate::default();
        let job = ReadJob::new(completion, gate.acquire().unwrap());
        assert!(gate.acquire().is_none());
        let entered = std::cell::Cell::new(false);
        job.run(|_| {
            entered.set(true);
            Err("unexpected read".into())
        });
        assert!(!entered.get());
        assert!(control.token().capture_is_current(RequestId(2)));
        assert!(next.ensure_current().is_ok());
        assert!(gate.acquire().is_some());
    }
}
