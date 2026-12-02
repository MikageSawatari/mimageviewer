//! §1.974: app-level coverage; test numbers refer to align-all-undo-974-plan §6.
use super::*;
use crate::adjustment::AdjustParams;
use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
use crate::undo_stack::{AdjustUndoScope, AdjustmentChange, UndoEntry};
use std::sync::{Arc, atomic::AtomicBool, mpsc};

#[derive(Clone, Copy, Debug)]
enum Operation {
    Clear,
    Apply,
}

fn params(brightness: f32) -> AdjustParams {
    AdjustParams {
        brightness,
        ..Default::default()
    }
}

fn pages(count: usize) -> AppTestEnv {
    let mut app = setup_app();
    let root = app.tmp.path().join("align-all-pages");
    std::fs::create_dir_all(&root).unwrap();
    app.items = (0..count)
        .map(|idx| {
            let path = root.join(format!("p{idx:05}.jpg"));
            std::fs::write(&path, b"not decoded by these tests").unwrap();
            GridItem::Image(path)
        })
        .collect();
    app.current_folder = Some(root);
    app.thumbnails = vec![ThumbnailState::Pending; count];
    app.image_metas = vec![None; count];
    app.visible_indices = (0..count).collect();
    app.settings.sidecar_backup_enabled = true;
    app
}

fn run(app: &mut App, operation: Operation) -> AlignAllOutcome {
    let outcome = match operation {
        Operation::Clear => {
            app.capture_adjust_full("clear all".into(), |app| app.clear_all_page_params())
                .outcome
        }
        Operation::Apply => {
            app.capture_adjust_full("apply all".into(), |app| {
                app.apply_params_to_all_pages(params(20.0))
            })
            .outcome
        }
    };
    app.show_align_all_completion(
        outcome,
        match operation {
            Operation::Clear => "全画像を標準に揃える",
            Operation::Apply => "全画像をこのページに揃える",
        },
    );
    outcome
}

fn seed_store(app: &App, idx: usize, value: &AdjustParams) {
    app.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(&app.page_path_key(idx).unwrap(), value)
        .unwrap();
}

fn stored(app: &App, idx: usize) -> Option<AdjustParams> {
    app.adjustment_db
        .as_ref()
        .unwrap()
        .get_page_params(&app.page_path_key(idx).unwrap())
}

fn changes(app: &App) -> &[AdjustmentChange] {
    let UndoEntry::Adjustment { changes, .. } = app.meta_undo.peek_undo().expect("one undo entry")
    else {
        panic!("expected adjustment undo");
    };
    changes
}

fn assert_unique_key_changes(app: &App, expected: usize) {
    assert_eq!(app.meta_undo.undo_len(), 1);
    let changes = changes(app);
    assert_eq!(changes.len(), expected);
    let keys: std::collections::HashSet<_> = changes
        .iter()
        .map(|change| {
            let AdjustUndoScope::PageKey(target) = &change.scope else {
                panic!("all image changes must be key based");
            };
            target.page_key.as_str()
        })
        .collect();
    assert_eq!(keys.len(), expected, "a key must appear only once");
}

