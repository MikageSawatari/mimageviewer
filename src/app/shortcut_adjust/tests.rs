use super::*;
use crate::app::{AdjustScopeSelection, AppTestEnvForTest};
use crate::grid_item::GridItem;
use crate::keymap::{KeyAction, Keymap};
use crate::settings::{AiFeatureMode, FavoriteEntry, ReadingFlow, SpreadMode};

pub(crate) fn spread_app(ctx: &egui::Context) -> AppTestEnvForTest {
    let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(ctx, SpreadMode::Ltr);
    app.settings.ai_feature_mode = AiFeatureMode::HighQuality;
    app.settings.global_preset = AdjustParams::default();
    app.adjustment_page_params.clear();
    app.adjustment_favorite_params.clear();
    app.settings.favorites.clear();
    app.settings.final_cover_spread_enabled = false;
    app.thumbnails = (0..4)
        .map(|_| crate::grid_item::ThumbnailState::Pending)
        .collect();
    app.image_metas = vec![None; 4];
    app.meta_undo.clear();
    app
}

fn params(brightness: f32, model: Option<&str>) -> AdjustParams {
    AdjustParams {
        brightness,
        upscale_model: model.map(str::to_owned),
        ..Default::default()
    }
}

fn toast(app: &App) -> &str {
    &app.fs_feedback_toast.as_ref().unwrap().0
}

fn first_model() -> &'static str {
    crate::adjustment::upscale_menu_items_for_mode(AiFeatureMode::HighQuality)[1]
        .1
        .unwrap()
}

/// カスタム割当を通して本物のフルスクリーン handler へ送る。
pub(crate) fn send_action(app: &mut App, ctx: &egui::Context, action: KeyAction) {
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
    app.keymap = Keymap::from_ini_str(&format!(
        "[{}]\n{} = F16\n",
        action.context().ini_name(),
        action.ini_name()
    ));
    let idx = app.fullscreen_idx.unwrap();
    let double = app.shortcut_adjust_pages(idx).len() == 2;
    let event = |pressed| egui::Event::Key {
        key: egui::Key::F16,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1093.0, 614.0),
            )),
            events: vec![event(true)],
            ..Default::default()
        },
        |ui| {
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
            app.handle_fs_key_input(ctx, idx, double);
        },
    )
    .drop_without_applying_deltas();
    ctx.run_ui(
        egui::RawInput {
            events: vec![event(false)],
            ..Default::default()
        },
        |_| {},
    )
    .drop_without_applying_deltas();
    #[cfg(windows)]
    crate::key_input::clear_test_frame();
}

fn slot(app: &mut App, value: AdjustParams) {
    app.settings.preset_slots.slots[0] = Some(crate::adjustment::PresetSlot {
        name: "カラー".into(),
        params: value,
    });
}

fn favorite(app: &mut App, name: &str, path: &str, value: AdjustParams) -> uuid::Uuid {
    let entry = FavoriteEntry::new(name.to_owned(), std::path::PathBuf::from(path));
    let id = entry.id;
    app.settings.favorites.push(entry);
    app.adjustment_favorite_params.insert(id, value);
    id
}

#[test]
fn spread_shortcut_01_shared_standard_u_writes_once_without_overrides() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    assert_eq!(app.shortcut_adjust_pages(0).len(), 2);
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    assert_eq!(
        app.settings.global_preset.upscale_model.as_deref(),
        Some(first_model())
    );
    assert_eq!(app.effective_params(0), app.effective_params(1));
    assert!(app.adjustment_page_params.is_empty());
    let Some(crate::undo_stack::UndoEntry::Adjustment { changes, .. }) = app.meta_undo.peek_undo()
    else {
        panic!("adjust undo");
    };
    assert_eq!(changes.len(), 1);
    assert!(toast(&app).contains("（見開きの 2 ページ）"));
}

#[test]
fn spread_shortcut_02_partner_override_preserves_other_fields() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.set_page_params(1, params(27.0, Some("auto")));
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    assert_eq!(
        app.effective_params(1).upscale_model.as_deref(),
        Some(first_model())
    );
    assert_eq!(app.adjustment_page_params[&1].brightness, 27.0);
    assert!(toast(&app).contains("左は標準・右は個別"));
}

#[test]
fn spread_shortcut_03_anchor_override_creates_partner_without_changing_standard() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.settings.global_preset = params(9.0, None);
    app.set_page_params(0, params(27.0, None));
    let standard = app.settings.global_preset.clone();
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    assert_eq!(app.settings.global_preset, standard);
    assert_eq!(app.effective_params(2), &standard);
    assert_eq!(app.adjustment_page_params[&0].brightness, 27.0);
    assert_eq!(app.adjustment_page_params[&1].brightness, 9.0);
    assert_eq!(
        app.effective_params(1).upscale_model.as_deref(),
        Some(first_model())
    );
    assert!(toast(&app).contains("右は個別を作成"));
}

#[test]
fn spread_shortcut_04_cycle_destination_comes_from_anchor() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.set_page_params(1, params(12.0, Some("auto")));
    send_action(&mut app, &ctx, KeyAction::FsAiModelPrev);
    let expected = crate::adjustment::upscale_menu_items_for_mode(AiFeatureMode::HighQuality)
        .last()
        .unwrap()
        .1;
    assert_eq!(app.effective_params(0).upscale_model.as_deref(), expected);
    assert_eq!(app.effective_params(1).upscale_model.as_deref(), expected);
}

