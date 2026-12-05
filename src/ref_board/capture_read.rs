//! A single native acquisition lifetime. Cancellation invalidates its result,
//! while its permit remains held until the worker actually exits.
use super::{
    board_state::RequestId, capture_pixels::Desktop, prepare_worker::PreparationToken,
    service::BoardReply,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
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
pub(super) struct Completion {
    pub id: RequestId,
    pub token: PreparationToken,
    pub reply: BoardReply,
    pub menu: bool,
    pub source: super::notices::NoticeSource,
    pub started: Option<Instant>,
}
impl Completion {
    /// Only a current completion enters the ordinary FIFO. The reply is Weak;
    /// neither a canceled read nor an exited board retains the desktop pixels.
    pub fn finish(&self, result: Result<Arc<Desktop>, String>) -> bool {
        if self.token.ensure_current().is_err()
            || (!self.menu && !self.token.capture_is_current(self.id))
        {
            // A menu owns a modal even while acquisition is outstanding. Send
            // its terminal receipt so cancellation cannot strand that owner.
            return self.menu
                && self.reply.enqueue(super::service::Input::Event(
                    super::board_state::Event::MenuClosed(super::board_state::MenuOwner::Hotkey),
                ));
        }
        self.reply
            .capture_read(self.id, self.menu, self.started, self.source, result)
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
    pub fn run(self, read: impl FnOnce(&PreparationToken) -> Result<Arc<Desktop>, String>) {
        let timing = super::board_perf::Span::new(super::board_perf::Kind::CaptureAcquire);
        let caught = catch_unwind(AssertUnwindSafe(|| {
            self.completion.token.ensure_current()?;
            if !self.completion.menu
                && !self.completion.token.capture_is_current(self.completion.id)
            {
                return Err("capture request invalidated".into());
            }
            read(&self.completion.token)
        }));
        let outcome = match &caught {
            Ok(Ok(_)) => "ok",
            Ok(Err(_)) => "error",
            Err(_) => "panic",
        };
        let result = caught.unwrap_or_else(|_| Err("screen acquisition panicked".into()));
        timing.finish(|| vec![("result", outcome.into())]);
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
            menu: false,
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
}
