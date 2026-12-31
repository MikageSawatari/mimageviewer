use super::tests::phase_c_support::setup_app;
use super::*;
use crate::delete_worker::DeletePending;
use crate::undo_stack::{AdjustUndoScope, AdjustmentChange, TagChange, UndoEntry, UndoPathMove};
use std::sync::{atomic::AtomicBool, mpsc};
use std::time::{Duration, Instant};

fn key(path: &Path) -> String {
    crate::adjustment_db::normalize_path(path)
}

fn rename_result(app: &mut App, from: &Path, to: &Path) {
    let (tx, rx) = mpsc::channel();
    app.rename_pending = Some(crate::ui_dialogs::rename_item::RenamePending {
        source_path: from.to_path_buf(),
        destination_path: to.to_path_buf(),
        rx: rx.into(),
        collection_scope: crate::collection_store::CollectionSourceMigrationScope::Exact,
    });
    tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
        origin_destination_was_absent: false,
        target: from.into(),
        new_path: to.into(),
        operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(0, Ok(false), 0),
        converted_archive_rels: vec![],
        converted_archive_enumeration_incomplete: false,
    }))
    .unwrap();
    app.poll_rename_pending(&egui::Context::default());
    assert!(app.rename_pending.is_none());
}

fn finish_migrations(app: &mut App) {
    app.flush_rename_migration_journal().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.rename_migration_in_flight.is_some() || !app.rename_migration_queue.is_empty() {
        assert!(Instant::now() < deadline, "migration timed out");
        app.poll_rename_migration_pending(&egui::Context::default());
        std::thread::yield_now();
    }
}

fn finish_tags(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        app.poll_tag_write_results();
        if app.pending_tag_undos.is_empty()
            && !app
                .tag_write_handle
                .as_ref()
                .is_some_and(|h| h.has_unconsumed_batch())
        {
            break;
        }
        assert!(Instant::now() < deadline, "tag worker timed out");
        std::thread::yield_now();
    }
}

fn install(app: &mut App, paths: &[PathBuf]) {
    app.items = paths.iter().cloned().map(GridItem::Image).collect();
    app.thumbnails = vec![ThumbnailState::Pending; paths.len()];
    app.visible_indices = (0..paths.len()).collect();
    app.selected = Some(0);
    app.items_are_tag_view = true;
    app.tag_view.active = true;
}

fn tag_change(path: &Path) -> TagChange {
    TagChange {
        path: path.into(),
        tag_sidecar: None,
        before: vec!["#before".into()],
        after: vec!["#after".into()],
    }
}

fn seed_tags(app: &mut App, path: &Path, tags: &[&str]) {
    app.tags_db
        .as_mut()
        .unwrap()
        .set_item_tags(&key(path), tags.iter().copied(), "manual")
        .unwrap();
}

#[test]
fn undo_path_moves_1353_tag_listing_rename_chain_restores_original_file() {
    let mut env = setup_app();
    let root = env.tmp.path().join("source");
    std::fs::create_dir(&root).unwrap();
    let a = root.join("A.jpg");
    let b = root.join("B.jpg");
    let c = root.join("C.jpg");
    let app = &mut env.app;
    app.current_folder = Some(root.join("other-listing"));
    install(app, &[a.clone(), b.clone()]);
    seed_tags(app, &a, &["#before"]);
    seed_tags(app, &b, &["#keep"]);
    app.request_tag_add_for_targets(
        "#added",
        vec![crate::tag_ops::TagTarget {
            path: a.clone(),
            tag_sidecar: None,
        }],
        ActionSurface::MainWindow,
    );
    finish_tags(app);
    assert!(app.meta_undo.can_undo());
    rename_result(app, &a, &c);
    finish_migrations(app);
    rename_result(app, &b, &a);
    finish_migrations(app);
    assert!(!app.pending_reload);
    app.execute_meta_history_action(&egui::Context::default(), true, false);
    finish_tags(app);
    let db = app.tags_db.as_ref().unwrap();
    assert_eq!(db.display_tags_for_item(&key(&a)), ["#keep"]);
    assert_eq!(db.display_tags_for_item(&key(&c)), ["#before"]);
}

