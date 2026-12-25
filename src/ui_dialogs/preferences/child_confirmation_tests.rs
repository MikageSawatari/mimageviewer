use super::*;
use crate::app::{App, AppTestEnvForTest};
use crate::ui_dialogs::modal_backdrop::test_support::{assert_opaque, click_at, window_layer};
use egui_kittest::kittest::{NodeT, Queryable};

type Harness = egui_kittest::Harness<'static, AppTestEnvForTest>;

fn draw(app: &mut App, ctx: &egui::Context, operation: bool) {
    app.update_ime_state(ctx);
    if operation {
        app.show_operation_customize_dialog(ctx);
    } else {
        app.show_preferences_dialog(ctx);
    }
}

fn harness(operation: bool) -> Harness {
    let mut app = crate::app::setup_app_for_test();
    if operation {
        app.show_operation_customize = true;
    } else {
        app.open_preferences_page(PreferencesPage::Startup);
    }
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1800.0, 1100.0))
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .build_ui_state(move |ui, app| draw(app, ui.ctx(), operation), app);
    h.run_steps(12);
    if operation {
        let original = h.state().settings.fullscreen_primary_click;
        let state = h.state_mut().operation_customize_state.as_mut().unwrap();
        state.settings.fullscreen_primary_click =
            if original == crate::settings::FullscreenPrimaryClickMode::PageTurn {
                crate::settings::FullscreenPrimaryClickMode::DoubleClickClose
            } else {
                crate::settings::FullscreenPrimaryClickMode::PageTurn
            };
    } else {
        let original = h.state().settings.thumb_show_resume_meter;
        h.state_mut()
            .pref_state
            .as_mut()
            .unwrap()
            .settings
            .thumb_show_resume_meter = !original;
    }
    h.run_steps(3);
    h
}

// Inspect immediately after each raw key pass, without settling away a leak.
fn press(h: &mut Harness, operation: bool, key: egui::Key) {
    let ctx = h.ctx.clone();
    let _ = ctx
        .run_pass(
            egui::RawInput {
                screen_rect: Some(ctx.content_rect()),
                events: vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| draw(h.state_mut(), ctx, operation),
        )
        .drop_without_applying_deltas();
}

fn set_child(app: &mut App, variant: usize) {
    let s = app.pref_state.as_mut().unwrap();
    match variant {
        0 => s.trt_cache_delete_confirm_open = true,
        1 => s.editing_addon_delete_confirm_open = true,
        2 => s.audio_normalize_clear_confirm_open = true,
        3 => s.favorite_view_state_clear_confirm_open = true,
        _ => unreachable!(),
    }
}

fn child_open(app: &App, variant: usize) -> bool {
    let s = app.pref_state.as_ref().unwrap();
    match variant {
        0 => s.trt_cache_delete_confirm_open,
        1 => s.editing_addon_delete_confirm_open,
        2 => s.audio_normalize_clear_confirm_open,
        3 => s.favorite_view_state_clear_confirm_open,
        _ => unreachable!(),
    }
}

fn assert_dirty(app: &App, operation: bool) {
    if operation {
        assert!(app.show_operation_customize);
        assert_ne!(
            app.operation_customize_state
                .as_ref()
                .unwrap()
                .settings
                .fullscreen_primary_click,
            app.settings.fullscreen_primary_click,
        );
    } else {
        assert!(app.show_preferences);
        assert_ne!(
            app.pref_state
                .as_ref()
                .unwrap()
                .settings
                .thumb_show_resume_meter,
            app.settings.thumb_show_resume_meter,
        );
    }
}

fn discard_open(app: &App, operation: bool) -> bool {
    if operation {
        app.show_operation_customize_discard_confirm
    } else {
        app.show_preferences_discard_confirm
    }
}

fn reopen_child(h: &mut Harness, operation: bool, page: Option<usize>) {
    if let Some(variant) = page {
        set_child(h.state_mut(), variant);
    } else if operation {
        h.state_mut().show_operation_customize_discard_confirm = true;
    } else {
        h.state_mut().show_preferences_discard_confirm = true;
    }
    h.run_steps(12);
}

fn assert_blocked_and_click_parent(h: &mut Harness, operation: bool, page: Option<usize>) {
    assert!(h.get_by_label("  OK  ").accesskit_node().is_disabled());
    let layer = if operation {
        egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("operation_customize_dialog_v2"),
        )
    } else {
        window_layer("環境設定")
    };
    assert_opaque(h, layer);
    let pos = h.get_by_label("  OK  ").rect().center();
    click_at(h, pos);
    assert_dirty(h.state(), operation);
    // An ordinary Modal may dismiss on its backdrop; the parent must still
    // neither apply nor close. Reopen it before testing another parent target.
    reopen_child(h, operation, page);
    let pos = h
        .get_all_by_label("Close window")
        .find(|n| n.accesskit_node().is_disabled())
        .expect("parent title close must be disabled")
        .rect()
        .center();
    click_at(h, pos);
    assert_dirty(h.state(), operation);
    reopen_child(h, operation, page);
}

