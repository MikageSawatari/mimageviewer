use super::*;
#[path = "board_marks_tests.rs"]
mod marks;

const A: WorkspaceId = WorkspaceId(1);
const B: WorkspaceId = WorkspaceId(2);
const C: WorkspaceId = WorkspaceId(3);
const ITEM: ItemId = ItemId(10);

#[test]
fn hover_observation_owns_border_hint_and_ignores_late_leave_and_unchanged_moves() {
    let mut state = ready();
    let other = ItemId(11);
    state.shown.push(ShownItem::from_row(&row(other)).unwrap());
    let point = Point { x: 300.0, y: 250.0 };
    let moved = state.reduce(Event::Command(Command::PointerMove { item: ITEM, point }));
    assert_eq!(moved.state.pointer_presentation().0, Some(ITEM));
    assert!(moved.state.pointer_presentation().1.is_some());
    assert!(matches!(
        moved.effects.as_slice(),
        [
            Effect::SetToolbar {
                item: ITEM,
                toolbar: Some(_)
            },
            Effect::SetBorder {
                item: ITEM,
                visible: true
            },
            Effect::SetEdgeHint(Some(_))
        ]
    ));
    let repeated = moved
        .state
        .reduce(Event::Command(Command::PointerMove { item: ITEM, point }));
    assert!(repeated.effects.is_empty());
    let next = repeated
        .state
        .reduce(Event::Command(Command::PointerMove { item: other, point }));
    assert_eq!(
        next.effects
            .iter()
            .filter(|effect| matches!(effect, Effect::SetBorder { .. }))
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            Effect::SetBorder {
                item: ITEM,
                visible: false
            },
            Effect::SetBorder {
                item: other,
                visible: true
            }
        ]
    );
    let late = next
        .state
        .reduce(Event::Command(Command::PointerLeave(ITEM)));
    assert!(late.effects.is_empty());
    assert_eq!(late.state.pointer_presentation().0, Some(other));
    let left = late
        .state
        .reduce(Event::Command(Command::PointerLeave(other)));
    assert_eq!(left.state.pointer_presentation(), (None, None));
    assert_eq!(
        left.effects,
        [
            Effect::SetToolbar {
                item: other,
                toolbar: None
            },
            Effect::SetBorder {
                item: other,
                visible: false
            },
            Effect::SetEdgeHint(None)
        ]
    );
}

#[test]
fn hover_clears_for_modes_lifecycle_render_stop_and_c_editor_but_tracks_drag_owner() {
    let point = Point { x: 300.0, y: 250.0 };
    let state = ready()
        .reduce(Event::Command(Command::PointerMove { item: ITEM, point }))
        .state;
    for event in [
        Event::Command(Command::SetMode(OperationMode::ViewOnly)),
        Event::Command(Command::Hide),
        Event::Command(Command::Switch(B)),
        Event::Command(Command::RemoveItem(ITEM)),
        Event::Command(Command::DeleteWorkspace(A)),
        Event::ChangesStopped,
        Event::RenderingFailed(RenderFailure::Unavailable),
        Event::Command(Command::StartCrop(ITEM)),
    ] {
        let next = state.clone().reduce(event);
        assert_eq!(
            next.state.pointer_presentation(),
            (
                matches!(next.state.gesture(), Gesture::Cropping { .. }).then_some(ITEM),
                None
            )
        );
        assert!(next.effects.contains(&Effect::SetEdgeHint(None)));
    }
    let down = state.reduce(Event::Command(Command::PointerDown {
        item: ITEM,
        point,
        button: PointerButton::Left,
        modifiers: Modifiers {
            ctrl: true,
            shift: false,
        },
        double_click: false,
    }));
    assert!(matches!(
        down.state.gesture(),
        Gesture::Resizing(_, ResizeKind::Crop { .. })
    ));
    assert_eq!(down.state.pointer_presentation(), (Some(ITEM), None));
    let left = down
        .state
        .reduce(Event::Command(Command::PointerLeave(ITEM)));
    assert_eq!(left.state.pointer_presentation(), (Some(ITEM), None));
    let menu = left.state.reduce(Event::Command(Command::MenuKey));
    let ignored = menu
        .state
        .reduce(Event::Command(Command::PointerMove { item: ITEM, point }));
    assert!(ignored.effects.is_empty());
    assert!(matches!(ignored.state.modal(),ModalState::Open {deferred,..} if deferred.is_empty()));
    let closed = ignored.state.reduce(Event::MenuClosed(MenuOwner::Hotkey));
    assert!(matches!(closed.effects.as_slice(),
        [Effect::DispatchDeferred(events)] if events.back() == Some(&Event::ReconcilePointer)
    ));
}

#[test]
fn bring_to_front_admission_matches_snapshot_menu_and_never_saves() {
    use crate::ref_board::{
        hotkey_runtime::{menu_command, menu_entries},
        service::{Availability, RefBoardSnapshot},
    };
    for count in [0, 1, 3] {
        for topmost in [true, false] {
            for crop in [false, true] {
                let mut state = ready();
                state.topmost.insert(A, topmost);
                state.shown = (0..count)
                    .map(|index| ShownItem::from_row(&row(ItemId(10 + index))).unwrap())
                    .collect();
                if crop && count > 0 {
                    state = cmd(state, Command::StartCrop(ITEM)).state;
                }
                for phase in [0, 1, 2] {
                    let state = match phase {
                        1 => cmd(state.clone(), Command::Hide).state,
                        2 => cmd(cmd(state.clone(), Command::Hide).state, Command::Show).state,
                        _ => state.clone(),
                    };
                    let expected = phase == 0 && !topmost && count > 0;
                    let snapshot = RefBoardSnapshot {
                        display: Some(state.display()),
                        shown_item_count: state.shown.len(),
                        workspaces: vec![crate::ref_board::model::Workspace {
                            id: A,
                            name: "test".into(),
                            sort_order: 0,
                            topmost,
                        }],
                        availability: Availability::Available,
                        ..Default::default()
                    };
                    assert_eq!(state.can_bring_to_front(), expected);
                    assert_eq!(snapshot.can_bring_to_front(), expected);
                    assert_eq!(
                        menu_command(&menu_entries(&snapshot), 5),
                        expected.then_some(Command::BringToFront)
                    );
                    let before = state.clone();
                    let brought = cmd(state, Command::BringToFront);
                    assert_eq!(
                        brought
                            .effects
                            .iter()
                            .filter(|effect| matches!(effect, Effect::BringToFront))
                            .count(),
                        usize::from(expected)
                    );
                    assert!(brought.effects.iter().all(|effect| matches!(
                        effect,
                        Effect::BringToFront
                            | Effect::SetWindow { .. }
                            | Effect::EndCropPreview { .. }
                            | Effect::ReleaseCapture
                            | Effect::CollectItemMonitors(_)
                    )));
                    assert_eq!(brought.state.z_order(), before.z_order());
                    if expected {
                        assert_eq!(brought.state.gesture(), &Gesture::Idle);
                    } else {
                        assert_eq!(brought.state, before);
                        assert!(brought.effects.is_empty());
                    }
                }
            }
        }
    }
    let mut normal = ready();
    normal.topmost.insert(A, false);
    for state in [
        cmd(normal.clone(), Command::SetMode(OperationMode::ViewOnly)).state,
        normal.reduce_checked(Event::ChangesStopped).state,
    ] {
        assert_eq!(
            cmd(state, Command::BringToFront).effects,
            vec![Effect::BringToFront]
        );
    }
}

#[test]
fn left_press_raise_admission_precedes_outside_returns_but_keeps_existing_state_gates() {
    let inside = Point { x: 500.0, y: 300.0 };
    let outside = Point { x: 299.0, y: 250.0 };
    let moving = cmd(ready(), Command::BeginMove(drag())).state;
    let resizing = cmd(ready(), Command::BeginResize(drag())).state;
    let view_only = cmd(ready(), Command::SetMode(OperationMode::ViewOnly)).state;
    let stopped = ready().reduce_checked(Event::ChangesStopped).state;
    let loading = cmd(hidden(), Command::Show).state;
    let shutdown = cmd(ready(), Command::Shutdown).state;
    for (state, item, point, expected) in [
        (ready(), ITEM, inside, 1),
        (ready(), ITEM, Point { x: 300.0, y: 250.0 }, 1),
        (ready(), ITEM, outside, 1),
        (
            ready(),
            ITEM,
            Point {
                x: f64::NAN,
                y: 250.0,
            },
            1,
        ),
        (ready(), ItemId(999), inside, 0),
        (moving, ITEM, inside, 0),
        (resizing, ITEM, inside, 0),
        (view_only, ITEM, inside, 0),
        (stopped, ITEM, inside, 0),
        (hidden(), ITEM, inside, 0),
        (loading, ITEM, inside, 0),
        (shutdown, ITEM, inside, 0),
    ] {
        for double_click in [false, true] {
            let transition = cmd(
                state.clone(),
                Command::PointerDown {
                    item,
                    point,
                    button: PointerButton::Left,
                    modifiers: Modifiers::default(),
                    double_click,
                },
            );
            assert_eq!(
                transition
                    .effects
                    .iter()
                    .filter(|effect| matches!(effect, Effect::RaiseItem { .. }))
                    .count(),
                expected
            );
        }
    }
    let middle = cmd(
        ready(),
        Command::PointerDown {
            item: ITEM,
            point: inside,
            button: PointerButton::Middle,
            modifiers: Modifiers::default(),
            double_click: false,
        },
    );
    assert_eq!(
        middle
            .effects
            .iter()
            .filter(|effect| matches!(effect, Effect::RaiseItem { .. }))
            .count(),
        1
    );
}

#[test]
fn press_activation_table_matches_raise_admission_including_crop_editor() {
    let mut normal = ready();
    let other = ItemId(11);
    normal.shown.push(ShownItem::from_row(&row(other)).unwrap());
    let mut non_topmost = normal.clone();
    non_topmost.topmost.insert(A, false);
    let editor = cmd(normal.clone(), Command::StartCrop(ITEM)).state;
    let disabled = normal
        .clone()
        .reduce_checked(Event::RenderingFailed(RenderFailure::Unavailable))
        .state;
    for (state, item, activates, starts_crop) in [
        (normal.clone(), ITEM, true, true),
        (non_topmost, ITEM, true, true),
        (normal.clone(), other, true, true),
        (normal.clone(), ItemId(999), false, false),
        (
            cmd(editor.clone(), Command::BeginCropDrag).state,
            ITEM,
            true,
            false,
        ),
        (editor.clone(), ITEM, true, false),
        (editor, other, false, false),
        (
            cmd(normal.clone(), Command::SetMode(OperationMode::ViewOnly)).state,
            ITEM,
            false,
            false,
        ),
        (
            cmd(normal.clone(), Command::BeginMove(drag())).state,
            ITEM,
            false,
            false,
        ),
        (
            cmd(normal.clone(), Command::BeginResize(drag())).state,
            ITEM,
            false,
            false,
        ),
        (
            normal.clone().reduce_checked(Event::ChangesStopped).state,
            ITEM,
            false,
            false,
        ),
        (
            cmd(normal.clone(), Command::MenuKey).state,
            ITEM,
            false,
            false,
        ),
        (
            cmd(normal.clone(), Command::Shutdown).state,
            ITEM,
            false,
            false,
        ),
        (disabled, ITEM, false, false),
        (hidden(), ITEM, false, false),
        (cmd(hidden(), Command::Show).state, ITEM, false, false),
    ] {
        for button in [
            PointerButton::Left,
            PointerButton::Right,
            PointerButton::Middle,
            PointerButton::X,
        ] {
            let allowed = activates && button != PointerButton::X;
            assert_eq!(state.press_activates(item, button), allowed);
            let effects = cmd(
                state.clone(),
                Command::PointerDown {
                    item,
                    button,
                    point: Point { x: 500.0, y: 300.0 },
                    modifiers: Modifiers::default(),
                    double_click: false,
                },
            )
            .effects;
            assert_eq!(
                effects
                    .iter()
                    .filter(|effect| matches!(effect, Effect::RaiseItem { .. }))
                    .count(),
                usize::from(allowed)
            );
        }
        assert_eq!(
            cmd(state.clone(), Command::Raise(item))
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::RaiseItem { .. }))
                .count(),
            usize::from(activates)
        );
        let started = cmd(state, Command::StartCrop(item));
        assert_eq!(
            started
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::FocusItem(id) if *id == item))
                .count(),
            usize::from(starts_crop),
            "only accepted crop entry transfers focus"
        );
        assert_eq!(
            started
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::BeginCropPreview { .. }))
                .count(),
            usize::from(starts_crop),
            "crop entry additionally requires Idle"
        );
    }
}

