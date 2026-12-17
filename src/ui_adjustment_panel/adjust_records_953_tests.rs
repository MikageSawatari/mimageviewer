//! 段階2: adjust-records-953-plan §8 の番号に対応する headless 回帰。
use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

fn panel_app(book: bool) -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    let root = app.tmp.path().join("books");
    let folder = if book {
        root.join("PanelBook")
    } else {
        app.tmp.path().join("normal")
    };
    std::fs::create_dir_all(&folder).unwrap();
    app.settings.book_root = Some(root);
    app.items = (0..2)
        .map(|idx| crate::grid_item::GridItem::Image(folder.join(format!("{idx}.png"))))
        .collect();
    app.visible_indices = vec![0, 1];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 2];
    app.image_metas = vec![None; 2];
    app.fullscreen_idx = Some(0);
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Adjustment;
    app.settings.adjustment_settings_tab = crate::settings::AdjustmentSettingsTab::ColorTone;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.adjust_scope_selection = AdjustScopeSelection::Standard;
    app.adjust_scope_selection_page = app.page_path_key(0);
    app
}

fn harness(
    app: crate::app::AppTestEnvForTest,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1800.0))
        .build_ui_state(
            |root_ui, app| {
                crate::test_ui::full_viewport_ui(root_ui, |ui| {
                    let _ = app.draw_adjustment_panel(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1700.0)),
                        Some((100, 100)),
                        Default::default(),
                    );
                });
            },
            app,
        )
}

fn edited() -> AdjustParams {
    AdjustParams {
        brightness: 23.0,
        ..Default::default()
    }
}

#[test]
fn adjust_records953_01_book_standard_type_value_and_target_label_agree() {
    let app = panel_app(true);
    let target = app.page_adjustment_target_for_idx(0).unwrap();
    assert_eq!(
        app.adjustment_standard_for_idx(0),
        AdjustmentStandard::BookPageFixed
    );
    assert_eq!(
        app.adjustment_standard_for_target(&target),
        AdjustmentStandard::BookPageFixed
    );
    assert_eq!(
        app.adjustment_standard_label_for_target(&target),
        "標準（本の無補正）"
    );
    assert_eq!(
        app.adjustment_standard_label(app.adjustment_standard_for_idx(0)),
        app.adjustment_standard_label_for_target(&target)
    );
    assert_eq!(
        app.adjustment_standard_params_for_target(&target),
        AdjustParams::default()
    );
}

#[test]
fn adjust_records953_02_book_standard_disables_only_parameter_controls() {
    let mut app = panel_app(true);
    app.settings.global_preset = edited();
    app.settings.preset_slots.slots[0] = Some(PresetSlot {
        name: "test".into(),
        params: edited(),
    });
    app.settings.colorize_preset_slots.slots[0] = Some(Default::default());
    let global = app.settings.global_preset.clone();
    let entry =
        crate::settings::FavoriteEntry::new("ancestor".into(), app.tmp.path().to_path_buf());
    let id = entry.id;
    app.settings.favorites.push(entry);
    app.adjustment_favorite_params.insert(id, edited());
    let favorites = app.adjustment_favorite_params.clone();
    let mut h = harness(app);
    h.run_steps(3);
    assert!(h.query_by_label(BOOK_PAGE_STANDARD_EXPLANATION).is_some());
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Slider, "明るさ")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_label("すべてリセット")
            .accesskit_node()
            .is_disabled()
    );
    assert!(h.get_by_label("1:test").accesskit_node().is_disabled());
    assert!(h.get_all_by_label("💾").count() >= 10);
    assert!(
        h.get_all_by_label("💾")
            .all(|node| !node.accesskit_node().is_disabled())
    );
    h.get_by_label("AI").click();
    h.run_steps(3);
    assert!(
        h.get_by_label("JPEG ノイズ除去を適用")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_label("モノクロのページだけ")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("カラー化").click();
    h.run_steps(3);
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "1")
            .accesskit_node()
            .is_disabled()
    );
    assert!(h.get_all_by_label("💾").count() >= 10);
    assert!(
        h.get_all_by_label("💾")
            .all(|node| !node.accesskit_node().is_disabled())
    );
    h.get_by_label("フィルタ").click();
    h.run_steps(3);
    assert!(!h.get_by_label("有効にする").accesskit_node().is_disabled());
    assert!(
        !h.get_by_role_and_label(egui::accesskit::Role::Slider, "縮小時のなめらかさ")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_label(PostFilter::Nearest.display_label())
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("有効にする").click();
    h.run_steps(3);
    assert!(h.state().cvd_sim.enabled);
    assert_eq!(h.state().settings.global_preset, global);
    assert_eq!(h.state().adjustment_favorite_params, favorites);
    assert!(!h.state().meta_undo.can_undo());
    h.get_by_label("このページ").click();
    h.run_steps(3);
    h.get_by_label("色調").click();
    h.run_steps(3);
    assert!(
        !h.get_by_role_and_label(egui::accesskit::Role::Slider, "明るさ")
            .accesskit_node()
            .is_disabled()
    );
    h.state_mut().apply_adjustment_panel_edit_frame(
        0,
        AdjustScopeSelection::Page,
        AdjustParams::default(),
        edited(),
        true,
        false,
        false,
    );
    assert_eq!(h.state().effective_params(0), &edited());
    assert_eq!(h.state().settings.global_preset, global);
}

