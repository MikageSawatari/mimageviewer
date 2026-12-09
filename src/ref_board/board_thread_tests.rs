use super::super::{
    store::{DB_NAME, Store},
    store_worker::StoreWorker,
};
use super::*;
use std::time::Duration;

struct FakeScreens {
    monitors: Vec<Monitor>,
    cursor: Monitor,
    surveys: usize,
    cursor_queries: usize,
}
impl Default for FakeScreens {
    fn default() -> Self {
        let monitor = Monitor {
            device: "test".into(),
            work_rect: [0, 0, 1200, 900],
            dpi: 96,
        };
        Self {
            monitors: vec![monitor.clone()],
            cursor: monitor,
            surveys: 0,
            cursor_queries: 0,
        }
    }
}
impl ScreenSource for FakeScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        self.surveys += 1;
        Ok(self.monitors.clone())
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        self.cursor_queries += 1;
        Ok(self.cursor.clone())
    }
}

struct Harness {
    engine: Engine,
    host: RecordingItemWindowHost,
    service: RefBoardService,
    receiver: mpsc::Receiver<Input>,
    worker: StoreWorker,
    screens: FakeScreens,
}

impl Harness {
    fn new(path: std::path::PathBuf) -> Self {
        let worker = StoreWorker::start_at(path).unwrap();
        let (service, receiver) = super::super::service::test_channel(worker.client());
        let mut harness = Self {
            engine: Engine::new(),
            host: RecordingItemWindowHost::default(),
            service,
            receiver,
            worker,
            screens: FakeScreens::default(),
        };
        submit(
            &harness.service,
            Request::LoadSummary,
            StoreReply::Initial,
            None,
        );
        harness.reply();
        harness
    }
    fn reply(&mut self) {
        let input = loop {
            let input = self.receiver.recv_timeout(Duration::from_secs(10)).unwrap();
            if !matches!(input, Input::Notice(_)) {
                break input;
            }
        };
        self.engine.accept(input, &self.service);
        self.effects();
    }
    fn command(&mut self, command: Command) {
        self.engine
            .accept(Input::Event(Event::Command(command)), &self.service);
        self.effects();
    }
    fn effects(&mut self) {
        loop {
            let Some(action) = self.engine.actions.pop_front() else {
                if let Some(input) = self.engine.take_pending() {
                    self.engine.accept(input, &self.service);
                    continue;
                }
                break;
            };
            let (action, source) = action.into_source();
            match action {
                Action::CaptureInputFinished(_)
                | Action::MenuReadClosed(_)
                | Action::CaptureRead { .. }
                | Action::PrepareCapture { .. } => unreachable!(),
                Action::WithNoticeSource(..) => unreachable!(),
                Action::Notice(_) => {}
                // This engine harness has no native host or drawing surface.
                Action::RedrawItems => {}
                Action::RefreshWindows { notify } => self.refresh_windows(notify),
                Action::Effect(effect)
                    if execute_store_effect_from(&self.service, &effect, source) => {}
                Action::Effect(Effect::DispatchDeferred(events)) => {
                    self.engine.prepend_deferred(events)
                }
                Action::Effect(Effect::Notify(notice)) => self.service.notify_from(
                    if notice == Notification::ChangesStopped {
                        RefBoardNotification::ChangesStopped
                    } else {
                        RefBoardNotification::Board(notice)
                    },
                    source,
                ),
                Action::Effect(Effect::CancelPreparation) => {
                    self.service.0.preparation.cancel(false);
                    self.engine.cancel_preparation();
                }
                Action::Effect(Effect::StorePreparedPlacement(request)) => {
                    if let Some(result) = self.engine.take_prepared(request) {
                        prepared(&self.service, result);
                    }
                }
                Action::Effect(Effect::DrainStoreAndStop) => self.engine.stop = true,
                Action::Effect(Effect::ReleaseClipboard(request)) => {
                    self.service.0.preparation.release_clipboard(request)
                }
                Action::Effect(Effect::CollectArrangement(context)) => {
                    let command =
                        collect_arrangement(context, &self.host, &mut self.screens).unwrap();
                    self.engine.prepend_deferred(VecDeque::from([
                        Event::Command(command).with_notice_source(source)
                    ]));
                }
                Action::Effect(Effect::CollectPlacement { item, kind }) => {
                    let window = self
                        .engine
                        .state
                        .as_ref()
                        .unwrap()
                        .shown_items()
                        .iter()
                        .find(|shown| shown.id == item)
                        .unwrap()
                        .window;
                    let monitor = self.screens.monitor_for(window).unwrap();
                    self.engine.prepend_deferred(VecDeque::from([Event::Command(
                        Command::SaveCurrentPlacement {
                            item,
                            monitor,
                            kind,
                        },
                    )
                    .with_notice_source(source)]));
                }
                Action::Effect(Effect::CollectItemMonitors(origin)) => {
                    if self.engine.state.as_ref().and_then(BoardState::origin) == Some(origin) {
                        let monitors = self
                            .host
                            .current_windows()
                            .into_iter()
                            .map(|entry| {
                                (entry.item, self.screens.monitor_for(entry.window).unwrap())
                            })
                            .collect();
                        self.engine
                            .prepend_deferred(VecDeque::from([Event::MonitorsResolved {
                                origin,
                                monitors,
                            }
                            .with_notice_source(source)]));
                    }
                }
                Action::Effect(effect) => {
                    let notification = matches!(effect, Effect::CreateWindows { .. });
                    let closed = matches!(effect, Effect::CloseAllItems);
                    self.host.effect(&effect);
                    if closed {
                        self.engine.windows_closed();
                    }
                    self.refresh_windows(notification);
                }
                Action::ReadClipboard {
                    request,
                    origin,
                    position,
                    ..
                } => {
                    self.host.effect(&Effect::ReadClipboard {
                        request,
                        origin,
                        position,
                    });
                    self.refresh_windows(false);
                }
                Action::Loaded(workspace, ticket, items) => {
                    self.host.loaded(workspace, ticket, &items)
                }
                Action::Store(request, kind) => submit(&self.service, request, kind, None),
                Action::Hotkeys(_)
                | Action::FlushDrawing
                | Action::ClipboardRead(_)
                | Action::DropPathsReady(_)
                | Action::Display(..)
                | Action::CopyImage { .. }
                | Action::RefreshItemMonitors(_) => {
                    unreachable!()
                }
                Action::Result(event) => self.engine.accept(Input::Event(event), &self.service),
            }
        }
    }
    fn refresh_windows(&mut self, notify: bool) {
        let (windows, monitors) = survey_windows(&self.host, &mut self.screens).unwrap();
        self.engine
            .refresh_windows(&windows, &monitors, notify, &self.service);
    }
    fn saved_summary(&self) -> Summary {
        let (tx, rx) = mpsc::channel();
        self.worker
            .client()
            .send(Request::LoadSummary, tx, Box::new(|| {}))
            .unwrap();
        match rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap() {
            Response::Summary(summary) => summary,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn offscreen_notice_is_only_repeated_above_prior_maximum_and_reset_for_new_display() {
    let mut notices = OffscreenNotices::default();
    for (count, expected) in [
        (0, None),
        (2, Some(2)),
        (2, None),
        (1, None),
        (2, None),
        (3, Some(3)),
        (0, None),
        (1, None),
    ] {
        assert_eq!(notices.observe(count), expected);
    }
    notices.reset();
    assert_eq!(notices.observe(1), Some(1));
    assert_eq!(notices.observe(0), None);
}

fn ready_harness() -> (tempfile::TempDir, Harness, WorkspaceId, ItemId) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(DB_NAME);
    let (workspace, item) = {
        let mut store = Store::open_at(&path).unwrap();
        let workspace = store.create_workspace("board").unwrap().id;
        store
            .set_display_state(DisplayState::Shown(workspace))
            .unwrap();
        let AddItemResult::Added(item) = store
            .add_rgba_item(
                workspace,
                image::RgbaImage::new(1, 1),
                "test".into(),
                &NewItem::default(),
                4,
            )
            .unwrap()
        else {
            panic!()
        };
        (workspace, item.id)
    };
    let mut h = Harness::new(path);
    h.reply();
    (temp, h, workspace, item)
}

fn host_window(item: ItemId, x: f64) -> ItemWindowGeometry {
    ItemWindowGeometry {
        item,
        window: super::super::geometry::WindowGeometry {
            rect: super::super::geometry::Rect {
                x,
                y: 200.0,
                width: 400.0,
                height: 200.0,
            },
            scale: 0.5,
        },
    }
}

#[test]
fn display_surveys_refresh_snapshot_with_fresh_monitors_and_never_move_windows() {
    let (_temp, mut h, _, item) = ready_harness();
    h.host.windows = vec![
        host_window(item, 1500.0),
        host_window(ItemId(item.0 + 1), 300.0),
    ];
    h.host.effects.clear();
    let before = h.host.windows.clone();
    let surveys = h.screens.surveys;
    for (right, first_x, expected_count) in [
        (1200, 1500.0, 1),
        (2400, 1500.0, 0),
        (1200, 1500.0, 1),
        (1200, 3000.0, 1),
    ] {
        h.screens.monitors[0].work_rect[2] = right;
        h.host.windows[0].window.rect.x = first_x;
        h.engine
            .accept(Input::RefreshWindows { notify: true }, &h.service);
        h.effects();
        assert_eq!(h.engine.snapshot.shown_item_count, 2);
        assert_eq!(h.engine.snapshot.offscreen_item_count, expected_count);
    }
    assert_eq!(h.screens.surveys - surveys, 4);
    assert_eq!(
        h.service.drain_notifications(),
        [RefBoardNotification::OffscreenItems { count: 1 }]
    );
    h.host.windows[1].window.rect.x = 4000.0;
    h.refresh_windows(true);
    assert_eq!(
        h.service.drain_notifications(),
        [RefBoardNotification::OffscreenItems { count: 2 }]
    );
    assert!(h.host.effects.is_empty()); // no SetWindow or implicit re-save
    h.host.windows = before;
    h.command(Command::Hide);
    assert_eq!(h.engine.snapshot.offscreen_item_count, 0);
    assert_eq!(h.engine.snapshot.shown_item_count, 0);
    assert!(h.service.drain_notifications().is_empty());
}

#[test]
fn recall_queries_after_drag_cancel_and_gather_persists_cursor_monitor_in_view_only() {
    let (temp, mut h, workspace, item) = ready_harness();
    let original = host_window(item, 300.0).window;
    h.host.windows = vec![host_window(item, 4000.0)];
    h.command(Command::BeginMove(Drag {
        item,
        original,
        baseline: original,
        current: h.host.windows[0].window,
        monitor: h.screens.monitors[0].clone(),
        original_monitor: h.screens.monitors[0].clone(),
        token: CaptureToken(0),
        anchor: super::super::geometry::Point { x: 350.0, y: 250.0 },
        hit: super::super::geometry::Hit::Inside,
    }));
    h.host.effects.clear();
    h.command(Command::RecallOffscreen);
    assert_eq!(h.host.windows[0].window, original);
    assert_eq!(
        h.host.effects,
        [
            Effect::SetWindow {
                item,
                window: original
            },
            Effect::ReleaseCapture
        ]
    );
    assert_eq!(h.screens.cursor_queries, 1);
    h.command(Command::SetMode(OperationMode::ViewOnly));
    h.screens.cursor = Monitor {
        device: "cursor-target".into(),
        work_rect: [-1600, 100, -400, 1000],
        dpi: 144,
    };
    h.screens.monitors.push(h.screens.cursor.clone());
    h.command(Command::GatherAll);
    assert_eq!(h.host.windows[0].window.scale, 0.5);
    assert_eq!(
        h.engine.state.as_ref().unwrap().mode(),
        OperationMode::ViewOnly
    );
    h.command(Command::Shutdown);
    h.worker.shutdown_and_join();
    let saved = Store::open_at(&temp.path().join(DB_NAME))
        .unwrap()
        .load_items(workspace)
        .unwrap();
    assert_eq!(saved[0].placement.x, -1600);
    assert_eq!(saved[0].placement.y, 100);
    assert_eq!(saved[0].placement.scale, 0.5);
    assert_eq!(saved[0].placement.monitor_device, "cursor-target");
    assert_eq!(saved[0].placement.dpi, 144);
}

#[test]
fn created_windows_publish_offscreen_notice_and_hidden_surveys_are_silent() {
    let (_temp, mut h, workspace, item) = ready_harness();
    assert!(h.service.drain_notifications().is_empty());
    h.host.windows = vec![host_window(item, 3000.0)];
    h.engine
        .actions
        .push_back(Action::Effect(Effect::CreateWindows {
            workspace,
            items: vec![item],
            mode: OperationMode::Movable,
            topmost: false,
        }));
    h.effects();
    assert_eq!(h.engine.snapshot.offscreen_item_count, 1);
    assert_eq!(
        h.service.drain_notifications(),
        [RefBoardNotification::OffscreenItems { count: 1 }]
    );
    h.refresh_windows(true);
    assert!(h.service.drain_notifications().is_empty());
    h.command(Command::Hide);
    h.host.windows = vec![host_window(item, 3000.0)]; // ignored even if a host were stale
    h.refresh_windows(true);
    assert_eq!(h.engine.snapshot.offscreen_item_count, 0);
    assert_eq!(h.engine.snapshot.shown_item_count, 0);
    assert!(h.service.drain_notifications().is_empty());
}

#[test]
fn effects_show_switch_hide_persist_and_old_load_ticket_never_creates_windows() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(DB_NAME);
    let (a, b) = {
        let mut store = Store::open_at(&path).unwrap();
        let a = store.create_workspace("a").unwrap().id;
        let b = store.create_workspace("b").unwrap().id;
        store.set_display_state(DisplayState::Hidden(a)).unwrap();
        (a, b)
    };
    let mut h = Harness::new(path);
    h.command(Command::Show);
    let old_ticket = match h.engine.state.as_ref().unwrap().display() {
        RuntimeDisplayState::Shown {
            phase: ShownPhase::Loading(ticket),
            ..
        } => ticket,
        other => panic!("{other:?}"),
    };
    h.command(Command::Switch(b));
    h.command(Command::Hide);
    // The old actual store replies and a deliberately late reply both pass
    // through the same adapter/reducer boundary.
    h.engine.accept(
        Input::Store(
            StoreReply::Loaded {
                workspace: a,
                ticket: old_ticket,
            },
            Ok(Response::Items(Vec::new())),
        ),
        &h.service,
    );
    h.effects();
    for _ in 0..5 {
        h.reply();
    }
    assert_eq!(
        h.saved_summary().display_state.resolved(),
        DisplayState::Hidden(b)
    );
    assert_eq!(
        h.host.effects,
        vec![
            Effect::CloseAllItems,
            Effect::CloseAllItems,
            Effect::CloseAllItems
        ]
    );
    h.worker.shutdown_and_join();
}

#[test]
fn modal_menu_keys_direct_actions_and_shutdown_replay_one_transition_at_a_time() {
    for interrupt in [
        Command::MenuKey,
        Command::Direct(DirectHotkey::ToggleMode),
        Command::Shutdown,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let mut h = Harness::new(temp.path().join(DB_NAME));
        h.command(Command::MenuKey);
        assert!(matches!(
            h.engine.state.as_ref().unwrap().modal(),
            ModalState::Open { .. }
        ));
        h.command(Command::ToggleDisplay); // ordinary input is deferred
        h.command(interrupt.clone());
        assert!(matches!(
            h.engine.state.as_ref().unwrap().modal(),
            ModalState::Closing { .. }
        ));
        assert!(!h.engine.stop);
        assert_eq!(
            h.host
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::OpenMenu(_)))
                .count(),
            1
        );
        assert_eq!(
            h.host
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::CloseMenu(_)))
                .count(),
            1
        );
        h.engine.accept(
            Input::Event(Event::MenuClosed(MenuOwner::Hotkey)),
            &h.service,
        );
        h.effects();
        assert!(matches!(
            h.engine.state.as_ref().unwrap().modal(),
            ModalState::None
        ));
        match interrupt {
            Command::Direct(_) => assert_eq!(
                h.engine.state.as_ref().unwrap().mode(),
                OperationMode::ViewOnly
            ),
            Command::Shutdown => assert!(h.engine.stop),
            _ => assert!(!h.engine.stop),
        }
    }
}