#[test]
fn undo_path_moves_1353_rating_listing_rename_chain_and_migration_gate() {
    let mut env = setup_app();
    let root = env.tmp.path().join("source");
    std::fs::create_dir(&root).unwrap();
    let a = root.join("A.jpg");
    let b = root.join("B.jpg");
    let c = root.join("C.jpg");
    let app = &mut env.app;
    app.settings.write_rating_to_xmp = false;
    app.current_folder = Some(root.join("other-listing"));
    install(app, &[a.clone(), b.clone()]);
    let db = app.rating_db.as_ref().unwrap();
    db.set_user_rating(&key(&a), 1, None).unwrap();
    db.set_user_rating(&key(&b), 2, None).unwrap();
    app.rating_cache.insert(0, 1);
    app.apply_rating_to_selection(4);
    rename_result(app, &a, &c);
    let length = app.meta_undo.undo_len();
    app.execute_meta_history_action(&egui::Context::default(), true, false);
    assert_eq!(app.meta_undo.undo_len(), length);
    assert_eq!(app.rating_db.as_ref().unwrap().get(&key(&a)), 4);
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .unwrap()
            .0
            .contains("名前変更の引き継ぎ中")
    );
    // The direct entry has the same gate.
    app.apply_meta_undo();
    assert_eq!(app.meta_undo.undo_len(), length);
    finish_migrations(app);
    rename_result(app, &b, &a);
    finish_migrations(app);
    app.execute_meta_history_action(&egui::Context::default(), true, false);
    assert_eq!(app.rating_db.as_ref().unwrap().get(&key(&a)), 2);
    assert_eq!(app.rating_db.as_ref().unwrap().get(&key(&c)), 1);
}

#[test]
fn undo_path_moves_1353_physical_reload_keeps_existing_history_boundary() {
    let mut env = setup_app();
    let root = env.tmp.path().join("physical");
    std::fs::create_dir(&root).unwrap();
    let a = root.join("A.jpg");
    let c = root.join("C.jpg");
    let app = &mut env.app;
    app.current_folder = Some(root.clone());
    app.meta_undo.push(UndoEntry::Tag {
        changes: vec![tag_change(&a)],
        summary: "tag".into(),
    });
    rename_result(app, &a, &c);
    assert!(app.pending_reload);
    assert!(app.meta_undo.can_undo());
    app.install_admitted_physical_surface(&root, &OpenRequestOwner::Navigation, None);
    assert!(!app.meta_undo.can_undo());
    assert!(!app.meta_undo.can_redo());
    finish_migrations(app);
}

#[test]
fn undo_path_moves_1353_late_tag_result_replays_moves_and_deletion_in_order() {
    let mut env = setup_app();
    let root = env.tmp.path().to_owned();
    let a = root.join("A.jpg");
    let b = root.join("B.jpg");
    let c = root.join("C.jpg");
    let app = &mut env.app;
    app.register_pending_tag_op(1, "late".into(), 2);
    // One result arrived before rename, the other arrives after both renames.
    app.test_finalize_tag_success(1, tag_change(&a));
    rename_result(app, &a, &c);
    finish_migrations(app);
    rename_result(app, &b, &a);
    finish_migrations(app);
    app.test_finalize_tag_success(1, tag_change(&a));
    let Some(UndoEntry::Tag { changes, .. }) = app.meta_undo.peek_undo() else {
        panic!()
    };
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|change| change.path == c));
    app.register_pending_tag_op(2, "deleted then reused".into(), 1);
    app.discard_undo_paths(std::slice::from_ref(&a));
    app.apply_undo_path_moves(&[UndoPathMove {
        from: a.clone(),
        to: b.clone(),
    }]);
    app.test_finalize_tag_success(2, tag_change(&a));
    assert_eq!(app.meta_undo.undo_len(), 1);
}

fn delete_result(app: &mut App, path: &Path) {
    let (tx, rx) = mpsc::channel();
    tx.send(crate::delete_worker::DeleteMsg::Batch {
        succeeded: vec![path.into()],
        failed: vec![],
        purged_pdf_password_paths: vec![],
        purge_deferred: false,
    })
    .unwrap();
    tx.send(crate::delete_worker::DeleteMsg::Done {
        canceled: false,
        store_mutations: Default::default(),
    })
    .unwrap();
    app.delete_pending = Some(DeletePending {
        cancel: Arc::new(AtomicBool::new(false)),
        rx,
        total: 1,
        succeeded: vec![],
        failed: vec![],
        purged_pdf_password_paths: vec![],
        purge_deferred: false,
        source_scopes: vec![crate::delete_worker::DeleteSourceScope::Exact(path.into())],
    });
    app.poll_delete_pending();
}