#[test]
fn crop_other_item_menu_is_silently_rejected_but_editor_and_stopped_menus_remain() {
    let mut state = cropping();
    let other = ItemId(11);
    state.shown.push(ShownItem::from_row(&row(other)).unwrap());
    let state = cmd(state, Command::BeginCropDrag).state;
    let point = Point { x: 500.0, y: 300.0 };
    let refused = cmd(state.clone(), Command::ItemMenu { item: other, point });
    assert_eq!(refused.state, state);
    assert!(
        refused.effects.is_empty(),
        "local crop refusals do not notify"
    );
    assert!(!state.press_activates(other, PointerButton::Right));
    let editor_menu = cmd(state.clone(), Command::ItemMenu { item: ITEM, point });
    assert_eq!(editor_menu.state.gesture(), &Gesture::Idle);
    assert!(matches!(
        editor_menu.state.modal(),
        ModalState::Open {
            owner: MenuOwner::Item { item: ITEM, .. },
            ..
        }
    ));
    assert!(
        editor_menu
            .effects
            .contains(&Effect::OpenMenu(MenuOwner::Item { item: ITEM, point }))
    );
    let stopped = state.reduce_checked(Event::ChangesStopped).state;
    assert!(!stopped.press_activates(other, PointerButton::Right));
    let menu = cmd(stopped, Command::ItemMenu { item: other, point });
    assert!(
        matches!(menu.state.modal(), ModalState::Open { owner: MenuOwner::Item { item, .. }, .. } if *item == other)
    );
    assert!(
        menu.effects
            .contains(&Effect::OpenMenu(MenuOwner::Item { item: other, point }))
    );
}

#[test]
fn crop_raised_reply_preserves_session_crop_and_drag() {
    let crop = NormRect {
        left: 0.2,
        top: 0.3,
        right: 0.8,
        bottom: 0.9,
    };
    let state = cmd(cropping(), Command::BeginCropDrag).state;
    let state = cmd(state, Command::CropTo(crop)).state;
    let gesture = state.gesture().clone();
    assert!(matches!(&gesture, Gesture::Cropping { edit, drag: Some(_), .. } if edit.crop == crop));
    let shown = state.shown_items()[0].clone();
    let origin = state.origin().unwrap();
    for z in [Some(shown.z), Some(shown.z + 1), None] {
        let raised = state.clone().reduce_checked(Event::Raised {
            origin,
            item: ITEM,
            z,
        });
        assert_eq!(raised.state.gesture(), &gesture);
        assert_eq!(raised.state.shown_items()[0].window, shown.window);
        assert_eq!(raised.state.shown_items()[0].view, shown.view);
        assert_eq!(raised.state.shown_items()[0].placement, shown.placement);
        assert_eq!(
            raised.effects,
            if z.is_some() {
                vec![Effect::ApplyZOrder(ITEM)]
            } else {
                vec![]
            }
        );
    }
}

#[test]
fn start_crop_raises_while_idle_before_preview_from_key_and_menu() {
    for via_menu in [false, true] {
        let state = ready();
        let before = state.origin().unwrap();
        let started = if via_menu {
            let open = cmd(
                state,
                Command::ItemMenu {
                    item: ITEM,
                    point: Point { x: 350.0, y: 250.0 },
                },
            )
            .state;
            let deferred = cmd(open, Command::StartCrop(ITEM));
            assert!(deferred.effects.is_empty());
            deliver(
                deferred.state,
                Event::MenuClosed(MenuOwner::Item {
                    item: ITEM,
                    point: Point { x: 350.0, y: 250.0 },
                }),
            )
        } else {
            cmd(
                state,
                Command::Key {
                    item: ITEM,
                    key: ItemKey::C,
                    modifiers: Modifiers::default(),
                },
            )
        };
        assert!(
            matches!(started.effects.as_slice(), [Effect::RaiseItem { origin, item: ITEM },
            Effect::BeginCropPreview { item: ITEM, .. }, Effect::SetWindow { item: ITEM, .. },
            Effect::FocusItem(ITEM)] if *origin == before)
        );
        assert!(
            matches!(started.state.gesture(), Gesture::Cropping { edit, .. } if edit.item == ITEM)
        );
        assert!(started.state.press_activates(ITEM, PointerButton::Left));
        let gesture = started.state.gesture().clone();
        let raised = cmd(started.state, Command::Raise(ITEM));
        assert_eq!(
            raised.effects,
            [Effect::RaiseItem {
                origin: before,
                item: ITEM
            }]
        );
        assert_eq!(raised.state.gesture(), &gesture);
    }
}

#[test]
fn menu_defers_left_press_raise_and_rechecks_admission_when_replayed() {
    for view_only in [false, true] {
        let open = cmd(ready(), Command::MenuKey).state;
        let state = if view_only {
            cmd(open, Command::SetMode(OperationMode::ViewOnly)).state
        } else {
            open
        };
        let down = cmd(
            state,
            Command::PointerDown {
                item: ITEM,
                point: Point { x: 500.0, y: 300.0 },
                button: PointerButton::Left,
                modifiers: Modifiers::default(),
                double_click: false,
            },
        );
        assert!(down.effects.is_empty());
        assert!(matches!(down.state.modal(), ModalState::Open { .. }));
        let replayed = deliver(down.state, Event::MenuClosed(MenuOwner::Hotkey));
        assert_eq!(
            replayed
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::RaiseItem { .. }))
                .count(),
            usize::from(!view_only)
        );
    }
}

#[test]
fn cropping_left_presses_raise_editor_before_frame_handle_and_confirm_returns() {
    let mut edit = crop_edit();
    edit.crop = NormRect {
        left: 0.25,
        top: 0.25,
        right: 0.75,
        bottom: 0.75,
    };
    let frame = geometry::crop_frame(&edit.session, edit.crop).unwrap();
    let editor = edit.session.editor.rect;
    let inside = Point {
        x: frame.x + frame.width / 2.0,
        y: frame.y + frame.height / 2.0,
    };
    let crop = cmd(ready(), Command::BeginCrop(edit)).state;
    let mut other = crop.clone();
    other
        .shown
        .push(ShownItem::from_row(&row(ItemId(11))).unwrap());
    let down = |item, point, double_click| Command::PointerDown {
        item,
        point,
        button: PointerButton::Left,
        modifiers: Modifiers::default(),
        double_click,
    };
    let dragging = cmd(crop.clone(), down(ITEM, inside, false)).state;
    for (state, item, point) in [
        (crop.clone(), ITEM, inside),
        (
            crop.clone(),
            ITEM,
            Point {
                x: frame.x,
                y: frame.y,
            },
        ),
        (
            crop.clone(),
            ITEM,
            Point {
                x: editor.x + 1.0,
                y: editor.y + 1.0,
            },
        ),
        (
            crop.clone(),
            ITEM,
            Point {
                x: editor.x - 1.0,
                y: editor.y - 1.0,
            },
        ),
        (dragging, ITEM, inside),
        (other, ItemId(11), inside),
    ] {
        for double_click in [false, true] {
            let pressed = cmd(state.clone(), down(item, point, double_click));
            assert_eq!(
                pressed
                    .effects
                    .iter()
                    .filter(|effect| matches!(effect, Effect::RaiseItem { .. }))
                    .count(),
                usize::from(item == ITEM)
            );
        }
    }
    let confirmed = cmd(crop, down(ITEM, inside, true));
    assert_eq!(confirmed.state.gesture(), &Gesture::Idle);
    assert_eq!(
        confirmed
            .effects
            .iter()
            .filter(|effect| matches!(effect, Effect::RaiseItem { .. }))
            .count(),
        1
    );
}

#[test]
fn reset_crop_preserves_visible_region_and_opacity_only_saves_view() {
    let view = ItemView {
        crop: NormRect {
            left: 0.25,
            top: 0.25,
            right: 0.75,
            bottom: 1.0,
        },
        rotation: super::super::model::Rotation90::Deg90,
        flip_h: true,
        flip_v: true,
        opacity: 0.8,
    };
    let state = cmd(
        ready(),
        Command::SetView {
            item: ITEM,
            view: view.clone(),
        },
    )
    .state;
    let before = state.shown_items()[0].clone();
    let reset = cmd(state, Command::ResetCrop(ITEM));
    let expected = ItemView {
        crop: NormRect::default(),
        ..view
    };
    let shown = &reset.state.shown_items()[0];
    assert_eq!(shown.view, expected);
    assert_eq!(shown.placement, before.placement);
    let bounds = geometry::transformed_bounds(before.image_size, &before.view).unwrap();
    assert_eq!(
        (shown.window.rect.x, shown.window.rect.y, shown.window.scale),
        (
            before.window.rect.x - bounds.x * before.window.scale,
            before.window.rect.y - bounds.y * before.window.scale,
            before.window.scale
        )
    );
    assert_eq!(
        reset.effects,
        [
            Effect::SetWindow {
                item: ITEM,
                window: shown.window
            },
            Effect::ApplyView {
                item: ITEM,
                view: expected.clone()
            },
            Effect::CollectPlacement {
                item: ITEM,
                kind: PlacementSave::Crop,
            },
        ]
    );
    let opacity = cmd(
        reset.state,
        Command::SetOpacity {
            item: ITEM,
            opacity: 0.25,
        },
    );
    let expected = ItemView {
        opacity: 0.25,
        ..expected
    };
    assert_eq!(opacity.state.shown_items()[0].view, expected);
    assert_eq!(opacity.state.shown_items()[0].placement, before.placement);
    assert_eq!(
        opacity.effects,
        [
            Effect::ApplyView {
                item: ITEM,
                view: expected.clone()
            },
            Effect::SaveView {
                item: ITEM,
                view: expected
            }
        ]
    );
    for value in [f32::NAN, f32::INFINITY, 0.0, 0.09, 1.1] {
        let invalid = cmd(
            opacity.state.clone(),
            Command::SetOpacity {
                item: ITEM,
                opacity: value,
            },
        );
        assert_eq!(invalid.state, opacity.state);
        assert!(invalid.effects.is_empty());
    }
}

#[test]
fn reset_crop_noops_for_full_view_and_keeps_edit_gates_for_cropped_views() {
    let full = ready();
    let reset = cmd(full.clone(), Command::ResetCrop(ITEM));
    assert_eq!(reset.state, full);
    assert!(reset.effects.is_empty());
    let cropped = cmd(
        ready(),
        Command::SetView {
            item: ITEM,
            view: ItemView {
                crop: NormRect {
                    left: 0.1,
                    top: 0.2,
                    right: 0.7,
                    bottom: 0.9,
                },
                ..ItemView::default()
            },
        },
    )
    .state;
    for state in [
        cmd(cropped.clone(), Command::SetMode(OperationMode::ViewOnly)).state,
        cmd(cropped.clone(), Command::StartCrop(ITEM)).state,
        cmd(cropped.clone(), Command::BeginMove(drag())).state,
        cmd(cropped.clone(), Command::BeginResize(drag())).state,
        cropped.reduce_checked(Event::ChangesStopped).state,
    ] {
        let reset = cmd(state.clone(), Command::ResetCrop(ITEM));
        assert_eq!(reset.state, state);
        assert!(
            reset.effects.is_empty()
                || reset.effects == [Effect::Notify(Notification::ChangesStopped)]
        );
    }
}

#[test]
fn reset_crop_placement_continuation_saves_crop_and_new_position_together() {
    let cropped = cmd(
        ready(),
        Command::SetView {
            item: ITEM,
            view: ItemView {
                crop: NormRect {
                    left: 0.25,
                    top: 0.25,
                    right: 0.75,
                    bottom: 0.75,
                },
                ..ItemView::default()
            },
        },
    )
    .state;
    let reset = cmd(cropped, Command::ResetCrop(ITEM));
    let shown = reset.state.shown_items()[0].clone();
    assert_eq!(
        reset.effects.last(),
        Some(&Effect::CollectPlacement {
            item: ITEM,
            kind: PlacementSave::Crop
        })
    );
    let saved = cmd(
        reset.state,
        Command::SaveCurrentPlacement {
            item: ITEM,
            monitor: monitor(),
            kind: PlacementSave::Crop,
        },
    );
    assert_eq!(
        saved.effects,
        [Effect::SaveCrop {
            item: ITEM,
            view: shown.view,
            placement: monitor().placement(shown.window),
        }]
    );
    assert_eq!(
        saved.state.shown_items()[0].placement,
        monitor().placement(shown.window)
    );
}

#[test]
fn item_menu_view_intents_share_view_only_crop_gesture_and_change_stop_gates() {
    for state in [
        cmd(ready(), Command::SetMode(OperationMode::ViewOnly)).state,
        cropping(),
        cmd(ready(), Command::BeginMove(drag())).state,
        cmd(ready(), Command::BeginResize(drag())).state,
        ready().reduce_checked(Event::ChangesStopped).state,
    ] {
        for command in [
            Command::ResetCrop(ITEM),
            Command::SetOpacity {
                item: ITEM,
                opacity: 0.5,
            },
            Command::ToggleItemTopmost(ITEM),
        ] {
            let transition = cmd(state.clone(), command);
            assert_eq!(transition.state, state);
            assert!(
                transition.effects.is_empty()
                    || transition.effects == [Effect::Notify(Notification::ChangesStopped)]
            );
        }
    }
    for command in [
        Command::ResetCrop(ItemId(999)),
        Command::SetOpacity {
            item: ItemId(999),
            opacity: 0.5,
        },
        Command::ToggleItemTopmost(ItemId(999)),
    ] {
        assert!(cmd(ready(), command).effects.is_empty());
    }
}

