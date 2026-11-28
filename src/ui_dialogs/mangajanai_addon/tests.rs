use super::*;
use crate::ai::upscale_selection::AiResultInfo;
use crate::keymap::{KeyAction, KeyContext, KeyTrigger, Keymap};
use egui_kittest::kittest::{NodeT, Queryable};

fn app() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    app.settings.ai_feature_mode = AiFeatureMode::HighQuality;
    app.settings.global_preset = Default::default();
    app.adjustment_page_params.clear();
    let path = app.tmp.path().join("manga-test-page.png");
    app.items = vec![crate::grid_item::GridItem::Image(path)];
    app.fullscreen_idx = Some(0);
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
    app
}
fn key(app: &mut App, ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1093.0, 614.0),
        )),
        events: vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
        ],
        ..Default::default()
    };
    ctx.run_ui(input, |ui| {
        let ctx = ui.ctx();
        crate::keyboard_input::cache_keyboard_owner(
            ctx,
            crate::keyboard_input::KeyboardOwner::ApplicationShortcut {
                scope: crate::keyboard_input::ShortcutScope::new(
                    ctx.viewport_id(),
                    crate::keyboard_input::ShortcutSurface::Fullscreen,
                ),
            },
        );
        app.handle_fs_key_input(ctx, 0, false);
    })
    .drop_without_applying_deltas();
    ctx.run_ui(
        egui::RawInput {
            events: vec![
                egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers,
                },
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ],
            ..Default::default()
        },
        |_| {},
    )
    .drop_without_applying_deltas();
}

#[test]
fn mangajanai_remapped_key_actions_cycle_scope_scale_and_reset_both_fields() {
    let _input = crate::key_input::lock_test_input();
    let mut app = app();
    let ctx = egui::Context::default();
    app.keymap = Keymap::from_ini_str(
        "[FsImage]\nFsMangaScopeCycle = F13\nFsMangaScaleCycle = F14\nFsAiModelReset = F15\n",
    );
    for (keycode, expected) in [
        (egui::Key::F14, None),
        (egui::Key::F13, Some("mono:auto")),
        (egui::Key::F14, Some("mono:2x")),
        (egui::Key::F14, Some("mono:4x")),
        (egui::Key::F14, Some("mono:auto")),
        (egui::Key::F13, Some("all:auto")),
        (egui::Key::F13, None),
    ] {
        key(&mut app, &ctx, keycode, egui::Modifiers::NONE);
        assert_eq!(app.effective_params(0).manga_upscale.as_deref(), expected);
    }
    app.settings.global_preset.manga_upscale = Some("all:4x".into());
    // The ordinary model is already None: resetting must still clear the overlay.
    key(&mut app, &ctx, egui::Key::F15, egui::Modifiers::NONE);
    assert_eq!(app.effective_params(0).manga_upscale, None);
    app.settings.global_preset.upscale_model = Some("auto".into());
    app.settings.global_preset.manga_upscale = Some("mono:2x".into());
    key(&mut app, &ctx, egui::Key::F15, egui::Modifiers::NONE);
    assert_eq!(app.effective_params(0).upscale_model, None);
    assert_eq!(app.effective_params(0).manga_upscale, None);
    for action in [KeyAction::FsMangaScopeCycle, KeyAction::FsMangaScaleCycle] {
        assert!(KeyAction::all().contains(&action));
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert!(Keymap::default().first_chord_label(action).is_none());
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
    }
}

#[test]
fn mangajanai_reset_and_cycle_keep_restricted_mode_values() {
    let _input = crate::key_input::lock_test_input();
    let mut app = app();
    let ctx = egui::Context::default();
    app.keymap = Keymap::from_ini_str(
        "[FsImage]\nFsMangaScopeCycle = F13\nFsMangaScaleCycle = F14\nFsAiModelReset = F15\n",
    );
    for mode in [AiFeatureMode::Light, AiFeatureMode::Disabled] {
        for base in [
            None,
            Some("auto"),
            Some("realesr_general_v3"),
            Some("realcugan_4x"),
        ] {
            app.settings.ai_feature_mode = mode;
            app.settings.global_preset.upscale_model = base.map(str::to_owned);
            app.settings.global_preset.manga_upscale = Some("all:4x".into());
            let before = app.effective_params(0).clone();
            for code in [egui::Key::F13, egui::Key::F14] {
                key(&mut app, &ctx, code, egui::Modifiers::NONE);
                assert_eq!(app.effective_params(0), &before);
            }
            key(&mut app, &ctx, egui::Key::F15, egui::Modifiers::NONE);
            let allowed = mode == AiFeatureMode::Light
                && crate::adjustment::upscale_menu_items_for_mode(mode)
                    .iter()
                    .any(|(_, v)| *v == base);
            assert_eq!(
                app.effective_params(0).upscale_model.as_deref(),
                if allowed { None } else { base }
            );
            assert_eq!(
                app.effective_params(0).manga_upscale.as_deref(),
                Some("all:4x")
            );
        }
    }
}

