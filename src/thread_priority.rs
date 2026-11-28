//! Let CPU workers yield to foreground work without throttling their I/O.

/// Set only the calling thread to BelowNormal. Failure is logged once per call;
/// the worker continues without retry or user notification.
pub(crate) fn lower_current_thread_priority(log_context: &str) {
    #[cfg(windows)]
    // SAFETY: the pseudo-handle identifies this calling thread and is not owned.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        if SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL).is_err() {
            crate::logger::log(format!(
                "{log_context}: SetThreadPriority(BelowNormal) failed"
            ));
        }
    }
    #[cfg(not(windows))]
    let _ = log_context;
}
