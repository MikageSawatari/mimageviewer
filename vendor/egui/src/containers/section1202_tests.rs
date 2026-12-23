use crate::*;

fn layer(name: &str) -> LayerId {
    LayerId::new(Order::Foreground, Id::unique(name))
}

fn pass(ctx: &Context, events: Vec<Event>, mut draw: impl FnMut(&Context)) {
    ctx.run_pass(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
            events,
            ..Default::default()
        },
        |ctx| draw(ctx),
    )
    .drop_without_applying_deltas();
}

fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn above(ctx: &Context, upper: LayerId, lower: LayerId) {
    let ids: Vec<_> = ctx.memory(|m| m.layer_ids().collect());
    assert!(
        ids.iter().position(|l| *l == upper).unwrap()
            > ids.iter().position(|l| *l == lower).unwrap(),
        "{ids:?}"
    );
}

#[test]
fn section1202_kind_priority_table_and_explicit_raise() {
    for (kind, high) in [
        (UiKind::Window, true),
        (UiKind::Modal, true),
        (UiKind::Popup, true),
        (UiKind::Menu, true),
        (UiKind::GenericArea, false),
        (UiKind::Tooltip, false),
    ] {
        for explicit in [false, true] {
            let ctx = Context::default();
            let child = layer("child");
            let parent = layer("parent");
            // Retain the closed child's old position below the parent.
            pass(&ctx, vec![], |ctx| {
                ctx.move_to_top(child);
                ctx.move_to_top(parent);
            });
            pass(&ctx, vec![], |_| {});
            pass(&ctx, vec![], |ctx| {
                ctx.memory_mut(|m| m.areas_mut().touch(parent));
                Area::new(child.id)
                    .kind(kind)
                    .order(child.order)
                    .show(ctx, |ui| {
                        ui.allocate_space(vec2(100.0, 100.0));
                    });
                if explicit {
                    ctx.move_to_top(child);
                }
            });
            if high || explicit {
                above(&ctx, child, parent);
            } else {
                above(&ctx, parent, child);
            }
        }
    }
}

#[test]
fn section1202_real_windows_reopen_and_route_clicks() {
    // Together, separate passes, and the pointer events emitted for a tap.
    for mode in 0..3 {
        let ctx = Context::default();
        let parent = layer("parent");
        let child = layer("child");
        let mut opened = true;
        let mut open_rect = Rect::NOTHING;
        let mut child_rect = Rect::NOTHING;
        let mut hits = 0;
        let mut draw = |ctx: &Context| {
            Window::new("parent")
                .id(parent.id)
                .order(parent.order)
                .fixed_pos(pos2(20.0, 20.0))
                .fixed_size(vec2(360.0, 300.0))
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(360.0, 300.0));
                    let button = ui.button("open child");
                    open_rect = button.rect;
                    if button.clicked() {
                        opened = true;
                    }
                });
            if opened {
                Window::new("child")
                    .id(child.id)
                    .order(child.order)
                    .fixed_pos(pos2(140.0, 100.0))
                    .fixed_size(vec2(180.0, 120.0))
                    .show(ctx, |ui| {
                        let button = ui.button("child target");
                        child_rect = button.rect;
                        hits += usize::from(button.clicked());
                    });
            }
        };
        for _ in 0..3 {
            pass(&ctx, vec![], &mut draw);
        }
        drop(draw);
        assert!(
            AreaState::load(&ctx, parent.id)
                .unwrap()
                .rect()
                .contains_rect(child_rect)
        );
        opened = false;
        // Use a fresh closure per pass so the state can be changed between passes.
        let mut frame = |events: Vec<Event>, opened: &mut bool| {
            pass(&ctx, events, |ctx| {
                Window::new("parent")
                    .id(parent.id)
                    .order(parent.order)
                    .fixed_pos(pos2(20.0, 20.0))
                    .fixed_size(vec2(360.0, 300.0))
                    .show(ctx, |ui| {
                        ui.set_min_size(vec2(360.0, 300.0));
                        let button = ui.button("open child");
                        if button.clicked() {
                            *opened = true;
                        }
                    });
                if *opened {
                    Window::new("child")
                        .id(child.id)
                        .order(child.order)
                        .fixed_pos(pos2(140.0, 100.0))
                        .fixed_size(vec2(180.0, 120.0))
                        .show(ctx, |ui| {
                            let button = ui.button("child target");
                            child_rect = button.rect;
                            hits += usize::from(button.clicked());
                        });
                }
            });
            child_rect
        };
        for _ in 0..2 {
            frame(vec![], &mut opened);
        }
        let parent_point = pos2(50.0, 280.0);
        assert_eq!(ctx.layer_id_at(parent_point), Some(parent));
        frame(
            vec![
                Event::PointerMoved(parent_point),
                pointer(parent_point, true),
            ],
            &mut opened,
        );
        frame(vec![pointer(parent_point, false)], &mut opened);
        above(&ctx, parent, child);
        let p = open_rect.center();
        frame(vec![Event::PointerMoved(p)], &mut opened);
        assert_eq!(ctx.layer_id_at(p), Some(parent));
        let reopened_child_rect = if mode == 1 {
            frame(vec![pointer(p, true)], &mut opened);
            frame(vec![pointer(p, false)], &mut opened)
        } else {
            let mut events = vec![pointer(p, true), pointer(p, false)];
            if mode == 2 {
                // Touch integrations send pointer events in addition to Touch events.
                events.insert(
                    0,
                    Event::Touch {
                        device_id: TouchDeviceId(0),
                        id: TouchId(0),
                        phase: TouchPhase::Start,
                        pos: p,
                        force: None,
                    },
                );
                events.push(Event::Touch {
                    device_id: TouchDeviceId(0),
                    id: TouchId(0),
                    phase: TouchPhase::End,
                    pos: p,
                    force: None,
                });
            }
            frame(events, &mut opened)
        };
        assert!(opened);
        above(&ctx, child, parent);
        assert!(
            AreaState::load(&ctx, parent.id)
                .unwrap()
                .rect()
                .contains_rect(reopened_child_rect)
        );
        let p = reopened_child_rect.center();
        frame(vec![Event::PointerMoved(p)], &mut opened);
        frame(vec![pointer(p, true), pointer(p, false)], &mut opened);
        // Existing, visible windows still rise on interaction alone.
        assert_eq!(ctx.layer_id_at(parent_point), Some(parent));
        frame(
            vec![
                Event::PointerMoved(parent_point),
                pointer(parent_point, true),
            ],
            &mut opened,
        );
        above(&ctx, parent, child);
        frame(vec![pointer(parent_point, false)], &mut opened);
        drop(frame);
        assert_eq!(hits, 1);
    }
}

