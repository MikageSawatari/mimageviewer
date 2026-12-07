//! CPU-only coverage for the output's typed stop boundaries. No HWND/GPU creation.

use super::*;
use crossbeam_channel::RecvTimeoutError;
use native_window_pump::PumpLifecycleEvent as Event;
use std::time::Duration;

const REQUEST: u64 = 41;
const EPOCH: u64 = 7;
const FAULT: &str = "actual pump failure";

// Each window wait sees a current Detached (unchanged: ignored), a timeout,
// then its terminal/completion. Cancel is raised inside the receive itself.
fn check_wait<T>(
    expected: impl Fn() -> Event,
    mut wait: impl FnMut(
        &mut dyn FnMut(Duration) -> NativeLifecycleReceive,
        &AtomicBool,
    ) -> Result<T, NativeOutputExit>,
    mut check_success: impl FnMut(T),
) {
    for case in 0..5 {
        let cancel = AtomicBool::new(false);
        let mut receives = 0;
        let mut recv = |_: Duration| {
            receives += 1;
            if receives == 1 {
                return Ok(Event::Detached { epoch: EPOCH });
            }
            if receives == 2 {
                if case == 0 {
                    cancel.store(true, Ordering::Release);
                }
                return Err(RecvTimeoutError::Timeout);
            }
            assert_eq!(receives, 3, "wait ignored its terminal event");
            match case {
                1 => Ok(Event::Shutdown),
                2 => Ok(Event::Fault {
                    request: REQUEST,
                    message: FAULT.into(),
                }),
                3 => Err(RecvTimeoutError::Disconnected),
                4 => Ok(expected()),
                _ => panic!("cancel must stop before another receive"),
            }
        };
        match wait(&mut recv, &cancel) {
            Ok(value) if case == 4 => check_success(value),
            Err(exit) => assert_eq!(
                exit,
                match case {
                    0 | 1 | 3 => NativeOutputExit::Stopped,
                    2 => NativeOutputExit::Failed(format!(
                        "window request {REQUEST} failed: {FAULT}"
                    )),
                    _ => panic!("completion must succeed"),
                }
            ),
            _ => panic!("terminal event must exit the wait"),
        }
    }
}

#[test]
fn native_output_cancel_attach_wait_terminals() {
    check_wait(
        || Event::Attach {
            request: REQUEST,
            epoch: EPOCH,
            targets: native_window_host::NativeRenderTargetTransfer::for_wait_test(EPOCH),
            width: 640,
            height: 360,
            pixels_per_point: 1.25,
            observation: native_window_host::NativeWindowObservation::default(),
            presenter_hwnd: 0,
        },
        |recv, cancel| wait_for_native_window_attach(recv, REQUEST, EPOCH, cancel),
        |attach| {
            assert_eq!((attach.width, attach.height), (640, 360));
            assert_eq!(attach.pixels_per_point, 1.25);
        },
    );
}

fn check_published_wait(with_timeline: bool) {
    check_wait(
        || Event::Published {
            request: REQUEST,
            epoch: EPOCH,
        },
        |recv, cancel| {
            let mut timeline = native_startup_timeline::NativeStartupTimeline::new(
                std::time::Instant::now(),
                true,
            );
            timeline.enter(native_startup_timeline::StartupStage::WindowPublished);
            let result = wait_for_native_window_published(
                recv,
                REQUEST,
                EPOCH,
                cancel,
                with_timeline.then_some(&mut timeline),
            );
            assert!(timeline.is_pending_for_test());
            result
        },
        |()| {},
    );
}

#[test]
fn native_output_cancel_published_wait_terminals_with_timeline() {
    check_published_wait(true);
}

#[test]
fn native_output_cancel_published_wait_terminals_without_timeline() {
    check_published_wait(false);
}

#[test]
fn native_output_cancel_resize_wait_terminals() {
    check_wait(
        || Event::Resized {
            epoch: EPOCH,
            width: 640,
            height: 360,
        },
        |recv, cancel| wait_for_native_window_resize(recv, EPOCH, cancel),
        |size| assert_eq!(size, (640, 360)),
    );
}

#[test]
fn native_output_cancel_visibility_wait_terminals() {
    for visible in [true, false] {
        check_wait(
            || Event::VisibilityApplied {
                epoch: EPOCH,
                visible,
            },
            |recv, cancel| wait_for_native_window_visibility(recv, EPOCH, visible, cancel),
            |()| {},
        );
    }
}

