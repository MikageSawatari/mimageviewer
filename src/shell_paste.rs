//! One application-lifetime STA for Shell paste invocation and its OLE proxies.
//!
//! A result means InvokeCommand returned, not that Shell finished transferring
//! files. The caller owns admission and selection correlation. This service
//! never reads or compares the clipboard, waits for initialization, or joins.

use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShellPasteError {
    Start(String),
    Invocation(String),
}

pub(crate) type ShellPasteResult = Result<(), ShellPasteError>;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ShellPasteCompletion {
    pub(crate) invocation: ShellPasteResult,
}

/// Read-only foreground facts sampled immediately after InvokeCommand returns.
pub(crate) struct ForegroundSnapshot {
    pub(crate) main_thread: u32,
    pub(crate) current_process: u32,
    pub(crate) foreground_hwnd: isize,
    pub(crate) foreground_thread: u32,
    pub(crate) foreground_process: u32,
    pub(crate) root_owner_hwnd: isize,
    pub(crate) foreground_visible: bool,
    pub(crate) main_enabled: bool,
}

/// No activation or window mutation operation is exposed by this adapter.
pub(crate) trait ForegroundApi {
    fn started_from_main(&self, main_hwnd: isize) -> bool;
    fn snapshot(&self, main_hwnd: isize) -> ForegroundSnapshot;
    fn class_name(&self, hwnd: isize) -> String;

    fn diagnostics_enabled(&self) -> bool {
        crate::perf::is_enabled()
    }

    fn emit_after_invoke(
        &self,
        kind: &'static str,
        fields: &[(&str, mimageviewer_safe_log::SafeValue)],
    ) {
        crate::perf_event!(
            "shell_paste",
            kind,
            seq = 0,
            mimageviewer_safe_log::SafeFields::from_pairs(fields.iter().cloned())
        );
    }
}

fn before_invoke(main_hwnd: isize, api: &dyn ForegroundApi) -> Option<bool> {
    api.diagnostics_enabled()
        .then(|| api.started_from_main(main_hwnd))
}

fn after_invoke(main_hwnd: isize, started_from_main: Option<bool>, api: &dyn ForegroundApi) {
    let Some(started_from_main) = started_from_main else {
        return;
    };
    let snapshot = api.snapshot(main_hwnd);
    let has_foreground = snapshot.foreground_hwnd != 0;
    api.emit_after_invoke(
        "foreground_after_invoke",
        &[
            ("started_from_main", crate::perf_value!(started_from_main)),
            (
                "foreground_class",
                crate::perf_value!(api.class_name(snapshot.foreground_hwnd)),
            ),
            (
                "root_owner_class",
                crate::perf_value!(api.class_name(snapshot.root_owner_hwnd)),
            ),
            (
                "root_owner_is_main",
                crate::perf_value!((snapshot.root_owner_hwnd == main_hwnd)),
            ),
            (
                "foreground_visible",
                crate::perf_value!(snapshot.foreground_visible),
            ),
            ("main_enabled", crate::perf_value!(snapshot.main_enabled)),
            ("foreground_is_null", crate::perf_value!((!has_foreground))),
            (
                "same_thread",
                crate::perf_value!(
                    has_foreground.then_some(snapshot.foreground_thread == snapshot.main_thread)
                ),
            ),
            (
                "same_process",
                crate::perf_value!(
                    has_foreground
                        .then_some(snapshot.foreground_process == snapshot.current_process)
                ),
            ),
        ],
    );
}

pub(crate) struct ShellPasteService {
    state: ServiceState,
    #[cfg(test)]
    test_invoker: Option<(TestInvoker, Box<dyn ForegroundApi + Send>)>,
}

enum ServiceState {
    NotStarted,
    Running(Endpoint),
    Unavailable(String),
}

struct Endpoint {
    sender: mpsc::Sender<PasteRequest>,
    wake: WakeEvent,
}

struct PasteRequest {
    hwnd: isize,
    folder: PathBuf,
    completion: Completion,
}

/// Wake even on worker unwind/disconnection, after closing the result sender.
struct Completion {
    _activity: Option<crate::idle_prepare::owner::IdleActivity>,
    sender: Option<mpsc::Sender<ShellPasteCompletion>>,
    ctx: egui::Context,
}

impl Completion {
    fn finish(mut self, result: ShellPasteCompletion) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(result);
        }
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        drop(self.sender.take());
        self.ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

