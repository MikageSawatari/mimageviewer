//! Reducer contracts use real pointer facts, including UP without a MOVE.
use super::*;
use crate::ref_board::{
    marks::{self, Mark, Tool, ToolbarView},
    memo,
};

fn command(state: BoardState, command: Command) -> Transition {
    state.reduce(Event::Command(command))
}
fn enter(state: BoardState, tool: Tool) -> BoardState {
    command(state, Command::MarkTool { item: ITEM, tool }).state
}
fn down(state: BoardState, point: Point) -> Transition {
    command(
        state,
        Command::PointerDown {
            item: ITEM,
            point,
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: false,
        },
    )
}
fn up(state: BoardState, point: Point) -> Transition {
    command(
        state,
        Command::PointerReleased {
            item: ITEM,
            point,
            button: PointerButton::Left,
        },
    )
}
fn saved(transition: &Transition) -> bool {
    transition
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::SaveMarks { .. }))
}
fn ink() -> Mark {
    Mark::Ellipse {
        rect: NormRect {
            left: 0.4,
            top: 0.4,
            right: 0.6,
            bottom: 0.6,
        },
    }
}
fn drawing() -> BoardState {
    let mut state = ready();
    state.item_mut(ITEM).unwrap().marks.push(ink());
    down(enter(state, Tool::Box), Point { x: 500.0, y: 320.0 }).state
}

#[test]
fn toolbar_click_enters_switches_exits_and_background_never_starts_a_drag() {
    let state = ready();
    let rect = crate::ref_board::draw_batch::physical(state.item(ITEM).unwrap().window).rect;
    let band = marks::toolbar_layout(rect, 96, state.grip_metrics(96)).unwrap();
    let point = |i: usize| Point {
        x: band.buttons[i].x + 10.0,
        y: band.buttons[i].y + 10.0,
    };
    let hovered = state.reduce(Event::PointerObserved(PointerObservation {
        item: Some(ITEM),
        point: point(0),
    }));
    assert_eq!(
        hovered.state.toolbar_presentation(),
        Some((ITEM, ToolbarView { selected: None }))
    );
    let started = down(hovered.state.clone(), point(0));
    assert!(matches!(
        started.state.gesture(),
        Gesture::Marking {
            item: ITEM,
            tool: Tool::Ellipse,
            drag: None
        }
    ));
    assert!(started.effects.contains(&Effect::FocusItem(ITEM)));
    assert_eq!(
        started
            .effects
            .iter()
            .filter(|e| matches!(e, Effect::SetToolbar { .. }))
            .count(),
        1
    );
    assert_eq!(started.state.cursor_for(ITEM, point(0)), CursorKind::Arrow);
    assert_eq!(
        started.state.cursor_for(ITEM, Point { x: 500.0, y: 320.0 }),
        CursorKind::Cross
    );
    let changed = down(started.state, point(1));
    assert!(changed.effects.contains(&Effect::SetToolbar {
        item: ITEM,
        toolbar: Some(ToolbarView {
            selected: Some(Tool::Box)
        })
    }));
    let background = down(
        changed.state,
        Point {
            x: band.bounds.x + 1.0,
            y: band.bounds.y + 1.0,
        },
    );
    assert!(matches!(
        background.state.gesture(),
        Gesture::Marking {
            tool: Tool::Box,
            drag: None,
            ..
        }
    ));
    let left = command(background.state, Command::PointerLeave(ITEM));
    assert_eq!(
        left.state.toolbar_presentation(),
        Some((
            ITEM,
            ToolbarView {
                selected: Some(Tool::Box)
            }
        ))
    );
    let observed = left
        .state
        .reduce(Event::PointerObserved(PointerObservation {
            item: None,
            point: Point { x: 0.0, y: 0.0 },
        }));
    assert_eq!(observed.state.toolbar_presentation(), left_toolbar());
    let ended = down(observed.state, point(1));
    assert_eq!(*ended.state.gesture(), Gesture::Idle);
    assert!(!saved(&ended));
    let moving = down(hovered.state, Point { x: 500.0, y: 320.0 });
    assert!(matches!(moving.state.gesture(), Gesture::Moving(_)));
    assert!(moving.effects.contains(&Effect::SetToolbar {
        item: ITEM,
        toolbar: None
    }));
}
fn left_toolbar() -> Option<(ItemId, ToolbarView)> {
    Some((
        ITEM,
        ToolbarView {
            selected: Some(Tool::Box),
        },
    ))
}