#[test]
fn native_output_cancel_transition_control_wait_terminals() {
    for retire_phase in [false, true] {
        for case in 0..5 {
            let cancel = AtomicBool::new(false);
            let mut receives = 0;
            let mut deferred = std::collections::VecDeque::new();
            let mut lifecycle = std::collections::VecDeque::new();
            let result = wait_for_placement_transition_control_with(
                || {
                    if case != 4 {
                        return Vec::new();
                    }
                    vec![if retire_phase {
                        NativeVideoOutputCommand::RetirePlacement {
                            request_id: REQUEST,
                            generation: EPOCH,
                        }
                    } else {
                        NativeVideoOutputCommand::CommitPlacement {
                            request_id: REQUEST,
                            generation: EPOCH,
                        }
                    }]
                },
                |_| {
                    receives += 1;
                    if receives == 1 {
                        return Ok(Event::Detached { epoch: EPOCH });
                    }
                    if receives == 2 {
                        if case == 0 {
                            cancel.store(true, Ordering::Release);
                        }
                        return Err(RecvTimeoutError::Timeout);
                    }
                    assert_eq!(receives, 3);
                    match case {
                        1 => Ok(Event::Shutdown),
                        2 => Ok(Event::Fault {
                            request: REQUEST,
                            message: FAULT.into(),
                        }),
                        3 => Err(RecvTimeoutError::Disconnected),
                        _ => panic!("wait should already have completed"),
                    }
                },
                &mut lifecycle,
                &mut deferred,
                REQUEST,
                EPOCH,
                retire_phase,
                &cancel,
            );
            assert!(matches!(
                lifecycle.pop_front(),
                Some(Event::Detached { epoch: EPOCH })
            ));
            assert!(lifecycle.is_empty());
            match result {
                Ok(PlacementTransitionControl::Commit) if case == 4 && !retire_phase => {}
                Ok(PlacementTransitionControl::Retire) if case == 4 && retire_phase => {}
                Err(exit) => assert_eq!(
                    exit,
                    match case {
                        0 | 1 | 3 => NativeOutputExit::Stopped,
                        2 => NativeOutputExit::Failed(format!(
                            "window request {REQUEST} failed: {FAULT}"
                        )),
                        _ => panic!("expected control"),
                    }
                ),
                _ => panic!("unexpected transition result"),
            }
        }
    }
}

#[test]
fn native_output_cancel_classifier_checks_cancel_before_receiving() {
    let result = receive_native_output_lifecycle(&AtomicBool::new(true), || {
        panic!("a latched cancel must stop before receiving")
    });
    assert!(matches!(result, Err(NativeOutputExit::Stopped)));
    assert_eq!(
        NativeOutputExit::from("cancelled".to_string()),
        NativeOutputExit::Failed("cancelled".to_string())
    );
}

#[test]
fn native_output_cancel_loop_wait_stop_uses_normal_cleanup() {
    let order = Mutex::new(Vec::new());
    // Normal while exit, cancellation in a wait, Shutdown, lifecycle disconnect.
    for case in 0..4 {
        let cancel = AtomicBool::new(case == 1);
        let result = if case == 0 {
            Ok(())
        } else {
            wait_for_native_window_visibility(
                |_| {
                    if case == 3 {
                        Err(RecvTimeoutError::Disconnected)
                    } else {
                        Ok(Event::Shutdown)
                    }
                },
                EPOCH,
                false,
                &cancel,
            )
        };
        assert_eq!(
            finish_native_output_loop(result, || {
                order.lock().unwrap().extend([
                    "clear_current",
                    "retire_completed",
                    "drain_queue",
                    "first_presented_false",
                    "shutdown",
                    "detach",
                ]);
            }),
            Ok(())
        );
    }
    let order = order.into_inner().unwrap();
    assert_eq!(order.len(), 24);
    for stopped in order[6..].chunks_exact(6) {
        assert_eq!(&order[..6], stopped);
    }
    assert_eq!(
        finish_native_output_loop(Err(NativeOutputExit::Failed(FAULT.into())), || {
            panic!("Failed must keep its previous cleanup behavior")
        }),
        Err(NativeOutputExit::Failed(FAULT.into()))
    );
}

#[test]
fn native_output_cancel_before_attach_uses_initial_cleanup() {
    let order = Mutex::new(Vec::new());
    let result = finish_native_initial_startup(
        (),
        check_native_output_cancel(&AtomicBool::new(true)),
        || order.lock().unwrap().push("shutdown"),
        |()| order.lock().unwrap().push("detach_without_core"),
    );
    assert_eq!(result, Ok(None));
    assert_eq!(
        *order.lock().unwrap(),
        vec!["shutdown", "detach_without_core"]
    );
}

#[test]
fn native_output_cancel_wrapper_reports_only_failure_or_panic() {
    for (result, expected) in [
        (Ok(Ok(())), None),
        (Ok(Err(NativeOutputExit::Stopped)), None),
        (Ok(Err(NativeOutputExit::Failed(FAULT.into()))), Some(FAULT)),
        (
            Err(Box::new("test panic") as Box<dyn std::any::Any + Send>),
            Some("native video render thread panicked: test panic"),
        ),
    ] {
        let mut faulted = false;
        let mut init_error = None;
        let mut render_fault = None;
        finish_native_render_thread(result, |error| {
            faulted = true;
            init_error = Some(NATIVE_VIDEO_FAULT_MESSAGE.to_string());
            render_fault = Some(error);
        });
        assert_eq!(faulted, expected.is_some());
        assert_eq!(
            init_error.as_deref(),
            expected.map(|_| NATIVE_VIDEO_FAULT_MESSAGE)
        );
        assert_eq!(render_fault.as_deref(), expected);
    }
}
