//! §1.1322: filling in the basis of a crop saved before v3.0.0 must never bring back a crop
//! that another window has changed or removed since this window read it.

use super::edit_preview_retention_tests::retention_spread_fixture;
use crate::app::App;
use crate::export_crop::{CropAspectMode, CropRect, CropSettings};
use std::sync::Arc;

const IDX: usize = 0;

fn legacy_crop() -> CropSettings {
    CropSettings {
        rect: CropRect {
            min_x: 1.0,
            min_y: 1.0,
            max_x: 3.0,
            max_y: 5.0,
        },
        aspect_mode: CropAspectMode::Free,
        source_size: None,
    }
}

fn seed_legacy_row(app: &mut App) -> String {
    let legacy = legacy_crop();
    let key = app.page_path_key(IDX).unwrap();
    app.settings.sidecar_backup_enabled = true;
    app.export_crop_db
        .as_ref()
        .unwrap()
        .set(&key, legacy)
        .unwrap();
    app.with_sidecar_mut(IDX, move |sidecar, rel| {
        sidecar.set_export_crop(rel, legacy)
    });
    app.export_crop_page_settings.insert(IDX, legacy);
    app.export_crop_pages.insert(IDX);
    app.export_crop_page_keys.insert(key.clone());
    key
}

fn stored(app: &App, key: &str) -> Option<CropSettings> {
    app.export_crop_db.as_ref().unwrap().get(key)
}

fn mirrored(app: &App) -> Option<CropSettings> {
    let (folder, rel) = app.sidecar_coords(IDX).unwrap();
    app.sidecars
        .get(&folder)
        .and_then(|sidecar| sidecar.items().get(&rel))
        .and_then(|entry| entry.export_crop)
}

