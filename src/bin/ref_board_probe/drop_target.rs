use super::*;
use windows::{
    Win32::{
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget_Impl,
                ReleaseStgMedium,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
    core::{Ref, Result as WinResult, implement},
};

pub(super) fn new(id: usize) -> IDropTarget {
    Target {
        id,
        has_files: Cell::new(false),
    }
    .into()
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
        unsafe {
            ReleaseStgMedium(&mut self.0);
        }
    }
}

#[implement(IDropTarget)]
struct Target {
    id: usize,
    has_files: Cell<bool>,
}

impl Target_Impl {
    fn guarded(
        &self,
        output: Option<*mut DROPEFFECT>,
        action: impl FnOnce() -> WinResult<()>,
    ) -> WinResult<()> {
        catch_unwind(AssertUnwindSafe(action)).unwrap_or_else(|_| {
            if let Some(output) = output {
                unsafe {
                    if let Some(out) = output.as_mut() {
                        *out = DROPEFFECT_NONE;
                    }
                }
            }
            callback_panic("drop_target");
            Err(E_FAIL.into())
        })
    }

    fn effect(&self, event: &str, point: &POINTL, output: *mut DROPEFFECT) -> WinResult<bool> {
        let out = unsafe { output.as_mut() }.ok_or(E_POINTER)?;
        let offered = out.0;
        *out = DROPEFFECT_NONE;
        let Some(board) = board() else {
            return Ok(false);
        };
        let accepted = self.has_files.get()
            && !board.readonly.get()
            && board.shown.get()
            && !board.stopping.get()
            && offered & DROPEFFECT_COPY.0 != 0;
        if accepted {
            *out = DROPEFFECT_COPY;
        }
        board.log.event(
            event,
            format!(
                "id={} point={},{} readonly={} shown={} has_files={} offered={} effect={}",
                self.id,
                point.x,
                point.y,
                board.readonly.get(),
                board.shown.get(),
                self.has_files.get(),
                offered,
                out.0
            ),
        );
        Ok(accepted)
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        self.guarded(Some(output), || {
            // QueryGetData can reenter USER32/COM. No mutable board borrow is held.
            self.has_files.set(
                data.as_ref()
                    .is_some_and(|data| unsafe { data.QueryGetData(&format()) } == S_OK),
            );
            self.effect("drag_enter", point, output)?;
            Ok(())
        })
    }
    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        self.guarded(Some(output), || {
            self.effect("drag_over", point, output)?;
            Ok(())
        })
    }
    fn DragLeave(&self) -> WinResult<()> {
        self.guarded(None, || {
            self.has_files.set(false);
            if let Some(board) = board() {
                board.log.event("drag_leave", format!("id={}", self.id));
            }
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
            let accepted = self.effect("drop_attempt", point, output)?;
            self.has_files.set(false);
            if !accepted {
                return Ok(());
            }
            let out = unsafe { output.as_mut() }.ok_or(E_POINTER)?;
            *out = DROPEFFECT_NONE;
            let data = data.as_ref().ok_or(E_POINTER)?;
            let medium = Medium(unsafe { data.GetData(&format()) }?);
            if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
                return Err(E_FAIL.into());
            }
            let drop = HDROP(unsafe { medium.0.u.hGlobal }.0);
            let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
            let Some(board) = board() else {
                return Ok(());
            };
            // GetData may have pumped messages, including a direct mode hotkey.
            if board.readonly.get() || !board.shown.get() || board.stopping.get() {
                board
                    .log
                    .event("drop_rejected_after_get_data", format!("id={}", self.id));
                return Ok(());
            }
            for index in 0..count {
                let len = unsafe { DragQueryFileW(drop, index, None) };
                let mut text = vec![0u16; len as usize + 1];
                let copied = unsafe { DragQueryFileW(drop, index, Some(&mut text)) };
                board.log.event(
                    "drop_path",
                    format!(
                        "id={} index={} length={} copied={} path={}",
                        self.id,
                        index,
                        len,
                        copied,
                        quoted(String::from_utf16_lossy(&text[..copied as usize]))
                    ),
                );
            }
            *out = DROPEFFECT_COPY;
            board.log.event(
                "drop_complete",
                format!("id={} count={} effect={}", self.id, count, out.0),
            );
            Ok(())
        })
    }
}
