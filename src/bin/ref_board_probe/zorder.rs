use super::*;

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    // No USER32 calls or message pumping while the enumeration vector is borrowed.
    BOOL::from(
        catch_unwind(AssertUnwindSafe(|| unsafe {
            (&mut *(data.0 as *mut Vec<HWND>)).push(hwnd);
        }))
        .is_ok(),
    )
}

fn rank_text(windows: &[HWND], hwnd: HWND) -> String {
    windows
        .iter()
        .position(|&w| w == hwnd)
        .map_or_else(|| "not_enumerated".into(), |rank| rank.to_string())
}

pub(super) unsafe fn snapshot(board: &Board, reason: &str) {
    unsafe {
        let mut windows = Vec::<HWND>::new();
        let result = EnumWindows(Some(collect), LPARAM(&mut windows as *mut _ as isize));
        if result.is_err() {
            board.log.result("zorder_enum_error", &result);
            return;
        }
        // Ranks include hidden windows and are zero based, in EnumWindows order.
        // This is a USER32 sample, not an atomic desktop/compositor snapshot.
        let front = GetForegroundWindow();
        let (front_pid, front_process) = window_process(front);
        let front_exstyle = GetWindowLongPtrW(front, GWL_EXSTYLE) as u32;
        let samples: Vec<_> = windows
            .iter()
            .map(|&hwnd| {
                (
                    hwnd,
                    IsWindowVisible(hwnd).as_bool(),
                    GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
                )
            })
            .collect();
        for note in board.notes() {
            let rank = windows.iter().position(|&hwnd| hwnd == note.hwnd);
            let mut count = 0;
            let mut first = Vec::new();
            if let Some(rank) = rank {
                for (above_rank, &(hwnd, visible, exstyle)) in samples[..rank].iter().enumerate() {
                    if !visible || exstyle & WS_EX_TOPMOST.0 != 0 {
                        continue;
                    }
                    count += 1;
                    if first.len() < 3 {
                        let mut class = [0u16; 256];
                        let len = GetClassNameW(hwnd, &mut class);
                        let class = if len == 0 {
                            format!(
                                "unavailable:{}",
                                win_error(&windows::core::Error::from_win32())
                            )
                        } else {
                            String::from_utf16_lossy(&class[..len as usize])
                        };
                        let (pid, process) = window_process(hwnd);
                        first.push(serde_json::json!({
                            "rank": above_rank,
                            "hwnd": handle(hwnd),
                            "class": class,
                            "pid": pid,
                            "process": process,
                        }));
                    }
                }
            }
            let exstyle = GetWindowLongPtrW(note.hwnd, GWL_EXSTYLE) as u32;
            board.log.event("zorder", format!(
                "reason={} id={} hwnd={} rank={} visible={} exstyle=0x{:08x} topmost={} foreground={} foreground_rank={} foreground_exstyle=0x{:08x} foreground_topmost={} foreground_pid={} foreground_process={} above_visible_non_topmost_count={} above_visible_non_topmost_first3={}",
                reason, note.id, handle(note.hwnd), rank_text(&windows, note.hwnd),
                IsWindowVisible(note.hwnd).as_bool(), exstyle, exstyle & WS_EX_TOPMOST.0 != 0,
                handle(front), rank_text(&windows, front), front_exstyle, front_exstyle & WS_EX_TOPMOST.0 != 0,
                front_pid, quoted(&front_process),
                rank.map_or_else(|| "not_enumerated".into(), |_| count.to_string()),
                serde_json::Value::Array(first),
            ));
        }
    }
}
