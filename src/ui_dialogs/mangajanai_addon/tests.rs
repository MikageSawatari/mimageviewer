use super::*;
use crate::ai::upscale_selection::AiResultInfo;
use crate::keymap::{KeyAction, KeyContext, KeyTrigger, Keymap};
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn mangajanai_trt_preferences_download_requires_cached_valid_pack_and_installed_models() {
    let mut app = app();
    app.mangajanai_addon
        .set_engine_state_for_test(crate::mangajanai_trt_addon::TrtEngineSnapshot::missing().state);
    let ctx = egui::Context::default();
    app.open_preferences_page(super::super::preferences::PreferencesPage::MangaAddon);
    app.ensure_preferences_state_for_test();
    for pack_valid in [false, true] {
        app.pref_state.as_mut().unwrap().trt_pack_installed = pack_valid;
        let view = app.manga_preferences_view();
        assert_eq!(view.engine.is_some(), pack_valid);
        app.pref_state
            .as_mut()
            .unwrap()
            .manga_engine_download_requested = true;
        app.process_manga_preferences_requests(&ctx);
        assert_eq!(app.mangajanai_setup.dialog.is_some(), pack_valid);
    }
    assert!(!app.show_preferences);
    let dialog = app.mangajanai_setup.dialog.as_ref().unwrap();
    assert_eq!(dialog.target, AddonKind::MangaJaNaiTrt);
    assert_eq!(dialog.owner, None);
    assert!(matches!(dialog.phase, Phase::Checking));
    app.mangajanai_setup.close();
    app.mangajanai_addon
        .set_state_for_test(InstallationState::Missing);
    app.open_preferences_page(super::super::preferences::PreferencesPage::MangaAddon);
    app.ensure_preferences_state_for_test();
    app.pref_state.as_mut().unwrap().trt_pack_installed = true;
    app.pref_state
        .as_mut()
        .unwrap()
        .manga_engine_download_requested = true;
    app.process_manga_preferences_requests(&ctx);
    assert!(app.mangajanai_setup.dialog.is_none());
}

#[test]
fn mangajanai_trt_preferences_states_do_not_change_model_snapshot() {
    use crate::mangajanai_trt_addon::TrtEngineSnapshot;
    let mut app = app();
    let model_snapshot = app.mangajanai_addon.snapshot();
    for (state, text, installed, removal) in [
        (
            TrtEngineSnapshot::missing().state,
            "未導入です",
            false,
            false,
        ),
        (
            TrtEngineSnapshot::usable_for_test(1).state,
            "導入済みです",
            true,
            false,
        ),
        (
            TrtEngineState::Unusable(TrtEngineUnavailable::VersionMismatch),
            "版が合いません",
            false,
            false,
        ),
        (
            TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending),
            "次回起動時に削除します",
            false,
            true,
        ),
    ] {
        app.mangajanai_addon.set_engine_state_for_test(state);
        app.open_preferences_page(super::super::preferences::PreferencesPage::MangaAddon);
        app.ensure_preferences_state_for_test();
        app.pref_state.as_mut().unwrap().trt_pack_installed = true;
        app.settings.ai_backend = Some("tensorrt".into());
        let view = app.manga_preferences_view().engine.unwrap();
        assert!(view.status.starts_with(text), "{}", view.status);
        assert_eq!(view.installed, installed);
        assert_eq!(view.removal_pending, removal);
        assert!(view.can_download);
        assert_eq!(app.mangajanai_addon.snapshot(), model_snapshot);
        if installed {
            app.settings.ai_backend = Some("directml".into());
            assert!(
                app.manga_preferences_view()
                    .engine
                    .unwrap()
                    .status
                    .contains("使われません")
            );
        }
    }
}

#[test]
fn mangajanai_trt_completion_changes_only_the_matching_dialog() {
    let mut app = app();
    app.mangajanai_setup.dialog = Some(Dialog {
        owner: None,
        target: AddonKind::MangaJaNaiTrt,
        phase: Phase::Confirm {
            bytes: 1_122_625_012,
        },
    });
    app.manga_setup_event(
        AddonKind::MangaJaNai,
        AddonEvent::Installed {
            model_id: crate::mangajanai_addon::MODEL_ID.into(),
        },
    );
    assert!(matches!(
        app.mangajanai_setup.dialog.as_ref().unwrap().phase,
        Phase::Confirm { .. }
    ));
    app.manga_setup_event(
        AddonKind::MangaJaNaiTrt,
        AddonEvent::Installed {
            model_id: crate::mangajanai_trt_addon::MODEL_ID.into(),
        },
    );
    assert!(matches!(
        app.mangajanai_setup.dialog.as_ref().unwrap().phase,
        Phase::Done
    ));
    assert_eq!(app.effective_params(0).manga_upscale, None);
}

