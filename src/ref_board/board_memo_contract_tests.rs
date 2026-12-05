//! Production drive/execute, WindowModel, shared batching/layout/pair order and
//! real store worker. No HWND, focus, clipboard API or desktop dependencies.
use super::*;
use crate::ref_board::{
    hotkey_runtime::menu_command,
    memo::{self, Edit},
    window_order::{PairAfter, Part},
};

fn begin(f: &Fixture) -> Edit {
    f.command(Command::EditMemo(f.item));
    let edit = f
        .driver
        .engine
        .borrow()
        .state
        .as_ref()
        .unwrap()
        .memo_edit()
        .unwrap();
    assert_eq!(f.trace.memo_edit.get(), Some(edit));
    f.settle(); // Raise replies finish before a cancellation-only trace.
    edit
}
fn finish(f: &Fixture, edit: Edit, text: Option<&str>) {
    f.driver.post_event(Event::MemoFinished {
        session: edit.session,
        text: text.map(str::to_owned),
    });
    assert_eq!(
        f.trace.memo_edit.get(),
        Some(edit),
        "focus callback only posts"
    );
    f.driver.drive();
    f.settle();
    assert_eq!(f.trace.memo_edit.get(), None);
    assert_eq!(
        f.driver.engine.borrow().state.as_ref().unwrap().modal(),
        &ModalState::None
    );
}
fn save(f: &Fixture, text: &str) {
    let edit = begin(f);
    finish(f, edit, Some(text));
}
fn rows(f: &Fixture, ws: WorkspaceId) -> Vec<ItemRow> {
    f.settle();
    Store::open_at(&f.temp.path().join(DB_NAME))
        .unwrap()
        .load_items(ws)
        .unwrap()
}

#[test]
fn menu_selection_restores_previous_then_hides_before_raise_and_editor_creation() {
    let f = Fixture::new();
    let client = f.worker.client();
    let trace = f.trace.clone();
    let raises = trace.store_raise_requests.load(AtomicOrdering::SeqCst);
    *f.trace.before_memo_begin.borrow_mut() = Some(Box::new(move |_| {
        // Only the fake host waits. The FIFO barrier proves Raise was sent
        // before entering editor creation, rather than relying on scheduling.
        store_barrier(&client);
        assert_eq!(
            trace.store_raise_requests.load(AtomicOrdering::SeqCst),
            raises + 1
        );
        assert_eq!(&*trace.menu_finish.borrow(), &["restore", "hide"]);
    }));
    let trace = f.trace.clone();
    *f.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
        let command = entries
            .iter()
            .find(|entry| entry.label == "メモを書く…")
            .unwrap();
        assert_eq!(
            menu_command(entries, command.id),
            Some(Command::EditMemo(ItemId(1)))
        );
        assert_eq!(trace.memo_edit.get(), None);
        command.id
    }));
    f.command(Command::ItemMenu {
        item: f.item,
        point: Point { x: 120.0, y: 120.0 },
    });
    assert_eq!(&*f.trace.menu_finish.borrow(), &["restore", "hide"]);
    assert_eq!(
        f.trace.memo_start_menu_finish.borrow().last().unwrap(),
        &["restore", "hide"]
    );
    assert!(
        f.trace
            .effects
            .borrow()
            .iter()
            .any(|effect| matches!(effect, Effect::BeginMemoEdit { .. }))
    );
    let edit = f.trace.memo_edit.get().unwrap();
    finish(&f, edit, None);
}

#[test]
fn ctrl_enter_focus_loss_outside_press_escape_and_empty_commit_use_the_same_session_owner() {
    for path in 0..5 {
        let f = Fixture::new();
        save(&f, "original");
        let edit = begin(&f);
        *f.trace.memo_draft.borrow_mut() = "new text".into();
        match path {
            0 => {
                assert_eq!(memo::edit_key(13, true, false), Some(true));
                finish(&f, edit, Some("new text"));
            }
            1 => finish(&f, edit, Some("new text")),
            2 => {
                let before = f.shown().window;
                translated_pointer(
                    &f,
                    crate::ref_board::item_input::LEFT_DOWN,
                    Point { x: 120.0, y: 120.0 },
                    false,
                );
                translated_pointer(
                    &f,
                    crate::ref_board::item_input::LEFT_UP,
                    Point { x: 120.0, y: 120.0 },
                    false,
                );
                f.settle();
                assert_eq!(f.shown().window, before);
                assert_eq!(
                    f.gesture(),
                    Gesture::Idle,
                    "outside click is never redelivered as a drag"
                );
            }
            3 => {
                assert_eq!(memo::edit_key(27, false, false), Some(false));
                finish(&f, edit, None);
            }
            _ => finish(&f, edit, Some("")),
        }
        assert_eq!(f.trace.memo_edit.get(), None);
        let expected = match path {
            3 => "original",
            4 => "",
            _ => "new text",
        };
        assert_eq!(f.shown().memo, expected);
        assert_eq!(f.saved().memo, expected);
        f.command(Command::Hide);
        f.command(Command::Show);
        f.settle();
        assert_eq!(
            f.shown().memo,
            expected,
            "reloaded from store, not an editor draft"
        );
    }
}

