//! §1.1036: page facets share the listing metadata proof and display values.
use super::*;
use crate::settings::{
    FacetDurationPreset, FacetPageCountPreset, FacetSizePreset, GridViewMode, LazyMetric,
    ListingPageCount, SelectionInfoDisplayMode, SortOrder,
};

fn fixture() -> phase_c_support::AppTestEnv {
    let mut app = phase_c_support::setup_app();
    app.settings.grid_view_mode = GridViewMode::Thumbnail;
    app.settings.sort_order = SortOrder::FileName;
    app.settings.selection_info_display_mode = SelectionInfoDisplayMode::Hidden;
    app.settings.thumb_show_page_count = false;
    app.settings.thumb_show_media_duration = false;
    app.settings.thumb_show_resume_meter = false;
    app.settings.details_show_page_count = false;
    app.settings.details_show_created = false;
    app.settings.details_show_image_dimensions = false;
    app.settings.details_show_video_duration = false;
    app.settings.details_show_video_dimensions = false;
    app.settings.details_show_video_codec = false;
    app.settings.facet_filter = Default::default();
    let root = app.tmp.path().join("uncreated-page-facet-sources");
    app.install_new_items(
        vec![
            GridItem::ZipFile(root.join("short.zip")),
            GridItem::PdfFile(root.join("medium.pdf")),
            GridItem::Folder(root.join("photos")),
            GridItem::ConvertibleArchive {
                path: root.join("long.rar"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::Video(root.join("video.mp4")),
            GridItem::Audio(root.join("audio.flac")),
            GridItem::Image(root.join("image.png")),
            GridItem::PdfFile(root.join("unconverted.epub")),
            GridItem::ZipFile(root.join("failed.zip")),
            GridItem::ZipFile(root.join("zero.zip")),
            GridItem::Stack {
                key: "group".into(),
                representative: root.join("group_01.jpg"),
                count: 20,
            },
        ],
        vec![Some((100, 2048)); 11],
    );
    app.image_metas[2] = Some((100, 0));
    app.ai_model_facet_requested = false;
    app.duration_facet_requested = false;
    app.page_count_facet_requested = false;
    app.selected = None;
    app.visible_indices = (0..app.items.len()).collect();
    app.details_tag_prewarm_indices = vec![0];
    app.keep_set = HashSet::from([0]);
    app
}

fn cache_pages(app: &mut App, idx: usize, count: Option<u32>, failed: bool) {
    let key = app.details_lazy_cache_key(idx).unwrap();
    let (source_mtime, source_size) = app.image_metas[idx].unwrap_or((0, 0));
    let password_revision = match &app.items[idx] {
        GridItem::PdfFile(path) => Some(app.pdf_passwords.credential_revision(path)),
        _ => None,
    };
    let generation = matches!(&app.items[idx], GridItem::PdfFile(path)
        if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("epub")))
    .then_some(app.items_generation);
    let fingerprint = app.current_page_count_identity().fingerprint;
    app.details_lazy_meta.insert(
        key,
        DetailsLazyMeta {
            source_mtime,
            source_size,
            page_count: count,
            page_count_checked: true,
            page_count_failed: failed,
            page_count_fingerprint: fingerprint,
            page_count_generation: generation,
            page_count_pdf_password_revision: password_revision,
            ..Default::default()
        },
    );
}

fn cache_all(app: &mut App) {
    for (idx, count, failed) in [
        (0, Some(10), false),
        (1, Some(20), false),
        (2, Some(50), false),
        (3, Some(201), false),
        (7, None, false),
        (8, Some(9), true),
        (9, Some(0), false),
    ] {
        cache_pages(app, idx, count, failed);
    }
}

fn pending(app: &mut App) -> (Arc<AtomicBool>, mpsc::Sender<DetailsMetaEvent>) {
    let (tx, rx) = mpsc::channel();
    let (priority_tx, _priority_rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.details_meta_pending = Some(DetailsMetaPending {
        page_count_identity: app.current_page_count_identity(),
        page_count_targets_requested: false,
        scan_scope: DetailsMetaScanScope::AllRequirements,
        listing_meta_scan: Some(app.listing_meta_scan_snapshot()),
        visible_revision: app.details_lazy_visible_revision,
        selection_target_key: None,
        normal_target_keys: HashSet::new(),
        cancel: Arc::clone(&cancel),
        phase: DetailsMetaPendingPhase::Loading { rx, priority_tx },
    });
    app.details_image_dims_state = LazyColumnState::Loading { done: 0, total: 7 };
    (cancel, tx)
}

fn prove_pages(app: &mut App) {
    app.request_page_count_facet_load();
    let scan = app.listing_meta_scan_snapshot();
    app.complete_listing_meta_scan(Some(scan));
    assert!(app.page_count_scan_ready());
}

#[test]
fn page_facet_1036_menu_requests_all_books_without_other_metadata_or_sort_permission() {
    let mut app = fixture();
    assert!(!app.page_counts_wanted());
    app.top_level_grid_view
        .replace_surface(top_level_grid_view::TopLevelGridSurface::Bookmarks);
    assert!(!app.listing_sort_capabilities().lazy_metric_allowed);
    app.request_page_count_facet_load();
    assert!(app.page_count_facet_requested);
    assert!(app.details_lazy_columns_visible());
    assert_eq!(
        app.listing_meta_requirements(),
        ListingMetaRequirements {
            page_count: true,
            ..Default::default()
        }
    );
    app.visible_indices = vec![0];
    app.search_filter = Some(HashSet::from([0]).into());
    for idx in 0..app.items.len() {
        let target = app.details_meta_target_for_idx(idx, &HashSet::from([0]), false);
        if [0, 1, 2, 3, 7, 8, 9].contains(&idx) {
            let target = target.expect("whole-listing demand includes hidden books");
            assert!(target.load_page_count);
            assert!(!target.load_video_meta && !target.load_ai_metadata);
            assert!(!target.load_created_at && !target.load_image_dims);
        } else {
            assert!(target.is_none(), "unrelated row {idx}");
        }
    }
    cache_all(&mut app);
    assert!(
        app.page_counts_wanted(),
        "demand persists after the last value"
    );
}

#[test]
fn page_facet_1036_aggregate_search_worker_counts_hidden_books_from_distinct_parents() {
    use std::io::Write;
    let mut app = fixture();
    assert!(crate::catalog::default_cache_dir().starts_with(app.tmp.path()));
    let mut items = Vec::new();
    let mut metas = Vec::new();
    for (parent, count) in [("first-parent", 2), ("other-parent", 3)] {
        let folder = app.tmp.path().join(parent);
        std::fs::create_dir(&folder).unwrap();
        // The same basename must resolve through each book's own parent catalog.
        let path = folder.join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for page in 0..count {
            zip.start_file(
                format!("{page:03}.jpg"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(b"page count only; decoding is unnecessary")
                .unwrap();
        }
        zip.finish().unwrap();
        metas.push(crate::catalog::media_source_identity(&path));
        items.push(GridItem::ZipFile(path));
    }
    items.push(GridItem::Video(app.tmp.path().join("unprobed.mp4")));
    metas.push(Some((100, 2048)));
    app.install_new_items(items, metas);
    app.top_level_grid_view
        .replace_surface(top_level_grid_view::TopLevelGridSurface::Search(
            top_level_grid_view::TopLevelSearchView::Global,
        ));
    app.global_search.active = true;
    app.items_are_global_search_view = true;
    app.current_folder = None;
    app.visible_indices = vec![0];
    app.search_filter = Some(HashSet::from([0]).into());
    app.details_tag_prewarm_indices = vec![0];
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    assert!(!app.listing_sort_capabilities().lazy_metric_allowed);
    assert!(!app.settings.thumb_show_page_count && !app.settings.details_show_page_count);
    assert!(app.details_lazy_meta.is_empty());
    let ctx = egui::Context::default();
    app.start_details_meta_load(&ctx);
    assert!(
        app.details_meta_pending.is_some(),
        "actual ZIP work has not been proven from cache"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.details_meta_pending.is_some() {
        app.poll_details_meta_load(&ctx);
        assert!(
            std::time::Instant::now() < deadline,
            "aggregate page worker did not finish"
        );
        std::thread::yield_now();
    }
    assert!(app.page_count_scan_ready());
    assert_eq!(app.visible_indices, [0]);
    assert_eq!(app.listing_meta_scan_proof.unwrap().items_len, 3);
    assert_eq!(
        app.listing_meta_scan_proof.unwrap().page_count_identity,
        Some(app.current_page_count_identity())
    );
    for (idx, count) in [(0, 2), (1, 3)] {
        let meta = app
            .details_lazy_meta_for_idx(idx)
            .expect("real worker result");
        assert_eq!(meta.page_count, Some(count));
        assert!(meta.page_count_checked && !meta.page_count_failed);
        assert!(!meta.ai_metadata_checked);
        assert!(meta.created_at.is_none() && meta.image_dims.is_none());
        assert!(matches!(meta.media, DetailsMediaMeta::NotFetched));
        assert!(app.page_count_matches_preset(idx, FacetPageCountPreset::Upto10));
    }
    assert!(
        app.details_lazy_meta_for_idx(2).is_none(),
        "page facet must not probe video"
    );
}

#[test]
fn page_facet_1036_install_restores_request_from_preset_including_empty_range() {
    let mut app = fixture();
    app.request_page_count_facet_load();
    app.install_new_items(Vec::new(), Vec::new());
    assert!(!app.page_count_facet_requested);
    for preset in [
        FacetPageCountPreset::Upto10,
        FacetPageCountPreset::Range {
            min: None,
            max: None,
        },
    ] {
        app.settings.facet_filter.page_count_preset = Some(preset);
        app.install_new_items(Vec::new(), Vec::new());
        assert!(app.page_count_facet_requested);
        assert!(app.listing_meta_requirements().page_count);
    }
    app.settings.facet_filter.page_count_preset = None;
    app.install_new_items(Vec::new(), Vec::new());
    assert!(!app.page_count_facet_requested);
}

#[test]
fn page_facet_1036_first_menu_request_retires_old_requirements_and_reopening_is_idempotent() {
    let mut app = fixture();
    app.duration_facet_requested = true;
    let (cancel, old_tx) = pending(&mut app);
    app.request_page_count_facet_load();
    assert!(cancel.load(Ordering::Relaxed));
    assert!(app.details_meta_pending.is_none());
    assert!(
        old_tx
            .send(DetailsMetaEvent::Finished {
                generation: app.items_generation,
                failed: 0
            })
            .is_err()
    );
    let revision = app.details_lazy_visible_revision;
    app.request_page_count_facet_load();
    assert_eq!(app.details_lazy_visible_revision, revision);
    prove_pages(&mut app);
    let proof = app.listing_meta_scan_proof;
    app.page_count_facet_requested = false;
    app.request_page_count_facet_load();
    assert_eq!(app.listing_meta_scan_proof, proof);
    assert_eq!(
        app.details_lazy_visible_revision, revision,
        "already proven pages require no invalidation"
    );
}

#[test]
fn page_facet_1036_finished_proves_then_reprojects_and_ignore_preserves_other_facets() {
    let mut app = fixture();
    cache_all(&mut app);
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices.len(),
        11,
        "unproven condition passes through"
    );
    assert_eq!(app.facet_page_count_counts(), [0; 6]);
    let (_, tx) = pending(&mut app);
    tx.send(DetailsMetaEvent::Finished {
        generation: app.items_generation,
        failed: 1,
    })
    .unwrap();
    app.poll_details_meta_load(&egui::Context::default());
    assert!(app.page_count_facet_ready());
    assert_eq!(
        app.visible_indices,
        [0],
        "Finished must publish the new projection"
    );
    for idx in 1..app.items.len() {
        assert!(!app.passes_facet_filter(idx, None), "row {idx}");
        assert!(app.passes_facet_filter(idx, Some(FacetField::PageCount)));
    }
    app.settings.facet_filter.size_preset = Some(FacetSizePreset::MiB1To10);
    assert!(!app.passes_facet_filter(0, Some(FacetField::PageCount)));
    assert!(
        app.lazy_metric_loading_text(LazyMetric::PageCount)
            .is_none()
    );
}

#[test]
fn page_facet_1036_value_predicate_excludes_missing_unavailable_zero_media_and_stack() {
    let mut app = fixture();
    let preset = FacetPageCountPreset::Range {
        min: Some(1),
        max: None,
    };
    assert!(!app.page_count_matches_preset(0, preset), "not fetched");
    cache_all(&mut app);
    for idx in 0..app.items.len() {
        assert_eq!(
            app.page_count_matches_preset(idx, preset),
            idx < 4,
            "row {idx}"
        );
    }
    prove_pages(&mut app);
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Range {
        min: None,
        max: None,
    });
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices.len(),
        app.items.len(),
        "empty range is ineffective"
    );
}

#[test]
fn page_facet_1036_counts_ignore_own_field_and_match_independent_bucket_queries() {
    let mut app = fixture();
    cache_all(&mut app);
    prove_pages(&mut app);
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Over200);
    app.search_filter = Some(HashSet::from([0, 1, 2, 4, 8, 9, 10]).into());
    app.settings.facet_filter.size_preset = Some(FacetSizePreset::Under1MiB);
    app.rebuild_visible_indices();
    assert!(app.visible_indices.is_empty());
    let candidates = app.facet_candidate_indices(FacetField::PageCount);
    let expected: Vec<_> = FacetPageCountPreset::all()
        .iter()
        .map(|&preset| {
            candidates
                .iter()
                .filter(|&&idx| app.page_count_matches_preset(idx, preset))
                .count()
        })
        .collect();
    let (counts, candidate_len) = app.facet_page_count_counts_with_candidates();
    assert_eq!(candidate_len, candidates.len());
    assert_eq!(counts.as_slice(), expected.as_slice());
    assert_eq!(
        counts,
        [1, 1, 0, 0, 0, 0],
        "size condition excludes the zero-size image folder"
    );
}

#[test]
fn page_facet_1036_counts_bucket_inclusive_boundaries_and_recompute_after_new_identity() {
    let mut app = fixture();
    let pages = [1, 10, 11, 20, 21, 50, 51, 100, 101, 200, 201, u32::MAX, 0];
    let root = app.tmp.path().join("bucket-boundary-books");
    app.install_new_items(
        (0..pages.len())
            .map(|idx| GridItem::ZipFile(root.join(format!("{idx}.zip"))))
            .collect(),
        vec![Some((100, 2048)); pages.len()],
    );
    for (idx, count) in pages.into_iter().enumerate() {
        cache_pages(&mut app, idx, Some(count), false);
    }
    prove_pages(&mut app);
    assert_eq!(app.facet_page_count_counts(), [2; 6]);
    // A menu can stay open without a selected page condition. A new recognition
    // identity and zero-target cached completion must still yield new counts.
    app.settings.show_hidden_files = !app.settings.show_hidden_files;
    let identity = app.current_page_count_identity();
    app.refresh_page_count_proof_identity(identity);
    assert_eq!(app.facet_page_count_counts(), [0; 6]);
    for idx in 0..pages.len() {
        cache_pages(&mut app, idx, Some(7), false);
    }
    app.start_details_meta_load(&egui::Context::default());
    assert!(app.details_meta_pending.is_none());
    assert_eq!(app.facet_page_count_counts(), [13, 0, 0, 0, 0, 0]);
}

#[test]
fn page_facet_1036_display_sort_and_filter_share_zip_pdf_folder_values_with_book_mode_off() {
    let mut app = fixture();
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.thumb_show_page_count = true;
    cache_all(&mut app);
    prove_pages(&mut app);
    let fingerprint = app.current_page_count_identity().fingerprint;
    for (idx, count, preset) in [
        (0, 10, FacetPageCountPreset::Upto10),
        (1, 20, FacetPageCountPreset::Pages11To20),
        (2, 50, FacetPageCountPreset::Pages21To50),
    ] {
        assert_eq!(
            app.details_page_count_value(idx),
            Some(PageCountValue::Known(count))
        );
        assert_eq!(
            app.thumbnail_page_count_text(idx),
            Some(format!("{count}P"))
        );
        assert_eq!(
            app.listing_page_count_for_item(
                &app.items[idx],
                app.image_metas[idx].unwrap(),
                fingerprint
            ),
            Some(ListingPageCount::Known(count))
        );
        for &candidate in FacetPageCountPreset::all() {
            assert_eq!(
                app.page_count_matches_preset(idx, candidate),
                candidate == preset
            );
        }
    }
}

#[test]
fn page_facet_1036_drive_rows_are_immediately_ready_zero_and_never_start_worker() {
    let mut app = fixture();
    let root = app.tmp.path().to_path_buf();
    app.install_new_items(vec![GridItem::Folder(root)], vec![Some((100, 0))]);
    cache_pages(&mut app, 0, Some(10), false);
    app.items_are_drive_list = true;
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    app.request_page_count_facet_load();
    let ctx = egui::Context::default();
    for _ in 0..8 {
        app.poll_details_meta_load(&ctx);
        app.rebuild_visible_indices();
        assert!(app.page_count_facet_ready());
        assert!(!app.page_counts_wanted());
        assert!(!app.page_count_scan_ready());
        assert!(app.listing_meta_scan_proof.is_none());
        assert!(app.details_meta_pending.is_none());
        assert_eq!(app.details_image_dims_state, LazyColumnState::Disabled);
        assert_eq!(app.facet_page_count_counts(), [0; 6]);
        assert!(app.visible_indices.is_empty());
        assert!(
            app.lazy_metric_loading_text(LazyMetric::PageCount)
                .is_none()
        );
    }
}

#[test]
fn page_facet_1036_zipdir_uses_tree_instead_of_stale_lazy_value() {
    let mut app = fixture();
    let entries = [
        "book.zip/001.jpg",
        "book.zip/chapter/002.jpg",
        "book.zip/003.jpg",
    ]
    .into_iter()
    .map(|entry_name| crate::zip_loader::ZipImageEntry {
        entry_name: entry_name.into(),
        uncompressed_size: 100,
        mtime: 100,
        container_ancestry: Vec::new(),
    })
    .collect();
    let tree = Arc::new(crate::zip_tree::ZipTree::build(
        app.tmp.path().join("outer.zip"),
        entries,
    ));
    let (items, metas) = tree.materialize_level(&[], SortOrder::FileName);
    app.install_new_items(items, metas);
    app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree));
    assert!(matches!(
        &app.items[0],
        GridItem::ZipDir {
            is_archive: true,
            ..
        }
    ));
    cache_pages(&mut app, 0, Some(201), false);
    assert!(app.page_count_matches_preset(0, FacetPageCountPreset::Upto10));
    assert!(!app.page_count_matches_preset(0, FacetPageCountPreset::Over200));
    assert!(!app.details_item_page_count_needs_fetch(0));
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    app.start_details_meta_load(&egui::Context::default());
    assert!(app.details_meta_pending.is_none(), "tree needs no worker");
    assert!(app.page_count_scan_ready());
    assert_eq!(app.facet_page_count_counts(), [1, 0, 0, 0, 0, 0]);
    app.zip_nav = None;
    assert!(!app.page_count_matches_preset(0, FacetPageCountPreset::Upto10));
}

