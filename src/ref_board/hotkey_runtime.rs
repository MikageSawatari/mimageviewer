//! Registration and menu models are testable without USER32.
use super::{
    board_state::{Command, RuntimeDisplayState, ShownPhase},
    hotkey::Hotkeys,
    model::OperationMode,
    service::*,
};

// Stable USER32 values, kept here so routing is testable without an OS hook.
pub(super) const MENU_MESSAGE_CONTEXT: i32 = 2; // MSGF_MENU
pub(super) const HOTKEY_MESSAGE: u32 = 0x0312; // WM_HOTKEY

/// A consumed menu hotkey must not subsequently reach WndProc a second time.
/// Unrelated contexts, windows, messages and IDs continue down the hook chain.
pub(super) fn menu_hotkey_input(
    code: i32,
    window: isize,
    control: isize,
    message: u32,
    id: usize,
) -> Option<HotkeyAction> {
    if code != MENU_MESSAGE_CONTEXT
        || control == 0
        || window != control
        || message != HOTKEY_MESSAGE
    {
        return None;
    }
    HotkeyAction::from_id(id)
}

pub(crate) trait HotkeyRegistrar {
    fn unregister(&mut self, id: i32);
    fn register(&mut self, id: i32, modifiers: u32, key: u32) -> Result<(), u32>;
}

#[derive(Default)]
pub(super) struct Registrations {
    attempted: Vec<i32>,
}
impl Registrations {
    pub fn clear(&mut self, registrar: &mut dyn HotkeyRegistrar) {
        for id in self.attempted.drain(..) {
            registrar.unregister(id);
        }
    }
    pub fn apply(
        &mut self,
        keys: Hotkeys,
        registrar: &mut dyn HotkeyRegistrar,
    ) -> (Vec<HotkeyRegistration>, Vec<RefBoardNotification>) {
        self.clear(registrar);
        let mut notices = Vec::new();
        let statuses = hotkey_entries(keys)
            .into_iter()
            .enumerate()
            .map(|(index, (action, key))| {
                let mut error_code = None;
                let registered = match key.registration() {
                    Ok(None) => None,
                    Ok(Some((modifiers, vk))) => {
                        let id = index as i32 + 1;
                        self.attempted.push(id);
                        let result = registrar.register(id, modifiers, vk);
                        if let Err(error) = result {
                            error_code = Some(error);
                            crate::logger::log(format!(
                                "[RefBoard] RegisterHotKey {action:?} {key}: GetLastError={error}"
                            ));
                            notices.push(RefBoardNotification::HotkeyFailed { action, key });
                        }
                        Some(result.is_ok())
                    }
                    Err(error) => {
                        crate::logger::log(format!(
                            "[RefBoard] invalid hotkey {action:?}: {error:?}"
                        ));
                        notices.push(RefBoardNotification::HotkeyFailed { action, key });
                        Some(false)
                    }
                };
                HotkeyRegistration {
                    action,
                    key,
                    registered,
                    error_code,
                }
            })
            .collect();
        (statuses, notices)
    }
}