#[test]
fn persistent_write_failure_notifies_once_and_unavailable_stops_session() {
    let service = RefBoardService::inert();
    let mut engine = Engine::new();
    engine.accept(
        Input::Store(
            StoreReply::Initial,
            Ok(Response::Summary(Summary {
                workspaces: Vec::new(),
                display_state: DisplayRestore::Stored(DisplayState::Empty),
                operation_mode: OperationMode::Movable,
            })),
        ),
        &service,
    );
    engine.accept(
        Input::Store(
            StoreReply::Saved,
            Err(WorkerError::Store(StoreError::Database("injected".into()))),
        ),
        &service,
    );
    engine.accept(
        Input::Store(StoreReply::Saved, Err(WorkerError::ChangesStopped)),
        &service,
    );
    assert_eq!(engine.snapshot.availability, Availability::ChangesStopped);
    assert_eq!(
        engine.state.as_ref().unwrap().changes(),
        ChangeState::Stopped
    );
    assert_eq!(
        engine
            .actions
            .iter()
            .filter(|action| {
                let mut action = *action;
                while let Action::WithNoticeSource(_, inner) = action {
                    action = inner.as_ref();
                }
                matches!(
                    action,
                    Action::Effect(Effect::Notify(Notification::ChangesStopped))
                )
            })
            .count(),
        1
    );
    engine.accept(
        Input::Store(StoreReply::Saved, Err(WorkerError::Unavailable)),
        &service,
    );
    assert!(engine.stop);
    assert_eq!(service.snapshot().availability, Availability::Unavailable);
}