#[test]
fn mark_release_uses_up_position_without_move_and_commits_each_shape_once() {
    let p = Point { x: 500.0, y: 320.0 };
    let pressed = down(enter(ready(), Tool::Ellipse), p);
    assert!(pressed.state.capture_token().is_some());
    assert!(!saved(&pressed));
    let clicked = up(pressed.state, p);
    assert!(saved(&clicked));
    assert!(
        clicked
            .effects
            .iter()
            .any(|e| matches!(e, Effect::ApplyMarks { revision: 1, .. }))
    );
    assert!(clicked.state.capture_token().is_none());
    let Mark::Ellipse { rect } = clicked.state.item(ITEM).unwrap().marks[0] else {
        unreachable!()
    };
    let (plan, _) = clicked.state.mark_plan(ITEM).unwrap();
    let rect = marks::client_rect(&plan, rect);
    assert!((rect.width - 28.0).abs() < 1e-10 && (rect.height - 28.0).abs() < 1e-10);
    let mut state = clicked.state;
    for end in [
        Point { x: 600.0, y: 320.0 },
        Point { x: 500.0, y: 250.0 },
        Point { x: 350.0, y: 230.0 },
        Point { x: 900.0, y: 700.0 },
    ] {
        let count = state.item(ITEM).unwrap().marks.len();
        let released = up(down(state, p).state, end);
        assert!(saved(&released));
        assert_eq!(released.state.item(ITEM).unwrap().marks.len(), count + 1);
        assert_eq!(
            released.state.item(ITEM).unwrap().revision,
            (count + 1) as u64
        );
        assert!(
            released
                .state
                .item(ITEM)
                .unwrap()
                .marks
                .iter()
                .all(marks::valid)
        );
        state = released.state;
    }
    let count = state.item(ITEM).unwrap().marks.len();
    let double = command(
        state,
        Command::PointerDown {
            item: ITEM,
            point: p,
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: true,
        },
    );
    assert_eq!(double.state.item(ITEM).unwrap().marks.len(), count);
    assert!(double.state.capture_token().is_none());
}

#[test]
fn four_pixel_release_without_move_is_drag_at_rounding_sensitive_origin() {
    let mut state = ready();
    let shown = state.item_mut(ITEM).unwrap();
    shown.window.rect.x = 0.0;
    shown.window.rect.y = 0.0;
    assert_eq!(shown.window.rect.width, 400.0);
    let pressed = down(enter(state, Tool::Box), Point { x: 112.0, y: 100.0 });
    assert!(!saved(&pressed));
    let released = up(pressed.state, Point { x: 116.0, y: 100.0 });
    assert!(saved(&released));
    let Mark::Box { rect } = released.state.item(ITEM).unwrap().marks[0] else {
        unreachable!()
    };
    let (plan, _) = released.state.mark_plan(ITEM).unwrap();
    let rect = marks::client_rect(&plan, rect);
    assert!((rect.width - 4.0).abs() < 1e-10);
    assert!((rect.height - 4.0).abs() < 1e-10);
    assert_eq!(released.state.item(ITEM).unwrap().marks.len(), 1);
}

#[test]
fn cropped_rotated_marks_use_the_same_rounded_window_map_for_press_and_release() {
    let mut state = ready();
    let shown = state.item_mut(ITEM).unwrap();
    shown.view = ItemView {
        rotation: crate::ref_board::model::Rotation90::Deg90,
        flip_h: true,
        flip_v: true,
        crop: NormRect {
            left: 0.2,
            top: 0.25,
            right: 0.8,
            bottom: 0.75,
        },
        ..ItemView::default()
    };
    shown.window.rect = Rect {
        x: -100.4,
        y: 200.6,
        width: 257.4,
        height: 129.4,
    };
    shown.monitor.dpi = 144;
    let state = enter(state, Tool::Box);
    let (plan, rect) = state.mark_plan(ITEM).unwrap();
    assert_eq!(
        rect,
        Rect {
            x: -100.0,
            y: 201.0,
            width: 257.0,
            height: 129.0
        }
    );
    let screen = |point| {
        let point = marks::to_client(&plan, point);
        Point {
            x: rect.x + point.x,
            y: rect.y + point.y,
        }
    };
    let released = up(
        down(state, screen(Point { x: 0.25, y: 0.3 })).state,
        screen(Point { x: 0.5, y: 0.3 }),
    );
    let Mark::Box { rect } = released.state.item(ITEM).unwrap().marks[0] else {
        unreachable!()
    };
    assert!((rect.left - 0.25).abs() < 1e-12 && (rect.right - 0.5).abs() < 1e-12);
    assert!((rect.top + rect.bottom - 0.6).abs() < 1e-12);
    assert!(rect.top >= 0.25 && rect.bottom <= 0.75);
    let rect = marks::client_rect(&plan, rect);
    assert!((rect.width - 6.0).abs() < 1e-10 && rect.height > 6.0);
}

