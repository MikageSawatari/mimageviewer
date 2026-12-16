//! Effect adapter. State is committed before effects; native calls run outside
//! the engine borrow so TrackPopupMenu/EndMenu may dispatch this owner again.
use super::geometry::ItemWindowGeometry;
use super::{
    board_state::*,
    hotkey::Hotkeys,
    model::*,
    notices::{NoticeSource, SourcedNotice},
    prepare_worker::{PlacementMaterial, PreparedPlacement},
    service::*,
    store::{AddItemResult, StoreError},
    store_worker::{Request, Response, WorkerError, WorkerResult},
};
use std::{
    collections::{HashMap, VecDeque},
    sync::mpsc,
};

#[derive(Clone, Debug)]
pub(super) enum StoreReply {
    Initial,
    Properties,
    Saved,
    Loaded {
        workspace: WorkspaceId,
        ticket: Ticket,
    },
    Created(CreationReason),
    Deleted(WorkspaceId),
    Added(AcceptedPlacement),
    Duplicated(Origin),
    Raised(Origin),
    Copied,
}

impl StoreReply {
    fn mutation(&self) -> bool {
        !matches!(self, Self::Initial | Self::Properties | Self::Loaded { .. })
    }
}

/// P2b-1 implements HWND/pixels here; P2b-0 retains the empty/recording hosts.
pub(super) trait ItemWindowHost {
    fn has_pending_draws(&self) -> bool {
        false
    }
    fn flush_draws(&mut self, _driver: &std::rc::Rc<driver::Driver>) {}
    fn discard_draws(&mut self) {}
    fn redraw_items(&mut self) {}
    fn effect(&mut self, effect: &Effect);
    fn take_failure(&mut self) -> Option<HostFailure> {
        None
    }
    fn loaded(&mut self, _workspace: WorkspaceId, _ticket: Ticket, _items: &[ItemRow]) {}
    /// Current physical rectangles in stable order, not saved DB placements.
    fn current_windows(&self) -> Vec<ItemWindowGeometry> {
        Vec::new()
    }
    fn item_for_window(&self, _hwnd: isize) -> Option<ItemId> {
        None
    }
    /// Native hosts may use the driver only to report callbacks, never borrow
    /// its engine. Synchronous window callbacks become this effect's results.
    fn execute(&mut self, effect: &Effect, _driver: &std::rc::Rc<driver::Driver>) {
        self.effect(effect);
    }
    /// Monitor facts are resolved by Driver from the applied image rectangle.
    fn begin_memo(
        &mut self,
        edit: super::memo::Edit,
        text: String,
        _monitor: Monitor,
        driver: &std::rc::Rc<driver::Driver>,
    ) {
        self.execute(&Effect::BeginMemoEdit { edit, text }, driver);
    }
    /// Synchronous terminal query, using only shapes from the last completed draw.
    fn hit_mark(
        &self,
        _item: ItemId,
        _point: super::geometry::Point,
        _revision: u64,
    ) -> Option<usize> {
        None
    }
    fn maximum_bitmap_size(&self) -> u32 {
        8192
    }
    /// Reducer-confirmed bottom-to-top order. This is an application snapshot,
    /// never a host estimate of whether a raise should be saved.
    fn order(&mut self, _items: &[ItemId]) {}
    fn material(
        &mut self,
        _hash: ImageHash,
        _status: super::display_materials::MaterialStatus,
        _image: Option<super::display_pixels::DisplayPixels>,
    ) {
    }
}

pub(crate) struct HostFailure {
    pub kind: RenderFailure,
    pub operation: &'static str,
    pub code: i32,
}

/// Stateless OS queries. Every survey obtains a fresh monitor list; fakes never
/// touch a desktop and can model a display disappearing between observations.
pub(crate) trait ScreenSource {
    fn grip_metrics(&mut self, dpi: u32) -> super::geometry::GripMetrics {
        super::geometry::GripMetrics::assumed(dpi)
    }
    fn monitors(&mut self) -> Result<Vec<Monitor>, String>;
    fn cursor_monitor(&mut self) -> Result<Monitor, String>;
    fn monitor_for(&mut self, window: super::geometry::WindowGeometry) -> Result<Monitor, String> {
        let monitors = self.monitors()?;
        // Greatest overlap is the MonitorFromRect contract used by the seam.
        monitors
            .into_iter()
            .max_by(|a, b| {
                let overlap = |monitor: &Monitor| {
                    let work = monitor.work_area();
                    ((window.rect.x + window.rect.width).min(work.x + work.width)
                        - window.rect.x.max(work.x))
                    .max(0.0)
                        * ((window.rect.y + window.rect.height).min(work.y + work.height)
                            - window.rect.y.max(work.y))
                        .max(0.0)
                };
                overlap(a).total_cmp(&overlap(b))
            })
            .ok_or_else(|| "no monitor for board item".into())
    }
    fn cursor_position(&mut self) -> Result<super::geometry::Point, String> {
        Err("cursor position is unavailable".into())
    }
}