#[test]
fn page_facet_1036_membership_add_delete_invalidates_and_reproves_cached_listing() {
    let mut app = fixture();
    cache_all(&mut app);
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    prove_pages(&mut app);
    let (cancel, old_tx) = pending(&mut app);
    let added = app.tmp.path().join("added.png");
    app.items.push(GridItem::Image(added));
    app.image_metas.push(Some((100, 10)));
    assert!(!app.page_count_scan_ready());
    app.poll_details_meta_load(&egui::Context::default());
    assert!(cancel.load(Ordering::Relaxed));
    assert!(
        old_tx
            .send(DetailsMetaEvent::Finished {
                generation: app.items_generation,
                failed: 0
            })
            .is_err()
    );
    assert!(app.page_count_scan_ready());
    assert_eq!(app.listing_meta_scan_proof.unwrap().items_len, 12);
    let (cancel, _tx) = pending(&mut app);
    app.items.pop();
    app.image_metas.pop();
    app.bump_items_generation();
    cache_all(&mut app); // EPUB cache belongs to the new listing generation.
    assert!(!app.page_count_scan_ready());
    app.poll_details_meta_load(&egui::Context::default());
    assert!(cancel.load(Ordering::Relaxed));
    assert!(app.page_count_scan_ready());
    assert_eq!(
        app.listing_meta_scan_proof.unwrap().generation,
        app.items_generation
    );
    assert_eq!(app.visible_indices, [0]);
}