#[test]
fn rejecting_memo_modal_drops_new_commands_without_replaying_them_after_commit() {
    let f = Fixture::new();
    let edit = begin(&f);
    let before = f.shown();
    for command in [
        Command::Key {
            item: f.item,
            key: ItemKey::Two,
            modifiers: Modifiers::default(),
        },
        Command::RemoveItem(f.item),
        Command::Duplicate(f.item),
        Command::StartCrop(f.item),
        Command::MenuKey,
        Command::Direct(DirectHotkey::ToggleDisplay),
        Command::ClearMemo(f.item),
        Command::Wheel {
            item: f.item,
            notches: 2,
            point: Point { x: 120.0, y: 120.0 },
            ctrl: true,
        },
    ] {
        f.command(command);
    }
    paste_key(&f);
    assert_eq!(f.trace.clipboard_reads.get(), 0);
    assert_eq!(f.shown(), before);
    assert_eq!(f.trace.memo_edit.get(), Some(edit));
    finish(&f, edit, Some("only accepted change"));
    assert_eq!(f.shown().view, before.view);
    assert_eq!(f.shown().window, before.window);
    assert_eq!(f.trace.windows.borrow().len(), 1);
}

#[test]
fn stale_focus_after_cancel_and_reopen_cannot_close_or_save_the_new_editor() {
    let f = Fixture::new();
    save(&f, "saved");
    let first = begin(&f);
    finish(&f, first, None);
    let second = begin(&f);
    assert_ne!(first.session, second.session);
    f.driver.post_event(Event::MemoFinished {
        session: first.session,
        text: Some("obsolete".into()),
    });
    f.driver.drive();
    f.settle();
    assert_eq!(f.trace.memo_edit.get(), Some(second));
    assert_eq!(f.shown().memo, "saved");
    finish(&f, second, Some("current"));
    assert_eq!(f.saved().memo, "current");
}

#[test]
fn external_cancel_and_focus_loss_follow_fifo_without_resurrecting_closed_resources() {
    for exit in 0..6 {
        for focus_first in [false, true] {
            let f = Fixture::new();
            save(&f, "saved");
            let edit = begin(&f);
            let command = match exit {
                0 => Command::RemoveItem(f.item),
                1 => Command::Switch(f.other),
                2 => Command::Hide,
                3 => Command::SetMode(OperationMode::ViewOnly),
                4 => Command::DeleteWorkspace(f.workspace),
                _ => Command::Shutdown,
            };
            let focus = Event::MemoFinished {
                session: edit.session,
                text: Some("focus first".into()),
            };
            if focus_first {
                f.driver.post_event(focus.clone());
            }
            f.driver.post_event(Event::ExternalCommand(command));
            if !focus_first {
                f.driver.post_event(focus);
            }
            f.driver.drive();
            f.settle();
            assert_eq!(f.trace.memo_edit.get(), None);
            let rows = rows(&f, f.workspace);
            if exit == 0 || exit == 4 {
                assert!(rows.is_empty());
            } else {
                assert_eq!(
                    rows[0].memo,
                    if focus_first { "focus first" } else { "saved" }
                );
            }
        }
    }
}

#[test]
fn accepted_clipboard_read_and_real_prepare_continue_during_memo_edit_until_store_ack() {
    let f = Fixture::new();
    let preparation = ExternalPreparation::install(&f);
    let read = delayed_read(&f);
    let edit = begin(&f);
    let gate = StoreAddGate::arm(&f);
    read.finish(Ok(clipboard_dib()));
    f.driver.drive();
    preparation
        .delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    f.driver.drive();
    gate.wait();
    assert!(paste_request(&f).is_some());
    assert!(
        f.driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_some()
    );
    paste_key(&f);
    assert_eq!(f.trace.clipboard_reads.get(), 1);
    drop(gate);
    f.settle();
    assert_eq!(paste_request(&f), None);
    assert_eq!(f.trace.windows.borrow().len(), 2);
    assert_eq!(f.trace.memo_edit.get(), Some(edit));
    assert!(
        f.driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
    finish(&f, edit, Some("continued"));
    assert_eq!(f.saved().memo, "continued");
}

#[test]
fn clipboard_completion_deferred_by_menu_is_retained_when_the_selection_opens_memo_edit() {
    let f = Fixture::new();
    let preparation = ExternalPreparation::install(&f);
    let read = delayed_read(&f);
    let id = read.completion.request.id;
    *f.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
        read.finish(Ok(clipboard_dib()));
        driver.drive();
        assert!(
            matches!(driver.engine.borrow().state.as_ref().unwrap().modal(),ModalState::Open { deferred,.. } if deferred.iter().any(|event|matches!(event.unsourced(),Event::Command(Command::Place(request)) if request.id == id)))
        );
        {
            let engine = driver.engine.borrow();
            assert!(
                engine
                    .state
                    .as_ref()
                    .unwrap()
                    .pending_placements()
                    .contains(&id)
            );
            assert!(engine.materials.contains_key(&id.0));
        }
        assert!(
            driver
                .service
                .0
                .preparation
                .clipboard_bytes_for_test()
                .is_some()
        );
        entries
            .iter()
            .find(|entry| matches!(menu_command(entries, entry.id), Some(Command::EditMemo(_))))
            .unwrap()
            .id
    }));
    f.command(Command::ItemMenu {
        item: f.item,
        point: Point { x: 120.0, y: 120.0 },
    });
    preparation.wait(&f);
    let edit = f.trace.memo_edit.get().unwrap();
    assert_eq!(f.trace.windows.borrow().len(), 2);
    assert_eq!(paste_request(&f), None);
    assert!(
        f.driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
    finish(&f, edit, None);
}

