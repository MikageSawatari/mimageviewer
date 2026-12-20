//! Process-lifetime probes with read-only results. Reading never starts or waits
//! for work. V6 also requests the target probe when an installed pack needs an
//! execution target; callers must explicitly request that work.
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct DisplayProbe<T> {
    value: OnceLock<Result<T, String>>,
    in_flight: AtomicBool,
}

impl<T: Send + Sync + 'static> DisplayProbe<T> {
    pub(crate) const fn new() -> Self {
        Self {
            value: OnceLock::new(),
            in_flight: AtomicBool::new(false),
        }
    }

    pub(crate) fn get(&self) -> Option<&Result<T, String>> {
        self.value.get()
    }

    pub(crate) fn request(
        &'static self,
        name: &str,
        ctx: &egui::Context,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        if self.value.get().is_some()
            || self
                .in_flight
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }
        // A completed worker may have published between the first read and CAS.
        if self.value.get().is_some() {
            self.in_flight.store(false, Ordering::Release);
            return;
        }
        let repaint = ctx.clone();
        let probe_name = name.to_owned();
        if let Err(error) = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let started = std::time::Instant::now();
                let result = work();
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "ai",
                        "gpu_display_probe",
                        None,
                        0,
                        &[
                            ("probe", serde_json::json!(probe_name)),
                            (
                                "ms",
                                serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                            ),
                            ("success", serde_json::json!(result.is_ok())),
                        ],
                    );
                }
                if let Err(reason) = &result {
                    crate::logger::log(format!("[AI] GPU display probe failed: {reason}"));
                }
                let _ = self.value.set(result);
                self.in_flight.store(false, Ordering::Release);
                repaint.request_repaint();
            })
        {
            crate::logger::log(format!("[AI] GPU display worker unavailable: {error}"));
            let _ = self.value.set(Err(error.to_string()));
            self.in_flight.store(false, Ordering::Release);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicUsize, mpsc};
    use std::time::Duration;

    #[test]
    fn reads_do_not_initialize_and_reopen_does_not_start_second_worker() {
        for fail in [false, true] {
            let probe: &'static DisplayProbe<usize> = Box::leak(Box::new(DisplayProbe::new()));
            assert!(probe.get().is_none());
            assert!(!probe.in_flight.load(Ordering::Acquire));
            let calls = Arc::new(AtomicUsize::new(0));
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let (repaint_tx, repaint_rx) = mpsc::channel();
            let ctx = egui::Context::default();
            ctx.set_request_repaint_callback(move |_| {
                let _ = repaint_tx.send(());
            });
            let count = calls.clone();
            probe.request("display-probe-test", &ctx, move || {
                count.fetch_add(1, Ordering::Relaxed);
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                if fail {
                    Err("probe failed".into())
                } else {
                    Ok(17)
                }
            });
            started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            // Different dialog/context instances share the process owner.
            let reopened = egui::Context::default();
            for _ in 0..3 {
                probe.request("duplicate", &reopened, || panic!("duplicate worker"));
                assert!(probe.get().is_none());
            }
            release_tx.send(()).unwrap();
            repaint_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(probe.get().unwrap().is_err(), fail);
            probe.request("after-completion", &reopened, || {
                panic!("terminal probe retried")
            });
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        }
    }
}
