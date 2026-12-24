use super::*;
use std::path::PathBuf;

#[test]
fn video_only_book_cover_selects_numeric_visible_video_and_preserves_image_and_parent_rules() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let shelf = data.path().join("shelf");
    let book = shelf.join("book");
    std::fs::create_dir_all(&book).unwrap();
    for name in ["0010_later.mp4", "0002_first.MP4"] {
        std::fs::write(book.join(name), b"video").unwrap();
    }
    let mut request = request_for(&book);
    request.books_root = Some(shelf.clone());
    let resolved = resolve_read_after_cache_miss(&request, None, None);
    assert!(
        matches!(resolved.location, ReadLocation::Video(ref path) if path == &book.join("0002_first.MP4"))
    );
    assert!(resolved.auto_cover_crop.is_err());
    assert!(matches!(
        cover_identity_for_location(&resolved.location, Some(&shelf)),
        CoverIdentity::Unrotatable
    ));
    assert_eq!(
        resolved.folder_selection_proof.unwrap().winner.path,
        book.join("0002_first.MP4")
    );
    assert!(
        direct_folder_representative_key(
            &book,
            crate::settings::SortOrder::Numeric,
            &Default::default()
        )
        .is_none()
    );
    assert!(matches!(
        remote_raw_thumbnail_requirement(&request, None),
        RemoteRawThumbRequirement::NotRaw
    ));
    request.books_root = Some(data.path().join("other"));
    assert!(matches!(
        resolve_read_after_cache_miss(&request, None, None).location,
        ReadLocation::Unreadable { .. }
    ));
    request.books_root = Some(shelf.clone());
    request
        .file_type_visibility
        .excluded_extensions
        .insert("mp4".into());
    assert!(matches!(
        resolve_read_after_cache_miss(&request, None, None).location,
        ReadLocation::Unreadable { .. }
    ));
    request.file_type_visibility = Default::default();
    request.path = shelf.clone();
    assert!(matches!(
        resolve_read_after_cache_miss(&request, None, None).location,
        ReadLocation::Unreadable { .. }
    ));
    request.path = book.clone();
    write_image(&book.join("0003_image.png"), 10, 20, [40, 50, 60, 255]);
    assert!(
        matches!(resolve_read_after_cache_miss(&request, None, None).location, ReadLocation::File(ref path) if path.ends_with("0003_image.png"))
    );
    request.path = book.join("0003_image.png");
    request.resolve_override = Some(ResolveStrategy::DirectImage);
    assert!(
        matches!(resolve_read_after_cache_miss(&request, None, None).location, ReadLocation::File(ref path) if path == &request.path)
    );
}

#[test]
fn video_only_book_cover_unnumbered_pages_and_hidden_images_follow_listing_candidates() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let shelf = data.path().join("shelf");
    let book = shelf.join("book");
    std::fs::create_dir_all(&book).unwrap();
    for name in ["10.MP4", "2.MP4"] {
        std::fs::write(book.join(name), b"video").unwrap();
    }
    let mut request = request_for(&book);
    request.books_root = Some(shelf);
    assert!(
        matches!(resolve_read_after_cache_miss(&request, None, None).location,
        ReadLocation::Video(path) if path == book.join("2.MP4"))
    );
    std::fs::write(book.join("0001_numbered.mp4"), b"video").unwrap();
    assert!(
        matches!(resolve_read_after_cache_miss(&request, None, None).location,
        ReadLocation::Video(path) if path == book.join("0001_numbered.mp4"))
    );
    write_image(&book.join("hidden.png"), 10, 20, [1, 2, 3, 255]);
    request
        .file_type_visibility
        .excluded_extensions
        .insert("png".into());
    assert!(matches!(
        resolve_read_after_cache_miss(&request, None, None).location,
        ReadLocation::Unreadable { cancelled: false }
    ));
    let cancelled = Arc::new(AtomicBool::new(true));
    assert!(matches!(
        resolve_read_after_cache_miss(&request, None, Some(&cancelled)).location,
        ReadLocation::Unreadable { cancelled: true }
    ));
}

#[test]
fn video_only_book_cover_worker_saves_reuses_and_does_not_save_failure() {
    let data = crate::data_dir::TestDataDirGuard::new();
    for succeeds in [true, false] {
        let folder = data
            .path()
            .join(if succeeds { "success" } else { "failure" });
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("0001_video.mp4"), b"video").unwrap();
        let mut request = request_for(&folder);
        request.books_root = Some(data.path().to_owned());
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), data.path())
                .unwrap(),
        );
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = calls.clone();
        VIDEO_BOOK_COVER_READER.with(|reader| {
            *reader.borrow_mut() = Some(Box::new(move |_, _| {
                counted.set(counted.get() + 1);
                succeeds.then(|| (solid(40, 80, [30, 80, 120, 255]), 0.0))
            }))
        });
        let first = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        assert!(request.folder_grid);
        let key = cache_key_for_request(&request).unwrap().into_owned();
        assert_eq!(first[0].pixels().is_some(), succeeds);
        assert_eq!(catalog.load_one(&key).unwrap().is_some(), succeeds);
        if succeeds {
            let row = catalog.load_one(&key).unwrap().unwrap();
            assert_eq!(row.source_dims, Some((40, 80)));
            assert!(
                row.selection_proof
                    .as_ref()
                    .unwrap()
                    .grid
                    .as_ref()
                    .unwrap()
                    .composite
                    .is_none()
            );
            let second = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
            assert!(second[0].pixels().is_some());
            assert_eq!(calls.get(), 1);
            let mut legacy = catalog.load_one(&key).unwrap().unwrap();
            legacy.cover = CoverIdentity::Legacy;
            let legacy_map =
                std::sync::RwLock::new(std::collections::HashMap::from([(key.clone(), legacy)]));
            request.refresh_legacy_cover = true;
            let failures = std::rc::Rc::new(std::cell::Cell::new(0));
            let counted_failures = failures.clone();
            VIDEO_BOOK_COVER_READER.with(|reader| {
                *reader.borrow_mut() = Some(Box::new(move |_, _| {
                    counted_failures.set(counted_failures.get() + 1);
                    None
                }))
            });
            let fallback = run_worker(&mut request, &legacy_map, None, 64, false, None, None);
            assert_eq!(failures.get(), 1);
            assert!(fallback[0].pixels().is_some());
        } else {
            let second = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
            assert!(second[0].pixels().is_none());
            assert_eq!(calls.get(), 2);
            assert!(catalog.load_one(&key).unwrap().is_none());
        }
        VIDEO_BOOK_COVER_READER.with(|reader| *reader.borrow_mut() = None);
    }
}

#[test]
fn video_only_book_cover_new_directory_seconds_replace_cached_selection() {
    let data = crate::data_dir::TestDataDirGuard::new();
    for change in ["image", "earlier", "rename"] {
        let folder = data.path().join(change);
        std::fs::create_dir(&folder).unwrap();
        let winner = folder.join("10.mp4");
        std::fs::write(&winner, b"video").unwrap();
        set_directory_mtime(&folder, 1_600_000_000);
        let mut request = request_for(&folder);
        request.books_root = Some(data.path().to_owned());
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), data.path())
                .unwrap(),
        );
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = calls.clone();
        VIDEO_BOOK_COVER_READER.with(|reader| {
            *reader.borrow_mut() = Some(Box::new(move |_, _| {
                counted.set(counted.get() + 1);
                Some((solid(40, 80, [10, 20, 30, 255]), 0.0))
            }))
        });
        run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        let expected = if change == "image" {
            let image = folder.join("20.png");
            write_image(&image, 40, 80, [80, 20, 10, 255]);
            image
        } else {
            let first = folder.join("2.MP4");
            if change == "rename" {
                std::fs::rename(&winner, &first).unwrap();
            } else {
                std::fs::write(&first, b"new video").unwrap();
            }
            first
        };
        set_directory_mtime(&folder, 1_600_000_100);
        request.mtime = 1_600_000_100;
        let messages = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        assert!(matches!(
            &messages[0].payload,
            ThumbMsgPayload::SourcePixels(_)
        ));
        let key = cache_key_for_request(&request).unwrap();
        let row = catalog.load_one(&key).unwrap().unwrap();
        assert_eq!(row.selection_proof.unwrap().winner.path, expected);
        assert_eq!(calls.get(), if change == "image" { 1 } else { 2 });
        VIDEO_BOOK_COVER_READER.with(|reader| *reader.borrow_mut() = None);
    }
}