pub(super) fn apply_hotkeys(
    keys: Hotkeys,
    registrations: &mut Registrations,
    registrar: &mut dyn HotkeyRegistrar,
    snapshot: &mut RefBoardSnapshot,
    service: &RefBoardService,
    source: super::notices::NoticeSource,
) {
    let (statuses, notices) = registrations.apply(keys, registrar);
    snapshot.hotkeys = statuses;
    for notice in notices {
        service.notify_from(notice, source);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MenuEntry {
    pub id: u32,
    pub label: String,
    pub checked: bool,
    pub action: MenuAction,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuAction {
    Command(Command),
    OpenMain(OpenMain),
    Disabled,
    Submenu(Vec<MenuEntry>),
    Separator,
}

impl MenuEntry {
    pub fn leaf(
        id: u32,
        label: impl Into<String>,
        checked: bool,
        command: Option<Command>,
    ) -> Self {
        Self {
            id,
            label: label.into(),
            checked,
            action: command.map_or(MenuAction::Disabled, MenuAction::Command),
        }
    }
    pub fn submenu(label: impl Into<String>, entries: Vec<MenuEntry>) -> Self {
        Self {
            id: 0,
            label: label.into(),
            checked: false,
            action: MenuAction::Submenu(entries),
        }
    }
    pub fn separator() -> Self {
        Self {
            id: 0,
            label: String::new(),
            checked: false,
            action: MenuAction::Separator,
        }
    }
    pub fn command(&self) -> Option<&Command> {
        if let MenuAction::Command(command) = &self.action {
            Some(command)
        } else {
            None
        }
    }
}

pub(super) fn menu_entries(snapshot: &RefBoardSnapshot) -> Vec<MenuEntry> {
    use super::board_menu::{BoardMenuAction as A, BoardMenuKind as K, board_menu_items};
    board_menu_items(snapshot, snapshot.capture_available)
        .into_iter()
        .map(|row| {
            let action = match row.kind {
                K::Header | K::Disabled => MenuAction::Disabled,
                K::Separator => MenuAction::Separator,
                K::Action(A::OpenMain(kind)) => MenuAction::OpenMain(kind),
                K::Action(action) => MenuAction::Command(match action {
                    A::CaptureRegion => Command::CaptureRegion,
                    A::Recall => Command::RecallOffscreen,
                    A::Gather => Command::GatherAll,
                    A::BringToFront => Command::BringToFront,
                    A::ToggleDisplay => Command::ToggleDisplay,
                    A::ToggleMode => Command::ToggleMode,
                    A::Switch(id) => Command::Switch(id),
                    A::OpenMain(_) => unreachable!(),
                }),
            };
            let mut label = row.label.replace('&', "&&");
            if let Some(shortcut) = row.shortcut {
                label.push('\t');
                label.push_str(&shortcut);
            }
            MenuEntry {
                id: row.id,
                label,
                checked: row.checked,
                action,
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuSelection {
    Board(Command),
    OpenMain(OpenMain),
    None,
}

pub(super) fn menu_selection(entries: &[MenuEntry], id: u32) -> MenuSelection {
    if id == 0 {
        return MenuSelection::None;
    }
    for entry in entries {
        match &entry.action {
            MenuAction::Command(command) if entry.id == id => {
                return MenuSelection::Board(command.clone());
            }
            MenuAction::OpenMain(kind) if entry.id == id => return MenuSelection::OpenMain(*kind),
            MenuAction::Submenu(children) => {
                let selected = menu_selection(children, id);
                if selected != MenuSelection::None {
                    return selected;
                }
            }
            _ => {}
        }
    }
    MenuSelection::None
}

pub(super) fn menu_command(entries: &[MenuEntry], id: u32) -> Option<Command> {
    match menu_selection(entries, id) {
        MenuSelection::Board(command) => Some(command),
        _ => None,
    }
}

/// Run after selection resolution, while the menu owner still has foreground rights.
pub(super) fn finish_menu_selection(
    selection: &MenuSelection,
    restore: impl FnOnce(),
    open_main: impl FnOnce(OpenMain),
    hide: impl FnOnce(),
) {
    if let MenuSelection::OpenMain(kind) = selection {
        open_main(*kind);
    } else {
        restore();
    }
    hide();
}

pub(super) trait MenuLoop {
    /// Resolve after TrackPopupMenu, BEFORE restoring foreground or hiding.
    fn show(
        &mut self,
        entries: &[MenuEntry],
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String>;
}

#[cfg(test)]
mod tests {
    use super::super::{
        hotkey::Hotkey,
        model::{Workspace, WorkspaceId},
    };
    use super::*;

    #[test]
    fn manager_menu_separators_zero_boards_and_access_keys_are_unambiguous() {
        for count in [0, 1, 9, 12] {
            let snapshot = RefBoardSnapshot {
                availability: Availability::Available,
                workspaces: (0..count)
                    .map(|id| Workspace {
                        id: WorkspaceId(id),
                        name: format!("board & {id}"),
                        sort_order: id,
                        topmost: false,
                    })
                    .collect(),
                ..Default::default()
            };
            let entries = menu_entries(&snapshot);
            assert!(matches!(entries[0].action, MenuAction::Disabled));
            assert_eq!(
                menu_selection(&entries, entries[1].id),
                MenuSelection::OpenMain(OpenMain::Settings)
            );
            let mode = entries.iter().position(|r| r.id == 2).unwrap();
            assert!(matches!(entries[mode + 1].action, MenuAction::Separator));
            assert!(matches!(
                entries[entries.len() - 2].action,
                MenuAction::Separator
            ));
            assert_eq!(
                menu_selection(&entries, entries.last().unwrap().id),
                MenuSelection::OpenMain(OpenMain::Manager)
            );
            for row in &entries {
                assert!(!row.label.contains("(&"));
                if row
                    .command()
                    .is_some_and(|c| matches!(c, Command::Switch(_)))
                {
                    assert!(row.label.contains("&&"));
                }
            }
        }
    }

    #[test]
    fn menu_filter_routes_only_board_hotkeys_in_menu_context() {
        let control = 42;
        for (index, action) in HotkeyAction::ALL.into_iter().enumerate() {
            assert_eq!(
                menu_hotkey_input(
                    MENU_MESSAGE_CONTEXT,
                    control,
                    control,
                    HOTKEY_MESSAGE,
                    index + 1
                ),
                Some(action)
            );
        }
        for code in [-1, 0, 1, 3] {
            assert_eq!(
                menu_hotkey_input(code, control, control, HOTKEY_MESSAGE, 1),
                None
            );
        }
        for window in [0, 41, 43] {
            assert_eq!(
                menu_hotkey_input(MENU_MESSAGE_CONTEXT, window, control, HOTKEY_MESSAGE, 1),
                None
            );
        }
        for message in [0, 0x0100, 0x0104, 0x0201] {
            assert_eq!(
                menu_hotkey_input(MENU_MESSAGE_CONTEXT, control, control, message, 1),
                None
            );
        }
        for id in [0, 7, usize::MAX] {
            assert_eq!(
                menu_hotkey_input(MENU_MESSAGE_CONTEXT, control, control, HOTKEY_MESSAGE, id),
                None
            );
        }
        assert_eq!(
            menu_hotkey_input(MENU_MESSAGE_CONTEXT, 0, 0, HOTKEY_MESSAGE, 1),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn menu_filter_constants_match_user32_without_installing_hook() {
        use windows::Win32::UI::WindowsAndMessaging::{MSGF_MENU, WM_HOTKEY};
        assert_eq!(MENU_MESSAGE_CONTEXT, MSGF_MENU as i32);
        assert_eq!(HOTKEY_MESSAGE, WM_HOTKEY);
    }

    #[test]
    fn recovery_menu_entries_use_counts_g_a_and_stable_command_ids_in_both_modes() {
        for mode in [OperationMode::Movable, OperationMode::ViewOnly] {
            for offscreen in [0, 1, 7] {
                let snapshot = RefBoardSnapshot {
                    availability: Availability::Available,
                    display: Some(RuntimeDisplayState::Shown {
                        workspace: WorkspaceId(1),
                        phase: ShownPhase::Ready,
                    }),
                    mode,
                    shown_item_count: 10,
                    offscreen_item_count: offscreen,
                    workspaces: vec![Workspace {
                        id: WorkspaceId(1),
                        name: "board".into(),
                        topmost: false,
                        sort_order: 0,
                    }],
                    ..Default::default()
                };
                let entries = menu_entries(&snapshot);
                let gather = entries.iter().find(|entry| entry.id == 4).unwrap();
                assert_eq!(gather.label, "すべての付箋をこの画面に集める");
                assert_eq!(menu_command(&entries, gather.id), Some(Command::GatherAll));
                if offscreen == 0 {
                    assert_eq!(menu_command(&entries, 3), None);
                    assert_eq!(entries[4].id, 4);
                } else {
                    assert_eq!(
                        entries[4].label,
                        format!("画面外の付箋を引き寄せる ({offscreen} 枚)")
                    );
                    assert_eq!(
                        menu_command(&entries, entries[4].id),
                        Some(Command::RecallOffscreen)
                    );
                }
                assert_eq!(menu_command(&entries, 1), Some(Command::ToggleDisplay));
                assert_eq!(menu_command(&entries, 2), Some(Command::ToggleMode));
                assert_eq!(
                    menu_command(&entries, 6),
                    Some(Command::Switch(WorkspaceId(1)))
                );
            }
        }
    }

    #[test]
    fn recovery_entries_are_absent_when_hidden_loading_or_without_windows() {
        for display in [
            None,
            Some(RuntimeDisplayState::Empty),
            Some(RuntimeDisplayState::Hidden(WorkspaceId(1))),
            Some(RuntimeDisplayState::Shown {
                workspace: WorkspaceId(1),
                phase: ShownPhase::Loading(super::super::board_state::Ticket(1)),
            }),
            Some(RuntimeDisplayState::Shown {
                workspace: WorkspaceId(1),
                phase: ShownPhase::Ready,
            }),
        ] {
            let snapshot = RefBoardSnapshot {
                availability: Availability::Available,
                display,
                shown_item_count: if matches!(
                    display,
                    Some(RuntimeDisplayState::Shown {
                        phase: ShownPhase::Ready,
                        ..
                    })
                ) {
                    0
                } else {
                    9
                },
                offscreen_item_count: 9,
                ..Default::default()
            };
            let entries = menu_entries(&snapshot);
            assert_eq!(menu_command(&entries, 3), None);
            assert_eq!(menu_command(&entries, 4), None);
        }
    }

    #[test]
    fn native_capture_selection_uses_snapshot_admission_and_successful_shortcut() {
        let mut snapshot = RefBoardSnapshot {
            availability: Availability::Available,
            hotkeys: vec![HotkeyRegistration {
                action: HotkeyAction::CaptureRegion,
                key: "Ctrl+Shift+Alt+C".parse().unwrap(),
                registered: Some(true),
                error_code: None,
            }],
            ..Default::default()
        };
        for available in [false, true] {
            snapshot.capture_available = available;
            let entries = menu_entries(&snapshot);
            let capture = &entries[3];
            assert_eq!(capture.label, "範囲を取り込む\tCtrl+Shift+Alt+C");
            assert_eq!(
                menu_selection(&entries, capture.id),
                if available {
                    MenuSelection::Board(Command::CaptureRegion)
                } else {
                    MenuSelection::None
                }
            );
        }
    }

    #[derive(Default)]
    struct Registrar {
        calls: Vec<(bool, i32)>,
        fail: Option<i32>,
    }
    impl HotkeyRegistrar for Registrar {
        fn unregister(&mut self, id: i32) {
            self.calls.push((false, id));
        }
        fn register(&mut self, id: i32, mods: u32, _: u32) -> Result<(), u32> {
            assert_ne!(mods & 0x4000, 0);
            self.calls.push((true, id));
            if self.fail == Some(id) {
                Err(1409)
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn replaces_all_old_registrations_before_new_and_reports_key_and_failure() {
        let mut registrations = Registrations::default();
        let mut registrar = Registrar::default();
        let keys = Hotkeys {
            menu: "Ctrl+Shift+Alt+Z".parse().unwrap(),
            toggle_mode: "F13".parse().unwrap(),
            ..Hotkeys::default()
        };
        registrations.apply(keys, &mut registrar);
        registrar.calls.clear();
        registrar.fail = Some(3);
        let (statuses, notices) = registrations.apply(keys, &mut registrar);
        assert_eq!(
            registrar.calls,
            [(false, 1), (false, 3), (true, 1), (true, 3)]
        );
        let mut snapshot = RefBoardSnapshot::default();
        snapshot.hotkeys = statuses;
        assert_eq!(snapshot.hotkeys[2].key, keys.toggle_mode);
        assert_eq!(snapshot.hotkeys[2].registered, Some(false));
        assert_eq!(snapshot.hotkeys[2].error_code, Some(1409));
        assert_eq!(
            notices,
            [RefBoardNotification::HotkeyFailed {
                action: HotkeyAction::ToggleMode,
                key: keys.toggle_mode
            }]
        );
        registrar.calls.clear();
        let (statuses, notices) = registrations.apply(
            Hotkeys {
                menu: Hotkey::None,
                ..Hotkeys::default()
            },
            &mut registrar,
        );
        assert_eq!(registrar.calls, [(false, 1), (false, 3)]);
        assert!(notices.is_empty());
        assert!(statuses.iter().all(|status| status.registered.is_none()));
        registrar.calls.clear();
        registrations.clear(&mut registrar);
        assert!(registrar.calls.is_empty());
    }

    #[test]
    fn failed_registration_is_published_in_snapshot_and_app_notification() {
        let service = RefBoardService::inert();
        let mut snapshot = RefBoardSnapshot::default();
        let mut registrations = Registrations::default();
        let mut registrar = Registrar {
            fail: Some(1),
            ..Default::default()
        };
        apply_hotkeys(
            Hotkeys {
                menu: "Ctrl+Shift+Alt+Z".parse().unwrap(),
                ..Hotkeys::default()
            },
            &mut registrations,
            &mut registrar,
            &mut snapshot,
            &service,
            super::super::notices::NoticeSource::Background,
        );
        service.publish(snapshot);
        assert_eq!(service.snapshot().hotkeys[0].registered, Some(false));
        assert_eq!(
            service.drain_notifications(),
            [RefBoardNotification::HotkeyFailed {
                action: HotkeyAction::Menu,
                key: "Ctrl+Shift+Alt+Z".parse().unwrap()
            }]
        );
    }

    #[test]
    fn menu_models_cover_visibility_modes_zero_one_nine_and_ten_boards() {
        use super::super::board_menu::{BoardMenuKind, board_menu_items};
        for count in [0, 1, 9, 12] {
            for shown in [false, true] {
                for mode in [OperationMode::Movable, OperationMode::ViewOnly] {
                    let snapshot = RefBoardSnapshot {
                        availability: Availability::Available,
                        display: Some(if shown {
                            RuntimeDisplayState::Shown {
                                workspace: WorkspaceId(1),
                                phase: ShownPhase::Ready,
                            }
                        } else {
                            RuntimeDisplayState::Hidden(WorkspaceId(1))
                        }),
                        mode,
                        workspaces: (1..=count)
                            .map(|id| Workspace {
                                id: WorkspaceId(id),
                                name: format!("board & {id}"),
                                sort_order: id,
                                topmost: false,
                            })
                            .collect(),
                        ..Default::default()
                    };
                    let entries = menu_entries(&snapshot);
                    let rows = board_menu_items(&snapshot, snapshot.capture_available);
                    assert_eq!(entries.len(), rows.len());
                    assert_eq!(entries.len(), 9 + (count as usize).max(1));
                    for (entry, row) in entries.iter().zip(rows) {
                        assert_eq!(entry.id, row.id);
                        assert_eq!(entry.label, row.label.replace('&', "&&"));
                        assert_eq!(entry.checked, row.checked);
                        assert_eq!(
                            matches!(entry.action, MenuAction::Separator),
                            matches!(row.kind, BoardMenuKind::Separator)
                        );
                    }
                    assert_eq!(menu_command(&entries, 1), Some(Command::ToggleDisplay));
                    assert_eq!(menu_command(&entries, 2), Some(Command::ToggleMode));
                    assert_eq!(
                        entries
                            .iter()
                            .find(|e| e.id == 1)
                            .unwrap()
                            .label
                            .contains("隠す"),
                        shown
                    );
                    for index in 0..count {
                        assert_eq!(
                            menu_command(&entries, index as u32 + 6),
                            Some(Command::Switch(WorkspaceId(index + 1)))
                        );
                    }
                }
            }
        }
    }
}
