use super::*;
use crate::conceal::ConcealTool;
use crate::keymap::{KeyContext, KeyTrigger};

type Apply = fn(&mut App, &egui::Context, usize, KeyAction) -> EditActionBodyOutcome;
type Handle = fn(&mut App, &egui::Context, usize) -> FsKeyAction;

fn input(app: &mut App, handle: Handle, keys: &[(egui::Key, egui::Modifiers)]) {
    input_checked(app, handle, keys, |_| {});
}

fn input_checked(
    app: &mut App,
    handle: Handle,
    keys: &[(egui::Key, egui::Modifiers)],
    check: impl FnOnce(&egui::Context),
) {
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput {
        focused: true,
        events: keys
            .iter()
            .map(|&(key, modifiers)| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            })
            .collect(),
        ..Default::default()
    });
    app.keyboard_owner_for_pass(&ctx);
    handle(app, &ctx, 0);
    check(&ctx);
    ctx.end_pass().drop_without_applying_deltas();
}

fn coverage(context: KeyContext, apply: Apply, source: &str, method: &str, deferred: &[KeyAction]) {
    let _guard = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let body = source
        .split(&format!("pub(crate) fn {method}("))
        .nth(1)
        .unwrap()
        .split("pub(crate) fn handle_")
        .next()
        .unwrap();
    let mut app = crate::app::setup_app_for_test();
    for &action in KeyAction::all() {
        let expected = action.context() == context && action.trigger() == KeyTrigger::Press
            || context == KeyContext::SnsSplit && action == KeyAction::FsExport;
        if deferred.contains(&action) {
            // Check the dispatch arm only: never execute inpaint/export, mode-exit
            // persistence, or preset loading as part of the coverage inventory.
            assert!(expected);
            assert!(
                body.contains(&format!("KeyAction::{action:?} =>")),
                "{action:?}"
            );
            continue;
        }
        assert_eq!(
            apply(&mut app, &ctx, 0, action) != EditActionBodyOutcome::NotForScreen,
            expected,
            "{context:?}: {action:?}"
        );
    }
}

#[test]
fn edit_action_body_1212_erase_press_inventory() {
    coverage(
        KeyContext::Erase,
        App::apply_erase_key_action,
        include_str!("ui_erase.rs"),
        "apply_erase_key_action",
        &[KeyAction::EraseConfirm],
    );
}

#[test]
fn edit_action_body_1212_conceal_press_inventory() {
    coverage(
        KeyContext::Conceal,
        App::apply_conceal_key_action,
        include_str!("ui_conceal.rs"),
        "apply_conceal_key_action",
        &[
            KeyAction::ConcealExit,
            KeyAction::ConcealPreset1,
            KeyAction::ConcealPreset2,
            KeyAction::ConcealPreset3,
            KeyAction::ConcealPreset4,
        ],
    );
}

#[test]
fn edit_action_body_1212_crop_press_inventory() {
    coverage(
        KeyContext::Crop,
        App::apply_crop_key_action,
        include_str!("ui_crop.rs"),
        "apply_crop_key_action",
        &[KeyAction::CropExecute],
    );
}

#[test]
fn edit_action_body_1212_sns_split_press_inventory() {
    coverage(
        KeyContext::SnsSplit,
        App::apply_sns_split_key_action,
        include_str!("ui_sns_split.rs"),
        "apply_sns_split_key_action",
        &[KeyAction::SnsSplitExecute, KeyAction::FsExport],
    );
}

#[test]
fn edit_action_body_1212_text_press_inventory() {
    coverage(
        KeyContext::Text,
        App::apply_text_key_action,
        include_str!("ui_text.rs"),
        "apply_text_key_action",
        &[KeyAction::TextConfirm],
    );
}

fn handle(conceal: bool) -> Handle {
    if conceal {
        App::handle_conceal_keys
    } else {
        App::handle_erase_keys
    }
}

