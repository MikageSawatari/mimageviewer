//! Manual reorder must retain the filters that supplied its visible subset.
use super::*;
use crate::folder_order::{FolderOrderMode, FolderOrderRecord, folder_key, physical_item_key};

const NAMES: [&str; 4] = [
    "a-keep-red.png",
    "b-keep-blue.png",
    "c-other-red.png",
    "d-keep-red.png",
];

pub(super) fn fixture(manual: bool) -> (AppTestEnvForTest, PathBuf) {
    let mut app = setup_app_for_test();
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.show_toolbar_search_local = false;
    app.active_quick_folder_slot = None;
    app.settings.sort_order = crate::settings::SortOrder::FileName;
    app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
    let folder = app.tmp.path().join("manual-filter");
    std::fs::create_dir(&folder).unwrap();
    for (index, name) in NAMES.into_iter().enumerate() {
        let rgb = if index == 1 { [0, 0, 255] } else { [255, 0, 0] };
        image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
            .save(folder.join(name))
            .unwrap();
    }
    std::fs::write(folder.join("hidden.txt"), b"inventory only").unwrap();
    app.load_folder(folder.clone());
    app.finish_page_identity_preparation_for_test();
    if manual {
        app.enter_folder_manual_order();
        finish_refresh(&mut app);
    }
    (app, folder)
}

fn keys(app: &App) -> Vec<String> {
    app.items.iter().filter_map(physical_item_key).collect()
}

fn visible_keys(app: &App) -> Vec<String> {
    app.visible_indices
        .iter()
        .map(|&index| physical_item_key(&app.items[index]).unwrap())
        .collect()
}

fn read_record(app: &App, folder: &Path) -> Option<FolderOrderRecord> {
    app.folder_order_handle()
        .unwrap()
        .read(folder)
        .unwrap()
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap()
}

fn finish_filters(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_sidecar_restore(&ctx);
        app.poll_search(&ctx);
        app.poll_color_scan(&ctx);
        if !app.sidecar_restore_active()
            && app.search_pending.is_none()
            && app.color_filter.pending.is_none()
            && app.color_filter_scope_refresh_pending.is_none()
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "manual reorder filter workers did not settle"
        );
        std::thread::yield_now();
    }
}

fn finish_refresh(app: &mut App) {
    finish_refresh_adoption(app, |_| {});
    finish_filters(app);
}

fn finish_refresh_adoption(app: &mut App, before_adopt: impl FnOnce(&mut App)) {
    adopt_refresh(app, before_adopt);
    app.finish_page_identity_preparation_for_test();
}

pub(super) fn adopt_refresh(app: &mut App, before_adopt: impl FnOnce(&mut App)) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_sidecar_restore(&ctx);
        if let Some(ready) = app.poll_folder_pane_open(&ctx) {
            let FolderOpenScanPurpose::CurrentViewOrderRefresh {
                order,
                color_policy,
                reload_owner,
            } = ready.purpose
            else {
                panic!("unexpected folder open purpose");
            };
            before_adopt(app);
            assert!(app.apply_current_view_order_refresh(
                ready.path,
                ready.scan.unwrap(),
                order,
                *reload_owner,
                color_policy,
            ));
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "manual reorder refresh did not finish"
        );
        std::thread::yield_now();
    }
}

