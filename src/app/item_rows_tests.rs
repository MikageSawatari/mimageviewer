use super::*;
use crate::app::page_edit_snapshot::{PageEditSnapshot, PageKeyOrder};
use local_adjust_core::{LocalAdjustmentLayer, LocalAdjustmentLayers, LocalEffect, LocalMask};

fn document(name: &str) -> LocalAdjustmentLayers {
    LocalAdjustmentLayers::new(vec![LocalAdjustmentLayer::new(
        name,
        LocalMask::Full,
        LocalEffect::None,
    )])
}

fn seed(app: &mut App) -> Vec<GridItem> {
    let root = crate::data_dir::get().join("row-boundary");
    app.current_folder = Some(root.clone());
    let rows = vec![
        GridItem::Image(root.join("old.png")),
        GridItem::Image(root.join("other.png")),
    ];
    app.items = rows.clone();
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.image_metas = vec![None; 2];
    app.visible_indices = vec![0, 1];
    app.page_edit_snapshot = Some(Box::new(PageEditSnapshot {
        order: Arc::new(PageKeyOrder::from_items(&rows).unwrap()),
        ..Default::default()
    }));
    rows
}

#[test]
fn stale_context_edit_1321_rating_refresh_and_snapshot_roundtrip_reproject_pending() {
    for snapshot in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        let rows = seed(&mut app);
        let target = app.page_adjustment_target_for_idx(0).unwrap();
        app.set_local_adjust_layers_for_target(&target, document("pending"));
        if snapshot {
            app.visible_indices = vec![1, 0];
            app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            assert_eq!(app.items, vec![rows[1].clone(), rows[0].clone()]);
        } else {
            app.items_are_rating_view = true;
            let stamp = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
            let items = vec![rows[1].clone(), rows[0].clone()];
            let snapshot = PageEditSnapshot {
                order: Arc::new(PageKeyOrder::from_items(&items).unwrap()),
                stamp: Some(stamp),
                ..Default::default()
            };
            app.apply_rating_membership_view_result(crate::rating_view::RatingViewBuildResult {
                stars: 3,
                rows: Vec::new(),
                skipped: 0,
                visibility_notice: None,
                prepared: Some(crate::rating_view::RatingViewPreparedItems {
                    items,
                    image_metas: vec![None; 2],
                    existing_keys: Default::default(),
                    pin_map: Default::default(),
                    video_items: Vec::new(),
                    video_thumb_overrides: Default::default(),
                    page_edits: page_edit_snapshot::StablePageEditProjection {
                        snapshot,
                        projection: Default::default(),
                        stamp,
                    },
                    rating_stamp: stamp,
                    tag_stamp: stamp,
                    rating_cache: Default::default(),
                    tags_cache: Default::default(),
                }),
            });
        }
        assert!(!app.local_adjust_page_layers.contains_key(&0));
        assert_eq!(app.local_adjust_page_layers[&1][0].name, "pending");
        if snapshot {
            app.deactivate_snapshot();
            assert_eq!(app.items, rows);
            assert_eq!(app.local_adjust_page_layers[&0][0].name, "pending");
            assert!(!app.local_adjust_page_layers.contains_key(&1));
        }
        app.finish_local_adjust_writes();
    }
}

fn seed_every_positional_owner(app: &mut App, idx: usize) {
    app.local_adjust_page_layers.insert(idx, document("stale"));
    app.local_adjust_selected_layers.insert(idx, 3);
    app.local_adjust_load_states
        .insert("stale".into(), LocalAdjustLoadState::Requested);
    app.adjustment_page_params.insert(idx, Default::default());
    app.export_crop_page_settings.insert(
        idx,
        crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 1.0,
                max_y: 1.0,
            },
            aspect_mode: Default::default(),
            source_size: Some([2, 2]),
        },
    );
    app.export_crop_pages.insert(idx);
    app.view_trim_page_overrides.insert(idx, Default::default());
    app.view_trim_dirty_page_overrides.insert(idx);
    app.local_adjust_pages.insert(idx);
    app.mask_pages.insert(idx);
    app.conceal_pages.insert(idx);
    app.comic_pages.insert(idx);
}

