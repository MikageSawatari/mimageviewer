use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

fn editor_harness(
    app: crate::app::AppTestEnvForTest,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    editor_harness_at_size(app, egui::vec2(1093.0, 614.0))
}

fn editor_harness_at_size(
    app: crate::app::AppTestEnvForTest,
    size: egui::Vec2,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(size)
        .build_ui_state(
            |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                app.show_favorites_editor_dialog(&root_ui.ctx().clone());
                app.draw_favorite_default_clear_confirm_dialog(&root_ui.ctx().clone());
            },
            app,
        )
}

#[test]
fn favorites_editor_select_all_item_off_applies_and_saves_once() {
    use crate::settings::{FavoriteEntry, save_generation};
    use egui_kittest::kittest::Queryable;

    let mut app = crate::app::setup_app_for_test();
    for (name, enabled) in [("alpha", true), ("beta", false), ("gamma", true)] {
        let path = app.tmp.path().join(name);
        let mut favorite = FavoriteEntry::new(name.into(), path);
        favorite.auto_index_metadata = enabled;
        app.settings.favorites.push(favorite);
    }
    app.show_favorites_editor = true;
    let mut harness = editor_harness(app);
    harness.run_steps(3);
    harness.get_by_label("すべて選ぶ").click();
    harness.run_steps(3);
    let saved = save_generation();
    assert!(
        !harness
            .get_by_label("アイテム索引をオン")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !harness
            .get_by_label("アイテム索引をオフ")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("アイテム索引をオフ").click();
    harness.run_steps(3);
    assert!(
        harness
            .state()
            .settings
            .favorites
            .iter()
            .all(|favorite| !favorite.auto_index_metadata)
    );
    assert_eq!(save_generation(), saved + 1);
    assert!(
        harness
            .get_by_label("アイテム索引をオフ")
            .accesskit_node()
            .is_disabled()
    );
    let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
    assert!(
        db.load_into_settings()
            .unwrap()
            .favorites
            .iter()
            .all(|favorite| !favorite.auto_index_metadata)
    );
}

#[test]
fn favorites_editor_selected_item_off_applies_only_that_favorite() {
    use crate::settings::{FavoriteEntry, save_generation};
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = crate::app::setup_app_for_test();
    for name in ["alpha", "beta"] {
        let path = app.tmp.path().join(name);
        let mut favorite = FavoriteEntry::new(name.into(), path);
        favorite.auto_index_metadata = true;
        app.settings.favorites.push(favorite);
    }
    app.show_favorites_editor = true;
    let mut harness = editor_harness(app);
    harness.run_steps(3);
    assert!(
        harness
            .get_by_label("アイテム索引をオン")
            .accesskit_node()
            .is_disabled()
    );
    let saved = save_generation();
    harness.get_by_label("アイテム索引をオフ").click();
    harness.run_steps(3);
    assert!(!harness.state().settings.favorites[0].auto_index_metadata);
    assert!(harness.state().settings.favorites[1].auto_index_metadata);
    assert_eq!(save_generation(), saved + 1);
    let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
    let favorites = db.load_into_settings().unwrap().favorites;
    assert!(!favorites[0].auto_index_metadata);
    assert!(favorites[1].auto_index_metadata);
}

#[test]
fn favorites_editor_multi_delete_confirm_fits_small_window_and_uses_surviving_targets() {
    use crate::settings::{FavoriteEntry, save_generation};
    use egui_kittest::kittest::Queryable;

    let mut app = crate::app::setup_app_for_test();
    for row in 0..24 {
        let path = app.tmp.path().join(format!(
            "library/photographs-and-books-with-a-long-path/collection-{row}/scanned-albums"
        ));
        app.settings
            .favorites
            .push(FavoriteEntry::new(format!("library-{row}"), path));
    }
    let ids: Vec<_> = app
        .settings
        .favorites
        .iter()
        .map(|favorite| favorite.id)
        .collect();
    let targets = ids[..23].to_vec();
    app.show_favorites_editor = true;
    app.favorite_delete_confirm = Some(targets.clone());
    let mut harness = editor_harness(app);
    harness.run_steps(3);
    harness.get_by_label("選んだ 23 件をお気に入りから削除します。");
    let cancel = harness.get_by_label("キャンセル");
    assert!(harness.ctx.content_rect().contains_rect(cancel.rect()));
    let delete = harness.get_all_by_label("削除").last().unwrap();
    assert!(harness.ctx.content_rect().contains_rect(delete.rect()));
    let saved = save_generation();
    cancel.click();
    harness.run_steps(3);
    assert!(harness.state().favorite_delete_confirm.is_none());
    assert_eq!(harness.state().settings.favorites.len(), 24);
    assert_eq!(save_generation(), saved);

    harness.state_mut().favorite_delete_confirm = Some(targets);
    harness.run_steps(3);
    harness
        .state_mut()
        .settings
        .favorites
        .retain(|favorite| favorite.id != ids[0]);
    harness.state_mut().settings.favorites.reverse();
    harness.run_steps(3);
    assert_eq!(
        harness.state().favorite_delete_confirm.as_deref(),
        Some(&ids[1..23])
    );
    harness.get_by_label("選んだ 22 件をお気に入りから削除します。");
    harness.get_all_by_label("削除").last().unwrap().click();
    harness.run_steps(3);
    assert!(harness.state().favorite_delete_confirm.is_none());
    assert_eq!(harness.state().settings.favorites.len(), 1);
    assert_eq!(harness.state().settings.favorites[0].id, ids[23]);
    assert_eq!(save_generation(), saved + 1);

    harness.state_mut().favorite_delete_confirm = Some(ids[..23].to_vec());
    harness.run_steps(3);
    assert!(harness.state().favorite_delete_confirm.is_none());
    assert_eq!(harness.state().settings.favorites.len(), 1);
    assert_eq!(save_generation(), saved + 1);
}

#[test]
fn favorite_cover_auto_crop_delete_active_view_starts_one_order_refresh() {
    use crate::settings::{
        FavoriteCoverAutoCropPreference, FavoriteEntry, FavoriteViewState, SortOrder,
    };
    use egui_kittest::kittest::Queryable;

    // Both removal effects together, then the view-state-only sibling route.
    for preference in [
        FavoriteCoverAutoCropPreference::Off,
        FavoriteCoverAutoCropPreference::FollowGlobal,
    ] {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("active-favorite");
        std::fs::create_dir_all(&root).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 120, 160, 255]))
                .save(root.join(name))
                .unwrap();
        }
        app.settings.sort_order = SortOrder::Numeric;
        app.settings.remember_favorite_view_state = true;
        app.settings.thumb_cover_auto_crop = true;
        let mut favorite = FavoriteEntry::new("active".into(), root.clone());
        favorite.cover_auto_crop = preference;
        let favorite_id = favorite.id;
        let mut view = FavoriteViewState::from_settings(&app.settings);
        view.sort_order = SortOrder::FileNameDesc;
        app.favorite_view_states.insert(favorite_id, view);
        app.settings.favorites = vec![favorite];
        app.load_folder_and_finish_for_test(root);
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.settings.active_favorite_view_id(), Some(favorite_id));
        assert_eq!(app.settings.sort_order, SortOrder::FileNameDesc);
        let before = app.current_view_order_refresh_start_count_for_test();
        app.show_favorites_editor = true;
        app.favorite_delete_confirm = Some(vec![favorite_id]);
        let mut harness = editor_harness(app);
        harness.run_steps(3);
        // The last Delete belongs to the foreground confirmation modal.
        harness.get_all_by_label("削除").last().unwrap().click();
        harness.run_steps(3);
        assert!(harness.state().settings.favorites.is_empty());
        assert!(
            !harness
                .state()
                .favorite_view_states
                .contains_key(&favorite_id)
        );
        assert_eq!(harness.state().settings.active_favorite_view_id(), None);
        assert_eq!(harness.state().settings.sort_order, SortOrder::Numeric);
        assert_eq!(
            harness
                .state()
                .current_view_order_refresh_start_count_for_test(),
            before + 1,
            "favorite removal must coalesce its view and crop reloads"
        );
        assert!(harness.state().view_order_refresh_scan_pending());
        harness.state_mut().show_favorites_editor = false;
        let ctx = harness.ctx.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while harness.state().view_order_refresh_scan_pending() {
            harness
                .state_mut()
                .poll_current_view_order_refresh_for_test(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "favorite delete reload did not finish"
            );
            std::thread::yield_now();
        }
        harness
            .state_mut()
            .finish_page_identity_preparation_for_test();
        assert_eq!(
            harness
                .state()
                .current_view_order_refresh_start_count_for_test(),
            before + 1
        );
        let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
        assert!(db.load_into_settings().unwrap().favorites.is_empty());
    }
}

