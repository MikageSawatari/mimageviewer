//! Per-item OLE registration. IDataObject and STGMEDIUM never leave the board
//! STA; only owned paths and the origin captured at Drop entry are submitted.
use super::{Driver, HWND};
use crate::ref_board::board_perf::{Kind, measure};
use crate::ref_board::{board_state::ExternalInputKind, drop_input, geometry::Point};
use std::{
    cell::Cell,
    os::windows::ffi::OsStringExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    rc::{Rc, Weak},
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_POINTER, HGLOBAL, POINTL, S_OK},
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL},
            Memory::GlobalSize,
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget,
                IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DROPFILES, DragQueryFileW, HDROP},
    },
    core::{Ref, Result as WinResult, implement},
};

/// Owned by ItemWindow and revoked before its HWND/user data is destroyed.
pub(super) struct Registration {
    hwnd: HWND,
    _target: IDropTarget,
}

impl Registration {
    pub fn new(hwnd: HWND, driver: &Rc<Driver>) -> WinResult<Self> {
        let target: IDropTarget = Target {
            driver: Rc::downgrade(driver),
            has_files: Cell::new(false),
        }
        .into();
        unsafe { RegisterDragDrop(hwnd, &target) }?;
        Ok(Self {
            hwnd,
            _target: target,
        })
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Err(error) = unsafe { RevokeDragDrop(self.hwnd) } {
            crate::logger::log(format!("[RefBoard] RevokeDragDrop: {error:?}"));
        }
    }
}

fn format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        measure(Kind::DropReleaseMedium, || unsafe {
            ReleaseStgMedium(&mut self.0)
        });
    }
}

fn paths(data: &IDataObject) -> WinResult<Vec<PathBuf>> {
    let medium = Medium(measure(Kind::DropGetData, || unsafe {
        data.GetData(&format())
    })?);
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return Err(E_FAIL.into());
    }
    paths_from_global(unsafe { medium.0.u.hGlobal })
}

fn paths_from_global(global: HGLOBAL) -> WinResult<Vec<PathBuf>> {
    let _timing = crate::ref_board::board_perf::Span::new(Kind::DropPaths);
    // An external IDataObject can advertise CF_HDROP yet return an empty or
    // truncated HGLOBAL. DragQueryFileW requires a DROPFILES structure; reject
    // absent storage before handing that handle to Shell, as clipboard reads do.
    if unsafe { GlobalSize(global) } < std::mem::size_of::<DROPFILES>() {
        return Err(E_FAIL.into());
    }
    let hdrop = HDROP(global.0);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let mut paths = Vec::new();
    for index in 0..count {
        let length = unsafe { DragQueryFileW(hdrop, index, None) };
        if length == 0 {
            return Err(E_FAIL.into());
        }
        let mut wide = vec![0; length as usize + 1];
        if unsafe { DragQueryFileW(hdrop, index, Some(&mut wide)) } != length {
            return Err(E_FAIL.into());
        }
        paths.push(PathBuf::from(std::ffi::OsString::from_wide(
            &wide[..length as usize],
        )));
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        Foundation::GlobalFree,
        System::Memory::{GMEM_MOVEABLE, GlobalAlloc},
    };

    struct Global(HGLOBAL);
    impl Drop for Global {
        fn drop(&mut self) {
            let _ = unsafe { GlobalFree(Some(self.0)) };
        }
    }

    #[test]
    fn empty_drop_hglobal_is_rejected_before_shell_queries() {
        assert!(paths_from_global(HGLOBAL::default()).is_err());
        // A zero-byte movable allocation is a real discarded HGLOBAL, not an
        // invalid pointer. Never put it on the clipboard or enter an OLE loop.
        let global = Global(unsafe { GlobalAlloc(GMEM_MOVEABLE, 0) }.unwrap());
        assert_eq!(unsafe { GlobalSize(global.0) }, 0);
        assert!(paths_from_global(global.0).is_err());
    }

    #[test]
    fn short_drop_hglobal_is_rejected_before_shell_queries() {
        let global = Global(unsafe { GlobalAlloc(GMEM_MOVEABLE, 4) }.unwrap());
        let size = unsafe { GlobalSize(global.0) };
        // GlobalAlloc may round the allocation. Verify the actual native size,
        // rather than assuming that the requested four bytes were retained.
        assert!(
            size > 0 && size < std::mem::size_of::<DROPFILES>(),
            "unexpected allocation size: {size}"
        );
        assert!(paths_from_global(global.0).is_err());
    }
}

