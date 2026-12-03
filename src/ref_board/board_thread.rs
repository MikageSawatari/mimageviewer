//! Effect adapter. State is committed before effects; native calls run outside
//! the engine borrow so TrackPopupMenu/EndMenu may dispatch this owner again.
use super::{
    board_state::*,
    hotkey::Hotkeys,
    model::*,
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
}

impl StoreReply {
    fn mutation(&self) -> bool {
        !matches!(self, Self::Initial | Self::Properties | Self::Loaded { .. })
    }
}

/// P2b implements HWND/pixels here. No item windows exist in P2c-1.
pub(crate) trait ItemWindowHost {
    fn effect(&mut self, effect: &Effect);
    fn loaded(&mut self, _workspace: WorkspaceId, _ticket: Ticket, _items: &[ItemRow]) {}
}
pub(super) struct NullItemWindowHost;
impl ItemWindowHost for NullItemWindowHost {
    fn effect(&mut self, _: &Effect) {}
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct RecordingItemWindowHost {
    pub effects: Vec<Effect>,
    pub loads: Vec<(WorkspaceId, Ticket, Vec<ItemRow>)>,
}
#[cfg(test)]
impl ItemWindowHost for RecordingItemWindowHost {
    fn effect(&mut self, effect: &Effect) {
        self.effects.push(effect.clone());
    }
    fn loaded(&mut self, workspace: WorkspaceId, ticket: Ticket, items: &[ItemRow]) {
        self.loads.push((workspace, ticket, items.to_vec()));
    }
}

pub(super) enum Action {
    Effect(Effect),
    Hotkeys(Hotkeys),
    Store(Request, StoreReply),
    Loaded(WorkspaceId, Ticket, Vec<ItemRow>),
    Prepared(PreparedPlacement),
}

pub(super) struct Engine {
    pub state: Option<BoardState>,
    pub snapshot: RefBoardSnapshot,
    pub actions: VecDeque<Action>,
    pending: VecDeque<Input>,
    materials: HashMap<u64, (PlacementMaterial, u64)>,
    workspaces: HashMap<WorkspaceId, Workspace>,
    loaded_rows: HashMap<(WorkspaceId, u64), Vec<ItemRow>>,
    pub stop: bool,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            state: None,
            snapshot: RefBoardSnapshot::default(),
            actions: VecDeque::new(),
            pending: VecDeque::new(),
            materials: HashMap::new(),
            workspaces: HashMap::new(),
            loaded_rows: HashMap::new(),
            stop: false,
        }
    }

    fn transition(&mut self, transition: Transition) {
        self.state = Some(transition.state);
        self.actions
            .extend(transition.effects.into_iter().map(Action::Effect));
        self.sync_snapshot();
    }

    fn event(&mut self, event: Event) {
        if let Some(state) = self.state.take() {
            let loaded = match &event {
                Event::Loaded {
                    workspace, ticket, ..
                } => Some((*workspace, ticket.0)),
                _ => None,
            };
            let transition = state.reduce(event);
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
            self.transition(transition);
        }
    }

    pub fn sync_snapshot(&mut self) {
        if let Some(state) = &self.state {
            self.snapshot.display = Some(state.display());
            self.snapshot.mode = state.mode();
            self.snapshot.workspaces = state
                .workspaces()
                .iter()
                .filter_map(|id| self.workspaces.get(id).cloned())
                .collect();
        }
    }

    pub fn accept(&mut self, input: Input, service: &RefBoardService) {
        // Initial hotkeys can register before DB load; all user state commands
        // wait in their original order for BoardState::new.
        if self.state.is_none()
            && !matches!(
                &input,
                Input::Store(StoreReply::Initial, _)
                    | Input::Service(ServiceCommand::ApplyHotkeys(_))
            )
        {
            self.pending.push_back(input);
            return;
        }
        match input {
            #[cfg(test)]
            Input::Barrier(reply) => {
                let _ = reply.send(());
            }
            #[cfg(test)]
            Input::Panic => panic!("injected board panic"),
            Input::Service(command) => self.command(command, service),
            Input::Event(event) => self.event(event),
            Input::Prepared(prepared) => self.actions.push_back(Action::Prepared(prepared)),
            Input::Store(kind, result) => self.reply(kind, result, service),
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

    fn command(&mut self, command: ServiceCommand, service: &RefBoardService) {
        let command = match command {
            ServiceCommand::Show => Command::Show,
            ServiceCommand::Hide => Command::Hide,
            ServiceCommand::ToggleDisplay => Command::ToggleDisplay,
            ServiceCommand::Switch(ws) => Command::Switch(ws),
            ServiceCommand::NextBoard => Command::NextBoard,
            ServiceCommand::PreviousBoard => Command::PreviousBoard,
            ServiceCommand::SetMode(mode) => Command::SetMode(mode),
            ServiceCommand::ToggleMode => Command::ToggleMode,
            ServiceCommand::CreateWorkspace(name) => Command::CreateWorkspace(name),
            ServiceCommand::DeleteWorkspace(ws) => Command::DeleteWorkspace(ws),
            ServiceCommand::ApplyHotkeys(keys) => {
                self.actions.push_back(Action::Hotkeys(keys));
                return;
            }
            ServiceCommand::RenameWorkspace { workspace, name } => {
                self.actions.push_back(Action::Store(
                    Request::RenameWorkspace { workspace, name },
                    StoreReply::Saved,
                ));
                self.actions
                    .push_back(Action::Store(Request::LoadSummary, StoreReply::Properties));
                return;
            }
            ServiceCommand::SetTopmost { workspace, topmost } => {
                self.actions.push_back(Action::Store(
                    Request::SetTopmost { workspace, topmost },
                    StoreReply::Saved,
                ));
                self.actions
                    .push_back(Action::Store(Request::LoadSummary, StoreReply::Properties));
                return;
            }
            ServiceCommand::Place {
                request,
                material,
                budget_bytes,
            } => {
                if !material.is_image() {
                    service.notify(RefBoardNotification::Board(Notification::InputRejected));
                    return;
                }
                if self.materials.contains_key(&request.id.0) {
                    service.notify(RefBoardNotification::Board(Notification::InputRejected));
                    return;
                }
                self.materials
                    .insert(request.id.0, (material, budget_bytes));
                Command::Place(request)
            }
        };
        self.event(Event::Command(command));
    }

    fn reply(&mut self, kind: StoreReply, result: WorkerResult, service: &RefBoardService) {
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                log::error!("[RefBoard] {kind:?}: {error}");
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
                    if self.snapshot.availability != Availability::ChangesStopped {
                        self.snapshot.availability = Availability::ChangesStopped;
                        service.notify(RefBoardNotification::ChangesStopped);
                    }
                }
                if let StoreReply::Created(reason) = kind {
                    self.event(Event::WorkspaceCreationFailed(reason));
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
                self.transition(BoardState::new(
                    ids,
                    summary.display_state,
                    summary.operation_mode,
                ));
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
                let ids = items.iter().map(|item| item.id).collect();
                self.loaded_rows.insert((workspace, ticket.0), items);
                // Only the reducer decides whether the ticket is current.
                self.event(Event::Loaded {
                    workspace,
                    ticket,
                    items: ids,
                });
            }
            (StoreReply::Created(reason), Response::Workspace(workspace)) => {
                let id = workspace.id;
                self.workspaces.insert(id, workspace);
                self.event(Event::WorkspaceCreated {
                    reason,
                    workspace: id,
                });
            }
            (StoreReply::Deleted(workspace), Response::Changed(_)) => {
                self.workspaces.remove(&workspace);
                let remaining = self.state.as_ref().unwrap().workspaces().to_vec();
                self.event(Event::WorkspaceDeleted {
                    workspace,
                    remaining,
                });
            }
            (StoreReply::Added(placement), Response::Added(result)) => self.event(Event::Added {
                placement,
                result: match result {
                    AddItemResult::Added(item) => AddResult::Added(item),
                    AddItemResult::WorkspaceMissing => AddResult::WorkspaceMissing,
                    AddItemResult::OverBudget => AddResult::OverBudget,
                },
            }),
            _ => {}
        }
    }

    pub fn take_material(
        &mut self,
        placement: &AcceptedPlacement,
    ) -> Option<(PlacementMaterial, u64)> {
        self.materials.remove(&placement.request.id.0)
    }

    pub fn discard_unused_materials(&mut self) {
        if let Some(state) = &self.state {
            let mut pending = state.pending_placements();
            pending.extend(self.pending.iter().filter_map(|input| match input {
                Input::Event(Event::Command(Command::Place(request))) => Some(request.id),
                _ => None,
            }));
            self.materials
                .retain(|id, _| pending.iter().any(|request| request.0 == *id));
            let mut loads = state.deferred_loads();
            loads.extend(self.pending.iter().filter_map(|input| match input {
                Input::Event(Event::Loaded {
                    workspace, ticket, ..
                }) => Some((*workspace, *ticket)),
                _ => None,
            }));
            self.loaded_rows.retain(|(workspace, ticket), _| {
                loads
                    .iter()
                    .any(|(ws, t)| ws == workspace && t.0 == *ticket)
            });
        }
    }
}

