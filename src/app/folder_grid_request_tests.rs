use super::*;
use crate::file_type_visibility::FileTypeVisibility;
use crate::folder_thumb_pins::{FileKind, FolderPin, FolderPinSource, FolderThumbPinDb};
use crate::settings::{FolderThumbLayout, SortOrder};

fn request(
    item: &GridItem,
    pins: &HashMap<String, FolderPin>,
    pin_db: Option<&FolderThumbPinDb>,
    container: Option<&Path>,
    full: bool,
    visibility: &FileTypeVisibility,
    scope: &crate::cover_auto_crop::CoverAutoCropScope,
    layout: FolderThumbLayout,
) -> LoadRequest {
    make_load_request_with_layout(
        item,
        0,
        17,
        23,
        false,
        None,
        Some(SortOrder::Numeric),
        3,
        pins,
        &HashMap::new(),
        None,
        container,
        pin_db,
        None,
        full,
        visibility,
        scope,
        layout,
        false,
    )
    .unwrap()
}

fn key(request: &LoadRequest) -> String {
    crate::thumb_loader::cache_key_for_request(request)
        .unwrap()
        .into_owned()
}

#[test]
fn folder_grid_request_and_retention_share_filtered_uncropped_key() {
    let item = GridItem::Folder(PathBuf::from(r"C:\shelf\book"));
    let pins = HashMap::new();
    let mut visibility = FileTypeVisibility::default();
    visibility.excluded_extensions.insert("png".into());
    let scope = crate::cover_auto_crop::CoverAutoCropScope::for_identity(Some(
        crate::cover_auto_crop::AutoCropIdentity::new(crate::settings::ReadingDirection::Rtl),
    ));
    for full in [false, true] {
        let req = request(
            &item,
            &pins,
            None,
            None,
            full,
            &visibility,
            &scope,
            FolderThumbLayout::Grid4,
        );
        assert!(req.folder_grid);
        assert!(req.auto_cover_crop.is_none());
        let cache_key = key(&req);
        assert!(cache_key.starts_with("folderthumb:grid4-v1:"));
        assert!(cache_key.contains("|types:"));
        assert!(!cache_key.contains("|autocrop:"));
        let keep = folder_thumb_existing_keys_for_with_layout(
            &item,
            Some((17, 23)),
            &pins,
            None,
            Some(SortOrder::Numeric),
            3,
            full,
            &visibility,
            cover_auto_crop_for_item(&scope, &item, None, None),
            FolderThumbLayout::Grid4,
            None,
            false,
        );
        assert_eq!(keep, vec![cache_key]);
    }
}

#[test]
fn folder_grid_registered_pin_routes_keep_released_single_keys() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("book");
    let child = folder.join("child");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(folder.join("cover.jpg"), b"metadata").unwrap();
    std::fs::write(child.join("cover.jpg"), b"metadata").unwrap();
    let db = FolderThumbPinDb::open_at(&temp.path().join("pins.db")).unwrap();
    let item = GridItem::Folder(folder.clone());
    let scope = crate::cover_auto_crop::CoverAutoCropScope::default();
    for (name, source, cascade, filtered) in [
        (
            "image",
            FolderPinSource::File {
                rel: "cover.jpg".into(),
                kind: FileKind::Image,
            },
            false,
            false,
        ),
        (
            "folder",
            FolderPinSource::File {
                rel: "child".into(),
                kind: FileKind::Folder,
            },
            false,
            false,
        ),
        (
            "cascade",
            FolderPinSource::File {
                rel: "child".into(),
                kind: FileKind::Folder,
            },
            true,
            false,
        ),
        (
            "filtered",
            FolderPinSource::File {
                rel: "cover.jpg".into(),
                kind: FileKind::Image,
            },
            false,
            true,
        ),
        (
            "missing",
            FolderPinSource::File {
                rel: "missing.jpg".into(),
                kind: FileKind::Image,
            },
            false,
            false,
        ),
    ] {
        db.remove(&child).unwrap();
        db.set(&folder, &source).unwrap();
        if cascade {
            db.set(
                &child,
                &FolderPinSource::File {
                    rel: "cover.jpg".into(),
                    kind: FileKind::Image,
                },
            )
            .unwrap();
        }
        let pins = db.lookup_many([folder.as_path(), child.as_path()]);
        let mut visibility = FileTypeVisibility::default();
        if filtered {
            visibility.excluded_extensions.insert("jpg".into());
        }
        for full in [false, true] {
            let single = request(
                &item,
                &pins,
                Some(&db),
                folder.parent(),
                full,
                &visibility,
                &scope,
                FolderThumbLayout::Single,
            );
            let grid = request(
                &item,
                &pins,
                Some(&db),
                folder.parent(),
                full,
                &visibility,
                &scope,
                FolderThumbLayout::Grid4,
            );
            assert!(!grid.folder_grid, "{name}");
            assert_eq!(key(&grid), key(&single), "{name}");
            assert!(!key(&grid).contains("grid4"), "{name}");
            let keep = folder_thumb_existing_keys_for_with_layout(
                &item,
                Some((17, 23)),
                &pins,
                Some(&db),
                Some(SortOrder::Numeric),
                3,
                full,
                &visibility,
                None,
                FolderThumbLayout::Grid4,
                folder.parent(),
                false,
            );
            assert!(keep.contains(&key(&grid)), "{name}: {keep:?}");
            assert_eq!(
                keep,
                folder_thumb_existing_keys_for_with_auto_crop(
                    &item,
                    Some((17, 23)),
                    &pins,
                    Some(&db),
                    Some(SortOrder::Numeric),
                    3,
                    full,
                    &visibility,
                    None,
                )
            );
        }
    }
}

