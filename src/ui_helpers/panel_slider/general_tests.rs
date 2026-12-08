use super::*;
use egui_kittest::kittest::Queryable;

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
            ui.add(PanelSlider::new(value, 8.0..=400.0).clamping(egui::SliderClamping::Edits));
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
    assert_eq!(
        harness
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .count(),
        0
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