#[test]
fn undo_path_moves_1353_deleted_then_reused_name_does_not_restore_stale_tag() {
    let mut env = setup_app();
    let root = env.tmp.path().join("files");
    std::fs::create_dir(&root).unwrap();
    let a = root.join("A.jpg");
    let b = root.join("B.jpg");
    let app = &mut env.app;
    install(app, &[a.clone(), b.clone()]);
    app.current_folder = Some(root.join("other"));
    seed_tags(app, &b, &["#keep"]);
    app.meta_undo.push(UndoEntry::Tag {
        changes: vec![tag_change(&a)],
        summary: "tag".into(),
    });
    delete_result(app, &a);
    assert!(!app.meta_undo.can_undo());
    rename_result(app, &b, &a);
    finish_migrations(app);
    app.execute_meta_history_action(&egui::Context::default(), true, false);
    finish_tags(app);
    assert_eq!(
        app.tags_db
            .as_ref()
            .unwrap()
            .display_tags_for_item(&key(&a)),
        ["#keep"]
    );
}

fn assert_edit_read_notice(app: &App) {
    assert_eq!(
        app.fs_feedback_toast
            .as_ref()
            .map(|(text, _, _)| text.as_str()),
        Some("保存した編集を読み込んでいます。終わってから編集してください")
    );
}

fn finish_saved_edit_read(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.saved_page_edits_pending() {
        assert!(Instant::now() < deadline, "saved edits were not read");
        app.service_update_registered_writers(ctx);
        std::thread::yield_now();
    }
}

/// Ratings and tags do not depend on the edits being read, so their Undo and Redo pass.
#[test]
fn undo_path_moves_1353_rating_and_tag_history_pass_while_saved_edits_are_read() {
    let mut env = setup_app();
    let a = env.tmp.path().join("A.jpg");
    std::fs::write(&a, b"A").unwrap();
    let app = &mut env.app;
    install(app, std::slice::from_ref(&a));
    seed_tags(app, &a, &["#after"]);
    app.meta_undo.push(UndoEntry::Tag {
        changes: vec![tag_change(&a)],
        summary: "tag".into(),
    });
    app.meta_undo.push(UndoEntry::Rating {
        changes: vec![crate::undo_stack::RatingChange {
            path_key: key(&a),
            source_path: a.clone(),
            meta: None,
            xmp_target: None,
            before: 2,
            after: 4,
        }],
        origin: None,
        summary: "rating".into(),
    });
    app.prepare_page_edits_for_current_virtual_items();
    let ctx = egui::Context::default();
    let rating = |app: &App| app.rating_db.as_ref().unwrap().get(&key(&a));
    let tags = |app: &App| {
        app.tags_db
            .as_ref()
            .unwrap()
            .display_tags_for_item(&key(&a))
    };

    assert!(app.saved_page_edits_pending());
    app.execute_meta_history_action(&ctx, true, false);
    assert_eq!(rating(app), 2);
    app.execute_meta_history_action(&ctx, true, false);
    finish_tags(app);
    assert_eq!(tags(app), ["#before"]);
    assert!(!app.meta_undo.can_undo());

    app.execute_meta_history_action(&ctx, false, true);
    finish_tags(app);
    assert_eq!(tags(app), ["#after"]);
    app.execute_meta_history_action(&ctx, false, true);
    assert_eq!(rating(app), 4);
    assert!(!app.meta_undo.can_redo());
    assert!(app.saved_page_edits_pending());
}