fn sidecars(app: &App) -> serde_json::Value {
    serde_json::to_value(
        app.sidecars
            .iter()
            .map(|(folder, sidecar)| {
                (
                    folder.to_string_lossy().into_owned(),
                    serde_json::to_value(sidecar.items()).unwrap(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>(),
    )
    .unwrap()
}

fn sidecar_adjust(app: &App, idx: usize) -> Option<AdjustParams> {
    let folder = app.sidecar_folder(idx).unwrap();
    let rel = app.sidecar_relative_key(idx).unwrap();
    app.sidecars
        .get(&folder)
        .and_then(|sc| sc.items().get(&rel))
        .and_then(|entry| entry.adjust.clone())
}

fn assert_book_has_no_sidecar(app: &App, idx: usize) {
    assert!(app.idx_is_compiled_book_page(idx));
    assert!(
        app.page_adjustment_target_for_idx(idx)
            .unwrap()
            .sidecar_coords
            .is_none()
    );
    let folder = app.sidecar_folder(idx).unwrap();
    assert!(
        !app.sidecars.contains_key(&folder),
        "book must not load or dirty a sidecar"
    );
    assert!(
        !folder.join(crate::sidecar::SIDECAR_FILENAME).exists(),
        "book must not create a sidecar file"
    );
}

fn connection() -> rusqlite::Connection {
    rusqlite::Connection::open(crate::adjustment_db::AdjustmentDb::db_path()).unwrap()
}

// 1: rebuilding a virtual list has not projected its durable rows yet.
#[test]
fn align_all_undo_974_01_clear_restores_store_only_rows() {
    let mut app = pages(2);
    seed_store(&app, 0, &params(5.0));
    seed_store(&app, 1, &params(9.0));
    app.current_folder = Some(search_results_synthetic_path());
    assert!(app.adjustment_page_params.is_empty());
    assert_eq!(
        run(&mut app, Operation::Clear),
        AlignAllOutcome::Done { pages: 2 }
    );
    assert_eq!(stored(&app, 0), None);
    assert_eq!(stored(&app, 1), None);
    assert_unique_key_changes(&app, 2);
    app.apply_meta_undo();
    assert_eq!(app.effective_params(0), &params(5.0));
    assert_eq!(app.effective_params(1), &params(9.0));
    app.apply_meta_redo();
    assert_eq!(stored(&app, 0), None);
    assert_eq!(stored(&app, 1), None);
    assert_eq!(app.effective_params(0), &AdjustParams::default());
}

// 2: the memory-before None must never supersede the durable-before A.
#[test]
fn align_all_undo_974_02_apply_uses_store_before_and_ignores_equal_rows() {
    let mut app = pages(2);
    seed_store(&app, 0, &params(5.0));
    seed_store(&app, 1, &params(20.0));
    assert_eq!(
        run(&mut app, Operation::Apply),
        AlignAllOutcome::Done { pages: 2 }
    );
    assert_unique_key_changes(&app, 1);
    assert_eq!(changes(&app)[0].before, Some(params(5.0)));
    app.apply_meta_undo();
    assert_eq!(stored(&app, 0), Some(params(5.0)));
    assert_eq!(stored(&app, 1), Some(params(20.0)));
    assert_eq!(app.effective_params(1), &params(20.0));
    app.apply_meta_redo();
    assert_eq!(stored(&app, 0), Some(params(20.0)));
    assert_eq!(stored(&app, 1), Some(params(20.0)));
}

#[test]
fn align_all_undo_974_unchanged_store_keys_suppress_stale_memory_without_targets() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        app.items[1] = app.items[0].clone();
        if matches!(operation, Operation::Apply) {
            seed_store(&app, 0, &params(20.0));
        }
        // Both a stale value and a missing duplicate projection must be
        // suppressed by K even though the transaction has no changed values.
        app.adjustment_page_params.insert(0, params(5.0));
        app.capture_adjust_full("unchanged keys".into(), |app| {
            let result = match operation {
                Operation::Clear => app.clear_all_page_params(),
                Operation::Apply => app.apply_params_to_all_pages(params(20.0)),
            };
            assert_eq!(
                result.outcome,
                AlignAllOutcome::Done {
                    pages: if matches!(operation, Operation::Clear) {
                        0
                    } else {
                        1
                    }
                }
            );
            assert_eq!(result.store_changes.keys.len(), 1);
            assert!(
                result.store_changes.changes.is_empty(),
                "no restore targets for unchanged keys"
            );
            result
        });
        assert!(
            !app.meta_undo.can_undo(),
            "stale memory must not create history"
        );
        for idx in 0..2 {
            assert_eq!(
                app.effective_params(idx),
                &match operation {
                    Operation::Clear => AdjustParams::default(),
                    Operation::Apply => params(20.0),
                }
            );
        }
    }
}

#[test]
fn align_all_undo_974_only_changed_keys_get_first_index_restore_targets() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(3);
        app.items[1] = app.items[0].clone();
        seed_store(&app, 0, &params(5.0));
        if matches!(operation, Operation::Apply) {
            seed_store(&app, 2, &params(20.0));
        }
        app.adjustment_page_params.insert(2, params(9.0));
        let changed_key = app.page_path_key(0).unwrap();
        app.capture_adjust_full("changed keys".into(), |app| {
            let result = match operation {
                Operation::Clear => app.clear_all_page_params(),
                Operation::Apply => app.apply_params_to_all_pages(params(20.0)),
            };
            assert_eq!(
                result.outcome,
                AlignAllOutcome::Done {
                    pages: if matches!(operation, Operation::Clear) {
                        1
                    } else {
                        2
                    }
                }
            );
            assert_eq!(result.store_changes.keys.len(), 2);
            assert_eq!(result.store_changes.changes.len(), 1);
            let AdjustUndoScope::PageKey(target) = &result.store_changes.changes[0].scope else {
                panic!("expected key-based restore target");
            };
            assert_eq!(target.page_key, changed_key);
            assert!(matches!(target.idx_hint, PageIndexHint::At(0)));
            result
        });
        assert_unique_key_changes(&app, 1);
        app.apply_meta_undo();
        assert_eq!(app.effective_params(0), &params(5.0));
        assert_eq!(app.effective_params(1), &params(5.0));
        assert_eq!(
            app.effective_params(2),
            &match operation {
                Operation::Clear => AdjustParams::default(),
                Operation::Apply => params(20.0),
            }
        );
        app.apply_meta_redo();
        assert_eq!(
            stored(&app, 0),
            match operation {
                Operation::Clear => None,
                Operation::Apply => Some(params(20.0)),
            }
        );
    }
}

