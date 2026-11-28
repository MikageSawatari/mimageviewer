//! AcquireSync returns positive WAIT_* statuses that HRESULT::ok() loses.
//! Only S_OK transfers ownership; all other statuses leave the caller unarmed.

use windows::Win32::Graphics::Dxgi::IDXGIKeyedMutex;
use windows::core::{HRESULT, Interface, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyedMutexAcquire {
    Acquired,
    TimedOut,
    Abandoned,
    UnexpectedSuccessCode(i32),
}

fn classify_acquire_status(status: HRESULT) -> Result<KeyedMutexAcquire> {
    match status.0 {
        0 => Ok(KeyedMutexAcquire::Acquired),
        0x102 => Ok(KeyedMutexAcquire::TimedOut),
        0x80 => Ok(KeyedMutexAcquire::Abandoned),
        code if code < 0 => Err(status.into()),
        code => Ok(KeyedMutexAcquire::UnexpectedSuccessCode(code)),
    }
}

pub(crate) fn acquire_keyed_mutex(
    mutex: &IDXGIKeyedMutex,
    key: u64,
    milliseconds: u32,
) -> Result<KeyedMutexAcquire> {
    // windows 0.61.3's method calls .ok(), which accepts WAIT_TIMEOUT and
    // WAIT_ABANDONED. Read the original HRESULT from the same COM vtable.
    let status = unsafe {
        (Interface::vtable(mutex).AcquireSync)(Interface::as_raw(mutex), key, milliseconds)
    };
    classify_acquire_status(status)
}

pub(crate) fn was_acquired(result: &Result<KeyedMutexAcquire>) -> bool {
    matches!(result, Ok(KeyedMutexAcquire::Acquired))
}

pub(crate) fn acquire_reason(result: &Result<KeyedMutexAcquire>) -> &'static str {
    match result {
        Ok(KeyedMutexAcquire::Acquired) => "acquired",
        Ok(KeyedMutexAcquire::TimedOut) => "timed_out",
        Ok(KeyedMutexAcquire::Abandoned) => "abandoned",
        Ok(KeyedMutexAcquire::UnexpectedSuccessCode(_)) => "unexpected",
        Err(_) => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_s_ok_acquires_ownership() {
        for (raw, expected) in [
            (0, KeyedMutexAcquire::Acquired),
            (0x80, KeyedMutexAcquire::Abandoned),
            (0x102, KeyedMutexAcquire::TimedOut),
            (1, KeyedMutexAcquire::UnexpectedSuccessCode(1)),
            (i32::MAX, KeyedMutexAcquire::UnexpectedSuccessCode(i32::MAX)),
        ] {
            let result = classify_acquire_status(HRESULT(raw));
            assert_eq!(result.as_ref().unwrap(), &expected);
            assert_eq!(was_acquired(&result), raw == 0);
        }
        for raw in [0x80004005_u32 as i32, i32::MIN, -1] {
            let result = classify_acquire_status(HRESULT(raw));
            assert_eq!(result.as_ref().unwrap_err().code(), HRESULT(raw));
            assert!(!was_acquired(&result));
            assert_eq!(acquire_reason(&result), "error");
        }
        assert_eq!(
            acquire_reason(&classify_acquire_status(HRESULT(0x80))),
            "abandoned"
        );
        assert_eq!(
            acquire_reason(&classify_acquire_status(HRESULT(0x102))),
            "timed_out"
        );
        assert_eq!(
            acquire_reason(&classify_acquire_status(HRESULT(1))),
            "unexpected"
        );
    }

    #[test]
    fn source_acquires_only_through_raw_status_helper() {
        fn inspect(path: &std::path::Path) {
            for entry in std::fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    inspect(&path);
                } else if path.extension().is_some_and(|ext| ext == "rs")
                    && !path.ends_with("video/gpu_renderer/keyed_mutex.rs")
                {
                    let source = std::fs::read_to_string(&path).unwrap();
                    for forbidden in [
                        [".Acquire", "Sync("].concat(),
                        [".Acquire", "Sync)"].concat(),
                    ] {
                        assert!(
                            !source.contains(&forbidden),
                            "{} bypasses keyed mutex helper",
                            path.display()
                        );
                    }
                }
            }
        }
        inspect(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    }
}
