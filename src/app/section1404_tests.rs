//! Rename completion and rating retention in prepared sparse listings.
use super::*;
use crate::keymap::{RatingEdit, RatingStepDirection};
use crate::settings::{SmartFolderDefinition, SmartFolderFilter, SmartFolderRule};
use std::time::{Duration, Instant};

fn rated_fixture(stars: [u8; 3], nested: bool) -> (AppTestEnvForTest, PathBuf, [PathBuf; 3]) {
    let mut app = setup_app_for_test();
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.write_rating_to_xmp = false;
    app.settings.sort_order = crate::settings::SortOrder::FileName;
    let root = app.tmp.path().join("section1404");
    let parent = if nested {
        root.join("child")
    } else {
        root.clone()
    };
    std::fs::create_dir_all(&parent).unwrap();
    let paths = [parent.join("a.png"), root.join("b.png"), root.join("c.png")];
    for (path, stars) in paths.iter().zip(stars) {
        image::RgbImage::new(3, 2).save(path).unwrap();
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&crate::adjustment_db::normalize_path(path), stars, None)
            .unwrap();
    }
    app.load_folder_and_finish_for_test(root.clone());
    app.finish_physical_navigation_for_test();
    (app, root, paths)
}

fn row_index(app: &App, path: &Path) -> usize {
    app.items
        .iter()
        .position(|item| item.drag_source_path() == Some(path))
        .expect("expected physical row")
}

fn db_rating(app: &App, path: &Path) -> u8 {
    app.rating_db
        .as_ref()
        .unwrap()
        .get(&crate::adjustment_db::normalize_path(path))
}

fn assert_row_rating(app: &mut App, path: &Path, stars: u8) {
    let index = row_index(app, path);
    assert!(app.visible_indices.contains(&index));
    assert_eq!(app.get_rating(index), stars);
}

fn open_expansion(app: &mut App, ctx: &egui::Context, root: &Path) {
    app.start_subfolder_expansion_scan_roots(root.to_path_buf(), vec![root.to_path_buf()]);
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.subfolder_expansion_busy() || app.sidecar_restore_active() {
        app.poll_subfolder_expansion(ctx);
        app.poll_sidecar_restore(ctx);
        assert!(Instant::now() < deadline, "subfolder input did not settle");
        std::thread::yield_now();
    }
    assert!(app.items_are_subfolder_expansion_view);
    app.finish_page_identity_preparation_for_test();
}

fn settle_smart_folder(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.smart_folder_busy() || app.sidecar_restore_active() {
        app.poll_sidecar_restore(ctx);
        app.poll_smart_folder(ctx);
        assert!(Instant::now() < deadline, "smart folder did not settle");
        std::thread::yield_now();
    }
}

fn smart_fixture(
    ctx: &egui::Context,
    stars: [u8; 3],
    allowed: [bool; 6],
) -> (AppTestEnvForTest, [PathBuf; 3]) {
    let (mut app, root, paths) = rated_fixture(stars, false);
    let mut definition = SmartFolderDefinition::new("section1404");
    definition.rules.push(SmartFolderRule::new(
        root,
        true,
        SmartFolderFilter {
            ratings: allowed,
            ..Default::default()
        },
    ));
    let id = definition.id;
    app.settings.smart_folders.push(definition);
    app.open_smart_folder_staged(id, false);
    settle_smart_folder(&mut app, ctx);
    assert!(app.items_are_smart_folder_view);
    app.finish_page_identity_preparation_for_test();
    assert_initial_ratings(&mut app, &paths, stars);
    (app, paths)
}

fn assert_initial_ratings(app: &mut App, paths: &[PathBuf; 3], stars: [u8; 3]) {
    assert_eq!(app.items.len(), 3);
    assert_eq!(app.visible_indices.len(), 3);
    assert!(app.rating_session_writes.is_empty(), "DB-only fixture");
    for (path, stars) in paths.iter().zip(stars) {
        assert_row_rating(app, path, stars);
    }
}