// 3: a complete physical-folder projection still has the same effective roundtrip.
#[test]
fn align_all_undo_974_03_complete_index_roundtrips_without_duplicate_records() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(3);
        for idx in 0..3 {
            app.set_page_params(idx, params(5.0 + idx as f32));
        }
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Done { pages: 3 });
        assert_unique_key_changes(&app, 3);
        app.apply_meta_undo();
        for idx in 0..3 {
            assert_eq!(app.effective_params(idx), &params(5.0 + idx as f32));
        }
        app.apply_meta_redo();
        for idx in 0..3 {
            assert_eq!(
                stored(&app, idx),
                match operation {
                    Operation::Clear => None,
                    Operation::Apply => Some(params(20.0)),
                }
            );
        }
    }
}

// 4: duplicate item slots share one durable key and one undo change.
#[test]
fn align_all_undo_974_04_duplicate_key_with_partial_projection_is_recorded_once() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        app.items[1] = app.items[0].clone();
        app.set_page_params(0, params(5.0));
        app.adjustment_page_params.remove(&1);
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Done { pages: 1 });
        assert_unique_key_changes(&app, 1);
        app.apply_meta_undo();
        assert_eq!(app.effective_params(0), &params(5.0));
        assert_eq!(app.effective_params(1), &params(5.0));
        assert_eq!(stored(&app, 0), Some(params(5.0)));
    }
}

// 5: projected and store-only keys belong to the same history entry.
#[test]
fn align_all_undo_974_05_mixed_projected_and_store_only_rows_undo_together() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        app.set_page_params(0, params(5.0));
        seed_store(&app, 1, &params(9.0));
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Done { pages: 2 });
        assert_unique_key_changes(&app, 2);
        app.apply_meta_undo();
        assert_eq!(app.effective_params(0), &params(5.0));
        assert_eq!(app.effective_params(1), &params(9.0));
        assert_eq!(stored(&app, 1), Some(params(9.0)));
    }
}

fn reject_writes(db: &rusqlite::Connection, operation: Operation) {
    let event = match operation {
        Operation::Clear => "DELETE",
        Operation::Apply => "UPDATE",
    };
    db.execute_batch(&format!(
        "CREATE TRIGGER reject_align_all BEFORE {event} ON page_params
        BEGIN SELECT RAISE(ABORT, 'injected align-all refusal'); END;"
    ))
    .unwrap();
}

// 6: persistence refusal retains the released memory-diff history contract.
#[test]
fn align_all_undo_974_06_refusal_records_memory_diff_not_uncommitted_store_diff() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        app.set_page_params(0, params(5.0));
        seed_store(&app, 1, &params(9.0));
        let old_sidecars = sidecars(&app);
        let db = connection();
        reject_writes(&db, operation);
        assert_eq!(run(&mut app, operation), AlignAllOutcome::PersistFailed);
        let entry = changes(&app);
        let first_key = app.page_path_key(0).unwrap();
        assert_eq!(entry.iter().find(|change| matches!(&change.scope, AdjustUndoScope::PageKey(t) if t.page_key == first_key)).unwrap().before, Some(params(5.0)));
        if matches!(operation, Operation::Apply) {
            let second_key = app.page_path_key(1).unwrap();
            assert_eq!(entry.iter().find(|change| matches!(&change.scope, AdjustUndoScope::PageKey(t) if t.page_key == second_key)).unwrap().before, None);
        } else {
            assert_eq!(entry.len(), 1);
        }
        assert_eq!(stored(&app, 0), Some(params(5.0)));
        assert_eq!(stored(&app, 1), Some(params(9.0)));
        assert_eq!(sidecars(&app), old_sidecars);
        db.execute_batch("DROP TRIGGER reject_align_all").unwrap();
        app.apply_meta_undo();
        assert_eq!(app.effective_params(0), &params(5.0));
    }
}