#[test]
fn item_menu_view_intents_merge_after_deferred_rotation_at_adoption() {
    for reset in [false, true] {
        let view = ItemView {
            crop: NormRect {
                left: 0.25,
                ..NormRect::default()
            },
            flip_v: true,
            ..ItemView::default()
        };
        let state = cmd(
            ready(),
            Command::SetView {
                item: ITEM,
                view: view.clone(),
            },
        )
        .state;
        let state = cmd(
            state,
            Command::ItemMenu {
                item: ITEM,
                point: Point { x: 350.0, y: 250.0 },
            },
        )
        .state;
        let state = cmd(
            state,
            Command::Key {
                item: ITEM,
                key: ItemKey::Two,
                modifiers: Modifiers::default(),
            },
        )
        .state;
        let command = if reset {
            Command::ResetCrop(ITEM)
        } else {
            Command::SetOpacity {
                item: ITEM,
                opacity: 0.5,
            }
        };
        let deferred = cmd(state, command);
        assert!(deferred.effects.is_empty());
        let closed = deliver(
            deferred.state,
            Event::MenuClosed(MenuOwner::Item {
                item: ITEM,
                point: Point { x: 350.0, y: 250.0 },
            }),
        );
        assert_eq!(
            closed.state.shown_items()[0].view,
            ItemView {
                rotation: super::super::model::Rotation90::Deg90,
                crop: if reset {
                    NormRect::default()
                } else {
                    view.crop
                },
                opacity: if reset { view.opacity } else { 0.5 },
                ..view
            }
        );
        assert!(!closed.effects.iter().any(|effect| matches!(
            effect,
            Effect::SavePlacement { .. } | Effect::SaveCrop { .. }
        )));
        assert_eq!(
            closed
                .effects
                .iter()
                .filter(|effect| matches!(
                    effect,
                    Effect::CollectPlacement {
                        kind: PlacementSave::Crop,
                        ..
                    }
                ))
                .count(),
            usize::from(reset)
        );
    }
}

#[test]
fn change_stop_rejects_all_persistent_commands_without_altering_runtime_state() {
    let transition = ready().reduce_checked(Event::ChangesStopped);
    let stopped = transition.state;
    assert_eq!(stopped.changes(), ChangeState::Stopped);
    assert!(matches!(
        transition.effects.as_slice(),
        [
            Effect::CancelPreparation,
            Effect::Notify(Notification::ChangesStopped)
        ]
    ));
    let accepted = AcceptedPlacement {
        workspace: A,
        request: PlaceRequest {
            origin: Some(Origin {
                workspace: A,
                ticket: Ticket(1),
            }),
            ..request(1, PlaceSource::Main)
        },
    };
    let context = ArrangementContext {
        workspace: A,
        ticket: Ticket(1),
        scope: ArrangementScope::All,
    };
    for command in [
        Command::CreateWorkspace("new".into()),
        Command::RenameWorkspace {
            workspace: A,
            name: "rename".into(),
        },
        Command::DeleteWorkspace(A),
        Command::SetTopmost {
            workspace: A,
            topmost: false,
        },
        Command::Place(request(1, PlaceSource::Main)),
        Command::CompletePreparation(accepted),
        Command::BeginMove(drag()),
        Command::BeginResize(drag()),
        Command::DragTo(window()),
        Command::BeginCrop(crop_edit()),
        Command::BeginCropDrag,
        Command::CropTo(NormRect::default()),
        Command::ReleasePointer,
        Command::ConfirmCrop,
        Command::SetView {
            item: ITEM,
            view: ItemView::default(),
        },
        Command::RemoveItem(ITEM),
        Command::CommitPlacement {
            item: ITEM,
            window: window(),
            monitor: monitor(),
        },
        Command::ResetActualSize {
            item: ITEM,
            window: window(),
            cursor: Point { x: 0.0, y: 0.0 },
            monitor: monitor(),
            view: ItemView::default(),
        },
        Command::RecallOffscreen,
        Command::GatherAll,
        arrange_command(context),
        Command::RejectInput,
    ] {
        let transition = cmd(stopped.clone(), command);
        assert_eq!(transition.state, stopped);
        assert_eq!(
            transition.effects,
            [Effect::Notify(Notification::ChangesStopped)]
        );
    }
    assert!(
        stopped
            .reduce_checked(Event::ChangesStopped)
            .effects
            .is_empty()
    );
}

#[test]
fn change_stop_allows_display_mode_and_menu_operations_without_saves() {
    let stopped = ready().reduce_checked(Event::ChangesStopped).state;
    for command in [
        Command::Show,
        Command::Hide,
        Command::ToggleDisplay,
        Command::Switch(B),
        Command::NextBoard,
        Command::PreviousBoard,
        Command::SetMode(OperationMode::ViewOnly),
        Command::ToggleMode,
        Command::Direct(DirectHotkey::ToggleMode),
        Command::Direct(DirectHotkey::ToggleDisplay),
        Command::Direct(DirectHotkey::NextBoard),
        Command::Direct(DirectHotkey::PreviousBoard),
        Command::MenuKey,
        Command::ItemMenu {
            item: ITEM,
            point: Point { x: 0.0, y: 0.0 },
        },
    ] {
        let transition = cmd(stopped.clone(), command);
        assert!(!transition.effects.iter().any(|effect| matches!(
            effect,
            Effect::SaveDisplay(_)
                | Effect::SaveMode(_)
                | Effect::Notify(Notification::ChangesStopped)
        )));
        assert_eq!(transition.state.changes(), ChangeState::Stopped);
    }
    assert_eq!(
        cmd(stopped.clone(), Command::Hide).state.display(),
        RuntimeDisplayState::Hidden(A)
    );
    let view_only = cmd(stopped.clone(), Command::ToggleMode).state;
    assert_eq!(view_only.mode(), OperationMode::ViewOnly);
    let movable = cmd(view_only, Command::ToggleMode);
    assert_eq!(movable.state.mode(), OperationMode::Movable);
    assert_eq!(movable.effects, [Effect::ApplyMode(OperationMode::Movable)]);
    let menu = cmd(stopped, Command::MenuKey);
    let direct = cmd(menu.state, Command::Direct(DirectHotkey::ToggleMode));
    assert_eq!(direct.effects, [Effect::CloseMenu(MenuOwner::Hotkey)]);
    let closed = deliver(direct.state, Event::MenuClosed(MenuOwner::Hotkey));
    assert_eq!(closed.state.mode(), OperationMode::ViewOnly);
    assert_eq!(closed.effects, [Effect::ApplyMode(OperationMode::ViewOnly)]);
}

#[test]
fn change_stop_is_immediate_in_modal_loop_and_cancels_gestures_and_pending_creation() {
    let dragging = cmd(ready(), Command::BeginMove(drag())).state;
    let stopped = dragging.reduce_checked(Event::ChangesStopped);
    assert_eq!(stopped.state.gesture(), &Gesture::Idle);
    assert!(matches!(
        stopped.effects.as_slice(),
        [
            Effect::SetWindow { .. },
            Effect::ReleaseCapture,
            Effect::CollectItemMonitors(_),
            Effect::CancelPreparation,
            Effect::Notify(Notification::ChangesStopped)
        ]
    ));
    let creating = cmd(empty(), Command::Place(request(3, PlaceSource::Main))).state;
    let stopped = creating.reduce_checked(Event::ChangesStopped);
    assert!(stopped.state.pending_placements().is_empty());
    let menu = cmd(ready(), Command::MenuKey);
    let queued = cmd(menu.state, Command::DeleteWorkspace(A));
    let stopped = queued.state.reduce_checked(Event::ChangesStopped);
    assert_eq!(stopped.state.changes(), ChangeState::Stopped);
    assert!(matches!(stopped.state.modal(), ModalState::Open { .. }));
    let replay = deliver(stopped.state, Event::MenuClosed(MenuOwner::Hotkey));
    assert_eq!(replay.state.workspaces(), &[A, B]);
    assert_eq!(
        replay.effects,
        [Effect::Notify(Notification::ChangesStopped)]
    );
}

fn collected_context(transition: &Transition) -> ArrangementContext {
    transition
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::CollectArrangement(context) => Some(*context),
            _ => None,
        })
        .unwrap()
}

fn arrange_command(context: ArrangementContext) -> Command {
    let windows = vec![
        ItemWindowGeometry {
            item: ITEM,
            window: window(),
        },
        ItemWindowGeometry {
            item: ItemId(11),
            window: WindowGeometry {
                rect: Rect {
                    x: 1190.0,
                    ..window().rect
                },
                ..window()
            },
        },
        ItemWindowGeometry {
            item: ItemId(12),
            window: WindowGeometry {
                rect: Rect {
                    x: 3000.0,
                    y: 200.0,
                    width: 2400.0,
                    height: 1200.0,
                },
                scale: 3.0,
            },
        },
    ];
    Command::ArrangeItems {
        context,
        windows,
        monitors: vec![monitor()],
        target: Monitor {
            device: "cursor-monitor".into(),
            work_rect: [-1600, -900, -400, 0],
            dpi: 144,
        },
    }
}

#[test]
fn recall_and_gather_cancel_each_gesture_before_collecting_current_rectangles() {
    for start in [
        Command::BeginMove(drag()),
        Command::BeginResize(drag()),
        Command::BeginCrop(crop_edit()),
    ] {
        for command in [Command::RecallOffscreen, Command::GatherAll] {
            let state = cmd(ready(), start.clone()).state;
            let state = if matches!(state.gesture(), Gesture::Cropping { .. }) {
                cmd(state, Command::BeginCropDrag).state
            } else {
                state
            };
            let transition = cmd(state, command);
            assert_eq!(transition.state.gesture(), &Gesture::Idle);
            let cancellation = if matches!(start, Command::BeginCrop(_)) {
                assert!(
                    matches!(transition.effects.first(), Some(Effect::EndCropPreview { item: ITEM, view }) if *view == ItemView::default())
                );
                &transition.effects[1..]
            } else {
                &transition.effects[..]
            };
            assert!(
                matches!(cancellation, [Effect::SetWindow { item: ITEM, window: restored }, Effect::ReleaseCapture, Effect::CollectItemMonitors(_), Effect::CollectArrangement(_)] if *restored == window())
            );
            assert!(!transition.effects.iter().any(|effect| matches!(
                effect,
                Effect::SavePlacement { .. } | Effect::SaveCrop { .. } | Effect::SaveView { .. }
            )));
        }
    }
}

#[test]
fn recall_saves_only_offscreen_and_gather_saves_all_even_in_view_only() {
    for mode in [OperationMode::Movable, OperationMode::ViewOnly] {
        for (command, scope, expected) in [
            (Command::RecallOffscreen, ArrangementScope::Offscreen, 2),
            (Command::GatherAll, ArrangementScope::All, 3),
        ] {
            let mut rows = vec![row(ITEM), row(ItemId(11)), row(ItemId(12))];
            rows[1].placement.x = 1190;
            rows[2].placement.x = 3000;
            rows[2].placement.scale = 3.0;
            let loading = cmd(hidden(), Command::Show).state;
            let state = loading
                .clone()
                .reduce_checked(Event::Loaded {
                    workspace: A,
                    ticket: ticket(&loading),
                    items: rows,
                })
                .state;
            let state = cmd(state, Command::SetMode(mode)).state;
            let requested = cmd(state, command);
            let context = collected_context(&requested);
            assert_eq!(context.scope, scope);
            let transition = cmd(requested.state, arrange_command(context));
            assert_eq!(transition.state.mode(), mode);
            assert_eq!(transition.effects.len(), expected * 2 + 1);
            assert_eq!(transition.effects.last(), Some(&Effect::ReapplyTopmost));
            for pair in transition.effects[..expected * 2].chunks_exact(2) {
                let [
                    Effect::SetWindow { item, window },
                    Effect::CollectPlacement {
                        item: saved_item,
                        kind: PlacementSave::Placement,
                    },
                ] = pair
                else {
                    panic!("{pair:?}")
                };
                assert_eq!(item, saved_item);
                let saved = cmd(
                    transition.state.clone(),
                    Command::SaveCurrentPlacement {
                        item: *item,
                        monitor: Monitor {
                            device: "cursor-monitor".into(),
                            work_rect: [-1600, -900, -400, 0],
                            dpi: 144,
                        },
                        kind: PlacementSave::Placement,
                    },
                );
                let [
                    Effect::SavePlacement {
                        item: persisted_item,
                        placement,
                    },
                ] = saved.effects.as_slice()
                else {
                    panic!("{:?}", saved.effects)
                };
                assert_eq!(persisted_item, item);
                assert_eq!(placement.monitor_device, "cursor-monitor");
                assert_eq!(placement.dpi, 144);
                assert_eq!(
                    (placement.x, placement.y, placement.scale),
                    (
                        window.rect.x.round() as i32,
                        window.rect.y.round() as i32,
                        window.scale
                    )
                );
                assert_eq!(window.scale, if *item == ItemId(12) { 1.5 } else { 0.5 });
                if scope == ArrangementScope::Offscreen {
                    assert_ne!(*item, ITEM);
                }
                assert!(!geometry::is_offscreen(
                    window.rect,
                    &[(
                        Rect {
                            x: -1600.0,
                            y: -900.0,
                            width: 1200.0,
                            height: 900.0
                        },
                        144
                    )]
                ));
            }
        }
    }
}