#[cfg(any(test, not(windows)))]
struct EmptyScreenSource;
#[cfg(any(test, not(windows)))]
impl ScreenSource for EmptyScreenSource {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(Vec::new())
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Err("headless board has no cursor monitor".into())
    }
}

#[derive(Default)]
pub(super) struct OffscreenNotices {
    highest_notified: usize,
}
impl OffscreenNotices {
    pub fn reset(&mut self) {
        self.highest_notified = 0;
    }
    pub fn observe(&mut self, count: usize) -> Option<usize> {
        if count > self.highest_notified {
            self.highest_notified = count;
            Some(count)
        } else {
            None
        }
    }
}

pub(super) fn survey_windows(
    host: &dyn ItemWindowHost,
    screens: &mut dyn ScreenSource,
) -> Result<(Vec<ItemWindowGeometry>, Vec<Monitor>), String> {
    Ok((host.current_windows(), screens.monitors()?))
}

pub(super) fn collect_arrangement(
    context: ArrangementContext,
    host: &dyn ItemWindowHost,
    screens: &mut dyn ScreenSource,
) -> Result<Command, String> {
    let (windows, monitors) = survey_windows(host, screens)?;
    let target = screens.cursor_monitor()?;
    Ok(Command::ArrangeItems {
        context,
        windows,
        monitors,
        target,
    })
}
pub(super) struct NullItemWindowHost;
impl ItemWindowHost for NullItemWindowHost {
    fn effect(&mut self, _: &Effect) {}
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct RecordingItemWindowHost {
    pub pointer_feedback: Vec<Effect>,
    pub effects: Vec<Effect>,
    pub loads: Vec<(WorkspaceId, Ticket, Vec<ItemRow>)>,
    pub windows: Vec<ItemWindowGeometry>,
}
#[cfg(test)]
impl ItemWindowHost for RecordingItemWindowHost {
    fn effect(&mut self, effect: &Effect) {
        if matches!(
            effect,
            Effect::SetBorder { .. }
                | Effect::SetToolbar { .. }
                | Effect::SetEdgeHint(_)
                | Effect::CollectPointer
        ) {
            self.pointer_feedback.push(effect.clone());
            return;
        }
        self.effects.push(effect.clone());
        match effect {
            Effect::CloseAllItems => self.windows.clear(),
            Effect::SetWindow { item, window } => {
                if let Some(entry) = self.windows.iter_mut().find(|entry| entry.item == *item) {
                    entry.window = *window;
                }
            }
            _ => {}
        }
    }
    fn loaded(&mut self, workspace: WorkspaceId, ticket: Ticket, items: &[ItemRow]) {
        self.loads.push((workspace, ticket, items.to_vec()));
    }
    fn current_windows(&self) -> Vec<ItemWindowGeometry> {
        self.windows.clone()
    }
}

pub(super) enum Action {
    MenuReadClosed(RequestId),
    CaptureInputFinished(RequestId),
    CaptureRead {
        id: RequestId,
        menu: bool,
        started: Option<std::time::Instant>,
        result: Result<std::sync::Arc<super::capture_pixels::Desktop>, String>,
    },
    PrepareCapture {
        request: RequestId,
        origin: Origin,
        output: usize,
        rect: super::capture_pixels::CaptureRect,
        history: Option<super::image_history::Request>,
    },
    ReadClipboard {
        request: RequestId,
        origin: Origin,
        position: PlacePosition,
        history: Option<super::image_history::Request>,
    },
    FlushDrawing,
    ClipboardRead(super::clipboard_read::ClipboardRead),
    WithNoticeSource(NoticeSource, Box<Action>),
    Notice(SourcedNotice),
    Effect(Effect),
    Hotkeys(Hotkeys),
    RedrawItems,
    Store(Request, StoreReply),
    Loaded(WorkspaceId, Ticket, Vec<ItemRow>),
    Result(Event),
    Display(super::display_materials::DisplayKey, WorkerResult),
    DropPathsReady(DropPathsReady),
    CopyImage {
        image_hash: ImageHash,
        view: ItemView,
        seq: u64,
    },
    RefreshWindows {
        notify: bool,
    },
    /// Runs after creation's synchronous results and their effects finish.
    RefreshItemMonitors(Origin),
}

impl Action {
    pub fn with_notice_source(self, source: NoticeSource) -> Self {
        if source == NoticeSource::Background {
            self
        } else {
            Self::WithNoticeSource(source, Box::new(self))
        }
    }
    pub fn into_source(self) -> (Self, NoticeSource) {
        match self {
            Self::WithNoticeSource(source, action) => (action.into_source().0, source),
            action => (action, NoticeSource::Background),
        }
    }
}

pub(super) struct Engine {
    // Execution adapter only: freeze metadata while adopting the reducer's
    // accepted effect, before publication/reentry or remaining actions.
    history: Box<dyn Fn() -> Option<super::image_history::Request> + Send + Sync>,
    capture_history: Box<dyn Fn() -> Option<super::image_history::Request> + Send + Sync>,
    capture_seeds: HashMap<u64, std::sync::Arc<super::capture_pixels::Desktop>>,
    pub state: Option<BoardState>,
    pub snapshot: RefBoardSnapshot,
    pub actions: VecDeque<Action>,
    pending: VecDeque<Input>,
    materials: HashMap<u64, (PlacementMaterial, u64)>,
    workspaces: HashMap<WorkspaceId, Workspace>,
    loaded_rows: HashMap<(WorkspaceId, u64), Vec<ItemRow>>,
    item_rows: HashMap<ItemId, ItemRow>,
    prepared: HashMap<u64, PreparedPlacement>,
    offscreen_notices: OffscreenNotices,
    pub stop: bool,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            history: Box::new(|| None),
            capture_history: Box::new(|| None),
            capture_seeds: HashMap::new(),
            state: None,
            snapshot: RefBoardSnapshot::default(),
            actions: VecDeque::new(),
            pending: VecDeque::new(),
            materials: HashMap::new(),
            workspaces: HashMap::new(),
            loaded_rows: HashMap::new(),
            item_rows: HashMap::new(),
            prepared: HashMap::new(),
            offscreen_notices: OffscreenNotices::default(),
            stop: false,
        }
    }

    fn transition(&mut self, transition: Transition, source: NoticeSource) {
        self.state = Some(transition.state);
        let history = &self.history;
        let capture_history = &self.capture_history;
        self.actions
            .extend(transition.effects.into_iter().map(|effect| {
                (match effect {
                    Effect::PrepareCapture {
                        request,
                        origin,
                        output,
                        rect,
                    } => Action::PrepareCapture {
                        request,
                        origin,
                        output,
                        rect,
                        history: capture_history(),
                    },
                    Effect::ReadClipboard {
                        request,
                        origin,
                        position,
                    } => Action::ReadClipboard {
                        request,
                        origin,
                        position,
                        history: history(),
                    },
                    // Reserve in the acceptance adapter, before publishing/returning to
                    // the driver and before any later main-body copy can overtake it.
                    Effect::CopyImage { image_hash, view } => Action::CopyImage {
                        image_hash,
                        view,
                        seq: crate::ui_dialogs::context_menu::bump_clipboard_seq(),
                    },
                    effect => Action::Effect(effect),
                })
                .with_notice_source(source)
            }));
        self.sync_snapshot();
    }

    fn event(&mut self, event: Event) {
        let source = NoticeSource::event(&event);
        if let Some(state) = self.state.take() {
            let loaded = match event.unsourced() {
                Event::Loaded {
                    workspace, ticket, ..
                } => Some((*workspace, ticket.0)),
                _ => None,
            };
            let transition = state.reduce(event);
            for effect in &transition.effects {
                if let Effect::CreateItemWindow {
                    workspace, item, ..
                } = effect
                    && let Some(row) = self.item_rows.remove(item)
                {
                    let ticket = transition
                        .state
                        .origin()
                        .map(|origin| origin.ticket)
                        .unwrap();
                    self.actions
                        .push_back(Action::Loaded(*workspace, ticket, vec![row]));
                }
            }
            let accepted = transition
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::CreateWindows { .. }));
            if accepted
                && let Some((workspace, ticket)) = loaded
                && let Some(rows) = self.loaded_rows.remove(&(workspace, ticket))
            {
                self.actions
                    .push_back(Action::Loaded(workspace, Ticket(ticket), rows));
            }
            self.transition(transition, source);
        }
    }
    fn event_from(&mut self, source: NoticeSource, event: Event) {
        self.event(event.with_notice_source(source));
    }

    pub fn sync_snapshot(&mut self) {
        if let Some(state) = &self.state {
            self.snapshot.display = Some(state.display());
            self.snapshot.mode = state.mode();
            self.snapshot.capture_available = state.capture_available();
            if state.changes() == ChangeState::Stopped {
                self.snapshot.availability = Availability::ChangesStopped;
            }
            self.snapshot.workspaces = state
                .workspaces()
                .iter()
                .filter_map(|id| self.workspaces.get(id).cloned())
                .map(|mut workspace| {
                    workspace.topmost = state.is_topmost(workspace.id);
                    workspace
                })
                .collect();
            if state.run_state() != RunState::Running
                || !matches!(
                    state.display(),
                    RuntimeDisplayState::Shown {
                        phase: ShownPhase::Ready,
                        ..
                    }
                )
            {
                self.snapshot.shown_item_count = 0;
                self.snapshot.offscreen_item_count = 0;
                self.offscreen_notices.reset();
            }
        }
    }

    pub fn refresh_windows(
        &mut self,
        windows: &[ItemWindowGeometry],
        monitors: &[Monitor],
        notify: bool,
        service: &RefBoardService,
    ) {
        if !self.state.as_ref().is_some_and(|state| {
            state.run_state() == RunState::Running
                && matches!(
                    state.display(),
                    RuntimeDisplayState::Shown {
                        phase: ShownPhase::Ready,
                        ..
                    }
                )
        }) {
            self.snapshot.shown_item_count = 0;
            self.snapshot.offscreen_item_count = 0;
            self.offscreen_notices.reset();
            return;
        }
        let areas: Vec<_> = monitors
            .iter()
            .map(|monitor| (monitor.work_area(), monitor.dpi))
            .collect();
        let count = windows
            .iter()
            .filter(|entry| super::geometry::is_offscreen(entry.window.rect, &areas))
            .count();
        self.snapshot.shown_item_count = windows.len();
        self.snapshot.offscreen_item_count = count;
        if notify && let Some(count) = self.offscreen_notices.observe(count) {
            service.notify(RefBoardNotification::OffscreenItems { count });
        }
    }

    pub fn windows_closed(&mut self) {
        self.snapshot.shown_item_count = 0;
        self.snapshot.offscreen_item_count = 0;
        self.offscreen_notices.reset();
    }

    pub fn accept(&mut self, input: Input, service: &RefBoardService) {
        let (input, source) = input.into_source();
        // Initial hotkeys can register before DB load; all user state commands
        // wait in their original order for BoardState::new.
        if self.state.is_none()
            && !matches!(
                &input,
                Input::Store(StoreReply::Initial, _)
                    | Input::Notice(_)
                    | Input::Service(ServiceCommand::ApplyHotkeys(_))
            )
        {
            self.pending.push_back(input.with_notice_source(source));
            return;
        }
        match input {
            Input::MenuReadClosed(request) => {
                self.actions.push_back(Action::MenuReadClosed(request))
            }
            Input::CaptureInputFinished(request) => self
                .actions
                .push_back(Action::CaptureInputFinished(request)),
            Input::CaptureRead {
                id,
                menu,
                started,
                result,
            } => self.actions.push_back(
                Action::CaptureRead {
                    id,
                    menu,
                    started,
                    result,
                }
                .with_notice_source(source),
            ),
            Input::MenuCapture { request, desktop } => {
                self.capture_seeds.insert(request.0, desktop);
                self.event_from(
                    source,
                    Event::Command(Command::BeginCapture {
                        request,
                        preloaded: true,
                    }),
                );
            }
            Input::WithNoticeSource { .. } => unreachable!(),
            Input::Notice(notice) => self.actions.push_back(Action::Notice(notice)),
            Input::ClipboardRead(result) => self
                .actions
                .push_back(Action::ClipboardRead(result).with_notice_source(source)),
            #[cfg(test)]
            Input::Barrier(reply) => {
                let _ = reply.send(());
            }
            #[cfg(test)]
            Input::Panic => panic!("injected board panic"),
            Input::Service(command) => self.command(command, source),
            Input::Event(event) => self.event_from(source, event),
            Input::Prepared(result) => {
                if result.placement.request.source == PlaceSource::Capture
                    && self.state.as_ref().and_then(BoardState::capture_request)
                        != Some(result.placement.request.id)
                {
                    return;
                }
                if matches!(
                    result.placement.request.source,
                    PlaceSource::Paste | PlaceSource::Capture
                ) && (result.result.is_err() || result.token.ensure_current().is_err())
                {
                    // Terminal failures cannot wait behind a native menu.
                    prepared(service, result);
                    return;
                }
                let placement = result.placement.clone();
                self.prepared.insert(placement.request.id.0, result);
                self.event(Event::Command(Command::CompletePreparation(placement)));
            }
            Input::DropPathsReady(batch) => self.actions.push_back(Action::DropPathsReady(batch)),
            Input::Store(kind, result) => self.reply(kind, result, service, source),
            Input::Display { key, result } => self.actions.push_back(Action::Display(key, result)),
            Input::RefreshWindows { notify } => {
                self.actions.push_back(Action::RefreshWindows { notify })
            }
        }
    }

    pub fn take_pending(&mut self) -> Option<Input> {
        if self.state.is_some() {
            self.pending.pop_front()
        } else {
            None
        }
    }

    pub fn prepend_deferred(&mut self, events: VecDeque<Event>) {
        for event in events.into_iter().rev() {
            self.pending.push_front(Input::Event(event));
        }
    }

    fn command(&mut self, command: ServiceCommand, source: NoticeSource) {
        let command = match command {
            ServiceCommand::ApplyHistory(_) => return, // service owns the acceptance metadata
            ServiceCommand::ApplyBorder(_) => {
                self.actions.push_back(Action::RedrawItems);
                return;
            }
            ServiceCommand::EnsureStarted => return,
            ServiceCommand::CaptureRegion => Command::CaptureRegion,
            ServiceCommand::Show => Command::Show,
            ServiceCommand::Hide => Command::Hide,
            ServiceCommand::ToggleDisplay => Command::ToggleDisplay,
            ServiceCommand::Switch(ws) => Command::Switch(ws),
            ServiceCommand::NextBoard => Command::NextBoard,
            ServiceCommand::PreviousBoard => Command::PreviousBoard,
            ServiceCommand::SetMode(mode) => Command::SetMode(mode),
            ServiceCommand::ToggleMode => Command::ToggleMode,
            ServiceCommand::RecallOffscreen => Command::RecallOffscreen,
            ServiceCommand::GatherAll => Command::GatherAll,
            ServiceCommand::BringToFront => Command::BringToFront,
            ServiceCommand::CreateWorkspace(name) => Command::CreateWorkspace(name),
            ServiceCommand::DeleteWorkspace(ws) => Command::DeleteWorkspace(ws),
            ServiceCommand::ApplyHotkeys(keys) => {
                self.actions
                    .push_back(Action::Hotkeys(keys).with_notice_source(source));
                return;
            }
            ServiceCommand::RenameWorkspace { workspace, name } => {
                Command::RenameWorkspace { workspace, name }
            }
            ServiceCommand::SetTopmost { workspace, topmost } => {
                Command::SetTopmost { workspace, topmost }
            }
            ServiceCommand::Place {
                request,
                material,
                budget_bytes,
            } => {
                if matches!(request.source, PlaceSource::Paste | PlaceSource::Capture)
                    && self.state.as_ref().and_then(BoardState::resource_request)
                        != Some(request.id)
                {
                    crate::logger::log(format!(
                        "[RefBoard] stale paste placement skipped: {:?}",
                        request.id
                    ));
                    return;
                }
                if !material.is_image() {
                    if matches!(request.source, PlaceSource::Paste | PlaceSource::Capture) {
                        self.event_from(source, Event::PasteFinished(request.id));
                    }
                    self.event_from(source, Event::Command(Command::RejectInput));
                    return;
                }
                if self.materials.contains_key(&request.id.0) {
                    if matches!(request.source, PlaceSource::Paste | PlaceSource::Capture) {
                        self.event_from(source, Event::PasteFinished(request.id));
                    }
                    self.event_from(source, Event::Command(Command::RejectInput));
                    return;
                }
                self.materials
                    .insert(request.id.0, (material, budget_bytes));
                Command::Place(request)
            }
        };
        // Place is an accepted material continuation, not an external control.
        // Its canonical event is also the adapter's deferred-resource identity.
        let event = match command {
            Command::Place(request) => Event::Command(Command::Place(request)),
            command => Event::ExternalCommand(command),
        };
        self.event_from(source, event);
    }

    fn reply(
        &mut self,
        kind: StoreReply,
        result: WorkerResult,
        service: &RefBoardService,
        source: NoticeSource,
    ) {
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                if let StoreReply::Added(placement) = &kind
                    && matches!(
                        placement.request.source,
                        PlaceSource::Paste | PlaceSource::Capture
                    )
                {
                    self.event_from(source, Event::PasteFinished(placement.request.id));
                }
                crate::logger::log(format!("[RefBoard] {kind:?}: {error}"));
                if matches!(kind, StoreReply::Copied)
                    && !matches!(error, WorkerError::Unavailable | WorkerError::Stopped)
                {
                    service.notify_from(
                        RefBoardNotification::PreparationFailed(error.to_string()),
                        source,
                    );
                    return;
                }
                if matches!(error, WorkerError::Unavailable | WorkerError::Stopped)
                    || !kind.mutation()
                {
                    service.unavailable();
                    self.stop = true;
                    return;
                }
                if matches!(error, WorkerError::ChangesStopped)
                    || (kind.mutation()
                        && matches!(error, WorkerError::Store(StoreError::Database(_))))
                {
                    self.event_from(source, Event::ChangesStopped);
                }
                if let StoreReply::Created(reason) = kind {
                    self.event_from(source, Event::WorkspaceCreationFailed(reason));
                }
                return;
            }
        };
        match (kind, response) {
            (StoreReply::Initial, Response::Summary(summary)) => {
                self.snapshot.availability = Availability::Available;
                let ids = summary.workspaces.iter().map(|ws| ws.id).collect();
                self.workspaces.extend(
                    summary
                        .workspaces
                        .into_iter()
                        .map(|workspace| (workspace.id, workspace)),
                );
                self.transition(
                    BoardState::new(ids, summary.display_state, summary.operation_mode),
                    source,
                );
                let properties: Vec<_> = self.workspaces.values().cloned().collect();
                self.state
                    .as_mut()
                    .unwrap()
                    .set_workspace_properties(&properties);
                self.sync_snapshot();
            }
            (StoreReply::Properties, Response::Summary(summary)) => {
                // Read-only metadata refresh must never choose display/mode or
                // resurrect a board retired by a newer reducer command.
                self.workspaces.extend(
                    summary
                        .workspaces
                        .into_iter()
                        .map(|workspace| (workspace.id, workspace)),
                );
                self.sync_snapshot();
            }
            (StoreReply::Loaded { workspace, ticket }, Response::Items(items)) => {
                self.loaded_rows
                    .insert((workspace, ticket.0), items.clone());
                // Only the reducer decides whether the ticket is current.
                self.event_from(
                    source,
                    Event::Loaded {
                        workspace,
                        ticket,
                        items,
                    },
                );
            }
            (StoreReply::Created(reason), Response::Workspace(workspace)) => {
                let id = workspace.id;
                self.workspaces.insert(id, workspace);
                self.event_from(
                    source,
                    Event::WorkspaceCreated {
                        reason,
                        workspace: id,
                    },
                );
            }
            (StoreReply::Deleted(workspace), Response::Changed(_)) => {
                self.workspaces.remove(&workspace);
                let remaining = self.state.as_ref().unwrap().workspaces().to_vec();
                self.event_from(
                    source,
                    Event::WorkspaceDeleted {
                        workspace,
                        remaining,
                    },
                );
            }
            (StoreReply::Added(placement), Response::Added(result)) => {
                if let AddItemResult::Added(row) = &result {
                    self.item_rows.insert(row.id, row.clone());
                }
                self.event_from(
                    source,
                    Event::Added {
                        placement,
                        result: match result {
                            AddItemResult::Added(item) => AddResult::Added(item),
                            AddItemResult::WorkspaceMissing => AddResult::WorkspaceMissing,
                            AddItemResult::OverBudget => AddResult::OverBudget,
                        },
                    },
                );
            }
            (StoreReply::Duplicated(origin), Response::Duplicated(row)) => {
                if let Some(row) = &row {
                    self.item_rows.insert(row.id, row.clone());
                }
                self.event_from(source, Event::Duplicated { origin, row });
            }
            (StoreReply::Raised(origin), Response::Raised { item, z }) => {
                self.event_from(source, Event::Raised { origin, item, z })
            }
            _ => {}
        }
    }

    pub fn take_material(
        &mut self,
        placement: &AcceptedPlacement,
    ) -> Option<(PlacementMaterial, u64)> {
        self.materials.remove(&placement.request.id.0)
    }
    pub fn take_prepared(&mut self, request: RequestId) -> Option<PreparedPlacement> {
        self.prepared.remove(&request.0)
    }
    pub fn cancel_preparation(&mut self) {
        self.materials.clear();
        self.prepared.clear();
        self.capture_seeds.clear();
    }

    pub fn discard_unused_materials(&mut self) {
        let mut captures: Vec<RequestId> = self
            .state
            .as_ref()
            .and_then(BoardState::capture_request)
            .into_iter()
            .collect();
        if let Some(state) = &self.state {
            if let ModalState::Open { deferred, .. } | ModalState::Closing { deferred, .. } =
                state.modal()
            {
                captures.extend(deferred.iter().filter_map(|e| match e.unsourced() {
                    Event::Command(Command::BeginCapture { request, .. }) => Some(*request),
                    _ => None,
                }));
            }
        }
        captures.extend(
            self.pending
                .iter()
                .filter_map(|input| match input.unsourced() {
                    Input::Event(event) => match event.unsourced() {
                        Event::Command(Command::BeginCapture { request, .. }) => Some(*request),
                        _ => None,
                    },
                    _ => None,
                }),
        );
        self.capture_seeds
            .retain(|id, _| captures.iter().any(|r| r.0 == *id));
        if let Some(state) = &self.state {
            let mut pending = state.pending_placements();
            pending.extend(
                self.pending
                    .iter()
                    .filter_map(|input| match input.unsourced() {
                        Input::Event(event) => match event.unsourced() {
                            Event::Command(Command::Place(request)) => Some(request.id),
                            Event::Command(Command::CompletePreparation(placement)) => {
                                Some(placement.request.id)
                            }
                            _ => None,
                        },
                        _ => None,
                    }),
            );
            self.materials
                .retain(|id, _| pending.iter().any(|request| request.0 == *id));
            self.prepared
                .retain(|id, _| pending.iter().any(|request| request.0 == *id));
            let mut loads = state.deferred_loads();
            loads.extend(
                self.pending
                    .iter()
                    .filter_map(|input| match input.unsourced() {
                        Input::Event(event) => match event.unsourced() {
                            Event::Loaded {
                                workspace, ticket, ..
                            } => Some((*workspace, *ticket)),
                            _ => None,
                        },
                        _ => None,
                    }),
            );
            self.loaded_rows.retain(|(workspace, ticket), _| {
                loads
                    .iter()
                    .any(|(ws, t)| ws == workspace && t.0 == *ticket)
            });
            let mut rows = state.deferred_item_rows();
            rows.extend(
                self.pending
                    .iter()
                    .filter_map(|input| match input.unsourced() {
                        Input::Event(event) => item_row_id(event),
                        _ => None,
                    }),
            );
            self.item_rows.retain(|id, _| rows.contains(id));
        }
    }
}