impl Default for ShellPasteService {
    fn default() -> Self {
        Self {
            state: ServiceState::NotStarted,
            #[cfg(test)]
            test_invoker: None,
        }
    }
}

impl ShellPasteService {
    #[cfg(test)]
    pub(crate) fn submit(
        &mut self,
        hwnd: isize,
        folder: PathBuf,
        ctx: egui::Context,
    ) -> Result<mpsc::Receiver<ShellPasteCompletion>, String> {
        self.submit_with_activity(hwnd, folder, ctx, None)
    }
    pub(crate) fn submit_with_activity(
        &mut self,
        hwnd: isize,
        folder: PathBuf,
        ctx: egui::Context,
        activity: Option<crate::idle_prepare::owner::IdleActivity>,
    ) -> Result<mpsc::Receiver<ShellPasteCompletion>, String> {
        if matches!(self.state, ServiceState::NotStarted) {
            self.state = match self.start_worker() {
                Ok(endpoint) => ServiceState::Running(endpoint),
                Err(error) => ServiceState::Unavailable(error),
            };
        }
        let endpoint = match &self.state {
            ServiceState::Running(endpoint) => endpoint,
            ServiceState::Unavailable(error) => return Err(error.clone()),
            ServiceState::NotStarted => unreachable!(),
        };
        let (sender, receiver) = mpsc::channel();
        endpoint
            .sender
            .send(PasteRequest {
                hwnd,
                folder,
                completion: Completion {
                    _activity: activity,
                    sender: Some(sender),
                    ctx,
                },
            })
            .map_err(|_| "Shell paste worker disconnected".to_owned())?;
        endpoint.wake.signal()?;
        Ok(receiver)
    }

    fn start_worker(&mut self) -> Result<Endpoint, String> {
        #[cfg(test)]
        if let Some((mut invoke, foreground)) = self.test_invoker.take() {
            let (sender, receiver) = mpsc::channel::<PasteRequest>();
            std::thread::Builder::new()
                .name("shell-paste-test".into())
                .spawn(move || {
                    while let Ok(request) = receiver.recv() {
                        let result = crate::native_context_menu::with_invocation_observers(
                            || before_invoke(request.hwnd, foreground.as_ref()),
                            || invoke(request.hwnd, &request.folder),
                            |started| after_invoke(request.hwnd, started, foreground.as_ref()),
                        );
                        request
                            .completion
                            .finish(ShellPasteCompletion { invocation: result });
                    }
                })
                .map_err(|error| format!("Could not start Shell paste worker: {error}"))?;
            return Ok(Endpoint {
                sender,
                wake: WakeEvent::headless(),
            });
        }
        native::start_worker()
    }

    /// Each test owns its invoker and worker; no process-global hook or COM.
    #[cfg(test)]
    pub(crate) fn with_test_invoker(
        invoker: impl FnMut(isize, &std::path::Path) -> ShellPasteResult + Send + 'static,
    ) -> Self {
        Self::with_test_invoker_and_foreground(invoker, NoDiagnosticsForTest)
    }

    #[cfg(test)]
    pub(crate) fn with_test_invoker_and_foreground(
        invoker: impl FnMut(isize, &std::path::Path) -> ShellPasteResult + Send + 'static,
        foreground: impl ForegroundApi + Send + 'static,
    ) -> Self {
        Self {
            state: ServiceState::NotStarted,
            test_invoker: Some((Box::new(invoker), Box::new(foreground))),
        }
    }
}

impl Drop for ShellPasteService {
    fn drop(&mut self) {
        if let ServiceState::Running(endpoint) =
            std::mem::replace(&mut self.state, ServiceState::NotStarted)
        {
            // Disconnect first; the worker then observes shutdown after waking.
            drop(endpoint.sender);
            if let Err(error) = endpoint.wake.signal() {
                crate::log!("shell_paste: shutdown wake failed: {error}");
            }
        }
    }
}

#[cfg(test)]
type TestInvoker = Box<dyn FnMut(isize, &std::path::Path) -> ShellPasteResult + Send + 'static>;

#[cfg(test)]
struct NoDiagnosticsForTest;