#[test]
fn arrangements_reject_hidden_loading_stale_and_stopped_contexts_and_defer_in_menu() {
    for state in [hidden(), empty(), cmd(hidden(), Command::Show).state] {
        for command in [Command::RecallOffscreen, Command::GatherAll] {
            assert!(cmd(state.clone(), command).effects.is_empty());
        }
    }
    let requested = cmd(ready(), Command::GatherAll);
    let context = collected_context(&requested);
    for state in [
        cmd(requested.state.clone(), Command::Hide).state,
        loaded(cmd(requested.state.clone(), Command::Switch(A)).state).state,
        cmd(requested.state.clone(), Command::Shutdown).state,
    ] {
        assert!(cmd(state, arrange_command(context)).effects.is_empty());
    }
    let menu = cmd(ready(), Command::MenuKey);
    let deferred = cmd(menu.state, Command::RecallOffscreen);
    assert!(deferred.effects.is_empty());
    let closed = deliver(deferred.state, Event::MenuClosed(MenuOwner::Hotkey));
    assert!(matches!(
        closed.effects.as_slice(),
        [Effect::CollectArrangement(ArrangementContext {
            scope: ArrangementScope::Offscreen,
            ..
        })]
    ));
}

// Legacy event fixtures start from an already persisted, resolved selection.
fn stored_state(
    workspaces: Vec<WorkspaceId>,
    display: SavedDisplayState,
    mode: OperationMode,
) -> Transition {
    BoardState::new(workspaces, DisplayRestore::Stored(display), mode)
}

/// Seed from the initial store snapshot, then retain the last emitted save
/// across events. This checks the effect stream, without simulating a DB.
fn assert_display_save(last_saved: &mut SavedDisplayState, transition: &Transition) {
    if transition.state.changes() == ChangeState::Stopped {
        assert!(
            !transition
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::SaveDisplay(_) | Effect::SaveMode(_)))
        );
        return;
    }
    for effect in &transition.effects {
        if let Effect::SaveDisplay(display) = effect {
            *last_saved = *display;
        }
    }
    assert_eq!(*last_saved, transition.state.display().saved());
}

trait CheckedReduce {
    fn reduce_checked(self, event: Event) -> Transition;
}

impl CheckedReduce for BoardState {
    fn reduce_checked(self, event: Event) -> Transition {
        // Every existing test event checks the inductive step. Longer traces
        // below additionally carry the last SaveDisplay across the whole trace.
        let mut last_saved = self.display().saved();
        let mut transition = self.reduce(event);
        assert_display_save(&mut last_saved, &transition);
        // Legacy persistence/gesture contract snapshots project out temporary
        // pointer presentation. Raw reduce tests below cover its complete order;
        // production-driver tests execute the actual reconciliation continuation.
        transition.effects.retain(|effect| {
            !matches!(
                effect,
                Effect::SetBorder { .. }
                    | Effect::SetToolbar { .. }
                    | Effect::SetEdgeHint(_)
                    | Effect::CollectPointer
            )
        });
        transition
    }
}

fn monitor() -> Monitor {
    Monitor {
        device: "monitor-A".into(),
        work_rect: [0, 0, 1200, 900],
        dpi: 96,
    }
}
fn window() -> WindowGeometry {
    WindowGeometry {
        rect: Rect {
            x: 300.0,
            y: 200.0,
            width: 400.0,
            height: 200.0,
        },
        scale: 0.5,
    }
}
fn drag() -> Drag {
    Drag {
        item: ITEM,
        original: window(),
        baseline: window(),
        current: window(),
        monitor: monitor(),
        token: CaptureToken(0),
        original_monitor: monitor(),
        anchor: Point { x: 350.0, y: 250.0 },
        hit: geometry::Hit::Inside,
    }
}
fn size() -> ImageSize {
    ImageSize {
        width: 800,
        height: 400,
    }
}
fn row(id: ItemId) -> ItemRow {
    row_in(A, id)
}
fn row_in(workspace_id: WorkspaceId, id: ItemId) -> ItemRow {
    ItemRow {
        memo: String::new(),
        marks: Vec::new(),
        id,
        workspace_id,
        image_hash: ImageHash([id.0 as u8; 32]),
        image_size: size(),
        placement: monitor().placement(window()),
        view: ItemView::default(),
        z: id.0,
    }
}

fn request(id: u64, source: PlaceSource) -> PlaceRequest {
    PlaceRequest {
        id: RequestId(id),
        source,
        position: PlacePosition::CursorMonitor(monitor()),
        origin: (source != PlaceSource::Main).then_some(Origin {
            workspace: A,
            ticket: Ticket(1),
        }),
    }
}
fn cmd(state: BoardState, command: Command) -> Transition {
    state.reduce_checked(Event::Command(command))
}

// Simulate only DispatchDeferred, installing each event's state before its
// effects. Native menus are closed explicitly by the tests.
fn deliver(state: BoardState, event: Event) -> Transition {
    let Transition { mut state, effects } = state.reduce_checked(event);
    let mut applied = Vec::new();
    for effect in effects {
        if let Effect::DispatchDeferred(events) = effect {
            for event in events {
                let next = deliver(state, event);
                state = next.state;
                applied.extend(next.effects);
            }
        } else {
            applied.push(effect);
        }
    }
    Transition {
        state,
        effects: applied,
    }
}
fn hidden() -> BoardState {
    stored_state(
        vec![A, B],
        SavedDisplayState::Hidden(A),
        OperationMode::Movable,
    )
    .state
}
fn empty() -> BoardState {
    stored_state(vec![], SavedDisplayState::Empty, OperationMode::Movable).state
}
fn ticket(state: &BoardState) -> Ticket {
    match state.display {
        RuntimeDisplayState::Shown {
            phase: ShownPhase::Loading(ticket),
            ..
        } => ticket,
        _ => panic!("not loading"),
    }
}
fn loaded(state: BoardState) -> Transition {
    let workspace = state.display.selected().unwrap();
    let ticket = ticket(&state);
    state.reduce_checked(Event::Loaded {
        workspace,
        ticket,
        items: vec![row_in(workspace, ITEM)],
    })
}
fn ready() -> BoardState {
    loaded(cmd(hidden(), Command::Show).state).state
}
fn crop_edit() -> CropEdit {
    let view = ItemView::default();
    CropEdit {
        item: ITEM,
        session: geometry::enter_crop(size(), &view, window(), monitor().work_area()).unwrap(),
        crop: view.crop,
        monitor: monitor(),
    }
}
fn cropping() -> BoardState {
    cmd(ready(), Command::BeginCrop(crop_edit())).state
}
fn accepted(state: BoardState, id: u64) -> (BoardState, AcceptedPlacement) {
    let transition = cmd(state, Command::Place(request(id, PlaceSource::Main)));
    let placement = transition
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::PreparePlacement(p) => Some(p.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        placement.request.origin,
        Some(Origin {
            workspace: placement.workspace,
            ticket: transition.state.ticket
        })
    );
    (transition.state, placement)
}
fn saves(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::SavePlacement { .. } | Effect::SaveView { .. } | Effect::SaveCrop { .. }
        )
    })
}

fn read_paste(state: BoardState, id: u64) -> Transition {
    let origin = state.origin().expect("selected board");
    cmd(
        state,
        Command::ReadClipboard {
            request: RequestId(id),
            origin,
            position: PlacePosition::CursorMonitor(monitor()),
        },
    )
}

fn paste_in_flight(id: u64) -> BoardState {
    let started = read_paste(ready(), id);
    assert!(matches!(
        started.effects.as_slice(),
        [Effect::ReadClipboard { request, .. }] if *request == RequestId(id)
    ));
    assert_eq!(started.state.paste_request(), Some(RequestId(id)));
    started.state
}

fn clipboard_releases(effects: &[Effect], id: u64) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::ReleaseClipboard(request) if *request == RequestId(id)))
        .count()
}

fn paste_key() -> Command {
    Command::Key {
        item: ITEM,
        key: ItemKey::V,
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    }
}

#[test]
fn paste_busy_starts_at_read_and_preserves_copy_and_drop_admission() {
    let state = ready();
    let origin = state.origin().unwrap();
    let collected = cmd(state, paste_key());
    assert_eq!(collected.effects, [Effect::CollectClipboard(origin)]);
    assert_eq!(collected.state.paste_request(), None);

    let state = paste_in_flight(1);
    assert_eq!(state.accepts_external_input(ExternalInputKind::Paste), None);
    assert_eq!(
        state.accepts_external_input(ExternalInputKind::Drop),
        Some(origin)
    );
    let copied = cmd(state.clone(), Command::CopyItem(ITEM));
    assert_eq!(
        copied.effects,
        cmd(ready(), Command::CopyItem(ITEM)).effects
    );
    assert!(!copied.effects.is_empty());
    assert_eq!(copied.state.paste_request(), Some(RequestId(1)));
    for source in [PlaceSource::Drop, PlaceSource::Main] {
        let placed = cmd(state.clone(), Command::Place(request(2, source)));
        assert!(matches!(
            placed.effects.as_slice(),
            [Effect::PreparePlacement(_)]
        ));
        assert_eq!(placed.state.paste_request(), Some(RequestId(1)));
    }
}

#[test]
fn paste_rejected_read_does_not_claim_busy_slot() {
    for origin in [
        Origin {
            workspace: B,
            ticket: Ticket(1),
        },
        Origin {
            workspace: A,
            ticket: Ticket(0),
        },
    ] {
        let rejected = cmd(
            ready(),
            Command::ReadClipboard {
                request: RequestId(1),
                origin,
                position: PlacePosition::CursorMonitor(monitor()),
            },
        );
        assert_eq!(
            rejected.effects,
            [Effect::Notify(Notification::InputRejected)]
        );
        assert_eq!(rejected.state.paste_request(), None);
        assert_eq!(
            read_paste(rejected.state, 2).state.paste_request(),
            Some(RequestId(2))
        );
    }
}

#[test]
fn paste_repeats_are_silent_and_never_queued_by_open_or_closing_menu() {
    let busy = paste_in_flight(1);
    let open = cmd(busy.clone(), Command::MenuKey).state;
    let closing = cmd(open.clone(), Command::MenuKey).state;
    for state in [busy, open, closing] {
        for command in [
            paste_key(),
            Command::ReadClipboard {
                request: RequestId(1),
                origin: state.origin().unwrap(),
                position: PlacePosition::CursorMonitor(monitor()),
            },
            Command::ReadClipboard {
                request: RequestId(2),
                origin: state.origin().unwrap(),
                position: PlacePosition::CursorMonitor(monitor()),
            },
        ] {
            let repeated = cmd(state.clone(), command);
            assert!(repeated.effects.is_empty());
            assert_eq!(repeated.state, state);
            let closed = deliver(repeated.state, Event::MenuClosed(MenuOwner::Hotkey));
            assert!(closed.effects.is_empty());
            assert_eq!(closed.state.paste_request(), Some(RequestId(1)));
        }
    }
}

#[test]
fn paste_terminal_receipts_match_request_and_source_and_release_once() {
    let placement = AcceptedPlacement {
        request: request(1, PlaceSource::Paste),
        workspace: A,
    };
    let mut terminals = vec![Event::PasteFinished(RequestId(1))];
    for result in [
        AddResult::Added(row(ItemId(11))),
        AddResult::WorkspaceMissing,
        AddResult::OverBudget,
    ] {
        terminals.push(Event::Added {
            placement: placement.clone(),
            result,
        });
    }
    for event in terminals {
        let finished = paste_in_flight(1).reduce_checked(event.clone());
        assert_eq!(finished.state.paste_request(), None);
        assert_eq!(clipboard_releases(&finished.effects, 1), 1);
        let repeated = finished.state.reduce_checked(event);
        assert_eq!(clipboard_releases(&repeated.effects, 1), 0);
        let next = read_paste(repeated.state, 2);
        assert_eq!(next.state.paste_request(), Some(RequestId(2)));
        assert!(matches!(
            next.effects.as_slice(),
            [Effect::ReadClipboard { .. }]
        ));
        let stale = next
            .state
            .reduce_checked(Event::PasteFinished(RequestId(1)));
        assert_eq!(stale.state.paste_request(), Some(RequestId(2)));
        assert!(stale.effects.is_empty());
    }
    let mut unrelated = vec![Event::PasteFinished(RequestId(2))];
    for (id, source) in [
        (2, PlaceSource::Paste),
        (1, PlaceSource::Drop),
        (1, PlaceSource::Main),
    ] {
        for result in [
            AddResult::Added(row(ItemId(11))),
            AddResult::WorkspaceMissing,
            AddResult::OverBudget,
        ] {
            unrelated.push(Event::Added {
                placement: AcceptedPlacement {
                    request: request(id, source),
                    workspace: A,
                },
                result,
            });
        }
    }
    for event in unrelated {
        let reply = paste_in_flight(1).reduce_checked(event);
        assert_eq!(reply.state.paste_request(), Some(RequestId(1)));
        assert_eq!(clipboard_releases(&reply.effects, 1), 0);
    }
}

#[test]
fn paste_finished_receipt_bypasses_menu_and_unrelated_board_deletion_keeps_busy() {
    let deleted = cmd(paste_in_flight(1), Command::DeleteWorkspace(B));
    assert_eq!(deleted.state.paste_request(), Some(RequestId(1)));
    assert_eq!(clipboard_releases(&deleted.effects, 1), 0);
    let open = cmd(deleted.state, Command::MenuKey).state;
    let stale = open.reduce_checked(Event::PasteFinished(RequestId(2)));
    assert!(stale.effects.is_empty());
    assert_eq!(stale.state.paste_request(), Some(RequestId(1)));
    let finished = stale
        .state
        .reduce_checked(Event::PasteFinished(RequestId(1)));
    assert_eq!(finished.effects, [Effect::ReleaseClipboard(RequestId(1))]);
    assert_eq!(finished.state.paste_request(), None);
    assert!(
        matches!(finished.state.modal(), ModalState::Open { deferred, .. } if deferred.is_empty())
    );
    let closed = deliver(finished.state, Event::MenuClosed(MenuOwner::Hotkey));
    assert!(closed.effects.is_empty());
    assert_eq!(
        read_paste(closed.state, 2).state.paste_request(),
        Some(RequestId(2))
    );
}