// The reader closed by the fixture may still be finishing its last read, and
// Windows refuses to delete or rename a file until that handle is gone.
fn change_file(operation: impl Fn() -> std::io::Result<()>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while let Err(error) = operation() {
        assert!(
            matches!(error.raw_os_error(), Some(5 | 32)) && Instant::now() < deadline,
            "file change failed: {error}"
        );
        std::thread::yield_now();
    }
}

fn rename_completion(app: &mut App, ctx: &egui::Context, old: &Path, new: &Path) {
    let (tx, rx) = std::sync::mpsc::channel();
    app.rename_pending = Some(crate::ui_dialogs::rename_item::RenamePending {
        source_path: old.to_path_buf(),
        destination_path: new.to_path_buf(),
        rx: rx.into(),
        collection_scope: if new.is_dir() {
            crate::collection_store::CollectionSourceMigrationScope::Tree
        } else {
            crate::collection_store::CollectionSourceMigrationScope::Exact
        },
    });
    tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
        origin_destination_was_absent: false,
        target: old.to_path_buf(),
        new_path: new.to_path_buf(),
        operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(0, Ok(false), 1),
        converted_archive_rels: Vec::new(),
        converted_archive_enumeration_incomplete: false,
    }))
    .unwrap();
    app.poll_rename_pending(ctx);
    assert!(app.rename_pending.is_none());
}

fn begin_rename(app: &mut App, ctx: &egui::Context, old: &Path, new: &Path) {
    change_file(|| std::fs::rename(old, new));
    rename_completion(app, ctx, old, new);
    assert!(!app.rename_migration_queue.is_empty() || app.rename_migration_in_flight.is_some());
}

fn finish_rename(app: &mut App, ctx: &egui::Context) {
    // Same journal acknowledgement and worker drain as converted_archive_rename tests.
    app.flush_rename_migration_journal().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while app.rename_migration_in_flight.is_some() || !app.rename_migration_queue.is_empty() {
        assert!(Instant::now() < deadline, "rename migration did not finish");
        app.poll_rename_migration_pending(ctx);
        std::thread::yield_now();
    }
    assert!(app.rename_migration_boot_retry.is_empty());
    app.finish_page_identity_preparation_for_test();
}

fn rename_and_finish(app: &mut App, ctx: &egui::Context, old: &Path, new: &Path) {
    begin_rename(app, ctx, old, new);
    finish_rename(app, ctx);
    assert!(!old.exists());
    assert!(new.exists());
    assert_eq!(db_rating(app, old), 0);
    assert_eq!(db_rating(app, new), 5);
}

fn cancel_smart_refresh(app: &mut App) {
    assert!(
        app.staged_smart_root_modal_visible(),
        "rename must start a staged refresh"
    );
    // Same cancellation entry as the progress modal. Do not poll its ready
    // result first: the user can cancel before the new list has been adopted.
    let request_id = app.smart_folder_transition_sequence;
    assert!(app.cancel_staged_smart_root_modal_request(request_id));
    assert!(!app.smart_folder_busy());
    assert!(app.items_are_smart_folder_view);
}

fn exercise_unchanged_rows(app: &mut App, paths: &[PathBuf; 3]) {
    let indices = [row_index(app, &paths[1]), row_index(app, &paths[2])];
    for (index, stars) in indices.into_iter().zip([3, 1]) {
        assert!(app.visible_indices.contains(&index));
        assert_eq!(app.rating_cache.get(&index), Some(&stars));
        assert_eq!(app.get_rating(index), stars);
    }
    let saved = |app: &App| [db_rating(app, &paths[1]), db_rating(app, &paths[2])];
    app.checked.clear();
    app.checked.extend(indices);
    app.apply_rating_edit_to_selection(RatingEdit::Step(RatingStepDirection::Up));
    assert_eq!(saved(app), [4, 2]);
    app.checked.extend(indices);
    app.apply_rating_edit_to_selection(RatingEdit::Assign(5));
    assert_eq!(saved(app), [5, 5]);
    app.apply_meta_undo();
    assert_eq!(saved(app), [4, 2]);
    app.apply_meta_undo();
    assert_eq!(saved(app), [3, 1]);
}

