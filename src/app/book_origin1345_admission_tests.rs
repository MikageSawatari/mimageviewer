//! Admission uses disposable UI state without dispatching Shell operations.
use super::*;
use crate::books::{BookAppendPage, BookOpIntent, BookPageSource};
use crate::ui_dialogs::rename_item::{RenamePending, RenamePhase};
use std::collections::BTreeSet;

const NOTICE: &str = "名前変更の反映中です。完了後にやり直してください";

fn set_migration(app: &mut App, state: usize, old: PathBuf, new: PathBuf, generic: bool) {
    app.rename_pending = None;
    app.rename_migration_queue.clear();
    app.rename_migration_boot_retry.clear();
    app.rename_migration_in_flight = None;
    if state >= 4 {
        let rx = if state == 4 {
            let (_tx, rx) = mpsc::channel();
            RenamePhase::Parking(crate::app::rename_stale_destination::ParkingPending {
                rx,
                owner: None,
                target: old.clone(),
                destination: new.clone(),
                name: "renamed".into(),
                parents: Vec::new(),
            })
        } else {
            let (_tx, rx) = mpsc::channel();
            RenamePhase::Shell {
                rx,
                parents: Vec::new(),
            }
        };
        app.rename_pending = Some(RenamePending {
            rx,
            source_path: old,
            destination_path: new,
            collection_scope: crate::collection_store::CollectionSourceMigrationScope::Tree,
        });
        return;
    }
    let mut job = crate::rename_key_migration::PathMigrationJob::shell_rename(old, new, true);
    job.generic_pending = generic;
    match state {
        0 => app.rename_migration_queue.push_back(job),
        1 => {
            let (_tx, rx) = mpsc::channel();
            app.rename_migration_in_flight = Some(RenameMigrationInFlight::Generic { job, rx });
        }
        2 => app.rename_migration_boot_retry.push(job),
        _ => {
            let (_tx, rx) = crossbeam_channel::unbounded();
            app.rename_migration_in_flight = Some(RenameMigrationInFlight::Collection { job, rx });
        }
    }
}

fn page(path: PathBuf) -> BookAppendPage {
    BookAppendPage {
        source: BookPageSource::File {
            src: path,
            original_name: "page.jpg".into(),
        },
        origin: crate::book_page_origin::BookPageOrigin::None,
    }
}

fn assert_refused(app: &mut App, scope: book_shelf::ShelfScope) {
    let revision = app.book_append_undo_revision;
    let sequence = app.book_append_operation_sequence;
    let input = scope.root.join("not-read.jpg");
    app.fs_feedback_toast = None;
    assert!(!app.start_book_append_to_named_with_scope(
        &egui::Context::default(),
        scope,
        "A".into(),
        vec![page(input)],
        0,
    ));
    assert!(app.book_op_pending.is_none());
    assert_eq!(app.book_append_undo_revision, revision);
    assert_eq!(app.book_append_operation_sequence, sequence);
    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, NOTICE);
}

#[test]
fn origin1345_append_rejects_every_rename_owner_and_both_mapping_sides_before_mutation() {
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("shelf/books");
    app.settings.book_root = Some(root.clone());
    let outside = app.tmp.path().join("outside");
    let related = [
        root.clone(),
        root.join("A/0001.jpg"),
        root.parent().unwrap().to_path_buf(),
        PathBuf::from(root.join("A").to_string_lossy().to_uppercase()),
        PathBuf::from(format!("{}::page_1", root.display())),
    ];
    for state in 0..6 {
        for path in &related {
            for destination_only in [false, true] {
                let (old, new) = if destination_only {
                    (outside.clone(), path.clone())
                } else {
                    (path.clone(), outside.clone())
                };
                set_migration(&mut app, state, old, new, true);
                assert!(app.book_append_rename_reflection_pending(&root));
                let scope = app.shelf_scope();
                assert_refused(&mut app, scope);
            }
        }
    }
}