#[test]
fn paste_add_finishes_before_menu_defers_window_and_notice_effects() {
    for result in [
        AddResult::Added(row(ItemId(11))),
        AddResult::WorkspaceMissing,
        AddResult::OverBudget,
    ] {
        let open = cmd(paste_in_flight(1), Command::MenuKey).state;
        let repeated = cmd(open, paste_key());
        assert!(repeated.effects.is_empty());
        let added = repeated.state.reduce_checked(Event::Added {
            placement: AcceptedPlacement {
                request: request(1, PlaceSource::Paste),
                workspace: A,
            },
            result,
        });
        assert_eq!(added.effects, [Effect::ReleaseClipboard(RequestId(1))]);
        assert_eq!(added.state.paste_request(), None);
        assert!(
            matches!(added.state.modal(), ModalState::Open { deferred, .. } if deferred.len() == 1)
        );
        let closed = deliver(added.state, Event::MenuClosed(MenuOwner::Hotkey));
        assert_eq!(clipboard_releases(&closed.effects, 1), 0);
        assert!(!closed.effects.iter().any(|effect| matches!(
            effect,
            Effect::ReadClipboard { .. } | Effect::CollectClipboard(_)
        )));
        let next = read_paste(closed.state, 2);
        assert_eq!(next.state.paste_request(), Some(RequestId(2)));
    }
}

#[test]
fn paste_final_place_requires_busy_identity_and_rechecks_edit_and_origin() {
    let accepted = cmd(
        paste_in_flight(1),
        Command::Place(request(1, PlaceSource::Paste)),
    );
    assert!(matches!(
        accepted.effects.as_slice(),
        [Effect::PreparePlacement(_)]
    ));
    assert_eq!(accepted.state.paste_request(), Some(RequestId(1)));

    for state in [ready(), paste_in_flight(2)] {
        let busy = state.paste_request();
        let rejected = cmd(state, Command::Place(request(1, PlaceSource::Paste)));
        assert!(
            rejected.effects.is_empty(),
            "finished/different ID is not an input rejection"
        );
        assert_eq!(rejected.state.paste_request(), busy);
    }
    let busy = paste_in_flight(1);
    let mut no_origin = request(1, PlaceSource::Paste);
    no_origin.origin = None;
    let mut wrong_board = request(1, PlaceSource::Paste);
    wrong_board.origin.as_mut().unwrap().workspace = B;
    let mut wrong_ticket = request(1, PlaceSource::Paste);
    wrong_ticket.origin.as_mut().unwrap().ticket = Ticket(0);
    for (state, placement) in [
        (busy.clone(), no_origin),
        (busy.clone(), wrong_board),
        (busy.clone(), wrong_ticket),
        (
            cmd(busy.clone(), Command::SetMode(OperationMode::ViewOnly)).state,
            request(1, PlaceSource::Paste),
        ),
        (
            cmd(busy.clone(), Command::BeginMove(drag())).state,
            request(1, PlaceSource::Paste),
        ),
        (
            cmd(busy, Command::BeginCrop(crop_edit())).state,
            request(1, PlaceSource::Paste),
        ),
    ] {
        let rejected = cmd(state, Command::Place(placement));
        assert_eq!(
            rejected.effects,
            [
                Effect::ReleaseClipboard(RequestId(1)),
                Effect::Notify(Notification::InputRejected)
            ]
        );
        assert_eq!(rejected.state.paste_request(), None);
        let repeated = rejected
            .state
            .reduce_checked(Event::PasteFinished(RequestId(1)));
        assert!(repeated.effects.is_empty());
        let reset = cmd(repeated.state, Command::CancelGesture).state;
        let reset = cmd(reset, Command::SetMode(OperationMode::Movable)).state;
        assert_eq!(
            read_paste(reset, 2).state.paste_request(),
            Some(RequestId(2))
        );
    }
}

#[test]
fn stale_paste_place_is_silent_before_menu_deferral_and_change_stop_admission() {
    let new = paste_in_flight(2);
    for state in [
        ready(),
        new.clone(),
        cmd(new.clone(), Command::MenuKey).state,
        new.reduce_checked(Event::ChangesStopped).state,
    ] {
        let before = state.clone();
        let stale = state.reduce_checked(Event::Command(Command::Place(request(
            1,
            PlaceSource::Paste,
        ))));
        assert_eq!(stale.state, before);
        assert!(stale.effects.is_empty());
    }
}

#[test]
fn paste_stale_preparation_is_ignored_before_modal_deferral() {
    let placement = AcceptedPlacement {
        request: request(1, PlaceSource::Paste),
        workspace: A,
    };
    let prepared = cmd(
        paste_in_flight(1),
        Command::CompletePreparation(placement.clone()),
    );
    assert_eq!(
        prepared.effects,
        [Effect::StorePreparedPlacement(RequestId(1))]
    );
    assert_eq!(prepared.state.paste_request(), Some(RequestId(1)));
    for state in [ready(), paste_in_flight(2)] {
        for state in [state.clone(), cmd(state, Command::MenuKey).state] {
            let stale = cmd(
                state.clone(),
                Command::CompletePreparation(placement.clone()),
            );
            assert!(stale.effects.is_empty());
            assert_eq!(stale.state, state);
            let closed = deliver(stale.state, Event::MenuClosed(MenuOwner::Hotkey));
            assert!(closed.effects.is_empty());
        }
    }
}

#[test]
fn paste_cancel_paths_release_once_and_preserve_remaining_admission_gates() {
    for event in [
        Event::Command(Command::Switch(B)),
        Event::Command(Command::Switch(A)),
        Event::Command(Command::Hide),
        Event::Command(Command::DeleteWorkspace(A)),
        Event::Command(Command::Shutdown),
        Event::ChangesStopped,
        Event::RenderingFailed(RenderFailure::Unavailable),
        Event::RenderingFailed(RenderFailure::DeviceLost),
    ] {
        let canceled = paste_in_flight(1).reduce_checked(event.clone());
        assert_eq!(canceled.state.paste_request(), None, "{event:?}");
        assert_eq!(clipboard_releases(&canceled.effects, 1), 1, "{event:?}");
        let stale = canceled
            .state
            .reduce_checked(Event::PasteFinished(RequestId(1)));
        assert!(stale.effects.is_empty(), "{event:?}");
        let stale = cmd(
            stale.state,
            Command::CompletePreparation(AcceptedPlacement {
                request: request(1, PlaceSource::Paste),
                workspace: A,
            }),
        );
        assert!(stale.effects.is_empty(), "{event:?}");
        let state = if matches!(stale.state.display(), RuntimeDisplayState::Hidden(_)) {
            cmd(stale.state, Command::Show).state
        } else {
            stale.state
        };
        let state = if matches!(
            state.display(),
            RuntimeDisplayState::Shown {
                phase: ShownPhase::Loading(_),
                ..
            }
        ) {
            loaded(state).state
        } else {
            state
        };
        let allowed = !matches!(
            event,
            Event::Command(Command::Shutdown)
                | Event::ChangesStopped
                | Event::RenderingFailed(RenderFailure::Unavailable)
        );
        assert_eq!(
            state
                .accepts_external_input(ExternalInputKind::Paste)
                .is_some(),
            allowed,
            "{event:?}"
        );
        let next = read_paste(state, 2);
        assert_eq!(
            next.state.paste_request(),
            allowed.then_some(RequestId(2)),
            "{event:?}"
        );
        assert_eq!(
            next.effects
                .iter()
                .filter(|effect| matches!(effect, Effect::ReadClipboard { .. }))
                .count(),
            usize::from(allowed),
            "{event:?}"
        );
        if matches!(event, Event::ChangesStopped) {
            assert_eq!(next.state.changes(), ChangeState::Stopped);
        }
        if matches!(event, Event::Command(Command::Shutdown)) {
            assert_eq!(next.state.run, RunState::Stopped);
            assert!(next.effects.is_empty());
        }
    }
}

#[test]
fn display_switch_hide_and_restore_close_then_load_with_new_tickets() {
    let shown = cmd(hidden(), Command::Show);
    let t1 = ticket(&shown.state);
    assert_eq!(
        shown.effects,
        vec![
            Effect::CloseAllItems,
            Effect::LoadBoard {
                workspace: A,
                ticket: t1
            },
            Effect::SaveDisplay(SavedDisplayState::Shown(A)),
        ]
    );
    let adopted = loaded(shown.state);
    assert_eq!(
        adopted.state.display,
        RuntimeDisplayState::Shown {
            workspace: A,
            phase: ShownPhase::Ready
        }
    );
    assert_eq!(
        adopted.effects,
        vec![Effect::CreateWindows {
            workspace: A,
            items: vec![ITEM],
            mode: OperationMode::Movable,
            topmost: true
        }]
    );
    let switched = cmd(adopted.state, Command::Switch(B));
    assert!(ticket(&switched.state).0 > t1.0);
    let hidden = cmd(switched.state, Command::Hide);
    assert_eq!(hidden.state.display, RuntimeDisplayState::Hidden(B));
    let restored = cmd(hidden.state, Command::ToggleDisplay);
    assert_eq!(restored.state.display.selected(), Some(B));
    assert!(ticket(&restored.state).0 > t1.0 + 1);
    let startup = stored_state(
        vec![A],
        SavedDisplayState::Shown(A),
        OperationMode::ViewOnly,
    );
    assert_eq!(startup.state.mode(), OperationMode::ViewOnly);
    assert!(startup.effects.contains(&Effect::LoadBoard {
        workspace: A,
        ticket: ticket(&startup.state)
    }));
    assert!(
        !startup
            .effects
            .iter()
            .any(|e| matches!(e, Effect::SaveDisplay(_)))
    );
}

#[test]
fn stale_a_b_a_loads_and_adds_during_loading_are_discarded() {
    let (state, placement) = accepted(ready(), 1);
    let a1 = cmd(state, Command::Switch(A)).state;
    let old_ticket = ticket(&a1);
    let b = cmd(a1, Command::Switch(B)).state;
    let b_ticket = ticket(&b);
    let a2 = cmd(b, Command::Switch(A)).state;
    let current_ticket = ticket(&a2);
    assert_ne!(current_ticket, old_ticket);
    let old = a2.reduce_checked(Event::Loaded {
        workspace: A,
        ticket: old_ticket,
        items: vec![row(ITEM)],
    });
    assert!(old.effects.is_empty());
    let other = old.state.reduce_checked(Event::Loaded {
        workspace: B,
        ticket: b_ticket,
        items: vec![row_in(B, ITEM)],
    });
    assert!(other.effects.is_empty());
    let add = other.state.reduce_checked(Event::Added {
        placement,
        result: AddResult::Added(row(ITEM)),
    });
    assert_eq!(add.effects, [Effect::ItemAdded]);
    let current = loaded(add.state);
    assert_eq!(current.effects.len(), 1);
    assert!(
        current
            .state
            .reduce_checked(Event::Loaded {
                workspace: A,
                ticket: current_ticket,
                items: vec![row(ITEM)]
            })
            .effects
            .is_empty()
    );
}

#[test]
fn add_reply_uses_accepted_destination_after_switch_or_hide_without_reshowing() {
    for command in [Command::Switch(B), Command::Hide] {
        let (state, placement) = accepted(ready(), 5);
        assert_eq!(placement.workspace, A);
        assert_eq!(
            placement.request.position,
            PlacePosition::CursorMonitor(monitor())
        );
        let switched = cmd(state, command).state;
        let display = switched.display;
        let reply = switched.reduce_checked(Event::Added {
            placement,
            result: AddResult::Added(row(ITEM)),
        });
        assert_eq!(reply.state.display, display);
        assert_eq!(reply.effects, [Effect::ItemAdded]);
    }
}

#[test]
fn multiple_placements_keep_every_request_and_ready_reply_creates_each_window() {
    let (state, first) = accepted(ready(), 1);
    let (state, second) = accepted(state, 2);
    assert_ne!(first.request.id, second.request.id);
    let one = state.reduce_checked(Event::Added {
        placement: first,
        result: AddResult::Added(row(ItemId(11))),
    });
    assert_eq!(
        one.effects,
        vec![
            Effect::ItemAdded,
            Effect::CreateItemWindow {
                workspace: A,
                item: ItemId(11),
                mode: OperationMode::Movable,
                topmost: true,
                flash: true,
            }
        ]
    );
    let two = one.state.reduce_checked(Event::Added {
        placement: second,
        result: AddResult::Added(row(ItemId(12))),
    });
    assert_eq!(
        two.effects,
        vec![
            Effect::ItemAdded,
            Effect::CreateItemWindow {
                workspace: A,
                item: ItemId(12),
                mode: OperationMode::Movable,
                topmost: true,
                flash: true,
            }
        ]
    );
}

#[test]
fn hidden_placement_shows_at_acceptance_but_not_on_later_reply() {
    let (state, placement) = accepted(hidden(), 1);
    assert!(matches!(
        state.display,
        RuntimeDisplayState::Shown {
            workspace: A,
            phase: ShownPhase::Loading(_)
        }
    ));
    let state = cmd(state, Command::Hide).state;
    let reply = state.reduce_checked(Event::Added {
        placement,
        result: AddResult::Added(row(ITEM)),
    });
    assert_eq!(reply.state.display, RuntimeDisplayState::Hidden(A));
    assert_eq!(reply.effects, [Effect::ItemAdded]);
}