#[test]
fn page_facet_1036_unproven_page_condition_passes_through_during_stop_then_resume_applies() {
    let mut app = fixture();
    cache_all(&mut app);
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    let (cancel, _tx) = pending(&mut app);
    app.cancel_details_meta_loading();
    let ctx = egui::Context::default();
    for _ in 0..3 {
        app.rebuild_visible_indices();
        app.poll_details_meta_load(&ctx);
        assert_eq!(app.details_image_dims_state, LazyColumnState::Cancelled);
        assert!(!app.page_count_scan_ready());
        assert!(app.details_meta_pending.is_none());
        assert_eq!(app.visible_indices.len(), 11);
    }
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(
        app.lazy_metric_loading_text(LazyMetric::PageCount)
            .as_deref(),
        Some("ページ数の読み込みを停止中")
    );
    app.resume_details_meta_loading();
    app.poll_details_meta_load(&ctx);
    assert!(app.page_count_scan_ready());
    assert_eq!(app.visible_indices, [0]);
}

#[test]
fn page_facet_1036_proven_pages_survive_duration_stop_and_only_unproven_duration_passes() {
    let mut app = fixture();
    cache_all(&mut app);
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    app.start_details_meta_load(&egui::Context::default());
    assert_eq!(app.visible_indices, [0]);
    let proof = app.listing_meta_scan_proof;
    app.settings.facet_filter.duration_preset = Some(FacetDurationPreset::Under1Minute);
    let (cancel, _tx) = pending(&mut app);
    app.cancel_details_meta_loading();
    for _ in 0..3 {
        app.poll_details_meta_load(&egui::Context::default());
        app.rebuild_visible_indices();
        assert_eq!(app.details_image_dims_state, LazyColumnState::Cancelled);
        assert_eq!(app.listing_meta_scan_proof, proof);
        assert!(app.page_count_scan_ready());
        assert!(!app.duration_scan_ready());
        assert_eq!(app.visible_indices, [0]);
        assert!(app.passes_facet_filter(1, Some(FacetField::PageCount)));
        assert!(!app.passes_facet_filter(1, Some(FacetField::Duration)));
    }
    assert!(cancel.load(Ordering::Relaxed));
    // Satisfy duration targets in memory so resuming exercises the real planner,
    // with no external probe process or source-file dependency.
    for idx in [4, 5] {
        let key = app.details_lazy_cache_key(idx).unwrap();
        app.details_lazy_meta.insert(
            key,
            DetailsLazyMeta {
                source_mtime: 100,
                source_size: 2048,
                media: DetailsMediaMeta::Unreadable,
                ..Default::default()
            },
        );
    }
    app.resume_details_meta_loading();
    app.poll_details_meta_load(&egui::Context::default());
    assert!(app.page_count_scan_ready() && app.duration_scan_ready());
    assert!(
        app.visible_indices.is_empty(),
        "proven duration excludes books"
    );
    assert!(app.passes_facet_filter(0, Some(FacetField::Duration)));
}