#[test]
fn spread_shortcut_05_one_undo_redo_restores_both_pages_and_standard() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.set_page_params(1, params(22.0, Some("auto")));
    let before = (
        app.settings.global_preset.clone(),
        app.adjustment_page_params.clone(),
    );
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    let after = (
        app.settings.global_preset.clone(),
        app.adjustment_page_params.clone(),
    );
    assert_eq!(app.meta_undo.undo_len(), 1);
    for _ in 0..3 {
        app.apply_meta_undo();
        assert_eq!(
            (&app.settings.global_preset, &app.adjustment_page_params),
            (&before.0, &before.1)
        );
        app.apply_meta_redo();
        assert_eq!(
            (&app.settings.global_preset, &app.adjustment_page_params),
            (&after.0, &after.1)
        );
    }
}

#[test]
fn spread_shortcut_06_single_cover_landscape_and_final_supplement_keep_single_toast() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    // 末尾の補助表紙は、実フォルダの全ページを読んでいるときだけ構成される。
    app.current_folder = Some("c:/page-turn".into());
    app.top_level_grid_view
        .replace_surface(crate::app::top_level_grid_view::TopLevelGridSurface::Folder);
    app.details_order = (0..app.items.len()).collect();
    // 寸法を変えるページは、full-size cache より下位の記録だけで判定させる。
    app.fs_cache.remove(&1);
    for case in 0..5 {
        app.fullscreen_page_layout.clear();
        app.adjustment_page_params.clear();
        app.settings.global_preset = AdjustParams::default();
        app.settings.final_cover_spread_enabled = case == 4;
        app.final_cover_spread_preference = if case == 4 {
            crate::settings::FinalCoverSpreadPreference::On
        } else {
            crate::settings::FinalCoverSpreadPreference::FollowGlobal
        };
        app.settings.last_page_alone_enabled = case == 4;
        app.spread_mode = if case == 0 {
            SpreadMode::Single
        } else {
            SpreadMode::LtrCover
        };
        let idx = if case >= 3 {
            3
        } else if case == 2 {
            1
        } else {
            0
        };
        if case == 2 {
            app.record_page_dims_for_spread(1, (1600, 900));
        } else {
            app.record_page_dims_for_spread(1, (80, 120));
        }
        app.viewer_navigation_caches.invalidate();
        app.fullscreen_idx = Some(idx);
        app.set_page_params(idx, params(18.0, None));
        if case == 4 {
            use crate::ui_fullscreen::SpreadPageOccurrence as Page;
            assert!(app.spread_complete_book_context_eligible());
            let composition = app.spread_display_composition_for_anchor(idx);
            assert_eq!(
                composition.pages_in_reading_order(),
                &[
                    Page::navigation(idx, idx),
                    Page::final_cover_supplement(0, idx)
                ]
            );
            // 描画前の構成と、描画済みの役割付きページ列の両方で補助表紙を除く。
            assert_eq!(
                app.shortcut_adjust_pages(idx),
                vec![ShortcutAdjustPage::single(idx)]
            );
            let screen_pages: [Page; 2] = composition
                .pages_in_screen_order(app.spread_mode)
                .try_into()
                .expect("末尾ページと補助表紙の2件");
            paint_pair(&mut app, screen_pages);
            assert_eq!(
                app.fullscreen_page_layout.spread_occurrences(),
                Some(screen_pages)
            );
            let display = app
                .resolve_visible_spread_edit_pages(idx)
                .expect("描画済みの末尾補助表示");
            assert_eq!(display.pair, (screen_pages[0].idx, screen_pages[1].idx));
        }
        let pages = app.shortcut_adjust_pages(idx);
        assert_eq!(pages, vec![ShortcutAdjustPage::single(idx)], "case={case}");
        send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
        // §1.1145: the toast shows the current binding; send_action binds the action to F16.
        assert_eq!(
            toast(&app),
            format!(
                "[F16:個別アップスケール {}]",
                crate::adjustment::upscale_model_label(Some(first_model()))
            )
        );
        assert_eq!(app.adjustment_page_params.len(), 1);
        assert_eq!(app.settings.global_preset.upscale_model, None);
    }
}

#[test]
fn spread_shortcut_07_rtl_keeps_anchor_first_and_screen_side_labels() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.spread_mode = SpreadMode::Rtl;
    app.set_page_params(1, params(18.0, Some("auto")));
    let pages = app.shortcut_adjust_pages(0);
    assert_eq!(pages[0].side, Some(AdjustSpreadTarget::Right));
    assert_eq!(pages[1].side, Some(AdjustSpreadTarget::Left));
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    assert_eq!(
        app.effective_params(1).upscale_model.as_deref(),
        Some(first_model())
    );
    assert!(toast(&app).contains("左は個別・右は標準"));
}

