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
    // These confirmations retain their button/title-bar cancellation contract.
    // Escape is excluded from the parent without adding a child key action.
    press(&mut harness, draw, egui::Key::Escape);
    assert!(active(harness.state()));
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
    assert!(active(harness.state()));
    assert!(harness.state().show_preferences);
    assert!(!harness.state().show_preferences_discard_confirm);
    assert_eq!(
        serde_json::to_value(harness.state().settings.preferences_snapshot()).unwrap(),
        live,
    );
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

#[test]
fn queued_trt_install_during_uninstall_does_not_block_preferences_close() {
    use crate::ai::tensorrt_installer::InstallOperation;
    use crate::ui_dialogs::modal_backdrop::test_support::click_at;

    for title_close in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        let permit = app
            .ai_runtime_init
            .trt_worker_lifecycle()
            .begin_pack_uninstall()
            .unwrap();
        app.show_preferences = true;
        app.ensure_preferences_state_for_test();
        app.pref_state.as_mut().unwrap().trt_install_requested = Some(InstallOperation::Install);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .with_size(egui::vec2(1500.0, 1000.0))
            .build_ui_state(
                |ui, app: &mut AppTestEnvForTest| {
                    app.update_ime_state(ui.ctx());
                    app.show_preferences_dialog(ui.ctx());
                },
                app,
            );
        harness.run_steps(8);
        assert!(harness.state().trt_install_state.is_none());
        assert_eq!(
            harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .trt_install_requested,
            Some(InstallOperation::Install),
        );
        assert!(
            !harness
                .state()
                .preferences_child_blocks_parent(&harness.ctx)
        );
        assert!(
            !harness
                .get_by_label("  OK  ")
                .accesskit_node()
                .is_disabled()
        );
        let close = harness.get_by_label("Close window");
        assert!(!close.accesskit_node().is_disabled());
        if title_close {
            let pos = close.rect().center();
            click_at(&mut harness, pos);
        } else {
            press(&mut harness, |_, _| {}, egui::Key::Escape);
        }
        assert!(!harness.state().show_preferences);
        assert!(harness.state().pref_state.is_none());
        assert!(harness.state().trt_install_state.is_none());
        permit.complete();
    }
}

#[test]
fn dirty_preferences_close_cancels_queued_trt_install_before_discard_confirmation() {
    use crate::ai::tensorrt_installer::InstallOperation;
    use crate::ui_dialogs::modal_backdrop::test_support::click_at;

    let mut app = crate::app::setup_app_for_test();
    let permit = app
        .ai_runtime_init
        .trt_worker_lifecycle()
        .begin_pack_uninstall()
        .unwrap();
    app.show_preferences = true;
    app.ensure_preferences_state_for_test();
    let live = serde_json::to_value(app.settings.preferences_snapshot()).unwrap();
    let original = app.settings.thumb_show_resume_meter;
    let state = app.pref_state.as_mut().unwrap();
    state.settings.thumb_show_resume_meter = !original;
    state.trt_install_requested = Some(InstallOperation::Install);
    let draft = serde_json::to_value(state.settings.preferences_snapshot()).unwrap();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(1500.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut AppTestEnvForTest| {
                app.update_ime_state(ui.ctx());
                app.show_preferences_dialog(ui.ctx());
            },
            app,
        );
    harness.run_steps(8);
    assert_eq!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .trt_install_requested,
        Some(InstallOperation::Install),
    );
    assert!(harness.state().trt_install_state.is_none());

    let assert_preserved = |app: &App, discard_open: bool| {
        assert!(app.show_preferences);
        assert_eq!(app.show_preferences_discard_confirm, discard_open);
        assert!(app.trt_install_state.is_none());
        let state = app.pref_state.as_ref().unwrap();
        assert!(state.trt_install_requested.is_none());
        assert_eq!(
            serde_json::to_value(state.settings.preferences_snapshot()).unwrap(),
            draft,
        );
        assert_eq!(
            serde_json::to_value(app.settings.preferences_snapshot()).unwrap(),
            live,
        );
    };
    press(&mut harness, |_, _| {}, egui::Key::Escape);
    assert_preserved(harness.state(), true);

    permit.complete();
    let ctx = harness.ctx.clone();
    let _ = ctx
        .run_pass(egui::RawInput::default(), |ctx| {
            harness.state_mut().update_ime_state(ctx);
            harness.state_mut().show_preferences_dialog(ctx);
        })
        .drop_without_applying_deltas();
    assert_preserved(harness.state(), true);

    harness.run_steps(8);
    let pos = harness.get_by_label("編集に戻る").rect().center();
    click_at(&mut harness, pos);
    assert_preserved(harness.state(), false);
    harness.run_steps(2);
    assert_preserved(harness.state(), false);
    assert!(
        !harness
            .get_by_label("  OK  ")
            .accesskit_node()
            .is_disabled()
    );
}

/// A model download closes Preferences itself. When the same pass also asked to
/// close a dirty draft, its confirmation must not outlive the window.
#[test]
fn download_closing_preferences_with_escape_leaves_no_invisible_discard_confirmation() {
    let mut app = crate::app::setup_app_for_test();
    app.show_preferences = true;
    app.ensure_preferences_state_for_test();
    let original = app.settings.thumb_show_resume_meter;
    let state = app.pref_state.as_mut().unwrap();
    state.settings.thumb_show_resume_meter = !original;
    let mut harness = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(1500.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut AppTestEnvForTest| {
                app.update_ime_state(ui.ctx());
                app.show_preferences_dialog(ui.ctx());
            },
            app,
        );
    harness.run_steps(4);
    // The request as the page button leaves it, handled after the parent's Escape.
    harness
        .state_mut()
        .pref_state
        .as_mut()
        .unwrap()
        .depth_download_requested = true;
    press(&mut harness, |_, _| {}, egui::Key::Escape);
    assert!(!harness.state().show_preferences);
    harness.run_steps(2);
    assert!(!harness.state().show_preferences_discard_confirm);
    assert_ne!(
        harness.state().modal_dialog_block_reason(),
        Some("preferences_discard_confirm")
    );
}
