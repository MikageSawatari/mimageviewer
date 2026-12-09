//! Logical cancellation and native input ownership through the production Driver.
use super::*;
use crate::ref_board::capture_input::{
    self, InputLifetime, LEFT_DOWN, LEFT_UP, RIGHT_DOWN, RIGHT_UP,
};

fn input_window(f: &Fixture, request: RequestId) -> Option<InputLifetime> {
    f.trace
        .capture_inputs
        .borrow()
        .iter()
        .find(|(id, _)| *id == request)
        .map(|(_, input)| *input)
}

fn escape(f: &Fixture, request: RequestId) {
    let fact = capture_input::control_message(capture_input::KEY_DOWN, 27).unwrap();
    f.driver.post_event(capture_input::event(request, fact));
    f.driver.drive();
}

#[test]
fn logical_cancel_releases_selection_immediately_but_keeps_left_and_right_input_windows_until_up() {
    for (down, up) in [(LEFT_DOWN, LEFT_UP), (RIGHT_DOWN, RIGHT_UP)] {
        for cancel in 0..3 {
            let f = Fixture::new();
            let desktop = pixels(4, 3);
            let weak = Arc::downgrade(&desktop);
            let id = show(&f, Entrance::DirectHotkey, desktop);
            let point = CapturePoint { x: -8999, y: -9 };
            assert!(overlay_pointer_message(&f, id, down, point));
            f.driver.drive();
            assert!(input_window(&f, id).unwrap().held());
            match cancel {
                0 => escape(&f, id),
                1 => f
                    .driver
                    .dispatch_event(Event::ExternalCommand(Command::Hide)),
                _ => f
                    .driver
                    .dispatch_event(Event::ExternalCommand(Command::Switch(f.other))),
            }
            f.settle();
            assert_eq!(
                capture_request(&f),
                None,
                "logical cancellation does not wait for UP"
            );
            assert!(
                f.driver
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .unwrap()
                    .capture_session()
                    .is_none()
            );
            assert!(
                weak.upgrade().is_none(),
                "canceled CPU pixels are released independently from HWNDs"
            );
            let input = input_window(&f, id).expect("the native press still owns an input window");
            assert!(!input.selecting() && input.held() && !input.disposable());
            assert!(!f.trace.capture_disposed.borrow().contains(&id));
            if cancel == 1 {
                assert_eq!(
                    f.driver.engine.borrow().state.as_ref().unwrap().display(),
                    RuntimeDisplayState::Hidden(f.workspace)
                );
            }
            if cancel == 2 {
                assert_eq!(
                    f.driver
                        .engine
                        .borrow()
                        .state
                        .as_ref()
                        .unwrap()
                        .display()
                        .selected(),
                    Some(f.other)
                );
            }
            assert!(overlay_pointer_message(&f, id, up, point));
            assert!(
                input_window(&f, id).is_some(),
                "WndProc only posts completion; no inline destruction"
            );
            f.driver.drive();
            assert!(input_window(&f, id).is_none());
            assert_eq!(
                f.trace
                    .capture_disposed
                    .borrow()
                    .iter()
                    .filter(|&&item| item == id)
                    .count(),
                1
            );
            let store = Store::open_at(&f.temp.path().join(DB_NAME)).unwrap();
            assert_eq!(store.load_items(f.workspace).unwrap().len(), 1);
            assert!(store.load_items(f.other).unwrap().is_empty());
        }
    }
}

#[test]
fn retired_input_up_and_disposal_never_affect_a_new_capture_session() {
    let f = Fixture::new();
    let point = CapturePoint { x: -8999, y: -9 };
    let old = show(&f, Entrance::DirectHotkey, pixels(4, 3));
    overlay_pointer_message(&f, old, RIGHT_DOWN, point);
    f.driver.drive();
    escape(&f, old);
    let job = start(&f, Entrance::DirectHotkey);
    job.finish(Ok(pixels(4, 3)));
    f.driver.drive();
    f.settle();
    let current = capture_request(&f).unwrap();
    assert_ne!(old, current);
    assert!(input_window(&f, old).is_some() && input_window(&f, current).is_some());
    overlay_pointer_message(&f, old, RIGHT_UP, point);
    f.driver.drive();
    assert!(input_window(&f, old).is_none());
    assert!(input_window(&f, current).unwrap().selecting());
    assert_eq!(capture_request(&f), Some(current));
    f.driver.post_capture_input_finished(old);
    f.driver.drive();
    assert_eq!(capture_request(&f), Some(current));
    assert!(!f.trace.capture_disposed.borrow().contains(&current));
    escape(&f, current);
}

#[test]
fn retiring_input_handles_chords_and_new_down_before_queued_disposal_without_click_delivery() {
    let f = Fixture::new();
    let point = CapturePoint { x: -8999, y: -9 };
    let id = show(&f, Entrance::DirectHotkey, pixels(4, 3));
    overlay_pointer_message(&f, id, LEFT_DOWN, point);
    f.driver.drive();
    escape(&f, id);
    overlay_pointer_message(&f, id, RIGHT_DOWN, point);
    f.driver.drive();
    overlay_pointer_message(&f, id, LEFT_UP, point);
    f.driver.drive();
    assert!(!input_window(&f, id).unwrap().disposable());
    overlay_pointer_message(&f, id, RIGHT_UP, point); // queues disposal
    overlay_pointer_message(&f, id, LEFT_DOWN, point); // extends the same native lease before disposal
    f.driver.drive();
    assert!(input_window(&f, id).unwrap().held());
    assert!(!f.trace.capture_disposed.borrow().contains(&id));
    overlay_pointer_message(&f, id, LEFT_UP, point);
    f.driver.drive();
    assert!(input_window(&f, id).is_none());
    assert_eq!(capture_request(&f), None);
    assert_eq!(
        Store::open_at(&f.temp.path().join(DB_NAME))
            .unwrap()
            .load_items(f.workspace)
            .unwrap()
            .len(),
        1
    );
}
