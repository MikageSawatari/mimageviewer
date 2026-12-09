//! Thread-affine, non-cancellable progress window before eframe exists.
use std::sync::Arc;

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{COLOR_WINDOW, CreateFontIndirectW, DeleteObject, HBRUSH, HFONT},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
                SetThreadDpiAwarenessContext, SystemParametersInfoForDpi,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use super::Progress;

/// Startup precedes winit's DPI setup. Apply awareness only while querying DPI
/// and creating this window, then restore the caller even if creation fails.
struct ThreadDpiContext(DPI_AWARENESS_CONTEXT);

impl ThreadDpiContext {
    fn enter() -> Result<Self, String> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.0.is_null() {
            return Err(format!(
                "SetThreadDpiAwarenessContext: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self(previous))
    }
}

impl Drop for ThreadDpiContext {
    fn drop(&mut self) {
        let _ = unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Geometry {
    client_width: i32,
    client_height: i32,
    label_left: i32,
    label_top: i32,
    label_width: i32,
    label_height: i32,
}

fn geometry(dpi: u32) -> Geometry {
    let dpi = if dpi == 0 { 96 } else { dpi };
    let scale = |value: u32| ((u64::from(value) * u64::from(dpi) + 48) / 96) as i32;
    let client_width = scale(470);
    let client_height = scale(140);
    let label_left = scale(24);
    let label_top = scale(20);
    Geometry {
        client_width,
        client_height,
        label_left,
        label_top,
        label_width: client_width - 2 * label_left,
        label_height: client_height - 2 * label_top,
    }
}

/// The system message font already includes the requested DPI. Keep it alive
/// until the static control has been destroyed, including creation failures.
struct MessageFont(HFONT);

impl MessageFont {
    fn create(dpi: u32) -> Result<Self, String> {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        unsafe {
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS.0,
                metrics.cbSize,
                Some((&mut metrics as *mut NONCLIENTMETRICSW).cast()),
                0,
                dpi,
            )
        }
        .map_err(|error| format!("SystemParametersInfoForDpi: {error}"))?;
        let font = unsafe { CreateFontIndirectW(&metrics.lfMessageFont) };
        if font.is_invalid() {
            return Err(format!(
                "CreateFontIndirectW: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self(font))
    }
}

impl Drop for MessageFont {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

struct State {
    progress: Arc<Progress>,
    label: HWND,
}

pub(super) struct ProgressWindow {
    hwnd: HWND,
    state: Box<State>,
    font: MessageFont,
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
        // HWNDs retain their creation context; Windows automatically applies it
        // when invoking their wndproc, so this guard need not outlive create().
        // https://learn.microsoft.com/windows/win32/hidpi/high-dpi-improvements-for-desktop-applications
        let _dpi = ThreadDpiContext::enter()?;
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
        let dpi = unsafe { GetDpiForSystem() };
        let dpi = if dpi == 0 { 96 } else { dpi };
        let geometry = geometry(dpi);
        let style = WS_CAPTION | WS_BORDER;
        let ex_style = WS_EX_DLGMODALFRAME;
        let mut rect = RECT {
            right: geometry.client_width,
            bottom: geometry.client_height,
            ..Default::default()
        };
        unsafe { AdjustWindowRectExForDpi(&mut rect, style, false, ex_style, dpi) }
            .map_err(|error| format!("AdjustWindowRectExForDpi: {error}"))?;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let font = MessageFont::create(dpi)?;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class.lpszClassName,
                w!("mIV"),
                style,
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
                geometry.label_left,
                geometry.label_top,
                geometry.label_width,
                geometry.label_height,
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
        // Once the child exists, this owner also handles a failed SetTimer.
        // Its Drop destroys the child before the owned HFONT is released.
        let mut window = Self {
            hwnd,
            state: Box::new(State { progress, label }),
            font,
            _thread_affine: std::marker::PhantomData,
        };
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                (&mut *window.state as *mut State) as isize,
            );
            SendMessageW(
                label,
                WM_SETFONT,
                Some(WPARAM(window.font.0.0 as usize)),
                Some(LPARAM(1)),
            );
            if SetTimer(Some(hwnd), 1, 200, None) == 0 {
                return Err("SetTimer failed".to_owned());
            }
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(1)), Some(LPARAM(0)));
        }
        Ok(window)
    }
}

impl Drop for ProgressWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), 1);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
        // The callback state and font fields drop after the native window and
        // its child have finished processing their synchronous destroy messages.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_tag_upgrade_window_geometry_scales_client_and_label_at_96_144_192_dpi() {
        for (dpi, client, label) in [
            (96, (470, 140), (24, 20, 422, 100)),
            (144, (705, 210), (36, 30, 633, 150)),
            (192, (940, 280), (48, 40, 844, 200)),
        ] {
            let geometry = geometry(dpi);
            assert_eq!((geometry.client_width, geometry.client_height), client);
            assert_eq!(
                (
                    geometry.label_left,
                    geometry.label_top,
                    geometry.label_width,
                    geometry.label_height
                ),
                label,
            );
            assert_eq!(
                geometry.client_width - geometry.label_left - geometry.label_width,
                geometry.label_left
            );
            assert_eq!(
                geometry.client_height - geometry.label_top - geometry.label_height,
                geometry.label_top
            );
        }
    }

    #[test]
    fn auto_tag_upgrade_window_geometry_uses_96_dpi_when_dpi_is_unavailable() {
        assert_eq!(geometry(0), geometry(96));
    }
}