#[test]
fn favorite_editor_reaches_all_selection_actions_and_close_at_150_percent() {
    let mut app = crate::app::setup_app_for_test();
    for row in 0..24 {
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(
                format!("library-{row}"),
                std::path::PathBuf::from(format!("C:/fiction/library-{row}")),
            ));
    }
    app.show_favorites_editor = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(728.0, 409.0))
        .with_pixels_per_point(1.5)
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                app.show_favorites_editor_dialog(&ui.ctx().clone())
            },
            app,
        );
    h.run_steps(3);
    let (safe, _, _) = favorites_editor_dialog_geometry(h.ctx.content_rect());
    h.get_by_role_and_label(egui::Role::TextInput, "名前")
        .scroll_to_me();
    h.run_steps(3);
    let name = h
        .get_by_role_and_label(egui::Role::TextInput, "名前")
        .rect();
    assert!(safe.contains_rect(name), "{name:?}");
    for label in [
        "コンテナ索引をオン",
        "コンテナ索引をオフ",
        "アイテム索引をオン",
        "アイテム索引をオフ",
        "別バージョン索引をオン",
        "別バージョン索引をオフ",
        "サムネを一括作成…",
        "標準設定を分けるをオン",
        "標準設定を分けるをオフ",
        "表紙の自動切り出し",
        "リセット",
        "サムネイルをオン",
        "サムネイルをオフ",
        "AI タグをオン",
        "AI タグをオフ",
        "用意する範囲",
        "↑",
        "↓",
        "すべて選ぶ",
        "削除",
        "閉じる",
    ] {
        h.get_by_label(label).scroll_to_me();
        h.run_steps(3);
        let rect = h.get_by_label(label).rect();
        assert!(safe.contains_rect(rect), "{label}: {rect:?}");
    }
    let footer_before = h.get_by_label("閉じる").rect();
    h.get_by_label_contains("library-23 / コンテナ索引")
        .scroll_to_me();
    h.run_steps(3);
    let last = h.get_by_label_contains("library-23 / コンテナ索引");
    assert!(safe.contains_rect(last.rect()));
    last.click();
    h.run_steps(3);
    assert_eq!(selected(&h), [h.state().settings.favorites[23].id]);
    assert_eq!(h.get_by_label("閉じる").rect(), footer_before);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    assert!(h.get_by_label("↑").accesskit_node().is_disabled());
    h.get_by_label("削除").click();
    h.run_steps(3);
    assert!(h.state().favorite_delete_confirm.is_some());
    h.get_by_label("キャンセル").click();
    h.run_steps(3);
    h.get_by_label("閉じる").click();
    h.run_steps(3);
    assert!(!h.state().show_favorites_editor);
}

#[test]
fn favorite_cover_auto_crop_combo_saves_and_reloads_loaded_books_with_scoped_requests() {
    use crate::grid_item::{GridItem, ThumbnailState};
    use crate::settings::{FavoriteCoverAutoCropPreference, FavoriteEntry};
    use egui_kittest::kittest::Queryable;
    use std::sync::{Arc, Condvar, Mutex};

    let mut app = crate::app::setup_app_for_test();
    let root = app.tmp.path().join("cover-crop-books");
    let inside = root.join("inside");
    let outside = root.join("outside");
    for path in [&inside, &outside] {
        std::fs::create_dir_all(path).unwrap();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 120, 160, 255]))
            .save(path.join("page.png"))
            .unwrap();
    }
    app.settings.thumb_cover_auto_crop = true;
    app.settings.thumb_cover_auto_crop_folders = true;
    app.settings.favorites = vec![FavoriteEntry::new("inside".into(), inside.clone())];
    app.load_folder_and_finish_for_test(root.clone());
    app.finish_page_identity_preparation_for_test();
    assert!(!app.sidecar_restore_active());
    assert_eq!(app.items.len(), 2);
    app.show_favorites_editor = true;
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                app.show_favorites_editor_dialog(&root_ui.ctx().clone());
            },
            app,
        );
    harness.run_steps(3);
    let texture = harness.ctx.load_texture(
        "favorite-cover-before-change",
        egui::ColorImage::new([2, 2], vec![egui::Color32::RED; 4]),
        egui::TextureOptions::LINEAR,
    );
    let previous_texture = texture.id();
    for thumbnail in &mut harness.state_mut().thumbnails {
        *thumbnail = ThumbnailState::loaded_raster(
            texture.clone(),
            crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
            false,
            2,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((2, 2)),
            None,
        );
    }
    let generation = harness.state().items_generation;
    assert!(
        harness
            .state()
            .thumbnails
            .iter()
            .all(|thumbnail| { matches!(thumbnail, ThumbnailState::Loaded { .. }) })
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "表紙の自動切り出し")
        .scroll_to_me();
    harness.run_steps(3);
    let combo =
        harness.get_by_role_and_label(egui::accesskit::Role::ComboBox, "表紙の自動切り出し");
    let (safe_rect, _, _) = favorites_editor_dialog_geometry(harness.ctx.content_rect());
    assert!(safe_rect.contains_rect(combo.rect()));
    assert_eq!(
        combo.value().as_deref(),
        Some("全体設定に従う（現在: オン）")
    );
    combo.click();
    harness.run_steps(3);
    let choice = harness.get_by_label("切り出さない");
    assert!(harness.ctx.content_rect().contains_rect(choice.rect()));
    choice.click();
    harness.run_steps(3);
    assert_eq!(
        harness.state().settings.favorites[0].cover_auto_crop,
        FavoriteCoverAutoCropPreference::Off
    );
    let db = crate::settings_db::SettingsDb::open(harness.state().tmp.path()).unwrap();
    assert_eq!(
        db.load_into_settings().unwrap().favorites[0].cover_auto_crop,
        FavoriteCoverAutoCropPreference::Off
    );
    assert!(harness.state().view_order_refresh_scan_pending());
    // The editor requested the ordinary reload. Settle that same completion without
    // rendering a grid or consuming thumbnail results in this headless dialog harness.
    harness.state_mut().show_favorites_editor = false;
    let ctx = harness.ctx.clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while harness.state().view_order_refresh_scan_pending() {
        harness
            .state_mut()
            .poll_current_view_order_refresh_for_test(&ctx);
        assert!(
            std::time::Instant::now() < deadline,
            "favorite cover reload did not finish"
        );
        std::thread::yield_now();
    }
    // Scan adoption can start the listing's asynchronous page identity/hydration
    // continuation even when sidecar backups are disabled in the App fixture.
    harness
        .state_mut()
        .finish_page_identity_preparation_for_test();
    assert!(!harness.state().sidecar_restore_active());
    assert!(harness.state().items_generation > generation);
    assert_eq!(harness.state().items.len(), 2);
    for thumbnail in &harness.state().thumbnails {
        assert!(
            !matches!(thumbnail, ThumbnailState::Loaded { tex, .. } if tex.id() == previous_texture)
        );
    }
    // Loading installs empty worker queues. Replace only those queues with test-owned
    // queues before the production request producer runs, so no worker can race capture.
    let regular = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
    let heavy = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
    harness.state_mut().reload_queue = Some(regular.clone());
    harness.state_mut().heavy_io_queue = Some(heavy.clone());
    harness
        .state_mut()
        .ensure_navigation_target_thumbnail_requests(&ctx, &[0, 1]);
    let requests: Vec<_> = regular
        .0
        .lock()
        .unwrap()
        .drain(..)
        .chain(heavy.0.lock().unwrap().drain(..))
        .collect();
    assert_eq!(requests.len(), 2);
    for path in [&inside, &outside] {
        let index = harness
            .state()
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Folder(actual) if actual == path))
            .unwrap();
        let request = requests
            .iter()
            .find(|request| request.idx == index)
            .unwrap();
        assert_eq!(request.items_gen, harness.state().items_generation);
        let key = crate::thumb_loader::cache_key_for_request(request).unwrap();
        assert_eq!(key.contains("|autocrop:"), path == &outside);
    }
}

#[test]
fn favorite_cover_auto_crop_follow_global_label_uses_current_global_value() {
    use crate::settings::FavoriteCoverAutoCropPreference::{FollowGlobal, Off, On};
    assert_eq!(
        super::favorite_cover_auto_crop_label(FollowGlobal, true),
        "全体設定に従う（現在: オン）"
    );
    assert_eq!(
        super::favorite_cover_auto_crop_label(FollowGlobal, false),
        "全体設定に従う（現在: オフ）"
    );
    assert_eq!(super::favorite_cover_auto_crop_label(On, false), "切り出す");
    assert_eq!(
        super::favorite_cover_auto_crop_label(Off, true),
        "切り出さない"
    );
}

#[test]
fn full_outcomes_override_display_completion_for_both_indexes() {
    use super::{IndexScanState, metadata_scan_state, name_scan_state};
    use crate::indexer_supervisor::{FullScanOutcome, SupervisorStats};
    use crate::name_index_supervisor::{NameFullScanOutcome, NameIndexStats};
    for (outcome, expected) in [
        (FullScanOutcome::Complete, IndexScanState::Monitoring),
        (FullScanOutcome::Failed, IndexScanState::Failed),
        (FullScanOutcome::Incomplete, IndexScanState::Incomplete),
        (FullScanOutcome::Stopped, IndexScanState::Stopped),
    ] {
        let mut stats = SupervisorStats {
            initial_scan_done: true,
            last_full_outcome: Some(outcome),
            ..SupervisorStats::default()
        };
        assert_eq!(metadata_scan_state(&stats), expected);
        stats.in_full_scan = true;
        assert_eq!(metadata_scan_state(&stats), IndexScanState::Scanning);
    }
    for (outcome, expected) in [
        (NameFullScanOutcome::Complete, IndexScanState::Monitoring),
        (NameFullScanOutcome::Failed, IndexScanState::Failed),
        (NameFullScanOutcome::Cancelled, IndexScanState::Stopped),
    ] {
        let mut stats = NameIndexStats {
            initial_scan_done: true,
            last_full_scan: Some(outcome),
            ..NameIndexStats::default()
        };
        assert_eq!(name_scan_state(&stats), expected);
        stats.in_full_scan = true;
        assert_eq!(name_scan_state(&stats), IndexScanState::Scanning);
    }
    assert_eq!(
        metadata_scan_state(&SupervisorStats {
            initial_scan_done: true,
            initial_scan_skipped: true,
            ..SupervisorStats::default()
        }),
        IndexScanState::Monitoring
    );
    assert_eq!(
        name_scan_state(&NameIndexStats {
            initial_scan_done: true,
            ..NameIndexStats::default()
        }),
        IndexScanState::Monitoring
    );
}