#[test]
fn folder_grid_retention_uses_destination_drive_pin_before_adoption() {
    let temp = tempfile::tempdir().unwrap();
    let db = FolderThumbPinDb::open_at(&temp.path().join("pins.db")).unwrap();
    let destination = Path::new(r"C:\");
    let item = GridItem::Folder(PathBuf::from(r"C:\cover"));
    db.set(
        destination,
        &FolderPinSource::File {
            rel: "cover".into(),
            kind: FileKind::Folder,
        },
    )
    .unwrap();
    // The mounted source is elsewhere; only the explicit destination is valid
    // while preparing navigation and its cleanup inventory.
    let mut app = super::tests::phase_c_support::setup_app();
    app.current_folder = Some(PathBuf::from(r"D:\source"));
    let pins =
        folder_thumb_retention_pin_map(std::slice::from_ref(&item), Some(destination), Some(&db));
    assert!(pins.contains_key(&crate::path_key::normalize_keep_drive(destination)));
    let req = request(
        &item,
        &pins,
        Some(&db),
        Some(destination),
        false,
        &Default::default(),
        &Default::default(),
        FolderThumbLayout::Grid4,
    );
    assert!(!req.folder_grid);
    assert!(req.force_cache);
    assert!(key(&req).starts_with("folderthumb:auto-v3:"));
    let keep = folder_thumb_existing_keys_for_with_layout(
        &item,
        Some((17, 23)),
        &pins,
        Some(&db),
        Some(SortOrder::Numeric),
        3,
        false,
        &Default::default(),
        None,
        FolderThumbLayout::Grid4,
        Some(destination),
        false,
    );
    assert!(keep.contains(&key(&req)));
    assert!(keep.iter().all(|key| !key.contains("grid4")));
    let other = GridItem::Folder(PathBuf::from(r"C:\other"));
    assert!(
        request(
            &other,
            &pins,
            Some(&db),
            Some(destination),
            false,
            &Default::default(),
            &Default::default(),
            FolderThumbLayout::Grid4
        )
        .folder_grid
    );
    assert_eq!(app.current_folder.as_deref(), Some(Path::new(r"D:\source")));
}

#[test]
fn folder_grid_single_key_is_byte_identical_and_books_remain_grid_eligible() {
    let item = GridItem::Folder(PathBuf::from(r"C:\shelf\book"));
    let pins = HashMap::new();
    let visibility = FileTypeVisibility::default();
    let scope = crate::cover_auto_crop::CoverAutoCropScope::default();
    let single = request(
        &item,
        &pins,
        None,
        None,
        false,
        &visibility,
        &scope,
        FolderThumbLayout::Single,
    );
    let released = make_load_request_with_crop_scope(
        &item,
        0,
        17,
        23,
        false,
        None,
        Some(SortOrder::Numeric),
        3,
        &pins,
        &HashMap::new(),
        None,
        None,
        None,
        None,
        false,
        &visibility,
        &scope,
    )
    .unwrap();
    assert_eq!(key(&single), key(&released));
    let mut app = super::tests::phase_c_support::setup_app();
    app.settings.book_root = Some(PathBuf::from(r"C:\shelf"));
    app.settings.folder_thumb_layout = FolderThumbLayout::Grid4;
    app.current_folder = app.settings.book_root.clone();
    app.items = vec![item];
    app.image_metas = vec![Some((17, 23))];
    assert!(app.folder_grid_request_for_test(0).unwrap().folder_grid);
}

#[test]
fn folder_grid_collection_reuse_identity_changes_with_layout() {
    let settings = crate::settings::Settings::default();
    let id = crate::collection_store::CollectionId::default();
    let single =
        top_level_grid_view::CollectionGridPrepareReuseKey::new(id, 7, &settings, None, None, 0);
    let mut changed = settings.clone();
    changed.folder_thumb_layout = FolderThumbLayout::Grid4;
    let grid =
        top_level_grid_view::CollectionGridPrepareReuseKey::new(id, 7, &changed, None, None, 0);
    assert_ne!(single, grid);
}

#[test]
fn folder_grid_layout_change_rejects_prepared_pin_materialization() {
    let mut app = super::tests::phase_c_support::setup_app();
    let single = app.pin_materialization_identity();
    let prepared = pin_materialization::Prepared {
        reset_indices: vec![],
        replacement: None,
        identity: single,
    };
    assert!(prepared.matches(single));
    app.settings.folder_thumb_layout = FolderThumbLayout::Grid4;
    assert!(!prepared.matches(app.pin_materialization_identity()));
}
