use super::*;
use std::cell::Cell;

#[test]
fn section1425_settle_immediate_states_do_not_wait() {
    for (state, expected) in [
        (InstanceState::Absent, SettledState::Absent),
        (InstanceState::Running, SettledState::Running),
    ] {
        let start = Instant::now();
        let mut probes = 0;
        let actual = settle(
            start + EXIT_TIMEOUT,
            || {
                probes += 1;
                Ok(state)
            },
            || start,
            |_| panic!("terminal state must not wait"),
        )
        .unwrap();
        assert_eq!(actual, expected);
        assert_eq!(probes, 1);
    }
}

#[test]
fn section1425_settle_exiting_checks_again_until_terminal() {
    for (state, expected) in [
        (InstanceState::Absent, SettledState::Absent),
        (InstanceState::Running, SettledState::Running),
    ] {
        let start = Instant::now();
        let clock = Cell::new(start);
        let mut probes = 0;
        let actual = settle(
            start + EXIT_TIMEOUT,
            || {
                probes += 1;
                Ok(if probes <= 2 {
                    InstanceState::Exiting
                } else {
                    state
                })
            },
            || clock.get(),
            |duration| {
                assert_eq!(duration, POLL_INTERVAL);
                clock.set(clock.get() + duration);
            },
        )
        .unwrap();
        assert_eq!(actual, expected);
        assert_eq!(probes, 3);
        assert_eq!(clock.get() - start, POLL_INTERVAL * 2);
    }
}

#[test]
fn section1425_settle_deadline_and_last_poll_before_deadline() {
    let start = Instant::now();
    for terminal_at in [None, Some(EXIT_TIMEOUT - POLL_INTERVAL)] {
        let clock = Cell::new(start);
        let result = settle(
            start + EXIT_TIMEOUT,
            || {
                Ok(
                    if terminal_at.is_some_and(|time| clock.get() - start >= time) {
                        InstanceState::Absent
                    } else {
                        InstanceState::Exiting
                    },
                )
            },
            || clock.get(),
            |duration| {
                assert_eq!(duration, POLL_INTERVAL);
                clock.set(clock.get() + duration);
            },
        );
        if let Some(time) = terminal_at {
            assert_eq!(result.unwrap(), SettledState::Absent);
            assert_eq!(clock.get() - start, time);
        } else {
            assert!(matches!(result, Err(SettleError::TimedOut)));
            assert_eq!(clock.get() - start, EXIT_TIMEOUT);
        }
    }
}

#[test]
fn section1425_settle_probe_failure_is_distinct_from_deadline() {
    let start = Instant::now();
    let result = settle(
        start + EXIT_TIMEOUT,
        || Err(io::Error::new(io::ErrorKind::TimedOut, "probe failure")),
        || start,
        |_| panic!("failed probe must not wait"),
    );
    assert!(matches!(
        result,
        Err(SettleError::Probe(error)) if error.kind() == io::ErrorKind::TimedOut
    ));
}

#[cfg(windows)]
mod windows_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE};
    use windows::Win32::Security::{
        ACL, ACL_REVISION, InitializeAcl, InitializeSecurityDescriptor, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SetSecurityDescriptorDacl,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW,
    };
    use windows::core::PCWSTR;

    fn names() -> (String, String) {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = format!(
            "Local\\miv-ipc-1425-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        (format!("{base}-mutex"), format!("{base}-activate"))
    }

    fn wide(name: &str) -> Vec<u16> {
        name.encode_utf16().chain([0]).collect()
    }

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    #[test]
    fn section1425_probe_three_states_and_closes_handles() {
        let (mutex, event) = names();
        assert_eq!(probe(&mutex, &event).unwrap(), InstanceState::Absent);
        let owner = OwnedHandle(unsafe {
            CreateMutexW(None, false, PCWSTR(wide(&mutex).as_ptr())).unwrap()
        });
        assert_eq!(probe(&mutex, &event).unwrap(), InstanceState::Exiting);
        let activate = OwnedHandle(unsafe {
            CreateEventW(None, false, false, PCWSTR(wide(&event).as_ptr())).unwrap()
        });
        assert_eq!(probe(&mutex, &event).unwrap(), InstanceState::Running);
        drop(activate);
        assert_eq!(probe(&mutex, &event).unwrap(), InstanceState::Exiting);
        drop(owner);
        assert_eq!(probe(&mutex, &event).unwrap(), InstanceState::Absent);
        let _event_only = OwnedHandle(unsafe {
            CreateEventW(None, false, false, PCWSTR(wide(&event).as_ptr())).unwrap()
        });
        assert_eq!(probe(&mutex, &event).unwrap(), InstanceState::Absent);
    }

    #[test]
    fn section1425_probe_event_access_denied_means_running() {
        let (mutex, event) = names();
        let _owner = OwnedHandle(unsafe {
            CreateMutexW(None, false, PCWSTR(wide(&mutex).as_ptr())).unwrap()
        });
        let mut acl = ACL::default();
        let acl_ptr = &mut acl as *mut ACL;
        let mut descriptor = SECURITY_DESCRIPTOR::default();
        let descriptor_ptr =
            PSECURITY_DESCRIPTOR((&mut descriptor as *mut SECURITY_DESCRIPTOR).cast());
        // An empty DACL denies subsequent opens without changing the creator's handle.
        unsafe {
            InitializeAcl(acl_ptr, std::mem::size_of::<ACL>() as u32, ACL_REVISION).unwrap();
            InitializeSecurityDescriptor(descriptor_ptr, 1).unwrap();
            SetSecurityDescriptorDacl(descriptor_ptr, true, Some(acl_ptr), false).unwrap();
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor_ptr.0,
            bInheritHandle: false.into(),
        };
        let event_wide = wide(&event);
        let _activate = OwnedHandle(unsafe {
            CreateEventW(Some(&attributes), false, false, PCWSTR(event_wide.as_ptr())).unwrap()
        });
        let error = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(event_wide.as_ptr())) }
            .unwrap_err();
        assert_eq!(error.code(), ERROR_ACCESS_DENIED.to_hresult());
        assert_eq!(probe(&mutex, &event).unwrap(), InstanceState::Running);
    }

    #[test]
    fn section1425_probe_mutex_error_is_not_absent() {
        let (mutex, event) = names();
        let _wrong_type = OwnedHandle(unsafe {
            CreateEventW(None, false, false, PCWSTR(wide(&mutex).as_ptr())).unwrap()
        });
        assert!(probe(&mutex, &event).is_err());
    }
}
