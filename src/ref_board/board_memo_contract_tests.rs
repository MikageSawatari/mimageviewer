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
    let effects = f.trace.effects.borrow();
    let raise = effects
        .iter()
        .position(|e| matches!(e, Effect::RaiseItem { .. }))
        .unwrap();
    let create = effects
        .iter()
        .position(|e| matches!(e, Effect::BeginMemoEdit { .. }))
        .unwrap();
    assert!(raise < create);
    drop(effects);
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
                f.down(Point { x: 120.0, y: 120.0 });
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
    *f.trace.menu.borrow_mut() = Some(Box::new(move |entries, driver| {
        read.finish(Ok(clipboard_dib()));
        driver.drive();
        assert!(
            matches!(driver.engine.borrow().state.as_ref().unwrap().modal(),ModalState::Open { deferred,.. } if !deferred.is_empty())
        );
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
