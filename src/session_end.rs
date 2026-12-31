//! Receive Windows session-end broadcasts independently of the GUI event loop.

use mimageviewer_safe_log::SafeText;
use std::cell::Cell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    ERROR_SUCCESS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, SetLastError, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::SetProcessShutdownParameters;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, Result, w};

use crate::previous_run_diagnostics::SessionEndingHandle;

const WAIT_LIMIT: Duration = Duration::from_millis(4500);
const WINDOW_CLASS: windows::core::PCWSTR = w!("mImageViewer.SessionEnd");

fn log(message: SafeText) {
    // Admission precedes the normal logger's initialization.
    if crate::log_writer::publication(crate::log_writer::Sink::Normal).is_none() {
        miv_startup::record_detail("session_end", message.clone());
    }
    crate::logger::write(message);
}

trait Actions {
    fn mark(&self);
    fn signal(&self) -> bool;
    fn now(&self) -> Instant;
    fn wait_until(&self, deadline: Instant);
}

struct SessionEnd<'a> {
    actions: &'a dyn Actions,
    deadline: Cell<Option<Instant>>,
}

impl<'a> SessionEnd<'a> {
    fn new(actions: &'a dyn Actions) -> Self {
        Self {
            actions,
            deadline: Cell::new(None),
        }
    }

    fn end_session(&self, ending: bool) {
        if !ending {
            log(crate::safe_format!(
                "session_end: Windows session end cancelled"
            ));
            return;
        }
        let deadline = match self.deadline.get() {
            Some(deadline) => deadline,
            None => {
                let deadline = self.actions.now() + WAIT_LIMIT;
                self.deadline.set(Some(deadline));
                log(crate::safe_format!(
                    "session_end: Windows session end received"
                ));
                self.actions.mark();
                let signaled = self.actions.signal();
                log(crate::safe_format!(
                    "session_end: shutdown event signaled={signaled}"
                ));
                deadline
            }
        };
        self.actions.wait_until(deadline);
        log(crate::safe_format!("session_end: exit wait timed out"));
    }
}

struct ProcessActions(Option<SessionEndingHandle>);

impl Actions for ProcessActions {
    fn mark(&self) {
        if let Some(handle) = &self.0 {
            handle.mark();
        }
    }

    fn signal(&self) -> bool {
        crate::single_instance::signal_shutdown()
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wait_until(&self, deadline: Instant) {
        // Main exits the process itself. It never waits for this thread.
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
    }
}

pub(crate) fn start(record: Option<SessionEndingHandle>) {
    // This window comes before winit's, on another thread: fix the default first.
    crate::monitor::establish_process_dpi_awareness();
    if let Err(error) = unsafe { SetProcessShutdownParameters(0x300, 0) } {
        log(crate::safe_format!(
            "session_end: shutdown priority failed: {error}"
        ));
    }
    if let Err(error) = std::thread::Builder::new()
        .name("mimv-session-end".into())
        .spawn(move || {
            let actions = ProcessActions(record);
            let handler = SessionEnd::new(&actions);
            if let Err(error) = with_window(&handler, |_| message_loop()) {
                log(crate::safe_format!(
                    "session_end: window unavailable: {error}"
                ));
            }
        })
    {
        log(crate::safe_format!(
            "session_end: thread unavailable: {error}"
        ));
    }
}

fn with_window(handler: &SessionEnd<'_>, run: impl FnOnce(HWND) -> Result<()>) -> Result<()> {
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_win32());
        }
        // A regular hidden top-level window receives broadcasts. The handler
        // lives on this thread's stack until after the window is destroyed.
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            WINDOW_CLASS,
            w!(""),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            Some((handler as *const SessionEnd<'_>).cast()),
        ) {
            Ok(hwnd) => hwnd,
            Err(error) => {
                let _ = UnregisterClassW(WINDOW_CLASS, Some(module.into()));
                return Err(error);
            }
        };
        let _window = SessionWindow {
            hwnd,
            instance: module.into(),
        };
        run(hwnd)
    }
}

// Destroy the HWND before the borrowed handler can go away, including when
// an assertion in the test's SendMessage callback unwinds.
struct SessionWindow {
    hwnd: HWND,
    instance: HINSTANCE,
}