#[test]
fn section1182_order_refresh_restores_only_visible_selection() {
    for cursor in [Some(0), Some(1), None] {
        let (mut app, folder) = fixture(false);
        let [a, b, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
        let old = std::time::SystemTime::now() - Duration::from_secs(10 * 86_400);
        for name in &NAMES[2..] {
            std::fs::File::options()
                .write(true)
                .open(folder.join(name))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        app.load_folder_and_finish_for_test(folder.clone());
        app.settings.facet_filter.date_preset = Some(crate::settings::FacetDatePreset::Last3Days);
        app.rebuild_visible_indices();
        assert_eq!(visible_keys(&app), vec![a.clone(), b.clone()]);
        app.checked = [0, 1].into_iter().collect();
        app.move_grid_cursor(cursor, GridCursorIntent::Automatic);

        // The old projection still shows both checked rows; the next scan sees an
        // older timestamp for b, simulating a row falling out of the date filter.
        std::fs::File::options()
            .write(true)
            .open(folder.join(NAMES[1]))
            .unwrap()
            .set_modified(old)
            .unwrap();
        app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
        app.apply_sort_change_reload();
        adopt_refresh(&mut app, |app| {
            assert_eq!(visible_keys(app), vec![a.clone(), b.clone()]);
            assert_eq!(app.checked, HashSet::from([0, 1]));
            assert_eq!(app.selected, cursor);
        });

        // Check the adoption boundary before any subsequent worker can rebuild visibility.
        assert_eq!(keys(&app), vec![d, c, b, a.clone()]);
        assert_eq!(visible_keys(&app), vec![a]);
        let kept = app.visible_indices[0];
        assert_eq!(app.checked, HashSet::from([kept]));
        assert_eq!(app.grid_selection_indices(), vec![kept]);
        let targets = app.collect_checked_delete_targets();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].path(), folder.join(NAMES[0]).as_path());
        assert_eq!(app.selected, cursor.map(|_| kept));
        app.finish_page_identity_preparation_for_test();
    }
}

