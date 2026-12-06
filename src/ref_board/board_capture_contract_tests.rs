//! Production Driver -> fake native acquisition -> real prepare FIFO/store.
//! Every pixel and database here is disposable; no desktop or Pictures access.
use super::*;
use crate::ref_board::{
    board_menu::BoardMenuAction,
    capture_pixels::{CapturePoint, CaptureRect, Desktop, Output},
    capture_read::ReadJob,
    capture_state::Stage,
    image_history::{self, Config, Destination},
    prepare_worker::PrepareWorker,
};

#[derive(Clone, Copy, Debug)]
enum Entrance {
    DirectHotkey,
    NativeMenu,
    ToolsMenu,
}

struct CapturePlacementScreens(Monitor);
impl ScreenSource for CapturePlacementScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(vec![self.0.clone()])
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Ok(self.0.clone())
    }
}
fn capture_placement_fixture(monitor: Monitor) -> Fixture {
    Fixture::with_placement_and_screens(
        Placement {
            x: monitor.work_rect[0] + 10,
            y: monitor.work_rect[1] + 10,
            scale: 1.0,
            monitor_device: monitor.device.clone(),
            monitor_work_rect: monitor.work_rect,
            dpi: monitor.dpi,
        },
        Box::new(CapturePlacementScreens(monitor)),
    )
}

/// Reproduce NativeScreens' RECT edge rounding before monitor selection. The
/// two test work rectangles are also their full monitor bounds (no taskbar).
struct RoundingAdjacentScreens {
    monitors: [Monitor; 2],
    queries: Rc<RefCell<Vec<Rect>>>,
}
impl ScreenSource for RoundingAdjacentScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(self.monitors.to_vec())
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Ok(self.monitors[0].clone())
    }
    fn monitor_for(&mut self, window: geometry::WindowGeometry) -> Result<Monitor, String> {
        self.queries.borrow_mut().push(window.rect);
        let rect = Rect {
            x: window.rect.x.round(),
            y: window.rect.y.round(),
            width: (window.rect.x + window.rect.width).round() - window.rect.x.round(),
            height: (window.rect.y + window.rect.height).round() - window.rect.y.round(),
        };
        let overlap = |monitor: &Monitor| {
            let work = monitor.work_area();
            ((rect.x + rect.width).min(work.x + work.width) - rect.x.max(work.x)).max(0.0)
                * ((rect.y + rect.height).min(work.y + work.height) - rect.y.max(work.y)).max(0.0)
        };
        self.monitors
            .iter()
            .max_by(|a, b| overlap(a).total_cmp(&overlap(b)))
            .cloned()
            .ok_or_else(|| "missing adjacent monitor".into())
    }
}

fn boundary_capture_placement(
    monitors: [Monitor; 2],
    selection: CaptureRect,
    expected_position: (i32, i32),
) {
    let first = monitors[0].clone();
    let queries = Rc::new(RefCell::new(Vec::new()));
    let f = Fixture::with_placement_and_screens(
        Placement {
            x: first.work_rect[0] + 10,
            y: first.work_rect[1] + 10,
            scale: 1.0,
            monitor_device: first.device.clone(),
            monitor_work_rect: first.work_rect,
            dpi: first.dpi,
        },
        Box::new(RoundingAdjacentScreens {
            monitors,
            queries: queries.clone(),
        }),
    );
    assert!(
        f.driver
            .service
            .send(ServiceCommand::ApplyHistory(Config::Disabled))
    );
    let preparation = ExternalPreparation::install(&f);
    let mut desktop = pixels(selection.width, selection.height);
    Arc::get_mut(&mut desktop).unwrap().outputs[0].rect = selection;
    let request = show(&f, Entrance::ToolsMenu, desktop);
    queries.borrow_mut().clear();
    select(&f, request, selection);
    let accepted = preparation.wait(&f);
    let PlacePosition::Capture { rect, monitor } = accepted.request.position else {
        panic!("expected capture placement");
    };
    assert_eq!(
        monitor, first,
        "the selection must keep its monitor/DPI before offset and fitting"
    );
    let point_queries: Vec<_> = queries
        .borrow()
        .iter()
        .copied()
        .filter(|r| r.width == 1.0 && r.height == 1.0)
        .collect();
    assert_eq!(
        point_queries,
        vec![Rect {
            x: (f64::from(selection.x) + f64::from(selection.width) / 2.0).floor(),
            y: (f64::from(selection.y) + f64::from(selection.height) / 2.0).floor(),
            width: 1.0,
            height: 1.0,
        }]
    );
    let center = point_queries[0];
    assert!(center.x >= rect.x && center.x + 1.0 <= rect.x + rect.width);
    assert!(center.y >= rect.y && center.y + 1.0 <= rect.y + rect.height);
    let store = Store::open_at(&f.temp.path().join(DB_NAME)).unwrap();
    let row = store
        .load_items(f.workspace)
        .unwrap()
        .into_iter()
        .find(|row| row.id != f.item)
        .unwrap();
    let stored = store.load_image(row.image_hash).unwrap().unwrap();
    assert_eq!(
        (stored.meta.width, stored.meta.height),
        (selection.width, selection.height)
    );
    assert_eq!((row.placement.x, row.placement.y), expected_position);
    assert_eq!(row.placement.scale, 1.0);
    assert_eq!(row.placement.monitor_device, first.device);
    assert_eq!(row.placement.monitor_work_rect, first.work_rect);
    assert_eq!(row.placement.dpi, first.dpi);
    assert!(!f.driver.has_panicked());
}

#[test]
fn right_edge_one_pixel_capture_keeps_its_monitor_with_adjacent_mixed_dpi_screens() {
    for left in [0, -3840] {
        for (dpi, neighbor_dpi, offset) in [(96, 144, 20), (144, 96, 30)] {
            let edge = left + 3840;
            boundary_capture_placement(
                [
                    Monitor {
                        device: "left".into(),
                        work_rect: [left, 0, edge, 2160],
                        dpi,
                    },
                    Monitor {
                        device: "right".into(),
                        work_rect: [edge, 0, edge + 1920, 2160],
                        dpi: neighbor_dpi,
                    },
                ],
                CaptureRect {
                    x: edge - 1,
                    y: 100,
                    width: 1,
                    height: 41,
                },
                (edge - 1, 100 + offset),
            );
        }
    }
}

#[test]
fn bottom_edge_one_pixel_capture_keeps_its_monitor_with_adjacent_mixed_dpi_screens() {
    for top in [0, -2160] {
        for (dpi, neighbor_dpi, offset) in [(96, 144, 20), (144, 96, 30)] {
            let edge = top + 2160;
            boundary_capture_placement(
                [
                    Monitor {
                        device: "upper".into(),
                        work_rect: [0, top, 3840, edge],
                        dpi,
                    },
                    Monitor {
                        device: "lower".into(),
                        work_rect: [0, edge, 3840, edge + 1200],
                        dpi: neighbor_dpi,
                    },
                ],
                CaptureRect {
                    x: 100,
                    y: edge - 1,
                    width: 41,
                    height: 1,
                },
                (100 + offset, edge - 1),
            );
        }
    }
}

fn pixels(width: u32, height: u32) -> Arc<Desktop> {
    Arc::new(Desktop {
        outputs: vec![Output {
            rect: CaptureRect {
                x: -9000,
                y: -10,
                width,
                height,
            },
            bgra: (0..height)
                .flat_map(|y| (0..width).flat_map(move |x| [x as u8, y as u8, 90, 255]))
                .collect(),
        }],
    })
}