#[test]
fn spread_shortcut_08_clear_both_one_or_none_and_undo() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.set_page_params(0, params(12.0, None));
    app.set_page_params(1, params(22.0, None));
    let before = app.adjustment_page_params.clone();
    send_action(&mut app, &ctx, KeyAction::FsClearAdjust);
    assert!(app.adjustment_page_params.is_empty());
    assert_eq!(toast(&app), "[個別設定を解除（見開きの 2 ページ）]");
    assert_eq!(app.meta_undo.undo_len(), 1);
    app.apply_meta_undo();
    assert_eq!(app.adjustment_page_params, before);
    app.clear_page_params(0);
    send_action(&mut app, &ctx, KeyAction::FsClearAdjust);
    assert_eq!(toast(&app), "[個別設定を解除（右ページ）]");
    let count = app.meta_undo.undo_len();
    send_action(&mut app, &ctx, KeyAction::FsClearAdjust);
    assert_eq!(toast(&app), "[個別設定なし（見開きの 2 ページ）]");
    assert_eq!(app.meta_undo.undo_len(), count);
}

#[test]
fn spread_shortcut_09_slot_keys_ignore_panel_side_but_panel_stays_single() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    slot(&mut app, params(31.0, None));
    app.adjust_spread_target = Some(AdjustSpreadTarget::Right);
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlot1);
    assert_eq!(app.adjustment_page_params.len(), 2);
    assert_eq!(toast(&app), "[スロット1:カラー（見開きの 2 ページ）]");
    assert_eq!(app.meta_undo.undo_len(), 1);
    app.apply_meta_undo();
    assert!(app.adjustment_page_params.is_empty());
    app.load_slot_from_panel(0, 1, AdjustScopeSelection::Page);
    assert_eq!(app.adjustment_page_params.len(), 1);
    assert_eq!(app.adjustment_page_params[&1].brightness, 31.0);
}

#[test]
fn spread_shortcut_10_standard_slot_clears_both_and_preserves_partner_standard() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    let partner = std::path::PathBuf::from("c:/partner/page.png");
    app.items[1] = GridItem::Image(partner);
    let id = favorite(&mut app, "相手", "c:/partner", params(6.0, None));
    slot(&mut app, params(31.0, None));
    app.set_page_params(0, params(14.0, None));
    app.set_page_params(1, params(24.0, None));
    app.set_page_params(2, params(44.0, None));
    let before = app.adjustment_page_params.clone();
    app.adjust_spread_target = Some(AdjustSpreadTarget::Right);
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlotDefault1);
    assert_eq!(app.settings.global_preset.brightness, 31.0);
    assert_eq!(app.effective_params(0).brightness, 31.0);
    assert_eq!(app.effective_params(1).brightness, 6.0);
    assert_eq!(app.adjustment_favorite_params[&id].brightness, 6.0);
    assert_eq!(app.adjustment_page_params.len(), 1);
    assert_eq!(
        toast(&app),
        "[スロット1:カラー → 標準（共通） (他1枚は個別設定のまま)（見開きの 2 ページの個別を解除）]"
    );
    app.apply_meta_undo();
    assert_eq!(app.settings.global_preset.brightness, 0.0);
    assert_eq!(app.adjustment_page_params, before);
    app.apply_meta_redo();
    assert_eq!(app.effective_params(1).brightness, 6.0);
    app.clear_page_params(2);
    app.set_page_params(1, params(24.0, None));
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlotDefault1);
    assert!(toast(&app).contains("（右ページの個別を解除）"));
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlotDefault1);
    assert_eq!(toast(&app), "[スロット1:カラー → 標準（共通）]");
}

#[test]
fn spread_shortcut_10b_copy_global_uses_anchor_favorite_only_and_keeps_overrides() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.items[1] = GridItem::Image("c:/partner/page.png".into());
    let anchor = favorite(&mut app, "基準", "c:/page-turn", params(11.0, None));
    let partner = favorite(&mut app, "相手", "c:/partner", params(21.0, None));
    app.set_page_params(1, params(42.0, None));
    app.settings.global_preset.brightness = 7.0;
    app.adjust_spread_target = Some(AdjustSpreadTarget::Right);
    send_action(
        &mut app,
        &ctx,
        KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
    );
    assert_eq!(app.adjustment_favorite_params[&anchor].brightness, 7.0);
    assert_eq!(app.adjustment_favorite_params[&partner].brightness, 21.0);
    assert_eq!(app.adjustment_page_params[&1].brightness, 42.0);
    assert_eq!(
        toast(&app),
        "標準（お気に入り「基準」）へ共通の標準をコピー"
    );
    app.apply_meta_undo();
    assert_eq!(app.adjustment_favorite_params[&anchor].brightness, 11.0);
    app.apply_meta_redo();
    assert_eq!(app.adjustment_favorite_params[&anchor].brightness, 7.0);
    assert_eq!(app.adjustment_favorite_params[&partner].brightness, 21.0);
    app.items[1] = GridItem::Image("c:/page-turn/partner.png".into());
    app.viewer_navigation_caches.invalidate();
    app.set_favorite_default(anchor, params(11.0, None));
    app.set_page_params(1, params(42.0, None));
    send_action(
        &mut app,
        &ctx,
        KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
    );
    assert_eq!(app.adjustment_page_params[&1].brightness, 42.0);
    app.set_favorite_default(anchor, params(11.0, None));
    app.set_page_params(1, params(7.0, None));
    send_action(
        &mut app,
        &ctx,
        KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
    );
    assert!(!app.adjustment_page_params.contains_key(&1));
}