fn exercise_renamed_row(app: &mut App, old: &Path, new: &Path) {
    let new_index = app
        .items
        .iter()
        .position(|item| item.drag_source_path() == Some(new));
    let (index, stale) = match new_index {
        Some(index) => (index, false),
        None => (row_index(app, old), true),
    };
    let saved = |app: &App| [db_rating(app, old), db_rating(app, new)];
    let row = if stale { "old" } else { "new" };
    assert!(app.visible_indices.contains(&index));
    let displayed = app.get_rating(index);
    println!(
        "section1404 row={row} displayed={displayed} migrated={:?}",
        saved(app)
    );
    assert_eq!(displayed, if stale { 0 } else { 5 });
    assert_eq!(saved(app), [0, 5]);

    app.checked.clear();
    app.selected = Some(index);
    app.apply_rating_edit_to_selection(RatingEdit::Step(RatingStepDirection::Up));
    let stepped = saved(app);
    println!("section1404 row={row} step_up={stepped:?}");
    assert_eq!(stepped, if stale { [4, 5] } else { [0, 5] });
    if stale {
        app.apply_meta_undo();
        assert_eq!(saved(app), [0, 5]);
    }

    app.apply_rating_edit_to_selection(RatingEdit::Assign(2));
    let assigned = saved(app);
    println!("section1404 row={row} assign={assigned:?}");
    assert_eq!(assigned, if stale { [2, 5] } else { [0, 2] });

    app.apply_meta_undo();
    let undone = saved(app);
    println!("section1404 row={row} undo={undone:?}");
    assert_eq!(undone, [0, 5]);
}

#[test]
fn section1404_expansion_rename_keeps_rating_edits_and_undo() {
    let (mut app, root, paths) = rated_fixture([5, 3, 1], false);
    let ctx = egui::Context::default();
    open_expansion(&mut app, &ctx, &root);
    assert_initial_ratings(&mut app, &paths, [5, 3, 1]);
    let new = paths[0].with_file_name("renamed.png");
    rename_and_finish(&mut app, &ctx, &paths[0], &new);
    assert!(!app.pending_reload);
    exercise_unchanged_rows(&mut app, &paths);
    exercise_renamed_row(&mut app, &paths[0], &new);
}

#[test]
fn section1404_expansion_rename_keeps_old_name_row_unrated_until_reload() {
    let (mut app, root, paths) = rated_fixture([5, 3, 1], false);
    let ctx = egui::Context::default();
    open_expansion(&mut app, &ctx, &root);
    assert_initial_ratings(&mut app, &paths, [5, 3, 1]);
    let old_index = row_index(&app, &paths[0]);
    let parked = app.build_window_context_for_test(1404003, |owner| {
        owner.items = vec![
            GridItem::Image(paths[2].clone()),
            GridItem::Image(paths[0].clone()),
        ];
        owner.thumbnails = vec![ThumbnailState::Pending; 2];
        owner.image_metas = vec![None; 2];
        owner.items_are_subfolder_expansion_view = true;
        owner.rating_cache = [(0, 1), (1, 5)].into_iter().collect();
    });
    let new = paths[0].with_file_name("renamed.png");
    rename_and_finish(&mut app, &ctx, &paths[0], &new);
    assert_eq!(row_index(&app, &paths[0]), old_index);
    assert!(
        !app.items
            .iter()
            .any(|item| item.drag_source_path() == Some(new.as_path()))
    );
    assert_eq!(
        app.rating_path_key(old_index),
        Some(crate::adjustment_db::normalize_path(&paths[0]))
    );
    assert_row_rating(&mut app, &paths[0], 0);
    assert_eq!(db_rating(&app, &new), 5);
    assert_row_rating(&mut app, &paths[1], 3);
    assert_row_rating(&mut app, &paths[2], 1);
    app.with_viewer_context_state(parked, |owner| {
        assert_eq!(row_index(owner, &paths[2]), 0);
        assert_eq!(row_index(owner, &paths[0]), 1);
        assert_eq!(owner.rating_cache.get(&0), Some(&1));
        assert_eq!(owner.rating_cache.get(&1), Some(&0));
        assert_eq!(owner.get_rating(0), 1);
        assert_eq!(owner.get_rating(1), 0);
    })
    .unwrap();
}