/// Leave the app at sort adoption, before a later metadata rebuild can prune checks.
pub(crate) fn section1182_adjustment_refresh_fixture() -> (AppTestEnvForTest, PathBuf) {
    let (mut app, folder) = fixture(false);
    let [a, b, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
    assert_eq!(keys(&app), vec![a.clone(), b.clone(), c.clone(), d.clone()]);
    let params = crate::adjustment::AdjustParams {
        brightness: 31.0,
        ..Default::default()
    };
    for idx in 0..3 {
        app.set_page_params(idx, params.clone());
    }
    app.settings
        .facet_filter
        .edits
        .insert(crate::settings::FacetEditFlag::Adjustment);
    app.rebuild_visible_indices();
    assert_eq!(visible_keys(&app), vec![a.clone(), b.clone(), c.clone()]);
    app.checked = [0, 1, 2].into_iter().collect();
    app.move_grid_cursor(Some(1), GridCursorIntent::Automatic);

    app.clear_page_params(1);
    assert!(!app.grid_edit_badges(1).page_override);
    assert_eq!(app.visible_indices, [0, 1, 2]);
    assert_eq!(app.checked.len(), 3);
    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload();
    adopt_refresh(&mut app, |app| {
        assert_eq!(visible_keys(app), vec![a.clone(), b.clone(), c.clone()]);
        assert_eq!(app.checked, HashSet::from([0, 1, 2]));
    });
    assert_eq!(keys(&app), vec![d, c.clone(), b, a.clone()]);
    assert_eq!(visible_keys(&app), vec![c, a]);
    (app, folder)
}

#[test]
fn section1182_order_refresh_operations_only_target_visible_adjustments() {
    let (mut app, folder) = section1182_adjustment_refresh_fixture();
    assert_eq!(app.checked, HashSet::from([1, 3]));
    assert_eq!(app.checked.len(), 2);
    assert!(app.selected.is_some_and(|index| app.idx_visible(index)));
    let expected = vec![folder.join(NAMES[0]), folder.join(NAMES[2])];
    let targets: Vec<_> = app
        .collect_checked_delete_targets()
        .into_iter()
        .map(|target| target.into_path())
        .collect();
    assert_eq!(targets, expected);
    assert_eq!(app.collect_shell_clipboard_paths().unwrap(), expected);
    app.finish_page_identity_preparation_for_test();
}

fn apply_filters(app: &mut App, color: bool, search: bool) {
    let ctx = egui::Context::default();
    if search {
        app.show_search_bar = true;
        app.search_query = "keep".into();
        app.search_target =
            crate::fts_index::SearchTarget::Only(vec![crate::fts_index::SourceKind::Filename]);
        app.search_or_mode = false;
        app.execute_search(&ctx);
        finish_filters(app);
        // A refresh must replay the submitted conditions, not submit this new draft.
        app.search_query = "unsubmitted replacement".into();
    }
    if color {
        app.color_filter.tolerance = crate::color_search::MIN_TOLERANCE;
        app.apply_image_color_filter_from_swatch([255, 0, 0], &ctx);
        finish_filters(app);
        assert!(app.color_filter.applied_scope_signature.is_some());
    }
}

/// Exercise a real sort entry point through scan adoption and color publication.
/// Keep the handler call in its owning module, where its private API is visible.
pub(crate) fn assert_standard_sort_entry_retains_color(apply_sort: impl Fn(&mut App)) {
    for search in [false, true] {
        let (mut app, folder) = fixture(false);
        apply_filters(&mut app, true, search);
        let [a, b, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
        assert_eq!(
            visible_keys(&app),
            if search {
                vec![a.clone(), d.clone()]
            } else {
                vec![a.clone(), c.clone(), d.clone()]
            }
        );
        let generation = app.items_generation;

        apply_sort(&mut app);
        finish_refresh(&mut app);

        assert!(app.items_generation > generation);
        assert_eq!(
            app.settings.sort_order,
            crate::settings::SortOrder::FileNameDesc
        );
        assert_eq!(keys(&app), vec![d.clone(), c.clone(), b, a.clone()]);
        assert!(app.search_filter.is_none());
        assert!(app.color_filter.enabled);
        assert_eq!(app.color_filter.query_rgb, [255, 0, 0]);
        assert_eq!(
            app.color_filter.tolerance,
            crate::color_search::MIN_TOLERANCE
        );
        let scope = app.color_current_scope_signature();
        assert!(scope.is_some());
        assert_eq!(app.color_filter.applied_scope_signature, scope);
        assert_eq!(visible_keys(&app), vec![d, c, a]);
    }
}

fn filtered_reorder_preserves_membership(color: bool, search: bool) {
    let (mut app, folder) = fixture(true);
    let [a, b, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
    let initial = vec![a.clone(), b.clone(), c.clone(), d.clone()];
    assert_eq!(keys(&app), initial);
    assert!(read_record(&app, &folder).is_none());
    apply_filters(&mut app, color, search);
    let (visible, reordered, expected) = match (color, search) {
        (true, false) => (
            vec![a.clone(), c.clone(), d.clone()],
            vec![d.clone(), a.clone(), c.clone()],
            vec![d.clone(), b.clone(), a.clone(), c.clone()],
        ),
        (false, true) => (
            vec![a.clone(), b.clone(), d.clone()],
            vec![d.clone(), a.clone(), b.clone()],
            vec![d.clone(), a.clone(), c.clone(), b.clone()],
        ),
        (true, true) => (
            vec![a.clone(), d.clone()],
            vec![d.clone(), a.clone()],
            vec![d.clone(), b.clone(), c.clone(), a.clone()],
        ),
        _ => unreachable!(),
    };
    assert_eq!(visible_keys(&app), visible);
    let palette_keys = app
        .color_filter
        .palettes
        .map
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    app.move_grid_cursor(Some(0), GridCursorIntent::Automatic);
    app.checked = [
        *app.visible_indices.first().unwrap(),
        *app.visible_indices.last().unwrap(),
    ]
    .into_iter()
    .collect();
    let expected_checked = app
        .checked
        .iter()
        .map(|&index| physical_item_key(&app.items[index]).unwrap())
        .collect::<HashSet<_>>();
    let generation = app.items_generation;
    app.commit_folder_manual_reorder(&reordered);
    let saved = read_record(&app, &folder).unwrap();
    assert!(saved.active);
    assert_eq!(saved.items, expected);
    assert_eq!(keys(&app), initial);
    assert_eq!(app.items_generation, generation);
    finish_refresh(&mut app);
    assert!(app.items_generation > generation);
    assert_eq!(app.folder_order.mode, FolderOrderMode::ManualRecorded);
    assert_eq!(keys(&app), expected);
    assert_eq!(visible_keys(&app), reordered);
    assert_eq!(app.color_filter.enabled, color);
    if color {
        assert_eq!(app.color_filter.query_rgb, [255, 0, 0]);
        assert_eq!(
            app.color_filter.tolerance,
            crate::color_search::MIN_TOLERANCE
        );
        assert!(app.color_filter.applied_scope_signature.is_some());
        assert!(!palette_keys.is_empty());
        assert!(
            palette_keys
                .iter()
                .all(|key| app.color_filter.palettes.map.contains_key(key))
        );
    }
    if search {
        assert!(app.show_search_bar);
        assert_eq!(app.search_query, "unsubmitted replacement");
        let submitted = &app.search_filter.as_ref().unwrap().submitted;
        assert_eq!(submitted.query, "keep");
        assert!(!submitted.or_mode);
        assert!(matches!(
            &submitted.target,
            crate::fts_index::SearchTarget::Only(kinds)
                if kinds.as_slice() == [crate::fts_index::SourceKind::Filename]
        ));
    }
    assert_eq!(
        app.selected
            .and_then(|index| physical_item_key(&app.items[index])),
        Some(a.clone())
    );
    let checked = app
        .checked
        .iter()
        .map(|&index| physical_item_key(&app.items[index]).unwrap())
        .collect::<HashSet<_>>();
    assert_eq!(checked, expected_checked);
    assert!(
        app.folder_order
            .inventory
            .contains(&folder_key(&folder.join("hidden.txt")))
    );
    assert_eq!(read_record(&app, &folder).unwrap().items, expected);
}

#[test]
fn folder_manual_reorder_preserves_image_color_filter_after_refresh() {
    filtered_reorder_preserves_membership(true, false);
}

#[test]
fn folder_manual_reorder_preserves_ctrl_f_filter_and_draft_after_refresh() {
    filtered_reorder_preserves_membership(false, true);
}

#[test]
fn folder_manual_reorder_preserves_intersected_color_and_ctrl_f_filters_after_refresh() {
    filtered_reorder_preserves_membership(true, true);
}

#[test]
fn folder_standard_sort_1206_retains_color_and_clears_ctrl_f() {
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, true);
    assert_eq!(visible_keys(&app).len(), 2);
    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload_with_color_policy(
        CurrentViewOrderRefreshColorPolicy::RetainForSort,
    );
    finish_refresh(&mut app);
    assert!(app.color_filter.enabled);
    assert_eq!(app.color_filter.query_rgb, [255, 0, 0]);
    assert_eq!(
        app.color_filter.tolerance,
        crate::color_search::MIN_TOLERANCE
    );
    let scope = app.color_current_scope_signature();
    assert_eq!(app.color_filter.applied_scope_signature, scope);
    assert!(app.search_filter.is_none());
    let expected = NAMES
        .into_iter()
        .rev()
        .map(|name| folder_key(&folder.join(name)))
        .collect::<Vec<_>>();
    assert_eq!(keys(&app), expected);
    assert_eq!(
        visible_keys(&app),
        vec![
            expected[0].clone(),
            expected[1].clone(),
            expected[3].clone()
        ]
    );
}

#[test]
fn folder_manual_reorder_search_replay_does_not_change_explicit_search_cursor_reset() {
    let (mut app, folder) = fixture(true);
    apply_filters(&mut app, false, true);
    let [a, b, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
    app.move_grid_cursor(Some(0), GridCursorIntent::Automatic);
    app.commit_folder_manual_reorder(&[d.clone(), a.clone(), b]);
    finish_refresh(&mut app);
    assert_eq!(
        app.selected
            .and_then(|index| physical_item_key(&app.items[index])),
        Some(a.clone())
    );
    app.search_query = "red".into();
    app.execute_search(&egui::Context::default());
    finish_filters(&mut app);
    assert_eq!(visible_keys(&app), vec![d, a, c]);
    assert_eq!(app.selected, None);
}

#[test]
fn folder_manual_reorder_ctrl_f_replay_preserves_absent_cursor() {
    let (mut app, folder) = fixture(true);
    apply_filters(&mut app, false, true);
    let [a, b, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
    app.move_grid_cursor(None, GridCursorIntent::Automatic);
    assert_eq!(app.selected, None);
    app.commit_folder_manual_reorder(&[d.clone(), a.clone(), b.clone()]);
    finish_refresh(&mut app);
    assert_eq!(keys(&app), vec![d.clone(), a.clone(), c, b.clone()]);
    assert_eq!(visible_keys(&app), vec![d, a, b]);
    assert_eq!(app.selected, None);
}

fn intersected_reorder_preserves_absent_cursor(missing_palettes: bool) {
    let (mut app, folder) = fixture(true);
    // Warm every item before narrowing the candidate scope with Ctrl+F, so the
    // reuse case cannot start a worker for an item excluded by the old query.
    apply_filters(&mut app, true, false);
    apply_filters(&mut app, true, true);
    let [a, b, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
    let initial = vec![a.clone(), b.clone(), c.clone(), d.clone()];
    let reordered = vec![d.clone(), a.clone()];
    let expected = vec![d.clone(), b, c, a.clone()];
    assert_eq!(keys(&app), initial);
    assert_eq!(visible_keys(&app), vec![a, d]);
    assert_eq!(app.color_filter.palettes.map.len(), NAMES.len());
    let scan_id = app.color_filter.palettes.active_scan_id;
    let generation = app.items_generation;
    app.move_grid_cursor(None, GridCursorIntent::Automatic);
    assert_eq!(app.selected, None);
    app.commit_folder_manual_reorder(&reordered);
    assert_eq!(app.selected, None);
    assert_eq!(keys(&app), initial);
    assert_eq!(app.items_generation, generation);
    assert_eq!(read_record(&app, &folder).unwrap().items, expected);
    finish_refresh_adoption(&mut app, |app| {
        if missing_palettes {
            // Evict at the refresh's adoption boundary, before either filter
            // can replay, to exercise a real color worker and its publication.
            app.color_filter.palettes.map.clear();
        }
    });
    assert_eq!(app.selected, None);
    finish_filters(&mut app);
    assert!(app.items_generation > generation);
    assert_eq!(app.folder_order.mode, FolderOrderMode::ManualRecorded);
    assert_eq!(keys(&app), expected);
    assert_eq!(visible_keys(&app), reordered);
    assert_eq!(app.selected, None);
    assert!(app.checked.is_empty());
    assert!(app.pending_native_drag.is_none());
    assert!(app.color_filter.enabled);
    assert!(app.color_filter.applied_scope_signature.is_some());
    assert_eq!(app.color_filter.query_rgb, [255, 0, 0]);
    assert_eq!(
        app.color_filter.tolerance,
        crate::color_search::MIN_TOLERANCE
    );
    assert_eq!(app.search_filter.as_ref().unwrap().submitted.query, "keep");
    assert_eq!(app.search_query, "unsubmitted replacement");
    assert!(app.show_search_bar);
    assert_eq!(read_record(&app, &folder).unwrap().items, expected);
    if missing_palettes {
        assert!(
            app.color_filter.palettes.active_scan_id > scan_id,
            "missing palettes must be published by a new color worker"
        );
        assert!(!app.color_filter.palettes.map.is_empty());
    } else {
        assert_eq!(
            app.color_filter.palettes.active_scan_id, scan_id,
            "fresh palettes must exercise the synchronous reuse path"
        );
    }
}

#[test]
fn folder_manual_reorder_color_and_ctrl_f_palette_reuse_preserves_absent_cursor() {
    intersected_reorder_preserves_absent_cursor(false);
}

#[test]
fn folder_manual_reorder_color_and_ctrl_f_worker_publication_preserves_absent_cursor() {
    intersected_reorder_preserves_absent_cursor(true);
}

#[test]
fn folder_standard_sort_1206_reuses_palettes_and_publishes_current_scope() {
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, false);
    let [a, _, c, d] = NAMES.map(|name| folder_key(&folder.join(name)));
    assert_eq!(visible_keys(&app), vec![a.clone(), c.clone(), d.clone()]);
    let scan_id = app.color_filter.palettes.active_scan_id;
    let palette_keys = app
        .color_filter
        .palettes
        .map
        .keys()
        .cloned()
        .collect::<HashSet<_>>();
    let generation = app.items_generation;
    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload_with_color_policy(
        CurrentViewOrderRefreshColorPolicy::RetainForSort,
    );
    finish_refresh(&mut app);
    assert!(app.items_generation > generation);
    assert!(app.color_filter.enabled);
    assert_eq!(app.color_filter.query_rgb, [255, 0, 0]);
    assert_eq!(
        app.color_filter.tolerance,
        crate::color_search::MIN_TOLERANCE
    );
    assert_eq!(visible_keys(&app), vec![d, c, a]);
    assert!(app.color_filter.applied_scope_signature.is_some());
    let scope = app.color_current_scope_signature();
    assert_eq!(app.color_filter.applied_scope_signature, scope);
    assert_eq!(app.color_filter.palettes.active_scan_id, scan_id);
    assert_eq!(
        app.color_filter
            .palettes
            .map
            .keys()
            .cloned()
            .collect::<HashSet<_>>(),
        palette_keys
    );
}

#[test]
fn folder_standard_sort_1206_keeps_rating_and_color_intersection() {
    let (mut app, folder) = fixture(false);
    for index in 0..app.items.len() {
        let rating = if index == 2 { 3 } else { 5 };
        let key = app.rating_path_key(index).unwrap();
        app.rating_db.as_ref().unwrap().set(&key, rating).unwrap();
        app.rating_cache.insert(index, rating);
    }
    app.settings.rating_filter = [false, false, false, false, false, true];
    apply_filters(&mut app, true, false);
    let [a, _, _, d] = NAMES.map(|name| folder_key(&folder.join(name)));
    assert_eq!(visible_keys(&app), vec![a.clone(), d.clone()]);
    let scan_id = app.color_filter.palettes.active_scan_id;
    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload_with_color_policy(
        CurrentViewOrderRefreshColorPolicy::RetainForSort,
    );
    finish_refresh(&mut app);
    assert_eq!(visible_keys(&app), vec![d, a]);
    assert_eq!(
        app.settings.rating_filter,
        [false, false, false, false, false, true]
    );
    assert!(app.color_filter.enabled);
    let scope = app.color_current_scope_signature();
    assert_eq!(app.color_filter.applied_scope_signature, scope);
    assert_eq!(app.color_filter.palettes.active_scan_id, scan_id);
}

fn other_folder_1206(app: &AppTestEnvForTest) -> PathBuf {
    let path = app.tmp.path().join("other-color-scope");
    std::fs::create_dir(&path).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([0, 0, 255]))
        .save(path.join("blue.png"))
        .unwrap();
    path
}

#[test]
fn folder_standard_sort_1206_navigation_clears_color() {
    let (mut app, _) = fixture(false);
    let destination = other_folder_1206(&app);
    apply_filters(&mut app, true, false);
    app.load_folder_and_finish_for_test(destination.clone());
    finish_filters(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&destination));
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.palettes.map.is_empty());
    assert_eq!(visible_keys(&app).len(), 1);
}

#[test]
fn folder_standard_sort_1206_stale_order_result_cannot_retain_destination_color() {
    let (mut app, _) = fixture(false);
    let destination = other_folder_1206(&app);
    apply_filters(&mut app, true, false);
    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload_with_color_policy(
        CurrentViewOrderRefreshColorPolicy::RetainForSort,
    );
    // Take the real worker result, then navigate before its adoption boundary.
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let ready = loop {
        if let Some(ready) = app.poll_folder_pane_open(&ctx) {
            break ready;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    };
    let FolderOpenScanPurpose::CurrentViewOrderRefresh {
        order,
        color_policy,
        reload_owner,
    } = ready.purpose
    else {
        panic!("expected order refresh");
    };
    app.load_folder_and_finish_for_test(destination.clone());
    assert!(!app.apply_current_view_order_refresh(
        ready.path,
        ready.scan.unwrap(),
        order,
        *reload_owner,
        color_policy,
    ));
    finish_filters(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&destination));
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.palettes.map.is_empty());
    assert_eq!(visible_keys(&app).len(), 1);
}