#[test]
fn stale_context_edit_1321_replace_keeps_values_only_where_the_same_page_stays() {
    let mut app = crate::app::setup_app_for_test();
    let rows = seed(&mut app);
    seed_every_positional_owner(&mut app, 0);
    seed_every_positional_owner(&mut app, 1);
    let crop = app.export_crop_page_settings[&0];
    // Row 0 keeps its page; row 1 becomes a different page on the same index.
    let replacement = GridItem::Image(app.current_folder.clone().unwrap().join("new.png"));
    app.replace_item_rows(vec![rows[0].clone(), replacement], RowPageEdits::Reset);
    let only_first = std::collections::HashSet::from([0]);
    assert_eq!(app.export_crop_page_settings.get(&0), Some(&crop));
    assert!(!app.export_crop_page_settings.contains_key(&1));
    assert!(app.adjustment_page_params.contains_key(&0));
    assert!(!app.adjustment_page_params.contains_key(&1));
    assert!(app.view_trim_page_overrides.contains_key(&0));
    assert!(!app.view_trim_page_overrides.contains_key(&1));
    for pages in [
        &app.export_crop_pages,
        &app.mask_pages,
        &app.conceal_pages,
        &app.comic_pages,
        &app.local_adjust_pages,
    ] {
        assert_eq!(pages, &only_first);
    }
    // The page is still marked, so its layers reload from the database when needed.
    assert!(app.local_adjust_page_layers.is_empty());
    assert!(app.local_adjust_selected_layers.is_empty());
    assert!(app.local_adjust_load_states.is_empty());
    assert!(app.view_trim_dirty_page_overrides.is_empty());
    assert!(app.page_edit_snapshot.is_none());

    // The same pages on exchanged rows must not hand a value to the other page.
    app.replace_item_rows(vec![rows[1].clone(), rows[0].clone()], RowPageEdits::Reset);
    assert!(app.export_crop_page_settings.is_empty());
    assert!(app.adjustment_page_params.is_empty());
    assert!(app.view_trim_page_overrides.is_empty());
    for pages in [
        &app.export_crop_pages,
        &app.mask_pages,
        &app.conceal_pages,
        &app.comic_pages,
        &app.local_adjust_pages,
    ] {
        assert!(pages.is_empty());
    }
}

#[test]
fn stale_context_edit_1321_replace_compares_page_keys_row_by_row() {
    let mut app = crate::app::setup_app_for_test();
    let rows = seed(&mut app);
    let pdf = |content_type| GridItem::PdfPage {
        pdf_path: "C:/row-boundary/book.pdf".into(),
        page_num: 1,
        content_type,
    };
    let folder = GridItem::Folder("C:/row-boundary/folder".into());
    // The first page is listed twice, and a PDF page can learn its content type later.
    // A row without page data owns no page edit.
    app.items = vec![rows[0].clone(), rows[0].clone(), pdf(None), folder.clone()];
    for idx in 0..4 {
        seed_every_positional_owner(&mut app, idx);
    }
    let resolved = pdf(Some(crate::pdf_loader::PdfPageContentType::Vector));
    assert_ne!(app.items[2], resolved);
    app.replace_item_rows(
        vec![rows[1].clone(), rows[0].clone(), resolved, folder],
        RowPageEdits::Reset,
    );
    let kept = std::collections::HashSet::from([1, 2]);
    assert_eq!(app.export_crop_pages, kept);
    assert_eq!(app.mask_pages, kept);
}