#[test]
fn section1404_cancelled_smart_rename_keeps_rating_edits_and_undo() {
    let ctx = egui::Context::default();
    let (mut app, paths) = smart_fixture(&ctx, [5, 3, 1], [true; 6]);
    let new = paths[0].with_file_name("renamed.png");
    rename_and_finish(&mut app, &ctx, &paths[0], &new);
    cancel_smart_refresh(&mut app);
    exercise_unchanged_rows(&mut app, &paths);
    exercise_renamed_row(&mut app, &paths[0], &new);
}

#[test]
fn section1404_cancelled_smart_rename_keeps_old_membership_until_rebuild() {
    let ctx = egui::Context::default();
    let (mut app, paths) = smart_fixture(&ctx, [5; 3], [false, false, false, false, false, true]);
    let new = paths[0].with_file_name("renamed.png");
    rename_and_finish(&mut app, &ctx, &paths[0], &new);
    cancel_smart_refresh(&mut app);
    // Cancelling a refresh retains the installed membership and count.
    // The old name is still visible until the next membership rebuild.
    assert_eq!(app.visible_indices.len(), 3);
    assert_eq!(app.smart_folder_rule_total(), 3);
    for path in &paths[1..] {
        assert_row_rating(&mut app, path, 5);
    }
    let old_index = row_index(&app, &paths[0]);
    assert_eq!(app.get_rating(old_index), 0);
    assert!(app.visible_indices.contains(&old_index));
}

#[test]
fn section1404_recomputed_smart_membership_keeps_other_five_star_rows() {
    let ctx = egui::Context::default();
    let (mut app, paths) = smart_fixture(&ctx, [5; 3], [false, false, false, false, false, true]);
    let new = paths[0].with_file_name("renamed.png");
    rename_and_finish(&mut app, &ctx, &paths[0], &new);
    cancel_smart_refresh(&mut app);
    // Test the later membership recalculation independently of cancellation.
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices.len(), 2);
    assert_eq!(app.smart_folder_rule_total(), 2);
    for path in &paths[1..] {
        assert_row_rating(&mut app, path, 5);
    }
    let old_index = row_index(&app, &paths[0]);
    assert_eq!(app.get_rating(old_index), 0);
    assert!(!app.visible_indices.contains(&old_index));
}

#[test]
fn section1404_completed_smart_rename_uses_new_key() {
    let ctx = egui::Context::default();
    let (mut app, paths) = smart_fixture(&ctx, [5, 3, 1], [true; 6]);
    let new = paths[0].with_file_name("renamed.png");
    rename_and_finish(&mut app, &ctx, &paths[0], &new);
    assert!(app.smart_folder_busy());
    settle_smart_folder(&mut app, &ctx);
    assert!(app.items_are_smart_folder_view);
    assert_eq!(app.items.len(), 3);
    assert!(
        !app.items
            .iter()
            .any(|item| item.drag_source_path() == Some(paths[0].as_path()))
    );
    assert_row_rating(&mut app, &new, 5);
    assert_row_rating(&mut app, &paths[1], 3);
    assert_row_rating(&mut app, &paths[2], 1);
}

#[test]
fn section1404_physical_rename_reloads_rating() {
    let (mut app, _, paths) = rated_fixture([5, 3, 1], false);
    let ctx = egui::Context::default();
    assert_initial_ratings(&mut app, &paths, [5, 3, 1]);
    let new = paths[0].with_file_name("renamed.png");
    begin_rename(&mut app, &ctx, &paths[0], &new);
    assert!(app.pending_reload);
    app.poll_pending_reload(&ctx);
    super::section375_tests::settle(&mut app, &ctx);
    finish_rename(&mut app, &ctx);
    assert_eq!(db_rating(&app, &paths[0]), 0);
    assert_eq!(db_rating(&app, &new), 5);
    assert_row_rating(&mut app, &new, 5);
    assert_row_rating(&mut app, &paths[1], 3);
    assert_row_rating(&mut app, &paths[2], 1);
}