#[test]
fn preferences_page_confirmations_block_parent_and_escape_preserves_dirty_draft() {
    for variant in 0..4 {
        let mut h = harness(false);
        let live = serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap();
        set_child(h.state_mut(), variant);
        h.run_steps(12);
        assert!(h.state().preferences_child_blocks_parent(&h.ctx));
        assert_blocked_and_click_parent(&mut h, false, Some(variant));
        assert!(child_open(h.state(), variant));
        press(&mut h, false, egui::Key::Enter);
        assert!(child_open(h.state(), variant));
        assert_dirty(h.state(), false);
        assert_eq!(
            serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap(),
            live,
        );
        press(&mut h, false, egui::Key::Escape);
        assert!(!child_open(h.state(), variant));
        assert!(!h.state().show_preferences_discard_confirm);
        assert_dirty(h.state(), false);
        // The next distinct Escape belongs to the restored parent immediately.
        press(&mut h, false, egui::Key::Escape);
        assert!(h.state().show_preferences_discard_confirm);
        assert_dirty(h.state(), false);
    }
}

#[test]
fn preferences_discard_children_restore_title_close_and_ok_without_applying() {
    for operation in [false, true] {
        let mut h = harness(operation);
        let live = serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap();
        if operation {
            h.state_mut().show_operation_customize_discard_confirm = true;
        } else {
            h.state_mut().show_preferences_discard_confirm = true;
        }
        h.run_steps(12);
        assert_blocked_and_click_parent(&mut h, operation, None);
        press(&mut h, operation, egui::Key::Enter);
        assert!(discard_open(h.state(), operation));
        assert_dirty(h.state(), operation);
        press(&mut h, operation, egui::Key::Escape);
        assert!(!discard_open(h.state(), operation));
        assert_dirty(h.state(), operation);
        assert_eq!(
            serde_json::to_value(h.state().settings.preferences_snapshot()).unwrap(),
            live,
        );
        h.run_steps(12);
        assert!(!h.get_by_label("  OK  ").accesskit_node().is_disabled());
        let close = h.get_by_label("Close window");
        assert!(!close.accesskit_node().is_disabled());
        let pos = close.rect().center();
        click_at(&mut h, pos);
        assert!(discard_open(h.state(), operation));
        assert_dirty(h.state(), operation);
        h.run_steps(12);
        press(&mut h, operation, egui::Key::Escape);
        assert!(!discard_open(h.state(), operation));
        if operation {
            // Operation customization has no parent Escape-close operation.
            // Escape only dismisses its discard child; Cancel requests it again.
            press(&mut h, true, egui::Key::Escape);
            assert!(!discard_open(h.state(), true));
            assert_dirty(h.state(), true);
            h.run_steps(12);
            let cancel = h.get_by_label("キャンセル").rect().center();
            click_at(&mut h, cancel);
        } else {
            press(&mut h, false, egui::Key::Escape);
        }
        assert!(discard_open(h.state(), operation));
        assert_dirty(h.state(), operation);
        h.run_steps(12);
        press(&mut h, operation, egui::Key::Escape);
        h.run_steps(12);
        let expected = if operation {
            serde_json::to_value(
                h.state()
                    .operation_customize_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .fullscreen_primary_click,
            )
            .unwrap()
        } else {
            serde_json::to_value(
                h.state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .thumb_show_resume_meter,
            )
            .unwrap()
        };
        let ok = h.get_by_label("  OK  ").rect().center();
        click_at(&mut h, ok);
        let actual = if operation {
            assert!(!h.state().show_operation_customize);
            serde_json::to_value(h.state().settings.fullscreen_primary_click).unwrap()
        } else {
            assert!(!h.state().show_preferences);
            serde_json::to_value(h.state().settings.thumb_show_resume_meter).unwrap()
        };
        assert_eq!(
            actual, expected,
            "restored OK must apply the preserved draft",
        );
    }
}

