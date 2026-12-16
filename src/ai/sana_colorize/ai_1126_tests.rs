//! Device-loss retirement uses the real worker loop and a GPU-free runner.
use super::*;

#[test]
fn ai_1126_sana_discarded_session_stops_without_synthetic_ort_status() {
    let error = crate::ai::AiError::SessionDiscardedAfterDeviceLoss;
    let reason = error.to_string();
    let error = SanaInferError::from(error);
    assert!(error.device_lost);
    assert_eq!(error.reason, reason);
    assert!(!error.reason.contains("ONNX Runtime error"));
}

#[test]
fn ai_1126_sana_infer_error_preserves_reason_and_classifies_device_loss() {
    for (reason, expected) in [
        ("Sana encode: 887A0005 device removed", true),
        ("Sana encode: tensor shape mismatch", false),
    ] {
        let error = crate::ai::AiError::Ort(reason.into());
        let expected_reason = error.to_string();
        let error = SanaInferError::from(error);
        assert_eq!(error.reason, expected_reason);
        assert_eq!(error.device_lost, expected);
    }
}

#[test]
fn ai_1126_sana_device_loss_releases_once_reloads_and_preserves_failed_memo() {
    let h = Harness::new(false);
    let first = h.begin(170);
    h.commands.send(Command::LoseDevice).unwrap();
    h.expect(Event::Released);
    assert!(matches!(
        first.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Failed(reason) if reason == "fake device lost"
    ));
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(
        h.service
            .shared
            .state
            .lock()
            .unwrap()
            .loaded_sessions
            .is_none()
    );
    let again = h.submit(170, Priority::Display);
    assert!(matches!(again.state(), TicketState::Failed(reason) if reason == "fake device lost"));

    let next = h.submit(171, Priority::Display);
    h.expect(loaded()); // No duplicate release, and a new session set is loaded.
    h.expect(Event::Started(171));
    h.finish(&next);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(h.events.try_recv().is_err());
    assert!(matches!(
        h.submit(170, Priority::Display).state(),
        TicketState::Failed(_)
    ));
}

#[test]
fn ai_1126_sana_ordinary_failure_retains_sessions_for_next_key() {
    let h = Harness::new(false);
    let first = h.begin(172);
    h.commands.send(Command::Fail).unwrap();
    assert!(matches!(
        first.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Failed(_)
    ));
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(
        h.service
            .shared
            .state
            .lock()
            .unwrap()
            .loaded_sessions
            .is_some()
    );
    let next = h.submit(173, Priority::Display);
    h.expect(Event::Started(173)); // Neither release nor load happened.
    h.finish(&next);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(h.events.try_recv().is_err());
}

#[test]
fn ai_1126_sana_device_loss_releases_even_after_admission_cancellation() {
    let h = Harness::new(false);
    let first = h.begin(174);
    let suspended = Admission::Suspended(SuspensionReason::Remote);
    h.service.set_admission(suspended.clone());
    h.commands.send(Command::LoseDevice).unwrap();
    h.expect(Event::Released);
    assert!(matches!(
        first.wait_blocking(&AtomicBool::new(false)).unwrap(),
        TicketState::Cancelled(reason) if reason == suspended
    ));
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(
        h.service
            .shared
            .state
            .lock()
            .unwrap()
            .loaded_sessions
            .is_none()
    );
    h.service.set_admission(accepting());
    // Cancellation keeps the existing rule: this key is not memoized as failed.
    let next = h.submit(174, Priority::Display);
    h.expect(loaded());
    h.expect(Event::Started(174));
    h.finish(&next);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(h.events.try_recv().is_err());
}

#[test]
fn ai_1126_sana_device_loss_releases_even_after_last_subscriber_drops() {
    let h = Harness::new(false);
    let first = h.begin(175);
    drop(first);
    h.commands.send(Command::LoseDevice).unwrap();
    h.expect(Event::Released);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(
        h.service
            .shared
            .state
            .lock()
            .unwrap()
            .loaded_sessions
            .is_none()
    );
    assert!(h.service.shared.state.lock().unwrap().failed.is_empty());
    let next = h.submit(176, Priority::Display);
    h.expect(loaded());
    h.expect(Event::Started(176));
    h.finish(&next);
    assert!(h.service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(h.events.try_recv().is_err());
}
