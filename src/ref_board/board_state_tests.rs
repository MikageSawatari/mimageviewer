use super::*;

const A: WorkspaceId = WorkspaceId(1);
const B: WorkspaceId = WorkspaceId(2);
const C: WorkspaceId = WorkspaceId(3);
const ITEM: ItemId = ItemId(10);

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
        current: window(),
        monitor: monitor(),
    }
}
fn size() -> ImageSize {
    ImageSize {
        width: 800,
        height: 400,
    }
}
fn request(id: u64, source: PlaceSource) -> PlaceRequest {
    PlaceRequest {
        id: RequestId(id),
        source,
        position: PlacePosition::CursorMonitor(monitor()),
    }
}
fn cmd(state: BoardState, command: Command) -> Transition {
    state.reduce(Event::Command(command))
}

// Simulate only DispatchDeferred, installing each event's state before its
// effects. Native menus are closed explicitly by the tests.
fn deliver(state: BoardState, event: Event) -> Transition {
    let Transition { mut state, effects } = state.reduce(event);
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
    BoardState::new(
        vec![A, B],
        SavedDisplayState::Hidden(A),
        OperationMode::Movable,
    )
    .state
}
fn empty() -> BoardState {
    BoardState::new(vec![], SavedDisplayState::Empty, OperationMode::Movable).state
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
    state.reduce(Event::Loaded {
        workspace,
        ticket,
        items: vec![ITEM],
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

#[test]
fn display_switch_hide_and_restore_close_then_load_with_new_tickets() {
    let shown = cmd(hidden(), Command::Show);
    let t1 = ticket(&shown.state);
    assert_eq!(
        shown.effects,
        vec![
            Effect::CloseAllItems,
            Effect::SaveDisplay(SavedDisplayState::Shown(A)),
            Effect::LoadBoard {
                workspace: A,
                ticket: t1
            }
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
            items: vec![ITEM]
        }]
    );
    let switched = cmd(adopted.state, Command::Switch(B));
    assert!(ticket(&switched.state).0 > t1.0);
    let hidden = cmd(switched.state, Command::Hide);
    assert_eq!(hidden.state.display, RuntimeDisplayState::Hidden(B));
    let restored = cmd(hidden.state, Command::ToggleDisplay);
    assert_eq!(restored.state.display.selected(), Some(B));
    assert!(ticket(&restored.state).0 > t1.0 + 1);
    let startup = BoardState::new(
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
    let old = a2.reduce(Event::Loaded {
        workspace: A,
        ticket: old_ticket,
        items: vec![ITEM],
    });
    assert!(old.effects.is_empty());
    let other = old.state.reduce(Event::Loaded {
        workspace: B,
        ticket: b_ticket,
        items: vec![ITEM],
    });
    assert!(other.effects.is_empty());
    let add = other.state.reduce(Event::Added {
        placement,
        result: AddResult::Added(ITEM),
    });
    assert!(add.effects.is_empty());
    let current = loaded(add.state);
    assert_eq!(current.effects.len(), 1);
    assert!(
        current
            .state
            .reduce(Event::Loaded {
                workspace: A,
                ticket: current_ticket,
                items: vec![ITEM]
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
        let reply = switched.reduce(Event::Added {
            placement,
            result: AddResult::Added(ITEM),
        });
        assert_eq!(reply.state.display, display);
        assert!(reply.effects.is_empty());
    }
}

#[test]
fn multiple_placements_keep_every_request_and_ready_reply_creates_each_window() {
    let (state, first) = accepted(ready(), 1);
    let (state, second) = accepted(state, 2);
    assert_ne!(first.request.id, second.request.id);
    let one = state.reduce(Event::Added {
        placement: first,
        result: AddResult::Added(ItemId(11)),
    });
    assert_eq!(
        one.effects,
        vec![Effect::CreateItemWindow {
            workspace: A,
            item: ItemId(11)
        }]
    );
    let two = one.state.reduce(Event::Added {
        placement: second,
        result: AddResult::Added(ItemId(12)),
    });
    assert_eq!(
        two.effects,
        vec![Effect::CreateItemWindow {
            workspace: A,
            item: ItemId(12)
        }]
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
    let reply = state.reduce(Event::Added {
        placement,
        result: AddResult::Added(ITEM),
    });
    assert_eq!(reply.state.display, RuntimeDisplayState::Hidden(A));
    assert!(reply.effects.is_empty());
}

#[test]
fn deleted_destination_replies_are_discarded_and_live_refusals_notify() {
    let state =
        loaded(BoardState::new(vec![A], SavedDisplayState::Shown(A), OperationMode::Movable).state)
            .state;
    let (state, placement) = accepted(state, 1);
    let state = cmd(state, Command::DeleteWorkspace(A)).state;
    let deleted = state.reduce(Event::WorkspaceDeleted {
        workspace: A,
        remaining: vec![],
    });
    assert_eq!(deleted.state.display, RuntimeDisplayState::Empty);
    let state = deleted
        .state
        .reduce(Event::WorkspaceCreated {
            reason: CreationReason::Management,
            workspace: C,
        })
        .state;
    let state = loaded(cmd(state, Command::Switch(C)).state).state;
    for result in [
        AddResult::Added(ITEM),
        AddResult::WorkspaceMissing,
        AddResult::OverBudget,
    ] {
        let reply = state.clone().reduce(Event::Added {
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
        let reply = state.clone().reduce(Event::Added {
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
    let created = second.state.reduce(Event::WorkspaceCreated {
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
    let created = hidden.reduce(Event::WorkspaceCreated {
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
    let failed = started.state.reduce(Event::WorkspaceCreationFailed(reason));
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
    let created = empty().reduce(Event::WorkspaceCreated {
        reason: CreationReason::Management,
        workspace: C,
    });
    assert_eq!(created.state.display, RuntimeDisplayState::Hidden(C));
    for saved in [SavedDisplayState::Hidden(A), SavedDisplayState::Shown(A)] {
        // The store snapshot is ordered by (sort_order, id), not by ID alone.
        let state = BoardState::new(vec![C, A, B], saved, OperationMode::Movable).state;
        let state = if matches!(state.display, RuntimeDisplayState::Shown { .. }) {
            loaded(state).state
        } else {
            state
        };
        let other = cmd(state.clone(), Command::DeleteWorkspace(B));
        assert_eq!(other.state.display, state.display);
        assert_eq!(other.state.workspaces(), &[C, A]);
        let other = other.state.reduce(Event::WorkspaceDeleted {
            workspace: B,
            remaining: vec![C, A],
        });
        assert_eq!(other.state.display, state.display);
        assert!(other.effects.is_empty());
        let selected = cmd(other.state, Command::DeleteWorkspace(A));
        assert_eq!(selected.state.display, RuntimeDisplayState::Hidden(C));
        assert_eq!(selected.state.workspaces(), &[C]);
        let selected = selected.state.reduce(Event::WorkspaceDeleted {
            workspace: A,
            remaining: vec![C],
        });
        assert_eq!(selected.state.display, RuntimeDisplayState::Hidden(C));
        assert!(selected.effects.is_empty());
        let last = cmd(selected.state, Command::DeleteWorkspace(C));
        assert_eq!(last.state.display, RuntimeDisplayState::Empty);
        assert!(last.state.workspaces().is_empty());
        let last = last.state.reduce(Event::WorkspaceDeleted {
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
            Command::ItemMenu(ITEM),
        ] {
            let cancelled = cmd(cmd(ready(), begin.clone()).state, command);
            assert_eq!(cancelled.state.gesture, Gesture::Idle);
            assert_eq!(
                cancelled.effects[0],
                Effect::SetWindow {
                    item: ITEM,
                    window: window()
                }
            );
            assert_eq!(cancelled.effects[1], Effect::ReleaseCapture);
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
        assert_eq!(
            cmd(state.clone(), Command::Place(request(1, source))).effects,
            vec![Effect::Notify(Notification::InputRejected)]
        );
    }
}

#[test]
fn view_only_rejects_paste_drop_and_item_operations_but_main_can_place() {
    let state = cmd(ready(), Command::SetMode(OperationMode::ViewOnly)).state;
    for source in [PlaceSource::Paste, PlaceSource::Drop] {
        assert_eq!(
            cmd(state.clone(), Command::Place(request(1, source))).effects,
            vec![Effect::Notify(Notification::InputRejected)]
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
                Effect::SavePlacement {
                    item: ITEM,
                    placement: monitor().placement(new_window)
                }
            ]
        );
        assert!(release.state.reduce(Event::CaptureLost).effects.is_empty());
    }
}

#[test]
fn unexpected_capture_loss_restores_move_resize_and_only_active_crop_drag() {
    for begin in [Command::BeginMove(drag()), Command::BeginResize(drag())] {
        let lost = cmd(ready(), begin).state.reduce(Event::CaptureLost);
        assert_eq!(lost.state.gesture, Gesture::Idle);
        assert_eq!(
            lost.effects,
            vec![Effect::SetWindow {
                item: ITEM,
                window: window()
            }]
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
    let lost = moved.state.reduce(Event::CaptureLost);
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
    assert!(lost.state.reduce(Event::CaptureLost).effects.is_empty());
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
    let changed = release.state.reduce(Event::CaptureLost);
    assert!(changed.effects.is_empty());
    let confirmed = cmd(changed.state, Command::ConfirmCrop);
    assert_eq!(confirmed.state.gesture, Gesture::Idle);
    assert!(
        matches!(confirmed.effects.last(), Some(Effect::SaveCrop { item: ITEM, view, placement }) if view.crop == crop && placement.scale == window().scale)
    );
    assert!(
        confirmed
            .state
            .reduce(Event::CaptureLost)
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
        size: size(),
        view: ItemView::default(),
        suggested,
        monitor: new_monitor,
    };
    for begin in [Command::BeginMove(drag()), Command::BeginResize(drag())] {
        let dpi = cmd(ready(), begin).state.reduce(event.clone());
        assert!(matches!(
            dpi.state.gesture,
            Gesture::Moving(_) | Gesture::Resizing(_)
        ));
        assert!(!saves(&dpi.effects));
        assert!(dpi.effects.iter().any(
            |e| matches!(e, Effect::RebaseDrag { item: ITEM, window } if window.rect == suggested)
        ));
        let committed = cmd(dpi.state, Command::ReleasePointer);
        assert!(
            matches!(committed.effects.last(), Some(Effect::SavePlacement { placement, .. }) if placement.monitor_device == "monitor-B" && placement.dpi == 144 && placement.scale == 0.75)
        );
    }
    let dpi = cropping().reduce(event);
    assert_eq!(dpi.state.gesture, Gesture::Idle);
    assert_eq!(
        dpi.effects[0],
        Effect::SetWindow {
            item: ITEM,
            window: window()
        }
    );
    assert_eq!(dpi.effects[1], Effect::ReleaseCapture);
    assert!(matches!(dpi.effects[2], Effect::SetWindow { window, .. } if window.rect == suggested));
    assert!(!saves(&dpi.effects));
}

#[test]
fn menus_defer_commands_and_store_replies_until_matching_close() {
    for menu in [Command::MenuKey, Command::ItemMenu(ITEM)] {
        let opened = cmd(ready(), menu);
        let owner = match &opened.state.modal {
            ModalState::Open { owner, .. } => *owner,
            _ => unreachable!(),
        };
        let deferred = cmd(opened.state, Command::Switch(B));
        assert!(deferred.effects.is_empty());
        assert_eq!(deferred.state.display.selected(), Some(A));
        let (_, placement) = accepted(ready(), 1);
        let queued = deferred.state.reduce(Event::Added {
            placement,
            result: AddResult::Added(ITEM),
        });
        assert!(queued.effects.is_empty());
        let wrong_owner = if owner == MenuOwner::Hotkey {
            MenuOwner::Item(ITEM)
        } else {
            MenuOwner::Hotkey
        };
        let wrong = queued.state.reduce(Event::MenuClosed(wrong_owner));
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
    for owner in [MenuOwner::Hotkey, MenuOwner::Item(ITEM)] {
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
                    MenuOwner::Item(item) => Command::ItemMenu(item),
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
    let state = cmd(state, Command::ItemMenu(ITEM)).state;
    let state = cmd(state, Command::Hide).state;
    let once = cmd(state, Command::MenuKey);
    assert_eq!(once.effects, vec![Effect::CloseMenu(MenuOwner::Hotkey)]);
    let twice = cmd(once.state, Command::MenuKey);
    assert!(twice.effects.is_empty());
    let closed = deliver(twice.state, Event::MenuClosed(MenuOwner::Hotkey));
    assert_eq!(
        closed.effects,
        vec![Effect::OpenMenu(MenuOwner::Item(ITEM))]
    );
    let last = deliver(closed.state, Event::MenuClosed(MenuOwner::Item(ITEM)));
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
    assert!(
        reset.effects.iter().any(
            |e| matches!(e, Effect::SavePlacement { placement, .. } if placement.scale == 1.0)
        )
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
            .reduce(Event::Added {
                placement,
                result: AddResult::Added(ITEM)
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
    let closed = state.reduce(Event::MenuClosed(MenuOwner::Hotkey));
    assert_eq!(closed.state.gesture, Gesture::Idle);
    let [Effect::DispatchDeferred(events)] = closed.effects.as_slice() else {
        panic!("missing replay");
    };
    let mut state = closed.state;
    let mut commits = 0;
    for event in events.clone() {
        let next = state.reduce(event);
        state = next.state;
        for effect in next.effects {
            match effect {
                Effect::ReleaseCapture => {
                    assert_eq!(state.gesture, Gesture::Idle);
                    let callback = state.reduce(Event::CaptureLost);
                    assert!(callback.effects.is_empty());
                    state = callback.state;
                }
                Effect::SavePlacement { .. } => commits += 1,
                _ => {}
            }
        }
    }
    assert_eq!(commits, 1);
    assert!(matches!(state.gesture, Gesture::Resizing(_)));
}

#[test]
fn unselected_delete_keeps_current_loading_ticket_and_hidden_load_never_reopens() {
    let loading = cmd(hidden(), Command::Show).state;
    let current = ticket(&loading);
    let state = cmd(loading, Command::DeleteWorkspace(B)).state;
    let state = state
        .reduce(Event::WorkspaceDeleted {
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
            items: vec![ITEM]
        }]
    );
    let hidden = cmd(state, Command::Hide).state;
    let stale = hidden.reduce(Event::Loaded {
        workspace: A,
        ticket: current,
        items: vec![ITEM],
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
            request: request(1, PlaceSource::Main),
            workspace: A,
        };
        let deleted = cmd(state, Command::DeleteWorkspace(A));
        assert_eq!(deleted.state.display, RuntimeDisplayState::Hidden(B));
        assert_eq!(deleted.state.workspaces(), &[B]);
        assert_eq!(
            deleted.effects,
            vec![Effect::CloseAllItems, Effect::DeleteWorkspace(A)]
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
            AddResult::Added(ITEM),
            AddResult::WorkspaceMissing,
            AddResult::OverBudget,
        ] {
            let reply = deleted.state.clone().reduce(Event::Added {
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
        let state = BoardState::new(vec![A], saved, OperationMode::Movable).state;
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
        let loaded = deleted.state.clone().reduce(Event::Loaded {
            workspace: A,
            ticket: old_ticket,
            items: vec![ITEM],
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
    let state = BoardState::new(
        vec![A, B, C],
        SavedDisplayState::Hidden(A),
        OperationMode::Movable,
    )
    .state;
    let state = cmd(state, Command::DeleteWorkspace(A)).state;
    let state = cmd(state, Command::DeleteWorkspace(B)).state;
    let state = state
        .reduce(Event::WorkspaceCreated {
            reason: CreationReason::Management,
            workspace: WorkspaceId(4),
        })
        .state;
    let state = cmd(state, Command::Switch(WorkspaceId(4))).state;
    let before = state.clone();
    let confirmed = state.reduce(Event::WorkspaceDeleted {
        workspace: A,
        remaining: vec![B, C],
    });
    assert_eq!(confirmed.state, before);
    assert!(confirmed.effects.is_empty());
    let confirmed = confirmed.state.reduce(Event::WorkspaceDeleted {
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
        let created = state.reduce(Event::WorkspaceCreated {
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
        let created = state.reduce(Event::WorkspaceCreated {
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
