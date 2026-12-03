//! §1.982: 実際のパネル描画を通して、選択が一覧番号ではなくページに属することを検査する。
use super::*;
use crate::grid_item::{GridItem, ThumbnailState};
use egui_kittest::kittest::{NodeT, Queryable};

fn panel_app() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    let folder = app.tmp.path().join("scope-a");
    let book_root = app.tmp.path().join("books");
    app.settings.book_root = Some(book_root);
    app.current_folder = Some(folder.clone());
    app.items = (0..2)
        .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
        .collect();
    app.visible_indices = vec![0, 1];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.image_metas = vec![Some((100, 200)); 2];
    app.fullscreen_idx = Some(0);
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Adjustment;
    app.settings.adjustment_settings_tab = crate::settings::AdjustmentSettingsTab::ColorTone;
    app
}

fn draw_panel(ui: &mut egui::Ui, app: &mut App) {
    app.draw_adjustment_panel(
        ui,
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1700.0)),
        Some((100, 200)),
        Default::default(),
    );
}

fn harness(
    app: crate::app::AppTestEnvForTest,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1800.0))
        .build_ui_state(
            |root_ui, app| {
                crate::test_ui::full_viewport_ui(root_ui, |ui| draw_panel(ui, app));
            },
            app,
        )
}

fn assert_selection(app: &App, idx: usize, selection: AdjustScopeSelection) {
    let key = crate::edit_source::page_key_for_grid_item(&app.items[idx]).unwrap();
    assert_eq!(app.adjust_scope_selection, selection);
    assert_eq!(
        app.adjust_scope_selection_page.as_deref(),
        Some(key.as_str())
    );
}

#[test]
fn adjust_scope_982_other_folder_at_same_index_initializes_standard() {
    let mut h = harness(panel_app());
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
    h.get_by_label("このページ").click();
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Page);
    let old_key = h.state().adjust_scope_selection_page.clone();
    let folder = h.state().tmp.path().join("scope-b");
    h.state_mut().current_folder = Some(folder.clone());
    h.state_mut().items = (0..2)
        .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
        .collect();
    assert!(!h.state().adjustment_page_params.contains_key(&0));
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
    assert_ne!(h.state().adjust_scope_selection_page, old_key);
}

#[test]
fn adjust_scope_982_same_page_survives_preceding_item_removal() {
    let mut app = panel_app();
    app.fullscreen_idx = Some(1);
    let mut h = harness(app);
    h.run_steps(3);
    h.get_by_label("このページ").click();
    h.run_steps(3);
    assert_selection(h.state(), 1, AdjustScopeSelection::Page);
    let key = h.state().adjust_scope_selection_page.clone();
    h.state_mut().remove_items_batch(&[0]);
    assert_eq!(h.state().fullscreen_idx, Some(0));
    assert!(!h.state().adjustment_page_params.contains_key(&0));
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Page);
    assert_eq!(h.state().adjust_scope_selection_page, key);
}

#[test]
fn adjust_scope_982_replacement_page_after_removal_initializes_standard() {
    let mut h = harness(panel_app());
    h.run_steps(3);
    h.get_by_label("このページ").click();
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Page);
    let old_key = h.state().adjust_scope_selection_page.clone();
    h.state_mut().remove_items_batch(&[0]);
    assert_eq!(h.state().fullscreen_idx, Some(0));
    assert!(!h.state().adjustment_page_params.contains_key(&0));
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
    assert_ne!(h.state().adjust_scope_selection_page, old_key);
}

#[test]
fn adjust_scope_982_page_override_initializes_and_keeps_page_selection() {
    let mut h = harness(panel_app());
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
    let edited = AdjustParams {
        brightness: 23.0,
        ..Default::default()
    };
    // runtime へ個別設定が採用された状態。保存そのものはこの回帰の対象外。
    h.state_mut()
        .adjustment_page_params
        .insert(1, edited.clone());
    h.state_mut().fullscreen_idx = Some(1);
    h.run_steps(3);
    assert_selection(h.state(), 1, AdjustScopeSelection::Page);
    // 同じページで後から個別設定が生まれた場合にも、既存の不変条件が効く。
    h.state_mut().fullscreen_idx = Some(0);
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
    h.state_mut().adjustment_page_params.insert(0, edited);
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
    assert_eq!(
        h.get_by_label("このページ").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "個別設定があれば、記憶した選択にかかわらず表示はこのページになる"
    );
}