#[test]
fn undo_path_moves_1353_book_swap_undo_before_reload_targets_moved_page() {
    let mut env = setup_app();
    let root = crate::books::book_folder(&env.app.book_root_path(), "UndoSwap");
    std::fs::create_dir_all(&root).unwrap();
    let a = root.join("001.jpg");
    let b = root.join("002.jpg");
    let app = &mut env.app;
    app.current_folder = Some(root.clone());
    install(app, &[a.clone(), b.clone()]);
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    let mut before = crate::adjustment::AdjustParams::default();
    before.brightness = 11.0;
    let mut after = before.clone();
    after.brightness = 33.0;
    let mut other = before.clone();
    other.brightness = 55.0;
    app.meta_undo.push(UndoEntry::Adjustment {
        changes: vec![AdjustmentChange {
            scope: AdjustUndoScope::PageKey(target),
            before: Some(before.clone()),
            after: Some(after.clone()),
        }],
        summary: "adjust".into(),
    });
    // Model the completed book worker's durable page swap; no Shell operation.
    let db = app.adjustment_db.as_ref().unwrap();
    db.set_page_params(&key(&a), &other).unwrap();
    db.set_page_params(&key(&b), &after).unwrap();
    let tx = app.hold_book_structure_for_test();
    tx.send(Ok(crate::books::BookOpResult::Reordered {
        folder: root,
        count: 2,
        hidden_pages: 0,
        edit_moves: vec![
            crate::books::BookPathMapping {
                from: a.clone(),
                to: b.clone(),
            },
            crate::books::BookPathMapping {
                from: b.clone(),
                to: a.clone(),
            },
        ],
        bookmark_migration_journal_id: None,
        metadata: Default::default(),
    }))
    .unwrap();
    app.poll_book_structural_op(&egui::Context::default());
    assert!(app.book_structural_op.is_none());
    assert!(app.pending_reload);
    let ctx = egui::Context::default();
    let page = |app: &App, path: &Path| {
        app.adjustment_db
            .as_ref()
            .unwrap()
            .get_page_params(&key(path))
    };
    // The moved rows' saved edits are being read again, so the page Undo is refused
    // with a notice and keeps its entry (1.1367).
    assert!(app.saved_page_edits_pending());
    app.fs_feedback_toast = None;
    app.execute_meta_history_action(&ctx, true, false);
    assert!(app.meta_undo.can_undo());
    assert!(!app.meta_undo.can_redo());
    assert_eq!(page(app, &b), Some(after.clone()));
    assert_edit_read_notice(app);

    finish_saved_edit_read(app, &ctx);
    assert!(app.pending_reload);
    app.execute_meta_history_action(&ctx, true, false);
    assert!(!app.meta_undo.can_undo());
    assert!(app.meta_undo.can_redo());
    assert_eq!(page(app, &b), Some(before.clone()));
    assert_eq!(page(app, &a), Some(other.clone()));

    // Redo follows the same rule.
    app.prepare_page_edits_for_current_virtual_items();
    assert!(app.saved_page_edits_pending());
    app.fs_feedback_toast = None;
    app.execute_meta_history_action(&ctx, false, true);
    assert!(app.meta_undo.can_redo());
    assert!(!app.meta_undo.can_undo());
    assert_eq!(page(app, &b), Some(before));
    assert_edit_read_notice(app);
    finish_saved_edit_read(app, &ctx);
    app.execute_meta_history_action(&ctx, false, true);
    assert!(app.meta_undo.can_undo());
    assert!(!app.meta_undo.can_redo());
    assert_eq!(page(app, &b), Some(after));
    assert_eq!(
        app.adjustment_db
            .as_ref()
            .unwrap()
            .get_page_params(&key(&a)),
        Some(other)
    );
}

#[test]
fn undo_path_moves_1353_organize_partial_move_discards_sources_only_copy_retains() {
    use crate::shell_file_ops::{
        ShellTransferOperation, ShellTransferOutcome, ShellTransferRequest,
    };
    use crate::ui_dialogs::file_organize::{FileOrganizeRequest, FileOrganizeRunning};
    for (operation, disappeared) in [
        (ShellTransferOperation::Move, true),
        (ShellTransferOperation::Move, false), // default Move resolved to Copy
        (ShellTransferOperation::Copy, false),
    ] {
        let mut env = setup_app();
        let root = env.tmp.path().to_owned();
        let a = root.join("A.jpg");
        let b = root.join("B.jpg");
        let app = &mut env.app;
        app.meta_undo.push(UndoEntry::Tag {
            changes: vec![tag_change(&a), tag_change(&b)],
            summary: "bulk".into(),
        });
        let (tx, rx) = mpsc::channel();
        let mut outcome = ShellTransferOutcome::test_outcome(0, Ok(true), 1);
        outcome.counts.processed = 1;
        if disappeared {
            outcome.removed_sources.push(a.clone());
        }
        tx.send(Ok(outcome)).unwrap();
        app.file_organize_request = FileOrganizeRequest::Running(Box::new(FileOrganizeRunning {
            request: ShellTransferRequest {
                operation,
                default_move_needs_volume_check: false,
                sources: vec![a, b.clone()],
                destination: root.join("destination"),
            },
            rx,
        }));
        app.poll_file_organize(&egui::Context::default());
        let Some(UndoEntry::Tag { changes, .. }) = app.meta_undo.peek_undo() else {
            panic!()
        };
        assert_eq!(changes.len(), if disappeared { 1 } else { 2 });
        assert_eq!(changes.last().unwrap().path, b);
    }
}

