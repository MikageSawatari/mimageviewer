//! Pure board-thread decisions (§5.2). Apply the returned state before executing
//! effects, in order: ReleaseCapture/EndMenu can synchronously reenter the owner.
//! No HWND, worker, App, Settings or persistence implementation belongs here.
use std::collections::VecDeque;

#[cfg(test)]
#[path = "board_state_tests.rs"]
mod tests;

#[path = "board_input.rs"]
mod input;
#[path = "board_item_menu.rs"]
mod item_menu;
#[path = "board_marks.rs"]
mod marking;
pub(crate) use input::{CursorKind, ExternalInputKind, ItemKey, Modifiers, PointerButton};

use super::{
    geometry::{self, CropSession, ImageSize, ItemWindowGeometry, Point, Rect, WindowGeometry},
    model::{
        DisplayRestore, DisplayState as SavedDisplayState, ImageHash, ItemId, ItemRow, ItemView,
        NormRect, OperationMode, Placement, WorkspaceId,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ticket(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    pub workspace: WorkspaceId,
    pub ticket: Ticket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CaptureToken(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShownItem {
    pub id: ItemId,
    pub image_hash: ImageHash,
    pub image_size: ImageSize,
    pub window: WindowGeometry,
    pub placement: Placement,
    pub view: ItemView,
    pub z: i64,
    pub memo: String,
    pub marks: Vec<super::marks::Mark>,
    pub revision: u64,
    pub monitor: Monitor,
}

impl ShownItem {
    pub fn from_row(row: &ItemRow) -> Option<Self> {
        let p = &row.placement;
        Some(Self {
            id: row.id,
            image_hash: row.image_hash,
            image_size: row.image_size,
            window: geometry::window_geometry(
                row.image_size,
                &row.view,
                Point {
                    x: f64::from(p.x),
                    y: f64::from(p.y),
                },
                p.scale,
            )?,
            placement: p.clone(),
            view: row.view.clone(),
            z: row.z,
            memo: row.memo.clone(),
            marks: row.marks.clone(),
            revision: 0,
            monitor: Monitor {
                device: p.monitor_device.clone(),
                work_rect: p.monitor_work_rect,
                dpi: p.dpi,
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlacementSave {
    Placement,
    Crop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShownPhase {
    Loading(Ticket),
    Ready,
}

/// Unlike saved model::DisplayState, this runtime state owns loading tickets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RuntimeDisplayState {
    Empty,
    Hidden(WorkspaceId),
    Shown {
        workspace: WorkspaceId,
        phase: ShownPhase,
    },
}

impl RuntimeDisplayState {
    pub fn saved(self) -> SavedDisplayState {
        match self {
            Self::Empty => SavedDisplayState::Empty,
            Self::Hidden(ws) => SavedDisplayState::Hidden(ws),
            Self::Shown { workspace, .. } => SavedDisplayState::Shown(workspace),
        }
    }

    pub fn selected(self) -> Option<WorkspaceId> {
        match self {
            Self::Empty => None,
            Self::Hidden(ws) | Self::Shown { workspace: ws, .. } => Some(ws),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Monitor {
    pub device: String,
    pub work_rect: [i32; 4],
    pub dpi: u32,
}

impl Monitor {
    pub fn work_area(&self) -> Rect {
        let [left, top, right, bottom] = self.work_rect;
        Rect {
            x: f64::from(left),
            y: f64::from(top),
            width: f64::from(right) - f64::from(left),
            height: f64::from(bottom) - f64::from(top),
        }
    }

    pub(super) fn placement(&self, window: WindowGeometry) -> Placement {
        Placement {
            x: window.rect.x.round() as i32,
            y: window.rect.y.round() as i32,
            scale: window.scale,
            monitor_device: self.device.clone(),
            monitor_work_rect: self.work_rect,
            dpi: self.dpi,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drag {
    pub item: ItemId,
    pub original: WindowGeometry,
    pub baseline: WindowGeometry,
    pub current: WindowGeometry,
    pub monitor: Monitor,
    pub original_monitor: Monitor,
    pub token: CaptureToken,
    pub anchor: Point,
    pub hit: geometry::Hit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CropDrag {
    pub before: NormRect,
    pub token: CaptureToken,
    pub anchor: Point,
    pub hit: geometry::Hit,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CropEdit {
    pub item: ItemId,
    pub session: CropSession,
    pub crop: NormRect,
    pub monitor: Monitor,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Gesture {
    #[default]
    Idle,
    Marking {
        item: ItemId,
        tool: super::marks::Tool,
        drag: Option<super::marks::MarkDrag>,
        style_open: bool,
    },
    Moving(Drag),
    Resizing(Drag, ResizeKind),
    Cropping {
        edit: CropEdit,
        drag: Option<CropDrag>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ResizeKind {
    Normal,
    Crop {
        original: NormRect,
        baseline: NormRect,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointerObservation {
    pub item: Option<ItemId>,
    pub point: Point,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EdgeHint {
    pub point: Point,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MenuOwner {
    Hotkey,
    Item { item: ItemId, point: Point },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ModalState {
    #[default]
    None,
    /// Reject new user input; unlike menus this variant has no deferred queue.
    Reject(super::memo::RejectModal),
    Open {
        owner: MenuOwner,
        deferred: VecDeque<Event>,
    },
    /// Wait for MenuClosed before applying any deferred command.
    Closing {
        owner: MenuOwner,
        deferred: VecDeque<Event>,
    },
}

/// One reducer-owned right-button sequence. No release can invent acceptance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RightMenuPress {
    #[default]
    Idle,
    Accepted {
        origin: Origin,
        item: ItemId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaceSource {
    Main,
    Paste,
    Drop,
    Capture,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PlacePosition {
    CursorMonitor(Monitor),
    Drop {
        point: Point,
        monitor: Monitor,
    },
    /// Original selection in physical pixels; offset one step and fit at
    /// preparation using this center monitor's frozen work area and DPI.
    Capture {
        rect: Rect,
        monitor: Monitor,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlaceRequest {
    /// Unique within the service session; the payload stays with the adapter.
    pub id: RequestId,
    pub source: PlaceSource,
    pub position: PlacePosition,
    pub origin: Option<Origin>,
}

/// Carry unchanged through preparation, store submission and the add reply.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AcceptedPlacement {
    pub request: PlaceRequest,
    pub workspace: WorkspaceId,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum CreationState {
    #[default]
    Idle,
    Placing {
        ticket: Ticket,
        intent: DisplayIntent,
        requests: Vec<PlaceRequest>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayIntent {
    Show,
    Hide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CreationReason {
    Management,
    Placement(Ticket),
    Capture(RequestId),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AddResult {
    Added(ItemRow),
    WorkspaceMissing,
    OverBudget,
}

pub(crate) fn item_row_id(event: &Event) -> Option<ItemId> {
    match event.unsourced() {
        Event::Added {
            result: AddResult::Added(row),
            ..
        }
        | Event::Duplicated { row: Some(row), .. } => Some(row.id),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DirectHotkey {
    ToggleDisplay,
    ToggleMode,
    NextBoard,
    PreviousBoard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrangementScope {
    Offscreen,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ArrangementContext {
    pub workspace: WorkspaceId,
    pub ticket: Ticket,
    pub scope: ArrangementScope,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Command {
    CaptureRegion,
    BeginCapture {
        request: RequestId,
        preloaded: bool,
    },
    PointerDown {
        item: ItemId,
        point: Point,
        button: PointerButton,
        modifiers: Modifiers,
        double_click: bool,
    },
    PointerMove {
        item: ItemId,
        point: Point,
    },
    PointerLeave(ItemId),
    PointerUp,
    PointerReleased {
        item: ItemId,
        point: Point,
        button: PointerButton,
    },
    Wheel {
        item: ItemId,
        notches: i32,
        point: Point,
        ctrl: bool,
    },
    Key {
        item: ItemId,
        key: ItemKey,
        modifiers: Modifiers,
    },
    Raise(ItemId),
    Duplicate(ItemId),
    CopyItem(ItemId),
    ReadClipboard {
        request: RequestId,
        origin: Origin,
        position: PlacePosition,
    },
    SetMarkStyle(super::marks::MarkStyleChoice),
    MarkTool {
        item: ItemId,
        tool: super::marks::Tool,
    },
    RemoveLastMark(ItemId),
    ClearMarks(ItemId),
    EditMemo(ItemId),
    ClearMemo(ItemId),
    StartCrop(ItemId),
    ResetCrop(ItemId),
    SetOpacity {
        item: ItemId,
        opacity: f32,
    },
    /// Resolve the item's current board and toggle its latest topmost value.
    ToggleItemTopmost(ItemId),
    SaveCurrentPlacement {
        item: ItemId,
        monitor: Monitor,
        kind: PlacementSave,
    },
    Show,
    Hide,
    ToggleDisplay,
    Switch(WorkspaceId),
    NextBoard,
    PreviousBoard,
    SetMode(OperationMode),
    ToggleMode,
    RecallOffscreen,
    GatherAll,
    BringToFront,
    /// Internal continuation: collect only AFTER cancellation's SetWindow and
    /// ReleaseCapture effects. No new pending state or asynchronous worker.
    ArrangeItems {
        context: ArrangementContext,
        windows: Vec<ItemWindowGeometry>,
        monitors: Vec<Monitor>,
        target: Monitor,
    },
    Place(PlaceRequest),
    CompletePreparation(AcceptedPlacement),
    RejectInput,
    CreateWorkspace(String),
    RenameWorkspace {
        workspace: WorkspaceId,
        name: String,
    },
    SetTopmost {
        workspace: WorkspaceId,
        topmost: bool,
    },
    DeleteWorkspace(WorkspaceId),
    MenuKey,
    ItemMenu {
        item: ItemId,
        point: Point,
    },
    Direct(DirectHotkey),
    BeginMove(Drag),
    BeginResize(Drag),
    DragTo(WindowGeometry),
    BeginCrop(CropEdit),
    BeginCropDrag,
    CropTo(NormRect),
    ReleasePointer,
    ConfirmCrop,
    CancelGesture,
    /// Rotation/flips/opacity/crop reset: deliberately no Placement payload.
    SetView {
        item: ItemId,
        view: ItemView,
    },
    RemoveItem(ItemId),
    /// Discrete move/zoom/middle-click commit. ViewOnly/crop gates are shared.
    CommitPlacement {
        item: ItemId,
        window: WindowGeometry,
        monitor: Monitor,
    },
    /// Middle-click commits placement and opacity together.
    ResetActualSize {
        item: ItemId,
        window: WindowGeometry,
        cursor: Point,
        monitor: Monitor,
        view: ItemView,
    },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event {
    CaptureReady {
        request: RequestId,
        outputs: Vec<super::capture_pixels::CaptureRect>,
    },
    CaptureDown {
        request: RequestId,
        output: usize,
        point: super::capture_pixels::CapturePoint,
    },
    CaptureMove {
        request: RequestId,
        point: super::capture_pixels::CapturePoint,
    },
    CaptureUp {
        request: RequestId,
        point: super::capture_pixels::CapturePoint,
    },
    CaptureCancel(RequestId),
    CaptureFailed {
        request: RequestId,
        error: String,
    },
    /// Service/App boundary, distinct from new item-window input.
    ExternalCommand(Command),
    MarkHit {
        item: ItemId,
        revision: u64,
        index: Option<usize>,
    },
    MemoFailed {
        session: super::memo::Session,
        error: String,
    },
    MemoFinished {
        session: super::memo::Session,
        text: Option<String>,
    },
    ReconcilePointer,
    PointerObserved(PointerObservation),
    WithNoticeSource {
        source: super::notices::NoticeSource,
        event: Box<Event>,
    },
    /// Terminal receipt for a paste; unrelated/stale request ids are ignored.
    PasteFinished(RequestId),
    RenderingFailed(RenderFailure),
    /// Runtime facts collected after native creation/display changes. Saved
    /// placement and the restored physical geometry are deliberately untouched.
    MonitorsResolved {
        origin: Origin,
        monitors: Vec<(ItemId, Monitor)>,
    },
    GripMetricsResolved {
        dpi: u32,
        metrics: geometry::GripMetrics,
    },
    Command(Command),
    /// Applied immediately, including inside a native menu's modal loop.
    ChangesStopped,
    Loaded {
        workspace: WorkspaceId,
        ticket: Ticket,
        items: Vec<ItemRow>,
    },
    Added {
        placement: AcceptedPlacement,
        result: AddResult,
    },
    WorkspaceCreated {
        reason: CreationReason,
        workspace: WorkspaceId,
    },
    WorkspaceCreationFailed(CreationReason),
    /// Confirmation only. `remaining` is the store snapshot at deletion time;
    /// later commands may already have removed more boards or selected another.
    WorkspaceDeleted {
        workspace: WorkspaceId,
        remaining: Vec<WorkspaceId>,
    },
    MenuClosed(MenuOwner),
    Duplicated {
        origin: Origin,
        row: Option<ItemRow>,
    },
    Raised {
        origin: Origin,
        item: ItemId,
        z: Option<i64>,
    },
    CaptureLost {
        token: CaptureToken,
    },
    DpiChanged {
        item: ItemId,
        suggested: Rect,
        monitor: Monitor,
    },
}

impl Event {
    pub fn unsourced(&self) -> &Self {
        match self {
            Self::WithNoticeSource { event, .. } => event.unsourced(),
            event => event,
        }
    }
    pub fn into_unsourced(self) -> Self {
        match self {
            Self::WithNoticeSource { event, .. } => event.into_unsourced(),
            event => event,
        }
    }
    pub fn with_notice_source(self, source: super::notices::NoticeSource) -> Self {
        if super::notices::NoticeSource::event(&self) == source {
            self
        } else {
            Self::WithNoticeSource {
                source,
                event: Box::new(self.into_unsourced()),
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notification {
    RenderingRestarted,
    RenderingUnavailable,
    WorkspaceMissing,
    OverBudget,
    InputRejected,
    CreationFailed,
    ChangesStopped,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    ReserveCapture,
    SuspendCaptureFeedback,
    NotifyCaptureFailure(String),
    AcquireDesktop {
        request: RequestId,
        preloaded: bool,
    },
    ShowCapture(RequestId),
    DrawCapture(Option<super::capture_pixels::CaptureRect>),
    EndCapture,
    PrepareCapture {
        request: RequestId,
        origin: Origin,
        output: usize,
        rect: super::capture_pixels::CaptureRect,
    },
    ApplyMarks {
        item: ItemId,
        marks: Vec<super::marks::Mark>,
        revision: u64,
    },
    PreviewMark {
        item: ItemId,
        mark: Option<super::marks::Mark>,
    },
    SaveMarks {
        item: ItemId,
        marks: Vec<super::marks::Mark>,
    },
    SetToolbar {
        item: ItemId,
        toolbar: Option<super::marks::ToolbarView>,
    },
    HitMark {
        item: ItemId,
        point: Point,
        revision: u64,
    },
    ItemAdded,
    NotifyMemoFailure {
        error: String,
    },
    BeginMemoEdit {
        edit: super::memo::Edit,
        text: String,
    },
    EndMemoEdit(super::memo::Session),
    CollectMemoText(super::memo::Session),
    ApplyMemo {
        item: ItemId,
        text: String,
    },
    SaveMemo {
        item: ItemId,
        text: String,
    },
    CollectPointer,
    SetBorder {
        item: ItemId,
        visible: bool,
    },
    SetEdgeHint(Option<EdgeHint>),
    ReleaseClipboard(RequestId),
    ResetRenderer,
    CloseAllItems,
    LoadBoard {
        workspace: WorkspaceId,
        ticket: Ticket,
    },
    CreateWindows {
        workspace: WorkspaceId,
        items: Vec<ItemId>,
        mode: OperationMode,
        topmost: bool,
    },
    CreateItemWindow {
        workspace: WorkspaceId,
        item: ItemId,
        mode: OperationMode,
        topmost: bool,
        flash: bool,
    },
    SaveDisplay(SavedDisplayState),
    ApplyMode(OperationMode),
    SaveMode(OperationMode),
    CreateWorkspace {
        name: String,
        reason: CreationReason,
    },
    RenameWorkspace {
        workspace: WorkspaceId,
        name: String,
    },
    SaveTopmost {
        workspace: WorkspaceId,
        topmost: bool,
    },
    ApplyTopmost(bool),
    ReapplyTopmost,
    CloseItem(ItemId),
    RaiseItem {
        origin: Origin,
        item: ItemId,
    },
    DuplicateItem {
        origin: Origin,
        item: ItemId,
    },
    ApplyZOrder(ItemId),
    /// Crop entry explicitly transfers keyboard focus to its editing window.
    FocusItem(ItemId),
    /// Reapply confirmed normal-band order, focusing its top window first.
    BringToFront,
    CopyImage {
        image_hash: ImageHash,
        view: ItemView,
    },
    ReadClipboard {
        request: RequestId,
        origin: Origin,
        position: PlacePosition,
    },
    CollectClipboard(Origin),
    DeleteWorkspace(WorkspaceId),
    PreparePlacement(AcceptedPlacement),
    StorePreparedPlacement(RequestId),
    CollectArrangement(ArrangementContext),
    /// Non-saving continuation after a restored window and its synchronous events.
    CollectItemMonitors(Origin),
    CollectPlacement {
        item: ItemId,
        kind: PlacementSave,
    },
    Notify(Notification),
    SetWindow {
        item: ItemId,
        window: WindowGeometry,
    },
    PreviewCrop {
        item: ItemId,
        crop: NormRect,
    },
    BeginCropPreview {
        item: ItemId,
        crop: NormRect,
    },
    EndCropPreview {
        item: ItemId,
        view: ItemView,
    },
    AcquireCapture {
        item: ItemId,
        token: CaptureToken,
    },
    ReleaseCapture,
    OpenMenu(MenuOwner),
    CloseMenu(MenuOwner),
    /// Replay one event/transition at a time before newer channel traffic. Do not
    /// collapse their effects into one transition: capture callbacks must see
    /// the state of the event that emitted ReleaseCapture, not a later gesture.
    DispatchDeferred(VecDeque<Event>),
    SavePlacement {
        item: ItemId,
        placement: Placement,
    },
    ApplyView {
        item: ItemId,
        view: ItemView,
    },
    SaveView {
        item: ItemId,
        view: ItemView,
    },
    SaveCrop {
        item: ItemId,
        view: ItemView,
        placement: Placement,
    },
    RemoveItem(ItemId),
    CancelPreparation,
    /// The process owner drains already-accepted store writes, then joins (§10).
    DrainStoreAndStop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunState {
    Running,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeState {
    Writable,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RenderFailure {
    DeviceLost,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RenderRecovery {
    Fresh,
    Retried,
    Disabled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PasteState {
    #[default]
    Idle,
    InFlight(RequestId),
    Capture(RequestId),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BoardState {
    display: RuntimeDisplayState,
    mode: OperationMode,
    gesture: Gesture,
    modal: ModalState,
    workspaces: Vec<WorkspaceId>,
    ticket: Ticket,
    creation: CreationState,
    run: RunState,
    changes: ChangeState,
    rendering: RenderRecovery,
    shown: Vec<ShownItem>,
    topmost: std::collections::HashMap<WorkspaceId, bool>,
    grips: std::collections::HashMap<u32, geometry::GripMetrics>,
    capture_serial: u64,
    memo_serial: u64,
    mark_style: super::marks::MarkStyle,
    right_menu_press: RightMenuPress,
    pointer: PointerObservation,
    paste: PasteState,
}

/// Shared by reducer adoption and every menu's snapshot projection.
pub(crate) fn bring_to_front_available(
    display: Option<RuntimeDisplayState>,
    topmost: Option<bool>,
    shown_item_count: usize,
) -> bool {
    matches!(
        display,
        Some(RuntimeDisplayState::Shown {
            phase: ShownPhase::Ready,
            ..
        })
    ) && topmost == Some(false)
        && shown_item_count > 0
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Transition {
    pub state: BoardState,
    pub effects: Vec<Effect>,
}

impl BoardState {
    /// Use the resolved selection and correction obligation from load_summary.
    /// Its workspace snapshot is ordered by (sort_order, id).
    /// Creation replies append in store FIFO order. Service startup is P2.
    pub fn new(
        workspaces: Vec<WorkspaceId>,
        display_restore: DisplayRestore,
        mode: OperationMode,
    ) -> Transition {
        let mut state = Self {
            display: RuntimeDisplayState::Empty,
            mode,
            gesture: Gesture::Idle,
            modal: ModalState::None,
            workspaces,
            ticket: Ticket(0),
            creation: CreationState::Idle,
            run: RunState::Running,
            changes: ChangeState::Writable,
            rendering: RenderRecovery::Fresh,
            shown: Vec::new(),
            topmost: std::collections::HashMap::new(),
            grips: std::collections::HashMap::new(),
            capture_serial: 0,
            memo_serial: 0,
            mark_style: super::marks::MarkStyle::default(),
            right_menu_press: RightMenuPress::Idle,
            pointer: PointerObservation {
                item: None,
                point: Point { x: 0.0, y: 0.0 },
            },
            paste: PasteState::Idle,
        };
        let mut effects = Vec::new();
        match display_restore.resolved() {
            SavedDisplayState::Shown(ws) => state.show(ws, &mut effects),
            SavedDisplayState::Hidden(ws) => state.display = RuntimeDisplayState::Hidden(ws),
            SavedDisplayState::Empty => {}
        }
        if let DisplayRestore::Corrected(display) = display_restore {
            effects.push(Effect::SaveDisplay(display));
        }
        Transition { state, effects }
    }

    pub fn display(&self) -> RuntimeDisplayState {
        self.display
    }
    pub fn mode(&self) -> OperationMode {
        self.mode
    }
    pub fn changes(&self) -> ChangeState {
        self.changes
    }
    pub fn gesture(&self) -> &Gesture {
        &self.gesture
    }
    pub fn modal(&self) -> &ModalState {
        &self.modal
    }
    pub fn run_state(&self) -> RunState {
        self.run
    }
    pub fn workspaces(&self) -> &[WorkspaceId] {
        &self.workspaces
    }

    /// Payloads remain in the adapter only while the reducer defers acceptance.
    pub fn pending_placements(&self) -> Vec<RequestId> {
        let mut ids: Vec<RequestId> = match &self.creation {
            CreationState::Placing { requests, .. } => {
                requests.iter().map(|request| request.id).collect()
            }
            CreationState::Idle => Vec::new(),
        };
        if let ModalState::Open { deferred, .. } | ModalState::Closing { deferred, .. } =
            &self.modal
        {
            ids.extend(deferred.iter().filter_map(|event| match event.unsourced() {
                Event::Command(Command::Place(request)) => Some(request.id),
                Event::Command(Command::CompletePreparation(placement)) => {
                    Some(placement.request.id)
                }
                _ => None,
            }));
        }
        ids
    }

    pub fn deferred_loads(&self) -> Vec<(WorkspaceId, Ticket)> {
        match &self.modal {
            ModalState::Open { deferred, .. } | ModalState::Closing { deferred, .. } => deferred
                .iter()
                .filter_map(|event| match event.unsourced() {
                    Event::Loaded {
                        workspace, ticket, ..
                    } => Some((*workspace, *ticket)),
                    _ => None,
                })
                .collect(),
            ModalState::None | ModalState::Reject(_) => Vec::new(),
        }
    }

    pub fn deferred_item_rows(&self) -> Vec<ItemId> {
        match &self.modal {
            ModalState::Open { deferred, .. } | ModalState::Closing { deferred, .. } => {
                deferred.iter().filter_map(item_row_id).collect()
            }
            ModalState::None | ModalState::Reject(_) => Vec::new(),
        }
    }

    pub fn reduce(mut self, event: Event) -> Transition {
        let presentation = self.pointer_presentation();
        let toolbar = self.toolbar_presentation();
        let capture = self.capture_token();
        let was_editing = self.edit_session_item().is_some();
        let source = super::notices::NoticeSource::event(&event);
        let event = event.into_unsourced();
        let before = self.display.saved();
        let mut effects = Vec::new();
        self.handle(event, source, &mut effects);
        if self.modal == ModalState::None
            && ((capture.is_some() && self.capture_token().is_none())
                || (was_editing && self.gesture == Gesture::Idle))
        {
            effects.push(Effect::CollectPointer);
        }
        if !self.edits_available()
            || self.modal != ModalState::None
            || self.edit_session_item().is_some()
        {
            self.pointer.item = None;
        }
        if self
            .pointer
            .item
            .is_some_and(|item| self.item(item).is_none())
        {
            self.pointer.item = None;
        }
        let next = self.pointer_presentation();
        let mut decoration = Vec::new();
        let next_toolbar = self.toolbar_presentation();
        if toolbar != next_toolbar {
            if toolbar.map(|(item, _)| item) != next_toolbar.map(|(item, _)| item)
                && let Some((item, _)) = toolbar
            {
                decoration.push(Effect::SetToolbar {
                    item,
                    toolbar: None,
                });
            }
            if let Some((item, toolbar)) = next_toolbar {
                decoration.push(Effect::SetToolbar {
                    item,
                    toolbar: Some(toolbar),
                });
            }
        }
        if presentation.0 != next.0 {
            if let Some(item) = presentation.0 {
                decoration.push(Effect::SetBorder {
                    item,
                    visible: false,
                });
            }
            if let Some(item) = next.0 {
                decoration.push(Effect::SetBorder {
                    item,
                    visible: true,
                });
            }
        }
        if presentation.1 != next.1 {
            decoration.push(Effect::SetEdgeHint(next.1));
        }
        decoration.append(&mut effects);
        effects = decoration;
        // One persistence boundary for every event, including async replies.
        // The store only executes these explicit saves; create/delete never
        // choose a selection. Loading/Ready alone is not a persisted change.
        let after = self.display.saved();
        if self.changes == ChangeState::Writable && after != before {
            effects.push(Effect::SaveDisplay(after));
        }
        Transition {
            state: self,
            effects,
        }
    }

    pub fn paste_request(&self) -> Option<RequestId> {
        match self.paste {
            PasteState::Idle | PasteState::Capture(_) => None,
            PasteState::InFlight(request) => Some(request),
        }
    }

    fn finish_paste(&mut self, request: RequestId, effects: &mut Vec<Effect>) {
        if matches!(self.paste, PasteState::InFlight(id) | PasteState::Capture(id) if id == request)
        {
            self.paste = PasteState::Idle;
            effects.push(Effect::ReleaseClipboard(request));
        }
    }

    fn cancel_paste(&mut self, effects: &mut Vec<Effect>) {
        if let Some(request) = self.paste_request() {
            self.finish_paste(request, effects);
        }
    }

    pub fn memo_edit(&self) -> Option<super::memo::Edit> {
        match self.modal {
            ModalState::Reject(
                super::memo::RejectModal::MemoEdit(edit)
                | super::memo::RejectModal::MemoCommitClick { edit, .. },
            ) => Some(edit),
            _ => None,
        }
    }
    fn finish_memo(
        &mut self,
        session: super::memo::Session,
        text: Option<String>,
        effects: &mut Vec<Effect>,
    ) {
        let Some(edit) = self.memo_edit().filter(|edit| edit.session == session) else {
            return;
        };
        self.modal = match self.modal {
            ModalState::Reject(super::memo::RejectModal::MemoCommitClick { click, .. }) => {
                ModalState::Reject(super::memo::RejectModal::ConsumedClick(click))
            }
            _ => ModalState::None,
        };
        effects.push(Effect::EndMemoEdit(session));
        if let Some(text) = text {
            if let super::memo::Target::TextMark { at, size, color } = edit.target {
                if !text.is_empty() {
                    self.append_mark(
                        edit.item,
                        super::marks::Mark::Text {
                            at,
                            size,
                            text,
                            color,
                        },
                        effects,
                    );
                }
            } else if super::memo::valid_text(&text) {
                if self.changes == ChangeState::Writable {
                    if let Some(shown) = self.item_mut(edit.item) {
                        shown.memo = text.clone();
                        effects.push(Effect::ApplyMemo {
                            item: edit.item,
                            text: text.clone(),
                        });
                        effects.push(Effect::SaveMemo {
                            item: edit.item,
                            text,
                        });
                    }
                }
            }
        }
        if self.modal == ModalState::None {
            effects.push(Effect::CollectPointer);
        }
    }
    fn cancel_memo(&mut self, effects: &mut Vec<Effect>) {
        let click = self.memo_click();
        if let Some(edit) = self.memo_edit() {
            self.finish_memo(edit.session, None, effects);
        }
        if matches!(self.modal, ModalState::Reject(_)) {
            self.modal = ModalState::None;
        }
        if click.is_some() {
            effects.push(Effect::ReleaseCapture);
        }
    }
    pub fn memo_click(&self) -> Option<super::memo::Click> {
        match self.modal {
            ModalState::Reject(
                super::memo::RejectModal::MemoCommitClick { click, .. }
                | super::memo::RejectModal::ConsumedClick(click),
            ) => Some(click),
            _ => None,
        }
    }
    fn release_memo_click(&mut self, effects: &mut Vec<Effect>) {
        self.modal = match self.modal {
            ModalState::Reject(super::memo::RejectModal::MemoCommitClick { edit, .. }) => {
                ModalState::Reject(super::memo::RejectModal::MemoEdit(edit))
            }
            _ => ModalState::None,
        };
        effects.push(Effect::ReleaseCapture);
    }

    fn next_ticket(&mut self, effects: &mut Vec<Effect>) -> Ticket {
        self.cancel_region_capture(effects);
        self.right_menu_press = RightMenuPress::Idle;
        self.cancel_paste(effects);
        // Exhaustion is impossible in a process lifetime; never recycle tickets.
        self.ticket.0 = self
            .ticket
            .0
            .checked_add(1)
            .expect("board ticket exhausted");
        self.ticket
    }

    fn ready(&self) -> bool {
        matches!(
            self.display,
            RuntimeDisplayState::Shown {
                phase: ShownPhase::Ready,
                ..
            }
        )
    }

    fn edits_available(&self) -> bool {
        self.changes == ChangeState::Writable
            && self.rendering != RenderRecovery::Disabled
            && self.ready()
            && self.mode == OperationMode::Movable
    }

    fn can_edit(&self) -> bool {
        self.edits_available() && self.gesture == Gesture::Idle
    }

    pub fn grip_metrics(&self, dpi: u32) -> geometry::GripMetrics {
        self.grips
            .get(&dpi)
            .copied()
            .unwrap_or_else(|| geometry::GripMetrics::assumed(dpi))
    }

    pub fn pointer_presentation(&self) -> (Option<ItemId>, Option<EdgeHint>) {
        if self.run != RunState::Running
            || !self.edits_available()
            || self.modal != ModalState::None
        {
            return (None, None);
        }
        match &self.gesture {
            Gesture::Moving(drag) | Gesture::Resizing(drag, _) => (Some(drag.item), None),
            Gesture::Cropping { .. } | Gesture::Marking { .. } => (self.edit_session_item(), None),
            Gesture::Idle => {
                let Some(shown) = self.pointer.item.and_then(|id| self.item(id)) else {
                    return (None, None);
                };
                let hit = geometry::hit_test(
                    shown.window.rect,
                    self.pointer.point,
                    self.grip_metrics(shown.monitor.dpi),
                );
                if hit == geometry::Hit::Outside {
                    return (None, None);
                };
                (
                    Some(shown.id),
                    (matches!(hit, geometry::Hit::Edge { .. })
                        && self.toolbar_at(shown.id, self.pointer.point).is_none())
                    .then(|| EdgeHint {
                        point: self.pointer.point,
                    }),
                )
            }
        }
    }

    fn restore_drag(
        &mut self,
        drag: Drag,
        crop: Option<NormRect>,
        release: bool,
        effects: &mut Vec<Effect>,
    ) {
        self.set_window(drag.item, drag.original);
        if let Some(shown) = self.item_mut(drag.item) {
            shown.monitor = drag.original_monitor;
            if let Some(crop) = crop {
                shown.view.crop = crop;
                effects.push(Effect::ApplyView {
                    item: drag.item,
                    view: shown.view.clone(),
                });
            }
        }
        effects.push(Effect::SetWindow {
            item: drag.item,
            window: drag.original,
        });
        if release {
            effects.push(Effect::ReleaseCapture);
        }
        self.collect_item_monitors(effects);
    }

    fn cancel_gesture(&mut self, effects: &mut Vec<Effect>) {
        match std::mem::take(&mut self.gesture) {
            Gesture::Idle => {}
            Gesture::Marking { item, drag, .. } => {
                effects.push(Effect::PreviewMark { item, mark: None });
                if drag.is_some() {
                    effects.push(Effect::ReleaseCapture);
                }
            }
            Gesture::Resizing(drag, ResizeKind::Crop { original, .. }) => {
                self.restore_drag(drag, Some(original), true, effects)
            }
            Gesture::Moving(drag) | Gesture::Resizing(drag, _) => {
                self.restore_drag(drag, None, true, effects);
            }
            Gesture::Cropping { edit, .. } => {
                self.set_window(edit.item, edit.session.original);
                effects.push(Effect::EndCropPreview {
                    item: edit.item,
                    view: edit.session.original_view.clone(),
                });
                effects.push(Effect::SetWindow {
                    item: edit.item,
                    window: geometry::cancel_crop(&edit.session),
                });
                effects.push(Effect::ReleaseCapture);
                self.collect_item_monitors(effects);
            }
        }
    }

    fn show(&mut self, workspace: WorkspaceId, effects: &mut Vec<Effect>) {
        if let Some(ticket) = self.begin_show(workspace, effects) {
            effects.push(Effect::LoadBoard { workspace, ticket });
        }
    }

    fn collect_item_monitors(&self, effects: &mut Vec<Effect>) {
        if let Some(origin) = self.origin() {
            effects.push(Effect::CollectItemMonitors(origin));
        }
    }

    fn begin_show(&mut self, workspace: WorkspaceId, effects: &mut Vec<Effect>) -> Option<Ticket> {
        if !self.workspaces.contains(&workspace) {
            return None;
        }
        self.cancel_gesture(effects);
        let ticket = self.next_ticket(effects);
        self.display = RuntimeDisplayState::Shown {
            workspace,
            phase: ShownPhase::Loading(ticket),
        };
        self.shown.clear();
        effects.push(Effect::CloseAllItems);
        Some(ticket)
    }

    fn hide(&mut self, effects: &mut Vec<Effect>) {
        self.cancel_gesture(effects);
        self.next_ticket(effects);
        if let CreationState::Placing { intent, .. } = &mut self.creation {
            *intent = DisplayIntent::Hide;
        }
        self.display = self
            .display
            .selected()
            .map_or(RuntimeDisplayState::Empty, RuntimeDisplayState::Hidden);
        self.shown.clear();
        effects.push(Effect::CloseAllItems);
    }

    fn open_menu(&mut self, owner: MenuOwner, effects: &mut Vec<Effect>) {
        self.right_menu_press = RightMenuPress::Idle;
        self.cancel_gesture(effects);
        self.modal = ModalState::Open {
            owner,
            deferred: VecDeque::new(),
        };
        effects.push(Effect::OpenMenu(owner));
    }

    fn handle(
        &mut self,
        event: Event,
        source: super::notices::NoticeSource,
        effects: &mut Vec<Effect>,
    ) {
        if self.handle_region_capture(&event, effects) {
            return;
        }
        if let Event::MarkHit {
            item,
            revision,
            index,
        } = event
        {
            self.mark_hit(item, revision, index, effects);
            return;
        }
        if let Event::MemoFailed { session, error } = event {
            if self.memo_edit().is_some_and(|edit| edit.session == session) {
                self.finish_memo(session, None, effects);
                effects.push(Effect::NotifyMemoFailure { error });
            }
            return;
        }
        if let Event::MemoFinished { session, text } = event {
            self.finish_memo(session, text, effects);
            return;
        }
        if matches!(event, Event::Command(Command::Shutdown)) {
            self.cancel_memo(effects);
        }
        let mut event = match event {
            Event::ExternalCommand(command)
                if !matches!(
                    self.modal,
                    ModalState::Open { .. } | ModalState::Closing { .. }
                ) =>
            {
                if matches!(
                    command,
                    Command::Hide
                        | Command::ToggleDisplay
                        | Command::Switch(_)
                        | Command::NextBoard
                        | Command::PreviousBoard
                        | Command::SetMode(OperationMode::ViewOnly)
                        | Command::ToggleMode
                        | Command::RemoveItem(_)
                        | Command::DeleteWorkspace(_)
                        | Command::Shutdown
                ) {
                    self.cancel_memo(effects);
                }
                Event::Command(command)
            }
            event => event,
        };
        // Defer menu input as facts, then adopt once when replayed. A new
        // right down always retires any unmatched previous sequence, even when
        // this new down is rejected by a memo/view-only/other input gate.
        if !matches!(
            self.modal,
            ModalState::Open { .. } | ModalState::Closing { .. }
        ) && matches!(
            &event,
            Event::Command(Command::PointerDown {
                button: PointerButton::Right,
                ..
            })
        ) {
            self.right_menu_press = RightMenuPress::Idle;
        }
        // A release remains an input fact until reducer adoption. Capture
        // makes the up return even when the cursor leaves the original image.
        let released = match &event {
            Event::Command(Command::PointerReleased { button, .. }) => Some(*button),
            Event::Command(Command::PointerUp) => Some(PointerButton::Left),
            _ => None,
        };
        if let Some(click) = self.memo_click() {
            if released == Some(click.button)
                || matches!(&event, Event::CaptureLost { token } if *token == click.token)
            {
                self.release_memo_click(effects);
                return;
            }
            if matches!(
                self.modal,
                ModalState::Reject(super::memo::RejectModal::ConsumedClick(_))
            ) {
                if matches!(&event, Event::Command(Command::PointerDown { button, .. }) if *button == click.button)
                {
                    self.release_memo_click(effects);
                } else if matches!(&event, Event::Command(command) if !matches!(command,
                    Command::Place(PlaceRequest { source:PlaceSource::Paste | PlaceSource::Capture,.. }) |
                    Command::CompletePreparation(_) | Command::SaveCurrentPlacement { .. }))
                {
                    return;
                }
            }
        }
        if let Some(edit) = self.memo_edit() {
            match &event {
                Event::Command(Command::PointerDown { item, button, .. }) => {
                    if matches!(
                        self.modal,
                        ModalState::Reject(super::memo::RejectModal::MemoEdit(_))
                    ) {
                        let click = super::memo::Click {
                            item: *item,
                            button: *button,
                            token: self.next_capture(),
                        };
                        self.modal =
                            ModalState::Reject(super::memo::RejectModal::MemoCommitClick {
                                edit,
                                click,
                            });
                        effects.push(Effect::AcquireCapture {
                            item: *item,
                            token: click.token,
                        });
                        effects.push(Effect::CollectMemoText(edit.session));
                    }
                    return;
                }
                // These are continuations of requests already accepted, never new input.
                Event::Command(
                    Command::Place(PlaceRequest {
                        source: PlaceSource::Paste | PlaceSource::Capture,
                        ..
                    })
                    | Command::CompletePreparation(_)
                    | Command::SaveCurrentPlacement { .. },
                ) => {}
                Event::Command(_) => return,
                _ => {}
            }
        }
        // A completed/cancelled paste is not a new rejected user operation,
        // including while a menu is open or changes have since stopped.
        if let Event::Command(Command::Place(request)) = &event
            && request.source == PlaceSource::Paste
            && self.paste_request() != Some(request.id)
        {
            return;
        }
        if let Event::PointerObserved(observation) = event {
            if self.modal == ModalState::None && self.gesture == Gesture::Idle {
                self.pointer = observation;
            }
            return;
        }
        if matches!(
            event,
            Event::Command(Command::PointerMove { .. } | Command::PointerLeave(_))
        ) {
            if self.modal == ModalState::None && self.edits_available() {
                if let Event::Command(command) = event {
                    self.command(command, effects);
                }
            }
            return;
        }
        if let Event::PasteFinished(request) = event {
            self.finish_paste(request, effects);
            return;
        }
        if self.run == RunState::Stopped {
            return;
        }
        if self.resource_request().is_some()
            && matches!(
                &event,
                Event::Command(
                    Command::Key {
                        key: ItemKey::V,
                        modifiers: Modifiers { ctrl: true, .. },
                        ..
                    } | Command::ReadClipboard { .. }
                )
            )
        {
            // Key repeat while a paste is in flight: ignored without logging.
            return;
        }
        if let Event::Added { placement, .. } = &event
            && matches!(
                placement.request.source,
                PlaceSource::Paste | PlaceSource::Capture
            )
        {
            self.finish_paste(placement.request.id, effects);
        }
        if let Event::Command(Command::CompletePreparation(placement)) = &event
            && matches!(
                placement.request.source,
                PlaceSource::Paste | PlaceSource::Capture
            )
            && self.resource_request() != Some(placement.request.id)
        {
            return;
        }
        if let Event::GripMetricsResolved { dpi, metrics } = event {
            self.grips.insert(dpi, metrics);
            return;
        }
        if let Event::MonitorsResolved { origin, monitors } = event {
            if self.origin() == Some(origin) {
                for (item, monitor) in monitors {
                    if let Some(shown) = self.item_mut(item) {
                        shown.monitor = monitor;
                    }
                }
            }
            return;
        }
        if let Event::RenderingFailed(failure) = event {
            self.cancel_memo(effects);
            if self.rendering == RenderRecovery::Disabled {
                return;
            }
            if failure == RenderFailure::DeviceLost
                && self.rendering == RenderRecovery::Fresh
                && let RuntimeDisplayState::Shown { workspace, .. } = self.display
            {
                self.rendering = RenderRecovery::Retried;
                if let Some(ticket) = self.begin_show(workspace, effects) {
                    effects.push(Effect::ResetRenderer);
                    effects.push(Effect::LoadBoard { workspace, ticket });
                }
                effects.push(Effect::Notify(Notification::RenderingRestarted));
            } else {
                self.rendering = RenderRecovery::Disabled;
                self.cancel_paste(effects);
                self.cancel_gesture(effects);
                self.shown.clear();
                effects.extend([
                    Effect::CloseAllItems,
                    Effect::ResetRenderer,
                    Effect::Notify(Notification::RenderingUnavailable),
                ]);
            }
            return;
        }
        if matches!(event, Event::ChangesStopped) {
            self.cancel_memo(effects);
            self.cancel_paste(effects);
            if self.changes == ChangeState::Writable {
                self.changes = ChangeState::Stopped;
                self.cancel_gesture(effects);
                self.creation = CreationState::Idle;
                effects.extend([
                    Effect::CancelPreparation,
                    Effect::Notify(Notification::ChangesStopped),
                ]);
            }
            return;
        }
        let menu_open = matches!(
            self.modal,
            ModalState::Open { .. } | ModalState::Closing { .. }
        );
        if !menu_open {
            match &event {
                Event::Command(Command::PointerDown {
                    item,
                    point,
                    button: PointerButton::Right,
                    ..
                }) => {
                    if self.item_menu_available(*item) && point.x.is_finite() && point.y.is_finite()
                    {
                        if let Some(origin) = self.origin() {
                            self.right_menu_press = RightMenuPress::Accepted {
                                origin,
                                item: *item,
                            };
                        }
                    }
                    // Copy menus remain available after stop, without Raise or
                    // a mutation-rejected notice for their right down.
                    if self.changes == ChangeState::Stopped {
                        return;
                    }
                }
                Event::Command(Command::PointerReleased {
                    item,
                    point,
                    button: PointerButton::Right,
                }) => {
                    let press = std::mem::take(&mut self.right_menu_press);
                    if !matches!(press, RightMenuPress::Accepted {origin,item:down} if self.origin() == Some(origin) && self.item(down).is_some())
                        || !self.item_menu_available(*item)
                    {
                        return;
                    }
                    // Normalize before ChangesStopped: it already admits the
                    // read-only item menu, not a new mutation-shaped UP type.
                    event = Event::Command(Command::ItemMenu {
                        item: *item,
                        point: *point,
                    });
                }
                _ => {}
            }
        }
        let deferred_right_fact = menu_open
            && matches!(
                &event,
                Event::Command(
                    Command::PointerDown {
                        button: PointerButton::Right,
                        ..
                    } | Command::PointerReleased {
                        button: PointerButton::Right,
                        ..
                    }
                )
            );
        // One admission rule for App/tray, native keys/menus, gesture handlers
        // and async preparation continuations. Deferred commands pass it again
        // when replayed, so a modal loop cannot preserve obsolete admission.
        if self.changes == ChangeState::Stopped
            && !deferred_right_fact
            && let Event::Command(command) = &event
            && !matches!(
                command,
                Command::CopyItem(_)
                    | Command::Key {
                        key: ItemKey::C,
                        modifiers: Modifiers { ctrl: true, .. },
                        ..
                    }
                    | Command::Show
                    | Command::Hide
                    | Command::ToggleDisplay
                    | Command::BringToFront
                    | Command::Switch(_)
                    | Command::NextBoard
                    | Command::PreviousBoard
                    | Command::SetMode(_)
                    | Command::ToggleMode
                    | Command::MenuKey
                    | Command::ItemMenu { .. }
                    | Command::Direct(_)
                    | Command::CancelGesture
                    | Command::Shutdown
            )
        {
            effects.push(Effect::Notify(Notification::ChangesStopped));
            return;
        }
        if let Event::MenuClosed(closed) = event {
            let owner = match &self.modal {
                ModalState::None | ModalState::Reject(_) => return,
                ModalState::Open { owner, .. } | ModalState::Closing { owner, .. } => *owner,
            };
            if owner != closed {
                return;
            }
            let old = std::mem::take(&mut self.modal);
            let mut deferred = match old {
                ModalState::Open { deferred, .. } | ModalState::Closing { deferred, .. } => {
                    deferred
                }
                ModalState::None | ModalState::Reject(_) => unreachable!(),
            };
            // Actions run before pending events. Put the survey in that same
            // replay queue, after the selection's effects and synchronous results.
            deferred.push_back(Event::ReconcilePointer);
            effects.push(Effect::DispatchDeferred(deferred));
            return;
        }
        if matches!(
            self.modal,
            ModalState::Open { .. } | ModalState::Closing { .. }
        ) {
            let interrupt = matches!(
                event,
                Event::Command(Command::MenuKey | Command::Direct(_) | Command::Shutdown)
            );
            let menu_key = matches!(event, Event::Command(Command::MenuKey));
            let old = std::mem::take(&mut self.modal);
            let (owner, mut deferred, closing) = match old {
                ModalState::Open { owner, deferred } => (owner, deferred, false),
                ModalState::Closing { owner, deferred } => (owner, deferred, true),
                ModalState::None | ModalState::Reject(_) => unreachable!(),
            };
            // MenuKey is a dismissal, never a request to reopen the same menu.
            if !menu_key {
                deferred.push_back(event.with_notice_source(source));
            }
            self.modal = if interrupt || closing {
                if !closing {
                    effects.push(Effect::CloseMenu(owner));
                }
                ModalState::Closing { owner, deferred }
            } else {
                ModalState::Open { owner, deferred }
            };
            return;
        }
        match event {
            Event::CaptureReady { .. }
            | Event::CaptureDown { .. }
            | Event::CaptureMove { .. }
            | Event::CaptureUp { .. }
            | Event::CaptureCancel(_)
            | Event::CaptureFailed { .. } => unreachable!(),
            Event::ExternalCommand(_)
            | Event::MarkHit { .. }
            | Event::MemoFailed { .. }
            | Event::MemoFinished { .. } => {
                unreachable!()
            }
            Event::ReconcilePointer => effects.push(Effect::CollectPointer),
            Event::PointerObserved(_) => unreachable!(),
            Event::WithNoticeSource { .. } => unreachable!(),
            Event::PasteFinished(_) => unreachable!(),
            Event::MonitorsResolved { .. } => unreachable!(),
            Event::GripMetricsResolved { .. } => unreachable!(),
            Event::RenderingFailed(_) => unreachable!(),
            Event::ChangesStopped => unreachable!(),
            Event::Command(command) => self.command(command, effects),
            Event::Loaded {
                workspace,
                ticket,
                items,
            } => {
                if self.display
                    == (RuntimeDisplayState::Shown {
                        workspace,
                        phase: ShownPhase::Loading(ticket),
                    })
                {
                    self.display = RuntimeDisplayState::Shown {
                        workspace,
                        phase: ShownPhase::Ready,
                    };
                    if self.rendering == RenderRecovery::Disabled {
                        return;
                    }
                    self.shown = items.iter().filter_map(ShownItem::from_row).collect();
                    self.shown.sort_by_key(|item| (item.z, item.id.0));
                    effects.push(Effect::CreateWindows {
                        workspace,
                        items: self.shown.iter().map(|item| item.id).collect(),
                        mode: self.mode,
                        topmost: self.is_topmost(workspace),
                    });
                }
            }
            Event::Added { placement, result } => {
                if self.workspaces.contains(&placement.workspace)
                    && matches!(&result, AddResult::Added(_))
                {
                    effects.push(Effect::ItemAdded);
                }
                match result {
                    _ if !self.workspaces.contains(&placement.workspace) => {}
                    AddResult::Added(item)
                        if self.rendering != RenderRecovery::Disabled
                            && self.display
                                == (RuntimeDisplayState::Shown {
                                    workspace: placement.workspace,
                                    phase: ShownPhase::Ready,
                                }) =>
                    {
                        effects.push(Effect::CreateItemWindow {
                            workspace: placement.workspace,
                            item: item.id,
                            mode: self.mode,
                            topmost: self.is_topmost(placement.workspace),
                            flash: match placement.request.source {
                                PlaceSource::Capture
                                | PlaceSource::Paste
                                | PlaceSource::Drop
                                | PlaceSource::Main => true,
                            },
                        });
                        if let Some(shown) = ShownItem::from_row(&item) {
                            self.shown.push(shown);
                        }
                    }
                    AddResult::WorkspaceMissing => {
                        effects.push(Effect::Notify(Notification::WorkspaceMissing))
                    }
                    AddResult::OverBudget => effects.push(Effect::Notify(Notification::OverBudget)),
                    AddResult::Added(_) => {}
                }
            }
            Event::WorkspaceCreated { reason, workspace } => {
                self.created(reason, workspace, effects)
            }
            Event::WorkspaceCreationFailed(reason) => {
                if matches!((&self.creation, reason), (CreationState::Placing { ticket, .. }, CreationReason::Placement(reply)) if *ticket == reply)
                {
                    self.creation = CreationState::Idle;
                }
                effects.push(Effect::Notify(Notification::CreationFailed));
            }
            // Deletion already changed the runtime state at request acceptance.
            // Never reapply an older store snapshot over later commands.
            Event::WorkspaceDeleted { .. } => {}
            Event::Duplicated { origin, row } => {
                if self.rendering != RenderRecovery::Disabled
                    && self.origin() == Some(origin)
                    && let Some(row) = row
                    && let Some(item) = ShownItem::from_row(&row)
                {
                    effects.push(Effect::CreateItemWindow {
                        workspace: origin.workspace,
                        item: item.id,
                        mode: self.mode,
                        topmost: self.is_topmost(origin.workspace),
                        flash: false,
                    });
                    self.shown.push(item);
                }
            }
            Event::Raised { origin, item, z } => {
                if self.origin() == Some(origin)
                    && let Some(z) = z
                    && let Some(shown) = self.item_mut(item)
                {
                    shown.z = z;
                    effects.push(Effect::ApplyZOrder(item));
                }
            }
            Event::CaptureLost { token } => {
                if self.capture_token() == Some(token) {
                    self.capture_lost(effects);
                }
            }
            Event::DpiChanged {
                item,
                suggested,
                monitor,
            } => {
                if matches!(self.gesture, Gesture::Marking { item: owner, .. } if owner == item) {
                    self.cancel_gesture(effects);
                }
                let Some(shown) = self.item(item) else { return };
                let size = shown.image_size;
                let view = shown.view.clone();
                let window = match &self.gesture {
                    Gesture::Cropping { edit, .. } if edit.item == item => {
                        // The suggestion describes the full preview, not the
                        // normal cropped window that cancellation restores.
                        let window = geometry::cancel_crop_for_dpi(
                            &edit.session,
                            suggested,
                            edit.monitor.dpi,
                            monitor.dpi,
                        );
                        let view = edit.session.original_view.clone();
                        // The native window has already entered the new DPI.
                        // Restoring its old position would cross monitors again
                        // and rescale the final rectangle via another DPI event.
                        self.gesture = Gesture::Idle;
                        effects.push(Effect::EndCropPreview { item, view });
                        effects.push(Effect::ReleaseCapture);
                        window
                    }
                    _ => geometry::dpi_changed(size, &view, suggested),
                };
                if let Some(window) = window {
                    self.set_window(item, window);
                    if let Some(shown) = self.item_mut(item) {
                        shown.monitor = monitor.clone();
                    }
                    effects.push(Effect::SetWindow { item, window });
                    let current_crop = self.item(item).map(|shown| shown.view.crop);
                    if let Gesture::Resizing(drag, ResizeKind::Crop { baseline, .. }) =
                        &mut self.gesture
                    {
                        if drag.item == item {
                            if let Some(crop) = current_crop {
                                *baseline = crop;
                            }
                        }
                    }
                    match &mut self.gesture {
                        Gesture::Moving(drag) | Gesture::Resizing(drag, _) if drag.item == item => {
                            drag.current = window;
                            drag.baseline = window;
                            drag.anchor = self.pointer.point;
                            drag.monitor = monitor;
                        }
                        _ => {}
                    }
                }
            }
            Event::MenuClosed(_) => unreachable!(),
        }
    }

    fn command(&mut self, command: Command, effects: &mut Vec<Effect>) {
        match command {
            Command::SetMarkStyle(choice) => {
                if self.can_edit() && self.modal == ModalState::None {
                    self.apply_mark_style(choice);
                }
            }
            Command::MarkTool { item, tool } => self.select_mark_tool(item, tool, effects),
            Command::RemoveLastMark(item) => {
                if self.can_edit()
                    && let Some(shown) = self.item_mut(item)
                {
                    if shown.marks.pop().is_some() {
                        self.publish_marks(item, effects);
                    }
                }
            }
            Command::ClearMarks(item) => {
                if self.can_edit()
                    && let Some(shown) = self.item_mut(item)
                {
                    if !shown.marks.is_empty() {
                        shown.marks.clear();
                        self.publish_marks(item, effects);
                    }
                }
            }
            Command::EditMemo(item) => {
                if let Some(text) = self.item(item).map(|shown| shown.memo.clone()) {
                    self.begin_memo_target(item, super::memo::Target::Memo, text, effects);
                }
            }
            Command::ClearMemo(item) => {
                if self.can_edit() {
                    if let Some(shown) = self.item_mut(item) {
                        shown.memo.clear();
                        effects.push(Effect::ApplyMemo {
                            item,
                            text: String::new(),
                        });
                        effects.push(Effect::SaveMemo {
                            item,
                            text: String::new(),
                        });
                    }
                }
            }
            Command::PointerReleased {
                item,
                point,
                button,
            } => match button {
                PointerButton::Left if matches!(self.gesture, Gesture::Marking { .. }) => {
                    self.release_mark(item, point, effects)
                }
                PointerButton::Left => self.command(Command::PointerUp, effects),
                PointerButton::Right => {
                    unreachable!("right release must be adopted before command gates")
                }
                _ => {}
            },
            Command::Show => {
                if let CreationState::Placing { intent, .. } = &mut self.creation {
                    *intent = DisplayIntent::Show;
                }
                if let Some(ws) = self.display.selected() {
                    if !matches!(self.display, RuntimeDisplayState::Shown { .. }) {
                        self.show(ws, effects);
                    }
                }
            }
            Command::Hide => self.hide(effects),
            Command::ToggleDisplay => {
                if matches!(self.display, RuntimeDisplayState::Shown { .. })
                    || (self.display == RuntimeDisplayState::Empty
                        && matches!(
                            self.creation,
                            CreationState::Placing {
                                intent: DisplayIntent::Show,
                                ..
                            }
                        ))
                {
                    self.hide(effects);
                } else if let Some(ws) = self.display.selected() {
                    self.show(ws, effects);
                } else if let CreationState::Placing { intent, .. } = &mut self.creation {
                    *intent = DisplayIntent::Show;
                }
            }
            Command::Switch(ws) => self.show(ws, effects),
            Command::NextBoard | Command::PreviousBoard => {
                if !self.workspaces.is_empty() {
                    let index = self
                        .workspaces
                        .iter()
                        .position(|ws| Some(*ws) == self.display.selected())
                        .unwrap_or(0);
                    let offset = if matches!(command, Command::NextBoard) {
                        1
                    } else {
                        self.workspaces.len() - 1
                    };
                    self.show(
                        self.workspaces[(index + offset) % self.workspaces.len()],
                        effects,
                    );
                }
            }
            Command::SetMode(mode) => {
                if mode != self.mode {
                    self.right_menu_press = RightMenuPress::Idle;
                    if mode == OperationMode::ViewOnly {
                        self.cancel_gesture(effects);
                    }
                    self.mode = mode;
                    effects.push(Effect::ApplyMode(mode));
                    if self.changes == ChangeState::Writable {
                        effects.push(Effect::SaveMode(mode));
                    }
                }
            }
            Command::ToggleMode => self.command(
                Command::SetMode(if self.mode == OperationMode::Movable {
                    OperationMode::ViewOnly
                } else {
                    OperationMode::Movable
                }),
                effects,
            ),
            Command::BringToFront => {
                if !self.can_bring_to_front() {
                    return;
                }
                // Like GatherAll: restore any temporary gesture geometry first.
                // Reapplying presentation order is a non-saving display action.
                self.cancel_gesture(effects);
                effects.push(Effect::BringToFront);
            }
            Command::RecallOffscreen | Command::GatherAll => {
                if !self.ready() {
                    return;
                }
                self.cancel_gesture(effects);
                effects.push(Effect::CollectArrangement(ArrangementContext {
                    workspace: self.display.selected().unwrap(),
                    ticket: self.ticket,
                    scope: if matches!(command, Command::RecallOffscreen) {
                        ArrangementScope::Offscreen
                    } else {
                        ArrangementScope::All
                    },
                }));
            }
            Command::ArrangeItems {
                context,
                windows,
                monitors,
                target,
            } => {
                if self.display
                    != (RuntimeDisplayState::Shown {
                        workspace: context.workspace,
                        phase: ShownPhase::Ready,
                    })
                    || self.ticket != context.ticket
                    || self.gesture != Gesture::Idle
                {
                    return;
                }
                let areas: Vec<_> = monitors
                    .iter()
                    .map(|monitor| (monitor.work_area(), monitor.dpi))
                    .collect();
                let windows: Vec<_> = windows
                    .into_iter()
                    .filter(|entry| {
                        self.item(entry.item).is_some()
                            && (context.scope == ArrangementScope::All
                                || geometry::is_offscreen(entry.window.rect, &areas))
                    })
                    .collect();
                let Some(arranged) =
                    geometry::arrange_windows(&windows, target.work_area(), target.dpi)
                else {
                    effects.push(Effect::Notify(Notification::InputRejected));
                    return;
                };
                let moved = !arranged.is_empty();
                for entry in arranged {
                    effects.push(Effect::SetWindow {
                        item: entry.item,
                        window: entry.window,
                    });
                    self.set_window(entry.item, entry.window);
                    effects.push(Effect::CollectPlacement {
                        item: entry.item,
                        kind: PlacementSave::Placement,
                    });
                }
                if moved && self.is_topmost(context.workspace) {
                    effects.push(Effect::ReapplyTopmost);
                }
            }
            Command::PointerDown {
                item,
                point,
                button,
                modifiers,
                double_click,
            } => self.pointer_down(item, point, button, modifiers, double_click, effects),
            Command::PointerMove { item, point } => self.pointer_move(item, point, effects),
            Command::PointerLeave(item) => {
                if self.pointer.item == Some(item) {
                    self.pointer.item = None;
                }
            }
            Command::PointerUp => self.release_pointer(effects),
            Command::Wheel {
                item,
                notches,
                point,
                ctrl,
            } => self.wheel(item, notches, point, ctrl, effects),
            Command::Key {
                item,
                key,
                modifiers,
            } => self.key(item, key, modifiers, effects),
            Command::Raise(item) => {
                if let Some(origin) = self.raise_origin(item) {
                    effects.push(Effect::RaiseItem { origin, item });
                }
            }
            Command::Duplicate(item) => {
                if self.can_edit()
                    && self.item(item).is_some()
                    && let Some(origin) = self.origin()
                {
                    effects.push(Effect::DuplicateItem { origin, item });
                }
            }
            Command::CopyItem(item) => {
                if self.ready()
                    && self.mode == OperationMode::Movable
                    && !matches!(self.gesture, Gesture::Cropping { .. })
                    && let Some(shown) = self.item(item)
                {
                    effects.push(Effect::CopyImage {
                        image_hash: shown.image_hash,
                        view: shown.view.clone(),
                    });
                }
            }
            Command::StartCrop(item) => self.start_crop(item, effects),
            Command::ResetCrop(item) => {
                if self.can_edit()
                    && let Some(shown) = self.item(item)
                    && shown.view.crop != NormRect::default()
                    && let Some(window) =
                        geometry::reset_crop(shown.image_size, &shown.view, shown.window)
                {
                    let view = ItemView {
                        crop: NormRect::default(),
                        ..shown.view.clone()
                    };
                    self.set_window(item, window);
                    self.item_mut(item).unwrap().view = view.clone();
                    effects.extend([
                        Effect::SetWindow { item, window },
                        Effect::ApplyView { item, view },
                        Effect::CollectPlacement {
                            item,
                            kind: PlacementSave::Crop,
                        },
                    ]);
                }
            }
            Command::SetOpacity { item, opacity } => {
                if self.can_edit()
                    && let Some(shown) = self.item(item)
                {
                    let view = ItemView {
                        opacity,
                        ..shown.view.clone()
                    };
                    self.command(Command::SetView { item, view }, effects);
                }
            }
            Command::ToggleItemTopmost(item) => {
                if self.can_edit()
                    && self.item(item).is_some()
                    && let Some(workspace) = self.display.selected()
                {
                    self.command(
                        Command::SetTopmost {
                            workspace,
                            topmost: !self.is_topmost(workspace),
                        },
                        effects,
                    );
                }
            }
            Command::ReadClipboard {
                request,
                origin,
                position,
            } => {
                if self.accepts_external_input(ExternalInputKind::Paste) == Some(origin) {
                    self.paste = PasteState::InFlight(request);
                    effects.push(Effect::ReadClipboard {
                        request,
                        origin,
                        position,
                    });
                } else {
                    effects.push(Effect::Notify(Notification::InputRejected));
                }
            }
            Command::SaveCurrentPlacement {
                item,
                monitor,
                kind,
            } => {
                if let Some(shown) = self.item_mut(item) {
                    shown.placement = monitor.placement(shown.window);
                    shown.monitor = monitor;
                    effects.push(match kind {
                        PlacementSave::Placement => Effect::SavePlacement {
                            item,
                            placement: shown.placement.clone(),
                        },
                        PlacementSave::Crop => Effect::SaveCrop {
                            item,
                            view: shown.view.clone(),
                            placement: shown.placement.clone(),
                        },
                    });
                }
            }
            Command::CaptureRegion => {
                if self.capture_available() {
                    effects.push(Effect::ReserveCapture);
                } else {
                    effects.push(Effect::Notify(Notification::InputRejected));
                }
            }
            Command::BeginCapture { request, preloaded } => {
                self.begin_region_capture(request, preloaded, effects)
            }
            Command::Place(request) => self.place(request, effects),
            Command::CompletePreparation(placement) => {
                effects.push(Effect::StorePreparedPlacement(placement.request.id))
            }
            Command::RejectInput => effects.push(Effect::Notify(Notification::InputRejected)),
            Command::CreateWorkspace(name) => effects.push(Effect::CreateWorkspace {
                name,
                reason: CreationReason::Management,
            }),
            Command::RenameWorkspace { workspace, name } => {
                effects.push(Effect::RenameWorkspace { workspace, name })
            }
            Command::SetTopmost { workspace, topmost } => {
                self.topmost.insert(workspace, topmost);
                effects.push(Effect::SaveTopmost { workspace, topmost });
                if self.ready() && self.display.selected() == Some(workspace) {
                    effects.push(Effect::ApplyTopmost(topmost));
                }
            }
            Command::DeleteWorkspace(ws) => {
                if !self.workspaces.contains(&ws) {
                    return;
                }
                self.cancel_gesture(effects);
                // Keep the snapshot's (sort_order, id) order, matching the store.
                // A retired ID must stop being a display/placement destination
                // immediately, before the store confirmation reaches us.
                self.workspaces.retain(|workspace| *workspace != ws);
                if self.display.selected() == Some(ws) {
                    self.next_ticket(effects);
                    self.display = self
                        .workspaces
                        .first()
                        .copied()
                        .map_or(RuntimeDisplayState::Empty, RuntimeDisplayState::Hidden);
                    self.shown.clear();
                    effects.push(Effect::CloseAllItems);
                }
                effects.push(Effect::DeleteWorkspace(ws));
            }
            Command::MenuKey => self.open_menu(MenuOwner::Hotkey, effects),
            Command::ItemMenu { item, point } => {
                // Reject the same other-item crop interaction as activation,
                // before open_menu can cancel the editor. Do not reuse full
                // press admission: read-only Copy must survive ChangesStopped.
                if self.item_menu_available(item) && point.x.is_finite() && point.y.is_finite() {
                    self.open_menu(MenuOwner::Item { item, point }, effects);
                }
            }
            Command::Direct(action) => self.command(
                match action {
                    DirectHotkey::ToggleDisplay => Command::ToggleDisplay,
                    DirectHotkey::ToggleMode => Command::ToggleMode,
                    DirectHotkey::NextBoard => Command::NextBoard,
                    DirectHotkey::PreviousBoard => Command::PreviousBoard,
                },
                effects,
            ),
            Command::BeginMove(drag) => self.begin_drag(drag, Gesture::Moving, effects),
            Command::BeginResize(drag) => self.begin_drag(
                drag,
                |drag| Gesture::Resizing(drag, ResizeKind::Normal),
                effects,
            ),
            Command::DragTo(window) => {
                if window.is_valid() {
                    if let Gesture::Moving(drag) | Gesture::Resizing(drag, _) = &mut self.gesture {
                        drag.current = window;
                        let item = drag.item;
                        effects.push(Effect::SetWindow { item, window });
                        self.set_window(item, window);
                    }
                }
            }
            Command::BeginCrop(edit) => {
                if self.can_edit()
                    && self.item(edit.item).is_some()
                    && edit.crop.is_valid()
                    && edit.session.editor.is_valid()
                    && edit.session.original.is_valid()
                {
                    // Install preview before resizing: a synchronous DPI result
                    // may cancel it and must leave no later preview-start effect.
                    effects.push(Effect::BeginCropPreview {
                        item: edit.item,
                        crop: edit.crop,
                    });
                    effects.push(Effect::SetWindow {
                        item: edit.item,
                        window: edit.session.editor,
                    });
                    self.set_window(edit.item, edit.session.editor);
                    self.gesture = Gesture::Cropping { edit, drag: None };
                }
            }
            Command::BeginCropDrag => {
                let token = self.next_capture();
                if let Gesture::Cropping { edit, drag } = &mut self.gesture {
                    if drag.is_none() {
                        *drag = Some(CropDrag {
                            before: edit.crop,
                            token,
                            anchor: self.pointer.point,
                            hit: geometry::Hit::Inside,
                        });
                        effects.push(Effect::AcquireCapture {
                            item: edit.item,
                            token,
                        });
                    }
                }
            }
            Command::CropTo(crop) => {
                if crop.is_valid() {
                    if let Gesture::Cropping {
                        edit,
                        drag: Some(_),
                    } = &mut self.gesture
                    {
                        edit.crop = crop;
                        effects.push(Effect::PreviewCrop {
                            item: edit.item,
                            crop,
                        });
                    }
                }
            }
            Command::ReleasePointer => self.release_pointer(effects),
            Command::ConfirmCrop => {
                if let Gesture::Cropping { edit, drag } = &self.gesture {
                    if let Some(window) = geometry::commit_crop(&edit.session, edit.crop) {
                        let item = edit.item;
                        let view = ItemView {
                            crop: edit.crop,
                            ..edit.session.original_view.clone()
                        };
                        let captured = drag.is_some();
                        self.gesture = Gesture::Idle;
                        if captured {
                            effects.push(Effect::ReleaseCapture);
                        }
                        effects.push(Effect::SetWindow { item, window });
                        self.set_window(item, window);
                        if let Some(shown) = self.item_mut(item) {
                            shown.view = view.clone();
                        }
                        effects.push(Effect::EndCropPreview { item, view });
                        effects.push(Effect::CollectPlacement {
                            item,
                            kind: PlacementSave::Crop,
                        });
                    }
                }
            }
            Command::CancelGesture => self.cancel_gesture(effects),
            Command::SetView { item, view } => {
                if self.can_edit() && view.is_valid() {
                    if let Some(shown) = self.item_mut(item) {
                        shown.view = view.clone();
                        if let Some(window) = geometry::window_geometry(
                            shown.image_size,
                            &view,
                            Point {
                                x: shown.window.rect.x,
                                y: shown.window.rect.y,
                            },
                            shown.window.scale,
                        ) {
                            if shown.window != window {
                                shown.window = window;
                                effects.push(Effect::SetWindow { item, window });
                            }
                        }
                        effects.push(Effect::ApplyView {
                            item,
                            view: view.clone(),
                        });
                        effects.push(Effect::SaveView { item, view });
                    }
                }
            }
            Command::RemoveItem(item) => {
                if self.can_edit() && self.item(item).is_some() {
                    // SQLite may reuse this ID before the held button is released.
                    // Retire the accepted press with the item, before any effects.
                    if matches!(self.right_menu_press, RightMenuPress::Accepted { item: down, .. } if down == item)
                    {
                        self.right_menu_press = RightMenuPress::Idle;
                    }
                    self.shown.retain(|shown| shown.id != item);
                    effects.push(Effect::RemoveItem(item));
                    effects.push(Effect::CloseItem(item));
                }
            }
            Command::CommitPlacement {
                item,
                window,
                monitor: _,
            } => {
                if self.can_edit() && self.item(item).is_some() && window.is_valid() {
                    effects.push(Effect::SetWindow { item, window });
                    self.set_window(item, window);
                    // The intent's monitor can become stale during SetWindow.
                    // CollectPlacement queries it after synchronous DPI results.
                    effects.push(Effect::CollectPlacement {
                        item,
                        kind: PlacementSave::Placement,
                    });
                }
            }
            Command::ResetActualSize {
                item,
                window,
                cursor,
                monitor,
                mut view,
            } => {
                if self.can_edit() && view.is_valid() {
                    if let Some((window, opacity)) = geometry::actual_size(window, cursor) {
                        view.opacity = opacity;
                        self.command(
                            Command::CommitPlacement {
                                item,
                                window,
                                monitor,
                            },
                            effects,
                        );
                        self.command(Command::SetView { item, view }, effects);
                    }
                }
            }
            Command::Shutdown => {
                self.cancel_gesture(effects);
                self.next_ticket(effects);
                self.creation = CreationState::Idle;
                self.run = RunState::Stopped;
                self.shown.clear();
                effects.extend([
                    Effect::CloseAllItems,
                    Effect::CancelPreparation,
                    Effect::DrainStoreAndStop,
                ]);
            }
        }
    }

    fn begin_drag(
        &mut self,
        drag: Drag,
        kind: impl FnOnce(Drag) -> Gesture,
        effects: &mut Vec<Effect>,
    ) {
        if self.can_edit()
            && self.item(drag.item).is_some()
            && drag.original.is_valid()
            && drag.current.is_valid()
        {
            let mut drag = drag;
            drag.token = self.next_capture();
            effects.push(Effect::AcquireCapture {
                item: drag.item,
                token: drag.token,
            });
            self.gesture = kind(drag);
        }
    }

    fn place(&mut self, mut request: PlaceRequest, effects: &mut Vec<Effect>) {
        if request.source == PlaceSource::Paste && self.paste_request() != Some(request.id) {
            return;
        }
        if request.source == PlaceSource::Capture {
            if self.capture_request() == Some(request.id) && request.origin == self.origin() {
                if let Some(workspace) = self.display.selected() {
                    effects.push(Effect::PreparePlacement(AcceptedPlacement {
                        request,
                        workspace,
                    }));
                }
            } else {
                self.finish_paste(request.id, effects);
            }
            return;
        }
        if request.source != PlaceSource::Main
            && (request.origin != self.origin() || request.origin.is_none() || !self.can_edit())
        {
            if request.source == PlaceSource::Paste {
                self.finish_paste(request.id, effects);
            }
            effects.push(Effect::Notify(Notification::InputRejected));
            return;
        }
        if let Some(workspace) = self.display.selected() {
            if matches!(self.display, RuntimeDisplayState::Hidden(_)) {
                self.show(workspace, effects);
            }
            if request.source == PlaceSource::Main {
                request.origin = Some(Origin {
                    workspace,
                    ticket: self.ticket,
                });
            }
            effects.push(Effect::PreparePlacement(AcceptedPlacement {
                request,
                workspace,
            }));
        } else {
            match &mut self.creation {
                CreationState::Placing {
                    intent, requests, ..
                } => {
                    *intent = DisplayIntent::Show;
                    requests.push(request);
                }
                CreationState::Idle => {
                    let ticket = self.next_ticket(effects);
                    self.creation = CreationState::Placing {
                        ticket,
                        intent: DisplayIntent::Show,
                        requests: vec![request],
                    };
                    effects.push(Effect::CreateWorkspace {
                        name: "ボード 1".into(),
                        reason: CreationReason::Placement(ticket),
                    });
                }
            }
        }
    }

    fn created(
        &mut self,
        reason: CreationReason,
        workspace: WorkspaceId,
        effects: &mut Vec<Effect>,
    ) {
        if !self.workspaces.contains(&workspace) {
            self.workspaces.push(workspace);
        }
        match reason {
            CreationReason::Capture(request) => {
                self.capture_workspace_created(request, workspace, effects);
            }
            CreationReason::Management => {
                if self.display == RuntimeDisplayState::Empty {
                    self.display = RuntimeDisplayState::Hidden(workspace);
                }
            }
            CreationReason::Placement(reply) => {
                if !matches!(&self.creation, CreationState::Placing { ticket, .. } if *ticket == reply)
                {
                    return;
                }
                let CreationState::Placing {
                    intent, requests, ..
                } = std::mem::take(&mut self.creation)
                else {
                    unreachable!()
                };
                if self.display == RuntimeDisplayState::Empty {
                    if intent == DisplayIntent::Show {
                        self.show(workspace, effects);
                    } else {
                        self.display = RuntimeDisplayState::Hidden(workspace);
                    }
                }
                for mut request in requests {
                    request.origin = Some(Origin {
                        workspace,
                        ticket: self.ticket,
                    });
                    effects.push(Effect::PreparePlacement(AcceptedPlacement {
                        request,
                        workspace,
                    }));
                }
            }
        }
    }

    fn release_pointer(&mut self, effects: &mut Vec<Effect>) {
        match std::mem::take(&mut self.gesture) {
            Gesture::Idle => {}
            Gesture::Marking {
                item,
                tool,
                drag,
                style_open,
            } => {
                self.gesture = Gesture::Marking {
                    item,
                    tool,
                    style_open,
                    drag: None,
                };
                effects.push(Effect::PreviewMark { item, mark: None });
                if drag.is_some() {
                    effects.push(Effect::ReleaseCapture);
                }
            }
            Gesture::Resizing(drag, ResizeKind::Crop { .. }) => {
                self.set_window(drag.item, drag.current);
                effects.push(Effect::ReleaseCapture);
                effects.push(Effect::CollectPlacement {
                    item: drag.item,
                    kind: PlacementSave::Crop,
                });
            }
            Gesture::Moving(drag) | Gesture::Resizing(drag, _) => {
                // Idle is installed before ReleaseCapture and the save effect.
                effects.push(Effect::ReleaseCapture);
                self.set_window(drag.item, drag.current);
                effects.push(Effect::CollectPlacement {
                    item: drag.item,
                    kind: PlacementSave::Placement,
                });
            }
            Gesture::Cropping { edit, drag } => {
                self.gesture = Gesture::Cropping { edit, drag: None };
                if drag.is_some() {
                    effects.push(Effect::ReleaseCapture);
                }
            }
        }
    }

    fn capture_lost(&mut self, effects: &mut Vec<Effect>) {
        match std::mem::take(&mut self.gesture) {
            Gesture::Marking {
                item,
                tool,
                style_open,
                ..
            } => {
                self.gesture = Gesture::Marking {
                    item,
                    tool,
                    style_open,
                    drag: None,
                };
                effects.push(Effect::PreviewMark { item, mark: None });
            }
            Gesture::Resizing(drag, ResizeKind::Crop { original, .. }) => {
                self.restore_drag(drag, Some(original), false, effects)
            }
            Gesture::Moving(drag) | Gesture::Resizing(drag, _) => {
                self.restore_drag(drag, None, false, effects);
            }
            Gesture::Cropping { mut edit, drag } => {
                if let Some(drag) = drag {
                    edit.crop = drag.before;
                    effects.push(Effect::PreviewCrop {
                        item: edit.item,
                        crop: edit.crop,
                    });
                }
                self.gesture = Gesture::Cropping { edit, drag: None };
            }
            Gesture::Idle => {}
        }
    }
}

#[path = "board_capture.rs"]
mod region_capture;
