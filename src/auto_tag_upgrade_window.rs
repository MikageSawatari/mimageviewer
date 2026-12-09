//! Thread-affine, non-cancellable progress window before eframe exists.
use std::sync::Arc;

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{COLOR_WINDOW, DEFAULT_GUI_FONT, GetStockObject, HBRUSH},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

use super::Progress;

struct State {
    progress: Arc<Progress>,
    label: HWND,
}

pub(super) struct ProgressWindow {
    hwnd: HWND,
    state: Box<State>,
    _thread_affine: std::marker::PhantomData<std::rc::Rc<()>>,
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match message {
        // Closing this informational window must never cancel, hide or detach
        // a migration. There is deliberately no close button or system menu.
        WM_CLOSE => LRESULT(0),
        WM_TIMER => {
            let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const State;
            if let Some(state) = unsafe { state.as_ref() } {
                let label: Vec<u16> = format!(
                    "AI タグの保存形式を更新しています\n\n{}",
                    state.progress.label()
                )
                .encode_utf16()
                .chain(Some(0))
                .collect();
                let _ = unsafe { SetWindowTextW(state.label, PCWSTR(label.as_ptr())) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wp, lp) },
    }
}

impl ProgressWindow {
    pub(super) fn create(progress: Arc<Progress>) -> Result<Self, String> {
        let module = unsafe { GetModuleHandleW(None) }.map_err(|error| error.to_string())?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as *mut _),
            lpszClassName: w!("mIV.AutoTagUpgrade"),
            ..Default::default()
        };
        if unsafe { RegisterClassExW(&class) } == 0
            && std::io::Error::last_os_error().raw_os_error() != Some(1410)
        {
            return Err(format!(
                "RegisterClassExW: {}",
                std::io::Error::last_os_error()
            ));
        }
        let width = 470;
        let height = 160;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_DLGMODALFRAME,
                class.lpszClassName,
                w!("mIV"),
                WS_CAPTION | WS_BORDER,
                (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
                (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
                width,
                height,
                None,
                None,
                Some(module.into()),
                None,
            )
        }
        .map_err(|error| error.to_string())?;
        let label = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("AI タグの保存形式を更新しています"),
                WS_CHILD | WS_VISIBLE,
                24,
                20,
                420,
                100,
                Some(hwnd),
                None,
                Some(module.into()),
                None,
            )
        } {
            Ok(label) => label,
            Err(error) => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(error.to_string());
            }
        };
        let mut state = Box::new(State { progress, label });
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *state as *mut State) as isize);
            SendMessageW(
                label,
                WM_SETFONT,
                Some(WPARAM(GetStockObject(DEFAULT_GUI_FONT).0 as usize)),
                Some(LPARAM(1)),
            );
            if SetTimer(Some(hwnd), 1, 200, None) == 0 {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
                return Err("SetTimer failed".to_owned());
            }
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(1)), Some(LPARAM(0)));
        }
        Ok(Self {
            hwnd,
            state,
            _thread_affine: std::marker::PhantomData,
        })
    }
}

impl Drop for ProgressWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), 1);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
        // Keep the callback state alive until all synchronous window messages end.
        let _ = &self.state;
    }
}

pub(super) fn pump() {
    let mut message = MSG::default();
    for _ in 0..64 {
        if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            break;
        }
        let _ = unsafe { TranslateMessage(&message) };
        unsafe { DispatchMessageW(&message) };
    }
}