#[test]
fn undo_path_moves_1353_book_transfer_result_retargets_history() {
    let mut env = setup_app();
    let root = env.tmp.path().to_owned();
    let source = root.join("Source");
    let target = root.join("Target");
    let a = source.join("001.jpg");
    let b = target.join("002.jpg");
    let app = &mut env.app;
    app.meta_undo.push(UndoEntry::Tag {
        changes: vec![tag_change(&a)],
        summary: "tag".into(),
    });
    let tx = app.hold_book_structure_for_test();
    tx.send(Ok(crate::books::BookOpResult::Transfer(
        crate::books::BookTransferSummary {
            source_folder: source,
            target_book_name: "Target".into(),
            target_folder: target,
            pages: 1,
            hidden_pages: 0,
            kind: crate::books::BookTransferKind::Move,
            source_entries: vec![],
            edit_moves: vec![crate::books::BookPathMapping {
                from: a,
                to: b.clone(),
            }],
            edit_copies: vec![],
            bookmark_migration_journal_id: None,
            metadata: Default::default(),
        },
    )))
    .unwrap();
    app.poll_book_structural_op(&egui::Context::default());
    assert!(app.book_structural_op.is_none());
    let Some(UndoEntry::Tag { changes, .. }) = app.meta_undo.peek_undo() else {
        panic!()
    };
    assert_eq!(changes[0].path, b);
}

#[test]
fn undo_path_moves_1353_book_rename_result_combines_root_and_page_moves_once() {
    let mut env = setup_app();
    let root = env.tmp.path().to_owned();
    let source = root.join("Source");
    let target = root.join("Target");
    let a = source.join("001.jpg");
    let b = target.join("001.jpg");
    let app = &mut env.app;
    app.meta_undo.push(UndoEntry::Tag {
        changes: vec![
            tag_change(&a),
            tag_change(&source),
            tag_change(&source.join("Unlisted.jpg")),
        ],
        summary: "tag".into(),
    });
    let tx = app.hold_book_structure_for_test();
    tx.send(Ok(crate::books::BookOpResult::Renamed {
        parking: None,
        old_name: "Source".into(),
        new_name: "Target".into(),
        source_folder: source,
        target_folder: target.clone(),
        edit_moves: vec![crate::books::BookPathMapping {
            from: a,
            to: b.clone(),
        }],
        video_moves: vec![],
        bookmark_migration_journal_id: None,
        metadata: Default::default(),
    }))
    .unwrap();
    app.poll_book_structural_op(&egui::Context::default());
    assert!(app.book_structural_op.is_none());
    let Some(UndoEntry::Tag { changes, .. }) = app.meta_undo.peek_undo() else {
        panic!()
    };
    assert_eq!(changes[0].path, b);
    assert_eq!(changes[1].path, target);
    assert_eq!(changes[2].path, target.join("Unlisted.jpg"));
}

#[test]
fn undo_path_moves_1353_book_delete_result_discards_only_deleted_book() {
    let mut env = setup_app();
    let root = env.tmp.path().to_owned();
    let removed = root.join("Removed");
    let kept = root.join("Kept/001.jpg");
    let app = &mut env.app;
    app.meta_undo.push(UndoEntry::Tag {
        changes: vec![tag_change(&removed.join("001.jpg")), tag_change(&kept)],
        summary: "tag".into(),
    });
    let tx = app.hold_book_structure_for_test();
    tx.send(Ok(crate::books::BookOpResult::Deleted {
        name: "Removed".into(),
        path: removed,
        video_paths: vec![],
        purge_deferred: false,
        purged_pdf_password_paths: Vec::new(),
        metadata: Default::default(),
    }))
    .unwrap();
    app.poll_book_structural_op(&egui::Context::default());
    assert!(app.book_structural_op.is_none());
    let Some(UndoEntry::Tag { changes, .. }) = app.meta_undo.peek_undo() else {
        panic!()
    };
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, kept);
}

#[cfg(windows)]
#[test]
fn undo_path_moves_1353_verbatim_zip_sidecar_matches_capture() {
    let mut env = setup_app();
    let app = &mut env.app;
    let from = PathBuf::from(r"\\?\C:\Books\Before.zip");
    let to = PathBuf::from(r"\\?\C:\Books\After.zip");
    app.items = vec![GridItem::ZipImage {
        zip_path: from.clone(),
        entry_name: "Dir/Page.JPG".into(),
    }];
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    app.meta_undo.push(UndoEntry::Adjustment {
        changes: vec![AdjustmentChange {
            scope: AdjustUndoScope::PageKey(target),
            before: None,
            after: Some(Default::default()),
        }],
        summary: "adjust".into(),
    });
    app.apply_undo_path_moves(&[UndoPathMove {
        from,
        to: to.clone(),
    }]);
    app.items = vec![GridItem::ZipImage {
        zip_path: to,
        entry_name: "Dir/Page.JPG".into(),
    }];
    let expected = app.sidecar_coords(0);
    let Some(UndoEntry::Adjustment { changes, .. }) = app.meta_undo.peek_undo() else {
        panic!()
    };
    let AdjustUndoScope::PageKey(target) = &changes[0].scope else {
        panic!()
    };
    assert_eq!(target.sidecar_coords, expected);
}