fn prepare(app: &mut App, conceal: bool, points: usize) {
    let polygon = vec![(1.0, 1.0), (6.0, 1.0), (6.0, 6.0)];
    if conceal {
        app.conceal_mode = true;
        app.conceal_tool = ConcealTool::Polygon;
        app.conceal_mask_size = [8, 8];
        app.conceal_mask = Some(vec![false; 64]);
        app.conceal_paint_mode = false;
        app.conceal_lasso_points = polygon[..points].to_vec();
    } else {
        app.erase_mode = true;
        app.erase_tool = EraseTool::Polygon;
        app.erase_mask_size = [8, 8];
        app.erase_mask = Some(vec![false; 64]);
        app.erase_paint_mode = false;
        app.erase_lasso_points = polygon[..points].to_vec();
    }
}

fn paint(app: &App, conceal: bool) -> bool {
    if conceal {
        app.conceal_paint_mode
    } else {
        app.erase_paint_mode
    }
}

fn points(app: &App, conceal: bool) -> usize {
    if conceal {
        app.conceal_lasso_points.len()
    } else {
        app.erase_lasso_points.len()
    }
}

#[test]
fn edit_action_body_1212_polygon_confirm_and_vertex_undo_end_only_when_completed() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        for count in [0, 2, 3] {
            let mut app = crate::app::setup_app_for_test();
            prepare(&mut app, conceal, count);
            let revision = app.book_append_undo_revision;
            input(
                &mut app,
                handle(conceal),
                &[
                    (egui::Key::Enter, egui::Modifiers::NONE),
                    (egui::Key::D, egui::Modifiers::NONE),
                ],
            );
            assert_eq!(paint(&app, conceal), count < 3);
            assert_eq!(points(&app, conceal), if count == 3 { 0 } else { count });
            // Polygon painting owns mutation admission; dispatch adds none.
            assert_eq!(
                app.book_append_undo_revision - revision,
                u64::from(count == 3)
            );
        }
        for count in [0, 2] {
            let mut app = crate::app::setup_app_for_test();
            prepare(&mut app, conceal, count);
            let revision = app.book_append_undo_revision;
            input(
                &mut app,
                handle(conceal),
                &[
                    (egui::Key::Z, egui::Modifiers::CTRL),
                    (egui::Key::D, egui::Modifiers::NONE),
                ],
            );
            assert_eq!(paint(&app, conceal), count == 0);
            assert_eq!(points(&app, conceal), count.saturating_sub(1));
            assert_eq!(
                app.book_append_undo_revision - revision,
                u64::from(count > 0)
            );
        }
    }
}

fn shape() -> Shape {
    Shape::Rect {
        op: ShapeOp::Add,
        center: (3.0, 3.0),
        half_w: 1.0,
        half_h: 1.0,
        rotation_rad: 0.0,
    }
}

#[test]
fn edit_action_body_1212_delete_continues_and_admits_once() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        for selected in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            prepare(&mut app, conceal, 0);
            if conceal {
                app.conceal_shapes = vec![shape()];
                app.conceal_selected_shape = selected.then_some(0);
            } else {
                app.erase_shapes = vec![shape()];
                app.erase_selected_shape = selected.then_some(0);
            }
            let revision = app.book_append_undo_revision;
            input(
                &mut app,
                handle(conceal),
                &[
                    (egui::Key::Delete, egui::Modifiers::NONE),
                    (egui::Key::D, egui::Modifiers::NONE),
                ],
            );
            assert!(paint(&app, conceal));
            assert_eq!(
                if conceal {
                    app.conceal_shapes.len()
                } else {
                    app.erase_shapes.len()
                },
                usize::from(!selected)
            );
            assert_eq!(
                app.book_append_undo_revision - revision,
                u64::from(selected)
            );
        }
    }
}

#[test]
fn edit_action_body_1212_tools_keep_sequential_erase_and_last_only_conceal() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        prepare(&mut app, conceal, 2);
        // The last tool equals the current tool. Conceal must keep the draft;
        // erase passes through Brush first and cancels it.
        input(
            &mut app,
            handle(conceal),
            &[
                (egui::Key::B, egui::Modifiers::NONE),
                (egui::Key::P, egui::Modifiers::NONE),
            ],
        );
        assert_eq!(points(&app, conceal), if conceal { 2 } else { 0 });
    }
}