#[test]
fn page_facet_1036_proven_duration_survives_page_stop_and_only_unproven_pages_pass() {
    let mut app = fixture();
    cache_all(&mut app);
    app.settings.facet_filter.duration_preset = Some(FacetDurationPreset::Under1Minute);
    let key = app.details_lazy_cache_key(4).unwrap();
    app.details_lazy_meta.insert(
        key,
        DetailsLazyMeta {
            source_mtime: 100,
            source_size: 2048,
            media: DetailsMediaMeta::Read(DetailsVideoProbe {
                duration_secs: Some(30.0),
                dims: None,
                codec: None,
            }),
            ..Default::default()
        },
    );
    let scan = app.listing_meta_scan_snapshot();
    app.complete_listing_meta_scan(Some(scan));
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    let (_, _tx) = pending(&mut app);
    app.cancel_details_meta_loading();
    app.poll_details_meta_load(&egui::Context::default());
    app.rebuild_visible_indices();
    assert!(app.duration_scan_ready());
    assert!(!app.page_count_scan_ready());
    assert_eq!(app.visible_indices, [4]);
    assert!(!app.passes_facet_filter(0, Some(FacetField::PageCount)));
    assert!(app.passes_facet_filter(0, Some(FacetField::Duration)));
    app.resume_details_meta_loading();
    let key = app.details_lazy_cache_key(5).unwrap();
    app.details_lazy_meta.insert(
        key,
        DetailsLazyMeta {
            source_mtime: 100,
            source_size: 2048,
            media: DetailsMediaMeta::Unreadable,
            ..Default::default()
        },
    );
    app.poll_details_meta_load(&egui::Context::default());
    assert!(app.duration_scan_ready() && app.page_count_scan_ready());
    assert!(app.visible_indices.is_empty());
}

fn stale_identity(identity: PageCountIdentity, component: usize) -> PageCountIdentity {
    match component {
        0 => PageCountIdentity {
            fingerprint: identity.fingerprint.wrapping_add(1),
            ..identity
        },
        1 => PageCountIdentity {
            pool_revision: identity.pool_revision.wrapping_add(1),
            ..identity
        },
        2 => PageCountIdentity {
            pdf_configuration_revision: identity.pdf_configuration_revision.wrapping_add(1),
            ..identity
        },
        _ => unreachable!(),
    }
}

// Keep the context stopped while polling: this exposes the loss of qualification
// before cached results can complete another scan in the same poll.
fn assert_identity_invalidates_only_pages(component: usize) {
    let mut app = fixture();
    cache_all(&mut app);
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    prove_pages(&mut app);
    let mut proof = app.listing_meta_scan_proof.unwrap();
    proof.requirements.duration = true;
    proof.requirements.ai = true;
    proof.page_count_identity = Some(stale_identity(app.current_page_count_identity(), component));
    app.listing_meta_scan_proof = Some(proof);
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [0]);
    app.cancel_details_meta_loading();
    app.poll_details_meta_load(&egui::Context::default());
    let invalidated = app.listing_meta_scan_proof.unwrap();
    assert_eq!(
        invalidated.requirements,
        ListingMetaRequirements {
            duration: true,
            ai: true,
            page_count: false
        }
    );
    assert_eq!(invalidated.page_count_identity, None);
    assert_eq!(app.details_image_dims_state, LazyColumnState::Cancelled);
    assert!(app.details_meta_pending.is_none());
    assert_eq!(
        app.visible_indices.len(),
        11,
        "identity change reprojects proven -> unproven"
    );
    assert!(app.duration_scan_ready() && app.ai_model_facet_ready());
    // A repeated poll must keep the stopped, unproven condition passing through.
    app.poll_details_meta_load(&egui::Context::default());
    assert_eq!(app.listing_meta_scan_proof, Some(invalidated));
    assert_eq!(app.visible_indices.len(), 11);
    app.resume_details_meta_loading();
    app.poll_details_meta_load(&egui::Context::default());
    assert!(app.page_count_scan_ready());
    assert_eq!(app.visible_indices, [0]);
    assert_eq!(
        app.listing_meta_scan_proof.unwrap().page_count_identity,
        Some(app.current_page_count_identity())
    );
}

