//! P2b-0 contracts exercised through the production driver with no native UI.
#[path = "board_draw_contract_tests.rs"]
mod drawing;
#[path = "board_grip_contract_tests.rs"]
mod grips;
#[path = "board_history_contract_tests.rs"]
mod histories;
#[path = "board_marks_contract_tests.rs"]
mod marks;
#[path = "board_memo_contract_tests.rs"]
mod memos;
use super::*;
use crate::ref_board::{
    display_materials::{DisplayKey, MaterialStatus},
    draw_batch::{self, DirtyItems, Frame, Target},
    geometry::{self, Point, Rect},
    item_window::{WindowModel, WindowOp},
    model::Rotation90,
    store::{AddItemResult, DB_NAME, Store},
    store_worker::{StoreClient, StoreWorker},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering as AtomicOrdering},
    },
    time::Duration,
};

pub(super) fn border_fixture_for_test() -> (RefBoardService, impl Fn() -> Vec<Frame>) {
    let f = Fixture::new();
    f.trace.draw_events.borrow_mut().clear();
    let service = f.driver.service.clone();
    (service, move || {
        f.settle();
        let events = std::mem::take(&mut *f.trace.draw_events.borrow_mut());
        events
            .into_iter()
            .filter_map(|event| match event {
                DrawEvent::Draw(frame) => Some(frame),
                _ => None,
            })
            .collect()
    })
}

#[test]
fn permanent_border_changes_redraw_each_item_once_without_mutating_the_reducer() {
    let f = Fixture::new();
    f.command(Command::Duplicate(f.item));
    f.settle();
    f.command(Command::SetMode(OperationMode::ViewOnly));
    f.settle();
    let before = f.driver.engine.borrow().state.clone();
    let saved = f.saved();
    f.trace.draw_events.borrow_mut().clear();
    assert!(f.driver.service.send(ServiceCommand::ApplyBorder(false)));
    assert!(f.driver.service.send(ServiceCommand::ApplyBorder(false)));
    f.driver.drive();
    assert_eq!(f.driver.engine.borrow().state, before);
    assert_eq!(f.saved(), saved);
    let events = f.trace.draw_events.borrow();
    let frames: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            DrawEvent::Draw(frame) => Some(frame),
            _ => None,
        })
        .collect();
    assert_eq!(frames.len(), 2);
    assert_ne!(frames[0].item, frames[1].item);
    assert!(frames.iter().all(|frame| !frame.permanent_border));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, DrawEvent::Commit))
            .count(),
        1
    );
    drop(events);
    f.command(Command::Hide);
    f.trace.draw_events.borrow_mut().clear();
    assert!(f.driver.service.send(ServiceCommand::ApplyBorder(true)));
    f.driver.drive();
    assert!(f.trace.draw_events.borrow().is_empty());
    f.command(Command::Show);
    f.settle();
    assert!(
        f.trace
            .draw_events
            .borrow()
            .iter()
            .any(|event| matches!(event,DrawEvent::Draw(frame) if frame.permanent_border))
    );
    f.command(Command::SetMode(OperationMode::Movable));
    f.key(ItemKey::C, false);
    f.settle();
    let cropping = f.driver.engine.borrow().state.clone();
    assert!(matches!(f.gesture(), Gesture::Cropping { .. }));
    assert!(f.driver.service.send(ServiceCommand::ApplyBorder(false)));
    f.driver.drive();
    assert_eq!(
        f.driver.engine.borrow().state,
        cropping,
        "presentation changes preserve crop editing"
    );
    f.key(ItemKey::Escape, false);
    f.settle();
}

type EffectCallback = Box<dyn FnOnce(&Rc<Driver>)>;

fn translated_pointer(fixture: &Fixture, message: u32, point: Point, ctrl: bool) {
    let mut input = crate::ref_board::item_input::InputState::default();
    let wparam = if ctrl { 8 } else { 0 };
    for command in input
        .commands(
            fixture.item,
            crate::ref_board::item_input::Message {
                id: message,
                wparam,
                point,
                modifiers: crate::ref_board::item_input::mouse_modifiers(wparam),
            },
        )
        .unwrap()
    {
        fixture.command(command);
    }
}

#[test]
fn ctrl_edge_input_driver_latches_modifiers_and_commits_crop_with_placement() {
    use crate::ref_board::item_input::*;
    for (ctrl, inside) in [(true, false), (false, false), (true, true)] {
        let fixture = Fixture::new();
        let original = fixture.shown();
        let point = Point {
            x: if inside { 140.0 } else { 100.0 },
            y: 120.0,
        };
        translated_pointer(&fixture, LEFT_DOWN, point, ctrl);
        fixture.settle(); // Raise is a real asynchronous store request.
        assert!(match fixture.gesture() {
            Gesture::Resizing(_, ResizeKind::Crop { .. }) => ctrl && !inside,
            Gesture::Resizing(_, ResizeKind::Normal) => !ctrl && !inside,
            Gesture::Moving(_) => inside,
            _ => false,
        });
        translated_pointer(
            &fixture,
            MOUSE_MOVE,
            Point {
                x: point.x + 10.0,
                y: point.y,
            },
            !ctrl,
        );
        let changed = fixture.shown();
        let during = fixture.saved();
        assert_eq!(during.view, original.view, "no view save during drag");
        assert_eq!(
            during.placement, original.placement,
            "no placement save during drag"
        );
        assert_eq!(changed.view.crop != original.view.crop, ctrl && !inside);
        if ctrl && !inside {
            assert_eq!(changed.window.scale, original.window.scale);
        }
        translated_pointer(&fixture, LEFT_UP, point, !ctrl);
        let saved = fixture.saved();
        let final_item = fixture.shown();
        assert_eq!(saved.view, final_item.view);
        assert_eq!(
            saved.placement,
            final_item.monitor.placement(final_item.window)
        );
    }
}

#[test]
fn ctrl_edge_driver_cancel_exits_restore_crop_window_monitor_and_capture_ownership() {
    use crate::ref_board::item_input::*;
    for exit in 0..8 {
        let fixture = Fixture::new();
        let original = fixture.shown();
        let saved = fixture.saved();
        let anchor = Point { x: 100.0, y: 120.0 };
        translated_pointer(&fixture, LEFT_DOWN, anchor, true);
        fixture.settle();
        let token = fixture.token();
        translated_pointer(&fixture, MOUSE_MOVE, Point { x: 115.0, y: 120.0 }, false);
        assert_ne!(fixture.shown().view.crop, original.view.crop);
        fixture.driver.dispatch_event(Event::CaptureLost {
            token: CaptureToken(token.0 + 100),
        });
        assert_eq!(fixture.token(), token, "stale token does not cancel");
        fixture.command(Command::RemoveItem(fixture.item));
        assert!(
            matches!(
                fixture.gesture(),
                Gesture::Resizing(_, ResizeKind::Crop { .. })
            ),
            "individual delete remains rejected during drag"
        );
        fixture.trace.effects.borrow_mut().clear();
        match exit {
            0 => fixture.key(ItemKey::Escape, false),
            1 => fixture.driver.dispatch_event(Event::CaptureLost { token }),
            2 => fixture.command(Command::SetMode(OperationMode::ViewOnly)),
            3 => fixture.command(Command::Hide),
            4 => fixture.command(Command::Switch(fixture.other)),
            5 => fixture.command(Command::DeleteWorkspace(fixture.workspace)),
            6 => fixture.command(Command::Shutdown),
            _ => fixture.command(Command::CancelGesture),
        }
        assert!(fixture.trace.effects.borrow().contains(&Effect::SetWindow {
            item: fixture.item,
            window: original.window
        }));
        assert!(fixture.trace.effects.borrow().contains(&Effect::ApplyView {
            item: fixture.item,
            view: original.view.clone()
        }));
        if exit == 1 {
            assert!(
                !fixture
                    .trace
                    .effects
                    .borrow()
                    .contains(&Effect::ReleaseCapture)
            );
        }
        if matches!(exit, 0 | 1 | 2 | 7) {
            assert_eq!(fixture.shown().window, original.window);
            assert_eq!(fixture.shown().monitor, original.monitor);
            assert_eq!(fixture.shown().view, original.view);
            let after = fixture.saved();
            assert_eq!(after.view, saved.view);
            assert_eq!(after.placement, saved.placement);
        }
        assert!(!fixture.driver.has_panicked());
    }
}

#[test]
fn ctrl_edge_click_without_motion_preserves_existing_tiny_crop_and_plain_drag_escape_works() {
    use crate::ref_board::item_input::*;
    let fixture = Fixture::new();
    fixture.command(Command::SetView {
        item: fixture.item,
        view: ItemView {
            crop: NormRect {
                left: 0.25,
                top: 0.25,
                right: 0.250001,
                bottom: 0.250001,
            },
            ..Default::default()
        },
    });
    let original = fixture.shown();
    let before = fixture.saved();
    let point = Point {
        x: original.window.rect.x,
        y: original.window.rect.y,
    };
    translated_pointer(&fixture, LEFT_DOWN, point, true);
    fixture.settle();
    translated_pointer(&fixture, LEFT_UP, point, false);
    assert_eq!(fixture.shown().view, original.view);
    assert_eq!(fixture.shown().window, original.window);
    assert_eq!(fixture.saved().view, before.view);
    assert_eq!(fixture.saved().placement, before.placement);
    for inside in [false, true] {
        let fixture = Fixture::new();
        let original = fixture.shown();
        let point = Point {
            x: if inside { 140.0 } else { 100.0 },
            y: 120.0,
        };
        translated_pointer(&fixture, LEFT_DOWN, point, false);
        fixture.settle();
        translated_pointer(
            &fixture,
            MOUSE_MOVE,
            Point {
                x: point.x + 10.0,
                y: point.y,
            },
            true,
        );
        fixture.key(ItemKey::Escape, false);
        assert_eq!(fixture.gesture(), Gesture::Idle);
        assert_eq!(fixture.shown().window, original.window);
        assert_eq!(fixture.shown().monitor, original.monitor);
    }
}

#[test]
fn ctrl_edge_synchronous_dpi_rebases_crop_then_saves_final_state_or_cancels() {
    use crate::ref_board::item_input::*;
    for cancel in [false, true] {
        let fixture = Fixture::new();
        let original = fixture.shown();
        let saved = fixture.saved();
        let item = fixture.item;
        let anchor = Point { x: 100.0, y: 120.0 };
        translated_pointer(&fixture, LEFT_DOWN, anchor, true);
        fixture.settle();
        fixture.inject(Trigger::Window, move |driver| {
            driver.window_event(Event::DpiChanged {
                item,
                suggested: Rect {
                    x: 1300.0,
                    y: 100.0,
                    width: 90.0,
                    height: 60.0,
                },
                monitor: secondary(),
            });
        });
        let point = Point { x: 120.0, y: 120.0 };
        translated_pointer(&fixture, MOUSE_MOVE, point, false);
        let rebased = fixture.shown();
        assert!(
            matches!(fixture.gesture(),Gesture::Resizing(drag,ResizeKind::Crop {baseline,..}) if baseline==rebased.view.crop && drag.baseline==rebased.window && drag.anchor==point)
        );
        translated_pointer(
            &fixture,
            MOUSE_MOVE,
            Point {
                x: point.x + 10.0,
                y: point.y,
            },
            false,
        );
        let moved = fixture.shown();
        assert_ne!(moved.view.crop, rebased.view.crop);
        assert_close(
            moved.view.crop.left - rebased.view.crop.left,
            10.0 / (f64::from(moved.image_size.width) * rebased.window.scale),
        );
        assert_eq!(moved.view.crop.top, rebased.view.crop.top);
        assert_eq!(moved.view.crop.right, rebased.view.crop.right);
        assert_eq!(moved.view.crop.bottom, rebased.view.crop.bottom);
        assert_close(moved.window.rect.x - rebased.window.rect.x, 10.0);
        assert_close(
            moved.window.rect.x + moved.window.rect.width,
            rebased.window.rect.x + rebased.window.rect.width,
        );
        assert_eq!(moved.window.rect.y, rebased.window.rect.y);
        assert_eq!(moved.window.rect.height, rebased.window.rect.height);
        assert_eq!(moved.window.scale, rebased.window.scale);
        if cancel {
            fixture.key(ItemKey::Escape, false);
            assert_eq!(fixture.shown().view, original.view);
            assert_eq!(fixture.shown().window, original.window);
            assert_eq!(fixture.shown().monitor, original.monitor);
            assert_eq!(fixture.saved().view, saved.view);
            assert_eq!(fixture.saved().placement, saved.placement);
        } else {
            fixture.inject(Trigger::Release, move |driver| {
                driver.window_event(Event::DpiChanged {
                    item,
                    suggested: Rect {
                        x: 1320.0,
                        y: 110.0,
                        width: 100.0,
                        height: 80.0,
                    },
                    monitor: secondary(),
                })
            });
            translated_pointer(&fixture, LEFT_UP, point, false);
            let final_item = fixture.shown();
            let saved = fixture.saved();
            assert_eq!(saved.view, final_item.view);
            assert_eq!(saved.placement, secondary().placement(final_item.window));
        }
    }
}

#[test]
fn hover_driver_reconciles_stationary_pointer_after_menu_capture_end_and_cancel() {
    use crate::ref_board::item_input::*;
    let fixture = Fixture::new();
    let point = Point { x: 100.0, y: 120.0 };
    *fixture.trace.pointer_observation.borrow_mut() = Some(PointerObservation {
        item: Some(fixture.item),
        point,
    });
    translated_pointer(&fixture, MOUSE_MOVE, point, false);
    assert_eq!(*fixture.trace.borders.borrow(), [(fixture.item, true)]);
    let materials = fixture.trace.materials.borrow().len();
    let requests = fixture.trace.decode_requests.borrow().len();
    translated_pointer(&fixture, MOUSE_MOVE, point, false);
    assert_eq!(fixture.trace.borders.borrow().len(), 1);
    let queries = fixture.trace.pointer_surveys.get();
    let item = fixture.item;
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |_, driver| {
        driver.dispatch_event(Event::Command(Command::PointerMove {
            item,
            point: Point { x: 140.0, y: 120.0 },
        }));
        driver.dispatch_event(Event::Command(Command::PointerLeave(item)));
        assert!(
            matches!(driver.engine.borrow().state.as_ref().unwrap().modal(),ModalState::Open {deferred,..} if deferred.is_empty())
        );
        0
    }));
    fixture.command(Command::MenuKey);
    assert_eq!(fixture.trace.pointer_surveys.get(), queries + 1);
    assert!(fixture.trace.hints.borrow().last().unwrap().is_some());
    translated_pointer(&fixture, LEFT_DOWN, point, true);
    fixture.settle();
    assert_eq!(fixture.trace.hints.borrow().last(), Some(&None));
    translated_pointer(&fixture, MOUSE_LEAVE, point, false);
    assert_eq!(
        fixture.trace.borders.borrow().last(),
        Some(&(fixture.item, true))
    );
    translated_pointer(&fixture, LEFT_UP, point, false);
    assert!(fixture.trace.hints.borrow().last().unwrap().is_some());
    translated_pointer(&fixture, LEFT_DOWN, point, true);
    fixture.settle();
    fixture.key(ItemKey::Escape, false);
    assert!(fixture.trace.hints.borrow().last().unwrap().is_some());
    fixture.key(ItemKey::C, false);
    fixture.settle();
    assert_eq!(fixture.trace.hints.borrow().last(), Some(&None));
    fixture.key(ItemKey::Escape, false);
    assert!(fixture.trace.hints.borrow().last().unwrap().is_some());
    assert_eq!(fixture.trace.materials.borrow().len(), materials);
    assert_eq!(fixture.trace.decode_requests.borrow().len(), requests);
}

#[test]
fn menu_hover_reconciliation_follows_reset_crop_and_its_synchronous_window_results() {
    for synchronous_dpi in [false, true] {
        let fixture = Fixture::new();
        fixture.command(Command::SetView {
            item: fixture.item,
            view: ItemView {
                crop: NormRect {
                    left: 0.5,
                    ..Default::default()
                },
                ..Default::default()
            },
        });
        fixture.settle();
        let before = fixture.shown();
        let mut expected =
            geometry::reset_crop(before.image_size, &before.view, before.window).unwrap();
        if synchronous_dpi {
            expected = geometry::WindowGeometry {
                rect: Rect {
                    x: 300.0,
                    y: 100.0,
                    width: 120.0,
                    height: 60.0,
                },
                scale: 1.5,
            };
            let item = fixture.item;
            fixture.inject(Trigger::Window, move |driver| {
                driver.window_event(Event::DpiChanged {
                    item,
                    suggested: expected.rect,
                    monitor: primary(),
                });
            });
        }
        let point = Point {
            x: if synchronous_dpi { 320.0 } else { 80.0 },
            y: 120.0,
        };
        assert_eq!(
            geometry::hit_test(
                before.window.rect,
                point,
                geometry::GripMetrics::assumed(96)
            ),
            geometry::Hit::Outside,
        );
        let samples = Rc::new(RefCell::new(Vec::new()));
        let recorded = samples.clone();
        *fixture.trace.pointer_probe.borrow_mut() = Some(Box::new(move |driver| {
            let windows = driver.host.borrow().current_windows();
            let item = windows.iter().find_map(|window| {
                (geometry::hit_test(
                    window.window.rect,
                    point,
                    geometry::GripMetrics::assumed(96),
                ) != geometry::Hit::Outside)
                    .then_some(window.item)
            });
            recorded.borrow_mut().push(windows);
            PointerObservation { item, point }
        }));
        let item = fixture.item;
        *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
            assert_eq!(
                menu_selection(entries, 2),
                MenuSelection::Board(Command::ResetCrop(item))
            );
            2
        }));
        let surveys = fixture.trace.pointer_surveys.get();
        fixture.command(Command::ItemMenu {
            item,
            point: Point { x: 120.0, y: 120.0 },
        });
        assert_eq!(fixture.trace.pointer_surveys.get(), surveys + 1);
        assert_eq!(
            samples.borrow().as_slice(),
            &[vec![ItemWindowGeometry {
                item,
                window: expected
            }]]
        );
        assert_eq!(fixture.shown().window, expected);
        assert_eq!(fixture.shown().view.crop, NormRect::default());
        assert_eq!(
            fixture
                .driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .pointer_presentation()
                .0,
            Some(item),
        );
        assert!(!fixture.driver.has_panicked());
    }
}

#[test]
fn spanning_item_hint_uses_each_pointer_monitor_and_dpi_without_changing_placement() {
    use crate::ref_board::{item_input::MOUSE_MOVE, pointer_feedback::hint_rect};
    let fixture = Fixture::with_placement_and_screens(
        Placement {
            x: 1180,
            y: 100,
            scale: 1.0,
            monitor_device: primary().device,
            monitor_work_rect: primary().work_rect,
            dpi: 96,
        },
        Box::new(Screens),
    );
    let original = fixture.shown();
    let saved = fixture.saved();
    assert_eq!(
        original.monitor,
        secondary(),
        "most of the item is on the second monitor"
    );
    for (point, monitor) in [
        (
            Point {
                x: 1180.0,
                y: 120.0,
            },
            primary(),
        ),
        (
            Point {
                x: 1259.0,
                y: 120.0,
            },
            secondary(),
        ),
    ] {
        // Screens.cursor_position is always on secondary. Use the effect's
        // point instead, even for the primary-side edge of this same item.
        translated_pointer(&fixture, MOUSE_MOVE, point, false);
        assert_eq!(
            fixture.trace.hints.borrow().last(),
            Some(&Some(EdgeHint { point }))
        );
        assert_eq!(
            fixture.trace.hint_monitors.borrow().last(),
            Some(&Some(monitor.clone()))
        );
        let width = (200 * monitor.dpi / 96) as i32;
        let height = (24 * monitor.dpi / 96) as i32;
        let rect = hint_rect(point, monitor.work_area(), width, height, monitor.dpi);
        let work = monitor.work_area();
        assert_eq!(rect.width, f64::from(width));
        assert_eq!(rect.height, f64::from(height));
        assert!(rect.x >= work.x && rect.y >= work.y);
        assert!(rect.x + rect.width <= work.x + work.width);
        assert!(rect.y + rect.height <= work.y + work.height);
        assert_close(rect.y - point.y, 16.0 * f64::from(monitor.dpi) / 96.0);
        assert_eq!(fixture.shown().monitor, original.monitor);
        assert_eq!(fixture.shown().placement, original.placement);
        assert_eq!(fixture.shown().window, original.window);
    }
    assert_eq!(
        fixture.saved(),
        saved,
        "hover must not change any saved columns"
    );
}

type PointerProbe = Box<dyn Fn(&Driver) -> PointerObservation>;
type MenuCallback = Box<dyn FnOnce(&[MenuEntry], &Rc<Driver>) -> u32>;
type ClipboardCallback = Box<
    dyn FnOnce(&Rc<Driver>) -> Result<crate::clipboard_capture::data::RawClipboardData, String>,
>;

#[derive(Clone, Copy)]
enum Trigger {
    Create,
    Window,
    Release,
}
impl Trigger {
    fn matches(self, effect: &Effect) -> bool {
        matches!(
            (self, effect),
            (
                Self::Create,
                Effect::CreateWindows { .. } | Effect::CreateItemWindow { .. }
            ) | (Self::Window, Effect::SetWindow { .. })
                | (Self::Release, Effect::ReleaseCapture)
        )
    }
}

#[derive(Default)]
struct Trace {
    mark_commands: RefCell<Vec<(ItemId, Vec<crate::ref_board::render_plan::MarkOp>)>>,
    drawn_marks: RefCell<std::collections::HashMap<ItemId, crate::ref_board::marks::DrawnMarks>>,
    mark_queries: RefCell<Vec<(ItemId, u64, u64, Option<usize>)>>,
    toolbars: RefCell<Vec<(ItemId, Option<crate::ref_board::marks::ToolbarView>)>>,
    flashes: RefCell<
        std::collections::HashMap<ItemId, crate::ref_board::item_flash::Flash<RecordedFlash>>,
    >,
    flash_events: Rc<RefCell<Vec<FlashEvent>>>,
    flash_now: Cell<Duration>,
    flash_error: Cell<bool>,
    capture_test: Cell<bool>,
    capture_feedback_hidden: Cell<bool>,
    capture_jobs: RefCell<Vec<crate::ref_board::capture_read::ReadJob>>,
    capture_shown: RefCell<
        Vec<(
            RequestId,
            std::sync::Weak<crate::ref_board::capture_pixels::Desktop>,
        )>,
    >,
    capture_ends: Cell<usize>,
    capture_inputs: RefCell<Vec<(RequestId, crate::ref_board::capture_input::InputLifetime)>>,
    capture_disposed: RefCell<Vec<RequestId>>,
    original_rasters: Arc<std::sync::Mutex<Vec<std::sync::Weak<image::RgbaImage>>>>,
    before_memo_begin: RefCell<Option<EffectCallback>>,
    memo_editor_rects: RefCell<Vec<(crate::ref_board::memo::Edit, Rect, Monitor)>>,
    memo_start_menu_finish: RefCell<Vec<Vec<&'static str>>>,
    memo_layouts: RefCell<std::collections::HashMap<ItemId, crate::ref_board::memo::LayoutCache>>,
    memo_measures: Cell<usize>,
    memo_edit: Cell<Option<crate::ref_board::memo::Edit>>,
    memo_draft: RefCell<String>,
    memo_presentations: RefCell<Vec<(ItemId, Rect, f32, String)>>,
    pair_ops: RefCell<
        Vec<(
            crate::ref_board::window_order::Part,
            crate::ref_board::window_order::PairAfter,
        )>,
    >,