#[test]
fn stale_context_edit_1321_replace_discards_every_positional_owner_before_reprojecting() {
    let mut app = crate::app::setup_app_for_test();
    let rows = seed(&mut app);
    seed_every_positional_owner(&mut app, 0);
    app.schedule_row_page_edit_prepare(0, None);
    let generation = app.items_generation;
    let old = app.replace_item_rows(vec![rows[1].clone()], RowPageEdits::Reset);
    assert_eq!(old, rows);
    assert_eq!(app.items_generation, generation + 1);
    assert!(app.page_edit_snapshot.is_none());
    assert!(app.page_edit_reconcile_pending.is_none());
    assert!(app.local_adjust_page_layers.is_empty());
    assert!(app.local_adjust_selected_layers.is_empty());
    assert!(app.local_adjust_load_states.is_empty());
    assert!(app.adjustment_page_params.is_empty());
    assert!(app.export_crop_page_settings.is_empty());
    assert!(app.export_crop_pages.is_empty());
    assert!(app.view_trim_page_overrides.is_empty());
    assert!(app.view_trim_dirty_page_overrides.is_empty());
    assert!(app.local_adjust_pages.is_empty());
    assert!(app.mask_pages.is_empty());
    assert!(app.conceal_pages.is_empty());
    assert!(app.comic_pages.is_empty());
}

#[test]
fn stale_context_edit_1321_pending_write_follows_rows_and_wins_over_carry_and_rehydrate() {
    let mut app = crate::app::setup_app_for_test();
    let rows = seed(&mut app);
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    app.set_local_adjust_layers_for_target(&target, document("pending"));
    let mut edits = CarriedPageEdits {
        projection: PageEditProjection::default(),
        local_documents: Default::default(),
        selected_layers: Default::default(),
    };
    edits.local_documents.insert(1, document("older parent"));
    app.replace_item_rows(
        vec![rows[1].clone(), rows[0].clone()],
        RowPageEdits::Carry(Box::new(edits)),
    );
    assert!(!app.local_adjust_page_layers.contains_key(&0));
    assert_eq!(app.local_adjust_page_layers[&1][0].name, "pending");
    let root = app.current_folder.clone().unwrap();
    app.rehydrate_page_edit_state_for_current_items(&root);
    assert!(!app.local_adjust_page_layers.contains_key(&0));
    assert_eq!(app.local_adjust_page_layers[&1][0].name, "pending");
    app.finish_local_adjust_writes();
}

#[test]
fn stale_context_edit_1321_tail_rows_preserve_prefix_edits_order_and_generation() {
    let mut app = crate::app::setup_app_for_test();
    let rows = seed(&mut app);
    app.local_adjust_page_layers.insert(0, document("prefix"));
    app.local_adjust_selected_layers.insert(0, 2);
    let generation = app.items_generation;
    let key = app.page_path_key(0).unwrap();
    let tail = GridItem::Image(app.current_folder.as_ref().unwrap().join("tail.png"));
    app.push_tail_item_row(tail);
    let order = &app.page_edit_snapshot.as_ref().unwrap().order;
    assert_eq!(order.len(), 3);
    assert_eq!(order.key_at(0), Some(key.as_str()));
    assert_eq!(order.key_at(2), app.page_path_key(2).as_deref());
    app.restore_direct_media_item_rows(rows.clone());
    assert_eq!(app.items, rows);
    assert_eq!(app.page_edit_snapshot.as_ref().unwrap().order.len(), 2);
    assert_eq!(app.local_adjust_page_layers[&0][0].name, "prefix");
    assert_eq!(app.local_adjust_selected_layers[&0], 2);
    assert_eq!(app.items_generation, generation);
}

#[test]
fn stale_context_edit_1321_tail_row_extends_only_a_filled_order() {
    let mut app = crate::app::setup_app_for_test();
    let rows = seed(&mut app);
    app.page_edit_snapshot = Some(Box::new(PageEditSnapshot::default()));
    app.push_tail_item_row(rows[0].clone());
    let order = &app.page_edit_snapshot.as_ref().unwrap().order;
    assert_eq!((order.len(), order.key_at(0)), (0, None));

    app.replace_item_rows(Vec::new(), RowPageEdits::Reset);
    app.page_edit_snapshot = Some(Box::new(PageEditSnapshot {
        order: Arc::new(PageKeyOrder::from_items(&[]).unwrap()),
        ..Default::default()
    }));
    app.push_tail_item_row(rows[0].clone());
    let order = &app.page_edit_snapshot.as_ref().unwrap().order;
    assert_eq!(order.key_at(0), app.page_path_key(0).as_deref());
    assert!(order.key_at(0).is_some());
}