#[test]
fn section1202_generic_hud_does_not_overtake_pressed_or_dragged_panel() {
    for drag in [false, true] {
        let ctx = Context::default();
        let hud = layer("hud");
        let panel = layer("panel");
        let draw = |ctx: &Context, hud_visible| {
            if hud_visible {
                Area::new(hud.id)
                    .order(hud.order)
                    .fixed_pos(pos2(20.0, 20.0))
                    .show(ctx, |ui| {
                        ui.allocate_space(vec2(200.0, 200.0));
                    });
            }
            Area::new(panel.id)
                .order(panel.order)
                .default_pos(pos2(20.0, 20.0))
                .movable(true)
                .show(ctx, |ui| {
                    ui.allocate_space(vec2(200.0, 200.0));
                });
        };
        for _ in 0..3 {
            pass(&ctx, vec![], |ctx| draw(ctx, true));
        }
        for _ in 0..2 {
            pass(&ctx, vec![], |ctx| draw(ctx, false));
        }
        let p = pos2(80.0, 80.0);
        pass(&ctx, vec![Event::PointerMoved(p)], |ctx| draw(ctx, false));
        pass(&ctx, vec![pointer(p, true)], |ctx| draw(ctx, !drag));
        if drag {
            pass(
                &ctx,
                vec![Event::PointerMoved(p + vec2(20.0, 20.0))],
                |ctx| draw(ctx, true),
            );
        }
        above(&ctx, panel, hud);
    }
}

#[test]
fn section1202_discard_keeps_first_pass_order() {
    let ctx = Context::default();
    let child = layer("child");
    let parent = layer("parent");
    pass(&ctx, vec![], |ctx| {
        ctx.move_to_top(child);
        ctx.move_to_top(parent);
    });
    let mut passes = 0;
    ctx.run_pass(RawInput::default(), |ctx| {
        passes += 1;
        if ctx.current_pass_index() == 0 {
            ctx.memory_mut(|m| m.areas_mut().touch(parent));
            ctx.move_to_top(child);
            ctx.request_discard("section1202");
        } else {
            above(ctx, child, parent);
        }
    })
    .drop_without_applying_deltas();
    assert_eq!(passes, 2);
    above(&ctx, child, parent);
}

#[test]
fn section1202_foreground_combobox_reopens_after_sizing_and_selects() {
    let ctx = Context::default();
    let parent = layer("combo parent");
    let mut combo = Rect::NOTHING;
    let mut item = Rect::NOTHING;
    let selected = std::cell::Cell::new(0);
    let mut popup = Id::NULL;
    let mut frame = |events: Vec<Event>, raise_parent: bool| {
        let mut value = selected.get();
        pass(&ctx, events, |ctx| {
            if raise_parent {
                ctx.move_to_top(parent);
            }
            Window::new("combo parent")
                .id(parent.id)
                .order(parent.order)
                .fixed_pos(pos2(40.0, 40.0))
                .show(ctx, |ui| {
                    // Tall enough that the drop-down opens over the parent.
                    ui.set_min_size(vec2(240.0, 220.0));
                    let response = ComboBox::from_id_salt("combo")
                        .selected_text("choose")
                        .show_ui(ui, |ui| {
                            item = ui.selectable_value(&mut value, 1, "one").rect;
                        })
                        .response;
                    combo = response.rect;
                    popup = response.id.with("popup");
                });
        });
        selected.set(value);
        (combo, item, popup, value)
    };
    let mut rect = Rect::NOTHING;
    for _ in 0..3 {
        rect = frame(vec![], false).0;
    }
    for _ in 0..2 {
        selected.set(0);
        assert_eq!(frame(vec![], false).3, 0);
        let p = rect.center();
        frame(vec![Event::PointerMoved(p)], true);
        frame(vec![pointer(p, true), pointer(p, false)], false);
        // Popup forces an invisible sizing pass on each opening.
        frame(vec![], false);
        let (_, item, popup, _) = frame(vec![], false);
        above(&ctx, LayerId::new(Order::Foreground, popup), parent);
        let p = item.center();
        assert!(AreaState::load(&ctx, parent.id).unwrap().rect().contains(p));
        frame(vec![Event::PointerMoved(p)], false);
        let result = frame(vec![pointer(p, true), pointer(p, false)], false);
        assert_eq!(result.3, 1);
        assert!(!Popup::is_id_open(&ctx, popup));
        for _ in 0..2 {
            rect = frame(vec![], true).0;
        }
    }
}