    draw_events: RefCell<Vec<DrawEvent>>,
    draw_callback: RefCell<Option<EffectCallback>>,
    draw_errors: RefCell<VecDeque<RenderFailure>>,
    clipboard_start_error: RefCell<Option<String>>,
    perf_draw: Cell<bool>,
    deferred_clipboard: Cell<bool>,
    clipboard_jobs: RefCell<Vec<crate::ref_board::clipboard_read::ReadJob>>,
    borders: RefCell<Vec<(ItemId, bool)>>,
    hints: RefCell<Vec<Option<EdgeHint>>>,
    hint_monitors: RefCell<Vec<Option<Monitor>>>,
    pointer_probe: RefCell<Option<PointerProbe>>,
    pointer_observation: RefCell<Option<PointerObservation>>,
    pointer_surveys: Cell<usize>,
    record_notices: Cell<bool>,
    notices: RefCell<Vec<(String, Point)>>,
    notice_durations: RefCell<Vec<Duration>>,
    notice_visible: Cell<bool>,
    notice_keep_calls: Cell<usize>,
    clipboard: RefCell<Option<ClipboardCallback>>,
    clipboard_reads: Cell<usize>,
    clipboard_contexts: RefCell<Vec<PlaceRequest>>,
    store_raise_requests: Arc<AtomicUsize>,
    store_raise_gate: Arc<std::sync::Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>>,
    store_add_gate: Arc<std::sync::Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>>,
    failure: RefCell<Option<HostFailure>>,
    effects: RefCell<Vec<Effect>>,
    rows: RefCell<Vec<ItemRow>>,
    loads: RefCell<Vec<Vec<ItemId>>>,
    windows: RefCell<Vec<ItemWindowGeometry>>,
    injections: RefCell<VecDeque<(Trigger, EffectCallback)>>,
    menu: RefCell<Option<MenuCallback>>,
    menu_owners: RefCell<Vec<MenuOwner>>,
    menu_ends: Cell<usize>,
    menu_finish: RefCell<Vec<&'static str>>,
    copies: RefCell<Vec<(ImageHash, ItemView, u64)>>,
    deferred_decodes: Cell<bool>,
    decode_requests: RefCell<Vec<(DisplayKey, u32)>>,
    materials: RefCell<Vec<(ImageHash, MaterialStatus)>>,
    orders: RefCell<Vec<Vec<ItemId>>>,
    preview_crops: RefCell<std::collections::HashMap<ItemId, NormRect>>,
    cross_monitor_dpi: Cell<bool>,
    native_monitors: RefCell<std::collections::HashMap<ItemId, Monitor>>,
    dpi_transitions: RefCell<Vec<(ItemId, Monitor, Monitor)>>,
}

#[derive(Clone, Debug, PartialEq)]
enum DrawEvent {
    Draw(Frame),
    Commit,
    Window(WindowOp),
}

#[derive(Clone, Debug, PartialEq)]
enum FlashEvent {
    Started(ItemId, crate::ref_board::item_flash::Plan),
    Removed(ItemId),
    Dropped(ItemId),
    Failed(ItemId),
}
struct RecordedFlash {
    item: ItemId,
    events: Rc<RefCell<Vec<FlashEvent>>>,
}
impl Drop for RecordedFlash {
    fn drop(&mut self) {
        self.events
            .borrow_mut()
            .push(FlashEvent::Dropped(self.item));
    }
}
struct RecordingFlash<'a> {
    item: ItemId,
    trace: &'a Trace,
}
impl crate::ref_board::item_flash::Backend for RecordingFlash<'_> {
    type Visual = RecordedFlash;
    type Error = String;
    fn create(
        &mut self,
        plan: &crate::ref_board::item_flash::Plan,
    ) -> Result<RecordedFlash, String> {
        let _timing =
            crate::ref_board::board_perf::Span::new(crate::ref_board::board_perf::Kind::ItemFlash);
        if self.trace.flash_error.replace(false) {
            self.trace
                .flash_events
                .borrow_mut()
                .push(FlashEvent::Failed(self.item));
            return Err("injected flash creation/animation failure".into());
        }
        self.trace
            .flash_events
            .borrow_mut()
            .push(FlashEvent::Started(self.item, plan.clone()));
        Ok(RecordedFlash {
            item: self.item,
            events: self.trace.flash_events.clone(),
        })
    }
    fn remove(&mut self, visual: RecordedFlash) -> Result<(), String> {
        self.trace
            .flash_events
            .borrow_mut()
            .push(FlashEvent::Removed(self.item));
        drop(visual);
        Ok(())
    }
}

struct Host(
    Rc<Trace>,
    WindowModel,
    DirtyItems,
    std::collections::HashMap<ItemId, geometry::WindowGeometry>,
);
impl Host {
    fn present(&mut self, effect: &Effect, driver: Option<&Rc<Driver>>) {
        if matches!(effect, Effect::CloseAllItems | Effect::ResetRenderer) {
            self.0.memo_edit.set(None);
            self.0.drawn_marks.borrow_mut().clear();
            self.0.flashes.borrow_mut().clear();
            self.2.clear();
        }
        let ops = self.1.effect(effect);
        if let Err(kind) = draw_batch::run(&mut RecordingPresentation { host: self, driver }, ops) {
            *self.0.failure.borrow_mut() = Some(HostFailure {
                kind,
                operation: "recording presentation",
                code: -1,
            });
        }
    }
}
struct RecordingPresentation<'a> {
    host: &'a mut Host,
    driver: Option<&'a Rc<Driver>>,
}
impl RecordingPresentation<'_> {
    fn record_pair(&self, item: ItemId, after: crate::ref_board::window_order::PairAfter) {
        let has_memo = self
            .host
            .1
            .item(item)
            .is_some_and(|item| !item.shown.memo.is_empty())
            || self
                .host
                .0
                .memo_edit
                .get()
                .is_some_and(|edit| edit.item == item);
        self.host
            .0
            .pair_ops
            .borrow_mut()
            .extend(crate::ref_board::window_order::pair(item, after, has_memo));
    }
}
impl Target for RecordingPresentation<'_> {
    type Error = RenderFailure;
    fn dirty(&mut self) -> &mut DirtyItems {
        &mut self.host.2
    }
    fn frame(&self, item: ItemId) -> Option<Frame> {
        let window = *self.host.3.get(&item)?;
        let dpi = self
            .driver
            .and_then(|driver| {
                // Native presentation reads GetDpiForWindow, not ScreenSource.
                // Use the adopted runtime fact here without adding monitor
                // surveys to a drawing-only operation in the recording host.
                driver.engine.borrow().state.as_ref().and_then(|state| {
                    state
                        .shown_items()
                        .iter()
                        .find(|shown| shown.id == item)
                        .map(|shown| shown.monitor.dpi)
                })
            })
            .unwrap_or_else(|| Screens.monitor_for(window).unwrap().dpi);
        let grips = self
            .driver
            .map(|driver| driver.grip_metrics(dpi))
            .unwrap_or_else(|| geometry::GripMetrics::assumed(dpi));
        self.host.1.frame(
            item,
            window,
            dpi,
            grips,
            self.driver.is_none_or(|driver| driver.permanent_border()),
        )
    }
    fn apply(&mut self, op: WindowOp) -> Result<(), RenderFailure> {
        match &op {
            WindowOp::BeginMemo {
                edit,
                text,
                monitor,
            } => {
                self.host
                    .0
                    .memo_start_menu_finish
                    .borrow_mut()
                    .push(self.host.0.menu_finish.borrow().clone());
                self.host.0.memo_edit.set(Some(*edit));
                *self.host.0.memo_draft.borrow_mut() = text.clone();
                let image_dpi = self
                    .driver
                    .and_then(|d| {
                        d.engine.borrow().state.as_ref().and_then(|s| {
                            s.shown_items()
                                .iter()
                                .find(|i| i.id == edit.item)
                                .map(|i| i.monitor.dpi)
                        })
                    })
                    .unwrap_or(monitor.dpi);
                let dpi = edit.target.editor_dpi(image_dpi, monitor.dpi);
                let image = crate::ref_board::memo::editor_image(
                    edit.target,
                    self.host.3[&edit.item].rect,
                    &self.host.1.item(edit.item).unwrap().shown.view,
                    dpi,
                );
                let height = (if matches!(edit.target, crate::ref_board::memo::Target::Memo) {
                    80.0
                } else {
                    20.0
                } * f64::from(dpi)
                    / 96.0)
                    .round() as i32;
                let rect = crate::ref_board::memo::editor_rect(image, height, monitor.work_area());
                self.host
                    .0
                    .memo_editor_rects
                    .borrow_mut()
                    .push((*edit, rect, monitor.clone()));
                self.record_pair(edit.item, self.host.1.front_band().into());
            }
            WindowOp::ReadMemo(session) => {
                if let Some(driver) = self.driver {
                    if self
                        .host
                        .0
                        .memo_edit
                        .get()
                        .is_some_and(|edit| edit.session == *session)
                    {
                        driver.window_event(Event::MemoFinished {
                            session: *session,
                            text: Some(self.host.0.memo_draft.borrow().clone()),
                        });
                    }
                }
            }
            WindowOp::EndMemo(session) => {
                if self
                    .host
                    .0
                    .memo_edit
                    .get()
                    .is_some_and(|edit| edit.session == *session)
                {
                    self.host.0.memo_edit.set(None);
                    // Destruction's late focus notification travels the same post-only path.
                    if let Some(driver) = self.driver {
                        driver.post_event(Event::MemoFinished {
                            session: *session,
                            text: Some("stale destroy focus".into()),
                        });
                    }
                }
            }
            WindowOp::Position { item, after } => self.record_pair(*item, (*after).into()),
            WindowOp::NormalBand(item) => {
                self.record_pair(*item, crate::ref_board::window_order::PairAfter::NormalBand)
            }
            WindowOp::Focus(item) => self.record_pair(*item, self.host.1.front_band().into()),
            WindowOp::Create {
                item,
                window,
                flash,
                ..
            } => {
                self.host
                    .0
                    .flashes
                    .borrow_mut()
                    .insert(*item, crate::ref_board::item_flash::Flash::new(*flash));
                self.host.3.insert(*item, draw_batch::physical(*window));
            }
            WindowOp::SetWindow { item, window } => {
                self.host.3.insert(*item, draw_batch::physical(*window));
            }
            WindowOp::Destroy(item) => {
                self.host.0.drawn_marks.borrow_mut().remove(item);
                self.host.0.flashes.borrow_mut().remove(item);
                self.host.3.remove(item);
                self.host.0.memo_layouts.borrow_mut().remove(item);
            }
            _ => {}
        }
        self.host
            .0
            .draw_events
            .borrow_mut()
            .push(DrawEvent::Window(op));
        Ok(())
    }
    fn draw(&mut self, frame: Frame) -> Result<(), RenderFailure> {
        use crate::ref_board::{
            marks::{DrawnMark, DrawnMarks, DrawnShape},
            render_plan::{MarkOp, render_plan},
        };
        let mut drawn = DrawnMarks {
            revision: frame.revision,
            dpi: frame.dpi,
            clip: Rect {
                x: 0.0,
                y: 0.0,
                width: frame.window.rect.width,
                height: frame.window.rect.height,
            },
            shapes: Vec::new(),
        };
        if frame.status == MaterialStatus::Ready {
            let plan = render_plan(
                &frame.view,
                frame.preview,
                frame.window.rect.width as u32,
                frame.window.rect.height as u32,
            )
            .unwrap();
            self.host.0.mark_commands.borrow_mut().push((
                frame.item,
                plan.mark_ops(&frame.marks, frame.mark_preview.as_ref(), frame.image_size),
            ));
            drawn.shapes = plan
                .mark_ops(&frame.marks, frame.mark_preview.as_ref(), frame.image_size)
                .into_iter()
                .filter_map(|op| match op {
                    MarkOp::Ellipse {
                        index: Some(index),
                        rect,
                        width,
                        ..
                    } => Some(DrawnMark {
                        index,
                        shape: DrawnShape::Ellipse(rect, width),
                    }),
                    MarkOp::Box {
                        index: Some(index),
                        rect,
                        width,
                        ..
                    } => Some(DrawnMark {
                        index,
                        shape: DrawnShape::Box(rect, width),
                    }),
                    // A headless host cannot measure DirectWrite. Tests inject real-shaped
                    // text bounds explicitly rather than guessing widths from strings.
                    _ => None,
                })
                .collect();
        }
        if let Some(edit) = self
            .host
            .0
            .memo_edit
            .get()
            .filter(|edit| edit.item == frame.item)
        {
            let monitor = match self.driver {
                Some(driver) => driver.monitor_for_editor(edit, frame.window).unwrap(),
                None => Screens.monitor_for(frame.window).unwrap(),
            };
            let dpi = edit.target.editor_dpi(frame.dpi, monitor.dpi);
            let image = crate::ref_board::memo::editor_image(
                edit.target,
                frame.window.rect,
                &frame.view,
                dpi,
            );
            let height = (if matches!(edit.target, crate::ref_board::memo::Target::Memo) {
                80.0
            } else {
                20.0
            } * f64::from(dpi)
                / 96.0)
                .round() as i32;
            self.host.0.memo_editor_rects.borrow_mut().push((
                edit,
                crate::ref_board::memo::editor_rect(image, height, monitor.work_area()),
                monitor,
            ));
        }
        let flash_frame = (
            frame.item,
            frame.status,
            frame.dpi,
            crate::ref_board::item_flash::Shape {
                width: frame.window.rect.width as u32,
                height: frame.window.rect.height as u32,
                surface: crate::ref_board::render_plan::SurfacePlan::new(
                    frame.window.rect.width as u32,
                    frame.window.rect.height as u32,
                    16384,
                )
                .unwrap(),
            },
        );
        if frame.memo.is_empty() {
            self.host.0.memo_layouts.borrow_mut().remove(&frame.item);
        }
        if !frame.memo.is_empty() {
            let mut layouts = self.host.0.memo_layouts.borrow_mut();
            let layout = layouts.entry(frame.item).or_default();
            if layout.needs_measure(&frame.memo, frame.window.rect.width as i32, frame.dpi) {
                self.host
                    .0
                    .memo_measures
                    .set(self.host.0.memo_measures.get() + 1);
                layout.update(
                    &frame.memo,
                    frame.window.rect.width as i32,
                    frame.dpi,
                    4,
                    |s| s.chars().count() as i32 * 6,
                );
            }
            self.host.0.memo_presentations.borrow_mut().push((
                frame.item,
                crate::ref_board::memo::rect(frame.window.rect, 24),
                frame.view.opacity,
                frame.memo.clone(),
            ));
            if let Some(after) = self.host.1.insertion(frame.item) {
                self.record_pair(frame.item, after.into());
            }
        }

        self.host
            .0
            .draw_events
            .borrow_mut()
            .push(DrawEvent::Draw(frame));
        if self.host.0.perf_draw.get() {
            crate::ref_board::board_perf::measure(
                crate::ref_board::board_perf::Kind::BeginDraw,
                || (),
            );
        }
        if let Some(driver) = self.driver {
            let callback = self.host.0.draw_callback.borrow_mut().take();
            if let Some(callback) = callback {
                callback(driver);
            }
        }
        if let Some(error) = self.host.0.draw_errors.borrow_mut().pop_front() {
            return Err(error);
        }
        let (item, status, dpi, shape) = flash_frame;
        if let Some(flash) = self.host.0.flashes.borrow_mut().get_mut(&item) {
            let mut backend = RecordingFlash {
                item,
                trace: &self.host.0,
            };
            if let Err(error) = flash.draw(
                status,
                shape,
                dpi,
                || self.host.0.flash_now.get(),
                &mut backend,
            ) {
                crate::logger::log(format!("[RefBoard] item flash: {error}"));
            }
        }
        self.host.0.drawn_marks.borrow_mut().insert(item, drawn);
        Ok(())
    }
    fn commit(&mut self) -> Result<(), RenderFailure> {
        self.host.0.draw_events.borrow_mut().push(DrawEvent::Commit);
        Ok(())
    }
    fn drawing_allowed(&self) -> bool {
        !self.driver.is_some_and(|driver| driver.has_panicked())
    }
}
impl Host {
    fn record_effect(&mut self, effect: &Effect) {
        if let Effect::SetToolbar { item, toolbar } = effect {
            self.0.toolbars.borrow_mut().push((*item, *toolbar));
            return;
        }
        if let Effect::SetBorder { item, visible } = effect {
            self.0.borders.borrow_mut().push((*item, *visible));
            return;
        }
        self.0.effects.borrow_mut().push(effect.clone());
        match effect {
            Effect::CloseAllItems => {
                self.0.rows.borrow_mut().clear();
                self.0.windows.borrow_mut().clear();
                self.0.preview_crops.borrow_mut().clear();
            }
            Effect::CreateWindows { items, .. } => {
                *self.0.windows.borrow_mut() = self
                    .0
                    .rows
                    .borrow()
                    .iter()
                    .filter(|row| items.contains(&row.id))
                    .map(|row| ItemWindowGeometry {
                        item: row.id,
                        window: ShownItem::from_row(row).unwrap().window,
                    })
                    .collect();
            }
            Effect::CreateItemWindow { item, .. } => {
                let row = self
                    .0
                    .rows
                    .borrow()
                    .iter()
                    .find(|row| row.id == *item)
                    .unwrap()
                    .clone();
                self.0.windows.borrow_mut().push(ItemWindowGeometry {
                    item: *item,
                    window: ShownItem::from_row(&row).unwrap().window,
                });
            }
            Effect::SetWindow { item, window } => {
                self.0
                    .windows
                    .borrow_mut()
                    .iter_mut()
                    .find(|entry| entry.item == *item)
                    .unwrap()
                    .window = *window;
            }
            Effect::BeginCropPreview { item, crop } | Effect::PreviewCrop { item, crop } => {
                self.0.preview_crops.borrow_mut().insert(*item, *crop);
            }
            Effect::EndCropPreview { item, .. } => {
                self.0.preview_crops.borrow_mut().remove(item);
            }
            Effect::CloseItem(item) => {
                self.0
                    .windows
                    .borrow_mut()
                    .retain(|entry| entry.item != *item);
                self.0.preview_crops.borrow_mut().remove(item);
            }
            _ => {}
        }
    }
}
impl ItemWindowHost for Host {
    fn hit_mark(&self, item: ItemId, point: Point, revision: u64) -> Option<usize> {
        let drawn = self.0.drawn_marks.borrow();
        let drawn = drawn.get(&item)?;
        let rect = self.3.get(&item)?.rect;
        let index = drawn.hit_revision(
            revision,
            Point {
                x: point.x - rect.x,
                y: point.y - rect.y,
            },
        );
        self.0
            .mark_queries
            .borrow_mut()
            .push((item, revision, drawn.revision, index));
        index
    }
    fn redraw_items(&mut self) {
        for item in self.3.keys() {
            self.2.mark(*item);
        }
    }
    fn begin_memo(
        &mut self,
        edit: crate::ref_board::memo::Edit,
        text: String,
        monitor: Monitor,
        driver: &Rc<Driver>,
    ) {
        let before = self.0.before_memo_begin.borrow_mut().take();
        if let Some(before) = before {
            before(driver);
        }
        let effect = Effect::BeginMemoEdit {
            edit,
            text: text.clone(),
        };
        let ops = self.1.begin_memo(edit, text, monitor);
        draw_batch::run(
            &mut RecordingPresentation {
                host: self,
                driver: Some(driver),
            },
            ops,
        )
        .unwrap();
        self.record_effect(&effect);
    }
    fn has_pending_draws(&self) -> bool {
        self.2.is_dirty()
    }
    fn discard_draws(&mut self) {
        self.2.clear();
    }
    fn flush_draws(&mut self, driver: &Rc<Driver>) {
        if let Err(kind) = draw_batch::flush(&mut RecordingPresentation {
            host: self,
            driver: Some(driver),
        }) {
            *self.0.failure.borrow_mut() = Some(HostFailure {
                kind,
                operation: "recording drawing batch",
                code: -1,
            });
        }
    }
    fn take_failure(&mut self) -> Option<HostFailure> {
        self.0.failure.borrow_mut().take()
    }
    fn material(
        &mut self,
        hash: ImageHash,
        status: MaterialStatus,
        _: Option<crate::ref_board::display_pixels::DisplayPixels>,
    ) {
        self.0.materials.borrow_mut().push((hash, status));
        let ops = self.1.material(hash, status);
        draw_batch::run(
            &mut RecordingPresentation {
                host: self,
                driver: None,
            },
            ops,
        )
        .unwrap();
    }
    fn order(&mut self, items: &[ItemId]) {
        self.1.order(items);
        self.0.orders.borrow_mut().push(items.to_vec());
    }
    fn loaded(&mut self, _: WorkspaceId, _: Ticket, rows: &[ItemRow]) {
        self.1.loaded(rows);
        self.0
            .loads
            .borrow_mut()
            .push(rows.iter().map(|row| row.id).collect());
        let mut known = self.0.rows.borrow_mut();
        for row in rows {
            known.retain(|old| old.id != row.id);
            known.push(row.clone());
        }
    }
    fn effect(&mut self, effect: &Effect) {
        self.present(effect, None);
        self.record_effect(effect);
    }
    fn execute(&mut self, effect: &Effect, driver: &Rc<Driver>) {
        self.present(effect, Some(driver));
        self.record_effect(effect);
        if self.0.cross_monitor_dpi.get()
            && let Effect::SetWindow { item, window } = effect
        {
            let monitor = Screens.monitor_for(*window).unwrap();
            let previous = self
                .0
                .native_monitors
                .borrow_mut()
                .insert(*item, monitor.clone());
            if let Some(previous) = previous
                && previous.device != monitor.device
            {
                // Model PMv2 linear scaling on EVERY crossing, including a
                // crossing caused by handling an earlier DPI result.
                let ratio = f64::from(monitor.dpi) / f64::from(previous.dpi);
                let suggested = Rect {
                    width: (window.rect.width * ratio).round(),
                    height: (window.rect.height * ratio).round(),
                    ..window.rect
                };
                self.0
                    .dpi_transitions
                    .borrow_mut()
                    .push((*item, previous, monitor.clone()));
                driver.window_event(Event::DpiChanged {
                    item: *item,
                    suggested,
                    monitor,
                });
            }
        }
        let callback = {
            let mut injections = self.0.injections.borrow_mut();
            if injections
                .front()
                .is_some_and(|(trigger, _)| trigger.matches(effect))
            {
                Some(injections.pop_front().unwrap().1)
            } else {
                None
            }
        };
        if let Some(callback) = callback {
            callback(driver);
        }
    }
    fn current_windows(&self) -> Vec<ItemWindowGeometry> {
        self.0.windows.borrow().clone()
    }
}

fn primary() -> Monitor {
    Monitor {
        device: "primary".into(),
        work_rect: [0, 0, 1200, 900],
        dpi: 96,
    }
}
fn secondary() -> Monitor {
    Monitor {
        device: "secondary".into(),
        work_rect: [1200, 0, 2400, 900],
        dpi: 144,
    }
}
struct Screens;
impl ScreenSource for Screens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(vec![primary(), secondary()])
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Ok(secondary())
    }
    fn cursor_position(&mut self) -> Result<Point, String> {
        Ok(Point {
            x: 1400.0,
            y: 200.0,
        })
    }
}