#[test]
fn spread_shortcut_11_other_adjustment_actions_share_both_page_edit() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
    for action in [
        KeyAction::FsDenoiseCycle,
        KeyAction::FsPostFilterNext,
        KeyAction::FsPostFilterPseudoColorSkin,
        KeyAction::FsMangaScopeCycle,
        KeyAction::FsMangaScaleCycle,
        KeyAction::FsAiModelReset,
    ] {
        app.set_page_params(0, params(12.0, Some("auto")));
        app.set_page_params(1, params(22.0, None));
        if action == KeyAction::FsMangaScaleCycle {
            app.adjustment_page_params
                .get_mut(&0)
                .unwrap()
                .manga_upscale = Some("mono:auto".into());
        }
        let before = app.meta_undo.undo_len();
        send_action(&mut app, &ctx, action);
        let a = app.effective_params(0);
        let b = app.effective_params(1);
        match action {
            KeyAction::FsDenoiseCycle => {
                assert!(a.denoise_model.is_some());
                assert_eq!(a.denoise_model, b.denoise_model);
            }
            KeyAction::FsPostFilterNext => {
                assert_ne!(a.post_filter, crate::adjustment::PostFilter::None);
                assert_eq!(a.post_filter, b.post_filter);
            }
            KeyAction::FsPostFilterPseudoColorSkin => {
                assert!(a.colorize.is_enabled());
                assert_eq!(a.colorize.palette, b.colorize.palette);
            }
            KeyAction::FsMangaScopeCycle | KeyAction::FsMangaScaleCycle => {
                assert!(a.manga_upscale.is_some());
                assert_eq!(a.manga_upscale, b.manga_upscale);
            }
            KeyAction::FsAiModelReset => {
                assert_eq!(a.upscale_model, None);
                assert_eq!(b.upscale_model, None);
            }
            _ => unreachable!(),
        }
        assert_eq!(a.brightness, 12.0);
        assert_eq!(b.brightness, 22.0);
        assert_eq!(app.meta_undo.undo_len(), before + 1);
    }
}

#[test]
fn spread_shortcut_11b_manga_and_ai_reset_handler_toasts_include_shared_scope() {
    for scope in ["標準", "お気に入り", "個別"] {
        let ctx = egui::Context::default();
        let mut app = spread_app(&ctx);
        app.mangajanai_addon
            .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
        match scope {
            "お気に入り" => {
                favorite(
                    &mut app,
                    "標準の場所",
                    "c:/page-turn",
                    AdjustParams::default(),
                );
            }
            "個別" => {
                app.set_page_params(0, params(12.0, None));
                app.set_page_params(1, params(22.0, None));
            }
            _ => {}
        }
        assert_eq!(app.shortcut_adjust_pages(0).len(), 2);
        let suffix = format!("（見開きの 2 ページ: {scope}）");
        send_action(&mut app, &ctx, KeyAction::FsMangaScopeCycle);
        assert_eq!(
            toast(&app),
            format!("白黒漫画モデルの選択を変更しました{suffix}")
        );
        send_action(&mut app, &ctx, KeyAction::FsAiModelReset);
        assert_eq!(
            toast(&app),
            format!("AI アップスケールと白黒漫画モデルをリセットしました{suffix}")
        );
        // Lightの警告側も、同じhandlerから通常モデルをリセットする。
        send_action(&mut app, &ctx, KeyAction::FsAiModelAuto);
        app.settings.ai_feature_mode = AiFeatureMode::Light;
        send_action(&mut app, &ctx, KeyAction::FsAiModelReset);
        assert_eq!(
            toast(&app),
            format!(
                "白黒漫画モデルの保存済み選択は保持しました。このモードで変更できない通常のモデルも保持します。{suffix}"
            )
        );
    }
}

#[test]
fn spread_shortcut_11c_manga_and_ai_reset_handler_toasts_keep_single_page_wording() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.spread_mode = SpreadMode::Single;
    app.mangajanai_addon
        .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
    send_action(&mut app, &ctx, KeyAction::FsMangaScopeCycle);
    assert_eq!(toast(&app), "白黒漫画モデルの選択を変更しました");
    send_action(&mut app, &ctx, KeyAction::FsAiModelReset);
    assert_eq!(
        toast(&app),
        "AI アップスケールと白黒漫画モデルをリセットしました"
    );
    send_action(&mut app, &ctx, KeyAction::FsAiModelAuto);
    app.settings.ai_feature_mode = AiFeatureMode::Light;
    send_action(&mut app, &ctx, KeyAction::FsAiModelReset);
    assert_eq!(
        toast(&app),
        "白黒漫画モデルの保存済み選択は保持しました。このモードで変更できない通常のモデルも保持します。"
    );
}

#[test]
fn spread_shortcut_11d_manga_handler_toast_identifies_mixed_scopes_and_created_override() {
    for created in [false, true] {
        let ctx = egui::Context::default();
        let mut app = spread_app(&ctx);
        app.mangajanai_addon
            .set_state_for_test(crate::mangajanai_addon::Snapshot::installed_for_test(1).state);
        app.set_page_params(if created { 0 } else { 1 }, params(12.0, None));
        send_action(&mut app, &ctx, KeyAction::FsMangaScopeCycle);
        let details = if created {
            "左は個別・右は個別を作成"
        } else {
            "左は標準・右は個別"
        };
        assert_eq!(
            toast(&app),
            format!("白黒漫画モデルの選択を変更しました（見開きの 2 ページ: {details}）")
        );
    }
}

