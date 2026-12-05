//! Production Driver + WindowModel + the same draw_batch used by NativeItemHost.
use super::*;

fn frames(fixture: &Fixture) -> Vec<Frame> {
    fixture
        .trace
        .draw_events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            DrawEvent::Draw(frame) => Some(frame.clone()),
            _ => None,
        })
        .collect()
}
fn commits(fixture: &Fixture) -> usize {
    fixture
        .trace
        .draw_events
        .borrow()
        .iter()
        .filter(|event| matches!(event, DrawEvent::Commit))
        .count()
}
fn clear(fixture: &Fixture) {
    fixture.trace.draw_events.borrow_mut().clear();
}
fn cropped(fixture: &Fixture) {
    fixture.command(Command::SetView {
        item: fixture.item,
        view: ItemView {
            crop: NormRect {
                left: 0.25,
                top: 0.25,
                right: 0.75,
                bottom: 0.75,
            },
            ..Default::default()
        },
    });
    fixture.settle();
}
fn edit_crop(fixture: &Fixture) {
    fixture.key(ItemKey::C, false);
    fixture.command(Command::BeginCropDrag);
    fixture.command(Command::CropTo(NormRect {
        left: 0.3,
        top: 0.2,
        right: 0.9,
        bottom: 0.8,
    }));
    fixture.settle();
}
fn edge_drag(fixture: &Fixture) {
    let window = fixture.shown().window.rect;
    let point = Point {
        x: window.x,
        y: window.y + window.height / 2.0,
    };
    translated_pointer(
        fixture,
        crate::ref_board::item_input::LEFT_DOWN,
        point,
        true,
    );
    fixture.settle();
    fixture.command(Command::PointerMove {
        item: fixture.item,
        point: Point {
            x: point.x + 5.0,
            ..point
        },
    });
}
fn final_frame(fixture: &Fixture) -> Frame {
    let drawn = frames(fixture);
    assert_eq!(drawn.len(), 1, "one final snapshot per item and boundary");
    assert_eq!(commits(fixture), 1);
    assert!(matches!(
        fixture.trace.draw_events.borrow().last(),
        Some(DrawEvent::Commit)
    ));
    let shown = fixture.shown();
    let frame = &drawn[0];
    assert_eq!(frame.window, draw_batch::physical(shown.window));
    assert_eq!(frame.view, shown.view);
    assert_eq!(frame.image_hash, shown.image_hash);
    assert_eq!(
        frame.preview,
        match fixture.gesture() {
            Gesture::Cropping { edit, .. } => Some(edit.crop),
            _ => None,
        }
    );
    assert_eq!(
        frame.border,
        fixture
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .pointer_presentation()
            .0
            == Some(fixture.item)
    );
    frame.clone()
}

#[test]
fn ctrl_edge_moves_and_border_updates_draw_only_the_final_crop_and_applied_window() {
    for moves in [1, 3] {
        let fixture = Fixture::new();
        cropped(&fixture);
        let rect = fixture.shown().window.rect;
        let anchor = Point {
            x: rect.x,
            y: rect.y + rect.height / 2.0,
        };
        translated_pointer(
            &fixture,
            crate::ref_board::item_input::LEFT_DOWN,
            anchor,
            true,
        );
        fixture.settle();
        clear(&fixture);
        for step in 1..=moves {
            fixture
                .driver
                .service
                .enqueue(Input::Event(Event::Command(Command::PointerMove {
                    item: fixture.item,
                    point: Point {
                        x: anchor.x + f64::from(step) * 2.0,
                        ..anchor
                    },
                })));
        }
        fixture.driver.drive();
        let frame = final_frame(&fixture);
        assert!(frame.border);
        assert_ne!(frame.window.rect.width, rect.width);
        assert_eq!(
            fixture
                .trace
                .draw_events
                .borrow()
                .iter()
                .filter(|event| matches!(event, DrawEvent::Window(WindowOp::SetWindow { .. })))
                .count(),
            moves as usize
        );
    }
    // Border and image changes originating in distinct events are coalesced too.
    let fixture = Fixture::new();
    clear(&fixture);
    fixture
        .driver
        .service
        .enqueue(Input::Event(Event::Command(Command::PointerMove {
            item: fixture.item,
            point: Point { x: 140.0, y: 120.0 },
        })));
    fixture
        .driver
        .service
        .enqueue(Input::Event(Event::Command(Command::SetView {
            item: fixture.item,
            view: ItemView {
                opacity: 0.5,
                ..Default::default()
            },
        })));
    fixture.driver.drive();
    assert!(final_frame(&fixture).border);
}