fn capture_request(f: &Fixture) -> Option<RequestId> {
    f.driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .capture_request()
}

fn issue(f: &Fixture, entrance: Entrance) {
    f.trace.capture_test.set(true);
    match entrance {
        Entrance::DirectHotkey => f.driver.dispatch_hotkey(HotkeyAction::CaptureRegion),
        Entrance::ToolsMenu => {
            let command = BoardMenuAction::CaptureRegion.service_command().unwrap();
            assert!(f.driver.service.send(command));
            f.driver.drive();
        }
        Entrance::NativeMenu => {
            *f.trace.menu.borrow_mut() = Some(Box::new(|entries, _| {
                entries
                    .iter()
                    .find(|entry| entry.command() == Some(&Command::CaptureRegion))
                    .expect("capture is selectable from native menu")
                    .id
            }));
            f.command(Command::MenuKey);
        }
    }
    assert!(!f.driver.has_panicked());
}

fn start(f: &Fixture, entrance: Entrance) -> ReadJob {
    issue(f, entrance);
    // Empty-board capture first creates its destination on the real store.
    f.settle();
    f.trace
        .capture_jobs
        .borrow_mut()
        .pop()
        .expect("one native acquisition")
}

fn show(f: &Fixture, entrance: Entrance, desktop: Arc<Desktop>) -> RequestId {
    let job = start(f, entrance);
    let read_request = job.completion.id;
    assert_eq!(
        job.completion.is_menu(),
        matches!(entrance, Entrance::NativeMenu)
    );
    assert!(f.trace.capture_shown.borrow().is_empty());
    assert!(job.finish(Ok(desktop)));
    assert!(
        f.trace.capture_shown.borrow().is_empty(),
        "worker only enqueues"
    );
    f.driver.drive();
    // A selected native-menu snapshot creates the empty destination only now.
    f.settle();
    // A menu read belongs to the menu; selecting Capture reserves a new item
    // request and adopts those pixels without another physical acquisition.
    let request = capture_request(f).expect("capture selection is active");
    if !matches!(entrance, Entrance::NativeMenu) {
        assert_eq!(request, read_request);
    }
    assert!(f.trace.capture_jobs.borrow().is_empty());
    assert_eq!(f.trace.capture_shown.borrow().last().unwrap().0, request);
    assert!(matches!(
        f.driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .capture_session()
            .unwrap()
            .stage,
        Stage::Selecting { .. }
    ));
    request
}

fn select(f: &Fixture, request: RequestId, rect: CaptureRect) {
    f.driver.dispatch_event(Event::CaptureDown {
        request,
        output: 0,
        point: CapturePoint {
            x: rect.x,
            y: rect.y,
        },
    });
    f.driver.dispatch_event(Event::CaptureUp {
        request,
        point: CapturePoint {
            x: rect.right() as i32,
            y: rect.bottom() as i32,
        },
    });
}

struct SavedHistory {
    request: image_history::Request,
    path: std::path::PathBuf,
    original: std::sync::Weak<image::RgbaImage>,
}

fn install_history(f: &Fixture) -> (ExternalPreparation, mpsc::Receiver<SavedHistory>) {
    let service = f.driver.service.clone();
    let (send, delivered) = mpsc::channel();
    let (saved, history) = mpsc::channel();
    let worker = PrepareWorker::start_with_history(
        service.0.preparation.clone(),
        PrepareWorker::default_renderer(None),
        move |result| {
            let placement = result.placement.clone();
            service.enqueue(Input::Prepared(result));
            send.send(placement).unwrap();
        },
        // All callers enable an Explicit destination under Fixture::temp. This
        // executes the production saver on the prepare FIFO, never Shell/Pictures.
        Box::new(move |job| {
            let request = job.request.clone();
            let original = Arc::downgrade(&job.pixels);
            let path = image_history::save(job).unwrap();
            saved
                .send(SavedHistory {
                    request,
                    path,
                    original,
                })
                .unwrap();
        }),
    )
    .unwrap();
    assert!(
        f.driver
            .service
            .replace_prepare_worker_for_test(Some(worker))
            .is_none()
    );
    (
        ExternalPreparation {
            driver: f.driver.clone(),
            delivered,
        },
        history,
    )
}

#[test]
fn all_three_capture_entrances_use_the_real_prepare_and_store_with_offset_large_selection() {
    for entrance in [
        Entrance::DirectHotkey,
        Entrance::NativeMenu,
        Entrance::ToolsMenu,
    ] {
        let monitor = Monitor {
            device: "capture-wide".into(),
            work_rect: [-9000, -10, 1000, 890],
            dpi: 144,
        };
        let f = capture_placement_fixture(monitor.clone());
        let (preparation, history) = install_history(&f);
        let root = f.temp.path().join("history-at-confirmation");
        let unused = f.temp.path().join("history-after-confirmation");
        let request = show(&f, entrance, pixels(8195, 4));
        // Capture's history policy is frozen at confirmation, after acquisition.
        f.driver
            .service
            .send(ServiceCommand::ApplyHistory(Config::Enabled(
                Destination::Explicit(root.clone()),
            )));
        f.driver
            .service
            .set_history_time_for_test(mimageviewer_capture_file::CaptureTimestamp {
                month: "2026-12".into(),
                stamp: "20261206-123456-789".into(),
            });
        let rect = CaptureRect {
            x: -8999,
            y: -9,
            width: 8193,
            height: 2,
        };
        select(&f, request, rect);
        f.driver
            .service
            .send(ServiceCommand::ApplyHistory(Config::Enabled(
                Destination::Explicit(unused.clone()),
            )));
        let accepted = preparation.wait(&f);
        assert_eq!(accepted.workspace, f.workspace, "{entrance:?}");
        assert_eq!(accepted.request.source, PlaceSource::Capture);
        let PlacePosition::Capture {
            rect: exact,
            monitor: accepted_monitor,
        } = accepted.request.position
        else {
            panic!("capture placement must retain its original selection metadata");
        };
        assert_eq!(
            exact,
            Rect {
                x: -8999.0,
                y: -9.0,
                width: 8193.0,
                height: 2.0
            }
        );
        assert_eq!(
            accepted_monitor, monitor,
            "driver resolves the selection center monitor"
        );
        let history_file = history.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(history_file.request.kind, image_history::Kind::Capture);
        assert_eq!(
            history_file.request.destination,
            Destination::Explicit(root.clone())
        );
        assert_eq!(history_file.request.timestamp.stamp, "20261206-123456-789");
        assert_eq!(
            history_file.path,
            root.join("2026-12/20261206-123456-789-capture.png")
        );
        let png = image::open(&history_file.path).unwrap().into_rgba8();
        assert_eq!(png.dimensions(), (8193, 2));
        assert_eq!(png.get_pixel(0, 0).0, [90, 1, 1, 255]);
        assert_eq!(png.get_pixel(8192, 1).0, [90, 2, 1, 255]);
        let store = Store::open_at(&f.temp.path().join(DB_NAME)).unwrap();
        let row = store
            .load_items(f.workspace)
            .unwrap()
            .into_iter()
            .find(|row| row.id != f.item)
            .unwrap();
        let stored = store.load_image(row.image_hash).unwrap().unwrap();
        assert_eq!((stored.meta.width, stored.meta.height), (8192, 2));
        assert_eq!((row.placement.x, row.placement.y), (-8969, 21));
        assert!((row.placement.scale * 8192.0 - 8193.0).abs() < 1e-8);
        assert!(
            std::sync::Weak::ptr_eq(
                f.trace.original_rasters.lock().unwrap().last().unwrap(),
                &history_file.original,
            ),
            "history and real store share the original selected RGBA"
        );
        assert!(history_file.original.upgrade().is_none());
        assert_eq!(capture_request(&f), None);
        assert!(
            f.trace
                .capture_shown
                .borrow()
                .last()
                .unwrap()
                .1
                .upgrade()
                .is_none()
        );
        assert!(root.exists() && !unused.exists());
        f.command(Command::Duplicate(row.id));
        f.settle();
        assert!(
            history.try_recv().is_err(),
            "Duplicate never saves capture history"
        );
    }
}