#[test]
fn adjust_records953_03_04_book_radio_clears_with_undo_and_align_all_remains_available() {
    let mut app = panel_app(true);
    app.set_page_params(0, edited());
    app.set_page_params(1, edited());
    app.meta_undo.clear();
    let mut h = harness(app);
    h.run_steps(3);
    assert!(h.query_by_label("現在の設定値を標準に反映").is_none());
    assert!(
        !h.get_by_label(ADJUST_ALIGN_ALL_STANDARD_LABEL)
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("標準（本の無補正）").click();
    h.run_steps(3);
    assert!(!h.state().adjustment_page_params.contains_key(&0));
    assert_eq!(h.state().effective_params(0), &AdjustParams::default());
    h.state_mut().apply_meta_undo();
    h.run_steps(3);
    assert_eq!(h.state().effective_params(0), &edited());
    h.get_by_label(ADJUST_ALIGN_ALL_STANDARD_LABEL).click();
    h.run_steps(3);
    assert!(h.state().adjustment_page_params.is_empty());
    assert_eq!(h.state().effective_params(1), &AdjustParams::default());
}

#[test]
fn adjust_records953_07_08_recorded_standard_drag_and_history_survive_book_navigation() {
    for favorite in [false, true] {
        let mut app = panel_app(false);
        let scope = if favorite {
            let crate::grid_item::GridItem::Image(path) = &app.items[0] else {
                panic!("image");
            };
            let path = path.parent().unwrap().to_path_buf();
            let entry = crate::settings::FavoriteEntry::new("drag".into(), path);
            let id = entry.id;
            app.settings.favorites.push(entry);
            app.adjustment_favorite_params
                .insert(id, AdjustParams::default());
            AdjustmentStandardScope::Favorite(id)
        } else {
            AdjustmentStandardScope::Global
        };
        app.apply_adjustment_panel_edit_frame(
            0,
            AdjustScopeSelection::Standard,
            AdjustParams::default(),
            edited(),
            true,
            true,
            false,
        );
        assert_eq!(
            app.adjustment_standard_drag_session.as_ref().unwrap().scope,
            scope
        );
        let book = app.settings.book_root.as_ref().unwrap().join("Book");
        app.items[0] = crate::grid_item::GridItem::Image(book.join("0.png"));
        app.apply_adjustment_panel_edit_frame(
            0,
            AdjustScopeSelection::Standard,
            AdjustParams::default(),
            AdjustParams::default(),
            false,
            false,
            false,
        );
        assert_eq!(app.adjustment_standard_params_for_scope(scope), edited());
        assert_eq!(app.effective_params(0), &AdjustParams::default());
        app.apply_meta_undo();
        assert_eq!(
            app.adjustment_standard_params_for_scope(scope),
            AdjustParams::default()
        );
        app.apply_meta_redo();
        assert_eq!(app.adjustment_standard_params_for_scope(scope), edited());
        let undo_len = app.meta_undo.undo_len();
        app.apply_adjustment_panel_edit_frame(
            0,
            AdjustScopeSelection::Standard,
            AdjustParams::default(),
            AdjustParams {
                brightness: 77.0,
                ..Default::default()
            },
            true,
            true,
            false,
        );
        assert!(app.adjustment_standard_drag_session.is_none());
        assert_eq!(app.meta_undo.undo_len(), undo_len);
        assert_eq!(app.adjustment_standard_params_for_scope(scope), edited());
    }
}

#[test]
fn adjust_records953_10_12_align_standard_position_is_fixed_and_page_selection_clears_all() {
    let mut h = harness(panel_app(false));
    h.run_steps(3);
    let y = h.get_by_label(ADJUST_ALIGN_ALL_STANDARD_LABEL).rect().top();
    assert!(h.query_by_label(ADJUST_ALIGN_ALL_PAGE_LABEL).is_none());
    h.get_by_label("このページ").click();
    h.run_steps(3);
    assert_eq!(
        h.get_by_label(ADJUST_ALIGN_ALL_STANDARD_LABEL).rect().top(),
        y
    );
    assert!(
        h.get_by_label(ADJUST_ALIGN_ALL_PAGE_LABEL).rect().top()
            > h.get_by_label("現在の設定値を標準に反映").rect().bottom()
    );
    h.state_mut().set_page_params(0, edited());
    h.run_steps(3);
    h.get_by_label(ADJUST_ALIGN_ALL_STANDARD_LABEL).click();
    h.run_steps(3);
    assert!(h.state().adjustment_page_params.is_empty());
    assert_eq!(
        h.state().fs_feedback_toast.as_ref().unwrap().0,
        "全画像を標準に揃えました（1 枚の個別設定を解除）"
    );
}

#[test]
fn adjust_records953_12_spread_selected_override_can_clear_whole_list() {
    let ctx = egui::Context::default();
    let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
        &ctx,
        crate::settings::SpreadMode::Ltr,
    );
    app.settings.global_preset = AdjustParams::default();
    app.adjustment_page_params.clear();
    app.adjustment_favorite_params.clear();
    app.settings.favorites.clear();
    app.settings.final_cover_spread_enabled = false;
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Adjustment;
    app.set_page_params(1, edited());
    app.adjust_spread_target = Some(AdjustSpreadTarget::Right);
    let mut h = harness(app);
    h.run_steps(3);
    assert!(h.state().adjustment_page_params.contains_key(&1));
    assert!(h.query_by_label(ADJUST_ALIGN_ALL_PAGE_LABEL).is_some());
    h.get_by_label(ADJUST_ALIGN_ALL_STANDARD_LABEL).click();
    h.run_steps(3);
    assert!(h.state().adjustment_page_params.is_empty());
    assert_eq!(
        h.state().fs_feedback_toast.as_ref().unwrap().0,
        "全画像を標準に揃えました（1 枚の個別設定を解除）"
    );
}

