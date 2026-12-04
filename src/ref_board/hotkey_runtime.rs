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
                let registered = match key.registration() {
                    Ok(None) => None,
                    Ok(Some((modifiers, vk))) => {
                        let id = index as i32 + 1;
                        self.attempted.push(id);
                        let result = registrar.register(id, modifiers, vk);
                        if let Err(error) = result {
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
    OpenManager,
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
    let shown = matches!(snapshot.display, Some(RuntimeDisplayState::Shown { .. }));
    let mut entries = Vec::new();
    if matches!(
        snapshot.display,
        Some(RuntimeDisplayState::Shown {
            phase: ShownPhase::Ready,
            ..
        })
    ) && snapshot.shown_item_count > 0
    {
        if snapshot.offscreen_item_count > 0 {
            entries.push(MenuEntry {
                id: 3,
                label: format!(
                    "画面外の付箋を引き寄せる ({} 枚) (&G)",
                    snapshot.offscreen_item_count
                ),
                checked: false,
                action: MenuAction::Command(Command::RecallOffscreen),
            });
        }
        entries.push(MenuEntry {
            id: 4,
            label: "すべての付箋をこの画面に集める (&A)".into(),
            checked: false,
            action: MenuAction::Command(Command::GatherAll),
        });
    }
    if snapshot.can_bring_to_front() {
        entries.push(MenuEntry::leaf(
            5,
            "付箋を手前に出す (&F)",
            false,
            Some(Command::BringToFront),
        ));
    }
    entries.extend([
        MenuEntry {
            id: 1,
            label: if shown {
                "付箋を隠す (&H)"
            } else {
                "付箋を出す (&H)"
            }
            .into(),
            checked: false,
            action: MenuAction::Command(Command::ToggleDisplay),
        },
        MenuEntry {
            id: 2,
            label: if snapshot.mode == OperationMode::Movable {
                "見るだけにする (&M)"
            } else {
                "動かせるようにする (&M)"
            }
            .into(),
            checked: false,
            action: MenuAction::Command(Command::ToggleMode),
        },
    ]);
    entries.push(MenuEntry::separator());
    if snapshot.workspaces.is_empty() {
        entries.push(MenuEntry {
            id: 6,
            label: "ボードがありません".into(),
            checked: false,
            action: MenuAction::Disabled,
        });
    } else {
        for (index, ws) in snapshot.workspaces.iter().enumerate() {
            let name = ws.name.replace('&', "&&");
            entries.push(MenuEntry {
                id: index as u32 + 6,
                label: if index < 9 {
                    format!("{name} (&{})", index + 1)
                } else {
                    name
                },
                checked: snapshot.display.and_then(|display| display.selected()) == Some(ws.id),
                action: MenuAction::Command(Command::Switch(ws.id)),
            });
        }
    }
    entries.push(MenuEntry::separator());
    entries.push(MenuEntry {
        id: 6 + snapshot.workspaces.len().max(1) as u32,
        label: "ボードの管理… (&B)".into(),
        checked: false,
        action: MenuAction::OpenManager,
    });
    entries
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuSelection {
    Board(Command),
    OpenManager,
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
            MenuAction::OpenManager if entry.id == id => return MenuSelection::OpenManager,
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
    open_manager: impl FnOnce(),
    hide: impl FnOnce(),
) {
    if matches!(selection, MenuSelection::OpenManager) {
        open_manager();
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
                display: Some(RuntimeDisplayState::Shown {
                    workspace: WorkspaceId(1),
                    phase: ShownPhase::Ready,
                }),
                shown_item_count: 1,
                offscreen_item_count: 1,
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
            let mode = entries.iter().position(|entry| entry.id == 2).unwrap();
            assert!(matches!(entries[mode + 1].action, MenuAction::Separator));
            assert!(matches!(
                entries[entries.len() - 2].action,
                MenuAction::Separator
            ));
            let manager = entries.last().unwrap();
            assert_eq!(manager.label, "ボードの管理… (&B)");
            assert_eq!(
                menu_selection(&entries, manager.id),
                MenuSelection::OpenManager
            );
            assert_eq!(menu_command(&entries, manager.id), None);
            let mut keys = std::collections::HashSet::new();
            for entry in &entries {
                let mut chars = entry.label.chars().peekable();
                while let Some(ch) = chars.next() {
                    if ch == '&' {
                        let key = chars.next().unwrap();
                        if key != '&' {
                            assert!(
                                keys.insert(key.to_ascii_uppercase()),
                                "duplicate access key {key}"
                            );
                        }
                    }
                }
            }
            assert!(keys.contains(&'B'));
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
        for id in [0, 6, usize::MAX] {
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
                assert_eq!(gather.label, "すべての付箋をこの画面に集める (&A)");
                assert_eq!(menu_command(&entries, gather.id), Some(Command::GatherAll));
                if offscreen == 0 {
                    assert_eq!(menu_command(&entries, 3), None);
                    assert_eq!(entries[0].id, 4);
                } else {
                    assert_eq!(
                        entries[0].label,
                        format!("画面外の付箋を引き寄せる ({offscreen} 枚) (&G)")
                    );
                    assert_eq!(
                        menu_command(&entries, entries[0].id),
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
            Hotkeys::default(),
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
                key: Hotkeys::default().menu
            }]
        );
    }

    #[test]
    fn menu_models_cover_visibility_modes_zero_one_nine_and_ten_boards() {
        for count in [0, 1, 9, 12] {
            for shown in [false, true] {
                for mode in [OperationMode::Movable, OperationMode::ViewOnly] {
                    let snapshot = RefBoardSnapshot {
                        display: Some(if shown {
                            RuntimeDisplayState::Shown {
                                workspace: WorkspaceId(1),
                                phase: super::super::board_state::ShownPhase::Ready,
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
                        ..RefBoardSnapshot::default()
                    };
                    let entries = menu_entries(&snapshot);
                    assert_eq!(entries.len(), 5 + (count as usize).max(1));
                    assert!(matches!(entries[2].action, MenuAction::Separator));
                    assert!(matches!(
                        entries[entries.len() - 2].action,
                        MenuAction::Separator
                    ));
                    assert_eq!(
                        menu_selection(&entries, entries.last().unwrap().id),
                        MenuSelection::OpenManager
                    );
                    assert!(entries[0].label.ends_with("(&H)"));
                    assert_eq!(entries[0].label.contains("隠す"), shown);
                    assert!(entries[1].label.ends_with("(&M)"));
                    assert_eq!(
                        entries[1].label.contains("見るだけに"),
                        mode == OperationMode::Movable
                    );
                    assert_eq!(menu_command(&entries, 1), Some(Command::ToggleDisplay));
                    assert_eq!(menu_command(&entries, 2), Some(Command::ToggleMode));
                    assert_eq!(menu_command(&entries, 0), None);
                    if count == 0 {
                        assert_eq!(menu_command(&entries, 5), None);
                        assert_eq!(entries[3].label, "ボードがありません");
                    } else {
                        assert!(entries[3].checked);
                        for (index, entry) in entries[3..3 + count as usize].iter().enumerate() {
                            assert!(entry.label.contains("&&"));
                            if index < 9 {
                                assert!(entry.label.ends_with(&format!("(&{})", index + 1)));
                            } else {
                                assert!(!entry.label.contains("(&"));
                            }
                            assert_eq!(
                                menu_command(&entries, entry.id),
                                Some(Command::Switch(WorkspaceId(index as i64 + 1)))
                            );
                        }
                    }
                }
            }
        }
    }
}
