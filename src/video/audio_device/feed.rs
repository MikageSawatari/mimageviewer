//! Replaceable player source of a physical output. The callback holds only this feed.
use super::*;
use crate::video::audio_diagnostics::AudioDiagnostics;
use std::sync::atomic::Ordering;

pub(in crate::video) struct Source {
    request: Weak<AudioOutputRequest>,
    request_id: u64,
    diagnostics: Arc<AudioDiagnostics>,
    render: Box<dyn FnMut(&mut [f32]) + Send>,
}
impl Source {
    pub(in crate::video) fn new(
        request: &Arc<AudioOutputRequest>,
        diagnostics: Arc<AudioDiagnostics>,
        render: impl FnMut(&mut [f32]) + Send + 'static,
    ) -> Self {
        diagnostics.publish_request_id(request.id());
        Self {
            request: Arc::downgrade(request),
            request_id: request.id(),
            diagnostics,
            render: Box::new(render),
        }
    }
    pub(super) fn diagnostics(&self) -> &Arc<AudioDiagnostics> {
        &self.diagnostics
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        // Failed candidates are dropped before another attempt for the same request.
        let Some(stream_id) = self.diagnostics.stream_id() else {
            return;
        };
        event(
            "output_source_end",
            self.request_id,
            &[
                ("stream_id", stream_id.into()),
                (
                    "callback_count",
                    self.diagnostics
                        .callback_count
                        .load(Ordering::Acquire)
                        .into(),
                ),
                (
                    "device_error_count",
                    self.diagnostics
                        .device_error_count
                        .load(Ordering::Acquire)
                        .into(),
                ),
                (
                    "device_error_category",
                    crate::video::audio::device_error_category_label(
                        self.diagnostics
                            .device_error_category
                            .load(Ordering::Acquire),
                    )
                    .into(),
                ),
                (
                    "written_frames",
                    self.diagnostics
                        .exclusive_written_frames_total
                        .load(Ordering::Acquire)
                        .into(),
                ),
            ],
        );
    }
}

enum State {
    Source(Source),
    Silence,
    Ended,
}

pub(in crate::video) struct EndedSource(State);
impl EndedSource {
    pub(in crate::video) fn notify_lost(self, error: String, category: u64) {
        match self.0 {
            State::Source(source) => {
                source.diagnostics.record_device_error(category);
                if let Some(request) = source.request.upgrade() {
                    request.lost(OutputFailure::DeviceLost(error));
                }
            }
            State::Silence => crate::logger::log(format!("audio standby device lost: {error}")),
            State::Ended => {}
        }
    }
}

pub(in crate::video) struct Feed(Mutex<State>);
impl Feed {
    pub(in crate::video) fn new(source: Source) -> Self {
        Self(Mutex::new(State::Source(source)))
    }
    pub(super) fn silent() -> Self {
        Self(Mutex::new(State::Silence))
    }
    pub(in crate::video) fn render(&self, out: &mut [f32]) -> Option<Arc<AudioDiagnostics>> {
        match &mut *self.0.lock().unwrap() {
            State::Source(source) => {
                (source.render)(out);
                Some(source.diagnostics.clone())
            }
            State::Silence | State::Ended => {
                out.fill(0.0);
                None
            }
        }
    }
    // The token is captured with the samples, before calling the device API.
    pub(in crate::video) fn written(target: Option<Arc<AudioDiagnostics>>, frames: u32) {
        if let Some(diagnostics) = target {
            diagnostics
                .exclusive_written_frames_total
                .fetch_add(frames as u64, Ordering::Relaxed);
        }
    }
    pub(super) fn ended(&self) -> bool {
        // A render panic must retire this output, even before its loss callback runs.
        self.0
            .lock()
            .map_or(true, |state| matches!(*state, State::Ended))
    }
    pub(super) fn silence(&self) -> bool {
        let retired = {
            let Ok(mut state) = self.0.lock() else {
                return false;
            };
            if matches!(*state, State::Ended) {
                return false;
            }
            std::mem::replace(&mut *state, State::Silence)
        };
        drop(retired);
        true
    }
    pub(super) fn attach(&self, source: Source, stream_id: u64) -> bool {
        let mut state = match self.0.lock() {
            Ok(state) => state,
            Err(error) => {
                drop(error.into_inner());
                drop(source);
                return false;
            }
        };
        if matches!(*state, State::Silence) {
            source.diagnostics.publish_stream_id(stream_id);
            *state = State::Source(source);
            true
        } else {
            drop(state);
            drop(source);
            false
        }
    }
    pub(in crate::video) fn end(&self) -> EndedSource {
        let retired = {
            // Extract the failed source for the existing loss notification even
            // after a render panic. No further rendering uses a poisoned feed.
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::replace(&mut *state, State::Ended)
        };
        EndedSource(retired)
    }
    pub(in crate::video) fn lost(&self, error: String, category: u64) {
        self.end().notify_lost(error, category);
    }
}