#[implement(IDropTarget, Agile = false)]
struct Target {
    driver: Weak<Driver>,
    // Format availability is an OLE drag-session fact, never board admission.
    has_files: Cell<bool>,
}

impl Target_Impl {
    fn guarded(
        &self,
        output: Option<*mut DROPEFFECT>,
        action: impl FnOnce() -> WinResult<()>,
    ) -> WinResult<()> {
        catch_unwind(AssertUnwindSafe(action)).unwrap_or_else(|_| {
            self.has_files.set(false);
            if let Some(output) = output {
                unsafe {
                    if let Some(output) = output.as_mut() {
                        *output = DROPEFFECT_NONE;
                    }
                }
            }
            if let Some(driver) = self.driver.upgrade() {
                driver.fail();
            }
            Err(E_FAIL.into())
        })
    }

    fn effect(&self, output: *mut DROPEFFECT) -> WinResult<()> {
        let output = unsafe { output.as_mut() }.ok_or(E_POINTER)?;
        let accepts_input = self.driver.upgrade().is_some_and(|driver| {
            driver
                .accepts_external_input(ExternalInputKind::Drop)
                .is_some()
        });
        *output = if drop_input::accepts_copy(output.0, self.has_files.get(), accepts_input) {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        Ok(())
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        self.guarded(Some(output), || {
            // QueryGetData may pump messages. No engine/host borrow spans it;
            // ask the reducer only after the call has returned.
            self.has_files.set(false);
            self.has_files.set(data.as_ref().is_some_and(|data| {
                measure(Kind::DropQueryData, || unsafe {
                    data.QueryGetData(&format())
                }) == S_OK
            }));
            self.effect(output)
        })
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        self.guarded(Some(output), || self.effect(output))
    }

    fn DragLeave(&self) -> WinResult<()> {
        self.guarded(None, || {
            self.has_files.set(false);
            Ok(())
        })
    }

    fn Drop(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        self.guarded(Some(output), || {
            let output = unsafe { output.as_mut() }.ok_or(E_POINTER)?;
            let offered = output.0;
            *output = DROPEFFECT_NONE;
            let has_files = self.has_files.replace(false);
            let Some(driver) = self.driver.upgrade() else {
                return Ok(());
            };
            // Capture before GetData (or any other pumping COM call). A switch
            // during GetData must not replace this origin with the new board.
            let origin = driver.accepts_external_input(ExternalInputKind::Drop);
            if !drop_input::accepts_copy(offered, has_files, origin.is_some()) {
                return Ok(());
            }
            let origin = origin.unwrap();
            let point = Point {
                x: f64::from(point.x),
                y: f64::from(point.y),
            };
            let monitor = match driver.monitor_at(point) {
                Ok(monitor) => monitor,
                Err(error) => {
                    driver.report_placement_failure(
                        crate::ref_board::notices::NoticeSource::Placement(point),
                        &error,
                    );
                    return Ok(());
                }
            };
            let data = data.as_ref().ok_or(E_POINTER)?;
            let paths = match paths(data) {
                Ok(paths) => paths,
                Err(error) => {
                    driver.report_placement_failure(
                        crate::ref_board::notices::NoticeSource::Placement(point),
                        &format!("IDataObject::GetData(CF_HDROP): {error:?}"),
                    );
                    return Ok(());
                }
            };
            if !paths.is_empty() {
                // Directory/type inspection runs on the same FIFO preparation
                // worker. Only paths cross this boundary; never IDataObject.
                // Its reply retains this origin and creates per-image Places.
                driver.place_drop_paths(paths, point, monitor, origin);
                *output = DROPEFFECT_COPY;
            }
            Ok(())
        })
    }
}