#[test]
fn page_facet_1036_fingerprint_poll_invalidates_only_pages_preserving_stop_and_other_proofs() {
    assert_identity_invalidates_only_pages(0);
}

#[test]
fn page_facet_1036_pool_revision_poll_invalidates_only_pages_preserving_stop_and_other_proofs() {
    assert_identity_invalidates_only_pages(1);
}

#[test]
fn page_facet_1036_pdf_revision_poll_invalidates_only_pages_preserving_stop_and_other_proofs() {
    assert_identity_invalidates_only_pages(2);
}

#[test]
fn page_facet_1036_actual_settings_and_pdf_revision_changes_are_detected_before_disabled_return() {
    for pdf_change in [false, true] {
        let mut app = fixture();
        cache_all(&mut app);
        prove_pages(&mut app);
        let previous = app.current_page_count_identity();
        // No active page demand or visible metadata: freshness still belongs to poll.
        app.page_count_facet_requested = false;
        if pdf_change {
            let path = match &app.items[1] {
                GridItem::PdfFile(path) => path.clone(),
                _ => unreachable!(),
            };
            app.pdf_passwords.bump_credential_revision_for_test(&path);
            assert_ne!(
                app.current_page_count_identity().pdf_configuration_revision,
                previous.pdf_configuration_revision
            );
        } else {
            app.settings.show_hidden_files = !app.settings.show_hidden_files;
            assert_ne!(
                app.current_page_count_identity().fingerprint,
                previous.fingerprint
            );
        }
        app.poll_details_meta_load(&egui::Context::default());
        assert_eq!(app.details_image_dims_state, LazyColumnState::Disabled);
        assert!(!app.page_count_scan_ready());
        assert_eq!(
            app.listing_meta_scan_proof.unwrap().page_count_identity,
            None
        );
        assert!(app.details_meta_pending.is_none());
    }
}

#[test]
fn page_facet_1036_stale_scan_rejects_only_pages_and_duration_completion_keeps_page_identity() {
    for component in 0..3 {
        let mut app = fixture();
        app.request_page_count_facet_load();
        let mut old_scan = app.listing_meta_scan_snapshot();
        old_scan.requirements.duration = true;
        old_scan.requirements.ai = true;
        old_scan.page_count_identity =
            Some(stale_identity(app.current_page_count_identity(), component));
        let accepted = app.complete_listing_meta_scan(Some(old_scan));
        assert_eq!(
            accepted,
            ListingMetaRequirements {
                duration: true,
                ai: true,
                page_count: false
            }
        );
        assert!(app.duration_scan_ready() && app.ai_model_facet_ready());
        assert!(!app.page_count_scan_ready());
        prove_pages(&mut app);
        let identity = app.listing_meta_scan_proof.unwrap().page_count_identity;
        let mut duration_only = app.listing_meta_scan_snapshot();
        duration_only.requirements = ListingMetaRequirements {
            duration: true,
            ..Default::default()
        };
        duration_only.page_count_identity = None;
        app.complete_listing_meta_scan(Some(duration_only));
        assert!(app.page_count_scan_ready());
        assert_eq!(
            app.listing_meta_scan_proof.unwrap().page_count_identity,
            identity
        );
        app.complete_listing_meta_scan(Some(old_scan));
        assert!(
            app.page_count_scan_ready(),
            "late old scan cannot erase an already current proof"
        );
        assert_eq!(
            app.listing_meta_scan_proof.unwrap().page_count_identity,
            identity
        );
    }
}

#[test]
fn page_facet_1036_changed_identity_cancels_pending_and_drops_late_finished_for_each_component() {
    for component in 0..3 {
        let mut app = fixture();
        let count = DETAILS_META_TARGET_SCAN_BUDGET_PER_FRAME + 1;
        let root = app.tmp.path().join("bounded-identity-replacement");
        app.install_new_items(
            (0..count)
                .map(|idx| GridItem::ZipFile(root.join(format!("{idx}.zip"))))
                .collect(),
            vec![Some((100, 2048)); count],
        );
        app.request_page_count_facet_load();
        let (cancel, tx) = pending(&mut app);
        let old = stale_identity(app.current_page_count_identity(), component);
        let pending = app.details_meta_pending.as_mut().unwrap();
        pending.page_count_identity = old;
        pending
            .listing_meta_scan
            .as_mut()
            .unwrap()
            .page_count_identity = Some(old);
        tx.send(DetailsMetaEvent::Finished {
            generation: app.items_generation,
            failed: 0,
        })
        .unwrap();
        app.poll_details_meta_load(&egui::Context::default());
        assert!(cancel.load(Ordering::Relaxed));
        assert!(!app.page_count_scan_ready());
        assert!(app.listing_meta_scan_proof.is_none());
        assert!(
            tx.send(DetailsMetaEvent::Finished {
                generation: app.items_generation,
                failed: 0
            })
            .is_err()
        );
        let replacement = app
            .details_meta_pending
            .as_ref()
            .expect("fresh bounded plan");
        assert!(matches!(
            replacement.phase,
            DetailsMetaPendingPhase::Planning(_)
        ));
        assert_eq!(
            replacement.page_count_identity,
            app.current_page_count_identity()
        );
        assert_eq!(
            replacement.listing_meta_scan.unwrap().page_count_identity,
            Some(app.current_page_count_identity())
        );
        assert!(!Arc::ptr_eq(&replacement.cancel, &cancel));
        app.cancel_details_meta_loading();
    }
}