#[test]
fn mangajanai_trt_remove_and_readd_confirmations_keep_models_installed() {
    let mut app = app();
    let before = app.mangajanai_addon.snapshot();
    let ctx = egui::Context::default();
    app.mangajanai_addon.set_engine_state_for_test(
        crate::mangajanai_trt_addon::TrtEngineSnapshot::usable_for_test(1).state,
    );
    app.open_preferences_page(super::super::preferences::PreferencesPage::MangaAddon);
    app.ensure_preferences_state_for_test();
    app.pref_state
        .as_mut()
        .unwrap()
        .manga_engine_remove_requested = true;
    app.process_manga_preferences_requests(&ctx);
    let dialog = app.mangajanai_setup.dialog.as_ref().unwrap();
    assert_eq!(dialog.target, AddonKind::MangaJaNaiTrt);
    assert!(matches!(dialog.phase, Phase::RemoveConfirm));
    app.mangajanai_setup.close();
    app.mangajanai_addon
        .set_engine_state_for_test(TrtEngineState::Unusable(
            TrtEngineUnavailable::RemovalPending,
        ));
    app.request_manga_engine_setup(&ctx);
    assert!(matches!(
        app.mangajanai_setup.dialog.as_ref().unwrap().phase,
        Phase::ReaddConfirm
    ));
    assert!(!app.mangajanai_addon.engine_is_busy());
    assert_eq!(app.mangajanai_addon.snapshot(), before);
}

#[test]
fn mangajanai_trt_confirm_actions_remain_visible_in_small_viewports() {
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
                        let action = draw_dialog_for_kind(
                            ui.ctx(),
                            &Phase::Confirm {
                                bytes: 1_122_625_012,
                            },
                            &InstallProgress::Idle,
                            AddonOperation::None,
                            Path::new("C:/disposable/addons/mangajanai-trt"),
                            AddonKind::MangaJaNaiTrt,
                        );
                        if action != Action::None {
                            *last = action;
                        }
                    },
                    Action::None,
                );
            harness.run_steps(6);
            assert!(
                harness
                    .ctx
                    .content_rect()
                    .contains_rect(harness.get_by_label(label).rect())
            );
            harness.get_by_label(label).click();
            harness.run_steps(2);
            assert_eq!(*harness.state(), expected);
        }
    }
}

#[test]
fn mangajanai_trt_download_snapshot_small_light() {
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui(|ui| {
            crate::os_theme::apply_resolved(ui.ctx(), crate::os_theme::ResolvedTheme::Light);
            draw_dialog_for_kind(
                ui.ctx(),
                &Phase::Confirm {
                    bytes: 1_122_625_012,
                },
                &InstallProgress::Idle,
                AddonOperation::None,
                Path::new("C:/disposable/addons/mangajanai-trt"),
                AddonKind::MangaJaNaiTrt,
            );
        });
    harness.run_steps(6);
    harness.snapshot("mangajanai_trt_download_small_light");
}

#[test]
fn mangajanai_trt_preferences_snapshot_dark() {
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(680.0, 700.0))
        .build_ui(|ui| {
            crate::os_theme::apply_resolved(ui.ctx(), crate::os_theme::ResolvedTheme::Dark);
            let _ = draw_preferences(
                ui,
                &PreferencesView {
                    status: "導入済みです".into(),
                    size: Some(475_266_838),
                    installed: true,
                    can_remove: true,
                    path: PathBuf::from("C:/disposable/addons/mangajanai"),
                    ..Default::default()
                },
            );
            let _ = draw_engine_preferences(
                ui,
                &EnginePreferencesView {
                    status: "未導入です".into(),
                    can_download: true,
                    path: PathBuf::from("C:/disposable/addons/mangajanai-trt"),
                    ..Default::default()
                },
            );
        });
    harness.run_steps(6);
    harness.snapshot("mangajanai_trt_preferences_dark");
}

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

#[test]
fn mangajanai_dialog_title_is_neutral_in_every_phase() {
    let (_tx, rx) = mpsc::channel();
    for phase in [
        Phase::Checking,
        Phase::Index {
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
        },
        Phase::Confirm { bytes: 17 },
        Phase::RemoveConfirm,
        Phase::ReaddConfirm,
        Phase::Running,
        Phase::Done,
        Phase::Cancelled,
        Phase::Error("error".into()),
    ] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |ui, phase| {
                    draw_dialog(
                        ui.ctx(),
                        phase,
                        &InstallProgress::Idle,
                        AddonOperation::None,
                        Path::new("C:/disposable/addons/mangajanai"),
                    );
                },
                phase,
            );
        harness.run_steps(3);
        assert_eq!(DIALOG_TITLE, "白黒漫画モデル");
        assert!(
            harness
                .query_by_role_and_label(egui::accesskit::Role::Window, DIALOG_TITLE)
                .is_some()
        );
        assert!(harness.query_by_label("白黒漫画モデルの追加").is_none());
    }
}