struct MenuPlatform(Rc<Trace>);
impl Platform for MenuPlatform {
    fn hide_capture_feedback(&self) {
        self.0.capture_feedback_hidden.set(true);
        self.0.notice_visible.set(false);
        self.0.hints.borrow_mut().push(None);
    }
    fn start_capture_read(&self, job: crate::ref_board::capture_read::ReadJob, _: &Rc<Driver>) {
        if self.0.capture_test.get() {
            self.0.capture_jobs.borrow_mut().push(job);
        } else {
            job.finish(Ok(Arc::new(crate::ref_board::capture_pixels::Desktop {
                outputs: vec![crate::ref_board::capture_pixels::Output {
                    rect: crate::ref_board::capture_pixels::CaptureRect {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                    bgra: vec![0, 0, 0, 255],
                }],
            })));
        }
    }
    fn show_capture(
        &self,
        desktop: Arc<crate::ref_board::capture_pixels::Desktop>,
        request: RequestId,
        _: &Rc<Driver>,
    ) -> Result<(), String> {
        self.0
            .capture_inputs
            .borrow_mut()
            .push((request, Default::default()));
        self.0
            .capture_shown
            .borrow_mut()
            .push((request, Arc::downgrade(&desktop)));
        Ok(())
    }
    fn end_capture(&self) {
        self.0.capture_ends.set(self.0.capture_ends.get() + 1);
        self.0
            .capture_inputs
            .borrow_mut()
            .retain_mut(|(id, lifetime)| {
                *lifetime = lifetime.retire();
                if lifetime.disposable() {
                    self.0.capture_disposed.borrow_mut().push(*id);
                    false
                } else {
                    true
                }
            });
    }
    fn capture_input_finished(&self, request: RequestId) {
        self.0.capture_inputs.borrow_mut().retain(|(id, lifetime)| {
            if *id == request && lifetime.disposable() {
                self.0.capture_disposed.borrow_mut().push(*id);
                false
            } else {
                true
            }
        });
    }

    fn observe_pointer(&self, driver: &Driver) -> Result<PointerObservation, String> {
        self.0.pointer_surveys.set(self.0.pointer_surveys.get() + 1);
        if let Some(probe) = self.0.pointer_probe.borrow().as_ref() {
            return Ok(probe(driver));
        }
        Ok(self
            .0
            .pointer_observation
            .borrow()
            .unwrap_or(PointerObservation {
                item: None,
                point: Point { x: 0.0, y: 0.0 },
            }))
    }
    fn edge_hint(&self, hint: Option<(&EdgeHint, &Monitor)>) {
        self.0
            .hints
            .borrow_mut()
            .push(hint.map(|(hint, _)| hint.clone()));
        self.0
            .hint_monitors
            .borrow_mut()
            .push(hint.map(|(_, monitor)| monitor.clone()));
    }
    fn activate_main(&self, _: &MainWindowTarget, driver: &Rc<Driver>) -> bool {
        assert!(driver.engine.try_borrow_mut().is_ok());
        assert!(driver.host.try_borrow_mut().is_ok());
        assert!(
            driver.service.open_main_requested(),
            "request must precede activation"
        );
        self.0.menu_finish.borrow_mut().push("activate");
        true
    }
    fn notices_enabled(&self) -> bool {
        self.0.record_notices.get()
    }
    fn keep_notice_on_top(&self) {
        if !self.0.notice_visible.get() {
            return;
        }
        self.0
            .notice_keep_calls
            .set(self.0.notice_keep_calls.get() + 1);
    }
    fn notice(
        &self,
        text: &str,
        point: Point,
        _: Rect,
        _: u32,
        lifetime: Duration,
    ) -> Result<(), String> {
        self.0.notices.borrow_mut().push((text.to_owned(), point));
        self.0.notice_durations.borrow_mut().push(lifetime);
        self.0.notice_visible.set(true);
        Ok(())
    }
    fn start_clipboard_read(
        &self,
        job: crate::ref_board::clipboard_read::ReadJob,
        driver: &Rc<Driver>,
    ) {
        let request = &job.completion.request;
        self.0.clipboard_reads.set(self.0.clipboard_reads.get() + 1);
        self.0.clipboard_contexts.borrow_mut().push(request.clone());
        if let Some(error) = self.0.clipboard_start_error.borrow_mut().take() {
            job.finish(Err(error));
            return;
        }
        if self.0.deferred_clipboard.get() {
            self.0.clipboard_jobs.borrow_mut().push(job);
            return;
        }
        let read = self.0.clipboard.borrow_mut().take();
        let result = read.map_or_else(
            || Err("クリップボードに画像がありません".into()),
            |read| read(driver),
        );
        job.finish(result);
    }
    fn show_menu(
        &self,
        entries: &[MenuEntry],
        driver: &Rc<Driver>,
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String> {
        assert!(driver.engine.try_borrow_mut().is_ok());
        assert!(driver.host.try_borrow_mut().is_ok());
        let owner = match driver.engine.borrow().state.as_ref().unwrap().modal() {
            ModalState::Open { owner, .. } => *owner,
            other => panic!("menu entered outside its modal state: {other:?}"),
        };
        self.0.menu_owners.borrow_mut().push(owner);
        let callback = self.0.menu.borrow_mut().take();
        let selected = resolve(
            callback
                .map(|callback| callback(entries, driver))
                .unwrap_or(0),
        );
        crate::ref_board::hotkey_runtime::finish_menu_selection(
            &selected,
            || self.0.menu_finish.borrow_mut().push("restore"),
            |kind| driver.request_open_main(kind),
            || self.0.menu_finish.borrow_mut().push("hide"),
        );
        Ok(selected)
    }
    fn end_menu(&self) {
        self.0.menu_ends.set(self.0.menu_ends.get() + 1);
    }
    fn stop(&self) {}
    fn copy_image(
        &self,
        hash: ImageHash,
        view: ItemView,
        seq: u64,
        _: &Rc<Driver>,
        _: NoticeSource,
    ) {
        self.0.copies.borrow_mut().push((hash, view, seq));
    }
    fn decode_display(&self, key: DisplayKey, limit: u32, driver: &Driver) {
        self.0.decode_requests.borrow_mut().push((key, limit));
        if !self.0.deferred_decodes.get() {
            driver.submit_display(key, limit);
        }
    }
}

fn store_barrier(client: &StoreClient) {
    let (tx, rx) = mpsc::channel();
    client
        .send(Request::LoadSummary, tx, Box::new(|| {}))
        .unwrap();
    rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
}

struct Fixture {
    driver: Rc<Driver>,
    worker: StoreWorker,
    temp: tempfile::TempDir,
    workspace: WorkspaceId,
    other: WorkspaceId,
    item: ItemId,
    trace: Rc<Trace>,
}
impl Fixture {
    fn new() -> Self {
        Self::with_placement_and_screens(
            Placement {
                x: 100,
                y: 100,
                scale: 1.0,
                monitor_device: primary().device,
                monitor_work_rect: primary().work_rect,
                dpi: 96,
            },
            Box::new(Screens),
        )
    }
    fn with_placement_and_screens(placement: Placement, screens: Box<dyn ScreenSource>) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let (workspace, other, item, summary) = {
            let mut store = Store::open_at(&path).unwrap();
            let workspace = store.create_workspace("shown").unwrap().id;
            let other = store.create_workspace("other").unwrap().id;
            store
                .set_display_state(DisplayState::Shown(workspace))
                .unwrap();
            let AddItemResult::Added(row) = store
                .add_rgba_item(
                    workspace,
                    image::RgbaImage::from_pixel(80, 40, image::Rgba([10, 20, 30, 255])),
                    "fixture".into(),
                    &NewItem {
                        placement,
                        ..NewItem::default()
                    },
                    1_000_000,
                )
                .unwrap()
            else {
                panic!("fixture item refused")
            };
            (workspace, other, row.id, store.load_summary().unwrap())
        };
        let trace = Rc::new(Trace::default());
        let raises = trace.store_raise_requests.clone();
        let raise_gate = trace.store_raise_gate.clone();
        let add_gate = trace.store_add_gate.clone();
        let original_rasters = trace.original_rasters.clone();
        let worker = StoreWorker::start_at_observing_requests(path, move |request| {
            if matches!(request, Request::RaiseItem(_)) {
                raises.fetch_add(1, AtomicOrdering::SeqCst);
                let gate = { raise_gate.lock().unwrap().take() };
                if let Some((entered, resume)) = gate {
                    let _ = entered.send(());
                    let _ = resume.recv();
                }
            }
            if let Request::AddItem { image, .. } = request {
                original_rasters.lock().unwrap().push(Arc::downgrade(image));
                let gate = { add_gate.lock().unwrap().take() };
                if let Some((entered, resume)) = gate {
                    let _ = entered.send(());
                    let _ = resume.recv();
                }
            }
        })
        .unwrap();
        let (service, receiver) = crate::ref_board::service::test_channel(worker.client());
        let driver = Driver::new(
            service.clone(),
            receiver,
            Box::new(Host(
                trace.clone(),
                WindowModel::default(),
                DirtyItems::default(),
                Default::default(),
            )),
            screens,
            Box::new(HeadlessRegistrar),
            Box::new(MenuPlatform(trace.clone())),
        );
        service.enqueue(Input::Store(
            StoreReply::Initial,
            Ok(Response::Summary(summary)),
        ));
        driver.drive();
        store_barrier(&worker.client());
        driver.drive();
        // The adopted row schedules its display decode after the first barrier.
        // Drain that real worker reply too, so admission queries start idle.
        store_barrier(&worker.client());
        driver.drive();
        assert!(
            driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .origin()
                .is_some()
        );
        assert_eq!(trace.windows.borrow().len(), 1);
        trace.effects.borrow_mut().clear();
        Self {
            driver,
            worker,
            temp,
            workspace,
            other,
            item,
            trace,
        }
    }
    fn command(&self, command: Command) {
        self.driver.dispatch_event(Event::Command(command));
    }
    fn down(&self, point: Point) {
        self.command(Command::PointerDown {
            item: self.item,
            point,
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: false,
        });
    }
    fn key(&self, key: ItemKey, shift: bool) {
        self.command(Command::Key {
            item: self.item,
            key,
            modifiers: Modifiers { shift, ctrl: false },
        });
    }
    fn shown(&self) -> ShownItem {
        self.driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .iter()
            .find(|shown| shown.id == self.item)
            .unwrap()
            .clone()
    }
    fn gesture(&self) -> Gesture {
        self.driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .gesture()
            .clone()
    }
    fn token(&self) -> CaptureToken {
        self.driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .capture_token()
            .unwrap()
    }
    fn inject(&self, trigger: Trigger, callback: impl FnOnce(&Rc<Driver>) + 'static) {
        self.trace
            .injections
            .borrow_mut()
            .push_back((trigger, Box::new(callback)));
    }
    fn settle(&self) {
        store_barrier(&self.worker.client());
        self.driver.drive();
        store_barrier(&self.worker.client());
        self.driver.drive();
        assert!(!self.driver.has_panicked());
    }
    fn saved(&self) -> ItemRow {
        self.settle();
        Store::open_at(&self.temp.path().join(DB_NAME))
            .unwrap()
            .load_items(self.workspace)
            .unwrap()
            .into_iter()
            .find(|row| row.id == self.item)
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.driver.cleanup();
        self.worker.shutdown_and_join();
    }
}

fn translated_left_press(fixture: &Fixture, message: u32, point: Point) {
    let mut input = crate::ref_board::item_input::InputState::default();
    let commands = input
        .commands(
            fixture.item,
            crate::ref_board::item_input::Message {
                id: message,
                wparam: 0,
                point,
                modifiers: Modifiers::default(),
            },
        )
        .unwrap();
    assert_eq!(commands.len(), 1, "one native press is one reducer intent");
    assert!(matches!(
        commands[0],
        Command::PointerDown {
            button: PointerButton::Left,
            ..
        }
    ));
    for command in commands {
        fixture.command(command);
    }
}

fn take_notice_for_delivery(fixture: &Fixture) -> SourcedNotice {
    let mut notices = fixture.driver.service.drain_notices();
    assert_eq!(notices.len(), 1, "one publication per notification");
    notices.pop().unwrap()
}

#[test]
fn open_main_hotkey_menu_activates_requested_kind_before_hide_without_restoring() {
    for kind in [OpenMain::Manager, OpenMain::Settings] {
        let fixture = Fixture::new();
        fixture
            .driver
            .service
            .register_main_window(MainWindowTarget {
                hwnd: 1,
                placement: crate::tray::new_placement_slot(),
                context: egui::Context::default(),
            });
        fixture.driver.dispatch_event(Event::ChangesStopped);
        *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
            entries
            .iter()
            .find(|entry| {
                matches!(
                    entry.action,
                    crate::ref_board::hotkey_runtime::MenuAction::OpenMain(selected) if selected == kind
                )
            })
            .unwrap()
            .id
        }));
        fixture.command(Command::MenuKey);
        assert_eq!(*fixture.trace.menu_finish.borrow(), ["activate", "hide"]);
        assert_eq!(fixture.driver.service.take_open_main_request(), Some(kind));
        assert!(!fixture.driver.service.take_open_main_request().is_some());
        assert!(!fixture.driver.has_panicked());
    }
}

#[test]
fn board_item_and_cancelled_menus_restore_before_hide_without_manager_request() {
    for (item_menu, selected) in [(false, 0), (false, 2), (true, 0), (true, 11)] {
        let fixture = Fixture::new();
        *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
            if item_menu {
                assert!(!entries.iter().any(|entry| matches!(
                    entry.action,
                    crate::ref_board::hotkey_runtime::MenuAction::OpenMain(
                        crate::ref_board::service::OpenMain::Manager
                    )
                )));
            }
            selected
        }));
        if item_menu {
            fixture.command(Command::ItemMenu {
                item: fixture.item,
                point: Point { x: 120.0, y: 120.0 },
            });
        } else {
            fixture.command(Command::MenuKey);
        }
        assert_eq!(*fixture.trace.menu_finish.borrow(), ["restore", "hide"]);
        assert!(!fixture.driver.service.take_open_main_request().is_some());
        if selected != 0 {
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
        }
        assert!(!fixture.driver.has_panicked());
    }
}

#[cfg(windows)]
#[test]
fn native_z_fact_reasserts_notice_during_effect_before_raised_reply() {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::*,
    };
    let fixture = Fixture::new();
    fixture.trace.record_notices.set(true);
    fixture.driver.service.notify_from(
        RefBoardNotification::DropFilesSkipped,
        NoticeSource::Item(fixture.item),
    );
    fixture.driver.drive();
    let (entered, received) = mpsc::channel();
    let (resume, released) = mpsc::channel();
    *fixture.trace.store_raise_gate.lock().unwrap() = Some((entered, released));
    fixture.down(Point { x: 120.0, y: 120.0 });
    received.recv_timeout(Duration::from_secs(10)).unwrap();
    let trace = fixture.trace.clone();
    let item = fixture.item;
    fixture.inject(Trigger::Window, move |driver| {
        // Driver executes this callback while its host is already borrowed.
        // Holding engine too makes a mistaken reducer read fail deterministically.
        let _engine = driver.engine.borrow_mut();
        super::super::native::with_test_item_window(driver, item, |hwnd| {
            assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
            let before = trace.notice_keep_calls.get();
            for (flags, increment) in [
                (SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE, 0),
                (SWP_NOMOVE | SWP_NOSIZE, 1),
            ] {
                let mut position = WINDOWPOS {
                    hwnd,
                    flags,
                    ..Default::default()
                };
                unsafe {
                    SendMessageW(
                        hwnd,
                        WM_WINDOWPOSCHANGED,
                        Some(WPARAM(0)),
                        Some(LPARAM((&mut position as *mut WINDOWPOS) as isize)),
                    );
                }
                assert_eq!(trace.notice_keep_calls.get(), before + increment);
            }
        });
    });
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point { x: 130.0, y: 130.0 },
    });
    // Unblock before any assertion that could unwind Fixture while the store waits.
    resume.send(()).unwrap();
    assert!(fixture.trace.injections.borrow().is_empty());
    assert!(!fixture.driver.has_panicked());
    fixture.settle();
}

#[test]
fn notice_after_preferences_change_uses_applied_duration_through_production_driver() {
    use crate::{ref_board::notices, settings::NotificationDuration};
    let fixture = Fixture::new();
    let mut app = crate::app::setup_app_for_test();
    app.ref_board_service = fixture.driver.service.clone();
    fixture.trace.record_notices.set(true);
    let ctx = egui::Context::default();
    for setting in [
        NotificationDuration::Short,
        NotificationDuration::Standard,
        NotificationDuration::Long,
    ] {
        let mut settings = (*app.settings).clone();
        settings.notification_duration = setting;
        app.install_preferences_settings(settings);
        // Preferences publication precedes any subsequent notification, even
        // before App gets another poll/frame.
        assert_eq!(fixture.driver.service.notification_duration(), setting);
        fixture.driver.service.notify_from(
            RefBoardNotification::PreparationFailed("duration probe".into()),
            NoticeSource::Board,
        );
        fixture.driver.drive();
        let text = fixture.trace.notices.borrow().last().unwrap().0.clone();
        assert_eq!(
            *fixture.trace.notice_durations.borrow().last().unwrap(),
            notices::lifetime(setting, &text)
        );
        app.poll_ref_board_notifications(&ctx, true);
        assert_eq!(fixture.driver.service.notification_duration(), setting);
    }
}

#[test]
fn bring_to_front_uses_same_non_saving_driver_path_from_service_and_hotkey_menu() {
    for via_menu in [false, true] {
        let fixture = Fixture::new();
        fixture.command(Command::Duplicate(fixture.item));
        fixture.command(Command::SetTopmost {
            workspace: fixture.workspace,
            topmost: false,
        });
        // Menu projection follows reducer topmost immediately, before requiring
        // the asynchronous store metadata refresh to finish.
        assert!(fixture.driver.service.snapshot().can_bring_to_front());
        fixture.settle();
        let before = fixture.saved();
        let shown = fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .to_vec();
        let order = fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .z_order();
        let raises = fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst);
        fixture.trace.effects.borrow_mut().clear();
        if via_menu {
            let trace = fixture.trace.clone();
            *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
                assert_eq!(
                    menu_selection(entries, 5),
                    MenuSelection::Board(Command::BringToFront)
                );
                assert!(!trace.effects.borrow().contains(&Effect::BringToFront));
                5
            }));
            fixture.command(Command::MenuKey);
        } else {
            assert!(fixture.driver.service.send(ServiceCommand::BringToFront));
            fixture.driver.drive();
        }
        fixture.settle();
        assert_eq!(*fixture.trace.effects.borrow(), vec![Effect::BringToFront]);
        assert_eq!(fixture.trace.orders.borrow().last(), Some(&order));
        assert_eq!(
            fixture
                .driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .shown_items(),
            shown.as_slice()
        );
        assert_eq!(
            fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst),
            raises
        );
        assert_eq!(fixture.saved(), before);
        if via_menu {
            fixture.trace.effects.borrow_mut().clear();
            let workspace = fixture.workspace;
            *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
                assert_eq!(
                    menu_selection(entries, 5),
                    MenuSelection::Board(Command::BringToFront)
                );
                driver.dispatch_event(Event::Command(Command::SetTopmost {
                    workspace,
                    topmost: true,
                }));
                5
            }));
            fixture.command(Command::MenuKey);
            fixture.settle();
            assert!(
                !fixture
                    .trace
                    .effects
                    .borrow()
                    .contains(&Effect::BringToFront),
                "selection rechecks latest topmost after deferred input"
            );
        }
    }
}

#[test]
fn board_drop_paste_and_rejected_item_notifications_stay_on_board_when_main_visible() {
    use crate::ref_board::{notices, service::DropPathsReady};
    let fixture = Fixture::new();
    fixture.driver.service.set_main_visible(true);
    fixture.trace.record_notices.set(true);
    fixture.driver.service.drain_notices();
    let origin = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .origin()
        .unwrap();
    let point = Point { x: 140.0, y: 120.0 };
    fixture.driver.accept(Input::DropPathsReady(DropPathsReady {
        paths: vec![],
        skipped: true,
        point,
        monitor: primary(),
        origin,
    }));
    fixture.driver.drive();
    let notice = take_notice_for_delivery(&fixture);
    assert_eq!(notice.notice, RefBoardNotification::DropFilesSkipped);
    assert_eq!(notice.source, NoticeSource::Placement(point));
    assert_eq!(
        fixture.trace.notices.borrow().as_slice(),
        &[(
            notice.notice.message(&fixture.driver.service.snapshot()),
            point
        )]
    );
    assert!(notices::toast(&notice, &fixture.driver.service.snapshot(), true).is_none());

    fixture.trace.notices.borrow_mut().clear();
    fixture.command(Command::Key {
        item: fixture.item,
        key: ItemKey::V,
        modifiers: Modifiers {
            ctrl: true,
            shift: false,
        },
    });
    fixture.settle();
    let notice = take_notice_for_delivery(&fixture);
    assert!(matches!(
        notice.notice,
        RefBoardNotification::PreparationFailed(_)
    ));
    assert_eq!(notice.source, NoticeSource::Item(fixture.item));
    assert_eq!(fixture.trace.notices.borrow().len(), 1);
    assert!(notices::toast(&notice, &fixture.driver.service.snapshot(), true).is_none());

    fixture.command(Command::SetMode(OperationMode::ViewOnly));
    fixture.driver.service.drain_notices();
    fixture.trace.notices.borrow_mut().clear();
    // A read continuation accepted before the mode change is now rejected.
    fixture.driver.dispatch_event(
        Event::Command(Command::ReadClipboard {
            request: fixture.driver.service.next_request_id(),
            origin,
            position: PlacePosition::Drop {
                point,
                monitor: primary(),
            },
        })
        .with_notice_source(NoticeSource::Item(fixture.item)),
    );
    let notice = take_notice_for_delivery(&fixture);
    assert_eq!(
        notice.notice,
        RefBoardNotification::Board(Notification::InputRejected)
    );
    assert_eq!(notice.source, NoticeSource::Item(fixture.item));
    assert_eq!(fixture.trace.notices.borrow().len(), 1);
    assert!(notices::toast(&notice, &fixture.driver.service.snapshot(), true).is_none());
}

#[test]
fn main_add_failure_uses_toast_or_board_according_to_main_visibility() {
    use crate::ref_board::notices;
    for visible in [true, false] {
        let fixture = Fixture::new();
        fixture.driver.service.set_main_visible(visible);
        fixture.trace.record_notices.set(true);
        fixture.driver.service.drain_notices();
        fixture.driver.accept(Input::Store(
            StoreReply::Added(AcceptedPlacement {
                workspace: fixture.workspace,
                request: PlaceRequest {
                    id: fixture.driver.service.next_request_id(),
                    source: PlaceSource::Main,
                    position: PlacePosition::CursorMonitor(primary()),
                    origin: None,
                },
            }),
            Ok(Response::Added(AddItemResult::WorkspaceMissing)),
        ));
        fixture.driver.drive();
        let notice = take_notice_for_delivery(&fixture);
        assert_eq!(notice.source, NoticeSource::MainWindow);
        assert_eq!(
            notice.notice,
            RefBoardNotification::Board(Notification::WorkspaceMissing)
        );
        assert_eq!(fixture.trace.notices.borrow().len(), usize::from(!visible));
        assert_eq!(
            notices::toast(&notice, &fixture.driver.service.snapshot(), visible).is_some(),
            visible
        );
    }
}

#[test]
fn notice_source_survives_menu_deferral_and_async_store_failure() {
    use crate::ref_board::notices;
    let fixture = Fixture::new();
    fixture.driver.service.set_main_visible(true);
    fixture.trace.record_notices.set(true);
    fixture.driver.service.drain_notices();
    let item = fixture.item;
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |_, driver| {
        driver.accept(
            Input::Event(Event::Command(Command::RejectInput))
                .with_notice_source(NoticeSource::MainWindow),
        );
        driver.accept(
            Input::Event(Event::Command(Command::RejectInput))
                .with_notice_source(NoticeSource::Item(item)),
        );
        0
    }));
    fixture.command(Command::MenuKey);
    let notices = fixture.driver.service.drain_notices();
    assert_eq!(
        notices
            .iter()
            .map(|notice| notice.source)
            .collect::<Vec<_>>(),
        vec![NoticeSource::MainWindow, NoticeSource::Item(item)]
    );
    assert_eq!(fixture.trace.notices.borrow().len(), 1);
    fixture.trace.notices.borrow_mut().clear();
    for source in [NoticeSource::MainWindow, NoticeSource::Item(item)] {
        // Invalid copy geometry fails on the real store actor before reaching
        // its clipboard writer. The asynchronous reply must retain its source.
        submit_from(
            &fixture.driver.service,
            Request::CopyItem {
                image_hash: fixture.shown().image_hash,
                view: ItemView {
                    crop: NormRect {
                        right: 0.0,
                        ..NormRect::default()
                    },
                    ..ItemView::default()
                },
                seq: 0,
            },
            StoreReply::Copied,
            None,
            source,
        );
        fixture.settle();
        let notice = take_notice_for_delivery(&fixture);
        assert_eq!(notice.source, source);
        assert!(matches!(
            notice.notice,
            RefBoardNotification::PreparationFailed(_)
        ));
        assert_eq!(
            notices::toast(&notice, &fixture.driver.service.snapshot(), true).is_some(),
            source == NoticeSource::MainWindow
        );
    }
    assert_eq!(fixture.trace.notices.borrow().len(), 1);
}

#[test]
fn translated_left_press_sends_exactly_one_raise_request_before_hit_test_returns() {
    use crate::ref_board::item_input::{LEFT_DOUBLE_CLICK, LEFT_DOWN};
    for message in [LEFT_DOWN, LEFT_DOUBLE_CLICK] {
        for point in [
            Point { x: 140.0, y: 120.0 },
            Point { x: 100.0, y: 120.0 },
            Point { x: 99.0, y: 120.0 },
        ] {
            let fixture = Fixture::new();
            let before = fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst);
            translated_left_press(&fixture, message, point);
            fixture.settle();
            assert_eq!(
                fixture
                    .trace
                    .store_raise_requests
                    .load(AtomicOrdering::SeqCst)
                    - before,
                1
            );
            assert_eq!(
                fixture
                    .trace
                    .effects
                    .borrow()
                    .iter()
                    .filter(|effect| matches!(effect, Effect::ApplyZOrder(_)))
                    .count(),
                1
            );
        }
    }
}