#[test]
fn mark_capture_loss_discards_only_preview_and_lifecycle_cancels_the_session() {
    let state = drawing();
    let lost = state.clone().reduce(Event::CaptureLost {
        token: state.capture_token().unwrap(),
    });
    assert!(matches!(
        lost.state.gesture(),
        Gesture::Marking { drag: None, .. }
    ));
    assert_eq!(lost.state.item(ITEM).unwrap().marks, vec![ink()]);
    assert!(!saved(&lost));
    for event in [
        Event::Command(Command::CancelGesture),
        Event::Command(Command::Key {
            item: ITEM,
            key: ItemKey::Escape,
            modifiers: Modifiers::default(),
        }),
        Event::Command(Command::Hide),
        Event::Command(Command::Switch(B)),
        Event::Command(Command::SetMode(OperationMode::ViewOnly)),
        Event::Command(Command::DeleteWorkspace(A)),
        Event::Command(Command::Shutdown),
        Event::ChangesStopped,
        Event::Command(Command::ItemMenu {
            item: ITEM,
            point: Point { x: 500.0, y: 320.0 },
        }),
        Event::DpiChanged {
            item: ITEM,
            suggested: window().rect,
            monitor: Monitor {
                dpi: 144,
                ..monitor()
            },
        },
    ] {
        let next = state.clone().reduce(event);
        assert_eq!(*next.state.gesture(), Gesture::Idle);
        assert!(next.effects.contains(&Effect::PreviewMark {
            item: ITEM,
            mark: None
        }));
        assert!(next.effects.contains(&Effect::ReleaseCapture));
        assert!(!saved(&next));
        if let Some(shown) = next.state.item(ITEM) {
            assert_eq!(shown.marks, vec![ink()]);
        }
    }
    let state = enter(ready(), Tool::Ellipse);
    let right = command(
        state,
        Command::PointerDown {
            item: ITEM,
            point: Point { x: 500.0, y: 320.0 },
            button: PointerButton::Right,
            modifiers: Modifiers::default(),
            double_click: false,
        },
    );
    let released = command(
        right.state,
        Command::PointerReleased {
            item: ITEM,
            point: Point { x: 500.0, y: 320.0 },
            button: PointerButton::Right,
        },
    );
    assert_eq!(*released.state.gesture(), Gesture::Idle);
    assert!(matches!(released.state.modal(), ModalState::Open { .. }));
}

#[test]
fn marking_rejects_other_items_new_edits_paste_drop_but_allows_copy() {
    let other = ItemId(11);
    let mut state = ready();
    state.shown.push(ShownItem::from_row(&row(other)).unwrap());
    let state = enter(state, Tool::Box);
    assert!(state.press_activates(ITEM, PointerButton::Left));
    assert!(!state.press_activates(other, PointerButton::Left));
    assert_eq!(state.accepts_external_input(ExternalInputKind::Drop), None);
    assert_eq!(state.accepts_external_input(ExternalInputKind::Paste), None);
    let escape_other = command(
        state.clone(),
        Command::Key {
            item: other,
            key: ItemKey::Escape,
            modifiers: Modifiers::default(),
        },
    );
    assert_eq!(escape_other.state.gesture(), state.gesture());
    for command_value in [
        Command::ItemMenu {
            item: other,
            point: Point { x: 500.0, y: 320.0 },
        },
        Command::PointerDown {
            item: other,
            point: Point { x: 500.0, y: 320.0 },
            button: PointerButton::Left,
            modifiers: Modifiers::default(),
            double_click: false,
        },
        Command::Key {
            item: ITEM,
            key: ItemKey::Delete,
            modifiers: Modifiers::default(),
        },
        Command::Key {
            item: ITEM,
            key: ItemKey::Enter,
            modifiers: Modifiers::default(),
        },
        Command::EditMemo(ITEM),
        Command::RemoveItem(ITEM),
        Command::StartCrop(ITEM),
    ] {
        let next = command(state.clone(), command_value);
        assert_eq!(next.state.gesture(), state.gesture());
        assert!(!next.effects.iter().any(|e| matches!(
            e,
            Effect::OpenMenu(_) | Effect::BeginMemoEdit { .. } | Effect::CloseItem(_)
        )));
    }
    let dropped = command(state.clone(), Command::Place(request(1, PlaceSource::Drop)));
    assert!(
        !dropped
            .effects
            .iter()
            .any(|e| matches!(e, Effect::PreparePlacement(_)))
    );
    let copied = command(
        state,
        Command::Key {
            item: ITEM,
            key: ItemKey::C,
            modifiers: Modifiers {
                ctrl: true,
                shift: false,
            },
        },
    );
    assert!(
        copied
            .effects
            .iter()
            .any(|e| matches!(e, Effect::CopyImage { .. }))
    );
}