#[test]
fn page_facet_1036_simultaneous_duration_facet_pages_and_sort_share_one_plan_and_change_requirements()
 {
    let mut app = fixture();
    let count = DETAILS_META_TARGET_SCAN_BUDGET_PER_FRAME * 2 + 1;
    let root = app.tmp.path().join("bounded-combined-requirements");
    let mut items = (0..count)
        .map(|idx| GridItem::Image(root.join(format!("{idx}.png"))))
        .collect::<Vec<_>>();
    items[0] = GridItem::ZipFile(root.join("visible.zip"));
    items[1] = GridItem::Video(root.join("hidden.mp4"));
    items[count - 1] = GridItem::ZipFile(root.join("late.zip"));
    app.install_new_items(items, vec![Some((100, 2048)); count]);
    app.settings.sort_order = SortOrder::PageCountAsc;
    app.settings.facet_filter.page_count_preset = Some(FacetPageCountPreset::Upto10);
    app.settings.facet_filter.duration_preset = Some(FacetDurationPreset::Under1Minute);
    app.start_details_meta_load(&egui::Context::default());
    let scan = app
        .details_meta_pending
        .as_ref()
        .unwrap()
        .listing_meta_scan
        .unwrap();
    assert_eq!(
        scan.requirements,
        ListingMetaRequirements {
            duration: true,
            page_count: true,
            ai: false
        }
    );
    let DetailsMetaPendingPhase::Planning(plan) = &app.details_meta_pending.as_ref().unwrap().phase
    else {
        panic!("bounded planning");
    };
    assert!(matches!(plan.order, DetailsMetaScanOrder::WholeListing { len, .. } if len == count));
    assert!(
        plan.background_targets
            .iter()
            .any(|target| target.idx == 1 && target.load_video_meta && !target.load_page_count)
    );
    let original_cancel = Arc::clone(&app.details_meta_pending.as_ref().unwrap().cancel);
    app.settings.sort_order = SortOrder::FileName;
    app.settings.facet_filter.page_count_preset = None;
    app.settings.facet_filter.duration_preset = None;
    assert_eq!(
        app.active_listing_meta_requirements(),
        scan.requirements,
        "promised fields remain owned by the running scan"
    );
    app.ai_model_facet_requested = true;
    app.poll_details_meta_load(&egui::Context::default());
    assert!(
        original_cancel.load(Ordering::Relaxed),
        "added requirements replace the old snapshot"
    );
    let replacement = app.details_meta_pending.as_ref().expect("new bounded plan");
    assert_eq!(
        replacement.listing_meta_scan.unwrap().requirements,
        ListingMetaRequirements {
            ai: true,
            ..Default::default()
        }
    );
    app.cancel_details_meta_loading();
}

// P3: identity changes concern only sessions that request or prove pages.
fn duration_only_plan_fixture() -> phase_c_support::AppTestEnv {
    let mut app = fixture();
    let count = DETAILS_META_TARGET_SCAN_BUDGET_PER_FRAME * 4 + 1;
    let root = app.tmp.path().join("identity-duration-only");
    let mut items = (0..count)
        .map(|idx| GridItem::Image(root.join(format!("{idx}.jpg"))))
        .collect::<Vec<_>>();
    items[0] = GridItem::Video(root.join("duration.mp4"));
    items[1] = GridItem::ZipFile(root.join("visible-book.zip"));
    items[count - 1] = GridItem::ZipFile(root.join("late-book.zip"));
    app.install_new_items(items, vec![Some((100, 2048)); count]);
    app.duration_facet_requested = true;
    app.visible_indices = (0..count).collect();
    app.details_tag_prewarm_indices = vec![0];
    app.keep_set = HashSet::from([0]);
    app
}

fn select_page_tooltip(app: &mut App, idx: usize) {
    app.settings.selection_info_display_mode = SelectionInfoDisplayMode::Tooltip;
    app.settings.thumb_tooltip_show_page_count = true;
    app.settings.thumb_tooltip_show_created = false;
    app.settings.thumb_tooltip_show_image_dimensions = false;
    app.settings.thumb_tooltip_show_video_duration = false;
    app.settings.thumb_tooltip_show_video_dimensions = false;
    app.settings.thumb_tooltip_show_video_codec = false;
    app.selected = Some(idx);
    assert_eq!(app.selection_info_lazy_target_idx(), Some(idx));
}

fn make_pending_page_identity_stale(app: &mut App, component: usize) {
    let stale = stale_identity(app.current_page_count_identity(), component);
    let pending = app.details_meta_pending.as_mut().unwrap();
    pending.page_count_identity = stale;
    if let Some(scan) = pending.listing_meta_scan.as_mut()
        && scan.requirements.page_count
    {
        scan.page_count_identity = Some(stale);
    }
    if let DetailsMetaPendingPhase::Planning(plan) = &mut pending.phase {
        // Keep the synthetic old request and its worker configuration coherent.
        match component {
            0 => {
                plan.page_count_config.fingerprint = stale.fingerprint;
                plan.page_count_config
                    .image_folder_options
                    .as_mut()
                    .unwrap()
                    .fingerprint = stale.fingerprint;
            }
            1 => {
                plan.page_count_config.pool_revision = stale.pool_revision;
                plan.page_count_config
                    .image_folder_options
                    .as_mut()
                    .unwrap()
                    .pool_revision = stale.pool_revision;
            }
            2 => plan
                .page_count_config
                .pdf_passwords
                .bump_credential_revision_for_test(Path::new("synthetic-old-password.pdf")),
            _ => unreachable!(),
        }
        assert_eq!(plan.page_count_config.identity(), stale);
    }
}

fn hold_pending_as_loading(
    app: &mut App,
) -> (
    mpsc::Sender<DetailsMetaEvent>,
    mpsc::Receiver<Vec<DetailsMetaTarget>>,
) {
    let (tx, rx) = mpsc::channel();
    let (priority_tx, priority_rx) = mpsc::channel();
    // Planning has not launched a worker. Keep its ownership and qualifications,
    // but hold a deterministic Loading receiver instead of racing native probes.
    app.details_meta_pending.as_mut().unwrap().phase =
        DetailsMetaPendingPhase::Loading { rx, priority_tx };
    (tx, priority_rx)
}

#[test]
fn page_facet_1036_duration_only_loading_ignores_all_three_identity_changes_and_finishes() {
    for component in 0..3 {
        let mut app = duration_only_plan_fixture();
        let (cancel, tx) = pending(&mut app);
        assert!(
            !app.details_meta_pending
                .as_ref()
                .unwrap()
                .page_count_targets_requested
        );
        assert!(
            !app.details_meta_pending
                .as_ref()
                .unwrap()
                .listing_meta_scan
                .unwrap()
                .requirements
                .page_count
        );
        make_pending_page_identity_stale(&mut app, component);
        tx.send(DetailsMetaEvent::Progress {
            generation: app.items_generation,
            done: 2,
            total: 7,
        })
        .unwrap();
        let ctx = egui::Context::default();
        app.poll_details_meta_load(&ctx);
        assert!(
            !cancel.load(Ordering::Relaxed),
            "unrelated identity component {component}"
        );
        let pending = app
            .details_meta_pending
            .as_ref()
            .expect("same Loading session");
        assert!(Arc::ptr_eq(&pending.cancel, &cancel));
        assert!(!pending.page_count_targets_requested);
        assert_eq!(
            app.details_image_dims_state,
            LazyColumnState::Loading { done: 2, total: 7 }
        );
        tx.send(DetailsMetaEvent::Finished {
            generation: app.items_generation,
            failed: 0,
        })
        .unwrap();
        app.poll_details_meta_load(&ctx);
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.details_meta_pending.is_none());
        assert!(app.duration_scan_ready());
        assert!(!app.page_count_scan_ready());
    }
}

