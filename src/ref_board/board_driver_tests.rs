use super::*;
use crate::ref_board::{
    hotkey::Hotkeys,
    hotkey_runtime::{HOTKEY_MESSAGE, MENU_MESSAGE_CONTEXT, menu_hotkey_input},
    store::{DB_NAME, Store},
    store_worker::{StoreClient, StoreWorker},
};
use std::time::Duration;

fn wait_store(client: &StoreClient) {
    let (tx, rx) = mpsc::channel();
    client
        .send(Request::LoadSummary, tx, Box::new(|| {}))
        .unwrap();
    rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
}

#[derive(Clone, Copy)]
enum ScreenFailure {
    Monitors,
    Cursor,
}
struct FailingScreens {
    failure: ScreenFailure,
    calls: Rc<RefCell<Vec<&'static str>>>,
}
impl ScreenSource for FailingScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        self.calls.borrow_mut().push("monitors");
        if matches!(self.failure, ScreenFailure::Monitors) {
            Err("injected monitor enumeration failure".into())
        } else {
            Ok(vec![Monitor {
                device: "test".into(),
                work_rect: [0, 0, 1200, 900],
                dpi: 96,
            }])
        }
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        self.calls.borrow_mut().push("cursor");
        Err("injected cursor monitor failure".into())
    }
}

#[test]
fn arrangement_query_failures_notify_once_without_moving_saving_or_retrying() {
    for failure in [ScreenFailure::Monitors, ScreenFailure::Cursor] {
        for command in [ServiceCommand::RecallOffscreen, ServiceCommand::GatherAll] {
            let calls = Rc::new(RefCell::new(Vec::new()));
            let mut fixture = Fixture::with_screens(
                None,
                false,
                Box::new(FailingScreens {
                    failure,
                    calls: calls.clone(),
                }),
            );
            fixture.driver.service.drain_notifications();
            fixture.trace.effects.borrow_mut().clear();
            calls.borrow_mut().clear();
            let before = fixture
                .driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .clone();
            fixture.driver.service.send(command);
            fixture.driver.drive();
            assert_eq!(
                fixture.driver.service.drain_notifications(),
                [RefBoardNotification::PlacementFailed]
            );
            assert_eq!(
                fixture.driver.engine.borrow().state.as_ref().unwrap(),
                &before
            );
            assert!(fixture.trace.effects.borrow().is_empty());
            assert_eq!(
                fixture.driver.service.snapshot().availability,
                Availability::Available
            );
            assert!(!fixture.driver.stopped());
            assert_eq!(
                *calls.borrow(),
                if matches!(failure, ScreenFailure::Monitors) {
                    vec!["monitors"]
                } else {
                    vec!["monitors", "cursor"]
                }
            );
            fixture.driver.cleanup();
            fixture.worker.shutdown_and_join();
            let store = Store::open_at(&fixture.temp.path().join(DB_NAME)).unwrap();
            assert!(store.load_items(fixture.workspace).unwrap().is_empty());
            assert_eq!(
                store.load_summary().unwrap().display_state.resolved(),
                DisplayState::Shown(fixture.workspace)
            );
        }
    }
}

#[test]
fn menu_setup_failure_notifies_and_closes_modal_without_retry() {
    let mut fixture = Fixture::new(Some(Interrupt::MenuFailure), false);
    fixture.driver.hotkey(1);
    assert_eq!(
        fixture.driver.service.drain_notifications(),
        [RefBoardNotification::MenuFailed]
    );
    assert!(matches!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .modal(),
        ModalState::None
    ));
    assert_eq!(fixture.trace.opens.get(), 1);
    assert!(!fixture.driver.stopped());
    fixture.driver.cleanup();
    fixture.worker.shutdown_and_join();
}

