//! Empty-region native editor fixture: no pixels, activation, input or plugin.
use super::*;
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

pub(crate) struct EditorWindow(HWND);

impl EditorWindow {
    pub(crate) fn new() -> Self {
        let module = unsafe { GetModuleHandleW(None) }.unwrap();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("mIV empty-region VST visibility fixture"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(HINSTANCE(module.0)),
                None,
            )
        }
        .unwrap();
        let window = Self(hwnd);
        let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
        assert!(!region.is_invalid());
        let assigned = unsafe { SetWindowRgn(hwnd, Some(region), false) };
        if assigned == 0 {
            let _ = unsafe { DeleteObject(region.into()) };
        }
        assert_ne!(assigned, 0);
        window
    }

    pub(crate) fn set_visible(&self, visible: bool) {
        let _ = unsafe { ShowWindow(self.0, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
    }

    pub(crate) fn register(&self, bridge: &DspBridge) {
        let mut next = EditorUiSnapshot::default();
        let current = read_editor_ui_snapshot(&bridge.editor_ui_snapshot);
        next.registered_hwnd_pids = current.registered_hwnd_pids.clone();
        next.hwnds.insert(self.0.0 as u64);
        next.registered_hwnd_pids
            .insert(self.0.0 as u64, std::process::id());
        publish_editor_ui_snapshot(&bridge.editor_ui_snapshot, next);
    }
}

#[test]
fn vst_visible_901_any_visible_editor_and_chain_disable_are_scoped() {
    let bridge = DspBridge::new();
    let sibling = DspBridge::new();
    let first = EditorWindow::new();
    let second = EditorWindow::new();
    first.register(&bridge);
    second.register(&bridge);
    second.register(&sibling);
    first.set_visible(true);
    second.set_visible(true);
    first.set_visible(false);
    assert!(
        bridge.has_visible_editor(),
        "the second editor is still visible"
    );
    bridge.disable();
    assert!(!bridge.has_visible_editor());
    assert!(
        sibling.has_visible_editor(),
        "disable only clears its own chain identity"
    );
    second.set_visible(false);
    assert!(!sibling.has_visible_editor());
}

#[test]
fn vst_visible_901_registered_editor_rejects_reused_hwnd_from_another_process() {
    let bridge = DspBridge::new();
    let editor = EditorWindow::new();
    editor.set_visible(true);
    let mut next = EditorUiSnapshot::default();
    next.registered_hwnd_pids.insert(editor.0.0 as u64, 0);
    publish_editor_ui_snapshot(&bridge.editor_ui_snapshot, next);
    assert!(!bridge.has_visible_editor());
}

#[test]
fn vst_visible_901_registered_snapshot_tracks_hidden_slot_close_remove_and_disable() {
    let bridge = DspBridge::new();
    let (host, _commands, events) = Bridge::fake_host_for_test();
    bridge.install_fake_host_for_test(host.clone());
    let editor = EditorWindow::new();
    bridge.set_gui_hwnd(0, editor.0.0 as u64);
    let snapshot = || read_editor_ui_snapshot(&bridge.editor_ui_snapshot);
    assert!(
        snapshot().hwnds.is_empty(),
        "the slot's requested visibility is false"
    );
    assert_eq!(
        snapshot().registered_hwnd_pids.get(&(editor.0.0 as u64)),
        Some(&host.process_id())
    );
    events.emit(Event::GuiUserHidden {
        slot_id: 0,
        container_hwnd: editor.0.0 as u64,
        normal_rect: None,
    });
    bridge.pump_gui_signals();
    assert_eq!(
        snapshot().registered_hwnd_pids.len(),
        1,
        "close hides the retained container"
    );
    bridge.remove_plugin(0);
    assert!(snapshot().registered_hwnd_pids.is_empty());
    bridge.install_fake_host_for_test(host);
    bridge.set_gui_hwnd(0, editor.0.0 as u64);
    assert_eq!(snapshot().registered_hwnd_pids.len(), 1);
    bridge.disable();
    assert!(snapshot().registered_hwnd_pids.is_empty());
}

#[test]
fn vst_visible_901_registered_editor_queries_os_visibility_without_pumping() {
    let bridge = DspBridge::new();
    let sibling = DspBridge::new();
    assert!(!bridge.has_visible_editor());
    let editor = EditorWindow::new();
    editor.register(&bridge);
    assert!(
        !bridge.has_visible_editor(),
        "a created, hidden window is not visible"
    );
    editor.set_visible(true);
    assert!(bridge.has_visible_editor());
    assert!(
        !sibling.has_visible_editor(),
        "another chain does not own this editor"
    );
    editor.set_visible(false);
    assert!(
        !bridge.has_visible_editor(),
        "OS hide is visible before any close signal is pumped"
    );
    editor.set_visible(true);
    assert!(bridge.has_visible_editor());
    drop(editor);
    assert!(
        !bridge.has_visible_editor(),
        "stale registration is not a visible editor"
    );
}

impl Drop for EditorWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

#[test]
fn vst_visible_901_show_all_publishes_first_editor_before_later_attach_finishes() {
    // Exercise the production show-all and attach pipeline. Do not publish a
    // snapshot from the fixture: only the real HWND registration may do that.
    for pending_command in ["query_gui_size", "show_gui"] {
        let bridge = Arc::new(DspBridge::new());
        let (host, commands, events) =
            Bridge::fake_host_with_process_id_for_test(std::process::id());
        bridge.install_fake_host_for_test(Arc::clone(&host));
        bridge.install_fake_host_for_test(host);
        bridge.inner.lock().unwrap().slots[1].slot_id = 1;
        let owner = EditorWindow::new();
        let first = EditorWindow::new();
        let second = EditorWindow::new();
        bridge.register_fullscreen_owner(owner.0.0 as u64);
        let worker_bridge = Arc::clone(&bridge);
        let worker = std::thread::spawn(move || worker_bridge.set_all_guis_visible(true));
        let receive = |expected: &str, slot_id: u64| loop {
            let command = commands.recv_timeout(Duration::from_secs(5)).unwrap();
            if command["cmd"] == expected {
                assert_eq!(command["slot_id"], slot_id);
                break;
            }
            assert_eq!(command["cmd"], "set_gui_topmost");
        };
        let gui_size = || Event::GuiSize {
            width: 1,
            height: 1,
            resizable: false,
        };
        receive("query_gui_size", 0);
        events.emit(gui_size());
        receive("show_gui", 0);
        first.set_visible(true);
        events.emit(Event::GuiAttached {
            width: 1,
            height: 1,
            slot_id: 0,
            container_hwnd: first.0.0 as u64,
            normal_rect: None,
        });
        receive("query_gui_size", 1);
        if pending_command == "show_gui" {
            events.emit(gui_size());
            receive("show_gui", 1);
        }

        // Slot 1 cannot finish until this thread supplies its missing reply.
        // Capture observations, then release/join before asserting, including
        // on the pre-fix tree where the visible registration is missing.
        let first_registered = read_editor_ui_snapshot(&bridge.editor_ui_snapshot)
            .registered_hwnd_pids
            .contains_key(&(first.0.0 as u64));
        let visible_while_pending = bridge.has_visible_editor();
        let inner_is_free = bridge.inner.try_lock().is_ok();
        let snapshot_is_free = bridge.editor_ui_snapshot.try_write().is_ok();
        let later_hwnd_is_unregistered = bridge.inner.lock().unwrap().slots[1].gui_hwnd == 0;
        let still_pending = !worker.is_finished();
        if pending_command == "query_gui_size" {
            events.emit(gui_size());
            receive("show_gui", 1);
        }
        events.emit(Event::GuiAttached {
            width: 1,
            height: 1,
            slot_id: 1,
            container_hwnd: second.0.0 as u64,
            normal_rect: None,
        });
        worker.join().unwrap();
        assert!(still_pending && later_hwnd_is_unregistered);
        assert!(
            first_registered,
            "first HWND must be published before slot 1 {pending_command} completes"
        );
        assert!(
            visible_while_pending,
            "a shown editor must suppress background clicks during slot 1 {pending_command}"
        );
        assert!(
            inner_is_free && snapshot_is_free,
            "native visibility reads must leave locks released"
        );
    }
}