#[test]
fn page_facet_1036_duration_only_planning_keeps_cursor_for_all_three_identity_changes() {
    for component in 0..3 {
        let mut app = duration_only_plan_fixture();
        let ctx = egui::Context::default();
        app.start_details_meta_load(&ctx);
        let pending = app.details_meta_pending.as_ref().unwrap();
        assert!(!pending.page_count_targets_requested);
        assert!(!pending.listing_meta_scan.unwrap().requirements.page_count);
        let cancel = Arc::clone(&pending.cancel);
        let DetailsMetaPendingPhase::Planning(plan) = &pending.phase else {
            panic!("bounded plan");
        };
        let previous_cursor = plan.order.scanned();
        make_pending_page_identity_stale(&mut app, component);
        app.poll_details_meta_load(&ctx);
        assert!(
            !cancel.load(Ordering::Relaxed),
            "unrelated identity component {component}"
        );
        let pending = app.details_meta_pending.as_ref().unwrap();
        assert!(Arc::ptr_eq(&pending.cancel, &cancel));
        assert!(!pending.page_count_targets_requested);
        let DetailsMetaPendingPhase::Planning(plan) = &pending.phase else {
            panic!("still bounded");
        };
        assert!(
            plan.order.scanned() > previous_cursor,
            "existing cursor must advance"
        );
        assert_eq!(plan.scan_slices, 2);
        app.cancel_details_meta_loading();
    }
}

fn assert_visible_page_demand_cancels_stale_identity(selection: bool, loading: bool) {
    for component in 0..3 {
        let mut app = duration_only_plan_fixture();
        if selection {
            select_page_tooltip(&mut app, 1);
        } else {
            app.settings.thumb_show_page_count = true;
            app.details_tag_prewarm_indices = vec![1];
            app.keep_set = HashSet::from([1]);
        }
        let ctx = egui::Context::default();
        app.start_details_meta_load(&ctx);
        let pending = app.details_meta_pending.as_ref().unwrap();
        assert!(
            !pending.listing_meta_scan.unwrap().requirements.page_count,
            "duration proof only"
        );
        assert!(
            pending.page_count_targets_requested,
            "actual visible page target must own freshness"
        );
        let DetailsMetaPendingPhase::Planning(plan) = &pending.phase else {
            panic!("bounded plan");
        };
        assert!(
            plan.visible_targets
                .iter()
                .any(|target| target.idx == 1 && target.load_page_count)
        );
        let cancel = Arc::clone(&pending.cancel);
        let held_loading = loading.then(|| hold_pending_as_loading(&mut app));
        make_pending_page_identity_stale(&mut app, component);
        app.poll_details_meta_load(&ctx);
        assert!(
            cancel.load(Ordering::Relaxed),
            "component {component}, selection={selection}, loading={loading}"
        );
        assert!(!app.page_count_scan_ready());
        let replacement = app
            .details_meta_pending
            .as_ref()
            .expect("fresh bounded plan");
        assert!(!Arc::ptr_eq(&replacement.cancel, &cancel));
        assert_eq!(
            replacement.page_count_identity,
            app.current_page_count_identity()
        );
        assert!(replacement.page_count_targets_requested);
        if let Some((tx, priority_rx)) = held_loading {
            assert!(
                tx.send(DetailsMetaEvent::Finished {
                    generation: app.items_generation,
                    failed: 0
                })
                .is_err()
            );
            assert!(matches!(
                priority_rx.try_recv(),
                Err(mpsc::TryRecvError::Disconnected)
            ));
        }
        app.cancel_details_meta_loading();
    }
}

#[test]
fn page_facet_1036_badge_page_targets_cancel_stale_planning_without_page_proof_requirement() {
    assert_visible_page_demand_cancels_stale_identity(false, false);
}

#[test]
fn page_facet_1036_badge_page_targets_cancel_stale_loading_without_page_proof_requirement() {
    assert_visible_page_demand_cancels_stale_identity(false, true);
}

#[test]
fn page_facet_1036_selection_page_targets_cancel_stale_planning_without_page_proof_requirement() {
    assert_visible_page_demand_cancels_stale_identity(true, false);
}

#[test]
fn page_facet_1036_selection_page_targets_cancel_stale_loading_without_page_proof_requirement() {
    assert_visible_page_demand_cancels_stale_identity(true, true);
}

#[test]
fn page_facet_1036_first_page_target_in_later_plan_slice_rejects_stale_configuration() {
    for selection in [false, true] {
        for component in 0..3 {
            let mut app = duration_only_plan_fixture();
            let ctx = egui::Context::default();
            app.start_details_meta_load(&ctx);
            let pending = app.details_meta_pending.as_ref().unwrap();
            assert!(!pending.page_count_targets_requested);
            let cancel = Arc::clone(&pending.cancel);
            make_pending_page_identity_stale(&mut app, component);
            if selection {
                select_page_tooltip(&mut app, 1);
            } else {
                app.settings.thumb_show_page_count = true;
                // This book is in the next scan slice. Isolate plan admission
                // from the separate poll-time priority admission exercised below.
                let idx = DETAILS_META_TARGET_SCAN_BUDGET_PER_FRAME + 1;
                let path = app.tmp.path().join("newly-visible-book.zip");
                app.items[idx] = GridItem::ZipFile(path);
                let DetailsMetaPendingPhase::Planning(plan) =
                    &mut app.details_meta_pending.as_mut().unwrap().phase
                else {
                    unreachable!();
                };
                plan.visible_near.insert(idx);
            }
            let current_identity = app.current_page_count_identity();
            app.advance_details_meta_target_plan(&ctx, current_identity);
            assert!(
                cancel.load(Ordering::Relaxed),
                "first page target must reject component {component}"
            );
            assert!(app.details_meta_pending.is_none());
            assert_eq!(app.details_image_dims_state, LazyColumnState::NotRequested);
            assert!(!app.page_count_scan_ready());
        }
    }
}

#[test]
fn page_facet_1036_late_priority_page_request_never_reaches_a_stale_duration_worker() {
    for component in 0..3 {
        let mut app = duration_only_plan_fixture();
        app.settings.thumb_show_page_count = true;
        let (cancel, _unused_tx) = pending(&mut app);
        let (tx, priority_rx) = hold_pending_as_loading(&mut app);
        make_pending_page_identity_stale(&mut app, component);
        assert!(
            !app.details_meta_pending
                .as_ref()
                .unwrap()
                .page_count_targets_requested
        );
        app.details_tag_prewarm_indices = vec![1];
        app.keep_set = HashSet::from([1]);
        app.poll_details_meta_load(&egui::Context::default());
        assert!(cancel.load(Ordering::Relaxed));
        assert!(
            matches!(
                priority_rx.try_recv(),
                Err(mpsc::TryRecvError::Disconnected)
            ),
            "old worker must receive no stale page target"
        );
        assert!(
            tx.send(DetailsMetaEvent::Finished {
                generation: app.items_generation,
                failed: 0
            })
            .is_err()
        );
        let replacement = app
            .details_meta_pending
            .as_ref()
            .expect("fresh bounded plan");
        assert_eq!(
            replacement.page_count_identity,
            app.current_page_count_identity()
        );
        assert!(replacement.page_count_targets_requested);
        app.cancel_details_meta_loading();
    }
}