#[test]
fn translated_right_and_middle_presses_raise_once_and_activation_follows_reducer() {
    use crate::ref_board::item_input::{
        InputState, MIDDLE_DOUBLE_CLICK, MIDDLE_DOWN, Message, RIGHT_DOUBLE_CLICK, RIGHT_DOWN,
    };
    for (message, button) in [
        (RIGHT_DOWN, PointerButton::Right),
        (RIGHT_DOUBLE_CLICK, PointerButton::Right),
        (MIDDLE_DOWN, PointerButton::Middle),
        (MIDDLE_DOUBLE_CLICK, PointerButton::Middle),
    ] {
        let fixture = Fixture::new();
        assert!(fixture.driver.press_activates(fixture.item, button));
        let before = fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst);
        for command in InputState::default()
            .commands(
                fixture.item,
                Message {
                    id: message,
                    wparam: 0,
                    point: Point { x: 140.0, y: 120.0 },
                    modifiers: Modifiers::default(),
                },
            )
            .unwrap()
        {
            fixture.command(command);
        }
        fixture.settle();
        assert_eq!(
            fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst)
                - before,
            1
        );
        assert_eq!(
            fixture
                .trace
                .effects
                .borrow()
                .iter()
                .filter(|effect| matches!(effect, Effect::ApplyZOrder(_)))
                .count(),
            1
        );
        assert!(
            fixture.trace.menu_owners.borrow().is_empty(),
            "right down must not open a menu"
        );
    }
}

#[test]
fn activation_query_is_read_only_and_fails_closed_during_effects_and_borrows() {
    let fixture = Fixture::new();
    for button in [
        PointerButton::Left,
        PointerButton::Right,
        PointerButton::Middle,
    ] {
        assert!(fixture.driver.press_activates(fixture.item, button));
    }
    assert!(
        !fixture
            .driver
            .press_activates(fixture.item, PointerButton::X)
    );
    {
        let _borrow = fixture.driver.engine.borrow_mut();
        assert!(
            !fixture
                .driver
                .press_activates(fixture.item, PointerButton::Left)
        );
    }
    let item = fixture.item;
    fixture.inject(Trigger::Window, move |driver| {
        assert!(!driver.press_activates(item, PointerButton::Right));
    });
    let window = fixture.shown().window;
    fixture.command(Command::CommitPlacement {
        item,
        window,
        monitor: primary(),
    });
    fixture.settle();
    assert_eq!(
        fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst),
        0
    );
    assert!(fixture.driver.press_activates(item, PointerButton::Left));
}

#[test]
fn right_menu_crop_raises_editor_and_blocks_another_items_activation_and_raise() {
    use crate::ref_board::item_input::{InputState, LEFT_DOWN, Message, RIGHT_DOWN, RIGHT_UP};
    let fixture = Fixture::new();
    fixture.command(Command::Duplicate(fixture.item));
    fixture.settle();
    let other = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .shown_items()
        .iter()
        .find(|shown| shown.id != fixture.item)
        .unwrap()
        .id;
    let item = fixture.item;
    let before = fixture
        .trace
        .store_raise_requests
        .load(AtomicOrdering::SeqCst);
    let mut input = InputState::default();
    assert!(fixture.driver.press_activates(item, PointerButton::Right));
    for command in input
        .commands(
            item,
            Message {
                id: RIGHT_DOWN,
                wparam: 0,
                point: Point { x: 140.0, y: 120.0 },
                modifiers: Modifiers::default(),
            },
        )
        .unwrap()
    {
        fixture.command(command);
    }
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
        assert!(
            !driver.press_activates(item, PointerButton::Right),
            "modal menu blocks activation"
        );
        assert_eq!(
            menu_selection(entries, 1),
            MenuSelection::Board(Command::StartCrop(item))
        );
        1
    }));
    for command in input
        .commands(
            item,
            Message {
                id: RIGHT_UP,
                wparam: 0,
                point: Point { x: 140.0, y: 120.0 },
                modifiers: Modifiers::default(),
            },
        )
        .unwrap()
    {
        fixture.command(command);
    }
    fixture.settle();
    assert_eq!(
        fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst)
            - before,
        2,
        "right press plus crop entry"
    );
    assert!(matches!(fixture.gesture(), Gesture::Cropping { edit, .. } if edit.item == item));
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .z_order()
            .last(),
        Some(&item)
    );
    assert!(fixture.driver.press_activates(item, PointerButton::Left));
    assert!(!fixture.driver.press_activates(other, PointerButton::Left));
    let before = fixture
        .trace
        .store_raise_requests
        .load(AtomicOrdering::SeqCst);
    let order = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .z_order();
    for command in input
        .commands(
            other,
            Message {
                id: LEFT_DOWN,
                wparam: 0,
                point: Point { x: 140.0, y: 120.0 },
                modifiers: Modifiers::default(),
            },
        )
        .unwrap()
    {
        fixture.command(command);
    }
    fixture.settle();
    assert_eq!(
        fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst),
        before
    );
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .z_order(),
        order
    );
    assert!(matches!(fixture.gesture(), Gesture::Cropping { edit, .. } if edit.item == item));
    fixture.key(ItemKey::Escape, false);
    assert_eq!(fixture.gesture(), Gesture::Idle);
}

#[test]
fn crop_entry_focuses_target_from_cross_item_right_menu_and_key() {
    use crate::ref_board::item_input::{InputState, Message, RIGHT_DOWN, RIGHT_UP};
    for via_menu in [true, false] {
        let fixture = Fixture::new();
        fixture.command(Command::Duplicate(fixture.item));
        fixture.settle();
        let target = fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .iter()
            .find(|shown| shown.id != fixture.item)
            .unwrap()
            .id;
        let before = fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst);
        fixture.trace.effects.borrow_mut().clear();
        if via_menu {
            let mut input = InputState::default();
            for command in input
                .commands(
                    fixture.item,
                    Message {
                        id: RIGHT_DOWN,
                        wparam: 0,
                        point: Point { x: 140.0, y: 120.0 },
                        modifiers: Modifiers::default(),
                    },
                )
                .unwrap()
            {
                fixture.command(command);
            }
            assert_eq!(fixture.gesture(), Gesture::Idle);
            assert!(
                !fixture.trace.effects.borrow().iter().any(|effect| matches!(
                    effect,
                    Effect::AcquireCapture { .. } | Effect::FocusItem(_)
                ))
            );
            let trace = fixture.trace.clone();
            *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
                assert_eq!(
                    menu_selection(entries, 1),
                    MenuSelection::Board(Command::StartCrop(target))
                );
                assert!(
                    matches!(driver.engine.borrow().state.as_ref().unwrap().modal(),
                    ModalState::Open { owner: MenuOwner::Item { item, .. }, .. } if *item == target)
                );
                assert!(
                    !trace
                        .effects
                        .borrow()
                        .iter()
                        .any(|effect| matches!(effect, Effect::FocusItem(_))),
                    "focus must wait for menu return and selection adoption"
                );
                1
            }));
            // Right down activates A but does not capture. The release can be
            // delivered to B, whose menu must explicitly focus B at crop entry.
            for command in input
                .commands(
                    target,
                    Message {
                        id: RIGHT_UP,
                        wparam: 0,
                        point: Point { x: 170.0, y: 145.0 },
                        modifiers: Modifiers::default(),
                    },
                )
                .unwrap()
            {
                fixture.command(command);
            }
            assert!(
                matches!(fixture.trace.menu_owners.borrow().last(), Some(MenuOwner::Item { item, .. }) if *item == target)
            );
        } else {
            fixture.command(Command::Key {
                item: target,
                key: ItemKey::C,
                modifiers: Modifiers::default(),
            });
        }
        fixture.settle();
        assert_eq!(
            fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst)
                - before,
            if via_menu { 2 } else { 1 }
        );
        assert!(
            matches!(fixture.gesture(), Gesture::Cropping { edit, drag: None } if edit.item == target)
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
        assert_eq!(
            fixture
                .driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .z_order()
                .last(),
            Some(&target)
        );
        let effects = fixture.trace.effects.borrow();
        let crop_start: Vec<_> = effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    Effect::BeginCropPreview { .. }
                        | Effect::SetWindow { .. }
                        | Effect::FocusItem(_)
                )
            })
            .cloned()
            .collect();
        assert!(
            matches!(crop_start.as_slice(), [Effect::BeginCropPreview { item: preview, .. },
            Effect::SetWindow { item: window, .. }, Effect::FocusItem(focus)]
            if *preview == target && *window == target && *focus == target)
        );
        drop(effects);
        fixture.command(Command::Key {
            item: target,
            key: ItemKey::Escape,
            modifiers: Modifiers::default(),
        });
        assert_eq!(fixture.gesture(), Gesture::Idle);
    }
}

#[test]
fn translated_other_item_right_click_during_crop_preserves_editor_and_keeps_menu_closed() {
    use crate::ref_board::item_input::{InputState, Message, RIGHT_DOWN, RIGHT_UP};
    for drag in [false, true] {
        let fixture = Fixture::new();
        fixture.command(Command::Duplicate(fixture.item));
        fixture.settle();
        let other = fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .iter()
            .find(|shown| shown.id != fixture.item)
            .unwrap()
            .id;
        fixture.key(ItemKey::C, false);
        if drag {
            fixture.command(Command::BeginCropDrag);
        }
        fixture.settle();
        let gesture = fixture.gesture();
        let menus = fixture.trace.menu_owners.borrow().len();
        let before = fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst);
        fixture.trace.effects.borrow_mut().clear();
        fixture.driver.service.drain_notifications();
        assert!(!fixture.driver.press_activates(other, PointerButton::Right));
        let mut input = InputState::default();
        for id in [RIGHT_DOWN, RIGHT_UP] {
            for command in input
                .commands(
                    other,
                    Message {
                        id,
                        wparam: 0,
                        point: Point { x: 140.0, y: 120.0 },
                        modifiers: Modifiers::default(),
                    },
                )
                .unwrap()
            {
                fixture.command(command);
            }
        }
        fixture.settle();
        assert_eq!(fixture.gesture(), gesture);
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
        assert_eq!(fixture.trace.menu_owners.borrow().len(), menus);
        assert_eq!(
            fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst),
            before
        );
        assert!(fixture.trace.effects.borrow().is_empty());
        assert!(fixture.driver.service.drain_notifications().is_empty());
        // Menu admission intentionally remains broader than press admission:
        // after writes stop, a non-activating menu can still offer read-only Copy.
        fixture.driver.dispatch_event(Event::ChangesStopped);
        *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.command() == Some(&Command::CopyItem(other)))
            );
            0
        }));
        fixture.command(Command::ItemMenu {
            item: other,
            point: Point { x: 140.0, y: 120.0 },
        });
        assert_eq!(fixture.trace.menu_owners.borrow().len(), menus + 1);
    }
}

#[test]
fn crop_editor_press_after_async_added_raises_and_preserves_drag() {
    use crate::ref_board::item_input::LEFT_DOWN;
    let fixture = Fixture::new();
    // Capture the destination of a previously accepted drop before crop starts.
    let origin = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .origin()
        .unwrap();
    let placement = AcceptedPlacement {
        workspace: fixture.workspace,
        request: PlaceRequest {
            id: fixture.driver.service.next_request_id(),
            source: PlaceSource::Drop,
            position: PlacePosition::CursorMonitor(primary()),
            origin: Some(origin),
        },
    };
    fixture.key(ItemKey::C, false);
    let crop = NormRect {
        left: 0.2,
        top: 0.2,
        right: 0.8,
        bottom: 0.8,
    };
    fixture.command(Command::BeginCropDrag);
    fixture.command(Command::CropTo(crop));
    fixture.command(Command::ReleasePointer);
    fixture.settle();
    let original_gesture = fixture.gesture();
    assert!(
        matches!(&original_gesture, Gesture::Cropping { edit, drag: None } if edit.crop == crop)
    );
    // Use the real store actor's asynchronous Added reply and production driver
    // adoption, rather than changing z/items directly in the test.
    submit(
        &fixture.driver.service,
        Request::AddItem {
            workspace: fixture.workspace,
            image: image::RgbaImage::from_pixel(2, 2, image::Rgba([30, 40, 50, 255])).into(),
            source_label: "accepted drop completed during crop".into(),
            item: NewItem::default(),
            budget_bytes: 1_000_000,
        },
        StoreReply::Added(placement),
        None,
    );
    fixture.settle();
    assert_eq!(fixture.gesture(), original_gesture);
    let order = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .z_order();
    assert_eq!(order.len(), 2);
    assert_ne!(order.last(), Some(&fixture.item));
    let Gesture::Cropping { edit, .. } = fixture.gesture() else {
        panic!("crop ended");
    };
    let frame = geometry::crop_frame(&edit.session, edit.crop).unwrap();
    let point = Point {
        x: frame.x + frame.width / 2.0,
        y: frame.y + frame.height / 2.0,
    };
    assert!(
        fixture
            .driver
            .press_activates(fixture.item, PointerButton::Left)
    );
    let before = fixture
        .trace
        .store_raise_requests
        .load(AtomicOrdering::SeqCst);
    fixture.trace.effects.borrow_mut().clear();
    translated_left_press(&fixture, LEFT_DOWN, point);
    let pending = fixture.gesture();
    assert!(matches!(&pending, Gesture::Cropping { edit, drag: Some(_), .. } if edit.crop == crop));
    fixture.settle();
    assert_eq!(
        fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst)
            - before,
        1
    );
    assert_eq!(
        fixture.gesture(),
        pending,
        "Raised/ApplyZOrder must preserve session, crop and drag"
    );
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .z_order()
            .last(),
        Some(&fixture.item)
    );
    assert_eq!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .filter(|effect| matches!(effect, Effect::ApplyZOrder(_)))
            .count(),
        1
    );
    let z = fixture.saved().z;
    // Repeat while already topmost and dragging: the request is still sent,
    // the actor returns the same z, and the editor/drag remains unchanged.
    let before = fixture
        .trace
        .store_raise_requests
        .load(AtomicOrdering::SeqCst);
    translated_left_press(&fixture, LEFT_DOWN, point);
    fixture.settle();
    assert_eq!(
        fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst)
            - before,
        1
    );
    assert_eq!(fixture.saved().z, z);
    assert_eq!(fixture.gesture(), pending);
}

#[test]
fn translated_cropping_left_presses_raise_once_before_frame_handles_and_confirm() {
    use crate::ref_board::item_input::{LEFT_DOUBLE_CLICK, LEFT_DOWN};
    for message in [LEFT_DOWN, LEFT_DOUBLE_CLICK] {
        for target in [0, 1, 2, 3] {
            let fixture = Fixture::new();
            fixture.command(Command::SetView {
                item: fixture.item,
                view: ItemView {
                    crop: NormRect {
                        left: 0.25,
                        top: 0.25,
                        right: 0.75,
                        bottom: 0.75,
                    },
                    ..ItemView::default()
                },
            });
            fixture.key(ItemKey::C, false);
            let Gesture::Cropping { edit, .. } = fixture.gesture() else {
                panic!("crop did not start")
            };
            let frame = geometry::crop_frame(&edit.session, edit.crop).unwrap();
            let point = match target {
                0 => Point {
                    x: frame.x + frame.width / 2.0,
                    y: frame.y + frame.height / 2.0,
                },
                1 => Point {
                    x: frame.x,
                    y: frame.y,
                },
                2 => Point {
                    x: edit.session.editor.rect.x + 1.0,
                    y: edit.session.editor.rect.y + 1.0,
                },
                _ => Point {
                    x: edit.session.editor.rect.x - 1.0,
                    y: edit.session.editor.rect.y - 1.0,
                },
            };
            fixture.settle();
            fixture.trace.effects.borrow_mut().clear();
            let before = fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst);
            translated_left_press(&fixture, message, point);
            fixture.settle();
            // Every accepted activation submits Raise, including frame/handle
            // presses and the double-click that ends editing.
            assert_eq!(
                fixture
                    .trace
                    .store_raise_requests
                    .load(AtomicOrdering::SeqCst)
                    - before,
                1
            );
            assert_eq!(
                fixture
                    .trace
                    .effects
                    .borrow()
                    .iter()
                    .filter(|effect| matches!(effect, Effect::ApplyZOrder(_)))
                    .count(),
                1
            );
            if message == LEFT_DOUBLE_CLICK && target < 2 {
                assert_eq!(fixture.gesture(), Gesture::Idle);
            } else {
                assert!(matches!(fixture.gesture(), Gesture::Cropping { .. }));
            }
        }
    }
}

#[test]
fn translated_left_press_does_not_raise_again_during_drag_or_after_changes_stop() {
    use crate::ref_board::item_input::LEFT_DOWN;
    for resize in [false, true] {
        let fixture = Fixture::new();
        fixture.down(Point {
            x: if resize { 180.0 } else { 140.0 },
            y: 120.0,
        });
        fixture.settle();
        assert_eq!(matches!(fixture.gesture(), Gesture::Resizing(..)), resize);
        let before = fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst);
        translated_left_press(&fixture, LEFT_DOWN, Point { x: 140.0, y: 120.0 });
        fixture.settle();
        assert_eq!(
            fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst),
            before
        );
        fixture.driver.dispatch_event(Event::ChangesStopped);
        translated_left_press(&fixture, LEFT_DOWN, Point { x: 140.0, y: 120.0 });
        fixture.settle();
        assert_eq!(
            fixture
                .trace
                .store_raise_requests
                .load(AtomicOrdering::SeqCst),
            before
        );
    }
}

#[test]
fn translated_menu_left_press_is_raised_once_only_after_replay() {
    use crate::ref_board::item_input::LEFT_DOWN;
    let fixture = Fixture::new();
    let item = fixture.item;
    let trace = fixture.trace.clone();
    let before = trace.store_raise_requests.load(AtomicOrdering::SeqCst);
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |_, driver| {
        let mut input = crate::ref_board::item_input::InputState::default();
        for command in input
            .commands(
                item,
                crate::ref_board::item_input::Message {
                    id: LEFT_DOWN,
                    wparam: 0,
                    point: Point { x: 140.0, y: 120.0 },
                    modifiers: Modifiers::default(),
                },
            )
            .unwrap()
        {
            driver.dispatch_event(Event::Command(command));
        }
        assert_eq!(
            trace.store_raise_requests.load(AtomicOrdering::SeqCst),
            before
        );
        assert!(matches!(
            driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Open { .. }
        ));
        0
    }));
    fixture.command(Command::ItemMenu {
        item,
        point: Point { x: 140.0, y: 120.0 },
    });
    fixture.settle();
    assert_eq!(
        fixture
            .trace
            .store_raise_requests
            .load(AtomicOrdering::SeqCst)
            - before,
        1
    );
    assert_eq!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .filter(|effect| matches!(effect, Effect::ApplyZOrder(_)))
            .count(),
        1
    );
}

fn clipboard_dib() -> crate::clipboard_capture::data::RawClipboardData {
    let mut dib = vec![0_u8; 40];
    dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
    dib[4..8].copy_from_slice(&2_i32.to_le_bytes());
    dib[8..12].copy_from_slice(&1_i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1_u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32_u16.to_le_bytes());
    dib.extend_from_slice(&[30, 20, 10, 255, 60, 50, 40, 255]);
    crate::clipboard_capture::data::RawClipboardData {
        dib: Some(dib),
        ..Default::default()
    }
}

#[test]
fn successful_added_facts_survive_delayed_app_poll_and_exclude_load_duplicate_and_failure() {
    let fixture = Fixture::new();
    assert!(
        !fixture.driver.service.take_item_added(),
        "Loaded is not Added"
    );
    fixture.command(Command::Duplicate(fixture.item));
    fixture.settle();
    assert!(!fixture.driver.service.take_item_added());
    // Keep one live preparation owner throughout. Dropping it retires the
    // control permanently; reinstalling on that retired board cannot paste.
    let preparation = ExternalPreparation::with_first_budget(&fixture, Some(0));
    let read = delayed_read(&fixture);
    read.finish(Ok(clipboard_dib()));
    fixture.driver.drive();
    preparation.wait(&fixture);
    assert_eq!(fixture.trace.windows.borrow().len(), 2);
    assert!(
        !fixture.driver.service.take_item_added(),
        "budget refusal is not successful Added"
    );
    for _ in 0..2 {
        let read = delayed_read(&fixture);
        read.finish(Ok(clipboard_dib()));
        fixture.driver.drive();
        preparation.wait(&fixture);
    }
    assert_eq!(fixture.trace.windows.borrow().len(), 4);
    assert!(
        fixture.driver.service.take_item_added(),
        "App may poll after several Adds"
    );
    assert!(!fixture.driver.service.take_item_added());
}

struct ExternalPreparation {
    driver: Rc<Driver>,
    delivered: mpsc::Receiver<AcceptedPlacement>,
}

struct StoreAddGate {
    entered: mpsc::Receiver<()>,
    resume: Option<mpsc::Sender<()>>,
}
impl StoreAddGate {
    fn arm(fixture: &Fixture) -> Self {
        let (entered, wait) = mpsc::channel();
        let (resume, blocked) = mpsc::channel();
        assert!(
            fixture
                .trace
                .store_add_gate
                .lock()
                .unwrap()
                .replace((entered, blocked))
                .is_none()
        );
        Self {
            entered: wait,
            resume: Some(resume),
        }
    }
    fn wait(&self) {
        self.entered.recv_timeout(Duration::from_secs(10)).unwrap();
    }
}
impl Drop for StoreAddGate {
    fn drop(&mut self) {
        if let Some(resume) = self.resume.take() {
            let _ = resume.send(());
        }
    }
}

fn paste_key(fixture: &Fixture) {
    fixture.command(Command::Key {
        item: fixture.item,
        key: ItemKey::V,
        modifiers: Modifiers {
            ctrl: true,
            shift: false,
        },
    });
}
fn paste_request(fixture: &Fixture) -> Option<RequestId> {
    fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .paste_request()
}

fn delayed_read(fixture: &Fixture) -> crate::ref_board::clipboard_read::ReadJob {
    fixture.trace.deferred_clipboard.set(true);
    paste_key(fixture);
    fixture.trace.clipboard_jobs.borrow_mut().pop().unwrap()
}

#[test]
fn clipboard_read_completion_is_async_and_preserves_request_position_origin_and_source() {
    let fixture = Fixture::new();
    let preparation = ExternalPreparation::install(&fixture);
    let origin = fixture
        .driver
        .accepts_external_input(ExternalInputKind::Paste)
        .unwrap();
    let job = delayed_read(&fixture);
    assert_eq!(job.completion.source, NoticeSource::Item(fixture.item));
    assert_eq!(job.completion.request.origin, Some(origin));
    let expected = job.completion.request.clone();
    paste_key(&fixture);
    assert_eq!(fixture.trace.clipboard_reads.get(), 1);
    assert_eq!(fixture.trace.windows.borrow().len(), 1);
    assert!(preparation.delivered.try_recv().is_err());
    job.finish(Ok(clipboard_dib()));
    assert_eq!(
        fixture.trace.windows.borrow().len(),
        1,
        "completion only enqueues"
    );
    fixture.driver.drive();
    let accepted = preparation.wait(&fixture);
    assert_eq!(accepted.request, expected);
    assert_eq!(fixture.trace.windows.borrow().len(), 2);
    assert_eq!(paste_request(&fixture), None);
}