#[test]
fn shutdown_after_add_and_drag_commit_keeps_both_writes() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(DB_NAME);
    let (ws, item) = {
        let mut store = Store::open_at(&path).unwrap();
        let ws = store.create_workspace("board").unwrap().id;
        store.set_display_state(DisplayState::Shown(ws)).unwrap();
        let AddItemResult::Added(item) = store
            .add_rgba_item(
                ws,
                image::RgbaImage::new(1, 1),
                "first".into(),
                &NewItem::default(),
                16,
            )
            .unwrap()
        else {
            panic!()
        };
        (ws, item.id)
    };
    let mut h = Harness::new(path.clone());
    h.reply(); // initial LoadItems
    let window = super::super::geometry::WindowGeometry {
        rect: super::super::geometry::Rect {
            x: 42.0,
            y: 17.0,
            width: 1.0,
            height: 1.0,
        },
        scale: 1.0,
    };
    let monitor = Monitor {
        device: "test".into(),
        work_rect: [0, 0, 1200, 900],
        dpi: 96,
    };
    h.command(Command::CommitPlacement {
        item,
        window,
        monitor,
    });
    submit(
        &h.service,
        Request::AddItem {
            workspace: ws,
            image: image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255])).into(),
            source_label: "second".into(),
            item: NewItem::default(),
            budget_bytes: 16,
        },
        StoreReply::Saved,
        None,
    );
    h.command(Command::Shutdown);
    h.worker.shutdown_and_join();
    let store = Store::open_at(&path).unwrap();
    let items = store.load_items(ws).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items.iter().find(|row| row.id == item).unwrap().placement.x,
        42
    );
}