// 7: corrupt JSON is a refusal before any runtime/cache/mirror/publication mutation.
#[test]
fn align_all_undo_974_07_unreadable_row_rolls_back_and_preserves_runtime() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        app.set_page_params(0, params(5.0));
        app.set_page_params(1, params(9.0));
        let db = connection();
        let bad_key = app.page_path_key(1).unwrap();
        db.execute(
            "UPDATE page_params SET params_json = ?1 WHERE page_path = ?2",
            rusqlite::params!["{bad-json", bad_key],
        )
        .unwrap();
        app.adjustment_cache.insert(
            0,
            FsCacheEntry::RawPreview {
                preview: None,
                developed_dims: [1, 1],
                load_seq: 974,
            },
        );
        let old_index = app.adjustment_page_params.clone();
        let old_presence = app.adjusted_page_keys.clone();
        let old_sidecars = sidecars(&app);
        let old_refresh = app.pinned_adjustment_refresh_keys.clone();
        #[cfg(windows)]
        let sibling = {
            let items = app.items.clone();
            app.build_window_context_for_test(974007, |owner| {
                owner.items = items;
                owner.thumbnails = vec![ThumbnailState::Pending; 2];
                owner.adjustment_page_params.insert(0, params(77.0));
            })
        };
        let before_toasts = app.feedback_toasts_for_test.len();
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Unreadable);
        assert_eq!(app.adjustment_page_params, old_index);
        assert_eq!(app.adjusted_page_keys, old_presence);
        assert_eq!(sidecars(&app), old_sidecars);
        assert_eq!(app.pinned_adjustment_refresh_keys, old_refresh);
        assert!(matches!(
            app.adjustment_cache.get(&0),
            Some(FsCacheEntry::RawPreview { load_seq: 974, .. })
        ));
        assert_eq!(stored(&app, 0), Some(params(5.0)));
        let raw: String = db
            .query_row(
                "SELECT params_json FROM page_params WHERE page_path = ?1",
                [&bad_key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(raw, "{bad-json");
        assert!(!app.meta_undo.can_undo());
        let notifications = &app.feedback_toasts_for_test[before_toasts..];
        assert_eq!(notifications.len(), 1);
        assert_eq!(notifications[0].1, crate::feedback::FeedbackKind::Warning);
        assert_eq!(
            notifications[0].0,
            "保存されている補正の一部を読めないため、実行しませんでした"
        );
        #[cfg(windows)]
        app.with_viewer_context(sibling, |owner| {
            assert_eq!(owner.adjustment_page_params.get(&0), Some(&params(77.0)))
        })
        .unwrap();
    }
}

fn prepared(app: &App) -> page_edit_snapshot::StablePageEditProjection {
    page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &app.items,
        page_edit_snapshot::PageEditAvailability {
            adjustment: true,
            ..Default::default()
        },
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap()
}

fn delayed_projection(
    app: &mut App,
) -> mpsc::Sender<Result<Option<page_edit_snapshot::ReconcileReady>, String>> {
    let (sender, receiver) = mpsc::channel();
    let order = Arc::clone(&app.page_edit_snapshot.as_ref().unwrap().order);
    app.page_edit_reconcile_pending = Some(page_edit_snapshot::ReconcileStatus::Running(
        page_edit_snapshot::ReconcilePending {
            context_id: app.virtual_list_context_id(),
            items_generation: app.items_generation,
            page_edit_revision: app.page_edit_revision,
            order: Some(order),
            cancel: Arc::new(AtomicBool::new(false)),
            receiver,
            started_stamp: crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample(),
            retry_attempt: 0,
        },
    ));
    sender
}

fn match_pending_projection_revision(app: &mut App) {
    let context_id = app.virtual_list_context_id();
    let items_generation = app.items_generation;
    let revision = app.page_edit_revision;
    let order = Arc::clone(&app.page_edit_snapshot.as_ref().unwrap().order);
    let Some(page_edit_snapshot::ReconcileStatus::Running(pending)) =
        app.page_edit_reconcile_pending.as_mut()
    else {
        panic!("expected the queued projection request");
    };
    assert_eq!(pending.context_id, context_id);
    assert_eq!(pending.items_generation, items_generation);
    assert!(Arc::ptr_eq(pending.order.as_ref().unwrap(), &order));
    assert_ne!(
        pending.page_edit_revision, revision,
        "the edit advanced the revision"
    );
    // Isolate the stamp gate: all other acceptance conditions must match even
    // though the projection itself was read before the edit.
    pending.page_edit_revision = revision;
}

fn assert_fresh_projection_is_adopted(app: &mut App, expected: &AdjustParams) {
    let fresh = prepared(app);
    assert!(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(fresh.stamp));
    let fresh_order = Arc::clone(&fresh.snapshot.order);
    assert!(!Arc::ptr_eq(
        &app.page_edit_snapshot.as_ref().unwrap().order,
        &fresh_order,
    ));
    let sender = delayed_projection(app);
    sender
        .send(Ok(Some(page_edit_snapshot::ReconcileReady::Full(fresh))))
        .unwrap();
    app.poll_page_edit_reconciliation(&egui::Context::default());
    // Equal effective values alone would also pass if every result were
    // rejected. Installing this read's distinct order proves actual adoption.
    assert!(Arc::ptr_eq(
        &app.page_edit_snapshot.as_ref().unwrap().order,
        &fresh_order,
    ));
    assert!(app.page_edit_reconcile_pending.is_none());
    assert_eq!(app.effective_params(0), expected);
}