#[test]
fn clipboard_read_permit_survives_cancel_and_rejects_new_starts_without_spawning() {
    let fixture = Fixture::new();
    let old = delayed_read(&fixture);
    fixture.command(Command::Hide);
    fixture.command(Command::Show);
    fixture.settle();
    assert_eq!(paste_request(&fixture), None);
    paste_key(&fixture);
    assert_eq!(
        fixture.trace.clipboard_reads.get(),
        1,
        "old physical read still owns permit"
    );
    assert_eq!(paste_request(&fixture), None);
    assert!(
        fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
    let notices = fixture.driver.service.drain_notifications();
    assert_eq!(
        notices
            .iter()
            .filter(|n| matches!(n, RefBoardNotification::PreparationFailed(_)))
            .count(),
        1
    );
    old.finish(Ok(clipboard_dib()));
    fixture.driver.drive();
    assert!(fixture.driver.service.drain_notifications().is_empty());
    assert_eq!(fixture.trace.windows.borrow().len(), 1);
    fixture.trace.deferred_clipboard.set(false);
    *fixture.trace.clipboard_start_error.borrow_mut() = Some("fake startup failure".into());
    paste_key(&fixture);
    assert_eq!(fixture.trace.clipboard_reads.get(), 2);
    assert_eq!(paste_request(&fixture), None);
    assert!(
        fixture
            .driver
            .service
            .drain_notifications()
            .iter()
            .any(|n| matches!(n, RefBoardNotification::PreparationFailed(_)))
    );
}

#[test]
fn clipboard_spawn_failure_drops_the_body_and_uses_the_production_terminal_path() {
    let fixture = Fixture::new();
    let job = delayed_read(&fixture);
    let id = job.completion.request.id;
    let source = job.completion.source;
    job.spawn_with(|body| {
        assert!(fixture.driver.clipboard_reads.acquire().is_none());
        drop(body); // Do not start a real thread or touch the native clipboard.
        let permit = fixture
            .driver
            .clipboard_reads
            .acquire()
            .expect("failed spawn dropped its permit");
        drop(permit);
        Err(std::io::Error::other("injected thread creation failure"))
    });
    let permit = fixture
        .driver
        .clipboard_reads
        .acquire()
        .expect("permit is reusable");
    drop(permit);
    assert_eq!(
        paste_request(&fixture),
        Some(id),
        "spawn failure only enqueues completion"
    );
    let input = fixture.driver.receiver.borrow_mut().try_recv().unwrap();
    fixture.driver.service.input_received();
    assert_eq!(NoticeSource::input(&input), source);
    let Input::ClipboardRead(read) = input.unsourced() else {
        panic!("missing spawn failure completion")
    };
    assert_eq!(read.request.id, id);
    assert!(
        matches!(&read.result, Err(error) if error.contains("injected thread creation failure"))
    );
    fixture.driver.service.enqueue(input);
    fixture.driver.drive();
    assert_eq!(paste_request(&fixture), None);
    assert!(
        fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
    assert_eq!(
        fixture
            .driver
            .service
            .drain_notifications()
            .iter()
            .filter(|notice| matches!(notice, RefBoardNotification::PreparationFailed(_)))
            .count(),
        1
    );
    // Reading (not just Bytes) must have been released too: begin_clipboard
    // asserts that no earlier resource exists when this next request starts.
    let next = delayed_read(&fixture);
    assert_ne!(next.completion.request.id, id);
    next.finish(Err("test cleanup".into()));
    fixture.driver.drive();
    assert_eq!(paste_request(&fixture), None);
}

#[test]
fn clipboard_read_retired_failure_is_silent_before_paste_finished_is_adopted() {
    let fixture = Fixture::new();
    let job = delayed_read(&fixture);
    let id = job.completion.request.id;
    fixture.driver.service.retire();
    // Hold the already-enqueued invalidation callback to model the gap after
    // epoch retirement but before PasteFinished delivery. No wall-clock race.
    let terminal = fixture.driver.receiver.borrow_mut().try_recv().unwrap();
    fixture.driver.service.input_received();
    assert!(
        matches!(terminal.unsourced(), Input::Event(event) if matches!(event.unsourced(), Event::PasteFinished(request) if *request == id))
    );
    job.finish(Err("late read failure".into()));
    assert_eq!(
        paste_request(&fixture),
        Some(id),
        "terminal callback is still in FIFO"
    );
    fixture.driver.drive();
    assert_eq!(paste_request(&fixture), None);
    fixture.driver.service.enqueue(terminal);
    fixture.driver.drive();
    assert!(fixture.driver.service.drain_notifications().is_empty());
    assert!(
        fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
}

#[test]
fn clipboard_success_then_switch_then_final_place_is_silent_and_does_not_add_items() {
    let fixture = Fixture::new();
    let preparation = ExternalPreparation::install(&fixture);
    let job = delayed_read(&fixture);
    job.finish(Ok(clipboard_dib()));
    fixture
        .driver
        .service
        .enqueue(Input::Event(Event::Command(Command::Switch(fixture.other))));
    fixture.settle();
    assert!(preparation.delivered.try_recv().is_err());
    assert!(fixture.driver.service.drain_notifications().is_empty());
    assert!(
        fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
    assert!(fixture.trace.windows.borrow().is_empty());
    assert!(fixture.driver.engine.borrow().materials.is_empty());
}

#[test]
fn stale_clipboard_success_and_failure_preserve_new_id_bytes_and_paste_state() {
    let fixture = Fixture::new();
    let job = delayed_read(&fixture);
    let old = job.completion.clone();
    fixture.command(Command::Hide);
    job.finish(Err("cancelled read".into()));
    fixture.driver.drive();
    fixture.command(Command::Show);
    fixture.settle();
    let new = delayed_read(&fixture);
    let id = new.completion.request.id;
    assert_ne!(id, old.request.id);
    let control = fixture.driver.service.0.preparation.clone();
    assert!(control.store_clipboard(id, clipboard_dib()).is_some());
    let (_, bytes) = control.clipboard_bytes_for_test().unwrap();
    for result in [Ok(clipboard_dib()), Err("obsolete read".into())] {
        old.finish(result);
        fixture.driver.drive();
        assert_eq!(paste_request(&fixture), Some(id));
        assert_eq!(control.clipboard_bytes_for_test().unwrap().0, id);
        assert!(bytes.upgrade().is_some());
        assert!(fixture.driver.service.drain_notifications().is_empty());
    }
    fixture.command(Command::Hide);
    new.finish(Err("cancelled new read".into()));
    fixture.driver.drive();
    assert!(bytes.upgrade().is_none());
}

#[test]
fn clipboard_completion_during_menu_uses_the_common_deferred_placement_path() {
    let fixture = Fixture::new();
    let preparation = ExternalPreparation::install(&fixture);
    let job = delayed_read(&fixture);
    let id = job.completion.request.id;
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |_, driver| {
        job.finish(Ok(clipboard_dib()));
        driver.drive();
        assert!(
            matches!(driver.engine.borrow().state.as_ref().unwrap().modal(), ModalState::Open { deferred, .. } if deferred.iter().any(|event| matches!(event.unsourced(), Event::Command(Command::Place(_)))))
        );
        let engine = driver.engine.borrow();
        assert!(
            engine
                .state
                .as_ref()
                .unwrap()
                .pending_placements()
                .contains(&id)
        );
        assert!(
            engine.materials.contains_key(&id.0),
            "deferred Place retains its actual material"
        );
        0
    }));
    fixture.command(Command::MenuKey);
    preparation.wait(&fixture);
    assert_eq!(fixture.trace.windows.borrow().len(), 2);
}

#[test]
fn clipboard_read_view_only_result_rejects_but_return_to_movable_continues() {
    for restore in [false, true] {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        let job = delayed_read(&fixture);
        let id = job.completion.request.id;
        fixture.command(Command::SetMode(OperationMode::ViewOnly));
        assert_eq!(paste_request(&fixture), Some(id));
        if restore {
            fixture.command(Command::SetMode(OperationMode::Movable));
        }
        job.finish(Ok(clipboard_dib()));
        if restore {
            fixture.driver.drive();
            preparation.wait(&fixture);
            assert_eq!(fixture.trace.windows.borrow().len(), 2);
        } else {
            fixture.driver.drive();
            assert_eq!(paste_request(&fixture), None);
            assert!(
                fixture
                    .driver
                    .service
                    .drain_notifications()
                    .contains(&RefBoardNotification::Board(Notification::InputRejected))
            );
            assert!(preparation.delivered.try_recv().is_err());
        }
    }
}

#[test]
fn detached_clipboard_read_does_not_keep_shared_alive_and_releases_bytes_without_receiver() {
    let fixture = Fixture::new();
    let job = delayed_read(&fixture);
    // Disconnected receiver while Shared still exists is a different send
    // failure from Weak::upgrade returning None; both release the owned bytes.
    let (orphan, receiver) = crate::ref_board::service::test_channel(fixture.worker.client());
    let control = orphan.0.preparation.clone();
    let request = job.completion.request.clone();
    assert!(control.begin_clipboard(request.id, |_| ()));
    let completion = crate::ref_board::clipboard_read::Completion {
        history: None,
        request,
        token: control.token(),
        control: control.clone(),
        reply: orphan.reply(),
        source: NoticeSource::Board,
    };
    drop(receiver);
    completion.finish(Ok(clipboard_dib()));
    assert!(control.clipboard_bytes_for_test().is_none());
    let shared = Arc::downgrade(&fixture.driver.service.0);
    let control = fixture.driver.service.0.preparation.clone();
    drop(fixture);
    assert!(
        shared.upgrade().is_none(),
        "worker only owns a Weak reply and preparation resources"
    );
    job.finish(Ok(clipboard_dib()));
    assert!(control.clipboard_bytes_for_test().is_none());
}

#[test]
fn board_perf_window_spans_multiple_production_drives_and_external_paint_then_flushes_on_exit() {
    use crate::ref_board::board_perf::{self, Kind, TestSession};
    let fixture = Fixture::new();
    let mut perf = TestSession::new();
    fixture.trace.perf_draw.set(true);
    fixture.key(ItemKey::Right, false);
    fixture.key(ItemKey::Right, false);
    board_perf::measure(Kind::NoticePaint, || ());
    assert!(perf.events().is_empty());
    perf.clock.set(Duration::from_secs(1));
    board_perf::tick();
    let events = perf.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "board_window");
    assert_eq!(events[0].1["stages"]["begin_draw"]["count"], 2);
    assert_eq!(events[0].1["stages"]["notice_paint"]["count"], 1);
    board_perf::measure(Kind::HintPaint, || ());
    perf.finish();
    assert_eq!(perf.events().len(), 2);
    assert_eq!(perf.events()[1].1["final"], true);
    assert_eq!(perf.events()[1].1["stages"]["hint_paint"]["count"], 1);
}

#[test]
fn clipboard_worker_panic_uses_the_same_terminal_completion_and_releases_the_permit() {
    let fixture = Fixture::new();
    let job = delayed_read(&fixture);
    job.run(|| panic!("fake native read panic"));
    assert!(paste_request(&fixture).is_some(), "worker only sends");
    fixture.driver.drive();
    assert_eq!(paste_request(&fixture), None);
    assert!(
        fixture
            .driver
            .service
            .drain_notifications()
            .iter()
            .any(|n| matches!(n, RefBoardNotification::PreparationFailed(_)))
    );
    let next = delayed_read(&fixture);
    next.finish(Err("fake startup failure".into()));
    fixture.driver.drive();
    assert_eq!(paste_request(&fixture), None);
}

#[test]
fn clipboard_read_without_owned_resource_finishes_silently_and_accepts_next_read() {
    let fixture = Fixture::new();
    let job = delayed_read(&fixture);
    fixture
        .driver
        .service
        .0
        .preparation
        .release_clipboard(job.completion.request.id);
    job.finish(Ok(clipboard_dib()));
    fixture.driver.drive();
    assert_eq!(paste_request(&fixture), None);
    assert!(fixture.driver.service.drain_notifications().is_empty());
    let next = delayed_read(&fixture);
    next.finish(Err("fake read failure".into()));
    fixture.driver.drive();
    assert_eq!(paste_request(&fixture), None);
}
fn clipboard_held_bytes(bytes: &crate::clipboard_capture::data::RawClipboardData) -> usize {
    [
        &bytes.png,
        &bytes.dib_v5,
        &bytes.dib,
        &bytes.html,
        &bytes.uri_w,
        &bytes.chromium_source,
    ]
    .into_iter()
    .filter_map(Option::as_ref)
    .map(Vec::len)
    .sum()
}

#[test]
fn paste_single_flight_bounds_real_worker_material_and_bytes_while_store_ack_is_withheld() {
    let fixture = Fixture::new();
    let preparation = ExternalPreparation::install(&fixture);
    let gate = StoreAddGate::arm(&fixture);
    *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| {
        let mut raw = clipboard_dib();
        let dib = raw.dib.as_mut().unwrap();
        dib[4..8].copy_from_slice(&512_i32.to_le_bytes());
        dib[8..12].copy_from_slice(&512_i32.to_le_bytes());
        dib.resize(40 + 512 * 512 * 4, 255);
        Ok(raw)
    }));
    fixture.driver.service.drain_notifications();
    paste_key(&fixture);
    let accepted = preparation
        .delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    fixture.driver.drive();
    gate.wait();
    let (id, bytes) = fixture
        .driver
        .service
        .0
        .preparation
        .clipboard_bytes_for_test()
        .unwrap();
    assert_eq!(id, accepted.request.id);
    assert_eq!(
        bytes.weak_count(),
        2,
        "one ACK-blocked worker material and this test's observer"
    );
    assert_eq!(
        bytes.strong_count(),
        1,
        "only the single resource owns clipboard bytes; ACK-blocked jobs are weak"
    );
    assert_eq!(
        clipboard_held_bytes(&bytes.upgrade().unwrap()),
        40 + 512 * 512 * 4
    );
    for _ in 0..100 {
        paste_key(&fixture);
    }
    let trace = fixture.trace.clone();
    let item = fixture.item;
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |_, driver| {
        for _ in 0..20 {
            driver.dispatch_event(Event::Command(Command::Key {
                item,
                key: ItemKey::V,
                modifiers: Modifiers {
                    ctrl: true,
                    shift: false,
                },
            }));
        }
        assert!(
            matches!(driver.engine.borrow().state.as_ref().unwrap().modal(), ModalState::Open { deferred, .. } if deferred.is_empty())
        );
        assert_eq!(trace.clipboard_reads.get(), 1);
        0
    }));
    fixture.command(Command::MenuKey);
    assert_eq!(fixture.trace.clipboard_reads.get(), 1);
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .paste_request(),
        Some(id)
    );
    assert_eq!(bytes.strong_count(), 1);
    assert_eq!(
        bytes.weak_count(),
        2,
        "repeats must not enqueue more materials"
    );
    assert!(preparation.delivered.try_recv().is_err());
    assert!(
        fixture.driver.service.drain_notifications().is_empty(),
        "ignored repeats must not produce notices"
    );
    drop(gate);
    fixture.settle();
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .paste_request(),
        None
    );
    assert!(bytes.upgrade().is_none());
    *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
    paste_key(&fixture);
    preparation.wait(&fixture);
    assert_eq!(fixture.trace.clipboard_reads.get(), 2);
}

#[test]
fn paste_cancellation_releases_old_bytes_under_ack_and_stale_completions_do_not_clear_new_id() {
    let fixture = Fixture::new();
    let preparation = ExternalPreparation::install(&fixture);
    let first_gate = StoreAddGate::arm(&fixture);
    *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
    paste_key(&fixture);
    let first = preparation
        .delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    fixture.driver.drive();
    first_gate.wait();
    let (_, first_bytes) = fixture
        .driver
        .service
        .0
        .preparation
        .clipboard_bytes_for_test()
        .unwrap();
    fixture.driver.service.0.preparation.cancel(false);
    fixture.driver.drive();
    assert!(first_bytes.upgrade().is_none());
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .paste_request(),
        None
    );
    *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
    paste_key(&fixture);
    let (second, second_bytes) = fixture
        .driver
        .service
        .0
        .preparation
        .clipboard_bytes_for_test()
        .unwrap();
    assert_ne!(second, first.request.id);
    fixture
        .driver
        .dispatch_event(Event::PasteFinished(first.request.id));
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .paste_request(),
        Some(second)
    );
    assert_eq!(second_bytes.strong_count(), 1);
    let second_gate = StoreAddGate::arm(&fixture);
    drop(first_gate);
    let prepared = preparation
        .delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    assert_eq!(prepared.request.id, second);
    fixture.driver.drive();
    second_gate.wait();
    // The first request's REAL Added reply has now been processed. It must not
    // clear either the second logical request or its resource owner.
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .paste_request(),
        Some(second)
    );
    assert_eq!(second_bytes.strong_count(), 1);
    drop(second_gate);
    fixture.settle();
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .paste_request(),
        None
    );
    assert!(second_bytes.upgrade().is_none());
}
impl ExternalPreparation {
    fn install(fixture: &Fixture) -> Self {
        Self::with_first_budget(fixture, None)
    }
    fn with_first_budget(fixture: &Fixture, first_budget: Option<u64>) -> Self {
        let service = fixture.driver.service.clone();
        let (send, delivered) = mpsc::channel();
        let callback = service.clone();
        let first_budget = std::sync::Mutex::new(first_budget);
        let worker = crate::ref_board::prepare_worker::PrepareWorker::start(
            service.0.preparation.clone(),
            None,
            move |mut result| {
                if let Some(budget) = first_budget.lock().unwrap().take() {
                    result.budget_bytes = budget;
                }
                let token = result.token.clone();
                let _ = token.with_current(|| {
                    let placement = result.placement.clone();
                    callback.enqueue(Input::Prepared(result));
                    let _ = send.send(placement);
                });
            },
        )
        .unwrap();
        assert!(
            service
                .replace_prepare_worker_for_test(Some(worker))
                .is_none()
        );
        Self {
            driver: fixture.driver.clone(),
            delivered,
        }
    }
    fn wait(&self, fixture: &Fixture) -> AcceptedPlacement {
        let placement = self
            .delivered
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        fixture.settle();
        placement
    }
}
impl Drop for ExternalPreparation {
    fn drop(&mut self) {
        self.driver.service.0.preparation.cancel(true);
        self.driver.drive();
        if let Some(mut worker) = self.driver.service.replace_prepare_worker_for_test(None) {
            worker.shutdown_and_join();
        }
    }
}

fn pump_drop_inspection(fixture: &Fixture) {
    let input = fixture
        .driver
        .receiver
        .borrow()
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    fixture.driver.service.input_received();
    assert!(matches!(&input, Input::DropPathsReady(_)));
    fixture.driver.accept(input);
    fixture.driver.drive();
}

fn write_drop_bmp(path: &std::path::Path) {
    let dib = clipboard_dib().dib.unwrap();
    let mut bytes = vec![b'B', b'M'];
    bytes.extend_from_slice(&(14_u32 + dib.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&54_u32.to_le_bytes());
    bytes.extend_from_slice(&dib);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn paste_real_clipboard_material_uses_captured_origin_mouse_position_and_closes_read_before_decode()
{
    let fixture = Fixture::new();
    let preparation = ExternalPreparation::install(&fixture);
    let origin = fixture
        .driver
        .accepts_external_input(ExternalInputKind::Paste)
        .unwrap();
    *fixture.trace.clipboard.borrow_mut() = Some(Box::new(move |driver| {
        assert!(driver.engine.try_borrow_mut().is_ok());
        assert!(driver.host.try_borrow_mut().is_ok());
        Ok(clipboard_dib())
    }));
    fixture.command(Command::Key {
        item: fixture.item,
        key: ItemKey::V,
        modifiers: Modifiers {
            ctrl: true,
            shift: false,
        },
    });
    let accepted = preparation.wait(&fixture);
    assert_eq!(accepted.request.source, PlaceSource::Paste);
    assert_eq!(accepted.request.origin, Some(origin));
    assert_eq!(
        accepted.request.position,
        PlacePosition::Drop {
            point: Point {
                x: 1400.0,
                y: 200.0
            },
            monitor: secondary()
        }
    );
    assert_eq!(fixture.trace.clipboard_reads.get(), 1);
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .len(),
        2
    );
}

#[test]
fn paste_pumped_switch_precedes_final_place_and_rejects_the_old_real_clipboard_material() {
    let fixture = Fixture::new();
    let preparation = ExternalPreparation::install(&fixture);
    let other = fixture.other;
    *fixture.trace.clipboard.borrow_mut() = Some(Box::new(move |driver| {
        assert!(driver.engine.try_borrow_mut().is_ok());
        assert!(driver.host.try_borrow_mut().is_ok());
        driver.dispatch_event(Event::Command(Command::Switch(other)));
        Ok(clipboard_dib())
    }));
    fixture.command(Command::Key {
        item: fixture.item,
        key: ItemKey::V,
        modifiers: Modifiers {
            ctrl: true,
            shift: false,
        },
    });
    fixture.settle();
    assert!(preparation.delivered.try_recv().is_err());
    assert!(fixture.driver.engine.borrow().materials.is_empty());
    assert_eq!(
        Store::open_at(&fixture.temp.path().join(DB_NAME))
            .unwrap()
            .load_items(other)
            .unwrap()
            .len(),
        0
    );
    assert_eq!(fixture.trace.clipboard_reads.get(), 1);
    assert_eq!(paste_request(&fixture), None);
    fixture.command(Command::Switch(fixture.workspace));
    fixture.settle();
    *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
    paste_key(&fixture);
    preparation.wait(&fixture);
    assert_eq!(fixture.trace.clipboard_reads.get(), 2);
}

#[test]
fn paste_is_gated_before_read_and_one_shot_errors_notify_once() {
    for gate in 0..3 {
        let fixture = Fixture::new();
        match gate {
            0 => fixture.key(ItemKey::C, false),
            1 => fixture.command(Command::SetMode(OperationMode::ViewOnly)),
            _ => fixture.driver.dispatch_event(Event::ChangesStopped),
        }
        fixture.command(Command::Key {
            item: fixture.item,
            key: ItemKey::V,
            modifiers: Modifiers {
                ctrl: true,
                shift: false,
            },
        });
        assert_eq!(fixture.trace.clipboard_reads.get(), 0);
    }
    for error in ["OpenClipboard: busy", "クリップボードに画像がありません"] {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        fixture.driver.service.drain_notifications();
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(move |_| Err(error.into())));
        fixture.command(Command::Key {
            item: fixture.item,
            key: ItemKey::V,
            modifiers: Modifiers {
                ctrl: true,
                shift: false,
            },
        });
        assert_eq!(fixture.trace.clipboard_reads.get(), 1);
        assert_eq!(
            fixture
                .driver
                .service
                .drain_notifications()
                .iter()
                .filter(|notice| matches!(notice, RefBoardNotification::PreparationFailed(_)))
                .count(),
            1
        );
        assert_eq!(paste_request(&fixture), None);
        assert!(
            fixture
                .driver
                .service
                .0
                .preparation
                .clipboard_bytes_for_test()
                .is_none()
        );
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        paste_key(&fixture);
        preparation.wait(&fixture);
        assert_eq!(fixture.trace.clipboard_reads.get(), 2);
        assert_eq!(paste_request(&fixture), None);
    }
}

#[test]
fn paste_real_decode_failure_releases_request_and_bytes_and_accepts_next_read() {
    for raw in [
        crate::clipboard_capture::data::RawClipboardData::default(),
        crate::clipboard_capture::data::RawClipboardData {
            dib: Some(vec![1, 2, 3]),
            ..Default::default()
        },
    ] {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        fixture.driver.service.drain_notifications();
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(move |_| Ok(raw)));
        paste_key(&fixture);
        let (_, bytes) = fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .unwrap();
        preparation.wait(&fixture);
        assert_eq!(paste_request(&fixture), None);
        assert!(bytes.upgrade().is_none());
        assert_eq!(fixture.trace.windows.borrow().len(), 1);
        assert_eq!(
            fixture
                .driver
                .service
                .drain_notifications()
                .iter()
                .filter(|notice| matches!(notice, RefBoardNotification::PreparationFailed(_)))
                .count(),
            1
        );
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        paste_key(&fixture);
        preparation.wait(&fixture);
        assert_eq!(fixture.trace.clipboard_reads.get(), 2);
        assert_eq!(paste_request(&fixture), None);
    }
}

#[test]
fn paste_final_place_rejection_after_pumped_crop_or_mode_releases_slot_for_next_read() {
    for crop in [false, true] {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        let item = fixture.item;
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(move |driver| {
            driver.dispatch_event(Event::Command(if crop {
                Command::StartCrop(item)
            } else {
                Command::SetMode(OperationMode::ViewOnly)
            }));
            Ok(clipboard_dib())
        }));
        paste_key(&fixture);
        assert_eq!(paste_request(&fixture), None);
        assert!(
            fixture
                .driver
                .service
                .0
                .preparation
                .clipboard_bytes_for_test()
                .is_none()
        );
        assert!(preparation.delivered.try_recv().is_err());
        fixture.command(Command::CancelGesture);
        fixture.command(Command::SetMode(OperationMode::Movable));
        fixture.settle();
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        paste_key(&fixture);
        preparation.wait(&fixture);
        assert_eq!(fixture.trace.clipboard_reads.get(), 2);
        assert_eq!(paste_request(&fixture), None);
    }
}