#[test]
fn video_only_book_cover_existing_proof_rejects_missing_or_rewritten_winner() {
    let data = crate::data_dir::TestDataDirGuard::new();
    for remove in [true, false] {
        let folder = data.path().join(if remove { "remove" } else { "rewrite" });
        std::fs::create_dir(&folder).unwrap();
        let winner = folder.join("1.MP4");
        std::fs::write(&winner, b"video").unwrap();
        let mut request = request_for(&folder);
        request.books_root = Some(data.path().to_owned());
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), data.path())
                .unwrap(),
        );
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        VIDEO_BOOK_COVER_READER.with(|reader| {
            *reader.borrow_mut() = Some(Box::new(|_, _| {
                Some((solid(40, 80, [10, 20, 30, 255]), 0.0))
            }))
        });
        run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        let key = cache_key_for_request(&request).unwrap();
        let row = catalog.load_one(&key).unwrap().unwrap();
        assert!(folder_cached_row_usable(&request, &row, None));
        if remove {
            std::fs::remove_file(&winner).unwrap();
        } else {
            std::fs::write(&winner, b"different video bytes").unwrap();
        }
        assert!(!folder_cached_row_usable(&request, &row, None));
        VIDEO_BOOK_COVER_READER.with(|reader| *reader.borrow_mut() = None);
    }
}

#[test]
fn video_only_book_cover_fixed_source_never_enters_video_reader_and_cancel_discards_raster() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("book");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("1.mp4"), b"video").unwrap();
    let pinned = data.path().join("fixed.png");
    write_image(&pinned, 40, 80, [1, 2, 3, 255]);
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = calls.clone();
    VIDEO_BOOK_COVER_READER.with(|reader| {
        *reader.borrow_mut() = Some(Box::new(move |_, _| {
            counted.set(counted.get() + 1);
            None
        }))
    });
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    for exists in [true, false] {
        let mut request = request_for(&folder);
        request.books_root = Some(data.path().to_owned());
        request.path = if exists {
            pinned.clone()
        } else {
            data.path().join("missing.png")
        };
        request.resolve_override = Some(ResolveStrategy::DirectImage);
        request.folder_thumb_provenance = Some(crate::catalog::FolderThumbProvenance::Seeded);
        let resolved = resolve_read_after_cache_miss(&request, None, None);
        assert!(matches!(resolved.location, ReadLocation::File(ref path) if path == &request.path));
        let messages = run_worker(&mut request, &map, None, 64, false, None, None);
        assert_eq!(messages[0].pixels().is_some(), exists);
        assert_eq!(calls.get(), 0);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let set_cancel = Arc::clone(&cancel);
    VIDEO_BOOK_COVER_READER.with(|reader| {
        *reader.borrow_mut() = Some(Box::new(move |_, _| {
            set_cancel.store(true, Ordering::Relaxed);
            Some((solid(40, 80, [1, 2, 3, 255]), 0.0))
        }))
    });
    let mut request = request_for(&folder);
    request.books_root = Some(data.path().to_owned());
    let messages = run_worker(&mut request, &map, None, 64, false, Some(&cancel), None);
    assert!(messages[0].is_canceled());
    assert!(messages[0].pixels().is_none());
    VIDEO_BOOK_COVER_READER.with(|reader| *reader.borrow_mut() = None);
}

#[test]
fn folder_grid_released_single_and_seeded_key_strings_are_pinned() {
    use crate::settings::SortOrder;
    assert_eq!(
        folder_thumb_auto_cache_key("book", SortOrder::Numeric, 3),
        "folderthumb:auto-v3:numeric:d3:book"
    );
    assert_eq!(
        folder_thumb_auto_cache_key("book", SortOrder::FileName, 0),
        "folderthumb:auto-v3:name:d0:book"
    );
    assert_eq!(
        folder_thumb_auto_cache_key("book", SortOrder::DateAsc, 10),
        "folderthumb:auto-v3:date-asc:d10:book"
    );
    assert_eq!(
        folder_thumb_auto_cache_key("book", SortOrder::DateDesc, 2),
        "folderthumb:auto-v3:date-desc:d2:book"
    );
    assert_eq!(
        folder_thumb_cache_key(
            "book",
            SortOrder::Numeric,
            3,
            crate::catalog::FolderThumbProvenance::Seeded
        ),
        "folderthumb:auto-v2:numeric:d3:book"
    );
    assert_eq!(
        folder_thumb_grid_cache_key_for_path(Path::new("book"), false, SortOrder::Numeric, 3)
            .as_deref(),
        Some("folderthumb:grid4-v1:numeric:d3:book")
    );
}

#[test]
fn video_only_book_cover_auto_cache_accounts_for_injected_acquisition_time() {
    let data = crate::data_dir::TestDataDirGuard::new();
    for decode_ms in [0.0, 10_000.0] {
        let folder = data
            .path()
            .join(if decode_ms == 0.0 { "fast" } else { "slow" });
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("1.mp4"), b"video").unwrap();
        let mut request = request_for(&folder);
        request.books_root = Some(data.path().to_owned());
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), data.path())
                .unwrap(),
        );
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        VIDEO_BOOK_COVER_READER.with(|reader| {
            *reader.borrow_mut() = Some(Box::new(move |_, _| {
                Some((solid(40, 80, [10, 20, 30, 255]), decode_ms))
            }))
        });
        let settings = crate::settings::Settings {
            cache_policy: crate::settings::CachePolicy::Auto,
            cache_threshold_ms: 10_000,
            cache_size_threshold_bytes: u64::MAX,
            ..Default::default()
        };
        let messages = run_worker_with_decision(
            &mut request,
            &map,
            Some(&catalog),
            64,
            CacheDecision::from_settings(&settings),
            None,
            None,
        );
        assert!(messages[0].pixels().is_some());
        let key = cache_key_for_request(&request).unwrap();
        assert_eq!(
            catalog.load_one(&key).unwrap().is_some(),
            decode_ms >= 10_000.0
        );
        VIDEO_BOOK_COVER_READER.with(|reader| *reader.borrow_mut() = None);
    }
}