#[test]
fn preferences_stacked_page_confirmations_escape_only_closes_top_child() {
    let mut h = harness(false);
    set_child(h.state_mut(), 0);
    set_child(h.state_mut(), 2);
    h.run_steps(12);
    press(&mut h, false, egui::Key::Escape);
    assert!(child_open(h.state(), 0));
    assert!(!child_open(h.state(), 2));
    assert!(!h.state().show_preferences_discard_confirm);
    assert_dirty(h.state(), false);
}

#[test]
fn preferences_child_combo_popup_survives_later_blocking_passes() {
    let mut h = harness(false);
    set_child(h.state_mut(), 0);
    h.run_steps(12);
    // The actual confirmation has no combo: add a synthetic child on the same
    // Context to detect the parent closing child popups on every blocking pass.
    let popup = |ctx: &egui::Context| {
        let window_id = egui::Id::unique("synthetic_child_combo_window");
        let modal = crate::ui_dialogs::modal_backdrop::ModalWindow::new(window_id);
        modal.show_backdrop(ctx, window_id.with("backdrop"));
        modal
            .window("子の選択欄テスト")
            .default_pos(egui::pos2(1200.0, 40.0))
            .show(ctx, |ui| {
                egui::ComboBox::from_id_salt("confirmation_child_combo")
                    .selected_text("選択肢")
                    .show_ui(ui, |ui| {
                        ui.label("子の選択肢");
                    })
                    .response
                    .id
                    .with("popup")
            })
            .unwrap()
            .inner
            .unwrap()
    };
    let ctx = h.ctx.clone();
    let mut id = None;
    for _ in 0..4 {
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                draw(h.state_mut(), ctx, false);
                id = Some(popup(ctx));
            })
            .drop_without_applying_deltas();
    }
    let id = id.unwrap();
    egui::Popup::open_id(&ctx, id);
    for _ in 0..6 {
        let _ = ctx
            .run_pass(egui::RawInput::default(), |ctx| {
                draw(h.state_mut(), ctx, false);
                popup(ctx);
            })
            .drop_without_applying_deltas();
        assert!(egui::Popup::is_id_open(&ctx, id));
        assert!(ctx.memory(|m| m.allows_interaction(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("synthetic_child_combo_window"),
        ))));
        assert!(child_open(h.state(), 0));
    }
}

mod gpu_tests {
    use super::*;

    #[test]
    fn preferences_page_confirmation_backdrops_light() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (variant, name) in [
            (0, "preferences_trt_delete_confirmation_light"),
            (3, "preferences_favorite_clear_confirmation_light"),
        ] {
            let mut h = harness(false);
            crate::os_theme::apply_resolved(&h.ctx, crate::os_theme::ResolvedTheme::Light);
            set_child(h.state_mut(), variant);
            h.run_steps(12);
            h.snapshot(name);
            snapshots.extend(h.take_snapshot_results());
        }
    }
}

#[test]
fn operation_customize_always_reopens_on_the_first_tab() {
    for (tab, close) in [
        (OperationCustomizeTab::Input, "  OK  "),
        (OperationCustomizeTab::Settings, "  OK  "),
        (OperationCustomizeTab::Input, "破棄して閉じる"),
        (OperationCustomizeTab::Settings, "破棄して閉じる"),
    ] {
        let mut h = harness(true);
        let label = tab.label();
        h.get_by_label(label).click();
        h.run_steps(3);
        let current = |h: &Harness| {
            h.state()
                .operation_customize_state
                .as_ref()
                .unwrap()
                .operation_tab
        };
        assert_eq!(current(&h), tab);
        if close == "破棄して閉じる" {
            let state = h.state_mut().operation_customize_state.as_mut().unwrap();
            state.settings.gamepad_enabled = !state.settings.gamepad_enabled;
            press(&mut h, true, egui::Key::Escape);
            h.run_steps(12);
        }
        h.get_by_label(close).click();
        h.run_steps(12);
        assert!(!h.state().show_operation_customize, "{label}: {close}");
        assert!(h.state().operation_customize_state.is_none());
        h.state_mut().show_operation_customize = true;
        h.run_steps(12);
        assert_eq!(current(&h), OperationCustomizeTab::Commands);
    }
}