#[test]
fn paste_real_store_budget_rejection_and_invalid_placement_finish_and_allow_next_read() {
    for budget_rejection in [false, true] {
        let fixture = Fixture::new();
        let preparation =
            ExternalPreparation::with_first_budget(&fixture, budget_rejection.then_some(0));
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        let origin = fixture
            .driver
            .accepts_external_input(ExternalInputKind::Paste)
            .unwrap();
        let monitor = if budget_rejection {
            secondary()
        } else {
            Monitor {
                work_rect: [0, 0, 0, 0],
                ..secondary()
            }
        };
        fixture.command(Command::ReadClipboard {
            request: fixture.driver.service.next_request_id(),
            origin,
            position: PlacePosition::CursorMonitor(monitor),
        });
        let (_, bytes) = fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .unwrap();
        preparation.wait(&fixture);
        assert_eq!(paste_request(&fixture), None);
        assert!(bytes.upgrade().is_none());
        assert_eq!(fixture.trace.windows.borrow().len(), 1);
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        paste_key(&fixture);
        preparation.wait(&fixture);
        assert_eq!(fixture.trace.clipboard_reads.get(), 2);
        assert_eq!(paste_request(&fixture), None);
        assert_eq!(fixture.trace.windows.borrow().len(), 2);
    }
}

#[test]
fn paste_store_failure_finishes_the_matching_request_before_or_without_change_stop() {
    for error in [
        WorkerError::Store(StoreError::Image("injected".into())),
        WorkerError::ChangesStopped,
    ] {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        let gate = StoreAddGate::arm(&fixture);
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        paste_key(&fixture);
        let placement = preparation
            .delivered
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        fixture.driver.drive();
        gate.wait();
        let (_, bytes) = fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .unwrap();
        let stopped = matches!(&error, WorkerError::ChangesStopped);
        fixture
            .driver
            .accept(Input::Store(StoreReply::Added(placement), Err(error)));
        fixture.driver.drive();
        assert_eq!(paste_request(&fixture), None);
        assert!(bytes.upgrade().is_none());
        drop(gate);
        fixture.settle();
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        paste_key(&fixture);
        if stopped {
            assert_eq!(fixture.trace.clipboard_reads.get(), 1);
        } else {
            preparation.wait(&fixture);
            assert_eq!(fixture.trace.clipboard_reads.get(), 2);
        }
        assert_eq!(paste_request(&fixture), None);
    }
}

#[test]
fn paste_lifecycle_cancellation_releases_bytes_before_store_ack_and_keeps_other_gates() {
    // The store has already adopted AddItem. Cancelling the board does not undo
    // that write, but must end the paste and free its original clipboard bytes.
    for exit in 0..10 {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        let gate = StoreAddGate::arm(&fixture);
        *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
        paste_key(&fixture);
        preparation
            .delivered
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        fixture.driver.drive();
        gate.wait();
        let (id, bytes) = fixture
            .driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .unwrap();
        match exit {
            0 => fixture.command(Command::Hide),
            1 => fixture.command(Command::Switch(fixture.other)),
            2 => fixture.command(Command::Switch(fixture.workspace)),
            3 => fixture.driver.dispatch_event(Event::ChangesStopped),
            4 => fixture.command(Command::Shutdown),
            5 => fixture
                .driver
                .dispatch_event(Event::RenderingFailed(RenderFailure::Unavailable)),
            6 => fixture
                .driver
                .dispatch_event(Event::RenderingFailed(RenderFailure::DeviceLost)),
            7 => {
                fixture.driver.service.0.preparation.cancel(false);
                fixture.driver.drive();
            }
            8 => fixture.driver.cleanup(),
            _ => fixture.command(Command::DeleteWorkspace(fixture.workspace)),
        }
        assert_eq!(paste_request(&fixture), None, "exit {exit}");
        assert!(bytes.upgrade().is_none(), "exit {exit}");
        assert!(
            fixture
                .driver
                .service
                .0
                .preparation
                .clipboard_bytes_for_test()
                .is_none()
        );
        drop(gate);
        fixture.settle();
        let reads = fixture.trace.clipboard_reads.get();
        // Stop/close/unavailable are permanent gates, not a busy paste. Cleanup
        // retires its resource owner; a subsequent attempted read also finishes.
        if matches!(exit, 3 | 4 | 5 | 8) {
            paste_key(&fixture);
            assert_eq!(paste_request(&fixture), None);
            assert_eq!(fixture.trace.clipboard_reads.get(), reads);
        } else {
            if exit == 9 {
                // The remaining board has no items; ReadClipboard is the
                // reducer intent independently of an item's native key route.
                fixture.command(Command::Show);
            } else {
                fixture.command(Command::Switch(fixture.workspace));
            }
            fixture.settle();
            let origin = fixture
                .driver
                .accepts_external_input(ExternalInputKind::Paste)
                .unwrap();
            *fixture.trace.clipboard.borrow_mut() = Some(Box::new(|_| Ok(clipboard_dib())));
            fixture.command(Command::ReadClipboard {
                request: fixture.driver.service.next_request_id(),
                origin,
                position: PlacePosition::CursorMonitor(secondary()),
            });
            // A stale terminal receipt never releases this newer resource.
            fixture.driver.dispatch_event(Event::PasteFinished(id));
            preparation.wait(&fixture);
            assert_eq!(fixture.trace.clipboard_reads.get(), reads + 1);
            assert_eq!(paste_request(&fixture), None);
        }
    }
}

#[test]
fn drop_batch_real_file_materials_stagger_then_fit_and_notify_skips_once() {
    for point in [
        Point {
            x: 1400.0,
            y: 200.0,
        },
        Point {
            x: 2399.0,
            y: 899.0,
        },
    ] {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.bmp");
        let b = dir.path().join("b.bmp");
        write_drop_bmp(&a);
        write_drop_bmp(&b);
        let folder = dir.path().join("folder.bmp");
        std::fs::create_dir(&folder).unwrap();
        fixture.driver.service.drain_notifications();
        let origin = fixture
            .driver
            .accepts_external_input(ExternalInputKind::Drop)
            .unwrap();
        fixture.driver.place_drop_paths(
            vec![
                a,
                folder,
                dir.path().join("book.zip"),
                dir.path().join("book.pdf"),
                dir.path().join("movie.mp4"),
                b,
            ],
            point,
            secondary(),
            origin,
        );
        pump_drop_inspection(&fixture);
        for index in 0..2 {
            let accepted = preparation.wait(&fixture);
            assert_eq!(accepted.request.source, PlaceSource::Drop);
            assert_eq!(accepted.request.origin, Some(origin));
            assert_eq!(
                accepted.request.position,
                PlacePosition::Drop {
                    point: crate::ref_board::drop_input::staggered_point(point, index, 144),
                    monitor: secondary()
                }
            );
        }
        let rows = Store::open_at(&fixture.temp.path().join(DB_NAME))
            .unwrap()
            .load_items(fixture.workspace)
            .unwrap();
        assert_eq!(rows.len(), 3);
        for row in rows.iter().filter(|row| row.id != fixture.item) {
            let window = ShownItem::from_row(row).unwrap().window;
            assert!(window.rect.x >= 1200.0 && window.rect.y >= 0.0);
            assert!(
                window.rect.x + window.rect.width <= 2400.0
                    && window.rect.y + window.rect.height <= 900.0
            );
        }
        assert_eq!(
            fixture
                .driver
                .service
                .drain_notifications()
                .iter()
                .filter(|notice| matches!(notice, RefBoardNotification::DropFilesSkipped))
                .count(),
            1
        );
    }
}

#[test]
fn drop_get_data_switch_origin_is_not_replaced_before_real_file_material_admission() {
    for return_to_a in [false, true] {
        let fixture = Fixture::new();
        let preparation = ExternalPreparation::install(&fixture);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bmp");
        write_drop_bmp(&path);
        let origin = fixture
            .driver
            .accepts_external_input(ExternalInputKind::Drop)
            .unwrap();
        // GetData can pump exactly this switch before returning its owned paths.
        fixture.command(Command::Switch(fixture.other));
        fixture.settle();
        if return_to_a {
            fixture.command(Command::Switch(fixture.workspace));
            fixture.settle();
        }
        fixture.driver.place_drop_paths(
            vec![path],
            Point {
                x: 1400.0,
                y: 200.0,
            },
            secondary(),
            origin,
        );
        pump_drop_inspection(&fixture);
        fixture.settle();
        assert!(preparation.delivered.try_recv().is_err());
        assert!(fixture.driver.engine.borrow().materials.is_empty());
        assert!(
            Store::open_at(&fixture.temp.path().join(DB_NAME))
                .unwrap()
                .load_items(fixture.other)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            Store::open_at(&fixture.temp.path().join(DB_NAME))
                .unwrap()
                .load_items(fixture.workspace)
                .unwrap()
                .len(),
            1
        );
    }
}

struct MutableScreens {
    monitors: Rc<RefCell<Vec<Monitor>>>,
    queries: Rc<RefCell<Vec<geometry::WindowGeometry>>>,
}

#[test]
fn redraw_uses_adopted_runtime_dpi_without_another_monitor_query() {
    let monitors = Rc::new(RefCell::new(vec![Monitor {
        dpi: 144,
        ..primary()
    }]));
    let queries = Rc::new(RefCell::new(Vec::new()));
    let f = Fixture::with_placement_and_screens(
        Placement {
            x: 100,
            y: 100,
            scale: 1.0,
            dpi: 96,
            monitor_device: primary().device,
            monitor_work_rect: primary().work_rect,
        },
        Box::new(MutableScreens {
            monitors,
            queries: queries.clone(),
        }),
    );
    assert_eq!(f.shown().monitor.dpi, 144);
    queries.borrow_mut().clear();
    f.trace.draw_events.borrow_mut().clear();
    let rect = f.shown().window.rect;
    translated_pointer(
        &f,
        crate::ref_board::item_input::MOUSE_MOVE,
        Point {
            x: rect.x + rect.width / 2.0,
            y: rect.y + rect.height / 2.0,
        },
        false,
    );
    f.command(Command::SetOpacity {
        item: f.item,
        opacity: 0.5,
    });
    f.settle();
    let frames: Vec<_> = f
        .trace
        .draw_events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            DrawEvent::Draw(frame) => Some(frame.clone()),
            _ => None,
        })
        .collect();
    assert!(!frames.is_empty());
    assert!(
        frames
            .iter()
            .all(|frame| frame.dpi == 144 && frame.grips == geometry::GripMetrics::assumed(144))
    );
    assert!(
        queries.borrow().is_empty(),
        "drawing must not add ScreenSource surveys"
    );
}

impl ScreenSource for MutableScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(self.monitors.borrow().clone())
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Ok(self.monitors.borrow()[0].clone())
    }
    fn monitor_for(&mut self, window: geometry::WindowGeometry) -> Result<Monitor, String> {
        self.queries.borrow_mut().push(window);
        Ok(self.monitors.borrow()[0].clone())
    }
}

#[test]
fn restored_item_uses_current_monitor_without_rescaling_saved_physical_geometry() {
    let placement = Placement {
        x: 100,
        y: 100,
        scale: 1.5,
        monitor_device: "saved-monitor".into(),
        monitor_work_rect: [0, 0, 2400, 1800],
        dpi: 192,
    };
    let fixture = Fixture::with_placement_and_screens(placement.clone(), Box::new(Screens));
    let shown = fixture.shown();
    assert_eq!(shown.monitor, primary());
    assert_eq!(shown.placement, placement);
    assert_eq!(shown.window.scale, 1.5);
    assert_eq!(
        shown.window.rect,
        Rect {
            x: 100.0,
            y: 100.0,
            width: 120.0,
            height: 60.0
        }
    );
    assert_eq!(fixture.trace.windows.borrow()[0].window, shown.window);
    assert_eq!(fixture.saved().placement, placement);

    fixture.key(ItemKey::C, false);
    fixture.driver.dispatch_event(Event::DpiChanged {
        item: fixture.item,
        suggested: Rect {
            x: 1400.0,
            y: 100.0,
            width: 180.0,
            height: 90.0,
        },
        monitor: secondary(),
    });
    assert_eq!(fixture.gesture(), Gesture::Idle);
    assert_eq!(
        fixture.shown().window.scale,
        2.25,
        "crop cancellation uses current 96 DPI, not saved 192 DPI"
    );
    assert_eq!(fixture.saved().placement, placement);
}

#[test]
fn display_change_updates_runtime_work_area_only_and_crop_uses_it() {
    let monitors = Rc::new(RefCell::new(vec![primary()]));
    let queries = Rc::new(RefCell::new(Vec::new()));
    let placement = Placement {
        x: 100,
        y: 100,
        scale: 10.0,
        monitor_device: primary().device,
        monitor_work_rect: primary().work_rect,
        dpi: 96,
    };
    let fixture = Fixture::with_placement_and_screens(
        placement.clone(),
        Box::new(MutableScreens {
            monitors: monitors.clone(),
            queries: queries.clone(),
        }),
    );
    let original = fixture.shown();
    let current = Monitor {
        work_rect: [0, 0, 300, 200],
        ..primary()
    };
    monitors.borrow_mut()[0] = current.clone();
    queries.borrow_mut().clear();
    fixture.driver.display_changed();
    let shown = fixture.shown();
    assert_eq!(*queries.borrow(), [original.window]);
    assert_eq!(shown.monitor, current);
    assert_eq!(shown.window, original.window);
    assert_eq!(shown.placement, placement);
    assert!(fixture.trace.effects.borrow().is_empty());
    assert_eq!(fixture.saved().placement, placement);

    let expected = geometry::enter_crop(
        shown.image_size,
        &shown.view,
        shown.window,
        current.work_area(),
    )
    .unwrap();
    fixture.key(ItemKey::C, false);
    let Gesture::Cropping { edit, .. } = fixture.gesture() else {
        panic!("crop did not start")
    };
    assert_eq!(edit.session, expected);
    assert_eq!(edit.monitor, current);
    assert!(edit.session.editor.scale < original.window.scale);
    assert_eq!(fixture.saved().placement, placement);
}

fn drag_cancel_requeries_changed_work_area(capture_lost: bool) {
    for resize in [false, true] {
        let monitors = Rc::new(RefCell::new(vec![primary()]));
        let queries = Rc::new(RefCell::new(Vec::new()));
        let fixture = Fixture::with_placement_and_screens(
            Placement {
                scale: 10.0,
                x: 100,
                y: 100,
                monitor_device: primary().device,
                monitor_work_rect: primary().work_rect,
                dpi: 96,
            },
            Box::new(MutableScreens {
                monitors: monitors.clone(),
                queries: queries.clone(),
            }),
        );
        let saved = fixture.saved();
        let original = fixture.shown();
        let anchor = Point {
            x: original.window.rect.x + original.window.rect.width * if resize { 1.0 } else { 0.5 },
            y: original.window.rect.y + original.window.rect.height * 0.5,
        };
        fixture.down(anchor);
        assert_eq!(matches!(fixture.gesture(), Gesture::Resizing(..)), resize);
        assert_eq!(matches!(fixture.gesture(), Gesture::Moving(_)), !resize);
        let token = fixture.token();
        fixture.command(Command::PointerMove {
            item: fixture.item,
            point: Point {
                x: anchor.x + 40.0,
                y: anchor.y + 20.0,
            },
        });
        assert_ne!(fixture.shown().window, original.window);
        let current = Monitor {
            work_rect: [0, 0, 300, 200],
            ..primary()
        };
        monitors.borrow_mut()[0] = current.clone();
        fixture.driver.display_changed();
        assert_eq!(fixture.shown().monitor, current);
        queries.borrow_mut().clear();
        fixture.trace.effects.borrow_mut().clear();

        if capture_lost {
            fixture.driver.dispatch_event(Event::CaptureLost { token });
        } else {
            fixture.command(Command::CancelGesture);
        }
        assert_eq!(fixture.gesture(), Gesture::Idle);
        assert_eq!(
            *queries.borrow(),
            [original.window],
            "query the applied restore rectangle after SetWindow"
        );
        assert_eq!(
            fixture.shown().monitor,
            current,
            "do not retain drag.original_monitor after cancellation"
        );
        assert_eq!(fixture.shown().window, original.window);
        assert_eq!(fixture.shown().placement, original.placement);
        assert_eq!(fixture.trace.windows.borrow()[0].window, original.window);
        assert_eq!(
            fixture.saved(),
            saved,
            "cancellation's monitor query must not save"
        );

        let expected = geometry::enter_crop(
            original.image_size,
            &original.view,
            original.window,
            current.work_area(),
        )
        .unwrap();
        fixture.key(ItemKey::C, false);
        let Gesture::Cropping { edit, .. } = fixture.gesture() else {
            panic!("crop did not start")
        };
        assert_eq!(edit.session, expected);
        assert_eq!(edit.monitor, current);
        assert!(edit.session.editor.scale < original.window.scale);
        assert_eq!(fixture.saved(), saved);
    }
}

#[test]
fn cancel_gesture_requeries_current_monitor_after_restoring_move_and_resize() {
    drag_cancel_requeries_changed_work_area(false);
}

#[test]
fn capture_lost_requeries_current_monitor_after_restoring_move_and_resize() {
    drag_cancel_requeries_changed_work_area(true);
}

#[test]
fn escape_crop_cancel_requeries_current_monitor_without_saving() {
    let monitors = Rc::new(RefCell::new(vec![primary()]));
    let queries = Rc::new(RefCell::new(Vec::new()));
    let fixture = Fixture::with_placement_and_screens(
        Placement {
            x: 100,
            y: 100,
            scale: 10.0,
            monitor_device: primary().device,
            monitor_work_rect: primary().work_rect,
            dpi: 96,
        },
        Box::new(MutableScreens {
            monitors: monitors.clone(),
            queries: queries.clone(),
        }),
    );
    fixture.command(Command::SetView {
        item: fixture.item,
        view: ItemView {
            crop: NormRect {
                left: 0.25,
                right: 0.75,
                ..NormRect::default()
            },
            ..ItemView::default()
        },
    });
    let saved = fixture.saved();
    let original = fixture.shown();
    fixture.key(ItemKey::C, false);
    assert_ne!(fixture.shown().window, original.window);
    let current = Monitor {
        work_rect: [0, 0, 300, 200],
        ..primary()
    };
    monitors.borrow_mut()[0] = current.clone();
    fixture.driver.display_changed();
    queries.borrow_mut().clear();
    fixture.key(ItemKey::Escape, false);
    assert_eq!(fixture.gesture(), Gesture::Idle);
    assert_eq!(*queries.borrow(), [original.window]);
    assert_eq!(fixture.shown().monitor, current);
    assert_eq!(fixture.shown().window, original.window);
    assert_eq!(fixture.trace.windows.borrow()[0].window, original.window);
    assert!(fixture.trace.preview_crops.borrow().is_empty());
    assert_eq!(fixture.saved(), saved);
}

#[test]
fn creation_monitor_query_follows_synchronous_dpi_results_and_final_window() {
    let fixture = Fixture::new();
    let saved = fixture.saved();
    fixture.command(Command::Hide);
    let item = fixture.item;
    fixture.inject(Trigger::Create, move |driver| {
        driver.window_event(Event::DpiChanged {
            item,
            suggested: Rect {
                x: 1400.0,
                y: 100.0,
                width: 120.0,
                height: 60.0,
            },
            monitor: secondary(),
        });
    });
    fixture.command(Command::Show);
    fixture.settle();
    let shown = fixture.shown();
    assert_eq!(shown.monitor, secondary());
    assert_eq!(shown.window.rect.x, 1400.0);
    assert_eq!(shown.window.scale, 1.5);
    assert_eq!(fixture.trace.windows.borrow()[0].window, shown.window);
    assert_eq!(fixture.saved(), saved);
}

#[test]
fn created_item_refreshes_runtime_monitors_for_each_current_window() {
    let fixture = Fixture::new();
    let saved = fixture.saved();
    // A duplicated row retains its saved monitor metadata; its actual placement
    // is resolved only after CreateItemWindow has applied the native geometry.
    let mut row = saved.clone();
    row.id = ItemId(fixture.item.0 + 100);
    row.placement.x = 1400;
    row.placement.monitor_device = "old-monitor".into();
    row.placement.dpi = 192;
    let origin = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .origin()
        .unwrap();
    fixture.driver.accept(Input::Store(
        StoreReply::Duplicated(origin),
        Ok(Response::Duplicated(Some(row.clone()))),
    ));
    fixture.driver.drive();
    let shown = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .shown_items()
        .to_vec();
    assert_eq!(shown.len(), 2);
    assert_eq!(
        shown
            .iter()
            .find(|item| item.id == fixture.item)
            .unwrap()
            .monitor,
        primary()
    );
    let created = shown.iter().find(|item| item.id == row.id).unwrap();
    assert_eq!(created.monitor, secondary());
    assert_eq!(created.placement, row.placement);
    assert_eq!(created.window, ShownItem::from_row(&row).unwrap().window);
    assert_eq!(fixture.saved(), saved);
}

fn assert_close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}
fn assert_saved_window(fixture: &Fixture) -> ItemRow {
    let shown = fixture.shown();
    let row = fixture.saved();
    assert_eq!(row.placement.x, shown.window.rect.x.round() as i32);
    assert_eq!(row.placement.y, shown.window.rect.y.round() as i32);
    assert_close(row.placement.scale, shown.window.scale);
    assert_eq!(row.placement.monitor_device, shown.monitor.device);
    assert_eq!(row.placement.dpi, shown.monitor.dpi);
    assert_eq!(
        geometry::window_geometry(
            row.image_size,
            &row.view,
            Point {
                x: f64::from(row.placement.x),
                y: f64::from(row.placement.y)
            },
            row.placement.scale
        )
        .unwrap(),
        shown.window
    );
    row
}

#[test]
fn delayed_capture_loss_cannot_cancel_a_resize_queued_after_release() {
    let fixture = Fixture::new();
    fixture.down(Point { x: 140.0, y: 120.0 });
    let old = fixture.token();
    let item = fixture.item;
    fixture.inject(Trigger::Release, move |driver| {
        driver.dispatch_event(Event::Command(Command::PointerDown {
            item,
            point: Point { x: 180.0, y: 120.0 },
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: false,
        }));
        // This is the previous acquisition's delayed external message, after
        // the new PointerDown in the FIFO, rather than a synchronous result.
        driver.dispatch_event(Event::CaptureLost { token: old });
    });
    fixture.command(Command::PointerUp);
    assert!(matches!(fixture.gesture(), Gesture::Resizing(..)));
    let current = fixture.token();
    assert_ne!(old, current);
    assert_eq!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .filter(|effect| matches!(effect, Effect::ReleaseCapture))
            .count(),
        1
    );
    fixture
        .driver
        .dispatch_event(Event::CaptureLost { token: current });
    assert_eq!(fixture.gesture(), Gesture::Idle);
}

#[test]
fn each_crop_frame_drag_has_its_own_capture_and_loss_restores_only_that_drag() {
    let fixture = Fixture::new();
    fixture.key(ItemKey::C, false);
    fixture.down(Point { x: 180.0, y: 120.0 });
    let old = fixture.token();
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point { x: 160.0, y: 120.0 },
    });
    let item = fixture.item;
    fixture.inject(Trigger::Release, move |driver| {
        driver.dispatch_event(Event::Command(Command::PointerDown {
            item,
            point: Point { x: 160.0, y: 120.0 },
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: false,
        }));
        driver.dispatch_event(Event::CaptureLost { token: old });
    });
    fixture.command(Command::PointerUp);
    let current = fixture.token();
    assert_ne!(old, current);
    assert!(matches!(
        fixture.gesture(),
        Gesture::Cropping { drag: Some(_), .. }
    ));
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point { x: 140.0, y: 120.0 },
    });
    fixture
        .driver
        .dispatch_event(Event::CaptureLost { token: current });
    assert!(
        matches!(fixture.gesture(), Gesture::Cropping { edit, drag: None } if (edit.crop.right - 0.75).abs() < 1e-9)
    );
    assert_eq!(fixture.saved().view.crop, NormRect::default());
}