pub(super) fn submit(
    service: &RefBoardService,
    request: Request,
    kind: StoreReply,
    ack: Option<mpsc::Sender<()>>,
) {
    let source = match &kind {
        StoreReply::Added(placement) => NoticeSource::placement(&placement.request),
        _ => NoticeSource::Background,
    };
    submit_from(service, request, kind, ack, source);
}

pub(super) fn submit_from(
    service: &RefBoardService,
    request: Request,
    kind: StoreReply,
    ack: Option<mpsc::Sender<()>>,
    source: NoticeSource,
) {
    let Some(store) = service.0.store.as_ref() else {
        if let StoreReply::Added(placement) = &kind
            && matches!(
                placement.request.source,
                PlaceSource::Paste | PlaceSource::Capture
            )
        {
            service.paste_finished(placement.request.id);
        }
        return;
    };
    let (reply, result) = mpsc::channel();
    let wake = service.clone();
    let failure_kind = kind.clone();
    if let Err(error) = store.send(
        request,
        reply,
        Box::new(move || {
            // store sends before wake; no wait here or on the board thread.
            if let Ok(result) = result.try_recv() {
                wake.enqueue(Input::Store(kind, result).with_notice_source(source));
            }
            drop(ack);
        }),
    ) {
        service.enqueue(Input::Store(failure_kind, Err(error)).with_notice_source(source));
    }
}

