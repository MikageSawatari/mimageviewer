//! Notification text and presentation decisions shared by App and the board.
use super::{
    board_state::{
        Command, Event, MenuOwner, Notification, PlacePosition, PlaceRequest, PlaceSource,
    },
    geometry::Point,
    hotkey::Hotkey,
    model::ItemId,
    service::{HotkeyAction, Input, RefBoardNotification, RefBoardSnapshot, ServiceCommand},
};

/// Nonactivating, clickable notice. Local button messages dismiss on release;
/// no global input interception or capture is used.
pub(crate) const NOTICE_EXTENDED_STYLE: u32 = 0x00000080 // WS_EX_TOOLWINDOW
    | 0x08000000 // WS_EX_NOACTIVATE
    | 0x00000008 // WS_EX_TOPMOST
    | 0x00080000; // WS_EX_LAYERED
pub(crate) const NOTICE_ALPHA: u8 = 255;

pub(crate) fn lifetime(
    setting: crate::settings::NotificationDuration,
    text: &str,
) -> std::time::Duration {
    let seconds = crate::feedback::resolve_timing(
        setting,
        crate::feedback::FeedbackKind::Warning,
        text,
        crate::feedback::FeedbackTiming::Text,
    )
    .seconds;
    std::time::Duration::from_secs_f32(seconds)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NoticeAnchor {
    CursorMonitor,
    ShownItem,
    Item(ItemId),
    Point(Point),
}

/// The operation's location, carried with deferred work instead of inferred
/// from whichever window happens to be visible when a reply arrives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NoticeSource {
    MainWindow,
    Board,
    Item(ItemId),
    Placement(Point),
    Background,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SourcedNotice {
    pub notice: RefBoardNotification,
    pub source: NoticeSource,
}

impl NoticeSource {
    pub(super) fn input(input: &Input) -> Self {
        match input {
            Input::WithNoticeSource { source, .. } => *source,
            Input::Service(ServiceCommand::Place { request, .. }) => Self::placement(request),
            Input::Service(
                ServiceCommand::ApplyHotkeys(_)
                | ServiceCommand::ApplyHistory(_)
                | ServiceCommand::ApplyBorder(_),
            ) => Self::Background,
            Input::Service(_) => Self::MainWindow,
            Input::Event(event) => Self::event(event),
            Input::Prepared(result) => Self::placement(&result.placement.request),
            Input::ClipboardRead(result) => Self::placement(&result.request),
            Input::CaptureRead { .. } | Input::MenuCapture { .. } => Self::Board,
            Input::MenuReadClosed(_) | Input::CaptureInputFinished(_) => Self::Background,
            Input::Store(super::board_thread::StoreReply::Added(placement), _) => {
                Self::placement(&placement.request)
            }
            Input::Notice(notice) => notice.source,
            Input::DropPathsReady(batch) => Self::Placement(batch.point),
            Input::Store(..) | Input::Display { .. } | Input::RefreshWindows { .. } => {
                Self::Background
            }
            #[cfg(test)]
            Input::Barrier(_) | Input::Panic => Self::Background,
        }
    }
    pub fn placement(request: &PlaceRequest) -> Self {
        match request.source {
            PlaceSource::Main => Self::MainWindow,
            PlaceSource::Drop | PlaceSource::Paste | PlaceSource::Capture => {
                match &request.position {
                    PlacePosition::Drop { point, .. } => Self::Placement(*point),
                    PlacePosition::Capture { rect, monitor } => Self::Placement(
                        super::geometry::capture_placement_origin(*rect, monitor.dpi),
                    ),
                    PlacePosition::CursorMonitor(_) => Self::Board,
                }
            }
        }
    }

    pub fn menu(owner: MenuOwner) -> Self {
        match owner {
            MenuOwner::Item { item, .. } => Self::Item(item),
            MenuOwner::Hotkey => Self::Board,
        }
    }

    pub fn event(event: &Event) -> Self {
        match event {
            Event::WithNoticeSource { source, .. } => *source,
            Event::Command(command) | Event::ExternalCommand(command) => match command {
                Command::PointerDown { item, .. }
                | Command::PointerReleased { item, .. }
                | Command::Wheel { item, .. }
                | Command::Key { item, .. }
                | Command::ItemMenu { item, .. }
                | Command::Raise(item)
                | Command::Duplicate(item)
                | Command::CopyItem(item)
                | Command::MarkTool { item, .. }
                | Command::RemoveLastMark(item)
                | Command::ClearMarks(item)
                | Command::EditMemo(item)
                | Command::ClearMemo(item)
                | Command::StartCrop(item)
                | Command::ResetCrop(item)
                | Command::SetOpacity { item, .. }
                | Command::ToggleItemTopmost(item)
                | Command::SaveCurrentPlacement { item, .. }
                | Command::SetView { item, .. }
                | Command::RemoveItem(item)
                | Command::CommitPlacement { item, .. }
                | Command::ResetActualSize { item, .. } => Self::Item(*item),
                Command::Place(request) => Self::placement(request),
                Command::CompletePreparation(placement) => Self::placement(&placement.request),
                Command::BeginMove(drag) | Command::BeginResize(drag) => Self::Item(drag.item),
                Command::BeginCrop(edit) => Self::Item(edit.item),
                Command::ReadClipboard { position, .. } => match position {
                    PlacePosition::Drop { point, .. } => Self::Placement(*point),
                    PlacePosition::Capture { rect, monitor } => Self::Placement(
                        super::geometry::capture_placement_origin(*rect, monitor.dpi),
                    ),
                    PlacePosition::CursorMonitor(_) => Self::Board,
                },
                // Native board commands or gesture continuations without an
                // item payload. Service translation carries an explicit source.
                Command::SetMarkStyle(_)
                | Command::CaptureRegion
                | Command::BeginCapture { .. }
                | Command::PointerMove { .. }
                | Command::PointerLeave(_)
                | Command::PointerUp
                | Command::Show
                | Command::Hide
                | Command::ToggleDisplay
                | Command::Switch(_)
                | Command::NextBoard
                | Command::PreviousBoard
                | Command::SetMode(_)
                | Command::ToggleMode
                | Command::RecallOffscreen
                | Command::GatherAll
                | Command::BringToFront
                | Command::ArrangeItems { .. }
                | Command::RejectInput
                | Command::CreateWorkspace(_)
                | Command::RenameWorkspace { .. }
                | Command::SetTopmost { .. }
                | Command::DeleteWorkspace(_)
                | Command::MenuKey
                | Command::Direct(_)
                | Command::DragTo(_)
                | Command::BeginCropDrag
                | Command::CropTo(_)
                | Command::ReleasePointer
                | Command::ConfirmCrop
                | Command::CancelGesture
                | Command::Shutdown => Self::Board,
            },
            Event::Added { placement, .. } => Self::placement(&placement.request),
            Event::DpiChanged { item, .. } | Event::MarkHit { item, .. } => Self::Item(*item),
            Event::CaptureReady { .. }
            | Event::CaptureDown { .. }
            | Event::CaptureMove { .. }
            | Event::CaptureUp { .. }
            | Event::CaptureCancel(_)
            | Event::CaptureFailed { .. } => Self::Board,
            Event::MemoFailed { .. }
            | Event::MemoFinished { .. }
            | Event::PasteFinished(_)
            | Event::ReconcilePointer
            | Event::PointerObserved(_)
            | Event::RenderingFailed(_)
            | Event::MonitorsResolved { .. }
            | Event::GripMetricsResolved { .. }
            | Event::ChangesStopped
            | Event::Loaded { .. }
            | Event::WorkspaceCreated { .. }
            | Event::WorkspaceCreationFailed(_)
            | Event::WorkspaceDeleted { .. }
            | Event::MenuClosed(_)
            | Event::Duplicated { .. }
            | Event::Raised { .. }
            | Event::CaptureLost { .. } => Self::Background,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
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
            Self::HistorySaveFailed(error) => format!("取り込んだ画像を履歴に保存できませんでした: {error}"),
            Self::SettingsSaveFailed => "付箋ボードの設定を保存できませんでした".into(),
            Self::FirstItemHint => "ホットキーを設定すると、ほかのソフトの上からも付箋ボードを操作できます。mIV のメニューの「設定 > 付箋ボードの設定…」で設定できます".into(),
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
                let mut text = "見るだけにしました。戻すには、ツールの付箋ボード、またはトレイのメニューを使ってください".to_string();
                let keys = match (menu, direct) {
                    (Some(menu), Some(direct)) => Some(format!("{menu} のメニュー / {direct}")),
                    (Some(menu), None) => Some(format!("{menu} のメニュー")),
                    (None, Some(direct)) => Some(direct),
                    _ => None,
                };
                if let Some(keys) = keys {
                    text.push_str(&format!("。登録済みのキー ({keys}) からも戻せます"));
                }
                text.push_str("。「設定 > 付箋ボードの設定…」でキーを設定できます");
                text
            }
            _ => self.app_message().expect("ordinary notice has shared text"),
        }
    }
}

