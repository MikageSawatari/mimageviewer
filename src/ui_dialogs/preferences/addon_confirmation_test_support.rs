use crate::app::{App, AppTestEnvForTest};
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};

pub(crate) fn assert_input_boundary(
    mut app: AppTestEnvForTest,
    draw: fn(&mut App, &egui::Context),
    active: fn(&App) -> bool,
    blocking: bool,
) {
    app.show_preferences = true;
    app.ensure_preferences_state_for_test();
    let live = serde_json::to_value(app.settings.preferences_snapshot()).unwrap();
    let original = app.settings.thumb_show_resume_meter;
    app.pref_state
        .as_mut()
        .unwrap()
        .settings
        .thumb_show_resume_meter = !original;
    let mut harness = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(1500.0, 1000.0))
        .build_ui_state(
            move |ui, app: &mut AppTestEnvForTest| {
                app.update_ime_state(ui.ctx());
                app.show_preferences_dialog(ui.ctx());
                draw(app, ui.ctx());
            },
            app,
        );
    harness.run_steps(8);
    assert_eq!(
        harness
            .get_by_label("  OK  ")
            .accesskit_node()
            .is_disabled(),
        blocking,
    );
    assert!(
        harness
            .ctx
            .memory(|memory| memory.top_modal_layer().is_none())
    );
    if !blocking {
        press(&mut harness, draw, egui::Key::Escape);
        assert!(harness.state().show_preferences_discard_confirm);
        return;
    }
    press(&mut harness, draw, egui::Key::Enter);
    assert!(active(harness.state()));
    assert!(harness.state().show_preferences);
    assert_eq!(
        serde_json::to_value(harness.state().settings.preferences_snapshot()).unwrap(),
        live,
    );
    press(&mut harness, draw, egui::Key::Escape);
    assert!(!active(harness.state()));
    assert!(harness.state().show_preferences);
    assert!(!harness.state().show_preferences_discard_confirm);
    assert_eq!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .thumb_show_resume_meter,
        !original,
    );
    press(&mut harness, draw, egui::Key::Escape);
    assert!(harness.state().show_preferences_discard_confirm);
}

fn press(
    harness: &mut egui_kittest::Harness<'_, AppTestEnvForTest>,
    draw: fn(&mut App, &egui::Context),
    key: egui::Key,
) {
    let ctx = harness.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(ctx.content_rect()),
        events: vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let _ = ctx
        .run_pass(input, |ctx| {
            harness.state_mut().update_ime_state(ctx);
            harness.state_mut().show_preferences_dialog(ctx);
            draw(harness.state_mut(), ctx);
        })
        .drop_without_applying_deltas();
}