#[test]
fn mangajanai_ordinary_u_cycles_do_not_change_overlay() {
    let _input = crate::key_input::lock_test_input();
    let mut app = app();
    let ctx = egui::Context::default();
    app.settings.global_preset.manga_upscale = Some("all:4x".into());
    let items = crate::adjustment::upscale_menu_items();
    for (_, expected) in items.iter().skip(1).chain(items.iter().take(1)) {
        key(&mut app, &ctx, egui::Key::U, egui::Modifiers::NONE);
        assert_eq!(app.effective_params(0).upscale_model.as_deref(), *expected);
        assert_eq!(
            app.effective_params(0).manga_upscale.as_deref(),
            Some("all:4x")
        );
    }
    key(&mut app, &ctx, egui::Key::U, egui::Modifiers::SHIFT);
    assert_eq!(
        app.effective_params(0).upscale_model.as_deref(),
        items.last().unwrap().1
    );
}

#[test]
fn mangajanai_missing_admission_and_install_completion_do_not_apply_first_operation() {
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = app();
    app.keymap = Keymap::from_ini_str("[FsImage]\nFsMangaScopeCycle = F13\n");
    app.mangajanai_addon
        .set_state_for_test(InstallationState::Missing);
    key(&mut app, &ctx, egui::Key::F13, egui::Modifiers::NONE);
    assert!(app.mangajanai_setup.modal_open());
    assert_eq!(app.effective_params(0).manga_upscale, None);
    app.mangajanai_setup.close();
    assert_eq!(app.mangajanai_setup.dialog_owner_context(), None);
    let value = Some(MangaOverlay {
        scope: MangaScope::All,
        scale: MangaScale::X4,
    });
    app.apply_manga_selection(&ctx, 0, value);
    assert_eq!(app.effective_params(0).manga_upscale, None);
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(2).state);
    app.manga_setup_event(AddonEvent::Installed {
        model_id: crate::mangajanai_addon::MODEL_ID.into(),
    });
    assert!(matches!(
        app.mangajanai_setup.dialog.as_ref().unwrap().phase,
        Phase::Done
    ));
    assert!(!app.mangajanai_setup.modal_open());
    assert_eq!(app.effective_params(0).manga_upscale, None);
    app.mangajanai_setup.close();
    app.apply_manga_selection(&ctx, 0, value);
    assert_eq!(
        app.effective_params(0).manga_upscale.as_deref(),
        Some("all:4x")
    );
}

#[test]
fn mangajanai_panel_controls_use_admission_and_hide_unused_scale() {
    let mut app = app();
    app.mangajanai_addon
        .set_state_for_test(InstallationState::Missing);
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(360.0, 400.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                let ctx = ui.ctx().clone();
                let value = app.effective_params(0).manga_overlay();
                if let Some(request) = crate::ui_mangajanai::draw_controls(
                    ui,
                    value,
                    app.settings.ai_feature_mode,
                    None,
                ) {
                    app.apply_manga_selection(&ctx, 0, request);
                }
            },
            app,
        );
    harness.run();
    assert!(harness.query_by_label("倍率:").is_none());
    harness
        .get_by_label("モノクロのページだけ")
        .click_accesskit();
    harness.run();
    assert_eq!(harness.state().effective_params(0).manga_upscale, None);
    assert!(harness.state().mangajanai_setup.modal_open());
    harness.state_mut().mangajanai_setup.close();
    harness
        .state_mut()
        .mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(2).state);
    harness
        .get_by_label("モノクロのページだけ")
        .click_accesskit();
    harness.run();
    assert_eq!(
        harness.state().effective_params(0).manga_upscale.as_deref(),
        Some("mono:auto")
    );
    harness.get_by_label("4 倍").click_accesskit();
    harness.run();
    assert_eq!(
        harness.state().effective_params(0).manga_upscale.as_deref(),
        Some("mono:4x")
    );
    harness
        .get_by_label("すべてのページ (カラーも白黒になる)")
        .click_accesskit();
    harness.run();
    assert_eq!(
        harness.state().effective_params(0).manga_upscale.as_deref(),
        Some("all:4x")
    );
    harness.get_by_label("使わない").click_accesskit();
    harness.run();
    assert_eq!(harness.state().effective_params(0).manga_upscale, None);
    assert!(harness.query_by_label("倍率:").is_none());
}

