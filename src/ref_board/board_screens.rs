//! Thin, stateless USER32 monitor queries on the board owner thread.
use super::*;
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
            MONITORINFOEXW, MonitorFromPoint, MonitorFromRect,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYSIZEFRAME},
        },
    },
    core::BOOL,
};

pub(super) struct NativeScreens;

fn read_monitor(handle: HMONITOR) -> Result<Monitor, String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) }.as_bool() {
        return Err(format!("GetMonitorInfoW: {:?}", unsafe { GetLastError() }));
    }
    let (mut x, mut y) = (0, 0);
    unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut x, &mut y) }
        .map_err(|error| format!("GetDpiForMonitor: {error:?}"))?;
    let length = info
        .szDevice
        .iter()
        .position(|&value| value == 0)
        .unwrap_or(info.szDevice.len());
    let work = info.monitorInfo.rcWork;
    let monitor = Monitor {
        device: String::from_utf16_lossy(&info.szDevice[..length]),
        work_rect: [work.left, work.top, work.right, work.bottom],
        dpi: x,
    };
    if !monitor.work_area().is_valid() || x == 0 {
        return Err("invalid monitor work area/DPI".into());
    }
    Ok(monitor)
}

#[derive(Default)]
struct Enumeration {
    monitors: Vec<Monitor>,
    error: Option<String>,
    panic: Option<Box<dyn std::any::Any + Send>>,
}

unsafe extern "system" fn enumerate(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let output = unsafe { &mut *(data.0 as *mut Enumeration) };
    match catch_unwind(AssertUnwindSafe(|| {
        let monitor = read_monitor(handle)?;
        output.monitors.push(monitor);
        Ok::<(), String>(())
    })) {
        Ok(Ok(())) => true.into(),
        Ok(Err(error)) => {
            output.error = Some(error);
            false.into()
        }
        Err(panic) => {
            output.panic = Some(panic);
            false.into()
        }
    }
}

impl ScreenSource for NativeScreens {
    fn grip_metrics(&mut self, dpi: u32) -> super::super::super::geometry::GripMetrics {
        use super::super::super::geometry::GripMetrics;
        let (x, y, padding) = unsafe {
            (
                GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi),
                GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi),
                GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi),
            )
        };
        GripMetrics::from_system(dpi, x, y, padding).unwrap_or_else(|| {
            crate::logger::log(format!("[RefBoard] resize metrics unavailable: dpi={dpi} frame={x},{y} padding={padding}; using expected Windows frame"));
            GripMetrics::assumed(dpi)
        })
    }
    fn monitor_for(
        &mut self,
        window: super::super::super::geometry::WindowGeometry,
    ) -> Result<Monitor, String> {
        let rect = RECT {
            left: window.rect.x.round() as i32,
            top: window.rect.y.round() as i32,
            right: (window.rect.x + window.rect.width).round() as i32,
            bottom: (window.rect.y + window.rect.height).round() as i32,
        };
        read_monitor(unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) })
    }
    fn cursor_position(&mut self) -> Result<super::super::super::geometry::Point, String> {
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) }.map_err(|error| format!("GetCursorPos: {error:?}"))?;
        Ok(super::super::super::geometry::Point {
            x: f64::from(point.x),
            y: f64::from(point.y),
        })
    }
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        let mut output = Enumeration::default();
        let result = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(enumerate),
                LPARAM(&mut output as *mut _ as isize),
            )
        };
        if let Some(panic) = output.panic {
            std::panic::resume_unwind(panic);
        }
        if let Some(error) = output.error {
            return Err(error);
        }
        if !result.as_bool() {
            return Err(format!("EnumDisplayMonitors: {:?}", unsafe {
                GetLastError()
            }));
        }
        Ok(output.monitors)
    }

    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) }.map_err(|error| format!("GetCursorPos: {error:?}"))?;
        read_monitor(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) })
    }
}