pub(super) fn execute_store_effect(service: &RefBoardService, effect: &Effect) -> bool {
    execute_store_effect_from(service, effect, NoticeSource::Background)
}
pub(super) fn execute_store_effect_from(
    service: &RefBoardService,
    effect: &Effect,
    source: NoticeSource,
) -> bool {
    let (request, kind) = match effect {
        Effect::SaveDisplay(display) => (Request::SetDisplayState(*display), StoreReply::Saved),
        Effect::SaveMode(mode) => (Request::SetOperationMode(*mode), StoreReply::Saved),
        Effect::LoadBoard { workspace, ticket } => (
            Request::LoadItems(*workspace),
            StoreReply::Loaded {
                workspace: *workspace,
                ticket: *ticket,
            },
        ),
        Effect::CreateWorkspace { name, reason } => (
            Request::CreateWorkspace(name.clone()),
            StoreReply::Created(*reason),
        ),
        Effect::DeleteWorkspace(ws) => (Request::DeleteWorkspace(*ws), StoreReply::Deleted(*ws)),
        Effect::RenameWorkspace { workspace, name } => {
            submit_from(
                service,
                Request::RenameWorkspace {
                    workspace: *workspace,
                    name: name.clone(),
                },
                StoreReply::Saved,
                None,
                source,
            );
            (Request::LoadSummary, StoreReply::Properties)
        }
        Effect::SaveTopmost { workspace, topmost } => {
            submit_from(
                service,
                Request::SetTopmost {
                    workspace: *workspace,
                    topmost: *topmost,
                },
                StoreReply::Saved,
                None,
                source,
            );
            (Request::LoadSummary, StoreReply::Properties)
        }
        Effect::SavePlacement { item, placement } => (
            Request::UpdatePlacement {
                item: *item,
                placement: placement.clone(),
            },
            StoreReply::Saved,
        ),
        Effect::SaveMarks { item, marks } => (
            Request::SaveMarks {
                item: *item,
                marks: marks.clone(),
            },
            StoreReply::Saved,
        ),
        Effect::SaveMemo { item, text } => (
            Request::UpdateMemo {
                item: *item,
                memo: text.clone(),
            },
            StoreReply::Saved,
        ),
        Effect::SaveView { item, view } => (
            Request::UpdateView {
                item: *item,
                view: view.clone(),
            },
            StoreReply::Saved,
        ),
        Effect::SaveCrop {
            item,
            view,
            placement,
        } => (
            Request::UpdateCrop {
                item: *item,
                view: view.clone(),
                placement: placement.clone(),
            },
            StoreReply::Saved,
        ),
        Effect::RemoveItem(item) => (Request::RemoveItem(*item), StoreReply::Saved),
        Effect::RaiseItem { origin, item } => {
            (Request::RaiseItem(*item), StoreReply::Raised(*origin))
        }
        Effect::DuplicateItem { origin, item } => (
            Request::DuplicateItem(*item),
            StoreReply::Duplicated(*origin),
        ),
        _ => return false,
    };
    submit_from(service, request, kind, None, source);
    true
}