#[test]
fn failed_nested_full_is_visible_in_outer_and_duplicate_favorites() {
    use super::{IndexScanState, metadata_progress_flags};
    let favorites = vec![
        super::ownership_count_tests::progress_favorite(1, "c:/photos"),
        super::ownership_count_tests::progress_favorite(2, "c:/photos/inner"),
        super::ownership_count_tests::progress_favorite(3, "C:/PHOTOS"),
    ];
    let ownership = crate::metadata_ownership::metadata_ownership(&favorites, &[]);
    let stats = std::collections::HashMap::from([
        (
            favorites[0].id,
            crate::indexer_supervisor::SupervisorStats {
                initial_scan_done: true,
                ..Default::default()
            },
        ),
        (
            favorites[1].id,
            crate::indexer_supervisor::SupervisorStats {
                initial_scan_done: true,
                last_full_outcome: Some(crate::indexer_supervisor::FullScanOutcome::Failed),
                ..Default::default()
            },
        ),
    ]);
    for favorite in &favorites {
        assert_eq!(
            metadata_progress_flags(&ownership, favorite.id, &stats),
            Some(IndexScanState::Failed)
        );
    }
}

#[test]
fn favorites_editor_dialog_geometry_stays_inside_small_window() {
    let content_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 360.0));
    let (safe_rect, dialog_size, min_dialog_size) = favorites_editor_dialog_geometry(content_rect);

    assert_eq!(safe_rect.size(), egui::vec2(608.0, 328.0));
    assert_eq!(dialog_size, safe_rect.size());
    assert_eq!(min_dialog_size, safe_rect.size());
}

#[test]
fn favorites_editor_dialog_geometry_uses_preferred_height_when_it_fits() {
    let content_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 1000.0));
    let (safe_rect, dialog_size, min_dialog_size) = favorites_editor_dialog_geometry(content_rect);

    assert_eq!(safe_rect.size(), egui::vec2(1248.0, 968.0));
    assert_eq!(dialog_size, egui::vec2(1060.0, 620.0));
    assert_eq!(min_dialog_size, egui::vec2(660.0, 350.0));
}

fn report() -> crate::similar_index::IndexReport {
    crate::similar_index::IndexReport {
        discovered: 1_500,
        processed: 1_234,
        ..Default::default()
    }
}

fn running(
    stage: crate::similar_index::IndexStage,
    current_path: Option<&str>,
) -> crate::similar_index::IndexProgress {
    crate::similar_index::IndexProgress::Running(crate::similar_index::RunningProgress {
        stage,
        current_path: current_path.map(std::path::PathBuf::from),
        report: report(),
    })
}

#[test]
fn favorites_editor_repaint_interval_is_slow_only_when_nothing_progresses() {
    use super::{
        FAVORITES_EDITOR_ACTIVE_REPAINT, FAVORITES_EDITOR_IDLE_REPAINT, FavoritesEditorActivity,
        favorites_editor_repaint_interval,
    };
    use std::time::Duration;

    assert_eq!(FAVORITES_EDITOR_ACTIVE_REPAINT, Duration::from_millis(100));
    assert_eq!(FAVORITES_EDITOR_IDLE_REPAINT, Duration::from_secs(1));
    assert_eq!(
        favorites_editor_repaint_interval(FavoritesEditorActivity::default()),
        FAVORITES_EDITOR_IDLE_REPAINT,
        "何も動いていなければ 1 秒まで落とす"
    );

    // 単独の理由 3 つと、その全組み合わせ。1 つでも立っていれば 100ms。
    for indexer_progress_visible in [false, true] {
        for similar_index_running in [false, true] {
            for similar_summary_loading in [false, true] {
                let activity = FavoritesEditorActivity {
                    indexer_progress_visible,
                    similar_index_running,
                    similar_summary_loading,
                };
                let expected =
                    if indexer_progress_visible || similar_index_running || similar_summary_loading
                    {
                        FAVORITES_EDITOR_ACTIVE_REPAINT
                    } else {
                        FAVORITES_EDITOR_IDLE_REPAINT
                    };
                assert_eq!(
                    favorites_editor_repaint_interval(activity),
                    expected,
                    "{activity:?}"
                );
            }
        }
    }
}

#[test]
fn similar_index_running_excludes_terminal_states() {
    use super::similar_index_is_running;
    use crate::similar_index::{IndexDegradedReason, IndexProgress, IndexStage};

    for progress in [
        running(IndexStage::Opening, None),
        running(IndexStage::Scanning, Some("book.jpg")),
        running(IndexStage::Pruning, None),
        IndexProgress::AwaitingArray(report()),
        IndexProgress::AwaitingWatch(report()),
    ] {
        assert!(similar_index_is_running(&progress), "{progress:?}");
    }

    // 終端状態。`Degraded` / `Failed` は活動行を出し続けるが文言は変わらない。
    for progress in [
        IndexProgress::Idle,
        IndexProgress::Complete(report()),
        IndexProgress::Cancelled(report()),
        IndexProgress::Degraded {
            report: report(),
            reason: IndexDegradedReason::WatchUnavailable,
        },
        IndexProgress::Failed("DBを開けません".to_owned()),
    ] {
        assert!(!similar_index_is_running(&progress), "{progress:?}");
    }
}

#[test]
fn similar_index_progress_presentation_covers_every_variant_stage_and_reason() {
    use crate::similar_index::{IndexDegradedReason, IndexProgress, IndexStage};
    use SimilarIndexProgressTone::{Complete, Error, Pending};

    let cases = vec![
        (
            IndexProgress::Idle,
            SimilarIndexProgressPresentation {
                inline_label: "起動中",
                inline_tone: Pending,
                activity: None,
            },
        ),
        (
            running(IndexStage::Opening, None),
            SimilarIndexProgressPresentation {
                inline_label: "作成中",
                inline_tone: Pending,
                activity: Some("準備中".to_owned()),
            },
        ),
        (
            running(IndexStage::Scanning, Some("book.jpg")),
            SimilarIndexProgressPresentation {
                inline_label: "作成中",
                inline_tone: Pending,
                activity: Some(
                    "画像を確認中  確認済み 1,234 件（発見済み 1,500 件・総数未確定）  book.jpg"
                        .to_owned(),
                ),
            },
        ),
        (
            running(IndexStage::Pruning, None),
            SimilarIndexProgressPresentation {
                inline_label: "作成中",
                inline_tone: Pending,
                activity: Some(
                    "更新内容を整理中  確認済み 1,234 件（発見済み 1,500 件）".to_owned(),
                ),
            },
        ),
        (
            IndexProgress::AwaitingWatch(report()),
            SimilarIndexProgressPresentation {
                inline_label: "監視準備中",
                inline_tone: Pending,
                activity: Some("フォルダー監視の準備待ち".to_owned()),
            },
        ),
        (
            IndexProgress::AwaitingArray(report()),
            SimilarIndexProgressPresentation {
                inline_label: "作成中",
                inline_tone: Pending,
                activity: Some("検索用一覧へ反映中".to_owned()),
            },
        ),
        (
            IndexProgress::Complete(report()),
            SimilarIndexProgressPresentation {
                inline_label: "監視中",
                inline_tone: Complete,
                activity: None,
            },
        ),
        (
            IndexProgress::Cancelled(report()),
            SimilarIndexProgressPresentation {
                inline_label: "中断",
                inline_tone: Pending,
                activity: None,
            },
        ),
        (
            IndexProgress::Degraded {
                report: report(),
                reason: IndexDegradedReason::FilesystemObservationIncomplete,
            },
            SimilarIndexProgressPresentation {
                inline_label: "更新未完了",
                inline_tone: Error,
                activity: Some(
                    "更新未完了: ファイルの確認が完了しませんでした。既存の索引は保持されています"
                        .to_owned(),
                ),
            },
        ),
        (
            IndexProgress::Degraded {
                report: report(),
                reason: IndexDegradedReason::ArrayPublication("接続が切れました".to_owned()),
            },
            SimilarIndexProgressPresentation {
                inline_label: "更新未完了",
                inline_tone: Error,
                activity: Some(
                    "更新未完了: 検索用一覧への反映を確認できませんでした: 接続が切れました"
                        .to_owned(),
                ),
            },
        ),
        (
            IndexProgress::Degraded {
                report: report(),
                reason: IndexDegradedReason::WatchUnavailable,
            },
            SimilarIndexProgressPresentation {
                inline_label: "更新未完了",
                inline_tone: Error,
                activity: Some(
                    "更新未完了: 一部フォルダーの監視を確認できません。索引は作成済みです"
                        .to_owned(),
                ),
            },
        ),
        (
            IndexProgress::Failed("DBを開けません".to_owned()),
            SimilarIndexProgressPresentation {
                inline_label: "作成失敗",
                inline_tone: Error,
                activity: Some("失敗: DBを開けません".to_owned()),
            },
        ),
    ];

    for (progress, expected) in cases {
        assert_eq!(
            similar_index_progress_presentation(true, &progress),
            expected
        );
    }
}

#[test]
fn similar_index_progress_presentation_disables_only_the_inline_status() {
    let progress = running(crate::similar_index::IndexStage::Scanning, None);
    let presentation = similar_index_progress_presentation(false, &progress);

    assert_eq!(presentation.inline_label, "—");
    assert_eq!(presentation.inline_tone, SimilarIndexProgressTone::Weak);
    assert_eq!(
        presentation.activity.as_deref(),
        Some("画像を確認中  確認済み 1,234 件（発見済み 1,500 件・総数未確定）")
    );
}