#[test]
fn capture_placement_staggers_fits_and_preserves_physical_size_on_dpi_and_negative_monitors() {
    let cases = [
        (
            [0, 0, 400, 300],
            96,
            CaptureRect {
                x: 30,
                y: 40,
                width: 80,
                height: 40,
            },
            Rect {
                x: 50.0,
                y: 60.0,
                width: 80.0,
                height: 40.0,
            },
            1.0,
            80,
        ),
        (
            [0, 0, 400, 300],
            96,
            CaptureRect {
                x: 310,
                y: 250,
                width: 80,
                height: 40,
            },
            Rect {
                x: 320.0,
                y: 260.0,
                width: 80.0,
                height: 40.0,
            },
            1.0,
            80,
        ),
        (
            [0, 0, 400, 300],
            96,
            CaptureRect {
                x: 0,
                y: 0,
                width: 600,
                height: 360,
            },
            Rect {
                x: 0.0,
                y: 20.0,
                width: 400.0,
                height: 240.0,
            },
            2.0 / 3.0,
            600,
        ),
        (
            [-600, -400, 0, 0],
            96,
            CaptureRect {
                x: -500,
                y: -300,
                width: 100,
                height: 80,
            },
            Rect {
                x: -480.0,
                y: -280.0,
                width: 100.0,
                height: 80.0,
            },
            1.0,
            100,
        ),
        (
            [-600, -400, 0, 0],
            144,
            CaptureRect {
                x: -500,
                y: -300,
                width: 100,
                height: 80,
            },
            Rect {
                x: -470.0,
                y: -270.0,
                width: 100.0,
                height: 80.0,
            },
            1.0,
            100,
        ),
        (
            [0, 0, 1200, 900],
            144,
            CaptureRect {
                x: 0,
                y: 0,
                width: 8193,
                height: 2,
            },
            Rect {
                x: 0.0,
                y: 30.0,
                width: 1200.0,
                height: 2.0 * 1200.0 / 8192.0,
            },
            1200.0 / 8192.0,
            8192,
        ),
    ];
    for (work, dpi, selection, expected, scale, saved_width) in cases {
        let monitor = Monitor {
            device: format!("capture-{dpi}-{}", work[0]),
            work_rect: work,
            dpi,
        };
        let f = capture_placement_fixture(monitor.clone());
        assert!(
            f.driver
                .service
                .send(ServiceCommand::ApplyHistory(Config::Disabled))
        );
        f.driver.drive();
        let preparation = ExternalPreparation::install(&f);
        let mut desktop = pixels(selection.width, selection.height);
        Arc::get_mut(&mut desktop).unwrap().outputs[0].rect = selection;
        let request = show(&f, Entrance::ToolsMenu, desktop);
        select(&f, request, selection);
        let accepted = preparation.wait(&f);
        assert!(
            matches!(accepted.request.position,PlacePosition::Capture { monitor: ref current,.. } if current==&monitor)
        );
        let store = Store::open_at(&f.temp.path().join(DB_NAME)).unwrap();
        let row = store
            .load_items(f.workspace)
            .unwrap()
            .into_iter()
            .find(|row| row.id != f.item)
            .unwrap();
        let stored = store.load_image(row.image_hash).unwrap().unwrap();
        assert_eq!(
            (stored.meta.width, stored.meta.height),
            (saved_width, selection.height)
        );
        assert_eq!(
            (row.placement.x, row.placement.y),
            (expected.x as i32, expected.y as i32)
        );
        assert!((row.placement.scale - scale).abs() < 1e-12);
        assert!((f64::from(stored.meta.width) * row.placement.scale - expected.width).abs() < 1e-8);
        assert!(
            (f64::from(stored.meta.height) * row.placement.scale - expected.height).abs() < 1e-8
        );
        assert_eq!(row.placement.monitor_device, monitor.device);
        assert_eq!(row.placement.monitor_work_rect, monitor.work_rect);
        assert_eq!(row.placement.dpi, monitor.dpi);
        assert_eq!(capture_request(&f), None);
        assert!(!f.driver.has_panicked());
    }
}

#[test]
fn native_menu_waits_for_the_acquired_frame_and_discards_unused_pixels_on_exit() {
    for choice in 0..4 {
        let f = Fixture::new();
        f.trace.capture_test.set(true);
        if choice >= 2 {
            f.driver.service.register_main_window(MainWindowTarget {
                hwnd: 1,
                placement: crate::tray::new_placement_slot(),
                context: egui::Context::default(),
            });
        }
        let perf = crate::ref_board::board_perf::TestSession::new();
        *f.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
            if choice >= 2 {
                let kind = if choice == 2 {
                    OpenMain::Manager
                } else {
                    OpenMain::Settings
                };
                entries.iter().find(|entry| matches!(entry.action,
                    crate::ref_board::hotkey_runtime::MenuAction::OpenMain(selected) if selected == kind
                )).expect("requested main window choice").id
            } else if choice == 1 {
                entries
                    .iter()
                    .find(|entry| entry.command() == Some(&Command::ToggleMode))
                    .expect("another native menu command")
                    .id
            } else {
                0
            }
        }));
        f.command(Command::MenuKey);
        assert!(
            f.trace.menu_owners.borrow().is_empty(),
            "menu cannot appear before capture"
        );
        let job = f.trace.capture_jobs.borrow_mut().pop().unwrap();
        assert!(job.completion.is_menu());
        assert!(
            job.completion.started.is_some(),
            "perf retains acquire-to-menu start"
        );
        let desktop = pixels(4, 3);
        let weak = Arc::downgrade(&desktop);
        // A physical worker may still be unwinding after publishing completion.
        // Keep this ReadJob (and its permit) alive through the complete menu.
        assert!(job.completion.finish(Ok(desktop)));
        assert!(f.trace.menu_owners.borrow().is_empty());
        f.driver.drive();
        assert_eq!(f.trace.menu_owners.borrow().len(), 1);
        assert!(f.trace.capture_shown.borrow().is_empty());
        assert!(
            weak.upgrade().is_none(),
            "menu/FIFO/deferred retain no unused snapshot"
        );
        assert_eq!(capture_request(&f), None);
        assert!(f.trace.capture_jobs.borrow().is_empty());
        if choice >= 2 {
            assert_eq!(
                f.driver.service.take_open_main_request(),
                Some(if choice == 2 {
                    OpenMain::Manager
                } else {
                    OpenMain::Settings
                })
            );
        }
        drop(job);
        drop(perf);
    }
}

