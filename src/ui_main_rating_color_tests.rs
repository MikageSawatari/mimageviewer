use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use egui_kittest::kittest::Queryable;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

fn fixture() -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    let folder = app.tmp.path().join("rating-color");
    std::fs::create_dir_all(&folder).unwrap();
    for (name, rgb) in [("a", [255, 0, 0]), ("b", [0, 0, 255]), ("c", [255, 0, 0])] {
        image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
            .save(folder.join(format!("{name}.png")))
            .unwrap();
    }
    app.load_folder_and_finish_for_test(folder);
    assert_eq!(app.items.len(), 3);
    app.rating_cache.extend([(0, 5), (1, 5), (2, 3)]);
    app.settings.rating_filter = [true; 6];
    app.color_filter.set_query_rgb([255, 0, 0]);
    app.color_filter.enabled = true;
    app
}

fn finish_scan(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.color_filter.pending.is_some() {
        assert!(Instant::now() < deadline, "color scan did not finish");
        app.poll_color_scan(ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.color_filter.applied_scope_signature.is_some());
}

fn rating_changed(app: &mut App, ctx: &egui::Context) {
    app.finish_listing_filter_changes(
        ctx,
        ListingFilterChanges {
            rating: true,
            ..Default::default()
        },
    );
}

#[test]
fn toolbar_rating_click_keeps_color_in_same_pass() {
    let mut app = fixture();
    app.settings.rating_filter = [false, false, false, true, false, true];
    let ctx = egui::Context::default();
    app.ensure_color_scan_for_current_scope(&ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0, 2]);
    let app = Rc::new(RefCell::new(app));
    let render = Rc::clone(&app);
    let fonts = Cell::new(false);
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1800.0, 900.0))
        .build_ui(move |root| {
            if !fonts.replace(true) {
                crate::ui_fonts::configure_fonts(root.ctx());
                root.ctx().request_repaint();
                return;
            }
            render.borrow_mut().render_toolbar(root);
        });
    harness.run();
    harness.get_by_label(&rating_button_label(3)).click();
    harness.run();
    assert_eq!(app.borrow().visible_indices, vec![0]);
    assert!(app.borrow().color_filter.applied_scope_signature.is_some());
}

#[test]
fn rating_widen_scans_new_candidates_then_combines_color_and_rating() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.rating_filter = [false, false, false, false, false, true];
    rating_changed(&mut app, &ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0]);
    assert_eq!(app.color_filter.palettes.map.len(), 2);
    app.settings.rating_filter[3] = true;
    rating_changed(&mut app, &ctx);
    assert!(app.color_filter.pending.is_some());
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0, 2]);
    assert_eq!(app.color_filter.palettes.map.len(), 3);
}

#[test]
fn suppression_badge_restore_keeps_color_and_rating() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.rating_filter = [false, false, false, false, false, true];
    let folder = app.current_folder.clone().unwrap();
    let filter = app.settings.rating_filter;
    app.rating_filter_suppressed_at = Some((folder, filter));
    app.ensure_color_scan_for_current_scope(&ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0, 2]);
    assert!(app.restore_rating_filter_suppression());
    rating_changed(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0]);
    assert!(app.color_filter.applied_scope_signature.is_some());
}

#[test]
fn clear_all_removes_rating_and_color_together() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.rating_filter = [false, false, false, false, false, true];
    rating_changed(&mut app, &ctx);
    finish_scan(&mut app, &ctx);
    app.settings.rating_filter = crate::settings::default_rating_filter();
    app.color_filter.clear_filter();
    app.finish_listing_filter_changes(
        &ctx,
        ListingFilterChanges {
            rating: true,
            color: true,
            ..Default::default()
        },
    );
    assert_eq!(app.visible_indices, vec![0, 1, 2]);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.pending.is_none());
}
