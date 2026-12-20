//! Shared exit and kill-handle publication boundary. No joins on the UI thread.
#[cfg(windows)]
use crate::job_process::KillHandle;
#[cfg(windows)]
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(crate) struct WorkerLifetime {
    pub(crate) exit: AtomicBool,
    #[cfg(windows)]
    kill: Mutex<Option<KillHandle>>,
}

impl WorkerLifetime {
    #[cfg(windows)]
    pub(crate) fn publish(&self, kill: KillHandle) -> bool {
        let mut slot = self.kill.lock().unwrap();
        if self.exit.load(Ordering::Acquire) {
            drop(slot);
            let _ = kill.kill();
            return false;
        }
        *slot = Some(kill);
        true
    }

    pub(crate) fn terminate(&self) {
        self.exit.store(true, Ordering::Release);
        // Never keep this brief publication lock across a process API call.
        #[cfg(windows)]
        let kill = self.kill.lock().unwrap().clone();
        #[cfg(windows)]
        if let Some(kill) = kill {
            let _ = kill.kill();
        }
    }
}