// 8: the channels fix read -> write/undo -> delivery, without timing or polling loops.
#[test]
fn align_all_undo_974_08_stale_projection_after_operation_and_after_undo_is_rejected() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(1);
        app.set_page_params(0, params(5.0));
        app.current_folder = Some(search_results_synthetic_path());
        let initial = prepared(&app);
        app.install_prepared_page_edits(initial);
        let before_write = prepared(&app);
        let sender = delayed_projection(&mut app);
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Done { pages: 1 });
        match_pending_projection_revision(&mut app);
        assert!(!crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(before_write.stamp));
        assert!(
            page_edit_snapshot::PageEditSnapshot::stable_projection(
                before_write.stamp,
                crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample(),
                before_write.snapshot.clone(),
                before_write.snapshot.project_order(),
            )
            .is_none(),
            "a read spanning the write is unstable too"
        );
        sender
            .send(Ok(Some(page_edit_snapshot::ReconcileReady::Full(
                before_write,
            ))))
            .unwrap();
        app.poll_page_edit_reconciliation(&egui::Context::default());
        let after_value = match operation {
            Operation::Clear => AdjustParams::default(),
            Operation::Apply => params(20.0),
        };
        assert_eq!(app.effective_params(0), &after_value);
        assert_fresh_projection_is_adopted(&mut app, &after_value);
        let before_undo = prepared(&app);
        let sender = delayed_projection(&mut app);
        app.apply_meta_undo();
        match_pending_projection_revision(&mut app);
        assert!(!crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(before_undo.stamp));
        assert!(
            page_edit_snapshot::PageEditSnapshot::stable_projection(
                before_undo.stamp,
                crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample(),
                before_undo.snapshot.clone(),
                before_undo.snapshot.project_order(),
            )
            .is_none(),
            "a read spanning Undo is unstable too"
        );
        sender
            .send(Ok(Some(page_edit_snapshot::ReconcileReady::Full(
                before_undo,
            ))))
            .unwrap();
        app.poll_page_edit_reconciliation(&egui::Context::default());
        assert_eq!(app.effective_params(0), &params(5.0));
        assert_eq!(stored(&app, 0), Some(params(5.0)));
        assert_fresh_projection_is_adopted(&mut app, &params(5.0));
    }
}

// 9: activate the real snapshot path before search-result hydration has accepted a read.
#[test]
fn align_all_undo_974_09_unprepared_search_snapshot_roundtrips_store_rows() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        seed_store(&app, 0, &params(5.0));
        seed_store(&app, 1, &params(9.0));
        let origin = app.current_folder.clone();
        app.current_folder = Some(search_results_synthetic_path());
        app.global_search.active = true;
        app.global_search.saved_folder = origin;
        assert!(app.page_edit_snapshot.is_none());
        app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::GlobalSearch {
            query: "align undo".into(),
        });
        assert!(app.snapshot.is_some());
        assert!(app.adjustment_page_params.is_empty());
        assert!(app.page_edit_snapshot.is_none());
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Done { pages: 2 });
        assert_unique_key_changes(&app, 2);
        app.apply_meta_undo();
        assert_eq!(app.effective_params(0), &params(5.0));
        assert_eq!(app.effective_params(1), &params(9.0));
        app.apply_meta_redo();
        assert_eq!(
            stored(&app, 0),
            match operation {
                Operation::Clear => None,
                Operation::Apply => Some(params(20.0)),
            }
        );
    }
}

// 10: history is shared, and keys resolve in the context executing Undo/Redo.
#[test]
#[cfg(windows)]
fn align_all_undo_974_10_reordered_other_context_undo_redo_publishes_same_keys() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        seed_store(&app, 0, &params(5.0));
        seed_store(&app, 1, &params(9.0));
        let items = app.items.iter().rev().cloned().collect();
        let sibling = app.build_window_context_for_test(974010, |owner| {
            owner.items = items;
            owner.thumbnails = vec![ThumbnailState::Pending; 2];
            owner.adjustment_page_params.insert(0, params(9.0));
            owner.adjustment_page_params.insert(1, params(5.0));
        });
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Done { pages: 2 });
        // Inspect the published bundle before Undo and without mount-time
        // reconciliation being able to supply the missing operation update.
        app.with_viewer_context_state(sibling, |owner| {
            for idx in 0..2 {
                assert_eq!(
                    owner.effective_params(idx),
                    &match operation {
                        Operation::Clear => AdjustParams::default(),
                        Operation::Apply => params(20.0),
                    }
                );
            }
        })
        .unwrap();
        app.with_owner_viewer_context(sibling, |owner| {
            owner.apply_meta_undo();
            assert_eq!(owner.effective_params(0), &params(9.0));
            assert_eq!(owner.effective_params(1), &params(5.0));
        })
        .unwrap();
        assert_eq!(app.effective_params(0), &params(5.0));
        assert_eq!(app.effective_params(1), &params(9.0));
        app.with_owner_viewer_context(sibling, |owner| {
            owner.items.swap(0, 1);
            owner.adjustment_page_params.clear();
            owner.apply_meta_redo();
            for idx in 0..2 {
                assert_eq!(
                    owner.effective_params(idx),
                    &match operation {
                        Operation::Clear => AdjustParams::default(),
                        Operation::Apply => params(20.0),
                    }
                );
            }
        })
        .unwrap();
        for idx in 0..2 {
            assert_eq!(
                app.effective_params(idx),
                &match operation {
                    Operation::Clear => AdjustParams::default(),
                    Operation::Apply => params(20.0),
                }
            );
        }
    }
}