#[cfg(test)]
impl ForegroundApi for NoDiagnosticsForTest {
    fn diagnostics_enabled(&self) -> bool {
        false
    }
    fn started_from_main(&self, _: isize) -> bool {
        panic!("diagnostics disabled")
    }
    fn snapshot(&self, _: isize) -> ForegroundSnapshot {
        panic!("diagnostics disabled")
    }
    fn class_name(&self, _: isize) -> String {
        panic!("diagnostics disabled")
    }
}

#[derive(Clone)]
struct WakeEvent {
    #[cfg(windows)]
    handle: Option<std::sync::Arc<std::os::windows::io::OwnedHandle>>,
}

impl WakeEvent {
    #[cfg(test)]
    fn headless() -> Self {
        Self {
            #[cfg(windows)]
            handle: None,
        }
    }

    fn signal(&self) -> Result<(), String> {
        #[cfg(windows)]
        if let Some(handle) = &self.handle {
            use std::os::windows::io::AsRawHandle;
            use windows::Win32::{Foundation::HANDLE, System::Threading::SetEvent};
            unsafe { SetEvent(HANDLE(handle.as_raw_handle())) }
                .map_err(|error| format!("Shell paste wake failed: {error}"))?;
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod native {
    use super::Endpoint;

    pub(super) fn start_worker() -> Result<Endpoint, String> {
        Err("Shell paste is available only on Windows".into())
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::Arc;
    use windows::Win32::{
        Foundation::{HANDLE, HWND, WAIT_FAILED},
        System::{
            Ole::{OleInitialize, OleUninitialize},
            Threading::{CreateEventW, GetCurrentProcessId, INFINITE},
        },
        UI::{
            Input::KeyboardAndMouse::IsWindowEnabled,
            WindowsAndMessaging::{
                DispatchMessageW, GA_ROOTOWNER, GetAncestor, GetClassNameW, GetForegroundWindow,
                GetWindowThreadProcessId, IsWindow, IsWindowVisible, MSG,
                MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
                WM_QUIT,
            },
        },
    };

    struct NativeForeground;

    impl ForegroundApi for NativeForeground {
        fn started_from_main(&self, main_hwnd: isize) -> bool {
            unsafe { GetForegroundWindow() }.0 as isize == main_hwnd
        }

        fn snapshot(&self, main_hwnd: isize) -> ForegroundSnapshot {
            let foreground = unsafe { GetForegroundWindow() };
            let main = HWND(main_hwnd as *mut _);
            let main_valid = unsafe { IsWindow(Some(main)) }.as_bool();
            let main_thread = if main_valid {
                unsafe { GetWindowThreadProcessId(main, None) }
            } else {
                0
            };
            let mut foreground_process = 0;
            let foreground_thread = if foreground.0.is_null() {
                0
            } else {
                unsafe { GetWindowThreadProcessId(foreground, Some(&mut foreground_process)) }
            };
            ForegroundSnapshot {
                main_thread,
                current_process: unsafe { GetCurrentProcessId() },
                foreground_hwnd: foreground.0 as isize,
                foreground_thread,
                foreground_process,
                root_owner_hwnd: if foreground.0.is_null() {
                    0
                } else {
                    unsafe { GetAncestor(foreground, GA_ROOTOWNER) }.0 as isize
                },
                foreground_visible: unsafe { IsWindowVisible(foreground) }.as_bool(),
                main_enabled: unsafe { IsWindowEnabled(main) }.as_bool(),
            }
        }

        fn class_name(&self, foreground_hwnd: isize) -> String {
            if foreground_hwnd == 0 {
                return "<none>".into();
            }
            let mut name = [0_u16; 256];
            let len = unsafe { GetClassNameW(HWND(foreground_hwnd as *mut _), &mut name) };
            String::from_utf16_lossy(&name[..len.max(0) as usize])
        }
    }

    struct OleSta;

    impl Drop for OleSta {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }

    pub(super) fn start_worker() -> Result<Endpoint, String> {
        // Auto-reset is safe: the channel is the queue, the event only wakes it.
        let handle = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|error| format!("Could not create Shell paste wake event: {error}"))?;
        // SAFETY: ownership of this fresh handle moves into OwnedHandle once.
        let handle = Arc::new(unsafe { OwnedHandle::from_raw_handle(handle.0) });
        let wake = WakeEvent {
            handle: Some(handle.clone()),
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("shell-paste".into())
            .spawn(move || run(receiver, handle))
            .map_err(|error| format!("Could not start Shell paste worker: {error}"))?;
        Ok(Endpoint { sender, wake })
    }

    fn run(receiver: mpsc::Receiver<PasteRequest>, wake: Arc<OwnedHandle>) {
        let _ole = match unsafe { OleInitialize(None) } {
            Ok(()) => OleSta,
            Err(error) => {
                let message = format!("Shell paste OLE initialization failed: {error}");
                // Never retry initialization, and never call Shell without OLE.
                while let Ok(request) = receiver.recv() {
                    request.completion.finish(ShellPasteCompletion {
                        invocation: Err(ShellPasteError::Start(message.clone())),
                    });
                }
                return;
            }
        };
        let handles = [HANDLE(wake.as_raw_handle())];
        loop {
            let mut message = MSG::default();
            // Drain before waiting: MsgWait only signals messages not yet seen.
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                if message.message == WM_QUIT {
                    return;
                }
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            // Drain queued requests too, without waiting for another event edge.
            match receiver.try_recv() {
                Ok(request) => {
                    let result = crate::native_context_menu::invoke_shell_folder_background_verb(
                        request.hwnd,
                        &request.folder,
                        crate::native_context_menu::ShellClipboardVerb::Paste,
                        || before_invoke(request.hwnd, &NativeForeground),
                        |started| after_invoke(request.hwnd, started, &NativeForeground),
                    )
                    .map_err(ShellPasteError::Invocation);
                    request
                        .completion
                        .finish(ShellPasteCompletion { invocation: result });
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => return,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            // Keep pumping for Shell transfer proxies even after invocation ends.
            if unsafe { MsgWaitForMultipleObjects(Some(&handles), false, INFINITE, QS_ALLINPUT) }
                == WAIT_FAILED
            {
                crate::log!("shell_paste: message wait failed");
                return;
            }
        }
    }
}

#[cfg(all(test, windows))]
#[path = "shell_paste_native_tests.rs"]
mod native_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn shell_paste_runs_off_caller_and_reuses_worker_after_invocation() {
        let caller = std::thread::current().id();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        let mut service = ShellPasteService::with_test_invoker(move |hwnd, folder| {
            observed.lock().unwrap().push((
                std::thread::current().id(),
                hwnd,
                folder.to_path_buf(),
            ));
            Ok(())
        });
        for folder in ["first", "second"] {
            let result = service
                .submit(42, folder.into(), egui::Context::default())
                .unwrap();
            assert_eq!(
                result.recv_timeout(Duration::from_secs(5)).unwrap(),
                ShellPasteCompletion { invocation: Ok(()) }
            );
        }
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_ne!(calls[0].0, caller);
        assert_eq!(calls[0].0, calls[1].0);
        assert_eq!(calls[0].1, 42);
        assert_eq!(calls[0].2, PathBuf::from("first"));
        assert_eq!(calls[1].2, PathBuf::from("second"));
    }

    #[test]
    fn shell_paste_submission_and_drop_do_not_wait_for_invocation() {
        let (entered, running) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let mut service = ShellPasteService::with_test_invoker(move |_, _| {
            entered.send(()).unwrap();
            blocked.recv().unwrap();
            Err(ShellPasteError::Invocation("expected failure".into()))
        });
        let result = service
            .submit(1, "folder".into(), egui::Context::default())
            .unwrap();
        running.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(service);
        release.send(()).unwrap();
        assert_eq!(
            result.recv_timeout(Duration::from_secs(5)).unwrap(),
            ShellPasteCompletion {
                invocation: Err(ShellPasteError::Invocation("expected failure".into())),
            }
        );
    }

    #[test]
    fn shell_paste_has_no_foreground_mutation_path() {
        let worker = include_str!("shell_paste.rs");
        let handlers = include_str!("app/main_drop.rs");
        let bridge = include_str!("native_context_menu.rs");
        // Split tokens keep this source check from matching its own assertions.
        for forbidden in [
            ["Set", "ForegroundWindow"].concat(),
            ["set_", "foreground"].concat(),
            ["Attach", "ThreadInput"].concat(),
            ["AllowSet", "ForegroundWindow"].concat(),
        ] {
            for (name, source) in [
                ("worker", worker),
                ("handler", handlers),
                ("bridge", bridge),
            ] {
                assert!(!source.contains(&forbidden), "{name} contains {forbidden}");
            }
        }
    }
}
