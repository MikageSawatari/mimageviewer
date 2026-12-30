//! Shared single-instance startup decision.
use std::io;
use std::time::{Duration, Instant};

pub const EXIT_TIMEOUT: Duration = Duration::from_secs(10);
pub const POLL_INTERVAL: Duration = Duration::from_millis(50);
pub const EXIT_TIMEOUT_MESSAGE: &str =
    "mImageViewer の終了処理が終わっていません。少し待ってから、もう一度起動してください。";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstanceState {
    Absent,
    Running,
    Exiting,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettledState {
    Absent,
    Running,
}

#[derive(Debug)]
pub enum SettleError {
    TimedOut,
    Probe(io::Error),
}

#[cfg(windows)]
pub fn probe(mutex_name: &str, event_name: &str) -> io::Result<InstanceState> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND};
    use windows::Win32::System::Threading::{
        EVENT_MODIFY_STATE, OpenEventW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows::core::PCWSTR;

    let mutex: Vec<u16> = mutex_name.encode_utf16().chain([0]).collect();
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(mutex.as_ptr())) } {
        Ok(handle) => unsafe {
            let _ = CloseHandle(handle);
        },
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
            return Ok(InstanceState::Absent);
        }
        Err(error) => return Err(io::Error::other(error)),
    }

    let event: Vec<u16> = event_name.encode_utf16().chain([0]).collect();
    match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(event.as_ptr())) } {
        Ok(handle) => {
            unsafe {
                let _ = CloseHandle(handle);
            }
            Ok(InstanceState::Running)
        }
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
            Ok(InstanceState::Exiting)
        }
        Err(_) => Ok(InstanceState::Running),
    }
}

pub fn settle(
    deadline: Instant,
    mut probe: impl FnMut() -> io::Result<InstanceState>,
    mut now: impl FnMut() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> Result<SettledState, SettleError> {
    loop {
        if now() > deadline {
            return Err(SettleError::TimedOut);
        }
        match probe().map_err(SettleError::Probe)? {
            InstanceState::Absent => return Ok(SettledState::Absent),
            InstanceState::Running => return Ok(SettledState::Running),
            InstanceState::Exiting => wait_for_reprobe(deadline, &mut now, &mut sleep)?,
        }
    }
}

pub fn wait_for_reprobe(
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> Result<(), SettleError> {
    let remaining = deadline.saturating_duration_since(now());
    if remaining.is_zero() {
        return Err(SettleError::TimedOut);
    }
    sleep(POLL_INTERVAL.min(remaining));
    Ok(())
}

#[cfg(test)]
mod tests;