#[test]
fn cancelling_memo_and_switching_invalidates_old_paste_but_worker_completion_releases_resources() {
    let f = Fixture::new();
    let preparation = ExternalPreparation::install(&f);
    let read = delayed_read(&f);
    let edit = begin(&f);
    let gate = StoreAddGate::arm(&f);
    read.finish(Ok(clipboard_dib()));
    f.driver.drive();
    preparation
        .delivered
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    f.driver.drive();
    gate.wait();
    f.driver
        .post_event(Event::ExternalCommand(Command::Switch(f.other)));
    f.driver.drive();
    assert_eq!(f.trace.memo_edit.get(), None);
    assert!(
        f.driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
    drop(gate);
    f.settle();
    f.driver.post_event(Event::MemoFinished {
        session: edit.session,
        text: Some("stale".into()),
    });
    f.driver.drive();
    assert!(rows(&f, f.other).is_empty());
    assert_eq!(rows(&f, f.workspace)[0].memo, "");
    assert!(
        f.driver
            .service
            .0
            .preparation
            .clipboard_bytes_for_test()
            .is_none()
    );
}

#[test]
fn memo_follows_applied_rect_crop_rotation_resize_and_dpi_with_cached_measurement() {
    let f = Fixture::new();
    save(&f, "one\ntwo");
    let measures = f.trace.memo_measures.get();
    for _ in 0..3 {
        f.key(ItemKey::Right, false);
    }
    assert_eq!(
        f.trace.memo_measures.get(),
        measures,
        "moves do not measure text"
    );
    for operation in 0..5 {
        match operation {
            0 => f.command(Command::Wheel {
                item: f.item,
                notches: 2,
                point: Point { x: 120.0, y: 120.0 },
                ctrl: false,
            }),
            1 => f.command(Command::SetView {
                item: f.item,
                view: ItemView {
                    crop: NormRect {
                        left: 0.2,
                        top: 0.1,
                        right: 0.8,
                        bottom: 0.9,
                    },
                    ..f.shown().view
                },
            }),
            2 => f.key(ItemKey::Two, false),
            3 => f.driver.dispatch_event(Event::DpiChanged {
                item: f.item,
                suggested: Rect {
                    x: 1300.0,
                    y: 15.0,
                    width: 257.0,
                    height: 129.0,
                },
                monitor: secondary(),
            }),
            _ => f.command(Command::SetOpacity {
                item: f.item,
                opacity: 0.5,
            }),
        }
        let frame = f.trace.memo_presentations.borrow().last().cloned().unwrap();
        let applied = draw_batch::physical(f.shown().window).rect;
        assert_eq!(
            (frame.1.x, frame.1.y, frame.1.width),
            (applied.x, applied.y + applied.height, applied.width)
        );
        assert_eq!(frame.2, f.shown().view.opacity);
        assert_eq!(frame.3, "one\ntwo");
    }
    f.driver.post_event(Event::ExternalCommand(Command::SetMode(
        OperationMode::ViewOnly,
    )));
    f.driver.drive();
    assert_eq!(f.saved().memo, "one\ntwo");
    f.command(Command::EditMemo(f.item));
    assert!(f.trace.memo_edit.get().is_none());
    f.command(Command::Hide);
    assert!(f.trace.windows.borrow().is_empty());
    assert!(f.trace.memo_layouts.borrow().is_empty());
    f.command(Command::Show);
    f.settle();
    assert_eq!(f.shown().memo, "one\ntwo");
}

#[test]
fn duplicate_raise_focus_normal_band_topmost_and_bring_front_expand_image_memo_pairs() {
    let f = Fixture::new();
    save(&f, "memo");
    f.command(Command::Duplicate(f.item));
    f.settle();
    assert_eq!(
        rows(&f, f.workspace)
            .iter()
            .filter(|row| row.memo == "memo")
            .count(),
        2
    );
    for command in [
        Command::Raise(f.item),
        Command::SetTopmost {
            workspace: f.workspace,
            topmost: true,
        },
        Command::SetTopmost {
            workspace: f.workspace,
            topmost: false,
        },
        Command::BringToFront,
    ] {
        f.trace.pair_ops.borrow_mut().clear();
        f.command(command);
        f.settle();
        let ops = f.trace.pair_ops.borrow();
        assert!(!ops.is_empty());
        for pair in ops.chunks_exact(2) {
            let Part::Memo(item) = pair[0].0 else {
                panic!("memo is above its image")
            };
            assert_eq!(
                pair[1],
                (Part::Image(item), PairAfter::Window(Part::Memo(item)))
            );
            if let PairAfter::Window(upper) = pair[0].1 {
                assert!(matches!(upper, Part::Image(_)));
            }
        }
    }
    let edit = begin(&f);
    finish(&f, edit, None);
    f.command(Command::ClearMemo(f.item));
    assert_eq!(f.saved().memo, "");
    assert!(!f.trace.memo_layouts.borrow().contains_key(&f.item));
}

#[test]
fn cleanup_cancels_edit_state_before_releasing_editor_and_display_resources() {
    let f = Fixture::new();
    save(&f, "saved");
    let edit = begin(&f);
    f.driver.cleanup();
    assert!(
        f.driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .memo_edit()
            .is_none()
    );
    assert_eq!(f.trace.memo_edit.get(), None);
    assert!(f.trace.memo_layouts.borrow().is_empty());
    assert_eq!(rows(&f, f.workspace)[0].memo, "saved");
    // A fact already in flight before cleanup cannot commit after cancellation.
    f.driver.post_memo_finished(edit, Some("late".into()));
    f.driver.drive();
    assert_eq!(rows(&f, f.workspace)[0].memo, "saved");
}

#[test]
fn memo_read_or_create_failure_cancels_without_saving_empty_and_stale_failure_is_silent() {
    let f = Fixture::new();
    save(&f, "saved");
    let edit = begin(&f);
    f.driver.service.drain_notifications();
    f.driver.memo_failed(edit, "fake GetWindowTextW failure");
    assert_eq!(f.trace.memo_edit.get(), Some(edit)); // post only, including failure.
    f.driver.drive();
    f.settle();
    assert_eq!(f.trace.memo_edit.get(), None);
    assert_eq!(f.saved().memo, "saved");
    assert!(
        f.driver
            .service
            .drain_notifications()
            .iter()
            .any(|notice| matches!(notice, RefBoardNotification::PreparationFailed(_)))
    );
    let next = begin(&f);
    f.driver.service.drain_notifications();
    f.driver.memo_failed(edit, "late destroyed EDIT");
    f.driver.drive();
    assert_eq!(f.trace.memo_edit.get(), Some(next));
    assert!(f.driver.service.drain_notifications().is_empty());
    finish(&f, next, None);
}

// Resume on unwind before Fixture attempts to join a blocked store worker.
struct HeldRaise {
    entered: mpsc::Receiver<()>,
    resume: Option<mpsc::Sender<()>>,
}
impl HeldRaise {
    fn arm(f: &Fixture) -> Self {
        let (entered, rx) = mpsc::channel();
        let (tx, resume) = mpsc::channel();
        assert!(
            f.trace
                .store_raise_gate
                .lock()
                .unwrap()
                .replace((entered, resume))
                .is_none()
        );
        Self {
            entered: rx,
            resume: Some(tx),
        }
    }
    fn wait(&self) {
        self.entered.recv_timeout(Duration::from_secs(10)).unwrap();
    }
}
impl Drop for HeldRaise {
    fn drop(&mut self) {
        if let Some(tx) = self.resume.take() {
            let _ = tx.send(());
        }
    }
}

#[test]
fn focus_and_memo_place_the_accepted_raise_at_front_before_store_reply_without_old_z_restore() {
    use crate::ref_board::item_input::{InputState, KEY_DOWN, Message, RIGHT_DOWN, RIGHT_UP};
    for topmost in [false, true] {
        for editing_memo in [false, true] {
            let f = Fixture::new();
            if editing_memo {
                save(&f, "memo");
            }
            f.command(Command::Duplicate(f.item));
            f.settle();
            let upper = rows(&f, f.workspace)
                .into_iter()
                .find(|row| row.id != f.item)
                .unwrap()
                .id;
            f.command(Command::Raise(upper));
            f.settle();
            f.command(Command::SetTopmost {
                workspace: f.workspace,
                topmost,
            });
            f.settle();
            let before = f.driver.engine.borrow().state.as_ref().unwrap().z_order();
            assert_eq!(before, vec![f.item, upper]);
            f.trace.pair_ops.borrow_mut().clear();
            f.trace.draw_events.borrow_mut().clear();
            let hold = HeldRaise::arm(&f);
            let mut input = InputState::default();
            if editing_memo {
                *f.trace.menu.borrow_mut() = Some(Box::new(|entries, _| {
                    entries
                        .iter()
                        .find(|entry| {
                            matches!(menu_command(entries, entry.id), Some(Command::EditMemo(_)))
                        })
                        .unwrap()
                        .id
                }));
                for id in [RIGHT_DOWN, RIGHT_UP] {
                    for command in input
                        .commands(
                            f.item,
                            Message {
                                id,
                                wparam: 0,
                                point: Point { x: 120.0, y: 120.0 },
                                modifiers: Modifiers::default(),
                            },
                        )
                        .unwrap()
                    {
                        f.command(command);
                    }
                }
            } else {
                for command in input
                    .commands(
                        f.item,
                        Message {
                            id: KEY_DOWN,
                            wparam: 0x43,
                            point: Point { x: 120.0, y: 120.0 },
                            modifiers: Modifiers::default(),
                        },
                    )
                    .unwrap()
                {
                    f.command(command);
                }
            }
            hold.wait();
            // These assertions run with Raised still held, never via begin()/settle().
            assert_eq!(
                f.driver.engine.borrow().state.as_ref().unwrap().z_order(),
                before
            );
            let events = f.trace.draw_events.borrow();
            assert!(events.iter().any(|event|matches!(event,DrawEvent::Window(WindowOp::Focus(item)) if *item == f.item)
            || matches!(event,DrawEvent::Window(WindowOp::BeginMemo {edit,..}) if edit.item == f.item)));
            drop(events);
            let band = if topmost {
                PairAfter::Topmost
            } else {
                PairAfter::Top
            };
            let ops = f.trace.pair_ops.borrow();
            assert!(!ops.is_empty());
            for (part, after) in ops.iter() {
                assert!(
                    !matches!(after,PairAfter::Window(Part::Image(item)) if *item == upper),
                    "no stale z restore after foreground"
                );
                match part {
                    Part::Memo(item) => {
                        assert_eq!(*item, f.item);
                        assert_eq!(*after, band);
                    }
                    Part::Image(item) => {
                        assert_eq!(*item, f.item);
                        assert!(*after == band || *after == PairAfter::Window(Part::Memo(f.item)));
                    }
                }
            }
            drop(ops);
            drop(hold);
            f.settle();
            assert_eq!(
                f.driver
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .unwrap()
                    .z_order()
                    .last(),
                Some(&f.item)
            );
        }
    }
}

#[test]
fn outside_commit_consumes_left_right_and_middle_releases_across_items_then_accepts_next_click() {
    use crate::ref_board::item_input::{
        InputState, LEFT_DOWN, LEFT_UP, MIDDLE_DOWN, MIDDLE_UP, MOUSE_MOVE, Message, RIGHT_DOWN,
        RIGHT_UP,
    };
    for (down, up, button) in [
        (LEFT_DOWN, LEFT_UP, PointerButton::Left),
        (RIGHT_DOWN, RIGHT_UP, PointerButton::Right),
        (MIDDLE_DOWN, MIDDLE_UP, PointerButton::Middle),
    ] {
        let f = Fixture::new();
        f.command(Command::Duplicate(f.item));
        f.settle();
        let other = rows(&f, f.workspace)
            .into_iter()
            .find(|row| row.id != f.item)
            .unwrap();
        let window = ShownItem::from_row(&other).unwrap().window.rect;
        let point = Point {
            x: window.x + window.width / 2.0,
            y: window.y + window.height / 2.0,
        };
        begin(&f);
        *f.trace.memo_draft.borrow_mut() = "outside".into();
        let raises = f.trace.store_raise_requests.load(AtomicOrdering::SeqCst);
        let mut input = InputState::default();
        let send = |input: &mut InputState, item, id| {
            for command in input
                .commands(
                    item,
                    Message {
                        id,
                        wparam: 0,
                        point,
                        modifiers: Modifiers::default(),
                    },
                )
                .unwrap()
            {
                f.command(command);
            }
        };
        send(&mut input, other.id, down);
        assert_eq!(f.trace.memo_edit.get(), None);
        assert!(
            matches!(f.driver.engine.borrow().state.as_ref().unwrap().modal(),ModalState::Reject(memo::RejectModal::ConsumedClick(held)) if held.button == button)
        );
        send(&mut input, other.id, MOUSE_MOVE);
        send(&mut input, f.item, up); // Up may be delivered to another image.
        f.settle();
        assert_eq!(f.saved().memo, "outside");
        assert_eq!(f.gesture(), Gesture::Idle);
        assert!(f.trace.menu_owners.borrow().is_empty());
        assert_eq!(
            f.trace.store_raise_requests.load(AtomicOrdering::SeqCst),
            raises
        );
        assert_eq!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            &ModalState::None
        );
        send(&mut input, other.id, down);
        if button == PointerButton::Left {
            assert!(matches!(f.gesture(),Gesture::Moving(ref drag) if drag.item == other.id));
        }
        send(&mut input, other.id, up);
        f.settle();
        assert_eq!(
            f.trace.store_raise_requests.load(AtomicOrdering::SeqCst),
            raises + 1
        );
        assert_eq!(
            f.trace.menu_owners.borrow().len(),
            usize::from(button == PointerButton::Right)
        );
    }
}