pub(super) fn submit(
    service: &RefBoardService,
    request: Request,
    kind: StoreReply,
    ack: Option<mpsc::Sender<()>>,
) {
    let Some(store) = service.0.store.as_ref() else {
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
                wake.enqueue(Input::Store(kind, result));
            }
            drop(ack);
        }),
    ) {
        service.enqueue(Input::Store(failure_kind, Err(error)));
    }
}

pub(super) fn execute_store_effect(service: &RefBoardService, effect: &Effect) -> bool {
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
        Effect::SavePlacement { item, placement } => (
            Request::UpdatePlacement {
                item: *item,
                placement: placement.clone(),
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
        _ => return false,
    };
    submit(service, request, kind, None);
    true
}

pub(super) fn prepared(service: &RefBoardService, prepared: PreparedPlacement) {
    let PreparedPlacement {
        placement,
        token,
        result,
        source_label,
        budget_bytes,
        acknowledge,
    } = prepared;
    let _ = token.with_current(|| match result {
        Ok(image) => {
            let (width, height) = super::image_codec::limited_dimensions(
                image.width(),
                image.height(),
                super::image_codec::MAX_LONG_EDGE,
            );
            let monitor = match &placement.request.position {
                PlacePosition::CursorMonitor(monitor) | PlacePosition::Drop { monitor, .. } => {
                    monitor
                }
            };
            let view = ItemView::default();
            let Some(mut geometry) = super::geometry::initial_placement(
                super::geometry::ImageSize { width, height },
                &view,
                monitor.work_area(),
            ) else {
                service.notify(RefBoardNotification::PreparationFailed(
                    "付箋の配置を決められませんでした".into(),
                ));
                return;
            };
            if let PlacePosition::Drop { point, .. } = &placement.request.position {
                geometry.rect.x = point.x;
                geometry.rect.y = point.y;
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
                z: placement.request.id.0.min(i64::MAX as u64) as i64,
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
        Err(error) => service.notify(RefBoardNotification::PreparationFailed(error)),
    });
}

#[cfg(windows)]
#[path = "board_native.rs"]
mod native;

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

/// No HWND, OS registration or desktop interaction. Also used by actor tests.
#[cfg(any(test, not(windows)))]
pub(super) fn run_headless(
    service: RefBoardService,
    receiver: mpsc::Receiver<Input>,
) -> Result<(), String> {
    let mut engine = Engine::new();
    let mut host = NullItemWindowHost;
    submit(&service, Request::LoadSummary, StoreReply::Initial, None);
    loop {
        if let Some(action) = engine.actions.pop_front() {
            match action {
                Action::Effect(effect) if execute_store_effect(&service, &effect) => {}
                Action::Effect(Effect::PreparePlacement(placement)) => {
                    if let Some((material, budget)) = engine.take_material(&placement) {
                        service.prepare(placement, material, budget);
                    }
                }
                Action::Effect(Effect::CancelPreparation) => {
                    service.0.preparation.cancel(false);
                    engine.materials.clear();
                }
                Action::Effect(Effect::DrainStoreAndStop) => break,
                Action::Effect(Effect::Notify(notice)) => {
                    service.notify(RefBoardNotification::Board(notice))
                }
                Action::Effect(Effect::DispatchDeferred(events)) => {
                    for event in events.into_iter().rev() {
                        engine.pending.push_front(Input::Event(event));
                    }
                }
                Action::Effect(Effect::OpenMenu(owner) | Effect::CloseMenu(owner)) => {
                    engine.event(Event::MenuClosed(owner))
                }
                Action::Effect(effect) => host.effect(&effect),
                Action::Store(request, kind) => submit(&service, request, kind, None),
                Action::Prepared(result) => prepared(&service, result),
                Action::Loaded(workspace, ticket, items) => host.loaded(workspace, ticket, &items),
                Action::Hotkeys(keys) => {
                    engine.snapshot.hotkeys = hotkey_entries(keys)
                        .into_iter()
                        .map(|(action, key)| HotkeyRegistration {
                            action,
                            key,
                            registered: (key != super::hotkey::Hotkey::None).then_some(true),
                        })
                        .collect()
                }
            }
        } else {
            engine.discard_unused_materials();
            let input = match engine.take_pending() {
                Some(input) => input,
                None => match receiver.recv() {
                    Ok(input) => input,
                    Err(_) => break,
                },
            };
            engine.accept(input, &service);
        }
        if engine.stop {
            return Err("store unavailable".into());
        }
        service.publish(engine.snapshot.clone());
    }
    Ok(())
}