#[test]
fn stale_context_edit_1321_diverged_direct_basis_restores_saved_rows_and_reindexes_edits() {
    let mut app = crate::app::setup_app_for_test();
    let saved = seed(&mut app);
    app.remove_items_batch(&[0]);
    app.local_adjust_page_layers.insert(0, document("survivor"));
    app.local_adjust_selected_layers.insert(0, 2);
    app.conceal_pages.insert(0);
    app.restore_direct_media_item_rows(saved.clone());
    assert_eq!(app.items, saved);
    assert!(!app.local_adjust_page_layers.contains_key(&0));
    assert_eq!(app.local_adjust_page_layers[&1][0].name, "survivor");
    assert_eq!(app.local_adjust_selected_layers.get(&0), None);
    assert_eq!(app.local_adjust_selected_layers[&1], 2);
    assert_eq!(app.conceal_pages, std::collections::HashSet::from([1]));
    assert!(app.page_edit_snapshot.is_none());
}

// Preserve byte positions while hiding literals and comments from the source audit.
fn code_only(source: &str) -> String {
    let literals = regex::Regex::new(r####"(?s)//[^\n]*|/\*.*?\*/|r###".*?"###|r##".*?"##|r#".*?"#|r".*?"|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\\n])'"####).unwrap();
    literals
        .replace_all(source, |capture: &regex::Captures<'_>| {
            " ".repeat(capture[0].len())
        })
        .into_owned()
}

fn production_code(source: &str) -> String {
    let mut code = code_only(source).into_bytes();
    let attributes = regex::Regex::new(r"#\s*\[\s*cfg\s*\(([^\]]*)\)\s*\]").unwrap();
    let initial = String::from_utf8(code.clone()).unwrap();
    for attribute in attributes.captures_iter(&initial) {
        if !regex::Regex::new(r"\btest\b")
            .unwrap()
            .is_match(&attribute[1])
            || attribute[1].contains("not(test)")
            // Including `all(windows, any(test, feature = ".."))`: that code also ships.
            || attribute[1].contains("any(")
        {
            continue;
        }
        let start = attribute.get(0).unwrap().start();
        if code[start] != b'#' {
            continue;
        }
        let mut end = attribute.get(0).unwrap().end();
        // Attributes may precede a function, module, macro invocation, use or static.
        let mut parens = 0usize;
        let mut brackets = 0usize;
        let mut angles = 0usize;
        while end < code.len() {
            let byte = code[end];
            if parens == 0 && brackets == 0 && angles == 0 && matches!(byte, b'{' | b';' | b',') {
                break;
            }
            match byte {
                b'(' => parens += 1,
                b')' => parens = parens.saturating_sub(1),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'<' if parens == 0 && brackets == 0 => angles += 1,
                b'>' if parens == 0 && brackets == 0 => angles = angles.saturating_sub(1),
                _ => {}
            }
            end += 1;
        }
        if code.get(end) == Some(&b'{') {
            let mut depth = 1;
            end += 1;
            while end < code.len() && depth != 0 {
                match code[end] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                end += 1;
            }
        } else {
            end = (end + 1).min(code.len());
        }
        code[start..end].fill(b' ');
    }
    String::from_utf8(code).unwrap()
}

#[test]
fn stale_context_edit_1321_source_audit_keeps_production_after_nested_test_items() {
    let source = r###"
        #[cfg(test)]
        mod hidden {
            #[cfg(test)] fn nested() { self.items.clear(); }
        }
        #[cfg(all(test, windows))]
        fn hidden_windows() { self.items.push(fake); }
        #[cfg(any(test, feature = "test-script"))]
        fn feature_production(&mut self) { self.items.push(real); }
        #[cfg(all(windows, any(test, feature = "test-script")))]
        fn nested_feature_production(&mut self) { self.items.push(real); }
        fn production(&mut self) { self.items.clear(); }
    "###;
    let code = production_code(source);
    assert!(!code.contains("hidden"));
    assert!(!code.contains("fn nested("));
    assert!(code.contains("fn production"));
    assert!(code.contains("fn feature_production"));
    assert!(code.contains("fn nested_feature_production"));
    assert_eq!(code.matches("self.items.clear()").count(), 1);
}

