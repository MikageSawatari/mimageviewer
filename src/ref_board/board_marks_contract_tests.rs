//! Real Driver, FIFO store, WindowModel and drawing batches; no desktop use.
use super::*;
use crate::ref_board::{
    marks::{DrawnMark, DrawnShape, Mark, Tool},
    memo,
};

fn select(f: &Fixture, tool: Tool) {
    f.command(Command::MarkTool { item: f.item, tool });
}
fn release(f: &Fixture, point: Point) {
    f.command(Command::PointerReleased {
        item: f.item,
        point,
        button: PointerButton::Left,
    });
}
fn click(f: &Fixture, point: Point) {
    f.down(point);
    release(f, point);
}

#[test]
fn text_mark_edit_uses_production_driver_commit_focus_outside_empty_and_cancel_paths() {
    for ending in 0..5 {
        let f = Fixture::new();
        let before = f.saved();
        select(&f, Tool::Text);
        f.down(Point { x: 140.0, y: 120.0 });
        let edit = f.trace.memo_edit.get().unwrap();
        assert!(matches!(
            edit.target,
            memo::Target::TextMark { size: 16.0, .. }
        ));
        assert_eq!(f.gesture(), Gesture::Idle);
        assert!(matches!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Reject(memo::RejectModal::MemoEdit(_))
        ));
        let text = if ending == 3 { "" } else { "攻略地点😀" };
        *f.trace.memo_draft.borrow_mut() = text.into();
        if ending == 2 {
            // The real CollectMemoText -> MemoFinished continuation, and its
            // consumed UP, must also append a text mark rather than save memo.
            f.down(Point { x: 141.0, y: 121.0 });
            release(&f, Point { x: 141.0, y: 121.0 });
        } else {
            if ending == 0 {
                assert_eq!(
                    memo::edit_key_for(edit.target, 13, false, false),
                    Some(true)
                );
            }
            f.driver
                .post_memo_finished(edit, (ending != 4).then(|| text.into()));
            assert_eq!(f.trace.memo_edit.get(), Some(edit), "callback only posts");
            f.driver.drive();
        }
        f.settle();
        assert!(f.trace.memo_edit.get().is_none());
        let row = f.saved();
        assert_eq!(row.memo, before.memo);
        assert_eq!(row.image_hash, before.image_hash);
        assert_eq!(row.placement, before.placement);
        assert_eq!(row.view, before.view);
        if ending < 3 {
            let memo::Target::TextMark { at, size, .. } = edit.target else {
                unreachable!()
            };
            assert_eq!(
                row.marks,
                vec![Mark::Text {
                    at,
                    size,
                    text: text.into(),
                    color: crate::ref_board::marks::LEGACY_COLOR
                }]
            );
            assert!(
                f.trace
                    .effects
                    .borrow()
                    .iter()
                    .any(|e| matches!(e, Effect::ApplyMarks { revision: 1, .. }))
            );
        } else {
            assert!(row.marks.is_empty());
        }
    }
}

#[test]
fn text_editor_creation_and_resync_use_clicked_monitor_work_area() {
    let f = Fixture::with_placement_and_screens(
        Placement {
            x: 950,
            y: 100,
            scale: 5.0,
            monitor_device: primary().device,
            monitor_work_rect: primary().work_rect,
            dpi: 96,
        },
        Box::new(Screens),
    );
    let before = f.saved();
    assert_eq!(f.shown().monitor.device, primary().device);
    select(&f, Tool::Text);
    let point = Point {
        x: 1250.0,
        y: 200.0,
    };
    f.down(point);
    let edit = f.trace.memo_edit.get().unwrap();
    let editor_rows = f.trace.memo_editor_rects.borrow();
    let matching: Vec<_> = editor_rows
        .iter()
        .filter(|(owner, _, _)| *owner == edit)
        .collect();
    assert!(
        matching.len() >= 2,
        "creation and redraw both synchronize editor position"
    );
    for (_, rect, monitor) in matching {
        assert_eq!(monitor.device, secondary().device);
        assert_eq!(rect.width, 200.0 * f64::from(secondary().dpi) / 96.0);
        assert!(
            rect.x >= monitor.work_area().x
                && rect.x + rect.width <= monitor.work_area().x + monitor.work_area().width
        );
        assert_eq!(rect.y, point.y);
    }
    drop(editor_rows);
    f.driver.post_memo_finished(edit, None);
    f.driver.drive();
    assert_eq!(f.saved().placement, before.placement);
}

#[test]
fn eraser_second_queued_click_cannot_use_shapes_from_before_the_first_deletion() {
    let f = Fixture::new();
    let point = Point { x: 140.0, y: 120.0 };
    select(&f, Tool::Ellipse);
    click(&f, point);
    click(&f, point);
    f.settle();
    assert_eq!(f.saved().marks.len(), 2);
    select(&f, Tool::Eraser);
    f.trace.mark_queries.borrow_mut().clear();
    for _ in 0..2 {
        f.driver.post_event(Event::Command(Command::PointerDown {
            item: f.item,
            point,
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: false,
        }));
    }
    f.driver.drive();
    assert_eq!(f.shown().marks.len(), 1);
    assert_eq!(
        &*f.trace.mark_queries.borrow(),
        &[(f.item, 2, 2, Some(1)), (f.item, 3, 2, None)]
    );
    f.settle();
    assert_eq!(f.saved().marks.len(), 1);
    f.command(Command::PointerDown {
        item: f.item,
        point,
        button: PointerButton::Left,
        modifiers: Modifiers::default(),
        double_click: true,
    });
    release(&f, point);
    f.settle();
    assert!(f.saved().marks.is_empty());
}