#[test]
fn section1404_expansion_rename_reuses_old_name_without_restoring_old_rating() {
    let (mut app, root, paths) = rated_fixture([0, 5, 1], false);
    let ctx = egui::Context::default();
    open_expansion(&mut app, &ctx, &root);
    assert_initial_ratings(&mut app, &paths, [0, 5, 1]);
    let c = root.join("renamed-c.png");
    // B -> C, A -> B. The retained B row now refers to the original A.
    rename_and_finish(&mut app, &ctx, &paths[1], &c);
    begin_rename(&mut app, &ctx, &paths[0], &paths[1]);
    finish_rename(&mut app, &ctx);
    assert_row_rating(&mut app, &paths[2], 1);
    let b = row_index(&app, &paths[1]);
    assert_eq!(db_rating(&app, &paths[1]), 0);
    app.checked.clear();
    app.selected = Some(b);
    app.apply_rating_edit_to_selection(RatingEdit::Assign(2));
    assert_eq!(db_rating(&app, &paths[1]), 2);
    app.apply_meta_undo();
    assert_eq!(db_rating(&app, &paths[1]), 0);
    assert_eq!(db_rating(&app, &c), 5);
    assert_row_rating(&mut app, &paths[1], 0);
}

#[test]
fn section1404_expansion_rename_swaps_current_key_ratings() {
    let (mut app, root, paths) = rated_fixture([5, 3, 1], false);
    let ctx = egui::Context::default();
    open_expansion(&mut app, &ctx, &root);
    assert_initial_ratings(&mut app, &paths, [5, 3, 1]);
    let temporary = root.join("temporary.png");
    for (from, to) in [
        (&paths[0], &temporary),
        (&paths[1], &paths[0]),
        (&temporary, &paths[1]),
    ] {
        begin_rename(&mut app, &ctx, from, to);
        finish_rename(&mut app, &ctx);
        assert_row_rating(&mut app, &paths[2], 1);
        for idx in 0..app.items.len() {
            let key = app.rating_path_key(idx).unwrap();
            let stored = app.rating_db.as_ref().unwrap().get(&key);
            assert_eq!(app.get_rating(idx), stored);
        }
    }
    assert_eq!(db_rating(&app, &paths[0]), 3);
    assert_eq!(db_rating(&app, &paths[1]), 5);
    // A miss would step from the unrated baseline to four stars. The reused
    // name at the upper bound must keep its visible five stars.
    let at_bound = row_index(&app, &paths[1]);
    assert_eq!(app.get_rating(at_bound), 5);
    app.checked.clear();
    app.selected = Some(at_bound);
    app.apply_rating_edit_to_selection(RatingEdit::Step(RatingStepDirection::Up));
    assert_eq!(db_rating(&app, &paths[1]), 5);
    // The reused name belongs to the original B. Step from its displayed
    // rating, and verify that undo restores this key's actual prior value.
    let index = row_index(&app, &paths[0]);
    assert_eq!(app.get_rating(index), 3);
    app.checked.clear();
    app.selected = Some(index);
    app.apply_rating_edit_to_selection(RatingEdit::Step(RatingStepDirection::Up));
    assert_eq!(db_rating(&app, &paths[0]), 4);
    assert_eq!(db_rating(&app, &paths[1]), 5);
    app.apply_meta_undo();
    assert_eq!(db_rating(&app, &paths[0]), 3);
    assert_eq!(db_rating(&app, &paths[1]), 5);
}