#[test]
fn undo_path_moves_1353_pending_tag_events_share_prepared_map() {
    let mut env = setup_app();
    let app = &mut env.app;
    app.register_pending_tag_op(1, "first".into(), 1);
    app.register_pending_tag_op(2, "second".into(), 1);
    app.apply_undo_path_moves(&[UndoPathMove {
        from: "C:/A".into(),
        to: "C:/B".into(),
    }]);
    assert!(Arc::ptr_eq(
        &app.pending_tag_undos[&1].path_events[0],
        &app.pending_tag_undos[&2].path_events[0]
    ));
}

#[test]
fn undo_path_moves_1353_undo_append_result_discards_successes_only() {
    let mut env = setup_app();
    let folder = env.tmp.path().join("Book");
    let removed = folder.join("001.jpg");
    let failed = folder.join("002.jpg");
    let unrelated = env.tmp.path().join("Other.jpg");
    let app = &mut env.app;
    let entry = UndoEntry::Tag {
        changes: vec![
            tag_change(&removed),
            tag_change(&failed),
            tag_change(&unrelated),
        ],
        summary: "tag".into(),
    };
    app.meta_undo.push(entry.clone());
    app.meta_undo.push_redo(entry);
    app.register_pending_tag_op(1, "late removed page".into(), 1);
    let tx = app.hold_book_structure_for_test();
    tx.send(Ok(crate::books::BookOpResult::UndoAppend(
        crate::book_append_undo::BookAppendUndoResult {
            book_name: "Book".into(),
            folder,
            succeeded: vec![removed.clone()],
            failed: vec![(failed.clone(), "test failure".into())],
            purge_errors: vec![],
            store_mutations: Default::default(),
        },
    )))
    .unwrap();
    app.poll_book_structural_op(&egui::Context::default());
    assert!(app.book_structural_op.is_none());
    for entry in [app.meta_undo.peek_undo(), app.meta_undo.peek_redo()] {
        let Some(UndoEntry::Tag { changes, .. }) = entry else {
            panic!()
        };
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].path, failed);
        assert_eq!(changes[1].path, unrelated);
    }
    app.test_finalize_tag_success(1, tag_change(&removed));
    assert_eq!(app.meta_undo.undo_len(), 1);
}

#[test]
fn undo_path_moves_1353_shell_and_migration_gate_preserve_requested_history() {
    for migrating in [false, true] {
        for redo in [false, true] {
            let mut env = setup_app();
            let root = env.tmp.path().to_owned();
            let a = root.join("A.jpg");
            let c = root.join("C.jpg");
            let app = &mut env.app;
            let entry = UndoEntry::Tag {
                changes: vec![tag_change(&a)],
                summary: "tag".into(),
            };
            if redo {
                app.meta_undo.push_redo(entry);
            } else {
                app.meta_undo.push(entry);
            }
            let (_tx, rx) = mpsc::channel();
            if migrating {
                rename_result(app, &a, &c);
            } else {
                app.rename_pending = Some(crate::ui_dialogs::rename_item::RenamePending {
                    source_path: a.clone(),
                    destination_path: c.clone(),
                    rx: rx.into(),
                    collection_scope:
                        crate::collection_store::CollectionSourceMigrationScope::Exact,
                });
            }
            app.fs_feedback_toast = None;
            let lengths = (app.meta_undo.undo_len(), app.meta_undo.redo_len());
            app.execute_meta_history_action(&egui::Context::default(), !redo, redo);
            assert_eq!(
                (app.meta_undo.undo_len(), app.meta_undo.redo_len()),
                lengths
            );
            assert!(app.fs_feedback_toast.is_some());
            app.fs_feedback_toast = None;
            if redo {
                app.apply_meta_redo();
            } else {
                app.apply_meta_undo();
            }
            assert_eq!(
                (app.meta_undo.undo_len(), app.meta_undo.redo_len()),
                lengths
            );
            assert!(app.fs_feedback_toast.is_some());
            assert!(app.tag_write_handle.is_none());
            if migrating {
                finish_migrations(app);
            }
        }
    }
}