#[derive(Default)]
struct Trace {
    borders: RefCell<Vec<(ItemId, bool)>>,
    effects: RefCell<Vec<Effect>>,
    registrations: RefCell<Vec<(bool, i32)>>,
    opens: Cell<usize>,
    ends: Cell<usize>,
    stops: Cell<usize>,
}
struct Host(Rc<Trace>);
impl ItemWindowHost for Host {
    fn effect(&mut self, effect: &Effect) {
        if let Effect::SetBorder { item, visible } = effect {
            self.0.borders.borrow_mut().push((*item, *visible));
            return;
        }
        self.0.effects.borrow_mut().push(effect.clone());
    }
}
struct Registrar(Rc<Trace>);
impl HotkeyRegistrar for Registrar {
    fn unregister(&mut self, id: i32) {
        self.0.registrations.borrow_mut().push((false, id));
    }
    fn register(&mut self, id: i32, modifiers: u32, _: u32) -> Result<(), u32> {
        assert_ne!(modifiers & 0x4000, 0);
        self.0.registrations.borrow_mut().push((true, id));
        Ok(())
    }
}
#[derive(Clone, Copy)]
enum Interrupt {
    MenuKey,
    DirectKey,
    Shutdown,
    WriteFailure,
    MenuFailure,
}
struct TestPlatform {
    trace: Rc<Trace>,
    interrupt: Cell<Option<Interrupt>>,
    store: StoreClient,
    workspace: WorkspaceId,
}
impl Platform for TestPlatform {
    fn start_capture_read(
        &self,
        job: crate::ref_board::capture_read::ReadJob,
        driver: &Rc<Driver>,
    ) {
        if job.completion.is_menu() {
            assert!(
                matches!(
                    driver.engine.borrow().state.as_ref().unwrap().modal(),
                    ModalState::Open { .. }
                ),
                "the admitted menu already owns deferred input during acquisition"
            );
        }
        job.finish(Ok(std::sync::Arc::new(
            crate::ref_board::capture_pixels::Desktop {
                outputs: vec![crate::ref_board::capture_pixels::Output {
                    rect: crate::ref_board::capture_pixels::CaptureRect {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                    bgra: vec![0, 0, 0, 255],
                }],
            },
        )));
    }

    fn show_menu(
        &self,
        _: &[MenuEntry],
        driver: &Rc<Driver>,
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String> {
        self.trace.opens.set(self.trace.opens.get() + 1);
        let Some(interrupt) = self.interrupt.take() else {
            return Ok(resolve(0));
        };
        if matches!(interrupt, Interrupt::MenuFailure) {
            return Err("injected menu/hook setup failure".into());
        }
        // This is called by the production execute(OpenMenu) path. Taking a
        // mutable borrow here fails if drive kept any reducer borrow across it.
        assert!(driver.engine.try_borrow_mut().is_ok());
        let before = driver.engine.borrow().state.as_ref().unwrap().display();
        assert!(driver.service.send(ServiceCommand::Hide));
        driver.drive(); // WAKE while TrackPopupMenu would be pumping messages
        assert_eq!(
            driver.engine.borrow().state.as_ref().unwrap().display(),
            before
        );
        assert!(matches!(
            driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Open { .. }
        ));

        if matches!(interrupt, Interrupt::WriteFailure) {
            // A persistent error must bypass the modal deferred-event queue.
            driver.service.enqueue(Input::Store(
                StoreReply::Saved,
                Err(WorkerError::Store(StoreError::Database("injected".into()))),
            ));
            driver.drive();
            assert_eq!(
                driver.engine.borrow().state.as_ref().unwrap().changes(),
                ChangeState::Stopped
            );
            assert!(
                driver
                    .service
                    .send(ServiceCommand::DeleteWorkspace(self.workspace))
            );
            driver.drive();
            assert!(
                driver
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .unwrap()
                    .workspaces()
                    .contains(&self.workspace)
            );
        } else {
            // Real worker callback -> service channel -> the same drive used by
            // the control HWND. It executes while the native menu is still open.
            submit(
                &driver.service,
                Request::RenameWorkspace {
                    workspace: self.workspace,
                    name: "during-menu".into(),
                },
                StoreReply::Saved,
                None,
            );
            submit(
                &driver.service,
                Request::LoadSummary,
                StoreReply::Properties,
                None,
            );
            submit(
                &driver.service,
                Request::LoadItems(self.workspace),
                StoreReply::Loaded {
                    workspace: self.workspace,
                    ticket: Ticket(0),
                },
                None,
            );
            wait_store(&self.store);
            driver.drive();
            assert_eq!(driver.service.snapshot().workspaces[0].name, "during-menu");
            assert!(matches!(
                driver.engine.borrow().state.as_ref().unwrap().modal(),
                ModalState::Open { .. }
            ));
            let modal = driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .modal()
                .clone();
            assert!(
                matches!(modal, ModalState::Open { deferred, .. } if deferred.iter().any(|event| matches!(event, Event::Loaded { ticket: Ticket(0), .. })))
            );
        }

        // Registration also uses production execute with a fake registrar.
        assert!(driver.service.send(ServiceCommand::ApplyHotkeys(Hotkeys {
            menu: "F15".parse().unwrap(),
            toggle_mode: "F14".parse().unwrap(),
            ..Hotkeys::default()
        })));
        driver.drive();
        match interrupt {
            Interrupt::MenuKey => filtered_hotkey(driver, 1),
            Interrupt::DirectKey | Interrupt::WriteFailure => filtered_hotkey(driver, 3),
            Interrupt::Shutdown => {
                driver
                    .service
                    .enqueue(Input::Event(Event::Command(Command::Shutdown)));
                driver.drive();
            }
            Interrupt::MenuFailure => unreachable!(),
        }
        assert!(matches!(
            driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Closing { .. }
        ));
        assert_eq!(self.trace.ends.get(), 1);
        assert!(!driver.stopped(), "Shutdown must wait for MenuClosed");
        assert_eq!(
            driver.engine.borrow().state.as_ref().unwrap().mode(),
            OperationMode::Movable
        );
        Ok(resolve(0)) // returning from the OS loop delivers the real MenuClosed path
    }
    fn end_menu(&self) {
        self.trace.ends.set(self.trace.ends.get() + 1);
    }
    fn stop(&self) {
        self.trace.stops.set(self.trace.stops.get() + 1);
    }
}

fn filtered_hotkey(driver: &Rc<Driver>, id: usize) {
    // The production hook uses this pure classifier then the same driver entry.
    // Keep the fake HWND local; no messages are posted to a real test window.
    let action = menu_hotkey_input(MENU_MESSAGE_CONTEXT, 42, 42, HOTKEY_MESSAGE, id).unwrap();
    driver.dispatch_hotkey(action);
}

struct Fixture {
    driver: Rc<Driver>,
    worker: StoreWorker,
    temp: tempfile::TempDir,
    workspace: WorkspaceId,
    trace: Rc<Trace>,
}
impl Fixture {
    fn new(interrupt: Option<Interrupt>, fail_writes: bool) -> Self {
        Self::with_screens(interrupt, fail_writes, Box::new(EmptyScreenSource))
    }
    fn with_screens(
        interrupt: Option<Interrupt>,
        fail_writes: bool,
        screens: Box<dyn ScreenSource>,
    ) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let (workspace, summary) = {
            let mut store = Store::open_at(&path).unwrap();
            let workspace = store.create_workspace("first").unwrap().id;
            store.create_workspace("second").unwrap();
            store
                .set_display_state(DisplayState::Shown(workspace))
                .unwrap();
            let summary = store.load_summary().unwrap();
            (workspace, summary)
        };
        if fail_writes {
            rusqlite::Connection::open(&path).unwrap().execute_batch("CREATE TRIGGER reject_rename BEFORE UPDATE OF name ON workspaces BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
        }
        let worker = StoreWorker::start_at(path).unwrap();
        let client = worker.client();
        let (service, receiver) = crate::ref_board::service::test_channel(client.clone());
        let trace = Rc::new(Trace::default());
        let driver = Driver::new(
            service.clone(),
            receiver,
            Box::new(Host(trace.clone())),
            screens,
            Box::new(Registrar(trace.clone())),
            Box::new(TestPlatform {
                trace: trace.clone(),
                interrupt: Cell::new(interrupt),
                store: client.clone(),
                workspace,
            }),
        );
        service.enqueue(Input::Store(
            StoreReply::Initial,
            Ok(Response::Summary(summary)),
        ));
        service.enqueue(Input::Service(ServiceCommand::ApplyHotkeys(Hotkeys {
            // Runtime defaults intentionally register nothing. Enable both
            // operations explicitly so modal suspension/restoration is covered.
            menu: "F14".parse().unwrap(),
            toggle_mode: "F13".parse().unwrap(),
            ..Hotkeys::default()
        })));
        driver.drive();
        wait_store(&client);
        driver.drive();
        assert!(matches!(
            driver.engine.borrow().state.as_ref().unwrap().display(),
            RuntimeDisplayState::Shown {
                phase: ShownPhase::Ready,
                ..
            }
        ));
        Self {
            driver,
            worker,
            temp,
            workspace,
            trace,
        }
    }
}

#[test]
fn production_driver_handles_modal_wake_store_hotkeys_and_shutdown_with_fake_os() {
    for interrupt in [
        Interrupt::MenuKey,
        Interrupt::DirectKey,
        Interrupt::Shutdown,
    ] {
        let mut fixture = Fixture::new(Some(interrupt), false);
        fixture.driver.hotkey(1);
        let state = fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .clone();
        assert!(matches!(state.modal(), ModalState::None));
        assert_eq!(fixture.trace.opens.get(), 1, "no nested menu or re-open");
        assert_eq!(
            fixture
                .trace
                .effects
                .borrow()
                .iter()
                .filter(|effect| matches!(effect, Effect::CreateWindows { .. }))
                .count(),
            1,
            "late store load cannot recreate windows"
        );
        assert_eq!(
            *fixture.trace.registrations.borrow(),
            [
                (true, 1),
                (true, 3),
                (false, 1),
                (false, 3),
                (true, 1),
                (true, 3)
            ]
        );
        if matches!(interrupt, Interrupt::Shutdown) {
            assert!(fixture.driver.stopped());
            assert_eq!(fixture.trace.stops.get(), 1);
        } else {
            assert_eq!(
                state.display(),
                RuntimeDisplayState::Hidden(fixture.workspace)
            );
            assert_eq!(
                state.mode(),
                if matches!(interrupt, Interrupt::DirectKey) {
                    OperationMode::ViewOnly
                } else {
                    OperationMode::Movable
                }
            );
            assert!(!fixture.driver.stopped());
        }
        fixture.driver.cleanup();
        fixture.worker.shutdown_and_join();
    }
}

#[test]
fn production_driver_applies_write_stop_inside_menu_before_deferred_commands() {
    let mut fixture = Fixture::new(Some(Interrupt::WriteFailure), false);
    fixture.driver.hotkey(1);
    assert_eq!(
        fixture.driver.service.snapshot().availability,
        Availability::ChangesStopped
    );
    let state = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(state.mode(), OperationMode::ViewOnly);
    assert_eq!(state.workspaces().len(), 2);
    assert_eq!(
        state.display(),
        RuntimeDisplayState::Hidden(fixture.workspace)
    );
    wait_store(&fixture.worker.client());
    let store = Store::open_at(&fixture.temp.path().join(DB_NAME)).unwrap();
    let summary = store.load_summary().unwrap();
    assert_eq!(summary.operation_mode, OperationMode::Movable);
    assert_eq!(
        summary.display_state.resolved(),
        DisplayState::Shown(fixture.workspace)
    );
    let notices = fixture.driver.service.drain_notifications();
    assert!(notices.contains(&RefBoardNotification::ChangesStopped));
    assert!(notices.contains(&RefBoardNotification::ViewOnly));
    assert!(notices.iter().all(|notice| matches!(
        notice,
        RefBoardNotification::ChangesStopped | RefBoardNotification::ViewOnly
    )));
    fixture.driver.cleanup();
    fixture.worker.shutdown_and_join();
}

#[test]
fn real_write_failure_rejects_new_mutations_and_allows_unsaved_runtime_operations() {
    let mut fixture = Fixture::new(None, true);
    fixture
        .driver
        .service
        .send(ServiceCommand::RenameWorkspace {
            workspace: fixture.workspace,
            name: "fails".into(),
        });
    fixture.driver.drive();
    wait_store(&fixture.worker.client());
    fixture.driver.drive();
    assert_eq!(
        fixture.driver.service.snapshot().availability,
        Availability::ChangesStopped
    );
    fixture.trace.effects.borrow_mut().clear();
    fixture.driver.service.drain_notifications();
    for command in [
        ServiceCommand::CreateWorkspace("new".into()),
        ServiceCommand::RenameWorkspace {
            workspace: fixture.workspace,
            name: "new".into(),
        },
        ServiceCommand::SetTopmost {
            workspace: fixture.workspace,
            topmost: false,
        },
        ServiceCommand::DeleteWorkspace(fixture.workspace),
        ServiceCommand::RecallOffscreen,
        ServiceCommand::GatherAll,
    ] {
        fixture.driver.service.send(command);
        fixture.driver.drive();
        assert_eq!(
            fixture.driver.service.drain_notifications(),
            [RefBoardNotification::ChangesStopped]
        );
    }
    assert!(fixture.trace.effects.borrow().is_empty());
    fixture.driver.hotkey(3);
    fixture.driver.service.send(ServiceCommand::Hide);
    fixture.driver.drive();
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .mode(),
        OperationMode::ViewOnly
    );
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .workspaces()
            .len(),
        2
    );
    fixture.driver.service.send(ServiceCommand::Show);
    fixture.driver.drive();
    wait_store(&fixture.worker.client());
    fixture.driver.drive();
    fixture.driver.cleanup();
    fixture.worker.shutdown_and_join();
    let store = Store::open_at(&fixture.temp.path().join(DB_NAME)).unwrap();
    let summary = store.load_summary().unwrap();
    assert_eq!(summary.workspaces.len(), 2);
    assert_eq!(summary.workspaces[0].name, "first");
    assert!(summary.workspaces[0].topmost);
    assert_eq!(summary.operation_mode, OperationMode::Movable);
    assert_eq!(
        summary.display_state.resolved(),
        DisplayState::Shown(fixture.workspace)
    );
}