fn three_favorites() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    for name in ["alpha", "beta", "gamma"] {
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(
                name.into(),
                std::path::PathBuf::from(format!("C:/fiction/{name}")),
            ));
    }
    app.show_favorites_editor = true;
    app
}
fn selected(h: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>) -> Vec<uuid::Uuid> {
    h.state().favorites_editor_state.targets(
        &h.state()
            .settings
            .favorites
            .iter()
            .map(|f| f.id)
            .collect::<Vec<_>>(),
    )
}

fn row_click_with_modifier_events(
    h: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
    pos: egui::Pos2,
    modifiers: egui::Modifiers,
    after: egui::Modifiers,
    split: bool,
) {
    h.event(egui::Event::ModifiersChanged(modifiers));
    if split {
        h.run_steps(1);
    }
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        });
        if split {
            h.run_steps(1);
        }
    }
    h.event(egui::Event::ModifiersChanged(after));
    h.run_steps(1);
}

fn assert_modifier_selection(split: bool) {
    for (modifiers, select_all, row, expected) in [
        (
            egui::Modifiers::CTRL,
            false,
            "beta / コンテナ索引",
            &[0, 1][..],
        ),
        (
            egui::Modifiers::CTRL,
            true,
            "beta / コンテナ索引",
            &[0, 2][..],
        ),
        (
            egui::Modifiers::SHIFT,
            false,
            "gamma / コンテナ索引",
            &[0, 1, 2][..],
        ),
    ] {
        let app = three_favorites();
        let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
        let mut h = editor_harness(app);
        h.run_steps(3);
        if select_all {
            h.get_by_label("すべて選ぶ").click();
            h.run_steps(3);
            assert_eq!(selected(&h), ids);
        } else {
            assert_eq!(selected(&h), [ids[0]]);
        }
        let rect = h.get_by_label_contains(row).rect();
        let pos = egui::pos2(rect.left() + 12.0, rect.center().y);
        row_click_with_modifier_events(&mut h, pos, modifiers, egui::Modifiers::NONE, split);
        assert_eq!(
            selected(&h),
            expected.iter().map(|&i| ids[i]).collect::<Vec<_>>(),
            "{modifiers:?}, select_all={select_all}, split={split}"
        );
    }
}

#[test]
fn favorite_editor_selection_uses_released_modifiers_in_one_frame() {
    assert_modifier_selection(false);
}

#[test]
fn favorite_editor_selection_uses_released_modifiers_across_frames() {
    assert_modifier_selection(true);
}

#[test]
fn favorite_editor_selection_ignores_ctrl_pressed_after_click_release() {
    let app = three_favorites();
    let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
    let mut h = editor_harness(app);
    h.run_steps(3);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    assert_eq!(selected(&h), ids);
    let rect = h.get_by_label_contains("beta / コンテナ索引").rect();
    let pos = egui::pos2(rect.left() + 12.0, rect.center().y);
    row_click_with_modifier_events(
        &mut h,
        pos,
        egui::Modifiers::NONE,
        egui::Modifiers::CTRL,
        false,
    );
    assert_eq!(selected(&h), [ids[1]]);
}

#[test]
fn favorite_editor_list_footer_wraps_whole_legend_groups() {
    for size in [
        egui::vec2(656.0, 619.0),
        egui::vec2(660.0, 619.0),
        egui::vec2(1093.0, 614.0),
    ] {
        let mut h = editor_harness_at_size(three_favorites(), size);
        h.run_steps(3);
        let (parent, list, footer, painted) = h.ctx.data(|data| {
            data.get_temp::<(egui::Rect, egui::Rect, egui::Rect, egui::Rect)>(egui::Id::unique(
                "favorite_list_footer_bounds",
            ))
            .unwrap()
        });
        let legend = h.ctx.data(|data| {
            data.get_temp::<Vec<(egui::Rect, egui::Rect, egui::Rect)>>(egui::Id::unique(
                "favorite_list_legend",
            ))
            .unwrap()
        });
        assert_eq!(legend.len(), 4);
        assert!(parent.expand(1.0).contains_rect(footer));
        assert!(footer.expand(1.0).contains_rect(painted));
        assert!(list.bottom() <= footer.top());
        let hint = h.get_by_label("Ctrl / Shift で複数選択").rect();
        assert!(footer.expand(1.0).contains_rect(hint));
        assert!(hint.height() <= h.ctx.global_style().spacing.interact_size.y + 1.0);
        for ((group, mark, text), label) in
            legend
                .iter()
                .zip(["オン", "作業中", "失敗・未完了", "オフ"])
        {
            assert!(footer.expand(1.0).contains_rect(*group), "{size:?} {label}");
            assert!(group.expand(1.0).contains_rect(*mark));
            assert!(group.expand(1.0).contains_rect(*text));
            assert!(mark.right() <= text.left() + 1.0);
            assert!(mark.top() < text.bottom() && text.top() < mark.bottom());
            assert!(text.top() >= list.bottom());
            assert!(
                h.get_all_by_label(label)
                    .any(|node| { footer.expand(1.0).contains_rect(node.rect()) })
            );
        }
        if size.x < 700.0 {
            assert!(legend.last().unwrap().0.top() > legend[0].0.top());
        } else {
            assert!(
                legend
                    .iter()
                    .all(|entry| (entry.0.top() - legend[0].0.top()).abs() <= 1.0)
            );
        }
    }
}

#[test]
fn favorite_editor_selection_reorder_delete_name_and_reopen() {
    let app = three_favorites();
    let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
    let mut h = editor_harness(app);
    h.run_steps(3);
    assert_eq!(selected(&h), [ids[0]]);
    h.get_by_label_contains("gamma / コンテナ索引")
        .click_modifiers(egui::Modifiers::SHIFT);
    h.run_steps(3);
    assert_eq!(selected(&h), ids);
    h.get_by_label_contains("beta / コンテナ索引")
        .click_modifiers(egui::Modifiers::CTRL);
    h.run_steps(3);
    assert_eq!(selected(&h), [ids[0], ids[2]]);
    h.get_by_label_contains("beta / コンテナ索引").click();
    h.run_steps(3);
    assert_eq!(selected(&h), [ids[1]]);
    h.get_by_role_and_label(egui::Role::TextInput, "名前")
        .click();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role_and_label(egui::Role::TextInput, "名前")
        .type_text("renamed");
    h.run_steps(3);
    assert_eq!(h.state().settings.favorites[1].name, "renamed");
    assert_eq!(h.state().settings.favorites[0].name, "alpha");
    assert_eq!(h.state().settings.favorites[2].name, "gamma");
    h.get_by_label("↑").click();
    h.run_steps(3);
    assert_eq!(selected(&h), [ids[1]]);
    assert_eq!(h.state().settings.favorites[0].id, ids[1]);
    h.get_by_label("↓").click();
    h.run_steps(3);
    assert_eq!(selected(&h), [ids[1]]);
    assert_eq!(h.state().settings.favorites[1].id, ids[1]);
    h.get_by_label("削除").click();
    h.run_steps(3);
    h.get_all_by_label("削除").last().unwrap().click();
    h.run_steps(3);
    assert_eq!(selected(&h), [ids[2]]);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    h.get_by_label("削除").click();
    h.run_steps(3);
    assert_eq!(
        h.state().favorite_delete_confirm.as_deref(),
        Some(&[ids[0], ids[2]][..])
    );
    h.get_by_label("キャンセル").click();
    h.run_steps(3);
    h.get_by_label("索引と常駐").click();
    h.run_steps(3);
    assert_eq!(h.state().favorites_editor_state.tab, Tab::Index);
    h.get_by_label("閉じる").click();
    h.run_steps(3);
    h.state_mut().show_favorites_editor = true;
    h.run_steps(3);
    assert_eq!(h.state().favorites_editor_state.tab, Tab::Favorites);
    assert_eq!(selected(&h), [ids[0]]);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    h.get_by_label("削除").click();
    h.run_steps(3);
    h.get_by_label("選んだ 2 件をお気に入りから削除します。");
    h.get_all_by_label("削除").last().unwrap().click();
    h.run_steps(3);
    assert!(h.state().settings.favorites.is_empty());
    assert!(selected(&h).is_empty());
}