#[test]
fn page_facet_1036_late_priority_page_request_stickily_qualifies_loading_for_identity_checks() {
    for component in 0..3 {
        let mut app = duration_only_plan_fixture();
        app.settings.thumb_show_page_count = true;
        let (cancel, _unused_tx) = pending(&mut app);
        let (_tx, priority_rx) = hold_pending_as_loading(&mut app);
        app.details_tag_prewarm_indices = vec![1];
        app.keep_set = HashSet::from([1]);
        let ctx = egui::Context::default();
        app.poll_details_meta_load(&ctx);
        assert!(!cancel.load(Ordering::Relaxed));
        let requested = priority_rx.try_recv().expect("fresh priority page request");
        assert!(
            requested
                .iter()
                .any(|target| target.idx == 1 && target.load_page_count)
        );
        let pending = app.details_meta_pending.as_ref().unwrap();
        assert!(Arc::ptr_eq(&pending.cancel, &cancel));
        assert!(pending.page_count_targets_requested);
        assert!(!pending.listing_meta_scan.unwrap().requirements.page_count);
        // Even after visibility moves away, the old worker still owns that page
        // request. Its sticky flag cannot be inferred from the current viewport.
        app.details_tag_prewarm_indices = vec![0];
        app.keep_set = HashSet::from([0]);
        make_pending_page_identity_stale(&mut app, component);
        app.poll_details_meta_load(&ctx);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(!app.page_count_scan_ready());
        app.cancel_details_meta_loading();
    }
}

#[test]
#[ignore = "release-only 100k-row performance acceptance; run via run-heavy"]
fn page_facet_1036_counts_bench() {
    assert!(
        !cfg!(debug_assertions),
        "measure this acceptance gate in release"
    );
    let mut app = fixture();
    let count = 100_000;
    let root = app.tmp.path().join("synthetic-count-bench");
    app.install_new_items(
        (0..count)
            .map(|idx| {
                let path = root.join(format!("{idx:06}"));
                if idx % 2 == 0 {
                    GridItem::ZipFile(path.with_extension("zip"))
                } else {
                    GridItem::Video(path.with_extension("mp4"))
                }
            })
            .collect(),
        vec![Some((100, 2048)); count],
    );
    for idx in (0..count).step_by(2) {
        // Cover all buckets while keeping precisely half the rows books.
        cache_pages(
            &mut app,
            idx,
            Some([10, 20, 50, 100, 200, 201][(idx / 2) % 6]),
            false,
        );
    }
    for idx in (1..count).step_by(2) {
        let key = app.details_lazy_cache_key(idx).unwrap();
        let (source_mtime, source_size) = app.image_metas[idx].unwrap();
        app.details_lazy_meta.insert(
            key,
            DetailsLazyMeta {
                source_mtime,
                source_size,
                media: DetailsMediaMeta::Read(DetailsVideoProbe {
                    duration_secs: Some([30.0, 300.0, 1800.0, 7200.0][(idx / 2) % 4]),
                    dims: None,
                    codec: None,
                }),
                ..Default::default()
            },
        );
    }
    app.request_duration_facet_load();
    prove_pages(&mut app);
    assert!(app.duration_scan_ready());
    assert_eq!(app.items.len(), count);
    assert_eq!(
        app.items
            .iter()
            .filter(|item| matches!(item, GridItem::ZipFile(_)))
            .count(),
        count / 2
    );
    assert_eq!(
        app.items
            .iter()
            .filter(|item| matches!(item, GridItem::Video(_)))
            .count(),
        count / 2
    );
    // Both menus build all candidates and read metadata for half of the rows.
    // Duration must perform the cache-key allocation and lookup for each preset.
    assert_eq!(
        app.facet_candidate_indices(FacetField::PageCount).len(),
        count
    );
    assert_eq!(
        app.facet_candidate_indices(FacetField::Duration).len(),
        count
    );
    let expected_pages = [8334, 8334, 8333, 8333, 8333, 8333];
    let expected_durations = [12_500; 4];
    let duration_presets = FacetDurationPreset::all();
    assert_eq!(duration_presets.len(), expected_durations.len());
    assert!(expected_pages.iter().all(|&count| count > 0));
    assert!(expected_durations.iter().all(|&count| count > 0));
    let mut duration_counts = vec![0; duration_presets.len()];
    // Warm both paths before sampling, as in the original page-count benchmark.
    assert_eq!(app.facet_page_count_counts(), expected_pages);
    for (&preset, &expected) in duration_presets.iter().zip(&expected_durations) {
        assert_eq!(app.facet_duration_count(preset), expected);
    }
    let mut page_samples = Vec::with_capacity(25);
    let mut duration_samples = Vec::with_capacity(25);
    for sample in 0..25 {
        // Alternate which menu runs first to avoid a fixed ordering advantage.
        for measure_pages in [sample % 2 == 0, sample % 2 != 0] {
            let started = std::time::Instant::now();
            if measure_pages {
                let actual = std::hint::black_box(app.facet_page_count_counts());
                page_samples.push(started.elapsed());
                assert_eq!(actual, expected_pages);
            } else {
                // Match draw_facet_duration_menu: one count per preset each frame.
                for (&preset, actual) in duration_presets.iter().zip(&mut duration_counts) {
                    *actual = std::hint::black_box(app.facet_duration_count(preset));
                }
                duration_samples.push(started.elapsed());
                assert_eq!(duration_counts, expected_durations);
            }
        }
    }
    page_samples.sort_unstable();
    duration_samples.sort_unstable();
    let page_median = page_samples[page_samples.len() / 2];
    let duration_median = duration_samples[duration_samples.len() / 2];
    eprintln!(
        "page_facet_1036_counts_bench: 100000 rows, 50000 books, 50000 videos, page_median={page_median:?}, page_min={:?}, page_max={:?}, duration_median={duration_median:?}, duration_min={:?}, duration_max={:?}, duration_presets={}",
        page_samples[0],
        page_samples[page_samples.len() - 1],
        duration_samples[0],
        duration_samples[duration_samples.len() - 1],
        duration_presets.len()
    );
    assert!(
        page_median <= duration_median,
        "100k-row page count median exceeds duration menu median: pages={page_median:?}, duration={duration_median:?}"
    );
}