#[test]
fn selection_rejects_new_input_without_replaying_it_after_cancel() {
    let f = Fixture::new();
    let desktop = pixels(4, 3);
    let weak = Arc::downgrade(&desktop);
    let request = show(&f, Entrance::DirectHotkey, desktop);
    let reads = f.trace.clipboard_reads.get();
    paste_key(&f);
    f.command(Command::CaptureRegion);
    f.command(Command::Hide);
    f.command(Command::Switch(f.other));
    f.command(Command::MenuKey);
    assert_eq!(capture_request(&f), Some(request));
    assert_eq!(f.trace.clipboard_reads.get(), reads);
    assert!(f.trace.capture_jobs.borrow().is_empty());
    assert!(f.trace.menu_owners.borrow().is_empty());
    f.driver.dispatch_event(Event::CaptureCancel(request));
    f.settle();
    assert_eq!(capture_request(&f), None);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        f.driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .display()
            .selected(),
        Some(f.workspace)
    );
    assert_eq!(
        f.trace.windows.borrow().len(),
        1,
        "rejected inputs never replay"
    );
}

#[test]
fn canceled_acquisition_keeps_physical_permit_and_late_reply_cannot_restore_selection() {
    let f = Fixture::new();
    let old = start(&f, Entrance::DirectHotkey);
    let old_request = old.completion.id;
    f.driver
        .dispatch_event(Event::ExternalCommand(Command::Hide));
    f.driver
        .dispatch_event(Event::ExternalCommand(Command::Show));
    f.settle();
    assert_eq!(capture_request(&f), None);
    f.command(Command::CaptureRegion);
    assert!(
        f.trace.capture_jobs.borrow().is_empty(),
        "cancellation does not free physical permit"
    );
    assert_eq!(capture_request(&f), None);
    f.driver.service.drain_notifications();
    let desktop = pixels(4, 3);
    let weak = Arc::downgrade(&desktop);
    assert!(!old.finish(Ok(desktop)));
    f.driver.drive();
    assert!(weak.upgrade().is_none());
    assert!(f.trace.capture_shown.borrow().is_empty());
    assert!(
        f.driver.service.drain_notifications().is_empty(),
        "stale read is silent"
    );
    let next = start(&f, Entrance::DirectHotkey);
    assert_ne!(next.completion.id, old_request);
    next.finish(Err("fake acquisition failure".into()));
    f.driver.drive();
    assert_eq!(capture_request(&f), None);
}

#[test]
fn paste_and_capture_share_admission_and_retirement_drops_late_pixels() {
    {
        let f = Fixture::new();
        f.trace.capture_test.set(true);
        let clipboard = delayed_read(&f);
        let paste = paste_request(&f);
        f.command(Command::CaptureRegion);
        assert!(f.trace.capture_jobs.borrow().is_empty());
        assert_eq!(paste_request(&f), paste);
        assert_eq!(capture_request(&f), None);
        clipboard.finish(Err("fake clipboard failure".into()));
        f.driver.drive();
        assert_eq!(paste_request(&f), None);
    }
    {
        let f = Fixture::new();
        let job = start(&f, Entrance::DirectHotkey);
        f.driver.service.retire();
        let desktop = pixels(4, 3);
        let weak = Arc::downgrade(&desktop);
        assert!(!job.finish(Ok(desktop)));
        f.driver.drive();
        assert!(weak.upgrade().is_none());
        assert!(f.trace.capture_shown.borrow().is_empty());
        assert!(!f.driver.has_panicked());
    }
}

#[test]
fn external_switch_cancels_selecting_snapshot_and_stale_coordinates_are_ignored() {
    let f = Fixture::new();
    let desktop = pixels(4, 3);
    let weak = Arc::downgrade(&desktop);
    let request = show(&f, Entrance::DirectHotkey, desktop);
    f.driver
        .dispatch_event(Event::ExternalCommand(Command::Switch(f.other)));
    f.settle();
    assert_eq!(capture_request(&f), None);
    assert!(weak.upgrade().is_none());
    select(
        &f,
        request,
        CaptureRect {
            x: -8999,
            y: -9,
            width: 2,
            height: 1,
        },
    );
    f.settle();
    let store = Store::open_at(&f.temp.path().join(DB_NAME)).unwrap();
    assert_eq!(store.load_items(f.workspace).unwrap().len(), 1);
    assert!(store.load_items(f.other).unwrap().is_empty());
}

#[derive(Clone, Copy, Debug)]
enum Admission {
    Empty,
    Hidden,
    ViewOnly,
    ChangesStopped,
}

#[test]
fn capture_admission_table_is_shared_by_hotkey_native_menu_and_tools() {
    for entrance in [
        Entrance::DirectHotkey,
        Entrance::NativeMenu,
        Entrance::ToolsMenu,
    ] {
        for admission in [
            Admission::Empty,
            Admission::Hidden,
            Admission::ViewOnly,
            Admission::ChangesStopped,
        ] {
            let f = Fixture::new();
            match admission {
                Admission::Empty => {
                    f.command(Command::DeleteWorkspace(f.other));
                    f.command(Command::DeleteWorkspace(f.workspace));
                    f.settle();
                    assert_eq!(
                        f.driver.engine.borrow().state.as_ref().unwrap().display(),
                        RuntimeDisplayState::Empty
                    );
                }
                Admission::Hidden => {
                    f.command(Command::Hide);
                    f.settle();
                }
                Admission::ViewOnly => f.command(Command::SetMode(OperationMode::ViewOnly)),
                Admission::ChangesStopped => f.driver.dispatch_event(Event::ChangesStopped),
            }
            let preparation = ExternalPreparation::install(&f);
            if matches!(admission, Admission::ChangesStopped) {
                issue(&f, entrance);
                if matches!(entrance, Entrance::NativeMenu) {
                    // Native menu still prefetches its snapshot on every open,
                    // but this shared admission table disables Capture itself.
                    *f.trace.menu.borrow_mut() = Some(Box::new(|entries, _| {
                        assert!(
                            !entries
                                .iter()
                                .any(|entry| entry.command() == Some(&Command::CaptureRegion))
                        );
                        0
                    }));
                    let job = f.trace.capture_jobs.borrow_mut().pop().unwrap();
                    job.finish(Ok(pixels(4, 3)));
                    f.driver.drive();
                }
                assert!(f.trace.capture_jobs.borrow().is_empty());
                assert!(f.trace.capture_shown.borrow().is_empty());
                assert_eq!(capture_request(&f), None);
                assert!(preparation.delivered.try_recv().is_err());
                assert_eq!(
                    Store::open_at(&f.temp.path().join(DB_NAME))
                        .unwrap()
                        .load_items(f.workspace)
                        .unwrap()
                        .len(),
                    1
                );
                continue;
            }
            let request = show(&f, entrance, pixels(4, 3));
            let selected = f
                .driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .display()
                .selected()
                .unwrap();
            if matches!(admission, Admission::Empty) {
                assert_ne!(selected, f.workspace);
                assert_ne!(selected, f.other);
                let summary = Store::open_at(&f.temp.path().join(DB_NAME))
                    .unwrap()
                    .load_summary()
                    .unwrap();
                assert_eq!(
                    summary.workspaces.len(),
                    1,
                    "empty capture creates exactly one destination"
                );
                assert_eq!(summary.workspaces[0].id, selected);
            } else {
                assert_eq!(selected, f.workspace);
            }
            select(
                &f,
                request,
                CaptureRect {
                    x: -8999,
                    y: -9,
                    width: 2,
                    height: 1,
                },
            );
            let accepted = preparation.wait(&f);
            assert_eq!(accepted.workspace, selected, "{entrance:?}/{admission:?}");
            let rows = Store::open_at(&f.temp.path().join(DB_NAME))
                .unwrap()
                .load_items(selected)
                .unwrap();
            assert_eq!(
                rows.len(),
                if matches!(admission, Admission::Empty) {
                    1
                } else {
                    2
                }
            );
            assert_eq!(capture_request(&f), None);
            if matches!(admission, Admission::ViewOnly) {
                assert_eq!(
                    f.driver.engine.borrow().state.as_ref().unwrap().mode(),
                    OperationMode::ViewOnly
                );
            }
        }
    }
}