#[test]
fn favorite_editor_reset_cover_mixed_and_standard_escape() {
    let mut app = three_favorites();
    let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
    let view = crate::settings::FavoriteViewState::from_settings(&app.settings);
    app.favorite_view_states.insert(ids[0], view.clone());
    app.favorite_view_states.insert(ids[1], view);
    app.settings.favorites[0].cover_auto_crop = FavoriteCoverAutoCropPreference::Off;
    app.set_favorite_default(
        ids[0],
        crate::adjustment::AdjustParams {
            brightness: 23.0,
            ..Default::default()
        },
    );
    let global = app.settings.global_preset.clone();
    app.set_favorite_default(ids[1], global);
    let mut h = editor_harness(app);
    h.run_steps(3);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    assert_eq!(
        h.get_by_role_and_label(egui::Role::ComboBox, "表紙の自動切り出し")
            .value()
            .as_deref(),
        Some("(混在)")
    );
    h.get_by_role_and_label(egui::Role::ComboBox, "表紙の自動切り出し")
        .click();
    h.run_steps(3);
    h.get_by_label("切り出さない").click();
    h.run_steps(3);
    assert!(
        h.state()
            .settings
            .favorites
            .iter()
            .all(|f| f.cover_auto_crop == FavoriteCoverAutoCropPreference::Off)
    );
    h.get_by_label("リセット").click();
    h.run_steps(3);
    assert!(h.state().favorite_view_states.is_empty());
    assert!(h.get_by_label("リセット").accesskit_node().is_disabled());
    h.get_by_label("標準設定を分けるをオフ").click();
    h.run_steps(3);
    assert_eq!(
        h.state()
            .favorite_default_clear_confirm
            .as_ref()
            .unwrap()
            .targets
            .len(),
        2
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().show_favorites_editor);
    assert!(h.state().favorite_default_clear_confirm.is_none());
    assert!(h.state().adjustment_favorite_params.contains_key(&ids[0]));
    assert!(h.state().adjustment_favorite_params.contains_key(&ids[1]));
    h.get_by_label("標準設定を分けるをオン").click();
    h.run_steps(3);
    assert!(
        ids.iter()
            .all(|id| h.state().adjustment_favorite_params.contains_key(id))
    );
    assert!(
        h.get_by_label("標準設定を分けるをオン")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn favorite_editor_paused_similar_and_empty_favorites() {
    let mut app = three_favorites();
    app.settings.favorites[0].auto_index_similar = true;
    app.similar_index = None;
    let mut h = editor_harness(app);
    h.run_steps(3);
    assert!(h.query_by_label("別バージョン索引をオフ").is_none());
    assert!(h.state().settings.favorites[0].auto_index_similar);
    h.state_mut().settings.favorites.clear();
    h.run_steps(3);
    h.get_by_label("お気に入りはまだ登録されていません。");
    h.get_by_label("お気に入りがありません");
    for label in ["↑", "↓", "削除", "すべて選ぶ"] {
        assert!(h.get_by_label(label).accesskit_node().is_disabled());
    }
    h.get_by_label("索引と常駐").click();
    h.run_steps(3);
    h.get_by_label("起動時の確認");
    h.get_by_label("閉じる");
}

fn fixed_editor_data(app: &App, warning: bool, working: bool) -> EditorData {
    use crate::similar_index::{IndexProgress, IndexSummary, IndexSummaryStatus};
    let similar_progress = if working {
        running(
            crate::similar_index::IndexStage::Scanning,
            Some("photo.jpg"),
        )
    } else {
        IndexProgress::Complete(report())
    };
    let mut active = Vec::new();
    if working {
        active.push(("写真 (メタ)".to_owned(), "画像を確認中".to_owned()));
        let similar = similar_index_progress_presentation(true, &similar_progress);
        active.push(("別バージョン".to_owned(), similar.activity.unwrap()));
    }
    let rows = app
        .settings
        .favorites
        .iter()
        .enumerate()
        .map(|(i, f)| {
            [
                Some(scan_presentation(
                    f.auto_index_structure,
                    Some(if i == 1 {
                        IndexScanState::Scanning
                    } else {
                        IndexScanState::Monitoring
                    }),
                    1204,
                )),
                Some(scan_presentation(
                    f.auto_index_metadata,
                    Some(if i == 2 {
                        IndexScanState::Failed
                    } else {
                        IndexScanState::Monitoring
                    }),
                    15820,
                )),
                Some(similar_presentation(
                    f.auto_index_similar,
                    &similar_progress,
                )),
            ]
        })
        .collect();
    EditorData {
        rows,
        idle: idle_tab::IdleView::read(
            app,
            app.favorites_editor_state
                .known_model_presence()
                .or(Some(true)),
            app.favorites_editor_state
                .known_caption_model_presence()
                .or(Some(true)),
        ),
        startup_diag: Some(crate::indexer_manager::StartupDiag {
            reconciliation_ms: 840,
            io_permits: 2,
            ..Default::default()
        }),
        sizes: IndexDiskSizes {
            name_index_db: 3800000,
            fts_meta_db: 45000000,
            fts_index_dir: 139200000,
        },
        name_total: 12480,
        meta_total: 66930,
        similar_progress: Some(similar_progress),
        similar_summary: Some(IndexSummaryStatus::Ready(IndexSummary {
            completed_at_unix_secs: 1_700_000_000,
            registered_items: 22310,
            password_required_pdfs: 0,
            corrupt_containers: 0,
            zero_page_containers: 0,
            decode_failures: 0,
            io_failures: 0,
        })),
        maintenance: warning.then_some(crate::fts_integrity::MaintenanceState::RebuildOnRestart),
        reconciling: false,
        active,
        total_eta: working.then(|| "[残り 00:01:24 (85件/秒)]".into()),
        progressing: working,
    }
}

struct RenderFixture {
    app: crate::app::AppTestEnvForTest,
    warning: bool,
    working: bool,
    paused: bool,
}
fn fixed_harness(
    fixture: RenderFixture,
    theme: crate::os_theme::ResolvedTheme,
) -> egui_kittest::Harness<'static, RenderFixture> {
    crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        // The harness selects its own theme after the setup callback.
        .with_theme(match theme {
            crate::os_theme::ResolvedTheme::Light => egui::Theme::Light,
            crate::os_theme::ResolvedTheme::Dark => egui::Theme::Dark,
        })
        .with_context_setup(move |ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::os_theme::apply_resolved(ctx, theme);
        })
        .build_ui_state(
            |root_ui, state: &mut RenderFixture| {
                let ctx = root_ui.ctx();
                let order: Vec<_> = state.app.settings.favorites.iter().map(|f| f.id).collect();
                state.app.favorites_editor_state.reconcile(&order);
                let mut data = fixed_editor_data(&state.app, state.warning, state.working);
                if state
                    .app
                    .settings
                    .favorites
                    .iter()
                    .any(|f| f.auto_index_thumbs)
                {
                    use crate::idle_prepare::{
                        db::Counts, decision::Kind, inventory::ListState, owner::Status,
                        thumbnails::SettingsSnapshot,
                    };
                    data.idle.status = Status::Running(Kind::Thumbnail);
                    data.idle
                        .progress
                        .get_mut(&Kind::Thumbnail)
                        .unwrap()
                        .mean_ms = Some(150.0);
                    data.idle
                        .progress
                        .get_mut(&Kind::Thumbnail)
                        .unwrap()
                        .skipped = 4;
                    data.idle.progress.get_mut(&Kind::AutoTag).unwrap().mean_ms = Some(100.0);
                    for f in &state.app.settings.favorites {
                        data.idle.lists.insert(f.id, ListState::Ready);
                        if f.auto_index_thumbs {
                            data.idle
                                .progress
                                .get_mut(&Kind::Thumbnail)
                                .unwrap()
                                .counts
                                .insert(
                                    f.id,
                                    Counts {
                                        target: 15310,
                                        completed: 12300,
                                        counted_at_ms: 0,
                                    },
                                );
                        }
                        if f.idle_prepare_auto_tags {
                            data.idle
                                .progress
                                .get_mut(&Kind::AutoTag)
                                .unwrap()
                                .counts
                                .insert(
                                    f.id,
                                    Counts {
                                        target: 15310,
                                        completed: 11200,
                                        counted_at_ms: 0,
                                    },
                                );
                        }
                    }
                    for f in &state.app.settings.favorites {
                        if f.idle_prepare_captions {
                            let progress = data.idle.progress.get_mut(&Kind::Caption).unwrap();
                            progress.unknown_completed = true;
                            progress.counts.insert(
                                f.id,
                                Counts {
                                    target: 15310,
                                    completed: 0,
                                    counted_at_ms: 0,
                                },
                            );
                        }
                    }
                    let selected = state.app.favorites_editor_state.targets(&order);
                    let snapshot = SettingsSnapshot::with_enabled(
                        &state.app.settings,
                        std::path::Path::new(""),
                        &selected,
                    );
                    let states = selected.iter().map(|id| (*id, ListState::Ready)).collect();
                    let counts = selected.iter().map(|id| (*id, 15310)).collect();
                    state
                        .app
                        .favorites_editor_state
                        .estimate
                        .seed(snapshot, states, counts);
                }
                if state.paused {
                    data.similar_progress = None;
                    data.similar_summary = None;
                    for row in &mut data.rows {
                        row[2] = None;
                    }
                }
                let (safe, size, min) = favorites_editor_dialog_geometry(ctx.content_rect());
                let mut open = true;
                egui::Window::new("お気に入り")
                    .drag_area(egui::WindowDrag::Anywhere)
                    .open(&mut open)
                    .resizable(true)
                    .collapsible(false)
                    .default_pos(egui::Rect::from_center_size(safe.center(), size).min)
                    .default_size(size)
                    .min_size(min)
                    .max_size(safe.size())
                    .constrain_to(safe)
                    .show(ctx, |ui| {
                        state.app.draw_favorites_editor_content(
                            ui,
                            &data,
                            &order,
                            &mut Vec::new(),
                            &mut false,
                            &mut None,
                            &mut false,
                            &mut false,
                        );
                    });
            },
            fixture,
        )
}