// 11: successful align operations and key-based Undo both maintain the existing mirror.
#[test]
fn align_all_undo_974_11_sidecar_set_remove_and_undo_restore() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(2);
        app.set_page_params(0, params(5.0));
        app.set_page_params(1, params(9.0));
        app.adjustment_page_params.clear();
        assert_eq!(run(&mut app, operation), AlignAllOutcome::Done { pages: 2 });
        for idx in 0..2 {
            assert_eq!(
                sidecar_adjust(&app, idx),
                match operation {
                    Operation::Clear => None,
                    Operation::Apply => Some(params(20.0)),
                }
            );
        }
        app.apply_meta_undo();
        assert_eq!(sidecar_adjust(&app, 0), Some(params(5.0)));
        assert_eq!(sidecar_adjust(&app, 1), Some(params(9.0)));
        app.apply_meta_redo();
        assert_eq!(
            sidecar_adjust(&app, 0),
            match operation {
                Operation::Clear => None,
                Operation::Apply => Some(params(20.0)),
            }
        );
    }
}

// 12: these callers must not decode an old durable value; the poisoned row can be overwritten.
#[test]
fn align_all_undo_974_12_single_edit_and_slot_do_not_decode_store_before() {
    let mut app = pages(2);
    let db = connection();
    let before_toasts = app.feedback_toasts_for_test.len();
    for idx in 0..2 {
        db.execute(
            "INSERT INTO page_params(page_path, params_json) VALUES (?1, ?2)",
            rusqlite::params![app.page_path_key(idx).unwrap(), "{bad-json"],
        )
        .unwrap();
    }
    app.capture_adjust_full("single".into(), |app| app.set_page_params(0, params(5.0)));
    assert_eq!(stored(&app, 0), Some(params(5.0)));
    app.settings.preset_slots.slots[0] = Some(crate::adjustment::PresetSlot {
        name: "slot".into(),
        params: params(9.0),
    });
    app.checked.insert(1);
    app.capture_adjust_full("slot".into(), |app| app.apply_slot_to_grid_selection(0));
    assert_eq!(stored(&app, 1), Some(params(9.0)));
    assert!(
        app.feedback_toasts_for_test[before_toasts..]
            .iter()
            .all(|(_, kind)| *kind != crate::feedback::FeedbackKind::Warning)
    );
}

// 13: failure produces one warning, no Done outcome, and no sibling/mirror publication.
#[test]
fn align_all_undo_974_13_refusal_updates_runtime_but_not_sidecar_or_other_context() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(1);
        app.set_page_params(0, params(5.0));
        let old_sidecars = sidecars(&app);
        #[cfg(windows)]
        let sibling = {
            let items = app.items.clone();
            app.build_window_context_for_test(974013, |owner| {
                owner.items = items;
                owner.thumbnails = vec![ThumbnailState::Pending];
                owner.adjustment_page_params.insert(0, params(77.0));
            })
        };
        let db = connection();
        reject_writes(&db, operation);
        let before_toasts = app.feedback_toasts_for_test.len();
        assert_eq!(run(&mut app, operation), AlignAllOutcome::PersistFailed);
        assert_eq!(
            app.effective_params(0),
            &match operation {
                Operation::Clear => AdjustParams::default(),
                Operation::Apply => params(20.0),
            }
        );
        assert_eq!(stored(&app, 0), Some(params(5.0)));
        assert_eq!(sidecars(&app), old_sidecars);
        let notifications = &app.feedback_toasts_for_test[before_toasts..];
        assert_eq!(
            notifications.len(),
            1,
            "only the failure warning, no completion toast"
        );
        assert_eq!(notifications[0].1, crate::feedback::FeedbackKind::Warning);
        assert!(notifications[0].0.contains("injected align-all refusal"));
        #[cfg(windows)]
        app.with_viewer_context(sibling, |owner| {
            assert_eq!(owner.adjustment_page_params.get(&0), Some(&params(77.0)))
        })
        .unwrap();
    }
}