#[test]
fn origin1345_append_uses_supplied_scope_and_checks_every_mapping() {
    let mut app = setup_app_for_test();
    app.settings.book_root = Some(app.tmp.path().join("current-books"));
    let mut scope = app.shelf_scope();
    scope.root = app.tmp.path().join("accepted-books");
    let outside = app.tmp.path().join("outside");
    set_migration(&mut app, 0, outside.join("from"), outside.join("to"), true);
    app.rename_migration_queue
        .front_mut()
        .unwrap()
        .mappings
        .push(crate::rename_key_migration::PathMigrationMapping {
            old_path: outside.join("second"),
            new_path: scope.root.clone(),
            tree: true,
        });
    assert!(!app.book_append_rename_reflection_pending(&app.book_root_path()));
    assert_refused(&mut app, scope);
}

#[test]
fn origin1345_append_allows_outside_and_completed_generic_renames() {
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("books");
    app.settings.book_root = Some(root.clone());
    let outside = app.tmp.path().join("outside");
    let neighbor = root.with_file_name("books-other");
    let input = app.tmp.path().join("input.jpg");
    std::fs::write(&input, b"raw copied bytes").unwrap();
    let mut other_drive = root.to_string_lossy().replace('\\', "/");
    if other_drive.as_bytes().get(1) == Some(&b':') {
        let drive = if other_drive.starts_with("C:") {
            "D"
        } else {
            "C"
        };
        other_drive.replace_range(..1, drive);
    } else {
        other_drive = "/different-drive/books".into();
    }
    for state in 0..6 {
        for (old, new) in [
            (outside.join("from"), outside.join("to")),
            (neighbor.join("A"), neighbor.join("B")),
            (PathBuf::from(&other_drive), outside.join("other-drive")),
        ] {
            set_migration(&mut app, state, old, new, true);
            assert!(
                !app.book_append_rename_reflection_pending(&root),
                "state={state}"
            );
            let scope = app.shelf_scope();
            assert!(app.start_book_append_to_named_with_scope(
                &egui::Context::default(),
                scope,
                "A".into(),
                vec![page(input.clone())],
                0,
            ));
            app.book_op_pending
                .take()
                .unwrap()
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .unwrap();
        }
        if state < 4 {
            set_migration(&mut app, state, root.clone(), root.join("new"), false);
            assert!(!app.book_append_rename_reflection_pending(&root));
            let scope = app.shelf_scope();
            assert!(app.start_book_append_to_named_with_scope(
                &egui::Context::default(),
                scope,
                "A".into(),
                vec![page(input.clone())],
                0,
            ));
            app.book_op_pending
                .take()
                .unwrap()
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .unwrap();
        }
    }
}

#[test]
fn origin1345_grid_append_rejects_rename_before_large_video_confirmation() {
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("books");
    app.settings.book_root = Some(root.clone());
    app.items = vec![GridItem::Video(app.tmp.path().join("large.mp4"))];
    app.image_metas = vec![Some((0, 1_200_000_000))];
    app.selected = Some(0);
    for state in 0..6 {
        let outside = app.tmp.path().join("outside");
        set_migration(&mut app, state, outside, root.join("A"), true);
        let revision = app.book_append_undo_revision;
        app.fs_feedback_toast = None;
        app.add_grid_selection_to_named_book(&egui::Context::default(), "A".into());
        assert!(
            app.book_video_append_confirmation.is_none(),
            "state={state}"
        );
        assert!(app.book_op_pending.is_none());
        assert_eq!(app.book_append_undo_revision, revision);
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, NOTICE);
    }
}