#[test]
fn deleted_destination_replies_are_discarded_and_live_refusals_notify() {
    let state =
        loaded(stored_state(vec![A], SavedDisplayState::Shown(A), OperationMode::Movable).state)
            .state;
    let (state, placement) = accepted(state, 1);
    let state = cmd(state, Command::DeleteWorkspace(A)).state;
    let deleted = state.reduce_checked(Event::WorkspaceDeleted {
        workspace: A,
        remaining: vec![],
    });
    assert_eq!(deleted.state.display, RuntimeDisplayState::Empty);
    let state = deleted
        .state
        .reduce_checked(Event::WorkspaceCreated {
            reason: CreationReason::Management,
            workspace: C,
        })
        .state;
    let state = loaded(cmd(state, Command::Switch(C)).state).state;
    for result in [
        AddResult::Added(row(ITEM)),
        AddResult::WorkspaceMissing,
        AddResult::OverBudget,
    ] {
        let reply = state.clone().reduce_checked(Event::Added {
            placement: placement.clone(),
            result,
        });
        assert_eq!(reply.state, state);
        assert!(reply.effects.is_empty());
    }
    let (state, placement) = accepted(state, 2);
    for (result, notice) in [
        (AddResult::WorkspaceMissing, Notification::WorkspaceMissing),
        (AddResult::OverBudget, Notification::OverBudget),
    ] {
        let reply = state.clone().reduce_checked(Event::Added {
            placement: placement.clone(),
            result,
        });
        assert_eq!(reply.state.display, state.display);
        assert_eq!(reply.effects, vec![Effect::Notify(notice)]);
    }
}