struct MemoScreens(Monitor);
impl ScreenSource for MemoScreens {
    fn monitors(&mut self) -> Result<Vec<Monitor>, String> {
        Ok(vec![self.0.clone()])
    }
    fn cursor_monitor(&mut self) -> Result<Monitor, String> {
        Ok(self.0.clone())
    }
    fn cursor_position(&mut self) -> Result<Point, String> {
        Ok(Point {
            x: self.0.work_area().x,
            y: self.0.work_area().y,
        })
    }
}
#[test]
fn memo_editor_is_visible_at_bottom_narrow_and_mixed_dpi_starts_without_moving_saved_image_or_display_memo()
 {
    use crate::ref_board::item_input::{InputState, Message, RIGHT_DOWN, RIGHT_UP};
    for (monitor, x, y, scale) in [
        (
            Monitor {
                device: "work".into(),
                work_rect: [0, 0, 800, 600],
                dpi: 96,
            },
            200,
            560,
            1.0,
        ),
        (
            Monitor {
                device: "work".into(),
                work_rect: [0, 0, 800, 600],
                dpi: 96,
            },
            798,
            598,
            0.05,
        ),
        (
            Monitor {
                device: "mixed".into(),
                work_rect: [1200, 0, 1600, 600],
                dpi: 144,
            },
            1550,
            550,
            1.5,
        ),
        (
            Monitor {
                device: "short".into(),
                work_rect: [1200, 0, 1400, 40],
                dpi: 144,
            },
            1380,
            10,
            1.0,
        ),
    ] {
        let f = Fixture::with_placement_and_screens(
            Placement {
                x,
                y,
                scale,
                monitor_device: monitor.device.clone(),
                monitor_work_rect: monitor.work_rect,
                dpi: 96,
            },
            Box::new(MemoScreens(monitor.clone())),
        );
        save(&f, "visible memo");
        let saved = f.saved();
        let image = f.trace.windows.borrow()[0].window;
        let point = Point {
            x: image.rect.x + image.rect.width / 2.0,
            y: image.rect.y + image.rect.height / 2.0,
        };
        *f.trace.menu.borrow_mut() = Some(Box::new(|entries, _| {
            entries
                .iter()
                .find(|entry| matches!(menu_command(entries, entry.id), Some(Command::EditMemo(_))))
                .unwrap()
                .id
        }));
        let mut input = InputState::default();
        for id in [RIGHT_DOWN, RIGHT_UP] {
            for command in input
                .commands(
                    f.item,
                    Message {
                        id,
                        wparam: 0,
                        point,
                        modifiers: Modifiers::default(),
                    },
                )
                .unwrap()
            {
                f.command(command);
            }
        }
        let (edit, editor, resolved) = f.trace.memo_editor_rects.borrow().last().cloned().unwrap();
        assert_eq!(resolved, monitor);
        let work = monitor.work_area();
        assert!(editor.x >= work.x && editor.y >= work.y);
        assert!(
            editor.x + editor.width <= work.x + work.width
                && editor.y + editor.height <= work.y + work.height
        );
        assert_eq!(editor.width, image.rect.width.min(work.width));
        if monitor.work_rect[3] == 600 && scale >= 1.0 {
            assert!(
                editor.y < image.rect.y,
                "place editor above when below cannot fit"
            );
        }
        assert_eq!(f.shown().window, image);
        finish(&f, edit, None);
        let stored = f.saved();
        assert_eq!(stored.placement, saved.placement);
        assert_eq!(stored.view, saved.view);
        let display = f
            .trace
            .memo_presentations
            .borrow()
            .last()
            .cloned()
            .unwrap()
            .1;
        assert_eq!(
            (display.x, display.y, display.width),
            (
                image.rect.x,
                image.rect.y + image.rect.height,
                image.rect.width
            )
        );
    }
}