// Supplemental: the external-target wrapper must retain a mounted memory change
// when the write is refused, even if a DB fallback still returns the old value.
#[test]
fn align_all_undo_974_external_target_refusal_records_mounted_memory_before_and_after() {
    for operation in [Operation::Clear, Operation::Apply] {
        let mut app = pages(1);
        app.set_page_params(0, params(5.0));
        let target = app.page_adjustment_target_for_idx(0).unwrap();
        let expected_key = target.page_key.clone();
        let old_sidecars = sidecars(&app);
        let db = connection();
        reject_writes(&db, operation);
        app.capture_adjust_full_for_target(target, "refused mounted target".into(), |app| {
            match operation {
                Operation::Clear => app.clear_page_params(0),
                Operation::Apply => app.set_page_params(0, params(20.0)),
            }
        });
        assert_unique_key_changes(&app, 1);
        let change = &changes(&app)[0];
        assert!(
            matches!(&change.scope, AdjustUndoScope::PageKey(target) if target.page_key == expected_key)
        );
        assert_eq!(change.before, Some(params(5.0)));
        let expected_after = match operation {
            Operation::Clear => None,
            Operation::Apply => Some(params(20.0)),
        };
        assert_eq!(change.after, expected_after);
        assert_eq!(app.adjustment_page_params.get(&0), expected_after.as_ref());
        assert_eq!(stored(&app, 0), Some(params(5.0)));
        assert_eq!(sidecars(&app), old_sidecars);
        db.execute_batch("DROP TRIGGER reject_align_all").unwrap();
        app.apply_meta_undo();
        assert_eq!(app.adjustment_page_params.get(&0), Some(&params(5.0)));
        assert_eq!(stored(&app, 0), Some(params(5.0)));
    }
}

// adjust-records §8 tests 11/13.
#[test]
fn adjust_records953_11_align_counts_durable_rows_and_empty_targets() {
    let mut app = pages(2);
    assert_eq!(
        run(&mut app, Operation::Clear),
        AlignAllOutcome::Done { pages: 0 }
    );
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "個別設定のある画像はありません"
    );
    seed_store(&app, 1, &params(9.0));
    assert!(app.adjustment_page_params.is_empty());
    assert_eq!(
        run(&mut app, Operation::Clear),
        AlignAllOutcome::Done { pages: 1 }
    );
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "全画像を標準に揃えました（1 枚の個別設定を解除）"
    );
    assert_eq!(
        run(&mut app, Operation::Apply),
        AlignAllOutcome::Done { pages: 2 }
    );
    assert_eq!(
        app.fs_feedback_toast.as_ref().unwrap().0,
        "全画像をこのページに揃える（2 枚）"
    );
    // Identical SETs still write two rows; count is independent of Undo differences.
    assert_eq!(
        run(&mut app, Operation::Apply),
        AlignAllOutcome::Done { pages: 2 }
    );
    app.items.clear();
    for operation in [Operation::Clear, Operation::Apply] {
        assert_eq!(run(&mut app, operation), AlignAllOutcome::NothingToDo);
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            "揃える画像がありません"
        );
    }
}