#[test]
fn video_only_book_cover_single_cache_reuses_and_obeys_current_books_root() {
    let data = crate::data_dir::TestDataDirGuard::new();
    for video in [true, false] {
        let folder = data.path().join(if video { "video" } else { "image" });
        std::fs::create_dir(&folder).unwrap();
        if video {
            std::fs::write(folder.join("1.MP4"), b"video").unwrap();
        } else {
            write_image(&folder.join("1.png"), 40, 80, [10, 20, 30, 255]);
        }
        let mut request = request_for(&folder);
        request.books_root = Some(data.path().to_owned());
        request.set_folder_thumb_layout(crate::settings::FolderThumbLayout::Single, false);
        request.cache_key_override = folder_thumb_auto_cache_key_for_path(
            &folder,
            false,
            crate::settings::SortOrder::Numeric,
            request.folder_thumb_depth,
        );
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), data.path())
                .unwrap(),
        );
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = calls.clone();
        VIDEO_BOOK_COVER_READER.with(|reader| {
            *reader.borrow_mut() = Some(Box::new(move |_, _| {
                counted.set(counted.get() + 1);
                Some((solid(40, 80, [10, 20, 30, 255]), 0.0))
            }))
        });
        assert!(!request.folder_grid);
        let first = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        assert!(first[0].pixels().is_some());
        let key = cache_key_for_request(&request).unwrap();
        let row = catalog.load_one(&key).unwrap().unwrap();
        let second = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        assert!(matches!(&second[0].payload, ThumbMsgPayload::Pixels(_)));
        assert_eq!(calls.get(), usize::from(video));
        request.books_root = Some(data.path().join("other-shelf"));
        assert_eq!(folder_cached_row_usable(&request, &row, None), !video);
        // A child's pinned video frame stays usable for an ordinary parent folder.
        let mut child_pin = row.clone();
        child_pin
            .selection_proof
            .as_mut()
            .unwrap()
            .winner
            .archive_row_key = Some("child pinned frame".into());
        assert!(folder_cached_row_usable(&request, &child_pin, None));
        let moved = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        assert_eq!(moved[0].pixels().is_some(), !video);
        request.books_root = Some(data.path().to_owned());
        assert!(folder_cached_row_usable(&request, &row, None));
        let restored = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
        assert!(restored[0].pixels().is_some());
        assert_eq!(calls.get(), usize::from(video));
        VIDEO_BOOK_COVER_READER.with(|reader| *reader.borrow_mut() = None);
    }
}

#[test]
fn folder_grid_logical_dimensions_include_minimum_gutter_for_small_sources() {
    let slots = vec![Some((solid(4, 4, [255, 0, 0, 255]), (4, 4)))];
    let (image, logical) = compose_slots(&slots, 128).unwrap();
    assert_eq!(logical, (10, 10));
    assert_eq!((image.width(), image.height()), logical);
    let rgba = image.to_rgba8();
    assert_eq!(
        rgba.get_pixel(3, 3).0[3],
        255,
        "the 4px source fits without shrinking"
    );
    assert_eq!(rgba.get_pixel(4, 3).0[3], 0);
}

#[test]
fn folder_grid_worker_cancel_between_slots_discards_partial_raster_without_saving() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("cancel-between-slots");
    std::fs::create_dir(&folder).unwrap();
    for name in ["1.png", "2.png"] {
        write_image(&folder.join(name), 40, 80, [240, 10, 10, 255]);
    }
    let mut request = request_for(&folder);
    let key = cache_key_for_request(&request).unwrap().into_owned();
    let catalog = Arc::new(
        crate::catalog::CatalogDb::open(
            &crate::catalog::default_cache_dir(),
            folder.parent().unwrap(),
        )
        .unwrap(),
    );
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    let cancel = Arc::new(AtomicBool::new(false));
    CANCEL_BEFORE_SLOT.with(|hook| *hook.borrow_mut() = Some((1, Arc::clone(&cancel))));
    let messages = run_worker(
        &mut request,
        &map,
        Some(&catalog),
        64,
        true,
        Some(&cancel),
        None,
    );
    assert_eq!(messages.len(), 1);
    assert!(messages[0].is_canceled());
    assert!(
        CANCEL_BEFORE_SLOT.with(|hook| hook.borrow().is_none()),
        "second slot was reached after the first decode"
    );
    assert!(catalog.load_one(&key).unwrap().is_none());
    assert!(map.read().unwrap().is_empty());
}

fn solid(width: u32, height: u32, color: [u8; 4]) -> image::DynamicImage {
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        width,
        height,
        image::Rgba(color),
    ))
}

fn write_image(path: &Path, width: u32, height: u32, color: [u8; 4]) {
    solid(width, height, color).save(path).unwrap();
}

fn request_for(folder: &Path) -> LoadRequest {
    let metadata = std::fs::metadata(folder).unwrap();
    let mut request = LoadRequest {
        idx: 0,
        request_id: ThumbnailRequestId::Registered(873),
        items_gen: 17,
        input_seq: 23,
        path: folder.to_path_buf(),
        books_root: Some(folder.parent().unwrap().join("unrelated-books")),
        mtime: crate::ui_helpers::mtime_secs(&metadata),
        folder_thumb_sort: Some(crate::settings::SortOrder::Numeric),
        folder_thumb_depth: 3,
        folder_thumb_provenance: Some(crate::catalog::FolderThumbProvenance::AutoSelected),
        priority: true,
        ..Default::default()
    };
    request.set_folder_thumb_layout(crate::settings::FolderThumbLayout::Grid4, false);
    request
}

fn proof_for(request: &LoadRequest, first: &Path) -> crate::catalog::FolderSelectionProof {
    let metadata = std::fs::metadata(first).unwrap();
    crate::catalog::FolderSelectionProof {
        directories: Vec::new(),
        pin_store: crate::catalog::PinStoreProof::NotConsulted,
        winner: crate::catalog::FolderSelectionWinner {
            path: first.to_path_buf(),
            mtime: crate::ui_helpers::mtime_secs(&metadata),
            file_size: metadata.len() as i64,
            archive_row_key: None,
        },
        grid: Some(grid_proof(request)),
    }
}

fn composite_input(directory: &Path, leading: &[PathBuf]) -> FolderCompositeInput {
    FolderCompositeInput {
        source_directory: CompositeSourceDirectory {
            path: directory.to_path_buf(),
            mtime: crate::ui_helpers::mtime_secs(&std::fs::metadata(directory).unwrap()),
        },
        leading: leading.to_vec(),
    }
}

fn run_worker(
    request: &mut LoadRequest,
    map: &std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    catalog: Option<&Arc<crate::catalog::CatalogDb>>,
    display_px: u32,
    cache_enabled: bool,
    cancel: Option<&Arc<AtomicBool>>,
    pins: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
) -> Vec<ThumbMsg> {
    let settings = crate::settings::Settings {
        cache_policy: if cache_enabled {
            crate::settings::CachePolicy::Always
        } else {
            crate::settings::CachePolicy::Off
        },
        ..Default::default()
    };
    run_worker_with_decision(
        request,
        map,
        catalog,
        display_px,
        CacheDecision::from_settings(&settings),
        cancel,
        pins,
    )
}

fn run_worker_with_decision(
    request: &mut LoadRequest,
    map: &std::sync::RwLock<std::collections::HashMap<String, crate::catalog::CacheEntry>>,
    catalog: Option<&Arc<crate::catalog::CatalogDb>>,
    display_px: u32,
    decision: CacheDecision,
    cancel: Option<&Arc<AtomicBool>>,
    pins: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
) -> Vec<ThumbMsg> {
    let (tx, rx) = mpsc::channel();
    let done = Arc::new(AtomicUsize::new(0));
    process_load_request(
        request,
        map,
        &tx,
        catalog,
        128,
        85,
        display_px,
        decision,
        &done,
        &Arc::new(Mutex::new(crate::stats::ThumbStats::default())),
        cancel,
        &Arc::new(AtomicUsize::new(0)),
        &Arc::new(AtomicUsize::new(usize::MAX)),
        None,
        pins,
        None,
        None,
        None,
    );
    drop(tx);
    let messages: Vec<_> = rx.try_iter().collect();
    for message in &messages {
        assert_eq!(message.request_id, request.request_id);
        assert_eq!(message.idx, request.idx);
        assert_eq!(message.items_gen, request.items_gen);
        assert_eq!(message.input_seq, request.input_seq);
    }
    assert_eq!(done.load(Ordering::Relaxed), 1);
    messages
}