#[test]
fn zero_size_capture_selection_and_acquisition_failure_never_add_or_save() {
    for entrance in [
        Entrance::DirectHotkey,
        Entrance::NativeMenu,
        Entrance::ToolsMenu,
    ] {
        for fail_acquire in [false, true] {
            let f = Fixture::new();
            let (preparation, saved) = install_history(&f);
            let root = f.temp.path().join("must-not-be-created");
            f.driver
                .service
                .send(ServiceCommand::ApplyHistory(Config::Enabled(
                    Destination::Explicit(root.clone()),
                )));
            let job = start(&f, entrance);
            if fail_acquire {
                if matches!(entrance, Entrance::NativeMenu) {
                    *f.trace.menu.borrow_mut() = Some(Box::new(|entries, _| {
                        assert!(
                            !entries
                                .iter()
                                .any(|entry| entry.command() == Some(&Command::CaptureRegion))
                        );
                        0
                    }));
                }
                job.finish(Err("fake acquisition failure".into()));
                f.driver.drive();
            } else {
                job.finish(Ok(pixels(4, 3)));
                f.driver.drive();
                let request = capture_request(&f).unwrap();
                let point = CapturePoint { x: -8999, y: -9 };
                f.driver.dispatch_event(Event::CaptureDown {
                    request,
                    output: 0,
                    point,
                });
                f.driver.dispatch_event(Event::CaptureUp { request, point });
            }
            f.settle();
            assert_eq!(capture_request(&f), None);
            assert!(preparation.delivered.try_recv().is_err());
            assert!(saved.try_recv().is_err());
            assert!(!root.exists());
            assert_eq!(
                Store::open_at(&f.temp.path().join(DB_NAME))
                    .unwrap()
                    .load_items(f.workspace)
                    .unwrap()
                    .len(),
                1
            );
            assert!(
                f.trace
                    .capture_shown
                    .borrow()
                    .iter()
                    .all(|(_, weak)| weak.upgrade().is_none())
            );
        }
    }
}

#[test]
fn external_hide_and_switch_during_menu_acquisition_or_selection_drop_the_snapshot() {
    for switch in [false, true] {
        for selecting in [false, true] {
            let f = Fixture::new();
            let control = if switch {
                Command::Switch(f.other)
            } else {
                Command::Hide
            };
            let desktop = pixels(4, 3);
            let weak = Arc::downgrade(&desktop);
            let job = if selecting {
                show(&f, Entrance::NativeMenu, desktop);
                None
            } else {
                Some((start(&f, Entrance::NativeMenu), desktop))
            };
            f.driver.dispatch_event(Event::ExternalCommand(control));
            if let Some((job, desktop)) = job {
                assert_eq!(
                    f.driver.engine.borrow().state.as_ref().unwrap().modal(),
                    &ModalState::None,
                    "an unshown menu closes without waiting for its ReadJob"
                );
                let display = f.driver.engine.borrow().state.as_ref().unwrap().display();
                if switch {
                    assert_eq!(display.selected(), Some(f.other));
                } else {
                    assert_eq!(display, RuntimeDisplayState::Hidden(f.workspace));
                }
                assert!(f.driver.capture_reads.acquire().is_none());
                job.finish(Ok(desktop));
                f.driver.drive();
                assert!(f.trace.menu_owners.borrow().is_empty());
            }
            f.settle();
            assert_eq!(capture_request(&f), None);
            assert!(weak.upgrade().is_none());
            let display = f.driver.engine.borrow().state.as_ref().unwrap().display();
            if switch {
                assert_eq!(display.selected(), Some(f.other));
            } else {
                assert_eq!(display, RuntimeDisplayState::Hidden(f.workspace));
            }
            let store = Store::open_at(&f.temp.path().join(DB_NAME)).unwrap();
            assert_eq!(store.load_items(f.workspace).unwrap().len(), 1);
            assert!(store.load_items(f.other).unwrap().is_empty());
        }
    }
}

#[test]
fn hidden_board_is_not_shown_until_the_first_frame_is_owned() {
    let f = Fixture::new();
    f.command(Command::Hide);
    f.settle();
    let job = start(&f, Entrance::DirectHotkey);
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().display(),
        RuntimeDisplayState::Hidden(f.workspace)
    );
    assert!(f.trace.windows.borrow().is_empty());
    assert!(f.trace.capture_shown.borrow().is_empty());
    job.finish(Ok(pixels(4, 3)));
    f.driver.drive();
    f.settle();
    assert!(matches!(
        f.driver.engine.borrow().state.as_ref().unwrap().display(),
        RuntimeDisplayState::Shown { .. }
    ));
    assert_eq!(f.trace.capture_shown.borrow().len(), 1);
    let id = capture_request(&f).unwrap();
    f.driver.dispatch_event(Event::CaptureCancel(id));
}

#[test]
fn display_changes_before_menu_display_inside_menu_and_during_selection_invalidate_capture() {
    for stage in 0..3 {
        let f = Fixture::new();
        if stage == 2 {
            show(&f, Entrance::NativeMenu, pixels(4, 3));
            f.driver.display_changed();
            f.settle();
        } else {
            let job = start(&f, Entrance::NativeMenu);
            if stage == 0 {
                f.driver.display_changed();
            } else {
                *f.trace.menu.borrow_mut() = Some(Box::new(|entries, driver| {
                    let id = entries
                        .iter()
                        .find(|e| e.command() == Some(&Command::CaptureRegion))
                        .unwrap()
                        .id;
                    driver.display_changed();
                    id
                }));
            }
            let desktop = pixels(4, 3);
            let weak = Arc::downgrade(&desktop);
            job.finish(Ok(desktop));
            f.driver.drive();
            f.settle();
            assert!(weak.upgrade().is_none());
        }
        assert_eq!(capture_request(&f), None);
        assert!(f.driver.engine.borrow().capture_seeds.is_empty());
        assert_eq!(
            Store::open_at(&f.temp.path().join(DB_NAME))
                .unwrap()
                .load_items(f.workspace)
                .unwrap()
                .len(),
            1
        );
    }
}

