//! Exercise the production preferences renderers against the actual draft owner.
//! No native window, font discovery, or preview worker is used. Snapshot cases
//! use the shared GPU renderer; draft/input cases remain headless.
use super::*;
use crate::ui_helpers::panel_slider::{
    assert_numeric_entry_survives_conditional_rows, begin_panel_slider_recording,
    take_panel_slider_records,
};
use egui_kittest::kittest::Queryable;

#[derive(Clone, Copy, Debug)]
enum Page {
    Font,
    Slideshow,
    Tagging,
    Cache,
    Animation,
    Video,
}

impl Page {
    fn draw(self, ui: &mut egui::Ui, draft: &mut PreferencesState) {
        match self {
            Self::Font => page_font(ui, draft),
            Self::Slideshow => page_slideshow(ui, draft),
            Self::Tagging => page_ai_tagging(ui, draft),
            Self::Cache => page_cache(ui, draft),
            Self::Animation => {
                let s = &mut draft.settings;
                draw_page_turn_animation_setting(
                    ui,
                    &mut s.page_turn_animation_enabled,
                    &mut s.page_turn_animation_duration_ms,
                    &mut s.page_turn_animation_style,
                );
            }
            Self::Video => page_video(ui, draft),
        }
    }
}

fn fixture() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    app.settings.cache_policy = CachePolicy::Auto;
    app.settings.page_turn_animation_enabled = true;
    let mut draft = PreferencesState::for_commit(
        &app.settings,
        #[cfg(windows)]
        &[],
    );
    // Hold the real font page at its pending boundary. The sender is dropped
    // below; poll_ui_font_tasks clears this receiver only for an Ok result,
    // so its presence prevents preview workers even after an adjustment edit.
    draft.ui_font_catalog_started = true;
    let (_sender, receiver) = std::sync::mpsc::channel();
    draft.ui_font_preview_rx = Some(receiver);
    app.pref_state = Some(Box::new(draft));
    app
}

#[test]
fn slideshow_order_preferences_radios_edit_only_draft_and_snapshots() {
    use crate::settings::SlideshowOrder;
    let mut snapshots = egui_kittest::SnapshotResults::default();
    for (order, name) in [
        (
            SlideshowOrder::List,
            "preferences_slideshow_order_list_light",
        ),
        (
            SlideshowOrder::Random,
            "preferences_slideshow_order_random_dark",
        ),
    ] {
        let app = fixture();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 650.0))
            .build_ui_state(
                move |root, app: &mut crate::app::AppTestEnvForTest| {
                    crate::os_theme::apply_resolved(
                        root.ctx(),
                        if order == SlideshowOrder::List {
                            crate::os_theme::ResolvedTheme::Light
                        } else {
                            crate::os_theme::ResolvedTheme::Dark
                        },
                    );
                    egui::CentralPanel::default().show(root, |ui| {
                        page_slideshow(ui, app.pref_state.as_mut().unwrap());
                    });
                },
                app,
            );
        harness.run();
        harness.get_by_label("ランダム").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .slideshow_order,
            SlideshowOrder::Random
        );
        assert_eq!(
            harness.state().settings.slideshow_order,
            SlideshowOrder::List
        );
        if order == SlideshowOrder::List {
            harness.get_by_label("一覧順").click();
            harness.run();
        }
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .slideshow_order,
            order
        );
        harness.snapshot(name);
        snapshots.extend(harness.take_snapshot_results());
    }
    snapshots.unwrap();
}

#[test]
fn panel_slider_preferences_numeric_inputs_keep_focus_and_draft_with_preceding_rows() {
    for (page, label, input, expected) in [
        (Page::Font, "縦位置の微調整:", "1.25", 1.25),
        (Page::Slideshow, "ページ送り間隔:", "12.3", 12.3),
        (Page::Slideshow, "待機時間:", "12.3", 12.3),
        (Page::Slideshow, "スクロール時間:", "1.20", 1.2),
        (Page::Slideshow, "1回のスクロール量:", "075", 75.0),
        (Page::Tagging, "一般のしきい値", ".650", 0.65),
        (Page::Tagging, "キャラクターのしきい値", ".750", 0.75),
        (Page::Tagging, "作品名のしきい値", ".850", 0.85),
        (
            Page::Cache,
            "時間しきい値 (decode + display の合計がこれ以上ならキャッシュ):",
            "025",
            25.0,
        ),
        (
            Page::Cache,
            "サイズしきい値 (このサイズ以上は無条件キャッシュ):",
            "2.50",
            2.5,
        ),
        (Page::Animation, "時間", "325", 325.0),
    ] {
        let app = fixture();
        let initial_live = serde_json::to_value(&app.settings).unwrap();
        let live_during_input = initial_live.clone();
        let app = assert_numeric_entry_survives_conditional_rows(
            app,
            label,
            input,
            expected,
            move |ui, app, _preceding_row| {
                assert_eq!(
                    serde_json::to_value(&app.settings).unwrap(),
                    live_during_input,
                    "{page:?}: editing must leave the live settings unchanged"
                );
                page.draw(ui, app.pref_state.as_mut().unwrap());
                assert_eq!(
                    serde_json::to_value(&app.settings).unwrap(),
                    live_during_input
                );
            },
        );
        assert_eq!(serde_json::to_value(&app.settings).unwrap(), initial_live);
        let draft = &app.pref_state.as_ref().unwrap().settings;
        let actual = match (page, label) {
            (Page::Font, _) => f64::from(draft.ui_font.vertical_adjust),
            (Page::Slideshow, "ページ送り間隔:") => f64::from(draft.slideshow_interval_secs),
            (Page::Slideshow, "待機時間:") => f64::from(draft.slideshow_continuous_wait_secs),
            (Page::Slideshow, "スクロール時間:") => {
                f64::from(draft.slideshow_continuous_scroll_secs)
            }
            (Page::Slideshow, _) => f64::from(draft.slideshow_continuous_scroll_percent),
            (Page::Tagging, "一般のしきい値") => f64::from(draft.auto_tag_threshold_general),
            (Page::Tagging, "キャラクターのしきい値") => {
                f64::from(draft.auto_tag_threshold_character)
            }
            (Page::Tagging, _) => f64::from(draft.auto_tag_threshold_copyright),
            (Page::Cache, label) if label.starts_with("時間") => {
                f64::from(draft.cache_threshold_ms)
            }
            (Page::Cache, _) => draft.cache_size_threshold_bytes as f64 / 1_000_000.0,
            (Page::Animation, _) => f64::from(draft.page_turn_animation_duration_ms),
            (Page::Video, _) => unreachable!(),
        };
        assert!(
            (actual - expected).abs() < 1e-5,
            "{page:?} {label}: the production draft setter must retain the final input"
        );
    }
}