#[test]
fn section1404_expansion_folder_rename_refreshes_descendants() {
    let (mut app, root, paths) = rated_fixture([5, 3, 1], true);
    let ctx = egui::Context::default();
    let old_folder = paths[0].parent().unwrap().to_path_buf();
    let extra = old_folder.join("extra.png");
    image::RgbImage::new(3, 2).save(&extra).unwrap();
    app.rating_db
        .as_ref()
        .unwrap()
        .set_user_rating(&crate::adjustment_db::normalize_path(&extra), 4, None)
        .unwrap();
    open_expansion(&mut app, &ctx, &root);
    assert_row_rating(&mut app, &paths[0], 5);
    assert_row_rating(&mut app, &extra, 4);
    let new_folder = root.join("renamed-child");
    begin_rename(&mut app, &ctx, &old_folder, &new_folder);
    finish_rename(&mut app, &ctx);
    assert_row_rating(&mut app, &paths[1], 3);
    assert_row_rating(&mut app, &paths[2], 1);
    assert_row_rating(&mut app, &paths[0], 0);
    assert_row_rating(&mut app, &extra, 0);
    assert_eq!(db_rating(&app, &new_folder.join("a.png")), 5);
    assert_eq!(db_rating(&app, &new_folder.join("extra.png")), 4);
}