#[test]
fn accepted_main_placement_store_reply_progresses_during_capture_selection() {
    let f = Fixture::new();
    let preparation = ExternalPreparation::install(&f);
    let path = f.temp.path().join("already-accepted.bmp");
    write_drop_bmp(&path);
    let gate = StoreAddGate::arm(&f);
    f.driver.service.send(ServiceCommand::Place {
        request: PlaceRequest {
            id: f.driver.service.next_request_id(),
            source: PlaceSource::Main,
            position: PlacePosition::CursorMonitor(primary()),
            origin: None,
        },
        material: PlacementMaterial::file(path),
        budget_bytes: 1_000_000,
    });
    f.driver.drive();
    preparation
        .delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    f.driver.drive();
    gate.wait();
    issue(&f, Entrance::DirectHotkey);
    let job = f.trace.capture_jobs.borrow_mut().pop().unwrap();
    job.finish(Ok(pixels(4, 3)));
    f.driver.drive();
    let request = capture_request(&f).unwrap();
    assert_eq!(f.trace.capture_shown.borrow().len(), 1);
    drop(gate);
    f.settle();
    assert_eq!(
        f.trace.windows.borrow().len(),
        2,
        "accepted Added is not rejected or deferred by CaptureSelect"
    );
    assert_eq!(capture_request(&f), Some(request));
    f.driver.dispatch_event(Event::CaptureCancel(request));
}

#[test]
fn capture_select_hides_feedback_and_native_failure_notifies_once_but_stale_failure_is_silent() {
    let f = Fixture::new();
    f.trace.record_notices.set(true);
    f.trace.notice_visible.set(true);
    let job = start(&f, Entrance::DirectHotkey);
    assert!(f.trace.capture_feedback_hidden.get());
    assert!(!f.trace.notice_visible.get());
    let id = job.completion.id;
    f.driver.service.notify_from(
        RefBoardNotification::Board(Notification::InputRejected),
        NoticeSource::Board,
    );
    f.driver.drive();
    assert!(
        !f.trace.notice_visible.get(),
        "new notices do not cover CaptureSelect"
    );
    job.finish(Ok(pixels(4, 3)));
    f.driver.drive();
    f.driver.service.drain_notifications();
    f.driver.dispatch_event(Event::CaptureFailed {
        request: id,
        error: "injected overlay failure".into(),
    });
    assert_eq!(capture_request(&f), None);
    assert!(f.trace.notice_visible.get());
    assert_eq!(
        f.driver
            .service
            .drain_notifications()
            .iter()
            .filter(|n| matches!(n, RefBoardNotification::PreparationFailed(_)))
            .count(),
        1
    );
    f.driver.dispatch_event(Event::CaptureFailed {
        request: id,
        error: "stale duplicate failure".into(),
    });
    assert!(f.driver.service.drain_notifications().is_empty());
}

#[test]
fn capture_worker_spawn_failure_or_panic_finishes_once_and_allows_the_next_request() {
    for panic_read in [false, true] {
        let f = Fixture::new();
        let job = start(&f, Entrance::DirectHotkey);
        if panic_read {
            job.run(|_| panic!("injected acquisition panic"));
        } else {
            job.spawn_with(|body| {
                drop(body);
                Err(std::io::Error::other("injected spawn failure"))
            });
        }
        f.driver.drive();
        assert_eq!(capture_request(&f), None);
        assert_eq!(
            f.driver
                .service
                .drain_notifications()
                .iter()
                .filter(|n| matches!(n, RefBoardNotification::PreparationFailed(_)))
                .count(),
            1
        );
        let next = start(&f, Entrance::DirectHotkey);
        let id = next.completion.id;
        next.finish(Ok(pixels(4, 3)));
        f.driver.drive();
        assert_eq!(capture_request(&f), Some(id));
        assert_eq!(f.trace.capture_shown.borrow().len(), 1);
        f.driver.dispatch_event(Event::CaptureCancel(id));
    }
}

#[test]
fn confirmed_capture_placement_and_store_reply_continue_when_memo_edit_opens_before_delivery() {
    let f = Fixture::new();
    let preparation = ExternalPreparation::install(&f);
    let id = show(&f, Entrance::DirectHotkey, pixels(4, 3));
    f.driver.dispatch_event(Event::CaptureDown {
        request: id,
        output: 0,
        point: CapturePoint { x: -8999, y: -9 },
    });
    // Commit selection without executing effects, then adopt another edit.
    // This exercises an accepted Capture Place reaching a rejecting Memo modal.
    f.driver.accept(Input::Event(Event::CaptureUp {
        request: id,
        point: CapturePoint { x: -8997, y: -8 },
    }));
    f.driver
        .accept(Input::Event(Event::Command(Command::EditMemo(f.item))));
    let edit = f
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .memo_edit()
        .unwrap();
    f.driver.drive();
    preparation.wait(&f);
    assert_eq!(f.trace.windows.borrow().len(), 2);
    assert_eq!(capture_request(&f), None);
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().memo_edit(),
        Some(edit)
    );
    f.driver.dispatch_event(Event::MemoFinished {
        session: edit.session,
        text: None,
    });
}

#[test]
fn capture_acquisition_failure_preserves_tools_or_board_notice_source_across_worker_reply() {
    for entrance in [
        Entrance::DirectHotkey,
        Entrance::NativeMenu,
        Entrance::ToolsMenu,
    ] {
        let f = Fixture::new();
        let job = start(&f, entrance);
        if matches!(entrance, Entrance::NativeMenu) {
            *f.trace.menu.borrow_mut() = Some(Box::new(|_, _| 0));
        }
        job.finish(Err("injected acquisition failure".into()));
        f.driver.drive();
        let notices = f.driver.service.drain_notices();
        let notices: Vec<_> = notices
            .iter()
            .filter(|n| matches!(n.notice, RefBoardNotification::PreparationFailed(_)))
            .collect();
        assert_eq!(notices.len(), 1);
        assert_eq!(
            notices[0].source,
            if matches!(entrance, Entrance::ToolsMenu) {
                NoticeSource::MainWindow
            } else {
                NoticeSource::Board
            }
        );
    }
}

/// The real overlay WndProc uses these same two translations and only posts;
/// pumping the Driver here represents its later control-window wakeup.
fn overlay_pointer_message(
    f: &Fixture,
    request: RequestId,
    message: u32,
    point: CapturePoint,
) -> bool {
    let Some(input) = crate::ref_board::capture_input::pointer_message(message) else {
        return false;
    };
    let step = {
        let mut owners = f.trace.capture_inputs.borrow_mut();
        let Some((_, lifetime)) = owners.iter_mut().find(|(id, _)| *id == request) else {
            return true;
        };
        let step = input.step(*lifetime);
        *lifetime = step.lifetime;
        step
    };
    if step.dispatch {
        if let Some(fact) = input.fact(0, point) {
            f.driver
                .post_event(crate::ref_board::capture_input::event(request, fact));
        }
    }
    if step.completed {
        f.driver.post_capture_input_finished(request);
    }
    true
}