#[test]
fn text_exits_marking_into_memo_target_and_empty_invalid_limit_and_stop_are_rejected() {
    let point = Point { x: 500.0, y: 320.0 };
    let begun = down(enter(ready(), Tool::Text), point);
    assert_eq!(*begun.state.gesture(), Gesture::Idle);
    let edit = begun.state.memo_edit().unwrap();
    let memo::Target::TextMark { at, size } = edit.target else {
        panic!("wrong target")
    };
    assert!((at.x - 0.5).abs() < 1e-12 && (at.y - 0.6).abs() < 1e-12);
    assert_eq!(size, 32.0);
    assert!(
        begun
            .effects
            .iter()
            .any(|e| matches!(e, Effect::BeginMemoEdit { text, .. } if text.is_empty()))
    );
    for text in ["", "a\nb", "a\0b"] {
        let done = begun.state.clone().reduce(Event::MemoFinished {
            session: edit.session,
            text: Some(text.into()),
        });
        assert!(done.state.item(ITEM).unwrap().marks.is_empty());
        assert!(!saved(&done));
        assert!(done.state.memo_edit().is_none());
    }
    for (text, expected) in [("😀".repeat(50), 1), ("😀".repeat(51), 0)] {
        let done = begun.state.clone().reduce(Event::MemoFinished {
            session: edit.session,
            text: Some(text),
        });
        assert_eq!(done.state.item(ITEM).unwrap().marks.len(), expected);
    }
    let done = begun.state.reduce(Event::MemoFinished {
        session: edit.session,
        text: Some("攻略地点".into()),
    });
    assert!(saved(&done));
    assert_eq!(
        done.state.item(ITEM).unwrap().marks,
        vec![Mark::Text {
            at,
            size,
            text: "攻略地点".into()
        }]
    );
    assert!(done.state.item(ITEM).unwrap().memo.is_empty());
    let mut full = ready();
    full.item_mut(ITEM).unwrap().marks = vec![ink(); marks::LIMIT];
    for tool in [Tool::Ellipse, Tool::Box, Tool::Text] {
        let rejected = down(enter(full.clone(), tool), point);
        assert!(
            rejected
                .effects
                .contains(&Effect::Notify(Notification::InputRejected))
        );
        assert!(rejected.state.memo_edit().is_none());
        assert!(rejected.state.capture_token().is_none());
    }
    let stopped = ready().reduce(Event::ChangesStopped).state;
    let rejected = command(
        stopped,
        Command::MarkTool {
            item: ITEM,
            tool: Tool::Box,
        },
    );
    assert_eq!(*rejected.state.gesture(), Gesture::Idle);
    assert_eq!(rejected.state.toolbar_presentation(), None);
}

#[test]
fn mark_hit_checks_owner_tool_revision_and_deletes_only_the_returned_index() {
    let mut state = ready();
    state.item_mut(ITEM).unwrap().marks = vec![
        ink(),
        Mark::Box {
            rect: NormRect::default(),
        },
    ];
    let state = enter(state, Tool::Eraser);
    let down = down(state, Point { x: 500.0, y: 320.0 });
    assert!(down.effects.contains(&Effect::HitMark {
        item: ITEM,
        point: Point { x: 500.0, y: 320.0 },
        revision: 0
    }));
    for (item, revision, index) in [
        (ITEM, 1, Some(0)),
        (ItemId(11), 0, Some(0)),
        (ITEM, 0, Some(9)),
        (ITEM, 0, None),
    ] {
        let ignored = down.state.clone().reduce(Event::MarkHit {
            item,
            revision,
            index,
        });
        assert!(!saved(&ignored));
        assert_eq!(ignored.state.item(ITEM).unwrap().marks.len(), 2);
    }
    let erased = down.state.reduce(Event::MarkHit {
        item: ITEM,
        revision: 0,
        index: Some(0),
    });
    assert_eq!(
        erased.state.item(ITEM).unwrap().marks,
        vec![Mark::Box {
            rect: NormRect::default()
        }]
    );
    assert!(saved(&erased));
    assert_eq!(erased.state.item(ITEM).unwrap().revision, 1);
    let stale = erased.state.reduce(Event::MarkHit {
        item: ITEM,
        revision: 0,
        index: Some(0),
    });
    assert!(!saved(&stale));
    let ended = command(stale.state, Command::CancelGesture);
    let cleared = command(ended.state, Command::ClearMarks(ITEM));
    assert!(saved(&cleared));
    assert!(cleared.state.item(ITEM).unwrap().marks.is_empty());
}