#[test]
fn stopped_driver_rejects_image_admission_and_render_completion_without_stalling_ack() {
    use crate::{
        materializer::MaterializeSource,
        ref_board::prepare_worker::{
            EditedPlacementMaterial, PlacementMaterial, prepared_for_test,
        },
    };
    let mut fixture = Fixture::new(None, false);
    fixture
        .driver
        .service
        .enqueue(Input::Event(Event::ChangesStopped));
    fixture.driver.drive();
    fixture.driver.service.drain_notifications();
    let request = PlaceRequest {
        origin: None,
        id: fixture.driver.service.next_request_id(),
        source: PlaceSource::Main,
        position: PlacePosition::CursorMonitor(Monitor {
            device: "test".into(),
            work_rect: [0, 0, 1200, 900],
            dpi: 96,
        }),
    };
    let material = PlacementMaterial::Edited(EditedPlacementMaterial {
        source: MaterializeSource::File {
            path: "must-not-open.png".into(),
            image_page: true,
        },
        page_edits: None,
        pdf_render_long_edge: 1024,
        raw_brightness: crate::settings::Settings::default().raw_brightness,
        source_label: "test".into(),
    });
    fixture.driver.service.send(ServiceCommand::Place {
        request: request.clone(),
        material,
        budget_bytes: 4,
    });
    fixture.driver.drive();
    assert_eq!(
        fixture.driver.service.drain_notifications(),
        [RefBoardNotification::ChangesStopped]
    );
    // A new-generation token deliberately stays valid: reducer admission, not
    // token cancellation alone, must prevent a rendered raster being persisted.
    let (prepared, acknowledge) = prepared_for_test(
        &fixture.driver.service.0.preparation,
        AcceptedPlacement {
            request,
            workspace: fixture.workspace,
        },
    );
    fixture.driver.service.enqueue(Input::Prepared(prepared));
    fixture.driver.drive();
    assert_eq!(
        fixture.driver.service.drain_notifications(),
        [RefBoardNotification::ChangesStopped]
    );
    assert!(matches!(
        acknowledge.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    fixture.driver.cleanup();
    fixture.worker.shutdown_and_join();
    assert!(
        Store::open_at(&fixture.temp.path().join(DB_NAME))
            .unwrap()
            .load_items(fixture.workspace)
            .unwrap()
            .is_empty()
    );
}