#[test]
fn stale_context_edit_1321_only_named_row_owners_mutate_items_in_production() {
    // file, function, reason. Every entry must also be exercised by an actual mutation.
    let allowed = [
        (
            "item_rows.rs",
            "replace_item_rows",
            "the wholesale adoption boundary",
        ),
        (
            "item_rows.rs",
            "push_tail_item_row",
            "append without reindexing the prefix",
        ),
        (
            "item_rows.rs",
            "truncate_item_rows",
            "cut the order and rows together",
        ),
        (
            "app.rs",
            "remove_items_batch",
            "shifts all page indices and removes the same order entries",
        ),
        (
            "app.rs",
            "load_zip_as_folder_with_root_grid_authority_for_cause",
            "enumeration loading placeholder, not adopted rows",
        ),
        (
            "smart_folder.rs",
            "take_visible_smart_folder_grid",
            "moves the entire retained parent grid",
        ),
        (
            "smart_folder.rs",
            "remove_paths",
            "SmartFolderPreparedGrid, not App; removes parked grid rows and remaps its values",
        ),
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    // Other App methods live directly under src; their own `items` owners are not App's.
    let mut files = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .filter(|path| {
            let source = std::fs::read_to_string(path).unwrap();
            source.contains("impl App {") || source.contains("impl crate::app::App {")
        })
        .collect::<Vec<_>>();
    assert!(files.contains(&root.join("app.rs")));
    let mut directories = vec![root.join("app")];
    while let Some(dir) = directories.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            if name == "tests"
                || name.ends_with("_tests")
                || name == "tests.rs"
                || name.ends_with("_tests.rs")
                || name.ends_with("_test_support.rs")
                || name == "fs_load_test_probe.rs"
            {
                continue;
            }
            if path.is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    let writes = regex::Regex::new(r"\b(?:self|app|owner|context|bundle)\s*\.\s*items\s*(?:=[^=]|\[[^\]]*\]\s*=[^=]|\.\s*(?:clone_from|push|insert|remove|truncate|clear|retain|retain_mut|extend|append|drain|splice|resize|resize_with|pop|swap_remove|split_off|swap|reverse|rotate_left|rotate_right|sort|sort_by|sort_by_key|sort_by_cached_key|sort_unstable|sort_unstable_by|sort_unstable_by_key|dedup|dedup_by|dedup_by_key|fill|fill_with|copy_from_slice|clone_from_slice)\s*\()|&\s*mut\s+(?:self|app|owner|context|bundle)\s*\.\s*items\b").unwrap();
    let functions = regex::Regex::new(r"\bfn\s+(\w+)\s*[<(]").unwrap();
    let mut seen = std::collections::HashMap::new();
    for path in files {
        let code = production_code(&std::fs::read_to_string(&path).unwrap());
        for mutation in writes.find_iter(&code) {
            let function = functions
                .captures_iter(&code[..mutation.start()])
                .last()
                .unwrap()[1]
                .to_owned();
            let file = path.file_name().unwrap().to_str().unwrap();
            assert!(
                allowed
                    .iter()
                    .any(|&(f, name, reason)| f == file && name == function && !reason.is_empty()),
                "unowned row mutation: {}::{function}",
                path.display()
            );
            *seen.entry((file.to_owned(), function)).or_insert(0) += 1;
        }
    }
    for (file, function, _) in allowed {
        assert_eq!(
            seen.get(&(file.to_owned(), function.to_owned())),
            Some(&1),
            "removed or expanded exception: {file}::{function}"
        );
    }
}