fn set_directory_mtime(directory: &Path, seconds: u64) {
    let mut options = std::fs::File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_WRITE_ATTRIBUTES,
        };
        options
            .access_mode(FILE_WRITE_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0);
    }
    #[cfg(not(windows))]
    options.read(true);
    options
        .open(directory)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)),
        )
        .unwrap();
}

#[test]
fn folder_grid_selection_directory_stamp_survives_change_before_composition() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("selection-before-compose");
    let child = folder.join("child");
    std::fs::create_dir_all(&child).unwrap();
    let previous = child.join("2.png");
    write_image(&previous, 80, 80, [240, 10, 10, 255]);
    let observed_mtime = 1_600_000_000;
    let changed_mtime = observed_mtime + 100;
    set_directory_mtime(&child, observed_mtime);
    let mut request = request_for(&folder);
    let parent_mtime = request.mtime;
    let key = cache_key_for_request(&request).unwrap().into_owned();
    let catalog = Arc::new(
        crate::catalog::CatalogDb::open(
            &crate::catalog::default_cache_dir(),
            folder.parent().unwrap(),
        )
        .unwrap(),
    );
    let pins =
        crate::folder_thumb_pins::FolderThumbPinDb::open_at(&data.path().join("pins.db")).unwrap();
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    let added = child.join("1.png");
    let hook_child = child.clone();
    let hook_added = added.clone();
    BEFORE_COMPOSE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            write_image(&hook_added, 80, 80, [10, 10, 240, 255]);
            // Directory mtimes are persisted in seconds; avoid timing-dependent sleeps.
            set_directory_mtime(&hook_child, changed_mtime);
        }))
    });
    let first = run_worker(
        &mut request,
        &map,
        Some(&catalog),
        64,
        true,
        None,
        Some(&pins),
    );
    assert!(BEFORE_COMPOSE.with(|hook| hook.borrow().is_none()));
    assert!(matches!(
        &first[0].payload,
        ThumbMsgPayload::SourcePixels(_)
    ));
    assert!(first[1].is_finalized());
    let old_pixels = first[0].pixels().unwrap();
    let old_center = old_pixels.image.pixels()[(old_pixels.image.resolution()[1] / 4)
        * old_pixels.image.resolution()[0]
        + old_pixels.image.resolution()[0] / 4];
    assert!(old_center.r() > old_center.b());
    let old_row = catalog.load_one(&key).unwrap().unwrap();
    let old_proof = old_row.selection_proof.as_ref().unwrap();
    let old_composite = old_proof.grid.as_ref().unwrap().composite.as_ref().unwrap();
    assert_eq!(old_composite.source_directory.path, child);
    assert_eq!(old_composite.source_directory.mtime, observed_mtime as i64);
    assert_eq!(old_composite.slots[0].path, previous);
    assert_eq!(old_proof.winner.path, previous);
    assert_eq!(
        crate::ui_helpers::mtime_secs(&std::fs::metadata(&folder).unwrap()),
        parent_mtime
    );
    assert_eq!(
        crate::ui_helpers::mtime_secs(&std::fs::metadata(&child).unwrap()),
        changed_mtime as i64
    );
    assert!(!cached_grid_current(&request, old_proof).0);
    assert!(!folder_cached_row_usable(&request, &old_row, Some(&pins)));

    // The same parent request must reject both its memory row and its DB row,
    // then select the newly inserted first page instead of reporting a cache hit.
    let second = run_worker(
        &mut request,
        &map,
        Some(&catalog),
        64,
        true,
        None,
        Some(&pins),
    );
    assert!(matches!(
        &second[0].payload,
        ThumbMsgPayload::SourcePixels(_)
    ));
    assert!(second[1].is_finalized());
    let new_pixels = second[0].pixels().unwrap();
    let new_center = new_pixels.image.pixels()[(new_pixels.image.resolution()[1] / 4)
        * new_pixels.image.resolution()[0]
        + new_pixels.image.resolution()[0] / 4];
    assert!(new_center.b() > new_center.r());
    let new_row = catalog.load_one(&key).unwrap().unwrap();
    let new_proof = new_row.selection_proof.as_ref().unwrap();
    let new_composite = new_proof.grid.as_ref().unwrap().composite.as_ref().unwrap();
    assert_eq!(new_composite.source_directory.mtime, changed_mtime as i64);
    assert_eq!(new_composite.slots[0].path, added);
    assert!(folder_cached_row_usable(&request, &new_row, Some(&pins)));
    let third = run_worker(
        &mut request,
        &map,
        Some(&catalog),
        64,
        true,
        None,
        Some(&pins),
    );
    assert_eq!(third.len(), 1);
    assert!(matches!(&third[0].payload, ThumbMsgPayload::Pixels(_)));
}

#[test]
fn folder_grid_leading_zero_through_five_uses_sorted_visible_prefix() {
    use crate::settings::SortOrder;
    let _data = crate::data_dir::TestDataDirGuard::new();
    let temp = tempfile::tempdir().unwrap();
    let names = ["10.png", "2.jpg", "1.png", "20.jpg", "3.png"];
    let sorts = [
        SortOrder::Numeric,
        SortOrder::FileName,
        SortOrder::DateAsc,
        SortOrder::DateDesc,
    ];
    for count in 0..=5 {
        let folder = temp.path().join(count.to_string());
        std::fs::create_dir_all(&folder).unwrap();
        for (index, name) in names.iter().take(count).enumerate() {
            let path = folder.join(name);
            std::fs::write(&path, b"selection does not decode").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(
                    std::time::UNIX_EPOCH
                        + std::time::Duration::from_secs(1_600_000_000 + index as u64 * 100),
                ))
                .unwrap();
        }
        for sort in sorts {
            for exclude_png in [false, true] {
                let mut visibility = crate::file_type_visibility::FileTypeVisibility::default();
                if exclude_png {
                    visibility.excluded_extensions.insert("png".into());
                }
                let (resolution, _) = select_folder_thumb_image_with_policy(
                    &folder,
                    sort,
                    3,
                    None,
                    &temp.path().join("cache"),
                    None,
                    &visibility,
                );
                let mut expected: Vec<_> = names
                    .iter()
                    .take(count)
                    .filter(|name| !exclude_png || !name.ends_with("png"))
                    .map(|name| folder.join(name))
                    .collect();
                expected.sort_by(|a, b| {
                    let a_meta = std::fs::metadata(a).unwrap();
                    let b_meta = std::fs::metadata(b).unwrap();
                    sort.compare_name_keys(
                        &sort.name_key(a.file_name().unwrap().to_str().unwrap()),
                        crate::ui_helpers::mtime_secs(&a_meta),
                        &sort.name_key(b.file_name().unwrap().to_str().unwrap()),
                        crate::ui_helpers::mtime_secs(&b_meta),
                    )
                });
                if expected.is_empty() {
                    assert!(resolution.is_none());
                    continue;
                }
                let Some(FolderThumbResolution::Image(
                    winner,
                    _,
                    FolderImageOrigin::Direct {
                        directory, leading, ..
                    },
                )) = resolution
                else {
                    panic!("expected direct image");
                };
                assert_eq!(winner, expected[0]);
                assert_eq!(directory.path(), folder.as_path());
                assert_eq!(leading, expected.into_iter().take(4).collect::<Vec<_>>());
            }
        }
    }
}