#[test]
fn favorite_editor_geometry_stable_across_selection_flags_warning_and_empty() {
    let mut app = three_favorites();
    app.settings.favorites[0].auto_index_metadata = true;
    let mut h = fixed_harness(
        RenderFixture {
            app,
            warning: false,
            working: false,
            paused: false,
        },
        crate::os_theme::ResolvedTheme::Dark,
    );
    h.run_steps(3);
    let labels = [
        "コンテナ索引をオン",
        "アイテム索引をオフ",
        "別バージョン索引をオン",
        "サムネを一括作成…",
        "AI タグをオン",
        "AI 説明文をオン",
        "標準設定を分けるをオン",
        "リセット",
        "表紙の自動切り出し",
        "閉じる",
    ];
    let bounds = |h: &egui_kittest::Harness<'_, RenderFixture>| {
        labels
            .iter()
            .map(|label| h.get_by_label(label).rect())
            .collect::<Vec<_>>()
    };
    let baseline = bounds(&h);
    let right_layout = |h: &egui_kittest::Harness<'_, RenderFixture>| {
        h.ctx.data(|data| {
            data.get_temp::<right::RightRows>(egui::Id::unique("favorite_right_rows"))
                .unwrap()
        })
    };
    let baseline_rows = right_layout(&h);
    assert!(
        h.get_by_role_and_label(egui::Role::ComboBox, "用意する範囲")
            .accesskit_node()
            .is_disabled()
    );
    h.state_mut().app.settings.favorites[0].idle_prepare_auto_tags = true;
    h.run_steps(3);
    assert!(
        !h.get_by_role_and_label(egui::Role::ComboBox, "用意する範囲")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(right_layout(&h), baseline_rows);
    h.state_mut().app.settings.favorites[0].auto_index_thumbs = true;
    let window = h
        .get_by_role_and_label(egui::Role::Window, "お気に入り")
        .rect();
    for rect in &baseline {
        assert!(h.ctx.content_rect().contains_rect(*rect));
    }
    // At the smallest supported window, every setting is visible without scrolling.
    assert!(baseline_rows.cover.bottom() < baseline.last().unwrap().top());
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    assert_eq!(bounds(&h), baseline);
    assert_eq!(right_layout(&h), baseline_rows);
    assert_eq!(
        h.get_by_role_and_label(egui::Role::Window, "お気に入り")
            .rect(),
        window
    );
    for f in &mut h.state_mut().app.settings.favorites {
        f.auto_index_metadata = false;
    }
    h.state_mut().warning = true;
    h.state_mut().working = true;
    h.run_steps(3);
    assert_eq!(bounds(&h), baseline);
    assert_eq!(right_layout(&h), baseline_rows);
    h.state_mut().paused = true;
    h.run_steps(3);
    assert!(h.query_by_label("別バージョン索引をオン").is_none());
    assert_eq!(right_layout(&h), baseline_rows);
    assert_eq!(h.get_by_label("閉じる").rect(), *baseline.last().unwrap());
    h.state_mut().app.settings.favorites.clear();
    h.run_steps(3);
    assert_eq!(right_layout(&h), baseline_rows);
    assert_eq!(h.get_by_label("閉じる").rect(), *baseline.last().unwrap());
    assert_eq!(
        h.get_by_role_and_label(egui::Role::Window, "お気に入り")
            .rect(),
        window
    );
    h.get_by_label("索引と常駐").click();
    h.run_steps(3);
    assert_eq!(h.get_by_label("閉じる").rect(), *baseline.last().unwrap());
    assert_eq!(
        h.get_by_role_and_label(egui::Role::Window, "お気に入り")
            .rect(),
        window
    );
}

#[test]
fn favorite_editor_captions_fit_their_fixed_buttons() {
    let h = {
        let mut h = editor_harness(three_favorites());
        h.run_steps(3);
        h
    };
    for (label, width) in [
        ("リセット", 76.0),
        ("閉じる", 78.0),
        ("アイテム索引をオン", 42.0),
    ] {
        let rect = h.get_by_label(label).rect();
        assert!((rect.width() - width).abs() < 0.5, "{label}: {rect:?}");
        assert!(rect.height() < 30.0, "caption wrapped: {label}: {rect:?}");
    }
}