pub(super) fn prepared(service: &RefBoardService, prepared: PreparedPlacement) {
    let source = NoticeSource::placement(&prepared.placement.request);
    let PreparedPlacement {
        placement,
        token,
        result,
        source_label,
        budget_bytes,
        acknowledge,
    } = prepared;
    let paste = matches!(
        placement.request.source,
        PlaceSource::Paste | PlaceSource::Capture
    )
    .then_some(placement.request.id);
    let admitted = token.with_current(|| match result {
        Ok(image) => {
            let (width, height) = super::image_codec::limited_dimensions(
                image.width(),
                image.height(),
                super::image_codec::MAX_LONG_EDGE,
            );
            let monitor = match &placement.request.position {
                PlacePosition::CursorMonitor(monitor)
                | PlacePosition::Drop { monitor, .. }
                | PlacePosition::Capture { monitor, .. } => monitor,
            };
            let view = ItemView::default();
            let initial = if let PlacePosition::Capture { rect, .. } = &placement.request.position {
                super::geometry::capture_placement(
                    super::geometry::ImageSize { width, height },
                    *rect,
                    monitor.work_area(),
                    monitor.dpi,
                )
            } else {
                super::geometry::initial_placement(
                    super::geometry::ImageSize { width, height },
                    &view,
                    monitor.work_area(),
                )
            };
            let Some(mut geometry) = initial else {
                if let Some(id) = paste {
                    service.paste_finished(id);
                }
                service.notify_from(
                    RefBoardNotification::PreparationFailed(
                        "付箋の配置を決められませんでした".into(),
                    ),
                    source,
                );
                return;
            };
            if let PlacePosition::Drop { point, .. } = &placement.request.position {
                let Some(fitted) = super::geometry::clamp_initial_placement(
                    super::geometry::ImageSize { width, height },
                    &view,
                    *point,
                    geometry.scale,
                    monitor.work_area(),
                ) else {
                    if let Some(id) = paste {
                        service.paste_finished(id);
                    }
                    service.notify_from(
                        RefBoardNotification::PreparationFailed(
                            "付箋の配置を決められませんでした".into(),
                        ),
                        source,
                    );
                    return;
                };
                geometry = fitted;
            }
            let item = NewItem {
                placement: Placement {
                    x: geometry.rect.x.round() as i32,
                    y: geometry.rect.y.round() as i32,
                    scale: geometry.scale,
                    monitor_device: monitor.device.clone(),
                    monitor_work_rect: monitor.work_rect,
                    dpi: monitor.dpi,
                },
                view,
            };
            submit(
                service,
                Request::AddItem {
                    workspace: placement.workspace,
                    image,
                    source_label,
                    item,
                    budget_bytes,
                },
                StoreReply::Added(placement),
                Some(acknowledge),
            );
        }
        Err(error) => {
            service.notify_from(RefBoardNotification::PreparationFailed(error), source);
            if let Some(id) = paste {
                service.paste_finished(id);
            }
        }
    });
    if admitted.is_none()
        && let Some(id) = paste
    {
        service.paste_finished(id);
    }
}