#[test]
fn consumed_click_capture_is_released_on_up_loss_external_hide_and_cleanup_without_reopening_menu()
{
    use crate::ref_board::item_input::{RIGHT_DOWN, RIGHT_UP};
    for exit in 0..7 {
        let f = Fixture::new();
        begin(&f);
        *f.trace.memo_draft.borrow_mut() = "kept".into();
        translated_pointer(&f, RIGHT_DOWN, Point { x: 120.0, y: 120.0 }, false);
        let token = f.token();
        assert!(matches!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            ModalState::Reject(memo::RejectModal::ConsumedClick(_))
        ));
        f.trace.effects.borrow_mut().clear();
        if exit == 3 {
            f.inject(Trigger::Release, move |driver| {
                assert!(driver.engine.try_borrow_mut().is_ok());
                // Model ReleaseCapture's synchronous WM_CAPTURECHANGED. It
                // must be collected, not inline-drive the borrowed host.
                driver.window_event(Event::CaptureLost { token });
            });
        }
        match exit {
            0 => translated_pointer(
                &f,
                RIGHT_UP,
                Point {
                    x: -1000.0,
                    y: -1000.0,
                },
                false,
            ),
            1 => f.driver.dispatch_event(Event::CaptureLost { token }),
            2 => f.driver.post_event(Event::ExternalCommand(Command::Hide)),
            3 => f.driver.cleanup(),
            4 => f
                .driver
                .post_event(Event::ExternalCommand(Command::RemoveItem(f.item))),
            5 => f
                .driver
                .post_event(Event::ExternalCommand(Command::Switch(f.other))),
            _ => f
                .driver
                .post_event(Event::ExternalCommand(Command::DeleteWorkspace(
                    f.workspace,
                ))),
        }
        f.driver.drive();
        f.settle();
        assert_eq!(
            f.driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .capture_token(),
            None
        );
        assert_eq!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            &ModalState::None
        );
        assert!(f.trace.effects.borrow().contains(&Effect::ReleaseCapture));
        if exit == 3 {
            assert_eq!(
                f.trace
                    .effects
                    .borrow()
                    .iter()
                    .filter(|effect| matches!(effect, Effect::ReleaseCapture))
                    .count(),
                1,
                "cleanup must execute mouse capture release exactly once before discarding work"
            );
        }
        assert!(f.trace.menu_owners.borrow().is_empty());
        let saved = rows(&f, f.workspace);
        if matches!(exit, 4 | 6) {
            assert!(saved.is_empty());
        } else {
            assert_eq!(saved[0].memo, "kept");
        }
        // Capture loss is not an UP. The later UP must still have no accepted
        // menu down, including when the modal/capture owner has been cleared.
        translated_pointer(&f, RIGHT_UP, Point { x: 120.0, y: 120.0 }, false);
        assert!(f.trace.menu_owners.borrow().is_empty());
        f.driver.dispatch_event(Event::CaptureLost { token });
        assert!(
            f.trace.menu_owners.borrow().is_empty(),
            "stale token is inert"
        );
    }
}