#[test]
fn spread_shortcut_13_toast_formatter_covers_scopes_creation_and_noop() {
    let pages = [
        ShortcutAdjustPage {
            idx: 0,
            side: Some(AdjustSpreadTarget::Left),
        },
        ShortcutAdjustPage {
            idx: 1,
            side: Some(AdjustSpreadTarget::Right),
        },
    ];
    for (left, right, created, expected) in [
        (
            AdjustScope::Global,
            AdjustScope::Global,
            false,
            "[U:標準アップスケール model（見開きの 2 ページ）]",
        ),
        (
            AdjustScope::Global,
            AdjustScope::PageOverride,
            false,
            "[U:アップスケール model（見開きの 2 ページ: 左は標準・右は個別）]",
        ),
        (
            AdjustScope::PageOverride,
            AdjustScope::PageOverride,
            true,
            "[U:個別アップスケール model（見開きの 2 ページ: 右は個別を作成）]",
        ),
    ] {
        let outcome = ShortcutAdjustOutcome {
            pages: vec![
                ShortcutAdjustPageOutcome {
                    page: pages[0],
                    scope: left,
                    changed: false,
                    book_page: false,
                    created_override: false,
                },
                ShortcutAdjustPageOutcome {
                    page: pages[1],
                    scope: right,
                    changed: false,
                    book_page: false,
                    created_override: created,
                },
            ],
        };
        assert_eq!(
            outcome.toast(ShortcutAdjustToast::Value, |scope| format!(
                "[U:{scope}アップスケール model]"
            )),
            expected
        );
    }
}

#[test]
fn spread_shortcut_14_book_pages_edit_both_but_standard_keys_refuse_anchor() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    let root = app.tmp.path().join("books");
    let folder = crate::books::book_folder(&root, "ShortcutBook");
    std::fs::create_dir_all(&folder).unwrap();
    app.settings.book_root = Some(root);
    app.items[0] = GridItem::Image(folder.join("0.png"));
    app.items[1] = GridItem::Image(folder.join("1.png"));
    assert!(app.idx_is_compiled_book_page(0));
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    assert!(app.adjustment_page_params.contains_key(&0));
    assert!(app.adjustment_page_params.contains_key(&1));
    assert_eq!(app.settings.global_preset.upscale_model, None);
    assert!(toast(&app).contains("（見開きの 2 ページ"));
    assert!(toast(&app).contains("（本のページは個別に設定）"));
    slot(&mut app, params(31.0, None));
    app.adjust_spread_target = Some(AdjustSpreadTarget::Right);
    let before = app.adjustment_page_params.clone();
    let standard = app.settings.global_preset.clone();
    let undo_len = app.meta_undo.undo_len();
    for action in [
        KeyAction::FsAdjustSlotDefault1,
        KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
    ] {
        send_action(&mut app, &ctx, action);
        assert_eq!(app.adjustment_page_params, before);
        assert_eq!(app.settings.global_preset, standard);
        assert_eq!(app.meta_undo.undo_len(), undo_len);
        assert_eq!(toast(&app), "[本のページの標準は無補正で固定です]");
    }
    // A writable partner and a different panel selection cannot redirect the anchor.
    app.items[1] = GridItem::Image("c:/partner/page.png".into());
    app.viewer_navigation_caches.invalidate();
    let id = favorite(&mut app, "選択側", "c:/partner", params(19.0, None));
    send_action(
        &mut app,
        &ctx,
        KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
    );
    assert_eq!(app.adjustment_favorite_params[&id].brightness, 19.0);
    assert_eq!(app.meta_undo.undo_len(), undo_len);
    assert_eq!(toast(&app), "[本のページの標準は無補正で固定です]");
}

#[test]
fn spread_shortcut_15_panel_standard_copy_and_clear_stay_on_selected_side() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.items[1] = GridItem::Image("c:/partner/page.png".into());
    let left = favorite(&mut app, "左", "c:/page-turn", params(11.0, None));
    let right = favorite(&mut app, "右", "c:/partner", params(21.0, None));
    app.set_page_params(0, params(14.0, None));
    app.set_page_params(1, params(24.0, None));
    app.adjust_spread_target = Some(AdjustSpreadTarget::Right);
    slot(&mut app, params(31.0, None));
    app.load_slot_from_panel(0, 1, AdjustScopeSelection::Standard);
    assert_eq!(app.adjustment_favorite_params[&left].brightness, 11.0);
    assert_eq!(app.adjustment_favorite_params[&right].brightness, 31.0);
    assert!(app.adjustment_page_params.contains_key(&0));
    assert!(!app.adjustment_page_params.contains_key(&1));
    app.copy_global_default_to_current_favorite();
    assert_eq!(app.adjustment_favorite_params[&left].brightness, 11.0);
    assert_eq!(app.adjustment_favorite_params[&right].brightness, 0.0);
    app.set_page_params(1, params(24.0, None));
    let idx = app.current_adjust_target_idx().unwrap();
    app.capture_adjust_full("個別設定の解除".into(), |app| {
        app.clear_page_params(idx)
    });
    assert!(app.adjustment_page_params.contains_key(&0));
    assert!(!app.adjustment_page_params.contains_key(&1));
}