#[test]
fn folder_grid_recursive_leading_stays_in_winning_directory() {
    let _data = crate::data_dir::TestDataDirGuard::new();
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("root");
    let winner = folder.join("1-child").join("1-deep");
    let sibling = folder.join("2-sibling");
    std::fs::create_dir_all(&winner).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    let first = winner.join("1.png");
    let second = winner.join("2.png");
    for path in [&first, &second, &sibling.join("3.png")] {
        std::fs::write(path, b"selection fixture").unwrap();
    }
    let result = resolve_folder_thumb_image_with_cache_dir(
        &folder,
        crate::settings::SortOrder::Numeric,
        3,
        None,
        &temp.path().join("cache"),
    );
    let Some(FolderThumbResolution::Image(
        path,
        _,
        FolderImageOrigin::Direct {
            directory, leading, ..
        },
    )) = result
    else {
        panic!("expected recursive direct image");
    };
    assert_eq!(path, first);
    assert_eq!(directory.path(), winner.as_path());
    assert_eq!(leading, vec![first, second]);
}

#[test]
fn folder_grid_composition_one_through_four_retains_slot_positions_and_transparent_gutter() {
    let colors = [
        [240, 10, 10, 255],
        [10, 240, 10, 255],
        [10, 10, 240, 255],
        [240, 240, 10, 255],
    ];
    for count in 1..=4 {
        let slots: Vec<_> = colors
            .iter()
            .take(count)
            .map(|color| Some((solid(80, 80, *color), (80, 80))))
            .collect();
        let (image, _) = compose_slots(&slots, 100).unwrap();
        let image = image.to_rgba8();
        assert_eq!((image.width(), image.height()), (100, 100));
        for (index, (x, y)) in [(25, 25), (75, 25), (25, 75), (75, 75)]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                image.get_pixel(x, y).0,
                if index < count { colors[index] } else { [0; 4] }
            );
        }
        for x in 0..100 {
            assert_eq!(image.get_pixel(x, 49)[3], 0);
        }
        for y in 0..100 {
            assert_eq!(image.get_pixel(49, y)[3], 0);
        }
        assert_eq!(
            image.get_pixel(0, 0)[3],
            255,
            "no outer border for a filled slot"
        );
    }
    assert_eq!(gutter(20), 2);
    assert_eq!(gutter(1000), 20);
}

#[test]
fn folder_grid_canvas_uses_first_successful_aspect_and_clamps_extremes() {
    for (source, expected) in [
        ((80, 40), (100, 50)),
        ((40, 80), (50, 100)),
        ((1000, 10), (100, 50)),
        ((10, 1000), (50, 100)),
    ] {
        assert_eq!(canvas_dims(source, 100), expected);
    }
    let slots = vec![
        None,
        Some((solid(80, 40, [10, 240, 10, 255]), (80, 40))),
        None,
    ];
    let (image, _) = compose_slots(&slots, 100).unwrap();
    let image = image.to_rgba8();
    assert_eq!((image.width(), image.height()), (100, 50));
    assert_eq!(image.get_pixel(25, 12)[3], 0);
    assert_eq!(image.get_pixel(75, 12)[3], 255);
    assert_eq!(image.get_pixel(75, 38)[3], 0);
    assert!(compose_slots(&[None, None], 100).is_none());
}

#[test]
fn folder_grid_logical_dimensions_use_largest_source_and_are_target_independent() {
    let slots = vec![
        Some((solid(10, 20, [240, 10, 10, 255]), (10, 20))),
        Some((solid(200, 400, [10, 240, 10, 255]), (200, 400))),
    ];
    let (small, small_source) = compose_slots(&slots, 64).unwrap();
    let (large, large_source) = compose_slots(&slots, 512).unwrap();
    let (capped, capped_source) = compose_slots(&slots, 4096).unwrap();
    assert_eq!(small_source, large_source);
    assert_eq!(small_source, capped_source);
    assert!(small_source.1 >= 800);
    assert_eq!(small.width() * 2, small.height());
    assert!(small.height() < large.height());
    assert_eq!((capped.width(), capped.height()), small_source);
    assert_eq!(
        small.to_rgba8().get_pixel(0, 0)[3],
        0,
        "small sources remain centered without upscaling"
    );
}

#[test]
fn folder_grid_slot_rotation_updates_pixels_and_source_dimensions_once() {
    let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(4, 2, |x, _| {
        image::Rgba(if x < 2 {
            [240, 0, 0, 255]
        } else {
            [0, 240, 0, 255]
        })
    }));
    for (rotation, dims, top) in [
        (Rotation::None, (4, 2), [240, 0, 0, 255]),
        (Rotation::Cw90, (2, 4), [240, 0, 0, 255]),
        (Rotation::Cw180, (4, 2), [0, 240, 0, 255]),
        (Rotation::Cw270, (2, 4), [0, 240, 0, 255]),
    ] {
        let (rotated, source) = rotate_slot(image.clone(), (400, 200), rotation);
        assert_eq!((rotated.width(), rotated.height()), dims);
        assert_eq!(source, if dims.0 == 2 { (200, 400) } else { (400, 200) });
        assert_eq!(rotated.to_rgba8().get_pixel(0, 0).0, top);
    }
}

#[test]
fn folder_grid_compose_proof_tracks_all_stamps_rotations_and_book_root() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("proof");
    std::fs::create_dir_all(&folder).unwrap();
    let paths: Vec<_> = (1..=4).map(|i| folder.join(format!("{i}.png"))).collect();
    for path in &paths {
        write_image(path, 40, 80, [240, 10, 10, 255]);
    }
    let request = request_for(&folder);
    let mut proof = proof_for(&request, &paths[0]);
    let raster = compose(
        &request,
        composite_input(&folder, &paths),
        &mut proof,
        128,
        None,
    )
    .unwrap();
    assert_eq!((raster.slots, raster.failed), (4, 0));
    assert_eq!(
        snapshot(Some(&proof)).unwrap().book_root_setting,
        request.books_root
    );
    assert!(cached_grid_current(&request, &proof).0);
    for index in 1..4 {
        let mut stale = proof.clone();
        stale
            .grid
            .as_mut()
            .unwrap()
            .composite
            .as_mut()
            .unwrap()
            .slots[index]
            .file_size += 1;
        assert!(!cached_grid_current(&request, &stale).0);
    }
    let mut stale = proof.clone();
    stale
        .grid
        .as_mut()
        .unwrap()
        .composite
        .as_mut()
        .unwrap()
        .source_directory
        .mtime -= 1;
    assert!(!cached_grid_current(&request, &stale).0);
    let mut stale = proof.clone();
    stale.grid.as_mut().unwrap().effective_books_root =
        data.path().join("different-effective-root");
    assert!(!cached_grid_current(&request, &stale).0);
    let mut changed = request.clone();
    changed.books_root = Some(data.path().join("different-setting"));
    let mut same_effective = proof.clone();
    same_effective.grid.as_mut().unwrap().effective_books_root =
        changed.books_root.clone().unwrap();
    assert!(!cached_grid_current(&changed, &same_effective).0);
    let rotations = RotationDb::open().unwrap();
    for path in &paths {
        rotations.set(path, Rotation::Cw90).unwrap();
        assert!(!cached_grid_current(&request, &proof).0);
        rotations.set(path, Rotation::None).unwrap();
        assert!(cached_grid_current(&request, &proof).0);
    }
    std::fs::write(&paths[2], b"changed size").unwrap();
    assert!(!cached_grid_current(&request, &proof).0);
}

