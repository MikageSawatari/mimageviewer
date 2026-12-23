use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use egui_kittest::{Harness, kittest::Queryable};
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

enum FilterBar {
    Toolbar,
    Facet,
}

struct FilterBarState {
    app: AppTestEnvForTest,
    passes: usize,
}

fn filter_bar_harness(
    mut app: AppTestEnvForTest,
    bar: FilterBar,
) -> Harness<'static, FilterBarState> {
    use crate::settings::ToolbarSectionId as TS;
    for &section in TS::default_order() {
        set_toolbar_section_visible(&mut app.settings, section, section == TS::Rating);
    }
    app.settings.toolbar_section_order = vec![TS::Rating];
    app.settings.show_toolbar_facet_filter = true;
    app.settings.show_facet_sort = false;
    crate::test_ui::builder()
        .with_size(egui::vec2(1800.0, 900.0))
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
        })
        .build_ui_state(
            move |root, state: &mut FilterBarState| {
                crate::test_ui::full_viewport_ui(root, |root| match bar {
                    FilterBar::Toolbar => {
                        state.app.render_toolbar(root);
                    }
                    FilterBar::Facet => {
                        state.app.render_facet_filter_bar(root);
                    }
                });
                state.passes += 1;
            },
            FilterBarState { app, passes: 0 },
        )
}

fn click_in_single_pass_steps(harness: &mut Harness<'_, FilterBarState>, label: &str) {
    let pos = harness.get_by_label(label).rect().center();
    // Node::click queues three events, and Harness::step processes each in its own
    // frame. Supply each edge ourselves so the release is exactly one UI pass.
    let events = [
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    for event in events {
        let passes = harness.state().passes;
        harness.input_mut().events = vec![event];
        harness.step();
        assert_eq!(harness.state().passes, passes + 1);
        assert_eq!(harness.output().platform_output.num_completed_passes, 1);
    }
    // Callers inspect the state immediately, without a settling frame or scan poll.
}

#[test]
fn toolbar_rating_click_keeps_color_in_same_pass() {
    let mut app = fixture();
    app.settings.rating_filter = [false, false, false, true, false, true];
    let ctx = egui::Context::default();
    app.ensure_color_scan_for_current_scope(&ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0, 2]);
    let mut harness = filter_bar_harness(app, FilterBar::Toolbar);
    click_in_single_pass_steps(&mut harness, &rating_button_label(3));
    let app = &harness.state().app;
    assert_eq!(
        app.settings.rating_filter,
        [false, false, false, false, false, true]
    );
    assert_eq!(app.visible_indices, vec![0]);
    assert!(app.color_filter.enabled);
    assert!(app.color_filter.applied_scope_signature.is_some());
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
    let mut harness = filter_bar_harness(app, FilterBar::Toolbar);
    click_in_single_pass_steps(&mut harness, "★一時解除中");
    let app = &harness.state().app;
    assert!(app.rating_filter_suppressed_at.is_none());
    assert_eq!(
        app.settings.rating_filter,
        [false, false, false, false, false, true]
    );
    assert_eq!(app.visible_indices, vec![0]);
    assert!(app.color_filter.enabled);
    assert!(app.color_filter.applied_scope_signature.is_some());
}

#[test]
fn clear_all_removes_rating_and_color_together() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.rating_filter = [false, false, false, false, false, true];
    rating_changed(&mut app, &ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0]);
    let mut harness = filter_bar_harness(app, FilterBar::Facet);
    click_in_single_pass_steps(&mut harness, "全解除");
    let app = &harness.state().app;
    assert_eq!(
        app.settings.rating_filter,
        crate::settings::default_rating_filter()
    );
    assert_eq!(app.visible_indices, vec![0, 1, 2]);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.pending.is_none());
}