#[test]
fn adjust_scope_982_spread_side_change_initializes_target_page() {
    let mut app = panel_app();
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.settings.final_cover_spread_enabled = false;
    app.settings.last_page_alone_enabled = false;
    app.adjust_spread_target = Some(AdjustSpreadTarget::Left);
    assert_eq!(
        app.resolve_visible_spread_edit_pages(0).unwrap().pair,
        (0, 1)
    );
    let mut h = harness(app);
    h.run_steps(3);
    h.get_by_label("このページ").click();
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Page);
    h.get_by_label("右ページ").click();
    h.run_steps(3);
    assert_eq!(h.state().fullscreen_idx, Some(0));
    assert_selection(h.state(), 1, AdjustScopeSelection::Standard);
    h.get_by_label("このページ").click();
    h.run_steps(3);
    assert_selection(h.state(), 1, AdjustScopeSelection::Page);
    h.get_by_label("左ページ").click();
    h.run_steps(3);
    assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
}

#[cfg(windows)]
#[test]
fn adjust_scope_982_context_exchange_keeps_each_selection_and_page_key() {
    fn render(app: &mut App, ctx: &egui::Context) {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 1800.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| draw_panel(ui, app));
            },
        );
    }

    let mut app = panel_app();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    render(&mut app, &ctx);
    app.adjust_scope_selection = AdjustScopeSelection::Page;
    let main_key = app.adjust_scope_selection_page.clone();
    let shared_items = app.items.clone();
    // 同じページでも UI の選択は context ごとに独立する。
    let sibling = app.build_window_context_for_test(19820, |owner| {
        assert_eq!(owner.adjust_scope_selection, AdjustScopeSelection::Standard);
        assert!(owner.adjust_scope_selection_page.is_none());
        owner.items = shared_items;
        owner.visible_indices = vec![0, 1];
        owner.thumbnails = vec![ThumbnailState::Pending; 2];
        owner.image_metas = vec![Some((100, 200)); 2];
        owner.fullscreen_idx = Some(0);
        render(owner, &ctx);
        assert_selection(owner, 0, AdjustScopeSelection::Standard);
    });
    assert_selection(&app, 0, AdjustScopeSelection::Page);
    for _ in 0..2 {
        app.with_window_context_for_test(sibling, |owner| {
            assert_selection(owner, 0, AdjustScopeSelection::Standard);
            render(owner, &ctx);
            assert_selection(owner, 0, AdjustScopeSelection::Standard);
        });
        assert_selection(&app, 0, AdjustScopeSelection::Page);
        render(&mut app, &ctx);
        assert_selection(&app, 0, AdjustScopeSelection::Page);
    }
    // 鍵も異なる状態で往復し、選択だけでなく記憶の所有を確かめる。
    let sibling_key = app.with_window_context_for_test(sibling, |owner| {
        owner.fullscreen_idx = Some(1);
        render(owner, &ctx);
        assert_selection(owner, 1, AdjustScopeSelection::Standard);
        owner.adjust_scope_selection_page.clone()
    });
    assert_ne!(sibling_key, main_key);
    assert_eq!(app.adjust_scope_selection_page, main_key);
    render(&mut app, &ctx);
    assert_selection(&app, 0, AdjustScopeSelection::Page);
    app.with_window_context_for_test(sibling, |owner| {
        assert_eq!(owner.adjust_scope_selection_page, sibling_key);
        assert_selection(owner, 1, AdjustScopeSelection::Standard);
        render(owner, &ctx);
        assert_selection(owner, 1, AdjustScopeSelection::Standard);
    });
    assert_selection(&app, 0, AdjustScopeSelection::Page);
}

#[test]
fn adjust_scope_982_zip_entry_and_pdf_page_keys_distinguish_same_index() {
    for pdf in [false, true] {
        let mut app = panel_app();
        let path = app
            .tmp
            .path()
            .join(if pdf { "book.pdf" } else { "book.zip" });
        let page = |n| {
            if pdf {
                GridItem::PdfPage {
                    pdf_path: path.clone(),
                    page_num: n,
                    content_type: None,
                }
            } else {
                GridItem::ZipImage {
                    zip_path: path.clone(),
                    entry_name: format!("{n}.png"),
                }
            }
        };
        app.items[0] = page(0);
        let mut h = harness(app);
        h.run_steps(3);
        h.get_by_label("このページ").click();
        h.run_steps(3);
        assert_selection(h.state(), 0, AdjustScopeSelection::Page);
        h.run_steps(3);
        assert_selection(h.state(), 0, AdjustScopeSelection::Page);
        let old_key = h.state().adjust_scope_selection_page.clone();
        h.state_mut().items[0] = page(1);
        h.run_steps(3);
        assert_selection(h.state(), 0, AdjustScopeSelection::Standard);
        assert_ne!(h.state().adjust_scope_selection_page, old_key);
    }
}