fn snapshot_a2(scene: &str, theme: crate::os_theme::ResolvedTheme) {
    let mut app = crate::app::setup_app_for_test();
    for (i, name) in [
        "イラスト",
        "写真",
        "漫画",
        "AI 生成",
        "資料集",
        "動画",
        "旅行の写真 (共有用)",
        "壁紙",
        "スキャン",
        "ダウンロード",
        "参考資料",
        "カタログ",
    ]
    .iter()
    .enumerate()
    {
        let mut f = crate::settings::FavoriteEntry::new(
            (*name).into(),
            std::path::PathBuf::from(format!("D:/fiction/collection-{i}")),
        );
        f.auto_index_structure = true;
        f.auto_index_metadata = i != 8;
        f.auto_index_similar = i % 3 == 0;
        app.settings.favorites.push(f);
    }
    let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
    app.favorites_editor_state.reconcile(&ids);
    app.adjustment_favorite_params
        .insert(ids[0], Default::default());
    let view = crate::settings::FavoriteViewState::from_settings(&app.settings);
    app.favorite_view_states.insert(ids[0], view);
    if scene == "multi" {
        for i in [3, 4, 7] {
            app.favorites_editor_state.click(&ids, ids[i], true, false);
        }
        app.settings.favorites[3].cover_auto_crop = FavoriteCoverAutoCropPreference::Off;
    }
    if scene == "index_off" {
        app.favorites_editor_state.select_single(ids[8]);
    }
    if scene == "index_tray" {
        app.favorites_editor_state.tab = Tab::Index;
        app.settings.minimize_to_tray_on_close = true;
    }
    if scene.starts_with("idle_") {
        app.settings.favorites[0].auto_index_thumbs = true;
        app.settings.favorites[0].idle_prepare_auto_tags = true;
        if scene == "idle_global" {
            app.favorites_editor_state.tab = Tab::Idle;
        } else {
            app.favorites_editor_state.click(&ids, ids[1], true, false);
            app.settings.favorites[1].idle_prepare_range = crate::settings::IdlePrepareRange::Days7;
        }
    }
    if scene.starts_with("caption_") {
        app.settings.favorites[0].auto_index_thumbs = true;
        app.settings.favorites[0].idle_prepare_captions = true;
        app.settings.favorites[1].idle_prepare_captions = true;
        app.favorites_editor_state.caption_model_presence =
            selection::ModelPresence::Checked(Some(false));
        if scene == "caption_global_model_missing" {
            app.favorites_editor_state.tab = Tab::Idle;
        }
    }
    if matches!(scene, "model_missing" | "global_model_missing") {
        app.settings.favorites[0].auto_index_thumbs = true;
        app.settings.favorites[0].idle_prepare_auto_tags = true;
        app.settings.favorites[1].idle_prepare_auto_tags = true;
        app.favorites_editor_state.model_presence = selection::ModelPresence::Checked(Some(false));
        if scene == "global_model_missing" {
            app.favorites_editor_state.tab = Tab::Idle;
        }
    }
    let mut h = fixed_harness(
        RenderFixture {
            app,
            warning: false,
            working: scene == "index_tray",
            paused: false,
        },
        theme,
    );
    h.run_steps(3);
    h.snapshot(format!(
        "favorites_editor_{}_{scene}_{}",
        if scene.starts_with("caption_") {
            "d3"
        } else if scene.ends_with("model_missing") {
            "c4"
        } else if scene.starts_with("idle_") {
            "b4"
        } else {
            "a2"
        },
        if matches!(theme, crate::os_theme::ResolvedTheme::Dark) {
            "dark"
        } else {
            "light"
        }
    ));
}
macro_rules! snapshot_cases {($($name:ident,$scene:literal,$theme:ident);* $(;)?)=>{$(#[test] fn $name(){snapshot_a2($scene,crate::os_theme::ResolvedTheme::$theme);})*}}
snapshot_cases!(
    favorites_editor_a2_single_dark,"single",Dark;
    favorites_editor_a2_single_light,"single",Light;
    favorites_editor_a2_multi_dark,"multi",Dark;
    favorites_editor_a2_multi_light,"multi",Light;
    favorites_editor_a2_index_off_dark,"index_off",Dark;
    favorites_editor_a2_index_off_light,"index_off",Light;
    favorites_editor_a2_index_tray_dark,"index_tray",Dark;
    favorites_editor_a2_index_tray_light,"index_tray",Light;
    favorites_editor_b4_idle_global_dark,"idle_global",Dark;
    favorites_editor_b4_idle_global_light,"idle_global",Light;
    favorites_editor_b4_idle_mixed_dark,"idle_mixed",Dark;
    favorites_editor_b4_idle_mixed_light,"idle_mixed",Light;
    favorites_editor_d3_caption_model_missing_dark,"caption_model_missing",Dark;
    favorites_editor_d3_caption_model_missing_light,"caption_model_missing",Light;
    favorites_editor_d3_caption_global_model_missing_dark,"caption_global_model_missing",Dark;
    favorites_editor_d3_caption_global_model_missing_light,"caption_global_model_missing",Light;
    favorites_editor_c4_model_missing_dark,"model_missing",Dark;
    favorites_editor_c4_model_missing_light,"model_missing",Light;
    favorites_editor_c4_global_model_missing_dark,"global_model_missing",Dark;
    favorites_editor_c4_global_model_missing_light,"global_model_missing",Light;
);

#[test]
fn idle_global_tab_saves_without_changing_favorites_and_keeps_footer() {
    let mut h = editor_harness(three_favorites());
    h.run_steps(3);
    let footer = h.get_by_label("閉じる").rect();
    let ids: Vec<_> = h.state().settings.favorites.iter().map(|f| f.id).collect();
    h.get_by_label("空き時間の用意").click();
    h.run_steps(3);
    let (content, available) = h.ctx.data(|d| {
        d.get_temp::<(f32, f32)>(egui::Id::unique("idle_global_scroll"))
            .unwrap()
    });
    assert!(
        content <= available + 0.5,
        "global tab scrolls: {content} > {available}"
    );
    let saved = crate::settings::save_generation();
    h.get_by_label("空き時間に用意するをオフ").click();
    h.run_steps(3);
    assert!(!h.state().settings.idle_prepare_enabled);
    assert_eq!(crate::settings::save_generation(), saved + 1);
    assert_eq!(
        h.state()
            .settings
            .favorites
            .iter()
            .map(|f| f.id)
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(h.get_by_label("閉じる").rect(), footer);
    let saved = crate::settings::save_generation();
    h.get_by_label("GPU の空きを待つをオフ").click();
    h.run_steps(3);
    assert!(!h.state().settings.idle_prepare_wait_for_gpu);
    assert_eq!(crate::settings::save_generation(), saved + 1);
}

#[test]
fn favorite_editor_auto_tag_single_mixed_and_batch_save_once() {
    let mut h = editor_harness(three_favorites());
    h.run_steps(3);
    let saved = crate::settings::save_generation();
    h.get_by_label("AI タグをオン").click();
    h.run_steps(3);
    assert!(h.state().settings.favorites[0].idle_prepare_auto_tags);
    assert!(!h.state().settings.favorites[1].idle_prepare_auto_tags);
    assert!(
        !h.get_by_role_and_label(egui::Role::ComboBox, "用意する範囲")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(crate::settings::save_generation(), saved + 1);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    assert!(
        !h.get_by_label("AI タグをオン")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !h.get_by_label("AI タグをオフ")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("AI タグをオン").click();
    h.run_steps(3);
    assert!(
        h.state()
            .settings
            .favorites
            .iter()
            .all(|f| f.idle_prepare_auto_tags)
    );
    assert_eq!(crate::settings::save_generation(), saved + 2);
    h.get_by_label("AI タグをオフ").click();
    h.run_steps(3);
    assert!(
        h.state()
            .settings
            .favorites
            .iter()
            .all(|f| !f.idle_prepare_auto_tags)
    );
    assert_eq!(crate::settings::save_generation(), saved + 3);
    assert!(
        h.get_by_role_and_label(egui::Role::ComboBox, "用意する範囲")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn favorite_editor_caption_single_mixed_and_batch_save_once() {
    let mut h = editor_harness(three_favorites());
    h.run_steps(3);
    let saved = crate::settings::save_generation();
    h.get_by_label("AI 説明文をオン").click();
    h.run_steps(3);
    assert!(h.state().settings.favorites[0].idle_prepare_captions);
    assert!(!h.state().settings.favorites[1].idle_prepare_captions);
    assert!(
        !h.get_by_role_and_label(egui::Role::ComboBox, "用意する範囲")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(crate::settings::save_generation(), saved + 1);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    assert!(
        !h.get_by_label("AI 説明文をオン")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !h.get_by_label("AI 説明文をオフ")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("AI 説明文をオン").click();
    h.run_steps(3);
    assert!(
        h.state()
            .settings
            .favorites
            .iter()
            .all(|f| f.idle_prepare_captions)
    );
    assert_eq!(crate::settings::save_generation(), saved + 2);
    h.get_by_label("AI 説明文をオフ").click();
    h.run_steps(3);
    assert!(
        h.state()
            .settings
            .favorites
            .iter()
            .all(|f| !f.idle_prepare_captions)
    );
    assert_eq!(crate::settings::save_generation(), saved + 3);
    assert!(
        h.get_by_role_and_label(egui::Role::ComboBox, "用意する範囲")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn favorite_editor_model_preferences_closes_only_when_admitted() {
    for blocked in [false, true] {
        let mut app = three_favorites();
        app.settings.favorites[0].idle_prepare_auto_tags = true;
        app.favorites_editor_state.model_presence = selection::ModelPresence::Checked(Some(false));
        app.favorites_editor_state.tab = Tab::Idle;
        let _held = blocked.then(|| app.hold_preferences_transfer_for_test());
        let mut h = editor_harness(app);
        h.run_steps(3);
        let (content, available) = h.ctx.data(|d| {
            d.get_temp::<(f32, f32)>(egui::Id::unique("idle_global_scroll"))
                .unwrap()
        });
        assert!(content <= available + 0.5);
        h.get_by_label("環境設定を開く").click();
        h.run_steps(3);
        assert_eq!(h.state().show_favorites_editor, blocked);
        assert_eq!(h.state().show_preferences, !blocked);
        if !blocked {
            assert_eq!(
                h.state().preferences_requested_page.unwrap().page,
                crate::ui_dialogs::preferences::PreferencesPage::AiTagging
            );
            assert_eq!(h.state().favorites_editor_state.tab, Tab::Favorites);
        }
    }
}

#[test]
fn favorite_editor_caption_model_presence_is_cached_until_event() {
    let mut app = three_favorites();
    let first = app
        .favorites_editor_state
        .begin_caption_model_query()
        .unwrap();
    assert!(
        app.favorites_editor_state
            .begin_caption_model_query()
            .is_none()
    );
    assert_eq!(
        app.favorites_editor_state.caption_model_index_present(),
        None
    );
    first.send(false).unwrap();
    assert_eq!(
        app.favorites_editor_state.caption_model_index_present(),
        Some(false)
    );
    assert!(
        app.favorites_editor_state
            .begin_caption_model_query()
            .is_none()
    );
    app.forget_favorite_caption_model_presence();
    let next = app
        .favorites_editor_state
        .begin_caption_model_query()
        .unwrap();
    next.send(true).unwrap();
    assert_eq!(
        app.favorites_editor_state.caption_model_index_present(),
        Some(true)
    );
    assert!(
        app.favorites_editor_state
            .begin_caption_model_query()
            .is_none()
    );
}

#[test]
fn favorite_editor_caption_model_preferences_closes_only_when_admitted() {
    for blocked in [false, true] {
        let mut app = three_favorites();
        app.settings.favorites[0].idle_prepare_captions = true;
        app.favorites_editor_state.caption_model_presence =
            selection::ModelPresence::Checked(Some(false));
        app.favorites_editor_state.tab = Tab::Idle;
        let _held = blocked.then(|| app.hold_preferences_transfer_for_test());
        let mut h = editor_harness(app);
        h.run_steps(3);
        let (content, available) = h.ctx.data(|d| {
            d.get_temp::<(f32, f32)>(egui::Id::unique("idle_global_scroll"))
                .unwrap()
        });
        assert!(content <= available + 0.5);
        h.get_by_label("環境設定を開く").click();
        h.run_steps(3);
        assert_eq!(h.state().show_favorites_editor, blocked);
        assert_eq!(h.state().show_preferences, !blocked);
        if !blocked {
            assert_eq!(
                h.state().preferences_requested_page.unwrap().page,
                crate::ui_dialogs::preferences::PreferencesPage::AiCaption
            );
            assert_eq!(h.state().favorites_editor_state.tab, Tab::Favorites);
        }
    }
}

#[test]
fn status_line_follows_a_waiting_row_without_progress_text() {
    let mut app = three_favorites();
    for favorite in &mut app.settings.favorites {
        favorite.auto_index_structure = true;
    }
    let mut data = fixed_editor_data(&app, false, false);
    assert!(data.active.is_empty() && data.total_eta.is_none());
    for state in [
        None,
        Some(IndexScanState::Preparing),
        Some(IndexScanState::Scanning),
    ] {
        data.rows[1][0] = Some(scan_presentation(true, state, 0));
        assert!(
            data.footer().starts_with("索引を更新しています"),
            "{state:?}"
        );
    }
    for (on, state) in [
        (true, IndexScanState::Monitoring),
        (true, IndexScanState::Failed),
        (false, IndexScanState::Preparing),
    ] {
        data.rows[1][0] = Some(scan_presentation(on, Some(state), 0));
        assert_eq!(data.footer(), "索引の作業はありません", "{state:?}");
    }
}

#[test]
fn favorite_scan_marks_cover_all_states() {
    for (state, mark) in [
        (None, Mark::Working),
        (Some(IndexScanState::Scanning), Mark::Working),
        (Some(IndexScanState::Preparing), Mark::Working),
        (Some(IndexScanState::Monitoring), Mark::On),
        (Some(IndexScanState::Failed), Mark::Failed),
        (Some(IndexScanState::Incomplete), Mark::Failed),
        (Some(IndexScanState::Stopped), Mark::Failed),
    ] {
        assert_eq!(scan_presentation(true, state, 42).mark, mark);
        assert_eq!(scan_presentation(false, state, 42).mark, Mark::Off);
    }
    assert_eq!(
        similar_presentation(
            true,
            &crate::similar_index::IndexProgress::Cancelled(report())
        )
        .mark,
        Mark::Failed
    );
}

#[test]
fn favorite_standard_off_enter_opens_confirmation_then_enter_clears() {
    let mut app = three_favorites();
    let id = app.settings.favorites[0].id;
    let custom = crate::adjustment::AdjustParams {
        brightness: 23.0,
        ..Default::default()
    };
    app.set_favorite_default(id, custom.clone());
    let mut h = editor_harness(app);
    h.run_steps(3);
    h.get_by_label("標準設定を分けるをオフ").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().favorite_default_clear_confirm.is_some());
    assert_eq!(h.state().adjustment_favorite_params.get(&id), Some(&custom));
    assert_eq!(h.state().meta_undo.undo_len(), 0);
    // The dialog, rather than the harness, moves focus to OK.
    assert!(
        h.state()
            .favorite_default_clear_confirm
            .as_ref()
            .unwrap()
            .focus_transferred
    );
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().favorite_default_clear_confirm.is_none());
    assert!(!h.state().adjustment_favorite_params.contains_key(&id));
    assert_eq!(h.state().meta_undo.undo_len(), 1);
    assert!(h.state().show_favorites_editor);
}

#[test]
fn favorite_standard_confirmation_cancel_focused_enter_keeps_defaults() {
    let mut app = three_favorites();
    let id = app.settings.favorites[0].id;
    let custom = crate::adjustment::AdjustParams {
        brightness: 23.0,
        ..Default::default()
    };
    app.set_favorite_default(id, custom.clone());
    let mut h = editor_harness(app);
    h.run_steps(3);
    h.get_by_label("標準設定を分けるをオフ").click();
    h.run_steps(3);
    assert!(h.state().favorite_default_clear_confirm.is_some());
    h.get_by_label("キャンセル").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().favorite_default_clear_confirm.is_none());
    assert_eq!(h.state().adjustment_favorite_params.get(&id), Some(&custom));
    assert_eq!(h.state().meta_undo.undo_len(), 0);
    assert!(h.state().show_favorites_editor);
}

#[test]
fn favorite_standard_confirmation_ok_ignores_held_enter_and_space() {
    for key in [egui::Key::Enter, egui::Key::Space] {
        let mut app = three_favorites();
        let id = app.settings.favorites[0].id;
        let custom = crate::adjustment::AdjustParams {
            brightness: 23.0,
            ..Default::default()
        };
        app.set_favorite_default(id, custom.clone());
        let mut h = editor_harness(app);
        h.run_steps(3);
        h.get_by_label("標準設定を分けるをオフ").focus();
        h.run_steps(2);
        h.key_down(key);
        h.run_steps(3);
        assert!(
            h.state().favorite_default_clear_confirm.is_some(),
            "{key:?}"
        );
        assert!(h.ctx.input(|input| input.key_down(key)));
        // Do not send a release. egui derives repeat=true for each subsequent press
        // from keys_down, regardless of the repeat flag on the supplied raw event.
        for _ in 0..4 {
            h.key_down(key);
            h.run_steps(1);
            assert!(h.ctx.input(|input| input.key_down(key)));
            assert!(
                h.state().favorite_default_clear_confirm.is_some(),
                "{key:?}"
            );
            assert_eq!(h.state().adjustment_favorite_params.get(&id), Some(&custom));
            assert_eq!(h.state().meta_undo.undo_len(), 0);
        }
        h.key_up(key);
        h.run_steps(1);
        assert!(!h.ctx.input(|input| input.key_down(key)));
        h.key_press(key);
        h.run_steps(3);
        assert!(
            h.state().favorite_default_clear_confirm.is_none(),
            "{key:?}"
        );
        assert!(!h.state().adjustment_favorite_params.contains_key(&id));
        assert_eq!(h.state().meta_undo.undo_len(), 1);
        assert!(h.state().show_favorites_editor);
    }
}

#[test]
fn favorite_standard_confirmation_cancel_ignores_held_enter_and_space() {
    for key in [egui::Key::Enter, egui::Key::Space] {
        let mut app = three_favorites();
        let id = app.settings.favorites[0].id;
        let custom = crate::adjustment::AdjustParams {
            brightness: 23.0,
            ..Default::default()
        };
        app.set_favorite_default(id, custom.clone());
        let mut h = editor_harness(app);
        h.run_steps(3);
        h.get_by_label("標準設定を分けるをオフ").focus();
        h.run_steps(2);
        h.key_down(key);
        h.run_steps(3);
        assert!(
            h.state().favorite_default_clear_confirm.is_some(),
            "{key:?}"
        );
        h.get_by_label("キャンセル").focus();
        h.run_steps(2);
        assert!(h.ctx.input(|input| input.key_down(key)));
        for _ in 0..4 {
            h.key_down(key);
            h.run_steps(1);
            assert!(h.ctx.input(|input| input.key_down(key)));
            assert!(
                h.state().favorite_default_clear_confirm.is_some(),
                "{key:?}"
            );
            assert_eq!(h.state().adjustment_favorite_params.get(&id), Some(&custom));
            assert_eq!(h.state().meta_undo.undo_len(), 0);
        }
        h.key_up(key);
        h.run_steps(1);
        assert!(!h.ctx.input(|input| input.key_down(key)));
        h.key_press(key);
        h.run_steps(3);
        assert!(
            h.state().favorite_default_clear_confirm.is_none(),
            "{key:?}"
        );
        assert_eq!(h.state().adjustment_favorite_params.get(&id), Some(&custom));
        assert_eq!(h.state().meta_undo.undo_len(), 0);
        assert!(h.state().show_favorites_editor);
    }
}

#[test]
fn favorite_standard_confirmation_blocks_background_selection_and_lists_fixed_targets() {
    let mut app = three_favorites();
    let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
    let custom = crate::adjustment::AdjustParams {
        brightness: 23.0,
        ..Default::default()
    };
    for id in &ids[..2] {
        app.set_favorite_default(*id, custom.clone());
    }
    let paths: Vec<_> = app
        .settings
        .favorites
        .iter()
        .take(2)
        .map(|f| f.path.to_string_lossy().into_owned())
        .collect();
    let mut h = editor_harness(app);
    h.run_steps(3);
    h.get_by_label("すべて選ぶ").click();
    h.run_steps(3);
    let background_row = h.get_by_label_contains("gamma / コンテナ索引").rect();
    h.get_by_label("標準設定を分けるをオフ").click();
    h.run_steps(3);
    h.get_by_label("alpha");
    h.get_by_label("beta");
    for path in paths {
        h.get_by_label(&path);
    }
    let id = egui::Id::unique("favorite_default_clear_confirm_modal");
    let confirm_rect = h
        .ctx
        .memory(|m| m.area_rect(id))
        .expect("confirmation area");
    let editor_layer = crate::ui_dialogs::modal_backdrop::test_support::window_layer("お気に入り");
    let editor_rect = h
        .ctx
        .memory(|m| m.area_rect(editor_layer.id))
        .expect("favorite editor area");
    assert!(editor_rect.contains(confirm_rect.center()));
    assert_eq!(
        h.ctx.layer_id_at(confirm_rect.center()),
        Some(egui::LayerId::new(egui::Order::Debug, id))
    );
    let pos = egui::pos2(background_row.left() + 12.0, background_row.center().y);
    assert!(editor_rect.contains(pos));
    assert!(!confirm_rect.contains(pos));
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(1);
    }
    h.run_steps(2);
    assert_eq!(selected(&h), ids);
    assert!(h.state().favorite_default_clear_confirm.is_some());
    assert!(h.state().show_favorites_editor);
    assert_eq!(h.state().adjustment_favorite_params.len(), 2);
    for id in &ids[..2] {
        assert_eq!(h.state().adjustment_favorite_params.get(id), Some(&custom));
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().favorite_default_clear_confirm.is_none());
    assert!(h.state().show_favorites_editor);
}

#[test]
fn favorite_standard_confirmation_many_targets_keeps_actions_visible() {
    let mut app = crate::app::setup_app_for_test();
    let root = app.tmp.path().join("favorite-confirm-fixture");
    let custom = crate::adjustment::AdjustParams {
        brightness: 23.0,
        ..Default::default()
    };
    for i in 0..24 {
        let favorite = crate::settings::FavoriteEntry::new(
            "共有写真".into(),
            root.join(format!("collection-{i:02}/fictional-long-path")),
        );
        app.adjustment_favorite_params
            .insert(favorite.id, custom.clone());
        app.settings.favorites.push(favorite);
    }
    let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
    let fallback = app.settings.global_preset.clone();
    app.request_favorite_specific_default_clear(&ids, fallback);
    let mut h = editor_harness(app);
    h.run_steps(3);
    h.get_by_label("選んだ 24 件のお気に入りの標準設定を解除します。");
    assert!(h.get_all_by_label("共有写真").count() >= 2);
    let first = root
        .join("collection-00/fictional-long-path")
        .to_string_lossy()
        .into_owned();
    let last = root
        .join("collection-23/fictional-long-path")
        .to_string_lossy()
        .into_owned();
    h.get_by_label(&first);
    for label in ["OK", "キャンセル"] {
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(label).rect())
        );
    }
    h.get_by_label(&last).scroll_to_me();
    h.run_steps(3);
    for label in ["OK", "キャンセル"] {
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(label).rect())
        );
    }
    h.get_by_label("キャンセル").click();
    h.run_steps(3);
    assert!(h.state().favorite_default_clear_confirm.is_none());
    assert_eq!(h.state().adjustment_favorite_params.len(), 24);
}

#[test]
fn favorites_editor_mouse_drag_scrolls_without_selecting_but_click_selects() {
    let mut app = crate::app::setup_app_for_test();
    let root = app.tmp.path().join("drag-fixture");
    for i in 0..24 {
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(
                format!("fictional library {i:02}"),
                root.join(format!("row-{i:02}")),
            ));
    }
    let ids: Vec<_> = app.settings.favorites.iter().map(|f| f.id).collect();
    app.show_favorites_editor = true;
    let mut h = editor_harness(app);
    h.run_steps(3);
    let row = "fictional library 05 / コンテナ索引";
    let before = h.get_by_label_contains(row).rect();
    let start = before.center();
    let end = start - egui::vec2(0.0, 85.0);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(end));
    h.run_steps(3);
    h.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(h.get_by_label_contains(row).rect().top() < before.top() - 20.0);
    assert_eq!(selected(&h), [ids[0]]);
    h.get_by_label_contains("fictional library 08 / コンテナ索引")
        .scroll_to_me();
    h.run_steps(3);
    h.get_by_label_contains("fictional library 08 / コンテナ索引")
        .click();
    h.run_steps(3);
    assert_eq!(selected(&h), [ids[8]]);

    // Dragging inside the text editor still selects characters, not the enclosing ScrollArea.
    let input = h
        .get_by_role_and_label(egui::Role::TextInput, "名前")
        .rect();
    let start = egui::pos2(input.left() + 100.0, input.center().y);
    let end = egui::pos2(input.left() + 8.0, input.center().y);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(end));
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    let state =
        egui::text_edit::TextEditState::load(&h.ctx, egui::Id::unique(("favorite_name", ids[8])))
            .unwrap();
    assert!(!state.cursor.char_range().unwrap().is_empty());
    h.get_by_label("標準設定を分けるをオン").click();
    h.run_steps(3);
    assert!(h.state().adjustment_favorite_params.contains_key(&ids[8]));
    assert_eq!(selected(&h), [ids[8]]);
}
