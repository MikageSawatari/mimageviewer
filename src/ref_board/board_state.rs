//! Pure board-thread decisions (§5.2). Apply the returned state before executing
//! effects, in order: ReleaseCapture/EndMenu can synchronously reenter the owner.
//! No HWND, worker, App, Settings or persistence implementation belongs here.
use std::collections::VecDeque;

#[cfg(test)]
#[path = "board_state_tests.rs"]
mod tests;

use super::{
    geometry::{self, CropSession, ImageSize, ItemWindowGeometry, Point, Rect, WindowGeometry},
    model::{
        DisplayRestore, DisplayState as SavedDisplayState, ItemId, ItemView, NormRect,
        OperationMode, Placement, WorkspaceId,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ticket(pub u64);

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

    fn placement(&self, window: WindowGeometry) -> Placement {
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
    pub current: WindowGeometry,
    pub monitor: Monitor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CropDrag {
    pub before: NormRect,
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
    Moving(Drag),
    Resizing(Drag),
    Cropping {
        edit: CropEdit,
        drag: Option<CropDrag>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuOwner {
    Hotkey,
    Item(ItemId),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ModalState {
    #[default]
    None,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaceSource {
    Main,
    Paste,
    Drop,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PlacePosition {
    CursorMonitor(Monitor),
    Drop { point: Point, monitor: Monitor },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlaceRequest {
    /// Unique within the service session; the payload stays with the adapter.
    pub id: RequestId,
    pub source: PlaceSource,
    pub position: PlacePosition,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddResult {
    Added(ItemId),
    WorkspaceMissing,
    OverBudget,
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
    ItemMenu(ItemId),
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
    Command(Command),
    /// Applied immediately, including inside a native menu's modal loop.
    ChangesStopped,
    Loaded {
        workspace: WorkspaceId,
        ticket: Ticket,
        items: Vec<ItemId>,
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
    CaptureLost,
    DpiChanged {
        item: ItemId,
        size: ImageSize,
        view: ItemView,
        suggested: Rect,
        monitor: Monitor,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notification {
    WorkspaceMissing,
    OverBudget,
    InputRejected,
    CreationFailed,
    ChangesStopped,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    CloseAllItems,
    LoadBoard {
        workspace: WorkspaceId,
        ticket: Ticket,
    },
    CreateWindows {
        workspace: WorkspaceId,
        items: Vec<ItemId>,
    },
    CreateItemWindow {
        workspace: WorkspaceId,
        item: ItemId,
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
    SetTopmost {
        workspace: WorkspaceId,
        topmost: bool,
    },
    DeleteWorkspace(WorkspaceId),
    PreparePlacement(AcceptedPlacement),
    StorePreparedPlacement(RequestId),
    CollectArrangement(ArrangementContext),
    Notify(Notification),
    SetWindow {
        item: ItemId,
        window: WindowGeometry,
    },
    PreviewCrop {
        item: ItemId,
        crop: NormRect,
    },
    RebaseDrag {
        item: ItemId,
        window: WindowGeometry,
    },
    AcquireCapture(ItemId),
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
            ids.extend(deferred.iter().filter_map(|event| match event {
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
                .filter_map(|event| match event {
                    Event::Loaded {
                        workspace, ticket, ..
                    } => Some((*workspace, *ticket)),
                    _ => None,
                })
                .collect(),
            ModalState::None => Vec::new(),
        }
    }

    pub fn reduce(mut self, event: Event) -> Transition {
        let before = self.display.saved();
        let mut effects = Vec::new();
        self.handle(event, &mut effects);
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

    fn next_ticket(&mut self) -> Ticket {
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

    fn can_edit(&self) -> bool {
        self.ready() && self.mode == OperationMode::Movable && self.gesture == Gesture::Idle
    }

    fn cancel_gesture(&mut self, effects: &mut Vec<Effect>) {
        match std::mem::take(&mut self.gesture) {
            Gesture::Idle => {}
            Gesture::Moving(drag) | Gesture::Resizing(drag) => {
                effects.push(Effect::SetWindow {
                    item: drag.item,
                    window: drag.original,
                });
                effects.push(Effect::ReleaseCapture);
            }
            Gesture::Cropping { edit, .. } => {
                effects.push(Effect::SetWindow {
                    item: edit.item,
                    window: geometry::cancel_crop(&edit.session),
                });
                effects.push(Effect::ReleaseCapture);
            }
        }
    }

    fn show(&mut self, workspace: WorkspaceId, effects: &mut Vec<Effect>) {
        if !self.workspaces.contains(&workspace) {
            return;
        }
        self.cancel_gesture(effects);
        let ticket = self.next_ticket();
        self.display = RuntimeDisplayState::Shown {
            workspace,
            phase: ShownPhase::Loading(ticket),
        };
        effects.push(Effect::CloseAllItems);
        effects.push(Effect::LoadBoard { workspace, ticket });
    }

    fn hide(&mut self, effects: &mut Vec<Effect>) {
        self.cancel_gesture(effects);
        self.next_ticket();
        if let CreationState::Placing { intent, .. } = &mut self.creation {
            *intent = DisplayIntent::Hide;
        }
        self.display = self
            .display
            .selected()
            .map_or(RuntimeDisplayState::Empty, RuntimeDisplayState::Hidden);
        effects.push(Effect::CloseAllItems);
    }

    fn open_menu(&mut self, owner: MenuOwner, effects: &mut Vec<Effect>) {
        self.cancel_gesture(effects);
        self.modal = ModalState::Open {
            owner,
            deferred: VecDeque::new(),
        };
        effects.push(Effect::OpenMenu(owner));
    }

    fn handle(&mut self, event: Event, effects: &mut Vec<Effect>) {
        if self.run == RunState::Stopped {
            return;
        }
        if matches!(event, Event::ChangesStopped) {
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
        // One admission rule for App/tray, native keys/menus, gesture handlers
        // and async preparation continuations. Deferred commands pass it again
        // when replayed, so a modal loop cannot preserve obsolete admission.
        if self.changes == ChangeState::Stopped
            && let Event::Command(command) = &event
            && !matches!(
                command,
                Command::Show
                    | Command::Hide
                    | Command::ToggleDisplay
                    | Command::Switch(_)
                    | Command::NextBoard
                    | Command::PreviousBoard
                    | Command::SetMode(_)
                    | Command::ToggleMode
                    | Command::MenuKey
                    | Command::ItemMenu(_)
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
                ModalState::None => return,
                ModalState::Open { owner, .. } | ModalState::Closing { owner, .. } => *owner,
            };
            if owner != closed {
                return;
            }
            let old = std::mem::take(&mut self.modal);
            let deferred = match old {
                ModalState::Open { deferred, .. } | ModalState::Closing { deferred, .. } => {
                    deferred
                }
                ModalState::None => unreachable!(),
            };
            if !deferred.is_empty() {
                effects.push(Effect::DispatchDeferred(deferred));
            }
            return;
        }
        if !matches!(self.modal, ModalState::None) {
            let interrupt = matches!(
                event,
                Event::Command(Command::MenuKey | Command::Direct(_) | Command::Shutdown)
            );
            let menu_key = matches!(event, Event::Command(Command::MenuKey));
            let old = std::mem::take(&mut self.modal);
            let (owner, mut deferred, closing) = match old {
                ModalState::Open { owner, deferred } => (owner, deferred, false),
                ModalState::Closing { owner, deferred } => (owner, deferred, true),
                ModalState::None => unreachable!(),
            };
            // MenuKey is a dismissal, never a request to reopen the same menu.
            if !menu_key {
                deferred.push_back(event);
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
                    effects.push(Effect::CreateWindows { workspace, items });
                }
            }
            Event::Added { placement, result } => match result {
                _ if !self.workspaces.contains(&placement.workspace) => {}
                AddResult::Added(item)
                    if self.display
                        == (RuntimeDisplayState::Shown {
                            workspace: placement.workspace,
                            phase: ShownPhase::Ready,
                        }) =>
                {
                    effects.push(Effect::CreateItemWindow {
                        workspace: placement.workspace,
                        item,
                    })
                }
                AddResult::WorkspaceMissing => {
                    effects.push(Effect::Notify(Notification::WorkspaceMissing))
                }
                AddResult::OverBudget => effects.push(Effect::Notify(Notification::OverBudget)),
                AddResult::Added(_) => {}
            },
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
            Event::CaptureLost => self.capture_lost(effects),
            Event::DpiChanged {
                item,
                size,
                view,
                suggested,
                monitor,
            } => {
                let normal_view = match &self.gesture {
                    Gesture::Cropping { edit, .. } if edit.item == item => {
                        edit.session.original_view.clone()
                    }
                    _ => view,
                };
                if matches!(&self.gesture, Gesture::Cropping { edit, .. } if edit.item == item) {
                    self.cancel_gesture(effects);
                }
                if let Some(window) = geometry::dpi_changed(size, &normal_view, suggested) {
                    effects.push(Effect::SetWindow { item, window });
                    match &mut self.gesture {
                        Gesture::Moving(drag) | Gesture::Resizing(drag) if drag.item == item => {
                            drag.current = window;
                            drag.monitor = monitor;
                            effects.push(Effect::RebaseDrag { item, window });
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
                        context.scope == ArrangementScope::All
                            || geometry::is_offscreen(entry.window.rect, &areas)
                    })
                    .collect();
                let Some(arranged) =
                    geometry::arrange_windows(&windows, target.work_area(), target.dpi)
                else {
                    effects.push(Effect::Notify(Notification::InputRejected));
                    return;
                };
                for entry in arranged {
                    effects.push(Effect::SetWindow {
                        item: entry.item,
                        window: entry.window,
                    });
                    effects.push(Effect::SavePlacement {
                        item: entry.item,
                        placement: target.placement(entry.window),
                    });
                }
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
                effects.push(Effect::SetTopmost { workspace, topmost })
            }
            Command::DeleteWorkspace(ws) => {
                if !self.workspaces.contains(&ws) {
                    return;
                }
                self.cancel_gesture(effects);
                self.next_ticket();
                // Keep the snapshot's (sort_order, id) order, matching the store.
                // A retired ID must stop being a display/placement destination
                // immediately, before the store confirmation reaches us.
                self.workspaces.retain(|workspace| *workspace != ws);
                if self.display.selected() == Some(ws) {
                    self.display = self
                        .workspaces
                        .first()
                        .copied()
                        .map_or(RuntimeDisplayState::Empty, RuntimeDisplayState::Hidden);
                    effects.push(Effect::CloseAllItems);
                }
                effects.push(Effect::DeleteWorkspace(ws));
            }
            Command::MenuKey => self.open_menu(MenuOwner::Hotkey, effects),
            Command::ItemMenu(item) => {
                if self.ready() && self.mode == OperationMode::Movable {
                    self.open_menu(MenuOwner::Item(item), effects);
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
            Command::BeginResize(drag) => self.begin_drag(drag, Gesture::Resizing, effects),
            Command::DragTo(window) => {
                if window.is_valid() {
                    if let Gesture::Moving(drag) | Gesture::Resizing(drag) = &mut self.gesture {
                        drag.current = window;
                        effects.push(Effect::SetWindow {
                            item: drag.item,
                            window,
                        });
                    }
                }
            }
            Command::BeginCrop(edit) => {
                if self.can_edit()
                    && edit.crop.is_valid()
                    && edit.session.editor.is_valid()
                    && edit.session.original.is_valid()
                {
                    effects.push(Effect::SetWindow {
                        item: edit.item,
                        window: edit.session.editor,
                    });
                    effects.push(Effect::PreviewCrop {
                        item: edit.item,
                        crop: edit.crop,
                    });
                    self.gesture = Gesture::Cropping { edit, drag: None };
                }
            }
            Command::BeginCropDrag => {
                if let Gesture::Cropping { edit, drag } = &mut self.gesture {
                    if drag.is_none() {
                        *drag = Some(CropDrag { before: edit.crop });
                        effects.push(Effect::AcquireCapture(edit.item));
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
                        let placement = edit.monitor.placement(window);
                        let captured = drag.is_some();
                        self.gesture = Gesture::Idle;
                        if captured {
                            effects.push(Effect::ReleaseCapture);
                        }
                        effects.push(Effect::SetWindow { item, window });
                        effects.push(Effect::ApplyView {
                            item,
                            view: view.clone(),
                        });
                        effects.push(Effect::SaveCrop {
                            item,
                            view,
                            placement,
                        });
                    }
                }
            }
            Command::CancelGesture => self.cancel_gesture(effects),
            Command::SetView { item, view } => {
                if self.can_edit() && view.is_valid() {
                    effects.push(Effect::ApplyView {
                        item,
                        view: view.clone(),
                    });
                    effects.push(Effect::SaveView { item, view });
                }
            }
            Command::RemoveItem(item) => {
                if self.can_edit() {
                    effects.push(Effect::RemoveItem(item));
                }
            }
            Command::CommitPlacement {
                item,
                window,
                monitor,
            } => {
                if self.can_edit() && window.is_valid() {
                    effects.push(Effect::SetWindow { item, window });
                    effects.push(Effect::SavePlacement {
                        item,
                        placement: monitor.placement(window),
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
                self.next_ticket();
                self.creation = CreationState::Idle;
                self.run = RunState::Stopped;
                effects.extend([
                    Effect::CloseAllItems,
                    Effect::CancelPreparation,
                    Effect::DrainStoreAndStop,
                ]);
            }
        }
    }

    fn begin_drag(&mut self, drag: Drag, kind: fn(Drag) -> Gesture, effects: &mut Vec<Effect>) {
        if self.can_edit() && drag.original.is_valid() && drag.current.is_valid() {
            effects.push(Effect::AcquireCapture(drag.item));
            self.gesture = kind(drag);
        }
    }

    fn place(&mut self, request: PlaceRequest, effects: &mut Vec<Effect>) {
        if request.source != PlaceSource::Main
            && (matches!(self.gesture, Gesture::Cropping { .. })
                || self.mode == OperationMode::ViewOnly
                || !self.ready())
        {
            effects.push(Effect::Notify(Notification::InputRejected));
            return;
        }
        if let Some(workspace) = self.display.selected() {
            if matches!(self.display, RuntimeDisplayState::Hidden(_)) {
                self.show(workspace, effects);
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
                    let ticket = self.next_ticket();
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
                for request in requests {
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
            Gesture::Moving(drag) | Gesture::Resizing(drag) => {
                // Idle is installed before ReleaseCapture and the save effect.
                effects.push(Effect::ReleaseCapture);
                effects.push(Effect::SavePlacement {
                    item: drag.item,
                    placement: drag.monitor.placement(drag.current),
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
            Gesture::Moving(drag) | Gesture::Resizing(drag) => effects.push(Effect::SetWindow {
                item: drag.item,
                window: drag.original,
            }),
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