#[test]
fn synchronous_dpi_result_precedes_a_pointer_up_queued_during_set_window() {
    let fixture = Fixture::new();
    fixture.down(Point { x: 140.0, y: 120.0 });
    let item = fixture.item;
    let suggested = Rect {
        x: 1300.0,
        y: 100.0,
        width: 120.0,
        height: 60.0,
    };
    fixture.inject(Trigger::Window, move |driver| {
        assert!(driver.engine.try_borrow_mut().is_ok());
        assert_eq!(driver.accepts_external_input(ExternalInputKind::Drop), None);
        assert_eq!(
            driver.cursor_for(item, Point { x: 150.0, y: 120.0 }),
            CursorKind::Arrow
        );
        driver.dispatch_event(Event::Command(Command::PointerUp));
        driver.window_event(Event::DpiChanged {
            item,
            suggested,
            monitor: secondary(),
        });
    });
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point { x: 150.0, y: 120.0 },
    });
    assert_eq!(fixture.gesture(), Gesture::Idle);
    assert_eq!(fixture.shown().window.rect, suggested);
    let row = assert_saved_window(&fixture);
    assert_eq!(row.placement.monitor_device, "secondary");
    assert_close(row.placement.scale, 1.5);
    let effects = fixture.trace.effects.borrow();
    let dpi = effects
        .iter()
        .position(
            |effect| matches!(effect, Effect::SetWindow { window, .. } if window.rect == suggested),
        )
        .unwrap();
    let release = effects
        .iter()
        .position(|effect| matches!(effect, Effect::ReleaseCapture))
        .unwrap();
    assert!(dpi < release);
}

#[test]
fn arrow_and_gather_save_the_final_dpi_window_in_the_destination_monitor() {
    for gather in [false, true] {
        let fixture = Fixture::new();
        let item = fixture.item;
        let suggested = Rect {
            x: 1300.0,
            y: 100.0,
            width: 120.0,
            height: 60.0,
        };
        fixture.inject(Trigger::Window, move |driver| {
            driver.window_event(Event::DpiChanged {
                item,
                suggested,
                monitor: secondary(),
            });
        });
        if gather {
            fixture.command(Command::GatherAll);
        } else {
            fixture.key(ItemKey::Right, false);
        }
        assert_eq!(fixture.shown().window.rect, suggested);
        let row = assert_saved_window(&fixture);
        assert_eq!(row.placement.monitor_device, "secondary");
        assert_eq!(row.placement.dpi, 144);
    }
}

#[test]
fn crop_commit_persists_crop_and_post_effect_dpi_placement_together() {
    let fixture = Fixture::new();
    fixture.key(ItemKey::C, false);
    assert!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .any(|effect| matches!(effect, Effect::BeginCropPreview { .. }))
    );
    fixture.down(Point { x: 180.0, y: 120.0 });
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point { x: 160.0, y: 120.0 },
    });
    fixture.command(Command::PointerUp);
    let item = fixture.item;
    let suggested = Rect {
        x: 1300.0,
        y: 100.0,
        width: 90.0,
        height: 60.0,
    };
    fixture.inject(Trigger::Window, move |driver| {
        driver.window_event(Event::DpiChanged {
            item,
            suggested,
            monitor: secondary(),
        });
    });
    fixture.key(ItemKey::Enter, false);
    assert_eq!(fixture.gesture(), Gesture::Idle);
    assert_eq!(fixture.shown().window.rect, suggested);
    let row = assert_saved_window(&fixture);
    assert_close(row.view.crop.right, 0.75);
    assert_close(row.placement.scale, 1.5);
    assert_eq!(row.placement.monitor_device, "secondary");
    assert!(fixture.trace.effects.borrow().iter().any(
        |effect| matches!(effect, Effect::EndCropPreview { view, .. } if view.crop == row.view.crop)
    ));
}

#[test]
fn item_intents_use_latest_geometry_and_view_for_every_operation() {
    let fixture = Fixture::new();
    fixture.down(Point { x: 140.0, y: 120.0 });
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point { x: 150.0, y: 125.0 },
    });
    fixture.command(Command::PointerUp);
    assert_eq!(
        fixture.shown().window.rect,
        Rect {
            x: 110.0,
            y: 105.0,
            width: 80.0,
            height: 40.0
        }
    );
    fixture.down(Point { x: 190.0, y: 145.0 });
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point { x: 230.0, y: 165.0 },
    });
    fixture.command(Command::PointerUp);
    assert_eq!(
        fixture.shown().window.rect,
        Rect {
            x: 110.0,
            y: 105.0,
            width: 120.0,
            height: 60.0
        }
    );
    let pivot = Point { x: 170.0, y: 135.0 };
    fixture.command(Command::Wheel {
        item: fixture.item,
        notches: 1,
        point: pivot,
        ctrl: false,
    });
    let zoomed = fixture.shown().window;
    assert_close((pivot.x - zoomed.rect.x) / zoomed.rect.width, 0.5);
    assert_close((pivot.y - zoomed.rect.y) / zoomed.rect.height, 0.5);
    assert_close(zoomed.scale, 1.65);
    fixture.key(ItemKey::Two, false);
    assert_close(fixture.shown().window.rect.width, zoomed.rect.height);
    fixture.key(ItemKey::Two, false);
    assert_eq!(fixture.shown().view.rotation, Rotation90::Deg180);
    assert_close(fixture.shown().window.rect.width, zoomed.rect.width);
    for _ in 0..2 {
        fixture.command(Command::Wheel {
            item: fixture.item,
            notches: -1,
            point: pivot,
            ctrl: true,
        });
    }
    assert_eq!(fixture.shown().view.opacity, 0.9);
    fixture.key(ItemKey::Three, false);
    fixture.key(ItemKey::Three, false);
    fixture.key(ItemKey::Four, false);
    assert!(!fixture.shown().view.flip_h);
    assert!(fixture.shown().view.flip_v);
    fixture.key(ItemKey::Right, true);
    fixture.key(ItemKey::Up, false);
    assert_close(fixture.shown().window.rect.x, zoomed.rect.x + 10.0);
    assert_close(fixture.shown().window.rect.y, zoomed.rect.y - 1.0);
    let row = fixture.saved();
    assert_eq!(row.view, fixture.shown().view);
    assert_close(row.placement.scale, fixture.shown().window.scale);
    assert_eq!(
        row.placement.x,
        fixture.shown().window.rect.x.round() as i32
    );
}

#[test]
fn both_menu_owners_allow_reentry_and_replay_deferred_input_before_selection() {
    for item_menu in [false, true] {
        let fixture = Fixture::new();
        let workspace = fixture.workspace;
        *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
            assert_eq!(driver.accepts_external_input(ExternalInputKind::Drop), None);
            driver.dispatch_event(Event::Command(Command::Hide));
            assert!(
                matches!(driver.engine.borrow().state.as_ref().unwrap().display(), RuntimeDisplayState::Shown { workspace: current, .. } if current == workspace)
            );
            assert!(
                matches!(driver.engine.borrow().state.as_ref().unwrap().modal(), ModalState::Open { deferred, .. } if deferred.len() == 1)
            );
            entries
                .iter()
                .find(|entry| {
                    entry.command()
                        == Some(&if item_menu {
                            Command::Hide
                        } else {
                            Command::ToggleDisplay
                        })
                })
                .unwrap()
                .id
        }));
        fixture.command(if item_menu {
            Command::ItemMenu {
                item: fixture.item,
                point: Point { x: 0.0, y: 0.0 },
            }
        } else {
            Command::MenuKey
        });
        fixture.settle();
        let state = fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .clone();
        assert_eq!(state.modal(), &ModalState::None);
        if item_menu {
            assert_eq!(state.display(), RuntimeDisplayState::Hidden(workspace));
        } else {
            assert!(
                matches!(state.display(), RuntimeDisplayState::Shown { workspace: current, phase: ShownPhase::Ready } if current == workspace)
            );
        }
        assert_eq!(
            *fixture.trace.menu_owners.borrow(),
            [if item_menu {
                MenuOwner::Item {
                    item: fixture.item,
                    point: Point { x: 0.0, y: 0.0 },
                }
            } else {
                MenuOwner::Hotkey
            }]
        );
    }
}

#[test]
fn item_menu_reset_crop_and_opacity_preserve_rotation_deferred_before_selection() {
    for reset in [false, true] {
        let fixture = Fixture::new();
        let view = ItemView {
            crop: NormRect {
                left: 0.25,
                right: 0.75,
                ..NormRect::default()
            },
            flip_h: true,
            opacity: 0.8,
            ..ItemView::default()
        };
        fixture.command(Command::SetView {
            item: fixture.item,
            view: view.clone(),
        });
        let saved = fixture.saved();
        let original = fixture.shown();
        let item = fixture.item;
        *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
            let expected = if reset {
                Command::ResetCrop(item)
            } else {
                Command::SetOpacity { item, opacity: 0.5 }
            };
            let id = if reset { 2 } else { 103 };
            assert_eq!(menu_selection(entries, id), MenuSelection::Board(expected));
            driver.dispatch_event(Event::Command(Command::Key {
                item,
                key: ItemKey::Two,
                modifiers: Modifiers::default(),
            }));
            assert_eq!(
                driver.engine.borrow().state.as_ref().unwrap().shown_items()[0]
                    .view
                    .rotation,
                Rotation90::Deg0
            );
            id
        }));
        fixture.command(Command::ItemMenu {
            item,
            point: Point {
                x: -500.0,
                y: 250.0,
            },
        });
        fixture.settle();
        let expected = ItemView {
            rotation: Rotation90::Deg90,
            crop: if reset {
                NormRect::default()
            } else {
                view.crop
            },
            opacity: if reset { view.opacity } else { 0.5 },
            ..view
        };
        assert_eq!(fixture.shown().view, expected);
        assert_eq!(fixture.saved().view, expected);
        let rotated = ItemView {
            rotation: Rotation90::Deg90,
            ..original.view.clone()
        };
        let rotated_window = geometry::window_geometry(
            original.image_size,
            &rotated,
            Point {
                x: original.window.rect.x,
                y: original.window.rect.y,
            },
            original.window.scale,
        )
        .unwrap();
        let window = if reset {
            geometry::reset_crop(original.image_size, &rotated, rotated_window).unwrap()
        } else {
            rotated_window
        };
        let placement = if reset {
            Screens.monitor_for(window).unwrap().placement(window)
        } else {
            saved.placement
        };
        assert_eq!(fixture.shown().window, window);
        assert_eq!(fixture.saved().placement, placement);
        assert_eq!(fixture.shown().placement, placement);
        assert_eq!(fixture.trace.menu_owners.borrow().len(), 1);
    }
}

#[test]
fn reset_crop_driver_saves_expanded_window_and_preserves_visible_region_without_fitting() {
    let fixture = Fixture::new();
    fixture.command(Command::SetView {
        item: fixture.item,
        view: ItemView {
            crop: NormRect {
                left: 0.25,
                top: 0.25,
                right: 0.75,
                bottom: 0.75,
            },
            rotation: Rotation90::Deg270,
            flip_h: true,
            flip_v: true,
            opacity: 0.7,
        },
    });
    let shown = fixture.shown();
    let window = geometry::window_geometry(
        shown.image_size,
        &shown.view,
        Point { x: -15.0, y: 5.0 },
        20.0,
    )
    .unwrap();
    fixture.command(Command::CommitPlacement {
        item: fixture.item,
        window,
        monitor: primary(),
    });
    fixture.settle();
    let before = fixture.shown();
    fixture.command(Command::ResetCrop(fixture.item));
    let saved = fixture.saved();
    let after = fixture.shown();
    let bounds = geometry::transformed_bounds(before.image_size, &before.view).unwrap();
    assert_eq!(
        after.view,
        ItemView {
            crop: NormRect::default(),
            ..before.view
        }
    );
    assert_eq!(after.window.scale, before.window.scale);
    assert_eq!(
        Rect {
            x: after.window.rect.x + bounds.x * after.window.scale,
            y: after.window.rect.y + bounds.y * after.window.scale,
            width: bounds.width * after.window.scale,
            height: bounds.height * after.window.scale,
        },
        before.window.rect
    );
    assert!(after.window.rect.height > primary().work_area().height);
    assert!(after.window.rect.x < 0.0 && after.window.rect.y < 0.0);
    assert_eq!(saved.placement, primary().placement(after.window));
    assert_eq!(saved.placement, after.placement);
    assert_eq!(saved.view, after.view);
    fixture.trace.effects.borrow_mut().clear();
    fixture.command(Command::ResetCrop(fixture.item));
    assert!(fixture.trace.effects.borrow().is_empty());
}

#[test]
fn item_menu_topmost_toggle_uses_state_after_deferred_changes() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace;
    let item = fixture.item;
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
        assert_eq!(
            menu_selection(entries, 10),
            MenuSelection::Board(Command::ToggleItemTopmost(item))
        );
        driver.dispatch_event(Event::Command(Command::SetTopmost {
            workspace,
            topmost: false,
        }));
        10
    }));
    fixture.command(Command::ItemMenu {
        item,
        point: Point { x: 100.0, y: 100.0 },
    });
    fixture.settle();
    assert!(
        fixture
            .driver
            .engine
            .borrow()
            .snapshot
            .workspaces
            .iter()
            .find(|ws| ws.id == workspace)
            .unwrap()
            .topmost
    );
    assert!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .any(|effect| matches!(effect, Effect::ApplyTopmost(false)))
    );
    assert!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .any(|effect| matches!(effect, Effect::ApplyTopmost(true)))
    );
}

#[test]
fn item_menu_filtered_hotkey_ends_the_common_loop_before_replaying_selection() {
    use crate::ref_board::hotkey_runtime::{
        HOTKEY_MESSAGE, MENU_MESSAGE_CONTEXT, menu_hotkey_input,
    };
    let fixture = Fixture::new();
    let view = ItemView {
        crop: NormRect {
            left: 0.25,
            ..NormRect::default()
        },
        ..ItemView::default()
    };
    fixture.command(Command::SetView {
        item: fixture.item,
        view: view.clone(),
    });
    let item = fixture.item;
    let trace = fixture.trace.clone();
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
        assert_eq!(
            menu_selection(entries, 2),
            MenuSelection::Board(Command::ResetCrop(item))
        );
        let action = menu_hotkey_input(MENU_MESSAGE_CONTEXT, 42, 42, HOTKEY_MESSAGE, 3).unwrap();
        driver.dispatch_hotkey(action);
        assert_eq!(trace.menu_ends.get(), 1);
        assert!(matches!(
            driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Closing {
                owner: MenuOwner::Item { .. },
                ..
            }
        ));
        assert_eq!(
            driver.engine.borrow().state.as_ref().unwrap().mode(),
            OperationMode::Movable
        );
        2
    }));
    fixture.command(Command::ItemMenu {
        item,
        point: Point { x: 100.0, y: 100.0 },
    });
    fixture.settle();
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
        fixture.shown().view,
        view,
        "selection is re-gated after deferred mode change"
    );
    assert_eq!(fixture.trace.menu_ends.get(), 1);
    assert_eq!(fixture.trace.menu_owners.borrow().len(), 1);
}

#[test]
fn item_menu_copy_reserves_latest_deferred_view_at_adoption() {
    let fixture = Fixture::new();
    let item = fixture.item;
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
        assert_eq!(
            menu_selection(entries, 8),
            MenuSelection::Board(Command::CopyItem(item))
        );
        driver.dispatch_event(Event::Command(Command::Key {
            item,
            key: ItemKey::Two,
            modifiers: Modifiers::default(),
        }));
        assert!(driver.engine.try_borrow_mut().is_ok());
        8
    }));
    fixture.command(Command::ItemMenu {
        item,
        point: Point { x: 100.0, y: 100.0 },
    });
    fixture.settle();
    let copies = fixture.trace.copies.borrow();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].0, fixture.shown().image_hash);
    assert_eq!(copies[0].1, fixture.shown().view);
    assert_eq!(copies[0].1.rotation, Rotation90::Deg90);
    assert!(copies[0].2 > 0);
}

#[test]
fn switch_before_drop_and_switch_during_data_read_both_reject_the_old_origin() {
    for queued in [false, true] {
        let fixture = Fixture::new();
        let origin = fixture
            .driver
            .accepts_external_input(ExternalInputKind::Drop)
            .unwrap();
        let request = PlaceRequest {
            id: fixture.driver.service.next_request_id(),
            source: PlaceSource::Drop,
            position: PlacePosition::Drop {
                point: Point { x: 140.0, y: 120.0 },
                monitor: primary(),
            },
            origin: Some(origin),
        };
        fixture.driver.service.drain_notifications();
        if queued {
            fixture
                .driver
                .service
                .enqueue(Input::Event(Event::Command(Command::Switch(fixture.other))));
            fixture
                .driver
                .service
                .enqueue(Input::Event(Event::Command(Command::Place(request))));
            fixture.driver.drive();
        } else {
            // The origin was captured at Drop entry; message pumping in GetData
            // can process this switch before GetData returns its material.
            fixture.command(Command::Switch(fixture.other));
            fixture.command(Command::Place(request));
        }
        fixture.settle();
        assert_eq!(
            fixture.driver.service.drain_notifications(),
            [RefBoardNotification::Board(Notification::InputRejected)]
        );
        assert!(
            fixture
                .driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .shown_items()
                .is_empty()
        );
        let store = Store::open_at(&fixture.temp.path().join(DB_NAME)).unwrap();
        assert_eq!(store.load_items(fixture.workspace).unwrap().len(), 1);
        assert!(store.load_items(fixture.other).unwrap().is_empty());
    }
}

#[test]
fn deferred_add_and_duplicate_rows_are_delivered_only_on_adoption_and_then_released() {
    for duplicate in [false, true] {
        for hide_before_reply in [false, true] {
            let fixture = Fixture::new();
            let origin = fixture
                .driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .origin()
                .unwrap();
            let workspace = fixture.workspace;
            let item = fixture.item;
            let store = fixture.worker.client();
            let trace = fixture.trace.clone();
            *fixture.trace.menu.borrow_mut() = Some(Box::new(move |_, driver| {
                if hide_before_reply {
                    driver.dispatch_event(Event::Command(Command::Hide));
                }
                let (request, reply) = if duplicate {
                    (Request::DuplicateItem(item), StoreReply::Duplicated(origin))
                } else {
                    let placement = AcceptedPlacement {
                        workspace,
                        request: PlaceRequest {
                            id: driver.service.next_request_id(),
                            source: PlaceSource::Main,
                            position: PlacePosition::CursorMonitor(primary()),
                            origin: Some(origin),
                        },
                    };
                    (
                        Request::AddItem {
                            workspace,
                            image: image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
                                .into(),
                            source_label: "menu reply".into(),
                            item: NewItem::default(),
                            budget_bytes: 1_000_000,
                        },
                        StoreReply::Added(placement),
                    )
                };
                submit(&driver.service, request, reply, None);
                store_barrier(&store);
                driver.drive();
                assert_eq!(driver.engine.borrow().item_rows.len(), 1);
                assert_eq!(
                    trace.loads.borrow().len(),
                    1,
                    "deferred row cannot reach host early"
                );
                assert_eq!(trace.windows.borrow().len(), 1);
                0
            }));
            fixture.command(Command::MenuKey);
            fixture.settle();
            assert!(fixture.driver.engine.borrow().item_rows.is_empty());
            let creates = fixture
                .trace
                .effects
                .borrow()
                .iter()
                .filter(|effect| matches!(effect, Effect::CreateItemWindow { .. }))
                .count();
            assert_eq!(creates, usize::from(!hide_before_reply));
            assert_eq!(
                fixture.trace.loads.borrow().len(),
                if hide_before_reply { 1 } else { 2 }
            );
            assert_eq!(
                fixture.trace.windows.borrow().len(),
                if hide_before_reply { 0 } else { 2 }
            );
        }
    }
}

#[test]
fn clipboard_copy_reserves_the_common_generation_and_keeps_the_accepted_snapshot() {
    let fixture = Fixture::new();
    fixture.key(ItemKey::Two, false);
    let before = fixture.shown();
    fixture
        .driver
        .accept(Input::Event(Event::Command(Command::CopyItem(
            fixture.item,
        ))));
    let reserved = fixture
        .driver
        .engine
        .borrow()
        .actions
        .iter()
        .find_map(|mut action| {
            // Inspect the queued reservation without executing, consuming or
            // changing the action's source/snapshot before the later main copy.
            while let Action::WithNoticeSource(_, inner) = action {
                action = inner.as_ref();
            }
            match action {
                Action::CopyImage { seq, .. } => Some(*seq),
                _ => None,
            }
        })
        .unwrap();
    // The main-body copy arrives after acceptance but before execution of the
    // board's copy effect. Reserving only inside execute would get this wrong.
    let newer = crate::ui_dialogs::context_menu::bump_clipboard_seq();
    fixture.driver.drive();
    let (hash, view, seq) = fixture.trace.copies.borrow()[0].clone();
    assert_eq!(seq, reserved);
    assert_eq!((hash, view.clone()), (before.image_hash, before.view));
    fixture.command(Command::Switch(fixture.other));
    assert_eq!(fixture.trace.copies.borrow()[0], (hash, view, seq));
    // A later normal-body copy uses exactly the same sequence reservation.
    // No clipboard is opened by this test; only the real stale-write predicate.
    assert!(newer > seq);
    assert!(!crate::ui_dialogs::context_menu::clipboard_seq_is_latest(
        seq
    ));

    fixture.command(Command::Switch(fixture.workspace));
    fixture.settle();
    fixture.driver.dispatch_event(Event::ChangesStopped);
    fixture.command(Command::Key {
        item: fixture.item,
        key: ItemKey::C,
        modifiers: Modifiers {
            ctrl: true,
            shift: false,
        },
    });
    assert_eq!(
        fixture.trace.copies.borrow().len(),
        2,
        "read-only copy survives change stop"
    );
    fixture.command(Command::SetMode(OperationMode::ViewOnly));
    fixture.command(Command::CopyItem(fixture.item));
    assert_eq!(fixture.trace.copies.borrow().len(), 2);
}

#[test]
fn paste_context_is_fixed_before_a_later_switch_and_passed_to_the_fake_reader() {
    let fixture = Fixture::new();
    let origin = fixture
        .driver
        .accepts_external_input(ExternalInputKind::Paste)
        .unwrap();
    fixture
        .driver
        .service
        .enqueue(Input::Event(Event::Command(Command::Key {
            item: fixture.item,
            key: ItemKey::V,
            modifiers: Modifiers {
                ctrl: true,
                shift: false,
            },
        })));
    fixture
        .driver
        .service
        .enqueue(Input::Event(Event::Command(Command::Switch(fixture.other))));
    fixture.driver.drive();
    let contexts = fixture.trace.clipboard_contexts.borrow();
    assert_eq!(contexts.len(), 1);
    let request = &contexts[0];
    assert_ne!(request.id, RequestId(0));
    assert_eq!(request.origin, Some(origin));
    assert_eq!(request.source, PlaceSource::Paste);
    assert_eq!(
        request.position,
        PlacePosition::Drop {
            point: Point {
                x: 1400.0,
                y: 200.0
            },
            monitor: secondary()
        }
    );
    assert!(fixture.trace.copies.borrow().is_empty());
}

#[test]
fn creation_topmost_remove_and_view_geometry_are_applied_at_the_host_boundary() {
    let fixture = Fixture::new();
    fixture.trace.effects.borrow_mut().clear();
    fixture.command(Command::SetTopmost {
        workspace: fixture.other,
        topmost: false,
    });
    assert!(
        !fixture
            .trace
            .effects
            .borrow()
            .iter()
            .any(|effect| matches!(effect, Effect::ApplyTopmost(_)))
    );
    fixture.command(Command::SetTopmost {
        workspace: fixture.workspace,
        topmost: false,
    });
    assert!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .any(|effect| *effect == Effect::ApplyTopmost(false))
    );
    fixture.command(Command::SetMode(OperationMode::ViewOnly));
    fixture.command(Command::Hide);
    fixture.command(Command::Show);
    fixture.settle();
    assert!(fixture.trace.effects.borrow().iter().any(|effect| matches!(
        effect,
        Effect::CreateWindows {
            mode: OperationMode::ViewOnly,
            topmost: false,
            ..
        }
    )));
    fixture.command(Command::SetMode(OperationMode::Movable));
    let placement = fixture.saved().placement;
    fixture.key(ItemKey::Two, false);
    assert_eq!(
        (
            fixture.shown().window.rect.width,
            fixture.shown().window.rect.height
        ),
        (40.0, 80.0)
    );
    assert_eq!(
        fixture.saved().placement,
        placement,
        "rotation must not persist temporary geometry"
    );
    let mut cropped = fixture.shown().view;
    cropped.crop.right = 0.5;
    fixture.command(Command::SetView {
        item: fixture.item,
        view: cropped.clone(),
    });
    assert_eq!(fixture.shown().window.rect.height, 40.0);
    fixture.command(Command::SetView {
        item: fixture.item,
        view: ItemView {
            crop: NormRect::default(),
            ..cropped
        },
    });
    assert_eq!(fixture.shown().window.rect.height, 80.0);
    fixture.command(Command::RemoveItem(fixture.item));
    fixture.settle();
    assert!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .any(|effect| *effect == Effect::CloseItem(fixture.item))
    );
    assert!(
        fixture
            .trace
            .materials
            .borrow()
            .iter()
            .any(|(_, status)| *status == MaterialStatus::Released)
    );
    assert!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .is_empty()
    );
}