#[test]
fn undo_path_moves_1353_empty_requested_history_does_not_warn() {
    for migrating in [false, true] {
        for redo in [false, true] {
            let mut env = setup_app();
            let root = env.tmp.path().to_owned();
            let a = root.join("A.jpg");
            let c = root.join("C.jpg");
            let app = &mut env.app;
            let (_tx, rx) = mpsc::channel();
            if migrating {
                rename_result(app, &a, &c);
            } else {
                app.rename_pending = Some(crate::ui_dialogs::rename_item::RenamePending {
                    source_path: a.clone(),
                    destination_path: c.clone(),
                    rx: rx.into(),
                    collection_scope:
                        crate::collection_store::CollectionSourceMigrationScope::Exact,
                });
            }
            // The opposite side may still have history.
            let entry = UndoEntry::Tag {
                changes: vec![tag_change(&a)],
                summary: "tag".into(),
            };
            if redo {
                app.meta_undo.push(entry);
            } else {
                app.meta_undo.push_redo(entry);
            }
            app.fs_feedback_toast = None;
            let lengths = (app.meta_undo.undo_len(), app.meta_undo.redo_len());
            app.execute_meta_history_action(&egui::Context::default(), !redo, redo);
            assert!(app.fs_feedback_toast.is_none());
            if redo {
                app.apply_meta_redo();
            } else {
                app.apply_meta_undo();
            }
            assert!(app.fs_feedback_toast.is_none());
            assert_eq!(
                (app.meta_undo.undo_len(), app.meta_undo.redo_len()),
                lengths
            );
            app.meta_undo.clear();
            app.execute_meta_history_action(&egui::Context::default(), !redo, redo);
            assert!(app.fs_feedback_toast.is_none());
            if migrating {
                finish_migrations(app);
            }
        }
    }
}

#[test]
fn undo_path_moves_1353_append_handler_precedes_rename_gate_without_shell() {
    use crate::book_append_undo::{AppendReceiptBuilder, BookAppendUndoReceipt};
    let mut env = setup_app();
    let root = env.tmp.path().join("books");
    let folder = root.join("Book");
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("001.jpg");
    let mut builder = AppendReceiptBuilder::begin(&root, &folder, "Book".into()).unwrap();
    std::fs::write(&page, b"fixture").unwrap();
    builder.record(&page).unwrap();
    let app = &mut env.app;
    app.meta_undo.push(UndoEntry::Tag {
        changes: vec![tag_change(&page)],
        summary: "tag".into(),
    });
    rename_result(app, &page, &folder.join("Renamed.jpg"));
    app.book_append_undo_receipt = Some(BookAppendUndoReceipt {
        files: builder.finish().unwrap(),
        operation_id: 1,
        source_context: app.projected_viewer_context_id(),
        // An expired receipt takes the existing no-worker terminal path.
        accepted_revision: app.book_append_undo_revision.wrapping_add(1),
    });
    app.execute_meta_history_action(&egui::Context::default(), true, false);
    assert!(app.book_append_undo_receipt.is_none());
    assert_eq!(app.meta_undo.undo_len(), 1);
    assert!(app.book_op_pending.is_none());
    finish_migrations(app);
}

#[test]
fn undo_path_moves_1353_converted_archive_cache_pairs_retarget_history() {
    let mut env = setup_app();
    let data = env.tmp.path().to_owned();
    let a = data.join("A.rar");
    let c = data.join("C.rar");
    let old_cache = crate::archive_cache::cache_zip_path_for_data_dir(&data, &a);
    let new_cache = crate::archive_cache::cache_zip_path_for_data_dir(&data, &c);
    assert_ne!(old_cache, new_cache);
    let app = &mut env.app;
    app.rename_migration_data_dir_override = Some(data);
    app.items = vec![GridItem::ZipImage {
        zip_path: old_cache,
        entry_name: "Dir/Page.JPG".into(),
    }];
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    app.meta_undo.push(UndoEntry::Adjustment {
        changes: vec![AdjustmentChange {
            scope: AdjustUndoScope::PageKey(target),
            before: None,
            after: Some(Default::default()),
        }],
        summary: "adjust".into(),
    });
    rename_result(app, &a, &c);
    app.items = vec![GridItem::ZipImage {
        zip_path: new_cache,
        entry_name: "Dir/Page.JPG".into(),
    }];
    let expected = app.page_adjustment_target_for_idx(0).unwrap();
    let Some(UndoEntry::Adjustment { changes, .. }) = app.meta_undo.peek_undo() else {
        panic!()
    };
    let AdjustUndoScope::PageKey(target) = &changes[0].scope else {
        panic!()
    };
    assert_eq!(target.page_key, expected.page_key);
    assert_eq!(target.location_path, expected.location_path);
    assert_eq!(target.sidecar_coords, expected.sidecar_coords);
    finish_migrations(app);
}

