//! Endpoint ownership is mutated only by the FIFO owner, after physical open/drop.
use super::*;
use std::cell::RefCell;
#[derive(Default)]
struct Counts {
    shared: usize,
    exclusive: bool,
}
#[derive(Default)]
pub(super) struct Ledger(HashMap<String, Counts>);
#[derive(Debug, PartialEq, Eq)]
pub(in crate::video) enum Plan {
    Shared,
    Exclusive,
    SharedFallback,
}
impl Ledger {
    fn plan(&self, id: &str, exclusive: bool) -> Result<Plan, ()> {
        let state = self.0.get(id);
        if state.is_some_and(|s| s.exclusive) {
            return Err(());
        }
        Ok(if !exclusive {
            Plan::Shared
        } else if state.is_some_and(|s| s.shared > 0) {
            Plan::SharedFallback
        } else {
            Plan::Exclusive
        })
    }
    fn add(&mut self, id: &str, kind: BackendKind) {
        let s = self.0.entry(id.into()).or_default();
        if kind == BackendKind::WasapiExclusive {
            s.exclusive = true;
        } else {
            s.shared += 1;
        }
    }
    fn release(&mut self, id: &str, kind: BackendKind) {
        if let Some(s) = self.0.get_mut(id) {
            if kind == BackendKind::WasapiExclusive {
                s.exclusive = false;
            } else {
                s.shared -= 1;
            }
            if !s.exclusive && s.shared == 0 {
                self.0.remove(id);
            }
        }
    }
}
thread_local! { static LEDGER: RefCell<Ledger> = RefCell::new(Ledger::default()); }
pub(in crate::video) fn plan(id: &str, exclusive: bool) -> Result<Plan, ()> {
    assert!(running_rate::on_device_thread());
    LEDGER.with(|l| l.borrow().plan(id, exclusive))
}
struct Leased {
    stream: Option<PhysicalStream>,
    id: String,
    kind: BackendKind,
}
impl PhysicalOutput for Leased {
    fn pause(&self) {
        self.stream.as_ref().unwrap().pause();
    }
}
impl Drop for Leased {
    fn drop(&mut self) {
        self.stream.take();
        LEDGER.with(|l| l.borrow_mut().release(&self.id, self.kind));
    }
}
pub(in crate::video) fn lease(
    stream: PhysicalStream,
    id: String,
    kind: BackendKind,
) -> PhysicalStream {
    assert!(running_rate::on_device_thread());
    LEDGER.with(|l| l.borrow_mut().add(&id, kind));
    Box::new(Leased {
        stream: Some(stream),
        id,
        kind,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_table_counts_siblings_and_preserves_other_endpoints() {
        let mut l = Ledger::default();
        assert_eq!(l.plan("a", true), Ok(Plan::Exclusive));
        l.add("a", BackendKind::SharedCpal);
        l.add("a", BackendKind::SharedCpal);
        assert_eq!(l.plan("a", true), Ok(Plan::SharedFallback));
        assert_eq!(l.plan("a", false), Ok(Plan::Shared));
        l.release("a", BackendKind::SharedCpal);
        assert_eq!(l.plan("a", true), Ok(Plan::SharedFallback));
        l.release("a", BackendKind::SharedCpal);
        l.add("a", BackendKind::WasapiExclusive);
        assert_eq!(l.plan("a", false), Err(()));
        assert_eq!(l.plan("a", true), Err(()));
        assert_eq!(l.plan("b", true), Ok(Plan::Exclusive));
        l.release("a", BackendKind::WasapiExclusive);
        assert_eq!(l.plan("a", true), Ok(Plan::Exclusive));
    }
    #[test]
    fn fifo_ledger_fake_backends_never_steal_or_try_exclusive_over_shared() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Stream;
        impl PhysicalOutput for Stream {
            fn pause(&self) {}
        }
        fn open(
            service: &Arc<AudioDeviceService>,
            id: &'static str,
            exclusive: bool,
            attempts: &Arc<AtomicUsize>,
        ) -> Arc<AudioOutputRequest> {
            let (tx, _) = unbounded();
            let request = AudioOutputRequest::with_service(
                crate::video::EngineEventSender::new(
                    tx,
                    Arc::new(crate::video::VideoUiWake::default()),
                ),
                false,
                service.clone(),
            );
            let attempts = attempts.clone();
            request.arm(
                Box::new(SharedCpal(move || {
                    let decision = plan(id, exclusive).map_err(|_| "in use".to_owned())?;
                    let mut fallback = None;
                    let kind = if decision == Plan::Exclusive {
                        attempts.fetch_add(1, Ordering::AcqRel);
                        if super::super::exclusive::attempt(&mut fallback, || {
                            if id == "reject" {
                                Err("unsupported rate".into())
                            } else {
                                Ok(())
                            }
                        })
                        .is_some()
                        {
                            BackendKind::WasapiExclusive
                        } else {
                            BackendKind::SharedCpal
                        }
                    } else {
                        BackendKind::SharedCpal
                    };
                    let mut format =
                        OpenedFormat::shared(running_sample_rate(), id.into(), id.into());
                    format.backend = kind;
                    format.fallback_notice = if decision == Plan::SharedFallback {
                        Some("shared sibling".into())
                    } else {
                        fallback
                    };
                    Ok((lease(Box::new(Stream), id.into(), kind), format))
                })),
                Box::new(|| {}),
            );
            request.begin(true);
            request
        }
        let service = AudioDeviceService::spawn();
        service.resolve_rate(Box::new(|| RunningOutput {
            sample_rate: 96_000,
            endpoint: None,
        }));
        let attempts = Arc::new(AtomicUsize::new(0));
        let a = open(&service, "a", false, &attempts);
        let b = open(&service, "a", true, &attempts);
        assert_eq!(attempts.load(Ordering::Acquire), 0);
        assert!(
            matches!(b.state(),OutputState::Ready { format, .. } if format.backend==BackendKind::SharedCpal && format.sample_rate==96_000 && format.fallback_notice.is_some())
        );
        a.close();
        let c = open(&service, "a", true, &attempts);
        assert_eq!(attempts.load(Ordering::Acquire), 0);
        b.close();
        c.close();
        let x = open(&service, "a", true, &attempts);
        assert_eq!(attempts.load(Ordering::Acquire), 1);
        let denied = open(&service, "a", false, &attempts);
        assert!(matches!(denied.state(), OutputState::NoAudio(_)));
        assert!(x.ready());
        let other = open(&service, "other", true, &attempts);
        assert!(other.ready());
        assert!(x.ready());
        let rejected = open(&service, "reject", true, &attempts);
        assert!(
            matches!(rejected.state(),OutputState::Ready { format, .. } if format.backend==BackendKind::SharedCpal && format.sample_rate==96_000 && format.endpoint_id=="reject" && format.fallback_notice.as_deref()==Some("unsupported rate"))
        );
        assert!(x.ready());
        other.lost(OutputFailure::DeviceLost("removed".into()));
        let reopened = open(&service, "other", false, &attempts);
        assert!(reopened.ready());
        assert!(x.ready());
        x.close();
        other.close();
        reopened.close();
        denied.close();
        rejected.close();
    }
    #[test]
    fn renderer_timeout_invalidates_source_and_releases_endpoint() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Stream;
        impl PhysicalOutput for Stream {
            fn pause(&self) {}
        }
        let service = AudioDeviceService::spawn();
        let (events, _) = unbounded();
        let request = AudioOutputRequest::with_service(
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            false,
            service.clone(),
        );
        let revoked = Arc::new(AtomicBool::new(false));
        let source = revoked.clone();
        request.arm(
            Box::new(SharedCpal(|| {
                assert_eq!(plan("lost", true), Ok(Plan::Exclusive));
                let mut format = OpenedFormat::shared(96_000, "lost".into(), "fake".into());
                format.backend = BackendKind::WasapiExclusive;
                Ok((
                    lease(
                        Box::new(Stream),
                        "lost".into(),
                        BackendKind::WasapiExclusive,
                    ),
                    format,
                ))
            })),
            Box::new(move || {
                source.store(true, Ordering::Release);
            }),
        );
        assert!(matches!(request.begin(true), OutputState::Ready { .. }));
        let lost = request.clone();
        std::thread::spawn(move || {
            let error = super::super::exclusive::render_loop(
                || Ok::<_, String>(()),
                || Ok(()),
                || Err("device event timeout".into()),
            )
            .unwrap_err();
            lost.lost(OutputFailure::DeviceLost(error));
        })
        .join()
        .unwrap();
        assert!(revoked.load(Ordering::Acquire));
        assert!(
            matches!(request.state(),OutputState::Lost(OutputFailure::DeviceLost(reason)) if reason=="device event timeout")
        );
        assert!(matches!(
            request.lane_end().try_recv(),
            Err(crossbeam_channel::TryRecvError::Disconnected)
        ));
        let (done, result) = crossbeam_channel::bounded(1);
        service.enumerate(Box::new(move || {
            // Release is FIFO before this query, so the endpoint is available again.
            assert_eq!(plan("lost", false), Ok(Plan::Shared));
            done.send(()).unwrap();
            Ok(Vec::new())
        }));
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        request.close();
    }
}
