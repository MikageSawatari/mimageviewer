//! Shared headless input sequence for real screen renderers.
use super::{PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records};
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};

/// Exercise the real renderer and its caller-owned normalization for each exit.
pub(crate) fn assert_numeric_commit_transitions<S: Clone + 'static>(
    initial: S,
    label: &'static str,
    text: &str,
    expected: f64,
    draw: impl FnMut(&mut egui::Ui, &mut S) -> bool + Clone + 'static,
    read: impl Fn(&S) -> f64 + Clone + 'static,
) {
    struct CommitState<S> {
        data: S,
        changes: usize,
        records: Vec<PanelSliderRecord>,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Exit {
        Enter,
        Escape,
        Blur,
    }
    for exit in [Exit::Enter, Exit::Escape, Exit::Blur] {
        let mut draw = draw.clone();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1000.0, 2400.0))
            .build_ui_state(
                move |ui, state: &mut CommitState<S>| {
                    begin_panel_slider_recording();
                    ui.set_max_width(600.0);
                    state.changes += usize::from(draw(ui, &mut state.data));
                    let _ = ui.button("Finish numeric editing");
                    state.records = take_panel_slider_records();
                },
                CommitState {
                    data: initial.clone(),
                    changes: 0,
                    records: Vec::new(),
                },
            );
        harness.run_steps(3);
        let record = harness
            .state()
            .records
            .iter()
            .find(|record| record.label == label && record.enabled)
            .unwrap_or_else(|| panic!("missing numeric commit field {label}"))
            .clone();
        assert!(
            !record.update_while_editing,
            "{label}: production must defer typing"
        );
        {
            let editor = harness
                .get_all_by_role(egui::accesskit::Role::SpinButton)
                .find(|node| {
                    record.rect.expand(1.0).contains(node.rect().center())
                        && node.rect().left() >= record.rail_rect.right() - 1.0
                })
                .unwrap_or_else(|| panic!("missing editor for {label}"));
            editor.click();
        }
        harness.run_steps(2);
        let focused = harness
            .ctx
            .memory(|memory| memory.focused())
            .expect("numeric focus");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(1);
        harness.state_mut().changes = 0;
        let original = read(&harness.state().data);
        for character in text.chars() {
            harness.event(egui::Event::Text(character.to_string()));
            harness.run_steps(2);
            assert_eq!(
                harness.ctx.memory(|memory| memory.focused()),
                Some(focused),
                "{label}: focus after {character:?}"
            );
            assert!(
                (read(&harness.state().data) - original).abs() < 1e-5,
                "{label}: changed before commit after {character:?}"
            );
            assert_eq!(
                harness.state().changes,
                0,
                "{label}: changed() before commit"
            );
        }
        if exit == Exit::Blur {
            harness.get_by_label("Finish numeric editing").click();
        } else {
            harness.key_press(if exit == Exit::Enter {
                egui::Key::Enter
            } else {
                egui::Key::Escape
            });
        }
        harness.run_steps(3);
        let target = if exit == Exit::Escape {
            original
        } else {
            expected
        };
        assert!(
            (read(&harness.state().data) - target).abs() < 1e-5,
            "{label}: {text:?} via {exit:?} expected {target}, got {}",
            read(&harness.state().data)
        );
        assert_eq!(
            harness.state().changes,
            usize::from(exit != Exit::Escape),
            "{label}: commit must report changed once"
        );
    }
}

struct InputState<S> {
    data: S,
    preceding_row: bool,
    records: Vec<PanelSliderRecord>,
}

/// Draw the real screen, change its conditional UI via `preceding_row`, and type
/// without blur (Enter commits a deferred editor). Return the owning state so callers can also check handlers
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
    if !record.update_while_editing {
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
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