#[test]
fn empty_placement_creates_board_one_once_then_shows_and_prepares_all() {
    let first = cmd(empty(), Command::Place(request(1, PlaceSource::Main)));
    let [Effect::CreateWorkspace { name, reason }] = first.effects.as_slice() else {
        panic!("missing creation");
    };
    assert_eq!(name, "ボード 1");
    let reason = *reason;
    let second = cmd(first.state, Command::Place(request(2, PlaceSource::Main)));
    assert!(second.effects.is_empty());
    let created = second.state.reduce_checked(Event::WorkspaceCreated {
        reason,
        workspace: A,
    });
    assert!(matches!(
        created.state.display,
        RuntimeDisplayState::Shown { workspace: A, .. }
    ));
    let requests = created
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::PreparePlacement(p) => Some((p.request.id, p.workspace)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(requests, vec![(RequestId(1), A), (RequestId(2), A)]);
    assert!(
        created
            .effects
            .iter()
            .any(|e| matches!(e, Effect::LoadBoard { workspace: A, .. }))
    );
}

#[test]
fn hide_during_initial_creation_prevents_reshow_and_creation_failure_can_be_retried() {
    let started = cmd(empty(), Command::Place(request(1, PlaceSource::Main)));
    let reason = match started.effects[0] {
        Effect::CreateWorkspace { reason, .. } => reason,
        _ => unreachable!(),
    };
    let hidden = cmd(started.state.clone(), Command::Hide).state;
    let created = hidden.reduce_checked(Event::WorkspaceCreated {
        reason,
        workspace: A,
    });
    assert_eq!(created.state.display, RuntimeDisplayState::Hidden(A));
    assert!(
        !created
            .effects
            .iter()
            .any(|e| matches!(e, Effect::LoadBoard { .. }))
    );
    assert!(
        created
            .effects
            .iter()
            .any(|e| matches!(e, Effect::PreparePlacement(_)))
    );
    let failed = started
        .state
        .reduce_checked(Event::WorkspaceCreationFailed(reason));
    assert_eq!(
        failed.effects,
        vec![Effect::Notify(Notification::CreationFailed)]
    );
    assert!(matches!(
        cmd(failed.state, Command::Place(request(2, PlaceSource::Main)))
            .effects
            .as_slice(),
        [Effect::CreateWorkspace { .. }]
    ));
}

#[test]
fn management_creation_and_selected_or_unselected_deletion_follow_store_order() {
    let created = empty().reduce_checked(Event::WorkspaceCreated {
        reason: CreationReason::Management,
        workspace: C,
    });
    assert_eq!(created.state.display, RuntimeDisplayState::Hidden(C));
    for saved in [SavedDisplayState::Hidden(A), SavedDisplayState::Shown(A)] {
        // The store snapshot is ordered by (sort_order, id), not by ID alone.
        let state = stored_state(vec![C, A, B], saved, OperationMode::Movable).state;
        let state = if matches!(state.display, RuntimeDisplayState::Shown { .. }) {
            loaded(state).state
        } else {
            state
        };
        let other = cmd(state.clone(), Command::DeleteWorkspace(B));
        assert_eq!(other.state.display, state.display);
        assert_eq!(other.state.workspaces(), &[C, A]);
        let other = other.state.reduce_checked(Event::WorkspaceDeleted {
            workspace: B,
            remaining: vec![C, A],
        });
        assert_eq!(other.state.display, state.display);
        assert!(other.effects.is_empty());
        let selected = cmd(other.state, Command::DeleteWorkspace(A));
        assert_eq!(selected.state.display, RuntimeDisplayState::Hidden(C));
        assert_eq!(selected.state.workspaces(), &[C]);
        let selected = selected.state.reduce_checked(Event::WorkspaceDeleted {
            workspace: A,
            remaining: vec![C],
        });
        assert_eq!(selected.state.display, RuntimeDisplayState::Hidden(C));
        assert!(selected.effects.is_empty());
        let last = cmd(selected.state, Command::DeleteWorkspace(C));
        assert_eq!(last.state.display, RuntimeDisplayState::Empty);
        assert!(last.state.workspaces().is_empty());
        let last = last.state.reduce_checked(Event::WorkspaceDeleted {
            workspace: C,
            remaining: vec![],
        });
        assert_eq!(last.state.display, RuntimeDisplayState::Empty);
        assert!(last.effects.is_empty());
    }
}

#[test]
fn hide_switch_view_only_delete_shutdown_and_menu_cancel_each_gesture_before_effects() {
    for begin in [
        Command::BeginMove(drag()),
        Command::BeginResize(drag()),
        Command::BeginCrop(crop_edit()),
    ] {
        for command in [
            Command::Hide,
            Command::Switch(B),
            Command::SetMode(OperationMode::ViewOnly),
            Command::DeleteWorkspace(A),
            Command::Shutdown,
            Command::MenuKey,
            Command::ItemMenu {
                item: ITEM,
                point: Point { x: 0.0, y: 0.0 },
            },
        ] {
            let cancelled = cmd(cmd(ready(), begin.clone()).state, command);
            assert_eq!(cancelled.state.gesture, Gesture::Idle);
            let cancellation = if matches!(begin, Command::BeginCrop(_)) {
                assert!(
                    matches!(cancelled.effects.first(), Some(Effect::EndCropPreview { item: ITEM, view }) if *view == ItemView::default())
                );
                &cancelled.effects[1..]
            } else {
                &cancelled.effects[..]
            };
            assert_eq!(
                cancellation[0],
                Effect::SetWindow {
                    item: ITEM,
                    window: window()
                }
            );
            assert_eq!(cancellation[1], Effect::ReleaseCapture);
            assert!(!saves(&cancelled.effects));
        }
    }
}

#[test]
fn one_gesture_and_crop_blocks_other_items_mutations_paste_and_drop() {
    let active = cmd(ready(), Command::BeginMove(drag())).state;
    let second = cmd(
        active.clone(),
        Command::BeginResize(Drag {
            item: ItemId(99),
            ..drag()
        }),
    );
    assert_eq!(second.state, active);
    assert!(second.effects.is_empty());
    let state = cropping();
    for command in [
        Command::BeginMove(drag()),
        Command::BeginResize(drag()),
        Command::BeginCrop(crop_edit()),
        Command::RemoveItem(ITEM),
        Command::SetView {
            item: ItemId(99),
            view: ItemView::default(),
        },
        Command::CommitPlacement {
            item: ITEM,
            window: window(),
            monitor: monitor(),
        },
    ] {
        let rejected = cmd(state.clone(), command);
        assert_eq!(rejected.state, state);
        assert!(rejected.effects.is_empty());
    }
    for source in [PlaceSource::Paste, PlaceSource::Drop] {
        let state = if source == PlaceSource::Paste {
            cmd(paste_in_flight(1), Command::BeginCrop(crop_edit())).state
        } else {
            state.clone()
        };
        let mut expected = vec![Effect::Notify(Notification::InputRejected)];
        if source == PlaceSource::Paste {
            expected.insert(0, Effect::ReleaseClipboard(RequestId(1)));
        }
        assert_eq!(
            cmd(state, Command::Place(request(1, source))).effects,
            expected
        );
    }
}

#[test]
fn view_only_rejects_paste_drop_and_item_operations_but_main_can_place() {
    let state = cmd(ready(), Command::SetMode(OperationMode::ViewOnly)).state;
    for source in [PlaceSource::Paste, PlaceSource::Drop] {
        let state = if source == PlaceSource::Paste {
            cmd(
                paste_in_flight(1),
                Command::SetMode(OperationMode::ViewOnly),
            )
            .state
        } else {
            state.clone()
        };
        let mut expected = vec![Effect::Notify(Notification::InputRejected)];
        if source == PlaceSource::Paste {
            expected.insert(0, Effect::ReleaseClipboard(RequestId(1)));
        }
        assert_eq!(
            cmd(state, Command::Place(request(1, source))).effects,
            expected
        );
    }
    for command in [
        Command::BeginMove(drag()),
        Command::BeginResize(drag()),
        Command::BeginCrop(crop_edit()),
        Command::SetView {
            item: ITEM,
            view: ItemView::default(),
        },
        Command::RemoveItem(ITEM),
    ] {
        assert!(cmd(state.clone(), command).effects.is_empty());
    }
    assert!(matches!(
        cmd(state, Command::Place(request(1, PlaceSource::Main)))
            .effects
            .as_slice(),
        [Effect::PreparePlacement(_)]
    ));
}

#[test]
fn normal_drag_commit_saves_once_and_own_capture_changed_is_noop() {
    for begin in [Command::BeginMove(drag()), Command::BeginResize(drag())] {
        let new_window = WindowGeometry {
            rect: Rect {
                x: 450.0,
                y: 250.0,
                ..window().rect
            },
            ..window()
        };
        let update = cmd(cmd(ready(), begin).state, Command::DragTo(new_window));
        assert!(!saves(&update.effects));
        let release = cmd(update.state, Command::ReleasePointer);
        assert_eq!(release.state.gesture, Gesture::Idle);
        assert_eq!(
            release.effects,
            vec![
                Effect::ReleaseCapture,
                Effect::CollectPlacement {
                    item: ITEM,
                    kind: PlacementSave::Placement
                }
            ]
        );
        let saved = cmd(
            release.state.clone(),
            Command::SaveCurrentPlacement {
                item: ITEM,
                monitor: monitor(),
                kind: PlacementSave::Placement,
            },
        );
        assert_eq!(
            saved.effects,
            [Effect::SavePlacement {
                item: ITEM,
                placement: monitor().placement(new_window)
            }]
        );
        assert!(
            release
                .state
                .reduce_checked(Event::CaptureLost {
                    token: CaptureToken(1)
                })
                .effects
                .is_empty()
        );
    }
}

#[test]
fn unexpected_capture_loss_restores_move_resize_and_only_active_crop_drag() {
    for begin in [Command::BeginMove(drag()), Command::BeginResize(drag())] {
        let lost = cmd(ready(), begin)
            .state
            .reduce_checked(Event::CaptureLost {
                token: CaptureToken(1),
            });
        assert_eq!(lost.state.gesture, Gesture::Idle);
        assert_eq!(
            lost.effects,
            vec![
                Effect::SetWindow {
                    item: ITEM,
                    window: window()
                },
                Effect::CollectItemMonitors(lost.state.origin().unwrap())
            ]
        );
    }
    let state = cmd(cropping(), Command::BeginCropDrag).state;
    let crop = NormRect {
        left: 0.2,
        top: 0.3,
        ..NormRect::default()
    };
    let moved = cmd(state, Command::CropTo(crop));
    assert!(!saves(&moved.effects));
    let lost = moved.state.reduce_checked(Event::CaptureLost {
        token: CaptureToken(1),
    });
    assert!(
        matches!(&lost.state.gesture, Gesture::Cropping { edit, drag: None } if edit.crop == NormRect::default())
    );
    assert_eq!(
        lost.effects,
        vec![Effect::PreviewCrop {
            item: ITEM,
            crop: NormRect::default()
        }]
    );
    assert!(
        lost.state
            .reduce_checked(Event::CaptureLost {
                token: CaptureToken(1)
            })
            .effects
            .is_empty()
    );
}

#[test]
fn crop_drag_release_preserves_edit_and_confirm_is_only_crop_save() {
    let state = cmd(cropping(), Command::BeginCropDrag).state;
    let crop = NormRect {
        left: 0.25,
        top: 0.25,
        ..NormRect::default()
    };
    let release = cmd(
        cmd(state, Command::CropTo(crop)).state,
        Command::ReleasePointer,
    );
    assert_eq!(release.effects, vec![Effect::ReleaseCapture]);
    assert!(
        matches!(&release.state.gesture, Gesture::Cropping { edit, drag: None } if edit.crop == crop)
    );
    let changed = release.state.reduce_checked(Event::CaptureLost {
        token: CaptureToken(1),
    });
    assert!(changed.effects.is_empty());
    let confirmed = cmd(changed.state, Command::ConfirmCrop);
    assert_eq!(confirmed.state.gesture, Gesture::Idle);
    assert!(
        matches!(confirmed.effects.as_slice(), [Effect::SetWindow { item: ITEM, .. }, Effect::EndCropPreview { item: ITEM, view }, Effect::CollectPlacement { item: ITEM, kind: PlacementSave::Crop }] if view.crop == crop)
    );
    assert!(!saves(&confirmed.effects));
    let saved = cmd(
        confirmed.state.clone(),
        Command::SaveCurrentPlacement {
            item: ITEM,
            monitor: monitor(),
            kind: PlacementSave::Crop,
        },
    );
    assert!(
        matches!(saved.effects.as_slice(), [Effect::SaveCrop { item: ITEM, view, placement }] if view.crop == crop && placement.scale == window().scale)
    );
    assert!(
        confirmed
            .state
            .reduce_checked(Event::CaptureLost {
                token: CaptureToken(1)
            })
            .effects
            .is_empty()
    );
}

#[test]
fn dpi_rebases_move_resize_and_commits_new_monitor_but_cancels_crop_first() {
    let new_monitor = Monitor {
        device: "monitor-B".into(),
        dpi: 144,
        ..monitor()
    };
    let suggested = Rect {
        x: -500.0,
        y: 100.0,
        width: 600.0,
        height: 300.0,
    };
    let event = Event::DpiChanged {
        item: ITEM,
        suggested,
        monitor: new_monitor.clone(),
    };
    for begin in [Command::BeginMove(drag()), Command::BeginResize(drag())] {
        let dpi = cmd(ready(), begin).state.reduce_checked(event.clone());
        assert!(matches!(
            dpi.state.gesture,
            Gesture::Moving(_) | Gesture::Resizing(..)
        ));
        assert!(!saves(&dpi.effects));
        assert!(
            matches!(&dpi.state.gesture, Gesture::Moving(drag) | Gesture::Resizing(drag, _) if drag.baseline.rect == suggested)
        );
        let committed = cmd(dpi.state, Command::ReleasePointer);
        assert!(matches!(
            committed.effects.last(),
            Some(Effect::CollectPlacement {
                item: ITEM,
                kind: PlacementSave::Placement
            })
        ));
        let committed = cmd(
            committed.state,
            Command::SaveCurrentPlacement {
                item: ITEM,
                monitor: new_monitor.clone(),
                kind: PlacementSave::Placement,
            },
        );
        assert!(
            matches!(committed.effects.last(), Some(Effect::SavePlacement { placement, .. }) if placement.monitor_device == "monitor-B" && placement.dpi == 144 && placement.scale == 0.75)
        );
    }
    let dpi = cropping().reduce_checked(event);
    assert_eq!(dpi.state.gesture, Gesture::Idle);
    assert!(
        matches!(&dpi.effects[0], Effect::EndCropPreview { item: ITEM, view } if *view == ItemView::default())
    );
    assert_eq!(dpi.effects.len(), 3);
    assert_eq!(dpi.effects[1], Effect::ReleaseCapture);
    assert!(matches!(dpi.effects[2], Effect::SetWindow { window, .. } if window.rect == suggested));
    assert!(!saves(&dpi.effects));
}

#[test]
fn menus_defer_commands_and_store_replies_until_matching_close() {
    for menu in [
        Command::MenuKey,
        Command::ItemMenu {
            item: ITEM,
            point: Point { x: 0.0, y: 0.0 },
        },
    ] {
        let opened = cmd(ready(), menu);
        let owner = match &opened.state.modal {
            ModalState::Open { owner, .. } => *owner,
            _ => unreachable!(),
        };
        let deferred = cmd(opened.state, Command::Switch(B));
        assert!(deferred.effects.is_empty());
        assert_eq!(deferred.state.display.selected(), Some(A));
        let (_, placement) = accepted(ready(), 1);
        let queued = deferred.state.reduce_checked(Event::Added {
            placement,
            result: AddResult::Added(row(ITEM)),
        });
        assert!(queued.effects.is_empty());
        let wrong_owner = if owner == MenuOwner::Hotkey {
            MenuOwner::Item {
                item: ITEM,
                point: Point { x: 0.0, y: 0.0 },
            }
        } else {
            MenuOwner::Hotkey
        };
        let wrong = queued.state.reduce_checked(Event::MenuClosed(wrong_owner));
        assert!(wrong.effects.is_empty());
        let closed = deliver(wrong.state, Event::MenuClosed(owner));
        assert_eq!(closed.state.modal, ModalState::None);
        assert_eq!(closed.state.display.selected(), Some(B));
        assert!(
            closed
                .effects
                .iter()
                .any(|e| matches!(e, Effect::LoadBoard { workspace: B, .. }))
        );
        assert!(
            !closed
                .effects
                .iter()
                .any(|e| matches!(e, Effect::CreateItemWindow { .. }))
        );
    }
}

#[test]
fn menu_key_direct_hotkeys_and_shutdown_close_menu_before_processing() {
    for owner in [
        MenuOwner::Hotkey,
        MenuOwner::Item {
            item: ITEM,
            point: Point { x: 0.0, y: 0.0 },
        },
    ] {
        for command in [
            Command::MenuKey,
            Command::Direct(DirectHotkey::ToggleDisplay),
            Command::Direct(DirectHotkey::ToggleMode),
            Command::Direct(DirectHotkey::NextBoard),
            Command::Direct(DirectHotkey::PreviousBoard),
            Command::Shutdown,
        ] {
            let state = cmd(
                ready(),
                match owner {
                    MenuOwner::Hotkey => Command::MenuKey,
                    MenuOwner::Item { item, point } => Command::ItemMenu { item, point },
                },
            )
            .state;
            let interrupted = cmd(state, command.clone());
            assert_eq!(interrupted.effects, vec![Effect::CloseMenu(owner)]);
            assert_eq!(interrupted.state.display.selected(), Some(A));
            assert_eq!(interrupted.state.run_state(), RunState::Running);
            let closed = deliver(interrupted.state, Event::MenuClosed(owner));
            assert_eq!(closed.state.modal, ModalState::None);
            match command {
                Command::MenuKey => assert!(closed.effects.is_empty()),
                Command::Direct(DirectHotkey::ToggleDisplay) => {
                    assert_eq!(closed.state.display, RuntimeDisplayState::Hidden(A))
                }
                Command::Direct(DirectHotkey::ToggleMode) => {
                    assert_eq!(closed.state.mode, OperationMode::ViewOnly)
                }
                Command::Direct(DirectHotkey::NextBoard | DirectHotkey::PreviousBoard) => {
                    assert_eq!(closed.state.display.selected(), Some(B))
                }
                Command::Shutdown => assert_eq!(closed.state.run_state(), RunState::Stopped),
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn closing_menu_emits_end_once_and_replays_fifo_across_another_menu() {
    let state = cmd(ready(), Command::MenuKey).state;
    let state = cmd(
        state,
        Command::ItemMenu {
            item: ITEM,
            point: Point { x: 0.0, y: 0.0 },
        },
    )
    .state;
    let state = cmd(state, Command::Hide).state;
    let once = cmd(state, Command::MenuKey);
    assert_eq!(once.effects, vec![Effect::CloseMenu(MenuOwner::Hotkey)]);
    let twice = cmd(once.state, Command::MenuKey);
    assert!(twice.effects.is_empty());
    let closed = deliver(twice.state, Event::MenuClosed(MenuOwner::Hotkey));
    assert_eq!(
        closed.effects,
        vec![Effect::OpenMenu(MenuOwner::Item {
            item: ITEM,
            point: Point { x: 0.0, y: 0.0 }
        })]
    );
    let last = deliver(
        closed.state,
        Event::MenuClosed(MenuOwner::Item {
            item: ITEM,
            point: Point { x: 0.0, y: 0.0 },
        }),
    );
    assert_eq!(last.state.display, RuntimeDisplayState::Hidden(A));
}

#[test]
fn view_changes_never_save_placement_and_middle_click_commits_both() {
    let view = ItemView {
        rotation: super::super::model::Rotation90::Deg90,
        opacity: 0.5,
        ..ItemView::default()
    };
    let updated = cmd(
        ready(),
        Command::SetView {
            item: ITEM,
            view: view.clone(),
        },
    );
    assert_eq!(
        updated.effects,
        vec![
            Effect::SetWindow {
                item: ITEM,
                window: WindowGeometry {
                    rect: Rect {
                        width: 200.0,
                        height: 400.0,
                        ..window().rect
                    },
                    ..window()
                }
            },
            Effect::ApplyView {
                item: ITEM,
                view: view.clone()
            },
            Effect::SaveView {
                item: ITEM,
                view: view.clone()
            }
        ]
    );
    let reset = cmd(
        updated.state,
        Command::ResetActualSize {
            item: ITEM,
            window: window(),
            cursor: Point { x: 350.0, y: 250.0 },
            monitor: monitor(),
            view,
        },
    );
    assert!(reset.effects.iter().any(|e| matches!(
        e,
        Effect::CollectPlacement {
            item: ITEM,
            kind: PlacementSave::Placement
        }
    )));
    assert!(
        !reset
            .effects
            .iter()
            .any(|e| matches!(e, Effect::SavePlacement { .. }))
    );
    let saved = cmd(
        reset.state.clone(),
        Command::SaveCurrentPlacement {
            item: ITEM,
            monitor: monitor(),
            kind: PlacementSave::Placement,
        },
    );
    assert!(
        matches!(saved.effects.as_slice(), [Effect::SavePlacement { placement, .. }] if placement.scale == 1.0)
    );
    assert!(
        reset
            .effects
            .iter()
            .any(|e| matches!(e, Effect::SaveView { view, .. } if view.opacity == 1.0))
    );
}

#[test]
fn shutdown_cancels_preparation_drains_accepted_writes_and_ignores_late_events() {
    let (state, placement) = accepted(ready(), 1);
    let committed = cmd(
        cmd(state, Command::BeginMove(drag())).state,
        Command::ReleasePointer,
    );
    assert!(matches!(
        committed.effects.last(),
        Some(Effect::CollectPlacement {
            item: ITEM,
            kind: PlacementSave::Placement
        })
    ));
    let committed = cmd(
        committed.state,
        Command::SaveCurrentPlacement {
            item: ITEM,
            monitor: monitor(),
            kind: PlacementSave::Placement,
        },
    );
    assert!(saves(&committed.effects));
    let stopped = cmd(committed.state, Command::Shutdown);
    assert_eq!(
        stopped.effects,
        vec![
            Effect::CloseAllItems,
            Effect::CancelPreparation,
            Effect::DrainStoreAndStop
        ]
    );
    assert_eq!(stopped.state.run_state(), RunState::Stopped);
    assert!(
        stopped
            .state
            .clone()
            .reduce_checked(Event::Added {
                placement,
                result: AddResult::Added(row(ITEM))
            })
            .effects
            .is_empty()
    );
    assert!(cmd(stopped.state, Command::MenuKey).effects.is_empty());
}

#[test]
fn deferred_replay_preserves_each_capture_transition_boundary() {
    let mut state = cmd(ready(), Command::MenuKey).state;
    for command in [
        Command::BeginMove(drag()),
        Command::ReleasePointer,
        Command::BeginResize(drag()),
    ] {
        state = cmd(state, command).state;
    }
    let closed = state.reduce_checked(Event::MenuClosed(MenuOwner::Hotkey));
    assert_eq!(closed.state.gesture, Gesture::Idle);
    let [Effect::DispatchDeferred(events)] = closed.effects.as_slice() else {
        panic!("missing replay");
    };
    let mut state = closed.state;
    let mut commits = 0;
    for event in events.clone() {
        let next = state.reduce_checked(event);
        state = next.state;
        for effect in next.effects {
            match effect {
                Effect::ReleaseCapture => {
                    assert_eq!(state.gesture, Gesture::Idle);
                    let callback = state.reduce_checked(Event::CaptureLost {
                        token: CaptureToken(1),
                    });
                    assert!(callback.effects.is_empty());
                    state = callback.state;
                }
                Effect::CollectPlacement {
                    kind: PlacementSave::Placement,
                    ..
                } => commits += 1,
                _ => {}
            }
        }
    }
    assert_eq!(commits, 1);
    assert!(matches!(state.gesture, Gesture::Resizing(..)));
}

#[test]
fn unselected_delete_keeps_current_loading_ticket_and_hidden_load_never_reopens() {
    let loading = cmd(hidden(), Command::Show).state;
    let current = ticket(&loading);
    let state = cmd(loading, Command::DeleteWorkspace(B)).state;
    let state = state
        .reduce_checked(Event::WorkspaceDeleted {
            workspace: B,
            remaining: vec![A],
        })
        .state;
    assert_eq!(ticket(&state), current);
    let ready = loaded(state.clone());
    assert_eq!(
        ready.effects,
        vec![Effect::CreateWindows {
            workspace: A,
            items: vec![ITEM],
            mode: OperationMode::Movable,
            topmost: true
        }]
    );
    let hidden = cmd(state, Command::Hide).state;
    let stale = hidden.reduce_checked(Event::Loaded {
        workspace: A,
        ticket: current,
        items: vec![row(ITEM)],
    });
    assert_eq!(stale.state.display, RuntimeDisplayState::Hidden(A));
    assert!(stale.effects.is_empty());
}

#[test]
fn drop_captures_position_and_monitor_and_main_place_does_not_interrupt_crop() {
    let position = PlacePosition::Drop {
        point: Point { x: 400.0, y: 500.0 },
        monitor: monitor(),
    };
    let dropped = cmd(
        ready(),
        Command::Place(PlaceRequest {
            id: RequestId(7),
            source: PlaceSource::Drop,
            position: position.clone(),
            origin: Some(Origin {
                workspace: A,
                ticket: Ticket(1),
            }),
        }),
    );
    assert!(
        matches!(dropped.effects.as_slice(), [Effect::PreparePlacement(p)] if p.workspace == A && p.request.position == position)
    );
    let state = cropping();
    let placed = cmd(state.clone(), Command::Place(request(8, PlaceSource::Main)));
    assert_eq!(placed.state.gesture, state.gesture);
    assert!(matches!(
        placed.effects.as_slice(),
        [Effect::PreparePlacement(_)]
    ));
}

#[test]
fn delete_request_retires_selected_board_before_reply() {
    for state in [hidden(), ready()] {
        let placement = AcceptedPlacement {
            request: PlaceRequest {
                origin: Some(Origin {
                    workspace: A,
                    ticket: Ticket(1),
                }),
                ..request(1, PlaceSource::Main)
            },
            workspace: A,
        };
        let deleted = cmd(state, Command::DeleteWorkspace(A));
        assert_eq!(deleted.state.display, RuntimeDisplayState::Hidden(B));
        assert_eq!(deleted.state.workspaces(), &[B]);
        assert_eq!(
            deleted.effects,
            vec![
                Effect::CloseAllItems,
                Effect::DeleteWorkspace(A),
                Effect::SaveDisplay(SavedDisplayState::Hidden(B))
            ]
        );
        assert!(
            cmd(deleted.state.clone(), Command::Switch(A))
                .effects
                .is_empty()
        );
        for command in [
            Command::Show,
            Command::ToggleDisplay,
            Command::NextBoard,
            Command::PreviousBoard,
        ] {
            let displayed = cmd(deleted.state.clone(), command);
            assert_eq!(displayed.state.display.selected(), Some(B));
            assert!(
                !displayed
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::LoadBoard { workspace: A, .. }))
            );
        }
        let (_, accepted) = accepted(deleted.state.clone(), 2);
        assert_eq!(accepted.workspace, B);
        for result in [
            AddResult::Added(row(ITEM)),
            AddResult::WorkspaceMissing,
            AddResult::OverBudget,
        ] {
            let reply = deleted.state.clone().reduce_checked(Event::Added {
                placement: placement.clone(),
                result,
            });
            assert_eq!(reply.state, deleted.state);
            assert!(reply.effects.is_empty());
        }
    }
}

#[test]
fn delete_last_board_rejects_old_display_and_placement_destination_before_reply() {
    for saved in [SavedDisplayState::Hidden(A), SavedDisplayState::Shown(A)] {
        let state = stored_state(vec![A], saved, OperationMode::Movable).state;
        let old_ticket = state.ticket;
        let deleted = cmd(state, Command::DeleteWorkspace(A));
        assert_eq!(deleted.state.display, RuntimeDisplayState::Empty);
        assert!(deleted.state.workspaces().is_empty());
        for command in [
            Command::Show,
            Command::Switch(A),
            Command::ToggleDisplay,
            Command::NextBoard,
            Command::PreviousBoard,
        ] {
            let rejected = cmd(deleted.state.clone(), command);
            assert_eq!(rejected.state, deleted.state);
            assert!(rejected.effects.is_empty());
        }
        let loaded = deleted.state.clone().reduce_checked(Event::Loaded {
            workspace: A,
            ticket: old_ticket,
            items: vec![row(ITEM)],
        });
        assert!(loaded.effects.is_empty());
        let placed = cmd(deleted.state, Command::Place(request(2, PlaceSource::Main)));
        assert!(matches!(
            placed.effects.as_slice(),
            [Effect::CreateWorkspace {
                reason: CreationReason::Placement(_),
                ..
            }]
        ));
    }
}

#[test]
fn delete_confirmations_cannot_restore_removed_boards_or_reset_later_selection() {
    let state = stored_state(
        vec![A, B, C],
        SavedDisplayState::Hidden(A),
        OperationMode::Movable,
    )
    .state;
    let state = cmd(state, Command::DeleteWorkspace(A)).state;
    let state = cmd(state, Command::DeleteWorkspace(B)).state;
    let state = state
        .reduce_checked(Event::WorkspaceCreated {
            reason: CreationReason::Management,
            workspace: WorkspaceId(4),
        })
        .state;
    let state = cmd(state, Command::Switch(WorkspaceId(4))).state;
    let before = state.clone();
    let confirmed = state.reduce_checked(Event::WorkspaceDeleted {
        workspace: A,
        remaining: vec![B, C],
    });
    assert_eq!(confirmed.state, before);
    assert!(confirmed.effects.is_empty());
    let confirmed = confirmed.state.reduce_checked(Event::WorkspaceDeleted {
        workspace: B,
        remaining: vec![C],
    });
    assert_eq!(confirmed.state, before);
    assert!(confirmed.effects.is_empty());
    assert_eq!(confirmed.state.workspaces(), &[C, WorkspaceId(4)]);
    let restored = loaded(confirmed.state);
    assert!(matches!(
        restored.effects.as_slice(),
        [Effect::CreateWindows {
            workspace: WorkspaceId(4),
            ..
        }]
    ));
}

#[test]
fn initial_creation_place_hide_place_shows_and_preserves_both_requests() {
    for place_again in [false, true] {
        let started = cmd(empty(), Command::Place(request(1, PlaceSource::Main)));
        let reason = match started.effects[0] {
            Effect::CreateWorkspace { reason, .. } => reason,
            _ => unreachable!(),
        };
        let state = cmd(started.state, Command::Hide).state;
        let state = if place_again {
            let placed = cmd(state, Command::Place(request(2, PlaceSource::Main)));
            assert!(placed.effects.is_empty());
            placed.state
        } else {
            state
        };
        let created = state.reduce_checked(Event::WorkspaceCreated {
            reason,
            workspace: A,
        });
        if place_again {
            assert!(matches!(
                created.state.display,
                RuntimeDisplayState::Shown {
                    workspace: A,
                    phase: ShownPhase::Loading(_)
                }
            ));
            assert!(
                created
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::LoadBoard { workspace: A, .. }))
            );
        } else {
            assert_eq!(created.state.display, RuntimeDisplayState::Hidden(A));
            assert!(
                !created
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::LoadBoard { .. }))
            );
        }
        let placed = created
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::PreparePlacement(placement) => {
                    Some((placement.request.id, placement.workspace))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            placed,
            if place_again {
                vec![(RequestId(1), A), (RequestId(2), A)]
            } else {
                vec![(RequestId(1), A)]
            }
        );
    }
}