#[test]
fn origin1345_append_captures_only_deduplicated_copy_source_books() {
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("books");
    app.settings.book_root = Some(root.clone());
    let input = app.tmp.path().join("input.jpg");
    std::fs::write(&input, b"raw copied bytes").unwrap();
    let a = root.join("source-A");
    let b = root.join("source-B");
    let mut pages = Vec::new();
    for origin in [
        crate::book_page_origin::BookPageOrigin::CopyFromBookPage(a.join("0001.jpg")),
        crate::book_page_origin::BookPageOrigin::CopyFromBookPage(
            PathBuf::from(a.to_string_lossy().to_uppercase()).join("0002.jpg"),
        ),
        crate::book_page_origin::BookPageOrigin::CopyFromBookPage(b.join("0001.mp4")),
        crate::book_page_origin::BookPageOrigin::Recorded(
            crate::book_page_origin::PageOrigin::File(root.join("recorded/0001.jpg")),
        ),
        crate::book_page_origin::BookPageOrigin::None,
    ] {
        let mut item = page(input.clone());
        item.origin = origin;
        pages.push(item);
    }
    let scope = app.shelf_scope();
    assert!(app.start_book_append_to_named_with_scope(
        &egui::Context::default(),
        scope,
        "A".into(),
        pages,
        0
    ));
    let BookOpIntent::Append {
        copy_source_books, ..
    } = &app.book_op_pending.as_ref().unwrap().intent
    else {
        panic!("expected append");
    };
    let actual: BTreeSet<_> = copy_source_books
        .iter()
        .map(|path| crate::path_key::normalize_keep_drive(path))
        .collect();
    assert_eq!(
        actual,
        BTreeSet::from([
            crate::path_key::normalize_keep_drive(&a),
            crate::path_key::normalize_keep_drive(&b)
        ])
    );
    assert_eq!(copy_source_books.len(), 2);
    app.book_op_pending
        .take()
        .unwrap()
        .rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .unwrap();
}

#[test]
fn origin1345_root_and_trailing_separators_cover_both_admission_guards_in_every_state() {
    let mut app = setup_app_for_test();
    app.settings.book_root = Some(app.tmp.path().join("books"));
    for (root, changed, append_blocked, rename_blocked) in [
        (r"D:\", r"D:\", true, true),
        (r"D:\", r"D:\A", true, true),
        (r"D:\", r"D:\A\page.jpg", true, false),
        (r"D:\", r"D:A", false, false),
        (r"D:\", r"E:\A", false, false),
        ("D:/books/", "D:/books/", true, true),
        ("D:/books/", "D:/books/A/", true, true),
        ("D:/books/", "D:/books/AB", true, false),
        ("D:/books/", "D:/books2/A", false, false),
        ("D:/books/", "E:/books/A", false, false),
        (r"\\server\share\", r"\\SERVER\SHARE\", true, true),
        (r"\\server\share\", r"\\server\share\A", true, true),
        (
            r"\\server\share\",
            r"\\server\share\A\page.jpg",
            true,
            false,
        ),
        (r"\\server\share\", r"\\server\share2\A", false, false),
        (r"\\server\share\", r"\\other\share\A", false, false),
    ] {
        let root = PathBuf::from(root);
        let changed = PathBuf::from(changed);
        let outside = PathBuf::from("Z:/unrelated");
        let (_tx, rx) = mpsc::channel();
        app.book_op_pending = Some(crate::books::BookOpPending {
            rx,
            shelf_scope: None,
            intent: BookOpIntent::Append {
                origin: crate::books::BookAppendOrigin::User,
                operation_id: 1345,
                source_context: app.projected_viewer_context_id(),
                accepted_revision: app.book_append_undo_revision,
                target_folder: root.join("A"),
                copy_source_books: Vec::new(),
                skipped_containers: 0,
                observations: Default::default(),
            },
        });
        assert_eq!(
            app.book_append_blocks_folder_rename(&changed, false),
            rename_blocked,
            "root={}, changed={}",
            root.display(),
            changed.display()
        );
        assert!(!app.book_append_blocks_folder_rename(&changed, true));
        app.book_op_pending = None;
        for state in 0..6 {
            for destination_only in [false, true] {
                let (old, new) = if destination_only {
                    (outside.clone(), changed.clone())
                } else {
                    (changed.clone(), outside.clone())
                };
                set_migration(&mut app, state, old.clone(), new.clone(), true);
                assert_eq!(
                    app.book_append_rename_reflection_pending(&root),
                    append_blocked,
                    "state={state}, root={}, changed={}",
                    root.display(),
                    changed.display()
                );
                if append_blocked {
                    let mut scope = app.shelf_scope();
                    scope.root = root.clone();
                    assert_refused(&mut app, scope);
                }
                if state < 4 {
                    set_migration(&mut app, state, old, new, false);
                    assert!(!app.book_append_rename_reflection_pending(&root));
                }
            }
        }
    }
}