#[test]
fn spread_shortcut_16_redundant_override_pruning_re_resolves_partner() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    for (anchor, partner) in [
        (None, Some(first_model())),
        (Some(first_model()), None),
        (None, None),
    ] {
        app.settings.global_preset = params(0.0, None);
        app.adjustment_page_params.clear();
        if let Some(model) = anchor {
            app.adjustment_page_params
                .insert(0, params(0.0, Some(model)));
        }
        app.adjustment_page_params.insert(1, params(0.0, partner));
        app.apply_adjust_shortcut_edit(0, "モデル".into(), |p| {
            p.upscale_model = Some(first_model().into())
        });
        assert_eq!(
            app.effective_params(0).upscale_model.as_deref(),
            Some(first_model())
        );
        assert_eq!(
            app.effective_params(1).upscale_model.as_deref(),
            Some(first_model())
        );
        if anchor.is_none() {
            assert!(app.adjustment_page_params.is_empty());
        } else {
            assert_eq!(app.adjustment_page_params.len(), 2);
            assert_eq!(app.settings.global_preset.upscale_model, None);
        }
        app.meta_undo.clear();
    }
}

#[test]
fn spread_shortcut_17_different_and_nested_favorite_standards_are_not_written_for_partner() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.items[1] = GridItem::Image("c:/partner/inner/page.png".into());
    let anchor = favorite(&mut app, "基準", "c:/page-turn", params(11.0, None));
    // Uの行き先(auto)と違う標準にし、相手への個別書き込みが必要な状態を作る。
    let partner = favorite(
        &mut app,
        "外側",
        "c:/partner",
        params(
            21.0,
            Some(crate::ai::ModelKind::UpscaleRealEsrganX4Plus.as_str()),
        ),
    );
    app.settings.favorites.push(FavoriteEntry::new(
        "内側OFF".into(),
        "c:/partner/inner".into(),
    ));
    let other_standard = app.adjustment_favorite_params[&partner].clone();
    assert_eq!(
        app.shortcut_adjust_pages(0)
            .iter()
            .map(|page| page.idx)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert!(app.page_adjustment_target_for_idx(1).is_some());
    assert_eq!(app.active_favorite_default_id_for_idx(1), Some(partner));
    assert_eq!(app.effective_params(1), &other_standard);
    assert_ne!(other_standard.upscale_model.as_deref(), Some(first_model()));
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    assert_eq!(
        app.adjustment_favorite_params[&anchor]
            .upscale_model
            .as_deref(),
        Some(first_model())
    );
    assert_eq!(app.adjustment_favorite_params[&partner], other_standard);
    assert_eq!(app.adjustment_page_params[&1].brightness, 21.0);
    assert_eq!(
        app.effective_params(1).upscale_model.as_deref(),
        Some(first_model())
    );
    assert_eq!(app.settings.global_preset, AdjustParams::default());
    app.apply_meta_undo();
    app.adjustment_favorite_params.remove(&anchor);
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    assert_eq!(
        app.settings.global_preset.upscale_model.as_deref(),
        Some(first_model())
    );
    assert_eq!(app.adjustment_favorite_params[&partner], other_standard);
    assert_eq!(app.adjustment_page_params[&1].brightness, 21.0);
    assert_eq!(
        app.adjustment_page_params[&1].upscale_model.as_deref(),
        Some(first_model())
    );
}

#[test]
fn spread_shortcut_18_slider_boundary_and_noop_preserve_history_and_rows() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    let original = app.effective_params(0).clone();
    let edited = params(12.0, None);
    app.apply_adjustment_panel_edit_frame(
        0,
        AdjustScopeSelection::Page,
        original,
        edited.clone(),
        true,
        true,
        false,
    );
    app.apply_adjustment_panel_edit_frame(
        0,
        AdjustScopeSelection::Page,
        edited.clone(),
        edited,
        false,
        false,
        false,
    );
    assert_eq!(app.meta_undo.undo_len(), 1);
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    let after = app.adjustment_page_params.clone();
    assert_eq!(app.meta_undo.undo_len(), 2);
    for _ in 0..2 {
        app.apply_meta_undo();
        assert_eq!(app.adjustment_page_params.len(), 1);
        app.apply_meta_undo();
        assert!(app.adjustment_page_params.is_empty());
        app.apply_meta_redo();
        app.apply_meta_redo();
        assert_eq!(app.adjustment_page_params, after);
    }
    let count = app.meta_undo.undo_len();
    app.apply_adjust_shortcut_edit(0, "同値".into(), |p| {
        p.upscale_model = Some(first_model().into())
    });
    assert_eq!(app.meta_undo.undo_len(), count);
    assert_eq!(app.adjustment_page_params, after);
}

#[test]
fn spread_shortcut_19_continuous_split_and_page_edit_pivot_targets() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    for flow in [
        ReadingFlow::Paged,
        ReadingFlow::Vertical,
        ReadingFlow::Horizontal,
    ] {
        app.reading_flow = flow;
        assert_eq!(
            app.shortcut_adjust_pages(0)
                .iter()
                .map(|page| page.idx)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
    }
    app.spread_mode = SpreadMode::SplitLtr;
    assert_eq!(
        app.shortcut_adjust_pages(0),
        vec![ShortcutAdjustPage::single(0)]
    );
    app.spread_mode = SpreadMode::Ltr;
    let (idx, pivot) = app.plan_page_edit_pivot(0);
    assert!(pivot.is_some());
    app.enter_page_edit_single_view(idx);
    assert_eq!(
        app.shortcut_adjust_pages(idx),
        vec![ShortcutAdjustPage::single(idx)]
    );
}