#[test]
fn section1404_cancelled_smart_book_rename_keeps_unrelated_rating() {
    let (mut app, root, paths) = rated_fixture([5, 3, 1], true);
    let ctx = egui::Context::default();
    app.settings.book_root = Some(root.clone());
    let mut definition = SmartFolderDefinition::new("section1404 book");
    definition.rules.push(SmartFolderRule::new(
        root.clone(),
        true,
        SmartFolderFilter {
            kinds: [crate::settings::FacetItemKind::Image]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    ));
    let id = definition.id;
    app.settings.smart_folders.push(definition);
    app.open_smart_folder_staged(id, false);
    settle_smart_folder(&mut app, &ctx);
    app.finish_page_identity_preparation_for_test();
    assert!(app.items_are_smart_folder_view);
    assert_initial_ratings(&mut app, &paths, [5, 3, 1]);
    app.start_book_rename(&ctx, "child".into(), "renamed-book".into());
    assert!(app.book_structural_op.is_some());
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.book_structural_op.is_some() {
        app.poll_book_structural_op(&ctx);
        assert!(Instant::now() < deadline, "book rename did not finish");
        std::thread::yield_now();
    }
    app.finish_page_identity_preparation_for_test();
    assert!(app.pending_reload);
    app.poll_pending_reload(&ctx);
    cancel_smart_refresh(&mut app);
    exercise_unchanged_rows(&mut app, &paths);
    assert_row_rating(&mut app, &paths[0], 0);
    assert_eq!(db_rating(&app, &paths[0]), 0);
    assert_eq!(db_rating(&app, &root.join("renamed-book/a.png")), 5);
}

#[test]
fn section1404_sparse_refresh_reads_only_matching_rows_per_context() {
    let (mut app, root, paths) = rated_fixture([5, 3, 1], false);
    let ctx = egui::Context::default();
    open_expansion(&mut app, &ctx, &root);
    let parked = app.build_window_context_for_test(1404001, |owner| {
        owner.items = vec![
            GridItem::Image(paths[2].clone()),
            GridItem::Image(paths[0].clone()),
        ];
        owner.thumbnails = vec![ThumbnailState::Pending; 2];
        owner.image_metas = vec![None; 2];
        owner.items_are_subfolder_expansion_view = true;
        owner.rating_cache = [(0, 2), (1, 5)].into_iter().collect();
    });
    let sibling = app.build_window_context_for_test(1404002, |owner| {
        owner.items = vec![GridItem::Image(paths[2].clone())];
        owner.thumbnails = vec![ThumbnailState::Pending];
        owner.image_metas = vec![None];
        owner.items_are_subfolder_expansion_view = true;
        owner.rating_cache.insert(0, 1);
    });
    let matches = removed_path_key_matcher(&paths[..2]);
    for (path, stars) in paths[..2].iter().zip([2, 4]) {
        app.rating_db
            .as_ref()
            .unwrap()
            .set(&crate::adjustment_db::normalize_path(path), stars)
            .unwrap();
    }
    let before = crate::rating_db::read_operations_for_test();
    // Run while a separate window owns the mounted state. Both the parked
    // main and the other window have to keep their own row numbering.
    app.with_viewer_context_state(sibling, |owner| {
        owner.refresh_sparse_rating_caches_for_contexts(&|_| false);
        assert_eq!(crate::rating_db::read_operations_for_test(), before);
        owner.refresh_sparse_rating_caches_for_contexts(&matches);
        assert_eq!(crate::rating_db::read_operations_for_test(), before + 2);
        assert_eq!(owner.rating_cache.get(&0), Some(&1));
        assert_eq!(owner.get_rating(0), 1);
    })
    .unwrap();
    assert_row_rating(&mut app, &paths[0], 2);
    assert_row_rating(&mut app, &paths[1], 4);
    assert_row_rating(&mut app, &paths[2], 1);
    app.with_owner_viewer_context(parked, |owner| {
        assert_eq!(owner.rating_cache.get(&0), Some(&2));
        assert_eq!(owner.rating_cache.get(&1), Some(&2));
    })
    .unwrap();
}

#[test]
fn section1404_failed_sparse_refresh_preserves_session_ratings_and_step() {
    let (mut app, root, paths) = rated_fixture([4, 3, 1], false);
    let ctx = egui::Context::default();
    open_expansion(&mut app, &ctx, &root);
    assert_initial_ratings(&mut app, &paths, [4, 3, 1]);
    let indices = paths.each_ref().map(|path| row_index(&app, path));
    let key = app.rating_path_key(indices[0]).unwrap();
    assert!(app.set_rating(indices[0], 5));
    assert_eq!(db_rating(&app, &paths[0]), 5);
    let writes = app.rating_session_writes.clone();
    assert_eq!(app.rating_session_value_for_key(&key), Some(5));
    assert_eq!(
        app.rating_session_write_seen_generation,
        app.rating_session_write_generation
    );

    // Hide the temporary fixture's table without losing its saved values.
    // Restore the table before the rating edit so a write can succeed.
    let conn = rusqlite::Connection::open(app.tmp.path().join("rating.db")).unwrap();
    conn.execute_batch("ALTER TABLE ratings RENAME TO hidden_ratings")
        .unwrap();
    assert!(
        app.rating_db
            .as_ref()
            .unwrap()
            .get_many_complete(&[key.clone()], app.rating_session_write_generation)
            .is_err()
    );
    app.refresh_rating_cache_after_path_change(&removed_path_key_matcher(&paths[..2]));
    assert_eq!(app.rating_session_writes, writes);
    assert_eq!(app.rating_cache.get(&indices[0]), Some(&5));
    assert!(!app.rating_cache.contains_key(&indices[1]));
    assert_eq!(app.rating_cache.get(&indices[2]), Some(&1));

    conn.execute_batch("ALTER TABLE hidden_ratings RENAME TO ratings")
        .unwrap();
    drop(conn);
    assert_eq!(db_rating(&app, &paths[0]), 5);
    app.checked.clear();
    app.selected = Some(indices[0]);
    app.apply_rating_edit_to_selection(RatingEdit::Step(RatingStepDirection::Up));
    assert_eq!(db_rating(&app, &paths[0]), 5);
    assert_eq!(db_rating(&app, &paths[1]), 3);
    assert_eq!(db_rating(&app, &paths[2]), 1);
    assert_eq!(app.rating_session_writes, writes);
    assert_eq!(app.get_rating(indices[0]), 5);
    assert_eq!(app.get_rating(indices[1]), 0);
    assert_eq!(app.get_rating(indices[2]), 1);
}

#[test]
fn section1404_content_restore_refreshes_only_copy_destination() {
    let (mut app, root, paths) = rated_fixture([5, 3, 1], false);
    let ctx = egui::Context::default();
    open_expansion(&mut app, &ctx, &root);
    let source = crate::adjustment_db::normalize_path(&paths[0]);
    let destination = crate::adjustment_db::normalize_path(&paths[1]);
    let index = row_index(&app, &paths[1]);
    assert!(app.set_rating(index, 2));
    app.rating_db
        .as_ref()
        .unwrap()
        .copy_entry_key(&source, &destination)
        .unwrap();
    app.finish_content_identity_restore(Vec::new(), &[destination].into_iter().collect());
    assert_row_rating(&mut app, &paths[0], 5);
    assert_row_rating(&mut app, &paths[1], 5);
    assert_row_rating(&mut app, &paths[2], 1);
}