#[test]
fn crop_lifecycle_rotation_reset_and_dpi_cancel_present_only_the_final_snapshot() {
    for operation in 0..10 {
        let fixture = Fixture::new();
        cropped(&fixture);
        match operation {
            1 | 2 | 8 | 9 => edit_crop(&fixture),
            3 | 4 => edge_drag(&fixture),
            7 => {
                fixture.command(Command::Wheel {
                    item: fixture.item,
                    notches: 3,
                    point: Point { x: 120.0, y: 110.0 },
                    ctrl: false,
                });
                fixture.command(Command::SetOpacity {
                    item: fixture.item,
                    opacity: 0.25,
                });
                fixture.settle();
            }
            _ => {}
        }
        clear(&fixture);
        match operation {
            0 => fixture.key(ItemKey::C, false),
            1 => fixture.command(Command::ConfirmCrop),
            2 => fixture.command(Command::CancelGesture),
            3 => fixture.key(ItemKey::Escape, false),
            4 => fixture.driver.dispatch_event(Event::CaptureLost {
                token: fixture.token(),
            }),
            5 => fixture.command(Command::SetView {
                item: fixture.item,
                view: ItemView {
                    rotation: Rotation90::Deg90,
                    ..fixture.shown().view
                },
            }),
            6 => fixture.command(Command::ResetCrop(fixture.item)),
            7 => fixture.command(Command::PointerDown {
                item: fixture.item,
                point: Point { x: 120.0, y: 110.0 },
                button: PointerButton::Middle,
                modifiers: Modifiers::default(),
                double_click: false,
            }),
            8 => {
                let editor = fixture.shown().window.rect;
                fixture.driver.dispatch_event(Event::DpiChanged {
                    item: fixture.item,
                    suggested: Rect {
                        x: 1300.0,
                        y: 100.0,
                        width: editor.width * 1.5,
                        height: editor.height * 1.5,
                    },
                    monitor: secondary(),
                });
            }
            _ => fixture.command(Command::CropTo(NormRect {
                left: 0.1,
                top: 0.2,
                right: 0.8,
                bottom: 0.9,
            })),
        }
        let frame = final_frame(&fixture);
        assert_eq!(frame.preview.is_some(), operation == 0 || operation == 9);
        if operation == 5 {
            assert_ne!(frame.window.rect.width, frame.window.rect.height);
        }
        if operation == 7 {
            assert_eq!(frame.window.scale, 1.0);
            assert_eq!(frame.view.opacity, 1.0);
        }
    }
}

#[test]
fn initial_draw_commit_precedes_show_and_material_completion_flushes_without_showing_again() {
    let fixture = Fixture::new();
    let events = fixture.trace.draw_events.borrow();
    let show = events
        .iter()
        .position(|event| matches!(event, DrawEvent::Window(WindowOp::Show(_))))
        .unwrap();
    let draw = events
        .iter()
        .position(|event| matches!(event, DrawEvent::Draw(_)))
        .unwrap();
    let commit = events
        .iter()
        .position(|event| matches!(event, DrawEvent::Commit))
        .unwrap();
    assert!(draw < commit && commit < show);
    drop(events);
    fixture.trace.deferred_decodes.set(true);
    fixture.command(Command::Hide);
    fixture.command(Command::Show);
    fixture.settle();
    let (key, limit) = *fixture.trace.decode_requests.borrow().last().unwrap();
    assert_eq!(
        frames(&fixture).last().unwrap().status,
        MaterialStatus::Loading
    );
    clear(&fixture);
    fixture.driver.submit_display(key, limit);
    fixture.settle();
    assert_eq!(final_frame(&fixture).status, MaterialStatus::Ready);
    assert!(
        !fixture
            .trace
            .draw_events
            .borrow()
            .iter()
            .any(|event| matches!(event, DrawEvent::Window(WindowOp::Show(_))))
    );
    clear(&fixture);
    fixture.driver.display_changed();
    assert!(
        frames(&fixture).is_empty(),
        "refresh is a geometry/monitor survey only"
    );
}