#[test]
fn eraser_removes_width_five_mark_through_recording_host() {
    let f = Fixture::new();
    f.command(Command::SetMarkStyle(
        crate::ref_board::marks::MarkStyleChoice::Width(2),
    ));
    select(&f, Tool::Ellipse);
    let point = Point { x: 140.0, y: 120.0 };
    click(&f, point);
    f.settle();
    assert!(matches!(
        f.saved().marks[0],
        Mark::Ellipse { width: 5.0, .. }
    ));
    {
        let drawn = f.trace.drawn_marks.borrow();
        assert!(matches!(
            drawn[&f.item].shapes[0].shape,
            DrawnShape::Ellipse(_, 5.0)
        ));
    }
    select(&f, Tool::Eraser);
    f.trace.mark_queries.borrow_mut().clear();
    click(&f, point);
    f.settle();
    assert!(
        f.trace
            .mark_queries
            .borrow()
            .iter()
            .any(|(_, _, _, hit)| *hit == Some(0))
    );
    assert!(f.saved().marks.is_empty());
}

#[test]
fn driver_moves_preview_without_saving_then_release_or_capture_loss_clears_it() {
    for lost in [false, true] {
        let f = Fixture::new();
        f.command(Command::SetMarkStyle(
            crate::ref_board::marks::MarkStyleChoice::Color(4),
        ));
        f.command(Command::SetMarkStyle(
            crate::ref_board::marks::MarkStyleChoice::Width(2),
        ));
        select(&f, Tool::Ellipse);
        f.down(Point { x: 140.0, y: 120.0 });
        let mut previews = Vec::new();
        let mut commands = Vec::new();
        for point in [Point { x: 145.0, y: 122.0 }, Point { x: 150.0, y: 125.0 }] {
            f.command(Command::PointerMove {
                item: f.item,
                point,
            });
            let frame = f
                .trace
                .draw_events
                .borrow()
                .iter()
                .rev()
                .find_map(|event| match event {
                    DrawEvent::Draw(frame) => Some(frame.clone()),
                    _ => None,
                })
                .unwrap();
            previews.push(frame.mark_preview.unwrap());
            commands.push(f.trace.mark_commands.borrow().last().unwrap().1.clone());
            assert!(f.saved().marks.is_empty());
            assert!(
                f.trace
                    .mark_commands
                    .borrow()
                    .last()
                    .unwrap()
                    .1
                    .iter()
                    .any(|op| matches!(
                        op,
                        crate::ref_board::render_plan::MarkOp::Ellipse { index: None, color, width:5.0, .. } if *color == crate::ref_board::marks::COLORS[4].0
                    ))
            );
        }
        assert_ne!(previews[0], previews[1]);
        assert_ne!(commands[0], commands[1]);
        if lost {
            f.driver
                .dispatch_event(Event::CaptureLost { token: f.token() });
        } else {
            release(&f, Point { x: 150.0, y: 125.0 });
        }
        let frame = f
            .trace
            .draw_events
            .borrow()
            .iter()
            .rev()
            .find_map(|event| match event {
                DrawEvent::Draw(frame) => Some(frame.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(frame.mark_preview, None);
        assert_eq!(f.saved().marks.len(), usize::from(!lost));
        assert_eq!(frame.marks.len(), usize::from(!lost));
    }
}

#[test]
fn pointer_toolbar_double_clicks_and_text_and_menu_entry_raise_once() {
    let f = Fixture::with_placement_and_screens(
        Placement {
            x: 100,
            y: 100,
            scale: 5.0,
            monitor_device: primary().device,
            monitor_work_rect: primary().work_rect,
            dpi: 96,
        },
        Box::new(Screens),
    );
    let band = crate::ref_board::marks::toolbar_layout(
        f.shown().window.rect,
        96,
        geometry::GripMetrics::assumed(96),
        crate::ref_board::marks::ToolbarView::default(),
    )
    .unwrap();
    let p = |i: usize| Point {
        x: band.buttons[i].x + 10.0,
        y: band.buttons[i].y + 10.0,
    };
    f.driver
        .dispatch_event(Event::PointerObserved(PointerObservation {
            item: Some(f.item),
            point: p(0),
        }));
    for (i, double) in [(0, false), (1, true), (1, true)] {
        f.settle();
        let before = f.trace.store_raise_requests.load(AtomicOrdering::SeqCst);
        f.command(Command::PointerDown {
            item: f.item,
            point: p(i),
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: double,
        });
        f.settle();
        assert_eq!(
            f.trace.store_raise_requests.load(AtomicOrdering::SeqCst),
            before + 1
        );
    }
    assert_eq!(f.gesture(), Gesture::Idle);
    for tool in [Tool::Text, Tool::Eraser] {
        let before = f.trace.store_raise_requests.load(AtomicOrdering::SeqCst);
        *f.trace.menu.borrow_mut() = Some(Box::new(
            move |_, _| if tool == Tool::Text { 203 } else { 204 },
        ));
        f.command(Command::ItemMenu {
            item: f.item,
            point: Point { x: 300.0, y: 220.0 },
        });
        f.settle();
        assert_eq!(
            f.trace.store_raise_requests.load(AtomicOrdering::SeqCst),
            before + 1
        );
        if tool == Tool::Text {
            let before = f.trace.store_raise_requests.load(AtomicOrdering::SeqCst);
            f.down(Point { x: 300.0, y: 220.0 });
            f.settle();
            assert_eq!(
                f.trace.store_raise_requests.load(AtomicOrdering::SeqCst),
                before + 1
            );
            let edit = f.trace.memo_edit.get().unwrap();
            f.driver.post_memo_finished(edit, None);
            f.driver.drive();
            f.settle();
        } else {
            f.command(Command::CancelGesture);
        }
    }
}

#[test]
fn eraser_uses_injected_measured_text_bounds_and_clipped_shape_not_character_count() {
    let f = Fixture::new();
    select(&f, Tool::Text);
    f.down(Point { x: 110.0, y: 110.0 });
    let edit = f.trace.memo_edit.get().unwrap();
    f.driver.post_memo_finished(edit, Some("日本語😀".into()));
    f.driver.drive();
    f.settle();
    select(&f, Tool::Eraser);
    // This recorder cannot measure DirectWrite. Inject the exact box the
    // renderer would report, deliberately unrelated to the character count.
    {
        let mut entries = f.trace.drawn_marks.borrow_mut();
        let drawn = entries.get_mut(&f.item).unwrap();
        assert_eq!(drawn.revision, 1);
        drawn.shapes = vec![DrawnMark {
            index: 0,
            shape: DrawnShape::Text(Rect {
                x: 30.0,
                y: 10.0,
                width: 5.0,
                height: 12.0,
            }),
        }];
    }
    click(&f, Point { x: 120.0, y: 115.0 });
    assert_eq!(f.shown().marks.len(), 1);
    click(&f, Point { x: 132.0, y: 115.0 });
    f.settle();
    assert!(f.saved().marks.is_empty());
}

#[test]
fn item_menu_mark_tools_and_clear_commands_are_enabled_from_current_marks() {
    let f = Fixture::new();
    let entries = f
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .item_menu_entries(f.item, &[]);
    for (i, tool) in crate::ref_board::marks::TOOLS.into_iter().enumerate() {
        assert_eq!(
            crate::ref_board::hotkey_runtime::menu_command(&entries, 201 + i as u32),
            Some(Command::MarkTool { item: f.item, tool })
        );
    }
    assert_eq!(
        crate::ref_board::hotkey_runtime::menu_command(&entries, 205),
        None
    );
    select(&f, Tool::Box);
    click(&f, Point { x: 140.0, y: 120.0 });
    f.command(Command::CancelGesture);
    let entries = f
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .item_menu_entries(f.item, &[]);
    assert_eq!(
        crate::ref_board::hotkey_runtime::menu_command(&entries, 205),
        Some(Command::RemoveLastMark(f.item))
    );
    assert_eq!(
        crate::ref_board::hotkey_runtime::menu_command(&entries, 206),
        Some(Command::ClearMarks(f.item))
    );
    f.command(Command::RemoveLastMark(f.item));
    assert!(f.saved().marks.is_empty());
}

#[test]
fn marks_remain_in_view_only_and_roundtrip_hide_reload_and_duplicate() {
    let f = Fixture::new();
    f.command(Command::SetMarkStyle(
        crate::ref_board::marks::MarkStyleChoice::Color(1),
    ));
    f.command(Command::SetMarkStyle(
        crate::ref_board::marks::MarkStyleChoice::Width(2),
    ));
    select(&f, Tool::Ellipse);
    click(&f, Point { x: 140.0, y: 120.0 });
    let marks = f.saved().marks;
    assert!(
        matches!(marks[0],Mark::Ellipse {color,width:5.0,..} if color==crate::ref_board::marks::COLORS[1].0)
    );
    f.command(Command::SetMode(OperationMode::ViewOnly));
    assert_eq!(f.shown().marks, marks);
    f.command(Command::Hide);
    f.command(Command::Show);
    f.settle();
    let frame = f
        .trace
        .draw_events
        .borrow()
        .iter()
        .rev()
        .find_map(|event| match event {
            DrawEvent::Draw(frame) if frame.item == f.item => Some(frame.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(frame.marks, marks);
    assert_eq!(frame.toolbar, None);
    f.command(Command::SetMode(OperationMode::Movable));
    f.command(Command::Duplicate(f.item));
    f.settle();
    let rows = Store::open_at(&f.temp.path().join(DB_NAME))
        .unwrap()
        .load_items(f.workspace)
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.marks == marks));
}
