use super::super::{
    store::{DB_NAME, Store},
    store_worker::StoreWorker,
};
use super::*;
use std::time::Duration;

struct Harness {
    engine: Engine,
    host: RecordingItemWindowHost,
    service: RefBoardService,
    receiver: mpsc::Receiver<Input>,
    worker: StoreWorker,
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
        let input = self.receiver.recv_timeout(Duration::from_secs(10)).unwrap();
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
            match action {
                Action::Effect(effect) if execute_store_effect(&self.service, &effect) => {}
                Action::Effect(Effect::DispatchDeferred(events)) => {
                    self.engine.prepend_deferred(events)
                }
                Action::Effect(Effect::Notify(notice)) => {
                    self.service.notify(RefBoardNotification::Board(notice))
                }
                Action::Effect(Effect::CancelPreparation) => {
                    self.service.0.preparation.cancel(false)
                }
                Action::Effect(Effect::DrainStoreAndStop) => self.engine.stop = true,
                Action::Effect(effect) => self.host.effect(&effect),
                Action::Loaded(workspace, ticket, items) => {
                    self.host.loaded(workspace, ticket, &items)
                }
                Action::Prepared(result) => prepared(&self.service, result),
                Action::Store(request, kind) => submit(&self.service, request, kind, None),
                Action::Hotkeys(_) => unreachable!(),
            }
        }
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
fn fake_menu_loop_can_reenter_without_holding_engine_borrow() {
    use super::super::hotkey_runtime::{MenuEntry, MenuLoop, menu_entries, run_hotkey_menu};
    use std::cell::RefCell;
    struct FakeMenu<'a>(&'a RefCell<Harness>);
    impl MenuLoop for FakeMenu<'_> {
        fn show(&mut self, _: &[MenuEntry]) -> Result<u32, String> {
            let mut h = self.0.borrow_mut();
            h.command(Command::Direct(DirectHotkey::ToggleMode));
            assert!(matches!(
                h.engine.state.as_ref().unwrap().modal(),
                ModalState::Closing { .. }
            ));
            Ok(0)
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let h = RefCell::new(Harness::new(temp.path().join(DB_NAME)));
    h.borrow_mut().command(Command::MenuKey);
    let entries = menu_entries(&h.borrow().engine.snapshot);
    run_hotkey_menu(&mut FakeMenu(&h), &entries, |event| {
        let mut h = h.borrow_mut();
        let service = h.service.clone();
        h.engine.accept(Input::Event(event), &service);
        h.effects();
    });
    assert_eq!(
        h.borrow().engine.state.as_ref().unwrap().mode(),
        OperationMode::ViewOnly
    );
    assert!(matches!(
        h.borrow().engine.state.as_ref().unwrap().modal(),
        ModalState::None
    ));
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
        service.drain_notifications(),
        [RefBoardNotification::ChangesStopped]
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
        (ws, item)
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
            image: image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255])),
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