#[test]
fn folder_grid_missing_or_unreadable_rotation_proof_is_not_certified() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("unverifiable");
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("page.png");
    write_image(&page, 40, 80, [240, 10, 10, 255]);
    let request = request_for(&folder);
    let mut proof = proof_for(&request, &page);
    compose(
        &request,
        composite_input(&folder, &[page]),
        &mut proof,
        64,
        None,
    )
    .unwrap();
    assert!(
        cached_grid_current(&request, &proof).0,
        "an absent rotation store means zero"
    );
    std::fs::write(RotationDb::db_path(), b"not a SQLite database").unwrap();
    assert!(!cached_grid_current(&request, &proof).0);
    proof.grid = None;
    assert!(!cached_grid_current(&request, &proof).0);
}

#[test]
fn folder_grid_book_pages_are_composed_without_rotation_keys() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let books = data.path().join("books");
    let folder = books.join("book");
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("page.png");
    write_image(&page, 80, 40, [240, 10, 10, 255]);
    RotationDb::open()
        .unwrap()
        .set(&page, Rotation::Cw90)
        .unwrap();
    let mut request = request_for(&folder);
    request.books_root = Some(books);
    let mut proof = proof_for(&request, &page);
    let raster = compose(
        &request,
        composite_input(&folder, &[page]),
        &mut proof,
        100,
        None,
    )
    .unwrap();
    assert!(raster.image.width() > raster.image.height());
    let rotations = snapshot(Some(&proof)).unwrap();
    assert_eq!(
        rotations.slots,
        vec![CompositeSlotRotation {
            key: None,
            angle: 0
        }]
    );
    assert!(cached_grid_current(&request, &proof).0);
}

#[test]
fn folder_grid_failed_slots_stay_empty_and_cancel_does_not_publish_proof() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("failure");
    std::fs::create_dir_all(&folder).unwrap();
    let bad = folder.join("1.png");
    let good = folder.join("2.png");
    std::fs::write(&bad, b"invalid PNG").unwrap();
    write_image(&good, 80, 40, [10, 240, 10, 255]);
    let request = request_for(&folder);
    let mut proof = proof_for(&request, &bad);
    let raster = compose(
        &request,
        composite_input(&folder, &[bad.clone(), good]),
        &mut proof,
        100,
        None,
    )
    .unwrap();
    assert_eq!((raster.slots, raster.failed), (2, 1));
    let image = raster.image.to_rgba8();
    assert_eq!(image.get_pixel(image.width() / 4, image.height() / 4)[3], 0);
    assert_eq!(
        image.get_pixel(image.width() * 3 / 4, image.height() / 4)[3],
        255
    );
    let mut failed = proof_for(&request, &bad);
    assert!(matches!(
        compose(
            &request,
            composite_input(&folder, &[bad.clone()]),
            &mut failed,
            100,
            None
        ),
        Err(false)
    ));
    assert!(failed.grid.unwrap().composite.is_none());
    let mut canceled = proof_for(&request, &bad);
    assert!(matches!(
        compose(
            &request,
            composite_input(&folder, &[bad]),
            &mut canceled,
            100,
            Some(&Arc::new(AtomicBool::new(true)))
        ),
        Err(true)
    ));
    assert!(canceled.grid.unwrap().composite.is_none());
}

fn orientation_jpeg(path: &Path, orientation: u16) {
    let rgb = image::RgbImage::from_fn(120, 60, |x, _| {
        image::Rgb(if x < 60 { [240, 10, 10] } else { [10, 240, 10] })
    });
    let jpeg = turbojpeg::compress_image(&rgb, 95, turbojpeg::Subsamp::Sub2x2)
        .unwrap()
        .to_vec();
    let mut exif = b"Exif\0\0II".to_vec();
    exif.extend(42_u16.to_le_bytes());
    exif.extend(8_u32.to_le_bytes());
    exif.extend(1_u16.to_le_bytes());
    exif.extend(0x0112_u16.to_le_bytes());
    exif.extend(3_u16.to_le_bytes());
    exif.extend(1_u32.to_le_bytes());
    exif.extend(orientation.to_le_bytes());
    exif.extend(0_u16.to_le_bytes());
    exif.extend(0_u32.to_le_bytes());
    let mut bytes = jpeg[..2].to_vec();
    bytes.extend([0xff, 0xe1]);
    bytes.extend(((exif.len() + 2) as u16).to_be_bytes());
    bytes.extend(exif);
    bytes.extend_from_slice(&jpeg[2..]);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn folder_grid_exif_then_saved_rotation_applies_only_to_the_slot() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("exif");
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("page.jpg");
    orientation_jpeg(&page, 6);
    let (decoded, dims) = decode_slot(&page, 100, true, None).unwrap();
    assert_eq!(dims, (60, 120));
    assert!(decoded.width() < decoded.height());
    RotationDb::open()
        .unwrap()
        .set(&page, Rotation::Cw90)
        .unwrap();
    let request = request_for(&folder);
    let mut proof = proof_for(&request, &page);
    let raster = compose(
        &request,
        composite_input(&folder, &[page]),
        &mut proof,
        200,
        None,
    )
    .unwrap();
    assert!(raster.image.width() > raster.image.height());
    assert_eq!(snapshot(Some(&proof)).unwrap().slots[0].angle, 90);
    let image = raster.image.to_rgba8();
    let rotated_left = image.get_pixel(10, image.height() / 4);
    assert!(
        i32::from(rotated_left[1]) > i32::from(rotated_left[0]) + 100,
        "EXIF 90 plus saved 90 yields 180"
    );
    assert_eq!(
        image.get_pixel(image.width() * 3 / 4, image.height() / 4)[3],
        0
    );
}

#[cfg(windows)]
#[test]
fn folder_grid_raw_slots_use_preview_and_never_fall_through_to_image_decode() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("raw");
    std::fs::create_dir_all(&folder).unwrap();
    let source = Path::new("vendor/raw-samples/1018.cr2");
    assert!(source.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
    let page = folder.join("1.cr2");
    std::fs::copy(source, &page).unwrap();
    let preview = crate::raw::raw_decoder::preview(crate::raw::RawSource::Path(&page)).unwrap();
    let (decoded, dims) = decode_slot(&page, 8, false, None).unwrap();
    assert_eq!(dims, (preview.image.width(), preview.image.height()));
    assert_eq!(decoded.to_rgba8(), preview.image.to_rgba8());
    let disguised = folder.join("2.dng");
    solid(8, 8, [10, 240, 10, 255])
        .save_with_format(&disguised, image::ImageFormat::Png)
        .unwrap();
    assert!(decode_slot(&disguised, 64, false, None).is_err());
    let good = folder.join("3.png");
    write_image(&good, 80, 80, [10, 240, 10, 255]);
    let request = request_for(&folder);
    let mut proof = proof_for(&request, &page);
    let raster = compose(
        &request,
        composite_input(&folder, &[page, disguised, good]),
        &mut proof,
        128,
        None,
    )
    .unwrap();
    assert_eq!((raster.slots, raster.failed, raster.raw_preview), (3, 1, 2));
    let image = raster.image.to_rgba8();
    assert_eq!(
        image.get_pixel(image.width() * 3 / 4, image.height() / 4)[3],
        0
    );
    assert_eq!(
        image.get_pixel(image.width() / 4, image.height() * 3 / 4)[3],
        255
    );
}