fn menu_mouse(f: &Fixture, item: ItemId, id: u32, point: Point) {
    use crate::ref_board::item_input::{InputState, Message};
    // Different HWNDs have different InputState instances; pairing belongs to
    // the board reducer, never a per-window native latch.
    for command in InputState::default()
        .commands(
            item,
            Message {
                id,
                wparam: 0,
                point,
                modifiers: Modifiers::default(),
            },
        )
        .unwrap()
    {
        f.command(command);
    }
}

#[test]
fn removed_item_owners_do_not_follow_reused_store_id_into_late_paste() {
    use crate::ref_board::item_input::{
        InputState, KEY_DOWN, MOUSE_MOVE, Message, RIGHT_DOWN, RIGHT_UP,
    };
    // All variants keep a real accepted paste alive across item retirement.
    // The ordinary press variant reproduces right Down -> Delete -> reused ID -> Up.
    for owner in 0..3 {
        let f = Fixture::new();
        let preparation = ExternalPreparation::install(&f);
        let read = delayed_read(&f);
        let request = read.completion.request.id;
        let origin = read.completion.request.origin;
        let original = f.saved();
        assert_eq!(rows(&f, f.workspace).len(), 1);
        assert!(
            rows(&f, f.other).is_empty(),
            "fixture item is the global maximum ID"
        );
        let point = Point { x: 140.0, y: 120.0 };
        let old_edit = if owner == 0 { None } else { Some(begin(&f)) };
        *f.trace.memo_draft.borrow_mut() = "old item draft".into();
        if owner != 1 {
            menu_mouse(&f, f.item, MOUSE_MOVE, point);
            menu_mouse(&f, f.item, RIGHT_DOWN, point);
        }
        let old_capture = f
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .capture_token();
        if owner == 0 {
            assert_eq!(
                f.driver
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .unwrap()
                    .pointer_presentation()
                    .0,
                Some(f.item)
            );
        } else if owner == 1 {
            assert_eq!(f.trace.memo_edit.get(), old_edit);
        } else {
            assert!(old_capture.is_some());
            assert!(matches!(
                f.driver.engine.borrow().state.as_ref().unwrap().modal(),
                ModalState::Reject(memo::RejectModal::ConsumedClick(click)) if click.item == f.item
            ));
        }
        if owner == 0 {
            // Use the same input translation and production driver as native Delete.
            for command in InputState::default()
                .commands(
                    f.item,
                    Message {
                        id: KEY_DOWN,
                        wparam: 0x2e,
                        point,
                        modifiers: Modifiers::default(),
                    },
                )
                .unwrap()
            {
                f.command(command);
            }
        } else {
            // User Delete is rejected during editing; external deletion cancels it.
            f.driver
                .post_event(Event::ExternalCommand(Command::RemoveItem(f.item)));
            f.driver.drive();
        }
        f.settle();
        assert!(rows(&f, f.workspace).is_empty());
        assert!(f.trace.windows.borrow().is_empty());
        assert_eq!(f.trace.memo_edit.get(), None);
        {
            let engine = f.driver.engine.borrow();
            let state = engine.state.as_ref().unwrap();
            assert_eq!(
                state.origin(),
                origin,
                "deletion does not change the board ticket"
            );
            assert_eq!(state.paste_request(), Some(request));
            assert_eq!(state.modal(), &ModalState::None);
            assert_eq!(state.capture_token(), None);
            assert_eq!(state.pointer_presentation(), (None, None));
        }

        read.finish(Ok(clipboard_dib()));
        f.driver.drive();
        preparation.wait(&f);
        let replacement = f.saved();
        assert_eq!(
            replacement.id, original.id,
            "real SQLite reused the deleted maximum ID"
        );
        assert_ne!(replacement.image_hash, original.image_hash);
        assert_eq!(replacement.memo, "");
        assert_eq!(f.trace.windows.borrow().len(), 1);
        assert_eq!(paste_request(&f), None);
        // Old edit/capture callbacks must not acquire the replacement's identity.
        if let Some(edit) = old_edit {
            f.driver.post_event(Event::MemoFinished {
                session: edit.session,
                text: Some("late old focus".into()),
            });
        }
        if let Some(token) = old_capture {
            f.driver.post_event(Event::CaptureLost { token });
        }
        f.driver.drive();
        let rect = f.shown().window.rect;
        let point = Point {
            x: rect.x + rect.width / 2.0,
            y: rect.y + rect.height / 2.0,
        };
        menu_mouse(&f, replacement.id, RIGHT_UP, point);
        f.settle();
        assert!(
            f.trace.menu_owners.borrow().is_empty(),
            "old UP cannot open the replacement's menu"
        );
        assert_eq!(f.saved().memo, "");
        assert_eq!(f.gesture(), Gesture::Idle);
        // No permanent suppression: the next complete click is independent.
        menu_mouse(&f, replacement.id, RIGHT_DOWN, point);
        menu_mouse(&f, replacement.id, RIGHT_UP, point);
        f.settle();
        assert!(
            matches!(f.trace.menu_owners.borrow().as_slice(), [MenuOwner::Item { item, .. }] if *item == replacement.id)
        );
    }
}