#[test]
fn edit_action_body_1212_paint_then_erase_in_same_pass_keeps_erase() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        prepare(&mut app, conceal, 0);
        input(
            &mut app,
            handle(conceal),
            &[
                (egui::Key::F, egui::Modifiers::NONE),
                (egui::Key::D, egui::Modifiers::NONE),
            ],
        );
        assert!(!paint(&app, conceal));
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "[消去モード]");
    }
}

#[test]
fn edit_action_body_1212_mask_detect_blocks_handlers_without_consuming() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        prepare(&mut app, conceal, 2);
        app.mask_detect.context.dialog = Some(if conceal {
            crate::app::MaskDetectTool::Conceal
        } else {
            crate::app::MaskDetectTool::Erase
        });
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        });
        let revision = app.book_append_undo_revision;
        handle(conceal)(&mut app, &ctx, 0);
        assert!(ctx.input(|i| i.key_pressed(egui::Key::Z)));
        assert_eq!(points(&app, conceal), 2);
        assert_eq!(app.book_append_undo_revision, revision);
        ctx.end_pass().drop_without_applying_deltas();
    }
}

#[test]
fn edit_action_body_1212_redo_then_undo_both_execute_and_continue() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        prepare(&mut app, conceal, 0);
        if conceal {
            app.push_conceal_undo();
            app.conceal_mask.as_mut().unwrap()[0] = true;
            app.push_conceal_undo();
            app.conceal_mask.as_mut().unwrap()[1] = true;
            assert!(app.undo_conceal());
        } else {
            app.push_undo_snapshot();
            app.erase_mask.as_mut().unwrap()[0] = true;
            app.push_undo_snapshot();
            app.erase_mask.as_mut().unwrap()[1] = true;
            assert!(app.undo_erase());
        }
        let revision = app.book_append_undo_revision;
        input(
            &mut app,
            handle(conceal),
            &[
                (egui::Key::Z, egui::Modifiers::CTRL),
                (egui::Key::Y, egui::Modifiers::CTRL),
                (egui::Key::D, egui::Modifiers::NONE),
            ],
        );
        let mask = if conceal {
            &app.conceal_mask
        } else {
            &app.erase_mask
        };
        assert_eq!(&mask.as_ref().unwrap()[..2], &[true, false]);
        assert!(paint(&app, conceal));
        assert_eq!(app.book_append_undo_revision - revision, 2);
    }
}

// This fixture holds only a completion receiver. It never launches a book worker.
fn refuse_mutations(
    app: &mut App,
    root: &std::path::Path,
) -> mpsc::Sender<Result<crate::books::BookOpResult, String>> {
    use crate::book_append_undo::{AppendReceiptBuilder, BookAppendUndoReceipt};
    let folder = root.join("receipt");
    std::fs::create_dir_all(&folder).unwrap();
    let mut builder = AppendReceiptBuilder::begin(root, &folder, "receipt".into()).unwrap();
    let path = folder.join("page.png");
    std::fs::write(&path, b"disposable fixture").unwrap();
    builder.record(&path).unwrap();
    let receipt = BookAppendUndoReceipt {
        files: builder.finish().unwrap(),
        operation_id: 1,
        source_context: crate::app::ViewerContextId::for_test(1),
        accepted_revision: app.book_append_undo_revision,
    };
    let (tx, rx) = mpsc::channel();
    app.book_op_pending = Some(crate::books::BookOpPending {
        rx,
        shelf_scope: None,
        intent: crate::books::BookOpIntent::UndoAppend { receipt },
    });
    tx
}

#[test]
fn edit_action_body_1212_rejected_vertex_undo_and_delete_stop_before_tools() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        for delete in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            prepare(&mut app, conceal, if delete { 0 } else { 2 });
            if conceal {
                app.conceal_shapes = vec![shape()];
                app.conceal_selected_shape = Some(0);
            } else {
                app.erase_shapes = vec![shape()];
                app.erase_selected_shape = Some(0);
            }
            let root = app.tmp.path().to_path_buf();
            let _tx = refuse_mutations(&mut app, &root);
            let revision = app.book_append_undo_revision;
            input_checked(
                &mut app,
                handle(conceal),
                &[
                    if delete {
                        (egui::Key::Delete, egui::Modifiers::NONE)
                    } else {
                        (egui::Key::Z, egui::Modifiers::CTRL)
                    },
                    (egui::Key::D, egui::Modifiers::NONE),
                ],
                |ctx| {
                    assert!(!ctx.input(|i| i.key_pressed(if delete {
                        egui::Key::Delete
                    } else {
                        egui::Key::Z
                    })));
                    assert!(ctx.input(|i| i.key_pressed(egui::Key::D)));
                },
            );
            assert!(!paint(&app, conceal));
            assert_eq!(points(&app, conceal), if delete { 0 } else { 2 });
            assert_eq!(
                if conceal {
                    app.conceal_shapes.len()
                } else {
                    app.erase_shapes.len()
                },
                1
            );
            assert_eq!(app.book_append_undo_revision, revision);
        }
    }
}