#[test]
fn folder1246_parking_does_not_retarget_undo_and_rename_drops_old_destination_history() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let a = data.join("A");
    let b = data.join("B");
    let ap = a.join("page.jpg");
    let bp = b.join("page.jpg");
    let other = data.join("other.jpg");
    std::fs::create_dir(&b).unwrap();
    let front = env.foreground_viewer_context_id().unwrap();
    env.with_owner_viewer_context(front, |app| {
        app.current_folder = Some(data.join("unrelated-list"));
        install(app, &[ap.clone(), bp.clone(), other.clone()]);
        seed_tags(app, &ap, &["#after"]);
        seed_tags(app, &bp, &["#B"]);
        seed_tags(app, &other, &["#after"]);
        app.meta_undo.push(UndoEntry::Tag {
            changes: vec![tag_change(&other)],
            summary: "other".into(),
        });
        app.meta_undo.push(UndoEntry::Tag {
            changes: vec![tag_change(&ap)],
            summary: "old A".into(),
        });
        let ctx = egui::Context::default();
        let pending = app
            .start_stale_destination_parking_in_range(
                &ctx,
                None,
                b.clone(),
                "A".into(),
                crate::rename_key_migration::StaleDestinationRange::Folder,
            )
            .unwrap();
        let result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(
            result.report.migration.errors.is_empty(),
            "{:?}",
            result.report.migration.errors
        );
        let parked = result.report.parked_path.join("page.jpg");
        app.adopt_stale_destination_parking(&a, result);
        let Some(UndoEntry::Tag { changes, .. }) = app.meta_undo.peek_undo() else {
            panic!("old history remains until Shell success")
        };
        assert_eq!(changes[0].path, ap);
        rename_result(app, &b, &a);
        finish_migrations(app);
        let Some(UndoEntry::Tag { changes, .. }) = app.meta_undo.peek_undo() else {
            panic!("unrelated history survives")
        };
        assert_eq!(changes[0].path, other);
        for undo in [true, false] {
            app.execute_meta_history_action(&ctx, undo, !undo);
            finish_tags(app);
            let db = app.tags_db.as_ref().unwrap();
            assert_eq!(db.display_tags_for_item(&key(&ap)), ["#B"]);
            assert_eq!(db.display_tags_for_item(&key(&parked)), ["#after"]);
            assert_eq!(
                db.display_tags_for_item(&key(&other)),
                if undo {
                    vec!["#before"]
                } else {
                    vec!["#after"]
                }
            );
        }
    })
    .unwrap();
}

#[test]
fn folder1246_rating_undo_redo_cannot_change_new_owner_or_parked_rating() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let a = data.join("A");
    let b = data.join("B");
    let ap = a.join("p.jpg");
    let bp = b.join("p.jpg");
    let other = data.join("other.jpg");
    std::fs::create_dir(&b).unwrap();
    let front = env.foreground_viewer_context_id().unwrap();
    env.with_owner_viewer_context(front, |app| {
        app.settings.write_rating_to_xmp = false;
        app.current_folder = Some(data.join("unrelated-list"));
        install(app, &[ap.clone(), bp.clone(), other.clone()]);
        for (path, value) in [(&ap, 2), (&bp, 3), (&other, 1)] {
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&key(path), value, None)
                .unwrap();
        }
        app.selected = Some(2);
        app.rating_cache.insert(2, 1);
        app.apply_rating_to_selection(4);
        app.selected = Some(0);
        app.rating_cache.insert(0, 2);
        app.apply_rating_to_selection(5);
        assert_eq!(app.meta_undo.undo_len(), 2);
        let ctx = egui::Context::default();
        let pending = app
            .start_stale_destination_parking_in_range(
                &ctx,
                None,
                b.clone(),
                "A".into(),
                crate::rename_key_migration::StaleDestinationRange::Folder,
            )
            .unwrap();
        let result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(
            result.report.migration.errors.is_empty(),
            "{:?}",
            result.report.migration.errors
        );
        let parked = result.report.parked_path.join("p.jpg");
        app.adopt_stale_destination_parking(&a, result);
        assert_eq!(app.meta_undo.undo_len(), 2);
        rename_result(app, &b, &a);
        finish_migrations(app);
        assert_eq!(app.meta_undo.undo_len(), 1);
        for undo in [true, false] {
            app.execute_meta_history_action(&ctx, undo, !undo);
            let db = app.rating_db.as_ref().unwrap();
            assert_eq!(db.get(&key(&ap)), 3);
            assert_eq!(db.get(&key(&parked)), 5);
            assert_eq!(db.get(&key(&other)), if undo { 1 } else { 4 });
        }
    })
    .unwrap();
}