#[test]
fn removing_another_item_preserves_the_accepted_right_press() {
    use crate::ref_board::item_input::{RIGHT_DOWN, RIGHT_UP};
    let f = Fixture::new();
    f.command(Command::Duplicate(f.item));
    f.settle();
    let other = rows(&f, f.workspace)
        .into_iter()
        .find(|row| row.id != f.item)
        .unwrap()
        .id;
    let point = Point { x: 140.0, y: 120.0 };
    menu_mouse(&f, f.item, RIGHT_DOWN, point);
    f.driver
        .post_event(Event::ExternalCommand(Command::RemoveItem(other)));
    f.driver.drive();
    f.settle();
    assert_eq!(rows(&f, f.workspace).len(), 1);
    menu_mouse(&f, f.item, RIGHT_UP, point);
    f.settle();
    assert!(
        matches!(f.trace.menu_owners.borrow().as_slice(), [MenuOwner::Item { item, .. }] if *item == f.item)
    );
}

#[test]
fn unaccepted_right_release_stays_inert_after_capture_loss_and_rejected_two_button_chord() {
    use crate::ref_board::item_input::{LEFT_DOWN, LEFT_UP, RIGHT_DOWN, RIGHT_UP};
    for chord in [false, true] {
        let f = Fixture::new();
        f.command(Command::Duplicate(f.item));
        f.settle();
        let other = rows(&f, f.workspace)
            .into_iter()
            .find(|row| row.id != f.item)
            .unwrap()
            .id;
        begin(&f);
        *f.trace.memo_draft.borrow_mut() = "committed".into();
        let point = Point { x: 140.0, y: 120.0 };
        menu_mouse(
            &f,
            f.item,
            if chord { LEFT_DOWN } else { RIGHT_DOWN },
            point,
        );
        let token = f.token();
        if chord {
            menu_mouse(&f, f.item, RIGHT_DOWN, point); // rejected while left is held
            assert_eq!(f.token(), token);
            menu_mouse(&f, f.item, LEFT_UP, point);
        } else {
            f.driver.dispatch_event(Event::CaptureLost { token });
        }
        menu_mouse(&f, f.item, RIGHT_UP, point);
        f.settle();
        assert!(f.trace.menu_owners.borrow().is_empty());
        assert_eq!(f.saved().memo, "committed");
        assert_eq!(f.gesture(), Gesture::Idle);
        assert_eq!(
            f.driver
                .engine
                .borrow()
                .state
                .as_ref()
                .unwrap()
                .capture_token(),
            None
        );
        // The next accepted pair may be released over another image as before.
        menu_mouse(&f, f.item, RIGHT_DOWN, point);
        menu_mouse(&f, other, RIGHT_UP, Point { x: 164.0, y: 144.0 });
        f.settle();
        assert!(
            matches!(f.trace.menu_owners.borrow().as_slice(),[MenuOwner::Item {item,..}] if *item == other)
        );
    }
}