#[test]
fn pending_creation_show_and_toggle_use_latest_display_intent() {
    for (commands, shown) in [
        (vec![Command::Hide, Command::Show], true),
        (vec![Command::ToggleDisplay], false),
        (vec![Command::ToggleDisplay, Command::ToggleDisplay], true),
    ] {
        let started = cmd(empty(), Command::Place(request(1, PlaceSource::Main)));
        let reason = match started.effects[0] {
            Effect::CreateWorkspace { reason, .. } => reason,
            _ => unreachable!(),
        };
        let mut state = started.state;
        for command in commands {
            state = cmd(state, command).state;
        }
        let created = state.reduce_checked(Event::WorkspaceCreated {
            reason,
            workspace: A,
        });
        assert_eq!(
            matches!(created.state.display, RuntimeDisplayState::Shown { .. }),
            shown
        );
        assert_eq!(
            created
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::PreparePlacement(_)))
                .count(),
            1
        );
    }
}

#[test]
fn late_management_creation_after_delete_and_hide_saves_selected_board() {
    let mut state = stored_state(
        vec![A],
        SavedDisplayState::Hidden(A),
        OperationMode::Movable,
    )
    .state;
    let mut last_saved = SavedDisplayState::Hidden(A);
    let mut emitted_saves = Vec::new();
    for event in [
        Event::Command(Command::CreateWorkspace("B".into())),
        Event::Command(Command::DeleteWorkspace(A)),
        Event::Command(Command::Hide),
        Event::WorkspaceCreated {
            reason: CreationReason::Management,
            workspace: B,
        },
        Event::WorkspaceDeleted {
            workspace: A,
            remaining: vec![B],
        },
    ] {
        let transition = state.reduce_checked(event);
        assert_display_save(&mut last_saved, &transition);
        emitted_saves.extend(transition.effects.iter().filter_map(|effect| match effect {
            Effect::SaveDisplay(display) => Some(*display),
            _ => None,
        }));
        state = transition.state;
    }
    assert_eq!(state.display(), RuntimeDisplayState::Hidden(B));
    assert_eq!(last_saved, SavedDisplayState::Hidden(B));
    assert_eq!(
        emitted_saves,
        vec![SavedDisplayState::Empty, SavedDisplayState::Hidden(B)]
    );
}

#[test]
fn display_save_effects_follow_projection_changes_in_major_event_sequences() {
    let cases = [
        (
            vec![A, B],
            SavedDisplayState::Hidden(A),
            vec![
                Event::Command(Command::Show),
                Event::Loaded {
                    workspace: A,
                    ticket: Ticket(1),
                    items: vec![row(ITEM)],
                },
                Event::Command(Command::Place(request(1, PlaceSource::Main))),
                Event::Command(Command::Hide),
                Event::Command(Command::Switch(B)),
                Event::Loaded {
                    workspace: B,
                    ticket: Ticket(3),
                    items: vec![row_in(B, ITEM)],
                },
                Event::Command(Command::DeleteWorkspace(A)),
                Event::WorkspaceDeleted {
                    workspace: A,
                    remaining: vec![B],
                },
                Event::Command(Command::Hide),
                Event::Command(Command::Place(request(2, PlaceSource::Main))),
                Event::Command(Command::DeleteWorkspace(B)),
                Event::WorkspaceDeleted {
                    workspace: B,
                    remaining: vec![],
                },
            ],
        ),
        (
            vec![],
            SavedDisplayState::Empty,
            vec![
                Event::Command(Command::Place(request(1, PlaceSource::Main))),
                Event::Command(Command::Hide),
                Event::Command(Command::Place(request(2, PlaceSource::Main))),
                Event::WorkspaceCreated {
                    reason: CreationReason::Placement(Ticket(1)),
                    workspace: A,
                },
                Event::Loaded {
                    workspace: A,
                    ticket: Ticket(3),
                    items: vec![row(ITEM)],
                },
                Event::Command(Command::Hide),
                Event::Command(Command::Show),
                Event::Command(Command::Switch(A)),
                Event::Loaded {
                    workspace: A,
                    ticket: Ticket(6),
                    items: vec![row(ITEM)],
                },
                Event::Command(Command::DeleteWorkspace(A)),
                Event::Command(Command::Place(request(3, PlaceSource::Main))),
                Event::Command(Command::Hide),
                Event::WorkspaceCreated {
                    reason: CreationReason::Placement(Ticket(8)),
                    workspace: B,
                },
                Event::Command(Command::Show),
            ],
        ),
    ];
    for (workspaces, initial, events) in cases {
        let mut state = stored_state(workspaces, initial, OperationMode::Movable).state;
        let mut last_saved = initial;
        for event in events {
            let before = state.display().saved();
            let transition = state.reduce_checked(event);
            assert_display_save(&mut last_saved, &transition);
            let saves = transition
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::SaveDisplay(_)))
                .count();
            if before != transition.state.display().saved() {
                assert_eq!(saves, 1);
                assert_eq!(
                    transition.effects.last(),
                    Some(&Effect::SaveDisplay(last_saved))
                );
            } else {
                // Loading/Ready changes, stale replies and intent-only changes
                // do not rewrite the persisted display projection.
                assert_eq!(saves, 0);
            }
            state = transition.state;
        }
    }
}

#[test]
fn startup_correction_emits_one_save_then_events_keep_the_single_writer_invariant() {
    for display in [
        SavedDisplayState::Empty,
        SavedDisplayState::Hidden(A),
        SavedDisplayState::Shown(A),
    ] {
        let workspaces = if display == SavedDisplayState::Empty {
            vec![]
        } else {
            vec![A]
        };
        let startup = BoardState::new(
            workspaces,
            DisplayRestore::Corrected(display),
            OperationMode::Movable,
        );
        let mut last_saved = SavedDisplayState::Empty;
        assert_display_save(&mut last_saved, &startup);
        assert_eq!(
            startup
                .effects
                .iter()
                .filter(|effect| matches!(effect, Effect::SaveDisplay(_)))
                .count(),
            1
        );
        assert_eq!(startup.effects.last(), Some(&Effect::SaveDisplay(display)));
        let next = cmd(startup.state, Command::CreateWorkspace("B".into()));
        assert_display_save(&mut last_saved, &next);
        assert!(
            !next
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::SaveDisplay(_)))
        );
    }
}