#[test]
fn edit_action_body_1212_redo_precedes_polygon_vertex_undo() {
    let _guard = crate::key_input::lock_test_input();
    for conceal in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        prepare(&mut app, conceal, 2);
        input(
            &mut app,
            handle(conceal),
            &[
                (egui::Key::Z, egui::Modifiers::CTRL),
                (egui::Key::Y, egui::Modifiers::CTRL),
                (egui::Key::D, egui::Modifiers::NONE),
            ],
        );
        assert_eq!(points(&app, conceal), 1);
        assert!(!paint(&app, conceal));
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "[頂点を戻す]");
    }
}

#[test]
fn edit_action_body_1212_structural_block_leaves_all_five_handlers_input_untouched() {
    let _guard = crate::key_input::lock_test_input();
    for (index, handler, key, modifiers) in [
        (
            0,
            App::handle_erase_keys as Handle,
            egui::Key::D,
            egui::Modifiers::NONE,
        ),
        (
            1,
            App::handle_conceal_keys as Handle,
            egui::Key::D,
            egui::Modifiers::NONE,
        ),
        (
            2,
            App::handle_export_crop_keys as Handle,
            egui::Key::E,
            egui::Modifiers::CTRL,
        ),
        (
            3,
            App::handle_sns_split_keys as Handle,
            egui::Key::F16,
            egui::Modifiers::NONE,
        ),
        (
            4,
            App::handle_text_keys as Handle,
            egui::Key::T,
            egui::Modifiers::CTRL,
        ),
    ] {
        for blocked in [true, false] {
            let mut app = crate::app::setup_app_for_test();
            if index == 3 {
                app.keymap =
                    crate::keymap::Keymap::from_ini_str("[SnsSplit]\nSnsSplitExecute = F16\n");
            }
            let _tx = blocked.then(|| app.hold_book_structure_for_test());
            let revision = app.book_append_undo_revision;
            input_checked(&mut app, handler, &[(key, modifiers)], |ctx| {
                assert_eq!(
                    ctx.input(|i| i.key_pressed(key)),
                    blocked,
                    "handler {index}, blocked={blocked}"
                );
            });
            assert_eq!(app.book_append_undo_revision, revision);
        }
    }
}

#[test]
fn edit_action_body_1212_text_undo_wins_over_redo_and_stops_before_delete() {
    let _guard = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::Image(
        app.tmp.path().join("memory-only.png"),
    )];
    app.fullscreen_idx = Some(0);
    app.text_mode = true;
    let key = app.page_path_key(0).unwrap();
    let object = comic_core::AnnotationObject::new_text(1, (8.0, 8.0), Default::default());
    app.comic_undo_key = Some(key.clone());
    app.comic_undo_baseline = vec![object.clone()];
    app.comic_docs.insert(key.clone(), vec![object.clone()]);
    app.comic_undo_stack.push(Vec::new());
    app.comic_redo_stack.push(vec![object.clone(), object]);
    app.text_selected = Some(1);
    let revision = app.book_append_undo_revision;
    input(
        &mut app,
        App::handle_text_keys,
        &[
            (egui::Key::Y, egui::Modifiers::CTRL),
            (egui::Key::Z, egui::Modifiers::CTRL),
            (egui::Key::Delete, egui::Modifiers::NONE),
        ],
    );
    assert!(app.comic_docs[&key].is_empty());
    assert_eq!(app.comic_redo_stack.len(), 2);
    assert_eq!(app.book_append_undo_revision - revision, 1);
}