#[test]
fn folder_grid_worker_partial_success_has_source_and_finalized_with_cache_on_and_off() {
    let data = crate::data_dir::TestDataDirGuard::new();
    for cache_enabled in [false, true] {
        let folder = data.path().join(format!("partial-{cache_enabled}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("1.png"), b"invalid PNG").unwrap();
        write_image(&folder.join("2.png"), 160, 80, [10, 240, 10, 255]);
        let mut request = request_for(&folder);
        let key = cache_key_for_request(&request).unwrap().into_owned();
        let catalog = Arc::new(
            crate::catalog::CatalogDb::open(
                &crate::catalog::default_cache_dir(),
                folder.parent().unwrap(),
            )
            .unwrap(),
        );
        let map = std::sync::RwLock::new(std::collections::HashMap::new());
        let messages = run_worker(
            &mut request,
            &map,
            Some(&catalog),
            64,
            cache_enabled,
            None,
            None,
        );
        assert_eq!(messages.len(), 2);
        assert!(matches!(
            &messages[0].payload,
            ThumbMsgPayload::SourcePixels(_)
        ));
        assert!(messages[1].is_finalized());
        let pixels = messages[0].pixels().unwrap();
        assert_eq!(pixels.cover, CoverIdentity::Unrotatable);
        assert!(pixels.composite_rotation.is_some());
        assert_eq!(pixels.layout_dims, None);
        assert!(pixels.source_dims.unwrap().0 > 160);
        let width = pixels.image.resolution()[0];
        let height = pixels.image.resolution()[1];
        assert_eq!(
            pixels.image.pixels()[(height / 4) * width + width / 4].a(),
            0
        );
        assert!(pixels.image.pixels()[(height / 4) * width + width * 3 / 4].a() > 240);
        let row = catalog.load_one(&key).unwrap();
        assert_eq!(row.is_some(), cache_enabled);
        if let Some(row) = row {
            assert_eq!(row.source_dims, pixels.source_dims);
            assert!(
                row.selection_proof
                    .unwrap()
                    .grid
                    .unwrap()
                    .composite
                    .is_some()
            );
            let saved = image::load_from_memory(&row.jpeg_data).unwrap().to_rgba8();
            assert_eq!(saved.get_pixel(saved.width() / 4, saved.height() / 4)[3], 0);
        }
    }
}

#[test]
fn folder_grid_worker_failure_and_cancel_have_one_terminal_and_never_save() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("terminal");
    std::fs::create_dir_all(&folder).unwrap();
    let bad = folder.join("1.png");
    std::fs::write(&bad, b"invalid PNG").unwrap();
    let mut request = request_for(&folder);
    let key = cache_key_for_request(&request).unwrap().into_owned();
    let catalog = Arc::new(
        crate::catalog::CatalogDb::open(
            &crate::catalog::default_cache_dir(),
            folder.parent().unwrap(),
        )
        .unwrap(),
    );
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    let failed = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
    assert_eq!(failed.len(), 1);
    assert!(matches!(&failed[0].payload, ThumbMsgPayload::Failed { .. }));
    assert!(catalog.load_one(&key).unwrap().is_none());
    write_image(&bad, 80, 80, [240, 10, 10, 255]);
    let cancel = Arc::new(AtomicBool::new(true));
    request.request_id = ThumbnailRequestId::Registered(874);
    request.items_gen += 1;
    let canceled = run_worker(
        &mut request,
        &map,
        Some(&catalog),
        64,
        true,
        Some(&cancel),
        None,
    );
    assert_eq!(canceled.len(), 1);
    assert!(canceled[0].is_canceled());
    assert!(catalog.load_one(&key).unwrap().is_none());
    assert_ne!(failed[0].request_id, canceled[0].request_id);
    assert_ne!(failed[0].items_gen, canceled[0].items_gen);
}

#[test]
fn folder_grid_worker_source_cache_and_repeated_upgrade_keep_logical_dimensions() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("dimensions");
    std::fs::create_dir_all(&folder).unwrap();
    write_image(&folder.join("1.png"), 10, 20, [240, 10, 10, 255]);
    write_image(&folder.join("2.png"), 200, 400, [10, 240, 10, 255]);
    let mut request = request_for(&folder);
    let catalog = Arc::new(
        crate::catalog::CatalogDb::open(
            &crate::catalog::default_cache_dir(),
            folder.parent().unwrap(),
        )
        .unwrap(),
    );
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    let source = run_worker(&mut request, &map, Some(&catalog), 32, true, None, None);
    let source_pixels = source.iter().find_map(ThumbMsg::pixels).unwrap();
    let logical = source_pixels.source_dims;
    assert!(logical.unwrap().1 >= 800);
    assert!(source[1].is_finalized());
    let cached = run_worker(&mut request, &map, Some(&catalog), 32, true, None, None);
    assert_eq!(cached.len(), 1);
    let cached_pixels = cached[0].pixels().unwrap();
    assert_eq!(cached_pixels.source_dims, logical);
    assert_eq!(
        cached_pixels.composite_rotation,
        source_pixels.composite_rotation
    );
    request.source_policy = LoadSourcePolicy::SourceOnly;
    request.request_id = ThumbnailRequestId::Registered(875);
    request.items_gen += 1;
    let upgraded = run_worker(&mut request, &map, Some(&catalog), 256, true, None, None);
    let upgraded_pixels = upgraded[0].pixels().unwrap();
    assert!(upgraded[1].is_finalized());
    assert_eq!(upgraded_pixels.source_dims, logical);
    assert!(upgraded_pixels.image.resolution()[1] > source_pixels.image.resolution()[1]);
    let repeated = run_worker(&mut request, &map, Some(&catalog), 256, true, None, None);
    assert_eq!(repeated[0].pixels().unwrap().source_dims, logical);
    assert_eq!(
        repeated[0].pixels().unwrap().image.resolution(),
        upgraded_pixels.image.resolution()
    );
    assert_ne!(source[0].request_id, upgraded[0].request_id);
    assert_ne!(source[0].items_gen, upgraded[0].items_gen);
}

fn assert_single_grid_parity(single: &[ThumbMsg], grid: &[ThumbMsg]) {
    let single = single.iter().find_map(ThumbMsg::pixels).unwrap();
    let grid = grid.iter().find_map(ThumbMsg::pixels).unwrap();
    assert_eq!(single.image.resolution(), grid.image.resolution());
    assert_eq!(single.image.pixels(), grid.image.pixels());
    assert_eq!(single.cover, grid.cover);
    assert_eq!(single.auto_material, grid.auto_material);
    assert_eq!(single.source_dims, grid.source_dims);
    assert_eq!(single.layout_dims, grid.layout_dims);
    assert!(grid.composite_rotation.is_none());
}

fn single_request(grid: &LoadRequest) -> LoadRequest {
    let mut request = grid.clone();
    request.folder_grid = false;
    request.cache_key_override = folder_thumb_auto_cache_key_for_path(
        &request.path,
        false,
        request.folder_thumb_sort.unwrap(),
        request.folder_thumb_depth,
    );
    request.source_policy = LoadSourcePolicy::SourceOnly;
    request
}

#[test]
fn folder_grid_recursive_image_pin_preserves_single_pixels_cover_and_material() {
    use crate::folder_thumb_pins::{FileKind, FolderPinSource};
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("pin-parent");
    let child = folder.join("child");
    std::fs::create_dir_all(&child).unwrap();
    write_image(&child.join("1.png"), 100, 50, [240, 10, 10, 255]);
    let pinned = child.join("2.png");
    write_image(&pinned, 50, 100, [10, 240, 10, 255]);
    let pins =
        crate::folder_thumb_pins::FolderThumbPinDb::open_at(&data.path().join("pins.db")).unwrap();
    pins.set(
        &child,
        &FolderPinSource::File {
            rel: "2.png".into(),
            kind: FileKind::Image,
        },
    )
    .unwrap();
    let mut grid = request_for(&folder);
    grid.source_policy = LoadSourcePolicy::SourceOnly;
    let resolved = resolve_read_after_cache_miss(&grid, Some(&pins), None);
    assert!(resolved.folder_composite.is_none());
    assert!(
        resolved
            .folder_selection_proof
            .unwrap()
            .grid
            .unwrap()
            .composite
            .is_none()
    );
    let mut single = single_request(&grid);
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    let single_pixels = run_worker(&mut single, &map, None, 64, false, None, Some(&pins));
    let grid_pixels = run_worker(&mut grid, &map, None, 64, false, None, Some(&pins));
    assert_single_grid_parity(&single_pixels, &grid_pixels);
    assert_eq!(
        grid_pixels[0].pixels().unwrap().cover,
        CoverIdentity::Page(crate::adjustment_db::normalize_path(&pinned))
    );
}