#[test]
fn right_cancel_message_translation_keeps_overlays_through_down_and_destroys_after_up() {
    use crate::ref_board::capture_input::{RIGHT_DOWN, RIGHT_UP};
    let f = Fixture::new();
    let desktop = pixels(4, 3);
    let weak = Arc::downgrade(&desktop);
    let request = show(&f, Entrance::DirectHotkey, desktop);
    let ends = f.trace.capture_ends.get();
    let point = CapturePoint { x: -8999, y: -9 };
    assert!(overlay_pointer_message(&f, request, RIGHT_DOWN, point));
    f.driver.drive();
    assert_eq!(capture_request(&f), Some(request));
    assert_eq!(f.trace.capture_ends.get(), ends);
    assert!(
        weak.upgrade().is_some(),
        "DOWN cannot destroy the overlay/desktop owner"
    );
    assert!(overlay_pointer_message(&f, request, RIGHT_UP, point));
    assert_eq!(
        f.trace.capture_ends.get(),
        ends,
        "WndProc only posts after consuming UP"
    );
    f.driver.drive();
    assert_eq!(capture_request(&f), None);
    assert_eq!(f.trace.capture_ends.get(), ends + 1);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        Store::open_at(&f.temp.path().join(DB_NAME))
            .unwrap()
            .load_items(f.workspace)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn left_confirm_and_zero_area_message_translation_keep_overlays_until_up() {
    use crate::ref_board::capture_input::{LEFT_DOWN, LEFT_UP};
    for empty in [false, true] {
        let f = Fixture::new();
        let preparation = ExternalPreparation::install(&f);
        let request = show(&f, Entrance::DirectHotkey, pixels(4, 3));
        let ends = f.trace.capture_ends.get();
        let down = CapturePoint { x: -8999, y: -9 };
        assert!(overlay_pointer_message(&f, request, LEFT_DOWN, down));
        f.driver.drive();
        assert_eq!(f.trace.capture_ends.get(), ends);
        assert!(
            f.driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .capture_session()
                .is_some()
        );
        assert!(preparation.delivered.try_recv().is_err());
        let up = if empty {
            down
        } else {
            CapturePoint { x: -8997, y: -8 }
        };
        assert!(overlay_pointer_message(&f, request, LEFT_UP, up));
        assert_eq!(f.trace.capture_ends.get(), ends);
        f.driver.drive();
        assert_eq!(f.trace.capture_ends.get(), ends + 1);
        if empty {
            assert!(preparation.delivered.try_recv().is_err());
        } else {
            preparation.wait(&f);
        }
        assert_eq!(capture_request(&f), None);
        assert_eq!(
            Store::open_at(&f.temp.path().join(DB_NAME))
                .unwrap()
                .load_items(f.workspace)
                .unwrap()
                .len(),
            if empty { 1 } else { 2 }
        );
    }
}

#[test]
fn prefetch_wait_keeps_menu_open_defers_input_and_applies_write_stop_immediately() {
    for stop in [false, true] {
        let f = Fixture::new();
        f.trace.capture_test.set(true);
        f.command(Command::MenuKey);
        let job = f.trace.capture_jobs.borrow_mut().pop().unwrap();
        assert!(matches!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Open { .. }
        ));
        assert!(f.trace.menu_owners.borrow().is_empty());
        f.command(Command::SetMode(OperationMode::ViewOnly));
        assert_eq!(
            f.driver.engine.borrow().state.as_ref().unwrap().mode(),
            OperationMode::Movable
        );
        assert!(
            matches!(f.driver.engine.borrow().state.as_ref().unwrap().modal(), ModalState::Open { deferred, .. } if deferred.iter().any(|e| matches!(e.unsourced(), Event::Command(Command::SetMode(OperationMode::ViewOnly)))))
        );
        if stop {
            f.driver.service.enqueue(Input::Store(
                StoreReply::Saved,
                Err(crate::ref_board::store_worker::WorkerError::Store(
                    crate::ref_board::store::StoreError::Database(
                        "injected during prefetch".into(),
                    ),
                )),
            ));
            f.driver.drive();
            assert_eq!(
                f.driver.engine.borrow().state.as_ref().unwrap().changes(),
                ChangeState::Stopped
            );
            assert!(matches!(
                f.driver.engine.borrow().state.as_ref().unwrap().modal(),
                ModalState::Open { .. }
            ));
        }
        let desktop = pixels(4, 3);
        let weak = Arc::downgrade(&desktop);
        job.finish(Ok(desktop));
        f.driver.drive();
        assert_eq!(
            f.driver.engine.borrow().state.as_ref().unwrap().mode(),
            OperationMode::ViewOnly
        );
        assert_eq!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            &ModalState::None
        );
        assert_eq!(f.trace.menu_owners.borrow().len(), if stop { 0 } else { 1 });
        assert!(weak.upgrade().is_none());
        assert!(f.trace.capture_shown.borrow().is_empty());
    }
}

#[test]
fn prefetch_menu_key_closes_immediately_and_replays_deferred_input_while_read_job_lives() {
    let f = Fixture::new();
    let job = start(&f, Entrance::NativeMenu);
    f.command(Command::SetMode(OperationMode::ViewOnly));
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().mode(),
        OperationMode::Movable
    );
    let ends = f.trace.menu_ends.get();
    f.command(Command::MenuKey);
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().modal(),
        &ModalState::None
    );
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().mode(),
        OperationMode::ViewOnly
    );
    assert_eq!(
        f.trace.menu_ends.get(),
        ends,
        "there is no native menu to end"
    );
    assert!(f.driver.capture_reads.acquire().is_none());
    f.driver.service.drain_notifications();
    let desktop = pixels(4, 3);
    let weak = Arc::downgrade(&desktop);
    job.finish(Ok(desktop));
    f.driver.drive();
    assert!(weak.upgrade().is_none());
    assert!(f.driver.service.drain_notifications().is_empty());
    assert!(f.trace.menu_owners.borrow().is_empty());
    assert!(f.trace.capture_shown.borrow().is_empty());
    assert!(!f.driver.has_panicked());
}

#[test]
fn prefetch_shutdown_stops_immediately_while_read_job_keeps_its_physical_permit() {
    let f = Fixture::new();
    let job = start(&f, Entrance::NativeMenu);
    f.command(Command::Shutdown);
    assert!(
        f.driver.stopped(),
        "shutdown cannot depend on native acquisition completion"
    );
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().modal(),
        &ModalState::None
    );
    assert!(f.driver.capture_reads.acquire().is_none());
    assert!(f.trace.menu_owners.borrow().is_empty());
    let desktop = pixels(4, 3);
    let weak = Arc::downgrade(&desktop);
    job.finish(Ok(desktop));
    assert!(weak.upgrade().is_none());
    assert!(f.driver.capture_reads.acquire().is_some());
    assert!(!f.driver.has_panicked());
}