/// The other window read the row while it was still in the old format.
fn stale_window(app: &mut App) -> crate::app::viewer_context_registry::ViewerContextId {
    let folder = app.current_folder.clone();
    let items = app.items.clone();
    let page = match app.fs_cache.get(&IDX) {
        Some(crate::app::FsCacheEntry::Static { tex, pixels, .. }) => {
            (tex.clone(), Arc::clone(pixels))
        }
        _ => panic!("fixture page must be resident"),
    };
    app.build_window_context_for_test(1322, |mounted| {
        mounted.current_folder = folder;
        mounted.visible_indices = (0..items.len()).collect();
        mounted.details_order = mounted.visible_indices.clone();
        mounted.image_metas = vec![Some((1, 5)); items.len()];
        mounted.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; items.len()];
        mounted.items = items;
        mounted.fullscreen_idx = Some(IDX);
        mounted.fs_cache.insert(
            IDX,
            crate::app::FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex: page.0,
                pixels: page.1,
                source_dims: Some([4, 6]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        mounted.export_crop_page_settings.insert(IDX, legacy_crop());
        mounted.export_crop_pages.insert(IDX);
    })
}

#[test]
fn legacy_crop_adoption_display_in_stale_window_keeps_other_windows_change() {
    let replacement = CropRect {
        min_x: 0.0,
        min_y: 2.0,
        max_x: 2.0,
        max_y: 6.0,
    };
    for changed in [
        None,
        Some(CropSettings::authored(
            replacement,
            CropAspectMode::Free,
            [4, 6],
        )),
    ] {
        // Displaying, and taking the saved range for an export or copy, are not edits.
        for (route, show) in [
            (
                "display",
                (|app: &mut App| app.export_crop_for_idx(IDX, [4, 6]).map(|crop| crop.rect))
                    as fn(&mut App) -> Option<CropRect>,
            ),
            ("export", |app: &mut App| {
                app.export_crop_rect_for_pixels(IDX, [4, 6])
            }),
        ] {
            let mut env = retention_spread_fixture();
            let app = &mut env.app;
            let key = seed_legacy_row(app);
            let stale = stale_window(app);

            app.set_export_crop_for_idx(IDX, changed, [4, 6]);
            assert_eq!(stored(app, &key), changed);
            assert_eq!(mirrored(app), changed);

            let shown = app
                .with_viewer_context(stale, |mounted| show(mounted))
                .unwrap();
            assert_eq!(
                shown,
                Some(legacy_crop().rect),
                "the stale window keeps showing what it read: {route}"
            );
            assert_eq!(stored(app, &key), changed, "database: {route}");
            assert_eq!(mirrored(app), changed, "mimageviewer.dat: {route}");
        }
    }
}

#[test]
fn legacy_crop_adoption_still_fixes_the_basis_of_an_unchanged_row() {
    // Why the basis has to be stored: a PDF page has no fixed pixel size. The window, the zoom
    // and the export each render it differently, so an unrecorded basis would move the crop.
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let key = seed_legacy_row(app);
    let adopted = CropSettings {
        source_size: Some([4, 6]),
        ..legacy_crop()
    };
    assert_eq!(app.export_crop_for_idx(IDX, [4, 6]), Some(adopted));
    assert_eq!(stored(app, &key), Some(adopted));
    assert_eq!(mirrored(app), Some(adopted));

    // A later open reads the row and renders the page four times larger.
    let reread = stored(app, &key).unwrap();
    assert_eq!(
        reread
            .with_legacy_source_size([16, 24])
            .scaled_to([16, 24])
            .rect,
        CropRect {
            min_x: 4.0,
            min_y: 4.0,
            max_x: 12.0,
            max_y: 20.0,
        },
        "the same region must stay selected at another raster size"
    );
    assert_ne!(
        legacy_crop().scaled_to([16, 24]).rect,
        reread.scaled_to([16, 24]).rect,
        "without a stored basis the region would move"
    );
}

/// Adding a page to a book fills the basis in on a worker, which reaches the database only.
fn adopt_as_book_worker(app: &App, key: &str, size: [usize; 2]) -> CropSettings {
    let adopted = legacy_crop().with_legacy_source_size(size);
    assert_eq!(adopted.source_size, Some(size));
    let db = app.export_crop_db.as_ref().unwrap();
    assert!(db.adopt_source_size(key, legacy_crop(), adopted).unwrap());
    adopted
}

#[test]
fn legacy_crop_adoption_mirrors_a_basis_the_book_worker_already_stored() {
    let mut env = retention_spread_fixture();
    let app = &mut env.app;
    let key = seed_legacy_row(app);
    // A PDF page is rendered larger for the book than on screen.
    let by_worker = adopt_as_book_worker(app, &key, [16, 24]);
    assert_eq!(mirrored(app), Some(legacy_crop()));

    let shown = app.export_crop_for_idx(IDX, [4, 6]).unwrap();

    assert_eq!(shown.source_size, Some([4, 6]));
    assert_eq!(stored(app, &key), Some(by_worker));
    assert_eq!(
        mirrored(app),
        Some(by_worker),
        "the backup holds what the database holds, basis included"
    );

    // Only the first display settles the basis. Every later frame leaves both stores alone: a
    // second look at the database would find this row and mirror it.
    let later = CropSettings {
        rect: CropRect {
            min_x: 0.0,
            ..legacy_crop().rect
        },
        ..by_worker
    };
    app.export_crop_db
        .as_ref()
        .unwrap()
        .set(&key, later)
        .unwrap();
    for _ in 0..3 {
        assert_eq!(app.export_crop_for_idx(IDX, [4, 6]), Some(shown));
    }
    assert_eq!(stored(app, &key), Some(later));
    assert_eq!(mirrored(app), Some(by_worker));
}

#[test]
fn legacy_crop_adoption_mirrors_only_a_stored_basis() {
    let changed_without_basis = CropSettings {
        rect: CropRect {
            min_x: 0.0,
            ..legacy_crop().rect
        },
        ..legacy_crop()
    };
    for case in ["removed", "no basis", "backup off", "unreadable"] {
        let mut env = retention_spread_fixture();
        let app = &mut env.app;
        let key = seed_legacy_row(app);
        match case {
            "removed" => app.export_crop_db.as_ref().unwrap().remove(&key).unwrap(),
            "no basis" => app
                .export_crop_db
                .as_ref()
                .unwrap()
                .set(&key, changed_without_basis)
                .unwrap(),
            "backup off" => {
                adopt_as_book_worker(app, &key, [16, 24]);
                app.settings.sidecar_backup_enabled = false;
            }
            "unreadable" => {
                let path = crate::data_dir::get().join("export_crop.db");
                let damaged = rusqlite::Connection::open(path)
                    .unwrap()
                    .execute(
                        "UPDATE export_crop_pages SET max_x = 'damaged', source_width = 16,
                         source_height = 24 WHERE page_path = ?1",
                        [&key],
                    )
                    .unwrap();
                assert_eq!(damaged, 1);
                let db = app.export_crop_db.as_ref().unwrap();
                assert!(db.get_checked(&key).is_err());
            }
            _ => unreachable!(),
        }
        let before = stored(app, &key);

        assert!(app.export_crop_for_idx(IDX, [4, 6]).is_some(), "{case}");

        assert_eq!(stored(app, &key), before, "{case}");
        assert_eq!(mirrored(app), Some(legacy_crop()), "{case}");
    }
}