#[test]
fn production_display_flow_bounds_uncollected_rgba_and_discards_removed_and_old_generations() {
    let fixture = Fixture::new();
    fixture.trace.deferred_decodes.set(true);
    fixture.trace.decode_requests.borrow_mut().clear();
    fixture.command(Command::Hide);
    fixture.command(Command::Show);
    fixture.settle();
    let first = fixture.trace.decode_requests.borrow()[0].0;
    // A second hash is adopted while the first worker response is unreclaimed.
    let mut row = fixture.saved();
    row.id = ItemId(100);
    row.image_hash = ImageHash([100; 32]);
    row.z += 1;
    let origin = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .origin()
        .unwrap();
    fixture.driver.accept(Input::Store(
        StoreReply::Duplicated(origin),
        Ok(Response::Duplicated(Some(row.clone()))),
    ));
    fixture.driver.drive();
    assert_eq!(fixture.trace.decode_requests.borrow().len(), 1);
    fixture.command(Command::RemoveItem(fixture.item));
    fixture.driver.accept(Input::Display {
        key: first,
        result: Err(WorkerError::Store(StoreError::Image("injected".into()))),
    });
    fixture.driver.drive();
    assert_eq!(fixture.trace.decode_requests.borrow().len(), 2);
    assert!(!fixture.driver.stopped());
    assert!(
        !fixture
            .trace
            .materials
            .borrow()
            .iter()
            .any(|(hash, status)| *hash == first.hash && *status == MaterialStatus::Failed)
    );
    let old = fixture.trace.decode_requests.borrow()[1].0;
    fixture.command(Command::Hide);
    fixture.command(Command::Show);
    fixture.settle();
    assert_eq!(
        fixture.trace.decode_requests.borrow().len(),
        2,
        "old generation still owns the one response slot"
    );
    fixture.driver.accept(Input::Display {
        key: old,
        result: Ok(Response::DisplayImage(None)),
    });
    fixture.driver.drive();
    assert!(
        !fixture
            .trace
            .materials
            .borrow()
            .iter()
            .any(|(hash, status)| *hash == row.image_hash && *status == MaterialStatus::Failed)
    );
    assert!(!fixture.driver.stopped());
}

#[test]
fn display_blob_failure_is_image_scoped_and_writes_continue_through_the_driver() {
    let fixture = Fixture::new();
    let hash = fixture.shown().image_hash;
    fixture.command(Command::Hide);
    let conn = rusqlite::Connection::open(fixture.temp.path().join(DB_NAME)).unwrap();
    conn.execute(
        "UPDATE images SET webp=x'0001' WHERE hash=?1",
        [hash.to_string()],
    )
    .unwrap();
    fixture.command(Command::Show);
    fixture.settle();
    assert!(
        fixture
            .trace
            .materials
            .borrow()
            .contains(&(hash, MaterialStatus::Failed))
    );
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .changes(),
        ChangeState::Writable
    );
    fixture.command(Command::RenameWorkspace {
        workspace: fixture.workspace,
        name: "still writable".into(),
    });
    fixture.settle();
    assert_eq!(
        Store::open_at(&fixture.temp.path().join(DB_NAME))
            .unwrap()
            .load_summary()
            .unwrap()
            .workspaces[0]
            .name,
        "still writable"
    );
}

#[test]
fn cursor_boundaries_are_dpi_scaled_and_queries_do_not_mutate_the_reducer() {
    let fixture = Fixture::new();
    let item = fixture.item;
    fixture.driver.dispatch_event(Event::DpiChanged {
        item,
        suggested: Rect {
            x: 1300.0,
            y: 100.0,
            width: 120.0,
            height: 60.0,
        },
        monitor: secondary(),
    });
    let before = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(
        fixture.driver.cursor_for(
            item,
            Point {
                x: 1312.0,
                y: 130.0
            }
        ),
        CursorKind::Horizontal
    );
    assert_eq!(
        fixture.driver.cursor_for(
            item,
            Point {
                x: 1312.01,
                y: 130.0
            }
        ),
        CursorKind::Move
    );
    assert_eq!(
        fixture.driver.cursor_for(
            item,
            Point {
                x: 1300.0,
                y: 100.0
            }
        ),
        CursorKind::DiagonalDown
    );
    assert_eq!(
        fixture.driver.engine.borrow().state.as_ref().unwrap(),
        &before
    );
    fixture
        .driver
        .service
        .enqueue(Input::Event(Event::Command(Command::Switch(fixture.other))));
    assert_eq!(
        fixture
            .driver
            .accepts_external_input(ExternalInputKind::Drop),
        None
    );
    fixture.driver.drive();
}

#[test]
fn queued_add_and_raises_keep_store_and_host_in_the_same_confirmed_z_order() {
    let fixture = Fixture::new();
    fixture.command(Command::Duplicate(fixture.item));
    fixture.settle();
    let second = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .shown_items()
        .iter()
        .find(|item| item.id != fixture.item)
        .unwrap()
        .id;
    let origin = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .origin()
        .unwrap();
    submit(
        &fixture.driver.service,
        Request::AddItem {
            workspace: fixture.workspace,
            image: image::RgbaImage::new(1, 1).into(),
            source_label: "pending".into(),
            item: NewItem::default(),
            budget_bytes: 1_000_000,
        },
        StoreReply::Added(AcceptedPlacement {
            workspace: fixture.workspace,
            request: PlaceRequest {
                id: fixture.driver.service.next_request_id(),
                source: PlaceSource::Main,
                position: PlacePosition::CursorMonitor(primary()),
                origin: Some(origin),
            },
        }),
        None,
    );
    fixture.command(Command::Raise(fixture.item));
    fixture.command(Command::Raise(second));
    fixture.command(Command::Raise(second));
    fixture.settle();
    let state = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .clone();
    let saved = Store::open_at(&fixture.temp.path().join(DB_NAME))
        .unwrap()
        .load_items(fixture.workspace)
        .unwrap();
    let saved_order: Vec<_> = saved.iter().map(|item| item.id).collect();
    assert_eq!(state.z_order(), saved_order);
    assert_eq!(saved_order[1..], [fixture.item, second]);
    assert_eq!(
        state
            .shown_items()
            .iter()
            .find(|item| item.id == second)
            .unwrap()
            .z,
        5
    );
    assert_eq!(
        fixture
            .trace
            .effects
            .borrow()
            .iter()
            .filter(|effect| matches!(effect, Effect::ApplyZOrder(_)))
            .count(),
        3,
        "even the already-top raise reaches store and is confirmed"
    );
    fixture.command(Command::SetTopmost {
        workspace: fixture.workspace,
        topmost: true,
    });
    let order = fixture.trace.orders.borrow().last().unwrap().clone();
    let mut native = vec![second, fixture.item, saved_order[0]];
    for item in crate::ref_board::window_order::reapply_topmost(&order) {
        native.retain(|id| *id != item);
        native.push(item);
    }
    assert_eq!(native, saved_order);
}

#[test]
fn late_item_intents_cannot_mutate_an_item_in_a_board_that_is_no_longer_shown() {
    let fixture = Fixture::new();
    fixture.command(Command::Switch(fixture.other));
    fixture.settle();
    fixture.trace.effects.borrow_mut().clear();
    for command in [
        Command::RemoveItem(fixture.item),
        Command::Raise(fixture.item),
        Command::Duplicate(fixture.item),
        Command::CopyItem(fixture.item),
    ] {
        fixture.command(command);
    }
    fixture.settle();
    assert!(fixture.trace.effects.borrow().is_empty());
    assert!(fixture.trace.copies.borrow().is_empty());
    assert_eq!(
        Store::open_at(&fixture.temp.path().join(DB_NAME))
            .unwrap()
            .load_items(fixture.workspace)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn prepared_add_creates_its_window_after_a_b_a_has_finished_loading() {
    use crate::{
        materializer::MaterializeSource,
        ref_board::prepare_worker::{EditedPlacementMaterial, PlacementMaterial, PrepareWorker},
    };
    let fixture = Fixture::new();
    let service = fixture.driver.service.clone();
    let original_origin = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .origin()
        .unwrap();
    let (entered, wait_entered) = mpsc::channel();
    let (resume, wait_resume) = mpsc::channel();
    // Release the fake renderer on assertion failure as well. No desktop/file
    // decoding is performed; preparation, delivery and store ACK are real.
    struct Resume(mpsc::Sender<()>);
    impl Drop for Resume {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let resume = Resume(resume);
    let (delivered, wait_delivered) = mpsc::channel();
    let deliver_service = service.clone();
    let worker = PrepareWorker::start_with(
        service.0.preparation.clone(),
        Box::new(move |_, _| {
            entered.send(()).unwrap();
            wait_resume.recv().unwrap();
            Ok(image::RgbaImage::from_pixel(
                2,
                1,
                image::Rgba([30, 40, 50, 255]),
            ))
        }),
        move |result| {
            let placement = result.placement.clone();
            deliver_service.enqueue(Input::Prepared(result));
            delivered.send(placement).unwrap();
        },
    )
    .unwrap();
    assert!(
        service
            .replace_prepare_worker_for_test(Some(worker))
            .is_none()
    );
    let request = PlaceRequest {
        id: service.next_request_id(),
        source: PlaceSource::Main,
        position: PlacePosition::CursorMonitor(primary()),
        origin: None,
    };
    assert!(service.send(ServiceCommand::Place {
        request: request.clone(),
        material: PlacementMaterial::Edited(EditedPlacementMaterial {
            source: MaterializeSource::File {
                path: "not-opened-by-fake-renderer.png".into(),
                image_page: true
            },
            page_edits: None,
            pdf_render_long_edge: 1024,
            raw_brightness: crate::settings::Settings::default().raw_brightness,
            source_label: "paused preparation".into(),
        }),
        budget_bytes: 1_000_000,
    }));
    fixture.driver.drive();
    wait_entered.recv_timeout(Duration::from_secs(10)).unwrap();
    fixture.command(Command::Switch(fixture.other));
    fixture.settle();
    fixture.command(Command::Switch(fixture.workspace));
    fixture.settle();
    let current_origin = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .origin()
        .unwrap();
    assert_eq!(current_origin.workspace, original_origin.workspace);
    assert_ne!(current_origin.ticket, original_origin.ticket);
    assert_eq!(fixture.trace.windows.borrow().len(), 1);
    assert_eq!(fixture.saved().id, fixture.item);
    fixture.trace.effects.borrow_mut().clear();
    resume.0.send(()).unwrap();
    let placement = wait_delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    assert_eq!(placement.workspace, fixture.workspace);
    assert_eq!(placement.request.id, request.id);
    assert_eq!(placement.request.origin, Some(original_origin));
    fixture.driver.drive();
    fixture.settle();
    let store = Store::open_at(&fixture.temp.path().join(DB_NAME)).unwrap();
    let rows = store.load_items(fixture.workspace).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(store.load_items(fixture.other).unwrap().is_empty());
    let added = rows.iter().find(|row| row.id != fixture.item).unwrap();
    assert!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .iter()
            .any(|item| item.id == added.id)
    );
    assert_eq!(fixture.trace.windows.borrow().len(), 2);
    assert_eq!(fixture.trace.effects.borrow().iter().filter(|effect| matches!(effect, Effect::CreateItemWindow { item, .. } if *item == added.id)).count(), 1);
    assert!(fixture.driver.engine.borrow().item_rows.is_empty());
    service
        .replace_prepare_worker_for_test(None)
        .unwrap()
        .shutdown_and_join();
}

#[test]
fn synchronous_dpi_during_crop_start_leaves_host_and_reducer_in_normal_display() {
    let fixture = Fixture::new();
    let view = ItemView {
        crop: NormRect {
            left: 0.25,
            right: 0.75,
            ..NormRect::default()
        },
        ..ItemView::default()
    };
    fixture.command(Command::SetView {
        item: fixture.item,
        view: view.clone(),
    });
    let saved = fixture.saved();
    let item = fixture.item;
    let trace = fixture.trace.clone();
    let suggested = Rect {
        x: 1300.0,
        y: 100.0,
        width: 120.0,
        height: 60.0,
    };
    fixture.trace.effects.borrow_mut().clear();
    fixture.inject(Trigger::Window, move |driver| {
        assert!(trace.preview_crops.borrow().contains_key(&item));
        driver.window_event(Event::DpiChanged {
            item,
            suggested,
            monitor: secondary(),
        });
    });
    fixture.key(ItemKey::C, false);
    assert_eq!(fixture.gesture(), Gesture::Idle);
    assert!(fixture.trace.preview_crops.borrow().is_empty());
    assert_eq!(fixture.shown().view, view);
    assert_eq!(
        fixture.shown().window,
        geometry::window_geometry(
            saved.image_size,
            &view,
            Point {
                x: 1330.0,
                y: 100.0
            },
            1.5
        )
        .unwrap()
    );
    let effects = fixture.trace.effects.borrow();
    assert!(matches!(effects[0], Effect::BeginCropPreview { .. }));
    let end = effects
        .iter()
        .position(|effect| matches!(effect, Effect::EndCropPreview { .. }))
        .unwrap();
    assert!(!effects[end + 1..].iter().any(|effect| matches!(
        effect,
        Effect::BeginCropPreview { .. } | Effect::PreviewCrop { .. }
    )));
    drop(effects);
    assert_eq!(
        fixture.saved(),
        saved,
        "DPI cancellation must not save preview geometry"
    );
}

#[test]
fn crop_dpi_cancel_restores_original_aspect_and_scale_at_the_suggested_crop_position() {
    for (rotation, expected) in [
        (
            Rotation90::Deg0,
            Rect {
                x: 1450.0,
                y: 175.0,
                width: 1200.0,
                height: 900.0,
            },
        ),
        (
            Rotation90::Deg90,
            Rect {
                x: 1300.0,
                y: 250.0,
                width: 900.0,
                height: 1200.0,
            },
        ),
    ] {
        let fixture = Fixture::new();
        let view = ItemView {
            rotation,
            crop: NormRect {
                left: 0.25,
                top: 0.25,
                right: 0.75,
                bottom: 1.0,
            },
            ..ItemView::default()
        };
        fixture.command(Command::SetView {
            item: fixture.item,
            view: view.clone(),
        });
        let normal = geometry::window_geometry(
            fixture.shown().image_size,
            &view,
            Point { x: 100.0, y: 100.0 },
            20.0,
        )
        .unwrap();
        fixture.command(Command::CommitPlacement {
            item: fixture.item,
            window: normal,
            monitor: primary(),
        });
        let saved = fixture.saved();
        fixture.key(ItemKey::C, false);
        let Gesture::Cropping { edit, .. } = fixture.gesture() else {
            panic!("crop did not start")
        };
        assert!(
            edit.session.editor.scale < edit.session.original.scale,
            "exercise a temporarily fitted preview"
        );
        let frame = geometry::crop_frame(&edit.session, edit.crop).unwrap();
        let corner = Point {
            x: frame.x + frame.width,
            y: frame.y + frame.height,
        };
        fixture.down(corner);
        fixture.command(Command::PointerMove {
            item: fixture.item,
            point: Point {
                x: corner.x - 10.0,
                ..corner
            },
        });
        assert_ne!(
            fixture.trace.preview_crops.borrow()[&fixture.item],
            view.crop
        );
        let suggested = Rect {
            x: 1300.0,
            y: 100.0,
            width: edit.session.editor.rect.width * 1.5,
            height: edit.session.editor.rect.height * 1.5,
        };
        fixture.driver.dispatch_event(Event::DpiChanged {
            item: fixture.item,
            suggested,
            monitor: secondary(),
        });
        let shown = fixture.shown();
        assert_eq!(fixture.gesture(), Gesture::Idle);
        assert!(fixture.trace.preview_crops.borrow().is_empty());
        assert_eq!(shown.view, view, "cancel the uncommitted frame change");
        assert_eq!(shown.window.rect, expected);
        assert_close(shown.window.scale, 30.0);
        assert_eq!(
            shown.window,
            geometry::window_geometry(
                shown.image_size,
                &view,
                Point {
                    x: expected.x,
                    y: expected.y
                },
                30.0
            )
            .unwrap()
        );
        assert_eq!(shown.monitor, secondary());
        assert_eq!(
            fixture.saved(),
            saved,
            "DPI does not change stored view or placement"
        );
    }
}

#[test]
fn dpi_crop_cancel_applies_only_final_window_with_chained_monitor_notifications() {
    let fixture = Fixture::new();
    let view = ItemView {
        crop: NormRect {
            left: 0.25,
            right: 0.75,
            ..NormRect::default()
        },
        ..ItemView::default()
    };
    fixture.command(Command::SetView {
        item: fixture.item,
        view: view.clone(),
    });
    let saved = fixture.saved();
    fixture
        .trace
        .native_monitors
        .borrow_mut()
        .insert(fixture.item, primary());
    fixture.trace.cross_monitor_dpi.set(true);
    fixture.key(ItemKey::C, false);
    fixture.down(Point { x: 120.0, y: 120.0 });
    assert!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .capture_token()
            .is_some()
    );
    let preview = fixture.shown().window;
    assert!(fixture.trace.dpi_transitions.borrow().is_empty());
    // Drain crop-entry/press Raise replies before recording the DPI cancel.
    // Its exact effect suffix must not depend on the store actor's timing.
    fixture.settle();
    fixture.trace.effects.borrow_mut().clear();
    // Stage the platform moving the full preview across monitors. Execute this
    // initial window effect through the real driver too; the fake host emits
    // the initial DPI result and every further cross-monitor result itself.
    fixture
        .driver
        .engine
        .borrow_mut()
        .actions
        .push_back(Action::Effect(Effect::SetWindow {
            item: fixture.item,
            window: geometry::WindowGeometry {
                rect: Rect {
                    x: 1300.0,
                    y: 100.0,
                    ..preview.rect
                },
                ..preview
            },
        }));
    fixture.driver.drive();
    let expected = geometry::window_geometry(
        saved.image_size,
        &view,
        Point {
            x: 1330.0,
            y: 100.0,
        },
        1.5,
    )
    .unwrap();
    let shown = fixture.shown();
    assert_eq!(fixture.gesture(), Gesture::Idle);
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .capture_token(),
        None
    );
    assert!(fixture.trace.preview_crops.borrow().is_empty());
    assert_eq!(shown.view, view);
    assert_eq!(shown.window, expected);
    assert_eq!(shown.monitor, secondary());
    assert_eq!(fixture.trace.windows.borrow()[0].window, expected);
    assert_eq!(
        *fixture.trace.dpi_transitions.borrow(),
        [(fixture.item, primary(), secondary())],
        "the cancel must not cause a new-to-old-to-new monitor round trip"
    );
    let effects = fixture.trace.effects.borrow();
    let end = effects
        .iter()
        .position(|effect| matches!(effect, Effect::EndCropPreview { .. }))
        .unwrap();
    assert_eq!(
        &effects[end + 1..],
        &[
            Effect::ReleaseCapture,
            Effect::SetWindow {
                item: fixture.item,
                window: expected
            }
        ],
        "apply exactly one final rectangle after ending preview"
    );
    drop(effects);
    assert_eq!(fixture.saved(), saved);
}

#[test]
fn normal_crop_cancels_still_restore_original_window() {
    for escape in [true, false] {
        let fixture = Fixture::new();
        let view = ItemView {
            crop: NormRect {
                left: 0.25,
                right: 0.75,
                ..NormRect::default()
            },
            ..ItemView::default()
        };
        fixture.command(Command::SetView {
            item: fixture.item,
            view: view.clone(),
        });
        let original = fixture.shown().window;
        let saved = fixture.saved();
        fixture.key(ItemKey::C, false);
        fixture.down(Point { x: 120.0, y: 120.0 });
        fixture.command(Command::PointerMove {
            item: fixture.item,
            point: Point { x: 125.0, y: 120.0 },
        });
        assert_ne!(
            fixture.trace.preview_crops.borrow()[&fixture.item],
            view.crop
        );
        assert_ne!(fixture.shown().window, original);
        // StartCrop and the frame press both request Raise. Finish those store
        // replies before the cancellation-only trace, keeping its strict check.
        fixture.settle();
        fixture.trace.effects.borrow_mut().clear();
        if escape {
            fixture.key(ItemKey::Escape, false);
        } else {
            fixture.command(Command::CancelGesture);
        }
        assert_eq!(fixture.gesture(), Gesture::Idle);
        assert!(fixture.trace.preview_crops.borrow().is_empty());
        assert_eq!(fixture.shown().window, original);
        assert_eq!(fixture.trace.windows.borrow()[0].window, original);
        assert_eq!(
            *fixture.trace.effects.borrow(),
            [
                Effect::EndCropPreview {
                    item: fixture.item,
                    view
                },
                Effect::SetWindow {
                    item: fixture.item,
                    window: original
                },
                Effect::ReleaseCapture,
            ]
        );
        assert_eq!(fixture.saved(), saved);
    }
}

#[test]
fn rendering_loss_reloads_once_and_a_second_loss_disables_only_rendering() {
    let fixture = Fixture::new();
    let trace = fixture.trace.clone();
    fixture.inject(Trigger::Window, move |_| {
        *trace.failure.borrow_mut() = Some(HostFailure {
            kind: RenderFailure::DeviceLost,
            operation: "fake DComp draw",
            code: 0x887A0005_u32 as i32,
        });
    });
    fixture.key(ItemKey::Right, false);
    fixture.settle();
    assert!(!fixture.driver.stopped());
    assert_eq!(fixture.trace.windows.borrow().len(), 1);
    let effects = fixture.trace.effects.borrow();
    let reset = effects
        .iter()
        .position(|effect| *effect == Effect::ResetRenderer)
        .unwrap();
    assert_eq!(effects[reset - 1], Effect::CloseAllItems);
    assert_eq!(
        effects
            .iter()
            .filter(|effect| **effect == Effect::ResetRenderer)
            .count(),
        1
    );
    drop(effects);
    assert!(
        fixture
            .driver
            .service
            .drain_notifications()
            .contains(&RefBoardNotification::Board(
                Notification::RenderingRestarted
            ))
    );
    let loads = fixture.trace.loads.borrow().len();
    let trace = fixture.trace.clone();
    fixture.inject(Trigger::Window, move |_| {
        *trace.failure.borrow_mut() = Some(HostFailure {
            kind: RenderFailure::DeviceLost,
            operation: "fake second loss",
            code: 0x887A0005_u32 as i32,
        });
    });
    fixture.key(ItemKey::Right, false);
    fixture.settle();
    assert!(!fixture.driver.stopped());
    assert!(fixture.trace.windows.borrow().is_empty());
    assert!(
        fixture
            .driver
            .service
            .drain_notifications()
            .contains(&RefBoardNotification::Board(
                Notification::RenderingUnavailable
            ))
    );
    assert_eq!(fixture.trace.loads.borrow().len(), loads);
    fixture.command(Command::Hide);
    fixture.command(Command::Show);
    fixture.settle();
    assert!(fixture.trace.windows.borrow().is_empty());
    assert_eq!(fixture.trace.loads.borrow().len(), loads);
    assert_eq!(
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .changes(),
        ChangeState::Writable
    );
}

#[test]
fn non_device_loss_render_failure_does_not_attempt_a_rebuild() {
    let fixture = Fixture::new();
    let trace = fixture.trace.clone();
    fixture.inject(Trigger::Window, move |_| {
        *trace.failure.borrow_mut() = Some(HostFailure {
            kind: RenderFailure::Unavailable,
            operation: "fake create failure",
            code: 0x80004005_u32 as i32,
        });
    });
    fixture.key(ItemKey::Right, false);
    fixture.settle();
    assert!(fixture.trace.windows.borrow().is_empty());
    assert!(!fixture.driver.stopped());
    assert!(
        !fixture
            .driver
            .service
            .drain_notifications()
            .contains(&RefBoardNotification::Board(
                Notification::RenderingRestarted
            ))
    );
    assert_eq!(fixture.trace.loads.borrow().len(), 1);
}

#[path = "board_capture_contract_tests.rs"]
mod captures;
