//! Shared headless input sequence for real screen renderers.
use super::{PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records};
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};

struct InputState<S> {
    data: S,
    preceding_row: bool,
    records: Vec<PanelSliderRecord>,
}

/// Draw the real screen, change its conditional UI via `preceding_row`, and type
/// without Enter/blur. Return the owning state so callers can also check handlers
/// or the isolation between a draft and live settings. No renderer/GPU is used.
pub(crate) fn assert_numeric_entry_survives_conditional_rows<S: 'static>(
    data: S,
    label: &str,
    input: &str,
    expected: f64,
    mut draw: impl FnMut(&mut egui::Ui, &mut S, bool) + 'static,
) -> S {
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 2200.0))
        .build_ui_state(
            move |ui, state: &mut InputState<S>| {
                begin_panel_slider_recording();
                ui.set_max_width(600.0);
                if state.preceding_row {
                    ui.label("Conditional numeric input status");
                }
                draw(ui, &mut state.data, state.preceding_row);
                state.records = take_panel_slider_records();
            },
            InputState {
                data,
                preceding_row: false,
                records: Vec::new(),
            },
        );
    harness.run_steps(3);
    let records: Vec<_> = harness
        .state()
        .records
        .iter()
        .filter(|record| record.enabled && record.label == label)
        .cloned()
        .collect();
    assert_eq!(
        records.len(),
        1,
        "one enabled registered numeric input is required: {label}"
    );
    let record = &records[0];
    {
        let editors: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .filter(|node| {
                record.rect.expand(1.0).contains(node.rect().center())
                    && node.rect().left() >= record.rail_rect.right() - 1.0
                    && node.rect().bottom() > record.rail_rect.top()
                    && node.rect().top() < record.rail_rect.bottom()
            })
            .collect();
        assert_eq!(
            editors.len(),
            1,
            "one real numeric editor must belong to {label}"
        );
        // AccessKit exposes the full numeric rect even when its center is below
        // a ScrollArea's clip. Reveal it before sending a real pointer click.
        editors[0].scroll_to_me();
    }
    harness.run_steps(3);
    // Scrolling changes screen coordinates, so neither the old record nor the
    // old AccessKit node can supply the click position.
    let record = harness
        .state()
        .records
        .iter()
        .find(|current| current.id == record.id)
        .expect("revealing the editor must preserve its slider identity")
        .clone();
    {
        let editors: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .filter(|node| {
                record.rect.expand(1.0).contains(node.rect().center())
                    && node.rect().left() >= record.rail_rect.right() - 1.0
                    && node.rect().bottom() > record.rail_rect.top()
                    && node.rect().top() < record.rail_rect.bottom()
            })
            .collect();
        assert_eq!(
            editors.len(),
            1,
            "one revealed numeric editor must belong to {label}"
        );
        editors[0].click();
    }
    harness.run_steps(2);
    assert!(
        harness
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .any(
                |node| record.rect.expand(1.0).contains(node.rect().center())
                    && node.rect().left() >= record.rail_rect.right() - 1.0
                    && node.is_focused()
            ),
        "{label}: clicking must focus this numeric editor"
    );
    let focused = harness
        .ctx
        .memory(|memory| memory.focused())
        .expect("numeric editor focus");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_steps(1);
    for character in input.chars() {
        let preceding = harness.state().preceding_row;
        harness.state_mut().preceding_row = !preceding;
        harness.event(egui::Event::Text(character.to_string()));
        harness.run_steps(2);
        assert_eq!(
            harness.ctx.memory(|memory| memory.focused()),
            Some(focused),
            "{label}: focus lost after {character:?}"
        );
        let current = harness
            .state()
            .records
            .iter()
            .find(|current| current.id == record.id)
            .unwrap_or_else(|| panic!("{label}: slider identity changed after {character:?}"));
        assert!(current.enabled, "{label}: input disabled itself");
    }
    let current = harness
        .state()
        .records
        .iter()
        .find(|current| current.id == record.id)
        .unwrap();
    assert!(
        (current.value - expected).abs() <= 1e-5 * expected.abs().max(1.0),
        "{label}: input {input:?} expected {expected}, actual {}",
        current.value
    );
    harness.into_state().data
}