#[test]
fn mangajanai_preferences_buttons_follow_installation_state() {
    let mut app = app();
    for (state, expected, can_remove) in [
        (
            InstallationState::RemovalPending,
            Some("削除を取り消す"),
            false,
        ),
        (InstallationState::Missing, Some("ダウンロード"), false),
        (
            crate::mangajanai_addon::Snapshot::installed_for_test(1).state,
            None,
            true,
        ),
    ] {
        app.mangajanai_addon.set_state_for_test(state);
        let view = app.manga_preferences_view();
        assert_eq!(view.removal_pending, expected == Some("削除を取り消す"));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(680.0, 700.0))
            .build_ui(move |ui| {
                let _ = draw_preferences(ui, &view);
            });
        harness.run();
        for label in ["削除を取り消す", "ダウンロード"] {
            assert_eq!(
                harness.query_by_label(label).is_some(),
                expected == Some(label)
            );
        }
        assert_eq!(
            harness.get_by_label("削除").accesskit_node().is_disabled(),
            !can_remove
        );
    }
}

#[test]
fn mangajanai_pending_top_bar_label_tracks_installation_without_changing_selection() {
    use crate::app::{DisplayedFinalAiState, FinalAiEntry};
    use crate::fs_animation::FsCacheEntry;
    use crate::ui_fullscreen::FsDisplayStage;
    let mut app = app();
    let ctx = egui::Context::default();
    let pixels = Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex: ctx.load_texture(
                "manga-pending",
                pixels.clone(),
                egui::TextureOptions::LINEAR,
            ),
            pixels: pixels.clone(),
            source_dims: Some([2, 2]),
            load_seq: 1,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    app.settings.global_preset.upscale_model = Some("realcugan_4x".into());
    app.settings.global_preset.manga_upscale = Some("all:2x".into());
    let before = app.effective_params(0).clone();
    for (state, expected) in [
        (
            crate::mangajanai_addon::Snapshot::installed_for_test(1).state,
            "MangaJaNai",
        ),
        (
            InstallationState::RemovalPending,
            crate::ai::ModelKind::UpscaleRealCugan4x.display_label(),
        ),
    ] {
        app.mangajanai_addon.set_state_for_test(state);
        assert_eq!(
            app.top_bar_ai_upscale_info(0, FsDisplayStage::Final),
            Some((expected.to_owned(), DisplayedFinalAiState::Waiting))
        );
        let key = app
            .final_ai_key_for_pixels(
                app.current_edit_result_key(0),
                [2, 2],
                app.effective_params(0),
            )
            .unwrap();
        app.final_ai_cache.insert(
            key,
            FinalAiEntry {
                sana_input: None,
                info: Default::default(),
                diagnostic_metadata: None,
                canonical_dims: None,
                source_size: [2, 2],
                pixels: pixels.clone(),
                used_upscale: true,
            },
        );
        assert_eq!(
            app.top_bar_ai_upscale_info(0, FsDisplayStage::Final),
            Some((expected.to_owned(), DisplayedFinalAiState::Processing))
        );
        assert_eq!(app.effective_params(0), &before);
    }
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
    app.manga_setup_event(
        AddonKind::MangaJaNai,
        AddonEvent::Installed {
            model_id: crate::mangajanai_addon::MODEL_ID.into(),
        },
    );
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
fn mangajanai_installed_startup_first_panel_selection_applies_without_dialog() {
    let mut app = app();
    let root = app.tmp.path().join("installed-mangajanai");
    crate::mangajanai_addon::tests::installed_fixture(&root);
    app.mangajanai_addon = Box::new(crate::mangajanai_addon::MangaJaNaiAddon::new_with_roots(
        root,
        app.tmp.path().join("installed-mangajanai-trt"),
    ));
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.mangajanai_addon.is_busy() {
        app.poll_manga_setup(&ctx);
        assert!(
            std::time::Instant::now() < deadline,
            "startup did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(matches!(
        app.mangajanai_addon.snapshot().state,
        InstallationState::Installed(_)
    ));
    assert!(app.mangajanai_setup.dialog.is_none());
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(360.0, 400.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                let ctx = ui.ctx().clone();
                if let Some(request) = crate::ui_mangajanai::draw_controls(
                    ui,
                    app.effective_params(0).manga_overlay(),
                    &mut 12,
                    &mut 100,
                    &mut false,
                    &mut false,
                    app.settings.ai_feature_mode,
                    None,
                ) {
                    app.apply_manga_selection(&ctx, 0, request);
                }
            },
            app,
        );
    harness.run();
    harness
        .get_by_label("モノクロのページだけ")
        .click_accesskit();
    harness.run();
    assert_eq!(
        harness.state().effective_params(0).manga_upscale.as_deref(),
        Some("mono:auto")
    );
    assert!(harness.state().mangajanai_setup.dialog.is_none());
    assert!(!harness.state().mangajanai_addon.is_busy());
}

