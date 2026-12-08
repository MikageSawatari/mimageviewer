use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn panel_slider_clipped_number_requires_scroll_before_click_like_legacy_slider() {
    for shared in [false, true] {
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(600.0, 600.0))
            .build_ui_state(
                move |ui, state: &mut (f32, egui::Rect)| {
                    egui::Window::new("Detection settings")
                        .default_pos(egui::pos2(60.0, 40.0))
                        .default_width(380.0)
                        .collapsible(false)
                        .resizable(false)
                        .show(ui.ctx(), |ui| {
                            let body = egui::ScrollArea::vertical()
                                .max_height(160.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for _ in 0..15 {
                                        ui.label("Preceding detector controls");
                                    }
                                    // Before Stage G, mask_detect used this raw
                                    // constructor/range, with no step/log/parser.
                                    if shared {
                                        ui.add(
                                            PanelSlider::new(&mut state.0, 0.0..=5.0)
                                                .text("Contour"),
                                        );
                                    } else {
                                        ui.add(
                                            egui::Slider::new(&mut state.0, 0.0..=5.0)
                                                .text("Contour"),
                                        );
                                    }
                                });
                            state.1 = body.inner_rect;
                        });
                },
                (0.6, egui::Rect::NOTHING),
            );
        harness.run_steps(3);
        let editor = harness.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Contour");
        assert!(
            !harness.state().1.contains(editor.rect().center()),
            "shared={shared}: fixture must clip the numeric center"
        );
        editor.click();
        harness.run_steps(2);
        assert!(
            !harness
                .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Contour")
                .is_focused(),
            "shared={shared}: a clipped pointer click must not focus"
        );
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Contour")
            .scroll_to_me();
        harness.run_steps(3);
        let editor = harness.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Contour");
        assert!(
            harness.state().1.contains(editor.rect().center()),
            "shared={shared}: scroll must reveal the actual click point"
        );
        editor.click();
        harness.run_steps(2);
        assert!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Contour")
                .is_focused()
        );
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(1);
        for character in "1.25".chars() {
            harness.event(egui::Event::Text(character.to_string()));
            harness.run_steps(2);
            assert!(
                harness
                    .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Contour")
                    .is_focused()
            );
        }
        assert_eq!(harness.state().0, 1.25, "shared={shared}");
    }
}

#[test]
fn panel_slider_edits_clamping_keeps_outside_value_until_numeric_edit() {
    let value = assert_numeric_entry_survives_conditional_rows(
        500.0_f32,
        "Size",
        "100",
        100.0,
        |ui, value, _| {
            ui.add(
                PanelSlider::new(value, 8.0..=400.0)
                    .clamping(egui::SliderClamping::Edits)
                    .text("Size"),
            );
        },
    );
    assert_eq!(value, 100.0);
    let mut harness = crate::test_ui::builder().build_ui_state(
        |ui, value: &mut f32| {
            ui.add(
                PanelSlider::new(value, 8.0..=400.0)
                    .clamping(egui::SliderClamping::Edits)
                    .text("Size"),
            );
        },
        500.0_f32,
    );
    harness.run_steps(3);
    assert_eq!(*harness.state(), 500.0);
}

#[test]
fn panel_slider_get_set_integer_hidden_value_preserves_input_admission() {
    struct State {
        position: usize,
        accept: bool,
        changes: usize,
    }
    let mut harness = crate::test_ui::builder().build_ui_state(
        |ui, state: &mut State| {
            let response = ui.add(
                PanelSlider::from_get_set(0.0..=10.0, |value| {
                    if state.accept
                        && let Some(value) = value
                    {
                        state.position = value as usize;
                    }
                    state.position as f64
                })
                .integer()
                .show_value(false)
                .text("Position"),
            );
            state.changes += usize::from(response.changed());
        },
        State {
            position: 2,
            accept: true,
            changes: 0,
        },
    );
    harness.run_steps(3);
    assert!(
        harness
            .query_by_role(egui::accesskit::Role::SpinButton)
            .is_none()
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "Position")
        .set_value_accesskit(7.0);
    harness.run_steps(2);
    assert_eq!(harness.state().position, 7);
    assert_eq!(harness.state().changes, 1);
    harness.state_mut().accept = false;
    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "Position")
        .set_value_accesskit(4.0);
    harness.run_steps(2);
    assert_eq!(harness.state().position, 7);
    assert_eq!(harness.state().changes, 1);
    assert!(
        harness
            .query_by_role(egui::accesskit::Role::SpinButton)
            .is_none()
    );
}

#[test]
fn panel_slider_bucket_outset_input_survives_preceding_leak_controls() {
    struct State {
        source: crate::mask_db::BucketSource,
        region: crate::mask_db::BucketRegion,
        tolerance: f32,
        leak: f32,
        outset: f32,
        gap: f32,
    }
    let state = assert_numeric_entry_survives_conditional_rows(
        State {
            source: crate::mask_db::BucketSource::ImageColor,
            region: crate::mask_db::BucketRegion::Whole,
            tolerance: 32.0,
            leak: 0.0,
            outset: 1.0,
            gap: 10.0,
        },
        "はみ出し",
        "2.50",
        2.5,
        |ui, state, preceding| {
            state.region = if preceding {
                crate::mask_db::BucketRegion::Connected
            } else {
                crate::mask_db::BucketRegion::Whole
            };
            crate::ui_helpers::draw_bucket_source_controls(
                ui,
                &mut state.source,
                &mut state.tolerance,
            );
            crate::ui_helpers::draw_bucket_region_controls(
                ui,
                &mut state.region,
                &mut state.leak,
                &mut state.outset,
                &mut state.gap,
            );
        },
    );
    assert_eq!(state.outset, 2.5);
}