#[test]
fn adjust_records953_13_mixed_standards_ignore_list_order_and_roundtrip() {
    for reversed in [false, true] {
        for operation in [Operation::Clear, Operation::Apply] {
            let mut app = pages(3);
            let root = app.tmp.path().join("books");
            let book = crate::books::book_folder(&root, "MixedBook");
            let favorite_folder = app.tmp.path().join("favorite");
            std::fs::create_dir_all(&book).unwrap();
            std::fs::create_dir_all(&favorite_folder).unwrap();
            app.settings.book_root = Some(root);
            app.items[1] = GridItem::Image(book.join("1.jpg"));
            app.items[2] = GridItem::Image(favorite_folder.join("2.jpg"));
            let favorite = crate::settings::FavoriteEntry::new("mixed".into(), favorite_folder);
            let favorite_id = favorite.id;
            app.settings.favorites.push(favorite);
            let mut global = params(20.0);
            global.upscale_model = Some("auto".into());
            app.settings.global_preset = global.clone();
            app.adjustment_favorite_params
                .insert(favorite_id, params(40.0));
            if reversed {
                app.items.reverse();
            }
            let book_idx = 1;
            let global_idx = if reversed { 2 } else { 0 };
            let favorite_idx = if reversed { 0 } else { 2 };
            for idx in 0..3 {
                // AI equals only the global standard. Clearing must preserve its job
                // and cancel the book/favorite jobs, whichever page is first.
                let before = if matches!(operation, Operation::Clear) {
                    global.clone()
                } else {
                    params(5.0)
                };
                app.set_page_params(idx, before);
                let (_, rx) = mpsc::channel();
                app.ai_upscale_pending
                    .insert((idx, 0), (Arc::new(AtomicBool::new(false)), rx));
            }
            app.meta_undo.clear();
            assert_book_has_no_sidecar(&app, book_idx);
            let cancels: Vec<_> = (0..3)
                .map(|idx| app.ai_upscale_pending[&(idx, 0)].0.clone())
                .collect();
            let result = app.capture_adjust_full("mixed".into(), |app| match operation {
                Operation::Clear => app.clear_all_page_params(),
                Operation::Apply => app.apply_params_to_all_pages(global.clone()),
            });
            let expected_count = if matches!(operation, Operation::Clear) {
                2
            } else {
                3
            };
            // set_page_params already folds the global page into its standard.
            assert_eq!(
                result.outcome,
                AlignAllOutcome::Done {
                    pages: expected_count
                }
            );
            match operation {
                Operation::Clear => {
                    assert_eq!(app.effective_params(global_idx), &global);
                    assert_eq!(app.effective_params(book_idx), &AdjustParams::default());
                    assert_eq!(app.effective_params(favorite_idx), &params(40.0));
                    assert!(!cancels[global_idx].load(std::sync::atomic::Ordering::Relaxed));
                    assert!(cancels[book_idx].load(std::sync::atomic::Ordering::Relaxed));
                    assert!(cancels[favorite_idx].load(std::sync::atomic::Ordering::Relaxed));
                }
                Operation::Apply => {
                    for idx in 0..3 {
                        assert_eq!(app.effective_params(idx), &global);
                    }
                    assert!(
                        cancels
                            .iter()
                            .all(|cancel| cancel.load(std::sync::atomic::Ordering::Relaxed))
                    );
                }
            }
            assert_eq!(stored(&app, global_idx), None);
            assert_eq!(sidecar_adjust(&app, global_idx), None);
            assert_book_has_no_sidecar(&app, book_idx);
            for idx in [book_idx, favorite_idx] {
                let expected = matches!(operation, Operation::Apply).then_some(global.clone());
                assert_eq!(stored(&app, idx), expected);
                if idx == favorite_idx {
                    assert_eq!(sidecar_adjust(&app, idx), expected);
                }
            }
            if matches!(operation, Operation::Clear) {
                assert_unique_key_changes(&app, 2);
                app.apply_meta_undo();
                for idx in 0..3 {
                    assert_eq!(app.effective_params(idx), &global);
                }
                assert_eq!(stored(&app, book_idx), Some(global.clone()));
                assert_book_has_no_sidecar(&app, book_idx);
                app.apply_meta_redo();
                assert_eq!(app.effective_params(book_idx), &AdjustParams::default());
                assert_eq!(app.effective_params(favorite_idx), &params(40.0));
                assert_eq!(stored(&app, book_idx), None);
                assert_book_has_no_sidecar(&app, book_idx);
            } else {
                assert_unique_key_changes(&app, 3);
                app.apply_meta_undo();
                for idx in 0..3 {
                    assert_eq!(app.effective_params(idx), &params(5.0));
                }
                assert_eq!(stored(&app, book_idx), Some(params(5.0)));
                assert_book_has_no_sidecar(&app, book_idx);
                app.apply_meta_redo();
                for idx in 0..3 {
                    assert_eq!(app.effective_params(idx), &global);
                }
                assert_eq!(stored(&app, global_idx), None);
                assert_eq!(stored(&app, book_idx), Some(global.clone()));
                assert_book_has_no_sidecar(&app, book_idx);
            }
        }
    }
}

#[test]
fn adjust_records953_13_align_all_does_not_read_each_unoverridden_page() {
    use std::sync::atomic::Ordering;

    for count in [1, 17] {
        for operation in [Operation::Clear, Operation::Apply] {
            let mut app = pages(count);
            // Include pages with no override in either memory or the DB. A planner
            // using effective_params_for_target would query these individually.
            if count > 1 {
                seed_store(&app, 0, &params(5.0));
                app.adjustment_page_params.insert(0, params(5.0));
            }
            let reads = app
                .adjustment_db
                .as_ref()
                .unwrap()
                .count_page_param_reads_for_test();
            let result = match operation {
                Operation::Clear => app.clear_all_page_params(),
                Operation::Apply => app.apply_params_to_all_pages(params(20.0)),
            };
            assert_eq!(
                result.outcome,
                AlignAllOutcome::Done {
                    pages: match operation {
                        Operation::Clear => usize::from(count > 1),
                        Operation::Apply => count,
                    }
                }
            );
            // The only params_json read is the transaction's bulk SELECT (apply)
            // or DELETE RETURNING (clear), independent of the number of pages.
            assert_eq!(
                reads.load(Ordering::Relaxed),
                1,
                "{operation:?}, {count} pages"
            );
            // Verify that an individual lookup really is observed by the spy.
            app.adjustment_db
                .as_ref()
                .unwrap()
                .get_page_params_checked("missing-page-for-read-counter")
                .unwrap();
            assert_eq!(reads.load(Ordering::Relaxed), 2);
        }
    }
}