#[test]
fn mangajanai_modal_phases_and_close_release_owner() {
    let mut app = app();
    let ctx = egui::Context::default();
    app.mangajanai_addon
        .set_state_for_test(InstallationState::Missing);
    let main = app.edit_request_owner_context();
    app.request_mangajanai_setup(&ctx, Some(main));
    for phase in [
        Phase::Checking,
        Phase::Confirm { bytes: 17 },
        Phase::ReaddConfirm,
        Phase::RemoveConfirm,
    ] {
        app.mangajanai_setup.phase(phase);
        assert!(app.common_modal_dialog_open());
    }
    for phase in [
        Phase::Running,
        Phase::Done,
        Phase::Cancelled,
        Phase::Error("error".into()),
    ] {
        app.mangajanai_setup.phase(phase);
        assert!(!app.mangajanai_setup.modal_open());
    }
    app.mangajanai_setup.close();
    assert_eq!(app.mangajanai_setup.dialog_owner_context(), None);
}

#[test]
fn mangajanai_dialog_close_handler_clears_the_opening_owner() {
    let mut app = app();
    let ctx = egui::Context::default();
    app.mangajanai_addon
        .set_state_for_test(InstallationState::Missing);
    let owner = app.edit_request_owner_context();
    app.request_mangajanai_setup(&ctx, Some(owner));
    app.mangajanai_setup.confirm_for_test();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                app.show_mangajanai_addon_dialog(ui.ctx())
            },
            app,
        );
    harness.run_steps(5);
    assert_eq!(
        harness.state().mangajanai_setup.dialog_owner_context(),
        Some(owner)
    );
    harness.get_by_label("今はしない").click();
    harness.run_steps(2);
    assert_eq!(
        harness.state().mangajanai_setup.dialog_owner_context(),
        None
    );
    assert!(!harness.state().mangajanai_setup.modal_open());
    assert_eq!(harness.state().effective_params(0).manga_upscale, None);
}

#[test]
fn mangajanai_download_dialog_actions_at_small_sizes() {
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
        for (label, expected) in [
            ("ダウンロード", Action::Download),
            ("今はしない", Action::Close),
            ("Close window", Action::Close),
        ] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    |ui, last| {
                        let action = draw_dialog(
                            ui.ctx(),
                            &Phase::Confirm { bytes: 475_266_838 },
                            &InstallProgress::Idle,
                            AddonOperation::None,
                            Path::new("C:/disposable/addons/mangajanai"),
                        );
                        if action != Action::None {
                            *last = action;
                        }
                    },
                    Action::None,
                );
            harness.run_steps(5);
            let button = harness.get_by_label(label);
            assert!(harness.ctx.content_rect().contains_rect(button.rect()));
            button.click();
            harness.run_steps(2);
            assert_eq!(*harness.state(), expected);
        }
    }
}

#[test]
fn mangajanai_actual_result_notes_and_toast_follow_completed_result() {
    let mut app = app();
    let ctx = egui::Context::default();
    let info = AiResultInfo {
        upscale_model: None,
        manga_unavailable: Some(crate::ai::upscale_selection::MangaUnavailable::NotInstalled),
    };
    let state = crate::app::DisplayedFinalAiState::Applied {
        width: 10,
        height: 20,
        stages: crate::app::FinalAiStages {
            info,
            upscale: false,
            denoise: false,
        },
    };
    app.notify_displayed_manga_note(&ctx, 0, state);
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .unwrap()
            .0
            .contains("拡大していません")
    );
    app.fs_feedback_toast = None;
    app.notify_displayed_manga_note(&ctx, 0, state);
    assert!(app.fs_feedback_toast.is_none());
}