#[test]
#[cfg(windows)]
fn adjust_records953_07_08_context_boundary_commits_recorded_standard_from_book_context() {
    let mut app = panel_app(false);
    let book = app.settings.book_root.as_ref().unwrap().join("OtherBook");
    let sibling = app.build_window_context_for_test(953007, |owner| {
        owner.items = vec![crate::grid_item::GridItem::Image(book.join("0.png"))];
        owner.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        owner.image_metas = vec![None];
        owner.fullscreen_idx = Some(0);
    });
    app.apply_adjustment_panel_edit_frame(
        0,
        AdjustScopeSelection::Standard,
        AdjustParams::default(),
        edited(),
        true,
        true,
        false,
    );
    app.with_owner_viewer_context(sibling, |owner| {
        assert_eq!(
            owner.adjustment_standard_for_idx(0),
            AdjustmentStandard::BookPageFixed
        );
        owner.prepare_page_edit_history_boundary();
        assert_eq!(owner.settings.global_preset, edited());
        assert_eq!(owner.effective_params(0), &AdjustParams::default());
        owner.apply_meta_undo();
        assert_eq!(owner.settings.global_preset, AdjustParams::default());
        owner.apply_meta_redo();
        assert_eq!(owner.settings.global_preset, edited());
        assert_eq!(owner.effective_params(0), &AdjustParams::default());
    })
    .unwrap();
    assert_eq!(app.settings.global_preset, edited());
}