#[test]
fn folder_standard_sort_1206_f5_still_clears_color() {
    let (mut app, _) = fixture(false);
    apply_filters(&mut app, true, false);
    let generation = app.items_generation;
    let ctx = egui::Context::default();
    app.reload_top_level_grid(&ctx);
    app.finish_physical_navigation_for_test();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.items_generation == generation {
        app.poll_main_navigation_without_input_for_test(&ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    app.finish_page_identity_preparation_for_test();
    finish_filters(&mut app);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.palettes.map.is_empty());
    assert_eq!(visible_keys(&app).len(), NAMES.len());
}

#[test]
fn folder_standard_sort_1206_stack_sort_still_clears_color() {
    let (mut app, _) = fixture(false);
    finish_filters(&mut app);
    let ctx = egui::Context::default();
    app.toggle_stack_mode();
    app.finish_physical_navigation_for_test();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.stack_view.is_none() {
        app.poll_main_navigation_without_input_for_test(&ctx);
        app.poll_sidecar_restore(&ctx);
        if !app.sidecar_restore_active() {
            app.poll_stack_script(&ctx);
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    apply_filters(&mut app, true, false);
    assert!(app.stack_mode_requested);
    app.settings.sort_order = crate::settings::SortOrder::FileNameDesc;
    app.apply_sort_change_reload_with_color_policy(
        CurrentViewOrderRefreshColorPolicy::RetainForSort,
    );
    finish_refresh(&mut app);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.palettes.map.is_empty());
}

#[test]
fn folder_standard_sort_1206_intent_preserves_presentation_semantics() {
    let ordinary = StartupListIntent::PreservePresentation;
    let sort = StartupListIntent::PhysicalOrderRefresh;
    assert_eq!(sort.materialization_intent(), &ordinary);
    assert!(!ordinary.is_physical_order_refresh());
    assert!(sort.is_physical_order_refresh());
    assert_eq!(sort.enters_folder_list(), ordinary.enters_folder_list());
    assert_eq!(sort.imports_sidecars(), ordinary.imports_sidecars());
    assert_eq!(
        sort.replaces_deferred_startup_open(),
        ordinary.replaces_deferred_startup_open()
    );
    assert_eq!(
        sort.captures_list_departure(),
        ordinary.captures_list_departure()
    );
    let wrapped = StartupListIntent::InternalHydration(Box::new(sort));
    assert_eq!(wrapped.materialization_intent(), &ordinary);
    assert!(wrapped.is_physical_order_refresh());
}

#[test]
fn folder_standard_sort_1206_plain_preserve_presentation_still_clears_color() {
    let (mut app, folder) = fixture(false);
    apply_filters(&mut app, true, false);
    let scan = app.folder_scan_policy().scan(&folder, None).unwrap();
    let owner = app.current_folder_reload_owner(&folder);
    assert!(app.load_folder_with_scan_owned_and_finish_for_test(
        folder,
        Some(scan),
        owner,
        StartupListIntent::PreservePresentation,
    ));
    finish_filters(&mut app);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.palettes.map.is_empty());
}

mod color_refresh_ready;
mod sort_reload_origin;