#[path = "board_driver.rs"]
pub(crate) mod driver;

#[cfg(windows)]
#[path = "board_native.rs"]
mod native;

#[cfg(windows)]
pub(crate) use native::MenuMessageFilter;

pub(crate) fn cursor_monitor() -> Result<Monitor, String> {
    #[cfg(windows)]
    {
        native::cursor_monitor()
    }
    #[cfg(not(windows))]
    {
        Err("cursor monitor is only available on Windows".into())
    }
}

#[cfg(test)]
#[path = "board_thread_tests.rs"]
mod tests;

pub(super) fn wake(hwnd: isize) {
    #[cfg(windows)]
    native::wake(hwnd);
    #[cfg(not(windows))]
    let _ = hwnd;
}

pub(super) fn run(service: RefBoardService, receiver: mpsc::Receiver<Input>) -> Result<(), String> {
    #[cfg(windows)]
    {
        native::run(service, receiver)
    }
    #[cfg(not(windows))]
    {
        run_headless(service, receiver)
    }
}

/// No HWND, OS registration or desktop interaction. Same drive/execute as native.
#[cfg(any(test, not(windows)))]
pub(super) fn run_headless(
    service: RefBoardService,
    receiver: mpsc::Receiver<Input>,
) -> Result<(), String> {
    let driver = driver::Driver::new(
        service.clone(),
        receiver,
        Box::new(NullItemWindowHost),
        Box::new(EmptyScreenSource),
        Box::new(driver::HeadlessRegistrar),
        Box::new(driver::HeadlessPlatform),
    );
    submit(&service, Request::LoadSummary, StoreReply::Initial, None);
    loop {
        driver.drive();
        if driver.stopped() {
            break;
        }
        match driver.receive() {
            Ok(input) => driver.accept(input),
            Err(_) => break,
        }
    }
    driver.cleanup();
    if service.snapshot().availability == Availability::Unavailable {
        Err("store unavailable".into())
    } else {
        Ok(())
    }
}