#[test]
fn missing_right_up_is_replaced_by_next_down_and_a_rejected_down_cannot_reuse_old_acceptance() {
    use crate::ref_board::item_input::{RIGHT_DOWN, RIGHT_UP};
    for route in 0..3 {
        let f = Fixture::new();
        f.command(Command::Duplicate(f.item));
        f.settle();
        let other = rows(&f, f.workspace)
            .into_iter()
            .find(|row| row.id != f.item)
            .unwrap()
            .id;
        let point = Point { x: 140.0, y: 120.0 };
        if route == 1 {
            begin(&f);
        }
        menu_mouse(&f, f.item, RIGHT_DOWN, point); // deliberately no corresponding UP
        if route == 2 {
            f.command(Command::StartCrop(other));
            f.settle();
            menu_mouse(&f, f.item, RIGHT_DOWN, point); // not the crop editor: rejected
            f.command(Command::CancelGesture);
            menu_mouse(&f, other, RIGHT_UP, Point { x: 164.0, y: 144.0 });
            assert!(f.trace.menu_owners.borrow().is_empty());
        }
        menu_mouse(&f, other, RIGHT_DOWN, Point { x: 164.0, y: 144.0 });
        menu_mouse(&f, f.item, RIGHT_UP, point);
        f.settle();
        assert!(
            matches!(f.trace.menu_owners.borrow().as_slice(),[MenuOwner::Item {item,..}] if *item == f.item)
        );
        assert_eq!(
            f.driver.engine.borrow().state.as_ref().unwrap().modal(),
            &ModalState::None
        );
    }
}

#[test]
fn stopped_right_down_up_keeps_copy_menu_and_release_target_without_raise_or_mutation_notice() {
    use crate::ref_board::item_input::{RIGHT_DOWN, RIGHT_UP};
    for stopped_before_down in [false, true] {
        let f = Fixture::new();
        f.command(Command::Duplicate(f.item));
        f.settle();
        let other = rows(&f, f.workspace)
            .into_iter()
            .find(|row| row.id != f.item)
            .unwrap()
            .id;
        f.command(Command::SetView {
            item: other,
            view: ItemView {
                flip_h: true,
                ..Default::default()
            },
        });
        f.settle();
        let target = f
            .driver
            .engine
            .borrow()
            .state
            .as_ref()
            .unwrap()
            .shown_items()
            .iter()
            .find(|item| item.id == other)
            .unwrap()
            .clone();
        let raises = f.trace.store_raise_requests.load(AtomicOrdering::SeqCst);
        if stopped_before_down {
            f.driver.dispatch_event(Event::ChangesStopped);
        }
        menu_mouse(&f, f.item, RIGHT_DOWN, Point { x: 140.0, y: 120.0 });
        if !stopped_before_down {
            f.driver.dispatch_event(Event::ChangesStopped);
        }
        f.driver.service.drain_notifications();
        *f.trace.menu.borrow_mut() = Some(Box::new(move |entries, _| {
            assert_eq!(menu_command(entries, 8), Some(Command::CopyItem(other)));
            for id in [1, 2, 3, 4, 5, 6, 7, 9, 13, 14] {
                assert_eq!(menu_command(entries, id), None);
            }
            8
        }));
        menu_mouse(&f, other, RIGHT_UP, Point { x: 164.0, y: 144.0 });
        f.settle();
        assert_eq!(f.trace.copies.borrow().len(), 1);
        assert_eq!(f.trace.copies.borrow()[0].0, target.image_hash);
        assert_eq!(f.trace.copies.borrow()[0].1, target.view);
        assert_eq!(
            f.trace.store_raise_requests.load(AtomicOrdering::SeqCst),
            raises + usize::from(!stopped_before_down)
        );
        assert!(f.driver.service.drain_notifications().is_empty());
        assert!(
            matches!(f.trace.menu_owners.borrow().as_slice(),[MenuOwner::Item {item,..}] if *item == other)
        );
    }
}