#[test]
fn spread_shortcut_20_direct_noop_anchor_still_updates_partner_and_light_reset_is_per_page() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.set_page_params(0, params(12.0, Some("auto")));
    app.set_page_params(1, params(22.0, None));
    let anchor_before = app.adjustment_page_params[&0].clone();
    send_action(&mut app, &ctx, KeyAction::FsAiModelAuto);
    assert_eq!(app.adjustment_page_params[&0], anchor_before);
    assert_eq!(
        app.adjustment_page_params[&1].upscale_model.as_deref(),
        Some("auto")
    );
    app.settings.ai_feature_mode = AiFeatureMode::Light;
    let light_items = crate::adjustment::upscale_menu_items_for_mode(AiFeatureMode::Light);
    let light_model = light_items.iter().find_map(|(_, key)| *key).unwrap();
    app.adjustment_page_params
        .insert(0, params(12.0, Some(light_model)));
    let restricted_model = crate::ai::ModelKind::UpscaleRealEsrganX4Plus.as_str();
    assert!(
        !light_items
            .iter()
            .any(|(_, key)| *key == Some(restricted_model))
    );
    let mut partner = params(22.0, Some(restricted_model));
    partner.manga_upscale = Some("all:4x".into());
    app.adjustment_page_params.insert(1, partner.clone());
    send_action(&mut app, &ctx, KeyAction::FsAiModelReset);
    assert_eq!(app.effective_params(0).upscale_model, None);
    assert_eq!(app.adjustment_page_params[&1], partner);
    app.adjustment_page_params.insert(0, partner.clone());
    app.adjustment_page_params
        .insert(1, params(12.0, Some(light_model)));
    send_action(&mut app, &ctx, KeyAction::FsAiModelReset);
    assert_eq!(app.adjustment_page_params[&0], partner);
    assert_eq!(app.effective_params(1).upscale_model, None);
}

#[test]
fn spread_shortcut_21_colorize_preserves_each_pages_mode_strength_and_other_settings() {
    use crate::colorize::{ColorizeMode, ColorizePalette};
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    let mut a = params(12.0, None);
    a.colorize.mode = ColorizeMode::AllImages;
    a.colorize.tone_strength = 17;
    let mut b = params(22.0, None);
    b.colorize.mode = ColorizeMode::Disabled;
    b.colorize.tone_strength = 83;
    b.colorize.luminance_weight = 31;
    app.set_page_params(0, a.clone());
    app.set_page_params(1, b.clone());
    send_action(&mut app, &ctx, KeyAction::FsPostFilterPseudoColorSkin);
    a.colorize.enable_with_palette(ColorizePalette::LegacySkin);
    b.colorize.enable_with_palette(ColorizePalette::LegacySkin);
    assert_eq!(app.effective_params(0), &a);
    assert_eq!(app.effective_params(1), &b);
}

fn paint_pair(app: &mut App, pages: [crate::ui_fullscreen::SpreadPageOccurrence; 2]) {
    use crate::displayed_image_transform::{
        DisplayedImageTransform, DisplayedImageTransformInput, FullscreenFitScaleLimits,
        FullscreenPageLayoutKind, RectPixelFit, ResolvedDisplayPlacement,
    };
    app.fullscreen_page_layout
        .begin(FullscreenPageLayoutKind::Spread);
    for (slot, page) in pages.into_iter().enumerate() {
        let rect =
            egui::Rect::from_min_size(egui::pos2(slot as f32 * 80.0, 0.0), egui::vec2(80.0, 120.0));
        let transform = DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                pixel_fit: RectPixelFit::Texels,
                page_idx: page.idx,
                viewport_rect: egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(160.0, 120.0),
                ),
                source_size: egui::vec2(80.0, 120.0),
                texture_size: egui::vec2(80.0, 120.0),
                rotation: crate::rotation_db::Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                    crate::settings::FullscreenFitMode::Page,
                ),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            },
            rect,
        )
        .unwrap();
        app.fullscreen_page_layout.push_occurrence(transform, page);
    }
}

#[test]
fn spread_shortcut_19b_drawn_roles_pair_and_nonadjustable_partner() {
    use crate::ui_fullscreen::SpreadPageOccurrence as Page;
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        app.reading_flow = flow;
        paint_pair(&mut app, [Page::navigation(2, 0), Page::navigation(0, 0)]);
        let pages = app.shortcut_adjust_pages(0);
        assert_eq!(
            pages.iter().map(|page| page.idx).collect::<Vec<_>>(),
            vec![0, 2]
        );
        assert_eq!(pages[0].side, Some(AdjustSpreadTarget::Right));
        assert_eq!(
            app.resolve_visible_spread_edit_pages(0).unwrap().pair,
            (2, 0)
        );
    }
    for pair in [
        [Page::navigation(0, 0), Page::navigation(0, 0)],
        [Page::navigation(0, 0), Page::final_cover_supplement(2, 0)],
    ] {
        paint_pair(&mut app, pair);
        assert_eq!(
            app.shortcut_adjust_pages(0),
            vec![ShortcutAdjustPage::single(0)]
        );
    }
    paint_pair(&mut app, [Page::navigation(0, 0), Page::navigation(1, 0)]);
    app.items[1] = GridItem::Video("c:/partner.mp4".into());
    assert_eq!(
        app.shortcut_adjust_pages(0),
        vec![ShortcutAdjustPage::single(0)]
    );
}