#[test]
fn read_metadata_never_overwrites_a_newer_reducer_selection() {
    let service = RefBoardService::inert();
    let mut engine = Engine::new();
    let workspace = Workspace {
        id: WorkspaceId(1),
        name: "one".into(),
        topmost: false,
        sort_order: 0,
    };
    let summary = Summary {
        workspaces: vec![workspace],
        display_state: DisplayRestore::Stored(DisplayState::Hidden(WorkspaceId(1))),
        operation_mode: OperationMode::Movable,
    };
    engine.accept(
        Input::Store(StoreReply::Initial, Ok(Response::Summary(summary.clone()))),
        &service,
    );
    engine.accept(Input::Event(Event::Command(Command::Show)), &service);
    engine.accept(
        Input::Store(StoreReply::Properties, Ok(Response::Summary(summary))),
        &service,
    );
    assert!(matches!(
        engine.state.as_ref().unwrap().display(),
        RuntimeDisplayState::Shown { .. }
    ));
}

#[test]
fn menu_deferred_load_payload_and_created_metadata_survive_until_replay() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(DB_NAME);
    let ws = {
        let mut store = Store::open_at(&path).unwrap();
        let ws = store.create_workspace("initial").unwrap().id;
        store.set_display_state(DisplayState::Shown(ws)).unwrap();
        ws
    };
    let mut h = Harness::new(path);
    h.command(Command::MenuKey);
    h.reply(); // LoadItems is now reducer-deferred
    assert!(h.host.loads.is_empty());
    h.engine.accept(
        Input::Event(Event::MenuClosed(MenuOwner::Hotkey)),
        &h.service,
    );
    h.effects();
    assert_eq!(h.host.loads.len(), 1);
    assert_eq!(h.host.loads[0].0, ws);
    h.command(Command::CreateWorkspace("new name".into()));
    h.command(Command::MenuKey);
    h.reply();
    assert_eq!(h.engine.snapshot.workspaces.len(), 1);
    h.engine.accept(
        Input::Event(Event::MenuClosed(MenuOwner::Hotkey)),
        &h.service,
    );
    h.effects();
    assert_eq!(h.engine.snapshot.workspaces.len(), 2);
    assert_eq!(h.engine.snapshot.workspaces[1].name, "new name");
}