#[test]
fn panel_slider_preferences_disabled_cache_and_animation_keep_values() {
    for page in [Page::Cache, Page::Animation] {
        let mut app = fixture();
        let draft = &mut app.pref_state.as_mut().unwrap().settings;
        draft.cache_policy = CachePolicy::Off;
        draft.page_turn_animation_enabled = false;
        let before = serde_json::to_value(draft).unwrap();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1000.0, 2200.0))
            .build_ui_state(
                move |ui, app: &mut crate::app::AppTestEnvForTest| {
                    begin_panel_slider_recording();
                    page.draw(ui, app.pref_state.as_mut().unwrap());
                },
                app,
            );
        harness.run_steps(2);
        let records = take_panel_slider_records();
        assert_eq!(
            records.len(),
            if matches!(page, Page::Cache) { 2 } else { 1 }
        );
        assert!(
            records
                .iter()
                .all(|record| !record.enabled && record.reset_to.is_none())
        );
        for record in records {
            harness.event(egui::Event::PointerMoved(record.rail_rect.center()));
            for pressed in [true, false] {
                harness.event(egui::Event::PointerButton {
                    pos: record.rail_rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                harness.run_steps(1);
            }
        }
        assert_eq!(
            serde_json::to_value(&harness.state().pref_state.as_ref().unwrap().settings).unwrap(),
            before
        );
    }
}

#[test]
fn panel_slider_preferences_video_volume_keeps_hidden_editor_and_draft_conversion() {
    let app = fixture();
    let initial_live = serde_json::to_value(&app.settings).unwrap();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 2200.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                begin_panel_slider_recording();
                Page::Video.draw(ui, app.pref_state.as_mut().unwrap());
            },
            app,
        );
    harness.run_steps(2);
    assert!(
        harness
            .query_by_role_and_label(egui::accesskit::Role::SpinButton, "既定音量")
            .is_none()
    );
    let records = take_panel_slider_records();
    let volume = records
        .iter()
        .find(|record| record.label == "既定音量")
        .unwrap();
    assert!(volume.reset_to.is_none());
    let target = egui::pos2(volume.rail_rect.left() + 8.0, volume.rail_rect.center().y);
    harness.event(egui::Event::PointerMoved(target));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: target,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
    }
    let records = take_panel_slider_records();
    let volume = records
        .iter()
        .find(|record| record.label == "既定音量")
        .unwrap();
    let draft_volume = harness
        .state()
        .pref_state
        .as_ref()
        .unwrap()
        .settings
        .video_volume;
    assert!(draft_volume < harness.state().settings.video_volume);
    assert_eq!(
        draft_volume,
        crate::settings::video_volume_fader_pos_to_linear(volume.value)
    );
    assert_eq!(
        serde_json::to_value(&harness.state().settings).unwrap(),
        initial_live
    );
}

#[test]
fn panel_slider_preferences_font_double_click_resets_draft_and_requests_preview() {
    let mut app = fixture();
    app.pref_state
        .as_mut()
        .unwrap()
        .settings
        .ui_font
        .vertical_adjust = 1.0;
    let initial_live = serde_json::to_value(&app.settings).unwrap();
    let mut harness = crate::test_ui::builder()
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 2200.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                begin_panel_slider_recording();
                Page::Font.draw(ui, app.pref_state.as_mut().unwrap());
            },
            app,
        );
    harness.run_steps(2);
    let records = take_panel_slider_records();
    let font = records
        .iter()
        .find(|record| record.label == "縦位置の微調整:")
        .unwrap();
    assert_eq!(font.reset_to, Some(0.0));
    let target = egui::pos2(
        font.rail_rect.left() + font.rail_rect.width() * 0.75,
        font.rail_rect.center().y,
    );
    harness.event(egui::Event::PointerMoved(target));
    for _ in 0..2 {
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.run_steps(1);
        }
    }
    let draft = harness.state().pref_state.as_ref().unwrap();
    assert_eq!(draft.settings.ui_font.vertical_adjust, 0.0);
    assert!(draft.ui_font_preview_requested_at.is_some());
    assert_eq!(
        serde_json::to_value(&harness.state().settings).unwrap(),
        initial_live
    );
}
