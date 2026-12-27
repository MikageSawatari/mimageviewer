//! FIFO-owned negotiation; only physical opens differ between production and tests.
use super::*;
pub(in crate::video) type Lost = Box<dyn Fn(String) + Send>;
pub(in crate::video) struct Target {
    pub endpoint: String,
    pub label: String,
    pub rate: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Default)]
    struct Fake {
        opens: Mutex<Vec<(BackendKind, String, u32, usize)>>,
        markers: Mutex<Vec<(f64, bool)>>,
        source: Mutex<Weak<Mutex<crate::video::audio::AudioBuffer>>>,
        revokes: AtomicUsize,
        drops: AtomicUsize,
        loss: Mutex<Option<Lost>>,
    }
    struct Stream(Arc<Fake>);
    impl PhysicalOutput for Stream {}
    impl Drop for Stream {
        fn drop(&mut self) {
            self.0.drops.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn arm(
        service: &Arc<AudioDeviceService>,
        id: &str,
        exclusive: bool,
        fail_exclusive: bool,
        fail_shared: bool,
        gate: Option<(Sender<()>, Receiver<()>)>,
    ) -> (Arc<AudioOutputRequest>, Arc<Fake>) {
        let (tx, _) = unbounded();
        let selection = OutputSelection {
            mode: if exclusive {
                crate::settings::AudioOutputMode::WasapiExclusive
            } else {
                crate::settings::AudioOutputMode::Shared
            },
            device_id: Some(id.into()),
            label: id.into(),
        };
        let request = AudioOutputRequest::with_selection(
            crate::video::EngineEventSender::new(
                tx,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            false,
            service.clone(),
            selection.clone(),
        );
        let weak = Arc::downgrade(&request);
        let fake = Arc::new(Fake::default());
        let source = Arc::new(Mutex::new(crate::video::audio::AudioBuffer::empty(96_000)));
        let opened_source = source.clone();
        let physical = fake.clone();
        let revoke = fake.clone();
        *fake.source.lock().unwrap() = Arc::downgrade(&source);
        request.arm(
            Box::new(SharedCpal(move || {
                let (id, ()) = selection
                    .resolve_device(|| panic!("must retain selected endpoint"), |_| Some(()))?;
                open(
                    weak,
                    &selection,
                    Target {
                        endpoint: id,
                        label: selection.label.clone(),
                        rate: running_sample_rate(),
                    },
                    &opened_source,
                    |kind, target, lost| {
                        let mut opens = physical.opens.lock().unwrap();
                        let index = opens.len() + 1;
                        opens.push((kind, target.endpoint.clone(), target.rate, index));
                        drop(opens);
                        physical
                            .markers
                            .lock()
                            .unwrap()
                            .push(opened_source.lock().unwrap().candidate_marker());
                        if let Some((entered, blocked)) = &gate {
                            entered.send(()).unwrap();
                            blocked.recv().unwrap();
                        }
                        if (kind == BackendKind::WasapiExclusive && fail_exclusive)
                            || (kind == BackendKind::SharedCpal && fail_shared)
                        {
                            return Err("injected physical failure".into());
                        }
                        *physical.loss.lock().unwrap() = Some(lost);
                        let mut format = OpenedFormat::shared(
                            target.rate,
                            target.endpoint.clone(),
                            target.label.clone(),
                        );
                        format.backend = kind;
                        Ok((Box::new(Stream(physical.clone())) as PhysicalStream, format))
                    },
                )
            })),
            Box::new(move || {
                crate::video::audio::revoke_candidate_buffer(&source);
                revoke.revokes.fetch_add(1, Ordering::SeqCst);
            }),
        );
        (request, fake)
    }
    fn service_at_96k() -> Arc<AudioDeviceService> {
        let service = AudioDeviceService::spawn();
        service.resolve_rate(Box::new(|| RunningOutput {
            sample_rate: 96_000,
            endpoint: None,
        }));
        service
    }
    fn barrier(service: &AudioDeviceService) {
        service
            .enumerate(Box::new(|| Ok(Vec::new())))
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
    }
    #[test]
    fn production_connection_counts_shared_siblings_and_refuses_existing_exclusive() {
        let service = service_at_96k();
        let (a, _) = arm(&service, "a", false, false, false, None);
        assert!(matches!(a.begin(true), OutputState::Ready { .. }));
        let (b, fb) = arm(&service, "a", true, false, false, None);
        assert!(
            matches!(b.begin(true),OutputState::Ready {format,..} if format.fallback_notice.is_some())
        );
        assert_eq!(fb.opens.lock().unwrap()[0].0, BackendKind::SharedCpal);
        a.close();
        let (c, fc) = arm(&service, "a", true, false, false, None);
        c.begin(true);
        assert_eq!(fc.opens.lock().unwrap()[0].0, BackendKind::SharedCpal);
        b.close();
        c.close();
        let (x, fx) = arm(&service, "a", true, false, false, None);
        x.begin(true);
        assert_eq!(fx.opens.lock().unwrap()[0].0, BackendKind::WasapiExclusive);
        for exclusive in [false, true] {
            let (denied, fd) = arm(&service, "a", exclusive, false, false, None);
            assert!(
                matches!(denied.begin(true),OutputState::NoAudio(OutputFailure::Unavailable(reason)) if reason.contains("a") && reason.contains("排他"))
            );
            assert!(fd.opens.lock().unwrap().is_empty());
            assert!(x.ready());
            denied.close();
        }
        x.close();
        barrier(&service);
        assert_eq!(fx.drops.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn production_fallback_keeps_endpoint_rate_and_replaces_source_and_releases_leases() {
        for fail_shared in [false, true] {
            let service = service_at_96k();
            let (request, fake) = arm(&service, "fixed", true, true, fail_shared, None);
            let state = request.begin(true);
            if fail_shared {
                assert!(matches!(
                    state,
                    OutputState::NoAudio(OutputFailure::Open(_))
                ));
            } else {
                assert!(
                    matches!(state,OutputState::Ready {format,..} if format.fallback_notice.as_deref().is_some_and(|s|s.contains("injected physical failure")))
                );
            }
            assert_eq!(
                *fake.opens.lock().unwrap(),
                vec![
                    (BackendKind::WasapiExclusive, "fixed".into(), 96_000, 1),
                    (BackendKind::SharedCpal, "fixed".into(), 96_000, 2)
                ]
            );
            assert_eq!(
                *fake.markers.lock().unwrap(),
                vec![(0.0, false), (0.0, false)]
            );
            request.close();
            barrier(&service);
            assert_eq!(fake.drops.load(Ordering::SeqCst), usize::from(!fail_shared));
            let (next, _) = arm(&service, "fixed", true, false, false, None);
            assert!(
                matches!(next.begin(true),OutputState::Ready {format,..} if format.backend==BackendKind::WasapiExclusive)
            );
            next.close();
        }
    }
    #[test]
    fn physical_loss_callback_revokes_once_and_releases_only_its_endpoint() {
        let service = service_at_96k();
        let (request, fake) = arm(&service, "lost", true, false, false, None);
        request.begin(true);
        let (sibling, fs) = arm(&service, "other", true, false, false, None);
        sibling.begin(true);
        let callback = fake.loss.lock().unwrap().take().unwrap();
        callback("device event timeout".into());
        callback("duplicate".into());
        assert!(
            matches!(request.state(),OutputState::Lost(OutputFailure::DeviceLost(reason)) if reason=="device event timeout")
        );
        assert_eq!(fake.revokes.load(Ordering::SeqCst), 1);
        assert!(sibling.ready());
        assert!(
            fake.source
                .lock()
                .unwrap()
                .upgrade()
                .unwrap()
                .lock()
                .unwrap()
                .candidate_marker()
                .1
        );
        assert!(matches!(
            request.lane_end().try_recv(),
            Err(crossbeam_channel::TryRecvError::Disconnected)
        ));
        barrier(&service);
        assert_eq!(fake.drops.load(Ordering::SeqCst), 1);
        assert_eq!(fs.drops.load(Ordering::SeqCst), 0);
        let (next, _) = arm(&service, "lost", true, false, false, None);
        assert!(matches!(next.begin(true), OutputState::Ready { .. }));
        request.close();
        next.close();
        sibling.close();
    }
    #[test]
    fn closed_request_drops_late_success_and_does_not_hold_source_or_endpoint() {
        let service = service_at_96k();
        let (entered, waiting) = unbounded();
        let (release, blocked) = unbounded();
        let (request, fake) = arm(
            &service,
            "late",
            true,
            false,
            false,
            Some((entered, blocked)),
        );
        let worker = {
            let request = request.clone();
            std::thread::spawn(move || request.begin(true))
        };
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        request.close();
        assert_eq!(fake.revokes.load(Ordering::SeqCst), 1);
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), OutputState::Closed);
        barrier(&service);
        assert_eq!(fake.drops.load(Ordering::SeqCst), 1);
        let callback = fake.loss.lock().unwrap().take().unwrap();
        callback("late failure".into());
        assert_eq!(request.state(), OutputState::Closed);
        assert_eq!(fake.revokes.load(Ordering::SeqCst), 1);
        assert!(
            fake.source
                .lock()
                .unwrap()
                .upgrade()
                .unwrap()
                .lock()
                .unwrap()
                .candidate_marker()
                .1
        );
        drop(callback);
        drop(request);
        assert!(fake.source.lock().unwrap().upgrade().is_none());
        let (next, _) = arm(&service, "late", true, false, false, None);
        assert!(matches!(next.begin(true), OutputState::Ready { .. }));
        next.close();
    }
    #[test]
    fn timeout_revokes_source_and_drops_late_physical_success() {
        let service = service_at_96k();
        let (entered, waiting) = unbounded();
        let (release, blocked) = unbounded();
        let (request, fake) = arm(
            &service,
            "timeout",
            true,
            false,
            false,
            Some((entered, blocked)),
        );
        let worker = {
            let request = request.clone();
            std::thread::spawn(move || request.begin(true))
        };
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            request.wait_for(Duration::ZERO),
            OutputState::NoAudio(OutputFailure::Timeout)
        );
        release.send(()).unwrap();
        worker.join().unwrap();
        barrier(&service);
        assert_eq!(fake.revokes.load(Ordering::SeqCst), 1);
        assert_eq!(fake.drops.load(Ordering::SeqCst), 1);
        assert!(
            fake.source
                .lock()
                .unwrap()
                .upgrade()
                .unwrap()
                .lock()
                .unwrap()
                .candidate_marker()
                .1
        );
        let (next, _) = arm(&service, "timeout", true, false, false, None);
        assert!(matches!(next.begin(true), OutputState::Ready { .. }));
        request.close();
        next.close();
    }
}
pub(in crate::video) fn open(
    request: Weak<AudioOutputRequest>,
    selection: &OutputSelection,
    target: Target,
    source: &Arc<Mutex<crate::video::audio::AudioBuffer>>,
    mut physical: impl FnMut(
        BackendKind,
        &Target,
        Lost,
    ) -> Result<(PhysicalStream, OpenedFormat), String>,
) -> Result<(PhysicalStream, OpenedFormat), String> {
    let plan = ledger::plan(
        &target.endpoint,
        selection.mode == crate::settings::AudioOutputMode::WasapiExclusive,
    )
    .map_err(|_| {
        let reason = format!(
            "ほかの画面で {} を排他で再生中のため、音声を出せません",
            target.label
        );
        if let Some(request) = request.upgrade() {
            request.fail_initial(OutputFailure::Unavailable(reason.clone()));
        }
        reason
    })?;
    let mut reason =
        (plan == ledger::Plan::SharedFallback).then(|| "mIV のほかの画面が共有で使用中".to_owned());
    let mut attempt = |kind| {
        crate::video::audio::fresh_candidate_buffer(source, target.rate);
        let weak = request.clone();
        physical(
            kind,
            &target,
            Box::new(move |error| {
                if let Some(request) = weak.upgrade() {
                    request.lost(OutputFailure::DeviceLost(error));
                }
            }),
        )
    };
    if plan == ledger::Plan::Exclusive {
        match attempt(BackendKind::WasapiExclusive) {
            Ok((stream, format)) => {
                return Ok((
                    ledger::lease_with_drain(
                        stream,
                        target.endpoint.clone(),
                        BackendKind::WasapiExclusive,
                        Some((Arc::clone(source), format.device_buffer_duration)),
                    ),
                    format,
                ));
            }
            Err(error) => {
                if let Some(request) = request.upgrade() {
                    event(
                        "exclusive_open_failed",
                        request.id(),
                        &[("reason", error.clone().into())],
                    );
                }
                reason = Some(error);
            }
        }
    }
    let (stream, mut format) = attempt(BackendKind::SharedCpal)?;
    format.fallback_notice =
        reason.and_then(|reason| selection.fallback_notice(&target.label, &reason));
    Ok((
        ledger::lease_with_drain(
            stream,
            target.endpoint.clone(),
            BackendKind::SharedCpal,
            Some((Arc::clone(source), format.device_buffer_duration)),
        ),
        format,
    ))
}