impl Drop for SessionWindow {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                if let Err(error) = DestroyWindow(self.hwnd) {
                    log(crate::safe_format!(
                        "session_end: DestroyWindow failed: {error}"
                    ));
                }
            }
            if let Err(error) = UnregisterClassW(WINDOW_CLASS, Some(self.instance)) {
                log(crate::safe_format!(
                    "session_end: UnregisterClassW failed: {error}"
                ));
            }
        }
    }
}

fn message_loop() -> Result<()> {
    let mut message = MSG::default();
    loop {
        unsafe {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(Error::from_win32()),
                0 => return Ok(()),
                _ => {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCREATE => {
                let create = &*(lparam.0 as *const CREATESTRUCTW);
                SetLastError(ERROR_SUCCESS);
                if SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) == 0
                    && GetLastError() != ERROR_SUCCESS
                {
                    log(crate::safe_format!("session_end: SetWindowLongPtrW failed"));
                    return LRESULT(0);
                }
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SessionEnd<'_>;
                if let Some(handler) = ptr.as_ref() {
                    handler.end_session(wparam.0 != 0);
                }
                return LRESULT(0);
            }
            // `taskkill` without /F closes every top-level window. The main window
            // may only move to the tray, so this one must outlive that request.
            WM_CLOSE => return LRESULT(0),
            WM_DESTROY => PostQuitMessage(0),
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Debug, PartialEq, Eq)]
    enum Call {
        Mark,
        Signal,
        Wait(Instant),
    }

    struct FakeActions {
        now: Cell<Instant>,
        calls: RefCell<Vec<Call>>,
        signaled: bool,
    }

    impl Actions for FakeActions {
        fn mark(&self) {
            self.calls.borrow_mut().push(Call::Mark);
        }

        fn signal(&self) -> bool {
            self.calls.borrow_mut().push(Call::Signal);
            self.signaled
        }

        fn now(&self) -> Instant {
            self.now.get()
        }

        fn wait_until(&self, deadline: Instant) {
            self.calls.borrow_mut().push(Call::Wait(deadline));
            self.now.set(deadline);
        }
    }

    #[test]
    fn session_end_1448_dpi_default_is_fixed_before_the_thread_starts() {
        // The process default can be set only once, so check the call order.
        let body = include_str!("session_end.rs")
            .split_once("fn start(")
            .unwrap()
            .1;
        let dpi = body.find("establish_process_dpi_awareness()").unwrap();
        assert!(dpi < body.find("thread::Builder").unwrap());
        assert!(dpi < body.find("with_window(").unwrap());
    }

    #[test]
    fn session_end_1448_window_query_cancel_confirm_and_duplicate() {
        // The test owns only this hidden window on its own thread. No global
        // shutdown parameters, existing application HWNDs or named events.
        crate::monitor::establish_process_dpi_awareness();
        for signaled in [true, false] {
            let initial = Instant::now();
            let actions = FakeActions {
                now: Cell::new(initial),
                calls: RefCell::new(Vec::new()),
                signaled,
            };
            let handler = SessionEnd::new(&actions);
            with_window(&handler, |hwnd| {
                assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
                unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
                assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool());
                let send =
                    |msg, ending| unsafe { SendMessageW(hwnd, msg, Some(WPARAM(ending)), None) };
                assert_eq!(send(WM_QUERYENDSESSION, 0).0, 1);
                assert_eq!(send(WM_ENDSESSION, 0).0, 0);
                assert!(actions.calls.borrow().is_empty());
                assert_eq!(send(WM_QUERYENDSESSION, 0).0, 1);
                assert_eq!(send(WM_ENDSESSION, 1).0, 0);
                let deadline = initial + Duration::from_millis(4500);
                assert_eq!(
                    *actions.calls.borrow(),
                    [Call::Mark, Call::Signal, Call::Wait(deadline)]
                );
                assert_eq!(send(WM_ENDSESSION, 1).0, 0);
                assert_eq!(
                    *actions.calls.borrow(),
                    [
                        Call::Mark,
                        Call::Signal,
                        Call::Wait(deadline),
                        Call::Wait(deadline)
                    ]
                );
                Ok(())
            })
            .unwrap();
        }
    }
}
