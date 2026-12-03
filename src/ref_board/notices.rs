//! Notification text and presentation decisions shared by App and the board.
use super::{
    board_state::Notification,
    hotkey::Hotkey,
    service::{HotkeyAction, RefBoardNotification, RefBoardSnapshot},
};

/// Native creation contract: layered + transparent provides input passthrough
/// to windows in other processes, without relying on WM_NCHITTEST forwarding.
pub(crate) const NOTICE_EXTENDED_STYLE: u32 = 0x00000080 // WS_EX_TOOLWINDOW
    | 0x08000000 // WS_EX_NOACTIVATE
    | 0x00000008 // WS_EX_TOPMOST
    | 0x00000020 // WS_EX_TRANSPARENT
    | 0x00080000; // WS_EX_LAYERED
pub(crate) const NOTICE_ALPHA: u8 = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeAnchor {
    CursorMonitor,
    ShownItem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoticePlan {
    pub text: String,
    pub anchor: NoticeAnchor,
}

fn registered_key(snapshot: &RefBoardSnapshot, action: HotkeyAction) -> Option<String> {
    snapshot.hotkeys.iter().find_map(|entry| {
        (entry.action == action && entry.registered == Some(true) && entry.key != Hotkey::None)
            .then(|| entry.key.to_string())
    })
}

impl RefBoardNotification {
    /// The single owner of both App toast and native notice wording.
    pub(crate) fn app_message(&self) -> Option<String> {
        Some(match self {
            Self::Board(Notification::OverBudget) => {
                "画像が多すぎるため、付箋を追加できません".into()
            }
            Self::Board(Notification::WorkspaceMissing) => "置き先のボードがありません".into(),
            Self::Board(Notification::InputRejected) => {
                "付箋ボードはこの操作を受け付けられません".into()
            }
            Self::Board(Notification::CreationFailed) => "ボードを作成できませんでした".into(),
            Self::Board(Notification::ChangesStopped) | Self::ChangesStopped => {
                "付箋ボードの変更の受付を停止しました".into()
            }
            Self::Board(Notification::RenderingRestarted) => "付箋の描画を作り直します".into(),
            Self::Board(Notification::RenderingUnavailable) => {
                "このセッションでは付箋を描けません".into()
            }
            Self::HotkeyFailed { key, .. } => {
                format!("付箋ボードのホットキー {key} を登録できません")
            }
            Self::Unavailable => "このセッションでは付箋ボードを使えません".into(),
            Self::PreparationFailed(error) => {
                format!("付箋の画像を準備できませんでした: {error}")
            }
            Self::PlacementFailed => "付箋の配置を取得できませんでした".into(),
            Self::DropFilesSkipped => {
                "フォルダ・ZIP・PDF・動画・対応していない画像は付箋にできません".into()
            }
            Self::MenuFailed => "付箋ボードのメニューを開けませんでした".into(),
            Self::OffscreenItems { .. } | Self::ViewOnly => return None,
        })
    }

    /// Board guidance resolves only keys that the board successfully registered.
    pub(crate) fn message(&self, snapshot: &RefBoardSnapshot) -> String {
        match self {
            Self::OffscreenItems { count } => {
                let entry = registered_key(snapshot, HotkeyAction::Menu)
                    .map(|key| format!("付箋ボードのメニュー ({key})"))
                    .unwrap_or_else(|| "ツールの付箋ボード".into());
                format!("画面外に付箋が {count} 枚あります。{entry}から引き寄せられます")
            }
            Self::ViewOnly => {
                let menu = registered_key(snapshot, HotkeyAction::Menu);
                let direct = registered_key(snapshot, HotkeyAction::ToggleMode);
                let routes = match (&menu, &direct) {
                    (Some(menu), Some(direct)) => format!("{menu} のメニュー、または {direct}"),
                    (Some(menu), None) => format!("{menu} のメニュー"),
                    (None, Some(direct)) => direct.clone(),
                    (None, None) => "トレイ、またはメインのツールの付箋ボード".into(),
                };
                let mut text = format!("見るだけにしました。戻すには {routes} を使ってください");
                if menu.is_none() || direct.is_none() {
                    text.push_str("。トレイやメインのツールの付箋ボードからも戻せます。環境設定の「付箋ボード」でキーを設定できます");
                }
                text
            }
            _ => self.app_message().expect("ordinary notice has shared text"),
        }
    }
}

pub(crate) fn plan(
    notice: &RefBoardNotification,
    snapshot: &RefBoardSnapshot,
    main_visible: bool,
) -> Option<NoticePlan> {
    let anchor = match notice {
        RefBoardNotification::OffscreenItems { .. } => NoticeAnchor::CursorMonitor,
        RefBoardNotification::ViewOnly => NoticeAnchor::ShownItem,
        _ if main_visible => return None,
        _ => NoticeAnchor::CursorMonitor,
    };
    Some(NoticePlan {
        text: notice.message(snapshot),
        anchor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_board::{hotkey::Hotkeys, service::HotkeyRegistration};

    #[test]
    fn notice_style_is_layered_transparent_and_fully_opaque_without_activation() {
        assert_eq!(NOTICE_EXTENDED_STYLE, 0x080800a8);
        assert_eq!(NOTICE_ALPHA, 255);
    }

    fn snapshot(registered: Option<bool>) -> RefBoardSnapshot {
        RefBoardSnapshot {
            hotkeys: vec![HotkeyRegistration {
                action: HotkeyAction::Menu,
                key: Hotkeys::default().menu,
                registered,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn notices_route_special_guidance_always_and_other_notices_only_when_main_hidden() {
        let snapshot = snapshot(Some(true));
        for visible in [true, false] {
            for (notice, anchor) in [
                (
                    RefBoardNotification::OffscreenItems { count: 2 },
                    NoticeAnchor::CursorMonitor,
                ),
                (RefBoardNotification::ViewOnly, NoticeAnchor::ShownItem),
            ] {
                let planned = plan(&notice, &snapshot, visible).unwrap();
                assert_eq!(planned.anchor, anchor);
                assert_eq!(planned.text, notice.message(&snapshot));
                assert!(notice.app_message().is_none());
            }
            let notice = RefBoardNotification::PreparationFailed("failure".into());
            assert_eq!(plan(&notice, &snapshot, visible).is_some(), !visible);
            assert_eq!(notice.app_message(), Some(notice.message(&snapshot)));
        }
    }

    #[test]
    fn offscreen_guidance_uses_only_successfully_registered_menu_key() {
        let notice = RefBoardNotification::OffscreenItems { count: 3 };
        let assigned = notice.message(&snapshot(Some(true)));
        assert!(assigned.contains("3 枚"));
        assert!(assigned.contains("Ctrl+Shift+Alt+Z"));
        for status in [None, Some(false)] {
            let text = notice.message(&snapshot(status));
            assert!(text.contains("ツールの付箋ボード"));
            assert!(!text.contains("Ctrl+Shift+Alt+Z"));
        }
        let mut disabled = snapshot(Some(true));
        disabled.hotkeys[0].key = Hotkey::None;
        assert!(notice.message(&disabled).contains("ツールの付箋ボード"));
    }

    #[test]
    fn view_only_guidance_names_both_available_keys_and_explains_missing_routes() {
        let mut snapshot = snapshot(Some(true));
        snapshot.hotkeys.push(HotkeyRegistration {
            action: HotkeyAction::ToggleMode,
            key: "Ctrl+M".parse().unwrap(),
            registered: Some(true),
        });
        let notice = RefBoardNotification::ViewOnly;
        let both = notice.message(&snapshot);
        assert!(both.contains("Ctrl+Shift+Alt+Z"));
        assert!(both.contains("Ctrl+M"));
        assert!(!both.contains("環境設定"));
        snapshot.hotkeys[0].registered = Some(false);
        let direct_only = notice.message(&snapshot);
        assert!(direct_only.contains("Ctrl+M"));
        assert!(!direct_only.contains("Ctrl+Shift+Alt+Z"));
        assert!(direct_only.contains("トレイ"));
        assert!(direct_only.contains("環境設定の「付箋ボード」"));
        snapshot.hotkeys[1].registered = Some(false);
        assert!(!notice.message(&snapshot).contains("Ctrl+M"));
    }
}