#[test]
fn canceled_prefetch_success_or_invalid_terminal_cannot_close_a_newer_busy_native_menu() {
    for invalidated in [false, true] {
        let f = Fixture::new();
        let job = start(&f, Entrance::NativeMenu);
        f.command(Command::MenuKey);
        if invalidated {
            f.driver.service.0.preparation.cancel(false);
        }
        let desktop = pixels(4, 3);
        let weak = Arc::downgrade(&desktop);
        let trace = f.trace.clone();
        *f.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
            assert!(
                entries
                    .iter()
                    .all(|entry| entry.command() != Some(&Command::CaptureRegion))
            );
            assert!(
                driver.capture_reads.acquire().is_none(),
                "old ReadJob still owns the permit"
            );
            assert!(matches!(
                driver.engine.borrow().state.as_ref().unwrap().modal(),
                ModalState::Open { .. }
            ));
            let ends = trace.menu_ends.get();
            driver.service.drain_notifications();
            assert!(
                job.completion.ensure_current().is_err(),
                "old menu lifetime must not revive in the new session"
            );
            job.finish(Ok(desktop));
            driver.drive();
            assert!(weak.upgrade().is_none());
            assert!(matches!(
                driver.engine.borrow().state.as_ref().unwrap().modal(),
                ModalState::Open { .. }
            ));
            assert_eq!(driver.menu_owner(), Some(MenuOwner::Hotkey));
            assert_eq!(trace.menu_ends.get(), ends);
            assert!(driver.service.drain_notifications().is_empty());
            assert!(trace.capture_shown.borrow().is_empty());
            0
        }));
        f.command(Command::MenuKey);
        assert_eq!(f.trace.menu_owners.borrow().len(), 1);
        assert_eq!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            &ModalState::None
        );
        assert!(
            f.trace.capture_jobs.borrow().is_empty(),
            "busy read does not start another worker"
        );
        f.command(Command::MenuKey);
        let next = f
            .trace
            .capture_jobs
            .borrow_mut()
            .pop()
            .expect("old worker released its permit");
        f.command(Command::MenuKey);
        next.finish(Err("late canceled request".into()));
        f.driver.drive();
        assert_eq!(f.trace.menu_owners.borrow().len(), 1);
        assert!(f.driver.service.drain_notifications().is_empty());
        assert_eq!(
            Store::open_at(&f.temp.path().join(DB_NAME))
                .unwrap()
                .load_items(f.workspace)
                .unwrap()
                .len(),
            1
        );
        assert!(!f.driver.has_panicked());
    }
}

#[path = "capture_lifetime_contract_tests.rs"]
mod lifetimes;

// Substitute only AcquireNextFrame/its clock. ReadJob supplies the production
// request predicate to the very same wait loop used by capture_acquire.
#[derive(Clone, Copy)]
enum CancelWaitReply {
    EmptyFrame,
    ImageFrame,
    Timeout,
}
struct CancelWaitFrame(Rc<Cell<usize>>);
impl Drop for CancelWaitFrame {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}
struct CancelWaitSource<'a> {
    cancel: Option<Box<dyn FnOnce() + 'a>>,
    reply: CancelWaitReply,
    waits: Rc<Cell<usize>>,
    releases: Rc<Cell<usize>>,
}
impl crate::ref_board::capture_frame_wait::Source for CancelWaitSource<'_> {
    type Frame = CancelWaitFrame;
    fn elapsed(&mut self) -> Duration {
        Duration::from_millis(1)
    }
    fn acquire(
        &mut self,
        _: u32,
    ) -> Result<crate::ref_board::capture_frame_wait::Acquisition<Self::Frame>, String> {
        use crate::ref_board::capture_frame_wait::Acquisition;
        self.waits.set(self.waits.get() + 1);
        self.cancel
            .take()
            .expect("must not acquire again after request cancellation")();
        Ok(match self.reply {
            CancelWaitReply::Timeout => Acquisition::Timeout,
            CancelWaitReply::EmptyFrame | CancelWaitReply::ImageFrame => Acquisition::Frame {
                last_present_time: if matches!(self.reply, CancelWaitReply::ImageFrame) {
                    1
                } else {
                    0
                },
                frame: CancelWaitFrame(self.releases.clone()),
            },
        })
    }
    fn release(&mut self, frame: Self::Frame) -> Result<(), String> {
        drop(frame);
        Ok(())
    }
}

fn canceled_production_wait(
    f: &Fixture,
    job: ReadJob,
    reply: CancelWaitReply,
    cancel: impl FnOnce(),
) {
    use crate::ref_board::capture_frame_wait::{WaitStats, wait_for_desktop};
    let token = job.completion.token.clone();
    let waits = Rc::new(Cell::new(0));
    let releases = Rc::new(Cell::new(0));
    let permit_still_held = Cell::new(false);
    let outputs_started = Cell::new(0);
    let readbacks = Cell::new(0);
    let error = RefCell::new(None);
    let mut source = CancelWaitSource {
        cancel: Some(Box::new(|| {
            cancel();
            permit_still_held.set(f.driver.capture_reads.acquire().is_none());
        })),
        reply,
        waits: waits.clone(),
        releases: releases.clone(),
    };
    let mut stats = WaitStats::default();
    job.run(|current| {
        // Two outputs, so cancellation must also prevent starting output two.
        for _ in 0..2 {
            outputs_started.set(outputs_started.get() + 1);
            match wait_for_desktop(&mut source, &mut stats, current) {
                Ok(frame) => {
                    readbacks.set(readbacks.get() + 1);
                    drop(frame);
                }
                Err(failure) => {
                    *error.borrow_mut() = Some(failure.clone());
                    return Err(failure);
                }
            }
        }
        Ok(pixels(4, 3))
    });
    // Assertions are outside ReadJob's catch_unwind, so a failed assertion or
    // unexpected extra acquisition cannot be mistaken for a successful test.
    assert_eq!(
        error.borrow().as_deref(),
        Some("capture request invalidated")
    );
    assert_eq!(waits.get(), 1);
    assert_eq!(outputs_started.get(), 1);
    assert_eq!(readbacks.get(), 0);
    assert_eq!(
        releases.get(),
        usize::from(!matches!(reply, CancelWaitReply::Timeout))
    );
    assert!(permit_still_held.get());
    assert!(f.driver.capture_reads.acquire().is_some());
    assert!(
        token.ensure_current().is_ok(),
        "request cancellation must not cancel other preparation"
    );
    f.driver.drive();
    assert!(f.driver.service.drain_notifications().is_empty());
    assert!(!f.driver.has_panicked());
}

#[test]
fn direct_capture_hide_cancels_the_production_frame_wait_without_invalidating_the_preparation_generation()
 {
    for entrance in [Entrance::DirectHotkey, Entrance::ToolsMenu] {
        for reply in [
            CancelWaitReply::EmptyFrame,
            CancelWaitReply::ImageFrame,
            CancelWaitReply::Timeout,
        ] {
            let f = Fixture::new();
            let job = start(&f, entrance);
            f.driver.service.drain_notifications();
            canceled_production_wait(&f, job, reply, || {
                f.driver
                    .dispatch_event(Event::ExternalCommand(Command::Hide));
            });
            assert_eq!(capture_request(&f), None);
        }
    }
}

#[test]
fn menu_key_hide_and_switch_cancel_the_production_frame_wait_without_releasing_its_permit_early() {
    #[derive(Clone, Copy)]
    enum Exit {
        MenuKey,
        Hide,
        Switch,
    }
    for exit in [Exit::MenuKey, Exit::Hide, Exit::Switch] {
        for reply in [
            CancelWaitReply::EmptyFrame,
            CancelWaitReply::ImageFrame,
            CancelWaitReply::Timeout,
        ] {
            let f = Fixture::new();
            let job = start(&f, Entrance::NativeMenu);
            f.driver.service.drain_notifications();
            let command = match exit {
                Exit::MenuKey => Command::MenuKey,
                Exit::Hide => Command::Hide,
                Exit::Switch => Command::Switch(f.other),
            };
            canceled_production_wait(&f, job, reply, || {
                if matches!(command, Command::MenuKey) {
                    f.command(command);
                } else {
                    f.driver.dispatch_event(Event::ExternalCommand(command));
                }
            });
            assert_eq!(
                f.driver.engine.borrow().state.as_ref().unwrap().modal(),
                &ModalState::None
            );
            assert!(f.trace.menu_owners.borrow().is_empty());
        }
    }
}