#[test]
fn mangajanai_readd_uses_existing_pack_confirmation_without_fetching_index() {
    let mut app = app();
    let ctx = egui::Context::default();
    app.mangajanai_addon
        .set_state_for_test(InstallationState::RemovalPending);
    app.request_mangajanai_setup(&ctx, None);
    app.poll_manga_setup(&ctx);
    assert!(matches!(
        app.mangajanai_setup.dialog.as_ref().unwrap().phase,
        Phase::ReaddConfirm
    ));
    assert_eq!(app.mangajanai_addon.operation(), AddonOperation::None);
    assert!(!app.mangajanai_addon.is_busy());
    assert_eq!(app.effective_params(0).manga_upscale, None);
}

#[test]
fn mangajanai_panel_restricted_controls_and_installed_preferences() {
    for mode in [AiFeatureMode::Light, AiFeatureMode::Disabled] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(292.0, 460.0))
            .build_ui(|ui| {
                let value = MangaOverlay::parse("all:4x");
                assert_eq!(
                    crate::ui_mangajanai::draw_controls(ui, value, mode, None),
                    None
                );
            });
        harness.run();
        for label in [
            "使わない",
            "モノクロのページだけ",
            "すべてのページ (カラーも白黒になる)",
            "自動",
            "2 倍",
            "4 倍",
        ] {
            assert!(harness.get_by_label(label).accesskit_node().is_disabled());
        }
    }
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(680.0, 580.0))
        .build_ui(|ui| {
            let _ = draw_preferences(
                ui,
                &PreferencesView {
                    status: "導入済みです".into(),
                    installed: true,
                    can_remove: true,
                    ..Default::default()
                },
            );
        });
    harness.run();
    assert!(harness.query_by_label("ダウンロード").is_none());
    assert!(!harness.get_by_label("削除").accesskit_node().is_disabled());
}

#[test]
fn mangajanai_preferences_requests_open_confirmation_without_applying_a_selection() {
    let mut app = app();
    let ctx = egui::Context::default();
    let before = app.effective_params(0).clone();
    app.mangajanai_addon
        .set_state_for_test(InstallationState::Missing);
    app.open_preferences_page(super::super::preferences::PreferencesPage::MangaAddon);
    app.ensure_preferences_state_for_test();
    app.pref_state.as_mut().unwrap().manga_download_requested = true;
    app.process_manga_preferences_requests(&ctx);
    assert!(!app.show_preferences);
    assert!(app.mangajanai_setup.modal_open());
    assert_eq!(app.mangajanai_setup.dialog_owner_context(), None);
    assert_eq!(app.effective_params(0), &before);
    app.mangajanai_setup.close();
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(3).state);
    app.open_preferences_page(super::super::preferences::PreferencesPage::MangaAddon);
    app.ensure_preferences_state_for_test();
    app.pref_state.as_mut().unwrap().manga_remove_requested = true;
    app.process_manga_preferences_requests(&ctx);
    assert!(matches!(
        app.mangajanai_setup.dialog.as_ref().unwrap().phase,
        Phase::RemoveConfirm
    ));
    assert!(matches!(
        app.mangajanai_addon.snapshot().state,
        InstallationState::Installed(_)
    ));
    assert_eq!(app.effective_params(0), &before);
}

#[test]
fn mangajanai_preferences_licence_text_keeps_scrollbar_gutter() {
    fn check_text(shape: &egui::Shape, right: f32, count: &mut usize) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    check_text(shape, right, count);
                }
            }
            egui::Shape::Text(text)
                if text.galley.job.text.contains("ライセンス")
                    || text.galley.job.text.contains("保証") =>
            {
                *count += 1;
                assert!(
                    text.pos.x + text.galley.size().x <= right + 1.0,
                    "licence text overlaps scrollbar gutter: {}",
                    text.galley.job.text
                );
            }
            _ => {}
        }
    }
    for width in [400.0, 680.0] {
        for floating in [false, true] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut right = 0.0;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ui.spacing_mut().scroll.floating = floating;
                    ui.spacing_mut().scroll.floating_allocated_width = 0.0;
                    let scroll = ui.spacing().scroll;
                    right = ui.available_rect_before_wrap().right()
                        - if floating {
                            scroll.bar_inner_margin + scroll.bar_width
                        } else {
                            0.0
                        };
                    draw_preferences_snapshot_fixture(ui);
                },
            );
            let mut count = 0;
            for shape in &output.shapes {
                check_text(&shape.shape, right, &mut count);
            }
            assert_eq!(count, 3);
            output.drop_without_applying_deltas();
        }
    }
}
