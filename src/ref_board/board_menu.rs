//! One menu definition for native hotkeys and the Tools submenu. Labels are raw
//! text; only the Win32 renderer escapes ampersands and appends a tab shortcut.
use super::{
    board_state::{RuntimeDisplayState, ShownPhase},
    model::WorkspaceId,
    service::{Availability, HotkeyAction, OpenMain, RefBoardSnapshot, ServiceCommand},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BoardMenuAction {
    OpenMain(OpenMain),
    Recall,
    Gather,
    BringToFront,
    ToggleDisplay,
    ToggleMode,
    Switch(WorkspaceId),
}
impl BoardMenuAction {
    pub fn service_command(&self) -> Option<ServiceCommand> {
        Some(match self {
            Self::OpenMain(_) => return None,
            Self::Recall => ServiceCommand::RecallOffscreen,
            Self::Gather => ServiceCommand::GatherAll,
            Self::BringToFront => ServiceCommand::BringToFront,
            Self::ToggleDisplay => ServiceCommand::ToggleDisplay,
            Self::ToggleMode => ServiceCommand::ToggleMode,
            Self::Switch(id) => ServiceCommand::Switch(*id),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BoardMenuKind {
    Header,
    Action(BoardMenuAction),
    Separator,
    Disabled,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BoardMenuItem {
    pub id: u32,
    pub kind: BoardMenuKind,
    pub label: String,
    pub checked: bool,
    pub shortcut: Option<String>,
}

pub(crate) fn board_menu_items(snapshot: &RefBoardSnapshot) -> Vec<BoardMenuItem> {
    use BoardMenuAction as A;
    use BoardMenuKind as K;
    let mut rows = vec![];
    let mut add = |id, label: String, kind, checked, action: Option<HotkeyAction>| {
        let shortcut = action.and_then(|action| {
            snapshot
                .hotkeys
                .iter()
                .find(|r| {
                    r.action == action
                        && r.registered == Some(true)
                        && r.key != super::hotkey::Hotkey::None
                })
                .map(|r| r.key.to_string())
        });
        rows.push(BoardMenuItem {
            id,
            kind,
            label,
            checked,
            shortcut,
        });
    };
    add(0, "mImageViewer 付箋ボード".into(), K::Header, false, None);
    let settings_id = 6 + snapshot.workspaces.len().max(1) as u32;
    add(
        settings_id,
        "付箋ボードの設定…".into(),
        K::Action(A::OpenMain(OpenMain::Settings)),
        false,
        None,
    );
    add(0, String::new(), K::Separator, false, None);
    if matches!(
        snapshot.availability,
        Availability::Unloaded | Availability::Unavailable
    ) {
        add(
            0,
            if snapshot.availability == Availability::Unloaded {
                "読み込み中…"
            } else {
                "このセッションでは付箋ボードを使えません"
            }
            .into(),
            K::Disabled,
            false,
            None,
        );
        return rows;
    }
    // Capture remains absent until A is implemented. Its future entry belongs here.
    let ready = matches!(
        snapshot.display,
        Some(RuntimeDisplayState::Shown {
            phase: ShownPhase::Ready,
            ..
        })
    );
    if ready && snapshot.shown_item_count > 0 {
        if snapshot.offscreen_item_count > 0 {
            add(
                3,
                format!(
                    "画面外の付箋を引き寄せる ({} 枚)",
                    snapshot.offscreen_item_count
                ),
                K::Action(A::Recall),
                false,
                None,
            );
        }
        add(
            4,
            "すべての付箋をこの画面に集める".into(),
            K::Action(A::Gather),
            false,
            None,
        );
    }
    if snapshot.can_bring_to_front() {
        add(
            5,
            "付箋を手前に出す".into(),
            K::Action(A::BringToFront),
            false,
            None,
        );
    }
    let shown = matches!(snapshot.display, Some(RuntimeDisplayState::Shown { .. }));
    add(
        1,
        if shown {
            "付箋を隠す"
        } else {
            "付箋を出す"
        }
        .into(),
        K::Action(A::ToggleDisplay),
        false,
        Some(HotkeyAction::ToggleDisplay),
    );
    add(
        2,
        if snapshot.mode == super::model::OperationMode::Movable {
            "見るだけにする"
        } else {
            "動かせるようにする"
        }
        .into(),
        K::Action(A::ToggleMode),
        false,
        Some(HotkeyAction::ToggleMode),
    );
    add(0, String::new(), K::Separator, false, None);
    if snapshot.workspaces.is_empty() {
        add(6, "ボードがありません".into(), K::Disabled, false, None);
    }
    for (index, ws) in snapshot.workspaces.iter().enumerate() {
        // IDs are transport only; labels contain no generated access keys.
        add(
            index as u32 + 6,
            ws.name.clone(),
            K::Action(A::Switch(ws.id)),
            snapshot.display.and_then(|d| d.selected()) == Some(ws.id),
            None,
        );
    }
    add(0, String::new(), K::Separator, false, None);
    add(
        settings_id + 1,
        "ボードの管理…".into(),
        K::Action(A::OpenMain(OpenMain::Manager)),
        false,
        None,
    );
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_board::{
        hotkey::Hotkey,
        hotkey_preferences::RefBoardHotkeys,
        hotkey_runtime::{HotkeyRegistrar, Registrations},
        service::HotkeyRegistration,
    };
    #[test]
    fn shortcuts_use_only_successful_snapshot_registrations_and_capture_is_absent() {
        let mut snapshot = RefBoardSnapshot {
            availability: Availability::Available,
            hotkeys: vec![
                HotkeyRegistration {
                    action: HotkeyAction::ToggleDisplay,
                    key: "F13".parse().unwrap(),
                    registered: Some(true),
                    error_code: None,
                },
                HotkeyRegistration {
                    action: HotkeyAction::ToggleMode,
                    key: "F14".parse().unwrap(),
                    registered: Some(false),
                    error_code: Some(1409),
                },
            ],
            ..Default::default()
        };
        for status in [Some(true), Some(false), None] {
            snapshot.hotkeys[0].registered = status;
            let rows = board_menu_items(&snapshot);
            assert_eq!(
                rows.iter().find(|r| r.id == 1).unwrap().shortcut,
                (status == Some(true)).then(|| "F13".into())
            );
            assert_eq!(rows.iter().find(|r| r.id == 2).unwrap().shortcut, None);
            assert!(!rows.iter().any(|r| r.label == "範囲を取り込む"));
        }
    }
    #[test]
    fn disabled_entries_and_unimplemented_capture_never_reach_os_registration() {
        struct Registrar(usize);
        impl HotkeyRegistrar for Registrar {
            fn unregister(&mut self, _: i32) {}
            fn register(&mut self, _: i32, _: u32, _: u32) -> Result<(), u32> {
                self.0 += 1;
                Ok(())
            }
        }
        let mut keys = RefBoardHotkeys::default();
        keys.capture_region.enabled = true;
        let mut registrations = Registrations::default();
        let mut registrar = Registrar(0);
        let (statuses, _) = registrations.apply(keys.resolved(), &mut registrar);
        assert_eq!(registrar.0, 0);
        assert!(
            statuses
                .iter()
                .all(|r| r.registered == None && r.key == Hotkey::None)
        );
        keys.menu.enabled = true;
        registrations.apply(keys.resolved(), &mut registrar);
        assert_eq!(registrar.0, 1);
    }
}