#[cfg(windows)]
#[test]
fn spread_shortcut_19c_other_context_same_idx_is_unchanged() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    let sibling = app.build_window_context_for_test(1959, |other| {
        other.items = vec![GridItem::Image("c:/other-context/page.png".into())];
        other.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        other.image_metas = vec![None];
        other.visible_indices = vec![0];
        other.fullscreen_idx = Some(0);
        other.set_page_params(0, params(42.0, None));
    });
    app.set_page_params(0, params(12.0, None));
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    app.with_viewer_context(sibling, |other| {
        assert_eq!(other.effective_params(0), &params(42.0, None));
        assert_eq!(other.adjustment_page_params.len(), 1);
    })
    .unwrap();
    assert_eq!(app.adjustment_page_params.len(), 2);
}

#[test]
fn spread_shortcut_13b_size_limit_warning_checks_partner_and_labels_its_side() {
    use crate::fs_animation::FsCacheEntry;
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    app.settings.ai_upscale_size_limit = Some(crate::ai::upscale::AiProcessSizeLimit::square(100));
    if let Some(FsCacheEntry::Static { pixels, .. }) = app.fs_cache.get_mut(&0) {
        *pixels = std::sync::Arc::new(egui::ColorImage::filled([10, 10], egui::Color32::WHITE));
    }
    send_action(&mut app, &ctx, KeyAction::FsAiModelNext);
    let text = toast(&app);
    assert!(text.contains("\n右: "), "{text}");
    assert!(!text.contains("\n左: "), "{text}");
}

// §1.958 §8 tests 5/6: actual KeyAction routes, including the mixed spread.
#[test]
fn adjust_records953_05_standard_slot_excludes_book_partner() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    let root = app.tmp.path().join("books");
    let folder = crate::books::book_folder(&root, "PartnerBook");
    std::fs::create_dir_all(&folder).unwrap();
    app.settings.book_root = Some(root);
    app.items[1] = GridItem::Image(folder.join("1.png"));
    app.viewer_navigation_caches.invalidate();
    app.set_page_params(0, params(14.0, None));
    app.set_page_params(1, params(24.0, None));
    let book_before = app.effective_params(1).clone();
    slot(&mut app, params(31.0, None));
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlotDefault1);
    assert_eq!(app.settings.global_preset.brightness, 31.0);
    assert!(!app.adjustment_page_params.contains_key(&0));
    assert_eq!(app.effective_params(1), &book_before);
    assert!(!toast(&app).contains("本のページは個別に設定"));
    app.apply_meta_undo();
    assert_eq!(app.effective_params(0).brightness, 14.0);
    assert_eq!(app.effective_params(1), &book_before);
    let id = favorite(&mut app, "基準", "c:/page-turn", params(19.0, None));
    app.settings.global_preset = params(7.0, None);
    send_action(
        &mut app,
        &ctx,
        KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
    );
    assert_eq!(app.adjustment_favorite_params[&id].brightness, 7.0);
    assert_eq!(app.effective_params(1), &book_before);
}

#[test]
fn adjust_records953_06_slot_and_value_note_only_for_changed_book_pages() {
    let ctx = egui::Context::default();
    let mut app = spread_app(&ctx);
    let root = app.tmp.path().join("books");
    let folder = crate::books::book_folder(&root, "ValueBook");
    std::fs::create_dir_all(&folder).unwrap();
    app.settings.book_root = Some(root);
    for idx in 0..2 {
        app.items[idx] = GridItem::Image(folder.join(format!("{idx}.png")));
    }
    app.viewer_navigation_caches.invalidate();
    slot(&mut app, params(31.0, None));
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlot1);
    assert!(toast(&app).ends_with("（見開きの 2 ページ）（本のページは個別に設定）]"));
    assert_eq!(app.effective_params(0).brightness, 31.0);
    assert_eq!(app.effective_params(1).brightness, 31.0);
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlot1);
    assert!(!toast(&app).contains("本のページは個別に設定"));
    let outcome = app.apply_adjust_shortcut_edit(0, "same value".into(), |_| {});
    assert!(
        !outcome
            .toast(ShortcutAdjustToast::Value, |_| "[same]".into())
            .contains("本のページは個別に設定")
    );
    send_action(&mut app, &ctx, KeyAction::FsClearAdjust);
    assert!(!toast(&app).contains("本のページは個別に設定"));
    app.items[0] = GridItem::Image("c:/normal/0.png".into());
    app.items[1] = GridItem::Image("c:/normal/1.png".into());
    app.viewer_navigation_caches.invalidate();
    send_action(&mut app, &ctx, KeyAction::FsAdjustSlot1);
    assert!(!toast(&app).contains("本のページは個別に設定"));
}
