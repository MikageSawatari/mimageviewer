//! A detached, single-reader lifetime, independent of logical paste cancellation.
use super::{
    board_state::PlaceRequest,
    notices::NoticeSource,
    prepare_worker::{PlacementMaterial, PreparationControl, PreparationToken},
    service::{BoardReply, Input},
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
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

pub(super) struct ClipboardRead {
    pub request: PlaceRequest,
    pub token: PreparationToken,
    pub result: Result<Option<PlacementMaterial>, String>,
}

#[derive(Clone)]
pub(super) struct Completion {
    pub request: PlaceRequest,
    pub token: PreparationToken,
    pub control: PreparationControl,
    pub reply: BoardReply,
    pub source: NoticeSource,
    pub history: Option<super::image_history::Request>,
}
impl Completion {
    pub fn finish(&self, result: Result<crate::clipboard_capture::data::RawClipboardData, String>) {
        let result = result.map(|bytes| {
            self.control
                .store_clipboard(self.request.id, bytes)
                .map(|material| material.with_history(self.history.clone()))
        });
        if !self.reply.enqueue(
            Input::ClipboardRead(ClipboardRead {
                request: self.request.clone(),
                token: self.token.clone(),
                result,
            })
            .with_notice_source(self.source),
        ) {
            self.control.release_clipboard(self.request.id);
        }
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
    /// Also used by fakes: completion always goes through the ordinary input FIFO.
    pub fn finish(self, result: Result<crate::clipboard_capture::data::RawClipboardData, String>) {
        self.completion.finish(result);
    }
    pub fn run(
        self,
        read: impl FnOnce() -> Result<crate::clipboard_capture::data::RawClipboardData, String>,
    ) {
        let timing = super::board_perf::Span::new(super::board_perf::Kind::ClipboardRead);
        let caught = catch_unwind(AssertUnwindSafe(|| {
            self.completion.token.ensure_current()?;
            read()
        }));
        let outcome = match &caught {
            Ok(Ok(_)) => "ok",
            Ok(Err(_)) => "error",
            Err(_) => "panic",
        };
        let result = caught.unwrap_or_else(|_| Err("clipboard read panicked".into()));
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
                .name("ref-board-clipboard".into())
                .spawn(body)
                .map(|_detached| ())
        });
    }
    /// Replace only thread creation in tests. On failure the spawner drops the
    /// body (and its permit); this common branch still sends the terminal input.
    pub fn spawn_with(self, spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>) {
        let failure = self.completion.clone();
        if let Err(error) = spawn(Box::new(move || {
            self.run(|| {
                #[cfg(windows)]
                {
                    crate::clipboard_capture::read_board_image_once()
                }
                #[cfg(not(windows))]
                {
                    Err("clipboard reading requires Windows".into())
                }
            });
        })) {
            failure.finish(Err(format!("clipboard reader startup: {error}")));
        }
    }
}