pub(crate) fn plan(
    notice: &RefBoardNotification,
    source: NoticeSource,
    snapshot: &RefBoardSnapshot,
    main_visible: bool,
) -> Option<NoticePlan> {
    let anchor = match notice {
        RefBoardNotification::OffscreenItems { .. } => NoticeAnchor::CursorMonitor,
        RefBoardNotification::ViewOnly => NoticeAnchor::ShownItem,
        _ => match source {
            NoticeSource::MainWindow | NoticeSource::Background if main_visible => return None,
            NoticeSource::Item(item) => NoticeAnchor::Item(item),
            NoticeSource::Placement(point) => NoticeAnchor::Point(point),
            _ => NoticeAnchor::CursorMonitor,
        },
    };
    Some(NoticePlan {
        text: notice.message(snapshot),
        anchor,
    })
}

/// App uses exactly the same routing decision as the board; ordinary messages
/// must never be presented on both surfaces.
pub(crate) fn toast(
    notice: &SourcedNotice,
    snapshot: &RefBoardSnapshot,
    main_visible: bool,
) -> Option<String> {
    if !main_visible || plan(&notice.notice, notice.source, snapshot, main_visible).is_some() {
        return None;
    }
    notice.notice.app_message()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_board::service::HotkeyRegistration;

    #[test]
    fn capture_notice_sources_use_the_shared_offset_origin() {
        use crate::ref_board::{
            board_state::{Monitor, Origin, RequestId, Ticket},
            geometry::Rect,
            model::WorkspaceId,
        };
        let origin = Origin {
            workspace: WorkspaceId(1),
            ticket: Ticket(1),
        };
        let request = PlaceRequest {
            id: RequestId(1),
            source: PlaceSource::Capture,
            origin: Some(origin),
            position: PlacePosition::Capture {
                rect: Rect {
                    x: -100.0,
                    y: -50.0,
                    width: 80.0,
                    height: 40.0,
                },
                monitor: Monitor {
                    device: "capture".into(),
                    work_rect: [-200, -100, 800, 600],
                    dpi: 144,
                },
            },
        };
        let expected = NoticeSource::Placement(Point { x: -70.0, y: -20.0 });
        assert_eq!(NoticeSource::placement(&request), expected);
        assert_eq!(
            NoticeSource::event(&Event::Command(Command::Place(request.clone()))),
            expected
        );
        assert_eq!(
            NoticeSource::event(&Event::Command(Command::ReadClipboard {
                request: request.id,
                origin,
                position: request.position,
            })),
            expected
        );
    }

    #[test]
    fn producer_classification_and_delivery_table_matches_operation_origin() {
        use crate::ref_board::{
            board_state::{AcceptedPlacement, DirectHotkey, RenderFailure, RequestId},
            board_thread::StoreReply,
            hotkey::Hotkeys,
            model::WorkspaceId,
            prepare_worker::{PlacementMaterial, PreparationControl, prepared_for_test},
            service::DropPathsReady,
            store_worker::WorkerError,
        };
        let point = Point { x: 30.0, y: 40.0 };
        let monitor = crate::ref_board::board_state::Monitor {
            device: "test".into(),
            work_rect: [0, 0, 800, 600],
            dpi: 96,
        };
        let origin = crate::ref_board::board_state::Origin {
            workspace: WorkspaceId(1),
            ticket: crate::ref_board::board_state::Ticket(1),
        };
        let request = |source| PlaceRequest {
            id: RequestId(1),
            source,
            position: PlacePosition::Drop {
                point,
                monitor: monitor.clone(),
            },
            origin: Some(origin),
        };
        let placement = |source| AcceptedPlacement {
            request: request(source),
            workspace: WorkspaceId(1),
        };
        let mut cases = vec![
            (
                "main tools",
                Input::Service(ServiceCommand::Show),
                NoticeSource::MainWindow,
            ),
            (
                "main manager",
                Input::Service(ServiceCommand::CreateWorkspace("test".into())),
                NoticeSource::MainWindow,
            ),
            (
                "main settings",
                Input::Service(ServiceCommand::ApplyHotkeys(Hotkeys::default()))
                    .with_notice_source(NoticeSource::MainWindow),
                NoticeSource::MainWindow,
            ),
            (
                "tray",
                Input::Service(ServiceCommand::ToggleMode).with_notice_source(NoticeSource::Board),
                NoticeSource::Board,
            ),
            (
                "hotkey menu",
                Input::Event(Event::Command(Command::MenuKey)),
                NoticeSource::Board,
            ),
            (
                "direct hotkey",
                Input::Event(Event::Command(Command::Direct(DirectHotkey::ToggleMode))),
                NoticeSource::Board,
            ),
            (
                "item menu",
                Input::Event(Event::Command(Command::ItemMenu {
                    item: ItemId(2),
                    point,
                })),
                NoticeSource::Item(ItemId(2)),
            ),
            (
                "item key",
                Input::Event(Event::Command(Command::Key {
                    item: ItemId(2),
                    key: crate::ref_board::board_state::ItemKey::V,
                    modifiers: crate::ref_board::board_state::Modifiers {
                        ctrl: true,
                        shift: false,
                    },
                })),
                NoticeSource::Item(ItemId(2)),
            ),
            (
                "item mouse",
                Input::Event(Event::Command(Command::PointerDown {
                    item: ItemId(2),
                    point,
                    button: crate::ref_board::board_state::PointerButton::Right,
                    modifiers: crate::ref_board::board_state::Modifiers::default(),
                    double_click: false,
                })),
                NoticeSource::Item(ItemId(2)),
            ),
            (
                "item wheel",
                Input::Event(Event::Command(Command::Wheel {
                    item: ItemId(2),
                    notches: 1,
                    point,
                    ctrl: false,
                })),
                NoticeSource::Item(ItemId(2)),
            ),
            (
                "item copy",
                Input::Event(Event::Command(Command::CopyItem(ItemId(2)))),
                NoticeSource::Item(ItemId(2)),
            ),
            (
                "inspected drop",
                Input::DropPathsReady(DropPathsReady {
                    paths: vec![],
                    skipped: true,
                    point,
                    monitor: monitor.clone(),
                    origin,
                }),
                NoticeSource::Placement(point),
            ),
            (
                "startup registration",
                Input::Service(ServiceCommand::ApplyHotkeys(Hotkeys::default())),
                NoticeSource::Background,
            ),
            (
                "startup store",
                Input::Store(StoreReply::Initial, Err(WorkerError::Unavailable)),
                NoticeSource::Background,
            ),
            (
                "render recovery",
                Input::Event(Event::RenderingFailed(RenderFailure::DeviceLost)),
                NoticeSource::Background,
            ),
            (
                "display change",
                Input::RefreshWindows { notify: true },
                NoticeSource::Background,
            ),
        ];
        for (kind, expected) in [
            (PlaceSource::Main, NoticeSource::MainWindow),
            (PlaceSource::Drop, NoticeSource::Placement(point)),
            (PlaceSource::Paste, NoticeSource::Placement(point)),
        ] {
            cases.push((
                "placement acceptance",
                Input::Service(ServiceCommand::Place {
                    request: request(kind),
                    material: PlacementMaterial::file("unused.jpg".into()),
                    budget_bytes: 4,
                }),
                expected,
            ));
            cases.push((
                "stored add reply",
                Input::Store(
                    StoreReply::Added(placement(kind)),
                    Err(WorkerError::ChangesStopped),
                ),
                expected,
            ));
            let (prepared, _ack) =
                prepared_for_test(&PreparationControl::default(), placement(kind));
            cases.push(("prepared reply", Input::Prepared(prepared), expected));
        }
        for source in [
            NoticeSource::MainWindow,
            NoticeSource::Item(ItemId(2)),
            NoticeSource::Board,
        ] {
            cases.push((
                "save/copy reply",
                Input::Store(StoreReply::Copied, Err(WorkerError::ChangesStopped))
                    .with_notice_source(source),
                source,
            ));
            cases.push((
                "deferred continuation",
                Input::Event(Event::Command(Command::RejectInput).with_notice_source(source)),
                source,
            ));
        }
        let snapshot = RefBoardSnapshot::default();
        for (producer, input, expected) in cases {
            let source = NoticeSource::input(&input);
            assert_eq!(source, expected, "{producer}");
            for visible in [false, true] {
                for notice in [
                    RefBoardNotification::SettingsSaveFailed,
                    RefBoardNotification::DropFilesSkipped,
                    RefBoardNotification::PreparationFailed("failure".into()),
                    RefBoardNotification::PlacementFailed,
                    RefBoardNotification::MenuFailed,
                    RefBoardNotification::ChangesStopped,
                    RefBoardNotification::Unavailable,
                    RefBoardNotification::HotkeyFailed {
                        action: HotkeyAction::Menu,
                        key: Hotkey::None,
                    },
                    RefBoardNotification::Board(Notification::InputRejected),
                    RefBoardNotification::Board(Notification::WorkspaceMissing),
                    RefBoardNotification::Board(Notification::OverBudget),
                    RefBoardNotification::Board(Notification::CreationFailed),
                    RefBoardNotification::Board(Notification::ChangesStopped),
                    RefBoardNotification::Board(Notification::RenderingRestarted),
                    RefBoardNotification::Board(Notification::RenderingUnavailable),
                ] {
                    let toast_expected = visible
                        && matches!(source, NoticeSource::MainWindow | NoticeSource::Background);
                    assert_eq!(
                        plan(&notice, source, &snapshot, visible).is_some(),
                        !toast_expected,
                        "{producer}"
                    );
                    assert_eq!(
                        toast(&SourcedNotice { notice, source }, &snapshot, visible).is_some(),
                        toast_expected,
                        "{producer}"
                    );
                }
            }
        }
    }

    #[test]
    fn notice_style_is_clickable_layered_and_fully_opaque_without_activation() {
        assert_eq!(NOTICE_EXTENDED_STYLE, 0x08080088);
        assert_eq!(NOTICE_ALPHA, 255);
    }

    #[test]
    fn notice_lifetime_matches_shared_warning_text_timing_for_every_duration() {
        use crate::{
            feedback::{FeedbackKind, FeedbackTiming, resolve_timing},
            settings::NotificationDuration,
        };
        for setting in [
            NotificationDuration::Short,
            NotificationDuration::Standard,
            NotificationDuration::Long,
        ] {
            for text in [
                "短い通知".to_owned(),
                "長い通知を表示するための文章です".repeat(20),
            ] {
                let expected =
                    resolve_timing(setting, FeedbackKind::Warning, &text, FeedbackTiming::Text)
                        .seconds;
                assert_eq!(
                    lifetime(setting, &text),
                    std::time::Duration::from_secs_f32(expected)
                );
            }
        }
    }

    fn snapshot(registered: Option<bool>) -> RefBoardSnapshot {
        RefBoardSnapshot {
            hotkeys: vec![HotkeyRegistration {
                action: HotkeyAction::Menu,
                key: "Ctrl+Shift+Alt+Z".parse().unwrap(),
                registered,
                error_code: None,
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
                let planned = plan(&notice, NoticeSource::Background, &snapshot, visible).unwrap();
                assert_eq!(planned.anchor, anchor);
                assert_eq!(planned.text, notice.message(&snapshot));
                assert!(notice.app_message().is_none());
            }
            let notice = RefBoardNotification::PreparationFailed("failure".into());
            assert_eq!(
                plan(&notice, NoticeSource::Background, &snapshot, visible).is_some(),
                !visible
            );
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
            error_code: None,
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
        assert!(direct_only.contains("設定 > 付箋ボードの設定…"));
        snapshot.hotkeys[1].registered = Some(false);
        assert!(!notice.message(&snapshot).contains("Ctrl+M"));
    }
}