#[test]
fn mangajanai_selection_during_startup_keeps_preparing_dialog_path() {
    let mut app = app();
    let root = app.tmp.path().join("starting-mangajanai");
    crate::mangajanai_addon::tests::installed_fixture(&root);
    app.mangajanai_addon = Box::new(crate::mangajanai_addon::MangaJaNaiAddon::new_with_roots(
        root,
        app.tmp.path().join("starting-mangajanai-trt"),
    ));
    let ctx = egui::Context::default();
    app.apply_manga_selection(
        &ctx,
        0,
        Some(MangaOverlay {
            scope: MangaScope::Mono,
            scale: MangaScale::Auto,
        }),
    );
    assert!(app.mangajanai_setup.modal_open());
    assert_eq!(app.effective_params(0).manga_upscale, None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.mangajanai_addon.is_busy() {
        app.poll_manga_setup(&ctx);
        assert!(
            std::time::Instant::now() < deadline,
            "startup did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(matches!(
        app.mangajanai_setup.dialog.as_ref().unwrap().phase,
        Phase::Done
    ));
    assert_eq!(app.effective_params(0).manga_upscale, None);
    app.mangajanai_setup.close();
    app.apply_manga_selection(
        &ctx,
        0,
        Some(MangaOverlay {
            scope: MangaScope::Mono,
            scale: MangaScale::Auto,
        }),
    );
    assert!(app.mangajanai_setup.dialog.is_none());
    assert_eq!(
        app.effective_params(0).manga_upscale.as_deref(),
        Some("mono:auto")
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
                    &mut 12,
                    &mut 100,
                    &mut false,
                    &mut false,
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
        ..Default::default()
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
fn upscale_slot_annotations_do_not_warn_for_normal_noops() {
    use crate::ai::upscale_slots::UnselectedReason;
    let mut app = app();
    let ctx = egui::Context::default();
    for reason in [
        UnselectedReason::NoUpscale,
        UnselectedReason::EmptySlot,
        UnselectedReason::ModeRestricted,
        UnselectedReason::ModelUnavailable,
    ] {
        let info = AiResultInfo {
            selection_slot: Some(1),
            upscale_unselected: Some(reason),
            ..Default::default()
        };
        let note = info.note().expect("normal no-op keeps its page annotation");
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(|ui| crate::ui_mangajanai::draw_result(ui, info));
        harness.run();
        assert!(harness.query_by_label(&note).is_some());
        let state = crate::app::DisplayedFinalAiState::Applied {
            width: 10,
            height: 20,
            stages: crate::app::FinalAiStages {
                info,
                denoise: false,
                upscale: false,
            },
        };
        app.fs_feedback_toast = None;
        app.notify_displayed_manga_note(&ctx, 0, state);
        assert!(app.fs_feedback_toast.is_none(), "{reason:?}");
        assert!(info.toast_note().is_none());

        // An unavailable Manga overlay still has its existing warning, even
        // when the base selection also completes without upscaling.
        let combined = AiResultInfo {
            manga_unavailable: Some(crate::ai::upscale_selection::MangaUnavailable::NotInstalled),
            ..info
        };
        assert_eq!(
            combined.toast_note().as_deref(),
            Some("MangaJaNai が使えないため、拡大していません")
        );
    }
}

#[test]
fn upscale_slot_missing_download_and_script_failure_warn_once_per_displayed_result() {
    use crate::ai::upscale_slots::UnselectedReason;
    let mut app = app();
    let ctx = egui::Context::default();
    for reason in [
        UnselectedReason::NotDownloaded,
        UnselectedReason::ScriptFailed,
    ] {
        let info = AiResultInfo {
            selection_slot: Some(1),
            upscale_unselected: Some(reason),
            ..Default::default()
        };
        let state = crate::app::DisplayedFinalAiState::Applied {
            width: 10,
            height: 20,
            stages: crate::app::FinalAiStages {
                info,
                denoise: false,
                upscale: false,
            },
        };
        app.notify_displayed_manga_note(&ctx, 0, state);
        assert_eq!(
            app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
            info.note().as_deref()
        );
        app.fs_feedback_toast = None;
        app.notify_displayed_manga_note(&ctx, 0, state);
        assert!(app.fs_feedback_toast.is_none());
    }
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
                    crate::ui_mangajanai::draw_controls(
                        ui, value, &mut 12, &mut 100, &mut false, &mut false, mode, None
                    ),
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