#[test]
fn folder_grid_cached_archive_cover_preserves_single_pixels_cover_and_material() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("cached-parent");
    std::fs::create_dir_all(&folder).unwrap();
    let archive = folder.join("1-book.cbz");
    std::fs::write(
        &archive,
        b"not an archive: only the existing tile may be read",
    )
    .unwrap();
    let child_catalog =
        crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), &folder).unwrap();
    let cover = CoverIdentity::Page(crate::adjustment_db::zip_entry_key(&archive, "cover.png"));
    let crop = crate::folder_thumb_pins::CoverCrop::new([100_000, 0, 900_000, 1_000_000])
        .unwrap()
        .unwrap();
    let material = crate::cover_auto_material::AutoMaterial::Automatic(
        crate::cover_auto_material::AutoCropResults::new([Some(crop); 4]),
    );
    let webp = crate::catalog::encode_thumb_webp(&solid(40, 80, [10, 240, 10, 255]), 80, 85.0)
        .unwrap()
        .0;
    let metadata = std::fs::metadata(&archive).unwrap();
    child_catalog
        .save_thumb_bytes(
            "zipthumb:1-book.cbz",
            crate::ui_helpers::mtime_secs(&metadata),
            metadata.len() as i64,
            Some((400, 800)),
            &webp,
            &cover,
            material,
        )
        .unwrap();
    let mut grid = request_for(&folder);
    grid.source_policy = LoadSourcePolicy::SourceOnly;
    let resolved = resolve_read_after_cache_miss(&grid, None, None);
    assert!(matches!(resolved.location, ReadLocation::ChildCached));
    assert!(resolved.folder_composite.is_none());
    let mut single = single_request(&grid);
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    let single_pixels = run_worker(&mut single, &map, None, 64, false, None, None);
    let grid_pixels = run_worker(&mut grid, &map, None, 64, false, None, None);
    assert_single_grid_parity(&single_pixels, &grid_pixels);
    assert_eq!(grid_pixels[0].pixels().unwrap().cover, cover);
    assert_eq!(grid_pixels[0].pixels().unwrap().auto_material, material);
}

#[test]
fn folder_grid_cache_validation_requires_grid_proof_and_existing_winner_stamp() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("winner-stamp");
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("1.png");
    write_image(&page, 80, 80, [240, 10, 10, 255]);
    let request = request_for(&folder);
    let mut proof = proof_for(&request, &page);
    compose(
        &request,
        composite_input(&folder, &[page.clone()]),
        &mut proof,
        64,
        None,
    )
    .unwrap();
    let mut entry = crate::catalog::CacheEntry {
        auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
        cover: CoverIdentity::Unrotatable,
        mtime: request.mtime,
        file_size: request.file_size,
        jpeg_data: Vec::new(),
        source_dims: None,
        layout_dims: None,
        folder_provenance: request.folder_thumb_provenance,
        selection_proof: Some(proof.clone()),
    };
    let cache = crate::catalog::default_cache_dir();
    assert!(folder_cached_row_usable_in_cache_dir(
        &request, &entry, &cache
    ));
    entry.selection_proof.as_mut().unwrap().grid = None;
    assert!(!folder_cached_row_usable_in_cache_dir(
        &request, &entry, &cache
    ));
    entry.selection_proof = Some(proof.clone());
    std::fs::write(&page, b"changed winner size").unwrap();
    assert!(
        cached_grid_current(&request, &proof).0,
        "slot zero is deliberately owned by the existing winner validation"
    );
    assert!(!folder_cached_row_usable_in_cache_dir(
        &request, &entry, &cache
    ));
}

#[test]
fn folder_grid_default_book_root_change_is_checked_when_setting_stays_none() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("default-root");
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("1.png");
    write_image(&page, 80, 80, [240, 10, 10, 255]);
    let mut request = request_for(&folder);
    request.books_root = None;
    let mut proof = proof_for(&request, &page);
    compose(
        &request,
        composite_input(&folder, &[page]),
        &mut proof,
        64,
        None,
    )
    .unwrap();
    assert!(cached_grid_current(&request, &proof).0);
    assert_eq!(snapshot(Some(&proof)).unwrap().book_root_setting, None);
    proof.grid.as_mut().unwrap().effective_books_root = data.path().join("previous-default-root");
    assert!(!cached_grid_current(&request, &proof).0);
    assert_eq!(request.books_root, None);
}

#[test]
fn folder_grid_catalog_delete_missing_retains_policy_grid_key_and_transparency() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let folder = data.path().join("retained-key");
    std::fs::create_dir_all(&folder).unwrap();
    write_image(&folder.join("1.png"), 80, 80, [240, 10, 10, 255]);
    let mut request = request_for(&folder);
    request
        .file_type_visibility
        .excluded_extensions
        .insert("jpg".into());
    request.set_folder_thumb_layout(crate::settings::FolderThumbLayout::Grid4, false);
    request.set_auto_cover_crop(Some(crate::cover_auto_crop::AutoCropIdentity {
        binding: crate::settings::ReadingDirection::Rtl,
        folders: true,
    }));
    let key = cache_key_for_request(&request).unwrap().into_owned();
    assert!(key.starts_with("folderthumb:grid4-v1:"));
    assert!(key.contains("|types:"));
    assert!(!key.contains("|autocrop:"));
    assert_eq!(request.auto_cover_crop, None);
    let catalog = Arc::new(
        crate::catalog::CatalogDb::open(
            &crate::catalog::default_cache_dir(),
            folder.parent().unwrap(),
        )
        .unwrap(),
    );
    let map = std::sync::RwLock::new(std::collections::HashMap::new());
    let messages = run_worker(&mut request, &map, Some(&catalog), 64, true, None, None);
    assert!(messages[1].is_finalized());
    let original = catalog.load_one(&key).unwrap().unwrap();
    let old_key = folder_thumb_auto_cache_key_for_path(
        &folder,
        false,
        request.folder_thumb_sort.unwrap(),
        request.folder_thumb_depth,
    )
    .unwrap();
    catalog
        .save_thumb_bytes(
            &old_key,
            request.mtime,
            0,
            original.source_dims,
            &original.jpeg_data,
            &CoverIdentity::Unrotatable,
            crate::cover_auto_material::AutoMaterial::NotAutomatic,
        )
        .unwrap();
    catalog
        .delete_missing(&std::collections::HashSet::from([key.clone()]))
        .unwrap();
    assert!(catalog.load_one(&old_key).unwrap().is_none());
    let retained = catalog.load_one(&key).unwrap().unwrap();
    assert_eq!(retained.jpeg_data, original.jpeg_data);
    let image = image::load_from_memory(&retained.jpeg_data)
        .unwrap()
        .to_rgba8();
    assert_eq!(
        image.get_pixel(image.width() * 3 / 4, image.height() * 3 / 4)[3],
        0
    );
}