#[test]
fn menu_entry_flushes_crop_cancellation_and_reentrant_menu_drive_flushes_materials() {
    let fixture = Fixture::new();
    cropped(&fixture);
    fixture.trace.deferred_decodes.set(true);
    fixture.command(Command::Hide);
    fixture.command(Command::Show);
    fixture.settle();
    let original = fixture.shown();
    let (key, _) = *fixture.trace.decode_requests.borrow().last().unwrap();
    edit_crop(&fixture);
    clear(&fixture);
    let trace = fixture.trace.clone();
    *fixture.trace.menu.borrow_mut() = Some(Box::new(move |_, driver| {
        let snapshots: Vec<_> = trace
            .draw_events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                DrawEvent::Draw(frame) => Some(frame.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(snapshots.len(), 1, "flush before entering TrackPopupMenu");
        assert_eq!(snapshots[0].window, draw_batch::physical(original.window));
        assert_eq!(snapshots[0].view, original.view);
        assert_eq!(snapshots[0].preview, None);
        assert!(matches!(
            trace.draw_events.borrow().last(),
            Some(DrawEvent::Commit)
        ));
        driver.service.enqueue(Input::Display {
            key,
            result: Ok(Response::DisplayImage(None)),
        });
        driver.drive();
        let snapshots: Vec<_> = trace
            .draw_events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                DrawEvent::Draw(frame) => Some(frame.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            snapshots.len(),
            2,
            "nested drive has its own queue-empty boundary"
        );
        assert_eq!(snapshots[1].status, MaterialStatus::Failed);
        assert!(matches!(
            driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Open { .. }
        ));
        0
    }));
    fixture.command(Command::MenuKey);
    assert_eq!(frames(&fixture).len(), 2);
    assert_eq!(commits(&fixture), 2);
}

#[test]
fn all_dirty_surfaces_finish_before_the_single_device_commit() {
    let fixture = Fixture::new();
    fixture.command(Command::Duplicate(fixture.item));
    fixture.settle();
    let items = fixture
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .shown_items()
        .to_vec();
    assert_eq!(items.len(), 2);
    clear(&fixture);
    for item in items {
        fixture
            .driver
            .service
            .enqueue(Input::Event(Event::Command(Command::SetOpacity {
                item: item.id,
                opacity: 0.5,
            })));
    }
    fixture.driver.drive();
    let drawn = frames(&fixture);
    assert_eq!(drawn.len(), 2);
    assert_ne!(drawn[0].item, drawn[1].item);
    assert!(drawn.iter().all(|frame| frame.view.opacity == 0.5));
    assert_eq!(commits(&fixture), 1);
    assert!(matches!(
        fixture.trace.draw_events.borrow().last(),
        Some(DrawEvent::Commit)
    ));
}

#[test]
fn synchronous_window_dpi_results_are_rendered_once_at_the_final_physical_size() {
    let fixture = Fixture::new();
    cropped(&fixture);
    let item = fixture.item;
    fixture.inject(Trigger::Window, move |driver| {
        driver.window_event(Event::DpiChanged {
            item,
            suggested: Rect {
                x: 1300.0,
                y: 100.0,
                width: 120.0,
                height: 240.0,
            },
            monitor: secondary(),
        })
    });
    clear(&fixture);
    fixture.command(Command::SetView {
        item,
        view: ItemView {
            rotation: Rotation90::Deg90,
            ..fixture.shown().view
        },
    });
    let frame = final_frame(&fixture);
    assert_eq!(
        frame.window.rect,
        Rect {
            x: 1300.0,
            y: 100.0,
            width: 120.0,
            height: 240.0
        }
    );
    assert_eq!(frame.dpi, 144);
}

#[test]
fn flush_reentry_collects_dpi_before_queued_input_and_reaches_a_stable_frame() {
    let fixture = Fixture::new();
    clear(&fixture);
    let item = fixture.item;
    *fixture.trace.draw_callback.borrow_mut() = Some(Box::new(move |driver| {
        assert!(driver.executing.get());
        assert!(
            driver.engine.try_borrow_mut().is_ok(),
            "no engine borrow across drawing"
        );
        assert!(
            driver.host.try_borrow_mut().is_err(),
            "WndProc must not borrow the active host"
        );
        driver.window_event(Event::DpiChanged {
            item,
            suggested: Rect {
                x: 1300.0,
                y: 100.0,
                width: 120.0,
                height: 60.0,
            },
            monitor: secondary(),
        });
        driver.dispatch_event(Event::Command(Command::SetOpacity { item, opacity: 0.5 }));
        assert!(driver.executing.get());
    }));
    fixture.command(Command::SetOpacity {
        item,
        opacity: 0.75,
    });
    let drawn = frames(&fixture);
    assert_eq!(drawn.len(), 2);
    assert_eq!(drawn[0].view.opacity, 0.75);
    assert_eq!(drawn[1].view.opacity, 0.5);
    assert_eq!(
        drawn[1].window,
        draw_batch::physical(fixture.shown().window)
    );
    assert_eq!(drawn[1].window.rect.x, 1300.0);
    assert_eq!(commits(&fixture), 2);
    assert!(!fixture.driver.host.borrow().has_pending_draws());
}

#[test]
fn drawing_failure_uses_existing_terminal_or_single_rebuild_policy_without_commit() {
    for failures in [
        vec![RenderFailure::Unavailable],
        vec![RenderFailure::DeviceLost, RenderFailure::DeviceLost],
    ] {
        let fixture = Fixture::new();
        clear(&fixture);
        fixture.trace.effects.borrow_mut().clear();
        *fixture.trace.draw_errors.borrow_mut() = failures.clone().into();
        fixture.command(Command::SetOpacity {
            item: fixture.item,
            opacity: 0.5,
        });
        fixture.settle();
        assert_eq!(frames(&fixture).len(), failures.len());
        assert_eq!(commits(&fixture), 0, "no commit after a failed EndDraw");
        assert!(fixture.trace.windows.borrow().is_empty());
        assert!(!fixture.driver.host.borrow().has_pending_draws());
        // One reset on the terminal path, plus the existing one-time rebuild.
        assert_eq!(
            fixture
                .trace
                .effects
                .borrow()
                .iter()
                .filter(|effect| matches!(effect, Effect::ResetRenderer))
                .count(),
            failures.len()
        );
        assert!(fixture.driver.service.drain_notifications().contains(
            &RefBoardNotification::Board(Notification::RenderingUnavailable)
        ));
    }
}

#[test]
fn dirty_items_are_discarded_by_close_reset_stop_panic_and_cleanup_without_drawing() {
    for exit in 0..6 {
        let fixture = Fixture::new();
        clear(&fixture);
        if exit == 4 {
            fixture.inject(Trigger::Window, |driver| driver.fail());
            fixture.key(ItemKey::Right, false);
        } else if exit == 0 || exit == 2 || exit == 5 {
            fixture
                .driver
                .engine
                .borrow_mut()
                .actions
                .push_back(Action::Effect(Effect::ApplyView {
                    item: fixture.item,
                    view: ItemView {
                        opacity: 0.5,
                        ..Default::default()
                    },
                }));
            if exit != 5 {
                fixture
                    .driver
                    .engine
                    .borrow_mut()
                    .actions
                    .push_back(Action::Effect(if exit == 0 {
                        Effect::CloseItem(fixture.item)
                    } else {
                        Effect::ResetRenderer
                    }));
                fixture.driver.drive();
            } else {
                // execute stages dirty; cleanup must never render it.
                let action = fixture
                    .driver
                    .engine
                    .borrow_mut()
                    .actions
                    .pop_front()
                    .unwrap();
                fixture.driver.execute(action);
                assert!(fixture.driver.host.borrow().has_pending_draws());
                fixture.driver.cleanup();
            }
        } else {
            fixture
                .driver
                .service
                .enqueue(Input::Event(Event::Command(Command::SetOpacity {
                    item: fixture.item,
                    opacity: 0.5,
                })));
            fixture
                .driver
                .service
                .enqueue(Input::Event(Event::Command(match exit {
                    1 => Command::Hide,
                    _ => Command::Shutdown,
                })));
            fixture.driver.drive();
        }
        assert!(frames(&fixture).is_empty());
        assert_eq!(commits(&fixture), 0);
        assert!(!fixture.driver.host.borrow().has_pending_draws());
    }
}
